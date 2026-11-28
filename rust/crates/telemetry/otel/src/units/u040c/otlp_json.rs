//! OTLP JSON logs request serialization (`JsonLogsSerializer` in `@opentelemetry/otlp-transformer`).
//!
//! The output follows the proto3 JSON mapping of `opentelemetry-proto`'s
//! `ExportLogsServiceRequest`: 64-bit integers (including `timeUnixNano`) are
//! decimal strings, enum values are numbers, and empty repeated/message fields
//! follow the JavaScript transformer's explicit-zero conventions
//! (`droppedAttributesCount: 0` is always emitted).

use serde_json::{Map, Value, json};

use crate::units::u040c::types::{
    AttributeValue, Attributes, EventScalar, LogRecord, Scope, millis_to_unix_nanos,
};

fn scalar_to_any_value(scalar: &EventScalar) -> Value {
    match scalar {
        EventScalar::Str(s) => json!({ "stringValue": s }),
        EventScalar::Int(i) => json!({ "intValue": i.to_string() }),
        EventScalar::Double(d) => json!({ "doubleValue": d }),
        EventScalar::Bool(b) => json!({ "boolValue": b }),
    }
}

fn attribute_to_any_value(value: &AttributeValue) -> Value {
    match value {
        AttributeValue::Str(s) => json!({ "stringValue": s }),
        AttributeValue::Int(i) => json!({ "intValue": i.to_string() }),
        AttributeValue::Double(d) => json!({ "doubleValue": d }),
        AttributeValue::Bool(b) => json!({ "boolValue": b }),
        AttributeValue::Array(items) => json!({
            "arrayValue": { "values": items.iter().map(scalar_to_any_value).collect::<Vec<_>>() }
        }),
        AttributeValue::KvList(entries) => json!({
            "kvlistValue": {
                "values": entries.iter().map(|(key, scalar)| json!({
                    "key": key,
                    "value": scalar_to_any_value(scalar),
                })).collect::<Vec<_>>()
            }
        }),
    }
}

fn encode_attributes(attributes: &Attributes) -> Vec<Value> {
    attributes
        .iter()
        .map(|(key, value)| json!({ "key": key, "value": attribute_to_any_value(value) }))
        .collect()
}

fn encode_log_record(record: &LogRecord) -> Value {
    let mut out = Map::new();
    out.insert(
        "timeUnixNano".to_owned(),
        Value::String(millis_to_unix_nanos(record.timestamp_ms).to_string()),
    );
    out.insert(
        "observedTimeUnixNano".to_owned(),
        Value::String(millis_to_unix_nanos(record.observed_timestamp_ms).to_string()),
    );
    out.insert(
        "severityNumber".to_owned(),
        json!(record.severity_number as i32),
    );
    out.insert(
        "severityText".to_owned(),
        Value::String(record.severity_text.clone()),
    );
    out.insert("body".to_owned(), json!({ "stringValue": record.body }));
    out.insert(
        "attributes".to_owned(),
        Value::Array(encode_attributes(&record.attributes)),
    );
    out.insert("droppedAttributesCount".to_owned(), json!(0));
    if let Some(event_name) = &record.event_name {
        out.insert("eventName".to_owned(), Value::String(event_name.clone()));
    }
    Value::Object(out)
}

/// Serialize one export request for `records`, all of which share the channel's
/// resource and instrumentation scope (`serializeRequest` in the JavaScript serializer).
///
/// Records never span resources or scopes inside one channel, so the request is
/// exactly one `resourceLogs` entry with one `scopeLogs` entry.
pub fn serialize_request(records: &[LogRecord], resource: &Attributes, scope: &Scope) -> Vec<u8> {
    let mut scope_json = Map::new();
    scope_json.insert("name".to_owned(), json!(scope.name));
    if let Some(version) = &scope.version {
        scope_json.insert("version".to_owned(), json!(version));
    }
    let request = json!({
        "resourceLogs": [{
            "resource": {
                "attributes": encode_attributes(resource),
                "droppedAttributesCount": 0,
            },
            "scopeLogs": [{
                "scope": Value::Object(scope_json),
                "logRecords": records.iter().map(encode_log_record).collect::<Vec<_>>(),
                "schemaUrl": "",
            }],
            "schemaUrl": "",
        }]
    });
    serde_json::to_vec(&request).expect("OTLP JSON serialization is infallible for owned values")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u040c::types::{AttributeValue, SeverityNumber};

    #[test]
    fn serializes_proto3_json_mapping() {
        let record = LogRecord {
            timestamp_ms: 1_700_000_000_000,
            observed_timestamp_ms: 1_700_000_000_001,
            severity_number: SeverityNumber::Info,
            severity_text: "INFO".to_owned(),
            body: "hello".to_owned(),
            attributes: vec![
                ("s".to_owned(), AttributeValue::Str("v".to_owned())),
                ("i".to_owned(), AttributeValue::Int(42)),
                ("b".to_owned(), AttributeValue::Bool(true)),
            ],
            event_name: Some("evt".to_owned()),
        };
        let resource = vec![(
            "service.name".to_owned(),
            AttributeValue::Str("svc".to_owned()),
        )];
        let scope = Scope {
            name: "scope".to_owned(),
            version: Some("1.0".to_owned()),
        };
        let bytes = serialize_request(&[record], &resource, &scope);
        let json: serde_json::Value = serde_json::from_slice(&bytes).expect("valid json");
        let log = &json["resourceLogs"][0]["scopeLogs"][0]["logRecords"][0];
        // int64 fields are decimal strings in the proto3 JSON mapping.
        assert_eq!(log["timeUnixNano"], "1700000000000000000");
        assert_eq!(log["observedTimeUnixNano"], "1700000000001000000");
        assert_eq!(log["severityNumber"], 9);
        assert_eq!(log["severityText"], "INFO");
        assert_eq!(log["body"]["stringValue"], "hello");
        assert_eq!(log["eventName"], "evt");
        assert_eq!(log["attributes"][1]["value"]["intValue"], "42");
        assert_eq!(log["attributes"][2]["value"]["boolValue"], true);
        assert_eq!(
            json["resourceLogs"][0]["resource"]["attributes"][0]["key"],
            "service.name"
        );
        assert_eq!(
            json["resourceLogs"][0]["scopeLogs"][0]["scope"]["name"],
            "scope"
        );
    }
}
