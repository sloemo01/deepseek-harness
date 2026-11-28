//! Shared Chat node construction and coordinate helpers.

use serde_json::Value;

use crate::units::u115a::model::{ChatGroupTree, ChatVisibility};

use super::chat_nodes::{ChatNode, ChatNodeData};
use super::framework::{ChatSeq, ConversationLocation, ConversationNodeContext};

/// Relative positions in one durable event's seq neighborhood.
pub mod chat_synthetic_seq_offsets {
    pub const INTERRUPTED_ASSISTANT: f64 = -0.9;
    pub const INTERRUPTED_FOLLOWUP: f64 = -0.8;
    pub const PROCESS_CONTROL: f64 = -0.1;
    pub const MAX_TOKENS_NOTICE: f64 = 0.05;
    pub const FINALIZED_FOLLOWUP: f64 = 0.1;
}

/// Resolve one Context's best currently loaded event Location.
pub fn context_location<State>(context: &ConversationNodeContext<State>) -> ConversationLocation {
    context.location()
}

/// Read the Turn and Step a Location resolves to.
pub fn location_coordinates(location: &ConversationLocation) -> (Option<u32>, Option<u32>) {
    location.coordinates()
}

/// Optional Location/visibility/group-tree overrides used by `chat_node`.
#[derive(Clone, Debug, Default)]
pub struct ChatNodeOptions {
    pub location: Option<ConversationLocation>,
    pub visibility: Option<ChatVisibility>,
    pub group_tree: Option<ChatGroupTree>,
}

impl ChatNodeOptions {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn location(mut self, location: ConversationLocation) -> Self {
        self.location = Some(location);
        self
    }

    pub fn visibility(mut self, visibility: ChatVisibility) -> Self {
        self.visibility = Some(visibility);
        self
    }

    pub fn group_tree(mut self, group_tree: ChatGroupTree) -> Self {
        self.group_tree = Some(group_tree);
        self
    }
}

/// Build one final Chat target Node with the engine-owned stable key.
pub fn chat_node<State>(
    context: &ConversationNodeContext<State>,
    anchor_seq: ChatSeq,
    data: ChatNodeData,
    options: ChatNodeOptions,
) -> ChatNode {
    let kind = data.kind().to_owned();
    ChatNode {
        key: context.key.clone(),
        kind,
        id: context.id.clone(),
        target: "chat".to_owned(),
        anchor_seq,
        location: options
            .location
            .unwrap_or_else(|| context_location(context)),
        visibility: options.visibility.unwrap_or(ChatVisibility::Visible),
        group_tree: options.group_tree,
        data,
    }
}

/// Read a finite non-negative integer from a structurally narrowed payload.
pub fn coordinate(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| {
        value
            .as_f64()
            .and_then(|n| (n.fract() == 0.0 && n >= 0.0).then_some(n as u64))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn coordinate_accepts_only_non_negative_integer_values() {
        assert_eq!(coordinate(&json!(3)), Some(3));
        assert_eq!(coordinate(&json!(3.0)), Some(3));
        assert_eq!(coordinate(&json!(-1)), None);
        assert_eq!(coordinate(&json!(0.5)), None);
        assert_eq!(coordinate(&json!("3")), None);
    }
}
