//! OpenTelemetry OTLP span encoding for session telemetry.
//!
//! Ported from `packages/session/session-telemetry-otel/src/index.ts`.

use std::collections::BTreeMap;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Value, json};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct OtelExporterConfig {
    pub endpoint: String,
    pub service_name: String,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
}

impl Default for OtelExporterConfig {
    fn default() -> Self {
        Self {
            endpoint: "http://127.0.0.1:4318/v1/traces".into(),
            service_name: "deepseek-harness".into(),
            headers: BTreeMap::new(),
        }
    }
}

/// Convert a session span into an OTLP/JSON span object.
pub fn encode_otlp_span(
    trace_id: &str,
    span_id: &str,
    parent_span_id: Option<&str>,
    name: &str,
    start_ms: i64,
    end_ms: i64,
    attrs: &BTreeMap<String, String>,
    is_error: bool,
) -> Value {
    let otlp_attrs: Vec<Value> = attrs
        .iter()
        .map(|(k, v)| json!({ "key": k, "value": { "stringValue": v } }))
        .collect();
    json!({
        "traceId": trace_id,
        "spanId": span_id,
        "parentSpanId": parent_span_id.unwrap_or(""),
        "name": name,
        "startTimeUnixNano": (start_ms.max(0) as u128 * 1_000_000).to_string(),
        "endTimeUnixNano": (end_ms.max(0) as u128 * 1_000_000).to_string(),
        "attributes": otlp_attrs,
        "status": { "code": if is_error { 2 } else { 1 } }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_otlp_json_span_with_nanos() {
        let mut attrs = BTreeMap::new();
        attrs.insert("session.id".into(), "s1".into());
        let span = encode_otlp_span("tr", "sp", None, "turn", 10, 20, &attrs, false);
        assert_eq!(span["startTimeUnixNano"], "10000000");
        assert_eq!(span["status"]["code"], 1);
    }
}
