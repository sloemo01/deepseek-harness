//! Minimal durable Session event envelope shared by Chat node folding.
//!
//! The full session crate owns event persistence. Chat only reads this stable
//! wire shape, including the surface marker that distinguishes append-origin
//! transcript material from model-only replacement copies.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Durable event envelope consumed by Chat projections.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionEvent {
    #[serde(rename = "type")]
    pub event_type: String,
    pub seq: u64,
    /// Unix epoch milliseconds.
    pub time: u64,
    #[serde(default)]
    pub data: Value,
    /// Surface operation for message-producing events. The wire values are
    /// `"append"` or `{ "op": "replace", "startSeq": n, "endSeq": n }`.
    #[serde(default, rename = "surfaceOp")]
    pub surface_op: Option<Value>,
}

impl SessionEvent {
    pub fn new(event_type: impl Into<String>, seq: u64, time: u64, data: Value) -> Self {
        Self {
            event_type: event_type.into(),
            seq,
            time,
            data,
            surface_op: None,
        }
    }

    pub fn with_surface_op(mut self, surface_op: Value) -> Self {
        self.surface_op = Some(surface_op);
        self
    }

    /// Whether this type can join the model-visible surface.
    pub fn surface_eligible_type(&self) -> bool {
        matches!(
            self.event_type.as_str(),
            "system/message"
                | "developer/message"
                | "user/message"
                | "assistant/message"
                | "tool/result"
        )
    }

    /// Whether both type and marker identify a surface event.
    pub fn is_surface_event(&self) -> bool {
        self.surface_eligible_type() && self.surface_op.is_some()
    }

    /// Append-origin events entered the surface at their own log position.
    pub fn is_append_surface_event(&self) -> bool {
        self.is_surface_event()
            && self
                .surface_op
                .as_ref()
                .is_some_and(|op| op.as_str() == Some("append"))
    }

    /// Replacement events shadow existing surface ranges and are model-only copies.
    pub fn is_replacement_surface_event(&self) -> bool {
        self.is_surface_event() && !self.is_append_surface_event()
    }
}

/// One event matched into a node lifecycle. Location is intentionally carried
/// by the conversation assembler integration; pure folding needs only the
/// event plus the stable lifecycle role.
#[derive(Clone, Debug, PartialEq)]
pub struct ConversationMatch {
    pub event: SessionEvent,
    pub role: ConversationMatchRole,
}

impl ConversationMatch {
    pub fn start(event: SessionEvent) -> Self {
        Self {
            event,
            role: ConversationMatchRole::Start,
        }
    }

    pub fn update(event: SessionEvent) -> Self {
        Self {
            event,
            role: ConversationMatchRole::Update,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConversationMatchRole {
    Start,
    Update,
}

/// Definition match result: stable object identity plus lifecycle role.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConversationMatchResult {
    pub id: String,
    pub role: ConversationMatchRole,
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn surface_marker_distinguishes_append_and_replacement() {
        let event =
            SessionEvent::new("user/message", 1, 1, json!({})).with_surface_op(json!("append"));
        assert!(event.is_append_surface_event());
        assert!(!event.is_replacement_surface_event());
        let replacement = event.with_surface_op(json!({"op":"replace","startSeq":1,"endSeq":2}));
        assert!(replacement.is_replacement_surface_event());
    }
}
