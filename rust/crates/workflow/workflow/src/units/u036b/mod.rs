//! Workflow capability seam vocabulary and service contract.
//!
//! Ported from `packages/workflow/workflow/src/{index,runtime-types,types}.ts`.

use std::collections::HashMap;
use std::error::Error;
use std::fmt::{Display, Formatter};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex};

use dsh_prelude::futures::future::BoxFuture;
use dsh_prelude::futures::{FutureExt, executor};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;
use dsh_prelude::tokio::sync::watch;
use dsh_prelude::tracing;

/// Service key under which the engine is published in a Cordis context.
pub const WORKFLOW_ENGINE_SERVICE: &str = "workflowEngine";

/// Opaque durable Session identity used by child-agent references.
///
/// This is the same transparent string brand as `SessionId` in the TypeScript
/// session package. It is kept crate-local at this migration boundary so this
/// unit remains self-contained until cross-crate integration reconciles ids.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", transparent)]
pub struct SessionId(String);

impl SessionId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

impl From<String> for SessionId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for SessionId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl Display for SessionId {
    fn fmt(&self, output: &mut Formatter<'_>) -> std::fmt::Result {
        output.write_str(&self.0)
    }
}

/// Identifies one workflow run. Branding is compile-time only; the string is preserved verbatim.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", transparent)]
pub struct WorkflowRunId(String);

impl WorkflowRunId {
    /// Brand a string as a workflow run id without validation or rewriting.
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

/// Brand a string as a [`WorkflowRunId`] (the TypeScript `WorkflowRunId(id)` factory).
pub fn workflow_run_id(id: impl Into<String>) -> WorkflowRunId {
    WorkflowRunId::new(id)
}

impl From<String> for WorkflowRunId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for WorkflowRunId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl Display for WorkflowRunId {
    fn fmt(&self, output: &mut Formatter<'_>) -> std::fmt::Result {
        output.write_str(&self.0)
    }
}

/// One phase declared in a script's `meta.phases` progress vocabulary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WorkflowPhase {
    /// The phase title; `phase()` calls match against it by exact string.
    pub title: String,
    /// Optional one-line description of what the phase does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Optional informational provider override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Optional informational model override.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// The workflow identity block supplied as plain JSON data.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WorkflowMeta {
    /// Short kebab-case workflow name (display + persistence key).
    pub name: String,
    /// One-line description of what the workflow does.
    pub description: String,
    /// Optional guidance on when this workflow applies.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when_to_use: Option<String>,
    /// Optional phase declarations matched by `phase()` calls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phases: Option<Vec<WorkflowPhase>>,
}

/// Why a run settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum WorkflowStopReason {
    /// The script ran to its final `return`.
    Completed,
    /// The run was cancelled.
    Cancelled,
    /// The script threw, a fatal workflow error propagated, or result materialization failed.
    Error,
}

/// Machine-routable workflow failure code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum WorkflowErrorCode {
    #[serde(rename = "SCRIPT_PARSE")]
    ScriptParse,
    #[serde(rename = "META_INVALID")]
    MetaInvalid,
    #[serde(rename = "INVALID_ARGUMENT")]
    InvalidArgument,
    #[serde(rename = "UNSUPPORTED_OPTION")]
    UnsupportedOption,
    #[serde(rename = "UNSUPPORTED_SCHEMA")]
    UnsupportedSchema,
    #[serde(rename = "AGENT_CAP")]
    AgentCap,
    #[serde(rename = "ITEM_CAP")]
    ItemCap,
    #[serde(rename = "AGENT_START")]
    AgentStart,
    #[serde(rename = "AGENT_RESULT")]
    AgentResult,
    #[serde(rename = "RESULT_UNSERIALIZABLE")]
    ResultUnserializable,
    #[serde(rename = "CANCELLED")]
    Cancelled,
    #[serde(rename = "RUN_FAILED")]
    RunFailed,
}

impl WorkflowErrorCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ScriptParse => "SCRIPT_PARSE",
            Self::MetaInvalid => "META_INVALID",
            Self::InvalidArgument => "INVALID_ARGUMENT",
            Self::UnsupportedOption => "UNSUPPORTED_OPTION",
            Self::UnsupportedSchema => "UNSUPPORTED_SCHEMA",
            Self::AgentCap => "AGENT_CAP",
            Self::ItemCap => "ITEM_CAP",
            Self::AgentStart => "AGENT_START",
            Self::AgentResult => "AGENT_RESULT",
            Self::ResultUnserializable => "RESULT_UNSERIALIZABLE",
            Self::Cancelled => "CANCELLED",
            Self::RunFailed => "RUN_FAILED",
        }
    }
}

impl Display for WorkflowErrorCode {
    fn fmt(&self, output: &mut Formatter<'_>) -> std::fmt::Result {
        output.write_str(self.as_str())
    }
}

/// Typed error for workflow-seam failures.
///
/// `fatal` drives combinator discipline: fatal errors are rethrown instead of
/// mapping an item to `null`. Every defined code is fatal by default.
pub struct WorkflowError {
    message: String,
    code: WorkflowErrorCode,
    fatal: bool,
    cause: Option<Box<dyn Error + Send + Sync + 'static>>,
}

impl WorkflowError {
    pub fn new(message: impl Into<String>, code: WorkflowErrorCode) -> Self {
        Self::with_fatal(message, code, true)
    }

    pub fn with_fatal(message: impl Into<String>, code: WorkflowErrorCode, fatal: bool) -> Self {
        Self {
            message: message.into(),
            code,
            fatal,
            cause: None,
        }
    }

    pub fn with_cause(
        message: impl Into<String>,
        code: WorkflowErrorCode,
        fatal: bool,
        cause: impl Error + Send + Sync + 'static,
    ) -> Self {
        Self {
            message: message.into(),
            code,
            fatal,
            cause: Some(Box::new(cause)),
        }
    }

    /// JavaScript `Error.name` equivalent; fixed by the TypeScript constructor.
    pub const fn name(&self) -> &'static str {
        "WorkflowError"
    }

    pub fn message(&self) -> &str {
        &self.message
    }

    pub const fn code(&self) -> WorkflowErrorCode {
        self.code
    }

    pub const fn fatal(&self) -> bool {
        self.fatal
    }
}

impl std::fmt::Debug for WorkflowError {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output
            .debug_struct("WorkflowError")
            .field("message", &self.message)
            .field("code", &self.code)
            .field("fatal", &self.fatal)
            .finish_non_exhaustive()
    }
}

impl Display for WorkflowError {
    fn fmt(&self, output: &mut Formatter<'_>) -> std::fmt::Result {
        // Match JavaScript `String(error)` for `Error` subclasses: `Name: message`.
        write!(output, "{}: {}", self.name(), self.message)
    }
}

impl Error for WorkflowError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.cause
            .as_deref()
            .map(|cause| cause as &(dyn Error + 'static))
    }
}

/// Whether combinators must rethrow `error` instead of mapping the item to `null`.
///
/// The TypeScript contract uses host `instanceof`; Rust uses unforgeable type
/// downcasting for the same boundary discipline.
pub fn is_fatal_workflow_error(error: &(dyn Error + 'static)) -> bool {
    error
        .downcast_ref::<WorkflowError>()
        .is_some_and(WorkflowError::fatal)
}

/// The outcome resolved by a live workflow run. `result` futures never fail;
/// failures are represented in this value.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WorkflowResult {
    /// The script's return value as host JSON data (`null` for no return).
    pub value: Value,
    /// Why the run settled.
    pub stop_reason: WorkflowStopReason,
    /// Failure message, present exactly when the stop reason is not completed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Fatal workflow-error code that ended an error run, when there was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<WorkflowErrorCode>,
    /// How many `agent()` calls the run accepted over its lifetime.
    pub agents_started: u64,
}

/// Identifying detail for a run carried by every `workflow/*` event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WorkflowRunInfo {
    /// The run's id.
    pub id: WorkflowRunId,
    /// The run's validated meta block.
    pub meta: WorkflowMeta,
}

/// One `agent()` call's identity within a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WorkflowAgentInfo {
    /// 1-based sequence number of this call within the run.
    pub seq: u64,
    /// Display label (the label option, or a prompt snippet).
    pub label: String,
    /// Phase this agent belongs to, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<String>,
    /// The child agent's id on the subagent seam.
    pub child_id: SessionId,
}

/// How one `agent()` call settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum WorkflowAgentOutcome {
    Completed,
    Failed,
    Cancelled,
}

/// One `agent()` call's settlement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WorkflowAgentEndInfo {
    #[serde(flatten)]
    pub agent: WorkflowAgentInfo,
    /// How the call settled.
    pub outcome: WorkflowAgentOutcome,
}

impl WorkflowAgentEndInfo {
    pub fn new(agent: WorkflowAgentInfo, outcome: WorkflowAgentOutcome) -> Self {
        Self { agent, outcome }
    }
}

/// A settled run's outcome as event data: [`WorkflowResult`] without `value`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WorkflowResultInfo {
    /// Why the run settled.
    pub stop_reason: WorkflowStopReason,
    /// Failure message, present exactly when the stop reason is not completed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Fatal workflow-error code that ended an error run, when there was one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<WorkflowErrorCode>,
    /// How many `agent()` calls the run accepted.
    pub agents_started: u64,
}

/// Minimal public live-agent handle required by the workflow seam.
///
/// Concrete Agent implementations implement this trait; the workflow package
/// only uses the parent as an attribution/capability token and never inspects
/// more than the public session-backed identity.
pub trait Agent: Send + Sync {
    /// Session-backed Agent identity.
    fn id(&self) -> &SessionId;
}

/// Native AbortSignal-shaped cancellation input for a workflow start request.
pub trait AbortSignal: Send + Sync {
    fn aborted(&self) -> bool;

    /// Completes when the signal aborts. If the signal is never aborted this remains pending.
    fn wait_aborted(&self) -> BoxFuture<'static, ()>;
}

/// Owner side of a native process-local abort signal.
pub struct AbortController {
    sender: watch::Sender<bool>,
}

/// Cloneable native abort signal implementing [`AbortSignal`].
#[derive(Clone)]
pub struct AbortSignalHandle {
    receiver: watch::Receiver<bool>,
}

impl AbortController {
    pub fn new() -> (Self, AbortSignalHandle) {
        let (sender, receiver) = watch::channel(false);
        (Self { sender }, AbortSignalHandle { receiver })
    }

    /// Abort the signal. Returns whether this call performed the transition.
    pub fn abort(&self) -> bool {
        self.sender.send_if_modified(|aborted| {
            if *aborted {
                return false;
            }
            *aborted = true;
            true
        })
    }
}

impl AbortSignal for AbortSignalHandle {
    fn aborted(&self) -> bool {
        *self.receiver.borrow()
    }

    fn wait_aborted(&self) -> BoxFuture<'static, ()> {
        let mut receiver = self.receiver.clone();
        async move {
            loop {
                if *receiver.borrow_and_update() {
                    return;
                }
                if receiver.changed().await.is_err() {
                    // Dropping the controller without aborting is not cancellation.
                    return std::future::pending::<()>().await;
                }
            }
        }
        .boxed()
    }
}

/// What a caller asks for when starting a workflow run.
pub struct WorkflowStartRequest {
    /// Plain-JS script body (top-level await allowed; ends with `return <json-value>`).
    pub script: String,
    /// Workflow identity block as plain JSON data.
    pub meta: WorkflowMeta,
    /// Optional input exposed verbatim to the script as the `args` global.
    pub args: Option<Value>,
    /// Optional engine-wide child-provider override for this run.
    pub subagent_provider: Option<String>,
    /// Optional per-run total-child ceiling.
    pub max_total_agents: Option<f64>,
    /// Agent on whose behalf the run executes (parent of every child).
    pub parent: Arc<dyn Agent>,
    /// Cancels the run when aborted.
    pub signal: Option<Arc<dyn AbortSignal>>,
}

/// Holder-owned live workflow. `result` never rejects; `dispose` is idempotent
/// and awaits script and child quiescence.
pub trait WorkflowRun: Send + Sync {
    fn id(&self) -> &WorkflowRunId;

    /// Validated meta block available before the script body runs.
    fn meta(&self) -> &WorkflowMeta;

    /// Await the run settlement. The future yields a result value rather than
    /// failing, including cancellation and script errors.
    fn result(&self) -> BoxFuture<'static, WorkflowResult>;

    /// Cancel the run and its children.
    fn cancel(&self, reason: Option<&str>);

    /// Cancel if needed and await script and child cleanup.
    fn dispose(&self) -> BoxFuture<'static, ()>;
}

/// Workflow Service Definition contract.
///
/// Invalid requests are returned as synchronous [`WorkflowError`] values before
/// publication. A live run is holder-owned, its result never rejects, and
/// disposal waits for script and child cleanup.
pub trait WorkflowEngine: Send + Sync + 'static {
    /// Parse and execute a workflow script.
    fn start(&self, request: WorkflowStartRequest) -> Result<Arc<dyn WorkflowRun>, WorkflowError>;
}

/// Object-safe service handle published under `workflowEngine`.
#[derive(Clone)]
pub struct WorkflowEngineHandle {
    engine: Arc<dyn WorkflowEngine>,
}

impl WorkflowEngineHandle {
    pub fn new(engine: Arc<dyn WorkflowEngine>) -> Self {
        Self { engine }
    }

    pub fn inner(&self) -> &Arc<dyn WorkflowEngine> {
        &self.engine
    }
}

impl WorkflowEngine for WorkflowEngineHandle {
    fn start(&self, request: WorkflowStartRequest) -> Result<Arc<dyn WorkflowRun>, WorkflowError> {
        self.engine.start(request)
    }
}

/// Closed set of `workflow/*` lifecycle event names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum WorkflowEventName {
    #[serde(rename = "workflow/start")]
    Start,
    #[serde(rename = "workflow/phase")]
    Phase,
    #[serde(rename = "workflow/log")]
    Log,
    #[serde(rename = "workflow/agent-start")]
    AgentStart,
    #[serde(rename = "workflow/agent-end")]
    AgentEnd,
    #[serde(rename = "workflow/end")]
    End,
}

impl WorkflowEventName {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Start => "workflow/start",
            Self::Phase => "workflow/phase",
            Self::Log => "workflow/log",
            Self::AgentStart => "workflow/agent-start",
            Self::AgentEnd => "workflow/agent-end",
            Self::End => "workflow/end",
        }
    }
}

impl Display for WorkflowEventName {
    fn fmt(&self, output: &mut Formatter<'_>) -> std::fmt::Result {
        output.write_str(self.as_str())
    }
}

/// Typed payload for one workflow lifecycle event.
#[derive(Debug, Clone, PartialEq)]
pub enum WorkflowEvent {
    /// A workflow run started. Paired with [`WorkflowEvent::End`].
    Start { info: WorkflowRunInfo },
    /// The script entered a phase. Progress grouping only; no execution semantics.
    Phase {
        info: WorkflowRunInfo,
        title: String,
    },
    /// The script emitted a narration line.
    Log {
        info: WorkflowRunInfo,
        message: String,
    },
    /// One `agent()` call established a published child run.
    AgentStart {
        info: WorkflowRunInfo,
        agent: WorkflowAgentInfo,
    },
    /// One `agent()` call settled.
    AgentEnd {
        info: WorkflowRunInfo,
        agent: WorkflowAgentEndInfo,
    },
    /// A workflow run settled, without exposing the mutable result value.
    End {
        info: WorkflowRunInfo,
        result: WorkflowResultInfo,
    },
}

impl WorkflowEvent {
    pub const fn name(&self) -> WorkflowEventName {
        match self {
            Self::Start { .. } => WorkflowEventName::Start,
            Self::Phase { .. } => WorkflowEventName::Phase,
            Self::Log { .. } => WorkflowEventName::Log,
            Self::AgentStart { .. } => WorkflowEventName::AgentStart,
            Self::AgentEnd { .. } => WorkflowEventName::AgentEnd,
            Self::End { .. } => WorkflowEventName::End,
        }
    }
}

/// Result returned by one workflow event listener.
pub enum WorkflowListenerResult {
    /// Synchronous completion. `Err` is the equivalent of a throwing listener.
    Ready(Result<(), String>),
    /// Asynchronous completion. `Err` is the equivalent of a rejected listener.
    Pending(BoxFuture<'static, Result<(), String>>),
}

impl WorkflowListenerResult {
    pub fn ok() -> Self {
        Self::Ready(Ok(()))
    }

    pub fn failure(error: impl Into<String>) -> Self {
        Self::Ready(Err(error.into()))
    }

    pub fn pending(future: BoxFuture<'static, Result<(), String>>) -> Self {
        Self::Pending(future)
    }
}

impl From<Result<(), String>> for WorkflowListenerResult {
    fn from(value: Result<(), String>) -> Self {
        Self::Ready(value)
    }
}

/// One lifecycle event listener.
pub type WorkflowEventListener = Arc<dyn Fn(WorkflowEvent) -> WorkflowListenerResult + Send + Sync>;

/// Native observe-only workflow event registry.
///
/// Dispatch invokes every registered listener independently, clones the payload
/// per listener, contains synchronous panics/failures and asynchronous
/// rejections, and logs the exact workflow listener warning text. Registration
/// returns the disposer that removes exactly that listener.
#[derive(Default)]
pub struct WorkflowEventBus {
    by_name: Mutex<HashMap<WorkflowEventName, Vec<usize>>>,
    listeners: Mutex<HashMap<usize, WorkflowEventListener>>,
    next_id: Mutex<usize>,
}

impl WorkflowEventBus {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Subscribe to one lifecycle event. The returned disposer is idempotent
    /// for practical purposes: removing an already absent id is a no-op.
    pub fn on(
        self: &Arc<Self>,
        name: WorkflowEventName,
        listener: WorkflowEventListener,
    ) -> impl Fn() + Send + Sync + 'static {
        let id = self.allocate_id();
        self.listeners
            .lock()
            .expect("workflow listeners poisoned")
            .insert(id, listener);
        self.by_name
            .lock()
            .expect("workflow listener index poisoned")
            .entry(name)
            .or_default()
            .push(id);

        let bus = Arc::clone(self);
        move || bus.remove(name, id)
    }

    fn allocate_id(&self) -> usize {
        let mut next = self.next_id.lock().expect("workflow listener ids poisoned");
        *next += 1;
        *next
    }

    fn remove(&self, name: WorkflowEventName, id: usize) {
        if let Some(ids) = self
            .by_name
            .lock()
            .expect("workflow listener index poisoned")
            .get_mut(&name)
        {
            ids.retain(|candidate| *candidate != id);
        }
        self.listeners
            .lock()
            .expect("workflow listeners poisoned")
            .remove(&id);
    }

    fn listeners_for(&self, name: WorkflowEventName) -> Vec<WorkflowEventListener> {
        let ids = self
            .by_name
            .lock()
            .expect("workflow listener index poisoned")
            .get(&name)
            .cloned()
            .unwrap_or_default();
        let listeners = self.listeners.lock().expect("workflow listeners poisoned");
        ids.into_iter()
            .filter_map(|id| listeners.get(&id).cloned())
            .collect()
    }

    /// Dispatch one event to every listener registered for its exact name.
    pub fn emit(&self, event: WorkflowEvent) {
        let name = event.name();
        for listener in self.listeners_for(name) {
            let payload = event.clone();
            match catch_unwind(AssertUnwindSafe(|| listener(payload))) {
                Ok(WorkflowListenerResult::Ready(Ok(()))) => {}
                Ok(WorkflowListenerResult::Ready(Err(error))) => {
                    tracing::warn!(
                        "workflow: {} listener threw: {}",
                        name.as_str(),
                        render_listener_error(&error)
                    );
                }
                Ok(WorkflowListenerResult::Pending(future)) => {
                    watch_async_listener(name, future);
                }
                Err(panic) => {
                    tracing::warn!(
                        "workflow: {} listener threw: {}",
                        name.as_str(),
                        render_panic_payload(panic.as_ref())
                    );
                }
            }
        }
    }
}

fn watch_async_listener(name: WorkflowEventName, future: BoxFuture<'static, Result<(), String>>) {
    let watched = AssertUnwindSafe(future)
        .catch_unwind()
        .map(move |outcome| match outcome {
            Ok(Ok(())) => {}
            Ok(Err(error)) => tracing::warn!(
                "workflow: {} listener rejected: {}",
                name.as_str(),
                render_listener_error(&error)
            ),
            Err(panic) => tracing::warn!(
                "workflow: {} listener rejected: {}",
                name.as_str(),
                render_panic_payload(panic.as_ref())
            ),
        });

    if let Ok(runtime) = dsh_prelude::tokio::runtime::Handle::try_current() {
        runtime.spawn(watched);
    } else {
        std::thread::spawn(move || executor::block_on(watched));
    }
}

fn render_listener_error(error: &str) -> &str {
    error
}

fn render_panic_payload(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        // Rust cannot stringify an arbitrary panic payload; this is the fixed
        // label used when even coercion fails in the TypeScript contract.
        "[unrenderable thrown value]".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;
    use std::io;

    fn info() -> WorkflowRunInfo {
        WorkflowRunInfo {
            id: workflow_run_id("run-1"),
            meta: WorkflowMeta {
                name: "w".into(),
                description: "d".into(),
                when_to_use: None,
                phases: None,
            },
        }
    }

    #[test]
    fn workflow_identity_is_preserved_verbatim() {
        let id = workflow_run_id("abc");
        assert_eq!(id.as_str(), "abc");
        assert_eq!(id.to_string(), "abc");
    }

    #[test]
    fn workflow_error_carries_code_fatal_name_and_cause() {
        let error = WorkflowError::new("cap hit", WorkflowErrorCode::AgentCap);
        assert_eq!(error.code(), WorkflowErrorCode::AgentCap);
        assert!(error.fatal());
        assert_eq!(error.name(), "WorkflowError");
        assert_eq!(error.to_string(), "WorkflowError: cap hit");

        let soft = WorkflowError::with_fatal("advisory", WorkflowErrorCode::ItemCap, false);
        assert!(!soft.fatal());

        let with_cause = WorkflowError::with_cause(
            "outer",
            WorkflowErrorCode::RunFailed,
            true,
            io::Error::new(io::ErrorKind::Other, "inner"),
        );
        assert_eq!(with_cause.source().unwrap().to_string(), "inner");
    }

    #[test]
    fn fatal_detection_downcasts_only_workflow_errors() {
        let fatal = WorkflowError::new("x", WorkflowErrorCode::Cancelled);
        assert!(is_fatal_workflow_error(&fatal));
        let soft = WorkflowError::with_fatal("x", WorkflowErrorCode::Cancelled, false);
        assert!(!is_fatal_workflow_error(&soft));
        let plain = io::Error::new(io::ErrorKind::Other, "plain");
        assert!(!is_fatal_workflow_error(&plain));
    }

    #[test]
    fn serde_uses_exact_camel_case_and_optional_field_omission() {
        let meta = WorkflowMeta {
            name: "audit".into(),
            description: "Audit".into(),
            when_to_use: Some("many files".into()),
            phases: Some(vec![WorkflowPhase {
                title: "Scan".into(),
                detail: None,
                provider: None,
                model: None,
            }]),
        };
        assert_eq!(
            dsh_prelude::serde_json::to_value(&meta).unwrap(),
            json!({
                "name": "audit",
                "description": "Audit",
                "whenToUse": "many files",
                "phases": [{ "title": "Scan" }]
            })
        );

        let result = WorkflowResult {
            value: Value::Null,
            stop_reason: WorkflowStopReason::Error,
            error: Some("bad".into()),
            error_code: Some(WorkflowErrorCode::RunFailed),
            agents_started: 2,
        };
        assert_eq!(
            dsh_prelude::serde_json::to_value(&result).unwrap(),
            json!({
                "value": null,
                "stopReason": "error",
                "error": "bad",
                "errorCode": "RUN_FAILED",
                "agentsStarted": 2
            })
        );

        let end = WorkflowAgentEndInfo::new(
            WorkflowAgentInfo {
                seq: 1,
                label: "l".into(),
                phase: None,
                child_id: SessionId::from("child"),
            },
            WorkflowAgentOutcome::Completed,
        );
        assert_eq!(
            dsh_prelude::serde_json::to_value(&end).unwrap(),
            json!({
                "seq": 1,
                "label": "l",
                "childId": "child",
                "outcome": "completed"
            })
        );
    }

    #[test]
    fn event_bus_dispatches_exact_payloads_to_all_listeners_and_contains_failures() {
        let bus = WorkflowEventBus::new();
        let reached = Arc::new(Mutex::new(Vec::new()));
        let first_reached = Arc::clone(&reached);
        let _panic_registration = bus.on(
            WorkflowEventName::Phase,
            Arc::new(move |_| -> WorkflowListenerResult { panic!("bad listener") }),
        );
        let _phase_registration = bus.on(
            WorkflowEventName::Phase,
            Arc::new(move |event| {
                if let WorkflowEvent::Phase { title, .. } = event {
                    first_reached.lock().unwrap().push(title);
                }
                WorkflowListenerResult::ok()
            }),
        );
        let _log_registration = bus.on(
            WorkflowEventName::Log,
            Arc::new(|_| unreachable!("wrong event name must not fire")),
        );

        bus.emit(WorkflowEvent::Phase {
            info: info(),
            title: "Scan".into(),
        });
        assert_eq!(*reached.lock().unwrap(), vec!["Scan".to_string()]);
    }

    #[test]
    fn listener_registration_disposes_exact_listener() {
        let bus = WorkflowEventBus::new();
        let reached = Arc::new(Mutex::new(0_usize));
        let reached_listener = Arc::clone(&reached);
        let dispose = bus.on(
            WorkflowEventName::Start,
            Arc::new(move |_| {
                *reached_listener.lock().unwrap() += 1;
                WorkflowListenerResult::ok()
            }),
        );
        bus.emit(WorkflowEvent::Start { info: info() });
        dispose();
        bus.emit(WorkflowEvent::Start { info: info() });
        assert_eq!(*reached.lock().unwrap(), 1);
    }

    #[test]
    fn asynchronous_rejection_is_contained_without_starving_peers() {
        let runtime = dsh_prelude::tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let bus = WorkflowEventBus::new();
            let reached = Arc::new(Mutex::new(Vec::new()));
            let async_ran = Arc::new(dsh_prelude::tokio::sync::Notify::new());
            let async_ran_listener = Arc::clone(&async_ran);
            let reached_listener = Arc::clone(&reached);
            let _rejecting_registration = bus.on(
                WorkflowEventName::AgentStart,
                Arc::new(move |_| {
                    let async_ran_future = Arc::clone(&async_ran_listener);
                    WorkflowListenerResult::pending(
                        async move {
                            async_ran_future.notify_one();
                            Err("async observer failed".to_owned())
                        }
                        .boxed(),
                    )
                }),
            );
            let _observing_registration = bus.on(
                WorkflowEventName::AgentStart,
                Arc::new(move |event| {
                    if let WorkflowEvent::AgentStart { agent, .. } = event {
                        reached_listener.lock().unwrap().push(agent.label);
                    }
                    WorkflowListenerResult::ok()
                }),
            );

            bus.emit(WorkflowEvent::AgentStart {
                info: info(),
                agent: WorkflowAgentInfo {
                    seq: 1,
                    label: "original".into(),
                    phase: None,
                    child_id: SessionId::from("c"),
                },
            });
            dsh_prelude::tokio::time::timeout(
                std::time::Duration::from_secs(1),
                async_ran.notified(),
            )
            .await
            .unwrap();
            assert_eq!(*reached.lock().unwrap(), vec!["original".to_string()]);
        });
    }
}
