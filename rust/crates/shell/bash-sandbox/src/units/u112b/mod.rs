//! Sandbox-consuming bash executor.
//!
//! The executor wraps the exact local bash argv through the sandbox provider,
//! carries a complete policy per call, and classifies settlement evidence with
//! the dialect returned by that provider. The small compatibility adapter at
//! the bottom preserves the crate's original `ShellExecutor` construction API.

use dsh_sandbox_sandbox::units::u110b::{
    Enforcement, Policy, SandboxError, SandboxMode, SandboxProvider as ArgvSandbox,
};
use dsh_shell_shell::{ExpiryPolicy, ShellConfig};
use dsh_shell_shell::{SandboxProvider, ShellExecutor};
use dsh_subprocess_subprocess::{
    CancellationToken, ExecutionProvider, OutputRead, OutputStream, ProcessOutcome, ProcessWait,
    RunningProcess, SpawnSpec, StopReason,
};
use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const SANDBOX_UNAVAILABLE: &str = "SANDBOX_UNAVAILABLE";

/// Model-friendly terminal overrides inherited from the local bash executor.
/// They merge before caller `env` entries, and managed `dshEnv` entries still
/// merge last.
pub const ENV_OVERRIDES: [(&str, &str); 4] = [
    ("NO_COLOR", "1"),
    ("TERM", "dumb"),
    ("PAGER", "cat"),
    ("GIT_PAGER", "cat"),
];

/// Plugin configuration: the local executor's knobs, represented by the
/// shared Rust shell configuration. Sandbox policy and runner selection are
/// provider inputs rather than executor configuration.
pub type Config = ShellConfig;

/// Structured runner-failure evidence returned by a confinement backend.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunnerFailureRule {
    /// Nonzero exit codes on which this rule may match; `None` permits any nonzero exit.
    pub allowed_exit_codes: Option<Vec<i32>>,
    /// Case-insensitive substrings identifying fatal runner diagnostics.
    pub fatal_signatures: Vec<String>,
    /// Benign lines excluded by case-insensitive exact full-line equality.
    pub informational_lines: Option<Vec<String>>,
}

/// A fatal runner diagnostic retained for the fail-closed error detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerFailureMatch {
    pub detail: String,
}

/// Full-fidelity confinement facts. The legacy shared Rust sandbox trait does
/// not yet carry runner-failure rules, so the adapter below conservatively
/// supplies an empty rule set; native providers should implement this shape.
#[derive(Debug, Clone)]
pub struct ConfinedCommand {
    pub argv: Vec<OsString>,
    pub enforcement: Enforcement,
    pub denial_signatures: Vec<String>,
    pub runner_failure_rules: Vec<RunnerFailureRule>,
}

/// Complete per-call file-effect policy, including the optional session identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxExecutionPolicy {
    pub mode: SandboxMode,
    pub workspace_root: PathBuf,
    pub additional_writable_roots: Vec<PathBuf>,
    pub session_id: Option<String>,
}

impl SandboxExecutionPolicy {
    fn legacy_policy(&self) -> Policy {
        Policy {
            mode: self.mode,
            workspace_root: self.workspace_root.clone(),
            additional_writable_roots: self.additional_writable_roots.clone(),
        }
    }
}

/// Fail-closed sandbox-unavailable error, with the exact oracle message shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxUnavailableError {
    pub mode: SandboxMode,
    pub detail: Option<String>,
    message: String,
}

impl SandboxUnavailableError {
    pub fn new(mode: SandboxMode, detail: Option<String>) -> Self {
        let mut message = format!(
            "sandbox mode \"{}\" is requested but no sandbox backend is usable on this host; \
refusing to run the command unconfined. Install bubblewrap or run a Landlock-enforcing \
kernel (Linux), ensure sandbox-exec is usable (macOS), or ensure the ACL \
restricted-token runner can start (Windows) — otherwise switch the consumer to \
danger-full-access.",
            mode.as_str()
        );
        if let Some(detail) = &detail {
            message.push_str(" Runner failure: ");
            message.push_str(detail);
        }
        Self {
            mode,
            detail,
            message,
        }
    }

    pub fn code(&self) -> &'static str {
        SANDBOX_UNAVAILABLE
    }
}

impl fmt::Display for SandboxUnavailableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for SandboxUnavailableError {}

/// Errors produced by executor resolution, confinement preparation, or result projection.
#[derive(Debug)]
pub enum BashSandboxError {
    /// The caller cancellation token fired before or during launch preparation.
    Cancelled,
    /// A resolved value cannot be represented as a valid launch.
    InvalidInput(String),
    /// A provider confinement failure propagated unchanged from the sandbox seam.
    Confine(SandboxError),
    /// Positive runner evidence proved that confinement itself was broken.
    SandboxUnavailable(SandboxUnavailableError),
    /// Process spawn or settlement failure.
    Io(io::Error),
}

impl BashSandboxError {
    pub fn code(&self) -> Option<&'static str> {
        match self {
            Self::Confine(error) => Some(error.code()),
            Self::SandboxUnavailable(error) => Some(error.code()),
            _ => None,
        }
    }
}

impl fmt::Display for BashSandboxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("operation cancelled"),
            Self::InvalidInput(message) | Self::Confine(SandboxError::Preparation(message)) => {
                f.write_str(message)
            }
            Self::Confine(error) => error.fmt(f),
            Self::SandboxUnavailable(error) => error.fmt(f),
            Self::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for BashSandboxError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Confine(error) => Some(error),
            Self::SandboxUnavailable(error) => Some(error),
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<SandboxError> for BashSandboxError {
    fn from(error: SandboxError) -> Self {
        Self::Confine(error)
    }
}

impl From<io::Error> for BashSandboxError {
    fn from(error: io::Error) -> Self {
        if let Some(error) = error
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<SandboxUnavailableError>())
        {
            return Self::SandboxUnavailable(error.clone());
        }
        Self::Io(error)
    }
}

/// Synchronous sandbox-provider seam used by the legacy `ShellExecutor`
/// adapter. Cancellation is supplied so implementations can poll it while
/// preparing; new integrations should prefer [`AsyncBashSandboxProvider`].
pub trait BashSandboxProvider: Send + Sync {
    fn confine(
        &self,
        argv: Vec<OsString>,
        policy: &SandboxExecutionPolicy,
        cancellation: &CancellationToken,
    ) -> Result<ConfinedCommand, BashSandboxError>;
}

/// Full-fidelity asynchronous confinement seam, matching the oracle's
/// cancellable `SandboxProvider.confine` operation.
#[dsh_prelude::async_trait]
pub trait AsyncBashSandboxProvider: Send + Sync {
    async fn confine(
        &self,
        argv: Vec<OsString>,
        policy: &SandboxExecutionPolicy,
        cancellation: &CancellationToken,
    ) -> Result<ConfinedCommand, BashSandboxError>;
}

struct SyncSandboxProviderAdapter {
    inner: Arc<dyn BashSandboxProvider>,
}

#[dsh_prelude::async_trait]
impl AsyncBashSandboxProvider for SyncSandboxProviderAdapter {
    async fn confine(
        &self,
        argv: Vec<OsString>,
        policy: &SandboxExecutionPolicy,
        cancellation: &CancellationToken,
    ) -> Result<ConfinedCommand, BashSandboxError> {
        self.inner.confine(argv, policy, cancellation)
    }
}

/// Adapter for the existing shared Rust sandbox service. That service does not
/// yet expose runner-failure rules, so they are empty rather than invented.
pub struct LegacySandboxAdapter {
    inner: Arc<dyn ArgvSandbox>,
}

impl LegacySandboxAdapter {
    pub fn new(inner: Arc<dyn ArgvSandbox>) -> Self {
        Self { inner }
    }
}

impl BashSandboxProvider for LegacySandboxAdapter {
    fn confine(
        &self,
        argv: Vec<OsString>,
        policy: &SandboxExecutionPolicy,
        cancellation: &CancellationToken,
    ) -> Result<ConfinedCommand, BashSandboxError> {
        if cancellation.cancelled_at().is_some() {
            return Err(BashSandboxError::Cancelled);
        }
        let confined = self.inner.confine(argv, &policy.legacy_policy())?;
        if cancellation.cancelled_at().is_some() {
            return Err(BashSandboxError::Cancelled);
        }
        Ok(ConfinedCommand {
            argv: confined.argv,
            enforcement: confined.enforcement,
            denial_signatures: confined
                .denial_signatures
                .iter()
                .map(|signature| (*signature).to_owned())
                .collect(),
            runner_failure_rules: Vec::new(),
        })
    }
}

/// Match a nonzero exit against case-insensitive stderr signatures.
pub fn matches_signature(exit_code: Option<i32>, stderr: &str, signatures: &[String]) -> bool {
    if matches!(exit_code, None | Some(0)) {
        return false;
    }
    let lowered = stderr.to_lowercase();
    signatures
        .iter()
        .any(|signature| lowered.contains(&signature.to_lowercase()))
}

/// Classify one settled process against structured runner-failure rules.
pub fn classify_runner_failure(
    exit_code: Option<i32>,
    stderr: &str,
    rules: &[RunnerFailureRule],
) -> Option<RunnerFailureMatch> {
    let exit_code = exit_code?;
    if exit_code == 0 {
        return None;
    }
    // TypeScript splits on /\r?\n/: a CR is part of the delimiter only when
    // it directly precedes LF; a trailing lone CR remains in the final line.
    let bytes = stderr.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    for (index, byte) in bytes.iter().enumerate() {
        if *byte == b'\n' {
            let end = if index > start && bytes[index - 1] == b'\r' {
                index - 1
            } else {
                index
            };
            lines.push(&stderr[start..end]);
            start = index + 1;
        }
    }
    lines.push(&stderr[start..]);
    for rule in rules {
        if rule
            .allowed_exit_codes
            .as_ref()
            .is_some_and(|allowed| !allowed.contains(&exit_code))
        {
            continue;
        }
        let informational: Vec<String> = rule
            .informational_lines
            .iter()
            .flatten()
            .map(|line| line.to_lowercase())
            .collect();
        let fatal: Vec<String> = rule
            .fatal_signatures
            .iter()
            .filter(|signature| !signature.trim().is_empty())
            .map(|signature| signature.to_lowercase())
            .collect();
        for line in &lines {
            let lowered = line.to_lowercase();
            if informational.iter().any(|exact| exact == &lowered) {
                continue;
            }
            if fatal.iter().any(|signature| lowered.contains(signature)) {
                return Some(RunnerFailureMatch {
                    detail: (*line).to_owned(),
                });
            }
        }
    }
    None
}

/// Classify a failed run against the selected backend's denial dialect.
pub fn classify_denial(result: &BashRunResult, signatures: &[String]) -> bool {
    matches_signature(result.exit_code, &result.stderr.text, signatures)
}

/// Structured Node-shaped spawn evidence. Custom subprocess providers can wrap
/// this type in an `io::Error` when their platform supplies these fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnFailureEvidence {
    pub message: String,
    pub code: Option<String>,
    pub path: Option<OsString>,
    pub syscall: Option<String>,
}

impl fmt::Display for SpawnFailureEvidence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for SpawnFailureEvidence {}

fn usable_workdir(path: &Path) -> bool {
    let Ok(metadata) = path.metadata() else {
        return false;
    };
    if !metadata.is_dir() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::raw::{c_char, c_int};
        use std::os::unix::ffi::OsStrExt;
        unsafe extern "C" {
            fn access(path: *const c_char, mode: c_int) -> c_int;
        }
        const X_OK: c_int = 1;
        let bytes = path.as_os_str().as_bytes();
        if bytes.contains(&0) {
            return false;
        }
        let mut terminated = Vec::with_capacity(bytes.len() + 1);
        terminated.extend_from_slice(bytes);
        terminated.push(0);
        // POSIX access(2) applies the process's effective credentials, the
        // exact independent cwd precondition used by the TypeScript oracle.
        unsafe { access(terminated.as_ptr().cast(), X_OK) == 0 }
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// Exact structured-evidence form of the oracle's runner-spawn classifier.
pub fn is_runner_spawn_failure_evidence(
    evidence: &SpawnFailureEvidence,
    runner_program: Option<&OsStr>,
    workdir: &Path,
) -> bool {
    let Some(runner) = runner_program else {
        return false;
    };
    if !usable_workdir(workdir) {
        return false;
    }
    if !matches!(evidence.code.as_deref(), Some("EACCES" | "ENOENT")) {
        return false;
    }
    let Some(syscall) = evidence.syscall.as_deref() else {
        return false;
    };
    let exact_syscall = format!("spawn {}", runner.to_string_lossy());
    match &evidence.path {
        None => syscall == exact_syscall,
        Some(path) => {
            !path.is_empty() && path == runner && (syscall == "spawn" || syscall == exact_syscall)
        }
    }
}

/// Classify a spawn rejection as runner evidence. With only a plain Rust
/// `io::Error`, the process boundary itself is synchronous: after the caller's
/// cwd is independently ruled out, `NotFound` and `PermissionDenied` are the
/// direct equivalents of Node's ENOENT/EACCES executable-launch failures.
pub fn is_runner_spawn_failure(
    error: &io::Error,
    runner_program: Option<&OsStr>,
    workdir: &Path,
) -> bool {
    if runner_program.is_none() || !usable_workdir(workdir) {
        return false;
    }
    if let Some(evidence) = error
        .get_ref()
        .and_then(|inner| inner.downcast_ref::<SpawnFailureEvidence>())
    {
        return is_runner_spawn_failure_evidence(evidence, runner_program, workdir);
    }
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::PermissionDenied
    )
}

/// Facts retained for exactly one confined process.
#[derive(Debug, Clone)]
struct ProcessFacts {
    mode: SandboxMode,
    enforcement: Enforcement,
    denial_signatures: Vec<String>,
    runner_failure_rules: Vec<RunnerFailureRule>,
    runner_program: OsString,
    workdir: PathBuf,
}

impl ProcessFacts {
    fn new(command: &ConfinedCommand, mode: SandboxMode, workdir: PathBuf) -> Option<Self> {
        Some(Self {
            mode,
            enforcement: command.enforcement,
            denial_signatures: command.denial_signatures.clone(),
            runner_failure_rules: command.runner_failure_rules.clone(),
            runner_program: command.argv.first()?.clone(),
            workdir,
        })
    }
}

/// Sandbox facts for one run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellSandboxInfo {
    pub mode: SandboxMode,
    pub denied: bool,
    pub enforcement: Option<Enforcement>,
    pub runner_failed: bool,
}

fn unavailable_io(mode: SandboxMode, detail: String) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        SandboxUnavailableError::new(mode, Some(detail)),
    )
}

struct ClassifiedProcess {
    inner: Option<Box<dyn RunningProcess>>,
    facts: ProcessFacts,
    state: Arc<Mutex<Option<ShellSandboxInfo>>>,
}

impl ClassifiedProcess {
    fn new(
        inner: Box<dyn RunningProcess>,
        facts: ProcessFacts,
        state: Arc<Mutex<Option<ShellSandboxInfo>>>,
    ) -> Self {
        Self {
            inner: Some(inner),
            facts,
            state,
        }
    }
}

impl RunningProcess for ClassifiedProcess {
    fn id(&self) -> Option<u32> {
        self.inner.as_ref().and_then(|inner| inner.id())
    }

    fn kill(&self) {
        if let Some(inner) = &self.inner {
            inner.kill();
        }
    }

    fn read_output(&self, stream: OutputStream, offset: u64) -> OutputRead {
        self.inner
            .as_ref()
            .map_or_else(OutputRead::default, |inner| {
                inner.read_output(stream, offset)
            })
    }

    fn take_events(
        &mut self,
    ) -> Option<dsh_prelude::tokio::sync::broadcast::Receiver<dsh_subprocess_subprocess::OutputChunk>>
    {
        self.inner.as_mut().and_then(|inner| inner.take_events())
    }

    fn wait(mut self: Box<Self>) -> ProcessWait {
        let inner = self
            .inner
            .take()
            .expect("classified process inner is present until wait");
        let facts = self.facts.clone();
        let state = self.state.clone();
        Box::pin(async move {
            match inner.wait().await {
                Ok(outcome) => {
                    let stderr = outcome.stderr.text();
                    let runner_failure = classify_runner_failure(
                        outcome.exit_code,
                        &stderr,
                        &facts.runner_failure_rules,
                    );
                    let runner_failed = runner_failure.is_some();
                    let denied = !runner_failed
                        && matches_signature(outcome.exit_code, &stderr, &facts.denial_signatures);
                    *state.lock().unwrap() = Some(ShellSandboxInfo {
                        mode: facts.mode,
                        denied,
                        enforcement: Some(facts.enforcement),
                        runner_failed,
                    });
                    if let Some(failure) = runner_failure {
                        Err(unavailable_io(facts.mode, failure.detail))
                    } else {
                        Ok(outcome)
                    }
                }
                Err(error) => {
                    let runner_failed = is_runner_spawn_failure(
                        &error,
                        Some(&facts.runner_program),
                        &facts.workdir,
                    );
                    *state.lock().unwrap() = Some(ShellSandboxInfo {
                        mode: facts.mode,
                        denied: false,
                        enforcement: Some(facts.enforcement),
                        runner_failed,
                    });
                    if runner_failed {
                        Err(unavailable_io(facts.mode, error.to_string()))
                    } else {
                        Err(error)
                    }
                }
            }
        })
    }
}

/// Caller execution request, resolved by [`SandboxBashExecutor::resolve`].
#[derive(Debug)]
pub struct BashExecRequest {
    pub command: String,
    pub workdir: Option<PathBuf>,
    pub timeout: Option<Duration>,
    pub on_expiry: ExpiryPolicy,
    pub stdout_max_bytes: Option<usize>,
    pub cancellation: CancellationToken,
    pub stdin: Option<Vec<u8>>,
    pub env: BTreeMap<OsString, OsString>,
    /// Harness-owned managed entries; these merge after ordinary `env` entries.
    pub dsh_env: BTreeMap<OsString, OsString>,
    pub sandbox_policy: Option<SandboxExecutionPolicy>,
}

impl Default for BashExecRequest {
    fn default() -> Self {
        Self {
            command: String::new(),
            workdir: None,
            timeout: None,
            on_expiry: ExpiryPolicy::Kill,
            stdout_max_bytes: None,
            cancellation: CancellationToken::default(),
            stdin: None,
            env: BTreeMap::new(),
            dsh_env: BTreeMap::new(),
            sandbox_policy: None,
        }
    }
}

/// Fully-resolved execution settings. `sandbox_policy` is always complete.
#[derive(Debug)]
pub struct BashExecSpec {
    pub command: String,
    pub workdir: PathBuf,
    pub timeout: Duration,
    pub on_expiry: ExpiryPolicy,
    pub stdout_max_bytes: usize,
    pub cancellation: CancellationToken,
    pub stdin: Option<Vec<u8>>,
    pub env: BTreeMap<OsString, OsString>,
    pub sandbox_policy: SandboxExecutionPolicy,
}

impl BashExecSpec {
    pub fn timeout(&self) -> Duration {
        self.timeout
    }
}

/// Final captured stream in the model-facing shape.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CollectedOutput {
    pub text: String,
    pub truncated: bool,
}

/// Settled foreground result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BashRunResult {
    pub exit_code: Option<i32>,
    /// Native signal number on Unix.
    pub signal: Option<i32>,
    pub timed_out: bool,
    pub aborted: bool,
    pub timeout: Duration,
    pub stdout: CollectedOutput,
    pub stderr: CollectedOutput,
    pub sandbox: Option<ShellSandboxInfo>,
}

impl BashRunResult {
    pub fn timeout_ms(&self) -> u128 {
        self.timeout.as_millis()
    }
}

/// One consuming incremental output read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShellProcessRead {
    pub delta: String,
    pub lossy: bool,
}

/// Sandbox-aware bash executor with per-call policies and per-process facts.
pub struct SandboxBashExecutor {
    config: ShellConfig,
    default_policy: SandboxExecutionPolicy,
    sandbox: Arc<dyn AsyncBashSandboxProvider>,
    subprocess: Arc<dyn ExecutionProvider>,
}

impl SandboxBashExecutor {
    pub fn new(
        config: ShellConfig,
        default_policy: SandboxExecutionPolicy,
        sandbox: Arc<dyn BashSandboxProvider>,
        subprocess: Arc<dyn ExecutionProvider>,
    ) -> Self {
        Self::with_async_provider(
            config,
            default_policy,
            Arc::new(SyncSandboxProviderAdapter { inner: sandbox }),
            subprocess,
        )
    }

    pub fn with_async_provider(
        config: ShellConfig,
        default_policy: SandboxExecutionPolicy,
        sandbox: Arc<dyn AsyncBashSandboxProvider>,
        subprocess: Arc<dyn ExecutionProvider>,
    ) -> Self {
        Self {
            config,
            default_policy,
            sandbox,
            subprocess,
        }
    }

    /// The configured default mode — the capability fact read by tool layers.
    pub fn sandbox_mode(&self) -> SandboxMode {
        self.default_policy.mode
    }

    /// Fill execution defaults, cap the timeout, and stamp a complete policy.
    pub fn resolve(&self, request: BashExecRequest) -> Result<BashExecSpec, BashSandboxError> {
        if self.config.timeout.is_zero()
            || self.config.max_timeout.is_zero()
            || self.config.output_limit == 0
            || self.config.drain_grace.is_zero()
        {
            return Err(BashSandboxError::InvalidInput(
                "bash-local: timeoutMs, maxTimeoutMs, maxOutputBytes and graceMs must be positive finite numbers"
                    .into(),
            ));
        }
        let timeout = request
            .timeout
            .unwrap_or(self.config.timeout)
            .min(self.config.max_timeout);
        if timeout.is_zero() {
            return Err(BashSandboxError::InvalidInput(
                "bash-local: request.timeoutMs must be a positive finite number".into(),
            ));
        }
        let stdout_max_bytes = request.stdout_max_bytes.unwrap_or(self.config.output_limit);
        if stdout_max_bytes == 0 {
            return Err(BashSandboxError::InvalidInput(
                "bash-local: request.stdoutMaxBytes must be a positive finite number".into(),
            ));
        }
        let mut env = self.config.env.clone();
        env.extend(ENV_OVERRIDES.map(|(key, value)| (OsString::from(key), OsString::from(value))));
        for (key, value) in request.env {
            env.insert(key, value);
        }
        for (key, value) in request.dsh_env {
            env.insert(key, value);
        }
        Ok(BashExecSpec {
            command: request.command,
            workdir: request.workdir.unwrap_or_else(|| self.config.cwd.clone()),
            timeout,
            on_expiry: request.on_expiry,
            stdout_max_bytes,
            cancellation: request.cancellation,
            stdin: request.stdin,
            env,
            sandbox_policy: request
                .sandbox_policy
                .unwrap_or_else(|| self.default_policy.clone()),
        })
    }

    /// Prepare confinement, launch exactly the provider-returned argv, and
    /// contain synchronous spawn failures in the returned execution handle.
    pub async fn execute(
        &self,
        spec: BashExecSpec,
    ) -> Result<SandboxedBashExecution, BashSandboxError> {
        if spec.cancellation.cancelled_at().is_some() {
            return Err(BashSandboxError::Cancelled);
        }
        let policy = spec.sandbox_policy.clone();
        let deadline =
            if spec.on_expiry == ExpiryPolicy::Kill {
                Some(Instant::now().checked_add(spec.timeout).ok_or_else(|| {
                    BashSandboxError::InvalidInput("shell deadline overflow".into())
                })?)
            } else {
                None
            };
        let inner_argv = vec![
            OsString::from("bash"),
            OsString::from("-c"),
            OsString::from(&spec.command),
        ];
        let mut preparation_timed_out = false;
        let confined = if policy.mode == SandboxMode::DangerFullAccess {
            None
        } else {
            enum Preparation {
                Ready(Result<ConfinedCommand, BashSandboxError>),
                Preempted,
            }
            let preemption = || {
                let cancelled_at = spec.cancellation.cancelled_at();
                if cancelled_at.is_some_and(|at| deadline.is_none_or(|limit| at < limit)) {
                    return Err(BashSandboxError::Cancelled);
                }
                if deadline.is_some_and(|limit| limit <= Instant::now()) {
                    return Ok(true);
                }
                Err(BashSandboxError::Cancelled)
            };
            let mut confinement = Box::pin(self.sandbox.confine(
                inner_argv.clone(),
                &policy,
                &spec.cancellation,
            ));
            let mut timeout_wait = Box::pin(async {
                match deadline {
                    Some(limit) => dsh_prelude::tokio::time::sleep_until(limit.into()).await,
                    None => std::future::pending().await,
                }
            });
            let preparation = dsh_prelude::tokio::select! {
                result = &mut confinement => Preparation::Ready(result),
                _ = &mut timeout_wait => Preparation::Preempted,
                _ = spec.cancellation.cancelled() => Preparation::Preempted,
            };
            match preparation {
                Preparation::Ready(result) => {
                    let preempted = spec.cancellation.cancelled_at().is_some()
                        || deadline.is_some_and(|limit| limit <= Instant::now());
                    if preempted {
                        match preemption() {
                            Ok(true) => {
                                preparation_timed_out = true;
                                None
                            }
                            Ok(false) => unreachable!("preparation preemption is binary"),
                            Err(error) => return Err(error),
                        }
                    } else {
                        let command = result?;
                        if command
                            .argv
                            .first()
                            .is_none_or(|program| program.as_os_str().is_empty())
                        {
                            return Err(BashSandboxError::InvalidInput(
                                "sandbox returned empty argv".into(),
                            ));
                        }
                        Some(command)
                    }
                }
                Preparation::Preempted => match preemption() {
                    Ok(true) => {
                        preparation_timed_out = true;
                        None
                    }
                    Ok(false) => unreachable!("preparation preemption is binary"),
                    Err(error) => return Err(error),
                },
            }
        };
        if preparation_timed_out {
            return Ok(SandboxedBashExecution {
                process: None,
                spawn_error: None,
                provider_failure_note: None,
                stdout_offset: 0,
                stderr_offset: 0,
                timeout: spec.timeout,
                cancellation: spec.cancellation,
                sandbox_state: None,
                mode: policy.mode,
                facts: None,
                killed: false,
                preparation_timed_out: true,
            });
        }
        if spec.cancellation.cancelled_at().is_some() {
            return Err(BashSandboxError::Cancelled);
        }
        let argv = confined
            .as_ref()
            .map_or(inner_argv, |command| command.argv.clone());
        let mut argv_iter = argv.into_iter();
        let program = argv_iter
            .next()
            .ok_or_else(|| BashSandboxError::InvalidInput("sandbox returned empty argv".into()))?;
        let spawn = SpawnSpec {
            program,
            args: argv_iter.collect(),
            cwd: spec.workdir.clone(),
            env: spec.env.clone(),
            stdin: spec.stdin.clone(),
            stdout_limit: spec.stdout_max_bytes,
            stderr_limit: self.config.output_limit,
            drain_grace: self.config.drain_grace,
            cancellation: spec.cancellation.clone(),
            deadline,
        };
        let facts = confined
            .as_ref()
            .and_then(|command| ProcessFacts::new(command, policy.mode, spec.workdir.clone()));
        let (process, spawn_error, provider_failure_note, state) =
            match self.subprocess.spawn(spawn) {
                Ok(process) => {
                    if let Some(facts) = facts.clone() {
                        let state = Arc::new(Mutex::new(None));
                        (
                            Box::new(ClassifiedProcess::new(process, facts, state.clone()))
                                as Box<dyn RunningProcess>,
                            None,
                            None,
                            Some(state),
                        )
                    } else {
                        (process, None, None, None)
                    }
                }
                Err(error) => {
                    let runner_failed = facts.as_ref().is_some_and(|facts| {
                        is_runner_spawn_failure(&error, Some(&facts.runner_program), &facts.workdir)
                    });
                    let state = facts.clone().map(|facts| {
                        Arc::new(Mutex::new(Some(ShellSandboxInfo {
                            mode: facts.mode,
                            denied: false,
                            enforcement: Some(facts.enforcement),
                            runner_failed,
                        })))
                    });
                    let note = format!("subprocess failed before reporting an outcome: {error}");
                    (
                        Box::new(FailedProcess) as Box<dyn RunningProcess>,
                        Some(error),
                        Some(note),
                        state,
                    )
                }
            };
        Ok(SandboxedBashExecution {
            process: Some(process),
            spawn_error,
            provider_failure_note,
            stdout_offset: 0,
            stderr_offset: 0,
            timeout: spec.timeout,
            cancellation: spec.cancellation,
            sandbox_state: state,
            mode: policy.mode,
            facts,
            killed: false,
            preparation_timed_out: false,
        })
    }
}

/// A zero-output process used only to contain a synchronous spawn rejection.
struct FailedProcess;

impl RunningProcess for FailedProcess {
    fn id(&self) -> Option<u32> {
        None
    }

    fn kill(&self) {}

    fn read_output(&self, _stream: OutputStream, _offset: u64) -> OutputRead {
        OutputRead::default()
    }

    fn take_events(
        &mut self,
    ) -> Option<dsh_prelude::tokio::sync::broadcast::Receiver<dsh_subprocess_subprocess::OutputChunk>>
    {
        None
    }

    fn wait(self: Box<Self>) -> ProcessWait {
        Box::pin(async {
            Ok(ProcessOutcome {
                exit_code: None,
                signal: None,
                stopped: Some(StopReason::Killed),
                drain_expired: false,
                stdout: OutputRead::default(),
                stderr: OutputRead::default(),
            })
        })
    }
}

/// Live execution handle. Output and kill operations are available before the
/// consuming foreground projection [`Self::result`] is awaited.
pub struct SandboxedBashExecution {
    process: Option<Box<dyn RunningProcess>>,
    spawn_error: Option<io::Error>,
    provider_failure_note: Option<String>,
    stdout_offset: u64,
    stderr_offset: u64,
    timeout: Duration,
    cancellation: CancellationToken,
    sandbox_state: Option<Arc<Mutex<Option<ShellSandboxInfo>>>>,
    mode: SandboxMode,
    facts: Option<ProcessFacts>,
    killed: bool,
    preparation_timed_out: bool,
}

impl SandboxedBashExecution {
    pub fn sandbox(&self) -> Option<ShellSandboxInfo> {
        self.sandbox_state
            .as_ref()
            .and_then(|state| state.lock().unwrap().clone())
    }

    pub fn kill(&mut self) -> bool {
        if self.killed {
            return false;
        }
        let Some(process) = &self.process else {
            return false;
        };
        if self.spawn_error.is_some() {
            return false;
        }
        process.kill();
        self.killed = true;
        true
    }

    /// Non-consuming stream read at an explicit byte offset.
    pub fn observed_output(&self, stream: OutputStream, offset: u64) -> OutputRead {
        if let Some(process) = &self.process
            && self.spawn_error.is_none()
        {
            return process.read_output(stream, offset);
        }
        if stream == OutputStream::Stderr
            && let Some(note) = &self.provider_failure_note
        {
            let bytes = note.as_bytes();
            let start = (offset as usize).min(bytes.len());
            return OutputRead {
                bytes: bytes[start..].to_vec(),
                next_offset: bytes.len() as u64,
                lossy: false,
            };
        }
        OutputRead::default()
    }

    /// Consuming incremental read, with stderr in the exact marked section.
    pub fn read_output(&mut self) -> ShellProcessRead {
        let out = self.observed_output(OutputStream::Stdout, self.stdout_offset);
        let err = self.observed_output(OutputStream::Stderr, self.stderr_offset);
        self.stdout_offset = out.next_offset;
        self.stderr_offset = err.next_offset;
        let stdout = String::from_utf8_lossy(&out.bytes).into_owned();
        let stderr = String::from_utf8_lossy(&err.bytes).into_owned();
        let separator = if !stdout.is_empty() && !stdout.ends_with('\n') {
            "\n"
        } else {
            ""
        };
        let delta = if stderr.is_empty() {
            stdout
        } else {
            format!("{stdout}{separator}[stderr]\n{stderr}")
        };
        ShellProcessRead {
            delta,
            lossy: out.lossy || err.lossy,
        }
    }

    /// Settle the process and project the foreground result. Nonzero exits,
    /// timeout kills, and caller aborts are results; infrastructure failures
    /// and proven runner failures are errors.
    pub async fn result(mut self) -> Result<BashRunResult, BashSandboxError> {
        if self.preparation_timed_out {
            return Ok(BashRunResult {
                exit_code: None,
                signal: None,
                timed_out: true,
                aborted: false,
                timeout: self.timeout,
                stdout: CollectedOutput::default(),
                stderr: CollectedOutput::default(),
                sandbox: Some(ShellSandboxInfo {
                    mode: self.mode,
                    denied: false,
                    enforcement: None,
                    runner_failed: false,
                }),
            });
        }
        if let Some(error) = self.spawn_error.take() {
            if self.cancellation.cancelled_at().is_some() {
                return Err(BashSandboxError::Cancelled);
            }
            if let Some(facts) = &self.facts
                && is_runner_spawn_failure(&error, Some(&facts.runner_program), &facts.workdir)
            {
                return Err(BashSandboxError::SandboxUnavailable(
                    SandboxUnavailableError::new(facts.mode, Some(error.to_string())),
                ));
            }
            return Err(BashSandboxError::Io(error));
        }
        let process = self
            .process
            .take()
            .ok_or_else(|| BashSandboxError::InvalidInput("execution already settled".into()))?;
        let outcome = match process.wait().await {
            Ok(outcome) => outcome,
            Err(error) => return Err(BashSandboxError::from(error)),
        };
        let timed_out = outcome.stopped == Some(StopReason::TimedOut);
        let aborted = !timed_out
            && (outcome.stopped == Some(StopReason::Cancelled)
                || self.cancellation.cancelled_at().is_some());
        let sandbox = self.sandbox();
        Ok(BashRunResult {
            exit_code: outcome.exit_code,
            signal: outcome.signal,
            timed_out,
            aborted,
            timeout: self.timeout,
            stdout: collected(outcome.stdout),
            stderr: collected(outcome.stderr),
            sandbox: sandbox.or_else(|| {
                if self.mode == SandboxMode::DangerFullAccess {
                    Some(ShellSandboxInfo {
                        mode: self.mode,
                        denied: false,
                        enforcement: None,
                        runner_failed: false,
                    })
                } else {
                    self.facts.as_ref().map(|facts| ShellSandboxInfo {
                        mode: facts.mode,
                        denied: false,
                        enforcement: Some(facts.enforcement),
                        runner_failed: false,
                    })
                }
            }),
        })
    }
}

fn collected(read: OutputRead) -> CollectedOutput {
    CollectedOutput {
        text: String::from_utf8_lossy(&read.bytes).into_owned(),
        truncated: read.lossy,
    }
}

fn parse_mode(mode: &str) -> Option<SandboxMode> {
    match mode {
        "read-only" => Some(SandboxMode::ReadOnly),
        "workspace-write" => Some(SandboxMode::WorkspaceWrite),
        "danger-full-access" => Some(SandboxMode::DangerFullAccess),
        _ => None,
    }
}

struct ConfinedShell {
    policy: Policy,
    sandbox: Arc<dyn BashSandboxProvider>,
    subprocess: Arc<dyn ExecutionProvider>,
}

impl ConfinedShell {
    fn execution_policy(&self, mode: SandboxMode) -> SandboxExecutionPolicy {
        SandboxExecutionPolicy {
            mode,
            workspace_root: self.policy.workspace_root.clone(),
            additional_writable_roots: self.policy.additional_writable_roots.clone(),
            session_id: None,
        }
    }

    fn spawn_as(
        &self,
        mode: SandboxMode,
        mut spec: SpawnSpec,
    ) -> io::Result<Box<dyn RunningProcess>> {
        if mode == SandboxMode::DangerFullAccess {
            return self.subprocess.spawn(spec);
        }
        let argv = std::iter::once(spec.program).chain(spec.args).collect();
        let policy = self.execution_policy(mode);
        let confined = self
            .sandbox
            .confine(argv, &policy, &spec.cancellation)
            .map_err(|error| match error {
                BashSandboxError::Io(error) => error,
                other => io::Error::new(io::ErrorKind::PermissionDenied, other),
            })?;
        let workdir = spec.cwd.clone();
        let mut argv = confined.argv.clone().into_iter();
        spec.program = argv
            .next()
            .ok_or_else(|| io::Error::other("sandbox returned empty argv"))?;
        spec.args = argv.collect();
        let facts = ProcessFacts::new(&confined, mode, workdir);
        let process = match self.subprocess.spawn(spec) {
            Ok(process) => process,
            Err(error) => {
                if let Some(facts) = &facts
                    && is_runner_spawn_failure(&error, Some(&facts.runner_program), &facts.workdir)
                {
                    return Err(unavailable_io(facts.mode, error.to_string()));
                }
                return Err(error);
            }
        };
        if let Some(facts) = facts {
            Ok(Box::new(ClassifiedProcess::new(
                process,
                facts,
                Arc::new(Mutex::new(None)),
            )))
        } else {
            Ok(process)
        }
    }
}

impl SandboxProvider for ConfinedShell {
    fn spawn_confined(&self, policy: &str, spec: SpawnSpec) -> io::Result<Box<dyn RunningProcess>> {
        let mode = parse_mode(policy).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("unknown sandbox policy mode {policy:?}"),
            )
        })?;
        self.spawn_as(mode, spec)
    }
}

impl ExecutionProvider for ConfinedShell {
    fn spawn(&self, spec: SpawnSpec) -> io::Result<Box<dyn RunningProcess>> {
        self.spawn_as(self.policy.mode, spec)
    }
}

/// Compatibility constructor preserved from the initial migration unit. New
/// consumers should prefer [`SandboxBashExecutor`], which exposes complete
/// per-call policies and settlement facts directly.
pub fn sandboxed_bash(
    mut config: ShellConfig,
    policy: Policy,
    sandbox: Arc<dyn ArgvSandbox>,
    subprocess: Arc<dyn ExecutionProvider>,
) -> ShellExecutor {
    config
        .env
        .extend(ENV_OVERRIDES.map(|(key, value)| (OsString::from(key), OsString::from(value))));
    let executor = Arc::new(ConfinedShell {
        policy,
        sandbox: Arc::new(LegacySandboxAdapter::new(sandbox)),
        subprocess,
    });
    ShellExecutor::new(config, executor.clone(), Some(executor))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_subprocess_subprocess::OutputChunk;
    use std::sync::Mutex as StdMutex;

    fn output(bytes: &str) -> OutputRead {
        OutputRead {
            bytes: bytes.as_bytes().to_vec(),
            next_offset: bytes.len() as u64,
            lossy: false,
        }
    }

    fn outcome(exit_code: Option<i32>, stdout: &str, stderr: &str) -> ProcessOutcome {
        ProcessOutcome {
            exit_code,
            signal: None,
            stopped: None,
            drain_expired: false,
            stdout: output(stdout),
            stderr: output(stderr),
        }
    }

    fn run_result(exit_code: Option<i32>, stderr: &str) -> BashRunResult {
        BashRunResult {
            exit_code,
            signal: None,
            timed_out: false,
            aborted: false,
            timeout: Duration::from_secs(1),
            stdout: CollectedOutput::default(),
            stderr: CollectedOutput {
                text: stderr.into(),
                truncated: false,
            },
            sandbox: None,
        }
    }

    #[test]
    fn denial_and_runner_classifiers_match_the_oracle_dialect_rules() {
        let signatures = vec![
            "read-only file system".to_owned(),
            "permission denied".to_owned(),
        ];
        assert!(!classify_denial(
            &run_result(Some(0), "Permission denied"),
            &signatures
        ));
        assert!(!classify_denial(
            &run_result(None, "Permission denied"),
            &signatures
        ));
        assert!(classify_denial(
            &run_result(Some(1), "touch: x: Read-Only File System"),
            &signatures
        ));
        assert!(!classify_denial(
            &run_result(Some(1), "mount: Operation not permitted"),
            &signatures
        ));
        assert!(classify_denial(
            &run_result(Some(1), "bash: /etc/x: Operation not permitted"),
            &["operation not permitted".to_owned()]
        ));

        let rule = RunnerFailureRule {
            allowed_exit_codes: Some(vec![125]),
            fatal_signatures: vec![" ".into(), "runner:".into()],
            informational_lines: Some(vec!["Runner: informational".into()]),
        };
        assert_eq!(
            classify_runner_failure(
                Some(125),
                "runner: informational\nrunner: ruleset rejected\r\nignored",
                &[rule.clone()]
            ),
            Some(RunnerFailureMatch {
                detail: "runner: ruleset rejected".into()
            })
        );
        assert_eq!(
            classify_runner_failure(Some(126), "runner: ruleset rejected", &[rule.clone()]),
            None
        );
        assert_eq!(
            classify_runner_failure(Some(125), "runner: informational", &[rule.clone()]),
            None
        );
        assert_eq!(
            classify_runner_failure(Some(125), "runner: fatal", &[rule]),
            Some(RunnerFailureMatch {
                detail: "runner: fatal".into()
            })
        );
    }

    #[test]
    fn structured_runner_spawn_evidence_requires_exact_runner_attribution() {
        let cwd = std::env::current_dir().unwrap();
        let runner = OsString::from("sandbox-runner");
        let exact = SpawnFailureEvidence {
            message: "spawn ENOENT".into(),
            code: Some("ENOENT".into()),
            path: Some(runner.clone()),
            syscall: Some("spawn".into()),
        };
        assert!(is_runner_spawn_failure_evidence(
            &exact,
            Some(&runner),
            &cwd
        ));
        let wrong_path = SpawnFailureEvidence {
            path: Some("other".into()),
            ..exact.clone()
        };
        assert!(!is_runner_spawn_failure_evidence(
            &wrong_path,
            Some(&runner),
            &cwd
        ));
        let wrong_code = SpawnFailureEvidence {
            code: Some("ENOEXEC".into()),
            ..exact.clone()
        };
        assert!(!is_runner_spawn_failure_evidence(
            &wrong_code,
            Some(&runner),
            &cwd
        ));
        assert!(!is_runner_spawn_failure_evidence(
            &exact,
            Some(&runner),
            Path::new("/definitely/missing-dsh-workdir")
        ));
    }

    fn clone_read(read: &OutputRead) -> OutputRead {
        OutputRead {
            bytes: read.bytes.clone(),
            next_offset: read.next_offset,
            lossy: read.lossy,
        }
    }

    fn clone_outcome(outcome: &ProcessOutcome) -> ProcessOutcome {
        ProcessOutcome {
            exit_code: outcome.exit_code,
            signal: outcome.signal,
            stopped: outcome.stopped,
            drain_expired: outcome.drain_expired,
            stdout: clone_read(&outcome.stdout),
            stderr: clone_read(&outcome.stderr),
        }
    }

    struct FixtureProcess {
        outcome: ProcessOutcome,
        killed: StdMutex<bool>,
    }

    impl FixtureProcess {
        fn read(bytes: &[u8], offset: u64) -> OutputRead {
            let start = (offset as usize).min(bytes.len());
            OutputRead {
                bytes: bytes[start..].to_vec(),
                next_offset: bytes.len() as u64,
                lossy: false,
            }
        }
    }

    impl RunningProcess for FixtureProcess {
        fn id(&self) -> Option<u32> {
            Some(123)
        }

        fn kill(&self) {
            *self.killed.lock().unwrap() = true;
        }

        fn read_output(&self, stream: OutputStream, offset: u64) -> OutputRead {
            match stream {
                OutputStream::Stdout => Self::read(&self.outcome.stdout.bytes, offset),
                OutputStream::Stderr => Self::read(&self.outcome.stderr.bytes, offset),
            }
        }

        fn take_events(
            &mut self,
        ) -> Option<dsh_prelude::tokio::sync::broadcast::Receiver<OutputChunk>> {
            None
        }

        fn wait(self: Box<Self>) -> ProcessWait {
            let outcome = clone_outcome(&self.outcome);
            Box::pin(async move { Ok(outcome) })
        }
    }

    struct FixtureSubprocess {
        specs: StdMutex<Vec<SpawnSpec>>,
        outcome: ProcessOutcome,
        spawn_error: Option<(io::ErrorKind, String)>,
    }

    impl FixtureSubprocess {
        fn new(outcome: ProcessOutcome) -> Self {
            Self {
                specs: StdMutex::new(Vec::new()),
                outcome,
                spawn_error: None,
            }
        }

        fn failing(kind: io::ErrorKind, message: &str) -> Self {
            Self {
                specs: StdMutex::new(Vec::new()),
                outcome: outcome(None, "", ""),
                spawn_error: Some((kind, message.into())),
            }
        }
    }

    impl ExecutionProvider for FixtureSubprocess {
        fn spawn(&self, spec: SpawnSpec) -> io::Result<Box<dyn RunningProcess>> {
            self.specs.lock().unwrap().push(spec);
            if let Some((kind, message)) = &self.spawn_error {
                return Err(io::Error::new(*kind, message.clone()));
            }
            Ok(Box::new(FixtureProcess {
                outcome: clone_outcome(&self.outcome),
                killed: StdMutex::new(false),
            }))
        }
    }

    struct RecordingSandbox {
        calls: StdMutex<Vec<(Vec<OsString>, SandboxExecutionPolicy)>>,
        enforcement: Enforcement,
        runner_failure_rules: Vec<RunnerFailureRule>,
    }

    impl RecordingSandbox {
        fn new(enforcement: Enforcement) -> Self {
            Self {
                calls: StdMutex::new(Vec::new()),
                enforcement,
                runner_failure_rules: vec![RunnerFailureRule {
                    allowed_exit_codes: None,
                    fatal_signatures: vec!["runner:".into()],
                    informational_lines: None,
                }],
            }
        }
    }

    #[dsh_prelude::async_trait]
    impl AsyncBashSandboxProvider for RecordingSandbox {
        async fn confine(
            &self,
            argv: Vec<OsString>,
            policy: &SandboxExecutionPolicy,
            cancellation: &CancellationToken,
        ) -> Result<ConfinedCommand, BashSandboxError> {
            if cancellation.cancelled_at().is_some() {
                return Err(BashSandboxError::Cancelled);
            }
            self.calls
                .lock()
                .unwrap()
                .push((argv.clone(), policy.clone()));
            Ok(ConfinedCommand {
                argv: std::iter::once(OsString::from("sandbox-runner"))
                    .chain(argv)
                    .collect(),
                enforcement: self.enforcement,
                denial_signatures: vec!["permission denied".into()],
                runner_failure_rules: self.runner_failure_rules.clone(),
            })
        }
    }

    fn shell_config() -> ShellConfig {
        ShellConfig {
            program: "bash".into(),
            cwd: std::env::current_dir().unwrap(),
            timeout: Duration::from_millis(100),
            max_timeout: Duration::from_millis(200),
            output_limit: 4096,
            drain_grace: Duration::from_millis(20),
            env: BTreeMap::from([("BASE".into(), "1".into())]),
        }
    }

    fn policy(mode: SandboxMode) -> SandboxExecutionPolicy {
        SandboxExecutionPolicy {
            mode,
            workspace_root: std::env::current_dir().unwrap(),
            additional_writable_roots: Vec::new(),
            session_id: None,
        }
    }

    fn executor(
        outcome: ProcessOutcome,
        enforcement: Enforcement,
    ) -> (
        SandboxBashExecutor,
        Arc<RecordingSandbox>,
        Arc<FixtureSubprocess>,
    ) {
        let sandbox = Arc::new(RecordingSandbox::new(enforcement));
        let subprocess = Arc::new(FixtureSubprocess::new(outcome));
        let executor = SandboxBashExecutor::with_async_provider(
            shell_config(),
            policy(SandboxMode::ReadOnly),
            sandbox.clone(),
            subprocess.clone(),
        );
        (executor, sandbox, subprocess)
    }

    fn block_on<T>(future: impl Future<Output = T>) -> T {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

    use std::future::Future;

    #[test]
    fn explicit_policy_rides_the_exact_wrap_and_settles_with_its_own_facts() {
        let (executor, sandbox, subprocess) = executor(
            outcome(Some(1), "out", "x: Permission denied"),
            Enforcement::Partial,
        );
        let explicit = SandboxExecutionPolicy {
            mode: SandboxMode::WorkspaceWrite,
            workspace_root: PathBuf::from("/session/project"),
            additional_writable_roots: vec![PathBuf::from("/extra")],
            session_id: Some("session-1".into()),
        };
        let spec = executor
            .resolve(BashExecRequest {
                command: "echo hi".into(),
                timeout: Some(Duration::from_secs(60)),
                sandbox_policy: Some(explicit.clone()),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(spec.timeout, Duration::from_millis(200));
        let result = block_on(async {
            let mut execution = executor.execute(spec).await.unwrap();
            assert_eq!(
                execution.read_output().delta,
                "out\n[stderr]\nx: Permission denied"
            );
            assert_eq!(execution.read_output().delta, "");
            execution.result().await
        })
        .unwrap();

        let calls = sandbox.calls.lock().unwrap();
        assert_eq!(
            calls[0].0,
            vec![
                OsString::from("bash"),
                OsString::from("-c"),
                OsString::from("echo hi")
            ]
        );
        assert_eq!(calls[0].1, explicit);
        drop(calls);
        let specs = subprocess.specs.lock().unwrap();
        assert_eq!(specs[0].program, OsString::from("sandbox-runner"));
        assert_eq!(
            specs[0].args,
            vec![
                OsString::from("bash"),
                OsString::from("-c"),
                OsString::from("echo hi")
            ]
        );
        drop(specs);
        assert_eq!(
            result.sandbox,
            Some(ShellSandboxInfo {
                mode: SandboxMode::WorkspaceWrite,
                denied: true,
                enforcement: Some(Enforcement::Partial),
                runner_failed: false,
            })
        );
        assert_eq!(result.stdout.text, "out");
        assert!(!result.timed_out);
    }

    #[test]
    fn danger_full_access_bypasses_the_provider_and_reports_no_enforcement() {
        let (executor, sandbox, subprocess) =
            executor(outcome(Some(0), "free", ""), Enforcement::Full);
        let spec = executor
            .resolve(BashExecRequest {
                command: "echo free".into(),
                sandbox_policy: Some(policy(SandboxMode::DangerFullAccess)),
                ..Default::default()
            })
            .unwrap();
        let result =
            block_on(async { executor.execute(spec).await.unwrap().result().await }).unwrap();
        assert!(sandbox.calls.lock().unwrap().is_empty());
        assert_eq!(
            subprocess.specs.lock().unwrap()[0].program,
            OsString::from("bash")
        );
        assert_eq!(
            result.sandbox,
            Some(ShellSandboxInfo {
                mode: SandboxMode::DangerFullAccess,
                denied: false,
                enforcement: None,
                runner_failed: false,
            })
        );
    }

    #[test]
    fn settled_runner_failure_outranks_denial_and_fails_closed_with_the_fatal_line() {
        let (executor, _, _) = executor(
            outcome(
                Some(125),
                "",
                "runner: cannot open rule path: /x: Permission denied",
            ),
            Enforcement::Full,
        );
        let spec = executor
            .resolve(BashExecRequest {
                command: "true".into(),
                ..Default::default()
            })
            .unwrap();
        let error = block_on(async { executor.execute(spec).await.unwrap().result().await })
            .err()
            .unwrap();
        assert_eq!(error.code(), Some(SANDBOX_UNAVAILABLE));
        assert!(
            error
                .to_string()
                .contains("runner: cannot open rule path: /x: Permission denied")
        );
    }

    #[test]
    fn synchronous_runner_spawn_failure_is_contained_then_fails_closed() {
        let sandbox = Arc::new(RecordingSandbox::new(Enforcement::Full));
        let subprocess = Arc::new(FixtureSubprocess::failing(
            io::ErrorKind::NotFound,
            "spawn sandbox-runner ENOENT",
        ));
        let executor = SandboxBashExecutor::with_async_provider(
            shell_config(),
            policy(SandboxMode::ReadOnly),
            sandbox,
            subprocess,
        );
        let spec = executor
            .resolve(BashExecRequest {
                command: "true".into(),
                ..Default::default()
            })
            .unwrap();
        let mut execution = block_on(executor.execute(spec)).unwrap();
        assert!(
            execution
                .read_output()
                .delta
                .contains("subprocess failed before reporting an outcome:")
        );
        assert_eq!(
            execution.sandbox(),
            Some(ShellSandboxInfo {
                mode: SandboxMode::ReadOnly,
                denied: false,
                enforcement: Some(Enforcement::Full),
                runner_failed: true,
            })
        );
        let error = block_on(execution.result()).err().unwrap();
        assert_eq!(error.code(), Some(SANDBOX_UNAVAILABLE));
    }

    #[test]
    fn invalid_workdir_spawn_failure_remains_an_ordinary_io_error() {
        let sandbox = Arc::new(RecordingSandbox::new(Enforcement::Full));
        let subprocess = Arc::new(FixtureSubprocess::failing(
            io::ErrorKind::NotFound,
            "spawn sandbox-runner ENOENT",
        ));
        let executor = SandboxBashExecutor::with_async_provider(
            shell_config(),
            policy(SandboxMode::ReadOnly),
            sandbox,
            subprocess,
        );
        let spec = executor
            .resolve(BashExecRequest {
                command: "true".into(),
                workdir: Some(PathBuf::from("/definitely/missing-dsh-workdir")),
                ..Default::default()
            })
            .unwrap();
        let error = block_on(async { executor.execute(spec).await.unwrap().result().await })
            .err()
            .unwrap();
        assert_ne!(error.code(), Some(SANDBOX_UNAVAILABLE));
        assert!(matches!(error, BashSandboxError::Io(_)));
    }

    #[test]
    fn resolve_defaults_policy_caps_timeout_and_layers_managed_environment() {
        let (executor, _, _) = executor(outcome(Some(0), "", ""), Enforcement::Full);
        let spec = executor
            .resolve(BashExecRequest {
                command: "true".into(),
                timeout: Some(Duration::from_secs(10)),
                env: BTreeMap::from([("BASE".into(), "ordinary".into())]),
                dsh_env: BTreeMap::from([("BASE".into(), "managed".into())]),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(spec.timeout, Duration::from_millis(200));
        assert_eq!(spec.sandbox_policy.mode, SandboxMode::ReadOnly);
        assert_eq!(
            spec.env.get(OsStr::new("BASE")),
            Some(&OsString::from("managed"))
        );
        assert_eq!(
            spec.env.get(OsStr::new("TERM")),
            Some(&OsString::from("dumb"))
        );
        assert!(
            executor
                .resolve(BashExecRequest {
                    stdout_max_bytes: Some(0),
                    ..Default::default()
                })
                .is_err()
        );
    }

    #[test]
    fn already_cancelled_execution_never_consults_the_provider_or_spawns() {
        let (executor, sandbox, subprocess) = executor(outcome(Some(0), "", ""), Enforcement::Full);
        let cancellation = CancellationToken::default();
        cancellation.cancel();
        let spec = executor
            .resolve(BashExecRequest {
                command: "true".into(),
                cancellation,
                ..Default::default()
            })
            .unwrap();
        let error = block_on(executor.execute(spec)).err().unwrap();
        assert!(matches!(error, BashSandboxError::Cancelled));
        assert!(sandbox.calls.lock().unwrap().is_empty());
        assert!(subprocess.specs.lock().unwrap().is_empty());
    }
    struct PendingSandbox {
        entered: Arc<StdMutex<usize>>,
    }

    #[dsh_prelude::async_trait]
    impl AsyncBashSandboxProvider for PendingSandbox {
        async fn confine(
            &self,
            _argv: Vec<OsString>,
            _policy: &SandboxExecutionPolicy,
            _cancellation: &CancellationToken,
        ) -> Result<ConfinedCommand, BashSandboxError> {
            *self.entered.lock().unwrap() += 1;
            std::future::pending().await
        }
    }

    #[test]
    fn preparation_timeout_produces_a_timed_out_result_and_never_spawns() {
        let sandbox = Arc::new(PendingSandbox {
            entered: Arc::new(StdMutex::new(0)),
        });
        let subprocess = Arc::new(FixtureSubprocess::new(outcome(Some(0), "", "")));
        let executor = SandboxBashExecutor::with_async_provider(
            shell_config(),
            policy(SandboxMode::ReadOnly),
            sandbox.clone(),
            subprocess.clone(),
        );
        let spec = executor
            .resolve(BashExecRequest {
                command: "true".into(),
                timeout: Some(Duration::from_millis(5)),
                ..Default::default()
            })
            .unwrap();
        let result = block_on(async {
            let mut execution = executor.execute(spec).await.unwrap();
            assert_eq!(execution.read_output().delta, "");
            assert_eq!(execution.sandbox(), None);
            execution.result().await
        })
        .unwrap();
        assert_eq!(result.exit_code, None);
        assert_eq!(result.signal, None);
        assert!(result.timed_out);
        assert!(!result.aborted);
        assert_eq!(result.stdout, CollectedOutput::default());
        assert_eq!(result.stderr, CollectedOutput::default());
        assert_eq!(
            result.sandbox,
            Some(ShellSandboxInfo {
                mode: SandboxMode::ReadOnly,
                denied: false,
                enforcement: None,
                runner_failed: false,
            })
        );
        assert_eq!(*sandbox.entered.lock().unwrap(), 1);
        assert!(subprocess.specs.lock().unwrap().is_empty());
    }

    #[test]
    fn cancellation_during_preparation_wins_and_never_spawns() {
        let sandbox = Arc::new(PendingSandbox {
            entered: Arc::new(StdMutex::new(0)),
        });
        let subprocess = Arc::new(FixtureSubprocess::new(outcome(Some(0), "", "")));
        let executor = SandboxBashExecutor::with_async_provider(
            shell_config(),
            policy(SandboxMode::ReadOnly),
            sandbox.clone(),
            subprocess.clone(),
        );
        let cancellation = CancellationToken::default();
        let spec = executor
            .resolve(BashExecRequest {
                command: "true".into(),
                cancellation: cancellation.clone(),
                ..Default::default()
            })
            .unwrap();
        block_on(async {
            let entered = sandbox.entered.clone();
            let task = dsh_prelude::tokio::spawn(async move { executor.execute(spec).await });
            for _ in 0..100 {
                if *entered.lock().unwrap() == 1 {
                    break;
                }
                dsh_prelude::tokio::task::yield_now().await;
            }
            assert_eq!(*entered.lock().unwrap(), 1);
            cancellation.cancel();
            let error = task.await.unwrap().err().unwrap();
            assert!(matches!(error, BashSandboxError::Cancelled));
        });
        assert!(subprocess.specs.lock().unwrap().is_empty());
    }
    struct VaryingSandbox;

    #[dsh_prelude::async_trait]
    impl AsyncBashSandboxProvider for VaryingSandbox {
        async fn confine(
            &self,
            argv: Vec<OsString>,
            policy: &SandboxExecutionPolicy,
            _cancellation: &CancellationToken,
        ) -> Result<ConfinedCommand, BashSandboxError> {
            let first = policy.session_id.as_deref() == Some("first");
            Ok(ConfinedCommand {
                argv,
                enforcement: if first {
                    Enforcement::Partial
                } else {
                    Enforcement::Full
                },
                denial_signatures: if first {
                    vec!["permission denied".into()]
                } else {
                    vec!["read-only file system".into()]
                },
                runner_failure_rules: Vec::new(),
            })
        }
    }

    #[test]
    fn overlapping_executions_keep_their_own_wrap_facts() {
        let sandbox = Arc::new(VaryingSandbox);
        let subprocess = Arc::new(FixtureSubprocess::new(outcome(
            Some(1),
            "",
            "x: Permission denied",
        )));
        let executor = SandboxBashExecutor::with_async_provider(
            shell_config(),
            policy(SandboxMode::ReadOnly),
            sandbox,
            subprocess,
        );
        let first_policy = SandboxExecutionPolicy {
            session_id: Some("first".into()),
            ..policy(SandboxMode::ReadOnly)
        };
        let first = executor
            .resolve(BashExecRequest {
                command: "slow".into(),
                sandbox_policy: Some(first_policy),
                ..Default::default()
            })
            .unwrap();
        let second = executor
            .resolve(BashExecRequest {
                command: "quick".into(),
                ..Default::default()
            })
            .unwrap();
        let (first, second) = block_on(async {
            let first = executor.execute(first).await.unwrap();
            let second = executor.execute(second).await.unwrap();
            (
                first.result().await.unwrap(),
                second.result().await.unwrap(),
            )
        });
        assert_eq!(
            first.sandbox,
            Some(ShellSandboxInfo {
                mode: SandboxMode::ReadOnly,
                denied: true,
                enforcement: Some(Enforcement::Partial),
                runner_failed: false,
            })
        );
        assert_eq!(
            second.sandbox,
            Some(ShellSandboxInfo {
                mode: SandboxMode::ReadOnly,
                denied: false,
                enforcement: Some(Enforcement::Full),
                runner_failed: false,
            })
        );
    }
    struct LegacyRecordingSandbox {
        calls: StdMutex<Vec<Vec<OsString>>>,
    }

    impl ArgvSandbox for LegacyRecordingSandbox {
        fn confine(
            &self,
            argv: Vec<OsString>,
            policy: &Policy,
        ) -> Result<dsh_sandbox_sandbox::units::u110b::ConfinedArgv, SandboxError> {
            assert_eq!(policy.mode, SandboxMode::ReadOnly);
            self.calls.lock().unwrap().push(argv.clone());
            Ok(dsh_sandbox_sandbox::units::u110b::ConfinedArgv {
                argv: std::iter::once(OsString::from("legacy-runner"))
                    .chain(argv)
                    .collect(),
                enforcement: Enforcement::Full,
                denial_signatures: &[],
            })
        }
    }

    #[test]
    fn compatibility_constructor_still_confines_unlabelled_shell_requests() {
        let sandbox = Arc::new(LegacyRecordingSandbox {
            calls: StdMutex::new(Vec::new()),
        });
        let subprocess = Arc::new(FixtureSubprocess::new(outcome(Some(0), "ok", "")));
        let shell = sandboxed_bash(
            shell_config(),
            Policy {
                mode: SandboxMode::ReadOnly,
                workspace_root: std::env::current_dir().unwrap(),
                additional_writable_roots: Vec::new(),
            },
            sandbox.clone(),
            subprocess.clone(),
        );
        let spec = shell
            .resolve(dsh_shell_shell::ShellRequest {
                command: "true".into(),
                ..Default::default()
            })
            .unwrap();
        let outcome = block_on(async { shell.execute(spec).unwrap().wait().await }).unwrap();
        assert_eq!(outcome.exit_code, Some(0));
        assert_eq!(
            sandbox.calls.lock().unwrap()[0],
            vec![
                OsString::from("bash"),
                OsString::from("-c"),
                OsString::from("true")
            ]
        );
        let specs = subprocess.specs.lock().unwrap();
        assert_eq!(specs[0].program, OsString::from("legacy-runner"));
        assert_eq!(
            specs[0].env.get(OsStr::new("TERM")),
            Some(&OsString::from("dumb"))
        );
    }
}
