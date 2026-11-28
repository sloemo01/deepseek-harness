//! Packaged ripgrep resolution and subprocess execution.

use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::process::ExitStatus;
use std::sync::OnceLock;

use dsh_prelude::tokio::io::{AsyncBufReadExt, BufReader};
use dsh_prelude::tokio::process::{Child, ChildStdout, Command};

static RG_PATH: OnceLock<Result<PathBuf, String>> = OnceLock::new();

/// Resolve the packaged executable lazily, once per process. Single-file
/// runtimes use an existing `-rg` sidecar; otherwise the platform package
/// location is projected next to the current executable. No system executable
/// or remote fallback is used.
pub fn resolve_rg_path() -> io::Result<PathBuf> {
    let result = RG_PATH.get_or_init(|| {
        let executable = std::env::current_exe().map_err(|error| error.to_string())?;
        let stem = executable
            .file_stem()
            .and_then(|value| value.to_str())
            .unwrap_or("dsh");
        let sidecar = if cfg!(windows) {
            executable.with_file_name(format!("{stem}-rg.exe"))
        } else {
            PathBuf::from(format!("{}-rg", executable.display()))
        };
        if sidecar.exists() {
            return Ok(sidecar);
        }
        // Native packages lay the vendored binary out beside the executable in
        // development and in the resources/ripgrep directory in packaged apps.
        for candidate in [
            executable.with_file_name(if cfg!(windows) { "rg.exe" } else { "rg" }),
            executable
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."))
                .join("resources")
                .join("ripgrep")
                .join(if cfg!(windows) { "rg.exe" } else { "rg" }),
        ] {
            if candidate.exists() {
                return Ok(candidate);
            }
        }
        Err(format!(
            "packaged ripgrep executable not found beside {}",
            executable.display()
        ))
    });
    match result {
        Ok(path) => Ok(path.clone()),
        Err(message) => Err(io::Error::new(io::ErrorKind::NotFound, message.clone())),
    }
}

/// Explicit subprocess settings. `argv` contains only rg arguments, without an executable.
#[derive(Debug, Clone)]
pub struct RipgrepSpawnSpec {
    pub argv: Vec<OsString>,
    pub cwd: Option<PathBuf>,
}

/// Live ripgrep subprocess.
pub struct RipgrepHandle {
    child: Child,
    stdout: Option<ChildStdout>,
}

/// Exit facts and whether the line consumer requested early termination.
#[derive(Debug)]
pub struct RipgrepLinesResult {
    pub status: ExitStatus,
    pub stopped: bool,
}

impl RipgrepHandle {
    pub fn terminate(&mut self) {
        let _ = self.child.start_kill();
    }

    pub async fn wait(mut self) -> io::Result<ExitStatus> {
        self.child.wait().await
    }
}

/// Start packaged ripgrep with explicit subprocess settings. This prepends the
/// executable and `--no-config`, so ambient configuration cannot enable a preprocessor.
pub async fn spawn_ripgrep(spec: RipgrepSpawnSpec) -> io::Result<RipgrepHandle> {
    let executable = resolve_rg_path()?;
    let mut command = Command::new(executable);
    command
        .arg("--no-config")
        .args(spec.argv)
        .stdout(std::process::Stdio::piped());
    if let Some(cwd) = spec.cwd {
        command.current_dir(cwd);
    }
    let mut child = command.spawn()?;
    let stdout = child.stdout.take();
    Ok(RipgrepHandle { child, stdout })
}

/// Read UTF-8 stdout records without retaining complete output. A false
/// callback return terminates the process and suppresses remaining records.
pub async fn read_ripgrep_lines(
    mut handle: RipgrepHandle,
    separator: u8,
    mut on_line: impl FnMut(String) -> bool,
) -> io::Result<RipgrepLinesResult> {
    let Some(stdout) = handle.stdout.take() else {
        handle.terminate();
        let _ = handle.child.wait().await;
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "ripgrep requires piped stdout",
        ));
    };
    let mut stopped = false;
    let reader = BufReader::new(stdout);
    let mut lines = reader.split(separator);
    while let Some(bytes) = lines.next_segment().await? {
        if stopped {
            continue;
        }
        let line = String::from_utf8_lossy(&bytes).into_owned();
        if !on_line(line) {
            stopped = true;
            handle.terminate();
        }
    }
    let status = handle.child.wait().await?;
    Ok(RipgrepLinesResult { status, stopped })
}

/// Spawn ripgrep and collect bounded lines in one operation, primarily for
/// callers without their own process lifecycle.
pub async fn run_ripgrep_lines(
    spec: RipgrepSpawnSpec,
    separator: u8,
    on_line: impl FnMut(String) -> bool,
) -> io::Result<RipgrepLinesResult> {
    let handle = spawn_ripgrep(spec).await?;
    read_ripgrep_lines(handle, separator, on_line).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_sidecar_error_is_lazy() {
        // Resolution is process-cached, so behavior depends on host packaging;
        // this test only proves the call itself is infallible at type level and
        // either finds a packaged binary or reports its absence.
        let _ = resolve_rg_path();
    }
}
