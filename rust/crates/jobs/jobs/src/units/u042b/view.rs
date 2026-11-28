//! Client-safe job projection vocabulary.
//!
//! Ported from `packages/jobs/jobs/src/view.ts`.

use super::brand::JobId;
use dsh_core::ids::SessionId;
use dsh_prelude::serde::{Deserialize, Serialize};

/// Job lifecycle: `running`, optionally `stopping`, then exactly one terminal status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum JobStatus {
    Running,
    Stopping,
    Completed,
    Killed,
    Failed,
}

impl JobStatus {
    /// True while work has not settled (`running` or `stopping`).
    pub fn is_live(self) -> bool {
        matches!(self, Self::Running | Self::Stopping)
    }

    /// Exact lowercase wire/status string.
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

impl std::fmt::Display for JobStatus {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Producer-defined job kind. TypeScript declaration merging makes this an
/// open string at consumers, so the Rust representation is an open string too.
pub type JobKind = String;

/// The built-in kind present in the initial `JobKindMap`.
pub const JOB_KIND_BASH: &str = "bash";

/// Compile-time producer-kind map of the source seam.
///
/// TypeScript plugins extend this interface by declaration merging. Rust has
/// no declaration merging, so this value records the built-in entries while
/// [`JobKind`] deliberately remains an open string for every producer kind a
/// composition registers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct JobKindMap {
    /// Shell-command jobs.
    pub bash: JobKind,
}

impl Default for JobKindMap {
    fn default() -> Self {
        Self {
            bash: JOB_KIND_BASH.to_owned(),
        }
    }
}

/// Stream label of one output chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum JobChannel {
    Stdout,
    Stderr,
    Log,
}

impl JobChannel {
    /// Exact lowercase wire/channel string.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stdout => "stdout",
            Self::Stderr => "stderr",
            Self::Log => "log",
        }
    }
}

impl std::fmt::Display for JobChannel {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// One chunk of a job's output ring: absolute offset, text, channel, and loss marker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct JobChunk {
    /// Absolute offset of the chunk's first byte; offsets never move once assigned.
    pub at: u64,
    /// Chunk text exactly as appended (possibly tail-trimmed by retention).
    pub text: String,
    /// Stream label, when the producer supplied one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<JobChannel>,
    /// Bytes immediately before this chunk were lost, at the producer or to retention.
    ///
    /// The TypeScript type is `gapBefore?: true`; Rust represents the only two
    /// reachable states as a boolean and omits `false` on the wire.
    #[serde(rename = "gapBefore", default, skip_serializing_if = "is_false")]
    pub gap_before: bool,
}

/// The output ring's absolute coordinates and complete-stream files behind it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct JobOutputState {
    /// Offset the next chunk starts at (0 while nothing was written).
    pub total: u64,
    /// Oldest retained byte, greater than zero exactly when retention dropped the head.
    pub earliest: u64,
    /// Spill files the job's pull sources currently keep, in source order and deduplicated.
    #[serde(
        rename = "spillPaths",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub spill_paths: Option<Vec<String>>,
}

/// Read-only projection of one job — a fresh value per call, never live registry state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct JobView {
    /// The registry-issued id (`<kind>-<short-uuid>`).
    pub id: JobId,
    /// The producer kind, carried as an open string.
    pub kind: String,
    /// The producer-supplied one-line label.
    pub label: String,
    /// Owning session; absent for an unowned job, which every caller can see.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<SessionId>,
    /// Producer-owned cap for complete model-facing notices and reads, in UTF-8 bytes.
    #[serde(
        rename = "outputLimitBytes",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub output_limit_bytes: Option<u64>,
    /// Current lifecycle state.
    pub status: JobStatus,
    /// The producer's live progress line; cleared at settlement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<String>,
    /// Terminal reason; a recorded kill reason is merged in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Exit code of the process the job ran, once settled, for a producer that reports one.
    #[serde(rename = "exitCode", default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<f64>,
    /// Epoch ms when the job was registered.
    #[serde(rename = "startedAt")]
    pub started_at: u64,
    /// Epoch ms when the job settled; absent while live.
    #[serde(
        rename = "finishedAt",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub finished_at: Option<u64>,
    /// The output ring's absolute coordinates and complete-stream files behind it.
    pub output: JobOutputState,
}
