//! Exact decoders for non-CDP Inspector query frames.
//!
//! Port of `shared/bridge/messages/query/codec.ts`. The request direction is owned
//! by u046a (`parse_inspector_query_request_frame`); this module completes the
//! response direction and the shared query/result/outcome decoders.
//!
//! Cross-lane facade: `parse_cordis_runtime_tree` belongs to u047b
//! (`shared/cordis/model.ts`). The strict-shape decoding here uses the serde exactness
//! of u046a's consumer-neutral tree types plus the schema-version invariant; the
//! integrator should unify once u047b lands.

use dsh_prelude::serde_json::{Map, Value};

use crate::units::u046a::cdp::INSPECTOR_PROTOCOL_VERSION;
use crate::units::u046a::cordis::{CORDIS_RUNTIME_TREE_SCHEMA_VERSION, CordisRuntimeTree};
use crate::units::u046a::ids::{
    InspectorQueryRequestId, InspectorSourceGeneration, InspectorSourceId,
};
use crate::units::u046a::protocol::{
    InspectorQuery, InspectorQueryError, InspectorQueryErrorCode, InspectorQueryOutcome,
    InspectorQueryRequestFrame, InspectorQueryResponseFrame, InspectorQueryResult,
};
use crate::units::u046a::validation::{ProtocolResult, exact_keys, exact_object};

/// Correlation fields recoverable before a query body is accepted.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InspectorQueryFrameIdentity {
    pub source_id: InspectorSourceId,
    pub generation: InspectorSourceGeneration,
    pub request_id: InspectorQueryRequestId,
}

fn wire_id_text<'a>(object: &'a Map<String, Value>, key: &str) -> ProtocolResult<&'a str> {
    object
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("inspector protocol: {key} must be a string"))
}

/// Strict consumer-neutral Cordis tree decoding with the schema-version invariant.
pub fn parse_cordis_runtime_tree(value: &Value) -> ProtocolResult<CordisRuntimeTree> {
    let tree: CordisRuntimeTree = dsh_prelude::serde_json::from_value(value.clone())
        .map_err(|error| format!("inspector protocol: invalid Cordis runtime tree: {error}"))?;
    if tree.schema_version != CORDIS_RUNTIME_TREE_SCHEMA_VERSION {
        return Err(
            "inspector protocol: unsupported Cordis runtime tree schema version".to_owned(),
        );
    }
    Ok(tree)
}

/// Test whether a decoded carrier value belongs to the query response protocol.
pub fn is_inspector_query_response_envelope(value: &Value) -> bool {
    value.get("t").and_then(Value::as_str) == Some("query/response")
}

/// Decode one source-to-Worker query request.
pub fn parse_inspector_query_request_frame_exact(
    value: &Value,
) -> ProtocolResult<InspectorQueryRequestFrame> {
    crate::units::u046a::protocol::parse_inspector_query_request_frame(value)
}

/// Decode correlation fields used to reject a malformed request without timing out its caller.
pub fn parse_inspector_query_frame_identity_exact(
    value: &Value,
) -> ProtocolResult<InspectorQueryFrameIdentity> {
    let (source_id, generation, request_id) =
        crate::units::u046a::protocol::parse_inspector_query_frame_identity(value)?;
    Ok(InspectorQueryFrameIdentity {
        source_id,
        generation,
        request_id,
    })
}

/// Decode one Worker-to-source query response.
pub fn parse_inspector_query_response_frame(
    value: &Value,
) -> ProtocolResult<InspectorQueryResponseFrame> {
    let record = exact_object(
        value,
        &["v", "t", "sourceId", "generation", "requestId", "outcome"],
        "query response",
    )?;
    if record.get("v").and_then(Value::as_u64) != Some(INSPECTOR_PROTOCOL_VERSION)
        || record.get("t").and_then(Value::as_str) != Some("query/response")
    {
        return Err("inspector protocol: invalid query response envelope".to_owned());
    }
    let outcome = record
        .get("outcome")
        .ok_or_else(|| "inspector protocol: invalid query outcome".to_owned())?;
    Ok(InspectorQueryResponseFrame {
        v: INSPECTOR_PROTOCOL_VERSION,
        t: "query/response".to_owned(),
        source_id: InspectorSourceId::new(wire_id_text(record, "sourceId")?)?,
        generation: InspectorSourceGeneration::new(wire_id_text(record, "generation")?)?,
        request_id: InspectorQueryRequestId::new(wire_id_text(record, "requestId")?)?,
        outcome: parse_outcome(outcome)?,
    })
}

/// Decode the closed Inspector query operation set.
pub fn parse_query(value: &Value) -> ProtocolResult<InspectorQuery> {
    let record = exact_object(value, &["op"], "Inspector query")?;
    if record.get("op").and_then(Value::as_str) != Some("cordis-tree/get") {
        let op = record.get("op").cloned().unwrap_or(Value::Null);
        return Err(format!("inspector protocol: unknown query operation {op}"));
    }
    Ok(InspectorQuery::CordisTreeGet)
}

/// Decode one successful query result.
pub fn parse_result(value: &Value) -> ProtocolResult<InspectorQueryResult> {
    let object = value
        .as_object()
        .filter(|object| object.get("op").is_some_and(Value::is_string))
        .ok_or_else(|| "inspector protocol: query result must have an op".to_owned())?;
    match object.get("op").and_then(Value::as_str).unwrap_or_default() {
        "cordis-tree/get" => {
            exact_keys(object, &["op", "tree"], "Cordis tree query result")?;
            let tree = object
                .get("tree")
                .ok_or_else(|| "inspector protocol: invalid Cordis runtime tree".to_owned())?;
            Ok(InspectorQueryResult::CordisTreeGet {
                tree: parse_cordis_runtime_tree(tree)?,
            })
        }
        other => Err(format!(
            "inspector protocol: unknown query result {}",
            Value::String(other.to_owned())
        )),
    }
}

/// Decode one settled query outcome.
pub fn parse_outcome(value: &Value) -> ProtocolResult<InspectorQueryOutcome> {
    let object = value
        .as_object()
        .filter(|object| object.get("ok").is_some_and(Value::is_boolean))
        .ok_or_else(|| "inspector protocol: invalid query outcome".to_owned())?;
    if object.get("ok").and_then(Value::as_bool) == Some(true) {
        exact_keys(object, &["ok", "result"], "successful query outcome")?;
        let result = object
            .get("result")
            .ok_or_else(|| "inspector protocol: query result must have an op".to_owned())?;
        return Ok(InspectorQueryOutcome::Ok {
            ok: true,
            result: parse_result(result)?,
        });
    }
    exact_keys(object, &["ok", "error"], "failed query outcome")?;
    let error_value = object
        .get("error")
        .ok_or_else(|| "inspector protocol: invalid query error".to_owned())?;
    let error = exact_object(error_value, &["code", "message"], "query error")?;
    let code = match error.get("code").and_then(Value::as_str) {
        Some("invalid-request") => InspectorQueryErrorCode::InvalidRequest,
        Some("stale-source") => InspectorQueryErrorCode::StaleSource,
        Some("result-too-large") => InspectorQueryErrorCode::ResultTooLarge,
        Some("internal-error") => InspectorQueryErrorCode::InternalError,
        _ => return Err("inspector protocol: invalid query error".to_owned()),
    };
    let Some(message) = error.get("message").and_then(Value::as_str) else {
        return Err("inspector protocol: invalid query error".to_owned());
    };
    Ok(InspectorQueryOutcome::Err {
        ok: false,
        error: InspectorQueryError {
            code,
            message: message.to_owned(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn tree() -> Value {
        json!({
            "schemaVersion": 0,
            "host": null,
            "clients": []
        })
    }

    #[test]
    fn parses_successful_cordis_tree_response() {
        let frame = parse_inspector_query_response_frame(&json!({
            "v": 0,
            "t": "query/response",
            "sourceId": "s",
            "generation": "g",
            "requestId": "r",
            "outcome": {
                "ok": true,
                "result": { "op": "cordis-tree/get", "tree": tree() }
            }
        }))
        .unwrap();
        assert!(matches!(frame.outcome, InspectorQueryOutcome::Ok { .. }));
    }

    #[test]
    fn parses_error_response() {
        let frame = parse_inspector_query_response_frame(&json!({
            "v": 0,
            "t": "query/response",
            "sourceId": "s",
            "generation": "g",
            "requestId": "r",
            "outcome": {
                "ok": false,
                "error": { "code": "stale-source", "message": "source generation closed" }
            }
        }))
        .unwrap();
        let InspectorQueryOutcome::Err { error, .. } = frame.outcome else {
            panic!("expected error outcome");
        };
        assert_eq!(error.code, InspectorQueryErrorCode::StaleSource);
        assert_eq!(error.message, "source generation closed");
    }

    #[test]
    fn rejects_unknown_error_code_and_envelope() {
        assert_eq!(
            parse_outcome(&json!({
                "ok": false,
                "error": { "code": "bogus", "message": "x" }
            }))
            .unwrap_err(),
            "inspector protocol: invalid query error"
        );
        assert_eq!(
            parse_inspector_query_response_frame(&json!({
                "v": 0,
                "t": "query/request",
                "sourceId": "s",
                "generation": "g",
                "requestId": "r",
                "outcome": { "ok": false, "error": { "code": "stale-source", "message": "x" } }
            }))
            .unwrap_err(),
            "inspector protocol: invalid query response envelope"
        );
    }

    #[test]
    fn envelope_probe_matches_response_type_only() {
        assert!(is_inspector_query_response_envelope(
            &json!({ "t": "query/response" })
        ));
        assert!(!is_inspector_query_response_envelope(
            &json!({ "t": "query/request" })
        ));
    }

    #[test]
    fn rejects_wrong_schema_version() {
        let mut value = tree();
        value["schemaVersion"] = json!(1);
        assert_eq!(
            parse_cordis_runtime_tree(&value).unwrap_err(),
            "inspector protocol: unsupported Cordis runtime tree schema version"
        );
    }

    #[test]
    fn parses_query_operation() {
        assert_eq!(
            parse_query(&json!({ "op": "cordis-tree/get" })).unwrap(),
            InspectorQuery::CordisTreeGet
        );
        assert_eq!(
            parse_query(&json!({ "op": "other" })).unwrap_err(),
            "inspector protocol: unknown query operation \"other\""
        );
    }
}
