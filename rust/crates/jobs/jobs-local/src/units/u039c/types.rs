//! Shared job vocabulary mirrored from `@deepseek-ai/dsh-jobs`.
//!
//! The `dsh-jobs` migration unit is owned by another lane. These definitions
//! keep this lane's implementation complete and independently compilable while
//! preserving the same wire field names and lifecycle vocabulary.

use std::fmt;
use std::future::Future;
use std::sync::{Arc, Mutex};

use dsh_prelude::futures::future::{BoxFuture, Shared};
use dsh_prelude::serde::{Deserialize, Serialize};

/// Maximum exact integer representable by the JavaScript wire format.
pub const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

/// Session identifier brand used by owner fencing and wire projections.
///
/// The canonical identity type belongs to the core-session migration lane;
/// this transparent copy preserves the same wire representation without
/// imposing a cross-lane dependency during independent implementation.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", transparent)]
pub struct SessionId(pub String);

impl SessionId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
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

/// Registry-issued opaque job id (`<kind>-<short-uuid>`).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", transparent)]
pub struct JobId(pub String);

impl JobId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for JobId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<String> for JobId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for JobId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

/// Producer kind namespace. Kinds are opaque strings at this layer.
pub type JobKind = String;

/// Job lifecycle: `running`, optionally `stopping`, then exactly one terminal state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum JobStatus {
    Running,
    Stopping,
    Completed,
    Killed,
    Failed,
}

impl JobStatus {
    pub fn is_terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Killed | Self::Failed)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Stopping => "stopping",
            Self::Completed => "completed",
            Self::Killed => "killed",
            Self::Failed => "failed",
        }
    }
}

/// Terminal outcome status supplied by a producer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum JobOutcomeStatus {
    Completed,
    Killed,
    Failed,
}

impl JobOutcomeStatus {
    pub fn as_job_status(self) -> JobStatus {
        match self {
            Self::Completed => JobStatus::Completed,
            Self::Killed => JobStatus::Killed,
            Self::Failed => JobStatus::Failed,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Completed => "completed",
            Self::Killed => "killed",
            Self::Failed => "failed",
        }
    }
}

/// Stream label of one output chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum JobChannel {
    Stdout,
    Stderr,
    Log,
}

fn skip_false(value: &bool) -> bool {
    !*value
}

/// One retained output chunk at an absolute byte offset.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct JobChunk {
    pub at: u64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<JobChannel>,
    #[serde(default, skip_serializing_if = "skip_false")]
    pub gap_before: bool,
}

/// Absolute output-ring coordinates projected with every job view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct JobOutputCoordinates {
    pub total: u64,
    pub earliest: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spill_paths: Option<Vec<String>>,
}

/// Fresh read-only projection of one job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct JobView {
    pub id: JobId,
    pub kind: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<SessionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_limit_bytes: Option<u64>,
    pub status: JobStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    pub started_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<u64>,
    pub output: JobOutputCoordinates,
}

/// Tool dispatch that created a job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct JobToolCall {
    pub call_id: String,
    pub root_call_id: String,
}

/// Durable identity and registration time of one owned job execution.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct JobRegisteredData {
    pub job_id: JobId,
    pub owner: SessionId,
    pub kind: String,
    pub label: String,
    pub started_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call: Option<JobToolCall>,
}

/// Durable terminal job record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct JobSettledData {
    #[serde(flatten)]
    pub registered: JobRegisteredData,
    pub finished_at: u64,
    pub status: JobOutcomeStatus,
    pub cause: JobSettleCause,
    pub producer_reported: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Terminal result supplied by a producer through `JobHooks.done`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct JobOutcome {
    pub status: JobOutcomeStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
}

/// One incremental read from a pull output source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct JobSourceRead {
    pub text: String,
    pub next_offset: u64,
    pub lossy: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spill_path: Option<String>,
}

/// A pull source the registry pumps into the job's output ring.
///
/// TypeScript models producer failure by throwing. In Rust the equivalent
/// contract is `Err(String)`; the registry contains the first failure exactly
/// as it contains a throwing TypeScript source.
pub struct JobOutputSource {
    pub channel: Option<JobChannel>,
    pub read: Box<dyn FnMut(u64) -> Result<JobSourceRead, String> + Send>,
}

impl JobOutputSource {
    pub fn new(
        channel: Option<JobChannel>,
        read: impl FnMut(u64) -> Result<JobSourceRead, String> + Send + 'static,
    ) -> Self {
        Self {
            channel,
            read: Box::new(read),
        }
    }
}

impl fmt::Debug for JobOutputSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JobOutputSource")
            .field("channel", &self.channel)
            .finish_non_exhaustive()
    }
}

/// Options for one producer append.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct JobAppendOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<JobChannel>,
    #[serde(default, skip_serializing_if = "skip_false")]
    pub gap_before: bool,
}

/// Output and post-read state returned by the consuming registry read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct JobRead {
    pub chunks: Vec<JobChunk>,
    pub lossy: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    pub job: JobView,
}

/// Result of one non-consuming absolute-offset read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct JobOutputRead {
    pub chunks: Vec<JobChunk>,
    pub next: u64,
    pub lossy: bool,
}

/// Why a job settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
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

/// One lifecycle or output event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", tag = "type", rename_all = "lowercase")]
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
        id: JobId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        owner: Option<SessionId>,
        total: u64,
    },
}

impl JobEvent {
    pub fn event_type(&self) -> &'static str {
        match self {
            Self::Registered { .. } => "registered",
            Self::Progress { .. } => "progress",
            Self::Stopping { .. } => "stopping",
            Self::Removed { .. } => "removed",
            Self::Settled { .. } => "settled",
            Self::Output { .. } => "output",
        }
    }

    pub fn owner(&self) -> Option<&SessionId> {
        match self {
            Self::Registered { job }
            | Self::Progress { job }
            | Self::Stopping { job }
            | Self::Removed { job }
            | Self::Settled { job, .. } => job.owner.as_ref(),
            Self::Output { owner, .. } => owner.as_ref(),
        }
    }
}

/// Who a subscription hears about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobEventFilter {
    /// That session's jobs plus every unowned job.
    Owner(SessionId),
    /// Every job in the process.
    OwnersAll,
    /// Owners composed under the subscribing scope.
    OwnersScope,
}

/// Shared future type used for producer completion.
pub type JobDoneFuture = Shared<BoxFuture<'static, Result<JobOutcome, String>>>;

/// Cancellation hook shared by the runtime and producer.
pub type JobCancelHook = Arc<Mutex<dyn FnMut(Option<String>) -> Result<(), String> + Send>>;

/// Hooks through which the runtime controls and observes producer work.
#[derive(Clone)]
pub struct JobHooks {
    pub cancel: JobCancelHook,
    pub done: JobDoneFuture,
}

impl JobHooks {
    pub fn new(
        cancel: impl FnMut(Option<String>) -> Result<(), String> + Send + 'static,
        done: impl Future<Output = Result<JobOutcome, String>> + Send + 'static,
    ) -> Self {
        use dsh_prelude::futures::FutureExt;

        Self {
            cancel: Arc::new(Mutex::new(cancel)),
            done: Box::pin(done).boxed().shared(),
        }
    }
}

/// Structured job registry error. `code` is present exactly for the public
/// coded failures carried by TypeScript `JobError`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobError {
    pub message: String,
    pub code: Option<JobErrorCode>,
    pub name: &'static str,
}

impl JobError {
    pub fn coded(code: JobErrorCode, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: Some(code),
            name: "JobError",
        }
    }

    pub fn plain(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
            name: "Error",
        }
    }

    pub fn wait_aborted() -> Self {
        Self {
            message: "wait aborted".to_owned(),
            code: None,
            name: "AbortError",
        }
    }
}

impl fmt::Display for JobError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for JobError {}

/// Public coded failure vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub enum JobErrorCode {
    #[serde(rename = "JOB_CONTROLLER_UNAVAILABLE")]
    ControllerUnavailable,
    #[serde(rename = "JOB_LIMIT_REACHED")]
    LimitReached,
    #[serde(rename = "JOB_NOT_FOUND")]
    NotFound,
    #[serde(rename = "JOB_FOREIGN_SESSION")]
    ForeignSession,
    #[serde(rename = "JOB_OWNER_REGISTRY_UNAVAILABLE")]
    OwnerRegistryUnavailable,
    #[serde(rename = "JOB_OWNER_NOT_LIVE")]
    OwnerNotLive,
}

impl JobErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ControllerUnavailable => "JOB_CONTROLLER_UNAVAILABLE",
            Self::LimitReached => "JOB_LIMIT_REACHED",
            Self::NotFound => "JOB_NOT_FOUND",
            Self::ForeignSession => "JOB_FOREIGN_SESSION",
            Self::OwnerRegistryUnavailable => "JOB_OWNER_REGISTRY_UNAVAILABLE",
            Self::OwnerNotLive => "JOB_OWNER_NOT_LIVE",
        }
    }
}

/// JavaScript `JSON.stringify` spelling for a number used in diagnostics.
pub fn json_number(value: f64) -> String {
    if value.is_nan() || value.is_infinite() {
        "null".to_owned()
    } else if value.fract() == 0.0 {
        format!("{value:.0}")
    } else {
        value.to_string()
    }
}
