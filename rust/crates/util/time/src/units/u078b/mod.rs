//! Native implementation of `packages/util/time`.

mod calendar;
mod cron;
mod duration;
mod instant;
mod recurrence;
mod rrule;
mod tz;

pub use cron::{CRON_SEARCH_HORIZON_YEARS, Cron, CronFields};
pub use duration::{Duration, DurationParts};
pub use instant::{
    InstantRejection, InstantResult, LocalCalendarRejection, LocalCalendarResult,
    LocalCalendarTime, MAX_FOUR_DIGIT_YEAR_MS, MIN_FOUR_DIGIT_YEAR_MS, TimeZoneRejection,
    TimeZoneResult, canonicalize_time_zone, format_four_digit_year_instant, four_digit_year_epoch,
    is_four_digit_year_instant, parse_local_calendar, parse_offset_instant, resolve_local_instant,
};
pub use recurrence::{
    RecurrenceInputError, RecurrenceOccurrence, RecurrenceRejection, RecurrenceResult,
    recurrence_decision,
};
pub use rrule::RRule;

/// Validate and canonicalize one caller-supplied IANA zone at a wire boundary.
pub fn canonical_client_time_zone(value: &str) -> Option<String> {
    match canonicalize_time_zone(value) {
        TimeZoneResult::Accepted { time_zone } => Some(time_zone),
        TimeZoneResult::Rejected { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_decomposes_whole_parts() {
        let duration = Duration::from_milliseconds(90_061.5)
            .unwrap()
            .decompose()
            .unwrap();
        assert_eq!(
            (duration.minutes, duration.seconds, duration.milliseconds),
            (1, 30, 61.5)
        );
    }

    #[test]
    fn rejects_february_thirty() {
        assert!(matches!(
            parse_local_calendar("2024-02-30", "00:00:00"),
            LocalCalendarResult::Rejected {
                reason: LocalCalendarRejection::NotACalendarDate
            }
        ));
    }

    #[test]
    fn parses_numeric_offset() {
        assert_eq!(
            parse_offset_instant("2024-01-01T01:00:00.000+01:00"),
            InstantResult::Accepted {
                epoch: 1_704_067_200_000
            }
        );
    }

    #[test]
    fn resolves_new_york_gap_and_overlap() {
        let gap = LocalCalendarTime {
            year: 2026,
            month: 3,
            day: 8,
            hour: 2,
            minute: 30,
            second: 0,
            millisecond: 0,
        };
        assert_eq!(
            resolve_local_instant(gap, "America/New_York").unwrap(),
            None
        );
        let overlap = LocalCalendarTime {
            hour: 1,
            month: 11,
            day: 1,
            ..gap
        };
        assert_eq!(
            resolve_local_instant(overlap, "America/New_York").unwrap(),
            Some(1_793_511_000_000)
        );
    }

    fn rrule(value: &str) -> RRule {
        let RecurrenceResult::Accepted { rule } = RRule::parse(value) else {
            panic!("valid rrule")
        };
        rule
    }

    #[test]
    fn rrule_daily_fills_start_time() {
        let rule = rrule("DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY");
        assert_eq!(
            rule.next(1_789_516_800_000.0).unwrap().as_deref(),
            Some("2026-09-16T01:00:00.000Z")
        );
    }

    #[test]
    fn rrule_weekly_interval_matches_rfc_example() {
        let rule = rrule(
            "DTSTART;TZID=America/New_York:19970805T090000\nRRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,SU;WKST=MO;COUNT=4",
        );
        assert_eq!(
            rule.next(870_782_400_000.0).unwrap().as_deref(),
            Some("1997-08-05T13:00:00.000Z")
        );
    }

    #[test]
    fn rrule_minutely_jumps_from_ancient_start() {
        let rule = rrule("DTSTART:01000101T000000Z\nRRULE:FREQ=MINUTELY");
        assert_eq!(
            rule.next(1_791_504_030_000.0).unwrap().as_deref(),
            Some("2026-10-09T00:01:00.000Z")
        );
    }

    #[test]
    fn resolves_far_future_posix_zone_rules() {
        let local = LocalCalendarTime {
            year: 9999,
            month: 12,
            day: 30,
            hour: 20,
            minute: 0,
            second: 0,
            millisecond: 0,
        };
        assert_eq!(
            resolve_local_instant(local, "America/Los_Angeles").unwrap(),
            Some(253_402_228_800_000)
        );
    }

    fn epoch(text: &str) -> f64 {
        match four_digit_year_epoch(text) {
            InstantResult::Accepted { epoch } => epoch as f64,
            InstantResult::Rejected { reason } => panic!("bad test instant {text}: {reason:?}"),
        }
    }

    #[test]
    fn rrule_matches_core_oracle_occurrences() {
        let weekly = rrule("DTSTART:20260916T013000Z\nRRULE:FREQ=WEEKLY");
        assert_eq!(
            weekly
                .next(epoch("2027-03-01T00:00:00.000Z"))
                .unwrap()
                .as_deref(),
            Some("2027-03-03T01:30:00.000Z")
        );
        let month_end = rrule("DTSTART:20260131T010000Z\nRRULE:FREQ=MONTHLY");
        assert_eq!(
            month_end
                .next(epoch("2026-09-16T00:00:00.000Z"))
                .unwrap()
                .as_deref(),
            Some("2026-10-31T01:00:00.000Z")
        );
        assert_eq!(
            month_end
                .next(epoch("2026-01-31T01:00:00.000Z"))
                .unwrap()
                .as_deref(),
            Some("2026-03-31T01:00:00.000Z")
        );
        let leap = rrule("DTSTART:20240229T010000Z\nRRULE:FREQ=YEARLY");
        assert_eq!(
            leap.next(epoch("2026-09-16T00:00:00.000Z"))
                .unwrap()
                .as_deref(),
            Some("2028-02-29T01:00:00.000Z")
        );
    }

    #[test]
    fn rrule_skips_gap_and_uses_overlap_once() {
        let counted =
            rrule("DTSTART;TZID=America/New_York:20260307T023000\nRRULE:FREQ=DAILY;COUNT=3");
        assert_eq!(
            counted
                .next(epoch("2026-03-07T00:00:00.000Z"))
                .unwrap()
                .as_deref(),
            Some("2026-03-07T07:30:00.000Z")
        );
        assert_eq!(
            counted
                .next(epoch("2026-03-07T07:30:00.000Z"))
                .unwrap()
                .as_deref(),
            Some("2026-03-09T06:30:00.000Z")
        );
        let fallback = rrule("DTSTART;TZID=America/New_York:20261101T013000\nRRULE:FREQ=DAILY");
        assert_eq!(
            fallback
                .next(epoch("2026-11-01T00:00:00.000Z"))
                .unwrap()
                .as_deref(),
            Some("2026-11-01T05:30:00.000Z")
        );
    }

    #[test]
    fn rrule_combines_monthly_and_yearly_selectors() {
        let intersection =
            rrule("DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=1,15;BYDAY=MO");
        assert_eq!(
            intersection
                .next(epoch("2026-09-16T00:00:00.000Z"))
                .unwrap()
                .as_deref(),
            Some("2027-02-01T01:00:00.000Z")
        );
        let ordinal = rrule(
            "DTSTART;TZID=America/New_York:20260307T023000\nRRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=2SU;BYHOUR=2;BYMINUTE=30",
        );
        assert_eq!(
            ordinal.next(epoch("2026-09-16T00:00:00.000Z")).unwrap(),
            None
        );
        let week = rrule("DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=1;BYDAY=MO");
        assert_eq!(
            week.next(epoch("2026-09-16T00:00:00.000Z"))
                .unwrap()
                .as_deref(),
            Some("2027-01-04T01:00:00.000Z")
        );
    }

    #[test]
    fn cron_canonicalizes_oracle_field_vectors() {
        let vectors = [
            ("30,10,20 * * * *", "10-30/10 * * * *"),
            ("1,2,5 0 * * *", "1-2,5 0 * * *"),
            ("*/1 * * * *", "* * * * *"),
            ("0-59/1 0 * * *", "0-59 0 * * *"),
            ("0-59 0-23 1-31 1-12 0-7", "0-59 0-23 1-31 1-12 0-6"),
            ("0 0 * * 7", "0 0 * * 0"),
            ("0 0 * * 5-7", "0 0 * * 0,5-6"),
            ("1,3,5 * * * *", "1-5/2 * * * *"),
            ("00 09 * * 5,4,3,2,1", "0 9 * * 1-5"),
            ("0 9 */2,4 * *", "0 9 */2,4 * *"),
            ("*,5 0 * * *", "* 0 * * *"),
            ("5,* 0 * * *", "0-59 0 * * *"),
        ];
        for (input, expected) in vectors {
            let RecurrenceResult::Accepted { rule } = Cron::parse(input, "UTC") else {
                panic!("valid cron vector {input}")
            };
            assert_eq!(rule.expression(), expected, "input {input}");
        }
    }

    #[test]
    fn cron_daily_finds_next_utc_occurrence() {
        let RecurrenceResult::Accepted { rule } = Cron::parse("30 1 * * *", "UTC") else {
            panic!("valid cron rule")
        };
        assert_eq!(
            rule.next(1_789_516_800_000.0).unwrap().as_deref(),
            Some("2026-09-16T01:30:00.000Z")
        );
    }
}
