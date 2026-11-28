//! Canonical value types used by the Rust tool fixture pipeline.
//!
//! TypeScript-only object identities that do not yet have a stable Rust owner
//! (`Agent`, `ResolvedToolSet`, and `UserMessage`) are carried as opaque or
//! lossless JSON values at this boundary rather than being redefined here.

use std::any::Any;
use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use dsh_llm_llm::units::u085a::ContentBlock;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;
use tokio_util::sync::CancellationToken;

/// Context service key used by the TypeScript `ctx.tools` injection.
pub const TOOLS_SERVICE_KEY: &str = "tools";
/// Context service key used by the TypeScript opportunistic `ctx.get('approval')` seam.
pub const APPROVAL_SERVICE_KEY: &str = "approval";

/// Opaque agent object passed through to the tools service without interpreting it here.
pub type OpaqueAgent = Arc<dyn Any + Send + Sync>;
/// Opaque step admission passed through to the tools service without interpreting it here.
pub type OpaqueResolvedToolSet = Arc<dyn Any + Send + Sync>;

/// Structured `{ name, code }` identity carried by a tool failure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ToolErrorInfo {
    pub name: String,
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// Canonical failure detail on a tool execution result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ToolFailure {
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub info: Option<ToolErrorInfo>,
}

/// Rust error value used where the TypeScript implementation throws.
///
/// `info` is present only for errors corresponding to `HarnessError`; plain
/// `Error`/`TypeError` failures deliberately have no routable tool identity.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolFixtureError {
    pub message: String,
    pub info: Option<ToolErrorInfo>,
    /// JavaScript `Error.name` for failures that do not carry Harness identity.
    pub plain_name: Option<String>,
}

impl ToolFixtureError {
    pub fn plain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            info: None,
            plain_name: None,
        }
    }

    pub fn named_plain(message: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            info: None,
            plain_name: Some(name.into()),
        }
    }

    pub fn harness(message: impl Into<String>, name: &str, code: &str) -> Self {
        Self {
            message: message.into(),
            info: Some(ToolErrorInfo {
                name: name.to_owned(),
                code: code.to_owned(),
                reason: None,
            }),
            plain_name: None,
        }
    }

    pub fn type_error(message: impl Into<String>) -> Self {
        Self::plain(message)
    }

    pub fn invalid_args(violations: &[String]) -> Self {
        Self::harness(
            format!("invalid arguments: {}", violations.join("; ")),
            "ToolArgsError",
            "INVALID_ARGS",
        )
    }

    pub fn unknown_tool(tool_name: &str) -> Self {
        Self::harness(
            format!("unknown tool \"{tool_name}\""),
            "ToolNotFoundError",
            "UNKNOWN_TOOL",
        )
    }

    pub fn invalid_output(tool_name: &str, violations: &[String]) -> Self {
        Self::harness(
            format!(
                "tool \"{tool_name}\" returned invalid output: {}",
                violations.join("; ")
            ),
            "ToolOutputError",
            "INVALID_TOOL_OUTPUT",
        )
    }

    pub fn unsupported_schema(message: impl Into<String>) -> Self {
        Self::harness(message, "JsonSchemaError", "UNSUPPORTED_SCHEMA")
    }
}

impl fmt::Display for ToolFixtureError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ToolFixtureError {}

/// Opaque same-process identity assigned by the execution pipeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ToolExecutionToken(u64);

impl ToolExecutionToken {
    fn mint() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self(NEXT.fetch_add(1, Ordering::Relaxed))
    }
}

/// Parsed input to the shared invocation pipeline.
#[derive(Clone)]
pub struct ToolExecutionInput {
    pub call_id: String,
    /// Root model-requested call. `None` selects `call_id`, matching the TypeScript default.
    pub root_call_id: Option<String>,
    pub name: String,
    /// Executor-owned binding schema for a nested program-transport call.
    pub schema: Option<Value>,
    /// Already parsed lossless JSON arguments.
    pub arguments: Value,
    pub agent: Option<OpaqueAgent>,
    pub tool_set: Option<OpaqueResolvedToolSet>,
    pub parent: Option<ToolExecutionToken>,
    pub signal: CancellationToken,
}

struct ToolRunContextInner {
    token: ToolExecutionToken,
    call_id: String,
    root_call_id: String,
    name: String,
    schema: Option<Value>,
    arguments: Value,
    agent: Option<OpaqueAgent>,
    tool_set: Option<OpaqueResolvedToolSet>,
    parent: Option<ToolExecutionToken>,
    caller_signal: CancellationToken,
    signal: Mutex<CancellationToken>,
    deferred_contexts: Mutex<Vec<Value>>,
    conclude_turn: AtomicBool,
}

/// Immutable execution identity plus execution-local context deferral.
///
/// The interior state is shared by clones exactly like the single object passed
/// through the TypeScript pipeline.
#[derive(Clone)]
pub struct ToolRunContext {
    inner: Arc<ToolRunContextInner>,
}

impl ToolRunContext {
    pub(crate) fn new(input: &ToolExecutionInput) -> Self {
        Self {
            inner: Arc::new(ToolRunContextInner {
                token: ToolExecutionToken::mint(),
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
                caller_signal: input.signal.clone(),
                signal: Mutex::new(input.signal.clone()),
                deferred_contexts: Mutex::new(Vec::new()),
                conclude_turn: AtomicBool::new(false),
            }),
        }
    }

    pub fn token(&self) -> ToolExecutionToken {
        self.inner.token
    }
    pub fn call_id(&self) -> &str {
        &self.inner.call_id
    }
    pub fn root_call_id(&self) -> &str {
        &self.inner.root_call_id
    }
    pub fn name(&self) -> &str {
        &self.inner.name
    }
    pub fn schema(&self) -> Option<&Value> {
        self.inner.schema.as_ref()
    }
    pub fn arguments(&self) -> &Value {
        &self.inner.arguments
    }
    pub fn agent(&self) -> Option<&OpaqueAgent> {
        self.inner.agent.as_ref()
    }
    pub fn tool_set(&self) -> Option<&OpaqueResolvedToolSet> {
        self.inner.tool_set.as_ref()
    }
    pub fn parent(&self) -> Option<ToolExecutionToken> {
        self.inner.parent
    }
    /// Cancellation currently visible to the next wrapper or tool body.
    pub fn signal(&self) -> CancellationToken {
        self.inner
            .signal
            .lock()
            .expect("execution signal poisoned")
            .clone()
    }

    /// Original caller-owned cancellation, never replaced by around-dispatch wrappers.
    pub fn caller_signal(&self) -> CancellationToken {
        self.inner.caller_signal.clone()
    }

    /// Replace the signal visible to the next wrapper or body.
    ///
    /// The pipeline fuses this replacement with the caller signal while the
    /// body runs and restores it afterward, matching `ToolDispatchExecution`.
    pub fn replace_signal(&self, signal: CancellationToken) {
        *self.inner.signal.lock().expect("execution signal poisoned") = signal;
    }

    /// Defer one user-visible context value until this execution's result commits.
    pub fn defer_context(&self, context: Value) {
        self.inner
            .deferred_contexts
            .lock()
            .expect("deferred contexts poisoned")
            .push(context);
    }

    /// Mark a successful final result as terminal for the current agent turn.
    pub fn conclude_turn(&self) {
        self.inner.conclude_turn.store(true, Ordering::SeqCst);
    }

    pub(crate) fn take_deferred_contexts(&self) -> Vec<Value> {
        std::mem::take(
            &mut *self
                .inner
                .deferred_contexts
                .lock()
                .expect("deferred contexts poisoned"),
        )
    }

    pub(crate) fn concludes_turn(&self) -> bool {
        self.inner.conclude_turn.load(Ordering::SeqCst)
    }
}

/// The completed outcome handed to a result presenter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ToolResult {
    pub content: Vec<ContentBlock>,
    pub is_error: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
}

/// Discriminated execution-local outcome of one tool call.
///
/// `value` is `Some` only for successful executions. `additional_contexts` is
/// `None` when the field was absent, preserving the TypeScript shape exactly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ToolExecutionResult {
    pub is_error: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    pub content: Vec<ContentBlock>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ToolFailure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub additional_contexts: Option<Vec<Value>>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub concludes_turn: bool,
    /// Registry-local canonical-result identity. This is execution machinery,
    /// never presentation data, and is deliberately excluded from serde output.
    #[doc(hidden)]
    #[serde(skip)]
    pub canonical_token: Option<ToolExecutionToken>,
}

fn is_false(value: &bool) -> bool {
    !*value
}

impl ToolExecutionResult {
    pub fn success(value: Value, content: Vec<ContentBlock>) -> Self {
        Self {
            is_error: false,
            value: Some(value),
            content,
            error: None,
            meta: None,
            additional_contexts: None,
            concludes_turn: false,
            canonical_token: None,
        }
    }

    pub fn failure(message: impl Into<String>, info: Option<ToolErrorInfo>) -> Self {
        let message = message.into();
        Self {
            is_error: true,
            value: None,
            content: vec![ContentBlock::Text {
                text: format!("Error: {message}"),
            }],
            error: Some(ToolFailure { message, info }),
            meta: None,
            additional_contexts: None,
            concludes_turn: false,
            canonical_token: None,
        }
    }

    pub fn is_success(&self) -> bool {
        !self.is_error
    }
}

/// Materialize the TypeScript pipeline's ordinary thrown-error result.
pub fn tool_error_result(error: &ToolFixtureError) -> ToolExecutionResult {
    ToolExecutionResult::failure(error.message.clone(), error.info.clone())
}

/// Canonical result when cancellation supersedes success after body invocation.
pub fn tool_aborted_result(prior: Option<&ToolExecutionResult>) -> ToolExecutionResult {
    let mut result = ToolExecutionResult::failure(
        "tool call aborted",
        Some(ToolErrorInfo {
            name: "AbortError".into(),
            code: "ABORTED".into(),
            reason: None,
        }),
    );
    result.additional_contexts = prior.and_then(|prior| prior.additional_contexts.clone());
    result
}

/// Canonical result when cancellation prevents tool body invocation.
pub fn tool_aborted_before_dispatch_result(
    prior: Option<&ToolExecutionResult>,
) -> ToolExecutionResult {
    let mut result = ToolExecutionResult::failure(
        "tool call aborted before dispatch",
        Some(ToolErrorInfo {
            name: "AbortError".into(),
            code: "ABORTED_BEFORE_DISPATCH".into(),
            reason: None,
        }),
    );
    result.additional_contexts = prior.and_then(|prior| prior.additional_contexts.clone());
    result
}

/// Scheduling mode for one pending call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolExecutionMode {
    Parallel,
    Exclusive,
}

/// Pre-dispatch policy decision.
#[derive(Debug, Clone, PartialEq)]
pub enum PreToolDecision {
    Allow,
    Deny {
        reason: String,
        info: Option<ToolErrorInfo>,
    },
    Cancel,
    Ask {
        reason: Option<String>,
        display_reason: Option<Value>,
    },
}

/// Post-dispatch policy decision.
#[derive(Debug, Clone, PartialEq)]
pub enum PostToolDecision {
    Accept {
        content: Option<Vec<ContentBlock>>,
        value: Option<Value>,
        additional_contexts: Vec<Value>,
    },
    Block {
        feedback: Vec<ContentBlock>,
        info: Option<ToolErrorInfo>,
        additional_contexts: Vec<Value>,
    },
}

impl PostToolDecision {
    pub fn accept() -> Self {
        Self::Accept {
            content: None,
            value: None,
            additional_contexts: Vec::new(),
        }
    }
}

/// A guard denial: model-facing reason plus optional structured identity.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolGuardDenial {
    pub reason: String,
    pub info: Option<ToolErrorInfo>,
}

/// Raw model tool-call block.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ToolCallBlock {
    #[serde(rename = "type")]
    pub kind: String,
    pub id: String,
    pub name: String,
    pub arguments: String,
}

impl ToolCallBlock {
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        arguments: impl Into<String>,
    ) -> Self {
        Self {
            kind: "tool-call".into(),
            id: id.into(),
            name: name.into(),
            arguments: arguments.into(),
        }
    }
}

/// Raw calls passed to the selected model-tool executor.
#[derive(Clone)]
pub struct ToolBatchInput {
    pub calls: Vec<ToolCallBlock>,
    pub signal: CancellationToken,
    pub max_parallel_tool_calls: Option<u64>,
    pub agent: Option<OpaqueAgent>,
    pub tool_set: Option<OpaqueResolvedToolSet>,
}

/// One settled result correlated with its original model call.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCallResult {
    pub call_id: String,
    pub result: ToolExecutionResult,
}

/// Model-ordered outcomes and context accepted for the next step.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolBatchResult {
    pub results: Vec<ToolCallResult>,
    pub additional_contexts: Vec<Value>,
    pub concluded: bool,
}

/// Input accepted by `executeModelToolFixture`.
#[derive(Clone)]
pub struct ModelToolFixtureInput {
    pub call_id: String,
    pub name: String,
    pub arguments: Value,
    pub signal: CancellationToken,
    pub agent: Option<OpaqueAgent>,
    pub tool_set: Option<OpaqueResolvedToolSet>,
}
