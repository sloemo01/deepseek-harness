//! Native text-file opener for the settings document.
//!
//! Ports the text-editor intent of `openNativeTextFile` in
//! `packages/util/native-command/src/path-opener.ts`. That package is owned by
//! another migration unit; when it lands, integration should re-point
//! [`NativeTextFileOpener`] at its implementation. Until then this is the
//! real platform behavior for the one intent this controller uses:
//!
//! - macOS: `open -t <path>` — bypasses the file-type association so a YAML
//!   association with a browser cannot consume the gesture.
//! - Windows: `explorer.exe <encoded file URI>` — the shell's own
//!   default-application resolution, accepting Explorer's delegated-handoff
//!   exit code 1.
//! - Linux/WSL: the path is translated with `wslpath -w` and handed to the
//!   Windows desktop.
//! - Linux desktop: `xdg-open <path>`.
//!
//! Commands never invoke a shell. Cancellation terminates the child process.

use super::ports::CancelToken;
use async_trait::async_trait;
use tokio::process::Command;

use super::ports::OpenTextFile;

/// Default production opener: the operating system's own text-edit resolution.
pub struct NativeTextFileOpener {
    platform: Platform,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Platform {
    Macos,
    Windows,
    LinuxDesktop,
    LinuxWsl,
}

impl NativeTextFileOpener {
    /// Detect the host platform and WSL markers for the current process.
    pub fn detect() -> Self {
        Self::with_facts(
            std::env::consts::OS,
            &std::env::vars().collect::<Vec<_>>(),
            None,
        )
    }

    /// Injectable platform facts, mirroring the oracle's `PathOpenerInternals`
    /// so adapter behavior is testable without a desktop.
    pub fn with_facts(os: &str, env: &[(String, String)], os_release: Option<&str>) -> Self {
        let platform = match os {
            "macos" => Platform::Macos,
            "windows" => Platform::Windows,
            "linux" => {
                let wsl_env = env.iter().any(|(key, value)| {
                    (key == "WSL_DISTRO_NAME" || key == "WSL_INTEROP") && !value.is_empty()
                });
                let release = os_release
                    .map(str::to_owned)
                    .or_else(|| std::fs::read_to_string("/proc/sys/kernel/osrelease").ok())
                    .unwrap_or_default();
                if wsl_env || release.to_lowercase().contains("microsoft") {
                    Platform::LinuxWsl
                } else {
                    Platform::LinuxDesktop
                }
            }
            _ => Platform::LinuxDesktop,
        };
        Self { platform }
    }
}

/// Internal failure of one native command, carrying what callers classify on.
struct RunFailure {
    message: String,
    /// Exit code when the process ran and failed, mirroring the `code` the
    /// oracle's runner attaches to its error.
    exit_code: Option<i32>,
}

impl RunFailure {
    fn into_message(self) -> String {
        self.message
    }
}

/// Run one shell-free command, returning captured stdout on exit 0.
///
/// Cancellation kills the child and reports cancellation to the caller, the
/// same edge the oracle's execFile `signal` option produces.
async fn run_native(
    command: &str,
    args: &[String],
    signal: &CancelToken,
) -> Result<String, RunFailure> {
    if signal.is_cancelled() {
        return Err(RunFailure {
            message: "operation was aborted".to_owned(),
            exit_code: None,
        });
    }
    // `kill_on_drop` makes cancellation semantics simple: the wait future owns
    // the child, so dropping the future on the cancellation edge terminates
    // the process, the same edge the oracle's execFile `signal` produces.
    let child = Command::new(command)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|error| RunFailure {
            message: format!("failed to spawn {command}: {error}"),
            exit_code: None,
        })?;
    let wait = child.wait_with_output();
    tokio::pin!(wait);
    let cancelled = signal.cancelled();
    tokio::pin!(cancelled);
    tokio::select! {
        output = &mut wait => {
            let output = output.map_err(|error| RunFailure {
                message: format!("failed to wait on {command}: {error}"),
                exit_code: None,
            })?;
            if output.status.success() {
                Ok(String::from_utf8_lossy(&output.stdout).into_owned())
            } else {
                let stderr = String::from_utf8_lossy(&output.stderr);
                Err(RunFailure {
                    message: format!("Command failed: {command} {}\n{stderr}", args.join(" ")),
                    exit_code: output.status.code(),
                })
            }
        }
        () = &mut cancelled => {
            // Returning drops the wait future, which drops the child; the
            // child's `kill_on_drop` then terminates the process.
            Err(RunFailure {
                message: "operation was aborted".to_owned(),
                exit_code: None,
            })
        }
    }
}

/// Encode one Windows path as the Explorer target, mirroring the oracle's
/// `explorerTarget`: a file URI whose non-ASCII characters stay literal while
/// the separators Explorer splits on — commas and equals signs — are escaped.
///
/// This is a close approximation of Node's `pathToFileURL` encoding for the
/// ASCII range; the native-command migration unit owns the authoritative
/// port.
pub fn explorer_target(windows_path: &str) -> String {
    let forward = windows_path.replace('\\', "/");
    let mut out = String::from("file:///");
    for ch in forward.chars() {
        match ch {
            // Already-unreserved ASCII passes through.
            'A'..='Z' | 'a'..='z' | '0'..='9' | '/' | '-' | '.' | '_' | '~' | ':' => out.push(ch),
            // Explorer's own command-line separators must be escaped.
            ',' => out.push_str("%2C"),
            '=' => out.push_str("%3D"),
            // URI delimiters and ASCII controls are percent-encoded.
            c if c.is_ascii() => {
                let mut buf = [0u8; 4];
                for byte in c.encode_utf8(&mut buf).as_bytes() {
                    out.push_str(&format!("%{byte:02X}"));
                }
            }
            // Non-ASCII stays literal: Explorer resolves the characters and
            // rejects percent-encoded non-ASCII in a file URI.
            c => out.push(c),
        }
    }
    out
}

async fn open_windows_path(path: &str, signal: &CancelToken) -> Result<(), String> {
    let target = explorer_target(path);
    match run_native("explorer.exe", &[target], signal).await {
        Ok(_) => Ok(()),
        Err(failure) => {
            // Cancellation wins over a delegate's exit 1, as in the oracle.
            if signal.is_cancelled() {
                return Err(failure.into_message());
            }
            // Explorer exits 1 after delegating to the existing desktop
            // process, so exit 1 means the shell took the request.
            if failure.exit_code == Some(1) {
                Ok(())
            } else {
                Err(failure.into_message())
            }
        }
    }
}

#[async_trait]
impl OpenTextFile for NativeTextFileOpener {
    async fn open_text_file(&self, path: &str, signal: CancelToken) -> Result<(), String> {
        match self.platform {
            Platform::Macos => {
                run_native("open", &["-t".to_owned(), path.to_owned()], &signal)
                    .await
                    .map_err(RunFailure::into_message)?;
                Ok(())
            }
            Platform::Windows => open_windows_path(path, &signal).await,
            Platform::LinuxWsl => {
                let translated =
                    run_native("wslpath", &["-w".to_owned(), path.to_owned()], &signal)
                        .await
                        .map_err(RunFailure::into_message)?;
                if signal.is_cancelled() {
                    return Err("operation was aborted".to_owned());
                }
                let windows_path = translated.trim_end_matches(['\r', '\n']);
                if windows_path.is_empty() {
                    return Err("wslpath returned no Windows path".to_owned());
                }
                open_windows_path(windows_path, &signal).await
            }
            Platform::LinuxDesktop => {
                run_native("xdg-open", &[path.to_owned()], &signal)
                    .await
                    .map_err(RunFailure::into_message)?;
                Ok(())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorer_target_escapes_explorer_separators() {
        let target = explorer_target("C:\\Users\\a,b=c\\file.yml");
        assert!(target.starts_with("file:///C:/Users/"));
        assert!(target.contains("%2C"));
        assert!(target.contains("%3D"));
        assert!(!target.contains('\\'));
    }

    #[test]
    fn explorer_target_keeps_non_ascii_literal() {
        let target = explorer_target("C:\\配置\\file.yml");
        assert!(target.contains('配'));
    }
}
