//! Finalized Conversation node records (`contract/records.ts`).
//!
//! These records are the target-neutral products of the conversation assembler.
//! Content blocks, source objects, usage, metadata, and image references retain
//! their canonical JSON representation because those contracts are owned by the
//! session/model/attachment layers. Lazy tool arguments use the already
//! migrated `PartialArguments` implementation unchanged.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_ui_prelude::serde_json::Value;
use dsh_util_values::units::u079c::PartialArguments;

pub type CommandId = String;
pub type MessageId = String;
pub type ContentBlock = Value;
pub type ImageAttachmentRef = Value;

/// Request configuration recorded for one provider call.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantRequestConfig {
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stop: Vec<String>,
}

/// Stable provider/model identity reported for one completed request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantProviderMetadataView {
    pub provider: String,
    pub model: String,
}

/// Assistant content blocks sorted by what a UI target presents.
#[derive(Clone, Debug, PartialEq)]
pub enum AssistantBlock {
    Text {
        text: String,
    },
    Reasoning {
        text: String,
    },
    Image {
        attachment: ImageAttachmentRef,
    },
    ToolCall {
        call_id: String,
        name: String,
        args_raw: String,
    },
    Other {
        block: Value,
    },
}

/// A finalized user message.
#[derive(Clone, Debug, PartialEq)]
pub struct UserMessageNode {
    pub message_id: Option<MessageId>,
    pub seq: u64,
    /// Unix epoch milliseconds from the source session event.
    pub time: i64,
    pub content: Vec<ContentBlock>,
    pub source: Value,
}

/// Recorded boundaries used to derive assistant latency and throughput.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AssistantTiming {
    pub step_start_time: Option<i64>,
    pub first_token_time: Option<i64>,
    pub completed_time: i64,
}

/// A finalized assistant message or interruption-frozen streaming prefix.
#[derive(Clone, Debug, PartialEq)]
pub struct AssistantMessageNode {
    pub seq: u64,
    pub message_id: Option<MessageId>,
    pub time: i64,
    pub turn: u64,
    pub step: u64,
    pub blocks: Vec<AssistantBlock>,
    pub usage: Option<Value>,
    pub provider_metadata: Option<AssistantProviderMetadataView>,
    pub request_config: Option<AssistantRequestConfig>,
    pub timing: Option<AssistantTiming>,
    pub interrupted: bool,
}

/// A human message admitted from the next-step inbox while a turn was running.
#[derive(Clone, Debug, PartialEq)]
pub struct SteeringMessageNode {
    pub message_id: MessageId,
    pub seq: u64,
    pub time: i64,
    pub content: Vec<ContentBlock>,
    pub source: Value,
}

/// Which model-facing role a logged non-user message plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ContextRole {
    Inject,
    Recall,
}

/// Role and producer name projected from a durable context source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContextProducerView {
    pub role: ContextRole,
    pub label: Option<String>,
}

/// Producer-declared information forms supported by this UI version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KnownContextForm {
    Instructions,
    Catalog,
    Snapshot,
    Notice,
    Relay,
    Recall,
}

/// A context/system injection surfaced in the flow.
#[derive(Clone, Debug, PartialEq)]
pub struct ContextMessageNode {
    pub seq: u64,
    pub time: i64,
    pub content: Vec<ContentBlock>,
    pub source: Value,
    pub producer: ContextProducerView,
    pub form: Option<KnownContextForm>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RetryState {
    Scheduled,
    Started,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LlmRetryMode {
    Normal,
    Always,
}

/// Durable notice that a closed failed step is waiting for a model retry.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelRetryNode {
    pub retry_id: String,
    pub turn: u64,
    pub step: u64,
    pub provider: String,
    pub mode: LlmRetryMode,
    pub policy_key: String,
    pub retry: u64,
    pub max_retries: Option<u64>,
    pub delay_ms: u64,
    /// Canonical `LlmFailure` payload owned by the LLM layer.
    pub failure: Value,
    pub seq: u64,
    pub time: i64,
    pub retry_state: RetryState,
}

/// Durable terminal notice for a turn that ended with an error, sign-out
/// cancellation, or DSH-stop interruption.
#[derive(Clone, Debug, PartialEq)]
pub struct TurnErrorNode {
    pub seq: u64,
    pub time: i64,
    pub turn: u64,
    pub step: u64,
    pub message: String,
    pub code: Option<String>,
}

/// Durable notice for a turn ended by the per-request output-token cap.
#[derive(Clone, Debug, PartialEq)]
pub struct TurnMaxTokensNode {
    pub seq: u64,
    pub time: i64,
    pub turn: u64,
    pub step: u64,
}

/// Lazy top-level argument readers shared by preparing, start, and result.
pub type ToolArgs = PartialArguments;

/// A tool result paired (when in-window) with its call head.
#[derive(Clone, Debug)]
pub struct ToolResultNode {
    pub seq: u64,
    pub time: i64,
    pub call_id: String,
    pub parent_call_id: Option<String>,
    pub name: String,
    pub args: ToolArgs,
    pub call: Option<ToolCallHeadSummary>,
    pub call_time: Option<i64>,
    pub content: Vec<ContentBlock>,
    pub is_error: bool,
    pub error: Option<ToolFailure>,
    pub meta: Option<Value>,
    pub sub_calls: Vec<ToolCallBlock>,
}

/// Call head backfilled from an in-window `tool/call`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolCallHeadSummary {
    pub name: String,
    pub args_raw: String,
}

/// Failure identity carried outside model content on a failed tool result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolFailure {
    pub name: String,
    pub code: String,
    pub reason: Option<String>,
}

/// One landed compaction, marked at the checkpoint's own log position.
#[derive(Clone, Debug, PartialEq)]
pub struct CompactionSummaryNode {
    pub seq: u64,
    pub time: i64,
    pub summary_event_seq: Option<u64>,
    pub shadowed_item_count: Option<u64>,
    pub shadowed_token_count: Option<u64>,
}

/// Fallback for unclaimed append-surface events.
#[derive(Clone, Debug, PartialEq)]
pub struct UnknownSurfaceNode {
    pub seq: u64,
    pub time: i64,
    pub event_type: String,
    pub data: Value,
}

/// Settlement outcome of one slash command.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandOutcome {
    pub kind: CommandOutcomeKind,
    pub text: Option<String>,
    pub source_event_seq: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CommandOutcomeKind {
    Success,
    Error,
}

/// One slash-command lifecycle folded from its run/done pair.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandNode {
    pub seq: u64,
    pub time: i64,
    pub command_id: CommandId,
    pub name: Option<String>,
    /// Verbatim raw input after the command name, including whitespace.
    pub args: Option<String>,
    pub outcome: Option<CommandOutcome>,
}

/// Finalized conversation node union; `seq` is the stable presentation key.
#[derive(Clone, Debug)]
pub enum ConversationNode {
    User(UserMessageNode),
    Assistant(AssistantMessageNode),
    Steering(SteeringMessageNode),
    Context(ContextMessageNode),
    ModelRetry(ModelRetryNode),
    TurnError(TurnErrorNode),
    TurnMaxTokens(TurnMaxTokensNode),
    ToolResult(ToolResultNode),
    Command(CommandNode),
    Compaction(CompactionSummaryNode),
    Unknown(UnknownSurfaceNode),
}

impl ConversationNode {
    pub fn seq(&self) -> u64 {
        match self {
            Self::User(node) => node.seq,
            Self::Assistant(node) => node.seq,
            Self::Steering(node) => node.seq,
            Self::Context(node) => node.seq,
            Self::ModelRetry(node) => node.seq,
            Self::TurnError(node) => node.seq,
            Self::TurnMaxTokens(node) => node.seq,
            Self::ToolResult(node) => node.seq,
            Self::Command(node) => node.seq,
            Self::Compaction(node) => node.seq,
            Self::Unknown(node) => node.seq,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::User(_) => "user",
            Self::Assistant(_) => "assistant",
            Self::Steering(_) => "steering",
            Self::Context(_) => "context",
            Self::ModelRetry(_) => "model-retry",
            Self::TurnError(_) => "turn-error",
            Self::TurnMaxTokens(_) => "turn-max-tokens",
            Self::ToolResult(_) => "tool-result",
            Self::Command(_) => "command",
            Self::Compaction(_) => "compaction",
            Self::Unknown(_) => "unknown",
        }
    }
}

/// Identity and placement shared by tool preparation and dispatch.
#[derive(Clone, Debug)]
pub struct ToolCallHead {
    pub call_id: String,
    pub parent_call_id: Option<String>,
    pub name: String,
    pub turn: u64,
    pub step: u64,
    pub time: i64,
    pub sub_calls: Vec<ToolCallBlock>,
    pub args: ToolArgs,
}

/// A named model call whose complete arguments are not yet available.
#[derive(Clone, Debug)]
pub struct PreparingToolCall {
    pub head: ToolCallHead,
}

/// A dispatched tool call with complete arguments and no result yet.
#[derive(Clone, Debug)]
pub struct StartedToolCall {
    pub head: ToolCallHead,
    pub args_raw: String,
}

/// A tool still preparing or awaiting its result.
#[derive(Clone, Debug)]
pub enum RunningToolCall {
    Preparing(PreparingToolCall),
    Started(StartedToolCall),
}

/// One preparing, dispatched, or settled call, recursively owning children.
#[derive(Clone, Debug)]
pub enum ToolCallBlock {
    Preparing(PreparingToolCall),
    Started(StartedToolCall),
    Result(ToolResultNode),
}

impl ToolCallBlock {
    pub fn call_id(&self) -> &str {
        match self {
            Self::Preparing(call) => &call.head.call_id,
            Self::Started(call) => &call.head.call_id,
            Self::Result(result) => &result.call_id,
        }
    }
}

/// In-progress assistant output (chunk accumulator product).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartialAssistant {
    pub turn: u64,
    pub step: u64,
    pub blocks: Vec<AssistantBlock>,
}
