//! Localized durations and compact relative times shown on cards.

use chrono::{DateTime, Utc};

fn interpolate(template: &str, values: &[(&str, u64)]) -> String {
    let mut out = template.to_string();
    for (key, value) in values {
        out = out.replace(&format!("{{{key}}}"), &value.to_string());
    }
    out
}

/// Structured relative-time bucket shared with the TypeScript primitives.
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

/// Format an elapsed time as hours/minutes, minutes/seconds, or seconds.
///
/// The TypeScript uses `Math.round(ms / 1000)`, so half seconds round upward.
pub fn format_duration(ms: f64, mut t: impl FnMut(&str, &[(&str, u64)]) -> String) -> String {
    let total = (ms / 1000.0).round() as u64;
    let hours = total / 3600;
    let minutes = total % 3600 / 60;
    let seconds = total % 60;
    if hours > 0 {
        t("duration.hours", &[("hours", hours), ("minutes", minutes)])
    } else if minutes > 0 {
        t(
            "duration.minutes",
            &[("minutes", minutes), ("seconds", seconds)],
        )
    } else {
        t("duration.seconds", &[("seconds", seconds)])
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

pub fn format_ago(
    iso: &str,
    now: i64,
    mut t: impl FnMut(&str, &[(&str, u64)]) -> Option<String>,
) -> Option<String> {
    let at = parse_iso(iso)?;
    let (unit, n) = relative_time(at, now);
    t(&format!("time.{unit}"), &[("n", n)])
}

pub fn format_short_ago(
    iso: &str,
    now: i64,
    mut t: impl FnMut(&str, &[(&str, u64)]) -> Option<String>,
) -> Option<String> {
    let at = parse_iso(iso)?;
    let (unit, n) = relative_time(at, now);
    t(&format!("time.short.{unit}"), &[("n", n)])
}

/// Convenience interpolation used by locale adapters in this unit.
pub fn interpolate_u64(template: &str, values: &[(&str, u64)]) -> String {
    interpolate(template, values)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_rounds_half_seconds_up() {
        let text = format_duration(1500.0, |key, values| match key {
            "duration.seconds" => interpolate_u64("{seconds}s", values),
            _ => unreachable!(),
        });
        assert_eq!(text, "2s");
    }

    #[test]
    fn relative_buckets_match_primitive_contract() {
        assert_eq!(relative_time(0, 59_999), ("now", 0));
        assert_eq!(relative_time(0, 60_000), ("minutes", 1));
        assert_eq!(relative_time(0, 3_600_000), ("hours", 1));
    }
}
