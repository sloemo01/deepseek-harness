//! Session log wire vocabulary from `packages/core/session/src/types.ts`.

use crate::ids::{SessionSeq, ToolCallId};
use dsh_prelude::{
    serde::{Deserialize, Deserializer, Serialize},
    serde_json::Value,
};
use std::collections::HashSet;

use dsh_prelude::thiserror;

pub const SESSION_FORMAT_VERSION: u32 = 4;
pub const SESSION_EVENT_TOPIC: &str = "session/event";

/// Built-in event names from `packages/core/session/src/known-event-types.ts`.
pub const KNOWN_SESSION_EVENT_TYPES: &[&str] = &[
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

/// One immutable record in a single Session log. Unit-owned payloads remain JSON
/// until interpreted by their owner; decoding does not replay the surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct EventEnvelope {
    #[serde(rename = "type")]
    pub kind: String,
    pub seq: SessionSeq,
    pub time: i64,
    pub data: Value,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub ignorable: Option<bool>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub surface_op: Option<Value>,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub source_event_seqs: Option<Value>,
}

fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    input: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(input).map(Some)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceOp {
    Append,
    Replace {
        start_seq: SessionSeq,
        end_seq: SessionSeq,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EventError {
    #[error("session event seq {actual} does not match log position {expected}")]
    Position { actual: u64, expected: u64 },
    #[error("session event time must be a safe integer")]
    Time,
    #[error("session event ignorable marker must be true when present")]
    Ignorable,
    #[error("unknown required session event type: {0}")]
    UnknownRequired(String),
    #[error("invalid surfaceOp on session event {0}")]
    Surface(String),
    #[error("invalid sourceEventSeqs on session event {0}")]
    Sources(String),
    #[error("session event {kind} at seq {seq} uses retired syntax: {detail}")]
    RetiredSyntax {
        kind: String,
        seq: u64,
        detail: String,
    },
    #[error("session request/header at seq {seq} uses retired legacy reason \"fallback\"")]
    LegacyFallbackHeader { seq: u64 },
}

/// Whether `kind` is one of the built-in known Session event types.
pub fn is_known_session_event_type(kind: &str) -> bool {
    KNOWN_SESSION_EVENT_TYPES.binary_search(&kind).is_ok()
}

/// Whether `kind` is one of the five surface-carrying message event types.
pub fn is_surface_event_type(kind: &str) -> bool {
    matches!(
        kind,
        "system/message"
            | "developer/message"
            | "user/message"
            | "assistant/message"
            | "tool/result"
    )
}

/// Whether `kind` matches the experimental plugin event pattern `plugin:<seg>(/<seg>)*`.
pub fn is_experimental_plugin_event_type(kind: &str) -> bool {
    let Some(rest) = kind.strip_prefix("plugin:") else {
        return false;
    };
    if rest.is_empty() {
        return false;
    }
    rest.split('/').all(|seg| {
        let mut chars = seg.chars();
        let Some(first) = chars.next() else {
            return false;
        };
        (first.is_ascii_lowercase() || first.is_ascii_digit())
            && chars.all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '-')
            })
    })
}

/// Validate V4 row admission rules for retired syntax and legacy shapes on a raw JSON row.
///
/// Mirrors `packages/session/session-format-v3-to-v4/src/retired-syntax.ts` and
/// `message-sources.ts` so scanners and codecs refuse retired rows before recoverable-tail
/// suppression.
pub fn validate_v4_row_admission(row: &Value) -> Result<(), EventError> {
    let Some(map) = row.as_object() else {
        return Ok(());
    };
    let Some(kind) = map.get("type").and_then(Value::as_str) else {
        return Ok(());
    };
    let seq = map.get("seq").and_then(Value::as_u64).unwrap_or(0);
    let ignorable = map.get("ignorable").and_then(Value::as_bool) == Some(true);

    if matches!(kind, "tool/code-dispatch-start" | "tool/code-dispatch") && !ignorable {
        return Err(EventError::UnknownRequired(kind.to_owned()));
    }

    let Some(data) = map.get("data").and_then(Value::as_object) else {
        return Ok(());
    };

    if kind == "request/header" {
        if data.get("reason").and_then(Value::as_str) == Some("fallback") {
            return Err(EventError::LegacyFallbackHeader { seq });
        }
        if let Some(header) = data.get("header").and_then(Value::as_object)
            && header.contains_key("system")
        {
            return Err(EventError::RetiredSyntax {
                kind: kind.to_owned(),
                seq,
                detail: "request/header rejects retired header.system".into(),
            });
        }
        return Ok(());
    }

    let check_source = |msg: &Value| -> Result<(), EventError> {
        if let Some(src) = msg.get("source").and_then(Value::as_object)
            && src.get("kind").and_then(Value::as_str) == Some("plugin")
        {
            return Err(EventError::RetiredSyntax {
                kind: kind.to_owned(),
                seq,
                detail: "message source kind \"plugin\" is retired in v4".into(),
            });
        }
        Ok(())
    };

    let check_content = |content: Option<&Value>| -> Result<(), EventError> {
        if let Some(blocks) = content.and_then(Value::as_array) {
            for block in blocks {
                if block.get("type").and_then(Value::as_str) == Some("tool-result") {
                    return Err(EventError::RetiredSyntax {
                        kind: kind.to_owned(),
                        seq,
                        detail: "content must not contain a released tool-result wrapper".into(),
                    });
                }
            }
        }
        Ok(())
    };

    match kind {
        "user/message" => {
            check_source(&Value::Object(data.clone()))?;
            check_content(data.get("content"))?;
        }
        "system/message" | "tool/result" => {
            if let Some(msg) = data.get("message") {
                check_source(msg)?;
            }
        }
        "developer/message" | "assistant/message" => {
            if let Some(msg) = data.get("message") {
                if kind == "assistant/message" {
                    check_source(msg)?;
                }
                check_content(msg.get("content"))?;
            }
        }
        "team/message/queued" => {
            if let Some(msg) = data.get("message") {
                check_content(msg.get("content"))?;
            }
        }
        "agent/inbox/spliced" => {
            if let Some(inserted) = data.get("inserted").and_then(Value::as_array) {
                for msg in inserted {
                    check_source(msg)?;
                    check_content(msg.get("content"))?;
                }
            }
        }
        "session/title-llm-request" => {
            if let Some(messages) = data.get("messages").and_then(Value::as_array) {
                for msg in messages {
                    check_source(msg)?;
                    check_content(msg.get("content"))?;
                }
            }
        }
        "compaction/summary" => {
            check_content(data.get("summary"))?;
            check_content(data.get("rawOutput"))?;
        }
        "tool/ptc-dispatch" => {
            check_content(data.get("content"))?;
        }
        _ => {}
    }

    if matches!(kind, "assistant/message" | "assistant/attempt")
        && let Some(stream) = data.get("stream").and_then(Value::as_array)
    {
        for entry in stream {
            if entry.get("type").and_then(Value::as_str) != Some("chunk") {
                continue;
            }
            let Some(chunk) = entry.get("chunk").and_then(Value::as_object) else {
                continue;
            };
            if chunk.get("type").and_then(Value::as_str) == Some("block-start")
                && chunk.get("blockType").and_then(Value::as_str) == Some("tool-result")
            {
                return Err(EventError::RetiredSyntax {
                    kind: kind.to_owned(),
                    seq,
                    detail: "stream must not contain a released tool-result wrapper".into(),
                });
            }
            if chunk.get("type").and_then(Value::as_str) == Some("block-end")
                && chunk
                    .get("block")
                    .and_then(|b| b.get("type"))
                    .and_then(Value::as_str)
                    == Some("tool-result")
            {
                return Err(EventError::RetiredSyntax {
                    kind: kind.to_owned(),
                    seq,
                    detail: "stream must not contain a released tool-result wrapper".into(),
                });
            }
        }
    }

    Ok(())
}

/// Validate a contiguous sequence of event envelopes starting at `start_seq`.
pub fn validate_event_sequence(
    events: &[EventEnvelope],
    start_seq: SessionSeq,
) -> Result<Vec<Option<SurfaceOp>>, EventError> {
    let mut ops = Vec::with_capacity(events.len());
    for (idx, event) in events.iter().enumerate() {
        let expected_u64 = start_seq
            .get()
            .checked_add(idx as u64)
            .ok_or(EventError::Position {
                actual: event.seq.get(),
                expected: u64::MAX,
            })?;
        let expected = SessionSeq::try_from(expected_u64).map_err(|_| EventError::Position {
            actual: event.seq.get(),
            expected: expected_u64,
        })?;
        ops.push(event.validate_at(expected)?);
    }
    Ok(ops)
}

impl EventEnvelope {
    /// Check the envelope before replay; unknown informational events keep their
    /// opaque surface fields. The journal owner still validates payloads and
    /// checks replacement ranges against the current surface.
    ///
    /// See `packages/core/session/src/validation.ts` and `surface.ts`.
    pub fn validate_at(&self, expected: SessionSeq) -> Result<Option<SurfaceOp>, EventError> {
        if self.seq != expected {
            return Err(EventError::Position {
                actual: self.seq.get(),
                expected: expected.get(),
            });
        }
        if self.time.unsigned_abs() > crate::ids::MAX_SAFE_INTEGER {
            return Err(EventError::Time);
        }
        if self.ignorable == Some(false) {
            return Err(EventError::Ignorable);
        }
        if !is_known_session_event_type(&self.kind) {
            return if self.ignorable == Some(true) {
                Ok(None)
            } else {
                Err(EventError::UnknownRequired(self.kind.clone()))
            };
        }
        if self.kind == "request/header"
            && self
                .data
                .as_object()
                .and_then(|d| d.get("reason"))
                .and_then(Value::as_str)
                == Some("fallback")
        {
            return Err(EventError::LegacyFallbackHeader {
                seq: self.seq.get(),
            });
        }
        if !is_surface_event_type(&self.kind) {
            if self.surface_op.is_some() {
                return Err(EventError::Surface(self.kind.clone()));
            }
            if self.source_event_seqs.is_some() {
                return Err(EventError::Sources(self.kind.clone()));
            }
            return Ok(None);
        }
        let op = match &self.surface_op {
            Some(Value::String(op)) if op == "append" => SurfaceOp::Append,
            Some(Value::Object(op))
                if op.len() == 3 && op.get("op").and_then(Value::as_str) == Some("replace") =>
            {
                let seq = |field| {
                    op.get(field)
                        .and_then(Value::as_u64)
                        .and_then(|seq| SessionSeq::try_from(seq).ok())
                        .ok_or_else(|| EventError::Surface(self.kind.clone()))
                };
                let start_seq = seq("startSeq")?;
                let end_seq = seq("endSeq")?;
                if start_seq >= self.seq || end_seq >= self.seq {
                    return Err(EventError::Surface(self.kind.clone()));
                }
                SurfaceOp::Replace { start_seq, end_seq }
            }
            _ => return Err(EventError::Surface(self.kind.clone())),
        };
        if let Some(sources) = &self.source_event_seqs {
            let mut seen = HashSet::new();
            if self.kind == "assistant/message"
                || !sources.as_array().is_some_and(|sources| {
                    !sources.is_empty()
                        && sources.iter().all(|source| {
                            source
                                .as_u64()
                                .is_some_and(|seq| seq < self.seq.get() && seen.insert(seq))
                        })
                })
            {
                return Err(EventError::Sources(self.kind.clone()));
            }
        }
        Ok(Some(op))
    }
}

/// The active driver's cancellation cause, serialized with the Session vocabulary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum AgentCancelCause {
    User,
    Parent,
    Hook { reason: String },
    Disposed,
}

/// An open turn or step uses numeric ordinals, not generated IDs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepBoundary {
    pub turn: u64,
    pub step: u64,
}

/// The original unparsed tool arguments are part of the durable record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallEvent {
    pub turn: u64,
    pub step: u64,
    pub call_id: ToolCallId,
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: MessageRole,
    pub content: Value,
    /// Durable message identity when the value came from the canonical Session surface.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Canonical producer metadata (`user`, `model`, `system-prompt`, or an extension source).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageRole {
    System,
    Developer,
    User,
    Assistant,
    Tool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::{from_value, json, to_value};

    #[test]
    fn exact_record_names_positions_and_millisecond_times() {
        let wire = json!({"type":"turn/start","seq":0,"time":1725000000100_i64,"data":{"turn":1}});
        let record: EventEnvelope = from_value(wire.clone()).unwrap();
        assert_eq!(record.validate_at(0.try_into().unwrap()), Ok(None));
        assert!(matches!(
            record.validate_at(1.try_into().unwrap()),
            Err(EventError::Position { .. })
        ));
        assert_eq!(to_value(record).unwrap(), wire);
        assert!(KNOWN_SESSION_EVENT_TYPES.is_sorted());
    }

    #[test]
    fn required_unknown_records_refuse_replay_and_ignorable_records_round_trip() {
        let mut wire =
            json!({"type":"external/record","seq":0,"time":-1,"data":null,"surfaceOp":null});
        let record: EventEnvelope = from_value(wire.clone()).unwrap();
        assert!(matches!(
            record.validate_at(record.seq),
            Err(EventError::UnknownRequired(_))
        ));
        wire["ignorable"] = json!(true);
        let record: EventEnvelope = from_value(wire.clone()).unwrap();
        assert_eq!(record.validate_at(record.seq), Ok(None));
        assert_eq!(to_value(record).unwrap(), wire);
        wire["ignorable"] = Value::Null;
        assert!(from_value::<EventEnvelope>(wire).is_err());
    }

    #[test]
    fn only_surface_messages_carry_surface_operations() {
        let mut wire =
            json!({"type":"assistant/message","seq":2,"time":5,"data":{},"surfaceOp":"append"});
        let record: EventEnvelope = from_value(wire.clone()).unwrap();
        assert_eq!(record.validate_at(record.seq), Ok(Some(SurfaceOp::Append)));
        wire["sourceEventSeqs"] = json!([1]);
        let record: EventEnvelope = from_value(wire.clone()).unwrap();
        assert!(matches!(
            record.validate_at(record.seq),
            Err(EventError::Sources(_))
        ));
        wire["type"] = json!("assistant/attempt");
        let record: EventEnvelope = from_value(wire).unwrap();
        assert!(matches!(
            record.validate_at(record.seq),
            Err(EventError::Surface(_))
        ));
    }
}
