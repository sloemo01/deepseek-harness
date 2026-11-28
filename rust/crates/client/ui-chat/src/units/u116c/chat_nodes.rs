//! Chat renderer node contract (`client/contract/chat-nodes.ts`).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::units::u115a::model::{
    AssistantChatData, ChatGroupTree, CommandNode, CompactionSummaryNode, ContextMessageNode,
    ManualCompactionChatData, SteeringMessageNode, ToolCallBlock, ToolChatData, TurnErrorNode,
    TurnMaxTokensNode, TurnProcessChatData, TurnTailChatData, TurnTokenUsage, TurnTokenUsageRoute,
    UnknownSurfaceNode, UserMessageNode,
};

use super::framework::{ChatSeq, ConversationLocation};

pub use crate::units::u115a::model::{ChatVisibility, is_visible_chat_node};
pub use crate::units::u115a::model::{is_running_tool, is_settled_tool};

/// Automatic compaction progress or committed checkpoint payload.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CompactionChatData {
    Summary(CompactionSummaryNode),
    Progress(CompactionProgress),
}

/// Progress without a committed summary; terminal states never animate.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename = "compaction-progress")]
pub struct CompactionProgress {
    pub status: CompactionProgressStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CompactionProgressStatus {
    Running,
    Interrupted,
    Ended,
}

/// System-prompt card payload.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SystemPromptChatData {
    pub text: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub update: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// Durable notice that a closed failed step is waiting for a model-request retry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelRetryNode {
    pub seq: u64,
    pub time: u64,
    pub retry_id: String,
    pub turn: u32,
    pub step: u32,
    pub provider: String,
    pub mode: String,
    pub policy_key: String,
    pub retry: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_retries: Option<u32>,
    pub delay_ms: u64,
    /// Provider failure JSON; producer-owned extensions are preserved.
    pub failure: Value,
    pub retry_state: ModelRetryLifecycle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ModelRetryLifecycle {
    Scheduled,
    Started,
    Cancelled,
}

/// One durable retry chain rendered as a single row.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RetryChatData {
    pub attempts: Vec<ModelRetryNode>,
    pub current: ModelRetryNode,
}

/// Merge-extensible renderer payload. Variants cover the shipped Chat business modules.
#[derive(Clone, Debug, PartialEq)]
pub enum ChatNodeData {
    User(UserMessageNode),
    Steering(SteeringMessageNode),
    AssistantStep(AssistantChatData),
    ToolCall(ToolChatData),
    Command(CommandNode),
    ManualCompaction(ManualCompactionChatData),
    Compaction(CompactionChatData),
    Context(ContextMessageNode),
    ModelRetry(RetryChatData),
    TurnError(TurnErrorNode),
    TurnMaxTokens(TurnMaxTokensNode),
    TurnTail(TurnTailChatData),
    TurnProcess(TurnProcessChatData),
    SystemPrompt(SystemPromptChatData),
    TurnTrigger(Value),
    InheritedHistory(Value),
    Unknown(UnknownSurfaceNode),
}

impl ChatNodeData {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::User(_) => "user",
            Self::Steering(_) => "steering",
            Self::AssistantStep(_) => "assistant-step",
            Self::ToolCall(_) => "tool-call",
            Self::Command(_) => "command",
            Self::ManualCompaction(_) => "manual-compaction",
            Self::Compaction(_) => "compaction",
            Self::Context(_) => "context",
            Self::ModelRetry(_) => "model-retry",
            Self::TurnError(_) => "turn-error",
            Self::TurnMaxTokens(_) => "turn-max-tokens",
            Self::TurnTail(_) => "turn-tail",
            Self::TurnProcess(_) => "turn-process",
            Self::SystemPrompt(_) => "system-prompt",
            Self::TurnTrigger(_) => "turn-trigger",
            Self::InheritedHistory(_) => "inherited-history",
            Self::Unknown(_) => "unknown",
        }
    }
}

/// Final Chat render unit produced by a Chat business Definition.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatNode {
    pub key: String,
    pub kind: String,
    pub id: String,
    pub target: String,
    pub anchor_seq: ChatSeq,
    pub location: ConversationLocation,
    pub visibility: ChatVisibility,
    pub group_tree: Option<ChatGroupTree>,
    pub data: ChatNodeData,
}

impl ChatNode {
    pub fn is_visible(&self) -> bool {
        if self.visibility != ChatVisibility::Visible || self.kind == "system-prompt" {
            return false;
        }
        if let ChatNodeData::Command(command) = &self.data {
            if command.name.as_deref() == Some("permission") {
                return false;
            }
            if command.name.as_deref() == Some("team")
                && command.outcome.as_ref().map(|outcome| outcome.kind)
                    != Some(crate::units::u115a::model::CommandOutcomeKind::Error)
            {
                let selection = command.args.as_deref().unwrap_or("").trim();
                if selection == "on" || selection == "off" {
                    return false;
                }
            }
        }
        true
    }

    pub fn turn(&self) -> Option<u32> {
        self.location.coordinates().0
    }
}

/// One loaded Turn projected into the compact Chat navigation rail.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnNavigationItem {
    pub turn: u32,
    pub anchor_key: String,
    pub prompt: String,
    pub response: String,
}

/// Cross-Node presentation facts derived for one Turn process.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatTurnProcessPresentation {
    pub turn: u32,
    pub spec: TurnProcessChatData,
    pub turn_started: bool,
    pub turn_closed: bool,
    pub has_external_process: bool,
    pub has_non_reply_process: bool,
    pub has_interleaved_input: bool,
}

/// Stable live Location index for Chat nodes.
#[derive(Clone, Debug, Default)]
pub struct ChatLocationNodeIndex {
    turns: std::collections::BTreeMap<u32, Vec<String>>,
}

impl ChatLocationNodeIndex {
    pub fn from_order_nodes(
        order: &[String],
        nodes: &std::collections::BTreeMap<String, ChatNode>,
    ) -> Self {
        let mut turns: std::collections::BTreeMap<u32, Vec<String>> = Default::default();
        for key in order {
            let Some(node) = nodes.get(key) else { continue };
            if let Some(turn) = node.turn() {
                turns.entry(turn).or_default().push(key.clone());
            }
        }
        Self { turns }
    }

    pub fn get_turn(&self, turn: u32) -> &[String] {
        self.turns.get(&turn).map_or(&[], Vec::as_slice)
    }
}

pub type ChatNodeStore = std::collections::BTreeMap<String, ChatNode>;

pub type AssistantChatDataContract = AssistantChatData;
pub type FinalAssistantChatData = AssistantChatData;
pub type ToolChatDataContract = ToolChatData;
pub type RetryChatDataContract = RetryChatData;
pub type TurnTokenUsageContract = TurnTokenUsage;
pub type TurnTokenUsageRouteContract = TurnTokenUsageRoute;
pub type TurnProcessSpec = TurnProcessChatData;
