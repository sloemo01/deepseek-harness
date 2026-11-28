//! Remap released V3 local event references after interrupted-turn insertion.

use super::common::{count, event_seq, format_error, object};
use dsh_prelude::serde_json::{Value, json};
use dsh_session_session_format::SessionFormatError;
use dsh_session_session_format::units::u034a::SessionFormatEvent;

fn reference(
    value: Option<&Value>,
    event_source_seq: u64,
    mapping: &[u64],
) -> Result<u64, SessionFormatError> {
    let source = count(value, "V3 source event reference")?;
    if source >= event_source_seq || source as usize >= mapping.len() {
        return Err(format_error(
            "V3 reference must name an earlier source event",
        ));
    }
    Ok(mapping[source as usize])
}

fn references(
    value: Option<&Value>,
    event_source_seq: u64,
    mapping: &[u64],
) -> Result<Vec<Value>, SessionFormatError> {
    let Some(values) = value.and_then(Value::as_array) else {
        return Err(format_error("V3 event references must be an array"));
    };
    values
        .iter()
        .map(|value| reference(Some(value), event_source_seq, mapping).map(|v| json!(v)))
        .collect()
}

/// Remap first-party local references, retaining generation-qualified captures.
pub fn remap_v3_references(
    event: &SessionFormatEvent,
    seq: u64,
    mapping: &[u64],
) -> Result<SessionFormatEvent, SessionFormatError> {
    if seq == event_seq(event) {
        return Ok(event.clone());
    }
    let source_seq = event_seq(event);
    let mut data = event.get("data").cloned().unwrap_or(Value::Null);
    if let Some(data_object) = data.as_object().cloned() {
        match event.get("type").and_then(Value::as_str).unwrap_or("") {
            "command/done" => {
                let mut next = data_object;
                if let Some(value) = next.get("sourceEventSeq").cloned() {
                    next.insert(
                        "sourceEventSeq".into(),
                        json!(reference(Some(&value), source_seq, mapping)?),
                    );
                }
                data = Value::Object(next);
            }
            "compaction/summary" | "compaction/prune" => {
                let mut next = data_object;
                let range_value = next.get("shadowedRange").cloned().unwrap_or(Value::Null);
                let mut range = object(&range_value, "V3 event reference container")?.clone();
                for key in ["start", "end"] {
                    let value = range.get(key).cloned().unwrap_or(Value::Null);
                    range.insert(
                        key.into(),
                        json!(reference(Some(&value), source_seq, mapping)?),
                    );
                }
                next.insert("shadowedRange".into(), Value::Object(range));
                let shadowed = next.get("shadowedSeqs").cloned().unwrap_or(Value::Null);
                next.insert(
                    "shadowedSeqs".into(),
                    Value::Array(references(Some(&shadowed), source_seq, mapping)?),
                );
                data = Value::Object(next);
            }
            "session/title" | "session/title-llm-request" => {
                let mut next = data_object;
                let message_seqs = next.get("messageSeqs").cloned().unwrap_or(Value::Null);
                next.insert(
                    "messageSeqs".into(),
                    Value::Array(references(Some(&message_seqs), source_seq, mapping)?),
                );
                data = Value::Object(next);
            }
            "image/offload" => {
                let mut next = data_object;
                let targets = next.get("targets").cloned().unwrap_or(Value::Null);
                let Some(items) = targets.as_array() else {
                    return Err(format_error("V3 image offload targets must be an array"));
                };
                let mut mapped_targets = Vec::with_capacity(items.len());
                for item in items {
                    let mut target = object(item, "V3 event reference container")?.clone();
                    let value = target.get("seq").cloned().unwrap_or(Value::Null);
                    target.insert(
                        "seq".into(),
                        json!(reference(Some(&value), source_seq, mapping)?),
                    );
                    mapped_targets.push(Value::Object(target));
                }
                next.insert("targets".into(), Value::Array(mapped_targets));
                data = Value::Object(next);
            }
            _ => {}
        }
    }
    let mut out = event.clone();
    out.insert("seq".into(), json!(seq));
    out.insert("data".into(), data);
    if let Some(value) = event.get("sourceEventSeqs").cloned() {
        out.insert(
            "sourceEventSeqs".into(),
            Value::Array(references(Some(&value), source_seq, mapping)?),
        );
    }
    if let Some(surface) = event.get("surfaceOp") {
        if surface != &json!("append") {
            let mut range = object(surface, "V3 event reference container")?.clone();
            for key in ["startSeq", "endSeq"] {
                let value = range.get(key).cloned().unwrap_or(Value::Null);
                range.insert(
                    key.into(),
                    json!(reference(Some(&value), source_seq, mapping)?),
                );
            }
            out.insert("surfaceOp".into(), Value::Object(range));
        }
    }
    Ok(out)
}
