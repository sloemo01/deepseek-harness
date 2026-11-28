//! Reference clock for relative "time remaining" text, ported from
//! `relative-clock.ts` as a platform-neutral scheduling contract.

/// Refresh period for relative-time text.
pub const RELATIVE_CLOCK_PERIOD_MS: u64 = 30_000;

/// Longest delay a timer holds, about 24.8 days; a longer delay fires at once.
pub const TIMER_LIMIT_MS: i64 = 2_i64.pow(31) - 1;

/// Delay before the extra wake sample, or `None` when no extra timer is armed.
///
/// An instant already past samples at once; an instant beyond the signed timer
/// limit is left to the ordinary period.
pub fn wake_delay_ms(now: i64, wake_at: Option<i64>) -> Option<u64> {
    let wake_at = wake_at?;
    if wake_at - now > TIMER_LIMIT_MS {
        return None;
    }
    Some((wake_at - now).max(0) as u64)
}

/// Value the hook publishes at a wake: the clock sample is never earlier than
/// the requested wake instant because the platform clock can read slightly
/// behind the timer's own clock.
pub fn wake_sample(now: i64, wake_at: i64) -> i64 {
    now.max(wake_at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wake_delay_clamps_past_and_rejects_beyond_timer_limit() {
        assert_eq!(wake_delay_ms(100, Some(50)), Some(0));
        assert_eq!(wake_delay_ms(100, Some(160)), Some(60));
        assert_eq!(wake_delay_ms(100, Some(100 + TIMER_LIMIT_MS + 1)), None);
    }

    #[test]
    fn wake_sample_never_precedes_target() {
        assert_eq!(wake_sample(99, 100), 100);
        assert_eq!(wake_sample(101, 100), 101);
    }
}
