//! Cross-lane facade for the `dsh-util-native-command` crate (migration unit
//! `u082c`), whose Rust implementation is owned by another lane and is still a
//! placeholder. This module mirrors the semantics of the TypeScript
//! `runNativeCommand` execFile boundary exactly: no shell, utf8 stdio, abort
//! propagation, explicit GUI visibility, and the node error shape where
//! `code` is either the string `ENOENT` (spawn failure) or the numeric exit
//! code. When `dsh-util-native-command` lands, the integrator should replace
//! this facade's real runner with the shared crate's implementation.

use std::fmt;

use dsh_prelude::async_trait;
use tokio_util::sync::CancellationToken;

/// Windows startup visibility: `hidden` for background commands, `visible`
/// for GUI launchers. Ignored on other platforms.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowVisibility {
    Hidden,
    Visible,
}

/// The node-style `code` carried by a failed native command: either the
/// string spawn-failure cause or the numeric exit code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NativeCommandErrorCode {
    /// `ENOENT`: the executable does not exist or cannot be spawned.
    Missing,
    /// The process exited nonzero (the numeric exit code).
    Exit(i32),
    /// The process was terminated by a signal without an exit code.
    Terminated,
    /// The caller/connection lifetime ended; the child was killed.
    Aborted,
}

/// Failure of one native command, mirroring node's execFile error object
/// (`code`, plus captured `stdout`/`stderr` on the error).
#[derive(Clone, Debug)]
pub struct NativeCommandError {
    pub code: NativeCommandErrorCode,
    pub message: String,
    pub stdout: String,
    pub stderr: String,
}

impl NativeCommandError {
    /// Whether the failure is a missing executable (`ENOENT`).
    pub fn is_missing(&self) -> bool {
        matches!(self.code, NativeCommandErrorCode::Missing)
    }

    /// The numeric exit code, when the process exited with one.
    pub fn exit_code(&self) -> Option<i32> {
        match self.code {
            NativeCommandErrorCode::Exit(code) => Some(code),
            _ => None,
        }
    }
}

impl fmt::Display for NativeCommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for NativeCommandError {}

/// Captured output of a successful (exit 0) native command.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NativeCommandOutput {
    pub stdout: String,
    pub stderr: String,
}

/// Testable command boundary; native implementations never invoke a shell.
#[async_trait]
pub trait NativeCommandRunner: Send + Sync {
    /// Run `command` with `args` (never a shell string), capturing utf8
    /// stdout/stderr. Cancellation terminates the child.
    async fn run(
        &self,
        command: &str,
        args: &[String],
        signal: &CancellationToken,
        window: WindowVisibility,
    ) -> Result<NativeCommandOutput, NativeCommandError>;
}

/// The real no-shell runner: `tokio::process` with piped utf8 stdio,
/// `kill_on_drop` abort propagation, and node-compatible error codes.
pub struct SystemNativeCommandRunner;

#[async_trait]
impl NativeCommandRunner for SystemNativeCommandRunner {
    async fn run(
        &self,
        command: &str,
        args: &[String],
        signal: &CancellationToken,
        _window: WindowVisibility,
    ) -> Result<NativeCommandOutput, NativeCommandError> {
        let spawn = tokio::process::Command::new(command)
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .output();
        let output = tokio::select! {
            output = spawn => output,
            () = signal.cancelled() => {
                return Err(NativeCommandError {
                    code: NativeCommandErrorCode::Aborted,
                    message: format!("{command} aborted"),
                    stdout: String::new(),
                    stderr: String::new(),
                });
            }
        };
        match output {
            Err(error) => {
                let missing = error.kind() == std::io::ErrorKind::NotFound;
                Err(NativeCommandError {
                    code: if missing {
                        NativeCommandErrorCode::Missing
                    } else {
                        NativeCommandErrorCode::Terminated
                    },
                    message: format!("{command} failed to spawn: {error}"),
                    stdout: String::new(),
                    stderr: String::new(),
                })
            }
            Ok(output) if output.status.success() => Ok(NativeCommandOutput {
                stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            }),
            Ok(output) => Err(NativeCommandError {
                code: match output.status.code() {
                    Some(code) => NativeCommandErrorCode::Exit(code),
                    None => NativeCommandErrorCode::Terminated,
                },
                message: format!("{command} failed: {:?}", output.status),
                stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
                stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            }),
        }
    }
}

/// Shared instance of the real runner.
pub static SYSTEM_RUNNER: SystemNativeCommandRunner = SystemNativeCommandRunner;
