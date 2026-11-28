use super::collector::{CollectedOutput, CollectedRead, OutputCollector};
use super::config::{
    MAX_TIMER_DELAY_MS, assert_positive_finite, assert_serviceable_pwsh_config, byte_limit,
    clamp_timeout, duration_from_ms,
};
use super::resolve::resolve_current_pwsh_path;
use super::{ENCODING_PREAMBLE, ENV_OVERRIDES};
use dsh_shell_shell::ExpiryPolicy;
use dsh_subprocess_subprocess::units::u111c::{merge_child_env, scrubbed_parent_env};
use dsh_subprocess_subprocess::{
    CancellationToken, ExecutionProvider, OutputStream, ProcessOutcome,
};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fmt::{self, Display, Formatter};
use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

pub type Environment = BTreeMap<String, String>;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ShellExpiryPolicy {
    #[default]
    Kill,
    None,
}

impl From<ShellExpiryPolicy> for ExpiryPolicy {
    fn from(value: ShellExpiryPolicy) -> Self {
        match value {
            ShellExpiryPolicy::Kill => ExpiryPolicy::Kill,
            ShellExpiryPolicy::None => ExpiryPolicy::None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxEnforcement {
    Full,
    Partial,
}

/// Sandbox facts for one run. The unsandboxed local executor never stamps
/// these; confining executors attach them through their integration layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellSandboxInfo {
    pub mode: SandboxMode,
    pub denied: bool,
    pub enforcement: Option<SandboxEnforcement>,
    pub runner_failed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SandboxMode {
    ReadOnly,
    WorkspaceWrite,
    DangerFullAccess,
}

/// Fully resolved per-call sandbox policy. The unsandboxed local executor
/// carries it through the spec and leaves enforcement to confining executors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxExecutionPolicy {
    pub mode: SandboxMode,
    pub workspace_root: PathBuf,
    pub additional_writable_roots: Vec<PathBuf>,
    pub session_id: Option<String>,
}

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
    pub sandbox_policy: Option<SandboxExecutionPolicy>,
}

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
    pub sandbox_policy: Option<SandboxExecutionPolicy>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ShellProcessStatus {
    #[default]
    Running,
    Completed,
    Killed,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShellProcessRead {
    pub delta: String,
    pub lossy: bool,
    pub stdout_spill_path: Option<PathBuf>,
    pub stderr_spill_path: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ShellRunResult {
    pub exit_code: Option<i32>,
    pub signal: Option<String>,
    pub timed_out: bool,
    pub aborted: bool,
    pub timeout_ms: f64,
    pub stdout: CollectedOutput,
    pub stderr: CollectedOutput,
    pub sandbox: Option<ShellSandboxInfo>,
}

/// Cloneable infrastructure failure carried by `result()`. Rust `io::Error`
/// is not cloneable; this preserves its kind and user-visible message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellExecutionError {
    pub kind: io::ErrorKind,
    pub message: String,
}

impl ShellExecutionError {
    fn from_io(error: &io::Error) -> Self {
        Self {
            kind: error.kind(),
            message: error.to_string(),
        }
    }
}

impl Display for ShellExecutionError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for ShellExecutionError {}

#[derive(Debug, Clone)]
struct ProviderFailure {
    error: ShellExecutionError,
    note: String,
}

struct ExecutionState {
    status: ShellProcessStatus,
    exit_code: Option<i32>,
    signal: Option<String>,
    stdout: OutputCollector,
    stderr: OutputCollector,
    stdout_offset: u64,
    stderr_offset: u64,
    provider_failure: Option<ProviderFailure>,
    provider_failure_reported: bool,
    sandbox: Option<ShellSandboxInfo>,
}

struct DeadlineState {
    timeout_fired: AtomicBool,
}

struct DeadlineWiring {
    spawn_token: CancellationToken,
    upstream: Option<CancellationToken>,
    timeout_at: Option<Instant>,
    expiry: ShellExpiryPolicy,
    state: Arc<DeadlineState>,
    task: Mutex<Option<dsh_prelude::tokio::task::JoinHandle<()>>>,
}

impl DeadlineWiring {
    fn arm(
        upstream: Option<CancellationToken>,
        timeout_ms: f64,
        expiry: ShellExpiryPolicy,
    ) -> io::Result<Self> {
        if expiry == ShellExpiryPolicy::Kill {
            assert_positive_finite("deadline timeoutMs", timeout_ms)?;
            if timeout_ms > MAX_TIMER_DELAY_MS as f64 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "deadline timeoutMs must be a positive finite number no greater than {MAX_TIMER_DELAY_MS}"
                    ),
                ));
            }
        }
        let spawn_token = CancellationToken::default();
        if upstream
            .as_ref()
            .and_then(CancellationToken::cancelled_at)
            .is_some()
        {
            spawn_token.cancel();
        }
        let timeout_at = if expiry == ShellExpiryPolicy::Kill {
            let duration = duration_from_ms(timeout_ms)?;
            Some(Instant::now().checked_add(duration).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidInput, "shell deadline overflow")
            })?)
        } else {
            None
        };
        let state = Arc::new(DeadlineState {
            timeout_fired: AtomicBool::new(false),
        });
        let task = if expiry == ShellExpiryPolicy::Kill || upstream.is_some() {
            let child = spawn_token.clone();
            let upstream_task = upstream.clone();
            let state_task = state.clone();
            Some(dsh_prelude::tokio::spawn(async move {
                match (timeout_at, upstream_task) {
                    (Some(deadline), Some(upstream)) => {
                        let sleep = dsh_prelude::tokio::time::sleep_until(
                            dsh_prelude::tokio::time::Instant::from_std(deadline),
                        );
                        dsh_prelude::tokio::pin!(sleep);
                        dsh_prelude::tokio::select! {
                            () = upstream.cancelled() => child.cancel(),
                            () = &mut sleep => {
                                state_task.timeout_fired.store(true, Ordering::SeqCst);
                                child.cancel();
                            }
                        }
                    }
                    (Some(deadline), None) => {
                        dsh_prelude::tokio::time::sleep_until(
                            dsh_prelude::tokio::time::Instant::from_std(deadline),
                        )
                        .await;
                        state_task.timeout_fired.store(true, Ordering::SeqCst);
                        child.cancel();
                    }
                    (None, Some(upstream)) => {
                        upstream.cancelled().await;
                        child.cancel();
                    }
                    (None, None) => {}
                }
            }))
        } else {
            None
        };
        Ok(Self {
            spawn_token,
            upstream,
            timeout_at,
            expiry,
            state,
            task: Mutex::new(task),
        })
    }

    fn disarm(&self) {
        if let Some(task) = self.task.lock().expect("deadline task poisoned").take() {
            task.abort();
        }
    }

    fn cancellation_active(&self) -> bool {
        self.spawn_token.cancelled_at().is_some()
            || self
                .upstream
                .as_ref()
                .and_then(CancellationToken::cancelled_at)
                .is_some()
    }

    fn classify(&self) -> (bool, bool) {
        let upstream_at = self
            .upstream
            .as_ref()
            .and_then(CancellationToken::cancelled_at);
        if self.expiry == ShellExpiryPolicy::None {
            return (false, upstream_at.is_some());
        }
        if self.state.timeout_fired.load(Ordering::SeqCst) {
            let timeout_at = self.timeout_at.expect("kill expiry has a deadline");
            let timeout_first = upstream_at.is_none_or(|aborted_at| timeout_at <= aborted_at);
            return (timeout_first, !timeout_first);
        }
        (false, upstream_at.is_some())
    }
}

pub type ProcessDoneHook = dyn Fn(ProcessDone) + Send + Sync + 'static;

struct ExecutionInner {
    state: Arc<Mutex<ExecutionState>>,
    settled: dsh_prelude::tokio::sync::watch::Sender<bool>,
    wiring: DeadlineWiring,
    timeout_ms: f64,
    process_done_hook: Option<Arc<ProcessDoneHook>>,
}

/// Facts passed to the settlement hook that subclasses use in the TypeScript
/// object model. The hook observes one settled execution exactly once.
pub struct ProcessDone {
    pub execution: ShellExecution,
    pub stderr: String,
    pub provider_rejected: bool,
    pub provider_error: Option<ShellExecutionError>,
}

/// Non-consuming offset reader over one captured stream.
#[derive(Clone)]
pub struct SubprocessOutputReader {
    state: Arc<Mutex<ExecutionState>>,
    stream: OutputStream,
}

impl SubprocessOutputReader {
    pub fn read_from(&self, from_byte: u64) -> CollectedRead {
        let state = self.state.lock().expect("execution state poisoned");
        read_stream(&state, self.stream, from_byte)
    }
}

pub struct ShellObservedStreams {
    pub stdout: SubprocessOutputReader,
    pub stderr: SubprocessOutputReader,
}

/// The cloneable live execution handle. Clones observe the same process and
/// share the consuming output cursor, exactly as aliases of the JavaScript
/// handle do.
pub struct ShellExecution {
    inner: Arc<ExecutionInner>,
}

impl Clone for ShellExecution {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
        }
    }
}

impl ShellExecution {
    pub fn status(&self) -> ShellProcessStatus {
        self.inner
            .state
            .lock()
            .expect("execution state poisoned")
            .status
    }

    pub fn exit_code(&self) -> Option<i32> {
        self.inner
            .state
            .lock()
            .expect("execution state poisoned")
            .exit_code
    }

    pub fn signal(&self) -> Option<String> {
        self.inner
            .state
            .lock()
            .expect("execution state poisoned")
            .signal
            .clone()
    }

    /// Stamp sandbox facts for a confined execution. Confining executors call
    /// this from their settlement hook; the unsandboxed local executor never
    /// stamps anything itself.
    pub fn stamp_sandbox(&self, sandbox: ShellSandboxInfo) {
        self.inner
            .state
            .lock()
            .expect("execution state poisoned")
            .sandbox = Some(sandbox);
    }

    /// Sandbox facts stamped once a confined process settles. Local
    /// unsandboxed executions always return `None`.
    pub fn sandbox(&self) -> Option<ShellSandboxInfo> {
        self.inner
            .state
            .lock()
            .expect("execution state poisoned")
            .sandbox
            .clone()
    }

    pub fn observed(&self) -> ShellObservedStreams {
        ShellObservedStreams {
            stdout: SubprocessOutputReader {
                state: Arc::clone(&self.inner.state),
                stream: OutputStream::Stdout,
            },
            stderr: SubprocessOutputReader {
                state: Arc::clone(&self.inner.state),
                stream: OutputStream::Stderr,
            },
        }
    }

    /// Settles when the underlying process closes. It never fails: provider
    /// failure is represented as a killed handle and surfaced on stderr/result.
    pub async fn done(&self) {
        let mut settled = self.inner.settled.subscribe();
        if *settled.borrow() {
            return;
        }
        let _ = settled.wait_for(|value| *value).await;
    }

    /// Consuming incremental output read. Stderr is appended in a marked
    /// section, with a separator inserted only when the stdout chunk does not
    /// already end in a newline.
    pub fn read_output(&self) -> ShellProcessRead {
        let mut state = self.inner.state.lock().expect("execution state poisoned");
        let out = state.stdout.read_from(state.stdout_offset);
        let err = state.stderr.read_from(state.stderr_offset);
        state.stdout_offset = out.next_offset;
        state.stderr_offset = err.next_offset;

        let provider_failure = if state.provider_failure_reported {
            String::new()
        } else if let Some(note) = state
            .provider_failure
            .as_ref()
            .map(|failure| failure.note.clone())
        {
            state.provider_failure_reported = true;
            note
        } else {
            String::new()
        };

        let failure_separator = if !err.text.is_empty() && !err.text.ends_with('\n') {
            "\n"
        } else {
            ""
        };
        let err_text = if provider_failure.is_empty() {
            err.text
        } else {
            format!(
                "{err_text}{failure_separator}{provider_failure}",
                err_text = err.text
            )
        };
        let separator = if !out.text.is_empty() && !out.text.ends_with('\n') {
            "\n"
        } else {
            ""
        };
        let delta = if err_text.is_empty() {
            out.text
        } else {
            format!(
                "{out_text}{separator}[stderr]\n{err_text}",
                out_text = out.text
            )
        };
        ShellProcessRead {
            delta,
            lossy: out.lossy || err.lossy,
            stdout_spill_path: out.spill_path,
            stderr_spill_path: err.spill_path,
        }
    }

    /// Terminate the provider-managed range. The first call stamps the handle
    /// killed immediately; later calls and calls after natural settlement no-op.
    pub fn kill(&self) -> bool {
        let mut state = self.inner.state.lock().expect("execution state poisoned");
        if state.status != ShellProcessStatus::Running {
            return false;
        }
        state.status = ShellProcessStatus::Killed;
        drop(state);
        self.inner.wiring.spawn_token.cancel();
        true
    }

    /// Foreground projection. Infrastructure failure rejects; nonzero exits,
    /// timeout kills, and abort kills resolve with a descriptive result.
    pub async fn result(&self) -> Result<ShellRunResult, ShellExecutionError> {
        self.done().await;
        let mut state = self.inner.state.lock().expect("execution state poisoned");
        if let Some(failure) = &state.provider_failure {
            return Err(failure.error.clone());
        }
        let (timed_out, aborted) = self.inner.wiring.classify();
        Ok(ShellRunResult {
            exit_code: state.exit_code,
            signal: state.signal.clone(),
            timed_out,
            aborted,
            timeout_ms: self.inner.timeout_ms,
            stdout: state.stdout.finalize(),
            stderr: state.stderr.finalize(),
            sandbox: state.sandbox.clone(),
        })
    }
}

fn read_stream(state: &ExecutionState, stream: OutputStream, from_byte: u64) -> CollectedRead {
    if stream == OutputStream::Stderr {
        if let Some(failure) = &state.provider_failure {
            let note = failure.note.as_bytes();
            let start = note.len().min(from_byte as usize);
            return CollectedRead {
                text: String::from_utf8_lossy(&note[start..]).into_owned(),
                next_offset: note.len() as u64,
                lossy: false,
                spill_path: None,
            };
        }
    }
    match stream {
        OutputStream::Stdout => state.stdout.read_from(from_byte),
        OutputStream::Stderr => state.stderr.read_from(from_byte),
    }
}

#[cfg(all(unix, target_os = "linux"))]
fn named_signal(signal: i32) -> Option<&'static str> {
    Some(match signal {
        1 => "SIGHUP",
        2 => "SIGINT",
        3 => "SIGQUIT",
        4 => "SIGILL",
        5 => "SIGTRAP",
        6 => "SIGABRT",
        7 => "SIGBUS",
        8 => "SIGFPE",
        9 => "SIGKILL",
        10 => "SIGUSR1",
        11 => "SIGSEGV",
        12 => "SIGUSR2",
        13 => "SIGPIPE",
        14 => "SIGALRM",
        15 => "SIGTERM",
        _ => return None,
    })
}

#[cfg(all(unix, target_os = "macos"))]
fn named_signal(signal: i32) -> Option<&'static str> {
    Some(match signal {
        1 => "SIGHUP",
        2 => "SIGINT",
        3 => "SIGQUIT",
        4 => "SIGILL",
        5 => "SIGTRAP",
        6 => "SIGABRT",
        7 => "SIGBUS",
        8 => "SIGFPE",
        9 => "SIGKILL",
        11 => "SIGSEGV",
        12 => "SIGSYS",
        13 => "SIGPIPE",
        14 => "SIGALRM",
        15 => "SIGTERM",
        30 => "SIGUSR1",
        31 => "SIGUSR2",
        _ => return None,
    })
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn named_signal(_: i32) -> Option<&'static str> {
    None
}

#[cfg(unix)]
fn signal_name(signal: i32) -> String {
    named_signal(signal).map_or_else(|| format!("SIG{signal}"), str::to_string)
}

#[cfg(not(unix))]
fn signal_name(signal: i32) -> String {
    format!("SIG{signal}")
}

fn provider_note(error: &io::Error) -> String {
    // TypeScript's String(Error) includes the constructor name. Keeping that
    // shape preserves the stable model-facing note for the common Error case.
    format!("subprocess failed before reporting an outcome: Error: {error}")
}

fn call_process_done(
    inner: &Arc<ExecutionInner>,
    stderr: String,
    provider_rejected: bool,
    provider_error: Option<ShellExecutionError>,
) {
    if let Some(hook) = &inner.process_done_hook {
        hook(ProcessDone {
            execution: ShellExecution {
                inner: inner.clone(),
            },
            stderr,
            provider_rejected,
            provider_error,
        });
    }
}

fn settle(inner: &Arc<ExecutionInner>) {
    inner.settled.send_replace(true);
}

fn finish_success(inner: Arc<ExecutionInner>, outcome: ProcessOutcome) {
    let stderr = {
        let mut state = inner.state.lock().expect("execution state poisoned");
        state.stdout.reconcile_final_tail(&outcome.stdout);
        state.stderr.reconcile_final_tail(&outcome.stderr);
        state.stdout.seal();
        state.stderr.seal();
        if state.status == ShellProcessStatus::Running {
            state.status = if inner.wiring.cancellation_active() || outcome.signal.is_some() {
                ShellProcessStatus::Killed
            } else {
                ShellProcessStatus::Completed
            };
        }
        state.exit_code = outcome.exit_code;
        state.signal = outcome.signal.map(signal_name);
        state.stderr.read_from(0).text
    };
    call_process_done(&inner, stderr, false, None);
    inner.wiring.disarm();
    settle(&inner);
}

fn finish_cancellation_rejection(inner: Arc<ExecutionInner>) {
    let stderr = {
        let mut state = inner.state.lock().expect("execution state poisoned");
        state.stdout.seal();
        state.stderr.seal();
        state.status = ShellProcessStatus::Killed;
        state.stderr.read_from(0).text
    };
    call_process_done(&inner, stderr, false, None);
    inner.wiring.disarm();
    settle(&inner);
}

fn finish_provider_failure(inner: Arc<ExecutionInner>, error: io::Error) {
    let failure = ProviderFailure {
        error: ShellExecutionError::from_io(&error),
        note: provider_note(&error),
    };
    let note = failure.note.clone();
    let provider_error = failure.error.clone();
    {
        let mut state = inner.state.lock().expect("execution state poisoned");
        state.stdout.seal();
        state.stderr.seal();
        state.status = ShellProcessStatus::Killed;
        state.provider_failure = Some(failure);
    }
    call_process_done(&inner, note, true, Some(provider_error));
    inner.wiring.disarm();
    settle(&inner);
}

fn collector_task(
    inner: Arc<ExecutionInner>,
    mut events: dsh_prelude::tokio::sync::broadcast::Receiver<
        dsh_subprocess_subprocess::OutputChunk,
    >,
) -> dsh_prelude::tokio::task::JoinHandle<()> {
    dsh_prelude::tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(chunk) => {
                    let mut state = inner.state.lock().expect("execution state poisoned");
                    let collector = match chunk.stream {
                        OutputStream::Stdout => &mut state.stdout,
                        OutputStream::Stderr => &mut state.stderr,
                    };
                    if chunk.offset > collector.total() {
                        collector.note_gap(chunk.offset - collector.total());
                    }
                    if chunk.offset == collector.total() {
                        collector.push(&chunk.bytes);
                    }
                }
                Err(dsh_prelude::tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    // The next chunk's per-stream byte offset exposes the exact
                    // gap. If no later chunk arrives, final-tail reconciliation
                    // still repairs the retained tail and discards incomplete spills.
                }
                Err(dsh_prelude::tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    })
}

/// Local PowerShell executor over the subprocess execution-provider seam.
pub struct PwshLocalExecutor {
    config: super::Config,
    subprocess: Arc<dyn ExecutionProvider>,
    declared_pwsh_path: Mutex<Option<String>>,
    resolved_pwsh_path: Mutex<String>,
    process_done_hook: Option<Arc<ProcessDoneHook>>,
}

impl PwshLocalExecutor {
    pub fn new(config: super::Config, subprocess: Arc<dyn ExecutionProvider>) -> Self {
        Self::new_with_process_done_hook(config, subprocess, None)
    }

    pub fn new_with_process_done_hook(
        config: super::Config,
        subprocess: Arc<dyn ExecutionProvider>,
        process_done_hook: Option<Arc<ProcessDoneHook>>,
    ) -> Self {
        let declared = config.pwsh_path.get();
        Self {
            resolved_pwsh_path: Mutex::new(resolve_current_pwsh_path(declared.as_deref())),
            declared_pwsh_path: Mutex::new(declared),
            config,
            subprocess,
            process_done_hook,
        }
    }

    /// The pwsh executable every command runs through. A changed declared path
    /// is probed again on the next read, matching volatile plugin config.
    pub fn pwsh_path(&self) -> String {
        let declared = self.config.pwsh_path.get();
        let mut declared_slot = self
            .declared_pwsh_path
            .lock()
            .expect("pwsh path declaration poisoned");
        if *declared_slot != declared {
            *self
                .resolved_pwsh_path
                .lock()
                .expect("resolved pwsh path poisoned") =
                resolve_current_pwsh_path(declared.as_deref());
            *declared_slot = declared;
        }
        self.resolved_pwsh_path
            .lock()
            .expect("resolved pwsh path poisoned")
            .clone()
    }

    /// Resolve a request into a fully specified spec: fill the working
    /// directory, timeout, output budget, expiry policy, and optional fields.
    pub fn resolve(&self, request: ShellExecRequest) -> io::Result<ShellExecSpec> {
        assert_serviceable_pwsh_config(&self.config)?;
        let timeout_ms = clamp_timeout(
            request.timeout_ms,
            self.config.timeout_ms.get(),
            self.config.max_timeout_ms.get(),
            "pwsh-local: request.timeoutMs",
        )?;
        let stdout_max_bytes = request
            .stdout_max_bytes
            .unwrap_or_else(|| self.config.max_output_bytes.get());
        assert_positive_finite("request.stdoutMaxBytes", stdout_max_bytes)?;
        let workdir = match request
            .workdir
            .or_else(|| self.config.cwd.get().map(PathBuf::from))
        {
            Some(path) => path,
            None => std::env::current_dir()?,
        };
        Ok(ShellExecSpec {
            command: request.command,
            workdir,
            timeout_ms,
            on_expiry: request.on_expiry.unwrap_or_default(),
            stdout_max_bytes,
            signal: request.signal,
            stdin: request.stdin,
            env: request.env,
            dsh_env: request.dsh_env,
            sandbox_policy: request.sandbox_policy,
        })
    }

    /// The local executor confines nothing, so it has no default sandbox mode.
    pub fn sandbox_mode(&self) -> Option<SandboxMode> {
        None
    }

    pub fn config(&self) -> &super::Config {
        &self.config
    }

    /// The exact PowerShell invocation argv for one resolved spec. The command
    /// remains ONE argv element after `-Command`; no intermediate shell quoting
    /// layer exists.
    pub fn argv(&self, spec: &ShellExecSpec) -> Vec<OsString> {
        vec![
            self.pwsh_path().into(),
            "-NoLogo".into(),
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-Command".into(),
            format!("{ENCODING_PREAMBLE}{}", spec.command).into(),
        ]
    }

    pub async fn execute(&self, spec: ShellExecSpec) -> io::Result<ShellExecution> {
        let argv = self.argv(&spec);
        self.execute_argv(spec, argv).await
    }

    /// Execute explicit argv with this executor's lifecycle, environment,
    /// output, deadline, and cancellation semantics.
    pub async fn execute_argv(
        &self,
        spec: ShellExecSpec,
        argv: Vec<OsString>,
    ) -> io::Result<ShellExecution> {
        self.execute_ready_argv(spec, argv, None::<fn(&ShellExecution)>)
            .await
    }

    pub async fn execute_argv_with_start_hook(
        &self,
        spec: ShellExecSpec,
        argv: Vec<OsString>,
        on_started: impl FnOnce(&ShellExecution),
    ) -> io::Result<ShellExecution> {
        self.execute_ready_argv(spec, argv, Some(on_started)).await
    }

    /// Execute argv prepared asynchronously under the execution cancellation
    /// token. Timeout during preparation returns an already-settled timed-out
    /// handle; caller cancellation rejects preparation/execution instead.
    pub async fn execute_prepared_argv<F, Fut>(
        &self,
        spec: ShellExecSpec,
        prepare: F,
    ) -> io::Result<ShellExecution>
    where
        F: FnOnce(CancellationToken) -> Fut,
        Fut: Future<Output = io::Result<Vec<OsString>>>,
    {
        let wiring = self.arm_deadline(&spec)?;
        let token = wiring.spawn_token.clone();
        let mut preparation_timed_out = false;
        let argv = if token.cancelled_at().is_some() {
            let (timed_out, _) = wiring.classify();
            if timed_out {
                preparation_timed_out = true;
                Vec::new()
            } else {
                wiring.disarm();
                return Err(io::Error::new(
                    io::ErrorKind::Interrupted,
                    "pwsh-local: execution preparation aborted",
                ));
            }
        } else {
            let cancellation = token.clone();
            let cancelled = async move { cancellation.cancelled().await };
            dsh_prelude::tokio::pin!(cancelled);
            let preparation = prepare(token.clone());
            dsh_prelude::tokio::pin!(preparation);
            match dsh_prelude::tokio::select! {
                result = &mut preparation => Some(result),
                () = &mut cancelled => None,
            } {
                Some(Ok(argv)) if token.cancelled_at().is_none() => argv,
                Some(Ok(_)) | None => {
                    let (timed_out, _) = wiring.classify();
                    if timed_out {
                        preparation_timed_out = true;
                        Vec::new()
                    } else {
                        wiring.disarm();
                        return Err(io::Error::new(
                            io::ErrorKind::Interrupted,
                            "pwsh-local: execution preparation aborted",
                        ));
                    }
                }
                Some(Err(error)) => {
                    let (timed_out, _) = wiring.classify();
                    if timed_out {
                        preparation_timed_out = true;
                        Vec::new()
                    } else {
                        wiring.disarm();
                        return Err(error);
                    }
                }
            }
        };
        self.spawn_execution(
            spec,
            argv,
            wiring,
            preparation_timed_out,
            None::<fn(&ShellExecution)>,
        )
        .await
    }

    async fn execute_ready_argv(
        &self,
        spec: ShellExecSpec,
        argv: Vec<OsString>,
        on_started: Option<impl FnOnce(&ShellExecution)>,
    ) -> io::Result<ShellExecution> {
        let wiring = self.arm_deadline(&spec)?;
        self.spawn_execution(spec, argv, wiring, false, on_started)
            .await
    }

    fn arm_deadline(&self, spec: &ShellExecSpec) -> io::Result<DeadlineWiring> {
        DeadlineWiring::arm(spec.signal.clone(), spec.timeout_ms, spec.on_expiry)
    }

    fn spawn_spec(
        &self,
        spec: &ShellExecSpec,
        argv: Vec<OsString>,
        wiring: &DeadlineWiring,
    ) -> io::Result<dsh_subprocess_subprocess::SpawnSpec> {
        assert_positive_finite("request.stdoutMaxBytes", spec.stdout_max_bytes)?;
        let mut argv = argv.into_iter();
        let program = argv.next().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "pwsh argv must not be empty")
        })?;
        let mut overlays: Vec<(OsString, Option<OsString>)> = ENV_OVERRIDES
            .map(|(key, value)| (key.into(), Some(value.into())))
            .into_iter()
            .collect();
        if let Some(env) = &spec.env {
            overlays.extend(
                env.iter()
                    .map(|(key, value)| (key.clone().into(), Some(value.clone().into()))),
            );
        }
        if let Some(env) = &spec.dsh_env {
            overlays.extend(
                env.iter()
                    .map(|(key, value)| (key.clone().into(), Some(value.clone().into()))),
            );
        }
        Ok(dsh_subprocess_subprocess::SpawnSpec {
            program,
            args: argv.collect(),
            cwd: spec.workdir.clone(),
            env: merge_child_env(scrubbed_parent_env(), overlays),
            stdin: spec.stdin.as_ref().map(|stdin| stdin.clone().into_bytes()),
            stdout_limit: byte_limit(spec.stdout_max_bytes),
            stderr_limit: byte_limit(self.config.max_output_bytes.get()),
            drain_grace: duration_from_ms(self.config.grace_ms.get())?,
            cancellation: wiring.spawn_token.clone(),
            deadline: None,
        })
    }

    async fn spawn_execution(
        &self,
        spec: ShellExecSpec,
        argv: Vec<OsString>,
        wiring: DeadlineWiring,
        preparation_timed_out: bool,
        on_started: Option<impl FnOnce(&ShellExecution)>,
    ) -> io::Result<ShellExecution> {
        let stdout_limit = byte_limit(spec.stdout_max_bytes);
        let stderr_limit = byte_limit(self.config.max_output_bytes.get());
        let spill_limit = byte_limit(self.config.max_spill_bytes.get()) as u64;
        let (settled, _) = dsh_prelude::tokio::sync::watch::channel(false);
        let inner = Arc::new(ExecutionInner {
            state: Arc::new(Mutex::new(ExecutionState {
                status: ShellProcessStatus::Running,
                exit_code: None,
                signal: None,
                stdout: OutputCollector::new(stdout_limit, "stdout", spill_limit),
                stderr: OutputCollector::new(stderr_limit, "stderr", spill_limit),
                stdout_offset: 0,
                stderr_offset: 0,
                provider_failure: None,
                provider_failure_reported: false,
                sandbox: None,
            })),
            settled,
            wiring,
            timeout_ms: spec.timeout_ms,
            process_done_hook: self.process_done_hook.clone(),
        });
        let execution = ShellExecution {
            inner: inner.clone(),
        };

        if preparation_timed_out {
            finish_success(
                inner,
                ProcessOutcome {
                    exit_code: None,
                    signal: None,
                    stopped: None,
                    drain_expired: false,
                    stdout: Default::default(),
                    stderr: Default::default(),
                },
            );
            return Ok(execution);
        }

        let spawn_spec = match self.spawn_spec(&spec, argv, &execution.inner.wiring) {
            Ok(spec) => spec,
            Err(error) => {
                finish_provider_failure(inner, error);
                if let Some(on_started) = on_started {
                    on_started(&execution);
                }
                return Ok(execution);
            }
        };
        match self.subprocess.spawn(spawn_spec) {
            Ok(mut running) => {
                let events = running.take_events();
                let collector = events.map(|events| collector_task(inner.clone(), events));
                if let Some(on_started) = on_started {
                    on_started(&execution);
                }
                let wait_inner = inner.clone();
                dsh_prelude::tokio::spawn(async move {
                    let outcome = running.wait().await;
                    if let Some(collector) = collector {
                        let _ = collector.await;
                    }
                    match outcome {
                        Ok(outcome) => finish_success(wait_inner, outcome),
                        Err(error) => {
                            let cancellation_outcome = {
                                let state =
                                    wait_inner.state.lock().expect("execution state poisoned");
                                state.status == ShellProcessStatus::Killed
                                    || wait_inner.wiring.cancellation_active()
                            };
                            if cancellation_outcome {
                                finish_cancellation_rejection(wait_inner);
                            } else {
                                finish_provider_failure(wait_inner, error);
                            }
                        }
                    }
                });
            }
            Err(error) => {
                finish_provider_failure(inner, error);
                if let Some(on_started) = on_started {
                    on_started(&execution);
                }
            }
        }
        Ok(execution)
    }
}

#[cfg(test)]
mod tests {
    use super::super::Config;
    use super::*;
    use dsh_subprocess_subprocess::{
        CancellationToken, ExecutionProvider, OutputChunk, OutputRead as TailOutputRead,
        OutputStream, ProcessOutcome, ProcessWait, RunningProcess, SpawnSpec,
    };
    use std::ffi::{OsStr, OsString};
    use std::future::Future;
    use std::io;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    struct FakeProcess {
        events: Option<dsh_prelude::tokio::sync::broadcast::Receiver<OutputChunk>>,
        done: Option<dsh_prelude::tokio::sync::oneshot::Receiver<ProcessOutcome>>,
    }

    impl FakeProcess {
        fn new(
            chunks: Vec<OutputChunk>,
            done: dsh_prelude::tokio::sync::oneshot::Receiver<ProcessOutcome>,
        ) -> Self {
            let (events, receiver) = dsh_prelude::tokio::sync::broadcast::channel(64);
            for chunk in chunks {
                let _ = events.send(chunk);
            }
            Self {
                events: Some(receiver),
                done: Some(done),
            }
        }
    }

    impl RunningProcess for FakeProcess {
        fn id(&self) -> Option<u32> {
            Some(123)
        }

        fn kill(&self) {}

        fn read_output(&self, _: OutputStream, _: u64) -> TailOutputRead {
            TailOutputRead::default()
        }

        fn take_events(
            &mut self,
        ) -> Option<dsh_prelude::tokio::sync::broadcast::Receiver<OutputChunk>> {
            self.events.take()
        }

        fn wait(mut self: Box<Self>) -> ProcessWait {
            Box::pin(async move {
                self.done
                    .take()
                    .expect("fake process outcome")
                    .await
                    .map_err(|_| io::Error::other("fake process outcome sender dropped"))
            })
        }
    }

    struct FakeProvider {
        specs: Arc<Mutex<Vec<SpawnSpec>>>,
        senders: Arc<Mutex<Vec<dsh_prelude::tokio::sync::oneshot::Sender<ProcessOutcome>>>>,
        chunks: Vec<OutputChunk>,
        immediate: Mutex<Option<ProcessOutcome>>,
        failure: Option<(io::ErrorKind, &'static str)>,
    }

    impl FakeProvider {
        fn new(chunks: Vec<OutputChunk>, immediate: Option<ProcessOutcome>) -> Self {
            Self {
                specs: Arc::new(Mutex::new(Vec::new())),
                senders: Arc::new(Mutex::new(Vec::new())),
                chunks,
                immediate: Mutex::new(immediate),
                failure: None,
            }
        }

        fn failing(kind: io::ErrorKind, message: &'static str) -> Self {
            Self {
                failure: Some((kind, message)),
                ..Self::new(Vec::new(), None)
            }
        }
    }

    impl ExecutionProvider for FakeProvider {
        fn spawn(&self, spec: SpawnSpec) -> io::Result<Box<dyn RunningProcess>> {
            if let Some((kind, message)) = self.failure {
                return Err(io::Error::new(kind, message));
            }
            self.specs.lock().unwrap().push(spec);
            let (sender, receiver) = dsh_prelude::tokio::sync::oneshot::channel();
            if let Some(outcome) = self.immediate.lock().unwrap().take() {
                let _ = sender.send(outcome);
            } else {
                self.senders.lock().unwrap().push(sender);
            }
            Ok(Box::new(FakeProcess::new(self.chunks.clone(), receiver)))
        }
    }

    fn chunk(stream: OutputStream, offset: u64, bytes: &[u8]) -> OutputChunk {
        OutputChunk {
            stream,
            offset,
            bytes: bytes.to_vec(),
        }
    }

    fn output(bytes: &[u8], lossy: bool) -> TailOutputRead {
        TailOutputRead {
            bytes: bytes.to_vec(),
            next_offset: bytes.len() as u64,
            lossy,
        }
    }

    fn outcome(exit_code: Option<i32>, stdout: &[u8], stderr: &[u8]) -> ProcessOutcome {
        ProcessOutcome {
            exit_code,
            signal: None,
            stopped: None,
            drain_expired: false,
            stdout: output(stdout, false),
            stderr: output(stderr, false),
        }
    }

    fn test_config() -> Config {
        let config = Config::default();
        config.cwd.set(Some("workspace".into()));
        config
    }

    fn block_on_test(test: impl Future<Output = ()>) {
        dsh_prelude::tokio::runtime::Runtime::new()
            .unwrap()
            .block_on(test);
    }

    #[test]
    fn resolves_exact_argv_environment_stdin_and_projects_incremental_output() {
        block_on_test(async {
            let provider = Arc::new(FakeProvider::new(
                vec![
                    chunk(OutputStream::Stdout, 0, b"out\n"),
                    chunk(OutputStream::Stderr, 0, b"err\n"),
                ],
                Some(outcome(Some(0), b"out\n", b"err\n")),
            ));
            let specs = provider.specs.clone();
            let executor = PwshLocalExecutor::new(test_config(), provider);
            let spec = executor
                .resolve(ShellExecRequest {
                    command: "Write-Output hi".into(),
                    stdin: Some("piped\n".into()),
                    env: Some(Environment::from([(
                        "SEAM_VAR".to_string(),
                        "env-ok".to_string(),
                    )])),
                    dsh_env: Some(Environment::from([(
                        "DSH_SEAM_VAR".to_string(),
                        "dsh-ok".to_string(),
                    )])),
                    ..Default::default()
                })
                .unwrap();
            assert_eq!(spec.workdir, PathBuf::from("workspace"));
            assert_eq!(spec.timeout_ms, 120_000.0);

            let execution = executor.execute(spec).await.unwrap();
            execution.done().await;
            assert_eq!(execution.status(), ShellProcessStatus::Completed);
            assert_eq!(execution.exit_code(), Some(0));
            assert_eq!(execution.read_output().delta, "out\n[stderr]\nerr\n");
            assert_eq!(execution.read_output().delta, "");
            let observed = execution.observed();
            assert_eq!(observed.stdout.read_from(0).text, "out\n");
            assert_eq!(observed.stderr.read_from(0).text, "err\n");
            let result = execution.result().await.unwrap();
            assert_eq!(result.stdout.text, "out\n");
            assert_eq!(result.stderr.text, "err\n");
            assert!(!result.timed_out);
            assert!(!result.aborted);

            let specs = specs.lock().unwrap();
            assert_eq!(specs.len(), 1);
            let spawn = &specs[0];
            assert!(!spawn.program.is_empty());
            assert_eq!(spawn.args[0], OsString::from("-NoLogo"));
            assert_eq!(spawn.args[1], OsString::from("-NoProfile"));
            assert_eq!(spawn.args[2], OsString::from("-NonInteractive"));
            assert_eq!(spawn.args[3], OsString::from("-Command"));
            assert_eq!(
                spawn.args[4],
                OsString::from(format!("{ENCODING_PREAMBLE}Write-Output hi"))
            );
            assert_eq!(spawn.stdin.as_deref(), Some(b"piped\n".as_slice()));
            assert_eq!(
                spawn
                    .env
                    .get(OsStr::new("NO_COLOR"))
                    .and_then(|v| v.to_str()),
                Some("1")
            );
            assert_eq!(
                spawn
                    .env
                    .get(OsStr::new("SEAM_VAR"))
                    .and_then(|v| v.to_str()),
                Some("env-ok")
            );
            assert_eq!(
                spawn
                    .env
                    .get(OsStr::new("DSH_SEAM_VAR"))
                    .and_then(|v| v.to_str()),
                Some("dsh-ok")
            );
        });
    }

    #[test]
    fn synchronous_spawn_failure_settles_killed_and_serves_the_note_exactly_once() {
        block_on_test(async {
            let provider = Arc::new(FakeProvider::failing(
                io::ErrorKind::NotFound,
                "spawn pwsh ENOENT",
            ));
            let executor = PwshLocalExecutor::new(test_config(), provider);
            let spec = executor
                .resolve(ShellExecRequest {
                    command: "Write-Output never".into(),
                    on_expiry: Some(ShellExpiryPolicy::None),
                    ..Default::default()
                })
                .unwrap();
            let execution = executor.execute(spec).await.unwrap();
            execution.done().await;
            assert_eq!(execution.status(), ShellProcessStatus::Killed);
            let note = "subprocess failed before reporting an outcome: Error: spawn pwsh ENOENT";
            let observed = execution.observed();
            assert_eq!(observed.stderr.read_from(0).text, note);
            assert_eq!(observed.stderr.read_from(note.len() as u64).text, "");
            assert_eq!(observed.stdout.read_from(0).text, "");
            assert_eq!(execution.read_output().delta, format!("[stderr]\n{note}"));
            assert_eq!(execution.read_output().delta, "");
            let error = execution.result().await.unwrap_err();
            assert_eq!(error.kind, io::ErrorKind::NotFound);
            assert_eq!(error.message, "spawn pwsh ENOENT");
        });
    }

    #[test]
    fn manual_kill_and_caller_cancellation_have_distinct_result_classification() {
        block_on_test(async {
            let provider = Arc::new(FakeProvider::new(Vec::new(), None));
            let senders = provider.senders.clone();
            let executor = PwshLocalExecutor::new(test_config(), provider);
            let spec = executor
                .resolve(ShellExecRequest {
                    command: "Start-Sleep 30".into(),
                    on_expiry: Some(ShellExpiryPolicy::None),
                    ..Default::default()
                })
                .unwrap();
            let killed = executor.execute(spec).await.unwrap();
            assert!(killed.kill());
            assert!(!killed.kill());
            senders
                .lock()
                .unwrap()
                .remove(0)
                .send(outcome(Some(0), b"", b""))
                .map_err(|_| "killed outcome receiver dropped")
                .unwrap();
            killed.done().await;
            assert_eq!(killed.status(), ShellProcessStatus::Killed);
            let result = killed.result().await.unwrap();
            assert_eq!(result.exit_code, Some(0));
            assert!(!result.timed_out);
            assert!(!result.aborted);

            let provider = Arc::new(FakeProvider::new(Vec::new(), None));
            let senders = provider.senders.clone();
            let executor = PwshLocalExecutor::new(test_config(), provider);
            let caller = CancellationToken::default();
            let spec = executor
                .resolve(ShellExecRequest {
                    command: "Start-Sleep 30".into(),
                    on_expiry: Some(ShellExpiryPolicy::None),
                    signal: Some(caller.clone()),
                    ..Default::default()
                })
                .unwrap();
            let aborted = executor.execute(spec).await.unwrap();
            caller.cancel();
            senders
                .lock()
                .unwrap()
                .remove(0)
                .send(outcome(Some(0), b"", b""))
                .map_err(|_| "aborted outcome receiver dropped")
                .unwrap();
            aborted.done().await;
            assert_eq!(aborted.status(), ShellProcessStatus::Killed);
            let result = aborted.result().await.unwrap();
            assert!(!result.timed_out);
            assert!(result.aborted);
        });
    }

    #[test]
    fn kill_expiry_arms_the_fused_deadline_and_reports_timeout_first() {
        block_on_test(async {
            let provider = Arc::new(FakeProvider::new(Vec::new(), None));
            let senders = provider.senders.clone();
            let executor = PwshLocalExecutor::new(test_config(), provider);
            let spec = executor
                .resolve(ShellExecRequest {
                    command: "Start-Sleep 30".into(),
                    timeout_ms: Some(20.0),
                    ..Default::default()
                })
                .unwrap();
            let execution = executor.execute(spec).await.unwrap();
            dsh_prelude::tokio::time::sleep(std::time::Duration::from_millis(60)).await;
            senders
                .lock()
                .unwrap()
                .remove(0)
                .send(outcome(None, b"", b""))
                .map_err(|_| "timeout outcome receiver dropped")
                .unwrap();
            execution.done().await;
            assert_eq!(execution.status(), ShellProcessStatus::Killed);
            let result = execution.result().await.unwrap();
            assert!(result.timed_out);
            assert!(!result.aborted);
            assert_eq!(result.timeout_ms, 20.0);
        });
    }

    #[test]
    fn truncation_is_lossy_and_the_spill_file_contains_the_complete_stream() {
        block_on_test(async {
            let mut final_outcome = outcome(Some(0), b"def", b"");
            final_outcome.stdout = TailOutputRead {
                bytes: b"def".to_vec(),
                next_offset: 6,
                lossy: true,
            };
            let provider = Arc::new(FakeProvider::new(
                vec![chunk(OutputStream::Stdout, 0, b"abcdef")],
                Some(final_outcome),
            ));
            let config = test_config();
            config.max_output_bytes.set(3.0);
            config.max_spill_bytes.set(1024.0);
            let executor = PwshLocalExecutor::new(config, provider);
            let spec = executor
                .resolve(ShellExecRequest {
                    command: "Write-Output abcdef".into(),
                    ..Default::default()
                })
                .unwrap();
            let execution = executor.execute(spec).await.unwrap();
            execution.done().await;
            let read = execution.read_output();
            assert!(read.lossy);
            let spill = read.stdout_spill_path.expect("stdout spill path");
            assert_eq!(std::fs::read(&spill).unwrap(), b"abcdef");
            let _ = std::fs::remove_file(spill);
            let result = execution.result().await.unwrap();
            assert_eq!(result.stdout.text, "def");
            assert!(result.stdout.truncated);
        });
    }
}
