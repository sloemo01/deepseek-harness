//! Process-local in-memory job registry.
//!
//! This is the Rust port of `packages/jobs/jobs-local/src/index.ts`. Cordis
//! fibers and the real Agent/Session objects are cross-lane integration
//! surfaces; this unit exposes narrow owner/session/scope facades while
//! implementing the complete registry state machine locally.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use dsh_prelude::futures::FutureExt;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value, json};
use dsh_prelude::tokio::{self, sync::watch};
use dsh_prelude::uuid::Uuid;

use super::events::{
    ControllerRegistration, EventSubscription, JobEventHub, JobEventListener, JobScopeLayers,
    ScopeGraph, ScopeKey, WarnSink, attach_controller,
};
use super::pump::{PumpHandle, PumpSink, start_pump};
use super::ring::OutputRing;
use super::types::{
    JobAppendOptions, JobDoneFuture, JobError, JobErrorCode, JobEvent, JobEventFilter, JobHooks,
    JobId, JobOutcome, JobOutputRead, JobOutputSource, JobRead, JobSettleCause, JobStatus,
    JobToolCall, JobView, MAX_SAFE_INTEGER, SessionId, json_number,
};

/// Timeout code that distinguishes a bounded wait from caller cancellation.
pub const TASK_WAIT_TIMEOUT: &str = "TASK_WAIT_TIMEOUT";

const DEFAULT_MAX_CONCURRENT_JOBS_PER_OWNER: u64 = 10;
const DEFAULT_RETAIN_BYTES: u64 = 256 * 1024;
const DEFAULT_SETTLED_RETAIN_BYTES: u64 = 16 * 1024;
const DEFAULT_PUMP_POLL_MS: u64 = 150;
const MAX_TIMER_DELAY_MS: f64 = 2_147_483_647.0;

/// Configuration for the process-local job registry.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct Config {
    pub max_concurrent_jobs_per_owner: Option<f64>,
    pub retain_bytes: Option<f64>,
    pub settled_retain_bytes: Option<f64>,
    pub pump_poll_ms: Option<f64>,
}

#[derive(Debug, Clone, Copy)]
struct ResolvedConfig {
    max_concurrent_jobs_per_owner: u64,
    retain_bytes: u64,
    settled_retain_bytes: u64,
    pump_poll_ms: u64,
}

fn positive_safe_integer(name: &str, value: f64) -> Result<u64, JobError> {
    if !value.is_finite() || value.fract() != 0.0 || value <= 0.0 || value > MAX_SAFE_INTEGER as f64
    {
        return Err(JobError::plain(format!(
            "invalid {name}: expected a positive safe integer, got {}",
            json_number(value)
        )));
    }
    Ok(value as u64)
}

impl Config {
    fn resolve(self) -> Result<ResolvedConfig, JobError> {
        Ok(ResolvedConfig {
            max_concurrent_jobs_per_owner: self
                .max_concurrent_jobs_per_owner
                .map(|value| positive_safe_integer("maxConcurrentJobsPerOwner", value))
                .transpose()?
                .unwrap_or(DEFAULT_MAX_CONCURRENT_JOBS_PER_OWNER),
            retain_bytes: self
                .retain_bytes
                .map(|value| positive_safe_integer("retainBytes", value))
                .transpose()?
                .unwrap_or(DEFAULT_RETAIN_BYTES),
            settled_retain_bytes: self
                .settled_retain_bytes
                .map(|value| positive_safe_integer("settledRetainBytes", value))
                .transpose()?
                .unwrap_or(DEFAULT_SETTLED_RETAIN_BYTES),
            pump_poll_ms: self
                .pump_poll_ms
                .map(|value| positive_safe_integer("pumpPollMs", value))
                .transpose()?
                .unwrap_or(DEFAULT_PUMP_POLL_MS),
        })
    }
}

fn epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(MAX_SAFE_INTEGER)) as u64
}

/// Session lifecycle appender adaptation point. The integration lane binds
/// this to `Session.append`; this unit supplies exact event names and payloads.
pub type SessionEventAppender = Arc<dyn Fn(&str, Value) -> Result<(), String> + Send + Sync>;

/// Exact live owner instance. Reusing a session id after owner replacement
/// deliberately creates a different `instance`, so old cleanup cannot cancel
/// replacement work.
#[derive(Clone)]
pub struct JobOwner {
    id: SessionId,
    instance: Uuid,
    scope: Option<ScopeKey>,
    append_event: SessionEventAppender,
}

impl JobOwner {
    pub fn new(id: SessionId, scope: Option<ScopeKey>, append_event: SessionEventAppender) -> Self {
        Self {
            id,
            instance: Uuid::new_v4(),
            scope,
            append_event,
        }
    }

    pub fn id(&self) -> &SessionId {
        &self.id
    }

    pub fn scope(&self) -> Option<ScopeKey> {
        self.scope
    }

    fn same_instance(&self, other: &Self) -> bool {
        self.instance == other.instance
    }
}

impl std::fmt::Debug for JobOwner {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JobOwner")
            .field("id", &self.id)
            .field("instance", &self.instance)
            .field("scope", &self.scope)
            .finish_non_exhaustive()
    }
}

/// Narrow owner registry facade mirroring the live-agent lookup contract.
#[derive(Clone, Default)]
pub struct OwnerDirectory {
    owners: Arc<Mutex<HashMap<SessionId, JobOwner>>>,
}

impl OwnerDirectory {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&self, owner: JobOwner) -> Result<(), JobError> {
        let mut owners = self.owners.lock().expect("owner directory lock poisoned");
        if owners.contains_key(&owner.id) {
            return Err(JobError::plain(format!(
                "agent already registered: {}",
                owner.id
            )));
        }
        owners.insert(owner.id.clone(), owner);
        Ok(())
    }

    /// Remove only the exact owner instance, never a same-session replacement.
    pub fn unregister(&self, owner: &JobOwner) -> bool {
        let mut owners = self.owners.lock().expect("owner directory lock poisoned");
        if owners
            .get(&owner.id)
            .is_some_and(|live| live.same_instance(owner))
        {
            owners.remove(&owner.id);
            true
        } else {
            false
        }
    }

    pub fn get(&self, id: &SessionId) -> Option<JobOwner> {
        self.owners
            .lock()
            .expect("owner directory lock poisoned")
            .get(id)
            .cloned()
    }

    fn clear(&self) {
        self.owners
            .lock()
            .expect("owner directory lock poisoned")
            .clear();
    }
}

/// Producer declaration passed to `LocalJobRegistry::start`.
pub struct JobSpec {
    pub kind: String,
    pub label: String,
    pub owner: Option<SessionId>,
    pub tool_call: Option<JobToolCall>,
    pub output_limit_bytes: Option<u64>,
    pub output: Vec<JobOutputSource>,
    pub run: Box<dyn FnOnce(JobHandle) -> Result<JobHooks, String> + Send>,
}

impl JobSpec {
    pub fn new(
        kind: impl Into<String>,
        label: impl Into<String>,
        run: impl FnOnce(JobHandle) -> Result<JobHooks, String> + Send + 'static,
    ) -> Self {
        Self {
            kind: kind.into(),
            label: label.into(),
            owner: None,
            tool_call: None,
            output_limit_bytes: None,
            output: Vec::new(),
            run: Box::new(run),
        }
    }
}

#[derive(Debug)]
struct JobShared {
    id: JobId,
    tool_call: Option<JobToolCall>,
    kind: String,
    label: String,
    output_limit_bytes: Option<u64>,
    owner: Option<JobOwner>,
    status: JobStatus,
    ring: OutputRing,
    model_cursor: u64,
    result_delivered: bool,
    progress: Option<String>,
    detail: Option<String>,
    exit_code: Option<f64>,
    result: Option<String>,
    started_at: u64,
    finished_at: Option<u64>,
    kill_reason: Option<String>,
    settle_cause: Option<JobSettleCause>,
    waiter_ids: HashSet<u64>,
    spill_paths: Vec<Option<String>>,
    registered: bool,
}

struct TrackedJob {
    shared: Arc<Mutex<JobShared>>,
    cancel: super::types::JobCancelHook,
    settled_tx: watch::Sender<bool>,
    pump: Mutex<Option<PumpHandle>>,
}

fn lock_shared(shared: &Arc<Mutex<JobShared>>) -> std::sync::MutexGuard<'_, JobShared> {
    shared.lock().expect("job state lock poisoned")
}

fn job_view(job: &JobShared) -> JobView {
    let mut seen = HashSet::new();
    let mut spill_paths = Vec::new();
    for path in job.spill_paths.iter().flatten() {
        if seen.insert(path.clone()) {
            spill_paths.push(path.clone());
        }
    }
    JobView {
        id: job.id.clone(),
        kind: job.kind.clone(),
        label: job.label.clone(),
        owner: job.owner.as_ref().map(|owner| owner.id.clone()),
        output_limit_bytes: job.output_limit_bytes,
        status: job.status,
        progress: job.progress.clone(),
        detail: job.detail.clone(),
        exit_code: job.exit_code,
        started_at: job.started_at,
        finished_at: job.finished_at,
        output: super::types::JobOutputCoordinates {
            total: job.ring.total,
            earliest: job.ring.earliest,
            spill_paths: (!spill_paths.is_empty()).then_some(spill_paths),
        },
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Writer {
    Producer,
    Pump,
}

/// Producer face of one registered job.
#[derive(Clone)]
pub struct JobHandle {
    id: JobId,
    shared: Arc<Mutex<JobShared>>,
    hub: JobEventHub,
    retain_bytes: u64,
    warn: WarnSink,
}

impl JobHandle {
    pub fn id(&self) -> &JobId {
        &self.id
    }

    /// Append one chunk to the output ring. Empty chunks are dropped without
    /// waking observers; post-settlement producer writes warn and drop.
    pub fn append(&self, text: impl Into<String>, options: Option<JobAppendOptions>) {
        self.append_with_writer(text.into(), options, Writer::Producer);
    }

    /// Replace the live progress line. Settlement clears it.
    pub fn update_progress(&self, line: impl Into<String>) {
        let line = line.into();
        let emission = {
            let mut job = lock_shared(&self.shared);
            if job.status.is_terminal() {
                (self.warn)(format!(
                    "jobs: progress update on settled job {} dropped",
                    job.id
                ));
                None
            } else {
                job.progress = Some(line);
                job.registered.then(|| (job_view(&job), job.owner.clone()))
            }
        };
        if let Some((view, owner)) = emission {
            emit_job_event(&self.hub, JobEvent::Progress { job: view }, owner.as_ref());
        }
    }

    fn append_with_writer(&self, text: String, options: Option<JobAppendOptions>, writer: Writer) {
        let emission = {
            let mut job = lock_shared(&self.shared);
            if job.status.is_terminal() {
                if writer == Writer::Producer {
                    (self.warn)(format!("jobs: append to settled job {} dropped", job.id));
                }
                None
            } else if !job.ring.append(&text, options, self.retain_bytes) {
                None
            } else if job.registered {
                Some((job.id.clone(), job.owner.clone(), job.ring.total))
            } else {
                None
            }
        };
        if let Some((id, owner, total)) = emission {
            emit_output_event(&self.hub, id, owner.as_ref(), total);
        }
    }
}

fn emit_job_event(hub: &JobEventHub, event: JobEvent, owner: Option<&JobOwner>) {
    hub.emit(
        event,
        owner.map(JobOwner::id),
        owner.and_then(JobOwner::scope),
    );
}

fn emit_output_event(hub: &JobEventHub, id: JobId, owner: Option<&JobOwner>, total: u64) {
    let event = JobEvent::Output {
        id,
        owner: owner.map(|owner| owner.id.clone()),
        total,
    };
    hub.emit(
        event,
        owner.map(JobOwner::id),
        owner.and_then(JobOwner::scope),
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum OwnerBucketKey {
    Unowned,
    Instance(Uuid),
}

fn owner_bucket_key(owner: Option<&JobOwner>) -> OwnerBucketKey {
    owner.map_or(OwnerBucketKey::Unowned, |owner| {
        OwnerBucketKey::Instance(owner.instance)
    })
}

#[derive(Default)]
struct RegistryState {
    order: Vec<JobId>,
    jobs: HashMap<JobId, Arc<TrackedJob>>,
    // Starting a producer is observable but does not commit its row until the
    // starter returns. Reserve an active slot across that window so concurrent
    // Rust callers cannot overrun a limit that was atomic in JavaScript.
    pending_active: HashMap<OwnerBucketKey, u64>,
}

impl RegistryState {
    fn insert(&mut self, job: Arc<TrackedJob>) {
        let id = lock_shared(&job.shared).id.clone();
        self.order.push(id.clone());
        self.jobs.insert(id, job);
    }

    fn remove(&mut self, id: &JobId) -> Option<Arc<TrackedJob>> {
        let removed = self.jobs.remove(id);
        if removed.is_some() {
            self.order.retain(|candidate| candidate != id);
        }
        removed
    }
}

static NEXT_WAITER_ID: AtomicU64 = AtomicU64::new(1);

/// The in-memory `jobs` registry.
#[derive(Clone)]
pub struct LocalJobRegistry {
    state: Arc<Mutex<RegistryState>>,
    layers: JobScopeLayers,
    hub: JobEventHub,
    owners: Option<OwnerDirectory>,
    config: ResolvedConfig,
    warn: WarnSink,
}

impl LocalJobRegistry {
    /// Construct with an owner directory and a fresh scope graph.
    pub fn new(config: Config) -> Result<Self, JobError> {
        Self::with_owner_directory(
            config,
            Some(OwnerDirectory::new()),
            ScopeGraph::new(),
            Arc::new(|message| dsh_prelude::tracing::warn!("{message}")),
        )
    }

    /// Construct against explicit integration facades. Passing `None` for the
    /// owner directory preserves the `JOB_OWNER_REGISTRY_UNAVAILABLE` seam.
    pub fn with_owner_directory(
        config: Config,
        owners: Option<OwnerDirectory>,
        graph: ScopeGraph,
        warn: WarnSink,
    ) -> Result<Self, JobError> {
        let config = config.resolve()?;
        let layers = JobScopeLayers::new(graph);
        let hub = JobEventHub::new(layers.clone(), warn.clone());
        Ok(Self {
            state: Arc::new(Mutex::new(RegistryState::default())),
            layers,
            hub,
            owners,
            config,
            warn,
        })
    }

    pub fn scope_graph(&self) -> ScopeGraph {
        self.layers.graph()
    }

    pub fn owner_directory(&self) -> Option<OwnerDirectory> {
        self.owners.clone()
    }

    /// Subscribe to lifecycle and output events. `scope` is the subscribing
    /// composition scope; use `None` for an unscoped registration.
    pub fn subscribe(
        &self,
        scope: Option<ScopeKey>,
        filter: JobEventFilter,
        listener: JobEventListener,
    ) -> EventSubscription {
        self.hub.subscribe(scope, filter, listener)
    }

    /// Attach a controller token in `scope`. A global (`None`) controller
    /// serves every owner; a scoped controller serves its composition chain.
    pub fn attach_controller(
        &self,
        scope: Option<ScopeKey>,
        name: impl Into<String>,
    ) -> ControllerRegistration {
        attach_controller(&self.layers, scope, name)
    }

    /// Register the live owner instance used for session-id resolution.
    pub fn register_owner(&self, owner: JobOwner) -> Result<(), JobError> {
        self.owners
            .as_ref()
            .ok_or_else(|| {
                JobError::coded(
                    JobErrorCode::OwnerRegistryUnavailable,
                    "background job ownership requires the agent registry (load @deepseek-ai/dsh-agent)",
                )
            })?
            .register(owner)
    }

    /// Preflight, start producer work, atomically register it, and return its id.
    pub fn start(&self, spec: JobSpec) -> Result<JobId, JobError> {
        let owner = self.resolve_owner(spec.owner.as_ref())?;
        if !self.serves_owner(owner.as_ref()) {
            return Err(JobError::coded(
                JobErrorCode::ControllerUnavailable,
                "background jobs unavailable: no job controller serves this agent (load @deepseek-ai/dsh-tool-jobs in its composition)",
            ));
        }
        if spec.kind.is_empty() {
            return Err(JobError::plain(
                "invalid job kind: expected a non-empty string",
            ));
        }
        if spec.label.is_empty() {
            return Err(JobError::plain(
                "invalid job label: expected a non-empty string",
            ));
        }
        if let Some(limit) = spec.output_limit_bytes
            && (limit == 0 || limit > MAX_SAFE_INTEGER)
        {
            return Err(JobError::plain(format!(
                "invalid outputLimitBytes: expected a positive safe integer, got {limit}"
            )));
        }

        let reservation = owner_bucket_key(owner.as_ref());
        if !self.reserve_active_slot(reservation, owner.as_ref()) {
            return Err(JobError::coded(
                JobErrorCode::LimitReached,
                format!(
                    "background job limit reached for this owner (limit: {}); use job_kill to stop an unneeded job, wait for it to finish, then retry",
                    self.config.max_concurrent_jobs_per_owner
                ),
            ));
        }

        let id = self.allocate_id(&spec.kind);
        let shared = Arc::new(Mutex::new(JobShared {
            id: id.clone(),
            tool_call: spec.tool_call.clone(),
            kind: spec.kind.clone(),
            label: spec.label.clone(),
            output_limit_bytes: spec.output_limit_bytes,
            owner: owner.clone(),
            status: JobStatus::Running,
            ring: OutputRing::new(),
            model_cursor: 0,
            result_delivered: false,
            progress: None,
            detail: None,
            exit_code: None,
            result: None,
            started_at: epoch_ms(),
            finished_at: None,
            kill_reason: None,
            settle_cause: None,
            waiter_ids: HashSet::new(),
            spill_paths: Vec::new(),
            registered: false,
        }));
        let handle = JobHandle {
            id: id.clone(),
            shared: shared.clone(),
            hub: self.hub.clone(),
            retain_bytes: self.config.retain_bytes,
            warn: self.warn.clone(),
        };

        let hooks = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            (spec.run)(handle.clone()).map_err(JobError::plain)
        }));
        let hooks = match hooks {
            Ok(Ok(hooks)) => hooks,
            Ok(Err(error)) => {
                self.release_active_slot(reservation);
                return Err(error);
            }
            Err(payload) => {
                self.release_active_slot(reservation);
                std::panic::resume_unwind(payload);
            }
        };
        let (settled_tx, _) = watch::channel(false);
        let tracked = Arc::new(TrackedJob {
            shared: shared.clone(),
            cancel: hooks.cancel.clone(),
            settled_tx,
            pump: Mutex::new(None),
        });

        // Binding registration is the commit: writes staged inside the starter
        // are already present and later handle calls emit normally.
        lock_shared(&shared).registered = true;
        {
            let mut state = self.state.lock().expect("job registry lock poisoned");
            state.insert(tracked.clone());
            Self::release_active_slot_in(&mut state, reservation);
        }
        self.record_session_event(&tracked, None);
        self.emit(
            JobEvent::Registered {
                job: self.view_tracked(&tracked),
            },
            owner.as_ref(),
        );

        let done_for_settlement: JobDoneFuture = hooks.done.clone();
        if !spec.output.is_empty() {
            let guarded = spec
                .output
                .into_iter()
                .map(|source| self.guard_source(id.clone(), source))
                .collect();
            let spill_shared = shared.clone();
            let pump_handle_for_sink = handle.clone();
            let sink = PumpSink::new(
                move |text, options| {
                    pump_handle_for_sink.append_with_writer(text, options, Writer::Pump);
                },
                move |index, path| {
                    let mut job = lock_shared(&spill_shared);
                    if job.spill_paths.len() <= index {
                        job.spill_paths.resize(index + 1, None);
                    }
                    job.spill_paths[index] = path;
                },
            );
            let done_for_until = hooks.done.clone();
            let terminal_rx = tracked.settled_tx.subscribe();
            let until = async move {
                tokio::select! {
                    biased;
                    _ = done_for_until => {}
                    _ = wait_for_terminal_signal(terminal_rx) => {}
                }
            };
            match start_pump(guarded, sink, self.config.pump_poll_ms as f64, until) {
                Ok(pump) => {
                    *tracked.pump.lock().expect("job pump lock poisoned") = Some(pump);
                }
                Err(error) => {
                    (self.warn)(format!(
                        "jobs: failed to start output pump for {id}: {error}"
                    ));
                }
            }
        }

        let registry = self.clone();
        let tracked_for_settlement = tracked.clone();
        tokio::spawn(async move {
            let producer_result = done_for_settlement.await;
            let pump = tracked_for_settlement
                .pump
                .lock()
                .expect("job pump lock poisoned")
                .clone();
            if let Some(pump) = pump {
                let _ = pump.done().await;
            }
            let (outcome, producer_reported) = match producer_result {
                Ok(outcome) => (outcome, true),
                Err(error) => {
                    let id = lock_shared(&tracked_for_settlement.shared).id.clone();
                    (registry.warn)(format!(
                        "jobs: job {id} producer done promise rejected (producer contract violation): {error}"
                    ));
                    (
                        JobOutcome {
                            status: super::types::JobOutcomeStatus::Failed,
                            detail: Some(error),
                            exit_code: None,
                            result: None,
                        },
                        false,
                    )
                }
            };
            let cause = lock_shared(&tracked_for_settlement.shared)
                .settle_cause
                .unwrap_or(JobSettleCause::Producer);
            registry.settle(&tracked_for_settlement, outcome, cause, producer_reported);
        });
        Ok(id)
    }

    /// List caller-owned and unowned jobs in registration order.
    pub fn list(&self, caller: Option<&SessionId>) -> Vec<JobView> {
        let jobs = {
            let state = self.state.lock().expect("job registry lock poisoned");
            state
                .order
                .iter()
                .filter_map(|id| state.jobs.get(id).cloned())
                .collect::<Vec<_>>()
        };
        jobs.into_iter()
            .filter(|job| {
                let shared = lock_shared(&job.shared);
                shared
                    .owner
                    .as_ref()
                    .is_none_or(|owner| Some(owner.id()) == caller)
            })
            .map(|job| self.view_tracked(&job))
            .collect()
    }

    /// Project one job without changing its cursor.
    pub fn get(&self, id: &JobId, caller: Option<&SessionId>) -> Result<JobView, JobError> {
        Ok(self.view_tracked(&self.expect(id, caller)?))
    }

    /// Consume output from the model cursor and advance it to the current total.
    pub fn read(&self, id: &JobId, caller: Option<&SessionId>) -> Result<JobRead, JobError> {
        let tracked = self.expect(id, caller)?;
        let mut job = lock_shared(&tracked.shared);
        let read = job.ring.read_from(job.model_cursor);
        job.model_cursor = job.ring.total;
        let result = if job.status.is_terminal() && !job.result_delivered {
            job.result.clone()
        } else {
            None
        };
        if result.is_some() {
            job.result_delivered = true;
        }
        if job.status.is_terminal() {
            job.ring.trim(self.config.settled_retain_bytes);
        }
        Ok(JobRead {
            chunks: read.chunks,
            lossy: read.lossy,
            result,
            job: job_view(&job),
        })
    }

    /// Read retained output at an absolute offset without moving the model cursor.
    pub fn read_at(
        &self,
        id: &JobId,
        from: u64,
        caller: Option<&SessionId>,
    ) -> Result<JobOutputRead, JobError> {
        let tracked = self.expect(id, caller)?;
        if from > MAX_SAFE_INTEGER {
            return Err(JobError::plain(format!(
                "invalid output read offset: expected a non-negative safe integer, got {from}"
            )));
        }
        Ok(lock_shared(&tracked.shared).ring.read_from(from))
    }

    /// Request cancellation and mark the job stopping.
    pub fn kill(
        &self,
        id: &JobId,
        caller: Option<&SessionId>,
        reason: Option<String>,
    ) -> Result<KillResult, JobError> {
        let tracked = self.expect(id, caller)?;
        if lock_shared(&tracked.shared).status.is_terminal() {
            return Ok(KillResult::AlreadyFinished);
        }
        // Cancel first so a producer error leaves lifecycle state unchanged.
        call_cancel(&tracked.cancel, reason.clone()).map_err(JobError::plain)?;
        let emission = {
            let mut job = lock_shared(&tracked.shared);
            if job.status.is_terminal() {
                None
            } else {
                job.status = JobStatus::Stopping;
                if let Some(reason) = reason {
                    job.kill_reason = Some(reason);
                }
                job.settle_cause = Some(JobSettleCause::Kill);
                Some((job_view(&job), job.owner.clone()))
            }
        };
        if let Some((view, owner)) = emission {
            emit_job_event(&self.hub, JobEvent::Stopping { job: view }, owner.as_ref());
        }
        Ok(KillResult::Requested)
    }

    /// Wait for settlement or timeout without cancelling the job.
    pub async fn wait(
        &self,
        id: &JobId,
        timeout_ms: f64,
        caller: Option<&SessionId>,
    ) -> Result<JobView, JobError> {
        self.wait_with_cancellation(id, timeout_ms, caller, std::future::pending::<()>())
            .await
    }

    /// Wait with an explicit cancellation future. Cancellation rejects only
    /// the wait; after settlement the terminal projection wins.
    pub async fn wait_with_cancellation<F>(
        &self,
        id: &JobId,
        timeout_ms: f64,
        caller: Option<&SessionId>,
        cancellation: F,
    ) -> Result<JobView, JobError>
    where
        F: std::future::Future + Send,
    {
        let tracked = self.expect(id, caller)?;
        if !timeout_ms.is_finite() || timeout_ms <= 0.0 {
            return Err(JobError::plain(format!(
                "invalid wait timeout: expected a positive number of milliseconds, got {}",
                json_number(timeout_ms)
            )));
        }
        if timeout_ms > MAX_TIMER_DELAY_MS {
            return Err(JobError::plain(
                "deadline timeoutMs must be a positive finite number no greater than 2147483647",
            ));
        }
        let mut settled_rx = tracked.settled_tx.subscribe();
        let waiter_id = NEXT_WAITER_ID.fetch_add(1, Ordering::Relaxed);
        {
            let mut job = lock_shared(&tracked.shared);
            if job.status.is_terminal() {
                return Ok(job_view(&job));
            }
            job.waiter_ids.insert(waiter_id);
        }
        let duration = std::time::Duration::from_secs_f64(timeout_ms / 1000.0);
        let mut cancellation = cancellation.boxed();
        enum Wake {
            Settled,
            Timeout,
            Cancelled,
        }
        let wake = tokio::select! {
            biased;
            _ = &mut cancellation => Wake::Cancelled,
            result = settled_rx.changed() => {
                if result.is_ok() { Wake::Settled } else { Wake::Settled }
            }
            _ = tokio::time::sleep(duration) => Wake::Timeout,
        };
        lock_shared(&tracked.shared).waiter_ids.remove(&waiter_id);
        match wake {
            Wake::Settled | Wake::Timeout => Ok(self.view_tracked(&tracked)),
            Wake::Cancelled => Err(JobError::wait_aborted()),
        }
    }

    /// Drop one settled job's record from the visible set and announce removal.
    pub fn remove(&self, id: &JobId, caller: Option<&SessionId>) -> Result<(), JobError> {
        let tracked = self.expect(id, caller)?;
        let status = lock_shared(&tracked.shared).status;
        if !status.is_terminal() {
            return Err(JobError::plain(format!(
                "job {id} is still {}; kill it and wait for settlement before removing it",
                status.as_str()
            )));
        }
        self.drop_jobs(vec![tracked]);
        Ok(())
    }

    /// Drain one exact owner instance: cancel live jobs, await settlement,
    /// and remove every owned record. Old cleanup cannot affect a same-session
    /// replacement because instance identity must match exactly.
    pub async fn dispose_owner(&self, owner: &JobOwner) {
        if let Some(directory) = &self.owners {
            directory.unregister(owner);
        }
        let owned = self.jobs_matching(|job| {
            job.owner
                .as_ref()
                .is_some_and(|candidate| candidate.same_instance(owner))
        });
        self.cancel_for_teardown(&owned, "owner disposed");
        for job in &owned {
            wait_for_terminal(job).await;
        }
        self.drop_jobs(owned);
    }

    /// Cancel live jobs, await settlement, drop every record, and detach the
    /// owner directory facade. Throwing cancels force-fail only their records.
    pub async fn dispose_all(&self) {
        let all = {
            let state = self.state.lock().expect("job registry lock poisoned");
            state.jobs.values().cloned().collect::<Vec<_>>()
        };
        self.cancel_for_teardown(&all, "jobs service disposed");
        for job in &all {
            wait_for_terminal(job).await;
        }
        self.drop_jobs(all);
        if let Some(directory) = &self.owners {
            directory.clear();
        }
    }

    fn resolve_owner(&self, session: Option<&SessionId>) -> Result<Option<JobOwner>, JobError> {
        let Some(session) = session else {
            return Ok(None);
        };
        let Some(directory) = &self.owners else {
            return Err(JobError::coded(
                JobErrorCode::OwnerRegistryUnavailable,
                "background job ownership requires the agent registry (load @deepseek-ai/dsh-agent)",
            ));
        };
        let Some(owner) = directory.get(session) else {
            return Err(JobError::coded(
                JobErrorCode::OwnerNotLive,
                format!(
                    "session \"{session}\" has no live agent (background job owner must be live)"
                ),
            ));
        };
        Ok(Some(owner))
    }

    fn serves_owner(&self, owner: Option<&JobOwner>) -> bool {
        self.layers.serves(owner.and_then(JobOwner::scope))
    }

    fn release_active_slot_in(state: &mut RegistryState, key: OwnerBucketKey) {
        if let Some(count) = state.pending_active.get_mut(&key) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                state.pending_active.remove(&key);
            }
        }
    }

    fn release_active_slot(&self, key: OwnerBucketKey) {
        let mut state = self.state.lock().expect("job registry lock poisoned");
        Self::release_active_slot_in(&mut state, key);
    }

    fn reserve_active_slot(&self, key: OwnerBucketKey, owner: Option<&JobOwner>) -> bool {
        let mut state = self.state.lock().expect("job registry lock poisoned");
        let active = state
            .jobs
            .values()
            .filter(|job| {
                let shared = lock_shared(&job.shared);
                let same_owner = match (&shared.owner, owner) {
                    (None, None) => true,
                    (Some(actual), Some(expected)) => actual.same_instance(expected),
                    _ => false,
                };
                same_owner && matches!(shared.status, JobStatus::Running | JobStatus::Stopping)
            })
            .count() as u64;
        let pending = state.pending_active.get(&key).copied().unwrap_or(0);
        if active + pending >= self.config.max_concurrent_jobs_per_owner {
            return false;
        }
        *state.pending_active.entry(key).or_insert(0) += 1;
        true
    }

    fn allocate_id(&self, kind: &str) -> JobId {
        loop {
            let raw = Uuid::new_v4().simple().to_string();
            let id = JobId::new(format!("{kind}-{}", &raw[..16]));
            if !self
                .state
                .lock()
                .expect("job registry lock poisoned")
                .jobs
                .contains_key(&id)
            {
                return id;
            }
        }
    }

    fn expect(&self, id: &JobId, caller: Option<&SessionId>) -> Result<Arc<TrackedJob>, JobError> {
        let job = self
            .state
            .lock()
            .expect("job registry lock poisoned")
            .jobs
            .get(id)
            .cloned()
            .ok_or_else(|| JobError::coded(JobErrorCode::NotFound, format!("unknown job {id}")))?;
        let owner_id = lock_shared(&job.shared)
            .owner
            .as_ref()
            .map(|owner| owner.id.clone());
        if let Some(owner_id) = owner_id
            && Some(&owner_id) != caller
        {
            return Err(JobError::coded(
                JobErrorCode::ForeignSession,
                format!(
                    "job {} belongs to another session",
                    lock_shared(&job.shared).id
                ),
            ));
        }
        Ok(job)
    }

    fn view_tracked(&self, tracked: &Arc<TrackedJob>) -> JobView {
        job_view(&lock_shared(&tracked.shared))
    }

    fn emit(&self, event: JobEvent, owner: Option<&JobOwner>) {
        emit_job_event(&self.hub, event, owner);
    }

    fn record_session_event(
        &self,
        tracked: &Arc<TrackedJob>,
        settlement: Option<SettlementRecord>,
    ) {
        let settled = settlement.is_some();
        let (owner, data) = {
            let job = lock_shared(&tracked.shared);
            let Some(owner) = job.owner.clone() else {
                return;
            };
            let mut data = Map::new();
            data.insert("jobId".to_owned(), json!(job.id));
            data.insert("owner".to_owned(), json!(owner.id));
            data.insert("kind".to_owned(), json!(job.kind));
            data.insert("label".to_owned(), json!(job.label));
            data.insert("startedAt".to_owned(), json!(job.started_at));
            if let Some(tool_call) = &job.tool_call {
                data.insert("toolCall".to_owned(), json!(tool_call));
            }
            if let Some(settlement) = settlement {
                data.insert("finishedAt".to_owned(), json!(settlement.finished_at));
                data.insert("status".to_owned(), json!(settlement.status));
                data.insert("cause".to_owned(), json!(settlement.cause.as_str()));
                data.insert(
                    "producerReported".to_owned(),
                    json!(settlement.producer_reported),
                );
                if let Some(detail) = settlement.detail {
                    data.insert("detail".to_owned(), json!(detail));
                }
            }
            (owner, Value::Object(data))
        };
        let kind = if settled {
            "job/settled"
        } else {
            "job/registered"
        };
        let id = lock_shared(&tracked.shared).id.clone();
        if let Err(error) = (owner.append_event)(kind, data) {
            (self.warn)(format!(
                "jobs: failed to record lifecycle for {id}: {error}"
            ));
        }
    }

    fn guard_source(&self, id: JobId, source: JobOutputSource) -> JobOutputSource {
        let channel = source.channel;
        let mut read = source.read;
        let mut failed = false;
        let warn = self.warn.clone();
        JobOutputSource::new(channel, move |from_byte| {
            if failed {
                return Ok(super::types::JobSourceRead {
                    text: String::new(),
                    next_offset: from_byte,
                    lossy: false,
                    spill_path: None,
                });
            }
            match read(from_byte) {
                Ok(value) => Ok(value),
                Err(error) => {
                    failed = true;
                    (warn)(format!(
                        "jobs: output source for {id} failed; its stream stops here: {error}"
                    ));
                    Ok(super::types::JobSourceRead {
                        text: String::new(),
                        next_offset: from_byte,
                        lossy: false,
                        spill_path: None,
                    })
                }
            }
        })
    }

    fn settle(
        &self,
        tracked: &Arc<TrackedJob>,
        outcome: JobOutcome,
        cause: JobSettleCause,
        producer_reported: bool,
    ) {
        let (owner, settlement_record) = {
            let mut job = lock_shared(&tracked.shared);
            if job.status.is_terminal() {
                return;
            }
            let status = outcome.status.as_job_status();
            job.status = status;
            if outcome.status == super::types::JobOutcomeStatus::Killed && job.kill_reason.is_some()
            {
                let kill_reason = job.kill_reason.clone().expect("checked kill reason");
                job.detail = Some(match outcome.detail.clone() {
                    Some(detail) => format!("{detail}; {kill_reason}"),
                    None => kill_reason,
                });
            } else if outcome.detail.is_some() {
                job.detail = outcome.detail.clone();
            }
            job.progress = None;
            job.exit_code = outcome.exit_code;
            job.result = outcome.result.clone();
            job.finished_at = Some(epoch_ms());
            let settlement_record = SettlementRecord {
                finished_at: job.finished_at.expect("settlement assigned"),
                status: outcome.status,
                cause,
                producer_reported,
                detail: job.detail.clone(),
            };
            (job.owner.clone(), settlement_record)
        };
        // The durable settlement sees the terminal record before the ring is
        // reduced; the ring trim is the next synchronous mutation after the
        // append attempt, matching the TypeScript operation order.
        self.record_session_event(tracked, Some(settlement_record));

        let (view, owner, awaited) = {
            let mut job = lock_shared(&tracked.shared);
            let trim_to = self
                .config
                .settled_retain_bytes
                .max(job.ring.total.saturating_sub(job.model_cursor));
            job.ring.trim(trim_to);
            let awaited = !job.waiter_ids.is_empty();
            job.waiter_ids.clear();
            (job_view(&job), job.owner.clone().or(owner), awaited)
        };
        let _ = tracked.settled_tx.send(true);
        let owner_for_event = owner.clone();
        self.emit(
            JobEvent::Settled {
                job: view.clone(),
                cause,
                awaited,
            },
            owner_for_event.as_ref(),
        );
        let (id, total) = {
            let job = lock_shared(&tracked.shared);
            (job.id.clone(), job.ring.total)
        };
        emit_output_event(&self.hub, id, owner.as_ref(), total);
    }

    fn jobs_matching(&self, predicate: impl Fn(&JobShared) -> bool) -> Vec<Arc<TrackedJob>> {
        let jobs = {
            let state = self.state.lock().expect("job registry lock poisoned");
            state.jobs.values().cloned().collect::<Vec<_>>()
        };
        jobs.into_iter()
            .filter(|job| predicate(&lock_shared(&job.shared)))
            .collect()
    }

    fn drop_jobs(&self, jobs: Vec<Arc<TrackedJob>>) {
        for job in jobs {
            let removed = self
                .state
                .lock()
                .expect("job registry lock poisoned")
                .remove(&lock_shared(&job.shared).id);
            if let Some(removed) = removed {
                let view = self.view_tracked(&removed);
                let owner = lock_shared(&removed.shared).owner.clone();
                self.emit(JobEvent::Removed { job: view }, owner.as_ref());
            }
        }
    }

    fn cancel_for_teardown(&self, jobs: &[Arc<TrackedJob>], reason: &str) {
        for job in jobs {
            {
                let mut shared = lock_shared(&job.shared);
                if shared.status.is_terminal() {
                    continue;
                }
                shared.settle_cause = Some(JobSettleCause::Teardown);
            }
            match call_cancel(&job.cancel, Some(reason.to_owned())) {
                Ok(()) => {
                    let emission = {
                        let mut shared = lock_shared(&job.shared);
                        if shared.status.is_terminal() {
                            None
                        } else {
                            shared.status = JobStatus::Stopping;
                            Some((job_view(&shared), shared.owner.clone()))
                        }
                    };
                    if let Some((view, owner)) = emission {
                        emit_job_event(&self.hub, JobEvent::Stopping { job: view }, owner.as_ref());
                    }
                }
                Err(error) => {
                    let id = lock_shared(&job.shared).id.clone();
                    let detail =
                        format!("cancel threw during teardown; work may be orphaned: {error}");
                    (self.warn)(format!(
                        "jobs: cancel of {id} threw during teardown; job record forced failed and work may be orphaned: {error}"
                    ));
                    self.settle(
                        job,
                        JobOutcome {
                            status: super::types::JobOutcomeStatus::Failed,
                            detail: Some(detail),
                            exit_code: None,
                            result: None,
                        },
                        JobSettleCause::Teardown,
                        false,
                    );
                }
            }
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum KillResult {
    Requested,
    AlreadyFinished,
}

struct SettlementRecord {
    finished_at: u64,
    status: super::types::JobOutcomeStatus,
    cause: JobSettleCause,
    producer_reported: bool,
    detail: Option<String>,
}

fn call_cancel(cancel: &super::types::JobCancelHook, reason: Option<String>) -> Result<(), String> {
    let mut guard = cancel
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    (guard)(reason)
}

async fn wait_for_terminal_signal(mut receiver: watch::Receiver<bool>) {
    if *receiver.borrow() {
        return;
    }
    while receiver.changed().await.is_ok() {
        if *receiver.borrow() {
            return;
        }
    }
}

async fn wait_for_terminal(tracked: &Arc<TrackedJob>) {
    if lock_shared(&tracked.shared).status.is_terminal() {
        return;
    }
    wait_for_terminal_signal(tracked.settled_tx.subscribe()).await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::tokio::sync::oneshot;
    use std::time::Duration;

    struct ProducerParts {
        spec: JobSpec,
        settle: oneshot::Sender<JobOutcome>,
        cancels: Arc<Mutex<Vec<Option<String>>>>,
    }

    fn build_producer(
        mut cancel: impl FnMut(Option<String>) -> Result<(), String> + Send + 'static,
    ) -> ProducerParts {
        let (settle, done) = oneshot::channel::<JobOutcome>();
        let hooks = JobHooks::new(move |reason| cancel(reason), async move {
            match done.await {
                Ok(outcome) => Ok(outcome),
                Err(error) => Err(error.to_string()),
            }
        });
        let spec = JobSpec::new("bash", "sleep 60", move |_| Ok(hooks));
        ProducerParts {
            spec,
            settle,
            cancels: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn producer() -> ProducerParts {
        let cancels = Arc::new(Mutex::new(Vec::new()));
        let cancel_log = cancels.clone();
        let mut parts = build_producer(move |reason| {
            cancel_log.lock().unwrap().push(reason);
            Ok(())
        });
        parts.cancels = cancels;
        parts
    }

    fn harness(config: Config) -> LocalJobRegistry {
        let registry = LocalJobRegistry::new(config).unwrap();
        registry.attach_controller(None, "test-controller");
        registry
    }

    fn collect_events(
        registry: &LocalJobRegistry,
    ) -> (Arc<Mutex<Vec<JobEvent>>>, EventSubscription) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let writer = events.clone();
        let subscription = registry.subscribe(
            None,
            JobEventFilter::OwnersAll,
            Arc::new(move |event| writer.lock().unwrap().push(event)),
        );
        (events, subscription)
    }

    fn register_owner(
        registry: &LocalJobRegistry,
        id: &str,
        scope: Option<ScopeKey>,
    ) -> (JobOwner, Arc<Mutex<Vec<(String, Value)>>>) {
        let records = Arc::new(Mutex::new(Vec::new()));
        let recorder = records.clone();
        let owner = JobOwner::new(
            SessionId::from(id),
            scope,
            Arc::new(move |kind, data| {
                recorder.lock().unwrap().push((kind.to_owned(), data));
                Ok(())
            }),
        );
        registry.register_owner(owner.clone()).unwrap();
        (owner, records)
    }

    fn outcome(status: super::super::types::JobOutcomeStatus) -> JobOutcome {
        JobOutcome {
            status,
            detail: None,
            exit_code: None,
            result: None,
        }
    }

    #[tokio::test]
    async fn start_refuses_when_no_controller_and_validates_identity() {
        let registry = LocalJobRegistry::new(Config::default()).unwrap();
        let err = registry.start(producer().spec).unwrap_err();
        assert_eq!(err.code, Some(JobErrorCode::ControllerUnavailable));
        assert!(
            err.message
                .contains("background jobs unavailable: no job controller serves this agent")
        );

        let registry = harness(Config::default());
        let mut empty_kind = producer();
        empty_kind.spec.kind.clear();
        assert!(
            registry
                .start(empty_kind.spec)
                .unwrap_err()
                .message
                .contains("invalid job kind")
        );
        let mut empty_label = producer();
        empty_label.spec.label.clear();
        assert!(
            registry
                .start(empty_label.spec)
                .unwrap_err()
                .message
                .contains("invalid job label")
        );
        let mut bad_limit = producer();
        bad_limit.spec.output_limit_bytes = Some(0);
        assert!(
            registry
                .start(bad_limit.spec)
                .unwrap_err()
                .message
                .contains("invalid outputLimitBytes")
        );
    }

    #[tokio::test]
    async fn staged_writes_settlement_result_and_events_match_lifecycle() {
        let registry = harness(Config::default());
        let (events, _subscription) = collect_events(&registry);
        let mut parts = producer();
        let run = std::mem::replace(
            &mut parts.spec.run,
            Box::new(|_| unreachable!("replaced twice")),
        );
        parts.spec.run = Box::new(move |handle| {
            handle.append("staged", None);
            handle.update_progress("half");
            run(handle)
        });
        let id = registry.start(parts.spec).unwrap();
        assert!(id.as_str().starts_with("bash-"));
        assert_eq!(id.as_str().len(), "bash-".len() + 16);
        assert_eq!(registry.read_at(&id, 0, None).unwrap().chunks.len(), 1);
        assert!(
            events
                .lock()
                .unwrap()
                .iter()
                .all(|event| event.event_type() == "registered")
        );

        parts
            .settle
            .send(JobOutcome {
                status: super::super::types::JobOutcomeStatus::Completed,
                detail: Some("done".to_owned()),
                exit_code: Some(0.0),
                result: Some("result text".to_owned()),
            })
            .unwrap();
        let view = registry.wait(&id, 1000.0, None).await.unwrap();
        assert_eq!(view.status, JobStatus::Completed);
        assert_eq!(view.detail.as_deref(), Some("done"));
        assert!(view.progress.is_none());

        let first = registry.read(&id, None).unwrap();
        assert_eq!(first.result.as_deref(), Some("result text"));
        let second = registry.read(&id, None).unwrap();
        assert!(second.result.is_none());

        let kinds: Vec<&'static str> = events
            .lock()
            .unwrap()
            .iter()
            .map(JobEvent::event_type)
            .collect();
        assert_eq!(kinds, vec!["registered", "settled", "output"]);
    }

    #[tokio::test]
    async fn exact_owner_buckets_and_access_fencing() {
        let registry = harness(Config {
            max_concurrent_jobs_per_owner: Some(1.0),
            ..Config::default()
        });
        let (alice, _) = register_owner(&registry, "alice", None);
        let mut owned = producer();
        owned.spec.owner = Some(alice.id().clone());
        let owned_id = registry.start(owned.spec).unwrap();

        let foreign = registry
            .get(&owned_id, Some(&SessionId::from("bob")))
            .unwrap_err();
        assert_eq!(foreign.code, Some(JobErrorCode::ForeignSession));
        assert!(registry.get(&owned_id, None).is_err());
        assert!(
            registry
                .get(&owned_id, Some(&SessionId::from("alice")))
                .is_ok()
        );

        let mut replacement = producer();
        replacement.spec.owner = Some(alice.id().clone());
        let limited = registry.start(replacement.spec).unwrap_err();
        assert_eq!(limited.code, Some(JobErrorCode::LimitReached));

        // The unowned bucket is separate from every exact-owner bucket.
        let unowned = producer();
        assert!(registry.start(unowned.spec).is_ok());
        assert_eq!(registry.list(None).len(), 1);
        assert_eq!(registry.list(Some(&SessionId::from("alice"))).len(), 2);

        owned
            .settle
            .send(outcome(super::super::types::JobOutcomeStatus::Completed))
            .unwrap();
        registry
            .wait(&owned_id, 1000.0, Some(&SessionId::from("alice")))
            .await
            .unwrap();
        let replacement = producer();
        let mut replacement = replacement;
        replacement.spec.owner = Some(alice.id().clone());
        assert!(registry.start(replacement.spec).is_ok());
    }

    #[tokio::test]
    async fn kill_merges_reason_only_into_killed_settlement() {
        let registry = harness(Config::default());
        let (events, _subscription) = collect_events(&registry);
        let parts = producer();
        let id = registry.start(parts.spec).unwrap();
        assert_eq!(
            registry
                .kill(&id, None, Some("cancelled by the user".to_owned()))
                .unwrap(),
            KillResult::Requested
        );
        assert_eq!(
            *parts.cancels.lock().unwrap(),
            vec![Some("cancelled by the user".to_owned())]
        );
        parts
            .settle
            .send(JobOutcome {
                status: super::super::types::JobOutcomeStatus::Killed,
                detail: Some("signal: SIGTERM".to_owned()),
                exit_code: None,
                result: None,
            })
            .unwrap();
        let view = registry.wait(&id, 1000.0, None).await.unwrap();
        assert_eq!(
            view.detail.as_deref(),
            Some("signal: SIGTERM; cancelled by the user")
        );
        assert!(events.lock().unwrap().iter().any(|event| matches!(
            event,
            JobEvent::Settled {
                cause: JobSettleCause::Kill,
                ..
            }
        )));
    }

    #[tokio::test]
    async fn wait_releases_before_settled_event_and_reports_awaited() {
        let registry = harness(Config::default());
        let (events, _subscription) = collect_events(&registry);
        let parts = producer();
        let id = registry.start(parts.spec).unwrap();
        let waiter_registry = registry.clone();
        let waiter_id = id.clone();
        let waiter =
            tokio::spawn(async move { waiter_registry.wait(&waiter_id, 1000.0, None).await });
        tokio::task::yield_now().await;
        parts
            .settle
            .send(outcome(super::super::types::JobOutcomeStatus::Completed))
            .unwrap();
        let view = waiter.await.unwrap().unwrap();
        assert_eq!(view.status, JobStatus::Completed);
        assert!(
            events
                .lock()
                .unwrap()
                .iter()
                .any(|event| matches!(event, JobEvent::Settled { awaited: true, .. }))
        );

        let timeout_parts = producer();
        let timeout_id = registry.start(timeout_parts.spec).unwrap();
        let live = registry.wait(&timeout_id, 1.0, None).await.unwrap();
        assert_eq!(live.status, JobStatus::Running);
    }

    #[tokio::test]
    async fn owner_disposal_cancels_awaits_and_removes_owned_rows() {
        let registry = harness(Config::default());
        let (events, _subscription) = collect_events(&registry);
        let (owner, _) = register_owner(&registry, "alice", None);
        let mut parts = producer();
        parts.spec.owner = Some(owner.id().clone());
        let id = registry.start(parts.spec).unwrap();

        let disposal_registry = registry.clone();
        let disposal_owner = owner.clone();
        let disposal =
            tokio::spawn(async move { disposal_registry.dispose_owner(&disposal_owner).await });
        tokio::task::yield_now().await;
        assert_eq!(
            *parts.cancels.lock().unwrap(),
            vec![Some("owner disposed".to_owned())]
        );
        parts
            .settle
            .send(outcome(super::super::types::JobOutcomeStatus::Killed))
            .unwrap();
        disposal.await.unwrap();
        assert!(registry.list(Some(owner.id())).is_empty());
        assert!(events.lock().unwrap().iter().any(|event| matches!(
            event,
            JobEvent::Settled {
                cause: JobSettleCause::Teardown,
                ..
            }
        )));
        assert!(events.lock().unwrap().iter().any(|event| matches!(
            event,
            JobEvent::Removed { job } if job.id == id
        )));
    }

    #[tokio::test]
    async fn throwing_teardown_cancel_force_fails_without_waiting_for_producer() {
        let warnings = Arc::new(Mutex::new(Vec::new()));
        let warning_writer = warnings.clone();
        let registry = LocalJobRegistry::with_owner_directory(
            Config::default(),
            Some(OwnerDirectory::new()),
            ScopeGraph::new(),
            Arc::new(move |message| warning_writer.lock().unwrap().push(message)),
        )
        .unwrap();
        registry.attach_controller(None, "test-controller");
        let (events, _subscription) = collect_events(&registry);
        let parts = build_producer(|_| Err("cancel boom".to_owned()));
        registry.start(parts.spec).unwrap();
        registry.dispose_all().await;
        assert!(warnings.lock().unwrap().iter().any(|message| {
            message.contains("job record forced failed and work may be orphaned")
        }));
        assert!(events.lock().unwrap().iter().any(|event| matches!(
            event,
            JobEvent::Settled { cause: JobSettleCause::Teardown, job, .. }
                if job.status == JobStatus::Failed
                    && job.detail.as_deref().is_some_and(|detail| detail.contains("cancel threw during teardown"))
        )));
    }

    #[tokio::test]
    async fn pull_sources_pump_spill_and_final_drain_before_settlement() {
        let registry = harness(Config {
            pump_poll_ms: Some(1.0),
            ..Config::default()
        });
        let reads = Arc::new(Mutex::new(std::collections::VecDeque::from([
            ("first".to_owned(), Some("/spill/out.log".to_owned())),
            ("last".to_owned(), Some("/spill/out.log".to_owned())),
        ])));
        let read_state = reads.clone();
        let source = JobOutputSource::new(None, move |_| {
            let next = read_state.lock().unwrap().pop_front();
            let (text, spill_path) = next.unwrap_or((String::new(), None));
            Ok(super::super::types::JobSourceRead {
                text,
                next_offset: 0,
                lossy: false,
                spill_path,
            })
        });
        let mut parts = producer();
        parts.spec.output = vec![source];
        let id = registry.start(parts.spec).unwrap();
        for _ in 0..20 {
            if registry.read_at(&id, 0, None).unwrap().next > 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        assert!(registry.read_at(&id, 0, None).unwrap().next > 0);
        parts
            .settle
            .send(outcome(super::super::types::JobOutcomeStatus::Completed))
            .unwrap();
        registry.wait(&id, 1000.0, None).await.unwrap();
        let read = registry.read_at(&id, 0, None).unwrap();
        let text: String = read
            .chunks
            .iter()
            .map(|chunk| chunk.text.as_str())
            .collect();
        assert!(text.contains("first"));
        assert!(text.contains("last"));
        assert_eq!(
            registry.get(&id, None).unwrap().output.spill_paths,
            Some(vec!["/spill/out.log".to_owned()])
        );
    }

    #[tokio::test]
    async fn owned_lifecycle_records_precede_live_events() {
        let registry = harness(Config::default());
        let (owner, records) = register_owner(&registry, "alice", None);
        let mut parts = producer();
        parts.spec.owner = Some(owner.id().clone());
        parts.spec.tool_call = Some(JobToolCall {
            call_id: "call-1".to_owned(),
            root_call_id: "root-1".to_owned(),
        });
        let id = registry.start(parts.spec).unwrap();
        parts
            .settle
            .send(outcome(super::super::types::JobOutcomeStatus::Failed))
            .unwrap();
        registry.wait(&id, 1000.0, Some(owner.id())).await.unwrap();
        let records = records.lock().unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].0, "job/registered");
        assert_eq!(records[1].0, "job/settled");
        assert_eq!(records[0].1["jobId"], json!(id));
        assert_eq!(records[0].1["toolCall"]["callId"], json!("call-1"));
        assert_eq!(records[1].1["cause"], json!("producer"));
        assert_eq!(records[1].1["producerReported"], json!(true));
    }
}
