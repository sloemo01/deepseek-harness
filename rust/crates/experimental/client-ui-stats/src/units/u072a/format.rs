//! Display formatting for the Statistics table.
//!
//! This duplicates the narrow formatting seam normally owned by the sibling
//! `u072b` migration unit because that unit is still a cross-lane placeholder.
//! The semantics are the source oracle's exact semantics, including its dash,
//! decimal precision, square-root bar scale, and local-time presentation.

use dsh_prelude::chrono::{Local, TimeZone};

use super::usage::is_number;

/// Placeholder for a value the event stream did not record.
pub const DASH: &str = "—";

/// Duration: minutes past one minute, seconds past one second, milliseconds below.
pub fn format_ms(value: Option<f64>) -> String {
    if !is_number(value) {
        return DASH.to_owned();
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

fn grouped_integer(value: i64) -> String {
    let negative = value < 0;
    let digits = value.abs().to_string();
    let mut out = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if negative { format!("-{out}") } else { out }
}

/// Token count with thousands separators, for tooltips.
pub fn format_tokens(value: Option<f64>) -> String {
    if !is_number(value) {
        return DASH.to_owned();
    }
    grouped_integer(value.unwrap_or(0.0).round() as i64)
}

/// Token count in K, switching to M once the value reaches ten million.
pub fn format_tokens_short(value: Option<f64>) -> String {
    if !is_number(value) {
        return DASH.to_owned();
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
    format!("{sign}{}", format_tokens_short(Some(value.abs())))
}

/// Character count of tool output, collapsed to K past one thousand.
pub fn format_chars(value: Option<f64>) -> String {
    if !is_number(value) || value.unwrap_or(0.0) <= 0.0 {
        return DASH.to_owned();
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
        DASH.to_owned()
    }
}

/// Share as a two-decimal percentage.
pub fn format_percent(value: Option<f64>) -> String {
    if is_number(value) {
        format!("{:.2}%", value.unwrap_or(0.0) * 100.0)
    } else {
        DASH.to_owned()
    }
}

fn local_date(value: f64) -> Option<dsh_prelude::chrono::DateTime<Local>> {
    let millis = value as i64;
    Local.timestamp_millis_opt(millis).single()
}

fn pad(part: i64, width: usize) -> String {
    format!("{:0width$}", part, width = width)
}

/// Local wall-clock time of day, so a row lines up with logs.
pub fn format_clock(value: Option<f64>) -> String {
    if !is_number(value) {
        return DASH.to_owned();
    }
    let Some(date) = local_date(value.unwrap_or(0.0)) else {
        return DASH.to_owned();
    };
    format!(
        "{}:{}:{}",
        pad(date.format("%H").to_string().parse().unwrap_or(0), 2),
        pad(date.format("%M").to_string().parse().unwrap_or(0), 2),
        pad(date.format("%S").to_string().parse().unwrap_or(0), 2)
    )
}

/// Compact month-day clock for the turn scope cell; tooltips carry the full date.
pub fn format_date_time_short(value: Option<f64>) -> String {
    if !is_number(value) {
        return DASH.to_owned();
    }
    let Some(date) = local_date(value.unwrap_or(0.0)) else {
        return DASH.to_owned();
    };
    date.format("%m-%d %H:%M").to_string()
}

fn format_stamp(value: Option<f64>, full_date: bool, millis: bool) -> String {
    if !is_number(value) {
        return DASH.to_owned();
    }
    let Some(date) = local_date(value.unwrap_or(0.0)) else {
        return DASH.to_owned();
    };
    let day = if full_date {
        date.format("%Y-%m-%d").to_string()
    } else {
        date.format("%m-%d").to_string()
    };
    let clock = date.format("%H:%M:%S").to_string();
    if millis {
        format!("{day} {clock}.{}", date.format("%3f").to_string())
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

/// Bar length on a square-root scale; the longest comparison member fills the bar.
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
    fn formats_durations_tokens_and_shares() {
        assert_eq!(format_ms(Some(999.4)), "999 ms");
        assert_eq!(format_ms(Some(1_000.0)), "1.00 s");
        assert_eq!(format_ms(Some(60_000.0)), "1.0 min");
        assert_eq!(format_tokens(Some(12_345.0)), "12,345");
        assert_eq!(format_tokens_short(Some(999.0)), "1.00K");
        assert_eq!(format_tokens_short(Some(1_500.0)), "1.5K");
        assert_eq!(format_tokens_delta(Some(-1_500.0)), "−1.5K");
        assert_eq!(format_percent(Some(0.456)), "45.60%");
        assert_eq!(bar_share(25.0, 100.0), 0.5);
    }
}
