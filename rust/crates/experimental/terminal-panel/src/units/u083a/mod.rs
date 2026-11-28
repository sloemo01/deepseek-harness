//! Sidebar-backed Agent terminal configuration, readiness logic, output retention,
//! and read-only user-terminal tool rendering.

use dsh_prelude::serde::{Deserialize, Serialize};

pub const SUBAGENT_REFUSAL: &str = "Subagents cannot open terminals because the user cannot see them; use bash for shell commands instead.";
pub const SUBAGENT_USER_TERMINALS: &str = "Subagents cannot read the user's terminals, which belong to the main conversation; report what you need to the main agent instead.";
pub const TAKEN_OVER: &str =
    "The user has taken control of this terminal; open another terminal instead.";
pub const DEFAULT_READ_LINES: u32 = 500;
pub const TRUNCATED: &str = "\n[output truncated]";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalPanelConfig {
    pub backend_type: String,
    pub cols: u32,
    pub rows: u32,
    pub preferred_shells: Vec<String>,
    pub environment: std::collections::BTreeMap<String, String>,
    pub startup_silence_ms: u64,
    pub startup_timeout_ms: u64,
    pub prompt_silence_ms: u64,
    pub probe_interval_ms: u64,
    pub idle_silence_ms: u64,
    pub timeout_ms: u64,
    pub max_read_bytes: usize,
    pub read_user_terminals: bool,
}

impl Default for TerminalPanelConfig {
    fn default() -> Self {
        Self {
            backend_type: "shell".into(),
            cols: 160,
            rows: 40,
            preferred_shells: Vec::new(),
            environment: [
                ("PAGER".into(), "cat".into()),
                ("GIT_PAGER".into(), "cat".into()),
            ]
            .into_iter()
            .collect(),
            startup_silence_ms: 300,
            startup_timeout_ms: 15_000,
            prompt_silence_ms: 300,
            probe_interval_ms: 1_000,
            idle_silence_ms: 3_000,
            timeout_ms: 30_000,
            max_read_bytes: 256 * 1024,
            read_user_terminals: true,
        }
    }
}

impl TerminalPanelConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.backend_type.is_empty() {
            return Err("backendType must not be empty".into());
        }
        if self.cols < 2 {
            return Err("cols must be at least 2".into());
        }
        if self.rows == 0 {
            return Err("rows must be at least 1".into());
        }
        if self.preferred_shells.iter().any(|shell| shell.is_empty()) {
            return Err("preferredShells must not contain empty names".into());
        }
        if self.max_read_bytes < 64 {
            return Err("maxReadBytes must be at least 64".into());
        }
        for (name, value) in [
            ("startupSilenceMs", self.startup_silence_ms),
            ("startupTimeoutMs", self.startup_timeout_ms),
            ("promptSilenceMs", self.prompt_silence_ms),
            ("probeIntervalMs", self.probe_interval_ms),
            ("idleSilenceMs", self.idle_silence_ms),
            ("timeoutMs", self.timeout_ms),
        ] {
            if value == 0 || value > i32::MAX as u64 {
                return Err(format!(
                    "{name} must be a positive integer no greater than 2147483647"
                ));
            }
        }
        if self.prompt_silence_ms > self.idle_silence_ms {
            return Err("terminal-panel: promptSilenceMs must not exceed idleSilenceMs".into());
        }
        if self.idle_silence_ms > self.timeout_ms {
            return Err("terminal-panel: idleSilenceMs must not exceed timeoutMs".into());
        }
        if self.startup_silence_ms > self.startup_timeout_ms {
            return Err("terminal-panel: startupSilenceMs must not exceed startupTimeoutMs".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxPolicySummary {
    pub mode: String,
    pub workspace_root: String,
    pub additional_writable_roots: Vec<String>,
}

/// Whether two resolved policies confine commands the same way.
pub fn same_policy(left: &SandboxPolicySummary, right: &SandboxPolicySummary) -> bool {
    let mut left_roots = left.additional_writable_roots.clone();
    left_roots.sort();
    let mut right_roots = right.additional_writable_roots.clone();
    right_roots.sort();
    left.mode == right.mode
        && left.workspace_root == right.workspace_root
        && left_roots == right_roots
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalForeground {
    pub process_group_id: u32,
    pub input_waiting: bool,
}

/// Whether the shell is back at its prompt or the foreground program waits for terminal input.
pub fn waits_for_input(shell_pid: u32, foreground: Option<&TerminalForeground>) -> bool {
    foreground.is_some_and(|foreground| {
        foreground.process_group_id == shell_pid || foreground.input_waiting
    })
}

/// Keep the newest UTF-8 bytes of text without splitting a code point.
pub fn newest_bytes(text: &str, max_bytes: usize) -> (String, bool) {
    if text.len() <= max_bytes {
        return (text.to_owned(), false);
    }
    let mut start = text.len().saturating_sub(max_bytes);
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    (text[start..].to_owned(), true)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalScreenPage {
    pub text: String,
    pub total_lines: u32,
    pub line_begin: u32,
    pub line_end: u32,
    pub truncated: bool,
}

/// Render a screen page with its position, keeping the complete result within the byte bound.
pub fn render_user_screen(page: &TerminalScreenPage, max_bytes: usize) -> String {
    let suffix = format!(
        "\n[lines: {}-{} of {}]",
        page.line_begin, page.line_end, page.total_lines
    );
    let text = if page.text.is_empty() {
        "(empty screen)"
    } else {
        page.text.as_str()
    };
    let marker = if page.truncated { TRUNCATED } else { "" };
    if (text.len() + suffix.len() + marker.len()) <= max_bytes {
        return format!("{text}{suffix}{marker}");
    }
    let fixed = format!("{suffix}{TRUNCATED}");
    if fixed.len() >= max_bytes {
        return newest_bytes(&fixed, max_bytes).0;
    }
    format!("{}{}", newest_bytes(text, max_bytes - fixed.len()).0, fixed)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserTerminal {
    pub id: String,
    pub title: String,
    pub cwd: String,
    pub running: UserTerminalRunning,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UserTerminalRunning {
    Yes,
    No,
    Unknown,
}
impl UserTerminalRunning {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Yes => "yes",
            Self::No => "no",
            Self::Unknown => "unknown",
        }
    }
}

/// Render a terminal list, one terminal per line.
pub fn render_user_terminals(terminals: &[UserTerminal]) -> String {
    if terminals.is_empty() {
        return "(no user terminals)".into();
    }
    terminals
        .iter()
        .map(|terminal| {
            format!(
                "{} · {} · {} · command running: {}",
                terminal.id,
                terminal.title,
                terminal.cwd,
                terminal.running.as_str()
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn validate_read_lines(lines: Option<u32>) -> Result<u32, String> {
    let lines = lines.unwrap_or(DEFAULT_READ_LINES);
    if lines == 0 {
        Err("lines must be a positive integer".into())
    } else {
        Ok(lines)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminalWaitReason {
    Prompt,
    InputWaiting,
    InferredIdle,
    Timeout,
    Exited,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalWaitState {
    pub revision: u64,
    pub last_change_ms: Option<u64>,
    pub last_probe_ms: Option<u64>,
    pub running: bool,
    pub foreground: Option<TerminalForeground>,
    pub shell_pid: u32,
}

/// Pure readiness classifier used by startup and send loops. It encodes the exact
/// precedence: exit/caller cancellation, prompt or input wait after prompt silence,
/// idle after idle silence, probe throttling, then timeout.
pub fn classify_wait(
    state: &TerminalWaitState,
    now_ms: u64,
    started_ms: u64,
    config: &TerminalPanelConfig,
    startup: bool,
    cancelled: bool,
) -> Option<TerminalWaitReason> {
    if cancelled {
        return Some(TerminalWaitReason::Cancelled);
    }
    if !state.running {
        return Some(TerminalWaitReason::Exited);
    }
    let (silence, timeout) = if startup {
        (config.startup_silence_ms, config.startup_timeout_ms)
    } else {
        (config.idle_silence_ms, config.timeout_ms)
    };
    if waits_for_input(state.shell_pid, state.foreground.as_ref()) {
        if state
            .last_change_ms
            .is_some_and(|at| now_ms.saturating_sub(at) >= config.prompt_silence_ms)
        {
            return Some(
                if state
                    .foreground
                    .as_ref()
                    .is_some_and(|f| f.process_group_id == state.shell_pid)
                {
                    TerminalWaitReason::Prompt
                } else {
                    TerminalWaitReason::InputWaiting
                },
            );
        }
    } else if state
        .last_change_ms
        .is_some_and(|at| now_ms.saturating_sub(at) >= silence)
    {
        return Some(TerminalWaitReason::InferredIdle);
    }
    if now_ms.saturating_sub(started_ms) >= timeout {
        return Some(TerminalWaitReason::Timeout);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn newest_bytes_never_splits_unicode() {
        let (text, truncated) = newest_bytes("a😀b", 4);
        assert!(truncated);
        assert!(text.len() <= 4);
    }
    #[test]
    fn screen_bound_includes_envelope() {
        let page = TerminalScreenPage {
            text: "abcdef".into(),
            total_lines: 1,
            line_begin: 0,
            line_end: 1,
            truncated: false,
        };
        assert!(render_user_screen(&page, 25).len() <= 25);
    }
}
