//! Login-shell environment for POSIX Desktop launches.
//!
//! Port of `apps/desktop/src/login-shell-environment.ts`, including its delimiter protocol,
//! shell ordering, merge ownership rules, per-candidate timeout, and fail-open behavior.

use std::{
    collections::HashMap,
    io,
    path::PathBuf,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use dsh_prelude::tokio::{self, io::AsyncReadExt, process::Command, sync::Notify};

const DELIMITER: &str = "_DSH_SHELL_ENV_DELIMITER_";
const MARKER: &[u8] = b"\0_DSH_SHELL_ENV_DELIMITER_\0";
const DUMP: &str = "printf '\\0%s\\0' '_DSH_SHELL_ENV_DELIMITER_'; command env -0 || exit; printf '\\0%s\\0' '_DSH_SHELL_ENV_DELIMITER_'; exit";
const FALLBACK_SHELLS: [&str; 3] = ["/bin/zsh", "/bin/bash", "/bin/sh"];
const PROBE_ENVIRONMENT: [(&str, &str); 3] = [
    ("DISABLE_AUTO_UPDATE", "true"),
    ("ZSH_TMUX_AUTOSTARTED", "true"),
    ("ZSH_TMUX_AUTOSTART", "false"),
];
const LAUNCHER_OWNED_PREFIXES: [&str; 2] = ["DSH_", "ELECTRON_"];

pub type ProcessEnvironment = HashMap<String, String>;

/// Read a duration that a timer accepts without clamping.
pub fn resolve_duration_ms(
    env: &ProcessEnvironment,
    name: &str,
    fallback: u64,
) -> Result<u64, String> {
    let value = match env.get(name) {
        Some(raw) => raw.parse::<u64>().map_err(|_| ()),
        None => Ok(fallback),
    }
    .map_err(|_| format!("{name} must be an integer from 1000 through 2147483647"))?;
    if !(1_000..=2_147_483_647).contains(&value) {
        return Err(format!(
            "{name} must be an integer from 1000 through 2147483647"
        ));
    }
    Ok(value)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DesktopLoginShellConfig {
    pub timeout_ms: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopLoginShellFailure {
    pub shell: String,
    /// `exit <code>`, terminating signal name, spawn error, `timeout`, `aborted`, or `unparsed`.
    pub reason: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopLoginShellResult {
    pub environment: ProcessEnvironment,
    pub failures: Vec<DesktopLoginShellFailure>,
}

#[derive(Clone, Debug, Default)]
pub struct DesktopLoginShellReadOptions {
    pub platform: Option<&'static str>,
    pub shells: Option<Vec<String>>,
    pub signal: Option<LoginShellCancellation>,
}

/// Small cancellation facade replacing `AbortSignal`; host integration owns construction.
#[derive(Clone, Debug, Default)]
pub struct LoginShellCancellation {
    aborted: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl LoginShellCancellation {
    pub fn abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn is_aborted(&self) -> bool {
        self.aborted.load(Ordering::SeqCst)
    }

    async fn aborted_notification(&self) {
        if self.is_aborted() {
            return;
        }
        self.notify.notified().await;
    }
}

pub fn resolve_desktop_login_shell_config(
    env: &ProcessEnvironment,
) -> Result<DesktopLoginShellConfig, String> {
    Ok(DesktopLoginShellConfig {
        timeout_ms: resolve_duration_ms(env, "DSH_DESKTOP_LOGIN_SHELL_TIMEOUT_MS", 10_000)?,
    })
}

#[cfg(unix)]
fn account_login_shell() -> Option<String> {
    let uid = rustix::process::getuid().as_raw();
    let passwd = std::fs::read_to_string("/etc/passwd").ok()?;
    passwd.lines().find_map(|line| {
        let mut fields = line.split(':');
        let _name = fields.next()?;
        let _password = fields.next()?;
        let line_uid = fields.next()?.parse::<u32>().ok()?;
        let _gid = fields.next()?;
        let _gecos = fields.next()?;
        let _home = fields.next()?;
        let shell = fields.next()?;
        (line_uid == uid && !shell.is_empty()).then(|| shell.to_string())
    })
}

#[cfg(not(unix))]
fn account_login_shell() -> Option<String> {
    None
}

/// Candidate shells in order: account record login shell (not `$SHELL`), then fixed system shells.
pub fn login_shell_candidates() -> Vec<String> {
    let mut result = Vec::new();
    if let Some(account) = account_login_shell() {
        result.push(account);
    }
    for shell in FALLBACK_SHELLS {
        if !result.iter().any(|existing| existing == shell) {
            result.push(shell.to_string());
        }
    }
    result
}

/// Extract variables printed between the two delimiters of the dump command.
pub fn parse_login_shell_output(stdout: &[u8]) -> Option<ProcessEnvironment> {
    let text = String::from_utf8_lossy(stdout);
    let parts: Vec<_> = text.split('\0').collect();
    let first = parts.iter().position(|part| *part == DELIMITER)?;
    let last = parts.iter().rposition(|part| *part == DELIMITER)?;
    if first == last {
        return None;
    }
    let mut variables = HashMap::new();
    for entry in &parts[first + 1..last] {
        if let Some((name, value)) = entry.split_once('=') {
            if !name.is_empty() {
                variables.insert(name.to_string(), value.to_string());
            }
        }
    }
    Some(variables)
}

fn shell_session_key(key: &str) -> bool {
    matches!(key, "PWD" | "OLDPWD" | "SHLVL" | "_")
        || PROBE_ENVIRONMENT.iter().any(|(probe, _)| key == *probe)
}

/// Overlay login-shell variables on the inherited environment; shell values win except for
/// probe-session variables and launcher-owned `DSH_*` / `ELECTRON_*` names.
pub fn merge_login_shell_environment(
    base: &ProcessEnvironment,
    shell: &ProcessEnvironment,
) -> ProcessEnvironment {
    let mut merged = base.clone();
    for (key, value) in shell {
        if shell_session_key(key)
            || LAUNCHER_OWNED_PREFIXES
                .iter()
                .any(|prefix| key.starts_with(prefix))
        {
            continue;
        }
        merged.insert(key.clone(), value.clone());
    }
    merged
}

fn marker_count(window: &[u8]) -> usize {
    let mut count = 0;
    let mut index = 0;
    while index + MARKER.len() <= window.len() {
        if &window[index..index + MARKER.len()] == MARKER {
            count += 1;
            index += MARKER.len();
        } else {
            index += 1;
        }
    }
    count
}

fn kill_process_group(child: &mut tokio::process::Child) {
    #[cfg(unix)]
    if let Some(id) = child
        .id()
        .and_then(|id| rustix::process::Pid::from_raw(id as i32))
    {
        use rustix::process::{Signal, kill_process_group};
        let _ = kill_process_group(id, Signal::KILL);
        return;
    }
    let _ = child.start_kill();
}

async fn read_shell(
    shell: &str,
    base: &ProcessEnvironment,
    cwd: PathBuf,
    timeout_ms: u64,
    signal: Option<&LoginShellCancellation>,
) -> Result<ProcessEnvironment, String> {
    if signal.is_some_and(LoginShellCancellation::is_aborted) {
        return Err("aborted".to_string());
    }
    let mut command = Command::new(shell);
    command
        .args(["-ilc", DUMP])
        .current_dir(cwd)
        .env_clear()
        .envs(base)
        .envs(PROBE_ENVIRONMENT)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(unix)]
    command.process_group(0);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return Err(error.to_string()),
    };
    let Some(mut stdout) = child.stdout.take() else {
        return Err("unparsed".to_string());
    };
    let mut output = Vec::new();
    let mut tail = Vec::new();
    let mut markers = 0usize;
    let timeout = tokio::time::sleep(Duration::from_millis(timeout_ms));
    tokio::pin!(timeout);
    let result = loop {
        let mut chunk = [0u8; 8192];
        tokio::select! {
            read = stdout.read(&mut chunk) => {
                match read {
                    Ok(0) => {
                        let status = child.wait().await;
                        match status {
                            Ok(status) if status.success() => break parse_login_shell_output(&output).ok_or_else(|| "unparsed".to_string()),
                            Ok(status) => {
                                #[cfg(unix)]
                                if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
                                    let name = match signal { 15 => "SIGTERM", 9 => "SIGKILL", 2 => "SIGINT", _ => "signal" };
                                    break Err(name.to_string());
                                }
                                break Err(format!("exit {}", status.code().unwrap_or(-1)));
                            }
                            Err(error) => break Err(error.to_string()),
                        }
                    }
                    Ok(count) => {
                        output.extend_from_slice(&chunk[..count]);
                        let mut window = tail.clone();
                        window.extend_from_slice(&chunk[..count]);
                        markers += marker_count(&window);
                        let keep = MARKER.len().saturating_sub(1);
                        tail = window[window.len().saturating_sub(keep)..].to_vec();
                        if markers >= 2 {
                            // Do not wait for rc-started background children still holding stdout.
                            let output_result = parse_login_shell_output(&output).ok_or_else(|| "unparsed".to_string());
                            tokio::spawn(async move { let _ = child.wait().await; });
                            break output_result;
                        }
                    }
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(error) => break Err(error.to_string()),
                }
            }
            _ = &mut timeout => {
                kill_process_group(&mut child);
                break Err("timeout".to_string());
            }
            _ = async {
                if let Some(signal) = signal { signal.aborted_notification().await } else { std::future::pending::<()>().await }
            } => {
                kill_process_group(&mut child);
                break Err("aborted".to_string());
            }
        }
    };
    result
}

/// Read the user's login-shell environment once; Windows returns `base` unchanged.
/// Every candidate failure is recorded and the next one tried.
pub async fn read_desktop_login_shell_environment(
    base: ProcessEnvironment,
    config: DesktopLoginShellConfig,
    options: DesktopLoginShellReadOptions,
) -> DesktopLoginShellResult {
    let platform = options.platform.unwrap_or(std::env::consts::OS);
    if platform == "windows" || platform == "win32" {
        return DesktopLoginShellResult {
            environment: base,
            failures: Vec::new(),
        };
    }
    let shells = options.shells.unwrap_or_else(login_shell_candidates);
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/"));
    let mut failures = Vec::new();
    for shell in shells {
        let result = read_shell(
            &shell,
            &base,
            home.clone(),
            config.timeout_ms,
            options.signal.as_ref(),
        )
        .await;
        match result {
            Ok(environment) => {
                return DesktopLoginShellResult {
                    environment: merge_login_shell_environment(&base, &environment),
                    failures,
                };
            }
            Err(reason) => {
                let aborted = reason == "aborted";
                failures.push(DesktopLoginShellFailure { shell, reason });
                if aborted {
                    break;
                }
            }
        }
    }
    DesktopLoginShellResult {
        environment: base,
        failures,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_variables_between_outer_delimiters_only() {
        let output =
            b"noise\0_DSH_SHELL_ENV_DELIMITER_\0A=one\0B=two=2\0X\0_DSH_SHELL_ENV_DELIMITER_\0tail";
        let parsed = parse_login_shell_output(output).unwrap();
        assert_eq!(parsed.get("A"), Some(&"one".to_string()));
        assert_eq!(parsed.get("B"), Some(&"two=2".to_string()));
        assert!(!parsed.contains_key("X"));
        assert!(parse_login_shell_output(b"no markers").is_none());
    }

    #[test]
    fn merge_respects_session_and_launcher_owned_names() {
        let base: ProcessEnvironment = [
            ("PATH".into(), "base-path".into()),
            ("DSH_HOME".into(), "base-home".into()),
            ("KEEP".into(), "base".into()),
        ]
        .into_iter()
        .collect();
        let shell: ProcessEnvironment = [
            ("PATH".into(), "shell-path".into()),
            ("DSH_HOME".into(), "shell-home".into()),
            ("PWD".into(), "shell-pwd".into()),
            ("DISABLE_AUTO_UPDATE".into(), "false".into()),
        ]
        .into_iter()
        .collect();
        let merged = merge_login_shell_environment(&base, &shell);
        assert_eq!(merged.get("PATH"), Some(&"shell-path".to_string()));
        assert_eq!(merged.get("DSH_HOME"), Some(&"base-home".to_string()));
        assert!(!merged.contains_key("PWD"));
        assert_eq!(merged.get("KEEP"), Some(&"base".to_string()));
    }

    #[test]
    fn validates_duration_bounds() {
        assert!(resolve_duration_ms(&ProcessEnvironment::new(), "X", 10_000).is_ok());
        let env: ProcessEnvironment = [("X".into(), "999".into())].into_iter().collect();
        assert_eq!(
            resolve_duration_ms(&env, "X", 10_000).unwrap_err(),
            "X must be an integer from 1000 through 2147483647"
        );
    }
}
