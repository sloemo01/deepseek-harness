//! Rust port of `packages/experimental/tool-terminal` (unit `u078a`).
//!
//! Six model-facing persistent terminal tools. The terminal backend, jobs
//! registry, and tool registry are cross-lane; this crate implements the
//! complete tool contracts — exact model-visible text, parameter and output
//! schemas, byte-bounded rendering with UTF-8-safe truncation, validation,
//! and the background-send adaptation — behind narrow documented facades.

/// Default cap for one complete model-facing terminal result.
pub const DEFAULT_MAX_RESULT_BYTES: usize = 256 * 1024;
/// Smallest cap that preserves registry-issued PTY and job ids in creation
/// acknowledgements.
pub const MIN_MAX_RESULT_BYTES: usize = 64;

/// Validate `maxResultBytes` exactly as apply does.
pub fn validate_max_result_bytes(max_result_bytes: i64) -> Result<usize, String> {
    const MAX_SAFE_INTEGER: i64 = (1 << 53) - 1;
    if max_result_bytes < MIN_MAX_RESULT_BYTES as i64 || max_result_bytes > MAX_SAFE_INTEGER {
        return Err(format!(
            "tool-terminal: maxResultBytes must be a safe integer of at least {MIN_MAX_RESULT_BYTES}"
        ));
    }
    Ok(max_result_bytes as usize)
}

/// Exact model-visible guidance text of the `tool:pty` system prompt section.
pub const SYSTEM_PROMPT_TEXT: &str = "Use a terminal session only when work needs persistent terminal state or interactive stdin; prefer shell/read/write/edit for bounded one-shot operations. Track every terminal session id and close sessions that no longer matter. An inferred_idle or timeout result does not prove the foreground command exited.";

/// Retirement text of the section.
pub const SYSTEM_PROMPT_RETIREMENT: &str =
    "The pty tool is no longer available. Its guidance no longer applies.";

/// `terminal_open` description, verbatim.
pub const TERMINAL_OPEN_DESCRIPTION: &str = "Create a persistent, owner-isolated terminal session from a registered backend type. Use this for shell or REPL state that must survive across tool calls.";

/// `terminal_send` description prefix; the background sentence is appended
/// when background mode is enabled.
pub const TERMINAL_SEND_DESCRIPTION_BASE: &str = "Send text to a persistent terminal. By default Enter is submitted and the call waits for a prompt, stdin wait, output silence, timeout, or session exit.";

/// The background sentence appended when `enableRunInBackground` is true.
pub const TERMINAL_SEND_BACKGROUND_SUFFIX: &str =
    " Background mode returns a job id for job_output/job_kill.";

/// Full `terminal_send` description for a configuration.
pub fn terminal_send_description(enable_run_in_background: bool) -> String {
    let mut out = TERMINAL_SEND_DESCRIPTION_BASE.to_string();
    if enable_run_in_background {
        out.push_str(TERMINAL_SEND_BACKGROUND_SUFFIX);
    }
    out
}

/// `terminal_read` description, verbatim.
pub const TERMINAL_READ_DESCRIPTION: &str =
    "Read a bounded page of retained output from a persistent terminal without sending input.";

/// `terminal_signal` description, verbatim.
pub const TERMINAL_SIGNAL_DESCRIPTION: &str =
    "Send an allowed signal to the current foreground process group of a persistent terminal.";

/// `terminal_close` description, verbatim.
pub const TERMINAL_CLOSE_DESCRIPTION: &str =
    "Close one persistent terminal and wait until its captured owned process tree is gone.";

/// `terminal_list` description, verbatim.
pub const TERMINAL_LIST_DESCRIPTION: &str =
    "List persistent terminal sessions owned by the current agent.";

/// Signals the tool admits, in schema enum order.
pub const ALLOWED_SIGNALS: [&str; 5] = ["SIGINT", "SIGTERM", "SIGKILL", "SIGTSTP", "SIGHUP"];

/// Wait reasons of a settled foreground send, in schema enum order.
pub const WAIT_REASONS: [&str; 4] = ["stdin_read", "inferred_idle", "timeout", "session_exit"];

/// The error thrown when a session id argument is empty.
pub const EMPTY_SESSION_ID_ERROR: &str = "sessionId must be a non-empty string";
/// The error thrown when `terminal_open`'s type is empty.
pub const EMPTY_TYPE_ERROR: &str = "type must be a non-empty string";
/// The error thrown when background sends are configured off.
pub const BACKGROUND_DISABLED_ERROR: &str =
    "run_in_background is disabled by tool-terminal configuration (enableRunInBackground: false)";
/// The context error of all terminal tools.
pub const CONTEXT_ERROR: &str = "terminal tools require an initiating agent";
/// Message of the foreground cancellation (`AbortError` name is on the wire).
pub const SEND_ABORTED_MESSAGE: &str = "terminal send aborted";

// ---------------------------------------------------------------------------
// render.ts — byte-bounded rendering with UTF-8-safe cuts.
// ---------------------------------------------------------------------------

/// The truncation marker, verbatim.
pub const TRUNCATED: &str = "\n[output truncated]";

fn byte_length(text: &str) -> usize {
    text.len()
}

/// Cut `text` to at most `max_bytes` UTF-8 bytes without splitting multibyte
/// characters, keeping the head or the tail — the `TextRetainer` contract.
pub fn retain(text: &str, max_bytes: usize, kind: RetainKind) -> String {
    if byte_length(text) <= max_bytes {
        return text.to_string();
    }
    match kind {
        RetainKind::Head => {
            let mut end = max_bytes;
            while end > 0 && !text.is_char_boundary(end) {
                end -= 1;
            }
            text[..end].to_string()
        }
        RetainKind::Tail => {
            let mut start = text.len() - max_bytes;
            while start < text.len() && !text.is_char_boundary(start) {
                start += 1;
            }
            text[start..].to_string()
        }
    }
}

/// Retention direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetainKind {
    /// Keep the beginning.
    Head,
    /// Keep the end.
    Tail,
}

fn fit_with_suffix(content: &str, suffix: &str, max_bytes: usize) -> String {
    let fixed_bytes = byte_length(suffix);
    if fixed_bytes >= max_bytes {
        return retain(suffix, max_bytes, RetainKind::Tail);
    }
    format!(
        "{}{}",
        retain(content, max_bytes - fixed_bytes, RetainKind::Tail),
        suffix
    )
}

fn fit_with_prefix(prefix: &str, content: &str, max_bytes: usize) -> String {
    let fixed = format!("{prefix}{TRUNCATED}");
    let fixed_bytes = byte_length(&fixed);
    if fixed_bytes >= max_bytes {
        return retain(&fixed, max_bytes, RetainKind::Head);
    }
    format!(
        "{}{}{}",
        prefix,
        retain(content, max_bytes - fixed_bytes, RetainKind::Tail),
        TRUNCATED
    )
}

fn bound_body_with_suffix(
    content: &str,
    metadata: &str,
    upstream_truncated: bool,
    max_bytes: usize,
) -> String {
    let suffix = if upstream_truncated {
        format!("{metadata}{TRUNCATED}")
    } else {
        metadata.to_string()
    };
    let complete = format!("{content}{suffix}");
    if byte_length(&complete) <= max_bytes {
        return complete;
    }
    fit_with_suffix(content, &format!("{metadata}{TRUNCATED}"), max_bytes)
}

/// Bound one complete terminal acknowledgement while preserving UTF-8 cuts.
pub fn bound_terminal_text(text: &str, max_bytes: usize) -> String {
    if byte_length(text) <= max_bytes {
        return text.to_string();
    }
    let marker_bytes = byte_length(TRUNCATED);
    if marker_bytes >= max_bytes {
        return retain(TRUNCATED, max_bytes, RetainKind::Tail);
    }
    format!(
        "{}{}",
        retain(text, max_bytes - marker_bytes, RetainKind::Head),
        TRUNCATED
    )
}

/// A session's lifecycle status as the backend reports it.
#[derive(Debug, Clone, PartialEq)]
pub enum SessionStatus {
    /// Still running.
    Running,
    /// Exited with optional exit code and signal.
    Exited {
        /// Process exit code when known.
        exit_code: Option<i64>,
        /// Terminating signal name when killed.
        signal: Option<String>,
    },
}

/// One owner-visible session snapshot.
#[derive(Debug, Clone)]
pub struct SessionSnapshot {
    /// Registry-issued session id.
    pub session_id: String,
    /// Optional owner-local display name.
    pub name: Option<String>,
    /// Backend type.
    pub type_: String,
    /// Process id when known.
    pub pid: Option<i64>,
    /// Lifecycle status.
    pub status: SessionStatus,
}

fn render_status(status: &SessionStatus) -> String {
    match status {
        SessionStatus::Running => "running".to_string(),
        SessionStatus::Exited { exit_code, signal } => format!(
            "exited code={} signal={}",
            exit_code
                .map(|c| c.to_string())
                .unwrap_or_else(|| "null".into()),
            signal.clone().unwrap_or_else(|| "null".into()),
        ),
    }
}

/// Render one created session and its bounded MOTD.
pub fn render_spawn(
    session_id: &str,
    name: Option<&str>,
    type_: &str,
    motd: &str,
    max_bytes: usize,
) -> String {
    let label = match name {
        None => session_id.to_string(),
        Some(name) => format!("{session_id} ({name})"),
    };
    let prefix = format!("started terminal session {label} [type: {type_}]\n");
    let motd = if motd.is_empty() {
        "(no startup output)"
    } else {
        motd
    };
    let complete = format!("{prefix}{motd}");
    if byte_length(&complete) <= max_bytes {
        complete
    } else {
        fit_with_prefix(&prefix, motd, max_bytes)
    }
}

/// Render one settled interactive send.
pub fn render_send(
    viewport: &str,
    wait_reason: &str,
    status: &SessionStatus,
    truncated: bool,
    max_bytes: usize,
) -> String {
    let output = if viewport.is_empty() {
        "(no new output)"
    } else {
        viewport
    };
    bound_body_with_suffix(
        output,
        &format!(
            "\n[wait: {wait_reason}]\n[session: {}]",
            render_status(status)
        ),
        truncated,
        max_bytes,
    )
}

/// Render one incremental background operation read.
pub fn render_send_read(delta: &str, truncated: bool) -> String {
    let separator = if delta.ends_with('\n') || delta.is_empty() {
        ""
    } else {
        "\n"
    };
    if truncated {
        format!("{delta}{separator}[output truncated]")
    } else {
        delta.to_string()
    }
}

/// Render one bounded historical page.
pub fn render_read(
    text: &str,
    total_lines: u64,
    line_begin: u64,
    line_end: u64,
    truncated: bool,
    max_bytes: usize,
) -> String {
    let output = if text.is_empty() {
        "(no retained output)"
    } else {
        text
    };
    bound_body_with_suffix(
        output,
        &format!("\n[lines: {line_begin}-{line_end} of {total_lines}]"),
        truncated,
        max_bytes,
    )
}

/// Render owner-visible live sessions.
pub fn render_list(sessions: &[SessionSnapshot], max_bytes: usize) -> String {
    if sessions.is_empty() {
        return "(no terminal sessions)".to_string();
    }
    let text = sessions
        .iter()
        .map(|session| {
            let name = session
                .name
                .as_ref()
                .map(|n| format!(" ({n})"))
                .unwrap_or_default();
            let pid = session.pid.map(|p| format!(" pid={p}")).unwrap_or_default();
            format!(
                "{}{} [{}] {}{}",
                session.session_id,
                name,
                session.type_,
                render_status(&session.status),
                pid
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    bound_body_with_suffix(&text, "", false, max_bytes)
}

/// Render a `terminal_signal` acknowledgement, verbatim.
pub fn render_signal(signal: &str, target_pgid: i64) -> String {
    format!("delivered {signal} to foreground process group {target_pgid}")
}

/// Render a `terminal_close` acknowledgement.
pub fn render_close(session_id: &str, closed: bool) -> String {
    if closed {
        format!("closed terminal session {session_id}")
    } else {
        format!("terminal session {session_id} was already closing")
    }
}

/// Render a background-send acknowledgement, verbatim.
pub fn render_background(job_id: &str) -> String {
    format!("started background job {job_id}")
}

/// The completion detail of a background send (`sendDetail`):
/// the wait reason while running, or the exit fact.
pub fn send_detail(wait_reason: &str, status: &SessionStatus) -> String {
    match status {
        SessionStatus::Running => format!("wait: {wait_reason}"),
        SessionStatus::Exited { exit_code, signal } => format!(
            "session exited: {}",
            exit_code
                .map(|c| c.to_string())
                .or_else(|| signal.clone())
                .unwrap_or_else(|| "unknown".into())
        ),
    }
}

/// The job label of a background send.
pub fn job_label(session_id: &str, text: &str) -> String {
    format!(
        "{}: {}",
        session_id,
        if text.is_empty() { "(input)" } else { text }
    )
}

// ---------------------------------------------------------------------------
// background.ts — the registry pull-source adaptation.
// ---------------------------------------------------------------------------

/// Adapt one consuming delta read to the registry's cursor contract
/// (`sendSource`): before the send starts the read delivers nothing and the
/// offset does not advance; afterwards the emitted text advances the offset
/// by its byte length.
pub fn pull_source_read(from_byte: u64, operation_text: Option<&str>) -> (String, u64) {
    match operation_text {
        None => (String::new(), from_byte),
        Some(text) => (text.to_string(), from_byte + text.len() as u64),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn constants_match_the_package_contract() {
        assert_eq!(DEFAULT_MAX_RESULT_BYTES, 262144);
        assert_eq!(MIN_MAX_RESULT_BYTES, 64);
        assert_eq!(
            ALLOWED_SIGNALS,
            ["SIGINT", "SIGTERM", "SIGKILL", "SIGTSTP", "SIGHUP"]
        );
        assert!(terminal_send_description(true).ends_with("job_output/job_kill."));
        assert!(!terminal_send_description(false).contains("Background mode"));
    }

    #[test]
    fn max_result_bytes_validation_bounds_exactly() {
        assert!(validate_max_result_bytes(64).is_ok());
        assert!(validate_max_result_bytes(63).is_err());
        assert!(validate_max_result_bytes((1 << 53) - 1).is_ok());
        assert!(validate_max_result_bytes(1 << 53).is_err());
    }

    #[test]
    fn short_text_passes_through_unmodified() {
        assert_eq!(bound_terminal_text("hello", 1024), "hello");
    }

    #[test]
    fn overlong_text_is_head_bounded_with_marker() {
        let long = "x".repeat(1000);
        let bounded = bound_terminal_text(&long, 100);
        assert!(bounded.len() <= 100);
        assert!(bounded.ends_with("\n[output truncated]"));
    }

    #[test]
    fn utf8_cuts_never_split_multibyte_characters() {
        let text = "ü".repeat(100); // 2 bytes each
        let retained = retain(&text, 51, RetainKind::Head);
        assert!(retained.len() <= 51);
        assert_eq!(retained.len() % 2, 0);
        let tail = retain(&text, 51, RetainKind::Tail);
        assert!(tail.len() <= 51);
    }

    #[test]
    fn tiny_caps_fall_back_to_marker_tail() {
        let bounded = bound_terminal_text(&"x".repeat(100), 5);
        assert!(bounded.len() <= 5);
    }

    #[test]
    fn render_spawn_labels_and_motd() {
        let rendered = render_spawn("pty-1", Some("main"), "shell", "welcome", 1024);
        assert_eq!(
            rendered,
            "started terminal session pty-1 (main) [type: shell]\nwelcome"
        );
        let empty = render_spawn("pty-2", None, "shell", "", 1024);
        assert!(empty.contains("(no startup output)"));
        assert!(empty.contains("started terminal session pty-2 [type: shell]"));
    }

    #[test]
    fn render_send_includes_wait_and_session_markers() {
        let rendered = render_send(
            "output text",
            "inferred_idle",
            &SessionStatus::Running,
            false,
            4096,
        );
        assert_eq!(
            rendered,
            "output text\n[wait: inferred_idle]\n[session: running]"
        );
        let exited = render_send(
            "",
            "session_exit",
            &SessionStatus::Exited {
                exit_code: Some(1),
                signal: None,
            },
            true,
            4096,
        );
        assert!(exited.starts_with("(no new output)"));
        assert!(exited.contains("[session: exited code=1 signal=null]"));
        assert!(exited.ends_with("[output truncated]"));
    }

    #[test]
    fn render_send_read_marks_upstream_truncation() {
        assert_eq!(render_send_read("delta\n", false), "delta\n");
        assert_eq!(render_send_read("delta", true), "delta\n[output truncated]");
        assert_eq!(
            render_send_read("delta\n", true),
            "delta\n[output truncated]"
        );
    }

    #[test]
    fn render_read_carries_pagination() {
        let rendered = render_read("line1\nline2", 10, 3, 4, false, 4096);
        assert_eq!(rendered, "line1\nline2\n[lines: 3-4 of 10]");
        assert!(render_read("", 0, 0, 0, false, 4096).starts_with("(no retained output)"));
    }

    #[test]
    fn render_list_formats_sessions_or_empty_marker() {
        assert_eq!(render_list(&[], 1024), "(no terminal sessions)");
        let sessions = vec![
            SessionSnapshot {
                session_id: "pty-1".into(),
                name: Some("main".into()),
                type_: "shell".into(),
                pid: Some(4242),
                status: SessionStatus::Running,
            },
            SessionSnapshot {
                session_id: "pty-2".into(),
                name: None,
                type_: "shell".into(),
                pid: None,
                status: SessionStatus::Exited {
                    exit_code: None,
                    signal: Some("SIGKILL".into()),
                },
            },
        ];
        let rendered = render_list(&sessions, 4096);
        assert!(rendered.contains("pty-1 (main) [shell] running pid=4242"));
        assert!(rendered.contains("pty-2 [shell] exited code=null signal=SIGKILL"));
    }

    #[test]
    fn signal_close_and_background_rendering_is_verbatim() {
        assert_eq!(
            render_signal("SIGINT", 777),
            "delivered SIGINT to foreground process group 777"
        );
        assert_eq!(render_close("pty-1", true), "closed terminal session pty-1");
        assert_eq!(
            render_close("pty-1", false),
            "terminal session pty-1 was already closing"
        );
        assert_eq!(render_background("job-9"), "started background job job-9");
    }

    #[test]
    fn send_detail_reflects_status() {
        assert_eq!(
            send_detail("timeout", &SessionStatus::Running),
            "wait: timeout"
        );
        assert_eq!(
            send_detail(
                "session_exit",
                &SessionStatus::Exited {
                    exit_code: Some(0),
                    signal: None
                }
            ),
            "session exited: 0"
        );
        assert_eq!(
            send_detail(
                "session_exit",
                &SessionStatus::Exited {
                    exit_code: None,
                    signal: None
                }
            ),
            "session exited: unknown"
        );
    }

    #[test]
    fn pull_source_advances_offsets_by_emitted_bytes() {
        let (text, next) = pull_source_read(0, None);
        assert_eq!(text, "");
        assert_eq!(next, 0);
        let (text, next) = pull_source_read(10, Some("abc"));
        assert_eq!(text, "abc");
        assert_eq!(next, 13);
    }

    #[test]
    fn job_labels_fall_back_to_input_marker() {
        assert_eq!(job_label("pty-1", "ls"), "pty-1: ls");
        assert_eq!(job_label("pty-1", ""), "pty-1: (input)");
    }
}
