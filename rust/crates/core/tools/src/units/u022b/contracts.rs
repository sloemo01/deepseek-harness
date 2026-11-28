//! Invocation contracts shared by the u022b schema compiler and execution pipeline.
//!
//! The TypeScript oracle passes opaque application objects through several of
//! these fields. At this crate boundary those values are represented as
//! lossless JSON (`serde_json::Value`); all tool-visible wire data remains exact.

use std::collections::HashMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use dsh_core_agent::{Agent, Cancellation};
use dsh_core_scope::units::u041a::ScopeKey;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};
use dsh_prelude::tokio::sync::watch;

use super::presentation::{ToolCallView, ToolResultView};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;
pub type JsonValue = Value;
pub use dsh_llm_llm::units::u085a::{ContentBlock, ToolSchema};
pub use dsh_llm_llm::units::u085b::ToolCallBlock;

/// A durable user-role conversation message, owned by the LLM vocabulary crate.
pub type UserMessage = dsh_llm_llm::units::u085a::Message;

pub const RUN_CODE_NAME: &str = "run_code";
pub const TOOL_ABORTED: &str = "ABORTED";
pub const TOOL_ABORTED_BEFORE_DISPATCH: &str = "ABORTED_BEFORE_DISPATCH";
pub const TOOL_CONTEXT_UNAVAILABLE: &str = "TOOL_CONTEXT_UNAVAILABLE";
pub const APPROVAL_ERROR_NAME: &str = "ApprovalError";
pub const APPROVAL_REJECTED: &str = "APPROVAL_REJECTED";
pub const APPROVAL_CANCELLED: &str = "APPROVAL_CANCELLED";
pub const APPROVAL_UNAVAILABLE: &str = "APPROVAL_UNAVAILABLE";

/// Structured error identity carried by tool and policy failures.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct HarnessError {
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl HarnessError {
    pub fn harness(message: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: Some(code.into()),
            name: Some("HarnessError".into()),
            reason: None,
        }
    }

    pub fn named(
        name: impl Into<String>,
        message: impl Into<String>,
        code: impl Into<String>,
    ) -> Self {
        Self {
            message: message.into(),
            code: Some(code.into()),
            name: Some(name.into()),
            reason: None,
        }
    }

    pub fn type_error(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
            name: Some("TypeError".into()),
            reason: None,
        }
    }

    pub fn abort(message: impl Into<String>, code: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: Some(code.into()),
            name: Some("AbortError".into()),
            reason: None,
        }
    }

    pub fn info(&self) -> Option<ToolErrorInfo> {
        self.code.as_ref().map(|code| ToolErrorInfo {
            name: self.name.clone().unwrap_or_else(|| "HarnessError".into()),
            code: code.clone(),
            reason: self.reason.clone(),
        })
    }
}

impl fmt::Display for HarnessError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for HarnessError {}

pub fn tool_not_found_error(tool_name: &str, reachable_from: Option<&str>) -> HarnessError {
    HarnessError::named(
        "ToolNotFoundError",
        match reachable_from {
            Some(reachable) => format!("unknown tool \"{tool_name}\": {reachable}"),
            None => format!("unknown tool \"{tool_name}\""),
        },
        "UNKNOWN_TOOL",
    )
}

pub fn tool_output_error(tool_name: &str, violations: &[String]) -> HarnessError {
    HarnessError::named(
        "ToolOutputError",
        format!(
            "tool \"{tool_name}\" returned invalid output: {}",
            violations.join("; ")
        ),
        "INVALID_TOOL_OUTPUT",
    )
}

pub fn tool_args_error(violations: &[String]) -> HarnessError {
    ToolArgsError::new(violations.to_vec()).into()
}

/// Invalid model-generated arguments for a typed tool.
///
/// This is the canonical `ToolArgsError` subclass from the TypeScript oracle:
/// name `ToolArgsError`, code `INVALID_ARGS`, and violations joined in schema
/// walk order after the exact `invalid arguments: ` prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolArgsError {
    pub violations: Vec<String>,
}

impl ToolArgsError {
    pub fn new(violations: Vec<String>) -> Self {
        Self { violations }
    }

    pub fn error_name(&self) -> &'static str {
        "ToolArgsError"
    }

    pub fn code(&self) -> &'static str {
        "INVALID_ARGS"
    }

    pub fn into_harness_error(self) -> HarnessError {
        HarnessError::named(self.error_name(), self.to_string(), self.code())
    }
}

impl fmt::Display for ToolArgsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid arguments: {}", self.violations.join("; "))
    }
}

impl std::error::Error for ToolArgsError {}

impl From<ToolArgsError> for HarnessError {
    fn from(error: ToolArgsError) -> Self {
        error.into_harness_error()
    }
}

/// Required tool runtime context was unavailable.
///
/// This is the canonical `ToolContextUnavailableError` subclass: name
/// `ToolContextUnavailableError`, code `TOOL_CONTEXT_UNAVAILABLE`, and the
/// caller-supplied message verbatim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolContextUnavailableError {
    pub message: String,
}

impl ToolContextUnavailableError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn error_name(&self) -> &'static str {
        "ToolContextUnavailableError"
    }

    pub fn code(&self) -> &'static str {
        TOOL_CONTEXT_UNAVAILABLE
    }

    pub fn into_harness_error(self) -> HarnessError {
        {
            let name = self.error_name();
            let code = self.code();
            HarnessError::named(name, self.message, code)
        }
    }
}

impl fmt::Display for ToolContextUnavailableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ToolContextUnavailableError {}

impl From<ToolContextUnavailableError> for HarnessError {
    fn from(error: ToolContextUnavailableError) -> Self {
        error.into_harness_error()
    }
}

/// Structured error metadata preserved on a failed tool result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ToolErrorInfo {
    pub name: String,
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Canonical failure detail; internal routing information remains optional.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ToolFailure {
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub info: Option<ToolErrorInfo>,
}

/// Cooperative cancellation signal analogous to `AbortSignal`.
#[derive(Clone)]
pub struct ToolSignal {
    inner: Arc<SignalInner>,
}

struct SignalInner {
    aborted: AtomicBool,
    reason: Mutex<Option<HarnessError>>,
    updates: watch::Sender<bool>,
    linked: Option<Cancellation>,
}

impl fmt::Debug for ToolSignal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ToolSignal")
            .field("aborted", &self.aborted())
            .finish_non_exhaustive()
    }
}

impl Default for ToolSignal {
    fn default() -> Self {
        Self::new()
    }
}

impl ToolSignal {
    pub fn new() -> Self {
        let (updates, _) = watch::channel(false);
        Self {
            inner: Arc::new(SignalInner {
                aborted: AtomicBool::new(false),
                reason: Mutex::new(None),
                updates,
                linked: None,
            }),
        }
    }

    /// Share one loop cancellation authority without a forwarding task. The
    /// link is a single bounded owner; cancellation is visible synchronously
    /// through `aborted` exactly as an oracle AbortSignal would be.
    pub fn linked_with(cancellation: Cancellation) -> Self {
        let (updates, _) = watch::channel(false);
        Self {
            inner: Arc::new(SignalInner {
                aborted: AtomicBool::new(false),
                reason: Mutex::new(None),
                updates,
                linked: Some(cancellation),
            }),
        }
    }

    pub fn new_aborted(reason: HarnessError) -> Self {
        let signal = Self::new();
        signal.abort(reason);
        signal
    }

    pub fn abort(&self, reason: HarnessError) {
        let mut stored_reason = self.inner.reason.lock().expect("signal reason poisoned");
        if self.inner.aborted.load(Ordering::SeqCst) {
            return;
        }
        *stored_reason = Some(reason);
        self.inner.aborted.store(true, Ordering::SeqCst);
        drop(stored_reason);
        self.inner.updates.send_replace(true);
    }

    pub fn aborted(&self) -> bool {
        self.inner.aborted.load(Ordering::SeqCst)
            || self
                .inner
                .linked
                .as_ref()
                .is_some_and(|linked| linked.cause().is_some())
    }

    /// Whether two handles share one signal state, matching AbortSignal object
    /// identity in the oracle's cancellation fusion fast path.
    pub fn same_as(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }

    pub fn reason(&self) -> Option<HarnessError> {
        self.inner
            .reason
            .lock()
            .expect("signal reason poisoned")
            .clone()
            .or_else(|| {
                let cause = self.inner.linked.as_ref()?.cause()?;
                Some(HarnessError::named(
                    "AbortError",
                    format!("tool call aborted: {cause:?}"),
                    TOOL_ABORTED,
                ))
            })
    }

    pub async fn wait(&self) {
        if self.aborted() {
            return;
        }
        if let Some(linked) = self.inner.linked.clone() {
            dsh_prelude::tokio::select! {
                _ = linked.cancelled() => {},
                _ = self.wait_local() => {},
            }
        } else {
            self.wait_local().await;
        }
    }

    async fn wait_local(&self) {
        let mut receiver = self.inner.updates.subscribe();
        loop {
            if self.inner.aborted.load(Ordering::SeqCst) {
                return;
            }
            if receiver.changed().await.is_err() {
                return;
            }
        }
    }
}

/// Executor-assigned opaque correlation token.
pub type ToolExecutionToken = u64;

static NEXT_TOKEN: AtomicU64 = AtomicU64::new(1);

pub(crate) fn create_execution_token() -> ToolExecutionToken {
    NEXT_TOKEN.fetch_add(1, Ordering::Relaxed)
}

/// Scheduling mode for one pending call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "kind", rename_all = "kebab-case")]
pub enum ToolExecutionMode {
    Parallel,
    Exclusive,
}

/// One step's admitted registrations. Admission is exact-owner scoped and can
/// be closed after the owning batch settles, mirroring the oracle's
/// `ResolvedToolSet.view(scope)` lookup contract.
#[derive(Clone, Default)]
pub struct ResolvedToolSet {
    tools: Arc<HashMap<String, Arc<ToolDefinition>>>,
    owner: Option<ScopeKey>,
    closed: Arc<AtomicBool>,
}

impl ResolvedToolSet {
    pub fn new(tools: impl IntoIterator<Item = Arc<ToolDefinition>>) -> Self {
        Self::for_owner(tools, None)
    }

    pub fn for_owner(
        tools: impl IntoIterator<Item = Arc<ToolDefinition>>,
        owner: Option<ScopeKey>,
    ) -> Self {
        Self {
            tools: Arc::new(
                tools
                    .into_iter()
                    .map(|tool| (tool.name.clone(), tool))
                    .collect(),
            ),
            owner,
            closed: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn empty() -> Self {
        Self::default()
    }

    pub fn dispose(&self) {
        self.closed.store(true, Ordering::SeqCst);
    }

    pub fn get_for(&self, name: &str, owner: Option<&ScopeKey>) -> Option<Arc<ToolDefinition>> {
        if self.closed.load(Ordering::SeqCst) || self.owner.as_ref() != owner {
            return None;
        }
        self.tools.get(name).cloned()
    }

    pub fn get(&self, name: &str) -> Option<Arc<ToolDefinition>> {
        self.get_for(name, None)
    }

    pub fn len(&self) -> usize {
        self.tools.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tools.is_empty()
    }
}

/// Parsed input to the shared invocation pipeline.
#[derive(Clone)]
pub struct ToolExecutionInput {
    pub call_id: String,
    pub root_call_id: Option<String>,
    pub name: String,
    pub schema: Option<ToolSchema>,
    pub arguments: Value,
    pub agent: Option<Arc<Agent>>,
    pub tool_set: Option<ResolvedToolSet>,
    pub parent: Option<ToolExecutionToken>,
    pub signal: ToolSignal,
}

impl ToolExecutionInput {
    pub fn root(
        call_id: impl Into<String>,
        name: impl Into<String>,
        arguments: Value,
        signal: ToolSignal,
    ) -> Self {
        Self {
            call_id: call_id.into(),
            root_call_id: None,
            name: name.into(),
            schema: None,
            arguments,
            agent: None,
            tool_set: None,
            parent: None,
            signal,
        }
    }
}

pub type FinalizeContentFn = dyn Fn(&ToolRunContext, &ToolExecutionResult) -> Result<Option<Vec<ContentBlock>>, HarnessError>
    + Send
    + Sync;
pub type ProjectContentFn = dyn Fn(&ToolRunContext, &ToolExecutionResult) -> Result<Option<Vec<ContentBlock>>, HarnessError>
    + Send
    + Sync;

/// Runtime context handed to an accepted tool implementation.
#[derive(Clone)]
pub struct ToolRunContext {
    pub token: ToolExecutionToken,
    pub call_id: String,
    pub root_call_id: String,
    pub name: String,
    pub schema: Option<ToolSchema>,
    pub arguments: Value,
    pub agent: Option<Arc<Agent>>,
    pub tool_set: Option<ResolvedToolSet>,
    pub parent: Option<ToolExecutionToken>,
    signal: Arc<Mutex<ToolSignal>>,
    pub(crate) caller_signal: ToolSignal,
    pub(crate) body_invoked: Arc<AtomicBool>,
    deferred_contexts: Arc<Mutex<Vec<UserMessage>>>,
    concluded: Arc<AtomicBool>,
    pub(crate) content_finalizer: Arc<Mutex<Option<Arc<FinalizeContentFn>>>>,
    pub(crate) content_projector: Arc<Mutex<Option<Arc<ProjectContentFn>>>>,
}

impl ToolRunContext {
    pub(crate) fn from_input(input: &ToolExecutionInput, token: ToolExecutionToken) -> Self {
        Self {
            token,
            call_id: input.call_id.clone(),
            root_call_id: input
                .root_call_id
                .clone()
                .unwrap_or_else(|| input.call_id.clone()),
            name: input.name.clone(),
            schema: input.schema.clone(),
            arguments: input.arguments.clone(),
            agent: input.agent.clone(),
            tool_set: input.tool_set.clone(),
            parent: input.parent,
            signal: Arc::new(Mutex::new(input.signal.clone())),
            caller_signal: input.signal.clone(),
            body_invoked: Arc::new(AtomicBool::new(false)),
            deferred_contexts: Arc::new(Mutex::new(Vec::new())),
            concluded: Arc::new(AtomicBool::new(false)),
            content_finalizer: Arc::new(Mutex::new(None)),
            content_projector: Arc::new(Mutex::new(None)),
        }
    }

    pub fn signal(&self) -> ToolSignal {
        self.signal.lock().expect("tool signal poisoned").clone()
    }

    pub fn replace_signal(&self, signal: ToolSignal) {
        *self.signal.lock().expect("tool signal poisoned") = signal;
    }

    pub fn defer_context(&self, context: UserMessage) {
        self.deferred_contexts
            .lock()
            .expect("deferred contexts poisoned")
            .push(context);
    }

    pub(crate) fn deferred_contexts(&self) -> Vec<UserMessage> {
        self.deferred_contexts
            .lock()
            .expect("deferred contexts poisoned")
            .clone()
    }

    pub fn conclude_turn(&self) {
        self.concluded.store(true, Ordering::SeqCst);
    }

    pub(crate) fn concludes_turn(&self) -> bool {
        self.concluded.load(Ordering::SeqCst)
    }
}

/// The completed outcome handed to a completed-state presenter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ToolResult {
    pub content: Vec<ContentBlock>,
    pub is_error: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

/// Discriminated execution-local outcome of one call. `canonical_token` is
/// process-local correlation metadata and is never serialized.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ToolExecutionResult {
    pub is_error: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ToolFailure>,
    pub content: Vec<ContentBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub additional_contexts: Vec<UserMessage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub concludes_turn: Option<bool>,
    #[serde(skip)]
    pub(crate) canonical_token: Option<ToolExecutionToken>,
}

impl ToolExecutionResult {
    pub fn success(value: Value, content: Vec<ContentBlock>) -> Self {
        Self {
            is_error: false,
            value: Some(value),
            error: None,
            content,
            meta: None,
            additional_contexts: Vec::new(),
            concludes_turn: None,
            canonical_token: None,
        }
    }

    pub fn failure(message: impl Into<String>, info: Option<ToolErrorInfo>) -> Self {
        let message = message.into();
        Self {
            is_error: true,
            value: None,
            error: Some(ToolFailure {
                message: message.clone(),
                info,
            }),
            content: vec![ContentBlock::Text {
                text: format!("Error: {message}"),
            }],
            meta: None,
            additional_contexts: Vec::new(),
            concludes_turn: None,
            canonical_token: None,
        }
    }

    pub fn as_tool_result(&self) -> ToolResult {
        ToolResult {
            content: self.content.clone(),
            is_error: self.is_error,
            meta: self.meta.clone(),
        }
    }
}

/// Pre-dispatch decision produced by the `tools/pre-execute` waterfall.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "kind", rename_all = "kebab-case")]
pub enum PreToolDecision {
    Allow,
    Deny {
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        info: Option<ToolErrorInfo>,
    },
    Cancel,
    Ask {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        #[serde(
            rename = "displayReason",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        display_reason: Option<Value>,
    },
}

/// Post-dispatch decision produced by the `tools/post-execute` waterfall.
#[derive(Debug, Clone, PartialEq)]
pub enum PostToolDecision {
    Accept {
        content: Option<Vec<ContentBlock>>,
        value: Option<Value>,
        additional_contexts: Vec<UserMessage>,
    },
    Block {
        feedback: Vec<ContentBlock>,
        info: Option<ToolErrorInfo>,
        additional_contexts: Vec<UserMessage>,
    },
}

impl Default for PostToolDecision {
    fn default() -> Self {
        Self::Accept {
            content: None,
            value: None,
            additional_contexts: Vec::new(),
        }
    }
}

/// A monotonic guard denial.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolGuardDenial {
    pub reason: String,
    pub info: Option<ToolErrorInfo>,
}

pub type ExecuteFn =
    dyn Fn(Value, ToolRunContext) -> BoxFuture<'static, Result<Value, HarnessError>> + Send + Sync;
pub type RenderFn = dyn Fn(&Value, &Value) -> Result<Vec<ContentBlock>, HarnessError> + Send + Sync;
pub type PresentationMetaFn = dyn Fn(&Value, &Value) -> Result<Value, HarnessError> + Send + Sync;
pub type IsConcurrencySafeFn = dyn Fn(&Value) -> bool + Send + Sync;
pub type PresentCallFn = dyn Fn(&Value) -> Option<ToolCallView> + Send + Sync;
pub type PresentResultFn = dyn Fn(&Value, &ToolResult) -> Option<ToolResultView> + Send + Sync;

/// Tool-owned canonical output declaration.
#[derive(Clone)]
pub struct ToolOutputDefinition {
    pub schema: Value,
    pub render: Arc<RenderFn>,
    pub presentation_meta: Option<Arc<PresentationMetaFn>>,
}

/// A registered tool: schema, execution body, and pure projections.
#[derive(Clone)]
pub struct ToolDefinition {
    pub name: String,
    pub description: String,
    pub parameters: Map<String, Value>,
    pub defer_loading: Option<bool>,
    pub timeout_ms: Option<f64>,
    pub output: ToolOutputDefinition,
    pub execute: Arc<ExecuteFn>,
    pub project_content: Option<Arc<ProjectContentFn>>,
    pub finalize_content: Option<Arc<FinalizeContentFn>>,
    pub is_concurrency_safe: Option<Arc<IsConcurrencySafeFn>>,
    pub present_call: Option<Arc<PresentCallFn>>,
    pub present_result: Option<Arc<PresentResultFn>>,
}

impl ToolDefinition {
    pub fn schema(&self) -> ToolSchema {
        ToolSchema {
            name: self.name.clone(),
            description: self.description.clone(),
            parameters: self.parameters.clone(),
            defer_loading: self.defer_loading,
        }
    }
}

/// Approval resolution outcome from the approval seam.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApprovalOutcome {
    AllowedOnce,
    Rejected,
    Cancelled,
    Unavailable,
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core_agent::{CancelCause, CancelSource};

    #[test]
    fn linked_signal_observes_cancellation_without_a_forwarding_task() {
        let (source, cancellation) = CancelSource::new();
        let signal = ToolSignal::linked_with(cancellation);
        assert!(!signal.aborted());
        assert!(source.cancel(CancelCause::User));
        assert!(signal.aborted());
        let reason = signal.reason().expect("linked cancellation reason");
        assert_eq!(reason.name.as_deref(), Some("AbortError"));
        assert_eq!(reason.code.as_deref(), Some(TOOL_ABORTED));
    }
}
