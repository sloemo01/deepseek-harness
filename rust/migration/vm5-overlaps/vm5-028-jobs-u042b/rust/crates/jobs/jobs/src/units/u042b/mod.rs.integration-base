//! The background-job Service Definition (`ctx.jobs`): contract for job ids,
//! session-scoped access, lifecycle state, the per-job output ring, and the
//! event stream announcing every commit. The process-local registry lives in
//! `dsh-jobs-jobs-local`.
//!
//! Rust port of `packages/jobs/jobs/src/types.ts`, `view.ts`, `brand.ts`,
//! `error.ts`, `index.ts`, and `archive-admission.ts`.
//!
//! Cross-lane facades: [`JobRegistry`] is the service-definition trait the
//! local implementation provides; [`JobOutputRing`] is shared ring machinery
//! the implementation owns.

use dsh_prelude::{async_trait, serde};

/// Identifies one job across registry lifetimes (`<kind>-<short-uuid>`).
pub type JobId = String;

/// Every `JobError` code.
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

/// Background-job failure carrying a stable code.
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

/// Job lifecycle: `running`, optionally `stopping`, then exactly one
/// terminal status.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobStatus {
    Running,
    Stopping,
    Completed,
    Killed,
    Failed,
}

impl JobStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Stopping => "stopping",
            Self::Completed => "completed",
            Self::Killed => "killed",
            Self::Failed => "failed",
        }
    }

    pub fn terminal(self) -> bool {
        matches!(self, Self::Completed | Self::Killed | Self::Failed)
    }
}

/// Stream label of one output chunk.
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

/// One chunk of a job's output ring: absolute offset, text, channel, and
/// loss marker.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobChunk {
    /// Absolute offset of the chunk's first byte; offsets never move once
    /// assigned.
    pub at: u64,
    /// Chunk text exactly as appended (possibly tail-trimmed by retention).
    pub text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    /// Bytes immediately before this chunk were lost.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gap_before: Option<bool>,
}

/// Read-only projection of one job — a fresh object per call, never live
/// registry state.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobView {
    pub id: JobId,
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

/// Output-ring coordinates in the projection.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobOutputView {
    pub total: u64,
    pub earliest: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub spill_paths: Option<Vec<String>>,
}

/// Tool dispatch that created a job; nested calls retain their root
/// invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JobToolCall {
    pub call_id: String,
    pub root_call_id: String,
}

/// Terminal result supplied by a producer through `done`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct JobOutcome {
    /// `completed` | `killed` | `failed`.
    pub status: String,
    pub detail: Option<String>,
    pub exit_code: Option<i64>,
    pub result: Option<String>,
}

/// One incremental read from a pull source.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct JobSourceRead {
    pub text: String,
    pub next_offset: u64,
    pub lossy: bool,
    pub spill_path: Option<String>,
}

/// A pull source the registry pumps into the job's output ring.
pub trait JobOutputSource: Send + Sync {
    fn channel(&self) -> Option<JobChannel> {
        None
    }
    /// Read everything captured since `from_byte` without consuming it.
    fn read(&self, from_byte: u64) -> JobSourceRead;
}

/// Output and post-read state returned by the consuming `read`.
#[derive(Debug, Clone)]
pub struct JobRead {
    pub chunks: Vec<JobChunk>,
    pub lossy: bool,
    pub result: Option<String>,
    pub job: JobView,
}

/// Result of one non-consuming `readAt`.
#[derive(Debug, Clone, PartialEq)]
pub struct JobOutputRead {
    pub chunks: Vec<JobChunk>,
    /// Offset to resume from — the ring's current total, always a chunk
    /// boundary.
    pub next: u64,
    pub lossy: bool,
}

/// Why a job settled.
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

/// One lifecycle or output event.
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
        id: JobId,
        owner: Option<String>,
        total: u64,
    },
}

/// Who a subscription hears about.
#[derive(Debug, Clone, PartialEq)]
pub enum JobEventFilter {
    Owner(String),
    Scope,
    All,
}

/// The per-job output ring: one bounded stream of chunks at absolute byte
/// offsets. Ring retention is bounded; a reader below the retained window
/// gets a lossy read, never an error.
#[derive(Debug, Default)]
pub struct JobOutputRing {
    chunks: Vec<JobChunk>,
    /// Absolute offset the next chunk starts at.
    total: u64,
    /// Oldest retained byte; greater than zero exactly when retention
    /// dropped the head.
    earliest: u64,
    /// Whether settlement ended the stream.
    ended: bool,
}

impl JobOutputRing {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn total(&self) -> u64 {
        self.total
    }

    pub fn earliest(&self) -> u64 {
        self.earliest
    }

    pub fn ended(&self) -> bool {
        self.ended
    }

    /// Append one chunk; empty chunks drop silently. Offsets advance by the
    /// chunk's UTF-8 byte length. `cap` bounds retained bytes, trimming the
    /// oldest chunks first and marking the boundary lossy.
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
        let chunk = JobChunk {
            at: self.total,
            text: text.to_string(),
            channel: channel.map(JobChannel::as_str).map(str::to_string),
            gap_before: if gap_before { Some(true) } else { None },
        };
        self.total += text.len() as u64;
        self.chunks.push(chunk);
        self.trim(cap);
        true
    }

    /// Drop oldest retained bytes beyond `cap`; a partially trimmed chunk
    /// keeps the boundary at a chunk start (chunks land whole).
    pub fn trim(&mut self, cap: u64) {
        while self.total - self.earliest > cap && self.chunks.len() > 1 {
            let first = self.chunks.remove(0);
            self.earliest = first.at + first.text.len() as u64;
            if let Some(next) = self.chunks.first_mut() {
                if next.gap_before.is_none() {
                    next.gap_before = Some(true);
                }
            }
        }
    }

    /// End the stream at settlement: trim to the settled cap.
    pub fn end(&mut self, settled_cap: u64) {
        self.trim(settled_cap);
        self.ended = true;
    }

    /// Retained chunks overlapping `[from, total)`, in offset order. An
    /// offset inside a retained chunk returns the whole chunk.
    pub fn read_at(&self, from: u64) -> JobOutputRead {
        let lossy = from < self.earliest;
        let effective = from.max(self.earliest);
        let chunks: Vec<JobChunk> = self
            .chunks
            .iter()
            .filter(|chunk| chunk.at + chunk.text.len() as u64 > effective || chunk.at >= effective)
            .cloned()
            .collect();
        JobOutputRead {
            chunks,
            next: self.total,
            lossy,
        }
    }

    /// All retained chunks, for cursor-consuming reads.
    pub fn chunks_since(&self, cursor: u64) -> (Vec<JobChunk>, bool) {
        let read = self.read_at(cursor);
        (read.chunks, read.lossy)
    }
}

/// Producer face of one registered job, valid for the job's whole life.
pub trait JobHandle: Send + Sync {
    fn id(&self) -> &JobId;
    /// Append one chunk to the output ring; empty chunks drop without
    /// waking observers.
    fn append(&self, text: &str, channel: Option<JobChannel>, gap_before: bool);
    /// Replace the live progress line; settlement clears it.
    fn update_progress(&self, line: &str);
}

/// Hooks through which the runtime controls and observes producer work.
#[async_trait]
pub trait JobHooks: Send + Sync {
    /// Request termination. Idempotent; reason forwarded verbatim.
    fn cancel(&self, reason: Option<&str>);
    /// Resolves after the producer releases its resources. Must not fail
    /// semantically; the runtime converts a failure to `failed`.
    async fn done(&self) -> JobOutcome;
}

/// Producer declaration passed to `JobRegistry::start`.
pub struct JobSpec {
    pub kind: String,
    pub label: String,
    pub owner: Option<String>,
    pub tool_call: Option<JobToolCall>,
    pub output_limit_bytes: Option<u64>,
    pub output: Vec<Box<dyn JobOutputSource>>,
}

/// Abstract background job registry; see the module docs for the semantics
/// implementations must honor.
#[async_trait]
pub trait JobRegistry: Send + Sync {
    /// Preflight access, validation, owner cleanup, and admission before
    /// starting and atomically registering work.
    fn start(
        &self,
        spec: JobSpec,
        run: &(dyn Fn(&dyn JobHandle) -> Result<Box<dyn JobHooks>, String> + Send + Sync),
    ) -> Result<JobId, JobError>;
    /// List caller-owned and unowned jobs in registration order.
    fn list(&self, caller: Option<&str>) -> Vec<JobView>;
    /// Project one job without changing its cursor.
    fn get(&self, id: &str, caller: Option<&str>) -> Result<JobView, JobError>;
    /// Consume the ring from the model cursor and advance it to the current
    /// total.
    fn read(&self, id: &str, caller: Option<&str>) -> Result<JobRead, JobError>;
    /// Read retained ring output without moving the model cursor.
    fn read_at(&self, id: &str, from: u64, caller: Option<&str>)
    -> Result<JobOutputRead, JobError>;
    /// Request cancellation, then mark the job stopping.
    fn kill(
        &self,
        id: &str,
        caller: Option<&str>,
        reason: Option<&str>,
    ) -> Result<JobKillOutcome, JobError>;
    /// Wait for settlement or timeout without cancelling the job.
    async fn wait(
        &self,
        id: &str,
        timeout_ms: u64,
        caller: Option<&str>,
    ) -> Result<JobView, JobError>;
    /// Drop one settled job's record from the visible set.
    fn remove(&self, id: &str, caller: Option<&str>) -> Result<(), JobError>;
    /// Subscribe to lifecycle and output events.
    fn subscribe(
        &self,
        filter: JobEventFilter,
        listener: Box<dyn Fn(&JobEvent) + Send + Sync>,
    ) -> Box<dyn FnOnce() + Send>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobKillOutcome {
    Requested,
    AlreadyFinished,
}

impl JobKillOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Requested => "requested",
            Self::AlreadyFinished => "already-finished",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_offsets_and_lossy_reads() {
        let mut ring = JobOutputRing::new();
        assert!(ring.append("hello", None, false, 100));
        assert!(!ring.append("", None, false, 100));
        ring.append(" world", Some(JobChannel::Stdout), false, 100);
        assert_eq!(ring.total(), 11);
        let read = ring.read_at(0);
        assert!(!read.lossy);
        assert_eq!(read.chunks.len(), 2);
        assert_eq!(read.chunks[0].at, 0);
        assert_eq!(read.chunks[1].at, 5);
        assert_eq!(read.next, 11);
    }

    #[test]
    fn ring_retention_trims_and_marks_lossy() {
        let mut ring = JobOutputRing::new();
        ring.append("aaaa", None, false, 6);
        ring.append("bbbb", None, false, 6);
        ring.append("cccc", None, false, 6);
        // Cap 6: oldest chunks drop.
        assert!(ring.earliest() > 0);
        let read = ring.read_at(0);
        assert!(read.lossy);
        assert!(!read.chunks.is_empty());
        // Whole-chunk boundary invariant: chunks cover contiguously from earliest.
        let mut cursor = ring.earliest();
        for chunk in &read.chunks {
            assert!(chunk.at <= cursor);
            cursor = chunk.at + chunk.text.len() as u64;
        }
    }

    #[test]
    fn error_codes_are_exact() {
        assert_eq!(JobErrorCode::NotFound.as_str(), "JOB_NOT_FOUND");
        assert_eq!(JobKillOutcome::AlreadyFinished.as_str(), "already-finished");
    }
}
