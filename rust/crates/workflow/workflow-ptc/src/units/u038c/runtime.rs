//! Native workflow execution hooks, child lifecycle, concurrency limits, and
//! combinator outcome discipline.
//!
//! The actual JavaScript evaluator is deliberately behind [`WorkflowScript`]:
//! workflow scripts remain JavaScript data at the PTC boundary, while every
//! piece of helper behavior around them (validation, caps, labels, lifecycle
//! pairing, child disposal, text extraction, and fatal propagation) is native
//! Rust in this unit.

use super::realm::materialize_json;
use super::schema::assert_object_json_schema;
use super::types::{
    ChildResult, ChildStartRequest, ScriptFailure, SessionId, WorkerLimits, WorkflowAgentEndInfo,
    WorkflowAgentInfo, WorkflowAgentOutcome, WorkflowError, WorkflowErrorCode, WorkflowMeta,
    WorkflowResult, WorkflowStopReason, extract_text_content, is_fatal_workflow_error,
};
use dsh_prelude::async_trait;
use dsh_prelude::futures;
use dsh_prelude::serde_json;
use dsh_prelude::tokio;
use futures::future::{BoxFuture, FutureExt, Shared};
use futures::stream::{FuturesUnordered, StreamExt};
use serde_json::Value;
use std::future::Future;
use std::sync::{Arc, Mutex};
use tokio::sync::Semaphore;

/// Observers through which execution reports progress.
pub trait ExecutionObserver: Send + Sync {
    fn phase(&self, title: &str);
    fn log(&self, message: &str);
    fn agent_start(&self, info: &WorkflowAgentInfo);
    fn agent_end(&self, info: &WorkflowAgentEndInfo);
}

/// Observer used by tests or embeddings that do not subscribe to progress.
pub struct NoopExecutionObserver;

impl ExecutionObserver for NoopExecutionObserver {
    fn phase(&self, _title: &str) {}
    fn log(&self, _message: &str) {}
    fn agent_start(&self, _info: &WorkflowAgentInfo) {}
    fn agent_end(&self, _info: &WorkflowAgentEndInfo) {}
}

/// Shared child-result future type. Infrastructure faults reject with rendered text.
pub type SharedChildResult = Shared<BoxFuture<'static, Result<ChildResult, String>>>;
type DisposeFuture = BoxFuture<'static, Result<(), String>>;
type DisposeCallback = Arc<dyn Fn() -> DisposeFuture + Send + Sync>;

/// The guest handle for one published child, reduced to what workflow helpers consume.
pub struct ChildHandle {
    id: String,
    result: SharedChildResult,
    dispose: DisposeCallback,
}

impl ChildHandle {
    pub fn new<F, D>(id: impl Into<String>, result: F, dispose: D) -> Self
    where
        F: Future<Output = Result<ChildResult, String>> + Send + 'static,
        D: Fn() -> DisposeFuture + Send + Sync + 'static,
    {
        Self {
            id: id.into(),
            result: result.boxed().shared(),
            dispose: Arc::new(dispose),
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn result(&self) -> SharedChildResult {
        self.result.clone()
    }

    pub async fn dispose(&self) -> Result<(), String> {
        (self.dispose)().await
    }
}

/// Child callbacks independent of the PTC transport.
#[async_trait]
pub trait ChildPort: Send + Sync {
    async fn start_agent(&self, request: ChildStartRequest) -> Result<ChildHandle, String>;
}

/// A compiled workflow script supplied by the JavaScript execution integration.
///
/// `run` returns `Ok(None)` for a root JavaScript `undefined`; failures use
/// [`ScriptFailure`] so typed workflow errors retain their code and fatality.
#[async_trait]
pub trait WorkflowScript: Send {
    async fn run(
        self: Box<Self>,
        execution: WorkflowExecution,
    ) -> Result<Option<Value>, ScriptFailure>;
}

/// A short display label derived from the prompt when the script passes none.
pub fn default_label(prompt: &str) -> String {
    let line = prompt.split('\n').next().unwrap_or("");
    let units = line.encode_utf16().collect::<Vec<_>>();
    if units.len() <= 48 {
        line.to_owned()
    } else {
        // JavaScript string length and slicing use UTF-16 code units. Rust
        // strings cannot carry a lone surrogate if the cut falls inside an
        // astral character, so the lossless boundary uses replacement there.
        format!("{}…", String::from_utf16_lossy(&units[..47]))
    }
}

#[derive(Debug, Default)]
pub struct AgentOptions {
    label: Option<String>,
    phase: Option<String>,
    provider: Option<String>,
    model: Option<String>,
    schema: Option<Value>,
}

struct ExecutionState {
    started: u64,
    current_phase: Option<String>,
}

/// Native implementation of the workflow helper semantics. It is cloneable so
/// combinators can run independent child chains while sharing one count, phase,
/// observer, and concurrency limiter.
#[derive(Clone)]
pub struct WorkflowExecution {
    limits: WorkerLimits,
    observer: Arc<dyn ExecutionObserver>,
    children: Arc<dyn ChildPort>,
    state: Arc<Mutex<ExecutionState>>,
    slots: Arc<Semaphore>,
}

impl std::fmt::Debug for WorkflowExecution {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WorkflowExecution")
            .field("limits", &self.limits)
            .field("started", &self.agents_started())
            .finish_non_exhaustive()
    }
}

impl WorkflowExecution {
    pub fn new(
        _meta: &WorkflowMeta,
        limits: WorkerLimits,
        observer: Arc<dyn ExecutionObserver>,
        children: Arc<dyn ChildPort>,
    ) -> Self {
        Self {
            limits,
            observer,
            children,
            state: Arc::new(Mutex::new(ExecutionState {
                started: 0,
                current_phase: None,
            })),
            slots: Arc::new(Semaphore::new(limits.max_concurrent_agents.max(1) as usize)),
        }
    }

    pub fn agents_started(&self) -> u64 {
        self.state
            .lock()
            .expect("workflow execution state poisoned")
            .started
    }

    /// Run a compiled script and materialize its JSON return value. Script
    /// failures resolve into an error result rather than escaping, matching
    /// the never-rejecting `drive()` contract.
    pub async fn drive(&self, script: Box<dyn WorkflowScript>) -> WorkflowResult {
        match script.run(self.clone()).await {
            Ok(raw) => {
                let value = match raw {
                    None => Ok(Value::Null),
                    Some(value) => materialize_json(&value, "workflow result"),
                };
                match value {
                    Ok(value) => WorkflowResult {
                        value,
                        stop_reason: WorkflowStopReason::Completed,
                        error: None,
                        error_code: None,
                        agents_started: self.agents_started(),
                    },
                    Err(error) => {
                        let workflow_error = WorkflowError::with_cause(
                            format!(
                                "the workflow's return value is not plain JSON data — {error}. Return only JSON-serializable objects/arrays/scalars."
                            ),
                            WorkflowErrorCode::ResultUnserializable,
                            error.to_string(),
                        );
                        self.error_result(ScriptFailure::Workflow(workflow_error))
                    }
                }
            }
            Err(error) => self.error_result(error),
        }
    }

    fn error_result(&self, error: ScriptFailure) -> WorkflowResult {
        WorkflowResult {
            value: Value::Null,
            stop_reason: WorkflowStopReason::Error,
            error: Some(error.render()),
            error_code: match error {
                ScriptFailure::Workflow(workflow) => Some(workflow.code),
                ScriptFailure::Ordinary(_) => None,
            },
            agents_started: self.agents_started(),
        }
    }

    /// The `agent(prompt, opts)` hook.
    pub async fn agent(
        &self,
        prompt: impl Into<String>,
        raw_options: Option<&Value>,
    ) -> Result<Value, ScriptFailure> {
        let prompt = prompt.into();
        if prompt.is_empty() {
            return Err(WorkflowError::new(
                "agent() requires a non-empty prompt string",
                WorkflowErrorCode::InvalidArgument,
            )
            .into());
        }
        let options = self.read_agent_options(raw_options)?;
        let seq = {
            let mut state = self
                .state
                .lock()
                .expect("workflow execution state poisoned");
            if state.started >= self.limits.max_total_agents {
                return Err(WorkflowError::new(
                    format!(
                        "this run reached its total agent cap ({}) — a runaway-loop backstop; raise the applicable maxTotalAgents limit if the scale is intentional",
                        self.limits.max_total_agents
                    ),
                    WorkflowErrorCode::AgentCap,
                )
                .into());
            }
            state.started += 1;
            state.started
        };
        let label = options
            .label
            .clone()
            .unwrap_or_else(|| default_label(&prompt));
        let phase = options.phase.clone().or_else(|| {
            self.state
                .lock()
                .expect("workflow execution state poisoned")
                .current_phase
                .clone()
        });

        let permit = self
            .slots
            .clone()
            .acquire_owned()
            .await
            .map_err(|_| ScriptFailure::ordinary("workflow agent concurrency slot closed"))?;
        let outcome = self
            .run_agent_child(prompt, options, seq, label, phase)
            .await;
        drop(permit);
        outcome
    }

    async fn run_agent_child(
        &self,
        prompt: String,
        options: AgentOptions,
        seq: u64,
        label: String,
        phase: Option<String>,
    ) -> Result<Value, ScriptFailure> {
        let request = ChildStartRequest {
            prompt,
            schema: options.schema.clone(),
            provider: options.provider.clone(),
            model: options.model.clone(),
        };
        let child = match self.children.start_agent(request).await {
            Ok(child) => child,
            Err(error) => {
                return Err(WorkflowError::with_cause(
                    format!("agent() could not start a child: {error}"),
                    WorkflowErrorCode::AgentStart,
                    error,
                )
                .into());
            }
        };
        let info = WorkflowAgentInfo {
            seq,
            label,
            phase,
            child_id: SessionId::new(child.id().to_owned()),
        };
        self.observer.agent_start(&info);

        let mut outcome = match child.result().await {
            Err(error) => {
                self.end_agent(&info, WorkflowAgentOutcome::Failed);
                Err(WorkflowError::with_cause(
                    format!("child agent run failed: {error}"),
                    WorkflowErrorCode::AgentResult,
                    error,
                )
                .into())
            }
            Ok(result) if result.stop_reason == "completed" => {
                if options.schema.is_some() {
                    if let Some(structured) = result.structured {
                        self.end_agent(&info, WorkflowAgentOutcome::Completed);
                        Ok(structured)
                    } else {
                        self.end_agent(&info, WorkflowAgentOutcome::Failed);
                        Ok(Value::Null)
                    }
                } else {
                    self.end_agent(&info, WorkflowAgentOutcome::Completed);
                    Ok(Value::String(extract_text_content(&result.output)))
                }
            }
            Ok(_) => {
                self.end_agent(&info, WorkflowAgentOutcome::Failed);
                Ok(Value::Null)
            }
        };

        if let Err(error) = child.dispose().await {
            // A disposal transport failure is the last operation in the
            // source's `finally` block and therefore overrides the in-flight
            // outcome just as a rejected promise does there.
            outcome = Err(ScriptFailure::ordinary(error));
        }
        outcome
    }

    fn end_agent(&self, info: &WorkflowAgentInfo, outcome: WorkflowAgentOutcome) {
        self.observer.agent_end(&WorkflowAgentEndInfo {
            info: info.clone(),
            outcome,
        });
    }

    /// Materialize and validate the `agent()` options bag.
    pub fn read_agent_options(
        &self,
        raw_options: Option<&Value>,
    ) -> Result<AgentOptions, ScriptFailure> {
        let Some(raw) = raw_options else {
            return Ok(AgentOptions::default());
        };
        let options = materialize_json(raw, "agent() options").map_err(|error| {
            WorkflowError::with_cause(
                format!("agent() options must be plain JSON data — {error}"),
                WorkflowErrorCode::InvalidArgument,
                error.to_string(),
            )
        })?;
        let Some(record) = options.as_object() else {
            return Err(WorkflowError::new(
                "agent() options must be an object",
                WorkflowErrorCode::InvalidArgument,
            )
            .into());
        };
        const SUPPORTED: &[&str] = &["label", "phase", "schema", "provider", "model"];
        const DEFERRED: &[&str] = &["effort", "isolation", "agentType"];
        for key in record.keys() {
            if SUPPORTED.contains(&key.as_str()) {
                continue;
            }
            if DEFERRED.contains(&key.as_str()) {
                return Err(WorkflowError::new(
                    format!(
                        "agent() option \"{key}\" is deferred and not supported by this engine (supported: label, phase, schema, provider, model)"
                    ),
                    WorkflowErrorCode::UnsupportedOption,
                )
                .into());
            }
            return Err(WorkflowError::new(
                format!(
                    "agent() option \"{key}\" is not recognized (supported: label, phase, schema, provider, model)"
                ),
                WorkflowErrorCode::UnsupportedOption,
            )
            .into());
        }
        for key in ["label", "phase", "provider", "model"] {
            if record.contains_key(key) && !record[key].is_string() {
                return Err(WorkflowError::new(
                    format!("agent() option \"{key}\" must be a string"),
                    WorkflowErrorCode::InvalidArgument,
                )
                .into());
            }
        }
        let schema = match record.get("schema") {
            None => None,
            Some(schema) => match assert_object_json_schema(schema) {
                Ok(()) => Some(schema.clone()),
                Err(error) => {
                    return Err(WorkflowError::with_cause(
                        format!("agent() schema is outside the supported subset — {error}"),
                        WorkflowErrorCode::UnsupportedSchema,
                        error.to_string(),
                    )
                    .into());
                }
            },
        };
        Ok(AgentOptions {
            label: record
                .get("label")
                .and_then(Value::as_str)
                .map(str::to_owned),
            phase: record
                .get("phase")
                .and_then(Value::as_str)
                .map(str::to_owned),
            provider: record
                .get("provider")
                .and_then(Value::as_str)
                .map(str::to_owned),
            model: record
                .get("model")
                .and_then(Value::as_str)
                .map(str::to_owned),
            schema,
        })
    }

    /// The `parallel(thunks)` hook. Each future is an already-validated script
    /// thunk invocation; ordinary failures become per-item nulls and fatal
    /// workflow errors complete the hook immediately while detached siblings
    /// continue to their own settlement, matching promise semantics.
    pub async fn parallel<F>(&self, thunks: Vec<F>) -> Result<Vec<Value>, ScriptFailure>
    where
        F: Future<Output = Result<Value, ScriptFailure>> + Send + 'static,
    {
        self.assert_item_cap(thunks.len() as u64, "parallel()")?;
        let mut running = FuturesUnordered::new();
        for (index, thunk) in thunks.into_iter().enumerate() {
            running.push(tokio::spawn(async move { (index, thunk.await) }));
        }
        let count = running.len();
        let mut values = vec![Value::Null; count];
        while let Some(joined) = running.next().await {
            let (index, outcome) = match joined {
                Ok(value) => value,
                Err(error) => return Err(ScriptFailure::ordinary(error.to_string())),
            };
            match outcome {
                Ok(value) => values[index] = value,
                Err(error) if is_fatal_workflow_error(&error) => return Err(error),
                Err(_) => values[index] = Value::Null,
            }
        }
        Ok(values)
    }

    /// The `pipeline(items, ...stages)` hook: per-item stage chains with no
    /// cross-stage barrier. All stage invocations are supplied by the script
    /// integration as typed Rust futures.
    pub async fn pipeline<S, Fut>(
        &self,
        items: Vec<Value>,
        stages: Vec<S>,
    ) -> Result<Vec<Value>, ScriptFailure>
    where
        S: Fn(Value, Value, usize) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Value, ScriptFailure>> + Send + 'static,
    {
        self.assert_item_cap(items.len() as u64, "pipeline()")?;
        if stages.is_empty() {
            return Err(WorkflowError::new(
                "pipeline() requires at least one stage function",
                WorkflowErrorCode::InvalidArgument,
            )
            .into());
        }
        let stages = Arc::new(stages);
        let mut running = FuturesUnordered::new();
        for (index, item) in items.into_iter().enumerate() {
            let stages = Arc::clone(&stages);
            running.push(tokio::spawn(async move {
                let original = item.clone();
                let mut value = item;
                let outcome: Result<Value, ScriptFailure> = async {
                    for stage in stages.iter() {
                        value = stage(value, original.clone(), index).await?;
                    }
                    Ok(value)
                }
                .await;
                (index, outcome)
            }));
        }
        let count = running.len();
        let mut values = vec![Value::Null; count];
        while let Some(joined) = running.next().await {
            let (index, outcome) = match joined {
                Ok(value) => value,
                Err(error) => return Err(ScriptFailure::ordinary(error.to_string())),
            };
            match outcome {
                Ok(value) => values[index] = value,
                Err(error) if is_fatal_workflow_error(&error) => return Err(error),
                Err(_) => values[index] = Value::Null,
            }
        }
        Ok(values)
    }

    pub fn assert_item_cap(&self, length: u64, hook: &str) -> Result<(), ScriptFailure> {
        if length > self.limits.max_items_per_call {
            return Err(WorkflowError::new(
                format!(
                    "{hook} received {length} items — over the per-call cap ({}); split the work or raise maxItemsPerCall in the engine config",
                    self.limits.max_items_per_call
                ),
                WorkflowErrorCode::ItemCap,
            )
            .into());
        }
        Ok(())
    }

    /// The `phase(title)` hook.
    pub fn phase(&self, title: &str) -> Result<(), WorkflowError> {
        if title.is_empty() {
            return Err(WorkflowError::new(
                "phase() requires a non-empty title string",
                WorkflowErrorCode::InvalidArgument,
            ));
        }
        self.state
            .lock()
            .expect("workflow execution state poisoned")
            .current_phase = Some(title.to_owned());
        self.observer.phase(title);
        Ok(())
    }

    /// The `log(message)` hook. The string type is static in Rust; the script
    /// integration must reject non-strings with the same message before call.
    pub fn log(&self, message: &str) {
        self.observer.log(message);
    }
}

/// Future adapter for embedding one Rust closure as a workflow script; useful
/// for tests and for native execution-engine integrations.
pub struct ClosureScript<F> {
    run: F,
}

impl<F> ClosureScript<F> {
    pub fn new(run: F) -> Self {
        Self { run }
    }
}

#[async_trait]
impl<F, Fut> WorkflowScript for ClosureScript<F>
where
    F: FnOnce(WorkflowExecution) -> Fut + Send + 'static,
    Fut: Future<Output = Result<Option<Value>, ScriptFailure>> + Send + 'static,
{
    async fn run(
        self: Box<Self>,
        execution: WorkflowExecution,
    ) -> Result<Option<Value>, ScriptFailure> {
        (self.run)(execution).await
    }
}

#[cfg(test)]
mod tests {
    use super::serde_json::{Value, json};
    use super::{
        ChildHandle, ChildPort, ClosureScript, ExecutionObserver, NoopExecutionObserver,
        WorkflowExecution,
    };
    use crate::units::u038c::types::{
        ChildResult, ChildStartRequest, ScriptFailure, WorkerLimits, WorkflowAgentEndInfo,
        WorkflowAgentInfo, WorkflowErrorCode, WorkflowMeta, WorkflowStopReason,
    };
    use dsh_prelude::async_trait;
    use dsh_prelude::tokio;
    use std::sync::{Arc, Mutex};

    struct Observer {
        starts: Mutex<Vec<WorkflowAgentInfo>>,
        ends: Mutex<Vec<WorkflowAgentEndInfo>>,
    }

    impl ExecutionObserver for Observer {
        fn phase(&self, _title: &str) {}
        fn log(&self, _message: &str) {}
        fn agent_start(&self, info: &WorkflowAgentInfo) {
            self.starts.lock().expect("starts").push(info.clone());
        }
        fn agent_end(&self, info: &WorkflowAgentEndInfo) {
            self.ends.lock().expect("ends").push(info.clone());
        }
    }

    struct Children;

    #[async_trait]
    impl ChildPort for Children {
        async fn start_agent(&self, request: ChildStartRequest) -> Result<ChildHandle, String> {
            let result = ChildResult {
                output: vec![
                    json!({"type":"text","text":"answer"}),
                    json!({"type":"reasoning","text":"hidden"}),
                ],
                structured: request.schema.as_ref().map(|_| json!({"ok": true})),
                stop_reason: "completed".to_owned(),
            };
            Ok(ChildHandle::new(
                format!("child-{}", request.prompt),
                async move { Ok(result) },
                || Box::pin(async { Ok(()) }),
            ))
        }
    }

    fn execution(observer: Arc<dyn ExecutionObserver>) -> WorkflowExecution {
        WorkflowExecution::new(
            &WorkflowMeta {
                name: "test".to_owned(),
                description: "test".to_owned(),
                when_to_use: None,
                phases: None,
            },
            WorkerLimits {
                max_concurrent_agents: 1,
                max_total_agents: 2,
                max_items_per_call: 4,
                sync_timeout_ms: 10,
            },
            observer,
            Arc::new(Children),
        )
    }

    #[test]
    fn default_label_uses_first_line_and_truncates() {
        assert_eq!(super::default_label("short\nsecond"), "short");
        assert_eq!(
            super::default_label(&"x".repeat(70)),
            format!("{}…", "x".repeat(47))
        );
    }

    #[tokio::test]
    async fn agent_returns_text_and_pairs_lifecycle() {
        let observer = Arc::new(Observer {
            starts: Mutex::new(Vec::new()),
            ends: Mutex::new(Vec::new()),
        });
        let execution = execution(observer.clone());
        let value = execution
            .agent("work", None)
            .await
            .expect("agent completes");
        assert_eq!(value, Value::String("answer".to_owned()));
        assert_eq!(observer.starts.lock().expect("starts").len(), 1);
        assert_eq!(observer.ends.lock().expect("ends").len(), 1);
    }

    #[tokio::test]
    async fn agent_cap_is_fatal_and_drive_carries_code() {
        let execution = execution(Arc::new(NoopExecutionObserver));
        execution.agent("one", None).await.expect("first");
        execution.agent("two", None).await.expect("second");
        let error = execution.agent("three", None).await.expect_err("cap");
        match error {
            ScriptFailure::Workflow(error) => assert_eq!(error.code, WorkflowErrorCode::AgentCap),
            ScriptFailure::Ordinary(error) => panic!("ordinary failure: {error}"),
        }
    }

    #[tokio::test]
    async fn script_drive_materializes_completion() {
        let execution = execution(Arc::new(NoopExecutionObserver));
        let result = execution
            .drive(Box::new(ClosureScript::new(|_execution| async {
                Ok(Some(json!({"ok": true})))
            })))
            .await;
        assert_eq!(result.stop_reason, WorkflowStopReason::Completed);
        assert_eq!(result.value, json!({"ok": true}));
    }

    #[test]
    fn agent_option_validation_uses_exact_taxonomy() {
        let execution = execution(Arc::new(NoopExecutionObserver));
        for (options, fragment) in [
            (json!(null), "agent() options must be an object"),
            (
                json!({"isolation":"worktree"}),
                "option \"isolation\" is deferred",
            ),
            (
                json!({"unexpected":true}),
                "option \"unexpected\" is not recognized",
            ),
            (json!({"label":7}), "option \"label\" must be a string"),
        ] {
            let error = execution
                .read_agent_options(Some(&options))
                .expect_err("invalid options reject");
            assert!(
                error.render().contains(fragment),
                "{} missing {fragment}",
                error.render()
            );
        }
        let error = execution
            .read_agent_options(Some(&json!({"schema":{"type":"array"}})))
            .expect_err("non-object schema rejects");
        match error {
            ScriptFailure::Workflow(error) => {
                assert_eq!(error.code, WorkflowErrorCode::UnsupportedSchema)
            }
            ScriptFailure::Ordinary(error) => panic!("ordinary failure: {error}"),
        }
    }

    #[tokio::test]
    async fn combinators_null_ordinary_failures_and_propagate_fatal_errors() {
        use crate::units::u038c::types::WorkflowError;
        use dsh_prelude::futures::FutureExt;
        use dsh_prelude::futures::future::BoxFuture;

        let execution = execution(Arc::new(NoopExecutionObserver));
        let ordinary: Vec<BoxFuture<'static, Result<Value, ScriptFailure>>> = vec![
            async { Ok(json!("kept")) }.boxed(),
            async { Err(ScriptFailure::ordinary("ordinary")) }.boxed(),
        ];
        assert_eq!(
            execution.parallel(ordinary).await.expect("parallel"),
            vec![json!("kept"), Value::Null]
        );

        let fatal: Vec<BoxFuture<'static, Result<Value, ScriptFailure>>> = vec![
            async { Err(WorkflowError::new("fatal", WorkflowErrorCode::AgentCap).into()) }.boxed(),
        ];
        let error = execution.parallel(fatal).await.expect_err("fatal escapes");
        match error {
            ScriptFailure::Workflow(error) => assert_eq!(error.code, WorkflowErrorCode::AgentCap),
            ScriptFailure::Ordinary(error) => panic!("ordinary failure: {error}"),
        }

        let stage = |value: Value, _item: Value, index: usize| async move {
            if index == 1 {
                Err(ScriptFailure::ordinary("stage failed"))
            } else {
                Ok(value)
            }
        };
        let pipelined = execution
            .pipeline(vec![json!(1), json!(2)], vec![stage, stage])
            .await
            .expect("pipeline");
        assert_eq!(pipelined, vec![json!(1), Value::Null]);
    }
}
