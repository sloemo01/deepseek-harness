//! Bounded execution of one CLI executable through a subprocess runtime, with
//! subprocess lifetime ownership.

use std::ffi::OsString;
use std::fmt;
use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::Mutex as StdMutex;
use std::time::Duration;

use dsh_prelude::futures::FutureExt;
use dsh_prelude::tokio::io::{AsyncRead, AsyncReadExt};
use dsh_prelude::tokio::process::{Child, Command as TokioCommand};
use dsh_prelude::tokio::sync::{Notify, watch};

use super::types::{CliCancellationReason, CliCancellationToken};

pub const STDERR_TAIL_BYTES: usize = 4096;
pub const MAX_OUTPUT_BYTES: usize = 1_048_576;
pub const AUTHORIZATION_TIMEOUT_MS: f64 = 600_000.0;
pub const TERMINATE_GRACE_MS: u64 = 2_000;
pub const DRAIN_AFTER_EXIT_MS: u64 = 2_000;
pub const TIMEOUT_CODE: &str = "CLI_ACCOUNT_TIMEOUT";

/// Error produced while resolving, running, observing, or stopping one CLI command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliCommandError {
    message: String,
}

impl CliCommandError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }

    pub fn cancellation(reason: &CliCancellationReason) -> Self {
        Self::new(reason.message.clone())
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for CliCommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CliCommandError {}

impl From<io::Error> for CliCommandError {
    fn from(error: io::Error) -> Self {
        Self::new(error.to_string())
    }
}

/// The program a plugin runs and its deadline for commands that do not wait for the user.
#[derive(Debug, Clone, PartialEq)]
pub struct CliCommandExecutorOptions {
    /// Name the CLI's guides run it by, used in diagnostics.
    pub program: String,
    /// Absolute path of the executable.
    pub executable: String,
    /// Deadline in milliseconds, including executable lookup.
    pub command_timeout_ms: f64,
}

/// One command that ran to exit; a nonzero exit is the caller's to interpret.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliCommandResult {
    pub exit_code: Option<i32>,
    /// At most 1 MiB of stdout, in UTF-8 bytes.
    pub stdout: String,
    /// The last 4 KiB of stderr, in UTF-8 bytes, cut at a character boundary.
    pub stderr: String,
}

/// Output stream observed by `on_line`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CliOutputStream {
    Stdout,
    Stderr,
}

impl CliOutputStream {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Stdout => "stdout",
            Self::Stderr => "stderr",
        }
    }
}

/// Receives each output line, without its terminator, as the command writes it.
/// Returning an error is the Rust equivalent of the oracle's throwing observer.
pub type CliLineObserver = Arc<dyn Fn(CliOutputStream, &str) -> Result<(), String> + Send + Sync>;

/// How long one command may run and who observes its output.
#[derive(Clone, Default)]
pub struct CliRunOptions {
    /// Whether the command waits for the user in a browser; it then gets a fixed
    /// 10-minute deadline instead of the command deadline.
    pub awaits_user: bool,
    /// Line observer. Lines longer than their stream's byte limit are skipped whole.
    pub on_line: Option<CliLineObserver>,
}

impl fmt::Debug for CliRunOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CliRunOptions")
            .field("awaits_user", &self.awaits_user)
            .field("on_line", &self.on_line.as_ref().map(|_| "<observer>"))
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamText {
    pub text: String,
    pub overflowed: bool,
}

/// Incremental line splitting over decoded text whose buffer never holds more
/// than `max_bytes` UTF-8 bytes.
pub struct LineSplitter<F>
where
    F: FnMut(&str) -> Result<(), String>,
{
    max_bytes: usize,
    emit: F,
    line: String,
    bytes: usize,
    skipping: bool,
    after_carriage_return: bool,
}

impl<F> LineSplitter<F>
where
    F: FnMut(&str) -> Result<(), String>,
{
    fn append(&mut self, piece: &str) {
        if self.skipping {
            return;
        }
        self.bytes += piece.len();
        if self.bytes > self.max_bytes {
            self.skipping = true;
            self.line.clear();
        } else {
            self.line.push_str(piece);
        }
    }

    fn finish(&mut self) -> Result<(), String> {
        if !self.skipping {
            (self.emit)(&self.line.clone())?;
        }
        self.line.clear();
        self.bytes = 0;
        self.skipping = false;
        Ok(())
    }

    /// Push one decoded chunk. `\n`, `\r\n`, and a lone `\r` each end a line;
    /// the `\n` completing a `\r\n` pair split across chunks ends no second line.
    pub fn push(&mut self, text: &str) -> Result<(), String> {
        let bytes = text.as_bytes();
        let mut start = 0;
        let mut index = 0;
        while index < bytes.len() {
            let (delimiter_start, delimiter_len) = match bytes[index] {
                b'\r' if index + 1 < bytes.len() && bytes[index + 1] == b'\n' => (index, 2),
                b'\r' | b'\n' => (index, 1),
                _ => {
                    index += 1;
                    continue;
                }
            };
            if self.after_carriage_return
                && delimiter_start == 0
                && delimiter_len == 1
                && bytes[delimiter_start] == b'\n'
            {
                start = 1;
                index = 1;
                continue;
            }
            self.append(&text[start..delimiter_start]);
            self.finish()?;
            start = delimiter_start + delimiter_len;
            index = start;
        }
        self.after_carriage_return = text.ends_with('\r');
        self.append(&text[start..]);
        Ok(())
    }

    /// Emit the unterminated rest at end of stream.
    pub fn end(&mut self) -> Result<(), String> {
        if !self.line.is_empty() {
            (self.emit)(&self.line.clone())?;
        }
        Ok(())
    }
}

/// Split text into lines as Node's readline does and skip a line longer than
/// `max_bytes` UTF-8 bytes whole, so a truncated link or JSON line never reaches
/// the observer.
pub fn split_lines<F>(max_bytes: usize, emit: F) -> LineSplitter<F>
where
    F: FnMut(&str) -> Result<(), String>,
{
    LineSplitter {
        max_bytes,
        emit,
        line: String::new(),
        bytes: 0,
        skipping: false,
        after_carriage_return: false,
    }
}

/// The longest suffix of `text` that fits in `max_bytes` UTF-8 bytes, cut at a
/// character boundary.
pub fn utf8_tail(text: &str, max_bytes: usize) -> String {
    let bytes = text.as_bytes();
    if bytes.len() <= max_bytes {
        return text.to_string();
    }
    let mut start = bytes.len() - max_bytes;
    while start < bytes.len() && (bytes[start] & 0xc0) == 0x80 {
        start += 1;
    }
    String::from_utf8(bytes[start..].to_vec()).expect("suffix starts at a UTF-8 boundary")
}

fn decode_utf8_incremental(pending: &mut Vec<u8>, chunk: &[u8], end_of_stream: bool) -> String {
    pending.extend_from_slice(chunk);
    let mut decoded = String::new();
    loop {
        match std::str::from_utf8(pending) {
            Ok(valid) => {
                decoded.push_str(valid);
                pending.clear();
                break;
            }
            Err(error) => {
                let valid_up_to = error.valid_up_to();
                if valid_up_to > 0 {
                    decoded.push_str(
                        std::str::from_utf8(&pending[..valid_up_to])
                            .expect("valid prefix reported by UTF-8 validation"),
                    );
                }
                if let Some(invalid_len) = error.error_len() {
                    decoded.push('\u{fffd}');
                    pending.drain(..valid_up_to + invalid_len);
                    continue;
                }
                if end_of_stream {
                    decoded.push('\u{fffd}');
                    pending.clear();
                } else {
                    pending.drain(..valid_up_to);
                }
                break;
            }
        }
    }
    decoded
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StreamKeep {
    Head,
    Tail,
}

/// Drain one pipe until it ends or `cut` aborts, report its lines when observed,
/// and keep the head or tail up to `max_bytes`, counted in UTF-8 bytes.
pub async fn read_stream(
    stream: Option<Box<dyn AsyncRead + Unpin + Send>>,
    name: CliOutputStream,
    max_bytes: usize,
    keep: &'static str,
    on_line: Option<CliLineObserver>,
    cut: CliCancellationToken,
) -> Result<StreamText, CliCommandError> {
    let keep = match keep {
        "head" => StreamKeep::Head,
        "tail" => StreamKeep::Tail,
        other => {
            return Err(CliCommandError::new(format!(
                "invalid stream retention mode {other}"
            )));
        }
    };
    let mut result = StreamText {
        text: String::new(),
        overflowed: false,
    };
    let Some(mut stream) = stream else {
        return Ok(result);
    };
    let observer = on_line.map(|observer| split_lines(max_bytes, move |line| observer(name, line)));
    let mut lines = observer;
    let mut head_bytes = 0usize;
    let mut pending = Vec::new();
    let mut bytes = [0u8; 8192];
    loop {
        let read = tokio_select_cancelable(stream.read(&mut bytes), &cut).await;
        let count = match read {
            Some(Ok(count)) => count,
            Some(Err(error)) => {
                if cut.is_cancelled() {
                    0
                } else {
                    return Err(error.into());
                }
            }
            None => 0,
        };
        if count == 0 {
            break;
        }
        let text = decode_utf8_incremental(&mut pending, &bytes[..count], false);
        if let Some(lines) = lines.as_mut() {
            lines.push(&text).map_err(CliCommandError::new)?;
        }
        if keep == StreamKeep::Tail {
            result.text = utf8_tail(&(result.text.clone() + &text), max_bytes);
        } else if !result.overflowed {
            head_bytes += text.len();
            if head_bytes > max_bytes {
                result.overflowed = true;
            } else {
                result.text.push_str(&text);
            }
        }
    }
    let rest = decode_utf8_incremental(&mut pending, &[], true);
    if !rest.is_empty() {
        if let Some(lines) = lines.as_mut() {
            lines.push(&rest).map_err(CliCommandError::new)?;
        }
        if keep == StreamKeep::Tail {
            result.text = utf8_tail(&(result.text.clone() + &rest), max_bytes);
        } else if !result.overflowed {
            head_bytes += rest.len();
            if head_bytes > max_bytes {
                result.overflowed = true;
            } else {
                result.text.push_str(&rest);
            }
        }
    }
    if let Some(lines) = lines.as_mut() {
        lines.end().map_err(CliCommandError::new)?;
    }
    Ok(result)
}

async fn tokio_select_cancelable<F, T>(future: F, cut: &CliCancellationToken) -> Option<T>
where
    F: Future<Output = T>,
{
    dsh_prelude::tokio::select! {
        value = future => Some(value),
        _ = cut.cancelled() => None,
    }
}

/// Exit state of one child process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliProcessExit {
    pub exit_code: Option<i32>,
    /// Native signal number on Unix. Windows process termination has no signal.
    pub signal: Option<i32>,
}

/// Fully specified ordinary process spawn request used by this package.
#[derive(Debug, Clone)]
pub struct CliSpawnSpec {
    pub argv: Vec<OsString>,
    pub cwd: PathBuf,
    pub grace_ms: u64,
    pub cancellation: CliCancellationToken,
}

pub type BoxCliFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;
pub type CliPipe = Box<dyn AsyncRead + Unpin + Send>;

/// Narrow process-handle facade consumed by the executor. The subprocess lane owns
/// the production implementation; this package depends only on these operations.
pub trait CliProcess: Send {
    fn take_stdout(&mut self) -> Option<CliPipe>;
    fn take_stderr(&mut self) -> Option<CliPipe>;
    /// Request termination using the spawn spec's grace policy.
    fn terminate(&self);
    /// The process outcome once it exits.
    fn outcome(&self) -> BoxCliFuture<Result<CliProcessExit, CliCommandError>>;
    /// Wait for process exit after termination has been requested.
    fn wait_for_exit(&self) -> BoxCliFuture<Result<CliProcessExit, CliCommandError>>;
}

/// Narrow subprocess-runtime facade consumed by the executor.
pub trait CliSubprocessRuntime: Send + Sync {
    fn resolve_executable<'a>(
        &'a self,
        command: &'a str,
        cancellation: &'a CliCancellationToken,
    ) -> Pin<Box<dyn Future<Output = Result<String, CliCommandError>> + Send + 'a>>;

    fn spawn(&self, spec: CliSpawnSpec) -> Result<Box<dyn CliProcess>, CliCommandError>;
}

fn is_executable_file(path: &Path) -> io::Result<bool> {
    let metadata = std::fs::metadata(path)?;
    if !metadata.is_file() {
        return Ok(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // `access(X_OK)` is user-specific. Mode bits are the closest portable metadata
        // check in Rust; the final spawn still fails loud when execution is denied.
        Ok(metadata.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        Ok(true)
    }
}

fn environment_value(name: &str) -> Option<String> {
    if cfg!(windows) {
        let upper = name.to_ascii_uppercase();
        std::env::vars()
            .find(|(key, _)| key.to_ascii_uppercase() == upper)
            .map(|(_, value)| value)
    } else {
        std::env::var(name).ok()
    }
}

fn executable_candidates(command: &str) -> Vec<PathBuf> {
    let path = environment_value("PATH").unwrap_or_default();
    let delimiter = if cfg!(windows) { ';' } else { ':' };
    let extensions: Vec<String> = if cfg!(windows) && Path::new(command).extension().is_none() {
        environment_value("PATHEXT")
            .unwrap_or_else(|| ".COM;.EXE;.BAT;.CMD".to_string())
            .split(';')
            .map(str::to_string)
            .collect()
    } else {
        vec![String::new()]
    };
    path.split(delimiter)
        .flat_map(|directory| {
            extensions.iter().map(move |extension| {
                std::env::current_dir()
                    .unwrap_or_else(|_| PathBuf::from("."))
                    .join(directory)
                    .join(format!("{command}{extension}"))
            })
        })
        .collect()
}

fn terminate_child(child: &mut Child) {
    #[cfg(unix)]
    if let Some(group) = child
        .id()
        .and_then(|id| rustix::process::Pid::from_raw(id as i32))
    {
        match rustix::process::kill_process_group(group, rustix::process::Signal::TERM) {
            Ok(()) | Err(rustix::io::Errno::SRCH) => return,
            Err(_) => {}
        }
    }
    let _ = child.start_kill();
}

fn kill_child_tree(child: &mut Child) {
    #[cfg(unix)]
    if let Some(group) = child
        .id()
        .and_then(|id| rustix::process::Pid::from_raw(id as i32))
    {
        match rustix::process::kill_process_group(group, rustix::process::Signal::KILL) {
            Ok(()) | Err(rustix::io::Errno::SRCH) => return,
            Err(_) => {}
        }
    }
    let _ = child.start_kill();
}

async fn supervise_child(
    mut child: Child,
    cancellation: CliCancellationToken,
    termination: CliCancellationToken,
    grace: Duration,
    sender: watch::Sender<Option<Result<CliProcessExit, CliCommandError>>>,
) {
    let status = dsh_prelude::tokio::select! {
        status = child.wait() => status,
        _ = async {
            dsh_prelude::tokio::select! {
                _ = cancellation.cancelled() => {},
                _ = termination.cancelled() => {},
            }
        } => {
            terminate_child(&mut child);
            match dsh_prelude::tokio::time::timeout(grace, child.wait()).await {
                Ok(status) => status,
                Err(_) => {
                    kill_child_tree(&mut child);
                    child.wait().await
                }
            }
        }
    };
    let exit = status.map(|status| {
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            CliProcessExit {
                exit_code: status.code(),
                signal: status.signal(),
            }
        }
        #[cfg(not(unix))]
        {
            CliProcessExit {
                exit_code: status.code(),
                signal: None,
            }
        }
    });
    let _ = sender.send(Some(exit.map_err(CliCommandError::from)));
}

struct LocalCliProcess {
    stdout: Option<CliPipe>,
    stderr: Option<CliPipe>,
    termination: CliCancellationToken,
    outcomes: watch::Receiver<Option<Result<CliProcessExit, CliCommandError>>>,
}

impl LocalCliProcess {
    fn wait_outcome(&self) -> BoxCliFuture<Result<CliProcessExit, CliCommandError>> {
        let mut receiver = self.outcomes.clone();
        Box::pin(async move {
            match receiver.wait_for(Option::is_some).await {
                Ok(reference) => reference.clone().expect("wait_for observed an exit"),
                Err(_) => Err(CliCommandError::new("subprocess outcome waiter closed")),
            }
        })
    }
}

impl CliProcess for LocalCliProcess {
    fn take_stdout(&mut self) -> Option<CliPipe> {
        self.stdout.take()
    }

    fn take_stderr(&mut self) -> Option<CliPipe> {
        self.stderr.take()
    }

    fn terminate(&self) {
        self.termination.cancel_message("subprocess terminated");
    }

    fn outcome(&self) -> BoxCliFuture<Result<CliProcessExit, CliCommandError>> {
        self.wait_outcome()
    }

    fn wait_for_exit(&self) -> BoxCliFuture<Result<CliProcessExit, CliCommandError>> {
        self.wait_outcome()
    }
}

/// Unconfined local implementation of the narrow subprocess facade. Integration
/// should normally inject the workspace subprocess runtime instead; this
/// implementation keeps the package executable and testable before that adapter lands.
pub struct LocalCliSubprocessRuntime;

impl CliSubprocessRuntime for LocalCliSubprocessRuntime {
    fn resolve_executable<'a>(
        &'a self,
        command: &'a str,
        cancellation: &'a CliCancellationToken,
    ) -> Pin<Box<dyn Future<Output = Result<String, CliCommandError>> + Send + 'a>> {
        Box::pin(async move {
            if command.is_empty() {
                return Err(CliCommandError::new(
                    "subprocess-local: executable must be non-empty",
                ));
            }
            cancellation
                .throw_if_aborted()
                .map_err(|reason| CliCommandError::cancellation(&reason))?;
            let path = Path::new(command);
            let absolute = path.is_absolute();
            if !absolute && (command.contains('/') || (cfg!(windows) && command.contains('\\'))) {
                return Err(CliCommandError::new(format!(
                    "subprocess-local: command {} is a relative path; use an absolute path or a bare PATH name",
                    serde_json::to_string(command).unwrap_or_else(|_| command.to_string())
                )));
            }
            let candidates: Vec<PathBuf> = if absolute {
                vec![path.to_path_buf()]
            } else {
                executable_candidates(command)
            };
            for candidate in candidates {
                cancellation
                    .throw_if_aborted()
                    .map_err(|reason| CliCommandError::cancellation(&reason))?;
                if is_executable_file(&candidate).unwrap_or(false) {
                    return Ok(candidate.to_string_lossy().into_owned());
                }
            }
            cancellation
                .throw_if_aborted()
                .map_err(|reason| CliCommandError::cancellation(&reason))?;
            let quoted = serde_json::to_string(command).unwrap_or_else(|_| command.to_string());
            Err(CliCommandError::new(if absolute {
                format!("subprocess-local: command {quoted} is not an executable file")
            } else {
                format!("subprocess-local: command {quoted} was not found on PATH")
            }))
        })
    }

    fn spawn(&self, spec: CliSpawnSpec) -> Result<Box<dyn CliProcess>, CliCommandError> {
        spec.cancellation
            .throw_if_aborted()
            .map_err(|reason| CliCommandError::cancellation(&reason))?;
        let Some(program) = spec.argv.first() else {
            return Err(CliCommandError::new(
                "subprocess spawn argv must be non-empty",
            ));
        };
        let mut command = TokioCommand::new(program);
        command
            .args(&spec.argv[1..])
            .current_dir(&spec.cwd)
            .env_clear()
            .envs(dsh_subprocess_subprocess::units::u111c::scrubbed_parent_env())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        command.process_group(0);
        let mut child = command.spawn().map_err(CliCommandError::from)?;
        let stdout = child.stdout.take().map(|pipe| Box::new(pipe) as CliPipe);
        let stderr = child.stderr.take().map(|pipe| Box::new(pipe) as CliPipe);
        let termination = CliCancellationToken::new();
        let (sender, receiver) = watch::channel(None);
        dsh_prelude::tokio::spawn(supervise_child(
            child,
            spec.cancellation,
            termination.clone(),
            Duration::from_millis(spec.grace_ms),
            sender,
        ));
        Ok(Box::new(LocalCliProcess {
            stdout,
            stderr,
            termination,
            outcomes: receiver,
        }))
    }
}

fn home_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(profile) = std::env::var_os("USERPROFILE") {
            return PathBuf::from(profile);
        }
    }
    #[cfg(not(windows))]
    {
        if let Some(home) = std::env::var_os("HOME") {
            return PathBuf::from(home);
        }
    }
    PathBuf::from(if cfg!(windows) { "C:\\" } else { "/" })
}

type OutputPair = Result<(StreamText, StreamText), CliCommandError>;

#[derive(Default)]
struct OutputState {
    stdout: Option<Result<StreamText, CliCommandError>>,
    stderr: Option<Result<StreamText, CliCommandError>>,
    first_error: Option<CliCommandError>,
}

impl OutputState {
    fn pair(&self) -> Option<OutputPair> {
        if let Some(error) = &self.first_error {
            return Some(Err(error.clone()));
        }
        let (Some(stdout), Some(stderr)) = (self.stdout.as_ref(), self.stderr.as_ref()) else {
            return None;
        };
        let (Ok(stdout), Ok(stderr)) = (stdout, stderr) else {
            return None;
        };
        Some(Ok((stdout.clone(), stderr.clone())))
    }

    fn complete_pair(&self) -> Option<OutputPair> {
        if self.stdout.is_none() || self.stderr.is_none() {
            return None;
        }
        self.pair()
    }
}

struct OutputWaiter {
    state: Arc<StdMutex<OutputState>>,
    notify: Arc<Notify>,
}

impl OutputWaiter {
    fn spawn(
        stdout: Option<CliPipe>,
        stderr: Option<CliPipe>,
        on_line: Option<CliLineObserver>,
        cut: CliCancellationToken,
    ) -> Self {
        let state = Arc::new(StdMutex::new(OutputState::default()));
        let notify = Arc::new(Notify::new());
        for (pipe, name, max_bytes, keep, observer) in [
            (
                stdout,
                CliOutputStream::Stdout,
                MAX_OUTPUT_BYTES,
                "head",
                on_line.clone(),
            ),
            (
                stderr,
                CliOutputStream::Stderr,
                STDERR_TAIL_BYTES,
                "tail",
                on_line,
            ),
        ] {
            let state_writer = Arc::clone(&state);
            let notify_writer = Arc::clone(&notify);
            let cut = cut.clone();
            dsh_prelude::tokio::spawn(async move {
                let result = read_stream(pipe, name, max_bytes, keep, observer, cut).await;
                if let Ok(mut state) = state_writer.lock() {
                    if let Err(error) = &result {
                        if state.first_error.is_none() {
                            state.first_error = Some(error.clone());
                        }
                    }
                    match name {
                        CliOutputStream::Stdout => state.stdout = Some(result),
                        CliOutputStream::Stderr => state.stderr = Some(result),
                    }
                }
                notify_writer.notify_waiters();
            });
        }
        Self { state, notify }
    }

    /// Wait as `Promise.all` does: resolve when both readers finish, but reject
    /// as soon as either reader fails while the other keeps running.
    async fn wait(&self) -> OutputPair {
        loop {
            if let Some(result) = self.state.lock().ok().and_then(|state| state.pair()) {
                return result;
            }
            self.notify.notified().await;
        }
    }

    /// Wait for both reader tasks during cleanup, matching the oracle's
    /// `Promise.allSettled(readers)` before the command settles.
    async fn wait_all(&self) -> OutputPair {
        loop {
            if let Some(result) = self
                .state
                .lock()
                .ok()
                .and_then(|state| state.complete_pair())
            {
                return result;
            }
            self.notify.notified().await;
        }
    }

    fn is_ready(&self) -> bool {
        self.state
            .lock()
            .ok()
            .is_some_and(|state| state.pair().is_some())
    }
}

#[derive(Debug)]
struct ExecutorShared {
    lifetime: CliCancellationToken,
    running: watch::Sender<usize>,
    /// Serializes lifetime cancellation with admission so disposal cannot miss
    /// a command admitted just as it begins.
    admission: StdMutex<()>,
    count_lock: StdMutex<()>,
}

/// Runs one plugin's CLI program and owns each command until its process exits.
pub struct CliCommandExecutor {
    subprocess: Arc<dyn CliSubprocessRuntime>,
    options: CliCommandExecutorOptions,
    shared: Arc<ExecutorShared>,
}

impl CliCommandExecutor {
    pub fn new(
        subprocess: Arc<dyn CliSubprocessRuntime>,
        options: CliCommandExecutorOptions,
    ) -> Self {
        let (running, _) = watch::channel(0usize);
        Self {
            subprocess,
            options,
            shared: Arc::new(ExecutorShared {
                lifetime: CliCancellationToken::new(),
                running,
                admission: StdMutex::new(()),
                count_lock: StdMutex::new(()),
            }),
        }
    }

    pub fn local(options: CliCommandExecutorOptions) -> Self {
        Self::new(Arc::new(LocalCliSubprocessRuntime), options)
    }

    fn change_running(&self, delta: isize) {
        let _count = self
            .shared
            .count_lock
            .lock()
            .expect("executor running count poisoned");
        let current = *self.shared.running.borrow();
        let next = if delta < 0 {
            current.saturating_sub((-delta) as usize)
        } else {
            current + delta as usize
        };
        let _ = self.shared.running.send(next);
    }

    /// Run one command to process exit and return its output whatever the exit code.
    pub async fn run(
        &self,
        args: &[String],
        signal: CliCancellationToken,
        options: CliRunOptions,
    ) -> Result<CliCommandResult, CliCommandError> {
        {
            let _admission = self
                .shared
                .admission
                .lock()
                .expect("executor admission poisoned");
            self.shared
                .lifetime
                .throw_if_aborted()
                .map_err(|reason| CliCommandError::cancellation(&reason))?;
            self.change_running(1);
        }
        let result = self.execute(args, signal, options).await;
        self.change_running(-1);
        result
    }

    /// Abort owned commands, wait for their processes to exit, and refuse later commands.
    pub async fn dispose(&self) {
        {
            let _admission = self
                .shared
                .admission
                .lock()
                .expect("executor admission poisoned");
            self.shared
                .lifetime
                .cancel_message(format!("{}: plugin disposed", self.options.program));
        }
        let mut receiver = self.shared.running.subscribe();
        let _ = receiver.wait_for(|running| *running == 0).await;
    }

    /// Name a command for diagnostics: the program and its arguments joined by spaces.
    pub fn command_line(&self, args: &[String]) -> String {
        std::iter::once(self.options.program.clone())
            .chain(args.iter().cloned())
            .collect::<Vec<_>>()
            .join(" ")
    }

    async fn execute(
        &self,
        args: &[String],
        upstream: CliCancellationToken,
        options: CliRunOptions,
    ) -> Result<CliCommandResult, CliCommandError> {
        let timeout_ms = if options.awaits_user {
            AUTHORIZATION_TIMEOUT_MS
        } else {
            self.options.command_timeout_ms
        };
        let limit = CliCancellationToken::any([upstream, self.shared.lifetime.clone()]);
        let timeout_token = limit.clone();
        let timer = dsh_prelude::tokio::spawn(async move {
            dsh_prelude::tokio::time::sleep(Duration::from_secs_f64(timeout_ms / 1000.0)).await;
            timeout_token.cancel(CliCancellationReason::timeout(TIMEOUT_CODE, timeout_ms));
        });
        let result = self.collect(args, limit.clone(), options.on_line).await;
        timer.abort();
        match result {
            Err(error) => {
                if limit
                    .reason()
                    .is_some_and(|reason| reason.is_timeout(TIMEOUT_CODE))
                {
                    Err(CliCommandError::new(format!(
                        "{} timed out after {timeout_ms}ms",
                        self.command_line(args)
                    )))
                } else {
                    Err(error)
                }
            }
            success => success,
        }
    }

    async fn collect(
        &self,
        args: &[String],
        signal: CliCancellationToken,
        on_line: Option<CliLineObserver>,
    ) -> Result<CliCommandResult, CliCommandError> {
        let resolution = self
            .subprocess
            .resolve_executable(&self.options.executable, &signal);
        let executable = dsh_prelude::tokio::select! {
            resolved = resolution => resolved?,
            _ = signal.cancelled() => {
                return Err(CliCommandError::cancellation(&signal.reason().unwrap_or_else(|| CliCancellationReason::message("operation cancelled"))));
            }
        };
        signal
            .throw_if_aborted()
            .map_err(|reason| CliCommandError::cancellation(&reason))?;
        let argv = std::iter::once(OsString::from(executable))
            .chain(args.iter().map(OsString::from))
            .collect::<Vec<_>>();
        let mut process = self.subprocess.spawn(CliSpawnSpec {
            argv,
            cwd: home_dir(),
            grace_ms: TERMINATE_GRACE_MS,
            cancellation: signal.clone(),
        })?;
        let cut = CliCancellationToken::new();
        let output = OutputWaiter::spawn(
            process.take_stdout(),
            process.take_stderr(),
            on_line,
            cut.clone(),
        );

        let first_outcome = process.outcome();
        let mut first_outcome = first_outcome.boxed();
        let (outcome, preempted_error) = dsh_prelude::tokio::select! {
            biased;
            outcome = &mut first_outcome => match outcome {
                Ok(outcome) => (Some(outcome), None),
                Err(error) => (None, Some(error)),
            },
            _ = wait_for_output(&output) => {
                // A reader failure, such as an observer failure, wins this race and
                // stops waiting for the exit. Successful output completion only means
                // the pipes closed; the process outcome is still required.
                match output.wait().await {
                    Err(error) => (None, Some(error)),
                    Ok(_) => match process.outcome().await {
                        Ok(outcome) => (Some(outcome), None),
                        Err(error) => (None, Some(error)),
                    },
                }
            }
        };

        let result = if let Some(error) = preempted_error {
            Err(error)
        } else {
            let outcome = outcome.expect("the process race either exits or fails");
            let drain_cut = cut.clone();
            let drain = dsh_prelude::tokio::spawn(async move {
                dsh_prelude::tokio::time::sleep(Duration::from_millis(DRAIN_AFTER_EXIT_MS)).await;
                drain_cut.cancel_message("output drain elapsed");
            });
            let output_result = output.wait().await;
            drain.abort();

            (|| {
                let (out, err) = output_result?;
                signal
                    .throw_if_aborted()
                    .map_err(|reason| CliCommandError::cancellation(&reason))?;
                if let Some(signal_number) = outcome.signal {
                    return Err(CliCommandError::new(format!(
                        "{} exited with {}",
                        self.command_line(args),
                        signal_name(signal_number)
                    )));
                }
                if out.overflowed {
                    return Err(CliCommandError::new(format!(
                        "{} output exceeded {MAX_OUTPUT_BYTES} bytes",
                        self.command_line(args)
                    )));
                }
                Ok(CliCommandResult {
                    exit_code: outcome.exit_code,
                    stdout: out.text,
                    stderr: err.text,
                })
            })()
        };

        process.terminate();
        cut.cancel_message("output readers stopped");
        let _ = output.wait_all().await;
        let _ = process.wait_for_exit().await;
        result
    }
}

async fn wait_for_output(output: &OutputWaiter) {
    while !output.is_ready() {
        output.notify.notified().await;
    }
}

fn signal_name(signal: i32) -> String {
    match signal {
        1 => "SIGHUP",
        2 => "SIGINT",
        3 => "SIGQUIT",
        6 => "SIGABRT",
        9 => "SIGKILL",
        11 => "SIGSEGV",
        13 => "SIGPIPE",
        14 => "SIGALRM",
        15 => "SIGTERM",
        _ => return format!("signal {signal}"),
    }
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_tail_cuts_at_character_boundaries() {
        assert_eq!(
            utf8_tail(&"汉".repeat(5000), STDERR_TAIL_BYTES),
            "汉".repeat(1365)
        );
        assert_eq!(
            utf8_tail(&format!("{}x", "😀".repeat(3000)), STDERR_TAIL_BYTES),
            format!("{}x", "😀".repeat(1023))
        );
        assert_eq!(
            utf8_tail(&format!("a{}", "é".repeat(2048)), STDERR_TAIL_BYTES),
            "é".repeat(2048)
        );
    }

    #[test]
    fn line_splitter_handles_lone_carriage_returns_and_split_crlf() {
        let lines = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let writer = std::rc::Rc::clone(&lines);
        let mut splitter = split_lines(4096, move |line| {
            writer.borrow_mut().push(line.to_string());
            Ok(())
        });
        splitter.push("https://example.com/device\r").unwrap();
        assert_eq!(lines.borrow().as_slice(), ["https://example.com/device"]);
        splitter
            .push("\nwaiting 1\rwaiting 2\r\nauthorized")
            .unwrap();
        splitter.end().unwrap();
        assert_eq!(
            lines.borrow().as_slice(),
            [
                "https://example.com/device",
                "waiting 1",
                "waiting 2",
                "authorized"
            ]
        );
    }

    #[test]
    fn line_splitter_skips_lines_longer_than_the_stream_limit() {
        let lines = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let writer = std::rc::Rc::clone(&lines);
        let mut splitter = split_lines(4096, move |line| {
            writer
                .borrow_mut()
                .push((line.len(), line.chars().take(3).collect::<String>()));
            Ok(())
        });
        splitter
            .push(&format!("{}\n{}", "e".repeat(4096), "e".repeat(4097)))
            .unwrap();
        splitter
            .push(&format!(
                "e\nhttps://example.com/device\n{}",
                "汉".repeat(1365)
            ))
            .unwrap();
        splitter.push(&format!("\n{}", "汉".repeat(1366))).unwrap();
        splitter.end().unwrap();
        assert_eq!(
            lines.borrow().as_slice(),
            [
                (4096, "eee".to_string()),
                (26, "htt".to_string()),
                (4095, "汉汉汉".to_string())
            ]
        );
    }

    #[test]
    fn executor_names_command_lines() {
        let executor = CliCommandExecutor::local(CliCommandExecutorOptions {
            program: "fixture-cli".into(),
            executable: "/bin/echo".into(),
            command_timeout_ms: 5_000.0,
        });
        assert_eq!(
            executor.command_line(&["auth".into(), "show".into(), "--status".into()]),
            "fixture-cli auth show --status"
        );
    }

    #[test]
    fn local_executor_returns_output_and_nonzero_exit() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let executor = CliCommandExecutor::local(CliCommandExecutorOptions {
                program: "fixture-cli".into(),
                executable: "/bin/sh".into(),
                command_timeout_ms: 5_000.0,
            });
            let result = executor
                .run(
                    &[
                        "-c".into(),
                        "printf authorized; printf progress >&2; exit 2".into(),
                    ],
                    CliCancellationToken::new(),
                    CliRunOptions::default(),
                )
                .await
                .unwrap();
            assert_eq!(result.exit_code, Some(2));
            assert_eq!(result.stdout, "authorized");
            assert_eq!(result.stderr, "progress");
        });
    }

    #[test]
    fn local_executor_reports_lines_before_settling() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let seen = Arc::new(StdMutex::new(Vec::new()));
            let seen_writer = Arc::clone(&seen);
            let observer: CliLineObserver = Arc::new(move |stream, line| {
                seen_writer
                    .lock()
                    .unwrap()
                    .push(format!("{}:{line}", stream.as_str()));
                Ok(())
            });
            let executor = CliCommandExecutor::local(CliCommandExecutorOptions {
                program: "fixture-cli".into(),
                executable: "/bin/sh".into(),
                command_timeout_ms: 5_000.0,
            });
            executor
                .run(
                    &["-c".into(), "printf 'one\\n'; printf two".into()],
                    CliCancellationToken::new(),
                    CliRunOptions {
                        awaits_user: false,
                        on_line: Some(observer),
                    },
                )
                .await
                .unwrap();
            assert_eq!(
                seen.lock().unwrap().clone(),
                vec!["stdout:one".to_string(), "stdout:two".to_string()]
            );
        });
    }

    fn test_runtime() -> dsh_prelude::tokio::runtime::Runtime {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    fn shell_executor(command_timeout_ms: f64) -> CliCommandExecutor {
        CliCommandExecutor::local(CliCommandExecutorOptions {
            program: "fixture-cli".into(),
            executable: "/bin/sh".into(),
            command_timeout_ms,
        })
    }

    #[test]
    fn local_executor_times_out_with_the_exact_command_line_message() {
        test_runtime().block_on(async {
            let executor = shell_executor(20.0);
            let error = executor
                .run(
                    &["-c".into(), "sleep 30".into()],
                    CliCancellationToken::new(),
                    CliRunOptions::default(),
                )
                .await
                .unwrap_err();
            assert_eq!(
                error.message(),
                "fixture-cli -c sleep 30 timed out after 20ms"
            );
        });
    }

    #[test]
    fn local_executor_keeps_the_caller_cancellation_reason() {
        test_runtime().block_on(async {
            let executor = shell_executor(5_000.0);
            let token = CliCancellationToken::new();
            let canceller = token.clone();
            dsh_prelude::tokio::spawn(async move {
                dsh_prelude::tokio::time::sleep(Duration::from_millis(20)).await;
                canceller.cancel_message("caller left");
            });
            let error = executor
                .run(
                    &["-c".into(), "sleep 30".into()],
                    token,
                    CliRunOptions::default(),
                )
                .await
                .unwrap_err();
            assert_eq!(error.message(), "caller left");
        });
    }

    #[test]
    fn local_executor_rejects_signaled_commands_and_stdout_overflow() {
        test_runtime().block_on(async {
            let executor = shell_executor(5_000.0);
            let error = executor
                .run(
                    &["-c".into(), "kill -KILL $$".into()],
                    CliCancellationToken::new(),
                    CliRunOptions::default(),
                )
                .await
                .unwrap_err();
            assert_eq!(error.message(), "fixture-cli -c kill -KILL $$ exited with SIGKILL");

            let error = executor
                .run(
                    &[
                        "-c".into(),
                        "dd if=/dev/zero bs=1048577 count=1 2>/dev/null | tr '\\0' x".into(),
                    ],
                    CliCancellationToken::new(),
                    CliRunOptions::default(),
                )
                .await
                .unwrap_err();
            assert_eq!(
                error.message(),
                "fixture-cli -c dd if=/dev/zero bs=1048577 count=1 2>/dev/null | tr '\\0' x output exceeded 1048576 bytes"
            );
        });
    }

    #[test]
    fn drains_descendant_held_pipes_for_two_seconds_after_exit() {
        test_runtime().block_on(async {
            let executor = shell_executor(5_000.0);
            let started = std::time::Instant::now();
            let result = executor
                .run(
                    &[
                        "-c".into(),
                        "(sleep 1; printf 'late\\n' >&2; sleep 5) & printf 'done\\n'; exit 0"
                            .into(),
                    ],
                    CliCancellationToken::new(),
                    CliRunOptions::default(),
                )
                .await
                .unwrap();
            assert_eq!(result.stdout, "done\n");
            assert_eq!(result.stderr, "late\n");
            let elapsed = started.elapsed();
            assert!(elapsed >= Duration::from_millis(DRAIN_AFTER_EXIT_MS));
            assert!(elapsed < Duration::from_millis(DRAIN_AFTER_EXIT_MS + 1_500));
        });
    }

    #[test]
    fn observer_failure_finishes_every_line_call_before_settling() {
        test_runtime().block_on(async {
            let events = Arc::new(StdMutex::new(Vec::new()));
            let writer = Arc::clone(&events);
            let observer: CliLineObserver = Arc::new(move |stream, line| {
                if stream == CliOutputStream::Stdout {
                    return Err("unreadable line".to_string());
                }
                writer
                    .lock()
                    .unwrap()
                    .push(format!("{}:{line}", stream.as_str()));
                Ok(())
            });
            let executor = shell_executor(5_000.0);
            let error = executor
                .run(
                    &[
                        "-c".into(),
                        "printf 'progress\\npartial' >&2; sleep 0.05; printf 'unreadable\\n'"
                            .into(),
                    ],
                    CliCancellationToken::new(),
                    CliRunOptions {
                        awaits_user: false,
                        on_line: Some(observer),
                    },
                )
                .await
                .unwrap_err();
            assert_eq!(error.message(), "unreadable line");
            assert_eq!(
                events.lock().unwrap().clone(),
                vec!["stderr:progress".to_string(), "stderr:partial".to_string()]
            );
        });
    }

    #[test]
    fn disposal_aborts_owned_commands_waits_for_them_and_refuses_later_work() {
        test_runtime().block_on(async {
            let executor = shell_executor(5_000.0);
            let sleep_args = ["-c".to_string(), "sleep 30".to_string()];
            let running = executor.run(
                &sleep_args,
                CliCancellationToken::new(),
                CliRunOptions::default(),
            );
            let disposal = executor.dispose();
            let (result, ()) = dsh_prelude::futures::future::join(running, disposal).await;
            assert_eq!(
                result.unwrap_err().message(),
                "fixture-cli: plugin disposed"
            );
            let later = executor
                .run(
                    &["-c".into(), "exit 0".into()],
                    CliCancellationToken::new(),
                    CliRunOptions::default(),
                )
                .await
                .unwrap_err();
            assert_eq!(later.message(), "fixture-cli: plugin disposed");
        });
    }
}
