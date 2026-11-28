//! Narrow documented facades for the cross-lane conversation model. The
//! Trajectory fold reads conversation nodes, request views, and prompt
//! snapshots owned by `dsh-client-ui-conversation`; these types mirror exactly
//! the fields the fold consumes, in the same wire vocabulary, so the owner
//! crate can construct them without either crate depending on the other's
//! internals during the migration.

use dsh_prelude::serde_json::Value as JsonValue;

use super::event_projection::AssistantBlock;

/// Assistant timing facts: step start and first-token instants.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct AssistantTiming {
    /// Step start, unix epoch milliseconds.
    pub step_start_time: Option<f64>,
    /// First token, unix epoch milliseconds.
    pub first_token_time: Option<f64>,
}

/// Where one event sits in the conversation structure. `step` is set exactly
/// when the event belongs inside one assistant step rather than to the turn.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct ConversationLocation {
    /// The 1-based turn.
    pub turn: u32,
    /// The 1-based step inside the turn, when step-scoped.
    pub step: Option<u32>,
}

/// One finalized assistant message in the log.
#[derive(Clone, PartialEq, Debug)]
pub struct AssistantMessageNode {
    /// The event seq.
    pub seq: u64,
    /// Completion, unix epoch milliseconds.
    pub time: f64,
    /// The 1-based turn.
    pub turn: u32,
    /// The 1-based step.
    pub step: u32,
    /// The finalized content blocks.
    pub blocks: Vec<AssistantBlock>,
    /// Usage facts, as raw JSON matching the provider vocabulary.
    pub usage: Option<JsonValue>,
    /// Timing facts, when recorded.
    pub timing: Option<AssistantTiming>,
    /// Whether output was interrupted.
    pub interrupted: bool,
}

/// A call reference carried by a settled tool result.
#[derive(Clone, PartialEq, Debug)]
pub struct ToolCallRef {
    /// The tool name.
    pub name: String,
    /// Raw argument JSON text.
    pub args_raw: String,
}

/// A durable tool failure.
#[derive(Clone, PartialEq, Debug)]
pub struct ToolError {
    /// The error name.
    pub name: String,
    /// The stable error code.
    pub code: String,
}

/// One sub-dispatch of a parent code call: settled with a result, or still
/// running. The TypeScript model distinguishes these structurally (`'kind' in
/// sub`); the Rust port makes the discriminant explicit.
#[derive(Clone, PartialEq, Debug)]
pub enum SubCall {
    /// A settled sub-call with its result.
    Settled(Box<ToolResultNode>),
    /// A still-running sub-call.
    Running(Box<RunningToolCall>),
}

impl SubCall {
    /// Nested sub-dispatches of this one.
    pub fn sub_calls(&self) -> &[SubCall] {
        match self {
            SubCall::Settled(result) => &result.sub_calls,
            SubCall::Running(call) => &call.sub_calls,
        }
    }
}

/// One recorded tool result.
#[derive(Clone, PartialEq, Debug)]
pub struct ToolResultNode {
    /// The event seq.
    pub seq: u64,
    /// The owning call id.
    pub call_id: String,
    /// The call reference, when the call is inside the loaded window.
    pub call: Option<ToolCallRef>,
    /// The result content blocks, as raw JSON.
    pub content: Vec<JsonValue>,
    /// Unix epoch milliseconds of the call.
    pub call_time: Option<f64>,
    /// Unix epoch milliseconds of the result.
    pub time: f64,
    /// Whether the tool failed.
    pub is_error: bool,
    /// The durable failure, for failed tools.
    pub error: Option<ToolError>,
    /// Nested sub-dispatches.
    pub sub_calls: Vec<SubCall>,
}

/// One in-flight tool execution.
#[derive(Clone, PartialEq, Debug)]
pub struct RunningToolCall {
    /// The call id.
    pub call_id: String,
    /// The tool name.
    pub name: String,
    /// Raw argument JSON text.
    pub args_raw: String,
    /// Unix epoch milliseconds.
    pub time: f64,
    /// The owning turn.
    pub turn: u32,
    /// The owning step.
    pub step: u32,
    /// Whether the call is still preparing its arguments.
    pub phase: RunningToolCallPhase,
    /// Nested sub-dispatches.
    pub sub_calls: Vec<SubCall>,
}

/// In-flight execution phase.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RunningToolCallPhase {
    /// Arguments are still streaming.
    Preparing,
    /// The tool is executing.
    Running,
}

/// A streamed, not yet finalized assistant message.
#[derive(Clone, PartialEq, Debug)]
pub struct PartialAssistant {
    /// The 1-based turn.
    pub turn: u32,
    /// The 1-based step.
    pub step: u32,
    /// The blocks streamed so far.
    pub blocks: Vec<AssistantBlock>,
    /// Timing facts, when recorded.
    pub timing: Option<AssistantTiming>,
}

/// One input event: a user message, steering input, or context injection.
#[derive(Clone, PartialEq, Debug)]
pub struct InputNode {
    /// The event seq.
    pub seq: u64,
    /// Unix epoch milliseconds.
    pub time: f64,
    /// Which input kind.
    pub kind: InputNodeKind,
    /// The content blocks, as raw JSON.
    pub content: Vec<JsonValue>,
    /// Producer metadata, as raw JSON.
    pub source: Option<JsonValue>,
}

/// Input node kinds the fold distinguishes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum InputNodeKind {
    /// A user message opening or continuing a turn.
    User,
    /// Steering input inside a turn.
    Steering,
    /// A context injection.
    Context,
}

/// A durable system-prompt state outside the loaded window.
#[derive(Clone, PartialEq, Debug)]
pub struct SystemPromptNode {
    /// The event seq.
    pub seq: u64,
    /// Unix epoch milliseconds.
    pub time: f64,
    /// The prompt text.
    pub text: String,
    /// Whether this is an update rather than the initial prompt.
    pub update: bool,
}

/// One prompt change a request header records.
#[derive(Clone, PartialEq, Debug)]
pub struct RequestPromptChange {
    /// The change seq.
    pub seq: u64,
    /// Unix epoch milliseconds.
    pub time: f64,
    /// The change kind.
    pub kind: RequestPromptChangeKind,
    /// The replaced prompt snapshot, as raw JSON.
    pub previous: Option<JsonValue>,
}

/// Prompt change kinds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RequestPromptChangeKind {
    /// The initial prompt.
    Initial,
    /// A system-prompt update.
    System,
    /// A tool-catalog update.
    Tools,
    /// Both in one change.
    SystemAndTools,
}

/// One request the conversation model knows about.
#[derive(Clone, PartialEq, Debug)]
pub struct RequestView {
    /// What the request serves.
    pub purpose: RequestPurpose,
    /// First covered seq.
    pub start_seq: u64,
    /// Started, unix epoch milliseconds.
    pub started_at: f64,
    /// Completed, unix epoch milliseconds; `None` while running.
    pub completed_at: Option<f64>,
    /// Lifecycle status.
    pub status: RequestStatus,
    /// Error text, for failed requests.
    pub error: Option<String>,
    /// Usage facts as raw JSON.
    pub usage: Option<JsonValue>,
    /// The owning turn, for assistant requests; `None` for compactions
    /// outside any turn.
    pub turn: Option<u32>,
    /// The owning step, for assistant requests.
    pub step: u32,
    /// The prompt snapshot at call time, as raw JSON.
    pub prompt: Option<JsonValue>,
    /// The prompt change this request introduced.
    pub prompt_change: Option<RequestPromptChange>,
    /// Compaction summary content blocks, as raw JSON.
    pub summary: Option<Vec<JsonValue>>,
    /// Compaction raw output blocks, as raw JSON.
    pub raw_output: Option<Vec<JsonValue>>,
}

/// What a request serves.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RequestPurpose {
    /// An assistant generation.
    Assistant,
    /// A context compaction.
    Compaction,
    /// Any other purpose.
    Other,
}

/// Request lifecycle status.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RequestStatus {
    /// Still running.
    Running,
    /// Completed.
    Complete,
    /// Failed.
    Error,
}

/// One conversation event the fold admits.
#[derive(Clone, PartialEq, Debug)]
pub enum ConversationNode {
    /// An input event.
    Input(InputNode),
    /// A finalized assistant message.
    Assistant(AssistantMessageNode),
    /// A tool result.
    ToolResult(ToolResultNode),
    /// A compaction marker; the fold contributes no cell but advances the
    /// duration cursor.
    Compaction {
        /// The event seq.
        seq: u64,
        /// Unix epoch milliseconds.
        time: f64,
    },
}

impl ConversationNode {
    /// The event seq.
    pub fn seq(&self) -> u64 {
        match self {
            ConversationNode::Input(node) => node.seq,
            ConversationNode::Assistant(node) => node.seq,
            ConversationNode::ToolResult(node) => node.seq,
            ConversationNode::Compaction { seq, .. } => *seq,
        }
    }

    /// Unix epoch milliseconds.
    pub fn time(&self) -> f64 {
        match self {
            ConversationNode::Input(node) => node.time,
            ConversationNode::Assistant(node) => node.time,
            ConversationNode::ToolResult(node) => node.time,
            ConversationNode::Compaction { time, .. } => *time,
        }
    }
}

/// Snapshot slice the trajectory view folds.
pub struct TrajectoryLayoutInput {
    /// Complete loaded prompt text whose request header is outside the
    /// window.
    pub system_prompts: Vec<SystemPromptNode>,
    /// The conversation events.
    pub nodes: Vec<ConversationNode>,
    /// Event locations by seq.
    pub event_locations: std::collections::HashMap<u64, ConversationLocation>,
    /// The in-flight assistant, when one is streaming.
    pub partial: Option<PartialAssistant>,
    /// In-flight tool executions.
    pub running_calls: Vec<RunningToolCall>,
    /// Known requests.
    pub requests: Vec<RequestView>,
    /// Call-time tool schemas by call id, as raw JSON.
    pub call_schemas: std::collections::HashMap<String, JsonValue>,
}
