//! Opt-in request-preparation tmux-location context.
//!
//! Rust port of `packages/context/tmux-context/src/index.ts`. Eligible step
//! attempts append durable, source-attributed context naming the tmux session,
//! window, and pane this agent process runs in, plus the window's pane-tree
//! layout.
//!
//! Cross-lane facades (documented, narrow):
//! - [`TmuxShell`]: the `ctx.shell` executor surface reduced to the single
//!   read-only command execution this plugin composes.
//! - [`TmuxLogger`]: `ctx.logger` warnings.

use dsh_prelude::async_trait;

/// Cordis plugin name used by loader diagnostics.
pub const NAME: &str = "tmux-context";

/// Tab-separated tmux format fields, in query order. Layout (`window_layout`)
/// is the pane-tree description; pane/window pixel sizes are intentionally
/// excluded.
pub const TMUX_FIELDS: [&str; 8] = [
    "#{session_name}",
    "#{window_index}",
    "#{window_name}",
    "#{pane_index}",
    "#{pane_id}",
    "#{window_active}",
    "#{pane_active}",
    "#{window_layout}",
];

/// Field separator between tmux format fields. tmux does not interpret C
/// escapes in a format, so the literal two-character sequence `\t` is emitted
/// verbatim and split back out here.
pub const FIELD_SEP: &str = "\\t";

/// Prefix marking the volatile turn/step preamble line of a rendered reading.
pub const READING_PREFIX: &str = "tmux location (turn ";

/// Structured tmux location parsed from one `display-message` reading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TmuxLocation {
    pub session_name: String,
    pub window_index: String,
    pub window_name: String,
    pub pane_index: String,
    pub pane_id: String,
    pub window_active: String,
    pub pane_active: String,
    pub window_layout: String,
}

/// The exact shell command run for one location query. `$TMUX_PANE` alone is
/// insufficient: a terminal launched from a tmux shell inherits `$TMUX` and
/// `$TMUX_PANE` from that ancestor, so the command also compares the pane's
/// `#{pane_tty}` against this process's own controlling terminal; a genuine
/// pane owns this process's tty, an inherited environment names some other
/// pane's tty.
pub fn tmux_query_command(process_id: u32) -> String {
    let format = TMUX_FIELDS.join(FIELD_SEP);
    [
        "[ -n \"$TMUX_PANE\" ] || exit 1".to_string(),
        format!("self_tty=$(ps -o tty= -p {process_id} | tr -d ' ')"),
        "[ -n \"$self_tty\" ] || exit 1".to_string(),
        "pane_tty=$(tmux display-message -t \"$TMUX_PANE\" -p '#{pane_tty}') || exit 1".to_string(),
        "[ \"$pane_tty\" = \"/dev/$self_tty\" ] || exit 1".to_string(),
        format!("exec tmux display-message -t \"$TMUX_PANE\" -p '{format}'"),
    ]
    .join("\n")
}

/// Parse one `display-message` reading line into a location. Returns `None`
/// for a nonzero-shaped row, the wrong field count, or an empty pane id.
pub fn parse_tmux_reading(stdout_first_line: &str) -> Option<TmuxLocation> {
    let parts: Vec<&str> = stdout_first_line.split(FIELD_SEP).collect();
    if parts.len() != TMUX_FIELDS.len() {
        return None;
    }
    if parts[4].is_empty() {
        return None;
    }
    Some(TmuxLocation {
        session_name: parts[0].to_string(),
        window_index: parts[1].to_string(),
        window_name: parts[2].to_string(),
        pane_index: parts[3].to_string(),
        pane_id: parts[4].to_string(),
        window_active: parts[5].to_string(),
        pane_active: parts[6].to_string(),
        window_layout: parts[7].to_string(),
    })
}

/// Render the stable tmux state block: the part of a reading compared for
/// change suppression. It excludes the turn preamble so re-injection is
/// driven only by tmux state, not by loop position.
pub fn render_state(location: &TmuxLocation) -> String {
    format!(
        "session {}, window {} {}, pane {} {}\nwindow active={}, pane active={}, layout {}",
        location.session_name,
        location.window_index,
        dsh_prelude::serde_json::to_string(&location.window_name)
            .expect("string serialization is total"),
        location.pane_index,
        location.pane_id,
        location.window_active,
        location.pane_active,
        location.window_layout,
    )
}

/// Render the full durable reading, including the volatile turn preamble.
pub fn render_reading(location: &TmuxLocation, turn: u64) -> String {
    format!("{READING_PREFIX}{turn}):\n{}", render_state(location))
}

/// The `tmuxContext` projection fold (stateVersion 1): the stable state
/// block of this plugin's latest durable injection, or `None` when the
/// session has none. `text` is the first text block of a `user/message` whose
/// source kind is `tmux-context`; `time` is the event timestamp.
pub fn tmux_context_projection_apply(
    state: Option<TmuxContextState>,
    source_kind: &str,
    text: Option<&str>,
    time: f64,
) -> Option<TmuxContextState> {
    if source_kind != NAME {
        return state;
    }
    let text = text?;
    let stable_state = match text.find('\n') {
        Some(newline) => &text[newline + 1..],
        None => "",
    };
    Some(TmuxContextState {
        state: stable_state.to_string(),
        time,
    })
}

/// Projection state: the stable injected state plus its event time.
#[derive(Debug, Clone, PartialEq)]
pub struct TmuxContextState {
    pub state: String,
    pub time: f64,
}

/// Reject refresh intervals that cannot represent an exact elapsed-
/// millisecond threshold.
pub fn validate_refresh_interval(refresh_interval_ms: Option<u64>) -> Result<(), String> {
    // Rust u64 cannot represent the negative/fractional values the TypeScript
    // validator rejects; the parser boundary enforces nonnegative integers.
    let _ = refresh_interval_ms;
    Ok(())
}

/// Narrow cross-lane facade for the shell executor surface.
#[async_trait]
pub trait TmuxShell: Send + Sync {
    /// Run one read-only command; returns exit code and first stdout line.
    /// Rejections (policy denials, timeouts, aborts) are errors here.
    async fn run_readonly(&self, command: &str) -> Result<(i32, String), String>;
}

/// Narrow cross-lane facade for `ctx.logger` warnings.
pub trait TmuxLogger: Send + Sync {
    fn warn(&self, message: &str);
}

/// Read this process's tmux location through the shell seam, or `None` when
/// this process is not genuinely running inside a tmux pane or the query
/// fails. The location is optional context, so an executor rejection is a
/// failed query, not a turn failure: it is contained and reported as a
/// warning.
pub async fn query_tmux_location(
    shell: &dyn TmuxShell,
    logger: &dyn TmuxLogger,
    process_id: u32,
) -> Option<TmuxLocation> {
    let command = tmux_query_command(process_id);
    let (exit_code, stdout) = match shell.run_readonly(&command).await {
        Ok(result) => result,
        Err(message) => {
            logger.warn(&format!(
                "tmux location query failed: {message}; injecting no location this turn"
            ));
            return None;
        }
    };
    if exit_code != 0 {
        return None;
    }
    let first_line = stdout.split('\n').next().unwrap_or("");
    parse_tmux_reading(first_line)
}

/// The pre-step injection decision, pure of event wiring: given the previous
/// projection state, the refresh floor, the queried location, and the current
/// turn, decide the message text to prepend (if any).
///
/// Returns `None` when injection is suppressed — by the refresh interval,
/// by an unchanged state, or by a failed query.
pub fn injection_decision(
    previous: Option<&TmuxContextState>,
    refresh_interval_ms: Option<u64>,
    now_ms: f64,
    location: Option<&TmuxLocation>,
    turn: u64,
) -> Option<String> {
    if let Some(interval) = refresh_interval_ms {
        if interval > 0 {
            if let Some(previous) = previous {
                if now_ms >= previous.time && now_ms - previous.time < interval as f64 {
                    return None;
                }
            }
        }
    }
    let location = location?;
    let state = render_state(location);
    if let Some(previous) = previous {
        if previous.state == state {
            return None;
        }
    }
    Some(render_reading(location, turn))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn location() -> TmuxLocation {
        parse_tmux_reading("main\\t1\\teditor\\t0\\t%3\\t1\\t1\\tabcd,200x50,0,0,1")
            .expect("valid reading")
    }

    #[test]
    fn parses_tab_separated_reading() {
        let parsed = location();
        assert_eq!(parsed.session_name, "main");
        assert_eq!(parsed.pane_id, "%3");
        assert_eq!(parsed.window_layout, "abcd,200x50,0,0,1");
    }

    #[test]
    fn rejects_malformed_readings() {
        assert!(parse_tmux_reading("only\\ttwo").is_none());
        assert!(parse_tmux_reading("a\\tb\\tc\\td\\t\\tf\\tg\\th").is_none());
    }

    #[test]
    fn renders_stable_state_and_reading() {
        let parsed = location();
        let state = render_state(&parsed);
        assert!(state.starts_with("session main, window 1 \"editor\", pane 0 %3\n"));
        assert!(state.contains("layout abcd,200x50,0,0,1"));
        let reading = render_reading(&parsed, 4);
        assert!(reading.starts_with("tmux location (turn 4):\n"));
        assert!(reading.ends_with(&state));
    }

    #[test]
    fn projection_extracts_stable_state() {
        let state = tmux_context_projection_apply(
            None,
            NAME,
            Some("tmux location (turn 1):\nSTABLE"),
            100.0,
        );
        assert_eq!(state.as_ref().map(|s| s.state.as_str()), Some("STABLE"));
        let unchanged =
            tmux_context_projection_apply(state.clone(), "other-source", Some("x\ny"), 200.0);
        assert_eq!(unchanged, state);
    }

    #[test]
    fn injection_suppression_rules() {
        let parsed = location();
        // No previous: injects.
        assert!(injection_decision(None, None, 0.0, Some(&parsed), 1).is_some());
        // Unchanged state: suppresses.
        let previous = TmuxContextState {
            state: render_state(&parsed),
            time: 0.0,
        };
        assert!(injection_decision(Some(&previous), None, 10.0, Some(&parsed), 2).is_none());
        // Refresh interval not elapsed: suppresses even with a changed pane.
        let mut moved = parsed.clone();
        moved.pane_index = "9".to_string();
        assert!(
            injection_decision(Some(&previous), Some(1000.0 as u64), 500.0, Some(&moved), 2)
                .is_none()
        );
        // Elapsed: injects.
        assert!(injection_decision(Some(&previous), Some(1000), 2000.0, Some(&moved), 2).is_some());
        // Failed query: never injects.
        assert!(injection_decision(None, None, 0.0, None, 1).is_none());
    }
}
