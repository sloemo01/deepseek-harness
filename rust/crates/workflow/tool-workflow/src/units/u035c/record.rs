//! Live background-progress mirroring and durable top-level run recording.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Value};

use crate::units::u035c::types::{
    ToolWorkflowAgentEndData, ToolWorkflowAgentStartData, ToolWorkflowRunEndData,
    ToolWorkflowRunStartData, WorkflowAgentEndInfo, WorkflowAgentInfo, WorkflowAgentOutcome,
    WorkflowRunId, WorkflowRunInfo, WorkflowStopReason,
};

/// Stream label of one output chunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "lowercase")]
pub enum JobChannel {
    /// Standard output consumed by the model.
    Stdout,
    /// Standard error consumed by the model.
    Stderr,
    /// Observer-only narration never rendered by `job_output`.
    Log,
}

/// Producer face of one registered job.
pub trait WorkflowJobHandle: Send + Sync {
    /// Append one chunk to the output ring.
    fn append(&self, text: &str, channel: JobChannel);
    /// Replace the live progress line.
    fn update_progress(&self, line: &str);
}

/// Typed listener for `workflow/phase`.
pub type WorkflowPhaseListener = Box<dyn Fn(&WorkflowRunInfo, &str) + Send + Sync + 'static>;
/// Typed listener for `workflow/log`.
pub type WorkflowLogListener = Box<dyn Fn(&WorkflowRunInfo, &str) + Send + Sync + 'static>;
/// Typed listener for `workflow/agent-start`.
pub type WorkflowAgentStartListener =
    Box<dyn Fn(&WorkflowRunInfo, &WorkflowAgentInfo) + Send + Sync + 'static>;
/// Typed listener for `workflow/agent-end`.
pub type WorkflowAgentEndListener =
    Box<dyn Fn(&WorkflowRunInfo, &WorkflowAgentEndInfo) + Send + Sync + 'static>;

/// Event-bus face carrying the workflow engine's live progress events. The
/// integration context owns listener lifetime exactly as Cordis owns `ctx.on`
/// effects for the plugin fiber.
pub trait WorkflowEventBus: Send + Sync {
    /// Subscribe to `workflow/phase`.
    fn on_phase(&self, listener: WorkflowPhaseListener);
    /// Subscribe to `workflow/log`.
    fn on_log(&self, listener: WorkflowLogListener);
    /// Subscribe to `workflow/agent-start`.
    fn on_agent_start(&self, listener: WorkflowAgentStartListener);
    /// Subscribe to `workflow/agent-end`.
    fn on_agent_end(&self, listener: WorkflowAgentEndListener);
}

/// Create the run-to-ring mirror and subscribe the engine's live progress
/// events once for the runs it tracks, matching
/// `createWorkflowRecordMirror(ctx)` in the TypeScript source.
pub fn create_workflow_record_mirror(events: &dyn WorkflowEventBus) -> WorkflowRecordMirror {
    let mirror = WorkflowRecordMirror::new();

    let phase_mirror = mirror.clone();
    events.on_phase(Box::new(move |info, title| {
        phase_mirror.phase(&info.id, title);
    }));
    let log_mirror = mirror.clone();
    events.on_log(Box::new(move |info, message| {
        log_mirror.log_line(&info.id, message);
    }));
    let start_mirror = mirror.clone();
    events.on_agent_start(Box::new(move |info, agent| {
        start_mirror.agent_start(&info.id, agent);
    }));
    let end_mirror = mirror.clone();
    events.on_agent_end(Box::new(move |info, agent| {
        end_mirror.agent_end(&info.id, agent);
    }));

    mirror
}

/// Job-ring taps for the background runs the tool tracks. Cloning shares the
/// same active-run table, as the one plugin registration does in TypeScript.
pub struct WorkflowRecordMirror {
    active: Arc<Mutex<HashMap<WorkflowRunId, Arc<dyn WorkflowJobHandle>>>>,
}

impl Clone for WorkflowRecordMirror {
    fn clone(&self) -> Self {
        Self {
            active: Arc::clone(&self.active),
        }
    }
}

impl Default for WorkflowRecordMirror {
    fn default() -> Self {
        Self::new()
    }
}

impl WorkflowRecordMirror {
    /// Create an empty mirror. Integration subscribes the `workflow/phase`,
    /// `workflow/log`, `workflow/agent-start`, and `workflow/agent-end` events
    /// to the methods below once for the plugin.
    pub fn new() -> Self {
        Self {
            active: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    /// Route a run's progress events into a job's ring. Call once per
    /// background run before the worker publishes its first event.
    pub fn start(&self, run_id: WorkflowRunId, job: Arc<dyn WorkflowJobHandle>) {
        self.active
            .lock()
            .expect("workflow record mirror poisoned")
            .insert(run_id, job);
    }

    /// Stop routing a settled or abandoned run. Idempotent.
    pub fn stop(&self, run_id: &WorkflowRunId) {
        self.active
            .lock()
            .expect("workflow record mirror poisoned")
            .remove(run_id);
    }

    /// Handle `workflow/phase`: update the live progress line and append an
    /// observer-only phase chunk.
    pub fn phase(&self, run_id: &WorkflowRunId, title: &str) {
        let job = self.job(run_id);
        if let Some(job) = job {
            job.update_progress(title);
            job.append(&format!("▸ {title}\n"), JobChannel::Log);
        }
    }

    /// Handle `workflow/log` as observer-only narration.
    pub fn log_line(&self, run_id: &WorkflowRunId, message: &str) {
        if let Some(job) = self.job(run_id) {
            job.append(&format!("{message}\n"), JobChannel::Log);
        }
    }

    /// Handle one member start.
    pub fn agent_start(&self, run_id: &WorkflowRunId, agent: &WorkflowAgentInfo) {
        if let Some(job) = self.job(run_id) {
            job.append(
                &format!("agent #{} {} started\n", agent.seq, agent.label),
                JobChannel::Log,
            );
        }
    }

    /// Handle one member settlement.
    pub fn agent_end(&self, run_id: &WorkflowRunId, agent: &WorkflowAgentEndInfo) {
        if let Some(job) = self.job(run_id) {
            job.append(
                &format!(
                    "agent #{} {}\n",
                    agent.seq,
                    workflow_agent_outcome_str(agent.outcome)
                ),
                JobChannel::Log,
            );
        }
    }

    fn job(&self, run_id: &WorkflowRunId) -> Option<Arc<dyn WorkflowJobHandle>> {
        self.active
            .lock()
            .expect("workflow record mirror poisoned")
            .get(run_id)
            .cloned()
    }
}

fn workflow_agent_outcome_str(outcome: WorkflowAgentOutcome) -> &'static str {
    match outcome {
        WorkflowAgentOutcome::Completed => "completed",
        WorkflowAgentOutcome::Failed => "failed",
        WorkflowAgentOutcome::Cancelled => "cancelled",
    }
}

/// Sink owning durable Session appends. Implementations adapt the real
/// Session service at the integration boundary.
pub trait WorkflowSessionSink: Send + Sync {
    /// Append one package-owned log-only event. The event type and data are
    /// exactly the durable Session wire representation.
    fn append_workflow_record(&self, event_type: &str, data: Value) -> Result<(), String>;
}

/// Logger face used for contained recording/disposal failures.
pub trait WorkflowLogger: Send + Sync {
    /// Emit one warning line.
    fn warn(&self, message: &str);
}

/// One durable workflow-record event.
#[derive(Clone, Debug, PartialEq)]
pub enum WorkflowRecordEvent {
    /// `tool-workflow/run-start`
    RunStart(ToolWorkflowRunStartData),
    /// `tool-workflow/agent-start`
    AgentStart(ToolWorkflowAgentStartData),
    /// `tool-workflow/agent-end`
    AgentEnd(ToolWorkflowAgentEndData),
    /// `tool-workflow/run-end`
    RunEnd(ToolWorkflowRunEndData),
}

impl WorkflowRecordEvent {
    /// Durable event discriminator.
    pub fn event_type(&self) -> &'static str {
        match self {
            Self::RunStart(_) => "tool-workflow/run-start",
            Self::AgentStart(_) => "tool-workflow/agent-start",
            Self::AgentEnd(_) => "tool-workflow/agent-end",
            Self::RunEnd(_) => "tool-workflow/run-end",
        }
    }

    /// Durable JSON payload.
    pub fn data(&self) -> Value {
        match self {
            Self::RunStart(data) => serde_json::to_value(data),
            Self::AgentStart(data) => serde_json::to_value(data),
            Self::AgentEnd(data) => serde_json::to_value(data),
            Self::RunEnd(data) => serde_json::to_value(data),
        }
        .expect("workflow record data is JSON-serializable")
    }
}

/// Project active top-level workflow runs into their parent Sessions without
/// letting recording failure affect tool execution. Cloning shares the active
/// table and logger.
pub struct WorkflowRecorder {
    active: Arc<Mutex<HashMap<WorkflowRunId, Arc<dyn WorkflowSessionSink>>>>,
    logger: Arc<dyn WorkflowLogger>,
}

impl Clone for WorkflowRecorder {
    fn clone(&self) -> Self {
        Self {
            active: Arc::clone(&self.active),
            logger: Arc::clone(&self.logger),
        }
    }
}

impl WorkflowRecorder {
    /// Create a recorder whose contained append failures are reported to the
    /// supplied logger.
    pub fn new(logger: Arc<dyn WorkflowLogger>) -> Self {
        Self {
            active: Arc::new(Mutex::new(HashMap::new())),
            logger,
        }
    }

    /// Open a durable top-level run record. The run is activated only when
    /// its opening append succeeds.
    pub fn start(&self, session: Arc<dyn WorkflowSessionSink>, run_id: WorkflowRunId, name: &str) {
        let event = WorkflowRecordEvent::RunStart(ToolWorkflowRunStartData {
            run_id: run_id.clone(),
            name: name.to_string(),
        });
        if self.append(&session, event) {
            self.active
                .lock()
                .expect("workflow recorder poisoned")
                .insert(run_id, session);
        }
    }

    /// Record one workflow member after its child Session is published.
    pub fn agent_start(&self, run_id: &WorkflowRunId, agent: &WorkflowAgentInfo) {
        let Some(session) = self.session(run_id) else {
            return;
        };
        let event = WorkflowRecordEvent::AgentStart(ToolWorkflowAgentStartData {
            run_id: run_id.clone(),
            seq: agent.seq,
            label: agent.label.clone(),
            phase: agent.phase.clone(),
            child_id: agent.child_id.clone(),
        });
        if !self.append(&session, event) {
            self.abandon(run_id);
        }
    }

    /// Record one member settlement.
    pub fn agent_end(&self, run_id: &WorkflowRunId, agent: &WorkflowAgentEndInfo) {
        let Some(session) = self.session(run_id) else {
            return;
        };
        let event = WorkflowRecordEvent::AgentEnd(ToolWorkflowAgentEndData {
            run_id: run_id.clone(),
            seq: agent.seq,
            outcome: agent.outcome,
        });
        if !self.append(&session, event) {
            self.abandon(run_id);
        }
    }

    /// Close one durable run record after disposal reaches quiescence. The
    /// active entry is always dropped, even when the closing append fails.
    pub fn finish(&self, run_id: &WorkflowRunId, stop_reason: WorkflowStopReason) {
        if let Some(session) = self.session(run_id) {
            let event = WorkflowRecordEvent::RunEnd(ToolWorkflowRunEndData {
                run_id: run_id.clone(),
                stop_reason,
            });
            let _ = self.append(&session, event);
        }
        self.abandon(run_id);
    }

    /// Drop a run without appending another event. Idempotent.
    pub fn abandon(&self, run_id: &WorkflowRunId) {
        self.active
            .lock()
            .expect("workflow recorder poisoned")
            .remove(run_id);
    }

    /// Whether the run currently has an active recording session.
    pub fn is_active(&self, run_id: &WorkflowRunId) -> bool {
        self.active
            .lock()
            .expect("workflow recorder poisoned")
            .contains_key(run_id)
    }

    fn session(&self, run_id: &WorkflowRunId) -> Option<Arc<dyn WorkflowSessionSink>> {
        self.active
            .lock()
            .expect("workflow recorder poisoned")
            .get(run_id)
            .cloned()
    }

    fn append(&self, session: &Arc<dyn WorkflowSessionSink>, event: WorkflowRecordEvent) -> bool {
        let event_type = event.event_type();
        match session.append_workflow_record(event_type, event.data()) {
            Ok(()) => true,
            Err(error) => {
                self.logger.warn(&format!(
                    "tool-workflow: disabled durable record after {event_type} append failed: {}",
                    render_recording_error(&error)
                ));
                false
            }
        }
    }
}

/// Create the Session recorder and subscribe the engine's member lifecycle
/// events once, matching `createWorkflowRecorder(ctx)` in the TypeScript
/// source. Run boundaries remain tool-invocation owned through `start`,
/// `finish`, and `abandon`.
pub fn create_workflow_recorder(
    events: &dyn WorkflowEventBus,
    logger: Arc<dyn WorkflowLogger>,
) -> WorkflowRecorder {
    let recorder = WorkflowRecorder::new(logger);

    let start_recorder = recorder.clone();
    events.on_agent_start(Box::new(move |info, agent| {
        start_recorder.agent_start(&info.id, agent);
    }));
    let end_recorder = recorder.clone();
    events.on_agent_end(Box::new(move |info, agent| {
        end_recorder.agent_end(&info.id, agent);
    }));

    recorder
}

/// Render a contained recording failure without trusting the thrown value.
/// Rust errors arrive as text at this boundary, so coercion cannot fail; the
/// separate function preserves the TypeScript containment point.
pub fn render_recording_error(error: &str) -> String {
    error.to_string()
}
