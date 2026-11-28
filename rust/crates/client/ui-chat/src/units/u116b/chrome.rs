//! Message-clock and elapsed-time formatting from `message-chrome.ts`.
//!
//! The functions are platform-neutral and keep the web client's local-calendar
//! semantics: the same day is only `HH:mm`, earlier in the same year uses the
//! locale's month/day template, and other years use its year/month/day
//! template.

use dsh_prelude::chrono::{DateTime, Datelike, Local, TimeZone, Timelike};
use dsh_ui_prelude::Locale;

use crate::units::u115a::locale::{t, t_with};

pub use crate::units::u115a::format::{
    RunDurationPart, format_run_duration, format_tokens_per_second,
};

/// Refresh interval for whole-second live run clocks.
pub const LIVE_RUN_CLOCK_INTERVAL_MS: u64 = 1_000;

pub fn pad2(n: u32) -> String {
    format!("{n:02}")
}

fn local_datetime(ms: i64) -> DateTime<Local> {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .unwrap_or_else(Local::now)
}

fn local_midnight(date: dsh_prelude::chrono::NaiveDate) -> Option<DateTime<Local>> {
    Local
        .from_local_datetime(&date.and_hms_opt(0, 0, 0)?)
        .single()
}

/// Local calendar-day epoch (ms at local midnight) for an instant.
pub fn start_of_local_day(ms: i64) -> i64 {
    let day = local_datetime(ms).date_naive();
    local_midnight(day)
        .map(|time| time.timestamp_millis())
        .unwrap_or(ms)
}

/// Delay until the next local midnight after `ms` (at least 1ms).
pub fn ms_until_next_local_midnight(ms: i64) -> i64 {
    let tomorrow = local_datetime(ms)
        .date_naive()
        .succ_opt()
        .unwrap_or_else(|| local_datetime(ms).date_naive());
    let Some(midnight) = local_midnight(tomorrow) else {
        return 86_400_000;
    };
    (midnight.timestamp_millis() - ms).max(1)
}

/// Compact local timestamp for message IconActions. `time` and `now` are Unix
/// epoch milliseconds and the comparison is performed in the local calendar.
pub fn format_message_clock(time: i64, now: i64, locale: Locale) -> String {
    let d = local_datetime(time);
    let n = local_datetime(now);
    let clock = format!("{}:{}", pad2(d.hour()), pad2(d.minute()));
    if d.year() == n.year() && d.month() == n.month() && d.day() == n.day() {
        return clock;
    }
    let args = [
        ("y", d.year().to_string()),
        ("m", d.month().to_string()),
        ("d", d.day().to_string()),
    ];
    let date = if d.year() == n.year() {
        t_with(locale, "clock.md", &args)
    } else {
        t_with(locale, "clock.ymd", &args)
    };
    format!("{date} {clock}")
}

/// Translate one run-duration part list into its display string.
pub fn run_duration_text(ms: i64, locale: Locale) -> String {
    format_run_duration(ms, locale)
        .iter()
        .map(|part| part.text.as_str())
        .collect()
}

/// Exact running-Turn clock label: no loaded start uses the bare status;
/// otherwise elapsed time clamps to one visible second and formats in whole seconds.
pub fn running_status_label(start_time_ms: Option<i64>, now_ms: i64, locale: Locale) -> String {
    let Some(start_time) = start_time_ms else {
        return t(locale, "chat.deepDiving");
    };
    let duration = run_duration_text((now_ms - start_time).max(1_000), locale);
    t_with(locale, "chat.deepDivingFor", &[("duration", duration)])
}

/// Closed-Turn status copy split at the same boundary as the oracle JSX: the
/// prefix is ordinary label text and duration fragments retain which pieces are
/// numeric so renderers can apply the code font/tabular-number treatment.
#[derive(Clone, Debug, PartialEq)]
pub struct TurnProcessStatusText {
    pub text: String,
    pub prefix: String,
    pub duration_parts: Vec<RunDurationPart>,
}

/// Exact closed-Turn process status text. Aborted/interrupted turns are stopped
/// and error turns are failed; every other end reason keeps its elapsed duration.
/// A missing start or end withholds only the duration, matching partial windows.
pub fn turn_process_status_text(
    end_reason_kind: Option<&str>,
    start_time_ms: Option<i64>,
    end_time_ms: Option<i64>,
    locale: Locale,
) -> Option<TurnProcessStatusText> {
    end_time_ms?;
    let stopped = matches!(end_reason_kind, Some("aborted" | "interrupted"));
    let failed = end_reason_kind == Some("error");
    let plain = |text: String| TurnProcessStatusText {
        prefix: text.clone(),
        text,
        duration_parts: Vec::new(),
    };
    if stopped {
        return Some(plain(t(locale, "message.stopped")));
    }
    if failed {
        return Some(plain(t(locale, "message.turnProcess.failed")));
    }
    match (start_time_ms, end_time_ms) {
        (Some(start), Some(end)) => {
            let prefix = t(locale, "message.turnProcess.took");
            let duration_parts = format_run_duration((end - start).max(1_000), locale);
            let duration = duration_parts
                .iter()
                .map(|part| part.text.as_str())
                .collect::<String>();
            Some(TurnProcessStatusText {
                text: format!("{prefix}{duration}"),
                prefix,
                duration_parts,
            })
        }
        _ => Some(plain(t(locale, "message.turnProcess.worked"))),
    }
}

/// Exact closed-Turn process status as one plain string.
pub fn turn_process_status_label(
    end_reason_kind: Option<&str>,
    start_time_ms: Option<i64>,
    end_time_ms: Option<i64>,
    locale: Locale,
) -> Option<String> {
    turn_process_status_text(end_reason_kind, start_time_ms, end_time_ms, locale)
        .map(|status| status.text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_matches_oracle_boundaries() {
        assert_eq!(run_duration_text(0, Locale::En), "0s");
        assert_eq!(run_duration_text(-500, Locale::En), "0s");
        assert_eq!(run_duration_text(15_999, Locale::En), "15s");
        assert_eq!(run_duration_text(125_000, Locale::En), "2m 5s");
        assert_eq!(run_duration_text(3_599_999, Locale::En), "59m 59s");
        assert_eq!(run_duration_text(3_600_000, Locale::En), "1h 0m 0s");
        assert_eq!(run_duration_text(3_903_000, Locale::En), "1h 5m 3s");
    }

    #[test]
    fn running_and_completed_turn_labels_match_oracle_edges() {
        assert_eq!(running_status_label(None, 0, Locale::En), "Deep diving");
        assert_eq!(
            running_status_label(Some(1_000), 1_000, Locale::En),
            "Deep diving for 1s ···"
        );
        assert_eq!(
            running_status_label(Some(1_000), 3_601_000, Locale::En),
            "Deep diving for 1h 0m 0s ···"
        );
        assert_eq!(
            turn_process_status_label(Some("completed"), Some(1_000), Some(49_000), Locale::En),
            Some("Completed in 48s".into())
        );
        assert_eq!(
            turn_process_status_label(Some("completed"), Some(1_000), Some(1_001), Locale::En),
            Some("Completed in 1s".into())
        );
        assert_eq!(
            turn_process_status_label(Some("aborted"), Some(1_000), Some(49_000), Locale::En),
            Some("Stopped".into())
        );
        assert_eq!(
            turn_process_status_label(Some("interrupted"), Some(1_000), Some(49_000), Locale::En),
            Some("Stopped".into())
        );
        assert_eq!(
            turn_process_status_label(Some("error"), Some(1_000), Some(49_000), Locale::En),
            Some("Failed".into())
        );
        assert_eq!(
            turn_process_status_label(Some("max-tokens"), None, Some(49_000), Locale::En),
            Some("Completed".into())
        );
        assert_eq!(
            turn_process_status_label(Some("forked"), Some(1_000), Some(49_000), Locale::En),
            Some("Completed in 48s".into())
        );
        assert_eq!(
            turn_process_status_label(Some("completed"), Some(1_000), None, Locale::En),
            None
        );
    }

    #[test]
    fn throughput_rounding_matches_oracle() {
        assert_eq!(format_tokens_per_second(-2.0), "0");
        assert_eq!(format_tokens_per_second(9.94), "9.9");
        assert_eq!(format_tokens_per_second(9.95), "10");
        assert_eq!(format_tokens_per_second(12.4), "12");
    }

    #[test]
    fn midnight_delay_is_positive() {
        let start = start_of_local_day(1_700_000_000_000);
        assert!(start <= 1_700_000_000_000);
        assert!(ms_until_next_local_midnight(1_700_000_000_000) >= 1);
        assert_eq!(t(Locale::En, "duration.hourUnit"), "h ");
    }
}
