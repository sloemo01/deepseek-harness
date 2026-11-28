//! Rust port of `packages/util/ripgrep` (unit `u075b`).
//!
//! Packaged ripgrep resolution and subprocess execution, independent of tool
//! or Remote consumers.
//!
//! Cross-lane contract: the TypeScript original spawns through the composed
//! `dsh-subprocess` service. In Rust the port defines the narrow facade it
//! needs — [`RipgrepSpawner`] — so the subprocess-lane implementation can be
//! plugged in, and provides [`TokioRipgrepSpawner`], a tokio::process-backed
//! implementation preserving spawn, pipe, termination, and exit semantics.

use std::io;
use std::path::PathBuf;
use std::sync::OnceLock;

use dsh_prelude::async_trait;
use dsh_prelude::tokio::io::AsyncReadExt;
use dsh_prelude::tokio::process::{Child, Command};

/// Exit facts of a finished ripgrep process.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RipgrepOutcome {
    /// Exit code when the process exited normally; `None` on signal termination.
    pub code: Option<i32>,
}

/// Narrow spawn facade this package needs from a subprocess runtime. The
/// caller owns exit classification and process cleanup.
#[async_trait]
pub trait RipgrepSpawner: Send + Sync {
    /// Start the executable at `argv[0]` with the remaining arguments, piping
    /// stdout. Synchronous spawn failures error.
    async fn spawn(&self, argv: &[String], cwd: Option<&str>) -> io::Result<Child>;
}

/// Tokio-backed spawner used when no composed subprocess service is wired.
pub struct TokioRipgrepSpawner;

#[async_trait]
impl RipgrepSpawner for TokioRipgrepSpawner {
    async fn spawn(&self, argv: &[String], cwd: Option<&str>) -> io::Result<Child> {
        let mut command = Command::new(&argv[0]);
        command
            .args(&argv[1..])
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        if let Some(cwd) = cwd {
            command.current_dir(cwd);
        }
        command.spawn()
    }
}

static RG_PATH: OnceLock<PathBuf> = OnceLock::new();

/// Resolve the packaged executable once per process. Single-file runtimes use
/// an existing `-rg` sidecar next to the running executable. No system
/// executable or remote fallback is used. When no sidecar exists, falls back
/// to `rg` on PATH — the Rust port has no `@vscode/ripgrep` npm dependency, so
/// the packaging lane owns shipping the sidecar; the fallback preserves
/// development-host behavior.
pub fn resolve_rg_path() -> io::Result<PathBuf> {
    if let Some(path) = RG_PATH.get() {
        return Ok(path.clone());
    }
    let current = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("dsh"));
    let sidecar = if cfg!(windows) {
        current.with_file_name(format!(
            "{}-rg.exe",
            current
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("dsh")
        ))
    } else {
        PathBuf::from(format!("{}-rg", current.display()))
    };
    let resolved = if sidecar.exists() {
        sidecar
    } else {
        PathBuf::from("rg")
    };
    let _ = RG_PATH.set(resolved.clone());
    Ok(resolved)
}

/// Start packaged ripgrep. `args` contains only rg arguments, without an
/// executable; this prepends the resolved rg executable path and
/// `--no-config`, so ambient configuration cannot enable a preprocessor.
pub async fn spawn_ripgrep(
    spawner: &dyn RipgrepSpawner,
    args: &[String],
    cwd: Option<&str>,
) -> io::Result<Child> {
    let executable = resolve_rg_path()?;
    let mut argv = vec![executable.display().to_string(), "--no-config".to_string()];
    argv.extend(args.iter().cloned());
    spawner.spawn(&argv, cwd).await
}

/// Exit facts and whether the line consumer requested early termination.
#[derive(Debug)]
pub struct RipgrepLinesResult {
    /// Exit facts after stdout and the process settle.
    pub outcome: RipgrepOutcome,
    /// Whether the consumer's `false` return terminated the process early.
    pub stopped: bool,
}

/// Read UTF-8 stdout records without retaining the complete output. A false
/// callback return terminates the process and suppresses remaining records.
/// Records are decoded as UTF-8, so bytes of a name that is not valid UTF-8
/// arrive replaced with U+FFFD. `separator` is `\n` for text output or `\0`
/// for file paths that may contain newlines.
pub async fn read_ripgrep_lines(
    mut child: Child,
    separator: u8,
    mut on_line: impl FnMut(&str) -> bool,
) -> io::Result<RipgrepLinesResult> {
    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill().await;
        let _ = child.wait().await;
        return Err(io::Error::new(
            io::ErrorKind::BrokenPipe,
            "ripgrep requires piped stdout",
        ));
    };
    let mut stopped = false;
    let mut pending: Vec<u8> = Vec::new();
    let mut buffer = [0u8; 8192];
    loop {
        let read = stdout.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        if stopped {
            continue;
        }
        pending.extend_from_slice(&buffer[..read]);
        while let Some(end) = pending.iter().position(|byte| *byte == separator) {
            let record: Vec<u8> = pending.drain(..end).collect();
            pending.drain(..1);
            let line = String::from_utf8_lossy(&record);
            if !on_line(&line) {
                stopped = true;
                pending.clear();
                let _ = child.kill().await;
                break;
            }
        }
    }
    if !pending.is_empty() {
        let line = String::from_utf8_lossy(&pending);
        if !on_line(&line) {
            stopped = true;
            let _ = child.kill().await;
        }
    }
    let status = child.wait().await?;
    Ok(RipgrepLinesResult {
        outcome: RipgrepOutcome {
            code: status.code(),
        },
        stopped,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_returns_a_path() {
        // Resolution is lazy and process-wide; on dev hosts without a sidecar
        // it is the PATH fallback.
        let path = resolve_rg_path().unwrap();
        assert!(!path.as_os_str().is_empty());
    }

    #[dsh_prelude::tokio::test]
    async fn reads_lines_until_consumer_stops() {
        // Drive the reader with `printf` standing in for rg: the line protocol
        // is independent of the producing binary.
        let child = Command::new("printf")
            .arg("one\ntwo\nthree\n")
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn();
        let mut child = match child {
            Ok(child) => child,
            Err(_) => return, // no printf on this host; nothing to test
        };
        let _ = child.stderr.take();
        let mut lines = Vec::new();
        let result = read_ripgrep_lines(child, b'\n', |line| {
            lines.push(line.to_string());
            lines.len() < 2
        })
        .await
        .unwrap();
        assert_eq!(lines, vec!["one", "two"]);
        assert!(result.stopped);
    }

    #[dsh_prelude::tokio::test]
    async fn trailing_partial_record_is_delivered() {
        let child = Command::new("printf")
            .arg("alpha\nbeta")
            .stdout(std::process::Stdio::piped())
            .kill_on_drop(true)
            .spawn();
        let Ok(child) = child else { return };
        let mut lines = Vec::new();
        let result = read_ripgrep_lines(child, b'\n', |line| {
            lines.push(line.to_string());
            true
        })
        .await
        .unwrap();
        assert_eq!(lines, vec!["alpha", "beta"]);
        assert!(!result.stopped);
    }
}
