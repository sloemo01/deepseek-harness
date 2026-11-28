//! Shared no-shell command runner for host-native OS integrations.

use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;
use dsh_prelude::tokio::process::Command;
use dsh_prelude::tokio::sync::Notify;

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
    let child = child_command
        .spawn()
        .map_err(|error| spawn_error(command, &error))?;
    let wait = child.wait_with_output();
    let output = dsh_prelude::tokio::select! {
        output = wait => output.map_err(|error| NativeCommandError {
            message: error.to_string(),
            code: None,
            stdout: String::new(),
            stderr: String::new(),
        })?,
        () = signal.cancelled() => {
            return Err(NativeCommandError::aborted_operation());
        }
    };
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    if output.status.success() {
        Ok(CommandOutput { stdout, stderr })
    } else {
        Err(exit_error(command, args, output.status, stdout, stderr))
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
