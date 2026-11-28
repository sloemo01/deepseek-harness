//! Rust port of `packages/jobs/tool-jobs` (unit `u037b`).
//!
//! Model-facing `job_output`, `job_list`, and `job_kill` tools over the jobs
//! registry, plus the completion-notice delivery controller. The jobs
//! registry, agent registry, tool registry, and system-prompt service are
//! cross-lane; this unit implements the complete behavior — exact
//! model-visible text, schemas, byte-bounded notice construction, validation,
//! the delivery state machine, and the tool execution logic — behind narrow
//! documented facades the integration layer wires to the real services.

use dsh_prelude::serde::{Deserialize, Serialize};

pub mod controller;
pub mod execute;
pub mod notice;
pub mod render;
pub mod schema;
#[cfg(test)]
mod tests;

pub use controller::*;
pub use execute::*;
pub use notice::*;
pub use render::*;
pub use schema::*;

/// Plugin name, verbatim.
pub const NAME: &str = "tool-jobs";
/// Injected services, verbatim.
pub const INJECT: [&str; 3] = ["tools", "jobs", "systemPrompt"];

// ---------------------------------------------------------------------------
// Config (`index.ts` Config schema and the apply-time validation).
// ---------------------------------------------------------------------------

/// How an uncollected completion reaches an owner that is already idle:
/// `wakeup` opens a turn for it, `quiet` leaves it pending until something
/// else wakes the owner. A busy owner is injected either way.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum CompletionDelivery {
    Quiet,
    Wakeup,
}

/// Configures bounded `job_output` waits and completion-notice delivery.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct Config {
    /// Wait duration applied when `job_output` sets `wait` without
    /// `timeout_ms` (default 30s).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wait_timeout_ms: Option<f64>,
    /// Hard cap on any single wait; a larger model-supplied `timeout_ms` is
    /// clamped down to it (default 10min).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_wait_timeout_ms: Option<f64>,
    /// Whether a completion opens a turn on an idle owner (default `wakeup`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_delivery: Option<CompletionDelivery>,
    /// Turns one owner may have opened by completion wakes before the next
    /// notice degrades to injection, reset by any user-authored input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_consecutive_wakes: Option<f64>,
    /// Largest complete completion notice, in UTF-8 bytes, that carries the
    /// job's output and final result inline (default 2048). 0 never inlines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline_output_bytes: Option<f64>,
}

/// The Config schema's resolved values after defaults.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedConfig {
    pub wait_timeout_ms: f64,
    pub max_wait_timeout_ms: f64,
    pub completion_delivery: CompletionDelivery,
    pub max_consecutive_wakes: Option<f64>,
    pub inline_output_bytes: f64,
}

impl Config {
    /// Apply the schema defaults exactly as the schemastery object does.
    pub fn resolve(&self) -> ResolvedConfig {
        ResolvedConfig {
            wait_timeout_ms: self.wait_timeout_ms.unwrap_or(30_000.0),
            max_wait_timeout_ms: self.max_wait_timeout_ms.unwrap_or(600_000.0),
            completion_delivery: self
                .completion_delivery
                .unwrap_or(CompletionDelivery::Wakeup),
            max_consecutive_wakes: self.max_consecutive_wakes,
            inline_output_bytes: self.inline_output_bytes.unwrap_or(2048.0),
        }
    }
}

/// Format one number the way JavaScript template interpolation does:
/// integers without a decimal point.
pub fn js_number(value: f64) -> String {
    if value == value.trunc() && value.is_finite() {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

/// The two misconfiguration failures `apply` throws at load time.
pub fn validate_config(config: &ResolvedConfig) -> Result<(), String> {
    if config.wait_timeout_ms > config.max_wait_timeout_ms {
        return Err(format!(
            "tool-jobs: waitTimeoutMs ({}) exceeds maxWaitTimeoutMs ({})",
            js_number(config.wait_timeout_ms),
            js_number(config.max_wait_timeout_ms)
        ));
    }
    // A budget is a count of turns: a fraction never names a turn, and
    // `Infinity` would spell an "unbounded" that omitting the field already means.
    if let Some(budget) = config.max_consecutive_wakes {
        let safe_integer =
            budget.is_finite() && budget.trunc() == budget && budget.abs() < 2f64.powi(53);
        if !safe_integer {
            return Err(format!(
                "tool-jobs: maxConsecutiveWakes ({}) must be a whole number of turns",
                js_number(budget)
            ));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Narrow mirror of the `dsh-jobs` client-safe vocabulary (`view.ts`/`types.ts`).
// The owning crate is a separate migration unit; these mirrors keep this
// unit's logic exact until integration unifies the types.
// ---------------------------------------------------------------------------

/// Job lifecycle: `running`, optionally `stopping`, then exactly one terminal status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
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
}

/// Stream label of one output chunk. `log` marks producer narration that
/// only observers see; consumers treat an unrecognized label like an absent one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum JobChannel {
    Stdout,
    Stderr,
    Log,
}

/// One chunk of a job's output ring: absolute offset, text, channel, and loss marker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct JobChunk {
    /// Absolute offset of the chunk's first byte.
    pub at: u64,
    /// Chunk text exactly as appended.
    pub text: String,
    /// Stream label, when the producer supplied one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<JobChannel>,
    /// Bytes immediately before this chunk were lost.
    #[serde(default, skip_serializing_if = "is_false")]
    pub gap_before: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// The output ring's absolute coordinates and spill files behind it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct JobOutputCoords {
    /// The offset the next chunk starts at (0 while nothing was written).
    pub total: u64,
    /// The oldest retained byte; greater than zero exactly when retention dropped the head.
    pub earliest: u64,
    /// Complete-stream files the job's pull sources currently keep.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spill_paths: Option<Vec<String>>,
}

/// Read-only projection of one job — a fresh object per call, never live registry state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct JobView {
    /// The registry-issued id (`<kind>-<short-uuid>`).
    pub id: String,
    /// The producer kind, carried as an open string.
    pub kind: String,
    /// The producer-supplied one-line label.
    pub label: String,
    /// Owning session; absent for an unowned job, which every caller can see.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    /// Producer-owned cap for complete model-facing notices and reads, in UTF-8 bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_limit_bytes: Option<u64>,
    /// Current lifecycle state.
    pub status: JobStatus,
    /// The producer's live progress line; cleared at settlement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<String>,
    /// Terminal reason; a recorded kill reason is merged in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    /// Exit code of the process the job ran, once settled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i64>,
    /// Epoch ms when the job was registered.
    pub started_at: f64,
    /// Epoch ms when the job settled; absent while live.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<f64>,
    /// The output ring's absolute coordinates and the complete-stream files behind it.
    pub output: JobOutputCoords,
}

/// Result of one consuming read.
#[derive(Debug, Clone, PartialEq)]
pub struct JobRead {
    /// Ring chunks appended since the model cursor, in offset order.
    pub chunks: Vec<JobChunk>,
    /// True when the cursor fell below the oldest retained byte.
    pub lossy: bool,
    /// The producer's result, handed out by the first read after settlement only.
    pub result: Option<String>,
    /// The job's state at read time.
    pub job: JobView,
}

/// Source of the termination request, or producer completion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum JobSettleCause {
    Producer,
    Kill,
    Teardown,
}

/// A settlement event, the one kind this plugin delivers.
#[derive(Debug, Clone, PartialEq)]
pub struct SettledEvent {
    pub job: JobView,
    pub cause: JobSettleCause,
    /// Whether this settlement released a live wait.
    pub awaited: bool,
}

/// Lifecycle events the plugin's subscription reacts to.
#[derive(Debug, Clone, PartialEq)]
pub enum ToolJobsEvent {
    /// Removal from the visible set.
    Removed { job: JobView },
    /// Settlement commit.
    Settled(SettledEvent),
    /// Any other lifecycle or output event, which this plugin ignores.
    Other,
}
