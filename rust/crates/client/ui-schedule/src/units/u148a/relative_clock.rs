//! Relative-clock ticker cadence, ported from `relative-clock.ts`: views
//! showing "in 2 hours" re-render when the rounded display could change, not
//! on a fixed timer.

use super::cron::parse_instant_ms_lenient;
use super::schedule_format::format_schedule_relative;
use super::text::Translate;

/// Seconds at which the displayed relative unit can change for a target.
///
/// The oracle re-renders every minute while the distance reads in minutes or
/// hours, and every second inside one minute; distant targets tick slowly.
pub fn tick_interval_ms(scheduled_at: &str, now: i64) -> u64 {
    let target = parse_instant_ms_lenient(scheduled_at);
    let distance = (target - now).unsigned_abs() / 1_000;
    if distance < 120 {
        1_000
    } else if distance < 86_400 {
        60_000
    } else {
        600_000
    }
}

/// Whether the rendered text changed between two ticks — the only reason a
/// ticker republishes.
pub fn rendered_changed(scheduled_at: &str, before: i64, after: i64, t: &dyn Translate) -> bool {
    format_schedule_relative(scheduled_at, before, t)
        != format_schedule_relative(scheduled_at, after, t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cadence_follows_distance() {
        let now = super::super::cron::parse_instant_ms("2026-07-01T09:00:00.000Z").unwrap();
        assert_eq!(tick_interval_ms("2026-07-01T09:00:30.000Z", now), 1_000);
        assert_eq!(tick_interval_ms("2026-07-01T10:00:00.000Z", now), 60_000);
        assert_eq!(tick_interval_ms("2026-07-10T09:00:00.000Z", now), 600_000);
    }
}
