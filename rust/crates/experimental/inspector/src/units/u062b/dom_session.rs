//! Per-DevTools-session read-only DOM projection over Cordis tree snapshots.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use dsh_prelude::async_trait;
use dsh_prelude::serde_json::{Map, Value, json};

use crate::units::u046a::cordis::InspectorObjectReference;
use crate::units::u046a::protocol::InspectorSourceDescriptor;

pub type CdpNodeId = u64;
pub type CdpBackendNodeId = u64;
pub type CdpRemoteObjectId = String;

const DEFAULT_DOCUMENT_DEPTH: usize = 3;

const READ_ONLY_METHODS: &[&str] = &[
    "DOM.setAttributeValue",
    "DOM.setAttributesAsText",
    "DOM.setNodeName",
    "DOM.setNodeValue",
    "DOM.setOuterHTML",
    "DOM.removeNode",
    "DOM.moveTo",
    "DOM.copyTo",
];

/// Parsed CDP request at the Worker session boundary.
#[derive(Clone, Debug, PartialEq)]
pub struct CdpRequest {
    pub id: Value,
    pub method: String,
    pub params: Map<String, Value>,
}

/// Connection transport consumed by CDP domain adapters.
pub trait CdpTransport: Send + Sync {
    fn send_event(&self, method: &str, params: Value);
    fn send_result(&self, id: &Value, result: Value);
    fn send_error(&self, id: &Value, message: &str);
}

/// One backend-owned node independent of any DevTools connection.
#[derive(Clone, Debug, PartialEq)]
pub struct CordisDomNode {
    pub backend_node_id: CdpBackendNodeId,
    pub key: String,
    pub name: String,
    pub attributes: Vec<(String, String)>,
    pub description: String,
    pub object: Option<CordisDomObjectRoute>,
    pub children: Vec<Arc<CordisDomNode>>,
}

/// Live object route attached to one semantic node.
#[derive(Clone, Debug, PartialEq)]
pub struct CordisDomObjectRoute {
    pub source: InspectorSourceDescriptor,
    pub object_registry_id: crate::units::u046a::ids::InspectorObjectRegistryId,
    pub object_handle: crate::units::u046a::ids::InspectorObjectHandle,
    pub node_kind: CordisEntityKind,
    pub connected: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CordisEntityKind {
    Context,
    Fiber,
}

/// Immutable document revision shared by consumers of one backend.
#[derive(Clone, Debug, PartialEq)]
pub struct CordisDomDocument {
    pub revision: u64,
    pub root: Arc<CordisDomNode>,
    pub by_backend_id: HashMap<CdpBackendNodeId, Arc<CordisDomNode>>,
    pub parent_by_backend_id: HashMap<CdpBackendNodeId, CdpBackendNodeId>,
}

/// One structural or attribute mutation between two projected documents.
#[derive(Clone, Debug, PartialEq)]
pub enum CordisDomMutation {
    DocumentUpdated,
    ChildInserted {
        parent_backend_node_id: CdpBackendNodeId,
        previous_backend_node_id: CdpBackendNodeId,
        node: Arc<CordisDomNode>,
    },
    ChildRemoved {
        parent_backend_node_id: CdpBackendNodeId,
        node: Arc<CordisDomNode>,
    },
    ChildrenReplaced {
        parent_backend_node_id: CdpBackendNodeId,
        children: Vec<Arc<CordisDomNode>>,
    },
    AttributeModified {
        backend_node_id: CdpBackendNodeId,
        name: String,
        value: String,
    },
    AttributeRemoved {
        backend_node_id: CdpBackendNodeId,
        name: String,
    },
}

/// A visible incremental mutation or an in-place source availability change.
#[derive(Clone, Debug, PartialEq)]
pub enum CordisDomChange {
    TreeMutated { mutations: Vec<CordisDomMutation> },
    SourceDisconnected { source: InspectorSourceDescriptor },
}

/// Realm-neutral object-resolution surface implemented by the Runtime domain migration unit.
#[async_trait]
pub trait RuntimeDomResolver: Send + Sync {
    async fn resolve_object(
        &self,
        source: &InspectorSourceDescriptor,
        expression: &str,
        object_group: Option<&str>,
    ) -> Result<Map<String, Value>, String>;
}

/// Backend surface required by the connection-local DOM adapter.
pub trait CordisDomBackendControl: Send + Sync {
    fn document(&self) -> CordisDomDocument;
    fn node_for_realm(
        &self,
        realm_kind: crate::units::u046a::protocol::InspectorSourceKind,
        reference: &InspectorObjectReference,
    ) -> Option<Arc<CordisDomNode>>;
}

/// Realm descriptor subset needed to bind Runtime objects.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InspectorRealmDescriptor {
    pub kind: crate::units::u046a::protocol::InspectorSourceKind,
    pub source_id: String,
    pub generation: String,
}

/// Runtime presentation fields merged into object descriptors for semantic nodes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RuntimeObjectPresentation {
    pub subtype: &'static str,
    pub class_name: &'static str,
    pub description: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct BoundDomObject {
    backend_node_id: CdpBackendNodeId,
    source_id: String,
    generation: String,
}

/// Connection-local NodeId, search, and RemoteObject mapping owner.
pub struct CordisDomSession {
    node_id_by_backend: HashMap<CdpBackendNodeId, CdpNodeId>,
    backend_by_node_id: HashMap<CdpNodeId, CdpBackendNodeId>,
    nodes_sent: HashSet<CdpBackendNodeId>,
    children_sent: HashSet<CdpBackendNodeId>,
    backend_by_object_id: HashMap<CdpRemoteObjectId, BoundDomObject>,
    object_ids_by_group: HashMap<String, HashSet<CdpRemoteObjectId>>,
    searches: HashMap<String, Vec<CdpNodeId>>,
    next_node_id: CdpNodeId,
    next_search_id: u64,
    enabled: bool,
    transport: Arc<dyn CdpTransport>,
    backend: Arc<dyn CordisDomBackendControl>,
    runtime: Arc<dyn RuntimeDomResolver>,
}

impl CordisDomSession {
    pub fn new(
        transport: Arc<dyn CdpTransport>,
        backend: Arc<dyn CordisDomBackendControl>,
        runtime: Arc<dyn RuntimeDomResolver>,
    ) -> Self {
        Self {
            node_id_by_backend: HashMap::new(),
            backend_by_node_id: HashMap::new(),
            nodes_sent: HashSet::new(),
            children_sent: HashSet::new(),
            backend_by_object_id: HashMap::new(),
            object_ids_by_group: HashMap::new(),
            searches: HashMap::new(),
            next_node_id: 1,
            next_search_id: 1,
            enabled: false,
            transport,
            backend,
            runtime,
        }
    }

    /// Handle one DOM command.
    pub async fn handle(&mut self, request: &CdpRequest) -> bool {
        if !request.method.starts_with("DOM.") {
            return false;
        }
        match self.execute(&request.method, &request.params).await {
            Ok(result) => self
                .transport
                .send_result(&request.id, Value::Object(result)),
            Err(error) => self.transport.send_error(&request.id, &error),
        }
        true
    }

    /// Forget a Runtime object mapping before its owner releases the object.
    pub fn release_object(&mut self, object_id: &str) {
        self.backend_by_object_id.remove(object_id);
        for ids in self.object_ids_by_group.values_mut() {
            ids.remove(object_id);
        }
    }

    /// Recognize a Runtime object from any realm as one current Cordis node.
    pub fn bind_object(
        &mut self,
        object_id: CdpRemoteObjectId,
        realm: &InspectorRealmDescriptor,
        reference: &InspectorObjectReference,
        group: Option<&str>,
    ) -> Option<RuntimeObjectPresentation> {
        let node = self.backend.node_for_realm(realm.kind, reference)?;
        self.bind_object_id(object_id, &node, group).ok()?;
        Some(presentation(&node))
    }

    /// Forget every DOM mapping retained under one Runtime object group.
    pub fn release_object_group(&mut self, group: &str) {
        if let Some(ids) = self.object_ids_by_group.remove(group) {
            for object_id in ids {
                self.backend_by_object_id.remove(&object_id);
            }
        }
    }

    /// Release connection-owned ids and subscriptions.
    pub fn close(&mut self) {
        self.reset_document();
        self.searches.clear();
    }

    /// Consume a backend mutation. The owning backend invokes this after installing a revision.
    pub fn update_document(&mut self, event: &CordisDomChange) {
        if let CordisDomChange::SourceDisconnected { source } = event {
            self.release_source_objects(source);
            return;
        }
        let CordisDomChange::TreeMutated { mutations } = event else {
            return;
        };
        if self.enabled {
            let mut changed_counts = HashSet::new();
            for mutation in mutations {
                let parent = match mutation {
                    CordisDomMutation::ChildInserted {
                        parent_backend_node_id,
                        ..
                    }
                    | CordisDomMutation::ChildRemoved {
                        parent_backend_node_id,
                        ..
                    }
                    | CordisDomMutation::ChildrenReplaced {
                        parent_backend_node_id,
                        ..
                    } => Some(*parent_backend_node_id),
                    _ => None,
                };
                if parent.is_some_and(|parent| !self.children_sent.contains(&parent)) {
                    if let Some(parent) = parent {
                        changed_counts.insert(parent);
                    }
                } else {
                    self.send_mutation(mutation);
                }
            }
            for backend_node_id in changed_counts {
                let node_id = self.sent_node_id(backend_node_id);
                let node = self
                    .backend
                    .document()
                    .by_backend_id
                    .get(&backend_node_id)
                    .cloned();
                if let (Some(node_id), Some(node)) = (node_id, node) {
                    self.transport.send_event(
                        "DOM.childNodeCountUpdated",
                        json!({"nodeId": node_id, "childNodeCount": node.children.len()}),
                    );
                }
            }
        }
        self.prune_document_state();
    }

    async fn execute(
        &mut self,
        method: &str,
        params: &Map<String, Value>,
    ) -> Result<Map<String, Value>, String> {
        if READ_ONLY_METHODS.contains(&method) {
            return Err("Cordis DOM projection is read-only".to_owned());
        }
        match method {
            "DOM.enable" => {
                self.enabled = true;
                Ok(Map::new())
            }
            "DOM.disable" => {
                self.enabled = false;
                self.reset_document();
                Ok(Map::new())
            }
            "DOM.getDocument" => {
                let depth = depth_param(params.get("depth"), DEFAULT_DOCUMENT_DEPTH)?;
                self.enabled = true;
                self.nodes_sent.clear();
                self.children_sent.clear();
                let root = self.backend.document().root.clone();
                let root = self.serialize(&root, 0, depth, true);
                Ok(object(vec![("root", root)]))
            }
            "DOM.requestChildNodes" => {
                let node = self.from_node_id(params.get("nodeId"))?;
                let depth = depth_param(params.get("depth"), 1)?;
                self.push_child_nodes(&node, depth);
                Ok(Map::new())
            }
            "DOM.describeNode" => {
                let node = self.select_node(params)?;
                let parent = self.parent_node_id(&node);
                let depth = depth_param(params.get("depth"), 1)?;
                let serialized = self.serialize(&node, parent, depth, false);
                Ok(object(vec![("node", serialized)]))
            }
            "DOM.getAttributes" => {
                let node = self.from_node_id(params.get("nodeId"))?;
                Ok(object(vec![(
                    "attributes",
                    Value::Array(
                        node.attributes
                            .iter()
                            .flat_map(|(name, value)| [name.clone().into(), value.clone().into()])
                            .collect(),
                    ),
                )]))
            }
            "DOM.getOuterHTML" => {
                let node = self.select_node(params)?;
                Ok(object(vec![("outerHTML", outer_html(&node, "").into())]))
            }
            "DOM.pushNodesByBackendIdsToFrontend" => {
                let Some(ids) = params.get("backendNodeIds").and_then(Value::as_array) else {
                    return Err("backendNodeIds must be an array".to_owned());
                };
                let document = self.backend.document();
                let mut node_ids = Vec::new();
                for value in ids {
                    let Some(backend_id) = value.as_u64().filter(|value| *value >= 1) else {
                        node_ids.push(Value::from(0));
                        continue;
                    };
                    let Some(node) = document.by_backend_id.get(&backend_id).cloned() else {
                        node_ids.push(Value::from(0));
                        continue;
                    };
                    self.push_node_path(&node);
                    node_ids.push(Value::from(self.node_id(&node)));
                }
                Ok(object(vec![("nodeIds", Value::Array(node_ids))]))
            }
            "DOM.resolveNode" => {
                let node = self.select_node(params)?;
                let group = optional_string(params.get("objectGroup"), "objectGroup")?;
                let remote_object = self.resolve_node(&node, group.as_deref()).await?;
                Ok(object(vec![("object", Value::Object(remote_object))]))
            }
            "DOM.requestNode" => {
                let object_id = string_param(params.get("objectId"), "objectId")?;
                let Some(binding) = self.backend_by_object_id.get(&object_id).cloned() else {
                    return Err("RemoteObject is not a current Cordis node".to_owned());
                };
                let document = self.backend.document();
                let Some(node) = document
                    .by_backend_id
                    .get(&binding.backend_node_id)
                    .cloned()
                else {
                    return Err("Cordis node is no longer available".to_owned());
                };
                self.push_node_path(&node);
                let node_id = self.node_id(&node);
                Ok(object(vec![("nodeId", node_id.into())]))
            }
            "DOM.performSearch" => {
                let query = string_param(params.get("query"), "query")?.to_lowercase();
                let document = self.backend.document();
                let mut nodes = Vec::new();
                for node in document.by_backend_id.values() {
                    if node.name != "#document" && searchable(node).contains(&query) {
                        nodes.push(self.node_id(node));
                    }
                }
                let search_id = format!("cordis-search-{}", self.next_search_id);
                self.next_search_id += 1;
                self.searches.insert(search_id.clone(), nodes);
                let result_count = self.searches.get(&search_id).map_or(0, Vec::len);
                Ok(object(vec![
                    ("searchId", search_id.into()),
                    ("resultCount", result_count.into()),
                ]))
            }
            "DOM.getSearchResults" => {
                let search_id = string_param(params.get("searchId"), "searchId")?;
                let from = non_negative_integer(params.get("fromIndex"), "fromIndex")?;
                let to = non_negative_integer(params.get("toIndex"), "toIndex")?;
                let ids = self.searches.get(&search_id).cloned().unwrap_or_default();
                let node_ids: Vec<CdpNodeId> = ids
                    .into_iter()
                    .skip(from)
                    .take(to.saturating_sub(from))
                    .collect();
                for node_id in &node_ids {
                    let node = self.backend_by_node_id.get(node_id).and_then(|backend_id| {
                        self.backend
                            .document()
                            .by_backend_id
                            .get(backend_id)
                            .cloned()
                    });
                    if let Some(node) = node {
                        self.push_node_path(&node);
                    }
                }
                Ok(object(vec![(
                    "nodeIds",
                    Value::Array(node_ids.into_iter().map(Value::from).collect()),
                )]))
            }
            "DOM.discardSearchResults" => {
                let search_id = string_param(params.get("searchId"), "searchId")?;
                self.searches.remove(&search_id);
                Ok(Map::new())
            }
            "DOM.setInspectedNode" => {
                self.from_node_id(params.get("nodeId"))?;
                Ok(Map::new())
            }
            "DOM.getBoxModel" | "DOM.getNodeForLocation" => {
                Err("Cordis semantic nodes do not have browser layout geometry".to_owned())
            }
            _ => Err(format!("Method not found: {method}")),
        }
    }

    async fn resolve_node(
        &mut self,
        node: &CordisDomNode,
        object_group: Option<&str>,
    ) -> Result<Map<String, Value>, String> {
        let Some(route) = &node.object else {
            return Err("Structural Cordis node has no live Runtime object".to_owned());
        };
        if !route.connected {
            return Err("Cordis realm is disconnected".to_owned());
        }
        let expression = realm_object_expression(&InspectorObjectReference {
            registry_id: route.object_registry_id.clone(),
            handle: route.object_handle.clone(),
        });
        let remote = self
            .runtime
            .resolve_object(&route.source, &expression, object_group)
            .await?;
        let Some(raw_object_id) = remote.get("objectId").and_then(Value::as_str) else {
            return Err("Cordis object lookup returned no RemoteObjectId".to_owned());
        };
        self.bind_object_id(raw_object_id.to_owned(), node, object_group)?;
        let mut result = remote;
        let presented = presentation(node);
        result.insert("subtype".to_owned(), presented.subtype.into());
        result.insert("className".to_owned(), presented.class_name.into());
        result.insert("description".to_owned(), presented.description.into());
        Ok(result)
    }

    fn bind_object_id(
        &mut self,
        object_id: CdpRemoteObjectId,
        node: &CordisDomNode,
        group: Option<&str>,
    ) -> Result<(), String> {
        let Some(source) = node.object.as_ref().map(|object| &object.source) else {
            return Err("Structural Cordis node cannot bind a Runtime object".to_owned());
        };
        self.backend_by_object_id.insert(
            object_id.clone(),
            BoundDomObject {
                backend_node_id: node.backend_node_id,
                source_id: source.source_id.to_string(),
                generation: source.generation.to_string(),
            },
        );
        if let Some(group) = group {
            self.object_ids_by_group
                .entry(group.to_owned())
                .or_default()
                .insert(object_id);
        }
        Ok(())
    }

    fn select_node(&mut self, params: &Map<String, Value>) -> Result<Arc<CordisDomNode>, String> {
        if params.contains_key("nodeId") {
            return self.from_node_id(params.get("nodeId"));
        }
        if let Some(value) = params.get("backendNodeId") {
            let backend_id = integer_param(Some(value), "backendNodeId")?;
            if let Some(node) = self
                .backend
                .document()
                .by_backend_id
                .get(&backend_id)
                .cloned()
            {
                return Ok(node);
            }
        }
        if let Some(object_id) = params.get("objectId").and_then(Value::as_str) {
            if let Some(binding) = self.backend_by_object_id.get(object_id) {
                if let Some(node) = self
                    .backend
                    .document()
                    .by_backend_id
                    .get(&binding.backend_node_id)
                    .cloned()
                {
                    return Ok(node);
                }
            }
        }
        Err("Cordis node is not available".to_owned())
    }

    fn from_node_id(&self, value: Option<&Value>) -> Result<Arc<CordisDomNode>, String> {
        let node_id = integer_param(value, "nodeId")?;
        let node = self
            .backend_by_node_id
            .get(&node_id)
            .and_then(|backend| self.backend.document().by_backend_id.get(backend).cloned());
        node.ok_or_else(|| "Cordis NodeId is not available in this document".to_owned())
    }

    fn serialize(
        &mut self,
        node: &Arc<CordisDomNode>,
        parent_id: CdpNodeId,
        remaining: usize,
        delivery: bool,
    ) -> Value {
        let node_id = self.node_id(node);
        let document = node.name == "#document";
        let with_children = remaining > 0;
        if delivery {
            self.nodes_sent.insert(node.backend_node_id);
            if with_children {
                self.children_sent.insert(node.backend_node_id);
            }
        }
        let mut result = Map::new();
        result.insert("nodeId".to_owned(), node_id.into());
        result.insert("backendNodeId".to_owned(), node.backend_node_id.into());
        result.insert("nodeType".to_owned(), (if document { 9 } else { 1 }).into());
        result.insert(
            "nodeName".to_owned(),
            if document {
                "#document".to_owned()
            } else {
                node.name.to_uppercase()
            }
            .into(),
        );
        result.insert(
            "localName".to_owned(),
            if document {
                String::new()
            } else {
                node.name.clone()
            }
            .into(),
        );
        result.insert("nodeValue".to_owned(), "".into());
        if parent_id != 0 {
            result.insert("parentId".to_owned(), parent_id.into());
        }
        if document {
            result.insert("documentURL".to_owned(), "dsh://cordis".into());
            result.insert("baseURL".to_owned(), "dsh://cordis".into());
        }
        result.insert("childNodeCount".to_owned(), node.children.len().into());
        if with_children {
            let next = remaining.saturating_sub(1);
            let children = node
                .children
                .clone()
                .into_iter()
                .map(|child| self.serialize(&child, node_id, next, delivery))
                .collect();
            result.insert("children".to_owned(), Value::Array(children));
        }
        result.insert(
            "attributes".to_owned(),
            Value::Array(
                node.attributes
                    .iter()
                    .flat_map(|(name, value)| [name.clone().into(), value.clone().into()])
                    .collect(),
            ),
        );
        Value::Object(result)
    }

    /// Preserve frontend DOMNode identities by delivering each child list only once.
    fn push_child_nodes(&mut self, node: &Arc<CordisDomNode>, depth: usize) {
        if depth == 0 {
            return;
        }
        if self.children_sent.contains(&node.backend_node_id) {
            for child in node.children.clone() {
                self.push_child_nodes(&child, depth - 1);
            }
            return;
        }
        let parent_id = self.node_id(node);
        self.children_sent.insert(node.backend_node_id);
        let nodes = node
            .children
            .clone()
            .into_iter()
            .map(|child| self.serialize(&child, parent_id, depth - 1, true))
            .collect();
        self.transport.send_event(
            "DOM.setChildNodes",
            json!({"parentId": parent_id, "nodes": Value::Array(nodes)}),
        );
    }

    /// Deliver not-yet-sent ancestor levels so one NodeId attaches to the frontend tree.
    fn push_node_path(&mut self, node: &Arc<CordisDomNode>) {
        let document = self.backend.document();
        let mut chain = Vec::new();
        let mut backend_id = document
            .parent_by_backend_id
            .get(&node.backend_node_id)
            .copied();
        while let Some(id) = backend_id {
            let Some(parent) = document.by_backend_id.get(&id).cloned() else {
                break;
            };
            chain.insert(0, parent.clone());
            backend_id = document
                .parent_by_backend_id
                .get(&parent.backend_node_id)
                .copied();
        }
        for ancestor in chain {
            self.push_child_nodes(&ancestor, 1);
        }
    }

    fn forget_subtree(&mut self, node: &CordisDomNode) {
        self.nodes_sent.remove(&node.backend_node_id);
        self.children_sent.remove(&node.backend_node_id);
        for child in &node.children {
            self.forget_subtree(child);
        }
    }

    fn node_id(&mut self, node: &CordisDomNode) -> CdpNodeId {
        if let Some(node_id) = self.node_id_by_backend.get(&node.backend_node_id) {
            return *node_id;
        }
        let node_id = self.next_node_id;
        self.next_node_id += 1;
        self.node_id_by_backend
            .insert(node.backend_node_id, node_id);
        self.backend_by_node_id
            .insert(node_id, node.backend_node_id);
        node_id
    }

    fn parent_node_id(&mut self, node: &CordisDomNode) -> CdpNodeId {
        let document = self.backend.document();
        let Some(parent) = document.parent_by_backend_id.get(&node.backend_node_id) else {
            return 0;
        };
        document
            .by_backend_id
            .get(parent)
            .map(|node| self.node_id(node))
            .unwrap_or(0)
    }

    fn reset_document(&mut self) {
        self.node_id_by_backend.clear();
        self.backend_by_node_id.clear();
        self.backend_by_object_id.clear();
        self.object_ids_by_group.clear();
        self.searches.clear();
        self.nodes_sent.clear();
        self.children_sent.clear();
    }

    fn sent_node_id(&self, backend_node_id: CdpBackendNodeId) -> Option<CdpNodeId> {
        if self.nodes_sent.contains(&backend_node_id) {
            self.node_id_by_backend.get(&backend_node_id).copied()
        } else {
            None
        }
    }

    fn send_mutation(&mut self, mutation: &CordisDomMutation) {
        match mutation {
            CordisDomMutation::DocumentUpdated => {
                self.reset_document();
                self.transport.send_event("DOM.documentUpdated", json!({}));
            }
            CordisDomMutation::ChildInserted {
                parent_backend_node_id,
                previous_backend_node_id,
                node,
            } => {
                let Some(parent_node_id) = self.sent_node_id(*parent_backend_node_id) else {
                    return;
                };
                let previous_node_id = if *previous_backend_node_id == 0 {
                    Some(0)
                } else {
                    self.sent_node_id(*previous_backend_node_id)
                };
                let Some(previous_node_id) = previous_node_id else {
                    return;
                };
                self.forget_subtree(node);
                let serialized = self.serialize(node, parent_node_id, 0, true);
                self.transport.send_event(
                    "DOM.childNodeInserted",
                    json!({"parentNodeId": parent_node_id, "previousNodeId": previous_node_id, "node": serialized}),
                );
            }
            CordisDomMutation::ChildRemoved {
                parent_backend_node_id,
                node,
            } => {
                let parent_node_id = self.sent_node_id(*parent_backend_node_id);
                let node_id = self.sent_node_id(node.backend_node_id);
                self.forget_subtree(node);
                if let (Some(parent_node_id), Some(node_id)) = (parent_node_id, node_id) {
                    self.transport.send_event(
                        "DOM.childNodeRemoved",
                        json!({"parentNodeId": parent_node_id, "nodeId": node_id}),
                    );
                }
            }
            CordisDomMutation::ChildrenReplaced {
                parent_backend_node_id,
                children,
            } => {
                let Some(parent_node_id) = self.sent_node_id(*parent_backend_node_id) else {
                    return;
                };
                for child in children {
                    self.forget_subtree(child);
                }
                self.children_sent.insert(*parent_backend_node_id);
                let nodes = children
                    .clone()
                    .into_iter()
                    .map(|child| self.serialize(&child, parent_node_id, 0, true))
                    .collect();
                self.transport.send_event(
                    "DOM.setChildNodes",
                    json!({"parentId": parent_node_id, "nodes": Value::Array(nodes)}),
                );
            }
            CordisDomMutation::AttributeModified {
                backend_node_id,
                name,
                value,
            } => {
                if let Some(node_id) = self.sent_node_id(*backend_node_id) {
                    self.transport.send_event(
                        "DOM.attributeModified",
                        json!({"nodeId": node_id, "name": name, "value": value}),
                    );
                }
            }
            CordisDomMutation::AttributeRemoved {
                backend_node_id,
                name,
            } => {
                if let Some(node_id) = self.sent_node_id(*backend_node_id) {
                    self.transport.send_event(
                        "DOM.attributeRemoved",
                        json!({"nodeId": node_id, "name": name}),
                    );
                }
            }
        }
    }

    fn prune_document_state(&mut self) {
        let document = self.backend.document();
        let stale_node_entries: Vec<_> = self
            .node_id_by_backend
            .iter()
            .filter(|(backend, _)| !document.by_backend_id.contains_key(*backend))
            .map(|(backend, node_id)| (*backend, *node_id))
            .collect();
        for (backend, node_id) in stale_node_entries {
            self.node_id_by_backend.remove(&backend);
            self.backend_by_node_id.remove(&node_id);
            self.nodes_sent.remove(&backend);
        }
        self.children_sent
            .retain(|backend| document.by_backend_id.contains_key(backend));
        let stale_objects: Vec<_> = self
            .backend_by_object_id
            .iter()
            .filter(|(_, binding)| {
                let node = document.by_backend_id.get(&binding.backend_node_id);
                let Some(object) = node.and_then(|node| node.object.as_ref()) else {
                    return true;
                };
                object.source.source_id.as_str() != binding.source_id
                    || object.source.generation.as_str() != binding.generation
            })
            .map(|(object_id, _)| object_id.clone())
            .collect();
        for object_id in stale_objects {
            self.backend_by_object_id.remove(&object_id);
            for ids in self.object_ids_by_group.values_mut() {
                ids.remove(&object_id);
            }
        }
        self.object_ids_by_group.retain(|_, ids| !ids.is_empty());
        for node_ids in self.searches.values_mut() {
            node_ids.retain(|node_id| {
                self.backend_by_node_id
                    .get(node_id)
                    .is_some_and(|backend| document.by_backend_id.contains_key(backend))
            });
        }
    }

    fn release_source_objects(&mut self, source: &InspectorSourceDescriptor) {
        let stale: Vec<_> = self
            .backend_by_object_id
            .iter()
            .filter(|(_, binding)| {
                binding.source_id == source.source_id.as_str()
                    && binding.generation == source.generation.as_str()
            })
            .map(|(object_id, _)| object_id.clone())
            .collect();
        for object_id in stale {
            self.backend_by_object_id.remove(&object_id);
            for ids in self.object_ids_by_group.values_mut() {
                ids.remove(&object_id);
            }
        }
        self.object_ids_by_group.retain(|_, ids| !ids.is_empty());
    }
}

/// Render the exact XML-like semantic outer HTML used by the oracle.
pub fn outer_html(node: &CordisDomNode, indent: &str) -> String {
    let attributes = node
        .attributes
        .iter()
        .map(|(name, value)| format!(" {name}={}", Value::String(value.clone())))
        .collect::<String>();
    if node.children.is_empty() {
        return format!("{indent}<{}{attributes} />", node.name);
    }
    let child_indent = format!("{indent}  ");
    let children = node
        .children
        .iter()
        .map(|child| outer_html(child, &child_indent))
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        "{indent}<{}{attributes}>\n{children}\n{indent}</{}>",
        node.name, node.name
    )
}

pub fn searchable(node: &CordisDomNode) -> String {
    format!(
        "{} {} {}",
        node.name,
        node.description,
        node.attributes
            .iter()
            .flat_map(|(name, value)| [name.clone(), value.clone()])
            .collect::<Vec<_>>()
            .join(" ")
    )
    .to_lowercase()
}

/// JavaScript object lookup expression used to re-resolve a semantic object in its realm.
pub fn realm_object_expression(reference: &InspectorObjectReference) -> String {
    format!(
        "globalThis[Symbol.for({})]?.get({})?.resolve({})",
        Value::String("dsh.inspector.realm-object-registries".to_owned()),
        Value::String(reference.registry_id.to_string()),
        Value::String(reference.handle.to_string())
    )
}

pub fn presentation(node: &CordisDomNode) -> RuntimeObjectPresentation {
    RuntimeObjectPresentation {
        subtype: "node",
        class_name: match node.object.as_ref().map(|object| object.node_kind) {
            Some(CordisEntityKind::Fiber) => "Fiber",
            _ => "Context",
        },
        description: node.description.clone(),
    }
}

fn object(entries: Vec<(&str, Value)>) -> Map<String, Value> {
    entries
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
}

fn integer_param(value: Option<&Value>, name: &str) -> Result<u64, String> {
    value
        .and_then(Value::as_u64)
        .filter(|value| *value <= 9_007_199_254_740_991)
        .ok_or_else(|| format!("{name} must be an integer"))
}

fn non_negative_integer(value: Option<&Value>, name: &str) -> Result<usize, String> {
    integer_param(value, name)
        .map(|value| value as usize)
        .map_err(|_| format!("{name} must be a non-negative integer"))
}

fn depth_param(value: Option<&Value>, fallback: usize) -> Result<usize, String> {
    match value {
        None => Ok(fallback),
        Some(value) if value.as_i64() == Some(-1) => Ok(usize::MAX),
        Some(value) => value
            .as_u64()
            .filter(|depth| *depth >= 1)
            .map(|depth| depth as usize)
            .ok_or_else(|| "depth must be -1 or a positive integer".to_owned()),
    }
}

fn string_param(value: Option<&Value>, name: &str) -> Result<String, String> {
    value
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("{name} must be a string"))
}

fn optional_string(value: Option<&Value>, name: &str) -> Result<Option<String>, String> {
    match value {
        None => Ok(None),
        Some(_) => string_param(value, name).map(Some),
    }
}
