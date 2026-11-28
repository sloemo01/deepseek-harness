//! Time constants plus parsing and formatting helpers.

use dsh_prelude::chrono::{DateTime, Datelike, Local, TimeZone, Timelike};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub const MILLISECOND: i64 = 1;
pub const SECOND: i64 = 1000;
pub const MINUTE: i64 = SECOND * 60;
pub const HOUR: i64 = MINUTE * 60;
pub const DAY: i64 = HOUR * 24;
pub const WEEK: i64 = DAY * 7;

static TIMEZONE_OFFSET: AtomicI64 = AtomicI64::new(0);
static TIMEZONE_INITIALIZED: AtomicBool = AtomicBool::new(false);
static TIMEZONE_OVERRIDDEN: AtomicBool = AtomicBool::new(false);

fn system_timezone_offset() -> i64 {
    // JavaScript reports minutes to add to local time to obtain UTC, opposite
    // in sign to chrono's seconds-east-of-UTC offset.
    i64::from(-Local::now().offset().local_minus_utc() / 60)
}

fn ensure_timezone() {
    if TIMEZONE_OVERRIDDEN.load(Ordering::Relaxed) {
        return;
    }
    if !TIMEZONE_INITIALIZED.swap(true, Ordering::Relaxed) {
        TIMEZONE_OFFSET.store(system_timezone_offset(), Ordering::Relaxed);
    }
}

/// Override the timezone offset in minutes, matching `Time.setTimezoneOffset`.
pub fn set_timezone_offset(offset: i64) {
    TIMEZONE_OVERRIDDEN.store(true, Ordering::Relaxed);
    TIMEZONE_OFFSET.store(offset, Ordering::Relaxed);
}

pub fn get_timezone_offset() -> i64 {
    ensure_timezone();
    TIMEZONE_OFFSET.load(Ordering::Relaxed)
}

fn millis_of(datetime: DateTime<Local>) -> i64 {
    datetime.timestamp_millis()
}

/// Day number using the configured JavaScript-style timezone offset.
pub fn get_date_number(date: Option<i64>, offset: Option<i64>) -> i64 {
    let date = date.unwrap_or_else(|| {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as i64
    });
    let offset = offset.unwrap_or_else(get_timezone_offset);
    ((date / MINUTE) - offset).div_euclid(1440)
}

/// Convert a day number back to a local timestamp in milliseconds.
pub fn from_date_number(value: i64, offset: Option<i64>) -> i64 {
    let offset = offset.unwrap_or_else(get_timezone_offset);
    value * DAY + offset * MINUTE
}

fn consume_unit(source: &str, pos: usize, unit: &str) -> Option<usize> {
    source[pos..]
        .strip_prefix(unit)
        .map(|rest| source.len() - rest.len())
}

fn consume_numeric_unit(
    source: &str,
    mut pos: usize,
    names: &[&str],
) -> Option<(Option<f64>, usize)> {
    let start = pos;
    let bytes = source.as_bytes();
    let mut saw_digit = false;
    while pos < bytes.len() && bytes[pos].is_ascii_digit() {
        pos += 1;
        saw_digit = true;
    }
    if pos < bytes.len() && bytes[pos] == b'.' {
        let fraction = pos + 1;
        let mut end = fraction;
        while end < bytes.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        if end > fraction {
            pos = end;
        }
    }
    if !saw_digit || pos == start {
        return Some((None, start));
    }
    let number: f64 = source[start..pos].parse().ok()?;
    for name in names.iter().copied() {
        if let Some(end) = consume_unit(source, pos, name) {
            return Some((Some(number), end));
        }
    }
    Some((None, start))
}

/// Parse durations such as `1w2d3h4m5s` into milliseconds. Components must
/// appear in the same order as the upstream regular expression; invalid input is zero.
pub fn parse_time(source: &str) -> i64 {
    const UNITS: [(&[&str], i64); 5] = [
        (&["weeks", "week", "w"], WEEK),
        (&["days", "day", "d"], DAY),
        (&["hours", "hour", "h"], HOUR),
        (&["minutes", "minute", "mins", "min", "m"], MINUTE),
        (&["seconds", "second", "secs", "sec", "s"], SECOND),
    ];
    let mut pos = 0;
    let mut total = 0.0;
    for (names, scale) in UNITS {
        let Some((value, next)) = consume_numeric_unit(source, pos, names) else {
            return 0;
        };
        if let Some(value) = value {
            total += value * scale as f64;
        }
        pos = next;
    }
    if pos == source.len() { total as i64 } else { 0 }
}

fn now_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

fn local_from_millis(ms: i64) -> DateTime<Local> {
    Local
        .timestamp_millis_opt(ms)
        .single()
        .unwrap_or_else(Local::now)
}

/// Parse the upstream relative/time-of-day/date forms into a timestamp.
///
/// Native Rust has no single JavaScript `Date` parser; unsupported absolute
/// forms fall back to now exactly like an empty upstream input does.
pub fn parse_date(date: &str) -> i64 {
    let parsed = parse_time(date);
    if parsed != 0 {
        return now_millis() + parsed;
    }
    let now = Local::now();
    if let Some(time) = parse_clock(date) {
        return now
            .date_naive()
            .and_hms_opt(time.0, time.1, time.2)
            .and_then(|naive| naive.and_local_timezone(Local).single())
            .map(|dt| dt.timestamp_millis())
            .unwrap_or_else(now_millis);
    }
    if let Some((month, day, hour, minute, second)) = parse_month_day_time(date) {
        return Local
            .with_ymd_and_hms(now.year(), month, day, hour, minute, second)
            .single()
            .map(|dt| dt.timestamp_millis())
            .unwrap_or_else(now_millis);
    }
    if let Ok(parsed) = DateTime::parse_from_rfc3339(date) {
        return parsed.timestamp_millis();
    }
    now_millis()
}

fn parse_clock(source: &str) -> Option<(u32, u32, u32)> {
    let parts: Vec<_> = source.split(':').collect();
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    let hour = parts[0].parse().ok()?;
    let minute = parts[1].parse().ok()?;
    let second = if parts.len() == 3 {
        parts[2].parse().ok()?
    } else {
        0
    };
    if hour < 24 && minute < 60 && second < 60 {
        Some((hour, minute, second))
    } else {
        None
    }
}

fn parse_month_day_time(source: &str) -> Option<(u32, u32, u32, u32, u32)> {
    let (date, clock) = source.split_once('-')?;
    let month = date.parse().ok()?;
    let rest = clock;
    let day_end = rest.find(':').or_else(|| rest.find('-'))?;
    let day = rest[..day_end].parse().ok()?;
    let time = &rest[day_end + 1..];
    let (hour, minute, second) = parse_clock(time).unwrap_or((0, 0, 0));
    if (1..=12).contains(&month) && (1..=31).contains(&day) {
        Some((month, day, hour, minute, second))
    } else {
        None
    }
}

/// Format a millisecond duration using upstream rounding thresholds.
pub fn format(ms: i64) -> String {
    let abs = ms.abs();
    if abs >= DAY - HOUR / 2 {
        format!("{}d", (ms as f64 / DAY as f64).round() as i64)
    } else if abs >= HOUR - MINUTE / 2 {
        format!("{}h", (ms as f64 / HOUR as f64).round() as i64)
    } else if abs >= MINUTE - SECOND / 2 {
        format!("{}m", (ms as f64 / MINUTE as f64).round() as i64)
    } else if abs >= SECOND {
        format!("{}s", (ms as f64 / SECOND as f64).round() as i64)
    } else {
        format!("{ms}ms")
    }
}

pub fn to_digits(source: i64, length: usize) -> String {
    format!("{:0width$}", source, width = length)
}

/// Expand `yyyy yy MM dd hh mm ss SSS` against a local timestamp.
pub fn template(template: &str, time: Option<i64>) -> String {
    let time = local_from_millis(time.unwrap_or_else(now_millis));
    template
        .replace("yyyy", &time.year().to_string())
        .replace("yy", &time.year().to_string()[2..])
        .replace("MM", &to_digits(time.month() as i64, 2))
        .replace("dd", &to_digits(time.day() as i64, 2))
        .replace("hh", &to_digits(time.hour() as i64, 2))
        .replace("mm", &to_digits(time.minute() as i64, 2))
        .replace("ss", &to_digits(time.second() as i64, 2))
        .replace("SSS", &to_digits(millis_of(time).rem_euclid(1000), 3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_parse_in_order() {
        assert_eq!(parse_time("1w2d3h4m5s"), 788645000);
        assert_eq!(parse_time("1.5h"), 5400000);
        assert_eq!(parse_time("5s4m"), 0);
        assert_eq!(parse_time("junk"), 0);
    }

    #[test]
    fn duration_format_rounds_like_upstream() {
        assert_eq!(format(999), "999ms");
        assert_eq!(format(1000), "1s");
        assert_eq!(format(90_000), "2m");
        assert_eq!(format(-3_600_000), "-1h");
    }
}
