//! Cordis runtime tree snapshots, exact validators, projections, and object references.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;
use std::collections::HashSet;

use super::ids::{CordisRuntimeSourceId, InspectorObjectHandle, InspectorObjectRegistryId};
use super::validation::{ProtocolResult, exact_keys, exact_object, positive_natural};

pub const CORDIS_TREE_SCHEMA_VERSION: u64 = 0;
pub const CORDIS_RUNTIME_TREE_SCHEMA_VERSION: u64 = 0;
pub const CORDIS_TREE_MAX_DEPTH: usize = 256;

/// Wire-safe identity of one live object; the source generation supplies realm identity.
#[derive(Clone, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct InspectorObjectReference {
    #[serde(rename = "registryId")]
    pub registry_id: InspectorObjectRegistryId,
    pub handle: InspectorObjectHandle,
}

/// Decode one source-local live-object reference with exact fields.
pub fn parse_inspector_object_reference(value: &Value) -> ProtocolResult<InspectorObjectReference> {
    let record = exact_object(value, &["registryId", "handle"], "object reference")?;
    let registry = record
        .get("registryId")
        .and_then(Value::as_str)
        .ok_or_else(|| "inspector protocol: registryId must be a string".to_owned())?;
    let handle = record
        .get("handle")
        .and_then(Value::as_str)
        .ok_or_else(|| "inspector protocol: handle must be a string".to_owned())?;
    Ok(InspectorObjectReference {
        registry_id: InspectorObjectRegistryId::new(registry)?,
        handle: InspectorObjectHandle::new(handle)?,
    })
}

/// One semantic entity node in preorder. The fiber `children` array is validated to contain
/// exactly one Context, matching the TypeScript tuple without making malformed states representable.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum CordisTreeNode {
    Context {
        #[serde(rename = "objectHandle")]
        object_handle: InspectorObjectHandle,
        children: Vec<CordisTreeNode>,
    },
    Fiber {
        #[serde(rename = "objectHandle")]
        object_handle: InspectorObjectHandle,
        uid: u64,
        children: Vec<CordisTreeNode>,
    },
}

impl CordisTreeNode {
    pub fn object_handle(&self) -> &InspectorObjectHandle {
        match self {
            Self::Context { object_handle, .. } | Self::Fiber { object_handle, .. } => {
                object_handle
            }
        }
    }

    pub fn children(&self) -> &[CordisTreeNode] {
        match self {
            Self::Context { children, .. } | Self::Fiber { children, .. } => children,
        }
    }
}

/// Immutable, serializable state of one realm's reachable Cordis tree.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CordisTreeSnapshot {
    pub schema_version: u64,
    pub revision: u64,
    pub object_registry_id: InspectorObjectRegistryId,
    pub root: CordisTreeNode,
    pub truncated: bool,
}

struct CordisParseState {
    count: usize,
    handles: HashSet<InspectorObjectHandle>,
    fiber_uids: HashSet<u64>,
}

/// Decode and validate one complete Cordis tree replacement.
pub fn parse_cordis_tree_snapshot(
    value: &Value,
    max_nodes: usize,
) -> ProtocolResult<CordisTreeSnapshot> {
    let record = exact_object(
        value,
        &[
            "schemaVersion",
            "revision",
            "objectRegistryId",
            "root",
            "truncated",
        ],
        "Cordis tree",
    )?;
    let schema_version = record.get("schemaVersion").and_then(Value::as_u64);
    let revision = record.get("revision").and_then(Value::as_u64);
    if schema_version != Some(CORDIS_TREE_SCHEMA_VERSION)
        || revision.is_none_or(|revision| revision < 1)
        || !record.get("truncated").is_some_and(Value::is_boolean)
    {
        return Err("inspector protocol: invalid Cordis tree header".to_owned());
    }
    let object_registry = record
        .get("objectRegistryId")
        .and_then(Value::as_str)
        .ok_or_else(|| "inspector protocol: objectRegistryId must be a string".to_owned())?;
    let mut state = CordisParseState {
        count: 0,
        handles: HashSet::new(),
        fiber_uids: HashSet::new(),
    };
    let root_value = record
        .get("root")
        .ok_or_else(|| "inspector protocol: invalid Cordis tree header".to_owned())?;
    let root = parse_node(root_value, &mut state, max_nodes, 0)?;
    if !matches!(root, CordisTreeNode::Context { .. }) {
        return Err("inspector protocol: Cordis tree root must be a Context".to_owned());
    }
    Ok(CordisTreeSnapshot {
        schema_version: CORDIS_TREE_SCHEMA_VERSION,
        revision: positive_natural(revision.unwrap_or_default(), "revision")?,
        object_registry_id: InspectorObjectRegistryId::new(object_registry)?,
        root,
        truncated: record
            .get("truncated")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

fn parse_node(
    value: &Value,
    state: &mut CordisParseState,
    max_nodes: usize,
    depth: usize,
) -> ProtocolResult<CordisTreeNode> {
    if depth > CORDIS_TREE_MAX_DEPTH {
        return Err("inspector protocol: Cordis tree exceeds the depth limit".to_owned());
    }
    state.count += 1;
    if state.count > max_nodes {
        return Err(format!(
            "inspector protocol: Cordis tree exceeds {max_nodes} nodes"
        ));
    }
    let kind = value.get("kind").and_then(Value::as_str);
    if kind != Some("context") && kind != Some("fiber") {
        return Err("inspector protocol: Cordis tree node must have a known kind".to_owned());
    }
    let handle_text = value
        .get("objectHandle")
        .and_then(Value::as_str)
        .ok_or_else(|| "inspector protocol: objectHandle must be a string".to_owned())?;
    let object_handle = InspectorObjectHandle::new(handle_text)?;
    if !state.handles.insert(object_handle.clone()) {
        return Err("inspector protocol: Cordis tree repeats an object handle".to_owned());
    }
    let children_value = value
        .get("children")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            "inspector protocol: Cordis tree node children must be an array".to_owned()
        })?;
    if kind == Some("context") {
        let object = value
            .as_object()
            .ok_or_else(|| "inspector protocol: Context tree node must be an object".to_owned())?;
        exact_keys(
            object,
            &["kind", "objectHandle", "children"],
            "Context tree node",
        )?;
        let mut children = Vec::with_capacity(children_value.len());
        for child in children_value {
            children.push(parse_node(child, state, max_nodes, depth + 1)?);
        }
        return Ok(CordisTreeNode::Context {
            object_handle,
            children,
        });
    }
    let object = value
        .as_object()
        .ok_or_else(|| "inspector protocol: Fiber tree node must be an object".to_owned())?;
    exact_keys(
        object,
        &["kind", "objectHandle", "uid", "children"],
        "Fiber tree node",
    )?;
    let uid = value.get("uid").and_then(Value::as_u64).ok_or_else(|| {
        "inspector protocol: Cordis Fiber uid must be a positive safe integer".to_owned()
    })?;
    positive_natural(uid, "Cordis Fiber uid")?;
    if !state.fiber_uids.insert(uid) {
        return Err("inspector protocol: Cordis tree repeats a Fiber uid".to_owned());
    }
    if children_value.len() != 1 {
        return Err("inspector protocol: Cordis Fiber must own exactly one Context".to_owned());
    }
    let context = parse_node(&children_value[0], state, max_nodes, depth + 1)?;
    if !matches!(context, CordisTreeNode::Context { .. }) {
        return Err("inspector protocol: Cordis Fiber child must be a Context".to_owned());
    }
    Ok(CordisTreeNode::Fiber {
        object_handle,
        uid,
        children: vec![context],
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CordisRuntimeSourceKind {
    Host,
    Client,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "lowercase")]
pub enum CordisRuntimeConnection {
    Connected,
    Disconnected { reason: String },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CordisRuntimeSource {
    #[serde(rename = "sourceId")]
    pub source_id: CordisRuntimeSourceId,
    pub kind: CordisRuntimeSourceKind,
    pub label: String,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum CordisRuntimeNode {
    Context {
        children: Vec<CordisRuntimeNode>,
    },
    Fiber {
        uid: u64,
        children: Vec<CordisRuntimeNode>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CordisRuntimeRealm {
    pub source: CordisRuntimeSource,
    pub connection: CordisRuntimeConnection,
    pub revision: u64,
    pub truncated: bool,
    pub root: CordisRuntimeNode,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CordisRuntimeTree {
    pub schema_version: u64,
    pub host: Option<CordisRuntimeRealm>,
    pub clients: Vec<CordisRuntimeRealm>,
}

pub trait CordisTreeSource {
    fn source_id(&self) -> &str;
    fn kind(&self) -> CordisRuntimeSourceKind;
    fn label(&self) -> &str;
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CordisTreeSourceSnapshot<S> {
    pub source: S,
    pub snapshot: CordisTreeSnapshot,
    pub connection: CordisRuntimeConnection,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CordisInspectionTree<S> {
    pub host: Option<CordisTreeSourceSnapshot<S>>,
    pub clients: Vec<CordisTreeSourceSnapshot<S>>,
}

/// Strip transport and live-object routing fields from retained Cordis snapshots.
pub fn project_cordis_runtime_tree<S: CordisTreeSource>(
    tree: &CordisInspectionTree<S>,
) -> CordisRuntimeTree {
    CordisRuntimeTree {
        schema_version: CORDIS_RUNTIME_TREE_SCHEMA_VERSION,
        host: tree.host.as_ref().map(project_realm),
        clients: tree.clients.iter().map(project_realm).collect(),
    }
}

fn project_realm<S: CordisTreeSource>(realm: &CordisTreeSourceSnapshot<S>) -> CordisRuntimeRealm {
    CordisRuntimeRealm {
        source: CordisRuntimeSource {
            source_id: CordisRuntimeSourceId::new(realm.source.source_id())
                .expect("accepted source identifiers already satisfy the shared opaque-id shape"),
            kind: realm.source.kind(),
            label: realm.source.label().to_owned(),
        },
        connection: realm.connection.clone(),
        revision: realm.snapshot.revision,
        truncated: realm.snapshot.truncated,
        root: project_context(&realm.snapshot.root),
    }
}

fn project_context(node: &CordisTreeNode) -> CordisRuntimeNode {
    match node {
        CordisTreeNode::Context { children, .. } => CordisRuntimeNode::Context {
            children: children.iter().map(project_node).collect(),
        },
        CordisTreeNode::Fiber { .. } => unreachable!("fiber nodes are projected by project_node"),
    }
}

fn project_node(node: &CordisTreeNode) -> CordisRuntimeNode {
    match node {
        CordisTreeNode::Context { .. } => project_context(node),
        CordisTreeNode::Fiber { uid, children, .. } => CordisRuntimeNode::Fiber {
            uid: *uid,
            children: children.iter().map(project_context).collect(),
        },
    }
}
