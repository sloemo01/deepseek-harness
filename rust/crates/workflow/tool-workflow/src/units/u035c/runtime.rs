//! Workflow-tool execution lifecycle behind narrow engine, job, agent, and
//! cancellation facades.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;
use dsh_prelude::serde_json::{Map, Value};
use dsh_prelude::tokio::{self, sync::watch};

use crate::units::u035c::contracts::{
    JOB_KIND_WORKFLOW, WorkflowToolOutput, job_outcome_of, stop_reason_error,
};
use crate::units::u035c::record::{
    WorkflowJobHandle, WorkflowLogger, WorkflowRecordMirror, WorkflowRecorder, WorkflowSessionSink,
};
use crate::units::u035c::types::{
    JobId, JobOutcome, JobToolCall, ResolvedConfig, SessionId, ToolCallId, WorkflowCallArgs,
    WorkflowMeta, WorkflowRunId, WorkflowToolError,
};

/// Cancellation sender half of a tool-step signal.
pub struct AbortController {
    sender: watch::Sender<bool>,
}

impl AbortController {
    /// Create a controller/signal pair.
    pub fn new() -> (Self, AbortSignal) {
        let (sender, receiver) = watch::channel(false);
        (
            Self { sender },
            AbortSignal {
                receiver,
                aborted: Arc::new(Mutex::new(false)),
            },
        )
    }

    /// Abort the signal. Repeated aborts are harmless, matching AbortSignal.
    pub fn abort(&self) {
        let _ = self.sender.send(true);
    }
}

/// Cloneable cancellation signal observed by the workflow tool and engine.
pub struct AbortSignal {
    receiver: watch::Receiver<bool>,
    /// `watch::Receiver::has_changed` requires a mutable receiver and is
    /// version-sensitive; this cache gives an exact synchronous `aborted` read
    /// after `wait` observes a change and is refreshed by `is_aborted`.
    aborted: Arc<Mutex<bool>>,
}

impl Clone for AbortSignal {
    fn clone(&self) -> Self {
        Self {
            receiver: self.receiver.clone(),
            aborted: Arc::clone(&self.aborted),
        }
    }
}

impl AbortSignal {
    /// Whether cancellation has been requested.
    pub fn is_aborted(&self) -> bool {
        if *self.receiver.borrow() {
            *self.aborted.lock().expect("abort state poisoned") = true;
        }
        *self.aborted.lock().expect("abort state poisoned")
    }

    /// Wait until cancellation is requested.
    pub async fn wait(&mut self) {
        if self.is_aborted() {
            return;
        }
        loop {
            if self.receiver.changed().await.is_err() {
                return;
            }
            if *self.receiver.borrow() {
                *self.aborted.lock().expect("abort state poisoned") = true;
                return;
            }
        }
    }
}

/// The calling-agent surface the workflow tool needs: identity for ownership
/// and the Session sink for durable top-level records.
pub trait WorkflowParentAgent: Send + Sync {
    /// Owning Session/Agent id used as the job owner.
    fn id(&self) -> SessionId;
    /// Session sink used for durable workflow records.
    fn session(&self) -> Arc<dyn WorkflowSessionSink>;
}

/// Request passed to the workflow engine.
pub struct WorkflowStartRequest {
    /// Plain JavaScript body.
    pub script: String,
    /// Validated workflow identity.
    pub meta: WorkflowMeta,
    /// Optional object exposed as the script's `args` global.
    pub args: Option<Map<String, Value>>,
    /// Calling parent agent.
    pub parent: Arc<dyn WorkflowParentAgent>,
    /// Tool-step cancellation signal. Background runs intentionally omit it:
    /// job cancellation owns the run.
    pub signal: Option<AbortSignal>,
}

/// Live workflow run facade.
#[async_trait]
pub trait WorkflowRunFacade: Send + Sync {
    /// Engine-issued stable run id.
    fn id(&self) -> WorkflowRunId;
    /// Validated meta block.
    fn meta(&self) -> WorkflowMeta;
    /// Resolve after the run settles. By workflow contract this never
    /// rejects; non-completed outcomes are carried in `WorkflowResult`.
    async fn result(&self) -> crate::units::u035c::types::WorkflowResult;
    /// Request termination. Must be synchronous and idempotent.
    fn cancel(&self, reason: Option<&str>);
    /// Release live resources and reach quiescence.
    async fn dispose(&self) -> Result<(), String>;
}

/// Workflow engine seam consumed by the tool.
pub trait WorkflowEngineFacade: Send + Sync {
    /// Start a run synchronously. Meta/body validation failures return before
    /// a run exists, exactly like the TypeScript synchronous throw.
    fn start(
        &self,
        request: WorkflowStartRequest,
    ) -> Result<Arc<dyn WorkflowRunFacade>, WorkflowToolError>;
}

/// Static job registration facts.
pub struct WorkflowJobSpec {
    /// Producer kind; the workflow tool registers `workflow`.
    pub kind: String,
    /// One-line model-facing label.
    pub label: String,
    /// Owning Session.
    pub owner: SessionId,
    /// Creating tool invocation.
    pub tool_call: JobToolCall,
}

/// Hooks through which the job registry controls and observes producer work.
/// The registry must drive `done`; like the TypeScript promise it represents,
/// settlement is the producer's settlement after resource release.
pub struct WorkflowJobWorker {
    /// Termination hook. The optional reason is forwarded verbatim when present.
    pub cancel: Box<dyn Fn(Option<String>) + Send + Sync>,
    /// Terminal outcome future. It must not fail; disposal failures are
    /// contained by the workflow producer and logged.
    pub done: Pin<Box<dyn Future<Output = JobOutcome> + Send>>,
}

/// Owned-job registry seam. Implementations invoke `starter` synchronously;
/// when it returns an error, no job remains registered.
pub trait WorkflowJobRegistry: Send + Sync {
    /// Register one job and synchronously start its producer.
    fn start(
        &self,
        spec: WorkflowJobSpec,
        starter: &mut dyn FnMut(
            Arc<dyn WorkflowJobHandle>,
        ) -> Result<WorkflowJobWorker, WorkflowToolError>,
    ) -> Result<JobId, WorkflowToolError>;
}

/// Execution facts supplied by the tool runtime.
pub struct WorkflowExecutionContext {
    /// Calling agent. Absence means a non-agent caller invoked the tool.
    pub agent: Option<Arc<dyn WorkflowParentAgent>>,
    /// Caller cancellation signal.
    pub signal: AbortSignal,
    /// Whether this is a nested transport execution (`exec.parent` existed).
    pub nested_transport: bool,
    /// Exact invocation id.
    pub call_id: ToolCallId,
    /// Root model-requested invocation.
    pub root_call_id: ToolCallId,
}

/// Execute the complete model-facing tool body: foreground and background
/// branches, missing-context failures, run lifecycle, cancellation bridge,
/// durable records, and job registration.
pub async fn execute_workflow_tool(
    engine: &dyn WorkflowEngineFacade,
    jobs: Option<&dyn WorkflowJobRegistry>,
    recorder: &WorkflowRecorder,
    mirror: &WorkflowRecordMirror,
    logger: Arc<dyn WorkflowLogger>,
    config: &ResolvedConfig,
    args: &WorkflowCallArgs,
    exec: &WorkflowExecutionContext,
) -> Result<WorkflowToolOutput, WorkflowToolError> {
    // The TypeScript tool runtime performs this check before invoking the
    // body. Keeping it here makes this facade externally equivalent when used
    // without that runtime.
    if exec.signal.is_aborted() {
        return Err(WorkflowToolError::Aborted {
            before_dispatch: true,
        });
    }
    let parent = exec
        .agent
        .clone()
        .ok_or_else(|| WorkflowToolError::ContextUnavailable {
            message: "workflow tool requires a calling agent (exec.agent was undefined)"
                .to_string(),
        })?;

    if args.run_in_background == Some(true) {
        if !config.enable_run_in_background {
            return Err(WorkflowToolError::InvalidArgs {
                violations: vec!["run_in_background is disabled for this tool".to_string()],
            });
        }
        let jobs = jobs.ok_or_else(|| WorkflowToolError::ContextUnavailable {
            message: "background jobs unavailable: load @deepseek-ai/dsh-jobs and @deepseek-ai/dsh-tool-jobs"
                .to_string(),
        })?;
        start_background_run(
            engine,
            jobs,
            recorder,
            mirror,
            logger,
            config.max_result_chars,
            args,
            parent,
            JobToolCall {
                call_id: exec.call_id.clone(),
                root_call_id: exec.root_call_id.clone(),
            },
            !exec.nested_transport,
        )
    } else {
        execute_foreground_run(
            engine,
            recorder,
            args,
            parent,
            exec.signal.clone(),
            !exec.nested_transport,
        )
        .await
    }
}

/// Execute one foreground workflow run. The run is always disposed before the
/// outcome is returned, and durable `run-end` is written only after disposal
/// reaches quiescence.
pub async fn execute_foreground_run(
    engine: &dyn WorkflowEngineFacade,
    recorder: &WorkflowRecorder,
    args: &WorkflowCallArgs,
    parent: Arc<dyn WorkflowParentAgent>,
    signal: AbortSignal,
    records_run: bool,
) -> Result<WorkflowToolOutput, WorkflowToolError> {
    let run = engine.start(WorkflowStartRequest {
        script: args.script.clone(),
        meta: args.meta.clone(),
        args: args.args.clone(),
        parent: Arc::clone(&parent),
        signal: Some(signal.clone()),
    })?;

    if records_run {
        recorder.start(parent.session(), run.id(), &run.meta().name);
    }

    // Bridge the tool's abort signal to the run even if an engine
    // implementation ignores the signal passed in its start request.
    let bridge_run = Arc::clone(&run);
    let mut bridge_signal = signal.clone();
    let abort_bridge = tokio::spawn(async move {
        bridge_signal.wait().await;
        bridge_run.cancel(Some("parent step aborted"));
    });

    let result = run.result().await;
    abort_bridge.abort();

    let dispose_result = run.dispose().await;
    if records_run {
        if dispose_result.is_ok() {
            recorder.finish(&run.id(), result.stop_reason);
        } else {
            recorder.abandon(&run.id());
        }
    }
    if let Err(message) = dispose_result {
        return Err(WorkflowToolError::External { message });
    }

    if let Some(error) = stop_reason_error(&result) {
        if signal.is_aborted() {
            return Err(WorkflowToolError::Aborted {
                before_dispatch: false,
            });
        }
        return Err(WorkflowToolError::Workflow(error));
    }

    // In the composed TypeScript runtime a successful body outcome is still
    // replaced by the canonical abort result when the caller cancelled while
    // the body was in flight.
    if signal.is_aborted() {
        return Err(WorkflowToolError::Aborted {
            before_dispatch: false,
        });
    }

    Ok(WorkflowToolOutput::Foreground {
        run_id: run.id(),
        agents_started: result.agents_started,
        result: result.value,
    })
}

/// Register a background run as an owned job. The engine run starts inside
/// the job starter, carries no tool-step signal, and its settlement is mapped
/// onto the job outcome after disposal and mirror/recorder shutdown.
#[allow(clippy::too_many_arguments)]
pub fn start_background_run(
    engine: &dyn WorkflowEngineFacade,
    jobs: &dyn WorkflowJobRegistry,
    recorder: &WorkflowRecorder,
    mirror: &WorkflowRecordMirror,
    logger: Arc<dyn WorkflowLogger>,
    max_result_chars: usize,
    args: &WorkflowCallArgs,
    parent: Arc<dyn WorkflowParentAgent>,
    tool_call: JobToolCall,
    records_run: bool,
) -> Result<WorkflowToolOutput, WorkflowToolError> {
    let started_run_id = Arc::new(Mutex::new(None::<WorkflowRunId>));
    let capture_run_id = Arc::clone(&started_run_id);
    let mirror_for_starter = mirror.clone();
    let recorder_for_starter = recorder.clone();
    let session = parent.session();
    let workflow_name = args.meta.name.clone();
    let script = args.script.clone();
    let meta = args.meta.clone();
    let workflow_args = args.args.clone();
    let owner = parent.id();

    let mut starter = move |job: Arc<dyn WorkflowJobHandle>| {
        let run = engine.start(WorkflowStartRequest {
            script: script.clone(),
            meta: meta.clone(),
            args: workflow_args.clone(),
            parent: Arc::clone(&parent),
            signal: None,
        })?;
        let run_id = run.id();
        *capture_run_id
            .lock()
            .expect("background run id capture poisoned") = Some(run_id.clone());

        mirror_for_starter.start(run_id.clone(), job);
        if records_run {
            recorder_for_starter.start(Arc::clone(&session), run_id.clone(), &run.meta().name);
        }

        let done_run = Arc::clone(&run);
        let done_mirror = mirror_for_starter.clone();
        let done_recorder = recorder_for_starter.clone();
        let done_logger = Arc::clone(&logger);
        let done_name = workflow_name.clone();
        let done_run_id = run_id.clone();
        let done = Box::pin(async move {
            let result = done_run.result().await;
            if let Err(error) = done_run.dispose().await {
                // `done` must not reject; a failed disposal still has a settled
                // result to report.
                done_logger.warn(&format!(
                    "background workflow run {} dispose failed: {}",
                    done_run.id(),
                    error
                ));
            }
            done_mirror.stop(&done_run_id);
            if records_run {
                done_recorder.finish(&done_run_id, result.stop_reason);
                done_recorder.abandon(&done_run_id);
            }
            job_outcome_of(&result, &done_name, max_result_chars)
        });

        let cancel_run = Arc::clone(&run);
        Ok(WorkflowJobWorker {
            cancel: Box::new(move |reason: Option<String>| {
                let reason = reason.unwrap_or_else(|| "background workflow job killed".to_string());
                cancel_run.cancel(Some(&reason));
            }),
            done,
        })
    };

    let job_id = jobs.start(
        WorkflowJobSpec {
            kind: JOB_KIND_WORKFLOW.to_string(),
            label: args.meta.name.clone(),
            owner,
            tool_call,
        },
        &mut starter,
    )?;
    let run_id = started_run_id
        .lock()
        .expect("background run id capture poisoned")
        .clone()
        .ok_or_else(|| WorkflowToolError::External {
            message: "job registry did not start the workflow run".to_string(),
        })?;
    Ok(WorkflowToolOutput::Background { job_id, run_id })
}
