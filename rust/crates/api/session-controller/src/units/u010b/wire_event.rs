//! Event-local acceptance for raw Session journal responses.
//!
//! Payloads remain owner-defined JSON. This validator rejects malformed
//! envelopes and invalid current event-local metadata without stripping or
//! normalizing wire fields.

use serde_json::Value;
use std::collections::HashSet;

const SUBJECT: &str = "session wire event";
const MAX_SAFE: f64 = 9_007_199_254_740_991.0;
const SURFACE_EVENT_TYPES: [&str; 5] = [
    "system/message",
    "developer/message",
    "user/message",
    "assistant/message",
    "tool/result",
];

// Runtime counterpart of the generated `KNOWN_SESSION_EVENT_TYPES` set in the
// Session core oracle. Unknown events may cross the wire only when ignorable.
const KNOWN_SESSION_EVENT_TYPES: [&str; 65] = [
    "action-cards/decision",
    "agent-preset/selected",
    "agent/inbox/spliced",
    "approval/asked",
    "approval/decided",
    "approval/policy",
    "assistant/attempt",
    "assistant/message",
    "command/done",
    "command/run",
    "compaction/end",
    "compaction/prune",
    "compaction/start",
    "compaction/summary",
    "deliverables/presented",
    "developer/message",
    "feedback/message-delete",
    "feedback/message-put",
    "feedback/record",
    "goal/change",
    "hook/invoked",
    "hook/result",
    "image/offload",
    "job/registered",
    "job/settled",
    "llm/retry",
    "llm/retry-started",
    "model/selection",
    "permission/preset",
    "plan/mode",
    "request/context",
    "request/header",
    "sandbox/mode",
    "schedule/change",
    "session-log-deepseek/delivery-accepted",
    "session/end-seed",
    "session/title",
    "session/title-llm-request",
    "step/end",
    "step/start",
    "subagent/catalog",
    "subagent/descriptor",
    "subagent/model-selection-policy",
    "system/message",
    "team/member",
    "team/message/delivered",
    "team/message/queued",
    "team/mode",
    "team/task",
    "todo/write",
    "tool-workflow/agent-end",
    "tool-workflow/agent-start",
    "tool-workflow/run-end",
    "tool-workflow/run-start",
    "tool/call",
    "tool/ptc-dispatch",
    "tool/ptc-dispatch-start",
    "tool/result",
    "turn/end",
    "turn/start",
    "user/message",
    "web/deepseek-search-llm-request",
    "working-directory/change",
    "workspace-root/change",
    "workspace/changes",
];

fn is_record(value: &Value) -> bool {
    value.as_object().is_some()
}

fn safe_integer(value: &Value) -> Option<i64> {
    let number = value.as_f64()?;
    if !number.is_finite()
        || number.fract() != 0.0
        || number.abs() > MAX_SAFE
        || (number == 0.0 && number.is_sign_negative())
    {
        return None;
    }
    Some(number as i64)
}

fn is_event_seq(value: &Value) -> bool {
    safe_integer(value).is_some_and(|seq| seq >= 0)
}

fn validate_surface_metadata(event: &Value, event_type: &str, seq: i64) -> Result<(), String> {
    let surface_eligible = SURFACE_EVENT_TYPES.contains(&event_type);
    if !surface_eligible {
        // Unknown ignorable records retain opaque metadata without affecting history.
        if !KNOWN_SESSION_EVENT_TYPES.contains(&event_type)
            && event.get("ignorable") == Some(&Value::Bool(true))
        {
            return Ok(());
        }
        if event.get("surfaceOp").is_some() {
            return Err(format!(
                "session event \"{event_type}\" is not surface-eligible and cannot carry surfaceOp"
            ));
        }
        if event.get("sourceEventSeqs").is_some() {
            return Err(format!(
                "session event \"{event_type}\" is not surface-eligible and cannot carry sourceEventSeqs"
            ));
        }
        return Ok(());
    }

    let Some(op) = event.get("surfaceOp") else {
        return Err(format!(
            "session event \"{event_type}\" is surface-eligible and requires a surfaceOp marker"
        ));
    };
    if op.as_str() == Some("append") {
        return validate_source_event_references(event, event_type, seq);
    }
    if !is_record(op) {
        return Err(format!(
            "session event \"{event_type}\" carries an invalid surfaceOp"
        ));
    }
    let object = op.as_object().expect("checked");
    let valid_shape = object.len() == 3
        && object.get("op").and_then(Value::as_str) == Some("replace")
        && object.get("startSeq").is_some_and(is_event_seq)
        && object.get("endSeq").is_some_and(is_event_seq);
    if !valid_shape {
        return Err(format!(
            "session event \"{event_type}\" carries an invalid replace surfaceOp"
        ));
    }
    let start = safe_integer(object.get("startSeq").expect("validated")).expect("validated");
    let end = safe_integer(object.get("endSeq").expect("validated")).expect("validated");
    if start >= seq || end >= seq {
        return Err(format!(
            "surface replace at seq {seq}: startSeq and endSeq must reference earlier events"
        ));
    }
    validate_source_event_references(event, event_type, seq)
}

fn validate_source_event_references(
    event: &Value,
    event_type: &str,
    seq: i64,
) -> Result<(), String> {
    let raw = event.get("sourceEventSeqs");
    if event_type == "assistant/message" && raw.is_some() {
        return Err(
            "assistant/message embeds its source stream and cannot carry sourceEventSeqs"
                .to_owned(),
        );
    }
    let Some(raw) = raw else { return Ok(()) };
    let Some(sources) = raw.as_array() else {
        return Err(format!(
            "sourceEventSeqs on event at seq {seq} must be an array when present"
        ));
    };
    if sources.is_empty() {
        return Err("sourceEventSeqs must not be empty".to_owned());
    }
    let mut seen = HashSet::new();
    for source in sources {
        let Some(source_seq) = safe_integer(source).filter(|value| *value >= 0) else {
            return Err(format!(
                "session event \"{event_type}\" sourceEventSeqs must densely contain non-negative safe integers"
            ));
        };
        if !seen.insert(source_seq) {
            return Err("sourceEventSeqs must not contain duplicates".to_owned());
        }
        if source_seq >= seq {
            return Err(format!(
                "sourceEventSeqs must reference earlier events: {source_seq} >= current seq {seq}"
            ));
        }
    }
    Ok(())
}

fn validate_session_event_data(event_type: &str, data: &Value) -> Result<(), String> {
    if SURFACE_EVENT_TYPES.contains(&event_type) && is_record(data) {
        let message = if event_type == "user/message" {
            Some(data)
        } else {
            data.get("message")
        };
        if let Some(message) = message.filter(|message| is_record(message)) {
            let developer_role = message.get("role").and_then(Value::as_str) == Some("developer");
            if (event_type == "developer/message") != developer_role {
                return Err(format!(
                    "{SUBJECT} developer/message and developer role must occur together"
                ));
            }
            if !developer_role
                && message
                    .get("content")
                    .and_then(Value::as_array)
                    .is_some_and(|content| {
                        content.iter().any(|block| {
                            block
                                .get("type")
                                .and_then(Value::as_str)
                                .is_some_and(|kind| {
                                    kind == "tool-addition" || kind == "tool-removal"
                                })
                        })
                    })
            {
                return Err(format!(
                    "{SUBJECT} tool-change blocks require developer role"
                ));
            }
            if event_type == "developer/message" {
                if let Some(content) = message.get("content").and_then(Value::as_array) {
                    let mut has_additions = false;
                    for block in content {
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
                            return Err(format!("{SUBJECT} {kind} requires a nonempty toolName"));
                        }
                        if kind == "tool-addition" {
                            has_additions = true;
                            if block.get("tool").is_some() {
                                return Err(format!(
                                    "{SUBJECT} tool-addition must omit inline tool definitions"
                                ));
                            }
                        }
                    }
                    let header_seq = data.get("headerSeq");
                    if has_additions {
                        if !header_seq.is_some_and(is_event_seq) {
                            return Err(format!(
                                "{SUBJECT} requires headerSeq exactly when tool additions are present"
                            ));
                        }
                    } else if header_seq.is_some() {
                        return Err(format!(
                            "{SUBJECT} requires headerSeq exactly when tool additions are present"
                        ));
                    }
                }
            }
        }
    }

    if event_type == "request/header" {
        if !is_record(data) {
            return Err(format!("{SUBJECT} data must be an object"));
        }
        let Some(header) = data.get("header") else {
            return Err(format!("{SUBJECT} header must be an object"));
        };
        if !is_record(header) {
            return Err(format!("{SUBJECT} header must be an object"));
        }
        if header.get("system").is_some() {
            return Err(format!(
                "{SUBJECT} must omit header.system; use system/message"
            ));
        }
        if header
            .get("tools")
            .and_then(Value::as_array)
            .is_some_and(|tools| tools.is_empty())
        {
            return Err(format!("{SUBJECT} must omit empty tools"));
        }
        if header
            .get("adapterDefaults")
            .filter(|defaults| is_record(defaults))
            .and_then(Value::as_object)
            .is_some_and(|defaults| defaults.is_empty())
        {
            return Err(format!("{SUBJECT} must omit empty adapterDefaults"));
        }
    } else if event_type == "tool/result" {
        if !is_record(data) {
            return Err(format!("{SUBJECT} data must be an object"));
        }
        if data.get("error").is_some() {
            let valid = data
                .get("message")
                .filter(|message| is_record(message))
                .and_then(|message| message.get("isError"))
                == Some(&Value::Bool(true));
            if !valid {
                return Err(format!("{SUBJECT} error requires message.isError === true"));
            }
        }
    }
    Ok(())
}

/// Reject non-current event envelopes without stripping or normalizing wire fields.
///
/// Range membership and source existence require the durable log and remain Host-owned.
pub fn assert_session_wire_event(value: &Value) -> Result<(), String> {
    if !is_record(value) {
        return Err(format!("{SUBJECT} must be an object"));
    }
    let event = value.as_object().expect("checked");
    for key in event.keys() {
        match key.as_str() {
            "type" | "seq" | "time" | "data" | "ignorable" | "surfaceOp" | "sourceEventSeqs" => {}
            _ => return Err(format!("{SUBJECT} has unexpected field {key}")),
        }
    }
    let event_type = event.get("type").and_then(Value::as_str);
    let seq = event
        .get("seq")
        .and_then(safe_integer)
        .filter(|seq| *seq >= 0);
    let time_valid = event.get("time").and_then(safe_integer).is_some();
    let data = event.get("data");
    let ignorable_valid = event
        .get("ignorable")
        .is_none_or(|ignorable| *ignorable == Value::Bool(true));
    let (Some(event_type), Some(seq), Some(data)) = (event_type, seq, data) else {
        return Err(format!("{SUBJECT} has an invalid envelope"));
    };
    if !time_valid || !ignorable_valid {
        return Err(format!("{SUBJECT} has an invalid envelope"));
    }

    validate_surface_metadata(value, event_type, seq)?;
    validate_session_event_data(event_type, data)
}

#[cfg(test)]
mod tests {
    use super::assert_session_wire_event;
    use serde_json::json;

    #[test]
    fn accepts_surface_append_event() {
        assert!(
            assert_session_wire_event(&json!({
                "type":"user/message","seq":0,"time":1,"surfaceOp":"append",
                "data":{"role":"user","content":[]}
            }))
            .is_ok()
        );
    }

    #[test]
    fn rejects_unexpected_fields_and_invalid_envelopes() {
        assert_eq!(
            assert_session_wire_event(&json!({"type":"x","seq":0,"time":0,"data":{},"extra":1}))
                .unwrap_err(),
            "session wire event has unexpected field extra"
        );
        assert!(
            assert_session_wire_event(&json!({"type":"x","seq":-1,"time":0,"data":{}}))
                .unwrap_err()
                .ends_with("invalid envelope")
        );
    }

    #[test]
    fn enforces_surface_metadata_and_event_local_payload_rules() {
        assert!(
            assert_session_wire_event(&json!({
                "type":"user/message","seq":1,"time":0,"data":{"role":"user","content":[]}
            }))
            .unwrap_err()
            .contains("requires a surfaceOp")
        );
        assert!(
            assert_session_wire_event(&json!({
                "type":"tool/result","seq":1,"time":0,"surfaceOp":"append",
                "data":{"error":"x","message":{"isError":false}}
            }))
            .unwrap_err()
            .contains("message.isError")
        );
    }
}
