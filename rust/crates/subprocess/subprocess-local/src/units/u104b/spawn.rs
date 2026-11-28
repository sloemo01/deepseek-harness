//! Ordinary process launch validation and termination signalling, ported from
//! `spawn.ts`: exact validation errors, POSIX detached process-group
//! signalling, and Windows `taskkill /T /F` tree termination. The async
//! output-collection and termination-scheduling lifecycle binds through the
//! crate's runtime adapter; this module owns the synchronous decisions.

/// Node's maximum timer delay; grace periods may not exceed it.
pub const MAX_TIMER_DELAY_MS: u64 = 2_147_483_647;

/// A coded subprocess failure (`SubprocessError` in the TypeScript seam).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubprocessError {
    pub message: String,
    pub code: String,
}

impl std::fmt::Display for SubprocessError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for SubprocessError {}

/// Validation failure raised before launch, mirroring the exact synchronous
/// rejection shapes of `validateSubprocessSpec`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidationError {
    /// `subprocess graceMs must be a positive finite number no greater than …`.
    Grace(String),
    /// `AbortError`-named cancellation: `aborted before spawn: {reason}`.
    Aborted { message: String },
    /// Coded `SUBPROCESS_INVALID_ARGV` rejection.
    InvalidArgv(SubprocessError),
}

impl ValidationError {
    /// Node's `error.name` for this validation failure.
    pub fn name(&self) -> &'static str {
        match self {
            ValidationError::Grace(_) | ValidationError::InvalidArgv(_) => "Error",
            ValidationError::Aborted { .. } => "AbortError",
        }
    }
}

impl std::fmt::Display for ValidationError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ValidationError::Grace(message) | ValidationError::Aborted { message } => {
                formatter.write_str(message)
            }
            ValidationError::InvalidArgv(error) => formatter.write_str(&error.message),
        }
    }
}

impl std::error::Error for ValidationError {}

/// stdin disposition: `/dev/null`, an ongoing caller pipe, or batch bytes
/// written and closed up front.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StdinMode {
    Ignore,
    Pipe,
    Data(String),
}

/// stdout/stderr disposition: raw pipe, inherited parent descriptor, or
/// bounded collection with an optional whole-stream spill cap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputMode {
    Pipe,
    Inherit,
    Collect {
        max_bytes: u64,
        spill_max_bytes: Option<u64>,
    },
}

/// Per-stream stdio dispositions, all explicit — the seam applies no defaults.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StdioSpec {
    pub stdin: StdinMode,
    pub stdout_inherit: bool,
    pub stderr_inherit: bool,
    /// Whether a separate byte-mode duplex control channel is requested.
    pub control: bool,
}

impl StdioSpec {
    pub fn stdout_inherit(&self) -> bool {
        self.stdout_inherit
    }

    pub fn stderr_inherit(&self) -> bool {
        self.stderr_inherit
    }
}

/// A fully-specified spawn request mirroring `SubprocessSpawnSpec`.
#[derive(Debug, Clone, PartialEq)]
pub struct SpawnSpec {
    /// Executable and arguments; `argv[0]` is the program.
    pub argv: Vec<String>,
    /// Working directory for the child.
    pub cwd: String,
    /// Per-stream stdio dispositions.
    pub stdio: StdioSpec,
    /// Positive finite grace period in milliseconds.
    pub grace_ms: f64,
    /// Explicit environment entries merged over the scrubbed parent base;
    /// `None` is a tombstone removing an ordinary ambient entry.
    pub env: Vec<(String, Option<String>)>,
}

/// Validate the synchronous portion of one ordinary spawn request.
/// `abort_reason` is the already-aborted signal's reason, when the caller's
/// cancellation fired before launch.
pub fn validate_subprocess_spec(
    spec: &SpawnSpec,
    abort_reason: Option<&str>,
) -> Result<(), ValidationError> {
    if !spec.grace_ms.is_finite()
        || spec.grace_ms <= 0.0
        || spec.grace_ms > MAX_TIMER_DELAY_MS as f64
    {
        return Err(ValidationError::Grace(format!(
            "subprocess graceMs must be a positive finite number no greater than {MAX_TIMER_DELAY_MS}"
        )));
    }
    if let Some(reason) = abort_reason {
        return Err(ValidationError::Aborted {
            message: format!("aborted before spawn: {reason}"),
        });
    }
    match spec.argv.first() {
        Some(program) if !program.is_empty() => Ok(()),
        _ => Err(ValidationError::InvalidArgv(SubprocessError {
            message: "invalid argv: expected a non-empty program name at argv[0]".to_string(),
            code: "SUBPROCESS_INVALID_ARGV".to_string(),
        })),
    }
}

/// Send `sig` to a detached POSIX process group. Never fails hard: delivery
/// races process exit and may run in a timer callback, so failures are
/// contained and a missing pid is a no-op.
#[cfg(unix)]
pub fn kill_group(pid: Option<u32>, sig: rustix::process::Signal) {
    let Some(pid) = pid else { return };
    let Some(group) = rustix::process::Pid::from_raw(pid as i32) else {
        return;
    };
    // The group may already have exited before delivery (ESRCH); see the contract above.
    let _ = rustix::process::kill_process_group(group, sig);
}

/// Probe whether a detached POSIX process group still exists (`kill(-pid, 0)`).
/// Returns `Some(true)` when the group is present, `Some(false)` on ESRCH, and
/// `None` when the probe itself is not meaningful (EPERM or a missing pid).
#[cfg(unix)]
pub fn probe_group(pid: Option<u32>) -> Option<bool> {
    let pid = pid?;
    let group = rustix::process::Pid::from_raw(pid as i32)?;
    match rustix::process::test_kill_process_group(group) {
        Ok(()) => Some(true),
        Err(rustix::io::Errno::SRCH) => Some(false),
        Err(rustix::io::Errno::PERM) => None,
        Err(_) => None,
    }
}

#[cfg(not(unix))]
pub fn kill_group(_pid: Option<u32>, _sig: i32) {}

/// Terminate one Windows process tree with `taskkill /T /F`. Contained like
/// POSIX group signalling — an absent tree, a nonzero status, or a missing
/// taskkill binary must not break idempotent teardown.
#[cfg(windows)]
pub fn taskkill_process_tree(pid: Option<u32>) {
    let Some(pid) = pid.filter(|pid| *pid > 0) else {
        return;
    };
    // Outcome deliberately unchecked; see the contract above.
    let _ = std::process::Command::new("taskkill")
        .args(["/PID", &pid.to_string(), "/T", "/F"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

#[cfg(not(windows))]
pub fn taskkill_process_tree(_pid: Option<u32>) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> SpawnSpec {
        SpawnSpec {
            argv: vec!["node".to_string(), "a".to_string()],
            cwd: "/tmp".to_string(),
            stdio: StdioSpec {
                stdin: StdinMode::Pipe,
                stdout_inherit: false,
                stderr_inherit: false,
                control: false,
            },
            grace_ms: 100.0,
            env: Vec::new(),
        }
    }

    #[test]
    fn validates_grace_cancellation_and_argv_before_launch() {
        assert!(validate_subprocess_spec(&spec(), None).is_ok());
        for grace in [0.0, -1.0, f64::NAN, f64::INFINITY, 2_147_483_648.0] {
            let mut invalid = spec();
            invalid.grace_ms = grace;
            let error = validate_subprocess_spec(&invalid, None).unwrap_err();
            assert_eq!(
                error.to_string(),
                "subprocess graceMs must be a positive finite number no greater than 2147483647"
            );
            assert_eq!(error.name(), "Error");
        }
        let error = validate_subprocess_spec(&spec(), Some("stop")).unwrap_err();
        assert_eq!(error.name(), "AbortError");
        assert_eq!(error.to_string(), "aborted before spawn: stop");

        let mut empty = spec();
        empty.argv = Vec::new();
        let error = validate_subprocess_spec(&empty, None).unwrap_err();
        match error {
            ValidationError::InvalidArgv(coded) => {
                assert_eq!(coded.code, "SUBPROCESS_INVALID_ARGV");
                assert_eq!(
                    coded.message,
                    "invalid argv: expected a non-empty program name at argv[0]"
                );
            }
            other => panic!("expected invalid argv, got {other}"),
        }
        let mut blank = spec();
        blank.argv = vec![String::new()];
        assert!(matches!(
            validate_subprocess_spec(&blank, None),
            Err(ValidationError::InvalidArgv(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn group_signalling_is_contained_for_absent_groups() {
        kill_group(None, rustix::process::Signal::KILL);
        // A pid almost certainly not in use must not panic or hang.
        kill_group(Some(4_000_000), rustix::process::Signal::TERM);
        assert_eq!(probe_group(Some(4_000_000)), Some(false));
        assert_eq!(probe_group(None), None);
    }
}
