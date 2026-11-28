//! Migration unit `u113c`: controlled local terminal shell core.
//!
//! The unit implements the dialect configuration contract, streaming terminal
//! sanitizer, bounded scrollback, and send-readiness state machine independently
//! of any PTY provider. A GPUI/native host can therefore attach the same state
//! machine to the Rust subprocess terminal provider without a JavaScript
//! compatibility layer.

use std::collections::VecDeque;
use std::fmt;
use std::time::{Duration, Instant};

pub const DEFAULT_BASH_SHELL: &str = "/bin/bash";
pub const DEFAULT_BASH_ARGS: [&str; 3] = ["--noprofile", "--norc", "-i"];
pub const DEFAULT_PWSH_ARGS: [&str; 2] = ["-NoLogo", "-NoProfile"];
pub const PROMPT_MARKER_PREFIX: &str = "133;D;";
pub const CONTROLLED_PROMPT: &str = "dsh> ";
const COALESCED_CHUNK_UNITS: usize = 4096;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellDialect {
    Bash,
    Pwsh,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalBashConfig {
    pub backend_type: String,
    pub shell_dialect: ShellDialect,
    pub shell_path: Option<String>,
    pub shell_args: Vec<String>,
    pub rows: usize,
    pub cols: usize,
    pub scrollback_lines: usize,
    pub scrollback_max_bytes: usize,
    pub max_read_bytes: usize,
    pub poll_interval_ms: u64,
    pub exact_probe_after_ms: u64,
    pub idle_silence_ms: u64,
    pub handoff_grace_ms: u64,
    pub prompt_tail_grace_ms: u64,
    pub timeout_ms: u64,
    pub dispose_grace_ms: u64,
}

impl Default for TerminalBashConfig {
    fn default() -> Self {
        Self {
            backend_type: "shell".into(),
            shell_dialect: ShellDialect::Bash,
            shell_path: None,
            shell_args: Vec::new(),
            rows: 40,
            cols: 160,
            scrollback_lines: 10_000,
            scrollback_max_bytes: 4 * 1024 * 1024,
            max_read_bytes: 256 * 1024,
            poll_interval_ms: 50,
            exact_probe_after_ms: 150,
            idle_silence_ms: 3_000,
            handoff_grace_ms: 500,
            prompt_tail_grace_ms: 0,
            timeout_ms: 30_000,
            dispose_grace_ms: 3_000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedTerminalConfig {
    pub backend_type: String,
    pub shell_dialect: ShellDialect,
    pub shell_path: String,
    pub shell_args: Vec<String>,
    pub rows: usize,
    pub cols: usize,
    pub scrollback_lines: usize,
    pub scrollback_max_bytes: usize,
    pub max_read_bytes: usize,
    pub poll_interval_ms: u64,
    pub exact_probe_after_ms: u64,
    pub idle_silence_ms: u64,
    pub handoff_grace_ms: u64,
    pub prompt_tail_grace_ms: u64,
    pub timeout_ms: u64,
    pub dispose_grace_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(pub String);
impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for ConfigError {}

/// Resolve explicit shell settings after dialect selection. An absent or empty
/// executable/argv list selects the dialect default; any non-empty explicit
/// value wins verbatim.
pub fn resolve_config(config: &TerminalBashConfig) -> Result<ResolvedTerminalConfig, ConfigError> {
    let shell_path = config
        .shell_path
        .clone()
        .filter(|path| !path.is_empty())
        .unwrap_or_else(|| {
            if config.shell_dialect == ShellDialect::Pwsh {
                "pwsh".into()
            } else {
                DEFAULT_BASH_SHELL.into()
            }
        });
    let shell_args = if config.shell_args.is_empty() {
        if config.shell_dialect == ShellDialect::Pwsh {
            DEFAULT_PWSH_ARGS.iter().map(|arg| (*arg).into()).collect()
        } else {
            DEFAULT_BASH_ARGS.iter().map(|arg| (*arg).into()).collect()
        }
    } else {
        config.shell_args.clone()
    };
    let resolved = ResolvedTerminalConfig {
        backend_type: config.backend_type.clone(),
        shell_dialect: config.shell_dialect,
        shell_path,
        shell_args,
        rows: config.rows,
        cols: config.cols,
        scrollback_lines: config.scrollback_lines,
        scrollback_max_bytes: config.scrollback_max_bytes,
        max_read_bytes: config.max_read_bytes,
        poll_interval_ms: config.poll_interval_ms,
        exact_probe_after_ms: config.exact_probe_after_ms,
        idle_silence_ms: config.idle_silence_ms,
        handoff_grace_ms: config.handoff_grace_ms,
        prompt_tail_grace_ms: config.prompt_tail_grace_ms,
        timeout_ms: config.timeout_ms,
        dispose_grace_ms: config.dispose_grace_ms,
    };
    validate_config(&resolved)?;
    Ok(resolved)
}

fn positive(name: &str, value: u64) -> Result<(), ConfigError> {
    if value == 0 {
        Err(ConfigError(format!(
            "terminal-bash: {name} must be a positive safe integer"
        )))
    } else {
        Ok(())
    }
}

pub fn validate_config(config: &ResolvedTerminalConfig) -> Result<(), ConfigError> {
    if config.backend_type.is_empty() {
        return Err(ConfigError(
            "terminal-bash: backendType must be non-empty".into(),
        ));
    }
    if config.shell_path.is_empty() {
        return Err(ConfigError(
            "terminal-bash: shellPath must be non-empty".into(),
        ));
    }
    positive("rows", config.rows as u64)?;
    positive("cols", config.cols as u64)?;
    positive("scrollbackLines", config.scrollback_lines as u64)?;
    positive("scrollbackMaxBytes", config.scrollback_max_bytes as u64)?;
    positive("maxReadBytes", config.max_read_bytes as u64)?;
    positive("pollIntervalMs", config.poll_interval_ms)?;
    positive("exactProbeAfterMs", config.exact_probe_after_ms)?;
    positive("idleSilenceMs", config.idle_silence_ms)?;
    positive("handoffGraceMs", config.handoff_grace_ms)?;
    positive("timeoutMs", config.timeout_ms)?;
    positive("disposeGraceMs", config.dispose_grace_ms)?;
    if config.max_read_bytes > config.scrollback_max_bytes {
        return Err(ConfigError(
            "terminal-bash: maxReadBytes must not exceed scrollbackMaxBytes".into(),
        ));
    }
    if config.handoff_grace_ms < config.poll_interval_ms {
        return Err(ConfigError("terminal-bash: handoffGraceMs must be at least pollIntervalMs so one readiness poll runs inside the grace window".into()));
    }
    if config.prompt_tail_grace_ms != 0 && config.prompt_tail_grace_ms < config.poll_interval_ms {
        return Err(ConfigError("terminal-bash: promptTailGraceMs must be zero or at least pollIntervalMs so a nonzero tolerance contains one readiness poll".into()));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SanitizedChunk {
    pub text: String,
    pub prompt: bool,
    pub prompt_tail: Option<String>,
}

/// Normalize CRLF and standalone carriage returns for line rendering and
/// remove BEL characters left inside printable output.
pub fn normalize_terminal_text(text: &str) -> String {
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .replace('\x07', "")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiscardMode {
    Osc,
    Csi,
}

/// Streaming CSI/OSC sanitizer. It preserves split escape-sequence carry,
/// detects the controlled OSC prompt marker even when its terminator is split,
/// and drops overlong incomplete sequences instead of growing memory without
/// bound.
pub struct TerminalSanitizer {
    pending: String,
    discard_mode: Option<DiscardMode>,
    discard_osc_escape: bool,
    trailing_carriage_return: bool,
    tracking_prompt_tail: bool,
    max_pending_bytes: usize,
}

impl TerminalSanitizer {
    pub fn new(max_pending_bytes: usize) -> Self {
        Self {
            pending: String::new(),
            discard_mode: None,
            discard_osc_escape: false,
            trailing_carriage_return: false,
            tracking_prompt_tail: false,
            max_pending_bytes,
        }
    }

    pub fn push(&mut self, chunk: &str) -> SanitizedChunk {
        let prefix = self.discard_prefix(chunk);
        self.pending.push_str(&prefix);
        let mut text = String::new();
        let mut prompt = false;
        let mut include_prompt_tail = self.tracking_prompt_tail;
        let mut prompt_tail = String::new();
        let mut index = 0usize;
        while index < self.pending.len() {
            let Some(relative_escape) = self.pending[index..].find('\x1b') else {
                let value = &self.pending[index..];
                text.push_str(value);
                if self.tracking_prompt_tail {
                    prompt_tail.push_str(value);
                }
                index = self.pending.len();
                break;
            };
            let escape = index + relative_escape;
            let value = &self.pending[index..escape];
            text.push_str(value);
            if self.tracking_prompt_tail {
                prompt_tail.push_str(value);
            }
            if escape + 1 >= self.pending.len() {
                index = escape;
                break;
            }
            let kind = self.pending.as_bytes()[escape + 1] as char;
            if kind == ']' {
                let rest = &self.pending[escape + 2..];
                let bel = rest.find('\x07').map(|position| position + escape + 3);
                let st = rest.find("\x1b\\").map(|position| position + escape + 4);
                let end = match (bel, st) {
                    (Some(bel), Some(st)) => Some(bel.min(st)),
                    (Some(bel), None) => Some(bel),
                    (None, Some(st)) => Some(st),
                    (None, None) => None,
                };
                let Some(end) = end else {
                    index = escape;
                    break;
                };
                let terminator_bytes = if self.pending.as_bytes().get(end - 1) == Some(&b'\x07') {
                    1
                } else {
                    2
                };
                let content = &self.pending[escape + 2..end - terminator_bytes];
                if content.starts_with(PROMPT_MARKER_PREFIX) {
                    prompt = true;
                    self.tracking_prompt_tail = true;
                    include_prompt_tail = true;
                    prompt_tail.clear();
                }
                index = end;
                continue;
            }
            if kind == '[' {
                let mut end = escape + 2;
                while end < self.pending.len() {
                    let byte = self.pending.as_bytes()[end];
                    if (0x40..=0x7e).contains(&byte) {
                        break;
                    }
                    end += 1;
                }
                if end >= self.pending.len() {
                    index = escape;
                    break;
                }
                index = end + 1;
                continue;
            }
            index = escape + 2;
        }
        self.pending = self.pending[index..].to_owned();
        self.enforce_pending_bound();
        SanitizedChunk {
            text: self.normalize_text(&text),
            prompt,
            prompt_tail: include_prompt_tail.then_some(prompt_tail),
        }
    }

    pub fn flush(&mut self) -> String {
        let text = if self.pending.starts_with('\x1b') {
            String::new()
        } else {
            self.pending.clone()
        };
        self.pending.clear();
        self.discard_mode = None;
        self.discard_osc_escape = false;
        self.tracking_prompt_tail = false;
        let normalized = self.normalize_text(&text);
        if self.trailing_carriage_return {
            self.trailing_carriage_return = false;
            format!("{normalized}\n")
        } else {
            normalized
        }
    }

    fn normalize_text(&mut self, text: &str) -> String {
        let mut complete = if self.trailing_carriage_return {
            format!("\r{text}")
        } else {
            text.to_owned()
        };
        self.trailing_carriage_return = false;
        if complete.ends_with('\r') {
            complete.pop();
            self.trailing_carriage_return = true;
        }
        normalize_terminal_text(&complete)
    }

    fn enforce_pending_bound(&mut self) {
        if self.pending.len() <= self.max_pending_bytes {
            return;
        }
        self.discard_mode = if self.pending.as_bytes().get(1) == Some(&b']') {
            Some(DiscardMode::Osc)
        } else {
            Some(DiscardMode::Csi)
        };
        self.pending.clear();
    }

    fn discard_prefix(&mut self, chunk: &str) -> String {
        let Some(mode) = self.discard_mode else {
            return chunk.to_owned();
        };
        let chars: Vec<char> = chunk.chars().collect();
        if mode == DiscardMode::Csi {
            for (index, ch) in chars.iter().enumerate() {
                if (0x40..=0x7e).contains(&(*ch as u32)) {
                    self.discard_mode = None;
                    return chars[index + 1..].iter().collect();
                }
            }
            return String::new();
        }
        let mut index = 0usize;
        if self.discard_osc_escape {
            self.discard_osc_escape = false;
            if chars.first() == Some(&'\\') {
                self.discard_mode = None;
                return chars[1..].iter().collect();
            }
        }
        while index < chars.len() {
            if chars[index] == '\x07' {
                self.discard_mode = None;
                return chars[index + 1..].iter().collect();
            }
            if chars[index] == '\x1b' {
                if chars.get(index + 1) == Some(&'\\') {
                    self.discard_mode = None;
                    return chars[index + 2..].iter().collect();
                }
                if index + 1 == chars.len() {
                    self.discard_osc_escape = true;
                }
            }
            index += 1;
        }
        String::new()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextSnapshot {
    pub text: String,
    pub truncated: bool,
}

/// Bounded scrollback retaining a suffix by both bytes and logical lines.
/// Eviction is UTF-8-boundary-safe; the truncation bit is sticky for snapshot
/// reads and is consumed by per-send reads.
pub struct BoundedTextBuffer {
    chunks: VecDeque<String>,
    bytes: usize,
    newlines: usize,
    max_bytes: usize,
    max_lines: Option<usize>,
    dropped: bool,
}

impl BoundedTextBuffer {
    pub fn new(max_bytes: usize, max_lines: Option<usize>) -> Self {
        Self {
            chunks: VecDeque::new(),
            bytes: 0,
            newlines: 0,
            max_bytes,
            max_lines,
            dropped: false,
        }
    }

    pub fn truncated(&self) -> bool {
        self.dropped
    }
    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    pub fn append(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.bytes += text.len();
        self.newlines += text.bytes().filter(|byte| *byte == b'\n').count();
        let chunk_count = self.chunks.len();
        if let Some(tail) = self.chunks.back_mut() {
            if chunk_count > 1 && tail.len() + text.len() <= COALESCED_CHUNK_UNITS {
                tail.push_str(text);
            } else {
                self.chunks.push_back(text.to_owned());
            }
        } else {
            self.chunks.push_back(text.to_owned());
        }
        while self.bytes > self.max_bytes || self.max_lines.is_some_and(|max| self.newlines >= max)
        {
            let Some(front) = self.chunks.front() else {
                break;
            };
            let first = front.chars().next().unwrap();
            let remove = first.len_utf8();
            if first == '\n' {
                self.newlines = self.newlines.saturating_sub(1);
            }
            self.bytes = self.bytes.saturating_sub(remove);
            self.dropped = true;
            let mut front = self.chunks.pop_front().unwrap();
            front = front.chars().skip(1).collect();
            if !front.is_empty() {
                self.chunks.push_front(front);
            }
        }
    }

    pub fn snapshot(&self) -> TextSnapshot {
        TextSnapshot {
            text: self.chunks.iter().cloned().collect(),
            truncated: self.dropped,
        }
    }

    pub fn consume(&mut self) -> TextSnapshot {
        let snapshot = self.snapshot();
        self.chunks.clear();
        self.bytes = 0;
        self.newlines = 0;
        self.dropped = false;
        snapshot
    }
}

pub fn utf8_tail(text: &str, max_bytes: usize) -> TextSnapshot {
    if text.len() <= max_bytes {
        return TextSnapshot {
            text: text.into(),
            truncated: false,
        };
    }
    let mut start = text.len().saturating_sub(max_bytes);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    TextSnapshot {
        text: text[start..].into(),
        truncated: true,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalWaitReason {
    Exact,
    InferredIdle,
    Timeout,
    SessionExit,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalSessionStatus {
    Running,
    Exited,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TerminalSendResult {
    pub viewport: String,
    pub wait_reason: TerminalWaitReason,
    pub session_status: TerminalSessionStatus,
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ForegroundObservation {
    pub process_group_id: u32,
    pub input_waiting: bool,
}

/// Pure readiness state machine for one submitted send. PTY providers feed it
/// sanitizer facts, silence time, and exact foreground observations; it owns
/// the externally visible settlement precedence.
pub struct SendReadiness {
    started: Instant,
    deadline: Duration,
    idle_silence: Duration,
    handoff_grace: Duration,
    prompt_tail_grace: Duration,
    exact_probe_after: Duration,
    prompt_seen_at: Option<Instant>,
    prompt_text_seen: bool,
    last_output_at: Instant,
    initial_foreground: Option<ForegroundObservation>,
    initial_foreground_left_wait: bool,
}

impl SendReadiness {
    pub fn new(config: &ResolvedTerminalConfig, now: Instant) -> Self {
        Self {
            started: now,
            deadline: Duration::from_millis(config.timeout_ms),
            idle_silence: Duration::from_millis(config.idle_silence_ms),
            handoff_grace: Duration::from_millis(config.handoff_grace_ms),
            prompt_tail_grace: Duration::from_millis(config.prompt_tail_grace_ms),
            exact_probe_after: Duration::from_millis(config.exact_probe_after_ms),
            prompt_seen_at: None,
            prompt_text_seen: false,
            last_output_at: now,
            initial_foreground: None,
            initial_foreground_left_wait: true,
        }
    }

    pub fn observe_output(&mut self, now: Instant, chunk: &SanitizedChunk) {
        if !chunk.text.is_empty() {
            self.last_output_at = now;
        }
        if chunk.prompt {
            self.prompt_seen_at = Some(now);
        }
        if chunk
            .prompt_tail
            .as_deref()
            .is_some_and(|tail| tail.contains(CONTROLLED_PROMPT))
        {
            self.prompt_text_seen = true;
        }
    }

    pub fn set_initial_foreground(&mut self, foreground: Option<ForegroundObservation>) {
        self.initial_foreground = foreground;
        self.initial_foreground_left_wait = foreground.is_none_or(|fg| !fg.input_waiting);
    }

    pub fn accepts_stdin_wait(&mut self, foreground: ForegroundObservation) -> bool {
        if Some(foreground.process_group_id)
            != self.initial_foreground.map(|fg| fg.process_group_id)
        {
            return foreground.input_waiting;
        }
        if !foreground.input_waiting {
            self.initial_foreground_left_wait = true;
        }
        foreground.input_waiting && self.initial_foreground_left_wait
    }

    /// Decide whether the send may settle. Exact foreground evidence wins once
    /// the exact-probe threshold passes; otherwise prompt, silence, handoff and
    /// prompt-tail timing produce the documented inferred-idle settlement.
    pub fn poll(
        &mut self,
        now: Instant,
        foreground: Option<ForegroundObservation>,
        session_exited: bool,
    ) -> Option<TerminalWaitReason> {
        if session_exited {
            return Some(TerminalWaitReason::SessionExit);
        }
        if now.duration_since(self.started) >= self.deadline {
            return Some(TerminalWaitReason::Timeout);
        }
        if now.duration_since(self.started) >= self.exact_probe_after
            && foreground.is_some_and(|foreground| self.accepts_stdin_wait(foreground))
        {
            return Some(TerminalWaitReason::Exact);
        }
        let silence = now.duration_since(self.last_output_at);
        if silence < self.idle_silence {
            return None;
        }
        let Some(prompt_at) = self.prompt_seen_at else {
            return Some(TerminalWaitReason::InferredIdle);
        };
        let handoff_done = now.duration_since(prompt_at) >= self.idle_silence + self.handoff_grace;
        if !handoff_done {
            return None;
        }
        if self.prompt_text_seen {
            return Some(TerminalWaitReason::InferredIdle);
        }
        let extension = if self.prompt_tail_grace.is_zero() {
            Duration::ZERO
        } else {
            self.prompt_tail_grace
        };
        if now.duration_since(prompt_at) >= self.idle_silence + self.handoff_grace + extension {
            Some(TerminalWaitReason::InferredIdle)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizer_removes_controls_and_detects_split_prompt_marker() {
        let mut sanitizer = TerminalSanitizer::new(1024);
        let first = sanitizer.push("abc\x1b]133;D;0");
        assert_eq!(first.text, "abc");
        assert!(!first.prompt);
        let second = sanitizer.push("\x07dsh> ");
        assert!(second.prompt);
        assert_eq!(second.text, "dsh> ");
    }

    #[test]
    fn sanitizer_normalizes_carriage_returns_across_chunks() {
        let mut sanitizer = TerminalSanitizer::new(1024);
        assert_eq!(sanitizer.push("one\r").text, "one");
        assert_eq!(sanitizer.push("\ntwo").text, "\ntwo");
    }

    #[test]
    fn bounded_buffer_evicts_utf8_suffix_and_marks_truncation() {
        let mut buffer = BoundedTextBuffer::new(3, None);
        buffer.append("éxy");
        let snapshot = buffer.snapshot();
        assert!(snapshot.truncated);
        assert!(snapshot.text.len() <= 3);
    }

    #[test]
    fn validation_rejects_inconsistent_bounds() {
        let mut config = TerminalBashConfig::default();
        config.max_read_bytes = 10;
        config.scrollback_max_bytes = 5;
        assert!(resolve_config(&config).is_err());
    }
}
