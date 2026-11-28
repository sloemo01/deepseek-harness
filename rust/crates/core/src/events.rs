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

#[derive(Debug, PartialEq, Eq, thiserror::Error)]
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
        if KNOWN_SESSION_EVENT_TYPES
            .binary_search(&self.kind.as_str())
            .is_err()
        {
            return if self.ignorable == Some(true) {
                Ok(None)
            } else {
                Err(EventError::UnknownRequired(self.kind.clone()))
            };
        }
        let surface = matches!(
            self.kind.as_str(),
            "system/message"
                | "developer/message"
                | "user/message"
                | "assistant/message"
                | "tool/result"
        );
        if !surface {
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
                SurfaceOp::Replace {
                    start_seq: seq("startSeq")?,
                    end_seq: seq("endSeq")?,
                }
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
