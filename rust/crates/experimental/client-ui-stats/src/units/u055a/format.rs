//! Display formatting for the Statistics table.

use dsh_prelude::chrono::{Local, TimeZone};

/// Placeholder for a value the event stream did not record.
pub const DASH: &str = "—";

/// Whether a value is a finite TypeScript number.
pub fn is_number(value: f64) -> bool {
    value.is_finite()
}

fn finite(value: Option<f64>) -> Option<f64> {
    value.filter(|number| number.is_finite())
}

/// Duration: minutes past one minute, seconds past one second, milliseconds below.
pub fn format_ms(value: Option<f64>) -> String {
    let Some(value) = finite(value) else {
        return DASH.to_owned();
    };
    if value >= 60_000.0 {
        format!("{:.1} min", value / 60_000.0)
    } else if value >= 1_000.0 {
        format!("{:.2} s", value / 1_000.0)
    } else {
        format!("{} ms", value.round() as i64)
    }
}

fn grouped_integer(value: f64) -> String {
    let rounded = value.round();
    let negative = rounded.is_sign_negative() && rounded != 0.0;
    let digits = format!("{}", rounded.abs() as u128);
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// Input accepted by the token-count formatter. `Option<f64>` is the exact
/// TypeScript oracle contract; integer input is retained for the pre-existing
/// sibling migration unit that imported this compatibility helper.
pub trait TokenCountInput {
    fn oracle_value(self) -> Option<f64>;
}

impl TokenCountInput for Option<f64> {
    fn oracle_value(self) -> Option<f64> {
        finite(self)
    }
}

impl TokenCountInput for u64 {
    fn oracle_value(self) -> Option<f64> {
        Some(self as f64)
    }
}

impl TokenCountInput for usize {
    fn oracle_value(self) -> Option<f64> {
        Some(self as f64)
    }
}

impl TokenCountInput for i32 {
    fn oracle_value(self) -> Option<f64> {
        Some(f64::from(self))
    }
}

/// Token count with thousands separators, for tooltips.
pub fn format_tokens<T: TokenCountInput>(value: T) -> String {
    value
        .oracle_value()
        .map_or_else(|| DASH.to_owned(), grouped_integer)
}

/// Token count in K, switching to M once the value reaches ten million.
pub fn format_tokens_short(value: Option<f64>) -> String {
    let Some(value) = finite(value) else {
        return DASH.to_owned();
    };
    if value >= 10_000_000.0 {
        format!("{:.1}M", value / 1_000_000.0)
    } else if value >= 1_000.0 {
        format!("{:.1}K", value / 1_000.0)
    } else {
        format!("{:.2}K", value / 1_000.0)
    }
}

/// Signed context delta, using the same K scale as the counts it belongs to.
pub fn format_tokens_delta(value: Option<f64>) -> String {
    let Some(value) = finite(value) else {
        return String::new();
    };
    let sign = if value >= 0.0 { '+' } else { '−' };
    format!("{sign}{}", format_tokens_short(Some(value.abs())))
}

/// Character count of tool output, collapsed to K past one thousand.
pub fn format_chars(value: Option<f64>) -> String {
    let Some(value) = finite(value) else {
        return DASH.to_owned();
    };
    if value <= 0.0 {
        return DASH.to_owned();
    }
    if value >= 1_000.0 {
        format!("{:.1}K", value / 1_000.0)
    } else {
        format!("{}", value.round() as i64)
    }
}

/// Output speed in tokens per second.
pub fn format_tps(value: Option<f64>) -> String {
    finite(value).map_or_else(|| DASH.to_owned(), |value| format!("{value:.1} tok/s"))
}

/// Share as a two-decimal percentage.
pub fn format_percent(value: Option<f64>) -> String {
    finite(value).map_or_else(|| DASH.to_owned(), |value| format!("{:.2}%", value * 100.0))
}

fn local_date_time(value: f64) -> Option<dsh_prelude::chrono::DateTime<Local>> {
    if !value.is_finite() || value < i64::MIN as f64 || value > i64::MAX as f64 {
        return None;
    }
    #[allow(deprecated)]
    Local.timestamp_millis_opt(value as i64).single()
}

fn pad2(part: u32) -> String {
    format!("{part:02}")
}

/// Local wall-clock time of day, so a row lines up with logs.
pub fn format_clock(value: Option<f64>) -> String {
    let Some(date) = finite(value).and_then(local_date_time) else {
        return DASH.to_owned();
    };
    use dsh_prelude::chrono::Timelike;
    format!(
        "{}:{}:{}",
        pad2(date.hour()),
        pad2(date.minute()),
        pad2(date.second())
    )
}

/// Compact month-day clock for the turn scope cell; tooltips carry the full date.
pub fn format_date_time_short(value: Option<f64>) -> String {
    let Some(date) = finite(value).and_then(local_date_time) else {
        return DASH.to_owned();
    };
    use dsh_prelude::chrono::{Datelike, Timelike};
    format!(
        "{}-{} {}:{}",
        pad2(date.month()),
        pad2(date.day()),
        pad2(date.hour()),
        pad2(date.minute())
    )
}

/// Local timestamp: full date or month-day, seconds, and optional milliseconds.
fn format_stamp(value: Option<f64>, full_date: bool, millis: bool) -> String {
    let Some(date) = finite(value).and_then(local_date_time) else {
        return DASH.to_owned();
    };
    use dsh_prelude::chrono::{Datelike, Timelike};
    let day = if full_date {
        format!(
            "{}-{}-{}",
            date.year(),
            pad2(date.month()),
            pad2(date.day())
        )
    } else {
        format!("{}-{}", pad2(date.month()), pad2(date.day()))
    };
    let clock = format!(
        "{}:{}:{}",
        pad2(date.hour()),
        pad2(date.minute()),
        pad2(date.second())
    );
    if millis {
        format!("{day} {clock}.{:03}", date.nanosecond() / 1_000_000)
    } else {
        format!("{day} {clock}")
    }
}

/// Full timestamp with milliseconds for tooltips.
pub fn format_date_time_ms(value: Option<f64>) -> String {
    format_stamp(value, true, true)
}

/// Step start timestamp with date and milliseconds for the trigger column.
pub fn format_step_clock(value: Option<f64>) -> String {
    format_stamp(value, false, true)
}

/// Date and time of day: the table shows the clock, tooltips add the date.
pub fn format_date_time(value: Option<f64>) -> String {
    format_stamp(value, true, false)
}

/// Bar length on a square-root scale. The longest member of the comparison group fills the bar.
pub fn bar_share(total: f64, scale: f64) -> f64 {
    if !scale.is_finite() || scale <= 0.0 {
        return 1.0;
    }
    if total <= 0.0 {
        return 0.0;
    }
    let share = (total / scale).sqrt();
    // JavaScript Math.min propagates NaN, unlike f64::min.
    if share.is_nan() {
        f64::NAN
    } else {
        share.min(1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_formatting_matches_table_contract() {
        assert_eq!(format_tokens(Some(12_345_678.4)), "12,345,678");
        assert_eq!(format_tokens_short(Some(999.0)), "1.00K");
        assert_eq!(format_tokens_short(Some(1_500.0)), "1.5K");
        assert_eq!(format_tokens_short(Some(10_000_000.0)), "10.0M");
        assert_eq!(format_tokens_delta(Some(-1_500.0)), "−1.5K");
    }

    #[test]
    fn durations_and_bar_share_match_contract() {
        assert_eq!(format_ms(Some(999.4)), "999 ms");
        assert_eq!(format_ms(Some(1_250.0)), "1.25 s");
        assert_eq!(format_ms(Some(61_200.0)), "1.0 min");
        assert_eq!(bar_share(25.0, 100.0), 0.5);
        assert_eq!(bar_share(0.0, 100.0), 0.0);
        assert_eq!(bar_share(10.0, 0.0), 1.0);
    }
}
