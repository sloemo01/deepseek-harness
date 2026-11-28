//! Host-side workflow child ownership, progress validation, cancellation, and
//! settlement over the sandboxed PTC executor seam.

use super::cancellation::CancellationToken;
use super::guest_source::WORKFLOW_GUEST_SOURCE;
use super::realm::materialize_json;
use super::runtime::ExecutionObserver;
use super::schema::assert_object_json_schema;
use super::types::{
    ChildResult, ChildStartRequest, SessionId, StartedWorkflowChild, WorkerInit,
    WorkflowAgentEndInfo, WorkflowAgentInfo, WorkflowAgentOutcome, WorkflowErrorCode, WorkflowMeta,
    WorkflowProgress, WorkflowResult, WorkflowRunId, WorkflowStopReason,
};
use dsh_prelude::async_trait;
use dsh_prelude::futures;
use dsh_prelude::serde_json;
use dsh_prelude::tokio;
use dsh_prelude::tracing;
use futures::future::{BoxFuture, FutureExt, Shared};
use futures::stream::{FuturesUnordered, StreamExt};
use serde_json::{Map, Value};
use std::any::Any;
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

/// Opaque parent-agent reference owned by the integrating agent seam.
pub type ParentAgent = Arc<dyn Any + Send + Sync>;

/// A JSON binding callback exposed to the PTC process.
pub type PtcBindingFunction =
    Arc<dyn Fn(Value) -> BoxFuture<'static, Result<Value, String>> + Send + Sync>;

/// One namespace of host functions exposed to the PTC process.
pub struct PtcBindingNamespace {
    pub global: String,
    pub functions: BTreeMap<String, PtcBindingFunction>,
}

/// File policy resolved for the calling session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxExecutionPolicy {
    pub mode: String,
    pub workspace_root: Option<String>,
}

/// Fully resolved PTC execution request used by this workflow engine.
pub struct PtcRunSpec {
    pub program: String,
    pub bindings: Vec<PtcBindingNamespace>,
    pub cwd: String,
    pub sandbox_policy: Option<SandboxExecutionPolicy>,
    /// `None` is the protocol's explicit `null`: no wall-clock deadline.
    pub timeout_ms: Option<u64>,
    pub signal: CancellationToken,
}

/// Process-level execution failure reported by PTC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PtcRunError {
    pub kind: String,
    pub message: String,
}

/// Terminal outcome of the guest program. A script-level error is data here;
/// transport/infrastructure faults are the `Err` side of `WorkflowPtcRuntime::run`.
#[derive(Debug, Clone)]
pub struct PtcRunOutcome {
    pub output: Vec<Value>,
    pub value: Option<Value>,
    pub error: Option<PtcRunError>,
}

/// Evaluation syntax expected by a PTC runtime.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PtcProgramFormat {
    FunctionBody,
    Repl,
    Script,
    ScopedRepl,
}

/// The narrow PTC runtime surface consumed by workflow execution.
#[async_trait]
pub trait WorkflowPtcRuntime: Send + Sync {
    fn language(&self) -> &str;
    fn sandbox_mode(&self) -> Option<&str>;
    fn program_format(&self) -> PtcProgramFormat;

    fn resolve(&self, spec: PtcRunSpec) -> PtcRunSpec {
        spec
    }

    async fn run(&self, spec: PtcRunSpec) -> Result<PtcRunOutcome, String>;
}

/// Working-directory resolver owned by the calling session's integration.
#[async_trait]
pub trait WorkflowWorkingDirectory: Send + Sync {
    async fn ensure(
        &self,
        parent: ParentAgent,
        signal: CancellationToken,
    ) -> Result<String, String>;
}

/// JSON projection of a child subagent result.
#[derive(Debug, Clone, PartialEq)]
pub struct SubagentResult {
    pub output: Vec<Value>,
    pub structured: Option<Value>,
    pub stop_reason: String,
}

/// Per-child provider/model routing overrides.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubagentAgentOptions {
    pub provider: Option<String>,
    pub model: Option<String>,
}

/// Child-start request forwarded to the subagent seam.
pub struct SubagentStartRequest {
    pub provider: String,
    pub label: String,
    pub delivery: String,
    pub signal: CancellationToken,
    pub cwd: String,
    pub prompt: Vec<Value>,
    pub parent: ParentAgent,
    pub output_schema: Option<Value>,
    pub agent_options: Option<SubagentAgentOptions>,
}

type ActivationResultFuture = Shared<BoxFuture<'static, Result<SubagentResult, String>>>;
type ActivationDisposeFuture = BoxFuture<'static, Result<(), String>>;
type ActivationDispose = Arc<dyn Fn() -> ActivationDisposeFuture + Send + Sync>;

/// Published child activation. The shared result future starts in the provider
/// before publication; cloning it does not restart or duplicate the child.
pub struct SubagentActivation {
    pub child_id: SessionId,
    pub name: String,
    result: ActivationResultFuture,
    dispose: ActivationDispose,
}

impl Clone for SubagentActivation {
    fn clone(&self) -> Self {
        Self {
            child_id: self.child_id.clone(),
            name: self.name.clone(),
            result: self.result.clone(),
            dispose: Arc::clone(&self.dispose),
        }
    }
}

impl SubagentActivation {
    pub fn new<F, D>(
        child_id: impl Into<String>,
        name: impl Into<String>,
        result: F,
        dispose: D,
    ) -> Self
    where
        F: Future<Output = Result<SubagentResult, String>> + Send + 'static,
        D: Fn() -> ActivationDisposeFuture + Send + Sync + 'static,
    {
        Self {
            child_id: SessionId::new(child_id.into()),
            name: name.into(),
            result: result.boxed().shared(),
            dispose: Arc::new(dispose),
        }
    }
}

/// Narrow subagent runtime seam consumed by this crate.
#[async_trait]
pub trait WorkflowSubagentRuntime: Send + Sync {
    fn has_provider(&self, provider: &str) -> bool;
    async fn start_activation(
        &self,
        request: SubagentStartRequest,
    ) -> Result<SubagentActivation, String>;
}

/// Percent-encode exactly like JavaScript `encodeURIComponent` for UTF-8 text.
pub fn encode_uri_component(text: &str) -> String {
    const UNRESERVED: &[u8] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_.!~*'()";
    let mut out = String::new();
    for byte in text.as_bytes() {
        if UNRESERVED.contains(byte) {
            out.push(*byte as char);
        } else {
            out.push('%');
            out.push_str(&format!("{byte:02X}"));
        }
    }
    out
}

/// Data URL carrying the exact generated guest module.
pub fn guest_url() -> String {
    format!(
        "data:text/javascript,{}",
        encode_uri_component(WORKFLOW_GUEST_SOURCE)
    )
}

/// The exact PTC program wrapper used by the TypeScript host.
pub fn workflow_program() -> String {
    format!(
        "const {{ runWorkflowGuest }} = await import({}); return await runWorkflowGuest(workflowHost);",
        serde_json::to_string(&guest_url()).expect("data URL is JSON string data")
    )
}

/// Render the workflow program in the runtime's declared evaluation syntax.
pub fn workflow_program_for_format(format: PtcProgramFormat) -> String {
    let base_program = workflow_program();
    match format {
        PtcProgramFormat::FunctionBody => base_program,
        PtcProgramFormat::Repl | PtcProgramFormat::ScopedRepl => {
            format!("await (async () => {{\n{base_program}\n}})()")
        }
        PtcProgramFormat::Script => format!("(async () => {{\n{base_program}\n}})()"),
    }
}

fn object(value: &Value) -> Result<&Map<String, Value>, String> {
    value
        .as_object()
        .ok_or_else(|| "workflow binding requires an object".to_owned())
}

fn text(value: Option<&Value>, name: &str) -> Result<String, String> {
    value
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| format!("workflow {name} must be a string"))
}

fn json(value: &Value) -> Result<Value, String> {
    materialize_json(value, "workflow binding value")
        .map_err(|_| "workflow binding value must be lossless JSON".to_owned())
}

/// Validate one child-start callback payload.
pub fn child_request(value: &Value) -> Result<ChildStartRequest, String> {
    let request = object(value)?;
    let prompt = text(request.get("prompt"), "prompt")?;
    let provider = match request.get("provider") {
        None => None,
        value => Some(text(value, "provider")?),
    };
    let model = match request.get("model") {
        None => None,
        value => Some(text(value, "model")?),
    };
    let schema = match request.get("schema") {
        None => None,
        Some(candidate) => {
            object(candidate)?;
            assert_object_json_schema(candidate).map_err(|error| error.to_string())?;
            Some(candidate.clone())
        }
    };
    Ok(ChildStartRequest {
        prompt,
        schema,
        provider,
        model,
    })
}

fn safe_integer(value: &Value) -> Option<i64> {
    const MAX_SAFE: i64 = 9_007_199_254_740_991;
    if let Some(integer) = value.as_i64() {
        return (integer.unsigned_abs() <= MAX_SAFE as u64).then_some(integer);
    }
    if let Some(integer) = value.as_u64() {
        return (integer <= MAX_SAFE as u64).then_some(integer as i64);
    }
    let float = value.as_f64()?;
    if float.is_finite() && float.fract() == 0.0 && float.abs() <= MAX_SAFE as f64 {
        Some(float as i64)
    } else {
        None
    }
}

fn agent_info(value: Option<&Value>) -> Result<WorkflowAgentInfo, String> {
    let info = object(value.ok_or_else(|| "workflow binding requires an object".to_owned())?)?;
    let seq = info
        .get("seq")
        .and_then(safe_integer)
        .filter(|seq| *seq >= 1)
        .ok_or_else(|| "workflow agent sequence must be a positive integer".to_owned())?;
    Ok(WorkflowAgentInfo {
        seq: seq as u64,
        label: text(info.get("label"), "agent label")?,
        child_id: SessionId::new(text(info.get("childId"), "child id")?),
        phase: match info.get("phase") {
            None => None,
            value => Some(text(value, "agent phase")?),
        },
    })
}

/// Validate one progress event.
pub fn progress(value: &Value) -> Result<WorkflowProgress, String> {
    let event = object(value)?;
    match event.get("type").and_then(Value::as_str) {
        Some("phase") => Ok(WorkflowProgress::Phase {
            title: text(event.get("title"), "phase")?,
        }),
        Some("log") => Ok(WorkflowProgress::Log {
            message: text(event.get("message"), "log")?,
        }),
        Some("agent-start") => Ok(WorkflowProgress::AgentStart {
            info: agent_info(event.get("info"))?,
        }),
        Some("agent-end") => {
            let info_object = object(
                event
                    .get("info")
                    .ok_or_else(|| "workflow binding requires an object".to_owned())?,
            )?;
            let outcome = match info_object.get("outcome").and_then(Value::as_str) {
                Some("completed") => WorkflowAgentOutcome::Completed,
                Some("failed") => WorkflowAgentOutcome::Failed,
                Some("cancelled") => WorkflowAgentOutcome::Cancelled,
                _ => return Err("invalid workflow agent outcome".to_owned()),
            };
            Ok(WorkflowProgress::AgentEnd {
                info: WorkflowAgentEndInfo {
                    info: agent_info(event.get("info"))?,
                    outcome,
                },
            })
        }
        _ => Err("invalid workflow progress event".to_owned()),
    }
}

/// Validate a progress callback payload.
pub fn progress_batch(value: &Value) -> Result<Vec<WorkflowProgress>, String> {
    let Some(events) = value.as_array() else {
        return Err("workflow progress requires an array of events".to_owned());
    };
    events.iter().map(progress).collect()
}

fn error_code(value: &Value) -> Result<WorkflowErrorCode, String> {
    value
        .as_str()
        .and_then(WorkflowErrorCode::parse)
        .ok_or_else(|| "invalid workflow error code".to_owned())
}

/// Validate the terminal value returned by the guest program.
pub fn workflow_result(value: &Value) -> Result<WorkflowResult, String> {
    let result = object(value)?;
    let stop_reason = match result.get("stopReason").and_then(Value::as_str) {
        Some("completed") => WorkflowStopReason::Completed,
        Some("error") => WorkflowStopReason::Error,
        Some("cancelled") => WorkflowStopReason::Cancelled,
        _ => return Err("invalid workflow stop reason".to_owned()),
    };
    let agents_started = result
        .get("agentsStarted")
        .and_then(safe_integer)
        .filter(|count| *count >= 0)
        .ok_or_else(|| "invalid workflow agent count".to_owned())? as u64;
    if !result.contains_key("value") {
        return Err("workflow result is missing its value".to_owned());
    }
    Ok(WorkflowResult {
        value: result["value"].clone(),
        stop_reason,
        error: match result.get("error") {
            None => None,
            value => Some(text(value, "error")?),
        },
        error_code: match result.get("errorCode") {
            None => None,
            Some(value) => Some(error_code(value)?),
        },
        agents_started,
    })
}

#[derive(Clone)]
struct ChildRecord {
    call_id: u64,
    activation: SubagentActivation,
    disposal: Option<Shared<BoxFuture<'static, Result<(), String>>>>,
}

#[derive(Default)]
struct MutableRunState {
    children: BTreeMap<u64, ChildRecord>,
    pending: usize,
    live_agents: BTreeMap<u64, WorkflowAgentInfo>,
    started: u64,
    terminal: bool,
    cancel_reason: Option<String>,
}

struct PendingGuard {
    state: Arc<RunState>,
}

impl PendingGuard {
    fn new(state: &Arc<RunState>) -> Self {
        state
            .mutable
            .lock()
            .expect("workflow run state poisoned")
            .pending += 1;
        Self {
            state: Arc::clone(state),
        }
    }
}

impl Drop for PendingGuard {
    fn drop(&mut self) {
        let mut mutable = self
            .state
            .mutable
            .lock()
            .expect("workflow run state poisoned");
        mutable.pending = mutable.pending.saturating_sub(1);
        if mutable.pending == 0 {
            self.state.pending_notify.notify_waiters();
        }
    }
}

/// Startup barrier used by the engine to preserve the source event ordering:
/// run construction is synchronous, `workflow/start` is emitted, then the
/// first execution task is released.
#[derive(Clone)]
pub(crate) struct RunStartGate {
    open: Arc<Mutex<bool>>,
    notify: Arc<tokio::sync::Notify>,
}

impl RunStartGate {
    fn closed() -> Self {
        Self {
            open: Arc::new(Mutex::new(false)),
            notify: Arc::new(tokio::sync::Notify::new()),
        }
    }

    pub(crate) fn open(&self) {
        *self.open.lock().expect("run start gate poisoned") = true;
        self.notify.notify_waiters();
    }

    async fn wait(&self) {
        loop {
            let notified = self.notify.notified();
            if *self.open.lock().expect("run start gate poisoned") {
                return;
            }
            notified.await;
        }
    }
}

struct RunState {
    token: CancellationToken,
    start_gate: RunStartGate,
    mutable: Mutex<MutableRunState>,
    pending_notify: tokio::sync::Notify,
    observer: Arc<dyn ExecutionObserver>,
    subagents: Arc<dyn WorkflowSubagentRuntime>,
    runtime: Arc<dyn WorkflowPtcRuntime>,
    init: WorkerInit,
    meta: WorkflowMeta,
    parent: ParentAgent,
    provider: String,
    policy: SandboxExecutionPolicy,
    cwd: Shared<BoxFuture<'static, Result<String, String>>>,
    result_tx: watch::Sender<Option<WorkflowResult>>,
    signal_listener: Mutex<Option<(CancellationToken, u64)>>,
}

impl RunState {
    fn require_active(&self) -> Result<(), String> {
        self.token.throw_if_aborted()
    }

    fn cancel_with_reason(self: &Arc<Self>, reason: &str) {
        let children = {
            let mut mutable = self.mutable.lock().expect("workflow run state poisoned");
            if mutable.terminal || mutable.cancel_reason.is_some() {
                return;
            }
            mutable.cancel_reason = Some(reason.to_owned());
            mutable.children.values().cloned().collect::<Vec<_>>()
        };
        self.token.cancel(reason);
        for record in children {
            let disposal = self.dispose_child(record);
            tokio::spawn(async move {
                let _ = disposal.await;
            });
        }
    }

    fn dispose_child(
        self: &Arc<Self>,
        mut record: ChildRecord,
    ) -> Shared<BoxFuture<'static, Result<(), String>>> {
        if let Some(disposal) = record.disposal.clone() {
            return disposal;
        }
        let activation = record.activation.clone();
        let call_id = record.call_id;
        let state = Arc::clone(self);
        // JavaScript promises begin their underlying disposal work when the
        // method is invoked, even if the caller drops the returned promise.
        // Spawn the operation so Rust future laziness cannot pause cleanup.
        let task = tokio::spawn(async move {
            let outcome = (activation.dispose)().await;
            if let Err(error) = outcome {
                tracing::warn!("workflow-ptc: child dispose failed: {error}");
            }
            state
                .mutable
                .lock()
                .expect("workflow run state poisoned")
                .children
                .remove(&call_id);
        });
        let disposal = async move {
            match task.await {
                Ok(()) => Ok(()),
                Err(error) => Err(format!("workflow child disposal task failed: {error}")),
            }
        }
        .boxed()
        .shared();
        record.disposal = Some(disposal.clone());
        self.mutable
            .lock()
            .expect("workflow run state poisoned")
            .children
            .insert(record.call_id, record);
        disposal
    }

    fn child(&self, value: &Value) -> Result<ChildRecord, String> {
        self.require_active()?;
        let request = object(value)?;
        let call_id = request
            .get("callId")
            .and_then(safe_integer)
            .ok_or_else(|| "workflow child call id must be an integer".to_owned())?;
        let key = u64::try_from(call_id).unwrap_or(u64::MAX);
        self.mutable
            .lock()
            .expect("workflow run state poisoned")
            .children
            .get(&key)
            .cloned()
            .ok_or_else(|| "workflow child call is not active".to_owned())
    }

    async fn start_child(self: &Arc<Self>, request: ChildStartRequest) -> Result<Value, String> {
        self.require_active()?;
        let call_id = {
            let mut mutable = self.mutable.lock().expect("workflow run state poisoned");
            mutable.started += 1;
            mutable.started
        };
        let cwd = self.cwd.clone().await?;
        let mut prompt_object = Map::new();
        prompt_object.insert("type".to_owned(), Value::String("text".to_owned()));
        prompt_object.insert("text".to_owned(), Value::String(request.prompt.clone()));
        let agent_options = if request.provider.is_some() || request.model.is_some() {
            Some(SubagentAgentOptions {
                provider: request.provider.clone(),
                model: request.model.clone(),
            })
        } else {
            None
        };
        let activation = self
            .subagents
            .start_activation(SubagentStartRequest {
                provider: self.provider.clone(),
                label: format!("{} child {call_id}", self.meta.name),
                delivery: "caller".to_owned(),
                signal: self.token.clone(),
                cwd,
                prompt: vec![Value::Object(prompt_object)],
                parent: Arc::clone(&self.parent),
                output_schema: request.schema.clone(),
                agent_options,
            })
            .await?;
        let record = ChildRecord {
            call_id,
            activation,
            disposal: None,
        };
        self.mutable
            .lock()
            .expect("workflow run state poisoned")
            .children
            .insert(call_id, record.clone());
        if self.token.is_cancelled() {
            let disposal = self.dispose_child(record);
            let _ = disposal.await;
            return Err("workflow child started after cancellation".to_owned());
        }
        serde_json::to_value(StartedWorkflowChild {
            call_id,
            child_id: record.activation.child_id.to_string(),
        })
        .map_err(|error| error.to_string())
    }

    async fn child_result(&self, record: ChildRecord) -> Result<Value, String> {
        self.token.throw_if_aborted()?;
        let mut result = record.activation.result.clone();
        // Once the source promise race is created, an already-settled child
        // result has won even if cancellation fires before a later microtask
        // observes it. Consume that readiness before racing cancellation.
        if let Some(outcome) = result.clone().now_or_never() {
            let result = outcome?;
            let child = ChildResult {
                output: result.output,
                structured: result.structured,
                stop_reason: result.stop_reason,
            };
            return serde_json::to_value(child).map_err(|error| error.to_string());
        }
        let cancellation = self.token.clone();
        let result = tokio::select! {
            biased;
            reason = cancellation.cancelled() => return Err(reason),
            outcome = &mut result => outcome?,
        };
        let child = ChildResult {
            output: result.output,
            structured: result.structured,
            stop_reason: result.stop_reason,
        };
        serde_json::to_value(child).map_err(|error| error.to_string())
    }

    fn on_progress(&self, event: WorkflowProgress) -> Result<(), String> {
        self.require_active()?;
        match event {
            WorkflowProgress::Phase { title } => self.observer.phase(&title),
            WorkflowProgress::Log { message } => self.observer.log(&message),
            WorkflowProgress::AgentStart { info } => {
                self.mutable
                    .lock()
                    .expect("workflow run state poisoned")
                    .live_agents
                    .insert(info.seq, info.clone());
                self.observer.agent_start(&info);
            }
            WorkflowProgress::AgentEnd { info } => {
                let was_live = self
                    .mutable
                    .lock()
                    .expect("workflow run state poisoned")
                    .live_agents
                    .remove(&info.info.seq)
                    .is_some();
                if was_live {
                    self.observer.agent_end(&info);
                }
            }
        }
        Ok(())
    }

    fn bindings(self: &Arc<Self>) -> BTreeMap<String, PtcBindingFunction> {
        let mut bindings = BTreeMap::new();
        let state = Arc::clone(self);
        bindings.insert(
            "begin".to_owned(),
            Arc::new(move |_| {
                let state = Arc::clone(&state);
                Box::pin(async move {
                    state.require_active()?;
                    let init =
                        serde_json::to_value(&state.init).map_err(|error| error.to_string())?;
                    json(&init)
                }) as BoxFuture<'static, Result<Value, String>>
            }) as PtcBindingFunction,
        );
        let state = Arc::clone(self);
        bindings.insert(
            "startChild".to_owned(),
            Arc::new(move |value| {
                let state = Arc::clone(&state);
                let parsed = child_request(&value);
                let guard = PendingGuard::new(&state);
                Box::pin(async move {
                    let _guard = guard;
                    state.start_child(parsed?).await
                }) as BoxFuture<'static, Result<Value, String>>
            }) as PtcBindingFunction,
        );
        let state = Arc::clone(self);
        bindings.insert(
            "childResult".to_owned(),
            Arc::new(move |value| {
                let state = Arc::clone(&state);
                let parsed = state.child(&value);
                let guard = PendingGuard::new(&state);
                Box::pin(async move {
                    let _guard = guard;
                    state.child_result(parsed?).await
                }) as BoxFuture<'static, Result<Value, String>>
            }) as PtcBindingFunction,
        );
        let state = Arc::clone(self);
        bindings.insert(
            "disposeChild".to_owned(),
            Arc::new(move |value| {
                let state = Arc::clone(&state);
                let parsed = state.child(&value);
                Box::pin(async move {
                    let record = parsed?;
                    let disposal = state.dispose_child(record);
                    let _ = disposal.await?;
                    Ok(Value::Null)
                }) as BoxFuture<'static, Result<Value, String>>
            }) as PtcBindingFunction,
        );
        let state = Arc::clone(self);
        bindings.insert(
            "progress".to_owned(),
            Arc::new(move |value| {
                let state = Arc::clone(&state);
                Box::pin(async move {
                    for event in progress_batch(&value)? {
                        state.on_progress(event)?;
                    }
                    Ok(Value::Null)
                }) as BoxFuture<'static, Result<Value, String>>
            }) as PtcBindingFunction,
        );
        bindings
    }

    fn cancelled_result(&self) -> WorkflowResult {
        let mutable = self.mutable.lock().expect("workflow run state poisoned");
        WorkflowResult {
            value: Value::Null,
            stop_reason: WorkflowStopReason::Cancelled,
            error: Some(format!(
                "workflow run cancelled: {}",
                mutable
                    .cancel_reason
                    .as_deref()
                    .unwrap_or("workflow cancelled")
            )),
            error_code: None,
            agents_started: mutable.started,
        }
    }

    fn host_error_result(&self, error: String) -> WorkflowResult {
        let mutable = self.mutable.lock().expect("workflow run state poisoned");
        WorkflowResult {
            value: Value::Null,
            stop_reason: WorkflowStopReason::Error,
            error: Some(error),
            error_code: None,
            agents_started: mutable.started,
        }
    }

    async fn drive_inner(self: &Arc<Self>) -> Result<WorkflowResult, String> {
        let cwd = self.cwd.clone().await?;
        self.require_active()?;
        if self.runtime.sandbox_mode().is_none() && self.policy.mode != "danger-full-access" {
            return Err(format!(
                "workflow runtime cannot enforce the {} file policy",
                self.policy.mode
            ));
        }
        let base_program = workflow_program();
        let program = match self.runtime.program_format() {
            PtcProgramFormat::FunctionBody => base_program,
            PtcProgramFormat::Repl | PtcProgramFormat::ScopedRepl => {
                format!("await (async () => {{\n{base_program}\n}})()")
            }
            PtcProgramFormat::Script => format!("(async () => {{\n{base_program}\n}})()"),
        };
        let outcome = self
            .runtime
            .run(self.runtime.resolve(PtcRunSpec {
                program,
                bindings: vec![PtcBindingNamespace {
                    global: "workflowHost".to_owned(),
                    functions: self.bindings(),
                }],
                cwd,
                sandbox_policy: self.runtime.sandbox_mode().map(|_| self.policy.clone()),
                timeout_ms: None,
                signal: self.token.clone(),
            }))
            .await?;
        self.mutable
            .lock()
            .expect("workflow run state poisoned")
            .terminal = true;
        if self
            .mutable
            .lock()
            .expect("workflow run state poisoned")
            .cancel_reason
            .is_some()
        {
            return Ok(self.cancelled_result());
        }
        if let Some(error) = outcome.error {
            return Ok(self.host_error_result(format!(
                "workflow execution failed ({}): {}",
                error.kind, error.message
            )));
        }
        let Some(value) = outcome.value else {
            return Err("workflow binding requires an object".to_owned());
        };
        match workflow_result(&value) {
            Ok(result) => Ok(result),
            Err(error) => Err(error),
        }
    }

    async fn drive(self: Arc<Self>) {
        self.start_gate.wait().await;
        let inner = self.drive_inner().await;
        let cancellation_present = self
            .mutable
            .lock()
            .expect("workflow run state poisoned")
            .cancel_reason
            .is_some();
        let mut result = match inner {
            Ok(result) => result,
            Err(_error) if cancellation_present => self.cancelled_result(),
            Err(error) => self.host_error_result(error),
        };
        if cancellation_present && result.stop_reason != WorkflowStopReason::Cancelled {
            result = self.cancelled_result();
        }

        {
            let mut mutable = self.mutable.lock().expect("workflow run state poisoned");
            mutable.terminal = true;
        }
        if let Some((signal, listener)) = self
            .signal_listener
            .lock()
            .expect("signal listener poisoned")
            .take()
        {
            signal.remove_cancel_listener(listener);
        }
        self.token.cancel("workflow settled");

        // Disposing published children releases binding waits; pending starts
        // may publish more children while they settle.
        let initial_children = self
            .mutable
            .lock()
            .expect("workflow run state poisoned")
            .children
            .values()
            .cloned()
            .collect::<Vec<_>>();
        for record in initial_children {
            let disposal = self.dispose_child(record);
            tokio::spawn(async move {
                let _ = disposal.await;
            });
        }
        loop {
            let notified = self.pending_notify.notified();
            if self
                .mutable
                .lock()
                .expect("workflow run state poisoned")
                .pending
                == 0
            {
                break;
            }
            notified.await;
        }
        let records = self
            .mutable
            .lock()
            .expect("workflow run state poisoned")
            .children
            .values()
            .cloned()
            .collect::<Vec<_>>();
        let mut disposals = FuturesUnordered::new();
        for record in records {
            disposals.push(self.dispose_child(record));
        }
        while let Some(disposal) = disposals.next().await {
            let _ = disposal;
        }
        let live = {
            let mut mutable = self.mutable.lock().expect("workflow run state poisoned");
            mutable.children.clear();
            std::mem::take(&mut mutable.live_agents)
        };
        for (_seq, info) in live {
            self.observer.agent_end(&WorkflowAgentEndInfo {
                info,
                outcome: WorkflowAgentOutcome::Cancelled,
            });
        }
        let _ = self.result_tx.send(Some(result));
    }
}

/// Holder-owned workflow run. Cancellation stops the program immediately;
/// settlement waits for process and child cleanup. `result` never rejects.
pub struct PtcWorkflowRun {
    state: Arc<RunState>,
    result_rx: watch::Receiver<Option<WorkflowResult>>,
    id: WorkflowRunId,
    meta: WorkflowMeta,
}

impl Clone for PtcWorkflowRun {
    fn clone(&self) -> Self {
        Self {
            state: Arc::clone(&self.state),
            result_rx: self.result_rx.clone(),
            id: self.id.clone(),
            meta: self.meta.clone(),
        }
    }
}

impl PtcWorkflowRun {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        subagents: Arc<dyn WorkflowSubagentRuntime>,
        runtime: Arc<dyn WorkflowPtcRuntime>,
        working_directory: Arc<dyn WorkflowWorkingDirectory>,
        id: WorkflowRunId,
        meta: WorkflowMeta,
        parent: ParentAgent,
        init: WorkerInit,
        provider: String,
        policy: SandboxExecutionPolicy,
        observer: Arc<dyn ExecutionObserver>,
        signal: Option<CancellationToken>,
    ) -> Self {
        let (run, gate) = Self::new_gated(
            subagents,
            runtime,
            working_directory,
            id,
            meta,
            parent,
            init,
            provider,
            policy,
            observer,
            signal,
        );
        gate.open();
        run
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new_gated(
        subagents: Arc<dyn WorkflowSubagentRuntime>,
        runtime: Arc<dyn WorkflowPtcRuntime>,
        working_directory: Arc<dyn WorkflowWorkingDirectory>,
        id: WorkflowRunId,
        meta: WorkflowMeta,
        parent: ParentAgent,
        init: WorkerInit,
        provider: String,
        policy: SandboxExecutionPolicy,
        observer: Arc<dyn ExecutionObserver>,
        signal: Option<CancellationToken>,
    ) -> (Self, RunStartGate) {
        let token = CancellationToken::new();
        let start_gate = RunStartGate::closed();
        // Start the working-directory request during construction, matching the
        // promise created by the TypeScript constructor. Rust futures are lazy,
        // so the shared wrapper is backed by an eagerly spawned task.
        let cwd_task = tokio::spawn({
            let parent = Arc::clone(&parent);
            let token = token.clone();
            async move { working_directory.ensure(parent, token).await }
        });
        let cwd = async move {
            match cwd_task.await {
                Ok(result) => result,
                Err(error) => Err(format!("working directory task failed: {error}")),
            }
        }
        .boxed()
        .shared();
        let (result_tx, result_rx) = watch::channel(None);
        let state = Arc::new(RunState {
            token,
            start_gate: start_gate.clone(),
            mutable: Mutex::new(MutableRunState::default()),
            pending_notify: tokio::sync::Notify::new(),
            observer,
            subagents,
            runtime,
            init,
            meta: meta.clone(),
            parent,
            provider,
            policy,
            cwd,
            result_tx,
            signal_listener: Mutex::new(None),
        });
        if let Some(signal) = signal {
            if signal.is_cancelled() {
                state.cancel_with_reason("workflow signal aborted");
            } else {
                let weak = Arc::downgrade(&state);
                let listener = signal.on_cancel(move || {
                    if let Some(state) = weak.upgrade() {
                        state.cancel_with_reason("workflow signal aborted");
                    }
                });
                *state
                    .signal_listener
                    .lock()
                    .expect("signal listener poisoned") = Some((signal.clone(), listener));
            }
        }
        tokio::spawn({
            let state = Arc::clone(&state);
            async move { state.drive().await }
        });
        (
            Self {
                state,
                result_rx,
                id,
                meta,
            },
            start_gate,
        )
    }

    pub fn id(&self) -> &WorkflowRunId {
        &self.id
    }

    pub fn meta(&self) -> &WorkflowMeta {
        &self.meta
    }

    /// Stop the script and abort pending/published children. First reason wins.
    pub fn cancel(&self, reason: &str) {
        self.state.cancel_with_reason(reason);
    }

    /// Cancel unfinished work and await program and child cleanup.
    pub async fn dispose(&self) {
        self.cancel("workflow disposed");
        let _ = self.result().await;
    }

    /// Await the never-rejecting workflow result.
    pub async fn result(&self) -> WorkflowResult {
        let mut receiver = self.result_rx.clone();
        loop {
            if let Some(result) = receiver.borrow().clone() {
                return result;
            }
            if receiver.changed().await.is_err() {
                unreachable!("workflow result sender outlives the run state")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::serde_json::json;
    use super::{
        child_request, encode_uri_component, progress_batch, workflow_program,
        workflow_program_for_format, workflow_result,
    };

    #[test]
    fn validates_child_request() {
        let request = child_request(&json!({
            "prompt": "p",
            "provider": "openai",
            "model": "deepseek-v4-pro",
            "schema": {"type": "object"}
        }))
        .expect("valid child request");
        assert_eq!(request.prompt, "p");
        assert_eq!(request.provider.as_deref(), Some("openai"));
        assert_eq!(request.model.as_deref(), Some("deepseek-v4-pro"));
    }

    #[test]
    fn validation_messages_match_host_contract() {
        assert!(
            child_request(&json!(null))
                .expect_err("reject")
                .contains("requires an object")
        );
        assert!(
            child_request(&json!({"prompt": 7}))
                .expect_err("reject")
                .contains("prompt must be a string")
        );
        assert!(
            progress_batch(&json!({}))
                .expect_err("reject")
                .contains("requires an array")
        );
        assert!(
            progress_batch(&json!([{"type":"unknown"}]))
                .expect_err("reject")
                .contains("invalid workflow progress event")
        );
        assert!(
            progress_batch(&json!([{"type":"agent-start","info":{"seq":0}}]))
                .expect_err("reject")
                .contains("sequence must be a positive integer")
        );
        assert!(
            progress_batch(&json!([{"type":"agent-start","info":{"seq":i64::MIN}}]))
                .expect_err("reject")
                .contains("sequence must be a positive integer")
        );
    }

    #[test]
    fn validates_terminal_result() {
        let result = workflow_result(&json!({
            "value": null,
            "stopReason": "error",
            "error": "cap",
            "errorCode": "AGENT_CAP",
            "agentsStarted": 1
        }))
        .expect("valid result");
        assert_eq!(result.agents_started, 1);
        assert!(
            workflow_result(&json!({"stopReason":"completed","agentsStarted":0}))
                .expect_err("missing value")
                .contains("missing its value")
        );
        assert!(
            workflow_result(
                &json!({"value":null,"stopReason":"error","agentsStarted":0,"errorCode":"NO"})
            )
            .expect_err("bad code")
            .contains("invalid workflow error code")
        );
    }

    #[test]
    fn program_wraps_exact_guest_import() {
        assert_eq!(encode_uri_component("a+b c"), "a%2Bb%20c");
        let program = workflow_program();
        assert!(program.starts_with(
            "const { runWorkflowGuest } = await import(\"data:text/javascript,import%20"
        ));
    }

    #[test]
    fn program_formats_match_ptc_evaluation_syntax() {
        let base = workflow_program();
        assert_eq!(
            workflow_program_for_format(PtcProgramFormat::FunctionBody),
            base
        );
        for format in [PtcProgramFormat::Repl, PtcProgramFormat::ScopedRepl] {
            assert_eq!(
                workflow_program_for_format(format),
                format!("await (async () => {{\n{base}\n}})()")
            );
        }
        assert_eq!(
            workflow_program_for_format(PtcProgramFormat::Script),
            format!("(async () => {{\n{base}\n}})()")
        );
    }

    use super::{
        ParentAgent, PtcProgramFormat, PtcRunOutcome, PtcRunSpec, PtcWorkflowRun,
        SandboxExecutionPolicy, SubagentActivation, SubagentAgentOptions, SubagentResult,
        SubagentStartRequest, WorkflowPtcRuntime, WorkflowSubagentRuntime,
        WorkflowWorkingDirectory,
    };
    use crate::units::u038c::cancellation::CancellationToken;
    use crate::units::u038c::runtime::ExecutionObserver;
    use crate::units::u038c::types::{
        WorkerInit, WorkerLimits, WorkflowAgentEndInfo, WorkflowAgentInfo, WorkflowMeta,
        WorkflowRunId, WorkflowStopReason,
    };
    use dsh_prelude::async_trait;
    use dsh_prelude::futures::future::BoxFuture;
    use dsh_prelude::serde_json::Value;
    use dsh_prelude::tokio;
    use std::sync::{Arc, Mutex};

    type ExecuteFn =
        Arc<dyn Fn(PtcRunSpec) -> BoxFuture<'static, Result<PtcRunOutcome, String>> + Send + Sync>;

    struct FakeRuntime {
        execute: ExecuteFn,
    }

    #[async_trait]
    impl WorkflowPtcRuntime for FakeRuntime {
        fn language(&self) -> &str {
            "typescript"
        }

        fn sandbox_mode(&self) -> Option<&str> {
            Some("read-only")
        }

        fn program_format(&self) -> PtcProgramFormat {
            PtcProgramFormat::FunctionBody
        }

        async fn run(&self, spec: PtcRunSpec) -> Result<PtcRunOutcome, String> {
            (self.execute)(spec).await
        }
    }

    #[derive(Debug)]
    struct CapturedChildStart {
        provider: String,
        label: String,
        delivery: String,
        cwd: String,
        prompt: Vec<Value>,
        output_schema: Option<Value>,
        agent_options: Option<SubagentAgentOptions>,
    }

    struct FakeSubagents {
        starts: Mutex<Vec<CapturedChildStart>>,
        disposals: Arc<Mutex<usize>>,
    }

    impl FakeSubagents {
        fn new() -> Self {
            Self {
                starts: Mutex::new(Vec::new()),
                disposals: Arc::new(Mutex::new(0)),
            }
        }
    }

    #[async_trait]
    impl WorkflowSubagentRuntime for FakeSubagents {
        fn has_provider(&self, provider: &str) -> bool {
            provider == "stub"
        }

        async fn start_activation(
            &self,
            request: SubagentStartRequest,
        ) -> Result<SubagentActivation, String> {
            self.starts
                .lock()
                .expect("captured child starts")
                .push(CapturedChildStart {
                    provider: request.provider,
                    label: request.label,
                    delivery: request.delivery,
                    cwd: request.cwd,
                    prompt: request.prompt,
                    output_schema: request.output_schema,
                    agent_options: request.agent_options,
                });
            let disposals = Arc::clone(&self.disposals);
            Ok(SubagentActivation::new(
                "ready-child",
                "ready-child",
                async {
                    Ok(SubagentResult {
                        output: Vec::new(),
                        structured: Some(json!({"answer": 42})),
                        stop_reason: "completed".to_owned(),
                    })
                },
                move || {
                    let disposals = Arc::clone(&disposals);
                    Box::pin(async move {
                        *disposals.lock().expect("disposals") += 1;
                        Ok(())
                    })
                },
            ))
        }
    }

    struct FakeWorkingDirectory;

    #[async_trait]
    impl WorkflowWorkingDirectory for FakeWorkingDirectory {
        async fn ensure(
            &self,
            _parent: ParentAgent,
            _signal: CancellationToken,
        ) -> Result<String, String> {
            Ok("/selected".to_owned())
        }
    }

    #[derive(Default)]
    struct FakeObserver {
        agent_ends: Mutex<Vec<WorkflowAgentEndInfo>>,
    }

    impl ExecutionObserver for FakeObserver {
        fn phase(&self, _title: &str) {}
        fn log(&self, _message: &str) {}
        fn agent_start(&self, _info: &WorkflowAgentInfo) {}
        fn agent_end(&self, info: &WorkflowAgentEndInfo) {
            self.agent_ends
                .lock()
                .expect("agent ends")
                .push(info.clone());
        }
    }

    fn worker_init() -> WorkerInit {
        WorkerInit {
            meta: WorkflowMeta {
                name: "host-test".to_owned(),
                description: "workflow callbacks".to_owned(),
                when_to_use: None,
                phases: None,
            },
            body: "return null".to_owned(),
            args: None,
            limits: WorkerLimits {
                max_concurrent_agents: 1,
                max_total_agents: 4,
                max_items_per_call: 4,
                sync_timeout_ms: 10,
            },
        }
    }

    fn start_run(
        runtime: Arc<dyn WorkflowPtcRuntime>,
        subagents: Arc<dyn WorkflowSubagentRuntime>,
        observer: Arc<dyn ExecutionObserver>,
    ) -> PtcWorkflowRun {
        let meta = worker_init().meta;
        PtcWorkflowRun::new(
            subagents,
            runtime,
            Arc::new(FakeWorkingDirectory),
            WorkflowRunId::new("run-1"),
            meta,
            Arc::new(()),
            worker_init(),
            "stub".to_owned(),
            SandboxExecutionPolicy {
                mode: "read-only".to_owned(),
                workspace_root: Some("/workspace".to_owned()),
            },
            observer,
            None,
        )
    }

    fn completed_outcome() -> PtcRunOutcome {
        PtcRunOutcome {
            output: Vec::new(),
            value: Some(json!({
                "value": null,
                "stopReason": "completed",
                "agentsStarted": 0
            })),
            error: None,
        }
    }

    #[tokio::test]
    async fn forwards_spec_and_begin_binding() {
        let execute: ExecuteFn = Arc::new(|spec| {
            assert_eq!(spec.timeout_ms, None);
            assert_eq!(spec.cwd, "/selected");
            assert_eq!(
                spec.sandbox_policy,
                Some(SandboxExecutionPolicy {
                    mode: "read-only".to_owned(),
                    workspace_root: Some("/workspace".to_owned()),
                })
            );
            assert!(spec.program.contains("runWorkflowGuest"));
            let begin = spec.bindings[0].functions["begin"].clone();
            Box::pin(async move {
                let init = begin(json!({})).await.expect("begin succeeds");
                assert_eq!(init["body"], json!("return null"));
                assert_eq!(init["meta"]["name"], json!("host-test"));
                Ok(completed_outcome())
            })
        });
        let run = start_run(
            Arc::new(FakeRuntime { execute }),
            Arc::new(FakeSubagents::new()),
            Arc::new(FakeObserver::default()),
        );
        let result = run.result().await;
        assert_eq!(result.stop_reason, WorkflowStopReason::Completed);
        run.dispose().await;
    }

    #[tokio::test]
    async fn child_callbacks_delegate_results_and_disposal() {
        let execute: ExecuteFn = Arc::new(|spec| {
            let functions = spec
                .bindings
                .into_iter()
                .next()
                .expect("binding namespace")
                .functions;
            Box::pin(async move {
                let child = functions["startChild"].clone()(json!({
                    "prompt": "answer",
                    "schema": {"type": "object"},
                    "model": "selected"
                }))
                .await
                .expect("start child");
                assert_eq!(child, json!({"callId": 1, "childId": "ready-child"}));
                let result = functions["childResult"].clone()(child.clone())
                    .await
                    .expect("child result");
                assert_eq!(result["structured"], json!({"answer": 42}));
                assert_eq!(result["stopReason"], json!("completed"));
                assert_eq!(
                    functions["disposeChild"].clone()(child)
                        .await
                        .expect("dispose child"),
                    Value::Null
                );
                Ok(completed_outcome())
            })
        });
        let subagents = Arc::new(FakeSubagents::new());
        let run = start_run(
            Arc::new(FakeRuntime { execute }),
            subagents.clone(),
            Arc::new(FakeObserver::default()),
        );
        assert_eq!(
            run.result().await.stop_reason,
            WorkflowStopReason::Completed
        );
        let starts = subagents.starts.lock().expect("starts");
        assert_eq!(starts.len(), 1);
        assert_eq!(starts[0].provider, "stub");
        assert_eq!(starts[0].label, "host-test child 1");
        assert_eq!(starts[0].delivery, "caller");
        assert_eq!(starts[0].cwd, "/selected");
        assert_eq!(
            starts[0].prompt,
            vec![json!({"type":"text","text":"answer"})]
        );
        assert_eq!(starts[0].output_schema, Some(json!({"type":"object"})));
        assert_eq!(
            starts[0].agent_options,
            Some(SubagentAgentOptions {
                provider: None,
                model: Some("selected".to_owned()),
            })
        );
        drop(starts);
        assert_eq!(*subagents.disposals.lock().expect("disposals"), 1);
        run.dispose().await;
    }

    #[tokio::test]
    async fn cancellation_wins_over_runtime_failure() {
        let execute: ExecuteFn = Arc::new(|spec| {
            Box::pin(async move {
                let reason = spec.signal.cancelled().await;
                Err(format!(
                    "execution provider failed while stopping: {reason}"
                ))
            })
        });
        let run = start_run(
            Arc::new(FakeRuntime { execute }),
            Arc::new(FakeSubagents::new()),
            Arc::new(FakeObserver::default()),
        );
        tokio::task::yield_now().await;
        run.cancel("stop requested");
        let result = run.result().await;
        assert_eq!(result.stop_reason, WorkflowStopReason::Cancelled);
        assert!(
            result
                .error
                .expect("cancel error")
                .contains("stop requested")
        );
        run.dispose().await;
    }

    #[tokio::test]
    async fn duplicate_agent_end_progress_is_ignored() {
        let execute: ExecuteFn = Arc::new(|spec| {
            let progress = spec.bindings[0].functions["progress"].clone();
            Box::pin(async move {
                let info = json!({"seq": 1, "label": "child", "childId": "host-child"});
                for events in [
                    json!([{"type":"agent-start","info":info.clone()}]),
                    json!([{"type":"agent-end","info":{
                        "seq": 1, "label": "child", "childId": "host-child", "outcome": "failed"
                    }}]),
                    json!([{"type":"agent-end","info":{
                        "seq": 1, "label": "child", "childId": "host-child", "outcome": "cancelled"
                    }}]),
                ] {
                    assert_eq!(progress(events).await.expect("progress"), Value::Null);
                }
                Ok(completed_outcome())
            })
        });
        let observer = Arc::new(FakeObserver::default());
        let run = start_run(
            Arc::new(FakeRuntime { execute }),
            Arc::new(FakeSubagents::new()),
            observer.clone(),
        );
        assert_eq!(
            run.result().await.stop_reason,
            WorkflowStopReason::Completed
        );
        assert_eq!(observer.agent_ends.lock().expect("agent ends").len(), 1);
        run.dispose().await;
    }

    struct LateSubagents {
        entered: std::sync::atomic::AtomicBool,
        publication: Mutex<Option<dsh_prelude::tokio::sync::oneshot::Sender<SubagentActivation>>>,
        disposals: Arc<Mutex<usize>>,
    }

    impl LateSubagents {
        fn new() -> Self {
            Self {
                entered: std::sync::atomic::AtomicBool::new(false),
                publication: Mutex::new(None),
                disposals: Arc::new(Mutex::new(0)),
            }
        }

        fn activation(&self, child_id: &'static str) -> SubagentActivation {
            let disposals = Arc::clone(&self.disposals);
            SubagentActivation::new(
                child_id,
                child_id,
                async {
                    Ok(SubagentResult {
                        output: Vec::new(),
                        structured: None,
                        stop_reason: "aborted".to_owned(),
                    })
                },
                move || {
                    let disposals = Arc::clone(&disposals);
                    Box::pin(async move {
                        *disposals.lock().expect("disposals") += 1;
                        Ok(())
                    })
                },
            )
        }

        fn publish(&self, activation: SubagentActivation) {
            if let Some(sender) = self.publication.lock().expect("publication").take() {
                let _ = sender.send(activation);
            }
        }
    }

    #[async_trait]
    impl WorkflowSubagentRuntime for LateSubagents {
        fn has_provider(&self, provider: &str) -> bool {
            provider == "stub"
        }

        async fn start_activation(
            &self,
            _request: SubagentStartRequest,
        ) -> Result<SubagentActivation, String> {
            let (sender, receiver) = dsh_prelude::tokio::sync::oneshot::channel();
            *self.publication.lock().expect("publication") = Some(sender);
            self.entered
                .store(true, std::sync::atomic::Ordering::SeqCst);
            receiver
                .await
                .map_err(|_| "late publication dropped".to_owned())
        }
    }

    #[tokio::test]
    async fn disposes_a_child_published_after_cancellation() {
        let execute: ExecuteFn = Arc::new(|spec| {
            let start_child = spec.bindings[0].functions["startChild"].clone();
            Box::pin(async move {
                let error = start_child(json!({"prompt":"child"}))
                    .await
                    .expect_err("late child is rejected");
                assert!(error.contains("workflow child started after cancellation"));
                Ok(completed_outcome())
            })
        });
        let subagents = Arc::new(LateSubagents::new());
        let run = start_run(
            Arc::new(FakeRuntime { execute }),
            subagents.clone(),
            Arc::new(FakeObserver::default()),
        );
        while !subagents.entered.load(std::sync::atomic::Ordering::SeqCst) {
            tokio::task::yield_now().await;
        }
        run.cancel("stop during child startup");
        let activation = subagents.activation("late-child");
        subagents.publish(activation);
        assert_eq!(
            run.result().await.stop_reason,
            WorkflowStopReason::Cancelled
        );
        assert_eq!(*subagents.disposals.lock().expect("disposals"), 1);
        run.dispose().await;
    }

    struct PendingResultSubagents {
        disposals: Arc<Mutex<usize>>,
    }

    #[async_trait]
    impl WorkflowSubagentRuntime for PendingResultSubagents {
        fn has_provider(&self, provider: &str) -> bool {
            provider == "stub"
        }

        async fn start_activation(
            &self,
            _request: SubagentStartRequest,
        ) -> Result<SubagentActivation, String> {
            let disposals = Arc::clone(&self.disposals);
            Ok(SubagentActivation::new(
                "output-pending",
                "output-pending",
                async { std::future::pending::<Result<SubagentResult, String>>().await },
                move || {
                    let disposals = Arc::clone(&disposals);
                    Box::pin(async move {
                        *disposals.lock().expect("disposals") += 1;
                        Ok(())
                    })
                },
            ))
        }
    }

    #[tokio::test]
    async fn settlement_releases_unawaited_child_output_waiters() {
        let output_slot: Arc<Mutex<Option<tokio::task::JoinHandle<Result<Value, String>>>>> =
            Arc::new(Mutex::new(None));
        let output_slot_in_runtime = Arc::clone(&output_slot);
        let execute: ExecuteFn = Arc::new(move |spec| {
            let output_slot_in_runtime = Arc::clone(&output_slot_in_runtime);
            let functions = spec
                .bindings
                .into_iter()
                .next()
                .expect("binding namespace")
                .functions;
            Box::pin(async move {
                let child = functions["startChild"].clone()(json!({"prompt":"child"}))
                    .await
                    .expect("start child");
                *output_slot_in_runtime.lock().expect("output wait slot") =
                    Some(tokio::spawn(functions["childResult"].clone()(child)));
                tokio::task::yield_now().await;
                Ok(completed_outcome())
            })
        });
        let subagents = Arc::new(PendingResultSubagents {
            disposals: Arc::new(Mutex::new(0)),
        });
        let disposal_count = Arc::clone(&subagents.disposals);
        let run = start_run(
            Arc::new(FakeRuntime { execute }),
            subagents,
            Arc::new(FakeObserver::default()),
        );
        assert_eq!(
            run.result().await.stop_reason,
            WorkflowStopReason::Completed
        );
        assert_eq!(*disposal_count.lock().expect("disposals"), 1);
        let output_error = output_slot
            .lock()
            .expect("output wait slot")
            .take()
            .expect("output wait was started")
            .await
            .expect("output waiter task")
            .expect_err("workflow settlement aborts child output");
        assert!(output_error.contains("workflow settled"));
        run.dispose().await;
    }
}
