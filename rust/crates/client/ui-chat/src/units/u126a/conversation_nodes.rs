//! Conversation-node definition facades, fallback matching, and render keys.

use crate::units::u115a::model::{ChatGroupTree, UnknownSurfaceNode};
use dsh_ui_prelude::serde::{Deserialize, Serialize};
use dsh_ui_prelude::serde_json::Value;

/// Mode-independent transcript rendering reference.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum RenderEntry {
    Node {
        key: String,
        #[serde(default)]
        group_part: Option<String>,
    },
    Group {
        key: String,
    },
}

/// Exact collision-free React key serialized by `render-entry.ts`.
pub fn chat_render_key(entry: &RenderEntry) -> String {
    match entry {
        RenderEntry::Node { key, group_part } => {
            dsh_ui_prelude::serde_json::to_string(&serde_json::json!(["node", key, group_part]))
                .unwrap()
        }
        RenderEntry::Group { key } => {
            dsh_ui_prelude::serde_json::to_string(&serde_json::json!(["group", key])).unwrap()
        }
    }
}

/// Minimal durable event facts used by append-surface definitions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSurfaceEvent {
    pub seq: u64,
    pub time: u64,
    #[serde(rename = "type")]
    pub event_type: String,
    pub data: Value,
}

/// Exact append-surface protocol: one of the surface-producing event types with
/// an explicit `surfaceOp: "append"`. Missing surface operations never claim UI.
pub fn is_append_surface_event(event: &SessionSurfaceEvent) -> bool {
    matches!(
        event.event_type.as_str(),
        "system/message"
            | "developer/message"
            | "user/message"
            | "assistant/message"
            | "tool/result"
    ) && event.data.get("surfaceOp").is_some_and(Value::is_string)
        && event.data.get("surfaceOp").and_then(Value::as_str) == Some("append")
}

/// Match one unclaimed append-surface event for the unknown fallback. Live
/// assistant chunks are explicitly excluded because streaming presentation owns them.
pub fn match_unknown_fallback(event: &SessionSurfaceEvent) -> Option<(String, &'static str)> {
    (event.event_type != "assistant/live-chunk" && is_append_surface_event(event))
        .then(|| (event.seq.to_string(), "start"))
}

/// Materialize the durable unknown-surface fallback node.
pub fn unknown_fallback_node(event: &SessionSurfaceEvent) -> Option<UnknownSurfaceNode> {
    match_unknown_fallback(event)?;
    Some(UnknownSurfaceNode {
        seq: event.seq,
        time: event.time,
        event_type: event.event_type.clone(),
        data: event.data.clone(),
    })
}

/// Latest inherited end-seed marker in the loaded window; a cut inside a Turn is
/// intentionally grouped at `turn` depth so it stays outside process disclosure.
pub fn inherited_history_match(events: &[SessionSurfaceEvent]) -> Option<(u64, ChatGroupTree)> {
    events
        .iter()
        .rev()
        .find(|event| {
            event.event_type == "session/end-seed"
                && event.data.get("inherited") == Some(&Value::Bool(true))
        })
        .map(|event| (event.seq, ChatGroupTree::Turn))
}

/// Registration order is observable because fallback capture and equal-priority
/// grouping both depend on it.
pub const CONVERSATION_NODE_REGISTRATION_ORDER: &[&str] = &[
    "inbox",
    "message",
    "request-prompt",
    "assistant",
    "turn-process",
    "tool",
    "command",
    "compaction",
    "inherited-history",
    "retry",
    "turn-error",
    "turn-max-tokens",
    "turn-tail",
    "unknown-fallback",
    "chat-view",
    "process-groups",
];

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_ui_prelude::serde_json::json;

    #[test]
    fn render_key_is_json_array_with_null_group_part() {
        assert_eq!(
            chat_render_key(&RenderEntry::Node {
                key: "k".into(),
                group_part: None
            }),
            "[\"node\",\"k\",null]",
        );
        assert_eq!(
            chat_render_key(&RenderEntry::Group { key: "g".into() }),
            "[\"group\",\"g\"]"
        );
    }

    #[test]
    fn unknown_fallback_claims_append_surfaces_except_live_chunks() {
        let event = SessionSurfaceEvent {
            seq: 4,
            time: 1,
            event_type: "assistant/message".into(),
            data: json!({"surfaceOp":"append"}),
        };
        assert!(match_unknown_fallback(&event).is_some());
        let live = SessionSurfaceEvent {
            event_type: "assistant/live-chunk".into(),
            ..event.clone()
        };
        assert!(match_unknown_fallback(&live).is_none());
        let merge = SessionSurfaceEvent {
            data: json!({"surfaceOp":"patch"}),
            ..event
        };
        assert!(match_unknown_fallback(&merge).is_none());
    }

    #[test]
    fn inherited_history_uses_latest_marker_at_turn_depth() {
        let events = vec![
            SessionSurfaceEvent {
                seq: 1,
                time: 0,
                event_type: "session/end-seed".into(),
                data: json!({"inherited":true}),
            },
            SessionSurfaceEvent {
                seq: 7,
                time: 0,
                event_type: "session/end-seed".into(),
                data: json!({"inherited":true}),
            },
        ];
        assert_eq!(
            inherited_history_match(&events),
            Some((7, ChatGroupTree::Turn))
        );
    }
}
