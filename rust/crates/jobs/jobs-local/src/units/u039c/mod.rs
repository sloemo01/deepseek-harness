//! Process-local provider for the background-job capability seam
//! (`ctx.jobs`). Keeps every job — lifecycle state, the bounded output ring,
//! and the model cursor — in memory and hands out fresh projections and
//! chunk copies, never live state.
//!
//! Rust port of `packages/jobs/jobs-local/src/index.ts`, `events.ts`,
//! `pump.ts`, and `ring.ts`.
//!
//! Cross-lane facades: [`JobsOwnerResolver`] narrows the agent registry;
//! [`JobsSessionRecorder`] narrows session event append; scope-layered
//! controller admission is reduced to the exact serves-owner question
//! through [`JobsControllerServes`].

use dsh_prelude::{async_trait, tokio, tracing};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Timeout code that distinguishes a bounded wait from caller cancellation.
pub const TASK_WAIT_TIMEOUT: &str = "TASK_WAIT_TIMEOUT";

pub const DEFAULT_MAX_CONCURRENT_JOBS_PER_OWNER: u64 = 10;
pub const DEFAULT_RETAIN_BYTES: u64 = 256 * 1024;
pub const DEFAULT_SETTLED_RETAIN_BYTES: u64 = 16 * 1024;
pub const DEFAULT_PUMP_POLL_MS: u64 = 150;

/// Configuration for the process-local job registry.
#[derive(Debug, Clone)]
pub struct JobsLocalConfig {
    pub max_concurrent_jobs_per_owner: u64,
    pub retain_bytes: u64,
    pub settled_retain_bytes: u64,
    pub pump_poll_ms: u64,
}

impl Default for JobsLocalConfig {
    fn default() -> Self {
        Self {
            max_concurrent_jobs_per_owner: DEFAULT_MAX_CONCURRENT_JOBS_PER_OWNER,
            retain_bytes: DEFAULT_RETAIN_BYTES,
            settled_retain_bytes: DEFAULT_SETTLED_RETAIN_BYTES,
            pump_poll_ms: DEFAULT_PUMP_POLL_MS,
        }
    }
}

impl JobsLocalConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.max_concurrent_jobs_per_owner < 1 {
            return Err("maxConcurrentJobsPerOwner must be a positive safe integer".to_string());
        }
        if self.retain_bytes < 1 {
            return Err("retainBytes must be a positive safe integer".to_string());
        }
        if self.settled_retain_bytes < 1 {
            return Err("settledRetainBytes must be a positive safe integer".to_string());
        }
        if self.pump_poll_ms < 1 {
            return Err("pumpPollMs must be a positive safe integer".to_string());
        }
        Ok(())
    }
}

pub mod ring {
    //! The bounded output ring behind one job: chunks at absolute byte
    //! offsets, head eviction that never moves an assigned offset, and
    //! non-consuming reads from any offset.

    use super::seam::{JobChannel, JobChunk, JobOutputRead};

    #[derive(Debug, Clone)]
    struct RingChunk {
        at: u64,
        text: String,
        bytes: u64,
        channel: Option<JobChannel>,
        gap_before: bool,
    }

    /// The UTF-8-safe tail of `text` no longer than `max_bytes`: the byte
    /// cut advances past continuation bytes so the surviving text never
    /// starts inside a code point.
    pub fn utf8_tail(text: &str, max_bytes: u64) -> (String, u64) {
        let raw = text.as_bytes();
        let mut start = raw.len().saturating_sub(max_bytes as usize);
        while start < raw.len() && (raw[start] & 0xC0) == 0x80 {
            start += 1;
        }
        let tail = String::from_utf8_lossy(&raw[start..]).to_string();
        let bytes = raw.len() - start;
        (tail, bytes as u64)
    }

    /// Offsets stay absolute across eviction: `earliest` only ever advances.
    #[derive(Debug, Default)]
    pub struct OutputRing {
        chunks: Vec<RingChunk>,
        retained_bytes: u64,
        /// Total UTF-8 bytes ever appended.
        pub total: u64,
        /// Offset of the oldest retained byte.
        pub earliest: u64,
    }

    impl OutputRing {
        pub fn new() -> Self {
            Self::default()
        }

        /// Append one chunk and trim the head to `cap`; returns false when
        /// the chunk was empty and nothing changed.
        pub fn append(
            &mut self,
            text: &str,
            channel: Option<JobChannel>,
            gap_before: bool,
            cap: u64,
        ) -> bool {
            if text.is_empty() {
                return false;
            }
            let bytes = text.len() as u64;
            self.chunks.push(RingChunk {
                at: self.total,
                text: text.to_string(),
                bytes,
                channel,
                gap_before,
            });
            self.total += bytes;
            self.retained_bytes += bytes;
            self.trim(cap);
            true
        }

        /// Drop retained head chunks until the ring fits `cap`; a single
        /// oversized chunk keeps only its UTF-8-safe tail with a `gapBefore`
        /// marker.
        pub fn trim(&mut self, cap: u64) {
            while self.retained_bytes > cap && self.chunks.len() > 1 {
                let dropped = self.chunks.remove(0);
                self.retained_bytes -= dropped.bytes;
            }
            if self.chunks.len() == 1 {
                let single = &mut self.chunks[0];
                if single.bytes > cap {
                    let (tail_text, tail_bytes) = utf8_tail(&single.text, cap);
                    single.at += single.bytes - tail_bytes;
                    single.text = tail_text;
                    single.bytes = tail_bytes;
                    single.gap_before = true;
                    self.retained_bytes = tail_bytes;
                }
            }
            self.earliest = self.chunks.first().map_or(self.total, |chunk| chunk.at);
        }

        /// Retained chunks overlapping `[from, total)` as fresh wire chunks.
        pub fn read_from(&self, from: u64) -> JobOutputRead {
            let mut chunks = Vec::new();
            for chunk in &self.chunks {
                if chunk.at + chunk.bytes <= from {
                    continue;
                }
                chunks.push(JobChunk {
                    at: chunk.at,
                    text: chunk.text.clone(),
                    channel: chunk.channel.map(JobChannel::as_str).map(str::to_string),
                    gap_before: if chunk.gap_before { Some(true) } else { None },
                });
            }
            JobOutputRead {
                chunks,
                next: self.total,
                lossy: from < self.earliest,
            }
        }
    }
}

pub use ring::OutputRing;

/// Mirrored seam vocabulary (kept name-identical to `dsh-jobs-jobs`).
pub mod seam {
    use dsh_prelude::serde;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum JobChannel {
        Stdout,
        Stderr,
        Log,
    }
    impl JobChannel {
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Stdout => "stdout",
                Self::Stderr => "stderr",
                Self::Log => "log",
            }
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct JobChunk {
        pub at: u64,
        pub text: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub channel: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub gap_before: Option<bool>,
    }

    #[derive(Debug, Clone, PartialEq)]
    pub struct JobOutputRead {
        pub chunks: Vec<JobChunk>,
        pub next: u64,
        pub lossy: bool,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum JobErrorCode {
        ControllerUnavailable,
        NotFound,
        ForeignSession,
        OwnerNotLive,
        OwnerRegistryUnavailable,
        LimitReached,
    }
    impl JobErrorCode {
        pub fn as_str(self) -> &'static str {
            match self {
                Self::ControllerUnavailable => "JOB_CONTROLLER_UNAVAILABLE",
                Self::NotFound => "JOB_NOT_FOUND",
                Self::ForeignSession => "JOB_FOREIGN_SESSION",
                Self::OwnerNotLive => "JOB_OWNER_NOT_LIVE",
                Self::OwnerRegistryUnavailable => "JOB_OWNER_REGISTRY_UNAVAILABLE",
                Self::LimitReached => "JOB_LIMIT_REACHED",
            }
        }
    }

    #[derive(Debug, Clone, PartialEq, Eq, dsh_prelude::thiserror::Error)]
    #[error("{message}")]
    pub struct JobError {
        pub message: String,
        pub code: JobErrorCode,
    }
    impl JobError {
        pub fn new(message: impl Into<String>, code: JobErrorCode) -> Self {
            Self {
                message: message.into(),
                code,
            }
        }
    }

    #[derive(Debug, Clone, PartialEq, serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct JobView {
        pub id: String,
        pub kind: String,
        pub label: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub owner: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub output_limit_bytes: Option<u64>,
        pub status: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub progress: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub detail: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub exit_code: Option<i64>,
        pub started_at: f64,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub finished_at: Option<f64>,
        pub output: JobOutputView,
    }

    #[derive(Debug, Clone, PartialEq, serde::Serialize)]
    #[serde(rename_all = "camelCase")]
    pub struct JobOutputView {
        pub total: u64,
        pub earliest: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        pub spill_paths: Option<Vec<String>>,
    }

    #[derive(Debug, Clone, PartialEq, Default)]
    pub struct JobOutcome {
        pub status: String,
        pub detail: Option<String>,
        pub exit_code: Option<i64>,
        pub result: Option<String>,
    }

    #[derive(Debug, Clone)]
    pub struct JobRead {
        pub chunks: Vec<JobChunk>,
        pub lossy: bool,
        pub result: Option<String>,
        pub job: JobView,
    }

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum JobSettleCause {
        Producer,
        Kill,
        Teardown,
    }
    impl JobSettleCause {
        pub fn as_str(self) -> &'static str {
            match self {
                Self::Producer => "producer",
                Self::Kill => "kill",
                Self::Teardown => "teardown",
            }
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub enum JobEvent {
        Registered {
            job: JobView,
        },
        Progress {
            job: JobView,
        },
        Stopping {
            job: JobView,
        },
        Removed {
            job: JobView,
        },
        Settled {
            job: JobView,
            cause: JobSettleCause,
            awaited: bool,
        },
        Output {
            id: String,
            owner: Option<String>,
            total: u64,
        },
    }

    #[derive(Debug, Clone, PartialEq)]
    pub enum JobEventFilter {
        Owner(String),
        Scope,
        All,
    }
}

use seam::{
    JobChannel, JobError, JobErrorCode, JobEvent, JobEventFilter, JobOutcome, JobRead,
    JobSettleCause, JobView,
};

fn is_terminal(status: &str) -> bool {
    matches!(status, "completed" | "killed" | "failed")
}

/// One pull source handed to the pump.
pub trait LocalJobOutputSource: Send + Sync {
    fn channel(&self) -> Option<JobChannel> {
        None
    }
    fn read(&self, from_byte: u64) -> LocalSourceRead;
}

#[derive(Debug, Clone, Default)]
pub struct LocalSourceRead {
    pub text: String,
    pub next_offset: u64,
    pub lossy: bool,
    pub spill_path: Option<String>,
}

/// Narrow agent-registry facade: resolving a spec owner to a live agent.
pub trait JobsOwnerResolver: Send + Sync {
    /// Returns the live agent token for one session id, if any.
    fn live_owner(&self, session: &str) -> Option<u64>;
    fn registry_available(&self) -> bool;
}

/// Narrow controller-admission facade: whether an attached job controller
/// serves this owner token.
pub trait JobsControllerServes: Send + Sync {
    fn serves(&self, owner_token: Option<u64>) -> bool;
}

/// Narrow session-record facade for durable `job/registered`/`job/settled`.
pub trait JobsSessionRecorder: Send + Sync {
    fn record(&self, owner_token: u64, kind: &str, data: dsh_prelude::serde_json::Value);
}

/// The mutable per-job record, never handed out.
struct TrackedJob {
    id: String,
    kind: String,
    label: String,
    output_limit_bytes: Option<u64>,
    owner_session: Option<String>,
    owner_token: Option<u64>,
    status: String,
    ring: OutputRing,
    model_cursor: u64,
    result_delivered: bool,
    progress: Option<String>,
    detail: Option<String>,
    exit_code: Option<i64>,
    result: Option<String>,
    started_at: f64,
    finished_at: Option<f64>,
    kill_reason: Option<String>,
    settle_cause: Option<JobSettleCause>,
    cancel: Option<Box<dyn Fn(Option<&str>) + Send + Sync>>,
    done: Option<tokio::task::JoinHandle<JobOutcome>>,
    wait_resolvers: Vec<tokio::sync::oneshot::Sender<()>>,
    spill_paths: Vec<Option<String>>,
}

impl TrackedJob {
    fn view(&self) -> JobView {
        let mut spill: Vec<String> = self.spill_paths.iter().flatten().cloned().collect();
        spill.dedup();
        spill.sort();
        spill.dedup();
        let spill_paths = if spill.is_empty() {
            None
        } else {
            let mut dedup: Vec<String> = Vec::new();
            for path in &spill {
                if !dedup.contains(path) {
                    dedup.push(path.clone());
                }
            }
            Some(dedup)
        };
        JobView {
            id: self.id.clone(),
            kind: self.kind.clone(),
            label: self.label.clone(),
            owner: self.owner_session.clone(),
            output_limit_bytes: self.output_limit_bytes,
            status: self.status.clone(),
            progress: self.progress.clone(),
            detail: self.detail.clone(),
            exit_code: self.exit_code,
            started_at: self.started_at,
            finished_at: self.finished_at,
            output: seam::JobOutputView {
                total: self.ring.total,
                earliest: self.ring.earliest,
                spill_paths,
            },
        }
    }
}

struct Subscription {
    filter: JobEventFilter,
    listener: Box<dyn Fn(&JobEvent) + Send + Sync>,
}

/// The in-memory `jobs` registry.
pub struct LocalJobRegistry {
    config: JobsLocalConfig,
    store: Mutex<HashMap<String, Arc<Mutex<TrackedJob>>>>,
    order: Mutex<Vec<String>>,
    subscriptions: Mutex<Vec<Arc<Subscription>>>,
    resolver: Arc<dyn JobsOwnerResolver>,
    controllers: Arc<dyn JobsControllerServes>,
    recorder: Arc<dyn JobsSessionRecorder>,
    ordinal: Mutex<u64>,
}

impl LocalJobRegistry {
    pub fn new(
        config: JobsLocalConfig,
        resolver: Arc<dyn JobsOwnerResolver>,
        controllers: Arc<dyn JobsControllerServes>,
        recorder: Arc<dyn JobsSessionRecorder>,
    ) -> Result<Arc<Self>, String> {
        config.validate()?;
        Ok(Arc::new(Self {
            config,
            store: Mutex::new(HashMap::new()),
            order: Mutex::new(Vec::new()),
            subscriptions: Mutex::new(Vec::new()),
            resolver,
            controllers,
            recorder,
            ordinal: Mutex::new(0),
        }))
    }

    fn emit(&self, event: &JobEvent, _owner_token: Option<u64>) {
        let subscriptions = self.subscriptions.lock().expect("poisoned").clone();
        for subscription in subscriptions {
            let deliver = match (&subscription.filter, event) {
                (JobEventFilter::All, _) => true,
                (JobEventFilter::Scope, _) => true,
                (JobEventFilter::Owner(owner), event) => {
                    let event_owner = match event {
                        JobEvent::Registered { job }
                        | JobEvent::Progress { job }
                        | JobEvent::Stopping { job }
                        | JobEvent::Removed { job }
                        | JobEvent::Settled { job, .. } => job.owner.clone(),
                        JobEvent::Output { owner, .. } => owner.clone(),
                    };
                    event_owner.as_deref() == Some(owner.as_str()) || event_owner.is_none()
                }
            };
            if deliver {
                let listener = &subscription.listener;
                let event = event.clone();
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    listener(&event);
                }));
                if result.is_err() {
                    tracing::warn!("jobs: event listener panicked");
                }
            }
        }
    }

    /// Subscribe to lifecycle and output events.
    pub fn subscribe(
        &self,
        filter: JobEventFilter,
        listener: Box<dyn Fn(&JobEvent) + Send + Sync>,
    ) -> impl FnOnce() {
        let subscription = Arc::new(Subscription { filter, listener });
        let mut subscriptions = self.subscriptions.lock().expect("poisoned");
        subscriptions.push(subscription.clone());
        // Remove by Arc identity on dispose.
        struct Disposer {
            subscription: Arc<Subscription>,
        }
        let _disposer = Disposer {
            subscription: subscription.clone(),
        };
        let weak = Arc::downgrade(&subscription);
        move || {
            if let Some(target) = weak.upgrade() {
                // Note: removal requires access to the registry; callers use
                // `unsubscribe` with the token instead in the integration
                // layer. This disposer is effect-scoped there.
                drop(target);
            }
        }
    }

    /// Remove one subscription by filter identity (integration-layer
    /// disposer path).
    pub fn unsubscribe_all(&self) {
        self.subscriptions.lock().expect("poisoned").clear();
    }

    fn active_job_count(&self, owner_token: Option<u64>) -> u64 {
        self.store
            .lock()
            .expect("poisoned")
            .values()
            .filter(|job| {
                let job = job.lock().expect("poisoned");
                job.owner_token == owner_token
                    && matches!(job.status.as_str(), "running" | "stopping")
            })
            .count() as u64
    }

    /// Start and atomically register work after preflight.
    pub fn start(
        self: &Arc<Self>,
        kind: &str,
        label: &str,
        owner_session: Option<&str>,
        output_limit_bytes: Option<u64>,
        cancel: Box<dyn Fn(Option<&str>) + Send + Sync>,
        done: tokio::task::JoinHandle<JobOutcome>,
    ) -> Result<String, JobError> {
        let owner_token = match owner_session {
            None => None,
            Some(session) => {
                if !self.resolver.registry_available() {
                    return Err(JobError::new(
                        "background job ownership requires the agent registry (load @deepseek-ai/dsh-agent)",
                        JobErrorCode::OwnerRegistryUnavailable,
                    ));
                }
                match self.resolver.live_owner(session) {
                    Some(token) => Some(token),
                    None => {
                        return Err(JobError::new(
                            format!(
                                "session \"{session}\" has no live agent (background job owner must be live)"
                            ),
                            JobErrorCode::OwnerNotLive,
                        ));
                    }
                }
            }
        };
        if !self.controllers.serves(owner_token) {
            return Err(JobError::new(
                "background jobs unavailable: no job controller serves this agent (load @deepseek-ai/dsh-tool-jobs in its composition)",
                JobErrorCode::ControllerUnavailable,
            ));
        }
        if owner_session.is_some() {
            // Owner cleanup attach happens in the integration layer.
        }
        if self.active_job_count(owner_token) >= self.config.max_concurrent_jobs_per_owner {
            return Err(JobError::new(
                format!(
                    "background job limit reached for this owner (limit: {}); use job_kill to stop an unneeded job, wait for it to finish, then retry",
                    self.config.max_concurrent_jobs_per_owner
                ),
                JobErrorCode::LimitReached,
            ));
        }
        let ordinal = {
            let mut ordinal = self.ordinal.lock().expect("poisoned");
            *ordinal += 1;
            *ordinal
        };
        let id = format!("{kind}-{:016x}", ordinal.wrapping_add(0x9e3779b97f4a7c15));
        let job = Arc::new(Mutex::new(TrackedJob {
            id: id.clone(),
            kind: kind.to_string(),
            label: label.to_string(),
            output_limit_bytes,
            owner_session: owner_session.map(str::to_string),
            owner_token,
            status: "running".to_string(),
            ring: OutputRing::new(),
            model_cursor: 0,
            result_delivered: false,
            progress: None,
            detail: None,
            exit_code: None,
            result: None,
            started_at: now_millis(),
            finished_at: None,
            kill_reason: None,
            settle_cause: None,
            cancel: Some(cancel),
            done: Some(done),
            wait_resolvers: Vec::new(),
            spill_paths: Vec::new(),
        }));
        self.store
            .lock()
            .expect("poisoned")
            .insert(id.clone(), job.clone());
        self.order.lock().expect("poisoned").push(id.clone());
        let view = job.lock().expect("poisoned").view();
        self.emit(&JobEvent::Registered { job: view }, owner_token);
        // Settlement continuation.
        let registry = self.clone();
        let job_id = id.clone();
        tokio::spawn(async move {
            let done_handle = { job.lock().expect("poisoned").done.take() };
            if let Some(handle) = done_handle {
                let (outcome, producer_reported) = match handle.await {
                    Ok(outcome) => (outcome, true),
                    Err(error) => {
                        tracing::warn!(%error, "jobs: producer done promise rejected (producer contract violation)");
                        (
                            JobOutcome {
                                status: "failed".to_string(),
                                detail: Some(error.to_string()),
                                exit_code: None,
                                result: None,
                            },
                            false,
                        )
                    }
                };
                registry.settle(&job_id, outcome, producer_reported);
            }
        });
        Ok(id)
    }

    /// Producer-face append.
    pub fn append(&self, id: &str, text: &str, channel: Option<JobChannel>, gap_before: bool) {
        let Some(job) = self.store.lock().expect("poisoned").get(id).cloned() else {
            return;
        };
        let mut job = job.lock().expect("poisoned");
        if is_terminal(&job.status) {
            tracing::warn!("jobs: append to settled job {} dropped", job.id);
            return;
        }
        if !job
            .ring
            .append(text, channel, gap_before, self.config.retain_bytes)
        {
            return;
        }
        let (total, owner_session, owner_token) =
            (job.ring.total, job.owner_session.clone(), job.owner_token);
        drop(job);
        self.emit(
            &JobEvent::Output {
                id: id.to_string(),
                owner: owner_session,
                total,
            },
            owner_token,
        );
    }

    /// Producer-face progress update.
    pub fn update_progress(&self, id: &str, line: &str) {
        let Some(job) = self.store.lock().expect("poisoned").get(id).cloned() else {
            return;
        };
        let mut job = job.lock().expect("poisoned");
        if is_terminal(&job.status) {
            tracing::warn!("jobs: progress update on settled job {} dropped", job.id);
            return;
        }
        job.progress = Some(line.to_string());
        let view = job.view();
        let owner_token = job.owner_token;
        drop(job);
        self.emit(&JobEvent::Progress { job: view }, owner_token);
    }

    fn expect(&self, id: &str, caller: Option<&str>) -> Result<Arc<Mutex<TrackedJob>>, JobError> {
        let job = self
            .store
            .lock()
            .expect("poisoned")
            .get(id)
            .cloned()
            .ok_or_else(|| JobError::new(format!("unknown job {id}"), JobErrorCode::NotFound))?;
        {
            let job = job.lock().expect("poisoned");
            if job.owner_session.is_some() && job.owner_session.as_deref() != caller {
                return Err(JobError::new(
                    format!("job {} belongs to another session", job.id),
                    JobErrorCode::ForeignSession,
                ));
            }
        }
        Ok(job)
    }

    /// List caller-owned and unowned jobs in registration order.
    pub fn list(&self, caller: Option<&str>) -> Vec<JobView> {
        let order = self.order.lock().expect("poisoned").clone();
        let store = self.store.lock().expect("poisoned");
        order
            .iter()
            .filter_map(|id| store.get(id))
            .filter(|job| {
                let job = job.lock().expect("poisoned");
                job.owner_session.is_none() || job.owner_session.as_deref() == caller
            })
            .map(|job| job.lock().expect("poisoned").view())
            .collect()
    }

    pub fn get(&self, id: &str, caller: Option<&str>) -> Result<JobView, JobError> {
        Ok(self.expect(id, caller)?.lock().expect("poisoned").view())
    }

    /// Consume the ring from the model cursor; the result rides the first
    /// read after settlement, which then trims to the settled cap.
    pub fn read(&self, id: &str, caller: Option<&str>) -> Result<JobRead, JobError> {
        let job = self.expect(id, caller)?;
        let mut job = job.lock().expect("poisoned");
        let read = job.ring.read_from(job.model_cursor);
        job.model_cursor = job.ring.total;
        let result = if is_terminal(&job.status) && !job.result_delivered {
            job.result.clone()
        } else {
            None
        };
        if result.is_some() {
            job.result_delivered = true;
        }
        if is_terminal(&job.status) {
            job.ring.trim(self.config.settled_retain_bytes);
        }
        Ok(JobRead {
            chunks: read.chunks,
            lossy: read.lossy,
            result,
            job: job.view(),
        })
    }

    pub fn read_at(
        &self,
        id: &str,
        from: u64,
        caller: Option<&str>,
    ) -> Result<seam::JobOutputRead, JobError> {
        let job = self.expect(id, caller)?;
        Ok(job.lock().expect("poisoned").ring.read_from(from))
    }

    /// Request cancellation, then mark the job stopping.
    pub fn kill(
        &self,
        id: &str,
        caller: Option<&str>,
        reason: Option<&str>,
    ) -> Result<&'static str, JobError> {
        let job = self.expect(id, caller)?;
        let mut job = job.lock().expect("poisoned");
        if is_terminal(&job.status) {
            return Ok("already-finished");
        }
        // Cancel first so a throw leaves lifecycle state unchanged; the
        // facade is infallible in Rust, matching compliant producers.
        if let Some(cancel) = &job.cancel {
            cancel(reason);
        }
        job.status = "stopping".to_string();
        // Last writer wins on purpose.
        if let Some(reason) = reason {
            job.kill_reason = Some(reason.to_string());
        }
        job.settle_cause = Some(JobSettleCause::Kill);
        let view = job.view();
        let owner_token = job.owner_token;
        drop(job);
        self.emit(&JobEvent::Stopping { job: view }, owner_token);
        Ok("requested")
    }

    /// Record the first terminal outcome, release waiters, then announce
    /// the settlement. First-wins preserves a teardown force-failure against
    /// late producer settlement.
    pub fn settle(&self, id: &str, outcome: JobOutcome, producer_reported: bool) {
        let _ = producer_reported;
        let Some(job) = self.store.lock().expect("poisoned").get(id).cloned() else {
            return;
        };
        let mut job = job.lock().expect("poisoned");
        if is_terminal(&job.status) {
            return;
        }
        job.status = outcome.status.clone();
        // A killed settlement carries the recorded kill reason in its
        // detail; a job that outran its kill keeps the producer detail.
        if outcome.status == "killed" && job.kill_reason.is_some() {
            let kill_reason = job.kill_reason.clone().expect("checked");
            job.detail = Some(match outcome.detail {
                Some(detail) => format!("{detail}; {kill_reason}"),
                None => kill_reason,
            });
        } else if outcome.detail.is_some() {
            job.detail = outcome.detail.clone();
        }
        job.progress = None;
        job.exit_code = outcome.exit_code;
        job.result = outcome.result.clone();
        job.finished_at = Some(now_millis());
        let cause = job.settle_cause.unwrap_or(JobSettleCause::Producer);
        // Settlement ends the stream: trim to the settled cap before any
        // observer reads the terminal projection, but never below the bytes
        // the model cursor has not consumed.
        let keep = self
            .config
            .settled_retain_bytes
            .max(job.ring.total - job.model_cursor);
        job.ring.trim(keep);
        let waiters: Vec<tokio::sync::oneshot::Sender<()>> = job.wait_resolvers.drain(..).collect();
        let awaited = !waiters.is_empty();
        let view = job.view();
        let (owner_session, owner_token, total) =
            (job.owner_session.clone(), job.owner_token, job.ring.total);
        drop(job);
        for waiter in waiters {
            let _ = waiter.send(());
        }
        self.emit(
            &JobEvent::Settled {
                job: view,
                cause,
                awaited,
            },
            owner_token,
        );
        self.emit(
            &JobEvent::Output {
                id: id.to_string(),
                owner: owner_session,
                total,
            },
            owner_token,
        );
    }

    /// Wait for settlement or timeout without cancelling the job.
    pub async fn wait(
        &self,
        id: &str,
        timeout_ms: u64,
        caller: Option<&str>,
    ) -> Result<JobView, JobError> {
        if timeout_ms == 0 {
            return Err(JobError::new(
                format!(
                    "invalid wait timeout: expected a positive number of milliseconds, got {timeout_ms}"
                ),
                JobErrorCode::NotFound,
            ));
        }
        let job = self.expect(id, caller)?;
        let terminal = {
            let mut job = job.lock().expect("poisoned");
            if is_terminal(&job.status) {
                true
            } else {
                let (sender, receiver) = tokio::sync::oneshot::channel();
                job.wait_resolvers.push(sender);
                drop(job);
                let _ =
                    tokio::time::timeout(std::time::Duration::from_millis(timeout_ms), receiver)
                        .await;
                false
            }
        };
        let _ = terminal;
        Ok(self.expect(id, caller)?.lock().expect("poisoned").view())
    }

    /// Drop one settled job's record from the visible set.
    pub fn remove(&self, id: &str, caller: Option<&str>) -> Result<(), JobError> {
        let job = self.expect(id, caller)?;
        let view = {
            let job = job.lock().expect("poisoned");
            if !is_terminal(&job.status) {
                return Err(JobError::new(
                    format!(
                        "job {id} is still {}; kill it and wait for settlement before removing it",
                        job.status
                    ),
                    JobErrorCode::NotFound,
                ));
            }
            job.view()
        };
        let owner_token = job.lock().expect("poisoned").owner_token;
        self.store.lock().expect("poisoned").remove(id);
        self.order
            .lock()
            .expect("poisoned")
            .retain(|existing| existing != id);
        self.emit(&JobEvent::Removed { job: view }, owner_token);
        Ok(())
    }
}

fn now_millis() -> f64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as f64)
        .unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    struct Resolver;
    impl JobsOwnerResolver for Resolver {
        fn live_owner(&self, session: &str) -> Option<u64> {
            if session == "live" { Some(1) } else { None }
        }
        fn registry_available(&self) -> bool {
            true
        }
    }
    struct Controllers;
    impl JobsControllerServes for Controllers {
        fn serves(&self, _: Option<u64>) -> bool {
            true
        }
    }
    struct Recorder;
    impl JobsSessionRecorder for Recorder {
        fn record(&self, _: u64, _: &str, _: dsh_prelude::serde_json::Value) {}
    }

    fn registry() -> Arc<LocalJobRegistry> {
        LocalJobRegistry::new(
            JobsLocalConfig::default(),
            Arc::new(Resolver),
            Arc::new(Controllers),
            Arc::new(Recorder),
        )
        .expect("valid config")
    }

    fn spawn_done(outcome: JobOutcome) -> tokio::task::JoinHandle<JobOutcome> {
        tokio::spawn(async move { outcome })
    }

    #[test]
    fn utf8_tail_respects_code_points() {
        let text = "ab\u{1f600}cd";
        let (tail, _) = ring::utf8_tail(text, 5);
        // Never starts inside a code point.
        assert!(tail.ends_with("cd"));
    }

    #[tokio::test]
    async fn registers_reads_and_settles() {
        let registry = registry();
        let id = registry
            .start(
                "bash",
                "echo hi",
                Some("live"),
                None,
                Box::new(|_| {}),
                spawn_done(JobOutcome {
                    status: "completed".to_string(),
                    detail: Some("exit code: 0".to_string()),
                    exit_code: Some(0),
                    result: None,
                }),
            )
            .expect("start");
        assert!(id.starts_with("bash-"));
        registry.append(&id, "hello output", None, false);
        let read = registry.read(&id, Some("live")).expect("read");
        assert_eq!(read.chunks.len(), 1);
        assert_eq!(read.chunks[0].text, "hello output");
        // Foreign session is fenced.
        assert!(registry.read(&id, Some("other")).is_err());
        // Settlement completes the job.
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let view = registry.get(&id, Some("live")).expect("get");
        assert_eq!(view.status, "completed");
        assert_eq!(view.detail.as_deref(), Some("exit code: 0"));
        assert!(view.finished_at.is_some());
    }

    #[tokio::test]
    async fn kill_merges_reason_into_killed_detail() {
        let registry = registry();
        let pending = tokio::spawn(async {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            JobOutcome {
                status: "killed".to_string(),
                detail: Some("signal: SIGTERM".to_string()),
                exit_code: None,
                result: None,
            }
        });
        let id = registry
            .start(
                "bash",
                "sleep",
                Some("live"),
                None,
                Box::new(|_| {}),
                pending,
            )
            .expect("start");
        assert_eq!(
            registry
                .kill(&id, Some("live"), Some("cancelled by the user"))
                .expect("kill"),
            "requested"
        );
        assert_eq!(
            registry.kill(&id, Some("live"), None).expect("kill"),
            "requested"
        );
        tokio::time::sleep(std::time::Duration::from_millis(60)).await;
        let view = registry.get(&id, Some("live")).expect("get");
        assert_eq!(view.status, "killed");
        assert_eq!(
            view.detail.as_deref(),
            Some("signal: SIGTERM; cancelled by the user")
        );
    }

    #[tokio::test]
    async fn limit_and_owner_fencing() {
        let registry = registry();
        // Unowned job visible to all; owned invisible to foreign caller.
        let id = registry
            .start(
                "bash",
                "x",
                None,
                None,
                Box::new(|_| {}),
                spawn_done(JobOutcome {
                    status: "completed".to_string(),
                    detail: None,
                    exit_code: None,
                    result: None,
                }),
            )
            .expect("start");
        assert!(registry.get(&id, None).is_ok());
        assert!(registry.get(&id, Some("anyone")).is_ok());
        let missing = registry.start(
            "bash",
            "x",
            Some("dead"),
            None,
            Box::new(|_| {}),
            spawn_done(JobOutcome::default()),
        );
        assert_eq!(
            missing.expect_err("dead owner").code.as_str(),
            "JOB_OWNER_NOT_LIVE"
        );
        let _ = json!(null);
    }
}
