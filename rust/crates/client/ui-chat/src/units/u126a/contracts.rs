//! Chat-owned contract types assigned to this unit.
//!
//! Most durable conversation records are shared with the transcript projection in
//! `u115a`; re-exporting them here keeps one wire/persistence representation.
//! The few records whose TypeScript declaration belongs exclusively to this unit
//! are defined locally with their exact camelCase wire shape.

use dsh_prelude::serde::{Deserialize, Serialize};

pub use crate::units::u115a::model::{
    AssistantBlock, AssistantMessageNode, AssistantTiming, ChatGroupTree, ChatNode, ChatNodeData,
    ChatVisibility, CommandNode, CommandOutcome, CommandOutcomeKind, CompactionSummaryNode,
    ContextMessageNode, ConversationLocation, ManualCompactionChatData, ProcessActivity,
    ProcessActivityCount, ProcessActivitySummary, ProcessGroupData, StepReading, ToolCallBlock,
    TurnContext, TurnEndReason, TurnProcessChatData, TurnProcessSpec, TurnStatus,
    UnknownSurfaceNode, aggregate_turn_token_usage, assistant_step_reading,
    has_assistant_reply_content, is_at_or_outside, is_subagent_delegation_tool,
    is_visible_chat_node, same_turn_process_spec, turn_process_always_open,
};

/// Categories a live tool call can report (`Exclude<ProcessActivity, 'context'>`).
pub fn running_process_activity(kind: ProcessActivity) -> Option<ProcessActivity> {
    (kind != ProcessActivity::Context).then_some(kind)
}

/// Complete system prompt card payload. This differs from generic context:
/// replacements carry only the complete prompt text plus the in-history update flag.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemPromptData {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<bool>,
}

/// Operation that started a new append-only model context.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConversationContextOriginKind {
    Compaction,
    Rewind,
    Rewrite,
}

/// One immutable model-context generation reconstructed from surface replacements.
/// `nodes` stays JSON at this cross-lane boundary because the authoritative native
/// conversation-node union is owned by the ui-conversation lane.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ConversationContext {
    /// Zero-based generation within the session; stable across later appends.
    pub id: u32,
    /// Previous generation in this session; absent for the initial context.
    pub parent_id: Option<u32>,
    /// Why this generation exists; absent for the initial context.
    pub origin: Option<ConversationContextOriginKind>,
    /// Event seq of the replacement that created this generation.
    pub origin_seq: Option<u64>,
    /// Unix epoch ms of the replacement that created this generation.
    pub created_at: Option<u64>,
    /// Latest request header observed in this generation, inherited until replaced.
    pub prompt: Option<dsh_prelude::serde_json::Value>,
    /// Final frozen nodes for historical generations, or current folded nodes for the tail.
    pub nodes: Vec<dsh_prelude::serde_json::Value>,
}

impl Default for ConversationContext {
    fn default() -> Self {
        Self {
            id: 0,
            parent_id: None,
            origin: None,
            origin_seq: None,
            created_at: None,
            prompt: None,
            nodes: Vec::new(),
        }
    }
}

/// Group-tree positions from the outermost inward, as a numeric depth oracle.
pub const fn chat_group_tree_depth(position: ChatGroupTree) -> u8 {
    match position {
        ChatGroupTree::Exchange => 0,
        ChatGroupTree::Input => 1,
        ChatGroupTree::Turn => 2,
        ChatGroupTree::Process => 3,
    }
}

/// The TypeScript helper accepts the node-shaped value; the shared native helper
/// already implements the same comparison. This wrapper keeps the oracle name at
/// this unit's boundary.
pub fn node_is_at_or_outside(node: &ChatNode, position: ChatGroupTree) -> bool {
    is_at_or_outside(node.group_tree, position)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_tree_depth_matches_outer_to_inner_order() {
        assert!(
            chat_group_tree_depth(ChatGroupTree::Exchange)
                < chat_group_tree_depth(ChatGroupTree::Input)
        );
        assert!(
            chat_group_tree_depth(ChatGroupTree::Input)
                < chat_group_tree_depth(ChatGroupTree::Turn)
        );
        assert!(
            chat_group_tree_depth(ChatGroupTree::Turn)
                < chat_group_tree_depth(ChatGroupTree::Process)
        );
    }

    #[test]
    fn running_activity_excludes_context_only() {
        assert_eq!(
            running_process_activity(ProcessActivity::Read),
            Some(ProcessActivity::Read)
        );
        assert_eq!(running_process_activity(ProcessActivity::Context), None);
    }
}
