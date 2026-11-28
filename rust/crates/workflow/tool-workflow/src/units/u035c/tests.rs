//! Behavioral parity tests ported from the TypeScript package suite.

use std::future::Future;
use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;
use dsh_prelude::serde_json::{Map, Value, json};
use dsh_prelude::tokio::sync::oneshot;

use super::*;

fn run_async<F>(future: F) -> F::Output
where
    F: Future,
{
    dsh_prelude::tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("test runtime")
        .block_on(future)
}

fn meta() -> WorkflowMeta {
    WorkflowMeta {
        name: "audit".to_string(),
        description: "d".to_string(),
        when_to_use: None,
        phases: None,
    }
}

fn call_args() -> WorkflowCallArgs {
    WorkflowCallArgs {
        script: "return 1".to_string(),
        meta: meta(),
        args: None,
        run_in_background: None,
    }
}

fn result(value: Value, stop_reason: WorkflowStopReason, agents_started: u64) -> WorkflowResult {
    WorkflowResult {
        value,
        stop_reason,
        error: None,
        error_code: None,
        agents_started,
    }
}

struct TestLogger {
    warnings: Mutex<Vec<String>>,
}

impl TestLogger {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            warnings: Mutex::new(Vec::new()),
        })
    }
}

impl WorkflowLogger for TestLogger {
    fn warn(&self, message: &str) {
        self.warnings
            .lock()
            .expect("logger poisoned")
            .push(message.to_string());
    }
}

struct TestSession {
    events: Mutex<Vec<(String, Value)>>,
    failing_type: Mutex<Option<String>>,
}

impl TestSession {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            events: Mutex::new(Vec::new()),
            failing_type: Mutex::new(None),
        })
    }

    fn snapshot(&self) -> Vec<(String, Value)> {
        self.events.lock().expect("session poisoned").clone()
    }
}

impl WorkflowSessionSink for TestSession {
    fn append_workflow_record(&self, event_type: &str, data: Value) -> Result<(), String> {
        if self
            .failing_type
            .lock()
            .expect("session failure poisoned")
            .as_deref()
            == Some(event_type)
        {
            return Err(format!("injected {event_type} failure"));
        }
        self.events
            .lock()
            .expect("session poisoned")
            .push((event_type.to_string(), data));
        Ok(())
    }
}

struct TestParent {
    id: SessionId,
    session: Arc<TestSession>,
}

impl TestParent {
    fn new() -> (Arc<Self>, Arc<TestSession>) {
        let session = TestSession::new();
        (
            Arc::new(Self {
                id: SessionId::from("caller"),
                session: Arc::clone(&session),
            }),
            session,
        )
    }
}

impl WorkflowParentAgent for TestParent {
    fn id(&self) -> SessionId {
        self.id.clone()
    }

    fn session(&self) -> Arc<dyn WorkflowSessionSink> {
        Arc::clone(&self.session) as Arc<dyn WorkflowSessionSink>
    }
}

struct StartSummary {
    script: String,
    meta: WorkflowMeta,
    args: Option<Map<String, Value>>,
    parent: SessionId,
    signal_present: bool,
}

struct FakeRun {
    id: WorkflowRunId,
    meta: WorkflowMeta,
    sender: Mutex<Option<oneshot::Sender<WorkflowResult>>>,
    receiver: Mutex<Option<oneshot::Receiver<WorkflowResult>>>,
    cancels: Mutex<Vec<String>>,
    disposed: Mutex<usize>,
    dispose_error: Mutex<Option<String>>,
    dispose_barrier: Mutex<Option<oneshot::Receiver<()>>>,
}

impl FakeRun {
    fn new(id: usize, meta: WorkflowMeta) -> Arc<Self> {
        let (sender, receiver) = oneshot::channel();
        Arc::new(Self {
            id: WorkflowRunId::from(format!("run-{id}")),
            meta,
            sender: Mutex::new(Some(sender)),
            receiver: Mutex::new(Some(receiver)),
            cancels: Mutex::new(Vec::new()),
            disposed: Mutex::new(0),
            dispose_error: Mutex::new(None),
            dispose_barrier: Mutex::new(None),
        })
    }

    fn settle(&self, result: WorkflowResult) {
        if let Some(sender) = self.sender.lock().expect("run sender poisoned").take() {
            let _ = sender.send(result);
        }
    }

    fn install_dispose_barrier(&self) -> oneshot::Sender<()> {
        let (sender, receiver) = oneshot::channel();
        *self
            .dispose_barrier
            .lock()
            .expect("dispose barrier poisoned") = Some(receiver);
        sender
    }
}

#[async_trait]
impl WorkflowRunFacade for FakeRun {
    fn id(&self) -> WorkflowRunId {
        self.id.clone()
    }

    fn meta(&self) -> WorkflowMeta {
        self.meta.clone()
    }

    async fn result(&self) -> WorkflowResult {
        let receiver = self
            .receiver
            .lock()
            .expect("run receiver poisoned")
            .take()
            .expect("workflow result awaited once");
        receiver
            .await
            .expect("workflow sender lives until settlement")
    }

    fn cancel(&self, reason: Option<&str>) {
        self.cancels
            .lock()
            .expect("cancels poisoned")
            .push(reason.unwrap_or("cancelled").to_string());
        self.settle(WorkflowResult {
            value: Value::Null,
            stop_reason: WorkflowStopReason::Cancelled,
            error: reason.map(str::to_string),
            error_code: None,
            agents_started: 0,
        });
    }

    async fn dispose(&self) -> Result<(), String> {
        *self.disposed.lock().expect("disposed poisoned") += 1;
        let barrier = self
            .dispose_barrier
            .lock()
            .expect("dispose barrier poisoned")
            .take();
        if let Some(barrier) = barrier {
            let _ = barrier.await;
        }
        match self
            .dispose_error
            .lock()
            .expect("dispose error poisoned")
            .clone()
        {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

struct FakeEngine {
    requests: Mutex<Vec<StartSummary>>,
    runs: Mutex<Vec<Arc<FakeRun>>>,
    start_error: Mutex<Option<String>>,
}

impl FakeEngine {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            requests: Mutex::new(Vec::new()),
            runs: Mutex::new(Vec::new()),
            start_error: Mutex::new(None),
        })
    }

    fn run(&self, index: usize) -> Arc<FakeRun> {
        Arc::clone(&self.runs.lock().expect("runs poisoned")[index])
    }

    async fn wait_for_requests(&self, count: usize) {
        loop {
            if self.requests.lock().expect("requests poisoned").len() >= count {
                return;
            }
            dsh_prelude::tokio::task::yield_now().await;
        }
    }
}

impl WorkflowEngineFacade for FakeEngine {
    fn start(
        &self,
        request: WorkflowStartRequest,
    ) -> Result<Arc<dyn WorkflowRunFacade>, WorkflowToolError> {
        if let Some(error) = self
            .start_error
            .lock()
            .expect("start error poisoned")
            .clone()
        {
            return Err(WorkflowToolError::External { message: error });
        }
        let id = self.runs.lock().expect("runs poisoned").len() + 1;
        self.requests
            .lock()
            .expect("requests poisoned")
            .push(StartSummary {
                script: request.script.clone(),
                meta: request.meta.clone(),
                args: request.args.clone(),
                parent: request.parent.id(),
                signal_present: request.signal.is_some(),
            });
        let run = FakeRun::new(id, request.meta);
        self.runs
            .lock()
            .expect("runs poisoned")
            .push(Arc::clone(&run));
        Ok(run)
    }
}

struct FakeJob {
    chunks: Mutex<Vec<(String, JobChannel)>>,
    progress: Mutex<Vec<String>>,
}

impl FakeJob {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            chunks: Mutex::new(Vec::new()),
            progress: Mutex::new(Vec::new()),
        })
    }

    fn retained(&self) -> String {
        self.chunks
            .lock()
            .expect("job chunks poisoned")
            .iter()
            .map(|(text, _)| text.as_str())
            .collect()
    }
}

impl WorkflowJobHandle for FakeJob {
    fn append(&self, text: &str, channel: JobChannel) {
        self.chunks
            .lock()
            .expect("job chunks poisoned")
            .push((text.to_string(), channel));
    }

    fn update_progress(&self, line: &str) {
        self.progress
            .lock()
            .expect("job progress poisoned")
            .push(line.to_string());
    }
}

struct FakeJobs {
    handle: Arc<FakeJob>,
    cancel: Mutex<Option<Box<dyn Fn(Option<String>) + Send + Sync>>>,
    outcome: Arc<Mutex<Option<JobOutcome>>>,
    specs: Mutex<Vec<(String, String, SessionId)>>,
}

impl FakeJobs {
    fn new() -> (Arc<Self>, Arc<FakeJob>, Arc<Mutex<Option<JobOutcome>>>) {
        let handle = FakeJob::new();
        let outcome = Arc::new(Mutex::new(None));
        (
            Arc::new(Self {
                handle: Arc::clone(&handle),
                cancel: Mutex::new(None),
                outcome: Arc::clone(&outcome),
                specs: Mutex::new(Vec::new()),
            }),
            handle,
            outcome,
        )
    }

    fn kill(&self, reason: Option<String>) {
        if let Some(cancel) = self.cancel.lock().expect("job cancel poisoned").as_ref() {
            cancel(reason);
        }
    }
}

impl WorkflowJobRegistry for FakeJobs {
    fn start(
        &self,
        spec: WorkflowJobSpec,
        starter: &mut dyn FnMut(
            Arc<dyn WorkflowJobHandle>,
        ) -> Result<WorkflowJobWorker, WorkflowToolError>,
    ) -> Result<JobId, WorkflowToolError> {
        self.specs
            .lock()
            .expect("job specs poisoned")
            .push((spec.kind, spec.label, spec.owner));
        let worker = starter(Arc::clone(&self.handle) as Arc<dyn WorkflowJobHandle>)?;
        *self.cancel.lock().expect("job cancel poisoned") = Some(worker.cancel);
        let outcome = Arc::clone(&self.outcome);
        dsh_prelude::tokio::spawn(async move {
            *outcome.lock().expect("job outcome poisoned") = Some(worker.done.await);
        });
        Ok(JobId::from("job-1"))
    }
}

#[derive(Default)]
struct FakeBus {
    phase: Mutex<Vec<WorkflowPhaseListener>>,
    log: Mutex<Vec<WorkflowLogListener>>,
    agent_start: Mutex<Vec<WorkflowAgentStartListener>>,
    agent_end: Mutex<Vec<WorkflowAgentEndListener>>,
}

impl FakeBus {
    fn info(&self, run_id: &WorkflowRunId) -> WorkflowRunInfo {
        WorkflowRunInfo {
            id: run_id.clone(),
            meta: meta(),
        }
    }

    fn emit_phase(&self, run_id: &WorkflowRunId, title: &str) {
        let info = self.info(run_id);
        for listener in self.phase.lock().expect("phase listeners poisoned").iter() {
            listener(&info, title);
        }
    }

    fn emit_log(&self, run_id: &WorkflowRunId, message: &str) {
        let info = self.info(run_id);
        for listener in self.log.lock().expect("log listeners poisoned").iter() {
            listener(&info, message);
        }
    }

    fn emit_agent_start(&self, run_id: &WorkflowRunId, agent: &WorkflowAgentInfo) {
        let info = self.info(run_id);
        for listener in self
            .agent_start
            .lock()
            .expect("agent-start listeners poisoned")
            .iter()
        {
            listener(&info, agent);
        }
    }

    fn emit_agent_end(&self, run_id: &WorkflowRunId, agent: &WorkflowAgentEndInfo) {
        let info = self.info(run_id);
        for listener in self
            .agent_end
            .lock()
            .expect("agent-end listeners poisoned")
            .iter()
        {
            listener(&info, agent);
        }
    }
}

impl WorkflowEventBus for FakeBus {
    fn on_phase(&self, listener: WorkflowPhaseListener) {
        self.phase
            .lock()
            .expect("phase listeners poisoned")
            .push(listener);
    }

    fn on_log(&self, listener: WorkflowLogListener) {
        self.log
            .lock()
            .expect("log listeners poisoned")
            .push(listener);
    }

    fn on_agent_start(&self, listener: WorkflowAgentStartListener) {
        self.agent_start
            .lock()
            .expect("agent-start listeners poisoned")
            .push(listener);
    }

    fn on_agent_end(&self, listener: WorkflowAgentEndListener) {
        self.agent_end
            .lock()
            .expect("agent-end listeners poisoned")
            .push(listener);
    }
}

fn execution_context(
    parent: Arc<dyn WorkflowParentAgent>,
    signal: AbortSignal,
    nested_transport: bool,
) -> WorkflowExecutionContext {
    WorkflowExecutionContext {
        agent: Some(parent),
        signal,
        nested_transport,
        call_id: ToolCallId::from("call-1"),
        root_call_id: ToolCallId::from("call-1"),
    }
}

fn workflow_result_completed() -> WorkflowResult {
    result(
        json!({ "findings": [1, 2] }),
        WorkflowStopReason::Completed,
        7,
    )
}

#[test]
fn static_contract_is_model_visible_verbatim() {
    assert_eq!(NAME, "tool-workflow");
    assert_eq!(INJECT, ["tools", "workflowEngine", "systemPrompt"]);
    assert!(DESCRIPTION.contains("Run a JavaScript workflow script"));
    assert!(DESCRIPTION.contains("`pipeline(items, ...stages): Promise<any[]>`"));
    assert!(DESCRIPTION.contains("The script has no filesystem, network, timer, or Node.js APIs"));

    let enabled = parameters_schema(true);
    assert!(enabled.get("run_in_background").is_some());
    assert_eq!(
        enabled["script"]["description"],
        Value::String(SCRIPT_DESCRIPTION.to_string())
    );
    let disabled = parameters_schema(false);
    assert!(disabled.get("run_in_background").is_none());

    assert_eq!(
        system_prompt_text("orchestrate"),
        "Use the orchestrate tool ONLY when the user explicitly asks for a workflow or for large multi-agent orchestration: you write a JavaScript script (the tool description documents the exact format) that fans work out across many subagents with phases and structured results. For one or two delegations, prefer plain subagent calls."
    );
    assert_eq!(TOOL_WORKFLOW_SECTION_ORDER, 2600.0);
}

#[test]
fn argument_validation_matches_schema_walk_order() {
    assert_eq!(
        validate_workflow_call_args(&json!({}), true),
        vec![
            "missing required property \"script\"".to_string(),
            "missing required property \"meta\"".to_string(),
        ]
    );
    assert_eq!(
        validate_workflow_call_args(
            &json!({"script": 1, "meta": {"phases": [{"title": 2}]}, "args": []}),
            true,
        ),
        vec![
            "\"script\" must be a string".to_string(),
            "missing required property \"meta.name\"".to_string(),
            "missing required property \"meta.description\"".to_string(),
            "\"meta.phases[0].title\" must be a string".to_string(),
            "\"args\" must be an object".to_string(),
        ]
    );
    let valid = parse_workflow_call_args(
        json!({"script":"return 1","meta":{"name":"audit","description":"d"},"run_in_background":true}),
        true,
    )
    .expect("valid call parses");
    assert_eq!(valid.run_in_background, Some(true));
}

#[test]
fn rendering_matches_completion_truncation_and_output_envelopes() {
    let rendered = render_result("audit", 7, &json!({ "findings": [1, 2] }), 50_000);
    assert!(rendered.starts_with("workflow \"audit\" completed (7 agents).\nReturn value:\n"));
    assert!(rendered.contains("\"findings\": ["));

    let one = render_result("audit", 1, &json!({"blob":"xxxxxxxxxx"}), 10);
    assert!(one.contains("workflow \"audit\" completed (1 agent)."));
    assert!(one.contains("… [truncated:"));

    let args = call_args();
    let output = WorkflowToolOutput::Background {
        job_id: JobId::from("job-1"),
        run_id: WorkflowRunId::from("run-1"),
    };
    assert_eq!(
        render_tool_output(&args, &output, 50_000),
        "workflow \"audit\" started in the background as job job-1. Its return value arrives with the completion notice; check on it with job_output, stop it with job_kill."
    );
    match &render_tool_output_blocks(&args, &output, 50_000)[0] {
        ContentBlock::Text { text } => assert!(text.contains("started in the background")),
    }

    let numbers: Value =
        dsh_prelude::serde_json::from_str("[1.0,1e21,1e-7,0.1,-0.0]").expect("numbers");
    assert_eq!(
        js_json_stringify_pretty(&numbers),
        "[\n  1,\n  1e+21,\n  1e-7,\n  0.1,\n  0\n]"
    );
    let object: Value =
        dsh_prelude::serde_json::from_str(r#"{"10":"ten","2":"two","a":{"x":1},"z":[]}"#)
            .expect("object");
    assert_eq!(
        js_json_stringify_pretty(&object),
        "{\n  \"2\": \"two\",\n  \"10\": \"ten\",\n  \"a\": {\n    \"x\": 1\n  },\n  \"z\": []\n}"
    );
}

#[test]
fn stop_reasons_and_job_outcomes_match_the_source_mapping() {
    let cancelled = WorkflowResult {
        error: Some("user".to_string()),
        ..result(Value::Null, WorkflowStopReason::Cancelled, 0)
    };
    let error = stop_reason_error(&cancelled).expect("cancelled is an error");
    assert_eq!(error.message, "workflow run was cancelled (user)");
    assert_eq!(error.code, "CANCELLED");

    let failed = WorkflowResult {
        error: Some("total agent cap (1)".to_string()),
        error_code: Some("AGENT_CAP".to_string()),
        ..result(Value::Null, WorkflowStopReason::Error, 1)
    };
    let error = stop_reason_error(&failed).expect("failed is an error");
    assert_eq!(error.message, "workflow run failed: total agent cap (1)");
    assert_eq!(error.code, "AGENT_CAP");

    let completed = job_outcome_of(&workflow_result_completed(), "audit", 50_000);
    assert_eq!(completed.status, JobOutcomeStatus::Completed);
    assert_eq!(completed.detail.as_deref(), Some("7 agents"));
    assert!(
        completed
            .result
            .as_deref()
            .expect("completed result")
            .contains("workflow \"audit\" completed (7 agents).")
    );
    assert_eq!(
        job_outcome_of(&cancelled, "audit", 50_000).status,
        JobOutcomeStatus::Killed
    );
    let unknown = job_outcome_of(
        &result(Value::Null, WorkflowStopReason::Error, 0),
        "audit",
        50_000,
    );
    assert_eq!(unknown.detail.as_deref(), Some("unknown error"));
}

#[test]
fn presentation_is_generic_and_replay_safe() {
    let args = call_args();
    let view = present_workflow_call(&args);
    assert_eq!(view.card, "generic");
    assert_eq!(view.title.as_deref(), Some("workflow: audit"));
    assert_eq!(view.raw_input.as_deref(), Some("return 1"));
    assert_eq!(present_workflow_result(&args, &json!({})).card, "generic");
    assert!(present_workflow_call_json(&json!({"not":"the schema"})).is_none());
    assert!(present_workflow_call_json(&json!({"script":"return 1"})).is_none());
    assert!(
        present_workflow_call_json(&json!({
            "script":"return 1",
            "meta":{"name":"audit","description":"d"}
        }))
        .is_some()
    );
}

#[test]
fn record_mirror_streams_exact_lines_as_log_chunks_and_drops_stragglers() {
    let mirror = WorkflowRecordMirror::new();
    let job = FakeJob::new();
    let run_id = WorkflowRunId::from("run-1");
    mirror.start(
        run_id.clone(),
        Arc::clone(&job) as Arc<dyn WorkflowJobHandle>,
    );
    mirror.phase(&run_id, "Scan");
    mirror.log_line(&run_id, "3/10 found");
    mirror.agent_start(
        &run_id,
        &WorkflowAgentInfo {
            seq: 1,
            label: "scan a.ts".to_string(),
            phase: Some("Scan".to_string()),
            child_id: SessionId::from("child-1"),
        },
    );
    mirror.agent_end(
        &run_id,
        &WorkflowAgentEndInfo {
            seq: 1,
            label: "scan a.ts".to_string(),
            phase: Some("Scan".to_string()),
            child_id: SessionId::from("child-1"),
            outcome: WorkflowAgentOutcome::Completed,
        },
    );
    assert_eq!(
        job.retained(),
        "▸ Scan\n3/10 found\nagent #1 scan a.ts started\nagent #1 completed\n"
    );
    assert_eq!(
        job.chunks
            .lock()
            .expect("chunks")
            .iter()
            .map(|(_, channel)| *channel)
            .collect::<Vec<_>>(),
        vec![JobChannel::Log; 4]
    );
    assert_eq!(job.progress.lock().expect("progress").as_slice(), &["Scan"]);
    mirror.stop(&run_id);
    mirror.phase(&run_id, "Late");
    assert!(!job.retained().contains("Late"));
}

#[test]
fn recorder_writes_exact_durable_events_and_contains_append_failure() {
    let logger = TestLogger::new();
    let recorder = WorkflowRecorder::new(Arc::clone(&logger) as Arc<dyn WorkflowLogger>);
    let session = TestSession::new();
    *session.failing_type.lock().expect("failure") = Some("tool-workflow/agent-end".to_string());
    let run_id = WorkflowRunId::from("run-1");
    recorder.start(
        Arc::clone(&session) as Arc<dyn WorkflowSessionSink>,
        run_id.clone(),
        "audit",
    );
    recorder.agent_start(
        &run_id,
        &WorkflowAgentInfo {
            seq: 1,
            label: "member".to_string(),
            phase: Some("".to_string()),
            child_id: SessionId::from("child-1"),
        },
    );
    recorder.agent_end(
        &run_id,
        &WorkflowAgentEndInfo {
            seq: 1,
            label: "member".to_string(),
            phase: None,
            child_id: SessionId::from("child-1"),
            outcome: WorkflowAgentOutcome::Completed,
        },
    );
    recorder.finish(&run_id, WorkflowStopReason::Completed);
    let events = session.snapshot();
    assert_eq!(
        events
            .iter()
            .map(|(event_type, _)| event_type.as_str())
            .collect::<Vec<_>>(),
        vec!["tool-workflow/run-start", "tool-workflow/agent-start"]
    );
    assert_eq!(events[0].1, json!({"runId":"run-1","name":"audit"}));
    assert_eq!(
        events[1].1,
        json!({"runId":"run-1","seq":1,"label":"member","phase":"","childId":"child-1"})
    );
    assert_eq!(logger.warnings.lock().expect("warnings").len(), 1);
    assert!(
        logger.warnings.lock().expect("warnings")[0]
            .contains("tool-workflow/agent-end append failed")
    );
}

#[test]
fn event_bus_factories_wire_the_same_listeners_as_apply() {
    let bus = Arc::new(FakeBus::default());
    let logger = TestLogger::new();
    let recorder =
        create_workflow_recorder(bus.as_ref(), Arc::clone(&logger) as Arc<dyn WorkflowLogger>);
    let mirror = create_workflow_record_mirror(bus.as_ref());
    let session = TestSession::new();
    let job = FakeJob::new();
    let run_id = WorkflowRunId::from("run-1");
    recorder.start(
        Arc::clone(&session) as Arc<dyn WorkflowSessionSink>,
        run_id.clone(),
        "audit",
    );
    mirror.start(
        run_id.clone(),
        Arc::clone(&job) as Arc<dyn WorkflowJobHandle>,
    );
    bus.emit_phase(&run_id, "Scan");
    bus.emit_log(&run_id, "line");
    let agent = WorkflowAgentInfo {
        seq: 1,
        label: "member".to_string(),
        phase: None,
        child_id: SessionId::from("child-1"),
    };
    bus.emit_agent_start(&run_id, &agent);
    let end = WorkflowAgentEndInfo {
        seq: 1,
        label: "member".to_string(),
        phase: None,
        child_id: SessionId::from("child-1"),
        outcome: WorkflowAgentOutcome::Failed,
    };
    bus.emit_agent_end(&run_id, &end);
    assert_eq!(
        job.retained(),
        "▸ Scan\nline\nagent #1 member started\nagent #1 failed\n"
    );
    assert_eq!(
        session
            .snapshot()
            .iter()
            .map(|(event_type, _)| event_type.as_str())
            .collect::<Vec<_>>(),
        vec![
            "tool-workflow/run-start",
            "tool-workflow/agent-start",
            "tool-workflow/agent-end"
        ]
    );
}

#[test]
fn foreground_success_starts_engine_records_and_disposes() {
    run_async(async move {
        let engine = FakeEngine::new();
        let logger = TestLogger::new();
        let recorder = WorkflowRecorder::new(Arc::clone(&logger) as Arc<dyn WorkflowLogger>);
        let (parent, session) = TestParent::new();
        let (_controller, signal) = AbortController::new();
        let mut args = call_args();
        args.args = Some(Map::from_iter([("files".to_string(), json!(["a.ts"]))]));

        let pending = {
            let engine = Arc::clone(&engine);
            let recorder = recorder.clone();
            let parent = Arc::clone(&parent) as Arc<dyn WorkflowParentAgent>;
            let args = args.clone();
            dsh_prelude::tokio::spawn(async move {
                execute_foreground_run(engine.as_ref(), &recorder, &args, parent, signal, true)
                    .await
            })
        };
        engine.wait_for_requests(1).await;
        {
            let requests = engine.requests.lock().expect("requests");
            assert_eq!(requests[0].script, "return 1");
            assert_eq!(requests[0].meta, meta());
            assert_eq!(requests[0].parent, SessionId::from("caller"));
            assert!(requests[0].signal_present);
            assert_eq!(
                requests[0].args.as_ref().expect("args")["files"],
                json!(["a.ts"])
            );
        }
        engine.run(0).settle(workflow_result_completed());
        let output = pending.await.expect("task").expect("foreground success");
        assert_eq!(
            output,
            WorkflowToolOutput::Foreground {
                run_id: WorkflowRunId::from("run-1"),
                agents_started: 7,
                result: json!({ "findings": [1, 2] }),
            }
        );
        assert_eq!(*engine.run(0).disposed.lock().expect("disposed"), 1);
        assert_eq!(
            session
                .snapshot()
                .iter()
                .map(|(event_type, _)| event_type.as_str())
                .collect::<Vec<_>>(),
            vec!["tool-workflow/run-start", "tool-workflow/run-end"]
        );
        assert_eq!(
            session.snapshot()[1].1,
            json!({"runId":"run-1","stopReason":"completed"})
        );
    });
}

#[test]
fn foreground_records_run_end_only_after_dispose_quiescence() {
    run_async(async move {
        let engine = FakeEngine::new();
        let logger = TestLogger::new();
        let recorder = WorkflowRecorder::new(Arc::clone(&logger) as Arc<dyn WorkflowLogger>);
        let (parent, session) = TestParent::new();
        let (_controller, signal) = AbortController::new();
        let args = call_args();
        let pending = {
            let engine = Arc::clone(&engine);
            let recorder = recorder.clone();
            let parent = Arc::clone(&parent) as Arc<dyn WorkflowParentAgent>;
            let args = args.clone();
            dsh_prelude::tokio::spawn(async move {
                execute_foreground_run(engine.as_ref(), &recorder, &args, parent, signal, true)
                    .await
            })
        };
        engine.wait_for_requests(1).await;
        let barrier = engine.run(0).install_dispose_barrier();
        engine
            .run(0)
            .settle(result(Value::Null, WorkflowStopReason::Completed, 0));
        for _ in 0..20 {
            if *engine.run(0).disposed.lock().expect("disposed") == 1 {
                break;
            }
            dsh_prelude::tokio::task::yield_now().await;
        }
        assert_eq!(
            session
                .snapshot()
                .iter()
                .map(|(event_type, _)| event_type.as_str())
                .collect::<Vec<_>>(),
            vec!["tool-workflow/run-start"]
        );
        let _ = barrier.send(());
        pending.await.expect("task").expect("success");
        assert_eq!(
            session
                .snapshot()
                .iter()
                .map(|(event_type, _)| event_type.as_str())
                .collect::<Vec<_>>(),
            vec!["tool-workflow/run-start", "tool-workflow/run-end"]
        );
    });
}

#[test]
fn foreground_abort_bridges_parent_step_aborted_and_wins_over_workflow_error() {
    run_async(async move {
        let engine = FakeEngine::new();
        let logger = TestLogger::new();
        let recorder = WorkflowRecorder::new(Arc::clone(&logger) as Arc<dyn WorkflowLogger>);
        let (parent, _session) = TestParent::new();
        let (controller, signal) = AbortController::new();
        let args = call_args();
        let pending = {
            let engine = Arc::clone(&engine);
            let recorder = recorder.clone();
            let parent = Arc::clone(&parent) as Arc<dyn WorkflowParentAgent>;
            let args = args.clone();
            dsh_prelude::tokio::spawn(async move {
                execute_foreground_run(engine.as_ref(), &recorder, &args, parent, signal, true)
                    .await
            })
        };
        engine.wait_for_requests(1).await;
        controller.abort();
        let error = pending.await.expect("task").expect_err("abort is an error");
        assert_eq!(error.name(), "AbortError");
        assert_eq!(error.code(), Some("ABORTED"));
        assert_eq!(error.message(), "tool call aborted");
        assert_eq!(
            engine.run(0).cancels.lock().expect("cancels").as_slice(),
            &["parent step aborted"]
        );
        assert_eq!(*engine.run(0).disposed.lock().expect("disposed"), 1);
    });
}

#[test]
fn foreground_error_preserves_fatal_code_and_nested_calls_do_not_record() {
    run_async(async move {
        let engine = FakeEngine::new();
        let logger = TestLogger::new();
        let recorder = WorkflowRecorder::new(Arc::clone(&logger) as Arc<dyn WorkflowLogger>);
        let (parent, session) = TestParent::new();
        let (_controller, signal) = AbortController::new();
        let args = call_args();
        let pending = {
            let engine = Arc::clone(&engine);
            let recorder = recorder.clone();
            let parent = Arc::clone(&parent) as Arc<dyn WorkflowParentAgent>;
            let args = args.clone();
            dsh_prelude::tokio::spawn(async move {
                execute_foreground_run(engine.as_ref(), &recorder, &args, parent, signal, false)
                    .await
            })
        };
        engine.wait_for_requests(1).await;
        engine.run(0).settle(WorkflowResult {
            error: Some("total agent cap (1)".to_string()),
            error_code: Some("AGENT_CAP".to_string()),
            ..result(Value::Null, WorkflowStopReason::Error, 1)
        });
        let error = pending.await.expect("task").expect_err("run failed");
        assert_eq!(error.name(), "WorkflowError");
        assert_eq!(error.code(), Some("AGENT_CAP"));
        assert_eq!(error.message(), "workflow run failed: total agent cap (1)");
        assert!(session.snapshot().is_empty());
    });
}

#[test]
fn background_registers_owned_job_without_signal_mirrors_and_settles() {
    run_async(async move {
        let engine = FakeEngine::new();
        let (jobs, job, outcome) = FakeJobs::new();
        let logger = TestLogger::new();
        let recorder = WorkflowRecorder::new(Arc::clone(&logger) as Arc<dyn WorkflowLogger>);
        let mirror = WorkflowRecordMirror::new();
        let (parent, session) = TestParent::new();
        let (_controller, signal) = AbortController::new();
        let mut args = call_args();
        args.run_in_background = Some(true);
        let parent_trait = Arc::clone(&parent) as Arc<dyn WorkflowParentAgent>;
        let exec = execution_context(Arc::clone(&parent_trait), signal, false);
        let output = execute_workflow_tool(
            engine.as_ref(),
            Some(jobs.as_ref()),
            &recorder,
            &mirror,
            Arc::clone(&logger) as Arc<dyn WorkflowLogger>,
            &ResolvedConfig::default(),
            &args,
            &exec,
        )
        .await
        .expect("background accepted");
        assert_eq!(
            output,
            WorkflowToolOutput::Background {
                job_id: JobId::from("job-1"),
                run_id: WorkflowRunId::from("run-1"),
            }
        );
        assert!(!engine.requests.lock().expect("requests")[0].signal_present);
        assert_eq!(
            jobs.specs.lock().expect("specs")[0],
            (
                "workflow".to_string(),
                "audit".to_string(),
                SessionId::from("caller")
            )
        );

        let run_id = WorkflowRunId::from("run-1");
        mirror.phase(&run_id, "Scan");
        mirror.log_line(&run_id, "3/10 found");
        assert_eq!(job.retained(), "▸ Scan\n3/10 found\n");
        assert_eq!(job.progress.lock().expect("progress").as_slice(), &["Scan"]);

        engine.run(0).settle(result(
            json!({"findings":2}),
            WorkflowStopReason::Completed,
            4,
        ));
        for _ in 0..100 {
            if outcome.lock().expect("outcome").is_some() {
                break;
            }
            dsh_prelude::tokio::task::yield_now().await;
        }
        let outcome = outcome
            .lock()
            .expect("outcome")
            .clone()
            .expect("job settled");
        assert_eq!(outcome.status, JobOutcomeStatus::Completed);
        assert_eq!(outcome.detail.as_deref(), Some("4 agents"));
        assert!(
            outcome
                .result
                .as_deref()
                .expect("rendered result")
                .contains("workflow \"audit\" completed (4 agents).")
        );
        assert_eq!(*engine.run(0).disposed.lock().expect("disposed"), 1);
        assert_eq!(
            session
                .snapshot()
                .iter()
                .map(|(event_type, _)| event_type.as_str())
                .collect::<Vec<_>>(),
            vec!["tool-workflow/run-start", "tool-workflow/run-end"]
        );
        mirror.phase(&run_id, "Late");
        assert!(!job.retained().contains("Late"));
    });
}

#[test]
fn background_kill_uses_reason_and_reasonless_default() {
    run_async(async move {
        let engine = FakeEngine::new();
        let (jobs, _job, outcome) = FakeJobs::new();
        let logger = TestLogger::new();
        let recorder = WorkflowRecorder::new(Arc::clone(&logger) as Arc<dyn WorkflowLogger>);
        let mirror = WorkflowRecordMirror::new();
        let (parent, _session) = TestParent::new();
        let (_controller, signal) = AbortController::new();
        let mut args = call_args();
        args.run_in_background = Some(true);
        let parent_trait = Arc::clone(&parent) as Arc<dyn WorkflowParentAgent>;
        let exec = execution_context(parent_trait, signal, false);
        execute_workflow_tool(
            engine.as_ref(),
            Some(jobs.as_ref()),
            &recorder,
            &mirror,
            Arc::clone(&logger) as Arc<dyn WorkflowLogger>,
            &ResolvedConfig::default(),
            &args,
            &exec,
        )
        .await
        .expect("background accepted");
        jobs.kill(Some("operator stop".to_string()));
        assert_eq!(
            engine.run(0).cancels.lock().expect("cancels").as_slice(),
            &["operator stop"]
        );
        for _ in 0..100 {
            if outcome.lock().expect("outcome").is_some() {
                break;
            }
            dsh_prelude::tokio::task::yield_now().await;
        }
        assert_eq!(
            outcome
                .lock()
                .expect("outcome")
                .as_ref()
                .expect("settled")
                .status,
            JobOutcomeStatus::Killed
        );
    });
}

#[test]
fn background_dispose_failure_warns_and_still_settles() {
    run_async(async move {
        let engine = FakeEngine::new();
        let (jobs, _job, outcome) = FakeJobs::new();
        let logger = TestLogger::new();
        let recorder = WorkflowRecorder::new(Arc::clone(&logger) as Arc<dyn WorkflowLogger>);
        let mirror = WorkflowRecordMirror::new();
        let (parent, session) = TestParent::new();
        let (_controller, signal) = AbortController::new();
        let mut args = call_args();
        args.run_in_background = Some(true);
        let parent_trait = Arc::clone(&parent) as Arc<dyn WorkflowParentAgent>;
        let exec = execution_context(parent_trait, signal, true);
        execute_workflow_tool(
            engine.as_ref(),
            Some(jobs.as_ref()),
            &recorder,
            &mirror,
            Arc::clone(&logger) as Arc<dyn WorkflowLogger>,
            &ResolvedConfig::default(),
            &args,
            &exec,
        )
        .await
        .expect("background accepted");
        *engine.run(0).dispose_error.lock().expect("dispose error") =
            Some("worker already gone".to_string());
        engine
            .run(0)
            .settle(result(json!("ok"), WorkflowStopReason::Completed, 1));
        for _ in 0..100 {
            if outcome.lock().expect("outcome").is_some() {
                break;
            }
            dsh_prelude::tokio::task::yield_now().await;
        }
        assert_eq!(
            outcome
                .lock()
                .expect("outcome")
                .as_ref()
                .expect("settled")
                .detail
                .as_deref(),
            Some("1 agent")
        );
        assert!(
            logger.warnings.lock().expect("warnings")[0]
                .contains("background workflow run run-1 dispose failed: worker already gone")
        );
        assert!(session.snapshot().is_empty());
    });
}

#[test]
fn background_missing_registry_disabled_config_and_start_rejection_fail_loudly() {
    run_async(async move {
        let engine = FakeEngine::new();
        let logger = TestLogger::new();
        let recorder = WorkflowRecorder::new(Arc::clone(&logger) as Arc<dyn WorkflowLogger>);
        let mirror = WorkflowRecordMirror::new();
        let (parent, _session) = TestParent::new();
        let (_controller, signal) = AbortController::new();
        let mut args = call_args();
        args.run_in_background = Some(true);
        let parent_trait = Arc::clone(&parent) as Arc<dyn WorkflowParentAgent>;
        let exec = execution_context(parent_trait, signal, false);
        let error = execute_workflow_tool(
            engine.as_ref(),
            None,
            &recorder,
            &mirror,
            Arc::clone(&logger) as Arc<dyn WorkflowLogger>,
            &ResolvedConfig::default(),
            &args,
            &exec,
        )
        .await
        .expect_err("missing jobs registry");
        assert_eq!(error.name(), "ToolContextUnavailableError");
        assert!(error.message().contains(
            "background jobs unavailable: load @deepseek-ai/dsh-jobs and @deepseek-ai/dsh-tool-jobs"
        ));

        let mut disabled = ResolvedConfig::default();
        disabled.enable_run_in_background = false;
        let (jobs, _, _) = FakeJobs::new();
        let error = execute_workflow_tool(
            engine.as_ref(),
            Some(jobs.as_ref()),
            &recorder,
            &mirror,
            Arc::clone(&logger) as Arc<dyn WorkflowLogger>,
            &disabled,
            &args,
            &exec,
        )
        .await
        .expect_err("disabled background");
        assert_eq!(error.name(), "ToolArgsError");
        assert_eq!(error.code(), Some("INVALID_ARGS"));
        assert!(
            error
                .message()
                .contains("run_in_background is disabled for this tool")
        );

        *engine.start_error.lock().expect("start error") =
            Some("META_INVALID: name required".to_string());
        let error = execute_workflow_tool(
            engine.as_ref(),
            Some(jobs.as_ref()),
            &recorder,
            &mirror,
            Arc::clone(&logger) as Arc<dyn WorkflowLogger>,
            &ResolvedConfig::default(),
            &args,
            &exec,
        )
        .await
        .expect_err("engine rejection");
        assert!(error.message().contains("META_INVALID"));
    });
}

struct FakePrompt {
    sections: Arc<Mutex<Vec<SystemPromptSection>>>,
}

impl FakePrompt {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            sections: Arc::new(Mutex::new(Vec::new())),
        })
    }
}

impl SystemPromptRegistry for FakePrompt {
    fn section_order(&self, key: &str) -> f64 {
        assert_eq!(key, "TOOL_WORKFLOW");
        TOOL_WORKFLOW_SECTION_ORDER
    }

    fn register_section(
        &self,
        section: SystemPromptSection,
    ) -> Result<RegistrationDisposer, WorkflowToolError> {
        let name = section.name.clone();
        self.sections
            .lock()
            .expect("prompt sections poisoned")
            .push(section);
        let sections = Arc::clone(&self.sections);
        Ok(Box::new(move || {
            sections
                .lock()
                .expect("prompt sections poisoned")
                .retain(|registered| registered.name != name);
        }))
    }
}

struct FakeToolRegistry {
    tools: Arc<Mutex<Vec<String>>>,
}

impl FakeToolRegistry {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            tools: Arc::new(Mutex::new(Vec::new())),
        })
    }
}

impl WorkflowToolRegistry for FakeToolRegistry {
    fn register_tool(
        &self,
        tool: Arc<RegisteredWorkflowTool>,
    ) -> Result<RegistrationDisposer, WorkflowToolError> {
        let name = tool.definition().name.clone();
        self.tools
            .lock()
            .expect("tools poisoned")
            .push(name.clone());
        let tools = Arc::clone(&self.tools);
        Ok(Box::new(move || {
            tools
                .lock()
                .expect("tools poisoned")
                .retain(|registered| registered != &name);
        }))
    }
}

struct FakeContext {
    bus: Arc<FakeBus>,
    engine: Arc<FakeEngine>,
    jobs: Option<Arc<dyn WorkflowJobRegistry>>,
    prompt: Arc<FakePrompt>,
    tools: Arc<FakeToolRegistry>,
    logger: Arc<TestLogger>,
}

impl WorkflowPluginContext for FakeContext {
    fn workflow_events(&self) -> Arc<dyn WorkflowEventBus> {
        Arc::clone(&self.bus) as Arc<dyn WorkflowEventBus>
    }

    fn workflow_engine(&self) -> Arc<dyn WorkflowEngineFacade> {
        Arc::clone(&self.engine) as Arc<dyn WorkflowEngineFacade>
    }

    fn jobs_lookup(&self) -> WorkflowJobsLookup {
        let jobs = self.jobs.clone();
        Arc::new(move || jobs.clone())
    }

    fn system_prompt(&self) -> Arc<dyn SystemPromptRegistry> {
        Arc::clone(&self.prompt) as Arc<dyn SystemPromptRegistry>
    }

    fn tools(&self) -> Arc<dyn WorkflowToolRegistry> {
        Arc::clone(&self.tools) as Arc<dyn WorkflowToolRegistry>
    }

    fn logger(&self) -> Arc<dyn WorkflowLogger> {
        Arc::clone(&self.logger) as Arc<dyn WorkflowLogger>
    }
}

#[test]
fn apply_registers_configured_tool_prompt_and_disposes_both() {
    let context = FakeContext {
        bus: Arc::new(FakeBus::default()),
        engine: FakeEngine::new(),
        jobs: None,
        prompt: FakePrompt::new(),
        tools: FakeToolRegistry::new(),
        logger: TestLogger::new(),
    };
    let handle = apply(
        &context,
        &Config {
            tool_name: Some("orchestrate".to_string()),
            max_result_chars: None,
            enable_run_in_background: None,
        },
    )
    .expect("apply succeeds");
    assert_eq!(handle.tool().definition().name, "orchestrate");
    assert_eq!(
        context.tools.tools.lock().expect("tools").as_slice(),
        &["orchestrate"]
    );
    let sections = context.prompt.sections.lock().expect("sections").clone();
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].name, "tool:orchestrate");
    assert_eq!(sections[0].order, 2600.0);
    assert!(sections[0].text.contains("Use the orchestrate tool ONLY"));
    assert_eq!(bus_listener_counts(&context.bus), (1, 1, 2, 2));

    handle.dispose();
    assert!(context.tools.tools.lock().expect("tools").is_empty());
    assert!(context.prompt.sections.lock().expect("sections").is_empty());
    handle.dispose();
}

fn bus_listener_counts(bus: &FakeBus) -> (usize, usize, usize, usize) {
    (
        bus.phase.lock().expect("phase").len(),
        bus.log.lock().expect("log").len(),
        bus.agent_start.lock().expect("start").len(),
        bus.agent_end.lock().expect("end").len(),
    )
}
