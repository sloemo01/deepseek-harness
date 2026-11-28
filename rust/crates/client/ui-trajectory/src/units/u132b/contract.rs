//! Shared Trajectory conversation contract and narrow cross-lane facade.
//!
//! The TypeScript implementation registers these state machines with
//! `ctx.uiConversation`. The native conversation assembler is owned by another
//! migration lane, so this module mirrors exactly the data the Trajectory
//! definitions consume and exposes a small registrar seam. The concrete
//! definition structs in this unit keep their complete `start`/`update`/
//! `buildViewNode` behavior; an integrator can adapt them to the assembler
//! without reinterpreting session events.

use std::collections::HashMap;

use dsh_prelude::serde_json::Value as JsonValue;
use dsh_util_values::units::u079c::PartialArguments;

use crate::units::u132a::event_projection::{AssistantBlock, ContextProducerRole};

/// One durable or transient session event in the wire vocabulary consumed by
/// the conversation assembler. `seq` is a JavaScript number: synthetic view
/// nodes may carry fractional values even though durable events are integers.
#[derive(Clone, PartialEq, Debug)]
pub struct SessionEvent {
    /// Event sequence.
    pub seq: f64,
    /// Unix epoch milliseconds.
    pub time: f64,
    /// Session event type discriminator.
    pub event_type: String,
    /// Event payload.
    pub data: JsonValue,
}

impl SessionEvent {
    /// Construct one event in the standard durable shape.
    pub fn new(seq: f64, time: f64, event_type: impl Into<String>, data: JsonValue) -> Self {
        Self {
            seq,
            time,
            event_type: event_type.into(),
            data,
        }
    }
}

/// Immutable resolved boundary used by turn and step locations.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct LocationBoundary {
    /// Boundary event sequence.
    pub seq: f64,
    /// Boundary event time.
    pub time: f64,
}

/// Turn or step resolution state.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LocationStatus {
    /// Still open.
    Open,
    /// Closed by its end event.
    Closed,
    /// The loaded window cannot resolve the boundary.
    Unknown,
}

/// Immutable resolved boundary for one agent step.
#[derive(Clone, PartialEq, Debug)]
pub struct StepLocation {
    /// Owning turn.
    pub turn: u32,
    /// One-based step.
    pub step: u32,
    /// Step end boundary, when loaded.
    pub end: Option<LocationBoundary>,
    /// Resolution state.
    pub status: LocationStatus,
}

/// Immutable resolved boundary for one agent turn.
#[derive(Clone, PartialEq, Debug)]
pub struct TurnLocation {
    /// One-based turn.
    pub turn: u32,
    /// Turn end boundary, when loaded.
    pub end: Option<LocationBoundary>,
    /// Resolution state.
    pub status: LocationStatus,
}

/// Engine-owned placement of one matched event in the session hierarchy.
#[derive(Clone, PartialEq, Debug)]
pub enum ConversationLocation {
    /// Session scope.
    Session,
    /// A whole-turn placement.
    Turn {
        /// The turn.
        turn: TurnLocation,
    },
    /// A step placement.
    Step {
        /// The owning turn.
        turn: TurnLocation,
        /// The step.
        step: StepLocation,
    },
    /// Placement could not be resolved inside the loaded window.
    Unresolved,
}

impl ConversationLocation {
    /// Construct a still-open step location for tests and adapter use.
    pub fn open_step(turn: u32, step: u32) -> Self {
        Self::Step {
            turn: TurnLocation {
                turn,
                end: None,
                status: LocationStatus::Open,
            },
            step: StepLocation {
                turn,
                step,
                end: None,
                status: LocationStatus::Open,
            },
        }
    }

    /// Construct a closed step location.
    pub fn closed_step(turn: u32, step: u32, end: LocationBoundary) -> Self {
        Self::Step {
            turn: TurnLocation {
                turn,
                end: None,
                status: LocationStatus::Open,
            },
            step: StepLocation {
                turn,
                step,
                end: Some(end),
                status: LocationStatus::Closed,
            },
        }
    }

    /// Turn number, or zero for session/unresolved placements.
    pub fn turn_number(&self) -> u32 {
        match self {
            ConversationLocation::Turn { turn } => turn.turn,
            ConversationLocation::Step { turn, .. } => turn.turn,
            ConversationLocation::Session | ConversationLocation::Unresolved => 0,
        }
    }

    /// Step number, or zero outside a step.
    pub fn step_number(&self) -> u32 {
        match self {
            ConversationLocation::Step { step, .. } => step.step,
            _ => 0,
        }
    }
}

/// Lifecycle role assigned to one accepted event.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConversationMatchRole {
    /// The event can initialize its context.
    Start,
    /// The event updates an existing context.
    Update,
}

/// One event accepted by a definition, with role and resolved location.
#[derive(Clone, PartialEq, Debug)]
pub struct ConversationMatch {
    /// The event.
    pub event: SessionEvent,
    /// Lifecycle role.
    pub role: ConversationMatchRole,
    /// Resolved location.
    pub location: ConversationLocation,
}

impl ConversationMatch {
    /// Construct a match in one location.
    pub fn new(
        event: SessionEvent,
        role: ConversationMatchRole,
        location: ConversationLocation,
    ) -> Self {
        Self {
            event,
            role,
            location,
        }
    }
}

/// Definition-local identity returned by event matching.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ConversationMatchResult {
    /// Stable business identity.
    pub id: String,
    /// Lifecycle role.
    pub role: ConversationMatchRole,
    /// Whether the definition exclusively claims the event for its target.
    pub exclusive: bool,
}

/// Immutable public view of one assembled business context. This is the
/// narrow subset the Trajectory definitions read; assembler-owned current-node
/// publication is intentionally outside the seam.
#[derive(Clone, Debug)]
pub struct ConversationNodeContext<State> {
    /// Engine-owned collision-free key.
    pub key: String,
    /// Definition kind.
    pub kind: String,
    /// Definition-local identity.
    pub id: String,
    /// Every accepted match in ascending event order.
    pub matches: Vec<ConversationMatch>,
    /// Earliest start match inside the window.
    pub start: Option<ConversationMatch>,
    /// Current adopted state.
    pub state: Option<State>,
}

impl<State> ConversationNodeContext<State> {
    /// Construct a context shell for direct state-machine evaluation.
    pub fn new(kind: &str, id: &str) -> Self {
        let key = format!("{}:{kind}{id}", kind.len());
        Self {
            key,
            kind: kind.to_string(),
            id: id.to_string(),
            matches: Vec::new(),
            start: None,
            state: None,
        }
    }
}

/// Read-only predecessor used by start functions.
#[derive(Clone, Debug)]
pub struct ConversationPreviousContext<State> {
    /// Engine-owned key.
    pub key: String,
    /// Definition kind.
    pub kind: String,
    /// Definition-local identity.
    pub id: String,
    /// Start sequence.
    pub start_seq: f64,
    /// Immutable predecessor state.
    pub state: State,
    /// Matches collected for the predecessor.
    pub matches: Vec<ConversationMatch>,
}

/// Requested publication cadence.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ConversationPublication {
    /// Do not republish.
    None,
    /// Publish after browser animation frames (the native adapter owns the cadence).
    AnimationFrame,
    /// Publish immediately.
    Immediate,
}

/// Object-safe match/publication face of one event definition. Stateful
/// behavior remains on the concrete types because Rust cannot erase their
/// per-definition state types without losing type safety.
pub trait TrajectoryEventDefinitionFace: Send + Sync {
    /// Definition kind.
    fn kind(&self) -> &'static str;
    /// Owned target, when the definition publishes view nodes.
    fn target(&self) -> Option<&'static str>;
    /// Extract a stable business identity from one event.
    fn match_event(&self, event: &SessionEvent) -> Option<ConversationMatchResult>;
    /// Requested publication cadence; implementations default to immediate.
    fn publication(&self, _match: &ConversationMatch) -> ConversationPublication {
        ConversationPublication::Immediate
    }
}

/// Object-safe face of one view definition.
pub trait TrajectoryViewDefinitionFace: Send + Sync {
    /// View target.
    fn target(&self) -> &'static str;
    /// Address a tool call in the target's inspector.
    fn tool_call_focus(&self, call_id: &str) -> String;
}

/// Narrow registrar seam replacing `ctx.uiConversation.events/views` until
/// the owning conversation-assembler lane lands.
pub trait TrajectoryDefinitionRegistrar {
    /// Register one event definition face.
    fn register_event_definition(&mut self, definition: Box<dyn TrajectoryEventDefinitionFace>);
    /// Register one view definition face.
    fn register_view_definition(&mut self, definition: Box<dyn TrajectoryViewDefinitionFace>);
}

/// Request configuration is provider-owned JSON at this boundary.
pub type AssistantRequestConfig = JsonValue;
/// Model-visible tool schema JSON.
pub type ToolSchema = JsonValue;
/// Provider usage JSON retained on nodes.
pub type UsageJson = JsonValue;

/// Complete model-visible request state in force for one generation.
#[derive(Clone, PartialEq, Debug)]
pub struct ConversationPromptSnapshot {
    /// Provider/model and sampling configuration.
    pub config: AssistantRequestConfig,
    /// Effective system prompt text.
    pub system: String,
    /// Complete tool catalog sent with the request.
    pub tools: Vec<ToolSchema>,
}

/// Effective prompt or introduced system node.
#[derive(Clone, PartialEq, Debug)]
pub struct SystemPromptNode {
    /// Establishing event sequence.
    pub seq: f64,
    /// Unix epoch milliseconds.
    pub time: f64,
    /// Owning turn.
    pub turn: u32,
    /// Owning step.
    pub step: u32,
    /// Rendered prompt text.
    pub text: String,
    /// Whether this is an in-history update.
    pub update: bool,
}

/// Prompt-change kinds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RequestPromptChangeKind {
    /// Initial prompt.
    Initial,
    /// System prompt changed.
    System,
    /// Tool catalog changed.
    Tools,
    /// Both changed.
    SystemAndTools,
}

/// System/tool change introduced while preparing one request.
#[derive(Clone, PartialEq, Debug)]
pub struct RequestPromptChange {
    /// Introducing event sequence.
    pub seq: f64,
    /// Unix epoch milliseconds.
    pub time: f64,
    /// Change kind.
    pub kind: RequestPromptChangeKind,
    /// State immediately before this change.
    pub previous: Option<Box<ConversationPromptSnapshot>>,
}

/// Provider/model identity reported for one completed request.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct AssistantProviderMetadataView {
    /// Provider id.
    pub provider: String,
    /// Model id.
    pub model: String,
}

/// Request lifecycle status.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RequestStatus {
    /// Still running.
    Running,
    /// Completed successfully.
    Complete,
    /// Failed.
    Error,
}

/// Lifecycle fields shared by assistant and compaction requests.
#[derive(Clone, PartialEq, Debug)]
pub struct RequestViewBase {
    /// Opening sequence.
    pub start_seq: f64,
    /// Start time.
    pub started_at: f64,
    /// Completion time; `None` while running.
    pub completed_at: Option<f64>,
    /// Lifecycle state.
    pub status: RequestStatus,
    /// Failure detail.
    pub error: Option<String>,
    /// Stable provider failure code.
    pub error_code: Option<String>,
    /// Provider metadata.
    pub provider_metadata: Option<AssistantProviderMetadataView>,
    /// Request configuration.
    pub request_config: Option<AssistantRequestConfig>,
    /// Provider usage JSON.
    pub usage: Option<UsageJson>,
    /// Produced assistant/compaction result sequence.
    pub result_seq: Option<f64>,
}

/// One ordinary assistant generation.
#[derive(Clone, PartialEq, Debug)]
pub struct AssistantRequestView {
    /// Shared lifecycle fields.
    pub base: RequestViewBase,
    /// Owning turn.
    pub turn: u32,
    /// Agent-loop step.
    pub step: u32,
    /// Effective request input.
    pub prompt: Option<ConversationPromptSnapshot>,
    /// Prompt change introduced while preparing the request.
    pub prompt_change: Option<RequestPromptChange>,
    /// Retry ordinal.
    pub retry: Option<u32>,
    /// Configured maximum retries.
    pub max_retries: Option<u32>,
    /// Scheduled retry delay in milliseconds.
    pub retry_delay_ms: Option<f64>,
}

/// One compaction provider request.
#[derive(Clone, PartialEq, Debug)]
pub struct CompactionRequestView {
    /// Shared lifecycle fields.
    pub base: RequestViewBase,
    /// Owning turn, or `None` between turns.
    pub turn: Option<u32>,
    /// Always zero for direct compaction requests.
    pub step: u32,
    /// Replacement message sequence.
    pub replacement_seq: Option<f64>,
    /// Safe compaction summary projection.
    pub summary: Option<Vec<JsonValue>>,
    /// Complete provider output before projection.
    pub raw_output: Option<Vec<JsonValue>>,
}

/// One provider request known to the trajectory target.
#[derive(Clone, PartialEq, Debug)]
pub enum RequestView {
    /// Assistant generation.
    Assistant(AssistantRequestView),
    /// Compaction request.
    Compaction(CompactionRequestView),
}

impl RequestView {
    /// Shared lifecycle fields.
    pub fn base(&self) -> &RequestViewBase {
        match self {
            RequestView::Assistant(request) => &request.base,
            RequestView::Compaction(request) => &request.base,
        }
    }

    /// Mutable shared lifecycle fields.
    pub fn base_mut(&mut self) -> &mut RequestViewBase {
        match self {
            RequestView::Assistant(request) => &mut request.base,
            RequestView::Compaction(request) => &mut request.base,
        }
    }

    /// First covered sequence.
    pub fn start_seq(&self) -> f64 {
        self.base().start_seq
    }

    /// Whether this is an assistant request.
    pub fn is_assistant(&self) -> bool {
        matches!(self, RequestView::Assistant(_))
    }

    /// Whether this is a compaction request.
    pub fn is_compaction(&self) -> bool {
        matches!(self, RequestView::Compaction(_))
    }
}

/// Recorded boundaries used to derive assistant latency and throughput.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct AssistantTiming {
    /// Matching step/start timestamp, or `None` outside the event window.
    pub step_start_time: Option<f64>,
    /// First non-empty token timestamp.
    pub first_token_time: Option<f64>,
    /// Final assistant/message timestamp.
    pub completed_time: f64,
}

/// Timing facts available for a streaming partial assistant.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct TrajectoryPartialTiming {
    /// Matching step/start timestamp, or `None` outside the event window.
    pub step_start_time: Option<f64>,
    /// First token timestamp.
    pub first_token_time: Option<f64>,
}

/// A finalized assistant message or interruption-frozen streaming prefix.
#[derive(Clone, PartialEq, Debug)]
pub struct AssistantMessageNode {
    /// Event sequence, fractional for a synthetic interruption fallback.
    pub seq: f64,
    /// Stable message identity when a durable assistant message exists.
    pub message_id: Option<String>,
    /// Unix epoch milliseconds.
    pub time: f64,
    /// Owning turn.
    pub turn: u32,
    /// Owning step.
    pub step: u32,
    /// Classified blocks.
    pub blocks: Vec<AssistantBlock>,
    /// Provider usage JSON.
    pub usage: Option<UsageJson>,
    /// Provider metadata.
    pub provider_metadata: Option<AssistantProviderMetadataView>,
    /// Request configuration inherited from the active prompt snapshot.
    pub request_config: Option<AssistantRequestConfig>,
    /// Timing facts.
    pub timing: Option<AssistantTiming>,
    /// Whether the output was interrupted.
    pub interrupted: bool,
}

/// A finalized user message.
#[derive(Clone, PartialEq, Debug)]
pub struct UserMessageNode {
    /// Durable identity when present.
    pub message_id: Option<String>,
    /// Event sequence.
    pub seq: f64,
    /// Unix epoch milliseconds.
    pub time: f64,
    /// Raw content blocks.
    pub content: Vec<JsonValue>,
    /// Raw source metadata.
    pub source: JsonValue,
}

/// A human next-step message admitted while a turn was running.
#[derive(Clone, PartialEq, Debug)]
pub struct SteeringMessageNode {
    /// Stable message identity.
    pub message_id: String,
    /// Event sequence.
    pub seq: f64,
    /// Unix epoch milliseconds.
    pub time: f64,
    /// Raw content blocks.
    pub content: Vec<JsonValue>,
    /// Raw source metadata.
    pub source: JsonValue,
}

/// Role and label rendered by Trajectory for one context message. This is a
/// locally owned cloneable form of the shared projection result.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ContextProducerView {
    /// The role.
    pub role: ContextProducerRole,
    /// Producer label, or the durable kind as fallback.
    pub label: Option<String>,
}

/// A context injection surfaced in the flow.
#[derive(Clone, PartialEq, Debug)]
pub struct ContextMessageNode {
    /// Event sequence.
    pub seq: f64,
    /// Unix epoch milliseconds.
    pub time: f64,
    /// Raw content blocks.
    pub content: Vec<JsonValue>,
    /// Raw source metadata.
    pub source: JsonValue,
    /// Producer projection.
    pub producer: ContextProducerView,
    /// Producer-declared form, or `None` for opaque presentation.
    pub form: Option<String>,
}

/// One recorded tool failure.
#[derive(Clone, PartialEq, Debug)]
pub struct ToolError {
    /// Error class/name.
    pub name: String,
    /// Stable error code.
    pub code: String,
    /// Optional failure reason.
    pub reason: Option<String>,
}

/// Call head paired with a result.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ToolCallRef {
    /// Tool name.
    pub name: String,
    /// Raw argument JSON text.
    pub args_raw: String,
}

/// In-flight execution phase.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ToolCallPhase {
    /// Arguments are still streaming.
    Preparing,
    /// Complete arguments have been dispatched.
    Start,
}

/// A tool call without a settled result.
#[derive(Clone, Debug)]
pub struct RunningToolCall {
    /// Call identity.
    pub call_id: String,
    /// Parent PTC dispatch call.
    pub parent_call_id: Option<String>,
    /// Tool name.
    pub name: String,
    /// Owning turn.
    pub turn: u32,
    /// Owning step.
    pub step: u32,
    /// Start time.
    pub time: f64,
    /// Complete raw argument text for a started call; empty while preparing.
    pub args_raw: String,
    /// Lazy argument view.
    pub args: PartialArguments,
    /// Execution phase.
    pub phase: ToolCallPhase,
    /// Nested child calls.
    pub sub_calls: Vec<ToolCallBlock>,
}

/// A tool result paired with its call head when available.
#[derive(Clone, Debug)]
pub struct ToolResultNode {
    /// Event sequence.
    pub seq: f64,
    /// Unix epoch milliseconds.
    pub time: f64,
    /// Call identity.
    pub call_id: String,
    /// Parent PTC dispatch call.
    pub parent_call_id: Option<String>,
    /// Wire tool name; empty when the call left the loaded window.
    pub name: String,
    /// Lazy argument view.
    pub args: PartialArguments,
    /// In-window call head.
    pub call: Option<ToolCallRef>,
    /// In-window call time.
    pub call_time: Option<f64>,
    /// Raw result content blocks.
    pub content: Vec<JsonValue>,
    /// Whether execution failed.
    pub is_error: bool,
    /// Durable error details.
    pub error: Option<ToolError>,
    /// Provider/tool metadata.
    pub meta: Option<JsonValue>,
    /// Nested child calls.
    pub sub_calls: Vec<ToolCallBlock>,
}

/// One preparing, dispatched, or settled call.
#[derive(Clone, Debug)]
pub enum ToolCallBlock {
    /// A still-running call.
    Running(RunningToolCall),
    /// A settled result.
    Settled(ToolResultNode),
}

impl ToolCallBlock {
    /// Whether this is the settled `tool-result` form (`'kind' in block` in TS).
    pub fn is_settled(&self) -> bool {
        matches!(self, ToolCallBlock::Settled(_))
    }

    /// Call identity.
    pub fn call_id(&self) -> &str {
        match self {
            ToolCallBlock::Running(call) => &call.call_id,
            ToolCallBlock::Settled(result) => &result.call_id,
        }
    }

    /// Nested child calls.
    pub fn sub_calls(&self) -> &[ToolCallBlock] {
        match self {
            ToolCallBlock::Running(call) => &call.sub_calls,
            ToolCallBlock::Settled(result) => &result.sub_calls,
        }
    }

    /// Replace nested child calls.
    pub fn set_sub_calls(&mut self, sub_calls: Vec<ToolCallBlock>) {
        match self {
            ToolCallBlock::Running(call) => call.sub_calls = sub_calls,
            ToolCallBlock::Settled(result) => result.sub_calls = sub_calls,
        }
    }

    /// Tool name used for schema lookup.
    pub fn schema_name(&self) -> Option<&str> {
        match self {
            ToolCallBlock::Running(call) => Some(&call.name),
            ToolCallBlock::Settled(result) => result.call.as_ref().map(|call| call.name.as_str()),
        }
    }

    /// Lazy argument view.
    pub fn args(&self) -> &PartialArguments {
        match self {
            ToolCallBlock::Running(call) => &call.args,
            ToolCallBlock::Settled(result) => &result.args,
        }
    }
}

/// One compaction marker owned by chat; trajectory uses it only as a duration cursor.
#[derive(Clone, PartialEq, Debug)]
pub struct CompactionSummaryNode {
    /// Event sequence.
    pub seq: f64,
    /// Unix epoch milliseconds.
    pub time: f64,
}

/// Fallback raw node for an unclaimed surface event.
#[derive(Clone, PartialEq, Debug)]
pub struct UnknownSurfaceNode {
    /// Event sequence.
    pub seq: f64,
    /// Unix epoch milliseconds.
    pub time: f64,
    /// Event type.
    pub event_type: String,
    /// Raw payload.
    pub data: JsonValue,
}

/// Finalized conversation node union relevant to the trajectory fold.
#[derive(Clone, Debug)]
pub enum ConversationNode {
    /// User input.
    User(UserMessageNode),
    /// Assistant output.
    Assistant(AssistantMessageNode),
    /// Steering input.
    Steering(SteeringMessageNode),
    /// Context input.
    Context(ContextMessageNode),
    /// Tool result.
    ToolResult(ToolResultNode),
    /// Compaction checkpoint marker.
    Compaction(CompactionSummaryNode),
    /// Unknown surface event.
    Unknown(UnknownSurfaceNode),
}

impl ConversationNode {
    /// Event sequence.
    pub fn seq(&self) -> f64 {
        match self {
            ConversationNode::User(node) => node.seq,
            ConversationNode::Assistant(node) => node.seq,
            ConversationNode::Steering(node) => node.seq,
            ConversationNode::Context(node) => node.seq,
            ConversationNode::ToolResult(node) => node.seq,
            ConversationNode::Compaction(node) => node.seq,
            ConversationNode::Unknown(node) => node.seq,
        }
    }

    /// Node discriminant in the TypeScript vocabulary.
    pub fn kind(&self) -> &'static str {
        match self {
            ConversationNode::User(_) => "user",
            ConversationNode::Assistant(_) => "assistant",
            ConversationNode::Steering(_) => "steering",
            ConversationNode::Context(_) => "context",
            ConversationNode::ToolResult(_) => "tool-result",
            ConversationNode::Compaction(_) => "compaction",
            ConversationNode::Unknown(_) => "unknown",
        }
    }
}

/// In-progress assistant output.
#[derive(Clone, PartialEq, Debug)]
pub struct TrajectoryPartialAssistant {
    /// Owning turn.
    pub turn: u32,
    /// Owning step.
    pub step: u32,
    /// Blocks streamed so far.
    pub blocks: Vec<AssistantBlock>,
    /// Timing facts.
    pub timing: Option<TrajectoryPartialTiming>,
}

/// Request-header facts retained by the trajectory target.
#[derive(Clone, PartialEq, Debug)]
pub struct TrajectoryRequestHeaderState {
    /// Header event sequence.
    pub seq: f64,
    /// Header event time.
    pub time: f64,
    /// Canonical prompt state.
    pub prompt: ConversationPromptSnapshot,
    /// Change introduced by the header.
    pub change: Option<RequestPromptChange>,
    /// Header location.
    pub location: ConversationLocation,
}

/// One independently assembled contribution to the trajectory ledger.
#[derive(Clone, Debug)]
pub enum TrajectoryContribution {
    /// Complete loaded prompt outside the request-header window.
    SystemPrompt {
        /// Prompt node.
        prompt: SystemPromptNode,
    },
    /// A finalized input/context node.
    Node {
        /// Conversation node.
        node: ConversationNode,
    },
    /// Assistant lifecycle.
    Assistant {
        /// Finalized node.
        node: Option<AssistantMessageNode>,
        /// Streaming partial.
        partial: Option<TrajectoryPartialAssistant>,
        /// Request lifecycle.
        request: Option<AssistantRequestView>,
    },
    /// Root tool lifecycle.
    Tool {
        /// Root call.
        root: ToolCallBlock,
    },
    /// Request header.
    RequestHeader {
        /// Header state.
        header: TrajectoryRequestHeaderState,
    },
    /// Compaction request.
    Compaction {
        /// Request lifecycle.
        request: CompactionRequestView,
    },
    /// Session boundary used to interrupt orphan compactions.
    SessionEnd {
        /// Event sequence.
        seq: f64,
        /// Event time.
        time: f64,
    },
    /// Turn end used to propagate terminal errors.
    TurnEnd {
        /// Turn number.
        turn: u32,
        /// Event time.
        time: f64,
        /// Sanitized error.
        error: Option<String>,
        /// Stable error code.
        error_code: Option<String>,
    },
}

impl TrajectoryContribution {
    /// Contribution discriminant in the TypeScript vocabulary.
    pub fn kind(&self) -> &'static str {
        match self {
            TrajectoryContribution::SystemPrompt { .. } => "system-prompt",
            TrajectoryContribution::Node { .. } => "node",
            TrajectoryContribution::Assistant { .. } => "assistant",
            TrajectoryContribution::Tool { .. } => "tool",
            TrajectoryContribution::RequestHeader { .. } => "request-header",
            TrajectoryContribution::Compaction { .. } => "compaction",
            TrajectoryContribution::SessionEnd { .. } => "session-end",
            TrajectoryContribution::TurnEnd { .. } => "turn-end",
        }
    }
}

/// Target envelope consumed by the trajectory snapshot builder.
#[derive(Clone, Debug)]
pub struct TrajectoryConversationViewNode {
    /// Engine-owned key.
    pub key: String,
    /// Definition kind.
    pub kind: String,
    /// Definition-local identity.
    pub id: String,
    /// Always `trajectory`.
    pub target: String,
    /// Ordering anchor.
    pub anchor_seq: f64,
    /// Assembler-resolved location.
    pub location: ConversationLocation,
    /// Contribution payload.
    pub data: TrajectoryContribution,
}

/// Wrap one contribution in the engine-owned target envelope.
pub fn trajectory_node<State>(
    context: &ConversationNodeContext<State>,
    anchor_seq: f64,
    data: TrajectoryContribution,
) -> TrajectoryConversationViewNode {
    TrajectoryConversationViewNode {
        key: context.key.clone(),
        kind: context.kind.clone(),
        id: context.id.clone(),
        target: "trajectory".to_string(),
        anchor_seq,
        location: context
            .start
            .as_ref()
            .map(|start| start.location.clone())
            .unwrap_or(ConversationLocation::Unresolved),
        data,
    }
}

/// Stage-oriented trajectory data assembled from registered contexts.
#[derive(Clone, Debug)]
pub struct TrajectorySnapshot {
    /// Complete loaded prompt text whose request header is outside the window.
    pub system_prompts: Option<Vec<SystemPromptNode>>,
    /// Finalized conversation nodes.
    pub event_nodes: Vec<ConversationNode>,
    /// Event locations by sequence.
    pub event_locations: HashMap<u64, ConversationLocation>,
    /// Request lifecycles.
    pub requests: Vec<RequestView>,
    /// Call-time tool schemas by call id.
    pub call_schemas: HashMap<String, ToolSchema>,
    /// In-flight assistant.
    pub partial: Option<TrajectoryPartialAssistant>,
    /// In-flight root tool calls.
    pub running_calls: Vec<RunningToolCall>,
}

impl Default for TrajectorySnapshot {
    fn default() -> Self {
        empty_trajectory_snapshot()
    }
}

/// Stable empty target used until a session has assembled trajectory records.
pub fn empty_trajectory_snapshot() -> TrajectorySnapshot {
    TrajectorySnapshot {
        system_prompts: None,
        event_nodes: Vec::new(),
        event_locations: HashMap::new(),
        requests: Vec::new(),
        call_schemas: HashMap::new(),
        partial: None,
        running_calls: Vec::new(),
    }
}

/// Read a numeric payload member.
pub(crate) fn json_number(value: &JsonValue, key: &str) -> Option<f64> {
    value.get(key).and_then(JsonValue::as_f64)
}

/// Read a string payload member.
pub(crate) fn json_str<'a>(value: &'a JsonValue, key: &str) -> Option<&'a str> {
    value.get(key).and_then(JsonValue::as_str)
}

/// JavaScript `String(value)` for the identifier shapes admitted by the wire.
pub(crate) fn js_string(value: &JsonValue) -> String {
    match value {
        JsonValue::String(text) => text.clone(),
        JsonValue::Null => "null".to_string(),
        JsonValue::Bool(value) => value.to_string(),
        JsonValue::Number(value) => value.to_string(),
        other => other.to_string(),
    }
}

/// Format a turn/step number the way JavaScript template interpolation does
/// for the integral values used by the session protocol.
pub(crate) fn js_number_key(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        value.to_string()
    }
}
