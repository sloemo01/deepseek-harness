use dsh_subprocess_subprocess::CancellationToken;
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Model-friendly environment overrides. Explicit caller entries and managed
/// harness entries layer after these values.
pub const ENV_OVERRIDES: [(&str, &str); 4] = [
    ("NO_COLOR", "1"),
    ("TERM", "dumb"),
    ("PAGER", "cat"),
    ("GIT_PAGER", "cat"),
];

pub type Environment = BTreeMap<String, String>;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ShellExpiryPolicy {
    #[default]
    Kill,
    None,
}

/// Caller-owned execution request before executor-owned defaults and caps.
#[derive(Debug, Clone, Default)]
pub struct ShellExecRequest {
    pub command: String,
    pub workdir: Option<PathBuf>,
    pub timeout_ms: Option<f64>,
    pub on_expiry: Option<ShellExpiryPolicy>,
    pub stdout_max_bytes: Option<f64>,
    pub signal: Option<CancellationToken>,
    pub stdin: Option<String>,
    pub env: Option<Environment>,
    pub dsh_env: Option<Environment>,
    pub sandbox_policy: Option<String>,
}

/// Fully resolved execution settings passed to `execute`.
#[derive(Debug, Clone)]
pub struct ShellExecSpec {
    pub command: String,
    pub workdir: PathBuf,
    pub timeout_ms: f64,
    pub on_expiry: ShellExpiryPolicy,
    pub stdout_max_bytes: f64,
    pub signal: Option<CancellationToken>,
    pub stdin: Option<String>,
    pub env: Option<Environment>,
    pub dsh_env: Option<Environment>,
    pub sandbox_policy: Option<String>,
}

/// One bounded stream projection. `text` uses UTF-8 replacement semantics in
/// the same way Node's `Buffer.toString('utf8')` does for invalid input.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CollectedOutput {
    pub text: String,
    pub truncated: bool,
    pub spill_path: Option<PathBuf>,
}

/// Incremental or offset read over one captured stream.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OutputRead {
    pub text: String,
    pub next_offset: u64,
    pub lossy: bool,
    pub spill_path: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ShellProcessStatus {
    #[default]
    Running,
    Completed,
    Killed,
}

impl ShellProcessStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Killed => "killed",
        }
    }
}

/// One incremental shell output read. Stderr appears in a marked section.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShellProcessRead {
    pub delta: String,
    pub lossy: bool,
    pub stdout_spill_path: Option<PathBuf>,
    pub stderr_spill_path: Option<PathBuf>,
}

/// Final foreground projection. Infrastructure failures reject `result()`;
/// nonzero exits, timeout kills, and abort kills resolve here.
#[derive(Debug, Clone, PartialEq)]
pub struct ShellRunResult {
    pub exit_code: Option<i32>,
    /// Native signal number on Unix; `None` on platforms without signal detail.
    pub signal: Option<i32>,
    pub timed_out: bool,
    pub aborted: bool,
    pub timeout_ms: f64,
    pub stdout: CollectedOutput,
    pub stderr: CollectedOutput,
}

/// Process exit facts reported by a subprocess provider.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubprocessOutcome {
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    /// Output pipes were still open when the post-exit drain grace elapsed.
    pub drain_expired: bool,
}
