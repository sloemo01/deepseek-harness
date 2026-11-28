mod helpers;

pub use helpers::{
    RunResultView, RunnerFailureMatch, RunnerFailureRule, classify_denial, classify_runner_failure,
    is_runner_io_spawn_failure, is_runner_spawn_failure, matches_signature,
};

use dsh_sandbox_sandbox::units::u110b::{
    ConfinedArgv, Enforcement, Policy, SandboxError, SandboxMode, SandboxProvider,
};
use dsh_shell_pwsh_local::units::u108c::{PwshExecutor, Spec};
use dsh_shell_shell::{ShellConfig, ShellRequest};
use dsh_subprocess_subprocess::{
    CancellationToken, ExecutionProvider, OutputChunk, OutputRead, OutputStream, ProcessOutcome,
    ProcessWait, RunningProcess, SpawnSpec, StopReason,
};
use std::borrow::Cow;
use std::error::Error;
use std::ffi::OsString;
use std::fmt;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/** Plugin configuration: the local executor's knobs, verbatim. */
pub type Config = ShellConfig;

/** Broadcast receiver type for live output events. */
pub type OutputEvents = dsh_prelude::tokio::sync::broadcast::Receiver<OutputChunk>;

/** Error code for a requested confined mode when no backend is usable. */
pub const SANDBOX_UNAVAILABLE: &str = "SANDBOX_UNAVAILABLE";

/** A runner failed before the confined command could execute. */
#[derive(Debug)]
pub struct SandboxUnavailableError {
    mode: SandboxMode,
    detail: Option<String>,
}

impl SandboxUnavailableError {
    pub fn new(mode: SandboxMode, detail: Option<String>) -> Self {
        Self { mode, detail }
    }

    pub fn code(&self) -> &'static str {
        SANDBOX_UNAVAILABLE
    }

    pub fn mode(&self) -> SandboxMode {
        self.mode
    }

    pub fn detail(&self) -> Option<&str> {
        self.detail.as_deref()
    }
}

impl fmt::Display for SandboxUnavailableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "sandbox mode \"{}\" is requested but no sandbox backend is usable on this host; \
             refusing to run the command unconfined. Install bubblewrap or run a \
             Landlock-enforcing kernel (Linux), ensure sandbox-exec is usable (macOS), or \
             ensure the ACL restricted-token runner can start (Windows) — otherwise switch \
             the consumer to danger-full-access.",
            self.mode.as_str(),
        )?;
        if let Some(detail) = &self.detail {
            write!(f, " Runner failure: {detail}")?;
        }
        Ok(())
    }
}

impl Error for SandboxUnavailableError {}

/** Collected stream text projected for a foreground result. */
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CollectedOutput {
    pub text: String,
    pub truncated: bool,
    pub spill_path: Option<PathBuf>,
}

impl CollectedOutput {
    fn from_read(read: OutputRead) -> Self {
        Self {
            text: read.text().into_owned(),
            truncated: read.lossy,
            spill_path: None,
        }
    }
}

/** Sandbox facts for one run. */
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellSandboxInfo {
    pub mode: SandboxMode,
    pub denied: bool,
    pub enforcement: Option<Enforcement>,
    pub runner_failed: bool,
}

/** The outcome of a foreground run. */
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellRunResult {
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub timed_out: bool,
    pub aborted: bool,
    pub timeout_ms: u64,
    pub stdout: CollectedOutput,
    pub stderr: CollectedOutput,
    pub sandbox: Option<ShellSandboxInfo>,
}

impl RunResultView for ShellRunResult {
    fn exit_code(&self) -> Option<i32> {
        self.exit_code
    }

    fn stderr_text(&self) -> Cow<'_, str> {
        Cow::Borrowed(&self.stderr.text)
    }
}

/** Settlement projection for a background process. `provider_error` is retained
 * for diagnostics while the settlement itself never fails, matching the
 * never-rejecting background `done` lifecycle.
 */
#[derive(Debug)]
pub struct ShellProcessSettlement {
    pub exit_code: Option<i32>,
    pub signal: Option<i32>,
    pub stopped: Option<StopReason>,
    pub stdout: CollectedOutput,
    pub stderr: CollectedOutput,
    pub sandbox: Option<ShellSandboxInfo>,
    pub provider_error: Option<io::Error>,
}

/** One incremental consuming read over a background process's merged output. */
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShellProcessRead {
    pub delta: String,
    pub lossy: bool,
    pub stdout_spill_path: Option<PathBuf>,
    pub stderr_spill_path: Option<PathBuf>,
}

/** Non-consuming offset reader over one captured process stream. */
pub struct ShellObservedStream<'a> {
    process: &'a dyn RunningProcess,
    stream: OutputStream,
}

impl ShellObservedStream<'_> {
    pub fn read_from(&self, offset: u64) -> OutputRead {
        self.process.read_output(self.stream, offset)
    }
}

/** Independent observed readers over captured stdout and stderr. */
pub struct ShellObservedStreams<'a> {
    pub stdout: ShellObservedStream<'a>,
    pub stderr: ShellObservedStream<'a>,
}

/** Fully resolved per-call sandbox policy, including the optional session identity
 * that the TypeScript policy carries for backends with per-session state.
 */
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SandboxExecutionPolicy {
    pub mode: SandboxMode,
    pub workspace_root: PathBuf,
    pub additional_writable_roots: Vec<PathBuf>,
    pub session_id: Option<String>,
}

impl SandboxExecutionPolicy {
    fn provider_policy(&self) -> Policy {
        Policy {
            mode: self.mode,
            workspace_root: self.workspace_root.clone(),
            additional_writable_roots: self.additional_writable_roots.clone(),
        }
    }
}

impl From<Policy> for SandboxExecutionPolicy {
    fn from(policy: Policy) -> Self {
        Self {
            mode: policy.mode,
            workspace_root: policy.workspace_root,
            additional_writable_roots: policy.additional_writable_roots,
            session_id: None,
        }
    }
}

/** Caller execution request plus its optional fully-resolved sandbox policy. */
#[derive(Debug, Default)]
pub struct ShellExecRequest {
    pub shell: ShellRequest,
    pub sandbox_policy: Option<SandboxExecutionPolicy>,
}

impl From<ShellRequest> for ShellExecRequest {
    fn from(shell: ShellRequest) -> Self {
        Self {
            shell,
            sandbox_policy: None,
        }
    }
}

/** Resolved execution spec with the complete policy retained beside the local argv spec. */
pub struct SandboxExecutionSpec {
    spec: Spec,
    policy: SandboxExecutionPolicy,
}

impl SandboxExecutionSpec {
    pub fn policy(&self) -> &SandboxExecutionPolicy {
        &self.policy
    }

    pub fn local_spec(&self) -> &Spec {
        &self.spec
    }
}

/** Exact argv and settlement-classification facts returned by an async sandbox provider. */
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PwshConfinedArgv {
    pub argv: Vec<OsString>,
    pub enforcement: Enforcement,
    pub denial_signatures: Vec<String>,
    pub runner_failure_rules: Vec<RunnerFailureRule>,
}

/**
 * Async confinement seam matching the TypeScript provider contract. The
 * cancellation token is the execution's fused caller cancellation token; a
 * provider that observes it can stop preparation without allocating a process.
 */
#[dsh_prelude::async_trait]
pub trait AsyncSandboxProvider: Send + Sync {
    async fn confine(
        &self,
        argv: Vec<OsString>,
        policy: &SandboxExecutionPolicy,
        cancellation: CancellationToken,
    ) -> Result<PwshConfinedArgv, SandboxError>;
}

struct ConfinementFacts {
    argv: Vec<OsString>,
    enforcement: Enforcement,
    denial_signatures: Vec<String>,
    runner_failure_rules: Vec<RunnerFailureRule>,
    workdir: PathBuf,
    legacy: Option<ConfinedArgv>,
}

struct ConfinedLaunch {
    argv: Vec<OsString>,
    enforcement: Enforcement,
    denial_signatures: Vec<String>,
    runner_failure_rules: Vec<RunnerFailureRule>,
    legacy: Option<ConfinedArgv>,
}

impl ConfinedLaunch {
    fn from_legacy(confined: ConfinedArgv, runner_failure_rules: Vec<RunnerFailureRule>) -> Self {
        Self {
            argv: confined.argv.clone(),
            enforcement: confined.enforcement,
            denial_signatures: confined
                .denial_signatures
                .iter()
                .map(|signature| (*signature).to_string())
                .collect(),
            runner_failure_rules,
            legacy: Some(confined),
        }
    }

    fn from_prepared(prepared: PwshConfinedArgv) -> Self {
        Self {
            argv: prepared.argv,
            enforcement: prepared.enforcement,
            denial_signatures: prepared.denial_signatures,
            runner_failure_rules: prepared.runner_failure_rules,
            legacy: None,
        }
    }
}

struct LaunchParts {
    spawn: SpawnSpec,
    original_argv: Vec<OsString>,
    mode: SandboxMode,
    timeout: Duration,
    cancellation: CancellationToken,
}

/** A deterministic already-settled process used when preparation itself expires. */
struct CompletedProcess {
    outcome: ProcessOutcome,
}

impl RunningProcess for CompletedProcess {
    fn id(&self) -> Option<u32> {
        None
    }

    fn kill(&self) {}

    fn read_output(&self, _: OutputStream, _: u64) -> OutputRead {
        OutputRead::default()
    }

    fn take_events(&mut self) -> Option<OutputEvents> {
        None
    }

    fn wait(self: Box<Self>) -> ProcessWait {
        Box::pin(async move { Ok(self.outcome) })
    }
}

/** A process allocation that failed before producing an outcome. */
struct FailedProcess {
    error: io::Error,
    note: Vec<u8>,
}

impl FailedProcess {
    fn new(error: io::Error) -> Self {
        let note = format!("subprocess failed before reporting an outcome: {error}").into_bytes();
        Self { error, note }
    }
}

impl RunningProcess for FailedProcess {
    fn id(&self) -> Option<u32> {
        None
    }

    fn kill(&self) {}

    fn read_output(&self, stream: OutputStream, offset: u64) -> OutputRead {
        if stream != OutputStream::Stderr {
            return OutputRead::default();
        }
        let offset = (offset as usize).min(self.note.len());
        OutputRead {
            bytes: self.note[offset..].to_vec(),
            next_offset: self.note.len() as u64,
            lossy: false,
        }
    }

    fn take_events(&mut self) -> Option<OutputEvents> {
        None
    }

    fn wait(self: Box<Self>) -> ProcessWait {
        Box::pin(async move { Err(self.error) })
    }
}

/** A live process launched by the sandboxing executor. */
pub struct SandboxedProcess {
    process: Box<dyn RunningProcess>,
    original_argv: Vec<OsString>,
    confinement: Option<ConfinementFacts>,
    mode: SandboxMode,
    timeout: Duration,
    cancellation: CancellationToken,
    killed: Arc<AtomicBool>,
    output_offsets: Mutex<(u64, u64)>,
}

impl SandboxedProcess {
    pub fn id(&self) -> Option<u32> {
        self.process.id()
    }

    pub fn mode(&self) -> SandboxMode {
        self.mode
    }

    pub fn confined(&self) -> bool {
        self.confinement.is_some()
    }

    pub fn kill(&self) -> bool {
        if self.killed.swap(true, Ordering::SeqCst) {
            return false;
        }
        self.process.kill();
        true
    }

    /** Non-consuming offset read over one captured stream. */
    pub fn read_stream(&self, stream: OutputStream, offset: u64) -> OutputRead {
        self.process.read_output(stream, offset)
    }

    /** Independent non-consuming readers over the same captured streams. */
    pub fn observed(&self) -> ShellObservedStreams<'_> {
        ShellObservedStreams {
            stdout: ShellObservedStream {
                process: &*self.process,
                stream: OutputStream::Stdout,
            },
            stderr: ShellObservedStream {
                process: &*self.process,
                stream: OutputStream::Stderr,
            },
        }
    }

    /**
     * Consuming merged output read. Consecutive calls never re-deliver bytes;
     * stderr is folded after stdout under the exact `[stderr]` section marker
     * and newline rules used by the TypeScript executor.
     */
    pub fn read_output(&self) -> ShellProcessRead {
        let mut offsets = self.output_offsets.lock().unwrap();
        let out = self.process.read_output(OutputStream::Stdout, offsets.0);
        let err = self.process.read_output(OutputStream::Stderr, offsets.1);
        offsets.0 = out.next_offset;
        offsets.1 = err.next_offset;
        let stdout = out.text().into_owned();
        let stderr = err.text().into_owned();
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
            stdout_spill_path: None,
            stderr_spill_path: None,
        }
    }

    pub fn take_events(&mut self) -> Option<OutputEvents> {
        self.process.take_events()
    }

    /**
     * Settle the process and project the foreground result. Runtime runner
     * failure outranks denial because the command never ran; signal deaths are
     * not denials.
     */
    pub async fn settle(self) -> io::Result<ShellRunResult> {
        let Self {
            process,
            confinement,
            mode,
            timeout,
            cancellation,
            killed,
            ..
        } = self;
        let outcome = match process.wait().await {
            Ok(outcome) => outcome,
            Err(error) => {
                if cancellation.cancelled_at().is_some() || killed.load(Ordering::SeqCst) {
                    let enforcement = confinement.as_ref().map(|facts| facts.enforcement);
                    return Ok(ShellRunResult {
                        exit_code: None,
                        signal: None,
                        timed_out: false,
                        aborted: cancellation.cancelled_at().is_some(),
                        timeout_ms: timeout.as_millis().min(u64::MAX as u128) as u64,
                        stdout: CollectedOutput::default(),
                        stderr: CollectedOutput::default(),
                        sandbox: Some(ShellSandboxInfo {
                            mode,
                            denied: false,
                            enforcement,
                            runner_failed: false,
                        }),
                    });
                }
                if let Some(facts) = &confinement {
                    if is_runner_io_spawn_failure(
                        &error,
                        facts.argv.first().map(OsString::as_os_str),
                        &facts.workdir,
                    ) {
                        return Err(sandbox_unavailable(mode, Some(error.to_string())));
                    }
                }
                return Err(error);
            }
        };

        let stderr_text = outcome.stderr.text().into_owned();
        if let Some(facts) = &confinement {
            if let Some(failure) = classify_runner_failure(
                outcome.exit_code,
                &stderr_text,
                &facts.runner_failure_rules,
            ) {
                return Err(sandbox_unavailable(mode, Some(failure.detail)));
            }
        }
        let denied = confinement.as_ref().is_some_and(|facts| {
            matches_signature(outcome.exit_code, &stderr_text, &facts.denial_signatures)
        });
        let enforcement = confinement.as_ref().map(|facts| facts.enforcement);
        let stopped = outcome.stopped;
        Ok(ShellRunResult {
            exit_code: outcome.exit_code,
            signal: outcome.signal,
            timed_out: stopped == Some(StopReason::TimedOut),
            aborted: stopped == Some(StopReason::Cancelled),
            timeout_ms: timeout.as_millis().min(u64::MAX as u128) as u64,
            stdout: CollectedOutput::from_read(outcome.stdout),
            stderr: CollectedOutput::from_read(outcome.stderr),
            sandbox: Some(ShellSandboxInfo {
                mode,
                denied,
                enforcement,
                runner_failed: false,
            }),
        })
    }

    /** Foreground projection using the TypeScript method name. */
    pub async fn result(self) -> io::Result<ShellRunResult> {
        self.settle().await
    }

    /** Background settlement projection using the TypeScript lifecycle name. */
    pub async fn done(self) -> ShellProcessSettlement {
        self.settle_background().await
    }

    /**
     * Settle through the background projection. Runtime and provider runner
     * failures stamp `runnerFailed` facts instead of rejecting; denials are
     * suppressed whenever runner failure is the reason the command never ran.
     */
    pub async fn settle_background(self) -> ShellProcessSettlement {
        let Self {
            process,
            confinement,
            mode,
            cancellation,
            killed,
            ..
        } = self;
        let outcome = match process.wait().await {
            Ok(outcome) => outcome,
            Err(error) => {
                let terminated_by_caller =
                    cancellation.cancelled_at().is_some() || killed.load(Ordering::SeqCst);
                let runner_failed = !terminated_by_caller
                    && confinement.as_ref().is_some_and(|facts| {
                        is_runner_io_spawn_failure(
                            &error,
                            facts.argv.first().map(OsString::as_os_str),
                            &facts.workdir,
                        )
                    });
                let enforcement = confinement.as_ref().map(|facts| facts.enforcement);
                let stderr = if terminated_by_caller {
                    CollectedOutput::default()
                } else {
                    CollectedOutput {
                        text: format!("subprocess failed before reporting an outcome: {error}"),
                        truncated: false,
                        spill_path: None,
                    }
                };
                return ShellProcessSettlement {
                    exit_code: None,
                    signal: None,
                    stopped: None,
                    stdout: CollectedOutput::default(),
                    stderr,
                    sandbox: background_facts(
                        mode,
                        confinement.as_ref(),
                        enforcement,
                        false,
                        runner_failed,
                    ),
                    provider_error: (!terminated_by_caller).then_some(error),
                };
            }
        };
        let stderr_text = outcome.stderr.text().into_owned();
        let runner_failed = confinement.as_ref().is_some_and(|facts| {
            classify_runner_failure(outcome.exit_code, &stderr_text, &facts.runner_failure_rules)
                .is_some()
        });
        let denied = !runner_failed
            && confinement.as_ref().is_some_and(|facts| {
                matches_signature(outcome.exit_code, &stderr_text, &facts.denial_signatures)
            });
        let enforcement = confinement.as_ref().map(|facts| facts.enforcement);
        ShellProcessSettlement {
            exit_code: outcome.exit_code,
            signal: outcome.signal,
            stopped: outcome.stopped,
            stdout: CollectedOutput::from_read(outcome.stdout),
            stderr: CollectedOutput::from_read(outcome.stderr),
            sandbox: background_facts(
                mode,
                confinement.as_ref(),
                enforcement,
                denied,
                runner_failed,
            ),
            provider_error: None,
        }
    }
}

enum SandboxBackend {
    Sync(Arc<dyn SandboxProvider>),
    Async(Arc<dyn AsyncSandboxProvider>),
}

/**
 * Sandbox-consuming PowerShell executor. It wraps the exact local pwsh argv
 * through the configured sandbox provider and never falls back to unconfined
 * execution after a confinement failure.
 */
pub struct SandboxedPwsh {
    local: PwshExecutor,
    policy: Policy,
    backend: SandboxBackend,
    subprocess: Arc<dyn ExecutionProvider>,
    runner_failure_rules: Vec<RunnerFailureRule>,
}

impl SandboxedPwsh {
    pub fn new(
        config: ShellConfig,
        policy: Policy,
        sandbox: Arc<dyn SandboxProvider>,
        subprocess: Arc<dyn ExecutionProvider>,
    ) -> Self {
        Self::with_runner_failure_rules(config, policy, sandbox, subprocess, Vec::new())
    }

    /**
     * Supply the active backend's runner-failure dialect until the shared
     * synchronous sandbox service surface can carry it on `ConfinedArgv`.
     */
    pub fn with_runner_failure_rules(
        config: ShellConfig,
        policy: Policy,
        sandbox: Arc<dyn SandboxProvider>,
        subprocess: Arc<dyn ExecutionProvider>,
        runner_failure_rules: Vec<RunnerFailureRule>,
    ) -> Self {
        Self {
            local: PwshExecutor::new(config, subprocess.clone()),
            policy,
            backend: SandboxBackend::Sync(sandbox),
            subprocess,
            runner_failure_rules,
        }
    }

    /**
     * Use an asynchronous provider whose wrap result carries the exact denial
     * and runner-failure dialect, as the TypeScript `SandboxProvider` does.
     */
    pub fn with_async_sandbox(
        config: ShellConfig,
        policy: Policy,
        sandbox: Arc<dyn AsyncSandboxProvider>,
        subprocess: Arc<dyn ExecutionProvider>,
    ) -> Self {
        Self {
            local: PwshExecutor::new(config, subprocess.clone()),
            policy,
            backend: SandboxBackend::Async(sandbox),
            subprocess,
            runner_failure_rules: Vec::new(),
        }
    }

    /** The configured default mode — the capability fact the tool layer reads. */
    pub fn sandbox_mode(&self) -> SandboxMode {
        self.policy.mode
    }

    /** Stamp the deployment mode when a lower-level caller did not select one. */
    pub fn resolve(&self, mut request: ShellRequest) -> io::Result<Spec> {
        if request.sandbox_policy.is_none() {
            request.sandbox_policy = Some(self.policy.mode.as_str().to_string());
        }
        self.local.resolve(request)
    }

    fn effective_policy(&self, selector: Option<&str>) -> io::Result<SandboxExecutionPolicy> {
        let mode = match selector {
            None => self.policy.mode,
            Some("read-only") => SandboxMode::ReadOnly,
            Some("workspace-write") => SandboxMode::WorkspaceWrite,
            Some("danger-full-access") => SandboxMode::DangerFullAccess,
            Some(unknown) => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("unknown sandbox mode {unknown:?}"),
                ));
            }
        };
        let mut policy = SandboxExecutionPolicy::from(self.policy.clone());
        policy.mode = mode;
        Ok(policy)
    }

    fn prepare_launch(&self, spec: Spec) -> io::Result<(SandboxExecutionPolicy, LaunchParts)> {
        let policy = self.effective_policy(spec.sandbox_policy.as_deref())?;
        self.prepare_launch_with_policy(spec, policy)
    }

    fn prepare_launch_with_policy(
        &self,
        spec: Spec,
        policy: SandboxExecutionPolicy,
    ) -> io::Result<(SandboxExecutionPolicy, LaunchParts)> {
        let mode = policy.mode;
        let timeout = spec.timeout();
        let spawn = spec.into_spawn()?;
        let cancellation = spawn.cancellation.clone();
        let original_argv = std::iter::once(spawn.program.clone())
            .chain(spawn.args.iter().cloned())
            .collect::<Vec<_>>();
        Ok((
            policy,
            LaunchParts {
                spawn,
                original_argv,
                mode,
                timeout,
                cancellation,
            },
        ))
    }

    fn launch_unconfined(&self, parts: LaunchParts) -> io::Result<SandboxedProcess> {
        if parts.cancellation.cancelled_at().is_some() {
            return Err(caller_cancelled());
        }
        let process = match self.subprocess.spawn(parts.spawn) {
            Ok(process) => process,
            Err(error) => Box::new(FailedProcess::new(error)),
        };
        Ok(SandboxedProcess {
            process,
            original_argv: parts.original_argv,
            confinement: None,
            mode: parts.mode,
            timeout: parts.timeout,
            cancellation: parts.cancellation,
            killed: Arc::new(AtomicBool::new(false)),
            output_offsets: Mutex::new((0, 0)),
        })
    }

    fn launch_confined(
        &self,
        mut parts: LaunchParts,
        launch: ConfinedLaunch,
    ) -> io::Result<SandboxedProcess> {
        if parts.cancellation.cancelled_at().is_some() {
            return Err(caller_cancelled());
        }
        if launch.argv.is_empty() {
            return Err(io::Error::other("sandbox returned empty argv"));
        }
        let mut argv = launch.argv.iter().cloned();
        parts.spawn.program = argv
            .next()
            .ok_or_else(|| io::Error::other("sandbox returned empty argv"))?;
        parts.spawn.args = argv.collect();
        let workdir = parts.spawn.cwd.clone();
        let process = match self.subprocess.spawn(parts.spawn) {
            Ok(process) => process,
            Err(error) => Box::new(FailedProcess::new(error)),
        };
        Ok(SandboxedProcess {
            process,
            original_argv: parts.original_argv,
            confinement: Some(ConfinementFacts {
                argv: launch.argv,
                enforcement: launch.enforcement,
                denial_signatures: launch.denial_signatures,
                runner_failure_rules: launch.runner_failure_rules,
                workdir,
                legacy: launch.legacy,
            }),
            mode: parts.mode,
            timeout: parts.timeout,
            cancellation: parts.cancellation,
            killed: Arc::new(AtomicBool::new(false)),
            output_offsets: Mutex::new((0, 0)),
        })
    }

    fn confine_sync(
        &self,
        sandbox: &Arc<dyn SandboxProvider>,
        parts: &LaunchParts,
        policy: &Policy,
    ) -> io::Result<ConfinedLaunch> {
        if parts.cancellation.cancelled_at().is_some() {
            return Err(caller_cancelled());
        }
        let confined = sandbox
            .confine(parts.original_argv.clone(), policy)
            .map_err(provider_error)?;
        if parts.cancellation.cancelled_at().is_some() {
            return Err(caller_cancelled());
        }
        Ok(ConfinedLaunch::from_legacy(
            confined,
            self.runner_failure_rules.clone(),
        ))
    }

    /** Resolve a caller request with a complete per-call or deployment sandbox policy. */
    pub fn resolve_with_policy(
        &self,
        request: ShellExecRequest,
    ) -> io::Result<SandboxExecutionSpec> {
        let policy = request
            .sandbox_policy
            .unwrap_or_else(|| SandboxExecutionPolicy::from(self.policy.clone()));
        let mut shell = request.shell;
        shell.sandbox_policy = Some(policy.mode.as_str().to_string());
        let spec = self.local.resolve(shell)?;
        Ok(SandboxExecutionSpec { spec, policy })
    }

    /** Launch a fully resolved execution spec through the synchronous migration provider. */
    pub fn spawn_execution(&self, spec: SandboxExecutionSpec) -> io::Result<SandboxedProcess> {
        let SandboxExecutionSpec { spec, policy } = spec;
        let (policy, parts) = self.prepare_launch_with_policy(spec, policy)?;
        if policy.mode == SandboxMode::DangerFullAccess {
            return self.launch_unconfined(parts);
        }
        let SandboxBackend::Sync(sandbox) = &self.backend else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "asynchronous sandbox provider requires execute_execution",
            ));
        };
        let provider_policy = policy.provider_policy();
        let launch = self.confine_sync(sandbox, &parts, &provider_policy)?;
        self.launch_confined(parts, launch)
    }

    /** Execute a fully resolved spec through the asynchronous preparation lifecycle. */
    pub async fn execute_execution(
        &self,
        spec: SandboxExecutionSpec,
    ) -> io::Result<SandboxedProcess> {
        let SandboxExecutionSpec { spec, policy } = spec;
        self.execute_async_with_policy(spec, policy).await
    }

    /**
     * Launch one resolved spec through the synchronous migration provider.
     * Confined modes pass the exact argv through the sandbox provider;
     * `danger-full-access` bypasses the provider entirely. A spawn refusal
     * with runner evidence is rewritten to `SandboxUnavailableError`, while
     * foreign spawn errors propagate.
     */
    pub fn spawn(&self, spec: Spec) -> io::Result<SandboxedProcess> {
        let (policy, parts) = self.prepare_launch(spec)?;
        if policy.mode == SandboxMode::DangerFullAccess {
            return self.launch_unconfined(parts);
        }
        let SandboxBackend::Sync(sandbox) = &self.backend else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "asynchronous sandbox provider requires execute_async",
            ));
        };
        let provider_policy = policy.provider_policy();
        let launch = self.confine_sync(sandbox, &parts, &provider_policy)?;
        self.launch_confined(parts, launch)
    }

    /**
     * Execute with the asynchronous confinement lifecycle from the TypeScript
     * executor. The execution deadline is armed before preparation, so elapsed
     * confinement time consumes the same deadline as native execution; a late
     * wrap never spawns. Caller cancellation prevents both preparation
     * completion and launch.
     */
    pub async fn execute_async(&self, spec: Spec) -> io::Result<SandboxedProcess> {
        let policy = self.effective_policy(spec.sandbox_policy.as_deref())?;
        self.execute_async_with_policy(spec, policy).await
    }

    async fn execute_async_with_policy(
        &self,
        spec: Spec,
        policy: SandboxExecutionPolicy,
    ) -> io::Result<SandboxedProcess> {
        let (policy, parts) = self.prepare_launch_with_policy(spec, policy)?;
        if policy.mode == SandboxMode::DangerFullAccess {
            return self.launch_unconfined(parts);
        }
        match &self.backend {
            SandboxBackend::Sync(sandbox) => {
                let provider_policy = policy.provider_policy();
                let launch = self.confine_sync(sandbox, &parts, &provider_policy)?;
                self.launch_confined(parts, launch)
            }
            SandboxBackend::Async(sandbox) => {
                if parts.cancellation.cancelled_at().is_some() {
                    return Err(caller_cancelled());
                }
                let confine = sandbox.confine(
                    parts.original_argv.clone(),
                    &policy,
                    parts.cancellation.clone(),
                );
                let deadline = parts.spawn.deadline;
                let cancellation = parts.cancellation.clone();
                let prepared = if let Some(deadline) = deadline {
                    let tokio_deadline = dsh_prelude::tokio::time::Instant::from_std(deadline);
                    let timed = dsh_prelude::tokio::time::timeout_at(tokio_deadline, confine);
                    dsh_prelude::tokio::select! {
                        _ = cancellation.cancelled() => {
                            if cancellation.cancelled_at().is_some_and(|cancelled| deadline <= cancelled) {
                                return Ok(preparation_timed_out(parts));
                            }
                            return Err(caller_cancelled());
                        },
                        outcome = timed => match outcome {
                            Ok(prepared) => prepared,
                            Err(_) => return Ok(preparation_timed_out(parts)),
                        },
                    }
                } else {
                    dsh_prelude::tokio::select! {
                        _ = cancellation.cancelled() => return Err(caller_cancelled()),
                        prepared = confine => prepared,
                    }
                };
                let prepared = prepared.map_err(provider_error)?;
                if parts.cancellation.cancelled_at().is_some() {
                    return Err(caller_cancelled());
                }
                self.launch_confined(parts, ConfinedLaunch::from_prepared(prepared))
            }
        }
    }

    /**
     * Compatibility launch API from the initial migration seam. Prefer
     * [`SandboxedPwsh::spawn`] when settlement classification is needed.
     */
    pub fn execute(&self, spec: Spec) -> io::Result<(Box<dyn RunningProcess>, ConfinedArgv)> {
        let launched = self.spawn(spec)?;
        let SandboxedProcess {
            process,
            original_argv,
            confinement,
            ..
        } = launched;
        let confined = match confinement {
            Some(facts) => {
                let ConfinementFacts {
                    argv,
                    enforcement,
                    legacy,
                    ..
                } = facts;
                legacy.unwrap_or(ConfinedArgv {
                    argv,
                    enforcement,
                    denial_signatures: &[],
                })
            }
            None => ConfinedArgv {
                argv: original_argv,
                enforcement: Enforcement::Full,
                denial_signatures: &[],
            },
        };
        Ok((process, confined))
    }
}

/** TypeScript execution-handle name for the sandboxed process projection. */
pub type ShellExecution = SandboxedProcess;

/**
 * Exact TypeScript executor surface. It preserves `SandboxedPwsh` as the
 * initial migration compatibility surface while exposing `execute` with the
 * asynchronous preparation lifecycle from the source implementation.
 */
pub struct SandboxPwshExecutor {
    inner: SandboxedPwsh,
}

impl SandboxPwshExecutor {
    /** Cordis injection list from the TypeScript plugin. */
    pub const INJECT: &'static [&'static str] = &["subprocess", "sandbox", "sandboxPolicy"];

    pub fn new(
        config: ShellConfig,
        policy: Policy,
        sandbox: Arc<dyn SandboxProvider>,
        subprocess: Arc<dyn ExecutionProvider>,
    ) -> Self {
        Self {
            inner: SandboxedPwsh::new(config, policy, sandbox, subprocess),
        }
    }

    pub fn with_runner_failure_rules(
        config: ShellConfig,
        policy: Policy,
        sandbox: Arc<dyn SandboxProvider>,
        subprocess: Arc<dyn ExecutionProvider>,
        runner_failure_rules: Vec<RunnerFailureRule>,
    ) -> Self {
        Self {
            inner: SandboxedPwsh::with_runner_failure_rules(
                config,
                policy,
                sandbox,
                subprocess,
                runner_failure_rules,
            ),
        }
    }

    pub fn with_async_sandbox(
        config: ShellConfig,
        policy: Policy,
        sandbox: Arc<dyn AsyncSandboxProvider>,
        subprocess: Arc<dyn ExecutionProvider>,
    ) -> Self {
        Self {
            inner: SandboxedPwsh::with_async_sandbox(config, policy, sandbox, subprocess),
        }
    }

    /** The configured default mode — the capability fact the tool layer reads. */
    pub fn sandbox_mode(&self) -> SandboxMode {
        self.inner.sandbox_mode()
    }

    /** Resolve a request and stamp the complete deployment policy when one is absent. */
    pub fn resolve(&self, request: ShellExecRequest) -> io::Result<SandboxExecutionSpec> {
        self.inner.resolve_with_policy(request)
    }

    /** Execute a resolved spec through the full asynchronous preparation lifecycle. */
    pub async fn execute(&self, spec: SandboxExecutionSpec) -> io::Result<ShellExecution> {
        self.inner.execute_execution(spec).await
    }

    /** Access the compatibility executor when integrating with the synchronous migration seam. */
    pub fn compatibility(&self) -> &SandboxedPwsh {
        &self.inner
    }
}

fn background_facts(
    mode: SandboxMode,
    confinement: Option<&ConfinementFacts>,
    enforcement: Option<Enforcement>,
    denied: bool,
    runner_failed: bool,
) -> Option<ShellSandboxInfo> {
    if confinement.is_none() && mode == SandboxMode::DangerFullAccess {
        return None;
    }
    Some(ShellSandboxInfo {
        mode,
        denied,
        enforcement,
        runner_failed,
    })
}

fn preparation_timed_out(parts: LaunchParts) -> SandboxedProcess {
    let outcome = ProcessOutcome {
        stopped: Some(StopReason::TimedOut),
        ..Default::default()
    };
    SandboxedProcess {
        process: Box::new(CompletedProcess { outcome }),
        original_argv: parts.original_argv,
        confinement: None,
        mode: parts.mode,
        timeout: parts.timeout,
        cancellation: parts.cancellation,
        killed: Arc::new(AtomicBool::new(false)),
        output_offsets: Mutex::new((0, 0)),
    }
}

fn provider_error(error: SandboxError) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, error)
}

fn caller_cancelled() -> io::Error {
    io::Error::new(io::ErrorKind::Interrupted, "caller cancelled execution")
}

fn sandbox_unavailable(mode: SandboxMode, detail: Option<String>) -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        SandboxUnavailableError::new(mode, detail),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_sandbox_sandbox::units::u110b::SandboxError;
    use dsh_shell_pwsh_local::units::u108c::default_config;
    use dsh_subprocess_subprocess::{ProcessOutcome, ProcessWait, SpawnSpec};
    use std::ffi::OsStr;
    use std::fs;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    struct Unavailable;
    impl SandboxProvider for Unavailable {
        fn confine(
            &self,
            argv: Vec<OsString>,
            policy: &Policy,
        ) -> Result<ConfinedArgv, SandboxError> {
            assert!(argv.contains(&"-NonInteractive".into()));
            Err(SandboxError::Unavailable {
                mode: policy.mode.as_str(),
            })
        }
    }
    impl ExecutionProvider for Unavailable {
        fn spawn(&self, _: SpawnSpec) -> io::Result<Box<dyn RunningProcess>> {
            panic!("must not launch without confinement")
        }
    }

    fn workspace() -> PathBuf {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let sequence = NEXT.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "dsh-pwsh-sandbox-exec-{}-{unique}-{sequence}",
            std::process::id()
        ));
        fs::create_dir(&path).unwrap();
        path
    }

    fn policy(root: PathBuf, mode: SandboxMode) -> Policy {
        Policy {
            mode,
            workspace_root: root,
            additional_writable_roots: Vec::new(),
        }
    }

    struct EmptyProcess {
        outcome: ProcessOutcome,
    }

    impl RunningProcess for EmptyProcess {
        fn id(&self) -> Option<u32> {
            None
        }

        fn kill(&self) {}

        fn read_output(&self, _: OutputStream, _: u64) -> OutputRead {
            OutputRead::default()
        }

        fn take_events(
            &mut self,
        ) -> Option<dsh_prelude::tokio::sync::broadcast::Receiver<OutputChunk>> {
            None
        }

        fn wait(self: Box<Self>) -> ProcessWait {
            Box::pin(async move { Ok(self.outcome) })
        }
    }

    struct OneProcess {
        spawned: AtomicUsize,
        outcome: Mutex<Option<ProcessOutcome>>,
    }

    impl OneProcess {
        fn new(outcome: ProcessOutcome) -> Self {
            Self {
                spawned: AtomicUsize::new(0),
                outcome: Mutex::new(Some(outcome)),
            }
        }
    }

    impl ExecutionProvider for OneProcess {
        fn spawn(&self, _: SpawnSpec) -> io::Result<Box<dyn RunningProcess>> {
            self.spawned.fetch_add(1, Ordering::SeqCst);
            let outcome = self.outcome.lock().unwrap().take().unwrap_or_default();
            Ok(Box::new(EmptyProcess { outcome }))
        }
    }

    struct StreamingProcess;

    impl RunningProcess for StreamingProcess {
        fn id(&self) -> Option<u32> {
            None
        }

        fn kill(&self) {}

        fn read_output(&self, stream: OutputStream, offset: u64) -> OutputRead {
            let bytes = match stream {
                OutputStream::Stdout => b"hello".as_slice(),
                OutputStream::Stderr => b"oops
"
                .as_slice(),
            };
            let offset = (offset as usize).min(bytes.len());
            OutputRead {
                bytes: bytes[offset..].to_vec(),
                next_offset: bytes.len() as u64,
                lossy: false,
            }
        }

        fn take_events(&mut self) -> Option<OutputEvents> {
            None
        }

        fn wait(self: Box<Self>) -> ProcessWait {
            Box::pin(async move { Ok(ProcessOutcome::default()) })
        }
    }

    struct StreamingExecution;

    impl ExecutionProvider for StreamingExecution {
        fn spawn(&self, _: SpawnSpec) -> io::Result<Box<dyn RunningProcess>> {
            Ok(Box::new(StreamingProcess))
        }
    }

    struct FailingProcess;

    impl RunningProcess for FailingProcess {
        fn id(&self) -> Option<u32> {
            None
        }

        fn kill(&self) {}

        fn read_output(&self, _: OutputStream, _: u64) -> OutputRead {
            OutputRead::default()
        }

        fn take_events(&mut self) -> Option<OutputEvents> {
            None
        }

        fn wait(self: Box<Self>) -> ProcessWait {
            Box::pin(async move { Err(io::Error::new(io::ErrorKind::NotFound, "runner vanished")) })
        }
    }

    struct FailingExecution;

    impl ExecutionProvider for FailingExecution {
        fn spawn(&self, _: SpawnSpec) -> io::Result<Box<dyn RunningProcess>> {
            Ok(Box::new(FailingProcess))
        }
    }

    struct Passthrough {
        calls: AtomicUsize,
    }

    impl SandboxProvider for Passthrough {
        fn confine(&self, argv: Vec<OsString>, _: &Policy) -> Result<ConfinedArgv, SandboxError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(ConfinedArgv {
                argv,
                enforcement: Enforcement::Full,
                denial_signatures: &["access is denied"],
            })
        }
    }

    struct HangingAsyncSandbox;

    #[dsh_prelude::async_trait]
    impl AsyncSandboxProvider for HangingAsyncSandbox {
        async fn confine(
            &self,
            _: Vec<OsString>,
            _: &SandboxExecutionPolicy,
            _: CancellationToken,
        ) -> Result<PwshConfinedArgv, SandboxError> {
            dsh_prelude::futures::future::pending::<()>().await;
            unreachable!("pending preparation never completes")
        }
    }

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

    struct RecordingSandbox {
        calls: Mutex<Vec<(Vec<OsString>, Policy)>>,
    }

    impl SandboxProvider for RecordingSandbox {
        fn confine(
            &self,
            argv: Vec<OsString>,
            policy: &Policy,
        ) -> Result<ConfinedArgv, SandboxError> {
            self.calls
                .lock()
                .unwrap()
                .push((argv.clone(), policy.clone()));
            Ok(ConfinedArgv {
                argv,
                enforcement: Enforcement::Full,
                denial_signatures: &[],
            })
        }
    }

    #[test]
    fn sandbox_setup_errors_never_fall_back_to_unconfined_launch() {
        let config = default_config("workspace".into(), None);
        let executor = SandboxedPwsh::new(
            config.clone(),
            policy(config.cwd.clone(), SandboxMode::ReadOnly),
            Arc::new(Unavailable),
            Arc::new(Unavailable),
        );
        let spec = executor.resolve(ShellRequest::default()).unwrap();
        assert_eq!(
            executor.execute(spec).err().unwrap().kind(),
            io::ErrorKind::PermissionDenied
        );
    }

    #[test]
    fn default_policy_is_stamped_and_danger_full_access_bypasses_confinement() {
        let root = workspace();
        let config = default_config(root.clone(), Some(OsStr::new("explicit-pwsh")));
        let sandbox = Arc::new(Passthrough {
            calls: AtomicUsize::new(0),
        });
        let subprocess = Arc::new(OneProcess::new(ProcessOutcome::default()));
        let executor = SandboxedPwsh::new(
            config,
            policy(root.clone(), SandboxMode::WorkspaceWrite),
            sandbox.clone(),
            subprocess.clone(),
        );
        let spec = executor.resolve(ShellRequest::default()).unwrap();
        assert_eq!(spec.sandbox_policy.as_deref(), Some("workspace-write"));
        let danger = executor
            .resolve(ShellRequest {
                sandbox_policy: Some("danger-full-access".into()),
                ..Default::default()
            })
            .unwrap();
        let launched = executor.spawn(danger).unwrap();
        assert_eq!(launched.mode(), SandboxMode::DangerFullAccess);
        assert!(!launched.confined());
        assert_eq!(sandbox.calls.load(Ordering::SeqCst), 0);
        assert_eq!(subprocess.spawned.load(Ordering::SeqCst), 1);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn attributable_runner_spawn_refusal_is_sandbox_unavailable() {
        let root = workspace();
        struct Missing;
        impl SandboxProvider for Missing {
            fn confine(&self, _: Vec<OsString>, _: &Policy) -> Result<ConfinedArgv, SandboxError> {
                Ok(ConfinedArgv {
                    argv: vec![
                        "definitely-not-a-real-runner".into(),
                        "--".into(),
                        "pwsh".into(),
                    ],
                    enforcement: Enforcement::Full,
                    denial_signatures: &[],
                })
            }
        }
        impl ExecutionProvider for Missing {
            fn spawn(&self, _: SpawnSpec) -> io::Result<Box<dyn RunningProcess>> {
                Err(io::Error::new(io::ErrorKind::NotFound, "runner missing"))
            }
        }
        let config = default_config(root.clone(), Some(OsStr::new("explicit-pwsh")));
        let executor = SandboxedPwsh::new(
            config,
            policy(root.clone(), SandboxMode::ReadOnly),
            Arc::new(Missing),
            Arc::new(Missing),
        );
        let spec = executor.resolve(ShellRequest::default()).unwrap();
        let launched = executor.spawn(spec).unwrap();
        assert!(
            launched
                .read_output()
                .delta
                .contains("subprocess failed before reporting an outcome: runner missing")
        );
        let error = dsh_prelude::futures::executor::block_on(launched.settle()).unwrap_err();
        let inner = error
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<SandboxUnavailableError>())
            .expect("runner evidence must fail as SANDBOX_UNAVAILABLE");
        assert_eq!(inner.code(), SANDBOX_UNAVAILABLE);
        assert!(inner.detail().unwrap().contains("runner missing"));
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn settled_runner_failure_outranks_denial() {
        let root = workspace();
        let outcome = ProcessOutcome {
            exit_code: Some(127),
            stderr: OutputRead {
                bytes: b"fake-runner: profile refused\naccess is denied\n".to_vec(),
                next_offset: 48,
                lossy: false,
            },
            ..Default::default()
        };
        let subprocess = Arc::new(OneProcess::new(outcome));
        let executor = SandboxedPwsh::with_runner_failure_rules(
            default_config(root.clone(), Some(OsStr::new("explicit-pwsh"))),
            policy(root.clone(), SandboxMode::ReadOnly),
            Arc::new(Passthrough {
                calls: AtomicUsize::new(0),
            }),
            subprocess,
            vec![RunnerFailureRule {
                fatal_signatures: vec!["fake-runner: ".into()],
                ..Default::default()
            }],
        );
        let spec = executor.resolve(ShellRequest::default()).unwrap();
        let launched = executor.spawn(spec).unwrap();
        let error = dsh_prelude::futures::executor::block_on(launched.settle()).unwrap_err();
        let inner = error
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<SandboxUnavailableError>())
            .expect("fatal runner stderr must fail as SANDBOX_UNAVAILABLE");
        assert!(
            inner
                .detail()
                .unwrap()
                .contains("fake-runner: profile refused")
        );
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn settled_denial_uses_the_backend_dialect() {
        let root = workspace();
        let outcome = ProcessOutcome {
            exit_code: Some(1),
            stderr: OutputRead {
                bytes: b"Access is denied.".to_vec(),
                next_offset: 17,
                lossy: false,
            },
            ..Default::default()
        };
        let subprocess = Arc::new(OneProcess::new(outcome));
        let executor = SandboxedPwsh::new(
            default_config(root.clone(), Some(OsStr::new("explicit-pwsh"))),
            policy(root.clone(), SandboxMode::ReadOnly),
            Arc::new(Passthrough {
                calls: AtomicUsize::new(0),
            }),
            subprocess,
        );
        let spec = executor.resolve(ShellRequest::default()).unwrap();
        let launched = executor.spawn(spec).unwrap();
        let result = dsh_prelude::futures::executor::block_on(launched.settle()).unwrap();
        assert_eq!(
            result.sandbox,
            Some(ShellSandboxInfo {
                mode: SandboxMode::ReadOnly,
                denied: true,
                enforcement: Some(Enforcement::Full),
                runner_failed: false,
            })
        );
        fs::remove_dir_all(&root).unwrap();
    }
    #[test]
    fn preparation_timeout_consumes_the_execution_deadline_and_never_spawns() {
        let root = workspace();
        let executor = SandboxedPwsh::with_async_sandbox(
            default_config(root.clone(), Some(OsStr::new("explicit-pwsh"))),
            policy(root.clone(), SandboxMode::ReadOnly),
            Arc::new(HangingAsyncSandbox),
            Arc::new(Unavailable),
        );
        let spec = executor
            .resolve(ShellRequest {
                timeout: Some(Duration::from_millis(5)),
                ..Default::default()
            })
            .unwrap();
        let launched = block_on(executor.execute_async(spec)).unwrap();
        let result = block_on(launched.settle()).unwrap();
        assert_eq!(result.exit_code, None);
        assert_eq!(result.signal, None);
        assert!(result.timed_out);
        assert!(!result.aborted);
        assert_eq!(result.timeout_ms, 5);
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
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn cancellation_during_preparation_prevents_a_late_launch() {
        let root = workspace();
        let executor = SandboxedPwsh::with_async_sandbox(
            default_config(root.clone(), Some(OsStr::new("explicit-pwsh"))),
            policy(root.clone(), SandboxMode::ReadOnly),
            Arc::new(HangingAsyncSandbox),
            Arc::new(Unavailable),
        );
        let cancellation = CancellationToken::default();
        let spec = executor
            .resolve(ShellRequest {
                timeout: Some(Duration::from_secs(1)),
                cancellation: cancellation.clone(),
                ..Default::default()
            })
            .unwrap();
        let error = block_on(async {
            let cancel = async move {
                dsh_prelude::tokio::time::sleep(Duration::from_millis(5)).await;
                cancellation.cancel();
            };
            let (result, ()) = dsh_prelude::tokio::join!(executor.execute_async(spec), cancel);
            match result {
                Ok(_) => panic!("cancelled preparation must not launch"),
                Err(error) => error,
            }
        });
        assert_eq!(error.kind(), io::ErrorKind::Interrupted);
        fs::remove_dir_all(&root).unwrap();
    }
    #[test]
    fn background_runtime_runner_failure_stamps_runner_failed_instead_of_denial() {
        let root = workspace();
        let outcome = ProcessOutcome {
            exit_code: Some(127),
            stderr: OutputRead {
                bytes: b"fake-runner: profile refused
access is denied
"
                .to_vec(),
                next_offset: 48,
                lossy: false,
            },
            ..Default::default()
        };
        let executor = SandboxedPwsh::with_runner_failure_rules(
            default_config(root.clone(), Some(OsStr::new("explicit-pwsh"))),
            policy(root.clone(), SandboxMode::ReadOnly),
            Arc::new(Passthrough {
                calls: AtomicUsize::new(0),
            }),
            Arc::new(OneProcess::new(outcome)),
            vec![RunnerFailureRule {
                fatal_signatures: vec!["fake-runner: ".into()],
                ..Default::default()
            }],
        );
        let spec = executor.resolve(ShellRequest::default()).unwrap();
        let settlement = dsh_prelude::futures::executor::block_on(
            executor.spawn(spec).unwrap().settle_background(),
        );
        assert_eq!(
            settlement.sandbox,
            Some(ShellSandboxInfo {
                mode: SandboxMode::ReadOnly,
                denied: false,
                enforcement: Some(Enforcement::Full),
                runner_failed: true,
            })
        );
        assert!(settlement.provider_error.is_none());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn background_provider_rejection_with_runner_evidence_stamps_runner_failed() {
        let root = workspace();
        let executor = SandboxedPwsh::new(
            default_config(root.clone(), Some(OsStr::new("explicit-pwsh"))),
            policy(root.clone(), SandboxMode::ReadOnly),
            Arc::new(Passthrough {
                calls: AtomicUsize::new(0),
            }),
            Arc::new(FailingExecution),
        );
        let spec = executor.resolve(ShellRequest::default()).unwrap();
        let settlement = dsh_prelude::futures::executor::block_on(
            executor.spawn(spec).unwrap().settle_background(),
        );
        assert_eq!(
            settlement.sandbox,
            Some(ShellSandboxInfo {
                mode: SandboxMode::ReadOnly,
                denied: false,
                enforcement: Some(Enforcement::Full),
                runner_failed: true,
            })
        );
        assert!(
            settlement
                .stderr
                .text
                .contains("subprocess failed before reporting an outcome: runner vanished")
        );
        assert!(settlement.provider_error.is_some());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn background_danger_full_access_carries_no_sandbox_facts() {
        let root = workspace();
        let executor = SandboxedPwsh::new(
            default_config(root.clone(), Some(OsStr::new("explicit-pwsh"))),
            policy(root.clone(), SandboxMode::ReadOnly),
            Arc::new(Passthrough {
                calls: AtomicUsize::new(0),
            }),
            Arc::new(OneProcess::new(ProcessOutcome::default())),
        );
        let spec = executor
            .resolve(ShellRequest {
                sandbox_policy: Some("danger-full-access".into()),
                ..Default::default()
            })
            .unwrap();
        let settlement = dsh_prelude::futures::executor::block_on(
            executor.spawn(spec).unwrap().settle_background(),
        );
        assert_eq!(settlement.sandbox, None);
        fs::remove_dir_all(&root).unwrap();
    }
    #[test]
    fn provider_rejection_after_cancellation_settles_as_aborted_not_runner_failure() {
        let root = workspace();
        let executor = SandboxedPwsh::new(
            default_config(root.clone(), Some(OsStr::new("explicit-pwsh"))),
            policy(root.clone(), SandboxMode::ReadOnly),
            Arc::new(Passthrough {
                calls: AtomicUsize::new(0),
            }),
            Arc::new(FailingExecution),
        );
        let cancellation = CancellationToken::default();
        let spec = executor
            .resolve(ShellRequest {
                cancellation: cancellation.clone(),
                ..Default::default()
            })
            .unwrap();
        let launched = executor.spawn(spec).unwrap();
        cancellation.cancel();
        let result = dsh_prelude::futures::executor::block_on(launched.settle()).unwrap();
        assert_eq!(result.exit_code, None);
        assert!(result.aborted);
        assert!(!result.timed_out);
        assert_eq!(
            result.sandbox,
            Some(ShellSandboxInfo {
                mode: SandboxMode::ReadOnly,
                denied: false,
                enforcement: Some(Enforcement::Full),
                runner_failed: false,
            })
        );
        fs::remove_dir_all(&root).unwrap();
    }
    #[test]
    fn exact_executor_resolve_and_execute_hand_the_complete_policy_to_the_provider() {
        let root = workspace();
        let extra = root.join("extra");
        fs::create_dir(&extra).unwrap();
        let sandbox = Arc::new(RecordingSandbox {
            calls: Mutex::new(Vec::new()),
        });
        let executor = SandboxPwshExecutor::new(
            default_config(root.clone(), Some(OsStr::new("explicit-pwsh"))),
            policy(root.clone(), SandboxMode::WorkspaceWrite),
            sandbox.clone(),
            Arc::new(OneProcess::new(ProcessOutcome::default())),
        );
        let call_policy = SandboxExecutionPolicy {
            mode: SandboxMode::ReadOnly,
            workspace_root: root.clone(),
            additional_writable_roots: vec![extra.clone()],
            session_id: Some("session-1".into()),
        };
        let spec = executor
            .resolve(ShellExecRequest {
                shell: ShellRequest {
                    command: "Write-Output wrapped".into(),
                    ..Default::default()
                },
                sandbox_policy: Some(call_policy.clone()),
            })
            .unwrap();
        assert_eq!(spec.policy(), &call_policy);
        let execution = dsh_prelude::futures::executor::block_on(executor.execute(spec)).unwrap();
        drop(execution);
        let calls = sandbox.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        let (argv, provider_policy) = &calls[0];
        assert!(argv.iter().any(|arg| arg == "-NonInteractive"));
        assert!(
            argv.last()
                .unwrap()
                .to_string_lossy()
                .contains("Write-Output wrapped")
        );
        assert_eq!(provider_policy.mode, SandboxMode::ReadOnly);
        assert_eq!(provider_policy.workspace_root, root);
        assert_eq!(provider_policy.additional_writable_roots, [extra]);
        drop(calls);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn sandbox_unavailable_error_uses_the_structured_code_and_exact_guidance() {
        let error =
            SandboxUnavailableError::new(SandboxMode::ReadOnly, Some("runner exploded".into()));
        assert_eq!(error.code(), SANDBOX_UNAVAILABLE);
        assert_eq!(
            error.to_string(),
            "sandbox mode \"read-only\" is requested but no sandbox backend is usable on this host; refusing to run the command unconfined. Install bubblewrap or run a Landlock-enforcing kernel (Linux), ensure sandbox-exec is usable (macOS), or ensure the ACL restricted-token runner can start (Windows) — otherwise switch the consumer to danger-full-access. Runner failure: runner exploded"
        );
    }
    #[test]
    fn consuming_output_reads_merge_stderr_once_with_exact_section_format() {
        let root = workspace();
        let executor = SandboxedPwsh::new(
            default_config(root.clone(), Some(OsStr::new("explicit-pwsh"))),
            policy(root.clone(), SandboxMode::ReadOnly),
            Arc::new(Passthrough {
                calls: AtomicUsize::new(0),
            }),
            Arc::new(StreamingExecution),
        );
        let spec = executor.resolve(ShellRequest::default()).unwrap();
        let process = executor.spawn(spec).unwrap();
        assert_eq!(
            process.read_output(),
            ShellProcessRead {
                delta: "hello
[stderr]
oops
"
                .into(),
                lossy: false,
                stdout_spill_path: None,
                stderr_spill_path: None,
            }
        );
        assert_eq!(process.read_output(), ShellProcessRead::default());
        fs::remove_dir_all(&root).unwrap();
    }
}
