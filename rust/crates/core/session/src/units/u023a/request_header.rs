//! Request-header reconstruction utilities over full `request/header` events.
//!
//! Mirrors `packages/core/session/src/request-header.ts`: canonical snapshots
//! omit empty tools and ineffective adapter defaults, and equality is
//! field-wise over the exact conversation call configuration.

use dsh_core::events::EventEnvelope;
use dsh_prelude::serde_json::{Map, Value};

fn call_config_equals(a: &Value, b: &Value) -> bool {
    for key in [
        "provider",
        "model",
        "reasoningEffort",
        "temperature",
        "maxTokens",
    ] {
        if a.get(key) != b.get(key) {
            return false;
        }
    }
    match (a.get("stop"), b.get("stop")) {
        (None, None) => true,
        (Some(Value::Array(left)), Some(Value::Array(right))) => left == right,
        (None, Some(_)) | (Some(_), None) => false,
        _ => false,
    }
}

/// Normalize a header to canonical form. The input is not mutated.
pub fn canonical_header(header: &Value) -> Value {
    let mut out = Map::new();
    if let Some(config) = header.get("config") {
        out.insert("config".into(), config.clone());
    }
    if let Some(defaults) = header.get("adapterDefaults") {
        let effective = defaults.get("reasoningEffort").and_then(Value::as_bool) == Some(true)
            || defaults.get("maxTokens").and_then(Value::as_bool) == Some(true);
        if effective {
            out.insert("adapterDefaults".into(), defaults.clone());
        }
    }
    if let Some(tools) = header.get("tools").and_then(Value::as_array)
        && !tools.is_empty()
    {
        out.insert("tools".into(), Value::Array(tools.clone()));
    }
    Value::Object(out)
}

/// Field-wise equality over canonical headers. Tool schemas compare in order.
pub fn header_equals(a: &Value, b: &Value) -> bool {
    if !call_config_equals(
        a.get("config").unwrap_or(&Value::Null),
        b.get("config").unwrap_or(&Value::Null),
    ) {
        return false;
    }
    for key in ["reasoningEffort", "maxTokens"] {
        let av = a.get("adapterDefaults").and_then(|v| v.get(key));
        let bv = b.get("adapterDefaults").and_then(|v| v.get(key));
        if av != bv {
            return false;
        }
    }
    let empty = Vec::new();
    let at = a.get("tools").and_then(Value::as_array).unwrap_or(&empty);
    let bt = b.get("tools").and_then(Value::as_array).unwrap_or(&empty);
    at == bt
}

/// Fold header events of a log into the latest canonical header.
pub fn fold_request_header(events: &[EventEnvelope], from: Option<Value>) -> Option<Value> {
    let mut state = from;
    for event in events {
        if event.kind == "request/header"
            && let Some(header) = event.data.get("header")
        {
            state = Some(canonical_header(header));
        }
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::ids::SessionSeq;

    #[test]
    fn canonicalizes_and_folds_headers() {
        let header = dsh_prelude::serde_json::json!({
            "config": { "provider": "deepseek", "model": "chat", "stop": ["END"] },
            "adapterDefaults": { "maxTokens": false },
            "tools": []
        });
        assert_eq!(
            canonical_header(&header),
            dsh_prelude::serde_json::json!({ "config": { "provider": "deepseek", "model": "chat", "stop": ["END"] } })
        );
        assert!(header_equals(
            &canonical_header(&header),
            &canonical_header(&header)
        ));

        let events = vec![EventEnvelope {
            kind: "request/header".into(),
            seq: SessionSeq::try_from(0).unwrap(),
            time: 0,
            data: dsh_prelude::serde_json::json!({ "header": header, "reason": "initial" }),
            surface_op: None,
            source_event_seqs: None,
            ignorable: None,
        }];
        assert!(fold_request_header(&events, None).is_some());
    }
}
