//! Narrow cross-lane facades for capability seams whose Rust implementations
//! are owned by other migration units.
//!
//! The TypeScript oracle imports these seams from other packages:
//!
//! - `defineTool`, `ToolArgsError`, `ToolContextUnavailableError`, and the
//!   `ctx.tools` registry come from `@deepseek-ai/dsh-tools` (Rust lane for
//!   `crates/core/tools` is not yet implemented).
//! - `ctx.userQuestions` (`ask` / `askTimed`) comes from
//!   `@deepseek-ai/dsh-user-questions` (Rust lane `u006c` of
//!   `crates/interaction/user-questions` is not yet implemented).
//! - `Agent` identity and `ToolCallId` come from `@deepseek-ai/dsh-agent` and
//!   `@deepseek-ai/dsh-llm` respectively.
//!
//! Each facade below is intentionally minimal: it carries exactly the data the
//! oracle moves across the boundary and nothing else. When the owning lanes
//! land, integration replaces these definitions with the real seam types; the
//! tool behavior in this unit must not change.

use dsh_prelude::anyhow;
use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Value};
use dsh_prelude::tokio::sync::Notify;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Opaque agent identity passed through to the user-questions service.
///
/// The oracle types this as `Agent` from `@deepseek-ai/dsh-agent`; the tool
/// never inspects it, it only forwards it into the service request. The real
/// agent type is owned by another lane, so this facade is an opaque cloneable
/// handle over any sendable agent representation.
#[derive(Clone)]
pub struct AgentHandle(pub Arc<dyn std::any::Any + Send + Sync>);

impl fmt::Debug for AgentHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AgentHandle(..)")
    }
}

/// Tool call identifier (`ToolCallId` in `@deepseek-ai/dsh-llm`).
///
/// Branded in TypeScript; here a newtype keeps it distinct from arbitrary
/// strings at the seam boundary.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ToolCallId(pub String);

impl fmt::Display for ToolCallId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Cloneable cancellation token analogous to the browser `AbortSignal` the
/// oracle threads through `exec.signal` into the service request.
#[derive(Clone, Default)]
pub struct CancellationToken {
    inner: Arc<CancellationState>,
}

#[derive(Default)]
struct CancellationState {
    cancelled: AtomicBool,
    notify: Notify,
}

impl CancellationToken {
    /// Create a live token.
    pub fn new() -> Self {
        Self::default()
    }

    /// Cancel every current and future waiter.
    pub fn cancel(&self) {
        if !self.inner.cancelled.swap(true, Ordering::SeqCst) {
            self.inner.notify.notify_waiters();
        }
    }

    /// Whether cancellation has been requested.
    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::SeqCst)
    }

    /// Wait until cancellation.
    pub async fn cancelled(&self) {
        if self.is_cancelled() {
            return;
        }
        self.inner.notify.notified().await;
    }
}

/// Execution context handed to a tool's `execute` (`ToolExecution` in
/// `@deepseek-ai/dsh-tools`). Owns the calling agent identity, the tool call
/// id, and the cancellation lifetime of the invocation.
pub struct ToolExecution {
    /// Agent performing the call; absent outside a live agent run.
    pub agent: Option<AgentHandle>,
    /// Id of this tool call; the timed tool keys its indefinite wait by it.
    pub call_id: ToolCallId,
    /// Cancellation lifetime of the pending request.
    pub signal: CancellationToken,
}

/// Invalid tool arguments (`ToolArgsError` in `@deepseek-ai/dsh-tools`).
///
/// Carries the same validation-message list shape the executor surfaces to
/// the model as a failed tool result rather than a crash.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolArgsError(pub Vec<String>);

impl fmt::Display for ToolArgsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid tool arguments: {}", self.0.join("; "))
    }
}

impl std::error::Error for ToolArgsError {}

/// A tool required runtime context that was unavailable
/// (`ToolContextUnavailableError` in `@deepseek-ai/dsh-tools`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolContextUnavailableError(pub String);

impl fmt::Display for ToolContextUnavailableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "tool context unavailable: {}", self.0)
    }
}

impl std::error::Error for ToolContextUnavailableError {}

/// Failure of tool execution, mirroring the `@deepseek-ai/dsh-tools` error
/// taxonomy for the cases this tool raises.
#[derive(Debug)]
pub enum ToolError {
    /// Invalid arguments supplied by the model.
    Args(ToolArgsError),
    /// Required execution context was unavailable.
    ContextUnavailable(ToolContextUnavailableError),
    /// The user-questions service failed or the request was aborted.
    Service(anyhow::Error),
}

impl fmt::Display for ToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ToolError::Args(error) => write!(f, "{error}"),
            ToolError::ContextUnavailable(error) => write!(f, "{error}"),
            ToolError::Service(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for ToolError {}

/// One selectable answer offered to the user, in service-request form
/// (`AskUserQuestionOption` in `@deepseek-ai/dsh-user-questions/types`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskUserQuestionOption {
    /// User-facing label.
    pub label: String,
    /// Optional extra context rendered by capable UIs.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// One question in a user-questions request, in service-request form
/// (`AskUserQuestionItem`). Field names use camelCase in serialization to
/// match the wire/persistence format of the TypeScript service.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AskUserQuestionItem {
    /// Stable caller-provided question id, echoed in the answer.
    pub id: String,
    /// The question to display.
    pub question: String,
    /// Optional short heading/group label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    /// Optional choices the UI can render as a menu.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub options: Option<Vec<AskUserQuestionOption>>,
    /// Whether more than one option may be selected. Defaults to single-select.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub multi_select: Option<bool>,
}

/// Answer to one question (`AskUserQuestionAnswerItem`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskUserQuestionAnswerItem {
    /// The answered question id.
    pub id: String,
    /// Selected option labels. May accompany custom text for a multi-select question.
    pub selected: Vec<String>,
    /// Optional free-text "Other" answer.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom: Option<String>,
}

/// The human's answer batch (`AskUserQuestionAnswer`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AskUserQuestionAnswer {
    /// Structured answers keyed by question id.
    pub answers: Vec<AskUserQuestionAnswerItem>,
}

/// Keyed wait metadata (`wait` in `AskUserQuestionRequestEvent`): the Client
/// card is keyed by the tool call so the UI can reopen a closed panel from the
/// tool call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuestionWait {
    /// Tool call the Client card is keyed by.
    pub call_id: ToolCallId,
    /// True for a foreground wait that requires a Client claim; absent for indefinite waits.
    pub timed: bool,
}

/// Request for a human answer (`AskUserQuestionRequestEvent`), translated
/// one-to-one from the tool schema by the execute implementation.
pub struct AskUserQuestionRequest {
    /// Questions to display.
    pub questions: Vec<AskUserQuestionItem>,
    /// Agent identity projected to the corresponding Client Context in transit.
    pub agent: Option<AgentHandle>,
    /// Cancellation lifetime of the pending request.
    pub signal: CancellationToken,
    /// Tool call the Client card is keyed by.
    pub wait: Option<QuestionWait>,
}

/// Timed ask result returned when the foreground answer window closes
/// (`TimedUserQuestionResult` in `@deepseek-ai/dsh-user-questions`).
pub enum TimedUserQuestionResult {
    /// An answer batch arrived inside the window.
    Answered(AskUserQuestionAnswer),
    /// The foreground wait expired; the questions remain answerable.
    Pending {
        /// Tool call whose unanswered questions remain pending.
        call_id: ToolCallId,
    },
}

/// Service Definition facade for `ctx.userQuestions`
/// (`UserQuestionService` in `@deepseek-ai/dsh-user-questions`).
///
/// The tool only ever calls `ask` and `askTimed`; the waterfall plumbing,
/// projection, and reply steering belong to the owning lane.
#[async_trait]
pub trait UserQuestions: Send + Sync {
    /// Ask composed answerers for structured user input, waiting indefinitely
    /// (or for an unkeyed answer when `wait` is absent).
    async fn ask(&self, request: AskUserQuestionRequest) -> anyhow::Result<AskUserQuestionAnswer>;

    /// Ask with a foreground wait in milliseconds. Returns
    /// [`TimedUserQuestionResult::Pending`] when the window closes unanswered.
    async fn ask_timed(
        &self,
        request: AskUserQuestionRequest,
        call_id: ToolCallId,
        timeout_ms: u64,
    ) -> anyhow::Result<TimedUserQuestionResult>;
}

/// Type-erased asynchronous tool execute implementation.
pub type ExecuteFn = Arc<
    dyn Fn(Value, &ToolExecution) -> Pin<Box<dyn Future<Output = Result<Value, ToolError>> + Send>>
        + Send
        + Sync,
>;

/// A model-facing tool definition as registered with `ctx.tools`
/// (`defineTool` in `@deepseek-ai/dsh-tools`).
///
/// `parameters` and `output_schema` use the `dsh-tools` schema DSL verbatim —
/// the same per-property `required` shape the TypeScript oracle declares — so
/// the model-visible tool schema is byte-identical to the oracle once the
/// executor lane serializes it.
pub struct ToolDefinition {
    /// Tool name as the model invokes it.
    pub name: &'static str,
    /// Model-facing description, verbatim oracle copy.
    pub description: String,
    /// Parameter schema in the `dsh-tools` schema DSL.
    pub parameters: Value,
    /// Output schema in the `dsh-tools` schema DSL.
    pub output_schema: Value,
    /// Render a structured result into model-facing content blocks. The
    /// oracle renders `JSON.stringify(value)` as a single text block.
    pub render: fn(&Value, &Value) -> Vec<ContentBlock>,
    /// Execute implementation.
    pub execute: ExecuteFn,
}

/// One model-facing content block in a rendered tool result.
pub enum ContentBlock {
    /// A text block.
    Text(String),
}

/// Render a structured tool result the way the oracle does: one text block
/// carrying `JSON.stringify(value)` (compact JSON, no spaces).
pub fn render_json(_args: &Value, value: &Value) -> Vec<ContentBlock> {
    vec![ContentBlock::Text(
        serde_json::to_string(value).unwrap_or_else(
            // serde_json::to_string only fails on non-string map keys or write
            // errors; tool results here are plain JSON values, so the fallback is
            // unreachable in practice but keeps rendering total.
            |_| "null".to_string(),
        ),
    )]
}

/// Registry facade for `ctx.tools`: the Consumer side of the tools capability
/// seam. Integration replaces this with the real registry owned by the
/// `dsh-tools` lane.
pub trait ToolRegistry {
    /// Register a tool definition. The oracle returns a disposer in cordis;
    /// the facade returns `()` because disposal belongs to the runtime lane.
    fn register(&mut self, definition: ToolDefinition);
}
