//! Host timer over standalone tasks; target Session activation is a delivery operation.
//!
//! The Cordis/Agent process model is represented by narrow facades. The runtime
//! itself implements the complete schedule-owned state machine: one timer,
//! serialized admission, recurring batching, latest-only recurrence advance,
//! durable inbox acknowledgment, minimum delivery floors, restart recovery of
//! outstanding executions, and delivery-history retention.

use std::collections::HashSet;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use tokio::sync::Mutex as AsyncMutex;
use tokio::task::JoinHandle;
use uuid::Uuid;

use crate::units::u024c::timing::{
    format_schedule_local_time, render_recurring_reminder_batch_framing, render_reminder_framing,
    resolve_recurring_occurrence,
};
use crate::units::u024c::types::{
    MIN_EVERY_INTERVAL_SECONDS, MessageId, ScheduleDeliveryReceipt, ScheduleRecord,
    ScheduleRuntimeLimits, ScheduleStatus, ScheduleTarget, SessionId,
};

use super::storage::{ScheduleTask, append_delivery};

/// Largest delay Node timers represent without clamping.
pub const MAX_TIMER_DELAY_MS: i64 = 2_147_483_647;
/// Fixed per-task delivery floor interval, timed or manual, of a target other than `new`.
pub const MIN_DELIVERY_INTERVAL_MS: i64 = MIN_EVERY_INTERVAL_SECONDS as i64 * 1_000;

fn system_now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn format_instant(epoch: i64) -> String {
    crate::units::u024c::cron::format_four_digit_year_instant(epoch)
        .unwrap_or_else(|| "0001-01-01T00:00:00.000Z".to_owned())
}

/// Cancellation token checked after FIFO waits and before delivery.
#[derive(Clone, Debug, Default)]
pub struct ScheduleCancellation {
    flag: Option<Arc<AtomicBool>>,
}

impl ScheduleCancellation {
    pub fn new(flag: Arc<AtomicBool>) -> Self {
        Self { flag: Some(flag) }
    }

    pub fn cancelled(&self) -> bool {
        self.flag
            .as_ref()
            .is_some_and(|flag| flag.load(Ordering::SeqCst))
    }

    pub fn throw_if_aborted(&self) -> Result<(), ScheduleRuntimeError> {
        if self.cancelled() {
            Err(ScheduleRuntimeError::Cancelled)
        } else {
            Ok(())
        }
    }
}

/// Stable failure surface of runtime delivery. Internal text is deliberately
/// preserved for host logs while public remote adapters can map the coded cases.
#[derive(Debug)]
pub enum ScheduleRuntimeError {
    Cancelled,
    Stopping,
    TargetArchived { session_id: SessionId },
    SessionNotFound { session_id: SessionId },
    NoActivationProvider,
    NoSessionCreationProvider,
    PersistenceNotAcknowledged,
    Input(crate::units::u024c::types::ScheduleInputError),
    Store(String),
    Host(String),
}

impl fmt::Display for ScheduleRuntimeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("operation cancelled"),
            Self::Stopping => f.write_str("Schedule runtime is stopping"),
            Self::TargetArchived { session_id } => write!(f, "Session {session_id} is archived"),
            Self::SessionNotFound { session_id } => write!(f, "Session {session_id} was not found"),
            Self::NoActivationProvider => f.write_str("schedule: no Session activation provider"),
            Self::NoSessionCreationProvider => {
                f.write_str("schedule: no Session creation provider")
            }
            Self::PersistenceNotAcknowledged => {
                f.write_str("Session persistence did not acknowledge the reminder")
            }
            Self::Input(error) => error.fmt(f),
            Self::Store(message) | Self::Host(message) => f.write_str(message),
        }
    }
}
impl std::error::Error for ScheduleRuntimeError {}

pub type BoxVoidFuture = Pin<Box<dyn Future<Output = ()> + Send>>;

/// User-role message enqueued by reminder delivery or injected as a change notice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduleMessage {
    pub id: MessageId,
    pub text: String,
}

impl ScheduleMessage {
    pub fn reminder(text: String) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            text,
        }
    }
}

/// Narrow live-Agent seam consumed by the runtime. Implementations must keep
/// inbox operations synchronous with the Agent's own ordering and answer a
/// whole-agent-idle future that resolves even when execution fails.
pub trait ScheduleAgent: Send + Sync {
    fn session_id(&self) -> SessionId;
    fn is_idle(&self) -> bool;
    fn inbox_contains(&self, message_id: &str) -> bool;
    fn inbox_message(&self, message_id: &str) -> Option<ScheduleMessage>;
    fn inbox_remove(&self, message_id: &str);
    fn followup(&self, message: ScheduleMessage);
    fn inject(&self, message: ScheduleMessage);
    fn when_idle(&self) -> BoxVoidFuture;
}

/// Host service seam used for target activation, creation, persistence,
/// archive inspection, Workspace registration, and diagnostics.
#[async_trait]
pub trait ScheduleHostFacade: Send + Sync {
    async fn activate(
        &self,
        session_id: &str,
    ) -> Result<Arc<dyn ScheduleAgent>, ScheduleRuntimeError>;

    async fn create_session(
        &self,
        _session_id: &str,
        _create: &crate::units::u024c::types::ScheduleSessionCreateSpec,
    ) -> Result<(), ScheduleRuntimeError> {
        Err(ScheduleRuntimeError::NoSessionCreationProvider)
    }

    fn live_agent(&self, _session_id: &str) -> Option<Arc<dyn ScheduleAgent>> {
        None
    }

    /// Delegation depth of a live Agent. The service calls this only after
    /// `live_agent` proves that an Agent exists.
    fn live_delegation_depth(&self, _session_id: &str) -> u32 {
        0
    }

    /// Delegation depth saved in a Session header. `Ok(None)` means no stored
    /// Session exists; `Err` means existence could not be inspected.
    fn stored_delegation_depth(&self, _session_id: &str) -> Result<Option<u32>, String> {
        Ok(None)
    }

    /// Whether this Host has a Session creation provider.
    fn can_create_sessions(&self) -> bool {
        false
    }

    fn archived(&self, _session_id: &str) -> bool {
        false
    }

    async fn flush(&self, _agent: &Arc<dyn ScheduleAgent>) -> bool {
        false
    }

    async fn attach_workspace(&self, _session_id: &str, _cwd: &str) -> Result<(), String> {
        Ok(())
    }

    fn session_title(&self, _agent: &Arc<dyn ScheduleAgent>) -> Option<String> {
        None
    }

    fn rename_session(&self, _agent: &Arc<dyn ScheduleAgent>, _title: &str) -> Result<(), String> {
        Ok(())
    }

    fn emit_changed(&self) {}

    fn warn(&self, _message: &str) {}

    fn now_ms(&self) -> i64 {
        system_now_ms()
    }
}

/// Commit/event seam implemented by the owning service. `commit` persists one
/// complete task before any observer notification is considered delivered.
#[async_trait]
pub trait ScheduleRuntimeEvents: Send + Sync {
    async fn commit(&self, task: ScheduleTask) -> Result<(), String>;
    fn changed(&self);
}

struct RuntimeState {
    timer: Option<JoinHandle<()>>,
    running: Option<JoinHandle<()>>,
    executing: HashSet<String>,
}

/// Owns at most one timer across recomputations; delivery and management share
/// the serialized operation lock passed by the service.
pub struct ScheduleRuntime {
    tasks: Arc<dyn Fn() -> Vec<ScheduleTask> + Send + Sync>,
    operation_lock: Arc<AsyncMutex<()>>,
    events: Arc<dyn ScheduleRuntimeEvents>,
    host: Arc<dyn ScheduleHostFacade>,
    limits: ScheduleRuntimeLimits,
    state: Mutex<RuntimeState>,
    stopping: AtomicBool,
    requested: AtomicBool,
}

impl ScheduleRuntime {
    pub fn new(
        tasks: Arc<dyn Fn() -> Vec<ScheduleTask> + Send + Sync>,
        operation_lock: Arc<AsyncMutex<()>>,
        events: Arc<dyn ScheduleRuntimeEvents>,
        host: Arc<dyn ScheduleHostFacade>,
        limits: ScheduleRuntimeLimits,
    ) -> Self {
        Self {
            tasks,
            operation_lock,
            events,
            host,
            limits,
            state: Mutex::new(RuntimeState {
                timer: None,
                running: None,
                executing: HashSet::new(),
            }),
            stopping: AtomicBool::new(false),
            requested: AtomicBool::new(false),
        }
    }

    /// Recompute the nearest obligation after startup or a durable change.
    pub fn request_drive(self: &Arc<Self>) {
        if self.stopping.load(Ordering::SeqCst) {
            return;
        }
        self.requested.store(true, Ordering::SeqCst);
        self.clear_timer();
        {
            let state = self.state.lock().expect("schedule runtime poisoned");
            if state.running.is_some() {
                return;
            }
        }
        let runtime = Arc::clone(self);
        let handle = tokio::spawn(async move {
            runtime.drive_loop().await;
        });
        self.state
            .lock()
            .expect("schedule runtime poisoned")
            .running = Some(handle);
    }

    async fn drive_loop(self: Arc<Self>) {
        while self.requested.load(Ordering::SeqCst) && !self.stopping.load(Ordering::SeqCst) {
            self.requested.store(false, Ordering::SeqCst);
            let _serialization = self.operation_lock.lock().await;
            if let Err(error) = self.drive().await {
                self.host
                    .warn(&format!("schedule: dispatch stopped: {error}"));
            }
        }
        self.state
            .lock()
            .expect("schedule runtime poisoned")
            .running = None;
        if self.requested.load(Ordering::SeqCst) && !self.stopping.load(Ordering::SeqCst) {
            self.request_drive();
        }
    }

    /// Stop the timer and drain an accepted delivery before storage closes.
    pub async fn dispose(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        self.clear_timer();
        let handle = self
            .state
            .lock()
            .expect("schedule runtime poisoned")
            .running
            .take();
        if let Some(handle) = handle {
            let _ = handle.await;
        }
    }

    /// Queue one manual execution without consuming or moving its scheduled occurrence.
    pub async fn run_now(
        self: &Arc<Self>,
        id: &str,
        cancellation: ScheduleCancellation,
    ) -> Result<Option<(ScheduleTask, bool)>, ScheduleRuntimeError> {
        let _serialization = self.operation_lock.lock().await;
        cancellation.throw_if_aborted()?;
        let Some(task) = (self.tasks)()
            .into_iter()
            .find(|candidate| candidate.record.id() == id)
        else {
            return Ok(None);
        };
        if self.executing(id)
            || self.next_admission_at(&task) > self.host.now_ms()
            || self.recover_outstanding_execution(&task).await?
        {
            return Ok(Some((task, false)));
        }
        let target = self.resolve_target(&task).await?;
        if self.stopping.load(Ordering::SeqCst) {
            return Err(ScheduleRuntimeError::Stopping);
        }
        let occurrence_at = format_instant(self.host.now_ms());
        let held = if matches!(task.target, ScheduleTarget::New { .. }) {
            Vec::new()
        } else {
            vec![id.to_owned()]
        };
        let sent = self
            .send(
                target.agent.clone(),
                render_reminder_framing(task.record.id(), task.record.prompt(), &occurrence_at),
                &held,
            )
            .await?;
        let mut committed = HashSet::new();
        let receipt = ScheduleDeliveryReceipt {
            scheduled_at: occurrence_at,
            delivered_at: sent.delivered_at,
            message_id: sent.message_id,
            target_session_id: target.session_id,
        };
        let delivered = self.delivered(&task, &receipt);
        let commit_result = self.events.commit(delivered.clone()).await;
        match commit_result {
            Ok(()) => {
                committed.insert(id.to_owned());
                self.settle(&held, &committed, sent.execution);
                Ok(Some((delivered, true)))
            }
            Err(error) => {
                self.settle(&held, &committed, sent.execution);
                Err(ScheduleRuntimeError::Store(error))
            }
        }
    }

    /// Whether a queued or running execution holds this task's slot.
    pub fn is_execution_active(&self, id: &str) -> bool {
        self.executing(id)
    }

    /// End of this task's current minimum delivery interval.
    pub fn delivery_floor_end(&self, task: &ScheduleTask) -> Option<i64> {
        let end = self.next_admission_at(task);
        (end > self.host.now_ms()).then_some(end)
    }

    fn executing(&self, id: &str) -> bool {
        self.state
            .lock()
            .expect("schedule runtime poisoned")
            .executing
            .contains(id)
    }

    fn insert_executing(&self, ids: &[String]) {
        let executing = &mut self
            .state
            .lock()
            .expect("schedule runtime poisoned")
            .executing;
        for id in ids {
            executing.insert(id.clone());
        }
    }

    fn remove_executing(&self, ids: &[String]) {
        let executing = &mut self
            .state
            .lock()
            .expect("schedule runtime poisoned")
            .executing;
        for id in ids {
            executing.remove(id);
        }
    }

    fn clear_timer(&self) {
        if let Some(timer) = self
            .state
            .lock()
            .expect("schedule runtime poisoned")
            .timer
            .take()
        {
            timer.abort();
        }
    }

    async fn drive(self: &Arc<Self>) -> Result<(), ScheduleRuntimeError> {
        self.clear_timer();
        let mut failed = HashSet::new();
        let mut handled = HashSet::new();
        let scan_now = self.host.now_ms();
        let due: Vec<ScheduleTask> = (self.tasks)()
            .into_iter()
            .filter(|task| {
                task.status == ScheduleStatus::Active
                    && !self.executing(task.record.id())
                    && parse_ms(task.record.scheduled_at()) <= scan_now
            })
            .collect();
        for task in due.iter() {
            if self.stopping.load(Ordering::SeqCst) {
                return Ok(());
            }
            if handled.contains(task.record.id()) {
                continue;
            }
            let session = batch_session_of(task);
            let group: Vec<ScheduleTask> = if let Some(session) = &session {
                due.iter()
                    .filter(|candidate| {
                        batch_session_of(candidate).as_deref() == Some(session.as_str())
                    })
                    .cloned()
                    .collect()
            } else {
                vec![task.clone()]
            };
            for member in &group {
                handled.insert(member.record.id().to_owned());
            }
            for id in self.deliver_due(&group, session.is_some()).await? {
                failed.insert(id);
            }
        }
        if self.stopping.load(Ordering::SeqCst) {
            return Ok(());
        }
        let next = (self.tasks)()
            .into_iter()
            .filter(|task| {
                task.status == ScheduleStatus::Active
                    && !failed.contains(task.record.id())
                    && !self.executing(task.record.id())
            })
            .fold(None, |at: Option<i64>, task| {
                let target =
                    parse_ms(task.record.scheduled_at()).max(self.next_admission_at(&task));
                Some(at.map_or(target, |current| current.min(target)))
            });
        if let Some(next) = next {
            let delay = (next - self.host.now_ms()).clamp(0, MAX_TIMER_DELAY_MS) as u64;
            let runtime = Arc::clone(self);
            let handle = tokio::spawn(async move {
                tokio::time::sleep(tokio::time::Duration::from_millis(delay)).await;
                runtime
                    .state
                    .lock()
                    .expect("schedule runtime poisoned")
                    .timer = None;
                runtime.request_drive();
            });
            self.state.lock().expect("schedule runtime poisoned").timer = Some(handle);
        }
        Ok(())
    }

    /// Deliver one due group in one message and advance each committed member.
    async fn deliver_due(
        self: &Arc<Self>,
        group: &[ScheduleTask],
        batch: bool,
    ) -> Result<Vec<String>, ScheduleRuntimeError> {
        let admitted_state = Arc::new(Mutex::new(group.to_vec()));
        let admitted_async = admitted_state.clone();
        let mut committed = HashSet::new();
        let mut held = Vec::new();
        let mut execution = None;
        let result: Result<Vec<String>, ScheduleRuntimeError> = async {
            let mut candidates = Vec::new();
            for member in group {
                if self.next_admission_at(member) > self.host.now_ms()
                    || self.recover_outstanding_execution(member).await?
                {
                    continue;
                }
                candidates.push(member.clone());
            }
            let checked_at = self.host.now_ms();
            let admitted: Vec<_> = candidates
                .into_iter()
                .filter(|member| parse_ms(member.record.scheduled_at()) <= checked_at)
                .collect();
            let Some(first) = admitted.first().cloned() else {
                *admitted_async.lock().expect("admitted mutex") = admitted;
                return Ok(Vec::new());
            };
            *admitted_async.lock().expect("admitted mutex") = admitted;
            let target = self.resolve_target(&first).await?;
            if self.stopping.load(Ordering::SeqCst) {
                return Ok(Vec::new());
            }
            let now = self.host.now_ms();
            {
                let mut admitted = admitted_async.lock().expect("admitted mutex");
                *admitted = admitted
                    .iter()
                    .cloned()
                    .filter(|member| parse_ms(member.record.scheduled_at()) <= now)
                    .collect();
            }
            let admitted_now = admitted_async.lock().expect("admitted mutex").clone();
            let mut deliveries = Vec::new();
            for task in admitted_now.iter().cloned() {
                let occurrence = if task.record.recurring() {
                    resolve_recurring_occurrence(&task.record, now)
                        .map_err(|error| ScheduleRuntimeError::Host(error.message))?
                } else {
                    crate::units::u024c::timing::RecurringOccurrence {
                        occurrence_at: task.record.scheduled_at().to_owned(),
                        next_scheduled_at: None,
                    }
                };
                deliveries.push((task, occurrence));
            }
            let Some((first_task, first_occurrence)) = deliveries.first() else {
                return Ok(Vec::new());
            };
            let text = if batch {
                render_recurring_reminder_batch_framing(
                    &deliveries
                        .iter()
                        .map(|(task, occurrence)| {
                            (
                                task.record.id().to_owned(),
                                task.record.prompt().to_owned(),
                                occurrence.occurrence_at.clone(),
                            )
                        })
                        .collect::<Vec<_>>(),
                )
            } else {
                render_reminder_framing(
                    first_task.record.id(),
                    first_task.record.prompt(),
                    &first_occurrence.occurrence_at,
                )
            };
            held = deliveries
                .iter()
                .filter(|(task, _)| !matches!(task.target, ScheduleTarget::New { .. }))
                .map(|(task, _)| task.record.id().to_owned())
                .collect();
            let sent = self.send(target.agent.clone(), text, &held).await?;
            execution = sent.execution;
            for (task, occurrence) in deliveries {
                let receipt = ScheduleDeliveryReceipt {
                    scheduled_at: occurrence.occurrence_at.clone(),
                    delivered_at: sent.delivered_at.clone(),
                    message_id: sent.message_id.clone(),
                    target_session_id: target.session_id.clone(),
                };
                let advanced = self.advanced(&task, &occurrence, &receipt);
                self.events
                    .commit(advanced)
                    .await
                    .map_err(ScheduleRuntimeError::Store)?;
                committed.insert(task.record.id().to_owned());
            }
            Ok(Vec::new())
        }
        .await;
        // TypeScript uses `finally` around the commit loop: uncommitted slots
        // release immediately even when one commit fails, while committed slots
        // remain watched through whole-agent idle.
        self.settle(&held, &committed, execution);
        match result {
            Ok(ids) => Ok(ids),
            Err(error) => {
                let pending: Vec<ScheduleTask> = admitted_state
                    .lock()
                    .expect("admitted mutex")
                    .clone()
                    .into_iter()
                    .filter(|member| !committed.contains(member.record.id()))
                    .collect();
                let failed_at = self.host.now_ms();
                let pending_ids: Vec<String> = pending
                    .iter()
                    .map(|member| member.record.id().to_owned())
                    .collect();
                self.host.warn(&format!(
                    "schedule: reminders {} were not acknowledged: {error}",
                    serde_json::to_string(&pending_ids).unwrap_or_else(|_| "[]".to_owned())
                ));
                let ids: Vec<String> = pending
                    .iter()
                    .filter(|member| parse_ms(member.record.scheduled_at()) <= failed_at)
                    .map(|member| member.record.id().to_owned())
                    .collect();
                Ok(ids)
            }
        }
    }

    /// Earliest wall-clock instant at which this task may admit another delivery.
    fn next_admission_at(&self, task: &ScheduleTask) -> i64 {
        let Some(receipt) = &task.last_delivery else {
            return i64::MIN;
        };
        let interval = if matches!(task.target, ScheduleTarget::New { .. }) {
            self.limits.new_session_interval_ms as i64
        } else {
            MIN_DELIVERY_INTERVAL_MS
        };
        let occurrence = parse_ms(&receipt.scheduled_at);
        let current = parse_ms(task.record.scheduled_at());
        // An occurrence whose successor already keeps the interval anchors the
        // floor, so acknowledgment latency neither accumulates nor carries a deferral forward.
        let anchor = if current - occurrence >= interval {
            occurrence
        } else {
            parse_ms(&receipt.delivered_at)
        };
        anchor.saturating_add(interval)
    }

    fn archived(&self, session_id: &str) -> bool {
        self.host.archived(session_id)
    }

    /// Reconstruct a still-queued last delivery after a Host restart without storing model completion state.
    async fn recover_outstanding_execution(
        self: &Arc<Self>,
        task: &ScheduleTask,
    ) -> Result<bool, ScheduleRuntimeError> {
        if self.executing(task.record.id()) {
            return Ok(true);
        }
        let Some(receipt) = &task.last_delivery else {
            return Ok(false);
        };
        if self.archived(&receipt.target_session_id) {
            return Ok(false);
        }
        let agent = match self.host.activate(&receipt.target_session_id).await {
            Ok(agent) => agent,
            Err(error) => {
                self.host.warn(&format!(
                    "schedule: could not restore the last delivery's Session for task {:?}: {error}",
                    task.record.id()
                ));
                return Ok(false);
            }
        };
        if !agent.inbox_contains(&receipt.message_id) {
            return Ok(false);
        }
        let Some(recovered_message) = agent.inbox_message(&receipt.message_id) else {
            return Ok(false);
        };
        let held: Vec<String> = (self.tasks)()
            .into_iter()
            .filter(|candidate| {
                !matches!(candidate.target, ScheduleTarget::New { .. })
                    && candidate.last_delivery.as_ref().is_some_and(|last| {
                        last.message_id == receipt.message_id
                            && last.target_session_id == receipt.target_session_id
                    })
            })
            .map(|candidate| candidate.record.id().to_owned())
            .collect();
        self.insert_executing(&held);
        let result = async {
            if agent.is_idle() {
                agent.inbox_remove(&receipt.message_id);
                agent.followup(recovered_message);
                let execution = (!held.is_empty()).then(|| agent.when_idle());
                if !self.host.flush(&agent).await {
                    return Err(ScheduleRuntimeError::Host(
                        "Session persistence did not acknowledge the recovered reminder".to_owned(),
                    ));
                }
                if let Some(execution) = execution {
                    self.watch_execution(held.clone(), execution);
                }
            } else if !held.is_empty() {
                self.watch_execution(held.clone(), agent.when_idle());
            }
            Ok(())
        }
        .await;
        if result.is_err() {
            self.remove_executing(&held);
        }
        result.map(|()| held.contains(&task.record.id().to_owned()))
    }

    /// Enqueue one reminder and wait for Session persistence to acknowledge it.
    async fn send(
        self: &Arc<Self>,
        agent: Arc<dyn ScheduleAgent>,
        text: String,
        held: &[String],
    ) -> Result<SentReminder, ScheduleRuntimeError> {
        let message = ScheduleMessage::reminder(text);
        self.insert_executing(held);
        let result = async {
            agent.followup(message.clone());
            // Capture the activity immediately after wakeup; a fast target may
            // finish before the slower durable flush completes.
            let execution = (!held.is_empty()).then(|| agent.when_idle());
            if !self.host.flush(&agent).await {
                return Err(ScheduleRuntimeError::PersistenceNotAcknowledged);
            }
            Ok(SentReminder {
                message_id: message.id,
                delivered_at: format_instant(self.host.now_ms()),
                execution,
            })
        }
        .await;
        if result.is_err() {
            self.remove_executing(held);
        }
        result
    }

    /// Release uncommitted slots now and committed slots at whole-agent idle.
    fn settle(
        self: &Arc<Self>,
        held: &[String],
        committed: &HashSet<String>,
        execution: Option<BoxVoidFuture>,
    ) {
        let uncommitted: Vec<String> = held
            .iter()
            .filter(|id| !committed.contains(*id))
            .cloned()
            .collect();
        self.remove_executing(&uncommitted);
        let watched: Vec<String> = held
            .iter()
            .filter(|id| committed.contains(*id))
            .cloned()
            .collect();
        if !watched.is_empty() {
            if let Some(execution) = execution {
                self.watch_execution(watched, execution);
            }
        }
    }

    /// Release admitted executions at whole-agent idle, then recompute the timer.
    fn watch_execution(self: &Arc<Self>, ids: Vec<String>, execution: BoxVoidFuture) {
        let runtime = Arc::clone(self);
        tokio::spawn(async move {
            execution.await;
            runtime.remove_executing(&ids);
            if runtime.stopping.load(Ordering::SeqCst) {
                return;
            }
            runtime.events.changed();
            runtime.request_drive();
        });
    }

    /// Apply one receipt to target, involved Sessions, and bounded history.
    fn delivered(&self, task: &ScheduleTask, receipt: &ScheduleDeliveryReceipt) -> ScheduleTask {
        let target = if matches!(task.target, ScheduleTarget::NewOnce { .. }) {
            ScheduleTarget::Session {
                session_id: receipt.target_session_id.clone(),
            }
        } else {
            task.target.clone()
        };
        let involved_session_ids = if matches!(task.target, ScheduleTarget::New { .. }) {
            task.involved_session_ids.clone()
        } else {
            let mut ids = task.involved_session_ids.clone();
            if !ids.contains(&receipt.target_session_id) {
                ids.push(receipt.target_session_id.clone());
            }
            ids
        };
        let delivered_ms = parse_ms(&receipt.delivered_at);
        let updated_ms = task
            .updated_at
            .as_deref()
            .map(|value| parse_ms(value).saturating_add(1))
            .unwrap_or(delivered_ms)
            .max(delivered_ms);
        let (last_delivery, delivery_history) =
            append_delivery(task, receipt, self.limits.retention);
        ScheduleTask {
            record: task.record.clone(),
            target,
            involved_session_ids,
            status: task.status,
            created_at: task.created_at.clone(),
            updated_at: Some(format_instant(updated_ms)),
            last_delivery: Some(last_delivery),
            delivery_history,
            pending_delivery: None,
        }
    }

    /// Apply one timed receipt and advance the rule that owns dispatch to its next target.
    fn advanced(
        &self,
        task: &ScheduleTask,
        occurrence: &crate::units::u024c::timing::RecurringOccurrence,
        receipt: &ScheduleDeliveryReceipt,
    ) -> ScheduleTask {
        let scheduled_at = occurrence
            .next_scheduled_at
            .clone()
            .unwrap_or_else(|| occurrence.occurrence_at.clone());
        let mut delivered = self.delivered(task, receipt);
        delivered.record = delivered.record.with_scheduled_at(scheduled_at);
        delivered.status = if occurrence.next_scheduled_at.is_some() {
            ScheduleStatus::Active
        } else {
            ScheduleStatus::Ended
        };
        delivered
    }

    /// Resolve the delivery target and its live Agent.
    async fn resolve_target(
        self: &Arc<Self>,
        task: &ScheduleTask,
    ) -> Result<DeliveryTarget, ScheduleRuntimeError> {
        let reserved = match &task.target {
            ScheduleTarget::New { .. } => task
                .pending_delivery
                .as_ref()
                .map(|pending| pending.target_session_id.clone()),
            ScheduleTarget::Session { session_id } | ScheduleTarget::NewOnce { session_id, .. } => {
                Some(session_id.clone())
            }
        };
        if let Some(session_id) = &reserved {
            if self.archived(session_id) {
                return Err(ScheduleRuntimeError::TargetArchived {
                    session_id: session_id.clone(),
                });
            }
        }
        if let ScheduleTarget::Session { session_id } = &task.target {
            return Ok(DeliveryTarget {
                session_id: session_id.clone(),
                agent: self.host.activate(session_id).await?,
            });
        }

        let (session_id, mut agent) = match &task.target {
            ScheduleTarget::NewOnce { session_id, .. } => {
                let agent = self.reserved_agent(session_id).await?;
                (session_id.clone(), agent)
            }
            ScheduleTarget::New { .. } => {
                if let Some(pending) = &task.pending_delivery {
                    let agent = self.reserved_agent(&pending.target_session_id).await?;
                    (pending.target_session_id.clone(), agent)
                } else {
                    let session_id = format!("session-{}", Uuid::new_v4());
                    let mut pending_task = task.clone();
                    pending_task.pending_delivery = Some(super::storage::PendingDelivery {
                        target_session_id: session_id.clone(),
                    });
                    self.events
                        .commit(pending_task)
                        .await
                        .map_err(ScheduleRuntimeError::Store)?;
                    (session_id, None)
                }
            }
            ScheduleTarget::Session { .. } => unreachable!("session targets returned above"),
        };
        let create = match &task.target {
            ScheduleTarget::NewOnce { create, .. } | ScheduleTarget::New { create } => create,
            ScheduleTarget::Session { .. } => unreachable!(),
        };
        if agent.is_none() {
            self.host.create_session(&session_id, create).await?;
            agent = Some(self.host.activate(&session_id).await?);
        }
        let agent = agent.expect("created or resolved agent");
        if let Some(cwd) = &create.cwd {
            if let Err(error) = self.host.attach_workspace(&session_id, cwd).await {
                self.host.warn(&format!(
                    "schedule: Session {session_id} did not join the Workspace at {cwd}: {error}"
                ));
            }
        }
        self.name_session(&agent, task);
        Ok(DeliveryTarget { session_id, agent })
    }

    /// Resolve the live Agent of a reserved Session; `None` means no Session has its id yet.
    async fn reserved_agent(
        &self,
        session_id: &str,
    ) -> Result<Option<Arc<dyn ScheduleAgent>>, ScheduleRuntimeError> {
        match self.host.activate(session_id).await {
            Ok(agent) => Ok(Some(agent)),
            Err(ScheduleRuntimeError::SessionNotFound { .. }) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Name a created Session that has no title yet; failure is logged and does not stop delivery.
    fn name_session(&self, agent: &Arc<dyn ScheduleAgent>, task: &ScheduleTask) {
        if self.host.session_title(agent).is_some() {
            return;
        }
        let title = if matches!(task.target, ScheduleTarget::New { .. }) {
            let local =
                format_schedule_local_time(&task.record, &format_instant(self.host.now_ms()))
                    .unwrap_or_else(|_| format_instant(self.host.now_ms()));
            format!(
                "{} · {}",
                task.record.title(),
                local[..local.len().min(16)].replace('T', " ")
            )
        } else {
            task.record.title().to_owned()
        };
        if let Err(error) = self.host.rename_session(agent, &title) {
            self.host.warn(&format!(
                "schedule: Session {} was not named: {error}",
                agent.session_id()
            ));
        }
    }
}

/// Target Session of one delivery and its live Agent.
pub struct DeliveryTarget {
    pub session_id: SessionId,
    pub agent: Arc<dyn ScheduleAgent>,
}

/// Message identity, acknowledgment time, and Agent activity of one enqueued reminder.
pub struct SentReminder {
    pub message_id: MessageId,
    pub delivered_at: String,
    pub execution: Option<BoxVoidFuture>,
}

fn parse_ms(value: &str) -> i64 {
    crate::units::u024c::cron::parse_instant_ms(value).unwrap_or(i64::MIN)
}

/// Return the Session whose due recurring tasks share one message.
fn batch_session_of(task: &ScheduleTask) -> Option<SessionId> {
    match (&task.target, task.record.recurring()) {
        (ScheduleTarget::Session { session_id }, true) => Some(session_id.clone()),
        _ => None,
    }
}
