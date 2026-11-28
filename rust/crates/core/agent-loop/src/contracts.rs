use crate::{CancelCause, Cancellation, units::u029a::AssistantStreamRecord};
use dsh_core::{SessionId, SessionSeq, ToolCallId, events::Message};
use dsh_prelude::{
    async_trait,
    futures::stream::BoxStream,
    serde_json::{self, Value},
};
use serde::{Deserialize, Serialize};

/// Structured facts owned by the service that produced the failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(rename_all = "camelCase")]
#[error("{code}: {message}")]
pub struct Failure {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(flatten)]
    pub provider: Box<ProviderFailureDetails>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderFailureDetails {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_retry_after_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offload_images: Option<u64>,
}

impl Failure {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            name: None,
            provider: Default::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepPosition {
    pub turn: u64,
    pub step: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum TurnEndReason {
    Completed,
    MaxTokens,
    Aborted { reason: CancelCause },
    Error { error: Failure },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkStage {
    StepAdmission,
    ToolAdmission,
    Model,
    ToolExecution,
    ToolDisposal,
}

/// The driver reports work failures once. A journal failure closes admission
/// because the next turn cannot assume that the previous boundary committed.
#[derive(Debug, thiserror::Error)]
pub enum TurnError {
    #[error("a turn is already active")]
    Busy,
    #[error("the agent loop is closed")]
    Closed,
    #[error("run_turn requires a Tokio runtime")]
    NoRuntime,
    #[error("the next turn number exceeds the session limit")]
    TurnLimit,
    #[error("the turn worker stopped unexpectedly")]
    WorkerStopped(#[source] dsh_prelude::tokio::task::JoinError),
    #[error("turn {position:?} failed at {stage:?}: {failure}")]
    Work {
        position: StepPosition,
        stage: WorkStage,
        #[source]
        failure: Failure,
    },
    #[error("session effect {operation} failed: {failure}")]
    Session {
        operation: &'static str,
        #[source]
        failure: Failure,
    },
    #[error("{primary}; subsequent settlement also failed: {settlement}")]
    Settlement {
        #[source]
        primary: Box<TurnError>,
        settlement: Box<TurnError>,
    },
}

impl TurnError {
    pub(crate) fn failure(&self) -> &Failure {
        match self {
            Self::Work { failure, .. } | Self::Session { failure, .. } => failure,
            Self::Settlement { primary, .. } => primary.failure(),
            _ => unreachable!("only work and session errors are reported by the driver"),
        }
    }

    pub(crate) fn session_failed(&self) -> bool {
        match self {
            Self::Session { .. } => true,
            Self::Settlement {
                primary,
                settlement,
            } => primary.session_failed() || settlement.session_failed(),
            _ => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelRoute {
    pub provider: String,
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
}

/// A prompt batch containing only system, developer, and user messages.
pub struct TurnInput {
    pub route: ModelRoute,
    pub messages: Vec<Message>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub defer_loading: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestHeader {
    pub config: ModelRoute,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<ToolDefinition>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderReason {
    Initial,
    Resume,
    Change,
}

/// An owned snapshot. Its messages come exclusively from the committed session projection.
#[derive(Clone)]
pub struct ModelRequest {
    pub session_id: SessionId,
    pub position: StepPosition,
    pub header: RequestHeader,
    pub messages: Vec<ModelMessage>,
}

/// A projected message with the metadata needed to replay an assistant
/// response or correlate a tool result with its provider-issued call id.
#[derive(Clone)]
pub struct ModelMessage {
    pub message: Message,
    pub replay_state: Option<ReplayState>,
    pub tool_call_id: Option<ToolCallId>,
    pub is_error: bool,
}

impl From<Message> for ModelMessage {
    fn from(message: Message) -> Self {
        Self {
            message,
            replay_state: None,
            tool_call_id: None,
            is_error: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolRequest {
    pub id: ToolCallId,
    pub name: String,
    /// Raw provider arguments. The tool adapter owns schema validation.
    pub arguments: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BlockType {
    Text,
    Reasoning,
    ToolCall,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum ContentBlock {
    Text { text: String },
    Reasoning { text: String },
    ToolCall(ToolRequest),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum FinishReason {
    Stop,
    ToolCalls,
    MaxTokens,
    Aborted { failure: Failure },
    Error { failure: Failure },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_read_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_write_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning_tokens: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReplayState {
    pub response: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocks: Option<Vec<Value>>,
}

/// Provider-owned retry controls captured with the serving model registration.
/// Numeric delay fields are milliseconds and may be fractional, matching the
/// TypeScript runtime's number-based backoff contract.
#[derive(Debug, Clone, PartialEq)]
pub enum RequestRetryPolicy {
    Normal {
        max_retries: u64,
        retryable_codes: Vec<String>,
        initial_delay_ms: f64,
        max_delay_ms: f64,
        jitter_ratio: f64,
    },
    Always {
        initial_delay_ms: f64,
        max_delay_ms: f64,
        jitter_ratio: f64,
    },
}

impl RequestRetryPolicy {
    pub fn default_normal() -> Self {
        Self::Normal {
            max_retries: 5,
            retryable_codes: [
                "EMPTY_RESPONSE",
                "RATE_LIMIT",
                "SERVER",
                "TIMEOUT",
                "TRANSPORT",
            ]
            .iter()
            .map(|code| (*code).to_owned())
            .collect(),
            initial_delay_ms: 500.0,
            max_delay_ms: 10_000.0,
            jitter_ratio: 0.1,
        }
    }

    pub fn mode(&self) -> &'static str {
        match self {
            Self::Normal { .. } => "normal",
            Self::Always { .. } => "always",
        }
    }

    pub fn backoff(&self) -> (f64, f64, f64) {
        match self {
            Self::Normal {
                initial_delay_ms,
                max_delay_ms,
                jitter_ratio,
                ..
            }
            | Self::Always {
                initial_delay_ms,
                max_delay_ms,
                jitter_ratio,
            } => (*initial_delay_ms, *max_delay_ms, *jitter_ratio),
        }
    }

    pub fn max_retries(&self) -> Option<u64> {
        match self {
            Self::Normal { max_retries, .. } => Some(*max_retries),
            Self::Always { .. } => None,
        }
    }

    pub fn retryable_codes(&self) -> Option<&[String]> {
        match self {
            Self::Normal {
                retryable_codes, ..
            } => Some(retryable_codes),
            Self::Always { .. } => None,
        }
    }
}

fn json_number(value: f64) -> String {
    if value.is_finite() && value.fract() == 0.0 && value.abs() <= 9_007_199_254_740_991.0 {
        format!("{}", value as u64)
    } else {
        serde_json::to_string(&value).unwrap_or_else(|_| "null".into())
    }
}

/// Exact stable policy identity used to separate retry budgets when a serving
/// registration is replaced by another policy for the same provider.
pub fn retry_policy_key(policy: &RequestRetryPolicy) -> String {
    let (initial, max, jitter) = policy.backoff();
    let backoff = format!(
        ",{},{},{}",
        json_number(initial),
        json_number(max),
        json_number(jitter)
    );
    match policy {
        RequestRetryPolicy::Always { .. } => format!("[\"always\"{backoff}]"),
        RequestRetryPolicy::Normal {
            max_retries,
            retryable_codes,
            ..
        } => {
            let mut codes = retryable_codes.clone();
            codes.sort();
            format!(
                "[\"normal\",{},{}{backoff}]",
                max_retries,
                serde_json::to_string(&codes).unwrap_or_else(|_| "[]".into()),
            )
        }
    }
}

/// Durable payload recorded before one provider-routed retry wait.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmRetryEvent {
    pub retry_id: String,
    pub turn: u64,
    pub step: u64,
    pub provider: String,
    pub mode: String,
    pub policy_key: String,
    pub retry: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_retries: Option<u64>,
    pub delay_ms: f64,
    pub failure: Failure,
}

/// Durable transition recorded after one retry delay completes.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmRetryStartedEvent {
    pub retry_id: String,
    pub turn: u64,
    pub step: u64,
    pub retry: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum StreamChunk {
    BlockStart {
        index: u64,
        block_type: BlockType,
    },
    TextDelta {
        index: u64,
        text: String,
    },
    ReasoningDelta {
        index: u64,
        text: String,
    },
    ToolCallDelta {
        index: u64,
        id: ToolCallId,
        #[serde(skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        arguments_delta: String,
    },
    BlockEnd {
        index: u64,
        block: ContentBlock,
    },
    Usage {
        usage: TokenUsage,
    },
    Finish {
        reason: FinishReason,
        #[serde(skip_serializing_if = "Option::is_none")]
        replay_state: Option<ReplayState>,
    },
}

/// Attempt identities are local to one attached session driver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AttemptId(pub(crate) String);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum AssistantFrame {
    Start {
        attempt_id: AttemptId,
        revision: u64,
        #[serde(flatten)]
        position: StepPosition,
    },
    Chunk {
        attempt_id: AttemptId,
        revision: u64,
        index: usize,
        time: i64,
        chunk: StreamChunk,
    },
    End {
        attempt_id: AttemptId,
        revision: u64,
        index: usize,
        outcome: AssistantSettlement,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "kebab-case",
    rename_all_fields = "camelCase"
)]
pub enum AssistantSettlement {
    Committed {
        event_type: AssistantEventType,
        seq: SessionSeq,
    },
    Abandoned,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AssistantEventType {
    #[serde(rename = "assistant/message")]
    Message,
    #[serde(rename = "assistant/attempt")]
    Attempt,
}

#[derive(Debug)]
pub struct AssistantMessage {
    pub position: StepPosition,
    pub route: ModelRoute,
    pub blocks: Vec<ContentBlock>,
    pub interrupted: bool,
    pub usage: Option<TokenUsage>,
    pub replay_state: Option<ReplayState>,
    pub stream: Vec<AssistantStreamRecord>,
}

/// Cancellation outcome for a call whose tool body never started.
pub const TOOL_ABORTED_BEFORE_DISPATCH: &str = "ABORTED_BEFORE_DISPATCH";

/// A model-visible tool failure with the exact content and durable error
/// identity settled by the tool pipeline or by conservative recovery.
#[derive(Debug, Clone)]
pub struct ToolError {
    pub message: String,
    pub name: Option<String>,
    pub code: Option<String>,
    pub reason: Option<String>,
    pub content: Vec<Value>,
    pub meta: Option<Value>,
}

impl ToolError {
    pub fn new(message: impl Into<String>, content: Vec<Value>) -> Self {
        Self {
            message: message.into(),
            name: None,
            code: None,
            reason: None,
            content,
            meta: None,
        }
    }

    pub fn with_info(
        message: impl Into<String>,
        name: impl Into<String>,
        code: impl Into<String>,
        reason: Option<String>,
        content: Vec<Value>,
    ) -> Self {
        Self {
            message: message.into(),
            name: Some(name.into()),
            code: Some(code.into()),
            reason,
            content,
            meta: None,
        }
    }
}

#[derive(Debug)]
pub enum ToolOutcome {
    Success { output: Value, concludes_turn: bool },
    Failed(ToolError),
    Interrupted,
}

/// Model-visible outcome after dispatch or conservative recovery of a pending call.
#[derive(Debug)]
pub enum ToolResult {
    Output(Value),
    Error(ToolError),
}

#[derive(Debug)]
pub enum TurnEvent {
    TurnStart {
        turn: u64,
    },
    StepStart(StepPosition),
    Input {
        position: StepPosition,
        message: Message,
    },
    RequestHeader {
        header: RequestHeader,
        reason: HeaderReason,
    },
    AssistantMessage(AssistantMessage),
    AssistantAttempt {
        position: StepPosition,
        stream: Vec<AssistantStreamRecord>,
    },
    LlmRetry(LlmRetryEvent),
    LlmRetryStarted(LlmRetryStartedEvent),
    ToolCall {
        position: StepPosition,
        call: ToolRequest,
    },
    ToolResult {
        position: StepPosition,
        call_id: ToolCallId,
        call_seq: Option<SessionSeq>,
        result: ToolResult,
    },
    StepEnd(StepPosition),
    TurnEnd {
        turn: u64,
        reason: TurnEndReason,
    },
}

impl TurnEvent {
    pub fn kind(&self) -> &'static str {
        use dsh_core::events::MessageRole;
        match self {
            Self::TurnStart { .. } => "turn/start",
            Self::StepStart(_) => "step/start",
            Self::Input { message, .. } => match message.role {
                MessageRole::System => "system/message",
                MessageRole::Developer => "developer/message",
                MessageRole::User => "user/message",
                MessageRole::Assistant => "assistant/message",
                MessageRole::Tool => "tool/result",
            },
            Self::RequestHeader { .. } => "request/header",
            Self::AssistantMessage(_) => "assistant/message",
            Self::AssistantAttempt { .. } => "assistant/attempt",
            Self::LlmRetry(_) => "llm/retry",
            Self::LlmRetryStarted(_) => "llm/retry-started",
            Self::ToolCall { .. } => "tool/call",
            Self::ToolResult { .. } => "tool/result",
            Self::StepEnd(_) => "step/end",
            Self::TurnEnd { .. } => "turn/end",
        }
    }
}

/// Commit/projection boundary supplied by the owning Session.
#[async_trait]
pub trait TurnSession: Send + Sync {
    /// Returns the committed sequence only after the committed view includes the event.
    /// Failure makes the committed boundary uncertain and stops further writes by this driver.
    async fn commit(&self, event: TurnEvent) -> Result<SessionSeq, Failure>;
    async fn current_header(&self) -> Result<Option<RequestHeader>, Failure>;
    async fn model_messages(&self) -> Result<Vec<ModelMessage>, Failure>;

    /// Remove the complete pending next-step input batch for the upcoming step.
    /// The oracle's durable inbox claim is atomic with its splice commits; the
    /// owner must not include next-turn followups in this batch. The driver
    /// calls this only after the previous step has settled.
    async fn claim_step_input(&self, position: StepPosition) -> Result<Vec<Message>, Failure>;

    /// Ordered transient notification. The observer must return promptly and without panicking.
    fn publish_assistant_frame(&self, frame: AssistantFrame);

    /// Reports an execution failure even if the caller stopped awaiting the turn.
    fn report_turn_error(&self, turn: u64, error: &TurnError);
}

pub type ModelStream = BoxStream<'static, Result<StreamChunk, Failure>>;

#[async_trait]
pub trait ModelAdapter: Send + Sync {
    /// Binds the route before admitting model-visible input. During cancellation,
    /// preparation returns only after its own pending work has settled.
    async fn prepare(
        &self,
        route: &ModelRoute,
        signal: &Cancellation,
    ) -> Result<Box<dyn PreparedModel>, Failure>;

    /// Provider-owned recovery policy captured for the serving registration.
    /// Adapters without recovery support return `None`.
    fn retry_policy(&self, _provider: &str) -> Option<RequestRetryPolicy> {
        None
    }
}

pub trait PreparedModel: Send + Sync {
    /// Effective route and resolved controls for the request header.
    fn route(&self) -> &ModelRoute;

    /// Opens one stream. Pending provider work lives in the stream and is released
    /// when it is dropped, including cancellation between chunks.
    fn stream(
        self: Box<Self>,
        request: ModelRequest,
        signal: Cancellation,
    ) -> Result<ModelStream, Failure>;
}

#[async_trait]
pub trait ToolResolver: Send + Sync {
    /// Owns route-specific admission. An error leaves no step resources acquired.
    async fn resolve(
        &self,
        position: StepPosition,
        route: &ModelRoute,
        signal: &Cancellation,
    ) -> Result<Box<dyn StepTools>, Failure>;
}

#[async_trait]
pub trait StepTools: Send + Sync {
    fn definitions(&self) -> &[ToolDefinition];

    /// Enforces step admission and tool authorization before running the call.
    /// Returns after the call settles. Expected per-tool errors are model-visible
    /// outcomes. An infrastructure error leaves the outcome unknown.
    async fn execute(
        &self,
        call: &ToolRequest,
        signal: &Cancellation,
    ) -> Result<ToolOutcome, Failure>;

    /// Releases this step's admission resources and waits for their cleanup.
    /// Failure reports cleanup errors after all owned work has settled.
    async fn dispose(self: Box<Self>) -> Result<(), Failure>;
}
