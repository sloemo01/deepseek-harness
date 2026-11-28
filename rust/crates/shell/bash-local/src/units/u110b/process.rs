use super::config::{BashError, MAX_TIMER_DELAY_MS, errno_code};
use super::types::{Environment, OutputRead, SubprocessOutcome};
use dsh_prelude::tokio;
use dsh_prelude::uuid;
use dsh_subprocess_subprocess::CancellationToken;
use dsh_subprocess_subprocess::units::u111c::{merge_child_env, scrubbed_parent_env};
use dsh_subprocess_subprocess_local::units::u104a::{OutputCollector, SpillOptions};
use std::ffi::OsString;
use std::fs;
use std::future::Future;
use std::io;
use std::path::PathBuf;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::sync::Notify;
use tokio::task::JoinSet;

const CHUNK_SIZE: usize = 8192;
const WAIT_TICK: Duration = Duration::from_millis(15);

/// Offset reader over one captured stream. Clones are independent handles to
/// the same underlying collector, as in the TypeScript subprocess seam.
#[derive(Clone)]
pub struct OutputReader {
    read: Arc<dyn Fn(u64) -> OutputRead + Send + Sync>,
}

impl OutputReader {
    pub fn new(read: impl Fn(u64) -> OutputRead + Send + Sync + 'static) -> Self {
        Self {
            read: Arc::new(read),
        }
    }

    pub fn read_from(&self, from_byte: u64) -> OutputRead {
        (self.read)(from_byte)
    }

    pub fn empty() -> Self {
        Self::new(|_| OutputRead::default())
    }
}

impl std::fmt::Debug for OutputReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OutputReader").finish_non_exhaustive()
    }
}

struct CollectedStream {
    collector: OutputCollector,
    spill: SpillOptions,
}

type SharedStream = Arc<Mutex<CollectedStream>>;

fn bytes_to_string(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn positive_bytes(value: f64) -> usize {
    if value >= usize::MAX as f64 {
        usize::MAX
    } else {
        value as usize
    }
}

fn collected_stream(
    max_bytes: f64,
    spill_max_bytes: f64,
    label: &'static str,
    spill_dir: PathBuf,
) -> (OutputReader, SharedStream) {
    let state = Arc::new(Mutex::new(CollectedStream {
        collector: OutputCollector::new(positive_bytes(max_bytes), label),
        spill: SpillOptions {
            max_bytes: spill_max_bytes as u64,
            dir: spill_dir,
            on_failure: Box::new(move |error, label| {
                eprintln!(
                    "dsh-subprocess-local: {label} spill failed; only the in-memory tail is retained: {error}"
                );
            }),
        },
    }));
    let reader_state = state.clone();
    let reader = OutputReader::new(move |from_byte| {
        let read = reader_state
            .lock()
            .expect("output collector poisoned")
            .collector
            .read_from(from_byte);
        OutputRead {
            text: bytes_to_string(&read.bytes),
            next_offset: read.next_offset,
            lossy: read.lossy,
            spill_path: read.spill_path,
        }
    });
    (reader, state)
}

fn push_output(state: &SharedStream, chunk: &[u8]) {
    let mut guard = state.lock().expect("output collector poisoned");
    let stream = &mut *guard;
    stream.collector.push(chunk, Some(&mut stream.spill));
}

fn seal_output(state: &SharedStream) {
    state
        .lock()
        .expect("output collector poisoned")
        .collector
        .seal();
}

/// Fully specified spawn request used by the local bash executor's
/// subprocess provider boundary.
#[derive(Debug, Clone)]
pub struct BashSpawnSpec {
    pub argv: Vec<OsString>,
    pub cwd: PathBuf,
    pub stdin: Option<Vec<u8>>,
    pub stdout_max_bytes: f64,
    pub stderr_max_bytes: f64,
    pub max_spill_bytes: f64,
    pub grace: Duration,
    pub cancellation: CancellationToken,
    pub env: Environment,
}

pub type DoneFuture = Pin<Box<dyn Future<Output = Result<SubprocessOutcome, BashError>> + Send>>;

/// One live provider-managed process range.
pub struct SubprocessHandle {
    pub stdout: OutputReader,
    pub stderr: OutputReader,
    pub done: DoneFuture,
    terminate: Arc<dyn Fn() + Send + Sync>,
}

impl SubprocessHandle {
    pub fn new(
        stdout: OutputReader,
        stderr: OutputReader,
        done: DoneFuture,
        terminate: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self {
            stdout,
            stderr,
            done,
            terminate,
        }
    }

    pub fn terminate(&self) {
        (self.terminate)()
    }

    pub fn terminator(&self) -> Arc<dyn Fn() + Send + Sync> {
        self.terminate.clone()
    }
}

/// Object-safe subprocess provider seam used by `LocalBashExecutor`.
pub trait BashSubprocessProvider: Send + Sync {
    fn spawn(&self, spec: BashSpawnSpec) -> Result<SubprocessHandle, BashError>;
}

#[derive(Debug)]
struct Termination {
    requested: AtomicBool,
    notify: Notify,
}

impl Termination {
    fn new() -> Self {
        Self {
            requested: AtomicBool::new(false),
            notify: Notify::new(),
        }
    }

    fn terminate(&self) {
        if !self.requested.swap(true, Ordering::SeqCst) {
            self.notify.notify_one();
        }
    }
}

fn private_spill_dir() -> PathBuf {
    let directory = std::env::temp_dir().join(format!(
        "dsh-subprocess-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4().simple()
    ));
    if fs::create_dir(&directory).is_ok() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&directory, fs::Permissions::from_mode(0o700));
        }
    }
    directory
}

/// Native local subprocess provider with bounded tail collection, private
/// spill files, process-group SIGTERM/SIGKILL escalation, and post-exit pipe
/// draining.
pub struct LocalSubprocessProvider {
    spill_dir: PathBuf,
}

impl LocalSubprocessProvider {
    pub fn new() -> Self {
        Self {
            spill_dir: private_spill_dir(),
        }
    }

    /// Use an existing spill directory. This is the native equivalent of the
    /// TypeScript runtime's test-only spill-dir injection and is also useful
    /// for embedding applications that own temporary-file placement.
    pub fn with_spill_dir(spill_dir: PathBuf) -> Self {
        Self { spill_dir }
    }

    pub fn spill_dir(&self) -> &PathBuf {
        &self.spill_dir
    }
}

impl Default for LocalSubprocessProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl BashSubprocessProvider for LocalSubprocessProvider {
    fn spawn(&self, spec: BashSpawnSpec) -> Result<SubprocessHandle, BashError> {
        let runtime = tokio::runtime::Handle::try_current().map_err(|error| {
            BashError::new(format!(
                "subprocess requires an active Tokio runtime: {error}"
            ))
        })?;
        if spec.grace.is_zero() || spec.grace.as_secs_f64() * 1000.0 > MAX_TIMER_DELAY_MS {
            return Err(BashError::new(format!(
                "subprocess graceMs must be a positive finite number no greater than {}",
                MAX_TIMER_DELAY_MS as u64
            )));
        }
        if spec.cancellation.cancelled_at().is_some() {
            return Err(BashError::new("aborted before spawn: aborted"));
        }
        let Some(program) = spec.argv.first() else {
            return Err(BashError::new(
                "invalid argv: expected a non-empty program name at argv[0]",
            ));
        };
        if program.is_empty() {
            return Err(BashError::new(
                "invalid argv: expected a non-empty program name at argv[0]",
            ));
        }

        let mut command = Command::new(program);
        command
            .args(&spec.argv[1..])
            .current_dir(&spec.cwd)
            .env_clear()
            .envs(child_env(&spec.env))
            .stdin(if spec.stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command.spawn().map_err(|error| {
            let program = program.to_string_lossy();
            let message = match errno_code(&error) {
                Some(code) => format!("Error: spawn {program} {code}"),
                None => format!("Error: spawn {program}: {error}"),
            };
            BashError::io_with_message(&error, message)
        })?;

        let (stdout, stdout_state) = collected_stream(
            spec.stdout_max_bytes,
            spec.max_spill_bytes,
            "stdout",
            self.spill_dir.clone(),
        );
        let (stderr, stderr_state) = collected_stream(
            spec.stderr_max_bytes,
            spec.max_spill_bytes,
            "stderr",
            self.spill_dir.clone(),
        );
        let termination = Arc::new(Termination::new());
        let terminate = {
            let termination = termination.clone();
            Arc::new(move || termination.terminate()) as Arc<dyn Fn() + Send + Sync>
        };
        let stdin = child.stdin.take();
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();
        let supervise = supervise(
            child,
            spec,
            termination,
            stdin,
            stdout_pipe,
            stderr_pipe,
            stdout_state,
            stderr_state,
        );
        let supervised = runtime.spawn(supervise);
        let done = Box::pin(async move {
            supervised.await.unwrap_or_else(|error| {
                Err(BashError::new(format!(
                    "subprocess supervision task failed: {error}"
                )))
            })
        }) as DoneFuture;
        Ok(SubprocessHandle {
            stdout,
            stderr,
            done,
            terminate,
        })
    }
}

fn child_env(explicit: &Environment) -> std::collections::BTreeMap<OsString, OsString> {
    merge_child_env(
        scrubbed_parent_env(),
        explicit
            .iter()
            .map(|(key, value)| (OsString::from(key), Some(OsString::from(value)))),
    )
}

async fn write_stdin(mut stdin: tokio::process::ChildStdin, input: Vec<u8>) {
    if stdin.write_all(&input).await.is_ok() {
        let _ = stdin.shutdown().await;
    }
}

async fn read_stream(
    mut pipe: impl tokio::io::AsyncRead + Unpin,
    state: SharedStream,
) -> io::Result<()> {
    let mut chunk = [0_u8; CHUNK_SIZE];
    loop {
        match pipe.read(&mut chunk).await {
            Ok(0) => return Ok(()),
            Ok(count) => push_output(&state, &chunk[..count]),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
}

#[cfg(unix)]
mod posix_signal {
    unsafe extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }

    pub const TERM: i32 = 15;
    pub const KILL: i32 = 9;

    /// Signal the detached process group first and fall back to the direct
    /// child when the group itself is already absent. Delivery races process
    /// exit, so failures are deliberately contained as no-ops.
    pub fn signal_tree(pid: Option<u32>, signal: i32) {
        let Some(pid) = pid else { return };
        let Ok(pid) = i32::try_from(pid) else { return };
        // SAFETY: `kill` is called with a process/group identifier obtained
        // from the spawned child and a constant POSIX signal number. Neither
        // memory nor caller-owned state is aliased; delivery failure is only a
        // process-lifecycle race and is intentionally ignored.
        unsafe {
            if kill(-pid, signal) != 0 {
                let _ = kill(pid, signal);
            }
        }
    }
}

async fn sleep_until(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(deadline) => tokio::time::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

#[allow(clippy::too_many_arguments)]
async fn supervise(
    mut child: Child,
    spec: BashSpawnSpec,
    termination: Arc<Termination>,
    stdin: Option<tokio::process::ChildStdin>,
    stdout_pipe: Option<tokio::process::ChildStdout>,
    stderr_pipe: Option<tokio::process::ChildStderr>,
    stdout_state: SharedStream,
    stderr_state: SharedStream,
) -> Result<SubprocessOutcome, BashError> {
    if let (Some(stdin), Some(input)) = (stdin, spec.stdin.clone()) {
        tokio::spawn(write_stdin(stdin, input));
    }

    let mut readers = JoinSet::new();
    if let Some(pipe) = stdout_pipe {
        readers.spawn(read_stream(pipe, stdout_state.clone()));
    }
    if let Some(pipe) = stderr_pipe {
        readers.spawn(read_stream(pipe, stderr_state.clone()));
    }

    let pid = child.id();
    let mut termination_started = false;
    let mut kill_sent = false;
    let mut escalation_at = None::<tokio::time::Instant>;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|error| BashError::io(&error))? {
            break status;
        }
        tokio::select! {
            _ = spec.cancellation.cancelled(), if !termination_started => {
                termination_started = true;
                escalation_at = Some(tokio::time::Instant::now() + spec.grace);
                terminate_tree(&mut child, pid, false);
            }
            _ = termination.notify.notified(), if !termination_started => {
                termination_started = true;
                escalation_at = Some(tokio::time::Instant::now() + spec.grace);
                terminate_tree(&mut child, pid, false);
            }
            _ = sleep_until(escalation_at), if termination_started && !kill_sent => {
                kill_sent = true;
                terminate_tree(&mut child, pid, true);
            }
            _ = tokio::time::sleep(WAIT_TICK) => {}
        }
    };

    // Direct-child exit does not cancel escalation against range survivors:
    // a child that exits after SIGTERM can leave detached descendants in the
    // process group, and the configured grace still ends in SIGKILL for them.
    if termination_started
        && !kill_sent
        && let Some(deadline) = escalation_at
    {
        tokio::spawn(async move {
            tokio::time::sleep_until(deadline).await;
            terminate_detached_tree(pid, true);
        });
    }

    let mut drain_expired = false;
    let drain_deadline = tokio::time::Instant::now() + spec.grace;
    while !readers.is_empty() {
        if tokio::time::timeout_at(drain_deadline, readers.join_next())
            .await
            .is_err()
        {
            drain_expired = true;
            readers.abort_all();
            while readers.join_next().await.is_some() {}
            break;
        }
    }
    seal_output(&stdout_state);
    seal_output(&stderr_state);

    let mut outcome = SubprocessOutcome {
        exit_code: status.code(),
        signal: None,
        drain_expired,
    };
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        outcome.signal = status.signal();
    }
    Ok(outcome)
}

fn terminate_detached_tree(pid: Option<u32>, force: bool) {
    #[cfg(unix)]
    posix_signal::signal_tree(
        pid,
        if force {
            posix_signal::KILL
        } else {
            posix_signal::TERM
        },
    );
    #[cfg(not(unix))]
    {
        let _ = (pid, force);
    }
}

fn terminate_tree(child: &mut Child, pid: Option<u32>, force: bool) {
    #[cfg(unix)]
    {
        let _ = child;
        terminate_detached_tree(pid, force);
    }
    #[cfg(not(unix))]
    {
        let _ = force;
        let _ = pid;
        let _ = child.start_kill();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn spec(command: &str) -> BashSpawnSpec {
        BashSpawnSpec {
            argv: vec!["bash".into(), "-c".into(), command.into()],
            cwd: std::env::current_dir().unwrap(),
            stdin: None,
            stdout_max_bytes: 64_000.0,
            stderr_max_bytes: 64_000.0,
            max_spill_bytes: 64.0 * 1024.0 * 1024.0,
            grace: Duration::from_millis(100),
            cancellation: CancellationToken::default(),
            env: BTreeMap::new(),
        }
    }

    #[tokio::test]
    async fn local_provider_collects_stdout_stderr_and_stdin() {
        let provider = LocalSubprocessProvider::default();
        let mut spec = spec("cat; printf err >&2");
        spec.stdin = Some(b"input".to_vec());
        let handle = provider.spawn(spec).unwrap();
        let outcome = handle.done.await.unwrap();
        assert_eq!(outcome.exit_code, Some(0));
        assert_eq!(handle.stdout.read_from(0).text, "input");
        assert_eq!(handle.stderr.read_from(0).text, "err");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn terminate_uses_term_before_kill_escalation() {
        let provider = LocalSubprocessProvider::default();
        let handle = provider.spawn(spec("sleep 30")).unwrap();
        handle.terminate();
        let outcome = handle.done.await.unwrap();
        assert_eq!(outcome.signal, Some(15));
    }
}
