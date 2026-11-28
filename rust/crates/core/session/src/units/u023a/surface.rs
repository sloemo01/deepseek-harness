//! Canonical model-visible session surface fold.
//!
//! Ported from the browser-safe surface algorithms in
//! `packages/core/session/src/surface.ts`. Plugin-owned projection callbacks are
//! deliberately outside this core unit; the fold still rejects built-in event
//! types that require such a projection instead of silently misreading history.

use std::collections::{HashMap, HashSet};

use dsh_core::events::{EventEnvelope, is_known_session_event_type, is_surface_event_type};
use dsh_prelude::serde_json::{Value, json};

pub const MESSAGE_PROJECTION_EVENT_TYPES: &[&str] = &["image/offload"];

fn is_event_seq(value: &Value) -> bool {
    value
        .as_u64()
        .is_some_and(|number| number <= dsh_core::ids::MAX_SAFE_INTEGER)
}

fn is_replace_op(value: &Value) -> bool {
    let Some(object) = value.as_object() else {
        return false;
    };
    object.len() == 3
        && object.get("op").and_then(Value::as_str) == Some("replace")
        && object.get("startSeq").is_some_and(is_event_seq)
        && object.get("endSeq").is_some_and(is_event_seq)
}

/// Whether an event is both surface-eligible and carrying its required marker.
pub fn is_surface_event(event: &EventEnvelope) -> bool {
    is_surface_event_type(&event.kind) && event.surface_op.is_some()
}

pub fn is_append_surface_event(event: &EventEnvelope) -> bool {
    is_surface_event(event) && event.surface_op.as_ref().and_then(Value::as_str) == Some("append")
}

pub fn is_replacement_surface_event(event: &EventEnvelope) -> bool {
    is_surface_event(event)
        && event.surface_op.as_ref().is_some_and(|op| {
            op.as_object()
                .is_some_and(|o| o.get("op") == Some(&json!("replace")))
        })
}

/// Project one event into the raw LLM message value it derives to, or `None`
/// when it produces none. Raw values are intentional here: core's shared
/// `Message` facade is narrower than the provider message wire shape.
pub fn derive_event_message_value(event: &EventEnvelope) -> Option<Value> {
    match event.kind.as_str() {
        "user/message" => Some(event.data.clone()),
        "system/message" | "developer/message" | "assistant/message" | "tool/result" => {
            let message = event.data.get("message")?.clone();
            if event.kind != "tool/result"
                && message
                    .get("content")
                    .and_then(Value::as_array)
                    .is_some_and(Vec::is_empty)
            {
                None
            } else {
                Some(message)
            }
        }
        _ => None,
    }
}

fn is_record(value: &Value) -> bool {
    value.as_object().is_some()
}

/// Reject noncanonical request-header fields, developer roles/content, and
/// contradictory tool failure metadata.
pub fn validate_session_event_data(kind: &str, data: &Value, subject: &str) -> Result<(), String> {
    if is_surface_event_type(kind) && is_record(data) {
        let message = if kind == "user/message" {
            data
        } else {
            data.get("message").unwrap_or(&Value::Null)
        };
        if is_record(message) {
            let is_developer_role =
                message.get("role").and_then(Value::as_str) == Some("developer");
            if (kind == "developer/message") != is_developer_role {
                return Err(format!(
                    "{subject} developer/message and developer role must occur together"
                ));
            }
            if !is_developer_role
                && message
                    .get("content")
                    .and_then(Value::as_array)
                    .is_some_and(|blocks| {
                        blocks.iter().any(|block| {
                            matches!(
                                block.get("type").and_then(Value::as_str),
                                Some("tool-addition" | "tool-removal")
                            )
                        })
                    })
            {
                return Err(format!(
                    "{subject} tool-change blocks require developer role"
                ));
            }
            if kind == "developer/message"
                && let Some(blocks) = message.get("content").and_then(Value::as_array)
            {
                let mut has_additions = false;
                for block in blocks {
                    let Some(kind) = block.get("type").and_then(Value::as_str) else {
                        continue;
                    };
                    if kind != "tool-addition" && kind != "tool-removal" {
                        continue;
                    }
                    if block
                        .get("toolName")
                        .and_then(Value::as_str)
                        .is_none_or(str::is_empty)
                    {
                        return Err(format!("{subject} {kind} requires a nonempty toolName"));
                    }
                    if kind == "tool-addition" {
                        has_additions = true;
                        if block.as_object().is_some_and(|o| o.contains_key("tool")) {
                            return Err(format!(
                                "{subject} tool-addition must omit inline tool definitions"
                            ));
                        }
                    }
                }
                let header_seq_valid = data.get("headerSeq").is_some_and(is_event_seq);
                if has_additions
                    != data
                        .as_object()
                        .is_some_and(|o| o.contains_key("headerSeq"))
                    || (has_additions && !header_seq_valid)
                {
                    return Err(format!(
                        "{subject} requires headerSeq exactly when tool additions are present"
                    ));
                }
            }
        }
    }

    if kind == "request/header" {
        let header = data.get("header").unwrap_or(&Value::Null);
        let Some(header) = header.as_object() else {
            return Err(format!("{subject} header must be an object"));
        };
        if header.contains_key("system") {
            return Err(format!(
                "{subject} must omit header.system; use system/message"
            ));
        }
        if header
            .get("tools")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        {
            return Err(format!("{subject} must omit empty tools"));
        }
        if header
            .get("adapterDefaults")
            .and_then(Value::as_object)
            .is_some_and(|o| o.is_empty())
        {
            return Err(format!("{subject} must omit empty adapterDefaults"));
        }
    } else if kind == "tool/result" && data.as_object().is_some_and(|o| o.contains_key("error")) {
        let valid = data
            .get("message")
            .and_then(|m| m.get("isError"))
            .and_then(Value::as_bool)
            == Some(true);
        if !valid {
            return Err(format!("{subject} error requires message.isError === true"));
        }
    }
    Ok(())
}

fn validate_source_event_references(
    event: &EventEnvelope,
    shadowed_seqs: &[u64],
) -> Result<(), String> {
    if event.kind == "assistant/message" && event.source_event_seqs.is_some() {
        return Err(
            "assistant/message embeds its source stream and cannot carry sourceEventSeqs".into(),
        );
    }
    let mut sources = HashSet::new();
    if let Some(raw) = &event.source_event_seqs {
        let Some(array) = raw.as_array() else {
            return Err(format!(
                "sourceEventSeqs on event at seq {} must be an array when present",
                event.seq.get()
            ));
        };
        if array.is_empty() {
            return Err("sourceEventSeqs must not be empty".into());
        }
        for source in array {
            if !is_event_seq(source) {
                return Err(format!(
                    "session event \"{}\" sourceEventSeqs must densely contain non-negative safe integers",
                    event.kind
                ));
            }
            let seq = source.as_u64().expect("is_event_seq");
            if !sources.insert(seq) {
                return Err("sourceEventSeqs must not contain duplicates".into());
            }
            if seq >= event.seq.get() {
                return Err(format!(
                    "sourceEventSeqs must reference earlier events: {seq} >= current seq {}",
                    event.seq.get()
                ));
            }
        }
    }
    let missing: Vec<u64> = shadowed_seqs
        .iter()
        .copied()
        .filter(|seq| !sources.contains(seq))
        .collect();
    if !missing.is_empty() {
        return Err(format!(
            "surface replace: sourceEventSeqs must include every shadowed surface node; missing {}",
            missing
                .iter()
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Ok(())
}

/// Validate event-local surface eligibility and return its operation.
pub fn validate_surface_metadata(event: &EventEnvelope) -> Result<Option<Value>, String> {
    if !is_surface_event_type(&event.kind) {
        if !is_known_session_event_type(&event.kind) && event.ignorable == Some(true) {
            return Ok(None);
        }
        if event.surface_op.is_some() {
            return Err(format!(
                "session event \"{}\" is not surface-eligible and cannot carry surfaceOp",
                event.kind
            ));
        }
        if event.source_event_seqs.is_some() {
            return Err(format!(
                "session event \"{}\" is not surface-eligible and cannot carry sourceEventSeqs",
                event.kind
            ));
        }
        return Ok(None);
    }
    let Some(op) = &event.surface_op else {
        return Err(format!(
            "session event \"{}\" is surface-eligible and requires a surfaceOp marker",
            event.kind
        ));
    };
    if op.as_str() == Some("append") {
        validate_source_event_references(event, &[])?;
        return Ok(Some(op.clone()));
    }
    if !is_replace_op(op) {
        return Err(if op.is_object() {
            format!(
                "session event \"{}\" carries an invalid replace surfaceOp",
                event.kind
            )
        } else {
            format!(
                "session event \"{}\" carries an invalid surfaceOp",
                event.kind
            )
        });
    }
    let object = op.as_object().expect("replace op");
    let start = object
        .get("startSeq")
        .and_then(Value::as_u64)
        .expect("replace op");
    let end = object
        .get("endSeq")
        .and_then(Value::as_u64)
        .expect("replace op");
    if start >= event.seq.get() || end >= event.seq.get() {
        return Err(format!(
            "surface replace at seq {}: startSeq and endSeq must reference earlier events",
            event.seq.get()
        ));
    }
    validate_source_event_references(event, &[])?;
    Ok(Some(op.clone()))
}

/// One replacement operation observed while folding a session surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurfaceFoldReplacement {
    pub seq: u64,
    pub start: u64,
    pub end: u64,
    pub shadowed_seqs: Vec<u64>,
}

/// Complete result of replaying surface operations in a session log.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SurfaceFoldResult {
    pub nodes: Vec<u64>,
    pub replacements: Vec<SurfaceFoldReplacement>,
    pub projected_messages: HashMap<u64, Value>,
}

fn assert_tool_result_rewrite(
    event: &EventEnvelope,
    shadowed: &[u64],
    events: &[EventEnvelope],
) -> Result<(), String> {
    if event.kind != "tool/result" {
        return Ok(());
    }
    if shadowed.len() != 1 {
        return Err("tool/result surface replacement must rewrite exactly one current node".into());
    }
    for seq in shadowed {
        let original = events
            .get(*seq as usize)
            .filter(|candidate| candidate.seq.get() == *seq)
            .ok_or_else(|| {
                "tool/result surface replacement must target a current tool/result".to_owned()
            })?;
        if original.kind != "tool/result" {
            return Err("tool/result surface replacement must target a current tool/result".into());
        }
        let mut a = original.data.clone();
        let mut b = event.data.clone();
        if let Some(message) = a.get_mut("message").and_then(Value::as_object_mut) {
            message.insert("content".into(), Value::Null);
        }
        if let Some(message) = b.get_mut("message").and_then(Value::as_object_mut) {
            message.insert("content".into(), Value::Null);
        }
        if a != b {
            return Err("tool/result surface replacement may change only content".into());
        }
    }
    Ok(())
}

/// Replay a complete session log through the canonical surface fold.
pub fn fold_surface(events: &[EventEnvelope]) -> Result<SurfaceFoldResult, String> {
    let mut nodes = Vec::<u64>::new();
    let mut replacements = Vec::new();
    let projected_messages = HashMap::new();

    for (index, event) in events.iter().enumerate() {
        if event.seq.get() != index as u64 {
            return Err(format!(
                "session event seq {} is not contiguous; expected {index}",
                event.seq.get()
            ));
        }
        validate_session_event_data(
            &event.kind,
            &event.data,
            &format!("{} at seq {}", event.kind, event.seq.get()),
        )?;
        let Some(op) = validate_surface_metadata(event)? else {
            continue;
        };
        if MESSAGE_PROJECTION_EVENT_TYPES.contains(&event.kind.as_str()) {
            return Err(format!(
                "session event \"{}\" requires a message projection; load its owning plugin or supply its projection definition",
                event.kind
            ));
        }
        if op.as_str() == Some("append") {
            nodes.push(event.seq.get());
            continue;
        }
        let object = op.as_object().expect("validated replace");
        let start = object
            .get("startSeq")
            .and_then(Value::as_u64)
            .expect("validated");
        let end = object
            .get("endSeq")
            .and_then(Value::as_u64)
            .expect("validated");
        let start_idx = nodes
            .iter()
            .position(|seq| *seq == start)
            .ok_or_else(|| format!("surface replace: start seq {start} not found in surface"))?;
        let end_idx = nodes
            .iter()
            .position(|seq| *seq == end)
            .ok_or_else(|| format!("surface replace: end seq {end} not found in surface"))?;
        if start_idx > end_idx {
            return Err(format!(
                "surface replace: start seq {start} (index {start_idx}) is after end seq {end} (index {end_idx})"
            ));
        }
        let shadowed: Vec<u64> = nodes[start_idx..=end_idx].to_vec();
        validate_source_event_references(event, &shadowed)?;
        assert_tool_result_rewrite(event, &shadowed, events)?;
        if start_idx == 0
            && nodes
                .first()
                .and_then(|seq| events.get(*seq as usize))
                .is_some_and(|head| head.kind == "system/message")
            && (event.kind != "system/message" || shadowed.len() != 1)
        {
            return Err(
                "surface replace: node 0 holds the system prompt and may be rewritten only by a system/message over exactly that node".into(),
            );
        }
        nodes.splice(start_idx..=end_idx, [event.seq.get()]);
        replacements.push(SurfaceFoldReplacement {
            seq: event.seq.get(),
            start,
            end,
            shadowed_seqs: shadowed,
        });
    }

    Ok(SurfaceFoldResult {
        nodes,
        replacements,
        projected_messages,
    })
}

/// Derive the active raw model-visible messages from a valid event slice.
pub fn derive_message_values(events: &[EventEnvelope]) -> Result<Vec<Value>, String> {
    let fold = fold_surface(events)?;
    let mut out = Vec::new();
    for seq in fold.nodes {
        if let Some(event) = events.get(seq as usize)
            && let Some(message) = derive_event_message_value(event)
        {
            out.push(message);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::ids::SessionSeq;

    fn ev(
        kind: &str,
        seq: u64,
        data: Value,
        op: Option<Value>,
        sources: Option<Value>,
    ) -> EventEnvelope {
        EventEnvelope {
            kind: kind.into(),
            seq: SessionSeq::try_from(seq).unwrap(),
            time: seq as i64,
            data,
            surface_op: op,
            source_event_seqs: sources,
            ignorable: None,
        }
    }

    #[test]
    fn folds_replacement_and_derives_exact_raw_messages() {
        let events = vec![
            ev(
                "user/message",
                0,
                json!({ "role": "user", "content": [{ "type": "text", "text": "old" }] }),
                Some(json!("append")),
                None,
            ),
            ev(
                "user/message",
                1,
                json!({ "role": "user", "content": [{ "type": "text", "text": "new" }] }),
                Some(json!({ "op": "replace", "startSeq": 0, "endSeq": 0 })),
                Some(json!([0])),
            ),
        ];
        let fold = fold_surface(&events).unwrap();
        assert_eq!(fold.nodes, vec![1]);
        assert_eq!(fold.replacements[0].shadowed_seqs, vec![0]);
        let messages = derive_message_values(&events).unwrap();
        assert_eq!(messages[0]["content"][0]["text"], "new");
    }

    #[test]
    fn rejects_tool_result_rewrite_outside_content() {
        let original = ev(
            "tool/result",
            0,
            json!({
                "turn": 1, "step": 1,
                "message": { "role": "tool", "content": [], "isError": false, "source": { "callId": "x" } }
            }),
            Some(json!("append")),
            None,
        );
        let mut replacement_data = original.data.clone();
        replacement_data["turn"] = json!(2);
        let replacement = ev(
            "tool/result",
            1,
            replacement_data,
            Some(json!({ "op": "replace", "startSeq": 0, "endSeq": 0 })),
            Some(json!([0])),
        );
        assert!(
            fold_surface(&[original, replacement])
                .unwrap_err()
                .contains("may change only content")
        );
    }
}
