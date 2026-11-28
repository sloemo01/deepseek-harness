use super::config::{
    BashError, Config, MAX_TIMER_DELAY_MS, assert_positive_finite, assert_serviceable_bash_config,
    clamp_timeout, duration_from_ms,
};
use super::process::{
    BashSpawnSpec, BashSubprocessProvider, LocalSubprocessProvider, OutputReader,
};
use super::types::{
    CollectedOutput, ENV_OVERRIDES, Environment, OutputRead, ShellExecRequest, ShellExecSpec,
    ShellExpiryPolicy, ShellProcessRead, ShellProcessStatus, ShellRunResult, SubprocessOutcome,
};
use dsh_prelude::tokio;
use dsh_subprocess_subprocess::CancellationToken;
use std::ffi::OsString;
use std::future::Future;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DeadlineCause {
    TimedOut,
    Aborted,
}

/// Fused caller-cancellation/executor-timeout signal. The first cause is
/// retained even when the process or provider outlives the termination grace.
#[derive(Clone)]
struct FusedDeadline {
    token: CancellationToken,
    external: Option<CancellationToken>,
    cause: Arc<Mutex<Option<DeadlineCause>>>,
    timer: Arc<Mutex<Option<tokio::task::JoinHandle<()>>>>,
    policy: ShellExpiryPolicy,
}

impl FusedDeadline {
    fn arm(spec: &ShellExecSpec) -> Result<Self, BashError> {
        if spec.on_expiry == ShellExpiryPolicy::None {
            return Ok(Self {
                token: spec.signal.clone().unwrap_or_default(),
                external: spec.signal.clone(),
                cause: Arc::new(Mutex::new(None)),
                timer: Arc::new(Mutex::new(None)),
                policy: spec.on_expiry,
            });
        }
        if !spec.timeout_ms.is_finite()
            || spec.timeout_ms <= 0.0
            || spec.timeout_ms > MAX_TIMER_DELAY_MS
        {
            return Err(BashError::new(format!(
                "deadline timeoutMs must be a positive finite number no greater than {}",
                MAX_TIMER_DELAY_MS as u64
            )));
        }
        let token = CancellationToken::default();
        let cause = Arc::new(Mutex::new(None));
        let timer = {
            let token = token.clone();
            let cause = cause.clone();
            let external = spec.signal.clone();
            let timeout = duration_from_ms(spec.timeout_ms);
            tokio::spawn(async move {
                let external_wait = async {
                    match external {
                        Some(signal) => signal.cancelled().await,
                        None => std::future::pending().await,
                    }
                };
                tokio::pin!(external_wait);
                let winner = tokio::select! {
                    _ = &mut external_wait => DeadlineCause::Aborted,
                    _ = tokio::time::sleep(timeout) => DeadlineCause::TimedOut,
                };
                *cause.lock().expect("deadline cause poisoned") = Some(winner);
                token.cancel();
            })
        };
        Ok(Self {
            token,
            external: spec.signal.clone(),
            cause,
            timer: Arc::new(Mutex::new(Some(timer))),
            policy: spec.on_expiry,
        })
    }

    fn disarm(&self) {
        if let Some(timer) = self.timer.lock().expect("deadline timer poisoned").take() {
            timer.abort();
        }
    }

    fn timed_out(&self) -> bool {
        *self.cause.lock().expect("deadline cause poisoned") == Some(DeadlineCause::TimedOut)
    }

    fn classify(&self) -> (bool, bool) {
        if self.policy == ShellExpiryPolicy::None {
            return (
                false,
                self.external
                    .as_ref()
                    .is_some_and(|signal| signal.cancelled_at().is_some()),
            );
        }
        match *self.cause.lock().expect("deadline cause poisoned") {
            Some(DeadlineCause::TimedOut) => (true, false),
            Some(DeadlineCause::Aborted) => (false, true),
            None => (false, false),
        }
    }
}

/// Project a settled collect-mode reader into the final output shape.
pub fn final_output(reader: &OutputReader) -> CollectedOutput {
    let read = reader.read_from(0);
    CollectedOutput {
        text: read.text,
        truncated: read.lossy,
        spill_path: read.spill_path,
    }
}

#[derive(Debug, Clone)]
struct ProviderFailure {
    error: BashError,
    note: String,
}

#[derive(Debug)]
struct ExecutionState {
    status: ShellProcessStatus,
    exit_code: Option<i32>,
    signal: Option<i32>,
    stdout_offset: u64,
    stderr_offset: u64,
    provider_failure: Option<ProviderFailure>,
    provider_failure_reported: bool,
}

struct ExecutionInner {
    state: Mutex<ExecutionState>,
    stdout: OutputReader,
    stderr: OutputReader,
    terminator: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    done_sender: tokio::sync::watch::Sender<bool>,
}

/// Live shell process handle. The handle is cloneable; clones share the same
/// process state and consuming read cursor.
pub struct ShellExecution {
    inner: Arc<ExecutionInner>,
    deadline: FusedDeadline,
    timeout_ms: f64,
}

impl Clone for ShellExecution {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            deadline: self.deadline.clone(),
            timeout_ms: self.timeout_ms,
        }
    }
}

/// Non-consuming readers over captured stdout/stderr.
pub struct ShellObservedStreams {
    pub stdout: OutputReader,
    pub stderr: OutputReader,
}

impl ShellExecution {
    pub fn status(&self) -> ShellProcessStatus {
        self.inner
            .state
            .lock()
            .expect("shell execution poisoned")
            .status
    }

    pub fn exit_code(&self) -> Option<i32> {
        self.inner
            .state
            .lock()
            .expect("shell execution poisoned")
            .exit_code
    }

    pub fn signal(&self) -> Option<i32> {
        self.inner
            .state
            .lock()
            .expect("shell execution poisoned")
            .signal
    }

    /// Wait for process settlement. This wait never fails: provider failures
    /// settle the process as killed and are carried by `result()`.
    pub async fn done(&self) {
        let mut receiver = self.inner.done_sender.subscribe();
        loop {
            if *receiver.borrow() {
                return;
            }
            if receiver.changed().await.is_err() {
                return;
            }
        }
    }

    pub fn observed(&self) -> ShellObservedStreams {
        ShellObservedStreams {
            stdout: self.inner.stdout.clone(),
            stderr: self.observed_stderr(),
        }
    }

    fn observed_stderr(&self) -> OutputReader {
        let inner = self.inner.clone();
        let collected = self.inner.stderr.clone();
        OutputReader::new(move |from_byte| {
            let failure = inner
                .state
                .lock()
                .expect("shell execution poisoned")
                .provider_failure
                .clone();
            if let Some(failure) = failure {
                let note = failure.note.as_bytes();
                let start = (from_byte as usize).min(note.len());
                return OutputRead {
                    text: String::from_utf8_lossy(&note[start..]).into_owned(),
                    next_offset: note.len() as u64,
                    lossy: false,
                    spill_path: None,
                };
            }
            collected.read_from(from_byte)
        })
    }

    /// Consuming incremental read. Stderr is folded into the stdout delta under
    /// the exact `[stderr]` section contract of the TypeScript executor.
    pub fn read_output(&self) -> ShellProcessRead {
        let (out, err, provider_failure) = {
            let mut state = self.inner.state.lock().expect("shell execution poisoned");
            let out = self.inner.stdout.read_from(state.stdout_offset);
            let err = self.inner.stderr.read_from(state.stderr_offset);
            state.stdout_offset = out.next_offset;
            state.stderr_offset = err.next_offset;
            let provider_failure = if state.provider_failure_reported {
                String::new()
            } else {
                let note = state
                    .provider_failure
                    .as_ref()
                    .map_or_else(String::new, |failure| failure.note.clone());
                if !note.is_empty() {
                    state.provider_failure_reported = true;
                }
                note
            };
            (out, err, provider_failure)
        };

        let failure_separator = if !err.text.is_empty() && !err.text.ends_with('\n') {
            "\n"
        } else {
            ""
        };
        let err_text = if provider_failure.is_empty() {
            err.text
        } else {
            format!("{}{failure_separator}{provider_failure}", err.text)
        };
        let separator = if !out.text.is_empty() && !out.text.ends_with('\n') {
            "\n"
        } else {
            ""
        };
        let delta = if err_text.is_empty() {
            out.text
        } else {
            format!("{}{separator}[stderr]\n{err_text}", out.text)
        };
        ShellProcessRead {
            delta,
            lossy: out.lossy || err.lossy,
            stdout_spill_path: out.spill_path,
            stderr_spill_path: err.spill_path,
        }
    }

    /// Terminate the provider-managed range. Returns false after settlement;
    /// repeated calls while the first termination is still underway are idempotent.
    pub fn kill(&self) -> bool {
        {
            let mut state = self.inner.state.lock().expect("shell execution poisoned");
            if state.status != ShellProcessStatus::Running {
                return false;
            }
            state.status = ShellProcessStatus::Killed;
        }
        if let Some(terminate) = self
            .inner
            .terminator
            .lock()
            .expect("shell execution poisoned")
            .as_ref()
        {
            terminate();
        }
        true
    }

    /// Final foreground projection. Only infrastructure failure rejects;
    /// exit, timeout, abort, and manual kill outcomes resolve descriptively.
    pub async fn result(&self) -> Result<ShellRunResult, BashError> {
        self.done().await;
        let failure = self
            .inner
            .state
            .lock()
            .expect("shell execution poisoned")
            .provider_failure
            .clone();
        if let Some(failure) = failure {
            return Err(failure.error);
        }
        let state = self.inner.state.lock().expect("shell execution poisoned");
        let (timed_out, aborted) = self.deadline.classify();
        Ok(ShellRunResult {
            exit_code: state.exit_code,
            signal: state.signal,
            timed_out,
            aborted,
            timeout_ms: self.timeout_ms,
            stdout: final_output(&self.inner.stdout),
            stderr: final_output(&self.inner.stderr),
        })
    }
}

/// Settlement hook corresponding to the TypeScript class's protected
/// `onProcessDone` extension point. It runs after exit/provider-failure facts
/// are stamped and before `done` resolves.
pub trait ShellSettlementHook: Send + Sync {
    fn on_process_done(
        &self,
        process: &ShellExecution,
        stderr: &str,
        provider_rejected: bool,
        provider_error: Option<&BashError>,
    );
}

/// Local bash executor over the subprocess provider seam.
pub struct LocalBashExecutor {
    config: Config,
    provider: Arc<dyn BashSubprocessProvider>,
    settlement_hook: Option<Arc<dyn ShellSettlementHook>>,
}

impl LocalBashExecutor {
    pub fn new(config: Config, provider: Arc<dyn BashSubprocessProvider>) -> Self {
        Self {
            config,
            provider,
            settlement_hook: None,
        }
    }

    pub fn new_with_hook(
        config: Config,
        provider: Arc<dyn BashSubprocessProvider>,
        settlement_hook: Arc<dyn ShellSettlementHook>,
    ) -> Self {
        Self {
            config,
            provider,
            settlement_hook: Some(settlement_hook),
        }
    }

    pub fn with_local_provider(config: Config) -> Self {
        Self::new(config, Arc::new(LocalSubprocessProvider::new()))
    }

    pub fn with_local_provider_and_hook(
        config: Config,
        settlement_hook: Arc<dyn ShellSettlementHook>,
    ) -> Self {
        Self::new_with_hook(
            config,
            Arc::new(LocalSubprocessProvider::new()),
            settlement_hook,
        )
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// The base local executor never confines commands.
    pub fn sandbox_mode(&self) -> Option<&str> {
        None
    }

    /// Apply implementation-owned defaults and caps to a caller request.
    pub fn resolve(&self, request: ShellExecRequest) -> Result<ShellExecSpec, BashError> {
        assert_serviceable_bash_config(&self.config)?;
        let timeout_ms = clamp_timeout(
            request.timeout_ms,
            self.config.timeout_ms.get(),
            self.config.max_timeout_ms.get(),
            "bash-local: request.timeoutMs",
        )?;
        let stdout_max_bytes = request
            .stdout_max_bytes
            .unwrap_or_else(|| self.config.max_output_bytes.get());
        assert_positive_finite("bash-local: request.stdoutMaxBytes", stdout_max_bytes)?;
        Ok(ShellExecSpec {
            command: request.command,
            workdir: request
                .workdir
                .or_else(|| self.config.cwd.get().map(PathBuf::from))
                .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))),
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

    /// Execute the public command as `bash -c`.
    pub async fn execute(&self, spec: ShellExecSpec) -> Result<ShellExecution, BashError> {
        self.execute_argv(
            spec.clone(),
            vec![
                OsString::from("bash"),
                OsString::from("-c"),
                OsString::from(spec.command),
            ],
        )
        .await
    }

    /// Execute one explicit argv with this executor's lifecycle and output semantics.
    pub async fn execute_argv(
        &self,
        spec: ShellExecSpec,
        argv: Vec<OsString>,
    ) -> Result<ShellExecution, BashError> {
        let deadline = FusedDeadline::arm(&spec)?;
        self.execute_prepared(spec, argv, false, deadline, None)
    }

    /// Execute explicit argv and install provider facts synchronously before
    /// the settlement task can publish process completion.
    pub async fn execute_argv_and_started<C>(
        &self,
        spec: ShellExecSpec,
        argv: Vec<OsString>,
        on_started: C,
    ) -> Result<ShellExecution, BashError>
    where
        C: FnOnce(&ShellExecution) + Send + 'static,
    {
        let deadline = FusedDeadline::arm(&spec)?;
        self.execute_prepared(spec, argv, false, deadline, Some(Box::new(on_started)))
    }

    /// Execute argv preparation under the same deadline as process execution.
    /// Preparation timeout returns an already-settled empty handle; caller
    /// cancellation before publication rejects the preparation.
    pub async fn execute_argv_with_preparation<F, Fut>(
        &self,
        spec: ShellExecSpec,
        prepare: F,
    ) -> Result<ShellExecution, BashError>
    where
        F: FnOnce(CancellationToken) -> Fut,
        Fut: Future<Output = Result<Vec<OsString>, BashError>>,
    {
        self.execute_preparation(spec, prepare, None).await
    }

    /// Execute prepared argv and install provider facts synchronously before
    /// the settlement task can publish process completion.
    pub async fn execute_argv_with_preparation_and_started<F, Fut, C>(
        &self,
        spec: ShellExecSpec,
        prepare: F,
        on_started: C,
    ) -> Result<ShellExecution, BashError>
    where
        F: FnOnce(CancellationToken) -> Fut,
        Fut: Future<Output = Result<Vec<OsString>, BashError>>,
        C: FnOnce(&ShellExecution) + Send + 'static,
    {
        self.execute_preparation(spec, prepare, Some(Box::new(on_started)))
            .await
    }

    async fn execute_preparation<F, Fut>(
        &self,
        spec: ShellExecSpec,
        prepare: F,
        on_started: Option<Box<dyn FnOnce(&ShellExecution) + Send>>,
    ) -> Result<ShellExecution, BashError>
    where
        F: FnOnce(CancellationToken) -> Fut,
        Fut: Future<Output = Result<Vec<OsString>, BashError>>,
    {
        let deadline = FusedDeadline::arm(&spec)?;
        let signal = deadline.token.clone();
        let preparation = prepare(signal.clone());
        tokio::pin!(preparation);
        let cancellation = signal.cancelled();
        tokio::pin!(cancellation);
        let mut preparation_timed_out = false;
        let argv = tokio::select! {
            prepared = &mut preparation => {
                match prepared {
                    Ok(argv) if signal.cancelled_at().is_none() => argv,
                    Ok(_) | Err(_) if deadline.timed_out() => {
                        preparation_timed_out = true;
                        Vec::new()
                    }
                    Ok(_) => {
                        deadline.disarm();
                        return Err(BashError::new("operation aborted"));
                    }
                    Err(error) => {
                        deadline.disarm();
                        return Err(error);
                    }
                }
            }
            _ = &mut cancellation => {
                if deadline.timed_out() {
                    preparation_timed_out = true;
                    Vec::new()
                } else {
                    deadline.disarm();
                    return Err(BashError::new("operation aborted"));
                }
            }
        };
        self.execute_prepared(spec, argv, preparation_timed_out, deadline, on_started)
    }

    fn spawn_spec(
        &self,
        spec: &ShellExecSpec,
        argv: Vec<OsString>,
        signal: CancellationToken,
    ) -> BashSpawnSpec {
        let mut env = Environment::new();
        for (key, value) in ENV_OVERRIDES {
            env.insert(key.to_owned(), value.to_owned());
        }
        if let Some(entries) = &spec.env {
            env.extend(entries.clone());
        }
        if let Some(entries) = &spec.dsh_env {
            env.extend(entries.clone());
        }
        BashSpawnSpec {
            argv,
            cwd: spec.workdir.clone(),
            stdin: spec.stdin.clone().map(String::into_bytes),
            stdout_max_bytes: spec.stdout_max_bytes,
            stderr_max_bytes: self.config.max_output_bytes.get(),
            max_spill_bytes: self.config.max_spill_bytes.get(),
            grace: duration_from_ms(self.config.grace_ms.get()),
            cancellation: signal,
            env,
        }
    }

    fn execute_prepared(
        &self,
        spec: ShellExecSpec,
        argv: Vec<OsString>,
        preparation_timed_out: bool,
        deadline: FusedDeadline,
        on_started: Option<Box<dyn FnOnce(&ShellExecution) + Send>>,
    ) -> Result<ShellExecution, BashError> {
        let spawned = if preparation_timed_out {
            None
        } else {
            Some(
                self.provider
                    .spawn(self.spawn_spec(&spec, argv, deadline.token.clone())),
            )
        };
        let (stdout, stderr, terminator, done) = match spawned {
            Some(Ok(handle)) => {
                let terminator = handle.terminator();
                (handle.stdout, handle.stderr, Some(terminator), handle.done)
            }
            Some(Err(error)) => (
                OutputReader::empty(),
                OutputReader::empty(),
                None,
                Box::pin(async move { Err(error) })
                    as std::pin::Pin<
                        Box<dyn Future<Output = Result<SubprocessOutcome, BashError>> + Send>,
                    >,
            ),
            None => (
                OutputReader::empty(),
                OutputReader::empty(),
                None,
                Box::pin(async move { Ok(SubprocessOutcome::default()) })
                    as std::pin::Pin<
                        Box<dyn Future<Output = Result<SubprocessOutcome, BashError>> + Send>,
                    >,
            ),
        };

        let (done_sender, _) = tokio::sync::watch::channel(false);
        let inner = Arc::new(ExecutionInner {
            state: Mutex::new(ExecutionState {
                status: ShellProcessStatus::Running,
                exit_code: None,
                signal: None,
                stdout_offset: 0,
                stderr_offset: 0,
                provider_failure: None,
                provider_failure_reported: false,
            }),
            stdout,
            stderr,
            terminator: Mutex::new(terminator),
            done_sender,
        });
        let execution = ShellExecution {
            inner: inner.clone(),
            deadline: deadline.clone(),
            timeout_ms: spec.timeout_ms,
        };
        if !preparation_timed_out && let Some(callback) = on_started {
            callback(&execution);
        }

        let hook = self.settlement_hook.clone();
        let hook_process = execution.clone();
        tokio::spawn(async move {
            match done.await {
                Ok(outcome) => {
                    settle_outcome(&inner, &deadline, outcome, &hook_process, hook.as_deref())
                }
                Err(error) => {
                    settle_failure(&inner, &deadline, error, &hook_process, hook.as_deref())
                }
            }
        });
        Ok(execution)
    }
}

fn settle_outcome(
    inner: &Arc<ExecutionInner>,
    deadline: &FusedDeadline,
    outcome: SubprocessOutcome,
    process: &ShellExecution,
    hook: Option<&dyn ShellSettlementHook>,
) {
    let stderr = inner.stderr.read_from(0).text;
    {
        let mut state = inner.state.lock().expect("shell execution poisoned");
        if state.status == ShellProcessStatus::Running {
            state.status = if deadline.token.cancelled_at().is_some() || outcome.signal.is_some() {
                ShellProcessStatus::Killed
            } else {
                ShellProcessStatus::Completed
            };
        }
        state.exit_code = outcome.exit_code;
        state.signal = outcome.signal;
    }
    if let Some(hook) = hook {
        hook.on_process_done(process, &stderr, false, None);
    }
    deadline.disarm();
    let _ = inner.done_sender.send(true);
}

fn settle_failure(
    inner: &Arc<ExecutionInner>,
    deadline: &FusedDeadline,
    error: BashError,
    process: &ShellExecution,
    hook: Option<&dyn ShellSettlementHook>,
) {
    let mut stderr = inner.stderr.read_from(0).text;
    let mut provider_rejected = false;
    let mut provider_error = None;
    {
        let mut state = inner.state.lock().expect("shell execution poisoned");
        let own_termination =
            state.status == ShellProcessStatus::Killed || deadline.token.cancelled_at().is_some();
        state.status = ShellProcessStatus::Killed;
        if !own_termination {
            let note = format!("subprocess failed before reporting an outcome: {error}");
            stderr = note.clone();
            provider_rejected = true;
            provider_error = Some(error.clone());
            state.provider_failure = Some(ProviderFailure { error, note });
        }
    }
    if let Some(hook) = hook {
        hook.on_process_done(process, &stderr, provider_rejected, provider_error.as_ref());
    }
    deadline.disarm();
    let _ = inner.done_sender.send(true);
}

#[cfg(all(test, unix))]
mod tests {
    use super::super::process::SubprocessHandle;
    use super::*;
    use std::time::Duration;

    fn executor(config: Config) -> LocalBashExecutor {
        LocalBashExecutor::with_local_provider(config)
    }

    fn request(command: &str) -> ShellExecRequest {
        ShellExecRequest {
            command: command.to_owned(),
            ..Default::default()
        }
    }

    async fn run(
        executor: &LocalBashExecutor,
        spec: ShellExecSpec,
    ) -> Result<ShellRunResult, BashError> {
        executor.execute(spec).await.unwrap().result().await
    }

    async fn read_until(process: &ShellExecution, expected: &str) -> String {
        let mut all = String::new();
        for _ in 0..200 {
            all.push_str(&process.read_output().delta);
            if all.contains(expected) {
                return all;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("process output did not include {expected:?}; accumulated {all:?}");
    }

    #[tokio::test]
    async fn foreground_output_timeout_effective_value_cwd_and_environment_match_contract() {
        let config = Config::default();
        config.timeout_ms.set(5_000.0);
        config.cwd.set(Some("/tmp".to_owned()));
        let executor = executor(config);
        let spec = executor
            .resolve(ShellExecRequest {
                command:
                    "cat; printf '[%s][%s][%s]' \"$SEAM_VAR\" \"$DSH_SEAM_VAR\" \"$TERM\"; pwd"
                        .to_owned(),
                stdin: Some("piped\n".to_owned()),
                env: Some(Environment::from([(
                    "SEAM_VAR".to_owned(),
                    "env-ok".to_owned(),
                )])),
                dsh_env: Some(Environment::from([(
                    "DSH_SEAM_VAR".to_owned(),
                    "dsh-ok".to_owned(),
                )])),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(spec.timeout_ms, 5_000.0);
        assert_eq!(spec.stdout_max_bytes, 64_000.0);
        let result = run(&executor, spec).await.unwrap();
        assert_eq!(result.exit_code, Some(0));
        assert!(
            result
                .stdout
                .text
                .starts_with("piped\n[env-ok][dsh-ok][dumb]")
        );
        assert!(result.stdout.text.trim_end().ends_with("/tmp"));
        assert_eq!(result.timeout_ms, 5_000.0);
        assert!(!result.timed_out);
        assert!(!result.aborted);
    }

    #[tokio::test]
    async fn resolve_clamps_and_rejects_invalid_numeric_inputs_with_oracle_messages() {
        let config = Config::default();
        config.timeout_ms.set(1_000.0);
        config.max_timeout_ms.set(2_000.0);
        let executor = executor(config);
        let spec = executor
            .resolve(ShellExecRequest {
                timeout_ms: Some(99_999.0),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(spec.timeout_ms, 2_000.0);
        assert!(
            executor
                .resolve(ShellExecRequest {
                    timeout_ms: Some(f64::NAN),
                    ..Default::default()
                })
                .unwrap_err()
                .message()
                .contains("bash-local: request.timeoutMs must be a positive finite number")
        );
        assert!(
            executor
                .resolve(ShellExecRequest {
                    stdout_max_bytes: Some(-1.0),
                    ..Default::default()
                })
                .unwrap_err()
                .message()
                .contains("bash-local: request.stdoutMaxBytes must be a positive finite number")
        );
    }

    #[tokio::test]
    async fn background_reads_merge_stderr_once_and_observed_readers_are_independent() {
        let executor = executor(Config::default());
        let spec = executor
            .resolve(ShellExecRequest {
                command: "printf out; echo err >&2".to_owned(),
                on_expiry: Some(ShellExpiryPolicy::None),
                ..Default::default()
            })
            .unwrap();
        let process = executor.execute(spec).await.unwrap();
        process.done().await;
        assert_eq!(process.status(), ShellProcessStatus::Completed);
        assert_eq!(process.read_output().delta, "out\n[stderr]\nerr\n");
        assert_eq!(process.read_output().delta, "");
        let observed = process.observed();
        assert_eq!(observed.stdout.read_from(0).text, "out");
        assert_eq!(observed.stderr.read_from(0).text, "err\n");
    }

    #[tokio::test]
    async fn per_call_timeout_kills_and_classifies_first_cause() {
        let config = Config::default();
        config.grace_ms.set(100.0);
        config.timeout_ms.set(60_000.0);
        let executor = executor(config);
        let spec = executor
            .resolve(ShellExecRequest {
                command: "sleep 30".to_owned(),
                timeout_ms: Some(30.0),
                ..Default::default()
            })
            .unwrap();
        let result = run(&executor, spec).await.unwrap();
        assert!(result.timed_out);
        assert!(!result.aborted);
        assert_eq!(result.timeout_ms, 30.0);
        assert_eq!(result.signal, Some(15));
    }

    #[tokio::test]
    async fn caller_cancellation_classifies_aborted_and_self_signal_classifies_neither() {
        let executor = executor(Config::default());
        let token = CancellationToken::default();
        let cancel = token.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(20)).await;
            cancel.cancel();
        });
        let spec = executor
            .resolve(ShellExecRequest {
                command: "sleep 30".to_owned(),
                signal: Some(token),
                ..Default::default()
            })
            .unwrap();
        let result = run(&executor, spec).await.unwrap();
        assert!(result.aborted);
        assert!(!result.timed_out);

        let spec = executor.resolve(request("kill -TERM $$")).unwrap();
        let result = run(&executor, spec).await.unwrap();
        assert_eq!(result.signal, Some(15));
        assert!(!result.aborted);
        assert!(!result.timed_out);
    }

    #[tokio::test]
    async fn kill_is_idempotent_after_settlement_and_escalates_a_term_trapping_group() {
        let config = Config::default();
        config.grace_ms.set(80.0);
        let executor = executor(config);
        let spec = executor
            .resolve(ShellExecRequest {
                command: "trap '' TERM; echo armed; sleep 30".to_owned(),
                on_expiry: Some(ShellExpiryPolicy::None),
                ..Default::default()
            })
            .unwrap();
        let process = executor.execute(spec).await.unwrap();
        read_until(&process, "armed").await;
        assert!(process.kill());
        process.done().await;
        assert_eq!(process.status(), ShellProcessStatus::Killed);
        assert_eq!(process.signal(), Some(9));
        assert!(!process.kill());
    }

    #[tokio::test]
    async fn spawn_failure_settles_killed_with_stage_neutral_note_read_exactly_once() {
        let executor = executor(Config::default());
        let spec = executor
            .resolve(ShellExecRequest {
                command: "true".to_owned(),
                workdir: Some("/nonexistent-dsh".into()),
                on_expiry: Some(ShellExpiryPolicy::None),
                ..Default::default()
            })
            .unwrap();
        let process = executor.execute(spec).await.unwrap();
        process.done().await;
        assert_eq!(process.status(), ShellProcessStatus::Killed);
        let error = process.result().await.unwrap_err();
        assert!(error.message().contains("ENOENT"));
        let observed = process.observed().stderr.read_from(0);
        assert!(
            observed
                .text
                .starts_with("subprocess failed before reporting an outcome: ")
        );
        assert_eq!(observed.next_offset, observed.text.len() as u64);
        assert_eq!(
            process.read_output().delta,
            format!("[stderr]\n{}", observed.text)
        );
        assert_eq!(process.read_output().delta, "");
    }

    #[tokio::test]
    async fn stdout_cap_is_independent_and_spill_file_contains_the_complete_stream() {
        let config = Config::default();
        config.max_output_bytes.set(100.0);
        let executor = executor(config);
        let spec = executor
            .resolve(ShellExecRequest {
                command: "for i in $(seq 1 100); do printf 'line-%04d\\n' $i; done".to_owned(),
                stdout_max_bytes: Some(100.0),
                ..Default::default()
            })
            .unwrap();
        let result = run(&executor, spec).await.unwrap();
        assert!(result.stdout.truncated);
        let spill = result.stdout.spill_path.expect("stdout spill path");
        let complete = std::fs::read_to_string(spill).unwrap();
        assert!(complete.contains("line-0001"));
        assert!(complete.contains("line-0100"));
    }

    #[tokio::test]
    async fn preparation_timeout_returns_a_settled_empty_timed_out_handle() {
        let executor = executor(Config::default());
        let mut spec = executor.resolve(request("unused")).unwrap();
        spec.timeout_ms = 20.0;
        let process = executor
            .execute_argv_with_preparation(spec, |_signal| async move {
                tokio::time::sleep(Duration::from_millis(200)).await;
                Ok(vec![
                    OsString::from("bash"),
                    OsString::from("-c"),
                    OsString::from("echo late"),
                ])
            })
            .await
            .unwrap();
        process.done().await;
        let result = process.result().await.unwrap();
        assert!(result.timed_out);
        assert_eq!(result.exit_code, None);
        assert_eq!(result.stdout.text, "");
        assert_eq!(process.read_output().delta, "");
    }

    struct RejectingProvider {
        delay: Duration,
    }

    impl BashSubprocessProvider for RejectingProvider {
        fn spawn(&self, _spec: BashSpawnSpec) -> Result<SubprocessHandle, BashError> {
            let stderr_text = "target stderr";
            let stderr = OutputReader::new(move |offset| {
                let bytes = stderr_text.as_bytes();
                let start = (offset as usize).min(bytes.len());
                OutputRead {
                    text: stderr_text[start..].to_owned(),
                    next_offset: bytes.len() as u64,
                    lossy: false,
                    spill_path: None,
                }
            });
            let delay = self.delay;
            Ok(SubprocessHandle::new(
                OutputReader::empty(),
                stderr,
                Box::pin(async move {
                    tokio::time::sleep(delay).await;
                    Err(BashError::new("provider lost the direct outcome"))
                }),
                Arc::new(|| {}),
            ))
        }
    }

    #[tokio::test]
    async fn provider_rejection_appends_stage_neutral_note_exactly_once_after_unread_stderr() {
        let executor = LocalBashExecutor::new(
            Config::default(),
            Arc::new(RejectingProvider {
                delay: Duration::ZERO,
            }),
        );
        let spec = executor
            .resolve(ShellExecRequest {
                command: "true".to_owned(),
                on_expiry: Some(ShellExpiryPolicy::None),
                ..Default::default()
            })
            .unwrap();
        let process = executor.execute(spec).await.unwrap();
        process.done().await;
        assert_eq!(process.status(), ShellProcessStatus::Killed);
        let output = process.read_output().delta;
        assert!(output.contains("target stderr"));
        assert!(output.contains("subprocess failed before reporting an outcome:"));
        assert_eq!(process.read_output().delta, "");
        assert!(process.result().await.is_err());
    }

    #[tokio::test]
    async fn provider_rejection_after_caller_abort_is_the_aborted_outcome() {
        let executor = LocalBashExecutor::new(
            Config::default(),
            Arc::new(RejectingProvider {
                delay: Duration::from_millis(30),
            }),
        );
        let token = CancellationToken::default();
        let spec = executor
            .resolve(ShellExecRequest {
                command: "true".to_owned(),
                on_expiry: Some(ShellExpiryPolicy::None),
                signal: Some(token.clone()),
                ..Default::default()
            })
            .unwrap();
        let process = executor.execute(spec).await.unwrap();
        token.cancel();
        process.done().await;
        let result = process.result().await.unwrap();
        assert!(result.aborted);
        assert!(!result.timed_out);
        assert_eq!(process.read_output().delta, "[stderr]\ntarget stderr");
    }

    struct HangingOutcomeProvider;

    impl BashSubprocessProvider for HangingOutcomeProvider {
        fn spawn(&self, _spec: BashSpawnSpec) -> Result<SubprocessHandle, BashError> {
            Ok(SubprocessHandle::new(
                OutputReader::empty(),
                OutputReader::empty(),
                Box::pin(async move {
                    tokio::time::sleep(Duration::from_millis(60)).await;
                    Ok(SubprocessOutcome {
                        exit_code: None,
                        signal: Some(15),
                        drain_expired: false,
                    })
                }),
                Arc::new(|| {}),
            ))
        }
    }

    #[tokio::test]
    async fn caller_abort_before_deadline_remains_first_cause_when_backend_outlives_it() {
        let executor = LocalBashExecutor::new(Config::default(), Arc::new(HangingOutcomeProvider));
        let token = CancellationToken::default();
        let mut spec = executor
            .resolve(ShellExecRequest {
                command: "sleep 30".to_owned(),
                timeout_ms: Some(20.0),
                signal: Some(token.clone()),
                ..Default::default()
            })
            .unwrap();
        spec.on_expiry = ShellExpiryPolicy::Kill;
        let process = executor.execute(spec).await.unwrap();
        token.cancel();
        process.done().await;
        let result = process.result().await.unwrap();
        assert!(result.aborted);
        assert!(!result.timed_out);
    }

    struct RecordingHook {
        calls: std::sync::atomic::AtomicUsize,
        stderr: Mutex<String>,
        rejected: std::sync::atomic::AtomicBool,
    }

    impl ShellSettlementHook for RecordingHook {
        fn on_process_done(
            &self,
            _process: &ShellExecution,
            stderr: &str,
            provider_rejected: bool,
            _provider_error: Option<&BashError>,
        ) {
            self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            *self.stderr.lock().unwrap() = stderr.to_owned();
            self.rejected
                .store(provider_rejected, std::sync::atomic::Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn settlement_hook_runs_before_done_with_stderr_and_rejection_facts() {
        let hook = Arc::new(RecordingHook {
            calls: std::sync::atomic::AtomicUsize::new(0),
            stderr: Mutex::new(String::new()),
            rejected: std::sync::atomic::AtomicBool::new(false),
        });
        let executor =
            LocalBashExecutor::with_local_provider_and_hook(Config::default(), hook.clone());
        let spec = executor.resolve(request("echo err >&2")).unwrap();
        let process = executor.execute(spec).await.unwrap();
        process.done().await;
        assert_eq!(hook.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(*hook.stderr.lock().unwrap(), "err\n");
        assert!(!hook.rejected.load(std::sync::atomic::Ordering::SeqCst));
    }
}
