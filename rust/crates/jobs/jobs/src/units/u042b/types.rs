//! Types shared by job producers, the registry, and its consumers.
//!
//! Ported from `packages/jobs/jobs/src/types.ts` and the service contract in
//! `packages/jobs/jobs/src/index.ts`.

use super::brand::JobId;
use super::view::{JobChannel, JobChunk, JobKind, JobStatus, JobView};
use dsh_cordis::{Context, Plugin};
use dsh_core::ids::{SessionId, ToolCallId};
use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::tokio::sync::watch;
use std::error::Error;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// Session-log event type carrying [`JobRegisteredData`].
pub const SESSION_EVENT_JOB_REGISTERED: &str = "job/registered";

/// Session-log event type carrying [`JobSettledData`].
pub const SESSION_EVENT_JOB_SETTLED: &str = "job/settled";

/// Caller-owned side of a wait cancellation signal, mirroring `AbortController`.
#[derive(Debug)]
pub struct JobWaitSignalSource(watch::Sender<bool>);

impl JobWaitSignalSource {
    /// Create an independent signal/source pair.
    pub fn new() -> (Self, JobWaitSignal) {
        let (source, signal) = watch::channel(false);
        (Self(source), JobWaitSignal(signal))
    }

    /// Abort the wait. Like `AbortController.abort`, this is idempotent.
    pub fn abort(&self) {
        self.0.send_replace(true);
    }
}

impl Default for JobWaitSignalSource {
    fn default() -> Self {
        Self::new().0
    }
}

/// Read-only cancellation signal accepted by [`JobRegistry::wait`], mirroring `AbortSignal`.
#[derive(Debug, Clone)]
pub struct JobWaitSignal(watch::Receiver<bool>);

impl JobWaitSignal {
    /// Whether the signal was already aborted.
    pub fn is_aborted(&self) -> bool {
        *self.0.borrow()
    }

    /// Resolve when the signal aborts. If the source is dropped unaborted,
    /// this remains pending exactly like an AbortSignal that never aborts.
    pub async fn aborted(&self) {
        let mut signal = self.0.clone();
        if *signal.borrow_and_update() {
            return;
        }
        loop {
            if signal.changed().await.is_err() {
                return std::future::pending().await;
            }
            if *signal.borrow_and_update() {
                return;
            }
        }
    }
}

/// Boxed producer or registry failure. Expected machine-routable job failures
/// are [`crate::units::u042b::JobError`] values inside this box.
pub type JobBoxedError = Box<dyn Error + Send + Sync + 'static>;

/// Result used by registry operations. TypeScript methods can throw both the
/// coded job errors and producer-originated failures, so the seam preserves
/// that distinction through downcastable boxed errors instead of narrowing
/// every failure to one enum.
pub type JobResult<T> = Result<T, JobBoxedError>;

/// Tool dispatch that created a job; nested calls retain their root invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct JobToolCall {
    /// Exact invocation, including a PTC sub-call when applicable.
    #[serde(rename = "callId")]
    pub call_id: ToolCallId,
    /// Root model-requested invocation owning this execution.
    #[serde(rename = "rootCallId")]
    pub root_call_id: ToolCallId,
}

/// Durable identity and registration time of one owned job execution.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct JobRegisteredData {
    /// Unique execution id accepted by job controls and retained in Session history.
    #[serde(rename = "jobId")]
    pub job_id: JobId,
    /// Original owner; copied history does not transfer execution ownership.
    pub owner: SessionId,
    /// Producer kind.
    pub kind: String,
    /// Producer-supplied label.
    pub label: String,
    /// Unix epoch milliseconds when registration committed.
    #[serde(rename = "startedAt")]
    pub started_at: u64,
    /// Creating tool invocation, when the producer was called through a tool.
    #[serde(rename = "toolCall", default, skip_serializing_if = "Option::is_none")]
    pub tool_call: Option<JobToolCall>,
}

/// How the job ended: finished (`completed`), cancelled (`killed`), or broke (`failed`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum JobOutcomeStatus {
    Completed,
    Killed,
    Failed,
}

impl From<JobOutcomeStatus> for JobStatus {
    fn from(status: JobOutcomeStatus) -> Self {
        match status {
            JobOutcomeStatus::Completed => Self::Completed,
            JobOutcomeStatus::Killed => Self::Killed,
            JobOutcomeStatus::Failed => Self::Failed,
        }
    }
}

impl TryFrom<JobStatus> for JobOutcomeStatus {
    type Error = &'static str;

    fn try_from(status: JobStatus) -> Result<Self, Self::Error> {
        match status {
            JobStatus::Completed => Ok(Self::Completed),
            JobStatus::Killed => Ok(Self::Killed),
            JobStatus::Failed => Ok(Self::Failed),
            JobStatus::Running | JobStatus::Stopping => Err("job status is not terminal"),
        }
    }
}

/// Why a job settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum JobSettleCause {
    /// Its producer finished.
    Producer,
    /// A kill ran first.
    Kill,
    /// Owner or service teardown cancelled it.
    Teardown,
}

/// Registry settlement, including whether the producer reported a terminal outcome.
///
/// The TypeScript interface extends [`JobRegisteredData`]; serde flattening
/// preserves the exact flat durable JSON object while Rust keeps the reuse explicit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct JobSettledData {
    /// Registration facts, serialized flat as in TypeScript.
    #[serde(flatten)]
    pub registered: JobRegisteredData,
    /// Unix epoch milliseconds when the registry committed the terminal record.
    #[serde(rename = "finishedAt")]
    pub finished_at: u64,
    /// Recorded terminal outcome.
    pub status: JobOutcomeStatus,
    /// Source of the termination request, or producer completion.
    pub cause: JobSettleCause,
    /// True when done fulfilled; false for rejection or forced failure.
    #[serde(rename = "producerReported")]
    pub producer_reported: bool,
    /// Terminal reason, including a recorded kill reason when applicable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Terminal result supplied by a producer through [`JobHooks::done`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct JobOutcome {
    /// How the job ended.
    pub status: JobOutcomeStatus,
    /// Terminal reason rendered into status lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Exit code of the process the job ran, for a producer that runs one.
    #[serde(rename = "exitCode", default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<f64>,
    /// Return value for jobs whose result is a value rather than a stream.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
}

/// One incremental read from a [`JobOutputSource`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct JobSourceRead {
    /// Text captured since the requested offset.
    pub text: String,
    /// Whole-stream offset to resume from on the next read.
    #[serde(rename = "nextOffset")]
    pub next_offset: u64,
    /// True when the requested offset slid out of the source's retained window.
    pub lossy: bool,
    /// Host path of a file holding the complete stream, when currently kept.
    #[serde(rename = "spillPath", default, skip_serializing_if = "Option::is_none")]
    pub spill_path: Option<String>,
}

/// A pull source the registry pumps into the job's output ring.
pub trait JobOutputSource: Send + Sync {
    /// Stream label attached to every chunk this source yields.
    fn channel(&self) -> Option<JobChannel> {
        None
    }

    /// Read everything captured since `from_byte` without consuming it.
    fn read(&self, from_byte: u64) -> JobSourceRead;
}

/// Options for one [`JobHandle::append`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct JobAppendOptions {
    /// Stream label for the chunk; absent for producers without distinct streams.
    pub channel: Option<JobChannel>,
    /// Producer-side bytes between the previous chunk and this one were lost.
    pub gap_before: bool,
}

/// Producer face of one registered job.
///
/// All methods are synchronous, as in TypeScript. Writes after settlement are
/// contained and dropped by registry implementations rather than panicking.
pub trait JobHandle: Send + Sync {
    /// The registry-issued id (`<kind>-<short-uuid>`).
    fn id(&self) -> &JobId;

    /// Append one chunk to the output ring.
    fn append(&self, text: &str, options: JobAppendOptions);

    /// Replace the live progress line.
    fn update_progress(&self, line: &str);
}

/// Cancellation callback controlling producer work.
pub type JobCancel = Box<dyn FnMut(Option<String>) -> Result<(), JobBoxedError> + Send>;

/// Producer completion future. `Err` models a rejected TypeScript `done`;
/// registry implementations convert it to a failed terminal record.
pub type JobDoneFuture = Pin<Box<dyn Future<Output = Result<JobOutcome, JobBoxedError>> + Send>>;

/// Hooks through which the runtime controls and observes producer work.
pub struct JobHooks {
    /// Request termination. Must be synchronous and idempotent.
    pub cancel: JobCancel,
    /// Resolves after the producer releases its resources.
    pub done: JobDoneFuture,
}

impl fmt::Debug for JobHooks {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_struct("JobHooks").finish_non_exhaustive()
    }
}

impl JobHooks {
    /// Construct hooks from ordinary Rust fallible cancellation and completion.
    pub fn new<C, Fut, CancelError, DoneError>(mut cancel: C, done: Fut) -> Self
    where
        C: FnMut(Option<String>) -> Result<(), CancelError> + Send + 'static,
        Fut: Future<Output = Result<JobOutcome, DoneError>> + Send + 'static,
        CancelError: Error + Send + Sync + 'static,
        DoneError: Error + Send + Sync + 'static,
    {
        Self {
            cancel: Box::new(move |reason| {
                cancel(reason).map_err(|error| Box::new(error) as JobBoxedError)
            }),
            done: Box::pin(
                async move { done.await.map_err(|error| Box::new(error) as JobBoxedError) },
            ),
        }
    }
}

/// Starter callback invoked once after preflight. `Err` is the Rust form of a
/// throwing TypeScript starter and leaves nothing registered.
pub type JobStarter = Box<dyn FnOnce(Arc<dyn JobHandle>) -> Result<JobHooks, JobBoxedError> + Send>;

/// Producer declaration passed to [`JobRegistry::start`].
pub struct JobSpec {
    /// Producer kind — also the id prefix (`bash`, …).
    pub kind: JobKind,
    /// One-line model-facing label.
    pub label: String,
    /// Owning session. Omitting it creates an unowned job open to any caller.
    pub owner: Option<SessionId>,
    /// Creating tool invocation, retained in durable lifecycle records.
    pub tool_call: Option<JobToolCall>,
    /// UTF-8 byte cap for each complete model-facing completion notice or output read.
    pub output_limit_bytes: Option<u64>,
    /// Pull sources the registry pumps into the ring at its own cadence.
    pub output: Option<Vec<Box<dyn JobOutputSource>>>,
    /// Start the work and synchronously return its hooks.
    pub run: JobStarter,
}

impl fmt::Debug for JobSpec {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("JobSpec")
            .field("kind", &self.kind)
            .field("label", &self.label)
            .field("owner", &self.owner)
            .field("tool_call", &self.tool_call)
            .field("output_limit_bytes", &self.output_limit_bytes)
            .field("output", &self.output.as_ref().map(Vec::len))
            .finish_non_exhaustive()
    }
}

impl JobSpec {
    /// Construct a producer declaration with no owner, tool call, cap, or pull sources.
    pub fn new<F>(kind: impl Into<String>, label: impl Into<String>, run: F) -> Self
    where
        F: FnOnce(Arc<dyn JobHandle>) -> Result<JobHooks, JobBoxedError> + Send + 'static,
    {
        Self {
            kind: kind.into(),
            label: label.into(),
            owner: None,
            tool_call: None,
            output_limit_bytes: None,
            output: None,
            run: Box::new(run),
        }
    }
}

/// Output and post-read state returned by the consuming [`JobRegistry::read`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct JobRead {
    /// Ring chunks appended since the model cursor, in offset order.
    pub chunks: Vec<JobChunk>,
    /// True when the cursor fell below the oldest retained byte.
    pub lossy: bool,
    /// The producer's result, handed out by the first read after settlement only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    /// The job's state at read time.
    pub job: JobView,
}

/// Result of one non-consuming [`JobRegistry::read_at`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct JobOutputRead {
    /// Retained chunks overlapping `[from, total)`, in offset order.
    pub chunks: Vec<JobChunk>,
    /// Offset to resume from — the ring's current total, always a chunk boundary.
    pub next: u64,
    /// True when `from` fell below the oldest retained byte.
    pub lossy: bool,
}

/// Return value of [`JobRegistry::kill`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum JobKillResult {
    /// Cancellation was requested for live work.
    Requested,
    /// The job had already reached a terminal state.
    AlreadyFinished,
}

/// One lifecycle or output event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "type", rename_all = "lowercase")]
pub enum JobEvent {
    /// Registration commit.
    Registered { job: JobView },
    /// Progress line change.
    Progress { job: JobView },
    /// Stopping transition.
    Stopping { job: JobView },
    /// Removal from the visible set.
    Removed { job: JobView },
    /// Terminal settlement.
    Settled {
        job: JobView,
        cause: JobSettleCause,
        /// Whether this settlement released a live wait.
        awaited: bool,
    },
    /// Output was appended, or settlement ended the stream.
    Output {
        id: JobId,
        /// Owning session, absent for an unowned job.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owner: Option<SessionId>,
        /// The ring's total after the append (or at settlement).
        total: u64,
    },
}

/// Scope selection for subscriptions that listen by owner set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum JobEventOwners {
    All,
    Scope,
}

/// Who a subscription hears about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", untagged)]
pub enum JobEventFilter {
    /// Deliver that session's jobs plus every unowned job.
    Owner { owner: SessionId },
    /// Deliver every owner or only owners composed under the subscribing scope.
    Owners { owners: JobEventOwners },
}

/// Event callback; contained by the registry, never awaited.
pub type JobEventListener = Arc<dyn Fn(JobEvent) + Send + Sync + 'static>;

/// Disposer returned by an event subscription.
pub type JobEventUnsubscribe = Box<dyn Fn() + Send + 'static>;

/// The registry's lifecycle and output event stream.
pub trait JobEvents: Send + Sync {
    /// Register an effect-scoped listener and return its unsubscribe closure.
    fn subscribe(&self, filter: JobEventFilter, listener: JobEventListener) -> JobEventUnsubscribe;
}

/// Abstract background-job registry seam.
///
/// Rust traits cannot be instantiated, so the TypeScript abstract-class stale
/// composition fence is intrinsic here: only a concrete implementation of this
/// contract can be mounted as the `jobs` service.
#[async_trait]
pub trait JobRegistry: Send + Sync {
    /// Lifecycle and output events, filtered per subscription.
    ///
    /// TypeScript receives the accessing context implicitly through cordis'
    /// service proxy. Rust passes it explicitly so implementations can scope
    /// subscription effects and resolve `{ owners: 'scope' }` exactly.
    fn events(&self, ctx: &Context) -> Arc<dyn JobEvents>;

    /// Preflight access, validation, owner cleanup, and admission, then start
    /// and atomically register work.
    fn start(&self, spec: JobSpec) -> JobResult<JobId>;

    /// List caller-owned and unowned jobs in registration order.
    fn list(&self, caller: Option<&SessionId>) -> Vec<JobView>;

    /// Project one job without changing its cursor.
    fn get(&self, id: &JobId, caller: Option<&SessionId>) -> JobResult<JobView>;

    /// Consume the ring from the model cursor and advance it to the current total.
    fn read(&self, id: &JobId, caller: Option<&SessionId>) -> JobResult<JobRead>;

    /// Read retained ring output without moving the model cursor.
    fn read_at(
        &self,
        id: &JobId,
        from: f64,
        caller: Option<&SessionId>,
    ) -> JobResult<JobOutputRead>;

    /// Request cancellation, then mark the job stopping.
    fn kill(
        &self,
        id: &JobId,
        caller: Option<&SessionId>,
        reason: Option<&str>,
    ) -> JobResult<JobKillResult>;

    /// Wait for settlement or timeout without cancelling the job.
    async fn wait(
        &self,
        id: &JobId,
        timeout_ms: f64,
        caller: Option<&SessionId>,
        signal: Option<JobWaitSignal>,
    ) -> JobResult<JobView>;

    /// Drop one settled job's record from the visible set.
    fn remove(&self, id: &JobId, caller: Option<&SessionId>) -> JobResult<()>;

    /// Attach an effect-scoped controller that can read and stop jobs.
    ///
    /// The explicit context plays the role of the TypeScript service proxy's
    /// implicit accessing context: it determines the controller's owner scope
    /// and owns the attachment effect.
    fn attach_controller(&self, ctx: &Context, name: &str) -> Box<dyn Fn() + Send + 'static>;
}

/// Service key exposed as `ctx.jobs` in the TypeScript composition.
pub const JOB_SERVICE_NAME: &str = "jobs";

/// Type-erased `jobs` service object stored in a cordis context.
///
/// The Rust context stores typed values, so this concrete wrapper is the
/// service-boundary equivalent of TypeScript's structural `ctx.jobs` property.
#[derive(Clone)]
pub struct JobService(pub Arc<dyn JobRegistry>);

impl JobService {
    /// Erase one concrete registry implementation.
    pub fn new<R>(registry: Arc<R>) -> Self
    where
        R: JobRegistry + 'static,
    {
        Self(registry)
    }

    /// Borrow the registry seam.
    pub fn registry(&self) -> &dyn JobRegistry {
        self.0.as_ref()
    }
}

impl std::ops::Deref for JobService {
    type Target = dyn JobRegistry;

    fn deref(&self) -> &Self::Target {
        self.0.as_ref()
    }
}

/// Minimal plugin adapter mounting a concrete registry under the exact `jobs`
/// service key. Implementations with their own lifecycle can perform the same
/// `ctx.provide` call with [`JobService`] while registering additional effects.
pub struct JobRegistryPlugin {
    service: JobService,
}

impl JobRegistryPlugin {
    /// Create a plugin adapter for one concrete registry.
    pub fn new<R>(registry: Arc<R>) -> Self
    where
        R: JobRegistry + 'static,
    {
        Self {
            service: JobService::new(registry),
        }
    }

    /// Create a plugin adapter from an already erased registry.
    pub fn from_dyn(registry: Arc<dyn JobRegistry>) -> Self {
        Self {
            service: JobService(registry),
        }
    }

    /// Borrow the mounted service object.
    pub fn service(&self) -> &JobService {
        &self.service
    }
}

#[async_trait]
impl Plugin for JobRegistryPlugin {
    fn name(&self) -> &'static str {
        JOB_SERVICE_NAME
    }

    async fn apply(&self, ctx: &Context) -> dsh_prelude::anyhow::Result<()> {
        ctx.provide(JOB_SERVICE_NAME, Arc::new(self.service.clone()))?;
        Ok(())
    }
}
