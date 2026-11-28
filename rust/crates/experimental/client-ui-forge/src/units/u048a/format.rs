//! Localized durations and compact relative times shown on cards.

use chrono::{DateTime, Utc};

use super::locales;

fn interpolate(template: &str, values: &[(&str, u64)]) -> String {
    let mut out = template.to_string();
    for (key, value) in values {
        out = out.replace(&format!("{{{key}}}"), &value.to_string())
    }
    out
}

pub fn format_duration(ms: u64, locale: &str) -> String {
    let total = ms.div_ceil(1000);
    let hours = total / 3600;
    let minutes = total % 3600 / 60;
    let seconds = total % 60;
    let (key, values) = if hours > 0 {
        (
            "duration.hours",
            vec![("hours", hours), ("minutes", minutes)],
        )
    } else if minutes > 0 {
        (
            "duration.minutes",
            vec![("minutes", minutes), ("seconds", seconds)],
        )
    } else {
        ("duration.seconds", vec![("seconds", seconds)])
    };
    interpolate(locales::copy(locale, key).unwrap_or(key), &values)
}

pub fn relative_time(at: i64, now: i64) -> (&'static str, u64) {
    const MIN: i64 = 60_000;
    const HOUR: i64 = 3_600_000;
    const DAY: i64 = 86_400_000;
    let diff = (now - at).max(0);
    if diff < MIN {
        ("now", 0)
    } else if diff < HOUR {
        ("minutes", (diff / MIN) as u64)
    } else if diff < DAY {
        ("hours", (diff / HOUR) as u64)
    } else if diff < 30 * DAY {
        ("days", (diff / DAY) as u64)
    } else if diff < 365 * DAY {
        ("months", (diff / (30 * DAY)) as u64)
    } else {
        ("years", (diff / (365 * DAY)) as u64)
    }
}

fn parse_iso(iso: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(iso)
        .ok()
        .map(|at| at.timestamp_millis())
        .or_else(|| {
            iso.parse::<DateTime<Utc>>()
                .ok()
                .map(|at| at.timestamp_millis())
        })
}

pub fn format_ago(iso: &str, now: i64, locale: &str) -> Option<String> {
    let at = parse_iso(iso)?;
    let (unit, n) = relative_time(at, now);
    Some(interpolate(
        locales::copy(locale, &format!("time.{unit}"))?,
        &[("n", n)],
    ))
}

pub fn format_short_ago(iso: &str, now: i64, locale: &str) -> Option<String> {
    let at = parse_iso(iso)?;
    let (unit, n) = relative_time(at, now);
    Some(interpolate(
        locales::copy(locale, &format!("time.short.{unit}"))?,
        &[("n", n)],
    ))
}
