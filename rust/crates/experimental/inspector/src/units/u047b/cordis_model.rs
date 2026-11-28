//! Consumer-neutral Cordis runtime tree validation.
//!
//! The data types themselves are shared with the snapshot projector in `u046a`; this
//! module is the exact untrusted-transport parser from `shared/cordis/model.ts`.

use dsh_prelude::serde_json::Value;
use std::collections::HashSet;

use crate::units::u046a::cordis::{
    CORDIS_RUNTIME_TREE_SCHEMA_VERSION, CORDIS_TREE_MAX_DEPTH, CordisRuntimeConnection,
    CordisRuntimeNode, CordisRuntimeRealm, CordisRuntimeSource, CordisRuntimeSourceKind,
    CordisRuntimeTree,
};
use crate::units::u046a::ids::CordisRuntimeSourceId;
use crate::units::u046a::validation::{ProtocolResult, exact_keys, exact_object, positive_natural};

/// Decode a consumer-neutral tree received across an Inspector transport.
pub fn parse_cordis_runtime_tree(value: &Value) -> ProtocolResult<CordisRuntimeTree> {
    let record = exact_object(
        value,
        &["schemaVersion", "host", "clients"],
        "Cordis runtime tree",
    )?;
    if record.get("schemaVersion").and_then(Value::as_u64)
        != Some(CORDIS_RUNTIME_TREE_SCHEMA_VERSION)
        || !record.get("clients").is_some_and(Value::is_array)
    {
        return Err("inspector protocol: invalid Cordis runtime tree".to_owned());
    }
    let host = match record.get("host") {
        Some(Value::Null) => None,
        value => Some(parse_realm(
            value.unwrap_or(&Value::Null),
            CordisRuntimeSourceKind::Host,
        )?),
    };
    let clients_value = record
        .get("clients")
        .and_then(Value::as_array)
        .expect("clients array checked above");
    let mut clients = Vec::with_capacity(clients_value.len());
    for client in clients_value {
        clients.push(parse_realm(client, CordisRuntimeSourceKind::Client)?);
    }
    let mut source_ids = HashSet::new();
    for realm in host.iter().chain(clients.iter()) {
        if !source_ids.insert(realm.source.source_id.clone()) {
            return Err("inspector protocol: Cordis runtime tree repeats a sourceId".to_owned());
        }
    }
    Ok(CordisRuntimeTree {
        schema_version: CORDIS_RUNTIME_TREE_SCHEMA_VERSION,
        host,
        clients,
    })
}

fn parse_realm(value: &Value, kind: CordisRuntimeSourceKind) -> ProtocolResult<CordisRuntimeRealm> {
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
    let expected_kind = match kind {
        CordisRuntimeSourceKind::Host => "host",
        CordisRuntimeSourceKind::Client => "client",
    };
    let label = source.get("label").and_then(Value::as_str);
    if source.get("kind").and_then(Value::as_str) != Some(expected_kind)
        || label.is_none_or(|label| label.is_empty() || label.encode_utf16().count() > 256)
    {
        return Err(format!(
            "inspector protocol: invalid {expected_kind} Cordis runtime source"
        ));
    }
    let revision = record
        .get("revision")
        .and_then(Value::as_u64)
        .filter(|revision| *revision <= 9_007_199_254_740_991);
    if revision.is_none_or(|revision| revision < 1)
        || !record.get("truncated").is_some_and(Value::is_boolean)
    {
        return Err("inspector protocol: invalid Cordis runtime realm header".to_owned());
    }
    let root = parse_node(
        record.get("root").unwrap_or(&Value::Null),
        &mut HashSet::new(),
        0,
    )?;
    if !matches!(root, CordisRuntimeNode::Context { .. }) {
        return Err("inspector protocol: Cordis runtime root must be a Context".to_owned());
    }
    let source_id = source
        .get("sourceId")
        .and_then(Value::as_str)
        .ok_or_else(|| "inspector protocol: sourceId must be a string".to_owned())?;
    Ok(CordisRuntimeRealm {
        source: CordisRuntimeSource {
            source_id: CordisRuntimeSourceId::new(source_id)?,
            kind,
            label: label.unwrap_or_default().to_owned(),
        },
        connection: parse_connection(record.get("connection").unwrap_or(&Value::Null))?,
        revision: positive_natural(revision.unwrap_or_default(), "revision")?,
        truncated: record
            .get("truncated")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        root,
    })
}

/// Project an inspected source id into the consumer-visible Cordis identity namespace.
pub fn cordis_runtime_source_id(value: &str) -> ProtocolResult<CordisRuntimeSourceId> {
    CordisRuntimeSourceId::new(value)
}

fn parse_connection(value: &Value) -> ProtocolResult<CordisRuntimeConnection> {
    let Some(object) = value.as_object() else {
        return Err("inspector protocol: Cordis runtime connection must be an object".to_owned());
    };
    if object.get("state").and_then(Value::as_str) == Some("connected") {
        exact_keys(object, &["state"], "connected Cordis runtime connection")?;
        return Ok(CordisRuntimeConnection::Connected);
    }
    if object.get("state").and_then(Value::as_str) == Some("disconnected")
        && object.get("reason").is_some_and(Value::is_string)
    {
        exact_keys(
            object,
            &["state", "reason"],
            "disconnected Cordis runtime connection",
        )?;
        return Ok(CordisRuntimeConnection::Disconnected {
            reason: object
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        });
    }
    Err("inspector protocol: invalid Cordis runtime connection".to_owned())
}

fn parse_node(
    value: &Value,
    fiber_uids: &mut HashSet<u64>,
    depth: usize,
) -> ProtocolResult<CordisRuntimeNode> {
    if depth > CORDIS_TREE_MAX_DEPTH {
        return Err("inspector protocol: Cordis runtime tree exceeds the depth limit".to_owned());
    }
    let kind = value.get("kind").and_then(Value::as_str);
    if kind != Some("context") && kind != Some("fiber") {
        return Err("inspector protocol: Cordis runtime node must have a known kind".to_owned());
    }
    let object = value.as_object().expect("kind field implies object");
    exact_keys(
        object,
        if kind == Some("fiber") {
            &["kind", "uid", "children"]
        } else {
            &["kind", "children"]
        },
        "Cordis runtime node",
    )?;
    let children = object
        .get("children")
        .and_then(Value::as_array)
        .ok_or_else(|| {
            "inspector protocol: Cordis runtime node children must be an array".to_owned()
        })?;
    if kind == Some("context") {
        let mut parsed = Vec::with_capacity(children.len());
        for child in children {
            parsed.push(parse_node(child, fiber_uids, depth + 1)?);
        }
        return Ok(CordisRuntimeNode::Context { children: parsed });
    }
    let uid = object
        .get("uid")
        .and_then(Value::as_u64)
        .filter(|uid| *uid <= 9_007_199_254_740_991);
    if uid.is_none_or(|uid| uid < 1) || children.len() != 1 {
        return Err("inspector protocol: invalid Cordis runtime Fiber".to_owned());
    }
    let uid = uid.unwrap_or_default();
    if !fiber_uids.insert(uid) {
        return Err("inspector protocol: Cordis runtime tree repeats a Fiber uid".to_owned());
    }
    let context = parse_node(&children[0], fiber_uids, depth + 1)?;
    if !matches!(context, CordisRuntimeNode::Context { .. }) {
        return Err("inspector protocol: Cordis runtime Fiber child must be a Context".to_owned());
    }
    Ok(CordisRuntimeNode::Fiber {
        uid,
        children: vec![context],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn realm(source_id: &str, kind: &str) -> Value {
        json!({
            "source": {"sourceId": source_id, "kind": kind, "label": source_id},
            "connection": {"state": "connected"},
            "revision": 1,
            "truncated": false,
            "root": {"kind": "context", "children": [
                {"kind": "fiber", "uid": 1, "children": [{"kind": "context", "children": []}]}
            ]}
        })
    }

    #[test]
    fn parses_runtime_tree_and_rejects_duplicate_sources() {
        let value = json!({
            "schemaVersion": 0,
            "host": realm("host-1", "host"),
            "clients": [realm("client-1", "client")]
        });
        let parsed = parse_cordis_runtime_tree(&value).expect("valid tree");
        assert_eq!(parsed.clients.len(), 1);

        let duplicate = json!({
            "schemaVersion": 0,
            "host": realm("same", "host"),
            "clients": [realm("same", "client")]
        });
        assert!(
            parse_cordis_runtime_tree(&duplicate)
                .expect_err("duplicate")
                .contains("repeats a sourceId")
        );
    }

    #[test]
    fn enforces_fiber_shape_and_depth() {
        let mut deep = json!({"kind": "context", "children": []});
        for _ in 0..258 {
            deep = json!({"kind": "context", "children": [deep]});
        }
        let value = json!({
            "schemaVersion": 0,
            "host": {
                "source": {"sourceId": "host", "kind": "host", "label": "host"},
                "connection": {"state": "connected"},
                "revision": 1,
                "truncated": false,
                "root": deep
            },
            "clients": []
        });
        assert!(
            parse_cordis_runtime_tree(&value)
                .expect_err("too deep")
                .contains("depth limit")
        );
    }
    #[test]
    fn rejects_ecmascript_unsafe_integers() {
        let mut unsafe_revision = json!({
            "schemaVersion": 0,
            "host": realm("host-1", "host"),
            "clients": []
        });
        unsafe_revision["host"]["revision"] = json!(9_007_199_254_740_992_u64);
        assert!(
            parse_cordis_runtime_tree(&unsafe_revision)
                .expect_err("unsafe revision")
                .contains("invalid Cordis runtime realm header")
        );

        let mut unsafe_uid = json!({
            "schemaVersion": 0,
            "host": realm("host-1", "host"),
            "clients": []
        });
        unsafe_uid["host"]["root"]["children"][0]["uid"] = json!(9_007_199_254_740_992_u64);
        assert!(
            parse_cordis_runtime_tree(&unsafe_uid)
                .expect_err("unsafe uid")
                .contains("invalid Cordis runtime Fiber")
        );
    }
}
