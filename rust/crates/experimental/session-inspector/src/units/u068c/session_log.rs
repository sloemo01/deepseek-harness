//! Raw Session-log targeting and projection contracts.
//!
//! The stream folding, Turn/Step grouping, compact Assistant expansion, incremental
//! window acceptance, settlement identity preservation, and row-record storage are
//! shared with the already migrated Inspector table core in `u068b`. This module
//! owns the exact log-to-Chat coordinate mapping required by this unit and fixes
//! the block-end tool-call condition to match the TypeScript oracle precisely.

use serde_json::Value;

pub use crate::units::u068b::session_log::{
    InspectorEventWindow, InspectorLogChange, InspectorLogEntry, InspectorSessionEvent,
    SessionLogAnchor, SessionLogModel,
};
pub use crate::units::u068b::stream::{
    AssistantLogStream, AssistantStreamAppend, AssistantStreamRecord, SessionLogGroups,
    StreamChunk, TimedStreamChunk, expand_assistant_stream,
};

use super::reveal_target::InspectorChatTarget;

fn part_of(chunk: Option<&StreamChunk>) -> Option<&'static str> {
    match chunk {
        Some(StreamChunk::ReasoningDelta { .. }) => Some("reasoning"),
        Some(StreamChunk::TextDelta { .. }) => Some("response"),
        Some(StreamChunk::BlockStart { block_type, .. }) => match block_type.as_str() {
            "reasoning" => Some("reasoning"),
            "text" => Some("response"),
            _ => None,
        },
        Some(StreamChunk::BlockEnd { block, .. }) => {
            match block.get("type").and_then(Value::as_str) {
                Some("reasoning") => Some("reasoning"),
                Some("text") => Some("response"),
                _ => None,
            }
        }
        _ => None,
    }
}

fn number(data: &Value, key: &str) -> Option<u64> {
    data.get(key).and_then(Value::as_u64)
}

fn string(data: &Value, key: &str) -> Option<String> {
    data.get(key).and_then(Value::as_str).map(str::to_owned)
}

/// Describe a raw log record without reading another view's model or scene.
/// Coordinates remain the original event coordinates; tool-call identity falls
/// back through the exact oracle order: call/result/subcall, stream tool delta,
/// then a tool-call block end.
pub fn session_log_chat_target(anchor: &SessionLogAnchor) -> InspectorChatTarget {
    let event = &anchor.event;
    let data = &event.data;
    let chunk = anchor.chunk.as_ref();
    let mut call_id = match event.kind.as_str() {
        "tool/call" => string(data, "callId"),
        "tool/result" => data
            .get("message")
            .and_then(|message| message.get("source"))
            .and_then(|source| source.get("callId"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        _ => string(data, "subCallId"),
    };
    if call_id.is_none() {
        call_id = match chunk {
            Some(StreamChunk::ToolCallDelta { id, .. }) => Some(id.clone()),
            Some(StreamChunk::BlockEnd { block, .. })
                if block.get("type").and_then(Value::as_str) == Some("tool-call") =>
            {
                block.get("id").and_then(Value::as_str).map(str::to_owned)
            }
            _ => None,
        };
    }
    let supplied_root = string(data, "rootCallId");
    let root_call_id = supplied_root.or_else(|| call_id.clone());
    InspectorChatTarget {
        anchor_seq: Some(event.seq),
        node_kind: matches!(
            event.kind.as_str(),
            "assistant/message" | "assistant/attempt" | "assistant/live-chunk"
        )
        .then(|| "assistant-step".to_owned()),
        turn: number(data, "turn"),
        step: number(data, "step"),
        call_id: call_id.clone(),
        root_call_id: root_call_id.filter(|root| Some(root) != call_id.as_ref()),
        group_part: part_of(chunk).map(str::to_owned),
        ..InspectorChatTarget::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: &str, seq: u64, data: Value) -> InspectorSessionEvent {
        InspectorSessionEvent {
            seq,
            kind: kind.to_owned(),
            time: 0.0,
            data,
        }
    }

    #[test]
    fn ordinary_events_keep_only_the_anchor() {
        let anchor = SessionLogAnchor {
            event: event("session/start", 10, serde_json::json!({})),
            chunk: None,
        };
        assert_eq!(
            session_log_chat_target(&anchor),
            InspectorChatTarget {
                anchor_seq: Some(10),
                ..Default::default()
            }
        );
    }

    #[test]
    fn tool_result_reads_nested_source_and_coordinates() {
        let anchor = SessionLogAnchor {
            event: event(
                "tool/result",
                10,
                serde_json::json!({
                    "turn": 1,
                    "step": 1,
                    "message": { "source": { "callId": "call" } }
                }),
            ),
            chunk: None,
        };
        let target = session_log_chat_target(&anchor);
        assert_eq!(target.call_id.as_deref(), Some("call"));
        assert_eq!(target.turn, Some(1));
        assert_eq!(target.step, Some(1));
    }

    #[test]
    fn stream_parts_and_tool_fallbacks_match_the_wire_protocol() {
        let base = event(
            "assistant/message",
            3,
            serde_json::json!({"turn": 1, "step": 1}),
        );
        let reasoning = SessionLogAnchor {
            event: base.clone(),
            chunk: Some(StreamChunk::ReasoningDelta {
                index: 0,
                text: "thinking".into(),
            }),
        };
        assert_eq!(
            session_log_chat_target(&reasoning).group_part.as_deref(),
            Some("reasoning")
        );
        let text_block = SessionLogAnchor {
            event: base.clone(),
            chunk: Some(StreamChunk::BlockStart {
                index: 0,
                block_type: "text".into(),
            }),
        };
        assert_eq!(
            session_log_chat_target(&text_block).group_part.as_deref(),
            Some("response")
        );
        let tool_end = SessionLogAnchor {
            event: base,
            chunk: Some(StreamChunk::BlockEnd {
                index: 1,
                block: serde_json::json!({"type": "tool-call", "id": "tool-id"}),
            }),
        };
        assert_eq!(
            session_log_chat_target(&tool_end).call_id.as_deref(),
            Some("tool-id")
        );
    }

    #[test]
    fn non_tool_block_end_does_not_invent_call_identity() {
        let anchor = SessionLogAnchor {
            event: event("assistant/message", 3, serde_json::json!({})),
            chunk: Some(StreamChunk::BlockEnd {
                index: 1,
                block: serde_json::json!({"type": "text", "id": "not-a-call"}),
            }),
        };
        assert_eq!(session_log_chat_target(&anchor).call_id, None);
    }

    #[test]
    fn distinct_root_call_is_retained() {
        let anchor = SessionLogAnchor {
            event: event(
                "tool/call",
                20,
                serde_json::json!({"callId": "child", "rootCallId": "root"}),
            ),
            chunk: None,
        };
        let target = session_log_chat_target(&anchor);
        assert_eq!(target.call_id.as_deref(), Some("child"));
        assert_eq!(target.root_call_id.as_deref(), Some("root"));
    }
}
