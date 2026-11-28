//! Cordis tree snapshot, consumer-neutral model, validation, projection, and
//! reading.
//!
//! Port of `shared/cordis/object-reference.ts`, `snapshot.ts` parsing,
//! `model.ts`, `projector.ts`, and `reader.ts`. The observer/publisher pair
//! depends on a live Cordis runtime event surface that does not exist in the
//! native tree yet; the projection and wire behavior they carry is fully
//! implemented here.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::units::u066b::cdp::InspectorObjectReference;
use crate::units::u066b::identity::{InspectorProtocolError, InspectorResult, inspector_id};
use crate::units::u066b::validation::{exact_keys, exact_object, is_plain_object, wire_id};

/// Current serialized Cordis tree model version.
pub const CORDIS_TREE_SCHEMA_VERSION: u32 = 0;

/// Maximum nesting accepted from one realm snapshot.
pub const CORDIS_TREE_MAX_DEPTH: u32 = 256;

/// Current consumer-neutral Cordis tree version.
pub const CORDIS_RUNTIME_TREE_SCHEMA_VERSION: u32 = 0;

fn err(message: impl Into<String>) -> InspectorProtocolError {
    InspectorProtocolError(message.into())
}

/// Decode one source-local live-object reference
/// (`parseInspectorObjectReference`).
pub fn parse_inspector_object_reference(
    value: &Value,
) -> InspectorResult<InspectorObjectReference> {
    let record = exact_object(value, &["registryId", "handle"], "object reference")?;
    Ok(InspectorObjectReference {
        registry_id: wire_id(
            record.get("registryId").unwrap_or(&Value::Null),
            "registryId",
        )?,
        handle: wire_id(record.get("handle").unwrap_or(&Value::Null), "handle")?,
    })
}

// ---------------------------------------------------------------------------
// snapshot.ts — routed tree snapshot model and parser
// ---------------------------------------------------------------------------

/// One semantic entity node in preorder.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum CordisTreeNode {
    /// One Context entity in a Cordis tree snapshot.
    #[serde(rename = "context")]
    Context {
        #[serde(rename = "objectHandle")]
        object_handle: String,
        children: Vec<CordisTreeNode>,
    },
    /// One Fiber entity in a Cordis tree snapshot.
    #[serde(rename = "fiber")]
    Fiber {
        #[serde(rename = "objectHandle")]
        object_handle: String,
        uid: u64,
        children: Vec<CordisTreeNode>,
    },
}

impl CordisTreeNode {
    /// Object handle retained for this node.
    pub fn object_handle(&self) -> &str {
        match self {
            CordisTreeNode::Context { object_handle, .. } => object_handle,
            CordisTreeNode::Fiber { object_handle, .. } => object_handle,
        }
    }

    /// Node children; a Fiber always owns exactly one Context child.
    pub fn children(&self) -> &[CordisTreeNode] {
        match self {
            CordisTreeNode::Context { children, .. } => children,
            CordisTreeNode::Fiber { children, .. } => children,
        }
    }
}

/// Immutable, serializable state of one realm's reachable Cordis tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisTreeSnapshot {
    pub schema_version: u32,
    pub revision: u64,
    pub object_registry_id: String,
    pub root: CordisTreeNode,
    pub truncated: bool,
}

struct SnapshotParseState {
    count: u64,
    handles: HashSet<String>,
    fiber_uids: HashSet<u64>,
}

fn safe_positive_integer(value: &Value) -> Option<u64> {
    let number = value.as_u64()?;
    if number >= 1 && number <= 9_007_199_254_740_991 {
        Some(number)
    } else {
        None
    }
}

fn parse_snapshot_node(
    value: &Value,
    state: &mut SnapshotParseState,
    max_nodes: u64,
    depth: u32,
) -> InspectorResult<CordisTreeNode> {
    if depth > CORDIS_TREE_MAX_DEPTH {
        return Err(err(
            "inspector protocol: Cordis tree exceeds the depth limit",
        ));
    }
    state.count += 1;
    if state.count > max_nodes {
        return Err(err(format!(
            "inspector protocol: Cordis tree exceeds {max_nodes} nodes"
        )));
    }
    let Some(kind) = value.get("kind").and_then(Value::as_str) else {
        return Err(err(
            "inspector protocol: Cordis tree node must have a known kind",
        ));
    };
    if kind != "context" && kind != "fiber" {
        return Err(err(
            "inspector protocol: Cordis tree node must have a known kind",
        ));
    }
    let object_handle = wire_id(
        value.get("objectHandle").unwrap_or(&Value::Null),
        "objectHandle",
    )?;
    if state.handles.contains(&object_handle) {
        return Err(err(
            "inspector protocol: Cordis tree repeats an object handle",
        ));
    }
    state.handles.insert(object_handle.clone());
    let Some(children) = value.get("children").and_then(Value::as_array) else {
        return Err(err(
            "inspector protocol: Cordis tree node children must be an array",
        ));
    };
    if kind == "context" {
        let record = value
            .as_object()
            .ok_or_else(|| err("inspector protocol: Cordis tree node must have a known kind"))?;
        exact_keys(
            record,
            &["kind", "objectHandle", "children"],
            "Context tree node",
        )?;
        let mut parsed = Vec::with_capacity(children.len());
        for child in children {
            parsed.push(parse_snapshot_node(child, state, max_nodes, depth + 1)?);
        }
        return Ok(CordisTreeNode::Context {
            object_handle,
            children: parsed,
        });
    }
    let record = value
        .as_object()
        .ok_or_else(|| err("inspector protocol: Cordis tree node must have a known kind"))?;
    exact_keys(
        record,
        &["kind", "objectHandle", "uid", "children"],
        "Fiber tree node",
    )?;
    let uid = safe_positive_integer(value.get("uid").unwrap_or(&Value::Null)).ok_or_else(|| {
        err("inspector protocol: Cordis Fiber uid must be a positive safe integer")
    })?;
    if state.fiber_uids.contains(&uid) {
        return Err(err("inspector protocol: Cordis tree repeats a Fiber uid"));
    }
    state.fiber_uids.insert(uid);
    if children.len() != 1 {
        return Err(err(
            "inspector protocol: Cordis Fiber must own exactly one Context",
        ));
    }
    let context = parse_snapshot_node(&children[0], state, max_nodes, depth + 1)?;
    if !matches!(context, CordisTreeNode::Context { .. }) {
        return Err(err(
            "inspector protocol: Cordis Fiber child must be a Context",
        ));
    }
    Ok(CordisTreeNode::Fiber {
        object_handle,
        uid,
        children: vec![context],
    })
}

/// Decode and validate one complete Cordis tree replacement
/// (`parseCordisTreeSnapshot`).
pub fn parse_cordis_tree_snapshot(
    value: &Value,
    max_nodes: u64,
) -> InspectorResult<CordisTreeSnapshot> {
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
    let schema_ok = record.get("schemaVersion").and_then(Value::as_u64) == Some(0);
    let revision = record.get("revision").and_then(Value::as_u64);
    let truncated = record.get("truncated").and_then(Value::as_bool);
    let (Some(revision), Some(truncated)) = (revision, truncated) else {
        return Err(err("inspector protocol: invalid Cordis tree header"));
    };
    if !schema_ok || revision < 1 {
        return Err(err("inspector protocol: invalid Cordis tree header"));
    }
    let mut state = SnapshotParseState {
        count: 0,
        handles: HashSet::new(),
        fiber_uids: HashSet::new(),
    };
    let root = parse_snapshot_node(
        record.get("root").unwrap_or(&Value::Null),
        &mut state,
        max_nodes,
        0,
    )?;
    if !matches!(root, CordisTreeNode::Context { .. }) {
        return Err(err(
            "inspector protocol: Cordis tree root must be a Context",
        ));
    }
    Ok(CordisTreeSnapshot {
        schema_version: CORDIS_TREE_SCHEMA_VERSION,
        revision,
        object_registry_id: wire_id(
            record.get("objectRegistryId").unwrap_or(&Value::Null),
            "objectRegistryId",
        )?,
        root,
        truncated,
    })
}

// ---------------------------------------------------------------------------
// model.ts — consumer-neutral runtime tree
// ---------------------------------------------------------------------------

/// Execution environment represented by one consumer-visible Cordis runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CordisRuntimeSourceKind {
    #[serde(rename = "host")]
    Host,
    #[serde(rename = "client")]
    Client,
}

impl CordisRuntimeSourceKind {
    fn as_str(&self) -> &'static str {
        match self {
            CordisRuntimeSourceKind::Host => "host",
            CordisRuntimeSourceKind::Client => "client",
        }
    }
}

/// Availability of the realm represented by a retained tree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state")]
pub enum CordisRuntimeConnection {
    #[serde(rename = "connected")]
    Connected,
    #[serde(rename = "disconnected")]
    Disconnected { reason: String },
}

/// Consumer-visible identity of one Cordis realm.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisRuntimeSource {
    pub source_id: String,
    pub kind: CordisRuntimeSourceKind,
    pub label: String,
}

/// One semantic Cordis runtime node.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum CordisRuntimeNode {
    /// One Context in a consumer-neutral Cordis tree.
    #[serde(rename = "context")]
    Context { children: Vec<CordisRuntimeNode> },
    /// One Fiber and its owned Context in a consumer-neutral Cordis tree.
    #[serde(rename = "fiber")]
    Fiber {
        uid: u64,
        children: Vec<CordisRuntimeNode>,
    },
}

/// Latest retained topology and availability of one Cordis realm.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisRuntimeRealm {
    pub source: CordisRuntimeSource,
    pub connection: CordisRuntimeConnection,
    pub revision: u64,
    pub truncated: bool,
    pub root: CordisRuntimeNode,
}

/// Latest Host and Client Cordis topology without routing or CDP identifiers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisRuntimeTree {
    pub schema_version: u32,
    pub host: Option<CordisRuntimeRealm>,
    pub clients: Vec<CordisRuntimeRealm>,
}

/// Project an inspected source id into the consumer-visible Cordis identity
/// namespace (`cordisRuntimeSourceId`).
pub fn cordis_runtime_source_id(value: &str) -> InspectorResult<String> {
    inspector_id(value, "sourceId")
}

fn parse_connection(value: &Value) -> InspectorResult<CordisRuntimeConnection> {
    if !is_plain_object(value) {
        return Err(err(
            "inspector protocol: Cordis runtime connection must be an object",
        ));
    }
    let record = value.as_object().expect("checked is_plain_object");
    let state = value.get("state").and_then(Value::as_str);
    if state == Some("connected") {
        exact_keys(record, &["state"], "connected Cordis runtime connection")?;
        return Ok(CordisRuntimeConnection::Connected);
    }
    if state == Some("disconnected") {
        if let Some(reason) = value.get("reason").and_then(Value::as_str) {
            exact_keys(
                record,
                &["state", "reason"],
                "disconnected Cordis runtime connection",
            )?;
            return Ok(CordisRuntimeConnection::Disconnected {
                reason: reason.to_owned(),
            });
        }
    }
    Err(err("inspector protocol: invalid Cordis runtime connection"))
}

struct RuntimeParseState {
    fiber_uids: HashSet<u64>,
}

fn parse_runtime_node(
    value: &Value,
    state: &mut RuntimeParseState,
    depth: u32,
) -> InspectorResult<CordisRuntimeNode> {
    if depth > CORDIS_TREE_MAX_DEPTH {
        return Err(err(
            "inspector protocol: Cordis runtime tree exceeds the depth limit",
        ));
    }
    let kind = value.get("kind").and_then(Value::as_str);
    if !is_plain_object(value) || (kind != Some("context") && kind != Some("fiber")) {
        return Err(err(
            "inspector protocol: Cordis runtime node must have a known kind",
        ));
    }
    let is_fiber = kind == Some("fiber");
    let keys: &[&str] = if is_fiber {
        &["kind", "uid", "children"]
    } else {
        &["kind", "children"]
    };
    let record = exact_object(value, keys, "Cordis runtime node")?;
    let Some(children) = record.get("children").and_then(Value::as_array) else {
        return Err(err(
            "inspector protocol: Cordis runtime node children must be an array",
        ));
    };
    if !is_fiber {
        let mut parsed = Vec::with_capacity(children.len());
        for child in children {
            parsed.push(parse_runtime_node(child, state, depth + 1)?);
        }
        return Ok(CordisRuntimeNode::Context { children: parsed });
    }
    let uid = safe_positive_integer(record.get("uid").unwrap_or(&Value::Null));
    let Some(uid) = uid else {
        return Err(err("inspector protocol: invalid Cordis runtime Fiber"));
    };
    if children.len() != 1 {
        return Err(err("inspector protocol: invalid Cordis runtime Fiber"));
    }
    if state.fiber_uids.contains(&uid) {
        return Err(err(
            "inspector protocol: Cordis runtime tree repeats a Fiber uid",
        ));
    }
    state.fiber_uids.insert(uid);
    let context = parse_runtime_node(&children[0], state, depth + 1)?;
    if !matches!(context, CordisRuntimeNode::Context { .. }) {
        return Err(err(
            "inspector protocol: Cordis runtime Fiber child must be a Context",
        ));
    }
    Ok(CordisRuntimeNode::Fiber {
        uid,
        children: vec![context],
    })
}

fn parse_runtime_realm(
    value: &Value,
    kind: CordisRuntimeSourceKind,
) -> InspectorResult<CordisRuntimeRealm> {
    let record = exact_object(
        value,
        &["source", "connection", "revision", "truncated", "root"],
        "Cordis runtime realm",
    )?;
    let source = exact_object(
        record.get("source").unwrap_or(&Value::Null),
        &["sourceId", "kind", "label"],
        "Cordis runtime source",
    )?;
    let source_kind = source.get("kind").and_then(Value::as_str);
    let label = source.get("label").and_then(Value::as_str);
    let label_valid = label.is_some_and(|text| !text.is_empty() && text.len() <= 256);
    if source_kind != Some(kind.as_str()) || !label_valid {
        return Err(err(format!(
            "inspector protocol: invalid {} Cordis runtime source",
            kind.as_str()
        )));
    }
    let revision = record.get("revision").and_then(Value::as_u64);
    let truncated = record.get("truncated").and_then(Value::as_bool);
    let valid_header = matches!(revision, Some(number) if number >= 1) && truncated.is_some();
    if !valid_header {
        return Err(err(
            "inspector protocol: invalid Cordis runtime realm header",
        ));
    }
    let mut state = RuntimeParseState {
        fiber_uids: HashSet::new(),
    };
    let root = parse_runtime_node(record.get("root").unwrap_or(&Value::Null), &mut state, 0)?;
    if !matches!(root, CordisRuntimeNode::Context { .. }) {
        return Err(err(
            "inspector protocol: Cordis runtime root must be a Context",
        ));
    }
    Ok(CordisRuntimeRealm {
        source: CordisRuntimeSource {
            source_id: wire_id(source.get("sourceId").unwrap_or(&Value::Null), "sourceId")?,
            kind,
            label: label.expect("validated above").to_owned(),
        },
        connection: parse_connection(record.get("connection").unwrap_or(&Value::Null))?,
        revision: revision.expect("validated above"),
        truncated: truncated.expect("validated above"),
        root,
    })
}

/// Decode a consumer-neutral tree received across an Inspector transport
/// (`parseCordisRuntimeTree`).
pub fn parse_cordis_runtime_tree(value: &Value) -> InspectorResult<CordisRuntimeTree> {
    let record = exact_object(
        value,
        &["schemaVersion", "host", "clients"],
        "Cordis runtime tree",
    )?;
    let schema_ok = record.get("schemaVersion").and_then(Value::as_u64)
        == Some(u64::from(CORDIS_RUNTIME_TREE_SCHEMA_VERSION));
    let clients_value = record.get("clients").and_then(Value::as_array);
    if !schema_ok || clients_value.is_none() {
        return Err(err("inspector protocol: invalid Cordis runtime tree"));
    }
    // A missing `host` key reads as `undefined` in the oracle, which fails
    // object validation inside parseRealm; only an explicit null means absent.
    let host = match record.get("host") {
        Some(Value::Null) => None,
        Some(host_value) => Some(parse_runtime_realm(
            host_value,
            CordisRuntimeSourceKind::Host,
        )?),
        None => {
            return Err(err(
                "inspector protocol: Cordis runtime realm must be an object",
            ));
        }
    };
    let mut clients = Vec::new();
    for client in clients_value.expect("checked above") {
        clients.push(parse_runtime_realm(
            client,
            CordisRuntimeSourceKind::Client,
        )?);
    }
    let mut source_ids = HashSet::new();
    let realms: Vec<&CordisRuntimeRealm> = host.iter().chain(clients.iter()).collect();
    for realm in &realms {
        if !source_ids.insert(realm.source.source_id.clone()) {
            return Err(err(
                "inspector protocol: Cordis runtime tree repeats a sourceId",
            ));
        }
    }
    Ok(CordisRuntimeTree {
        schema_version: CORDIS_RUNTIME_TREE_SCHEMA_VERSION,
        host,
        clients,
    })
}

// ---------------------------------------------------------------------------
// projector.ts — routed snapshot to consumer-neutral tree projection
// ---------------------------------------------------------------------------

/// Whether a retained routed snapshot still has a live source generation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CordisTreeSourceConnection {
    Connected,
    Disconnected { reason: String },
}

/// One source generation and its latest routed Cordis snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CordisTreeSource {
    pub source_id: String,
    pub kind: CordisRuntimeSourceKind,
    pub label: String,
}

/// One source generation paired with its latest routed Cordis snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CordisTreeSourceSnapshot {
    pub source: CordisTreeSource,
    pub snapshot: CordisTreeSnapshot,
    pub connection: CordisTreeSourceConnection,
}

/// Routed Host and Client snapshots before consumer-neutral projection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CordisInspectionTree {
    pub host: Option<CordisTreeSourceSnapshot>,
    pub clients: Vec<CordisTreeSourceSnapshot>,
}

fn project_context(children: &[CordisTreeNode]) -> CordisRuntimeNode {
    CordisRuntimeNode::Context {
        children: children.iter().map(project_node).collect(),
    }
}

fn project_node(node: &CordisTreeNode) -> CordisRuntimeNode {
    match node {
        CordisTreeNode::Context { children, .. } => project_context(children),
        CordisTreeNode::Fiber { uid, children, .. } => CordisRuntimeNode::Fiber {
            uid: *uid,
            children: vec![project_context(children[0].children())],
        },
    }
}

fn project_realm(realm: &CordisTreeSourceSnapshot) -> InspectorResult<CordisRuntimeRealm> {
    let connection = match &realm.connection {
        CordisTreeSourceConnection::Connected => CordisRuntimeConnection::Connected,
        CordisTreeSourceConnection::Disconnected { reason } => {
            CordisRuntimeConnection::Disconnected {
                reason: reason.clone(),
            }
        }
    };
    let root_children = match &realm.snapshot.root {
        CordisTreeNode::Context { children, .. } => children.clone(),
        // The snapshot root is validated as a Context at parse time.
        CordisTreeNode::Fiber { .. } => {
            return Err(err(
                "inspector protocol: Cordis tree root must be a Context",
            ));
        }
    };
    let root = CordisRuntimeNode::Context {
        children: root_children.iter().map(project_node).collect(),
    };
    Ok(CordisRuntimeRealm {
        source: CordisRuntimeSource {
            source_id: cordis_runtime_source_id(&realm.source.source_id)?,
            kind: realm.source.kind,
            label: realm.source.label.clone(),
        },
        connection,
        revision: realm.snapshot.revision,
        truncated: realm.snapshot.truncated,
        root,
    })
}

/// Strip transport and live-object routing fields from retained Cordis
/// snapshots (`projectCordisRuntimeTree`).
pub fn project_cordis_runtime_tree(
    tree: &CordisInspectionTree,
) -> InspectorResult<CordisRuntimeTree> {
    let host = match &tree.host {
        Some(realm) => Some(project_realm(realm)?),
        None => None,
    };
    let mut clients = Vec::with_capacity(tree.clients.len());
    for realm in &tree.clients {
        clients.push(project_realm(realm)?);
    }
    Ok(CordisRuntimeTree {
        schema_version: CORDIS_RUNTIME_TREE_SCHEMA_VERSION,
        host,
        clients,
    })
}

// ---------------------------------------------------------------------------
// reader.ts — shared tree reader seam
// ---------------------------------------------------------------------------

/// Read-only access to the latest committed consumer-neutral Cordis tree.
///
/// The TypeScript reader is asynchronous because the tree crosses worker
/// boundaries; native implementations serve the same contract through this
/// trait so query and CDP adapters stay carrier-independent.
pub trait CordisRuntimeTreeReader: Send + Sync {
    /// Read the latest committed snapshot without activating CDP domains.
    fn get_tree(&self) -> InspectorResult<CordisRuntimeTree>;
}

/// Create a reader around a local committed-tree projection
/// (`createCordisRuntimeTreeReader`).
pub struct LocalCordisRuntimeTreeReader<F> {
    read: F,
}

impl<F> LocalCordisRuntimeTreeReader<F> {
    /// Wrap one synchronous latest-tree read.
    pub fn new(read: F) -> Self {
        Self { read }
    }
}

impl<F> CordisRuntimeTreeReader for LocalCordisRuntimeTreeReader<F>
where
    F: Fn() -> InspectorResult<CordisRuntimeTree> + Send + Sync,
{
    fn get_tree(&self) -> InspectorResult<CordisRuntimeTree> {
        (self.read)()
    }
}

/// Create a reader around a local committed-tree projection
/// (`createCordisRuntimeTreeReader`).
pub fn create_cordis_runtime_tree_reader<F>(read: F) -> LocalCordisRuntimeTreeReader<F>
where
    F: Fn() -> InspectorResult<CordisRuntimeTree> + Send + Sync,
{
    LocalCordisRuntimeTreeReader::new(read)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn valid_snapshot() -> Value {
        json!({
            "schemaVersion": 0,
            "revision": 1,
            "objectRegistryId": "registry",
            "truncated": false,
            "root": {
                "kind": "context",
                "objectHandle": "h0",
                "children": [
                    {
                        "kind": "fiber",
                        "objectHandle": "h1",
                        "uid": 7,
                        "children": [
                            { "kind": "context", "objectHandle": "h2", "children": [] }
                        ]
                    }
                ]
            }
        })
    }

    #[test]
    fn parse_object_reference() {
        let value = json!({ "registryId": "r", "handle": "h" });
        let reference = parse_inspector_object_reference(&value).unwrap();
        assert_eq!(reference.registry_id, "r");
        assert_eq!(reference.handle, "h");
        assert!(parse_inspector_object_reference(&json!({ "registryId": "r" })).is_err());
        assert!(
            parse_inspector_object_reference(&json!({ "registryId": "r", "handle": "h", "x": 1 }))
                .is_err()
        );
    }

    #[test]
    fn parse_snapshot_round_trip() {
        let snapshot = parse_cordis_tree_snapshot(&valid_snapshot(), 100).unwrap();
        assert_eq!(snapshot.revision, 1);
        assert_eq!(snapshot.object_registry_id, "registry");
        match &snapshot.root {
            CordisTreeNode::Context { children, .. } => {
                assert_eq!(children.len(), 1);
                match &children[0] {
                    CordisTreeNode::Fiber { uid, children, .. } => {
                        assert_eq!(*uid, 7);
                        assert_eq!(children.len(), 1);
                    }
                    _ => panic!("expected fiber"),
                }
            }
            _ => panic!("expected context"),
        }
    }

    #[test]
    fn parse_snapshot_repeats_rejected() {
        let mut snapshot = valid_snapshot();
        snapshot["root"]["children"][0]["objectHandle"] = json!("h0");
        let error = parse_cordis_tree_snapshot(&snapshot, 100).unwrap_err();
        assert_eq!(
            error.0,
            "inspector protocol: Cordis tree repeats an object handle"
        );
    }

    #[test]
    fn parse_snapshot_enforces_node_limit() {
        let error = parse_cordis_tree_snapshot(&valid_snapshot(), 2).unwrap_err();
        assert_eq!(error.0, "inspector protocol: Cordis tree exceeds 2 nodes");
    }

    #[test]
    fn parse_snapshot_rejects_fiber_root_and_bad_uid() {
        let mut fiber_root = valid_snapshot();
        fiber_root["root"] = fiber_root["root"]["children"][0].clone();
        assert!(parse_cordis_tree_snapshot(&fiber_root, 100).is_err());

        let mut bad_uid = valid_snapshot();
        bad_uid["root"]["children"][0]["uid"] = json!(0);
        let error = parse_cordis_tree_snapshot(&bad_uid, 100).unwrap_err();
        assert_eq!(
            error.0,
            "inspector protocol: Cordis Fiber uid must be a positive safe integer"
        );
    }

    fn inspection_tree() -> CordisInspectionTree {
        let snapshot = parse_cordis_tree_snapshot(&valid_snapshot(), 100).unwrap();
        CordisInspectionTree {
            host: Some(CordisTreeSourceSnapshot {
                source: CordisTreeSource {
                    source_id: "host-runtime".into(),
                    kind: CordisRuntimeSourceKind::Host,
                    label: "Host".into(),
                },
                snapshot,
                connection: CordisTreeSourceConnection::Connected,
            }),
            clients: vec![],
        }
    }

    #[test]
    fn projection_strips_routing_fields() {
        let tree = project_cordis_runtime_tree(&inspection_tree()).unwrap();
        assert_eq!(tree.schema_version, 0);
        let host = tree.host.expect("host realm");
        assert_eq!(host.source.source_id, "host-runtime");
        assert_eq!(host.connection, CordisRuntimeConnection::Connected);
        assert_eq!(host.revision, 1);
        match &host.root {
            CordisRuntimeNode::Context { children } => {
                assert_eq!(children.len(), 1);
                match &children[0] {
                    CordisRuntimeNode::Fiber { uid, children } => {
                        assert_eq!(*uid, 7);
                        assert!(matches!(children[0], CordisRuntimeNode::Context { .. }));
                    }
                    _ => panic!("expected fiber"),
                }
            }
            _ => panic!("expected context"),
        }
        // Projected wire format carries no objectHandle fields.
        let wire = serde_json::to_value(&tree).unwrap();
        assert!(!wire.to_string().contains("objectHandle"));
    }

    #[test]
    fn runtime_tree_parser_accepts_projection() {
        let tree = project_cordis_runtime_tree(&inspection_tree()).unwrap();
        let wire = serde_json::to_value(&tree).unwrap();
        let parsed = parse_cordis_runtime_tree(&wire).unwrap();
        assert_eq!(parsed, tree);
    }

    #[test]
    fn runtime_tree_parser_rejects_duplicate_sources() {
        let mut tree = project_cordis_runtime_tree(&inspection_tree()).unwrap();
        let mut client = tree.host.clone().unwrap();
        client.source.kind = CordisRuntimeSourceKind::Client;
        tree.clients.push(client);
        let wire = serde_json::to_value(&tree).unwrap();
        let error = parse_cordis_runtime_tree(&wire).unwrap_err();
        assert_eq!(
            error.0,
            "inspector protocol: Cordis runtime tree repeats a sourceId"
        );
    }

    #[test]
    fn reader_returns_latest_tree() {
        let tree = project_cordis_runtime_tree(&inspection_tree()).unwrap();
        let reader = create_cordis_runtime_tree_reader(move || Ok(tree.clone()));
        assert!(reader.get_tree().unwrap().host.is_some());
    }
}
