//! Shared no-shell command runner for host-native OS integrations.

use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;
use dsh_prelude::tokio::io::AsyncReadExt;
use dsh_prelude::tokio::process::Command;
use dsh_prelude::tokio::sync::{Notify, mpsc};

/// Captured UTF-8 output of a successful native command.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandOutput {
    pub stdout: String,
    pub stderr: String,
}

/// Windows startup visibility requested by the caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WindowVisibility {
    Hidden,
    Visible,
}

/// Error code shape carried by Node's `execFile` failure objects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NativeCommandErrorCode {
    /// Process exit status.
    Exit(i32),
    /// Spawn/operating-system error name such as `ENOENT`.
    Errno(String),
    /// AbortSignal cancellation.
    Abort,
}

/// Structured native-command failure, preserving the fields TypeScript attaches
/// to the rejection (`code`, `stdout`, and `stderr`).
#[derive(Debug, Clone)]
pub struct NativeCommandError {
    pub message: String,
    pub code: Option<NativeCommandErrorCode>,
    pub stdout: String,
    pub stderr: String,
}

impl NativeCommandError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            code: None,
            stdout: String::new(),
            stderr: String::new(),
        }
    }

    pub fn cancelled(reason: Option<String>) -> Self {
        let message = reason.unwrap_or_else(|| "This operation was aborted".to_string());
        Self {
            message,
            code: Some(NativeCommandErrorCode::Abort),
            stdout: String::new(),
            stderr: String::new(),
        }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(message)
    }

    /// Rejection produced by the child-process runner itself. Node wraps the
    /// signal reason in an AbortError with this exact user-facing message.
    pub fn aborted_operation() -> Self {
        Self {
            message: "The operation was aborted".to_string(),
            code: Some(NativeCommandErrorCode::Abort),
            stdout: String::new(),
            stderr: String::new(),
        }
    }
}

impl Display for NativeCommandError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for NativeCommandError {}

/// Cancellation token with the AbortSignal lifecycle this package needs.
///
/// The token is cheap to clone. The first abort wins, observers are awakened
/// immediately, and [`NativeCommandSignal::throw_if_aborted`] preserves the
/// caller-supplied reason text when one was supplied.
#[derive(Debug, Clone, Default)]
pub struct NativeCommandSignal {
    inner: Arc<SignalState>,
}

#[derive(Debug, Default)]
struct SignalState {
    aborted: AtomicBool,
    reason: Mutex<Option<String>>,
    notify: Notify,
}

impl NativeCommandSignal {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn abort(&self) {
        self.abort_with_optional_reason(None);
    }

    pub fn abort_with_reason(&self, reason: impl Into<String>) {
        self.abort_with_optional_reason(Some(reason.into()));
    }

    fn abort_with_optional_reason(&self, reason: Option<String>) {
        if self
            .inner
            .aborted
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        if let Ok(mut stored) = self.inner.reason.lock() {
            *stored = reason;
        }
        self.inner.notify.notify_waiters();
    }

    pub fn is_aborted(&self) -> bool {
        self.inner.aborted.load(Ordering::SeqCst)
    }

    pub fn reason(&self) -> Option<String> {
        self.inner
            .reason
            .lock()
            .ok()
            .and_then(|reason| reason.clone())
    }

    pub async fn cancelled(&self) {
        while !self.is_aborted() {
            self.inner.notify.notified().await;
        }
    }

    pub fn throw_if_aborted(&self) -> Result<(), NativeCommandError> {
        if self.is_aborted() {
            Err(NativeCommandError::cancelled(self.reason()))
        } else {
            Ok(())
        }
    }
}

/// Testable command boundary; implementations never invoke a shell.
#[async_trait]
pub trait NativeCommandRunner: Send + Sync {
    async fn run(
        &self,
        command: &str,
        args: &[String],
        signal: &NativeCommandSignal,
        window: WindowVisibility,
    ) -> Result<CommandOutput, NativeCommandError>;
}

/// Tokio-backed production command runner.
pub struct TokioNativeCommandRunner;

fn spawn_errno_name(error: &io::Error) -> &'static str {
    if error.kind() == io::ErrorKind::NotFound {
        return "ENOENT";
    }
    if error.kind() == io::ErrorKind::PermissionDenied {
        return "EACCES";
    }
    match error.raw_os_error() {
        Some(1) => "EPERM",
        Some(2) => "ENOENT",
        Some(3) => "ESRCH",
        Some(4) => "EINTR",
        Some(5) => "EIO",
        Some(6) => "ENXIO",
        Some(7) => "E2BIG",
        Some(8) => "ENOEXEC",
        Some(9) => "EBADF",
        Some(10) => "ECHILD",
        Some(11) => "EAGAIN",
        Some(12) => "ENOMEM",
        Some(13) => "EACCES",
        Some(14) => "EFAULT",
        Some(16) => "EBUSY",
        Some(17) => "EEXIST",
        Some(18) => "EXDEV",
        Some(19) => "ENODEV",
        Some(20) => "ENOTDIR",
        Some(21) => "EISDIR",
        Some(22) => "EINVAL",
        Some(23) => "ENFILE",
        Some(24) => "EMFILE",
        Some(25) => "ENOTTY",
        Some(26) => "ETXTBSY",
        Some(27) => "EFBIG",
        Some(28) => "ENOSPC",
        Some(29) => "ESPIPE",
        Some(30) => "EROFS",
        Some(31) => "EMLINK",
        Some(32) => "EPIPE",
        Some(34) => "ERANGE",
        _ => match error.kind() {
            io::ErrorKind::NotFound => "ENOENT",
            io::ErrorKind::PermissionDenied => "EACCES",
            _ => "EIO",
        },
    }
}

fn spawn_error(command: &str, error: &io::Error) -> NativeCommandError {
    let name = spawn_errno_name(error);
    NativeCommandError {
        message: format!("spawn {command} {name}"),
        code: Some(NativeCommandErrorCode::Errno(name.to_string())),
        stdout: String::new(),
        stderr: String::new(),
    }
}

fn exit_error(
    command: &str,
    args: &[String],
    status: std::process::ExitStatus,
    stdout: String,
    stderr: String,
) -> NativeCommandError {
    let invocation = if args.is_empty() {
        command.to_string()
    } else {
        format!("{} {}", command, args.join(" "))
    };
    let mut message = format!("Command failed: {invocation}");
    if !stderr.is_empty() {
        message.push('\n');
        message.push_str(&stderr);
    }
    NativeCommandError {
        message,
        code: status.code().map(NativeCommandErrorCode::Exit),
        stdout,
        stderr,
    }
}

#[cfg(unix)]
fn terminate_child_like_execfile(child: &dsh_prelude::tokio::process::Child) {
    unsafe extern "C" {
        fn kill(pid: i32, signal: i32) -> i32;
    }
    if let Some(pid) = child.id() {
        const SIGTERM: i32 = 15;
        let _ = unsafe { kill(pid as i32, SIGTERM) };
    }
}

#[cfg(windows)]
fn terminate_child_like_execfile(child: &dsh_prelude::tokio::process::Child) {
    let _ = child.start_kill();
}

const MAX_BUFFER_BYTES: usize = 1024 * 1024;

async fn read_limited_stream(
    mut reader: impl dsh_prelude::tokio::io::AsyncRead + Unpin,
    stream: &'static str,
    overflow: mpsc::Sender<&'static str>,
) -> io::Result<(Vec<u8>, bool)> {
    let mut output = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let read = reader.read(&mut chunk).await?;
        if read == 0 {
            return Ok((output, false));
        }
        output.extend_from_slice(&chunk[..read]);
        if output.len() > MAX_BUFFER_BYTES {
            output.truncate(MAX_BUFFER_BYTES);
            let _ = overflow.try_send(stream);
            return Ok((output, true));
        }
    }
}

async fn join_limited_stream(
    task: dsh_prelude::tokio::task::JoinHandle<io::Result<(Vec<u8>, bool)>>,
) -> io::Result<(Vec<u8>, bool)> {
    task.await.map_err(io::Error::other)?
}

fn max_buffer_error(stream: &str, stdout: String, stderr: String) -> NativeCommandError {
    NativeCommandError {
        message: format!("{stream} maxBuffer length exceeded"),
        code: Some(NativeCommandErrorCode::Errno(
            "ERR_CHILD_PROCESS_STDIO_MAXBUFFER".to_string(),
        )),
        stdout,
        stderr,
    }
}

/// Run a host command with UTF-8 stdio, abort propagation, and explicit GUI
/// visibility. The argv array is passed directly to the operating system.
pub async fn run_native_command(
    command: &str,
    args: &[String],
    signal: &NativeCommandSignal,
    window: WindowVisibility,
) -> Result<CommandOutput, NativeCommandError> {
    signal.throw_if_aborted()?;
    let _visibility_requested = window;
    let mut child_command = Command::new(command);
    child_command
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW. A visible launcher is left to Explorer/default GUI behavior.
        if window == WindowVisibility::Hidden {
            child_command.creation_flags(0x0800_0000);
        }
    }
    let mut child = child_command
        .spawn()
        .map_err(|error| spawn_error(command, &error))?;
    let Some(stdout_pipe) = child.stdout.take() else {
        return Err(NativeCommandError::invalid(
            "native command stdout pipe unavailable",
        ));
    };
    let Some(stderr_pipe) = child.stderr.take() else {
        return Err(NativeCommandError::invalid(
            "native command stderr pipe unavailable",
        ));
    };
    let (overflow_tx, mut overflow_rx) = mpsc::channel(2);
    let _overflow_observer = overflow_tx.clone();
    let stdout_task = dsh_prelude::tokio::spawn(read_limited_stream(
        stdout_pipe,
        "stdout",
        overflow_tx.clone(),
    ));
    let stderr_task =
        dsh_prelude::tokio::spawn(read_limited_stream(stderr_pipe, "stderr", overflow_tx));
    enum WaitOutcome {
        Exited(std::process::ExitStatus),
        Overflow(&'static str),
    }
    let outcome = dsh_prelude::tokio::select! {
        status = child.wait() => {
            WaitOutcome::Exited(status.map_err(|error| NativeCommandError {
                message: error.to_string(),
                code: None,
                stdout: String::new(),
                stderr: String::new(),
            })?)
        }
        stream = overflow_rx.recv() => {
            let Some(stream) = stream else {
                return Err(NativeCommandError::invalid("native command output observer closed"));
            };
            let _ = child.kill().await;
            let _ = child.wait().await;
            WaitOutcome::Overflow(stream)
        }
        () = signal.cancelled() => {
            terminate_child_like_execfile(&child);
            dsh_prelude::tokio::spawn(async move {
                let _ = child.wait().await;
            });
            return Err(NativeCommandError::aborted_operation());
        }
    };
    let (stdout_bytes, stdout_overflow) =
        join_limited_stream(stdout_task)
            .await
            .map_err(|error| NativeCommandError {
                message: error.to_string(),
                code: None,
                stdout: String::new(),
                stderr: String::new(),
            })?;
    let (stderr_bytes, stderr_overflow) =
        join_limited_stream(stderr_task)
            .await
            .map_err(|error| NativeCommandError {
                message: error.to_string(),
                code: None,
                stdout: String::new(),
                stderr: String::new(),
            })?;
    let stdout = String::from_utf8_lossy(&stdout_bytes).into_owned();
    let stderr = String::from_utf8_lossy(&stderr_bytes).into_owned();
    let overflow = match outcome {
        WaitOutcome::Overflow(stream) => Some(stream),
        WaitOutcome::Exited(_) if stdout_overflow => Some("stdout"),
        WaitOutcome::Exited(_) if stderr_overflow => Some("stderr"),
        WaitOutcome::Exited(_) => None,
    };
    if let Some(stream) = overflow {
        return Err(max_buffer_error(stream, stdout, stderr));
    }
    let WaitOutcome::Exited(status) = outcome else {
        unreachable!()
    };
    if status.success() {
        Ok(CommandOutput { stdout, stderr })
    } else {
        Err(exit_error(command, args, status, stdout, stderr))
    }
}

#[async_trait]
impl NativeCommandRunner for TokioNativeCommandRunner {
    async fn run(
        &self,
        command: &str,
        args: &[String],
        signal: &NativeCommandSignal,
        window: WindowVisibility,
    ) -> Result<CommandOutput, NativeCommandError> {
        run_native_command(command, args, signal, window).await
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;

    use super::*;

    fn block_on_test<T>(future: impl Future<Output = T>) -> T {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

    #[cfg(unix)]
    #[test]
    fn enforces_execfile_max_buffer_at_one_mib() {
        block_on_test(async {
            let result = run_native_command(
                "dd",
                &[
                    "if=/dev/zero".to_string(),
                    "bs=1048577".to_string(),
                    "count=1".to_string(),
                ],
                &NativeCommandSignal::new(),
                WindowVisibility::Hidden,
            )
            .await;
            let Err(error) = result else {
                panic!("oversized output unexpectedly succeeded")
            };
            assert_eq!(error.message, "stdout maxBuffer length exceeded");
            assert_eq!(
                error.code,
                Some(NativeCommandErrorCode::Errno(
                    "ERR_CHILD_PROCESS_STDIO_MAXBUFFER".to_string()
                ))
            );
            assert_eq!(error.stdout.len(), 1024 * 1024);

            let exact = run_native_command(
                "dd",
                &[
                    "if=/dev/zero".to_string(),
                    "bs=1048576".to_string(),
                    "count=1".to_string(),
                ],
                &NativeCommandSignal::new(),
                WindowVisibility::Hidden,
            )
            .await
            .unwrap();
            assert_eq!(exact.stdout.len(), 1024 * 1024);
        });
    }

    #[cfg(unix)]
    #[test]
    fn aborting_the_signal_rejects_like_execfile() {
        block_on_test(async {
            let signal = NativeCommandSignal::new();
            let child_signal = signal.clone();
            let pending = dsh_prelude::tokio::spawn(async move {
                run_native_command(
                    "sleep",
                    &["30".to_string()],
                    &child_signal,
                    WindowVisibility::Hidden,
                )
                .await
            });
            dsh_prelude::tokio::task::yield_now().await;
            signal.abort();
            let error = pending.await.unwrap().unwrap_err();
            assert_eq!(error.message, "The operation was aborted");
            assert_eq!(error.code, Some(NativeCommandErrorCode::Abort));
        });
    }
}
