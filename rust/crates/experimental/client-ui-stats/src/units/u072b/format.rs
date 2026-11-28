//! Display formatting for the Statistics table. Mirrors `stats-format.ts`.

use dsh_prelude::chrono::{self, Datelike, TimeZone, Timelike};

/// Placeholder for a value the event stream did not record.
pub const DASH: &str = "—";

/// Whether a value is a finite number.
fn is_number(value: Option<f64>) -> bool {
    value.is_some_and(f64::is_finite)
}

/// Duration: minutes past one minute, seconds past one second, milliseconds below.
pub fn format_ms(value: Option<f64>) -> String {
    if !is_number(value) {
        return DASH.to_string();
    }
    let value = value.unwrap_or(0.0);
    if value >= 60_000.0 {
        format!("{:.1} min", value / 60_000.0)
    } else if value >= 1_000.0 {
        format!("{:.2} s", value / 1_000.0)
    } else {
        format!("{} ms", value.round() as i64)
    }
}

/// Insert thousands separators into the digit run of a rounded integer,
/// matching `String(Math.round(v)).replace(/\B(?=(\d{3})+(?!\d))/g, ',')`.
fn grouped_digits(rounded: f64) -> String {
    let raw = format!("{}", rounded as i64);
    let (sign, digits) = match raw.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", raw.as_str()),
    };
    let mut out = String::new();
    for (index, ch) in digits.chars().enumerate() {
        let remaining = digits.len() - index;
        if index > 0 && remaining % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    format!("{sign}{out}")
}

/// Token count with thousands separators, for tooltips.
pub fn format_tokens(value: Option<f64>) -> String {
    if !is_number(value) {
        return DASH.to_string();
    }
    grouped_digits(value.unwrap_or(0.0).round())
}

/// Token count in K, switching to M once the value reaches ten million.
pub fn format_tokens_short(value: Option<f64>) -> String {
    if !is_number(value) {
        return DASH.to_string();
    }
    let value = value.unwrap_or(0.0);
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
    if !is_number(value) {
        return String::new();
    }
    let value = value.unwrap_or(0.0);
    let sign = if value >= 0.0 { "+" } else { "−" };
    format!("{}{}", sign, format_tokens_short(Some(value.abs())))
}

/// Character count of tool output, collapsed to K past one thousand.
pub fn format_chars(value: Option<f64>) -> String {
    if !is_number(value) || value.unwrap_or(0.0) <= 0.0 {
        return DASH.to_string();
    }
    let value = value.unwrap_or(0.0);
    if value >= 1_000.0 {
        format!("{:.1}K", value / 1_000.0)
    } else {
        format!("{}", value.round() as i64)
    }
}

/// Output speed in tokens per second.
pub fn format_tps(value: Option<f64>) -> String {
    if is_number(value) {
        format!("{:.1} tok/s", value.unwrap_or(0.0))
    } else {
        DASH.to_string()
    }
}

/// Share as a two-decimal percentage.
pub fn format_percent(value: Option<f64>) -> String {
    if is_number(value) {
        format!("{:.2}%", value.unwrap_or(0.0) * 100.0)
    } else {
        DASH.to_string()
    }
}

fn local_datetime(value: f64) -> Option<chrono::DateTime<chrono::Local>> {
    chrono::Local.timestamp_millis_opt(value as i64).single()
}

fn pad(part: u32, width: usize) -> String {
    format!("{:0>width$}", part, width = width)
}

/// Local wall-clock time of day, so a row lines up with logs.
pub fn format_clock(value: Option<f64>) -> String {
    if !is_number(value) {
        return DASH.to_string();
    }
    let Some(date) = local_datetime(value.unwrap_or(0.0)) else {
        return DASH.to_string();
    };
    format!(
        "{}:{}:{}",
        pad(date.hour(), 2),
        pad(date.minute(), 2),
        pad(date.second(), 2)
    )
}

/// Compact month-day clock for the turn scope cell; tooltips carry the full date.
pub fn format_date_time_short(value: Option<f64>) -> String {
    if !is_number(value) {
        return DASH.to_string();
    }
    let Some(date) = local_datetime(value.unwrap_or(0.0)) else {
        return DASH.to_string();
    };
    format!(
        "{}-{} {}:{}",
        pad(date.month(), 2),
        pad(date.day(), 2),
        pad(date.hour(), 2),
        pad(date.minute(), 2)
    )
}

/// Local timestamp: full date or month-day, seconds, and optional milliseconds.
fn format_stamp(value: Option<f64>, full_date: bool, millis: bool) -> String {
    if !is_number(value) {
        return DASH.to_string();
    }
    let Some(date) = local_datetime(value.unwrap_or(0.0)) else {
        return DASH.to_string();
    };
    let day = if full_date {
        format!(
            "{}-{}-{}",
            date.year(),
            pad(date.month(), 2),
            pad(date.day(), 2)
        )
    } else {
        format!("{}-{}", pad(date.month(), 2), pad(date.day(), 2))
    };
    let clock = format!(
        "{}:{}:{}",
        pad(date.hour(), 2),
        pad(date.minute(), 2),
        pad(date.second(), 2)
    );
    if millis {
        format!(
            "{} {}.{}",
            day,
            clock,
            pad(date.timestamp_subsec_millis(), 3)
        )
    } else {
        format!("{} {}", day, clock)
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

/// Bar length on a square-root scale: a linear scale collapses short steps into
/// slivers, and a logarithmic one flattens the differences the column exists to
/// show. The longest member of the comparison group fills the bar.
pub fn bar_share(total: f64, scale: f64) -> f64 {
    if !scale.is_finite() || scale <= 0.0 {
        return 1.0;
    }
    if total <= 0.0 {
        return 0.0;
    }
    (total / scale).sqrt().min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_scale_by_magnitude() {
        assert_eq!(format_ms(None), DASH);
        assert_eq!(format_ms(Some(532.0)), "532 ms");
        assert_eq!(format_ms(Some(1500.0)), "1.50 s");
        assert_eq!(format_ms(Some(90_000.0)), "1.5 min");
        assert_eq!(format_ms(Some(f64::NAN)), DASH);
    }

    #[test]
    fn token_counts_group_and_collapse() {
        assert_eq!(format_tokens(Some(1_234_567.0)), "1,234,567");
        assert_eq!(format_tokens(Some(12.0)), "12");
        assert_eq!(format_tokens_short(Some(999.0)), "1.00K");
        assert_eq!(format_tokens_short(Some(1500.0)), "1.5K");
        assert_eq!(format_tokens_short(Some(12_000_000.0)), "12.0M");
        assert_eq!(format_tokens_short(None), DASH);
    }

    #[test]
    fn deltas_are_signed() {
        assert_eq!(format_tokens_delta(Some(1500.0)), "+1.5K");
        assert_eq!(format_tokens_delta(Some(-1500.0)), "−1.5K");
        assert_eq!(format_tokens_delta(None), "");
    }

    #[test]
    fn chars_and_speeds() {
        assert_eq!(format_chars(Some(0.0)), DASH);
        assert_eq!(format_chars(Some(500.0)), "500");
        assert_eq!(format_chars(Some(2500.0)), "2.5K");
        assert_eq!(format_tps(Some(42.24)), "42.2 tok/s");
        assert_eq!(format_tps(None), DASH);
        assert_eq!(format_percent(Some(0.5)), "50.00%");
    }

    #[test]
    fn bar_share_uses_square_root() {
        assert_eq!(bar_share(100.0, 100.0), 1.0);
        assert_eq!(bar_share(25.0, 100.0), 0.5);
        assert_eq!(bar_share(0.0, 100.0), 0.0);
        assert_eq!(bar_share(50.0, 0.0), 1.0);
        assert_eq!(bar_share(400.0, 100.0), 1.0);
    }
}
