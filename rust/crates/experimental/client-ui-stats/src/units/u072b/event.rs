//! Session event envelope covering every variant the statistics fold reads.
//! Mirrors the `SessionEventLike` shapes consumed by `stats-fold.ts`.

use dsh_prelude::serde_json::{self, Value};
use serde::{Deserialize, Serialize};

use crate::units::u072b::contract::{
    AssistantMessage, AssistantStreamRecord, ContentBlock, StatsUsage, StreamChunk,
    ToolResultMessage, UserMessage, stream_chunk_from_value,
};

/// One durable or client-only session event the statistics fold can consume.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionEvent {
    StepStart {
        seq: i64,
        time: f64,
        turn: i64,
        step: i64,
    },
    AssistantLiveChunk {
        seq: i64,
        time: f64,
        turn: i64,
        step: i64,
        chunk: StreamChunk,
    },
    AssistantAttempt {
        seq: i64,
        time: f64,
        turn: i64,
        step: i64,
        stream: Vec<AssistantStreamRecord>,
    },
    AssistantMessage {
        seq: i64,
        time: f64,
        turn: i64,
        step: i64,
        stream: Vec<AssistantStreamRecord>,
        message: AssistantMessage,
        usage: Option<StatsUsage>,
        interrupted: Option<bool>,
    },
    ToolCall {
        seq: i64,
        time: f64,
        turn: i64,
        step: i64,
        call_id: String,
        name: String,
        arguments: Value,
    },
    LlmRetry {
        seq: i64,
        time: f64,
        turn: i64,
        step: i64,
    },
    ToolPtcDispatchStart {
        seq: i64,
        time: f64,
        sub_call_id: String,
    },
    ToolPtcDispatch {
        seq: i64,
        time: f64,
        sub_call_id: String,
        name: String,
        arguments: Value,
        content: Vec<ContentBlock>,
        is_error: bool,
    },
    ToolResult {
        seq: i64,
        time: f64,
        turn: i64,
        step: i64,
        message: ToolResultMessage,
    },
    StepEnd {
        seq: i64,
        time: f64,
        turn: i64,
        step: i64,
    },
    /// Any event type the fold does not read.
    Other {
        seq: i64,
        time: f64,
        event_type: String,
        data: Value,
    },
}

impl SessionEvent {
    /// Event type discriminator as carried on the wire.
    pub fn event_type(&self) -> &'static str {
        match self {
            SessionEvent::StepStart { .. } => "step/start",
            SessionEvent::AssistantLiveChunk { .. } => "assistant/live-chunk",
            SessionEvent::AssistantAttempt { .. } => "assistant/attempt",
            SessionEvent::AssistantMessage { .. } => "assistant/message",
            SessionEvent::ToolCall { .. } => "tool/call",
            SessionEvent::LlmRetry { .. } => "llm/retry",
            SessionEvent::ToolPtcDispatchStart { .. } => "tool/ptc-dispatch-start",
            SessionEvent::ToolPtcDispatch { .. } => "tool/ptc-dispatch",
            SessionEvent::ToolResult { .. } => "tool/result",
            SessionEvent::StepEnd { .. } => "step/end",
            SessionEvent::Other { .. } => "other",
        }
    }

    pub fn seq(&self) -> i64 {
        match self {
            SessionEvent::StepStart { seq, .. }
            | SessionEvent::AssistantLiveChunk { seq, .. }
            | SessionEvent::AssistantAttempt { seq, .. }
            | SessionEvent::AssistantMessage { seq, .. }
            | SessionEvent::ToolCall { seq, .. }
            | SessionEvent::LlmRetry { seq, .. }
            | SessionEvent::ToolPtcDispatchStart { seq, .. }
            | SessionEvent::ToolPtcDispatch { seq, .. }
            | SessionEvent::ToolResult { seq, .. }
            | SessionEvent::StepEnd { seq, .. }
            | SessionEvent::Other { seq, .. } => *seq,
        }
    }

    pub fn time(&self) -> f64 {
        match self {
            SessionEvent::StepStart { time, .. }
            | SessionEvent::AssistantLiveChunk { time, .. }
            | SessionEvent::AssistantAttempt { time, .. }
            | SessionEvent::AssistantMessage { time, .. }
            | SessionEvent::ToolCall { time, .. }
            | SessionEvent::LlmRetry { time, .. }
            | SessionEvent::ToolPtcDispatchStart { time, .. }
            | SessionEvent::ToolPtcDispatch { time, .. }
            | SessionEvent::ToolResult { time, .. }
            | SessionEvent::StepEnd { time, .. }
            | SessionEvent::Other { time, .. } => *time,
        }
    }
}

fn field_i64(data: &Value, key: &str) -> i64 {
    data.get(key).and_then(Value::as_i64).unwrap_or(0)
}

fn field_value(data: &Value, key: &str) -> Value {
    data.get(key).cloned().unwrap_or(Value::Null)
}

impl<'de> Deserialize<'de> for SessionEvent {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        let event_type = value
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let seq = value.get("seq").and_then(Value::as_i64).unwrap_or(0);
        let time = value.get("time").and_then(Value::as_f64).unwrap_or(0.0);
        let empty = Value::Object(serde_json::Map::new());
        let data = value.get("data").unwrap_or(&empty);
        let turn = field_i64(data, "turn");
        let step = field_i64(data, "step");
        let event = match event_type.as_str() {
            "step/start" => SessionEvent::StepStart {
                seq,
                time,
                turn,
                step,
            },
            "assistant/live-chunk" => SessionEvent::AssistantLiveChunk {
                seq,
                time,
                turn,
                step,
                chunk: stream_chunk_from_value(field_value(data, "chunk")),
            },
            "assistant/attempt" => SessionEvent::AssistantAttempt {
                seq,
                time,
                turn,
                step,
                stream: serde_json::from_value(field_value(data, "stream")).unwrap_or_default(),
            },
            "assistant/message" => SessionEvent::AssistantMessage {
                seq,
                time,
                turn,
                step,
                stream: serde_json::from_value(field_value(data, "stream")).unwrap_or_default(),
                message: serde_json::from_value(field_value(data, "message"))
                    .unwrap_or(AssistantMessage { content: vec![] }),
                usage: data
                    .get("usage")
                    .cloned()
                    .and_then(|raw| serde_json::from_value::<StatsUsage>(raw).ok()),
                interrupted: data.get("interrupted").and_then(Value::as_bool),
            },
            "tool/call" => SessionEvent::ToolCall {
                seq,
                time,
                turn,
                step,
                call_id: data
                    .get("callId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                name: data
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                arguments: field_value(data, "arguments"),
            },
            "llm/retry" => SessionEvent::LlmRetry {
                seq,
                time,
                turn,
                step,
            },
            "tool/ptc-dispatch-start" => SessionEvent::ToolPtcDispatchStart {
                seq,
                time,
                sub_call_id: data
                    .get("subCallId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            },
            "tool/ptc-dispatch" => SessionEvent::ToolPtcDispatch {
                seq,
                time,
                sub_call_id: data
                    .get("subCallId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                name: data
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                arguments: field_value(data, "arguments"),
                content: serde_json::from_value(field_value(data, "content")).unwrap_or_default(),
                is_error: data
                    .get("isError")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            },
            "tool/result" => SessionEvent::ToolResult {
                seq,
                time,
                turn,
                step,
                message: serde_json::from_value(field_value(data, "message")).unwrap_or(
                    ToolResultMessage {
                        content: vec![],
                        source: crate::units::u072b::contract::MessageSource {
                            kind: "tool".to_string(),
                            call_id: None,
                        },
                        is_error: None,
                    },
                ),
            },
            "step/end" => SessionEvent::StepEnd {
                seq,
                time,
                turn,
                step,
            },
            _ => SessionEvent::Other {
                seq,
                time,
                event_type,
                data: data.clone(),
            },
        };
        Ok(event)
    }
}

impl Serialize for SessionEvent {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (seq, time) = (self.seq(), self.time());
        let (event_type, data) = match self {
            SessionEvent::StepStart { turn, step, .. } => (
                "step/start",
                serde_json::json!({ "turn": turn, "step": step }),
            ),
            SessionEvent::AssistantLiveChunk {
                turn, step, chunk, ..
            } => (
                "assistant/live-chunk",
                serde_json::json!({ "turn": turn, "step": step, "chunk": chunk }),
            ),
            SessionEvent::AssistantAttempt {
                turn, step, stream, ..
            } => (
                "assistant/attempt",
                serde_json::json!({ "turn": turn, "step": step, "stream": stream }),
            ),
            SessionEvent::AssistantMessage {
                turn,
                step,
                stream,
                message,
                usage,
                interrupted,
                ..
            } => (
                "assistant/message",
                serde_json::json!({
                    "turn": turn,
                    "step": step,
                    "stream": stream,
                    "message": message,
                    "usage": usage,
                    "interrupted": interrupted,
                }),
            ),
            SessionEvent::ToolCall {
                turn,
                step,
                call_id,
                name,
                arguments,
                ..
            } => (
                "tool/call",
                serde_json::json!({
                    "turn": turn,
                    "step": step,
                    "callId": call_id,
                    "name": name,
                    "arguments": arguments,
                }),
            ),
            SessionEvent::LlmRetry { turn, step, .. } => (
                "llm/retry",
                serde_json::json!({ "turn": turn, "step": step }),
            ),
            SessionEvent::ToolPtcDispatchStart { sub_call_id, .. } => (
                "tool/ptc-dispatch-start",
                serde_json::json!({ "subCallId": sub_call_id }),
            ),
            SessionEvent::ToolPtcDispatch {
                sub_call_id,
                name,
                arguments,
                content,
                is_error,
                ..
            } => (
                "tool/ptc-dispatch",
                serde_json::json!({
                    "subCallId": sub_call_id,
                    "name": name,
                    "arguments": arguments,
                    "content": content,
                    "isError": is_error,
                }),
            ),
            SessionEvent::ToolResult {
                turn,
                step,
                message,
                ..
            } => (
                "tool/result",
                serde_json::json!({ "turn": turn, "step": step, "message": message }),
            ),
            SessionEvent::StepEnd { turn, step, .. } => (
                "step/end",
                serde_json::json!({ "turn": turn, "step": step }),
            ),
            SessionEvent::Other {
                event_type, data, ..
            } => (event_type.as_str(), data.clone()),
        };
        serde_json::json!({
            "type": event_type,
            "seq": seq,
            "time": time,
            "data": data,
        })
        .serialize(serializer)
    }
}

/// User question helper input: the fold reads only content and source kind.
pub fn user_message(content: Vec<ContentBlock>, kind: &str) -> UserMessage {
    UserMessage {
        content,
        source: crate::units::u072b::contract::MessageSource {
            kind: kind.to_string(),
            call_id: None,
        },
    }
}
