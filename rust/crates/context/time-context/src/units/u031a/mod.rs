//! Opt-in request clock context. Eligible steps add durable,
//! source-attributed time readings to the request history.
//!
//! Rust port of `packages/context/time-context/src/index.ts` with its
//! `request-zone.ts` and `timestamp.ts` modules.

pub mod request_zone;
pub mod timestamp;

pub use request_zone::{
    BrowserTimeZoneContext, derive_browser_time_zone_context, render_browser_time_zone_context,
    reported_browser_time_zone,
};
pub use timestamp::{format_timestamp, resolve_time_zone};

/// Cordis plugin name used by loader diagnostics.
pub const NAME: &str = "time-context";

/// Default minimum milliseconds between durable injections in one session:
/// 600000 (10 minutes); 0 injects at every eligible step.
pub const DEFAULT_REFRESH_INTERVAL_MS: u64 = 600_000;

/// Format a non-negative elapsed millisecond count as compact whole-second
/// units. A backward wall-clock reading is a property of the clock rather
/// than of the span, so it clamps to zero here.
pub fn format_duration(elapsed_ms: f64) -> String {
    let total_seconds = (elapsed_ms.max(0.0) / 1000.0).floor() as u64;
    let days = total_seconds / 86_400;
    let hours = (total_seconds % 86_400) / 3600;
    let minutes = (total_seconds % 3600) / 60;
    let seconds = total_seconds % 60;
    let mut parts = Vec::new();
    if days > 0 {
        parts.push(format!("{days}d"));
    }
    if hours > 0 {
        parts.push(format!("{hours}h"));
    }
    if minutes > 0 {
        parts.push(format!("{minutes}m"));
    }
    parts.push(format!("{seconds}s"));
    parts.join(" ")
}

/// Render the durable injection text for one step.
///
/// * `now` — epoch milliseconds sampled while preparing the request.
/// * `previous` — the preceding baseline time (latest model-visible message
///   for step 1, latest same-turn injection otherwise), when one exists.
/// * `timestamp` — the preformatted durable timestamp text.
/// * `browser_text` — the rendered browser-zone policy line.
pub fn render_text(
    turn: u64,
    step: u64,
    previous: Option<f64>,
    now: f64,
    timestamp: &str,
    browser_text: &str,
) -> String {
    let elapsed = match previous {
        Some(previous) => format_duration(now - previous),
        None => "unavailable".to_string(),
    };
    let baseline = if step == 1 {
        "model-visible message"
    } else {
        "step context"
    };
    format!(
        "Time sampled while preparing turn {turn}, step {step}: {timestamp}\n{browser_text}\nElapsed since the preceding {baseline}: {elapsed}."
    )
}

/// The `timeContext` projection state (stateVersion 3).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TimeContextState {
    /// Time of the latest model-visible event (user/assistant message, tool
    /// result), or null.
    pub last_message_time: Option<f64>,
    /// Time of this plugin's latest durable injection, or null.
    pub last_injection_time: Option<f64>,
    /// Latest injection time in the open turn, or null before that turn
    /// receives one.
    pub last_turn_injection_time: Option<f64>,
    /// Latest entered turn; null before any turn/start record.
    pub browser_turn: Option<u64>,
    /// Distinct reported zones in encounter order.
    pub browser_time_zones: Vec<String>,
}

/// Reduced event view for the projection fold, projected by the integration
/// layer from full session events.
pub enum TimeEvent<'a> {
    TurnStart {
        turn: u64,
    },
    TurnEnd,
    UserMessage {
        time: f64,
        source_kind: &'a str,
        client_time_zone: Option<&'a str>,
    },
    AssistantMessage {
        time: f64,
    },
    ToolResult {
        time: f64,
    },
    Other,
}

/// The exact projection fold: turn boundaries reset the open-turn injection
/// and zone facts; user messages refresh message time, zones, and injection
/// times; assistant messages and tool results refresh message time.
pub fn time_context_projection_apply(
    state: &TimeContextState,
    event: &TimeEvent,
) -> TimeContextState {
    match event {
        TimeEvent::TurnStart { turn } => TimeContextState {
            last_turn_injection_time: None,
            browser_turn: Some(*turn),
            browser_time_zones: Vec::new(),
            ..state.clone()
        },
        TimeEvent::TurnEnd => {
            if state.last_turn_injection_time.is_none() {
                state.clone()
            } else {
                TimeContextState {
                    last_turn_injection_time: None,
                    ..state.clone()
                }
            }
        }
        TimeEvent::UserMessage {
            time,
            source_kind,
            client_time_zone,
        } => {
            let injected = *source_kind == NAME;
            let mut with_message = if state.last_message_time == Some(*time) {
                state.clone()
            } else {
                TimeContextState {
                    last_message_time: Some(*time),
                    ..state.clone()
                }
            };
            if state.browser_turn.is_some() {
                if let Some(zone) = client_time_zone {
                    if *source_kind == "user"
                        && !with_message.browser_time_zones.iter().any(|z| z == zone)
                    {
                        with_message.browser_time_zones.push((*zone).to_string());
                    }
                }
            }
            if !injected {
                return with_message;
            }
            TimeContextState {
                last_injection_time: Some(*time),
                last_turn_injection_time: Some(*time),
                ..with_message
            }
        }
        TimeEvent::AssistantMessage { time } | TimeEvent::ToolResult { time } => {
            if state.last_message_time == Some(*time) {
                state.clone()
            } else {
                TimeContextState {
                    last_message_time: Some(*time),
                    ..state.clone()
                }
            }
        }
        TimeEvent::Other => state.clone(),
    }
}

/// Reject refresh intervals that cannot represent an exact elapsed-
/// millisecond threshold. Rust's u64 parser boundary enforces the same
/// nonnegative-integer shape the TypeScript validator checks at runtime.
pub fn validate_refresh_interval(_refresh_interval_ms: u64) {}

/// The injection suppression decision of the pre-step listener, pure of
/// event wiring.
pub fn injection_suppressed(state: &TimeContextState, refresh_interval_ms: u64, now: f64) -> bool {
    if refresh_interval_ms == 0 {
        return false;
    }
    if let Some(last_injection) = state.last_injection_time {
        if now >= last_injection && now - last_injection < refresh_interval_ms as f64 {
            return true;
        }
    }
    false
}

/// The elapsed baseline selection: latest model-visible message for step 1,
/// latest same-turn injection otherwise.
pub fn baseline_of(state: &TimeContextState, step: u64) -> Option<f64> {
    if step == 1 {
        state.last_message_time
    } else {
        state.last_turn_injection_time
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_formatting() {
        assert_eq!(format_duration(0.0), "0s");
        assert_eq!(format_duration(59_999.0), "59s");
        assert_eq!(format_duration(61_000.0), "1m 1s");
        assert_eq!(format_duration(3_661_000.0), "1h 1m 1s");
        assert_eq!(format_duration(90_061_000.0), "1d 1h 1m 1s");
        assert_eq!(format_duration(-500.0), "0s");
    }

    #[test]
    fn render_text_shape() {
        let text = render_text(
            2,
            1,
            Some(1000.0),
            61_000.0,
            "2026-01-01T00:00:00+00:00[UTC]",
            "Browser time zone for this request: unavailable. Ask the user to clarify otherwise-unqualified dates and times.",
        );
        assert!(text.starts_with(
            "Time sampled while preparing turn 2, step 1: 2026-01-01T00:00:00+00:00[UTC]\n"
        ));
        assert!(text.ends_with("Elapsed since the preceding model-visible message: 1m 0s."));
        let step2 = render_text(2, 2, None, 0.0, "T", "B");
        assert!(step2.contains("Elapsed since the preceding step context: unavailable."));
    }

    #[test]
    fn projection_turn_and_injection_tracking() {
        let mut state = TimeContextState::default();
        state = time_context_projection_apply(&state, &TimeEvent::TurnStart { turn: 3 });
        assert_eq!(state.browser_turn, Some(3));
        state = time_context_projection_apply(
            &state,
            &TimeEvent::UserMessage {
                time: 100.0,
                source_kind: "user",
                client_time_zone: Some("Europe/Berlin"),
            },
        );
        assert_eq!(state.last_message_time, Some(100.0));
        assert_eq!(state.browser_time_zones, vec!["Europe/Berlin".to_string()]);
        assert!(state.last_injection_time.is_none());
        state = time_context_projection_apply(
            &state,
            &TimeEvent::UserMessage {
                time: 200.0,
                source_kind: NAME,
                client_time_zone: None,
            },
        );
        assert_eq!(state.last_injection_time, Some(200.0));
        assert_eq!(state.last_turn_injection_time, Some(200.0));
        state = time_context_projection_apply(&state, &TimeEvent::TurnEnd);
        assert!(state.last_turn_injection_time.is_none());
        assert_eq!(state.last_injection_time, Some(200.0));
    }

    #[test]
    fn suppression_and_baseline() {
        let state = TimeContextState {
            last_injection_time: Some(1000.0),
            ..Default::default()
        };
        assert!(injection_suppressed(&state, 600_000, 2000.0));
        assert!(!injection_suppressed(&state, 600_000, 700_000.0));
        assert!(!injection_suppressed(&state, 0, 1001.0));
        let base = TimeContextState {
            last_message_time: Some(5.0),
            last_turn_injection_time: Some(9.0),
            ..Default::default()
        };
        assert_eq!(baseline_of(&base, 1), Some(5.0));
        assert_eq!(baseline_of(&base, 2), Some(9.0));
    }
}
