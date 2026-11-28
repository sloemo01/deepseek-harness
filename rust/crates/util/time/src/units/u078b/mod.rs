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

    mod oracle_matrix_tests;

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
    fn rrule_resolve_finds_sparse_latest_and_future() {
        let rule = rrule("DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY");
        let resolved = rule
            .resolve(
                "2026-09-16T01:00:00.000Z",
                epoch("2026-12-01T00:00:00.000Z"),
            )
            .unwrap();
        assert_eq!(resolved.occurrence_at, "2026-09-16T01:00:00.000Z");
        assert_eq!(
            resolved.next_scheduled_at.as_deref(),
            Some("2027-09-16T01:00:00.000Z")
        );
    }

    #[test]
    fn rrule_gap_does_not_count_missing_wall_time() {
        let rule = rrule("DTSTART;TZID=America/New_York:20260307T023000\nRRULE:FREQ=DAILY;COUNT=3");
        let resolved = rule
            .resolve(
                "2026-03-07T07:30:00.000Z",
                epoch("2026-03-08T12:00:00.000Z"),
            )
            .unwrap();
        assert_eq!(resolved.occurrence_at, "2026-03-07T07:30:00.000Z");
        assert_eq!(
            resolved.next_scheduled_at.as_deref(),
            Some("2026-03-09T06:30:00.000Z")
        );
    }

    #[test]
    fn rrule_largest_interval_has_only_dtstart_in_range() {
        for frequency in ["MINUTELY", "HOURLY", "DAILY", "WEEKLY", "MONTHLY", "YEARLY"] {
            let rule = rrule(&format!(
                "DTSTART:20260916T010000Z\nRRULE:FREQ={frequency};INTERVAL=9007199254740991"
            ));
            assert_eq!(
                rule.next(epoch("2026-09-16T00:00:00.000Z"))
                    .unwrap()
                    .as_deref(),
                Some("2026-09-16T01:00:00.000Z"),
                "{frequency}"
            );
            assert_eq!(
                rule.next(epoch("2026-09-16T01:00:00.000Z")).unwrap(),
                None,
                "{frequency}"
            );
        }
    }

    #[test]
    fn instant_profiles_match_oracle_rejections() {
        for value in [
            "2026-03-08T02:30:00Z",
            "2026-03-08T02:30:00.000+00:00",
            "2026-03-08T02:30:00.00Z",
            "0000-01-01T00:00:00.000Z",
            "2026-3-08T02:30:00.000Z",
        ] {
            assert_eq!(
                four_digit_year_epoch(value),
                InstantResult::Rejected {
                    reason: InstantRejection::NotRfc3339
                },
                "{value}"
            );
        }
        assert_eq!(
            four_digit_year_epoch("2026-02-30T02:30:00.000Z"),
            InstantResult::Rejected {
                reason: InstantRejection::NotACalendarDate
            }
        );
        assert_eq!(
            parse_offset_instant("2026-03-08T02:30:00-00:00"),
            InstantResult::Rejected {
                reason: InstantRejection::InvalidNumericOffset
            }
        );
        assert_eq!(
            format_four_digit_year_instant(MIN_FOUR_DIGIT_YEAR_MS as f64).as_deref(),
            Some("0001-01-01T00:00:00.000Z")
        );
        assert_eq!(
            format_four_digit_year_instant(MAX_FOUR_DIGIT_YEAR_MS as f64).as_deref(),
            Some("9999-12-31T23:59:59.999Z")
        );
    }

    #[test]
    fn canonical_zone_aliases_match_tzdata() {
        assert_eq!(
            canonical_client_time_zone("US/Eastern").as_deref(),
            Some("America/New_York")
        );
        assert_eq!(canonical_client_time_zone("UTC").as_deref(), Some("UTC"));
        assert_eq!(canonical_client_time_zone("Not/A_Real_Zone"), None);
        assert_eq!(canonical_client_time_zone("Asia"), None);
        let cases = [
            ("Asia/Chongqing", "Asia/Shanghai"),
            ("Asia/Kathmandu", "Asia/Katmandu"),
            ("Africa/Accra", "Africa/Accra"),
            ("america/new_york", "America/New_York"),
            ("Etc/UTC", "UTC"),
            ("Etc/GMT+0", "UTC"),
            ("Europe/Kyiv", "Europe/Kiev"),
        ];
        for (input, expected) in cases {
            assert_eq!(
                canonical_client_time_zone(input).as_deref(),
                Some(expected),
                "{input}"
            );
        }
    }

    #[test]
    fn rrule_validation_messages_match_oracle() {
        let vectors = [
            (
                "RRULE:FREQ=DAILY",
                "rrule must contain one DTSTART line followed by one RRULE line.",
            ),
            (
                "DTSTART:20260916T010000\nRRULE:FREQ=DAILY",
                "DTSTART must use UTC with Z or a local date-time with an explicit TZID.",
            ),
            (
                "DTSTART:00991231T000000Z\nRRULE:FREQ=DAILY",
                "DTSTART must be a real calendar date and time in years 0100 through 9999.",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;FREQ=WEEKLY",
                "RRULE fields must be non-empty and unique.",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:freq=daily",
                "RRULE supports only FREQ, INTERVAL, COUNT, UNTIL, WKST, BYSECOND, BYMINUTE, BYHOUR, BYDAY, BYMONTHDAY, BYYEARDAY, BYWEEKNO, BYMONTH, BYSETPOS.",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:INTERVAL=2",
                "RRULE must contain FREQ.",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;INTERVAL=0",
                "INTERVAL must be a positive safe integer.",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;COUNT=1001",
                "COUNT must be an integer from 1 to 1000; use UNTIL for a longer finite recurrence.",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;UNTIL=20260917T010000",
                "UNTIL must be an absolute UTC date-time ending in Z.",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;BYSECOND=-1",
                "BYSECOND values must be integers from 0 to 59.",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;BYHOUR=12,12",
                "BYHOUR values must be unique.",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYWEEKNO=1",
                "BYWEEKNO requires FREQ=YEARLY.",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=SECONDLY;INTERVAL=300",
                "FREQ=SECONDLY is not supported; occurrences must be at least 60 seconds apart.",
            ),
        ];
        for (input, detail) in vectors {
            let RecurrenceResult::Rejected {
                reason,
                detail: actual,
                ..
            } = RRule::parse(input)
            else {
                panic!("accepted invalid fixture {input}")
            };
            let expected_reason = if input.contains("SECONDLY") {
                RecurrenceRejection::Density
            } else {
                RecurrenceRejection::Syntax
            };
            assert_eq!(reason, expected_reason, "{input}");
            assert_eq!(actual, detail, "{input}");
        }
    }

    #[test]
    fn rrule_matches_oracle_recurrence_matrix() {
        let cases = [
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY",
                "2026-09-16T00:00:00.000Z",
                "2026-09-16T01:00:00.000Z",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;BYDAY=MO,TU,WE,TH,FR",
                "2026-09-18T01:00:00.000Z",
                "2026-09-21T01:00:00.000Z",
            ),
            (
                "DTSTART:20260916T013000Z\nRRULE:FREQ=WEEKLY",
                "2027-03-01T00:00:00.000Z",
                "2027-03-03T01:30:00.000Z",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;BYDAY=MO,FR",
                "2026-09-18T01:00:00.000Z",
                "2026-09-21T01:00:00.000Z",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYDAY=-1FR",
                "2026-09-16T00:00:00.000Z",
                "2026-09-25T01:00:00.000Z",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=1,15;BYDAY=MO",
                "2026-09-16T00:00:00.000Z",
                "2027-02-01T01:00:00.000Z",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYDAY=2SU",
                "2026-09-16T00:00:00.000Z",
                "2027-01-10T01:00:00.000Z",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYDAY=53MO",
                "2026-09-16T00:00:00.000Z",
                "2029-12-31T01:00:00.000Z",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYYEARDAY=-1",
                "2026-09-16T00:00:00.000Z",
                "2026-12-31T01:00:00.000Z",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=1",
                "2026-09-16T00:00:00.000Z",
                "2027-01-04T01:00:00.000Z",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=1;BYDAY=MO",
                "2029-12-01T00:00:00.000Z",
                "2029-12-31T01:00:00.000Z",
            ),
            (
                "DTSTART:20260107T020000Z\nRRULE:FREQ=WEEKLY;BYHOUR=2,3;BYDAY=WE,SA;BYSETPOS=2,-3;COUNT=4",
                "2026-01-07T00:00:00.000Z",
                "2026-01-07T03:00:00.000Z",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;BYMONTH=2",
                "2026-09-16T00:00:00.000Z",
                "2027-02-01T01:00:00.000Z",
            ),
            (
                "DTSTART;TZID=Asia/Singapore:20260916T090000\nRRULE:FREQ=HOURLY;INTERVAL=5",
                "2026-09-17T00:00:00.000Z",
                "2026-09-17T02:00:00.000Z",
            ),
            (
                "DTSTART;TZID=America/New_York:20261101T000000\nRRULE:FREQ=MINUTELY;INTERVAL=15",
                "2026-11-01T06:15:00.000Z",
                "2026-11-01T07:00:00.000Z",
            ),
        ];
        for (text, after, expected) in cases {
            assert_eq!(
                rrule(text).next(epoch(after)).unwrap().as_deref(),
                Some(expected),
                "{text} after {after}"
            );
        }
    }

    #[test]
    fn rrule_matches_oracle_advanced_recurrence_matrix() {
        let cases = [
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYDAY=2TU",
                "2026-09-16T00:00:00.000Z",
                "2026-10-13T01:00:00.000Z",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYDAY=-2TU",
                "2026-09-16T00:00:00.000Z",
                "2026-09-22T01:00:00.000Z",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=-1",
                "2026-09-16T00:00:00.000Z",
                "2026-09-30T01:00:00.000Z",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;INTERVAL=3",
                "2026-09-16T00:00:00.000Z",
                "2026-09-16T01:00:00.000Z",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=29",
                "2026-09-16T00:00:00.000Z",
                "2028-02-29T01:00:00.000Z",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=1,7",
                "2026-09-16T00:00:00.000Z",
                "2027-01-16T01:00:00.000Z",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYYEARDAY=-2",
                "2026-09-16T00:00:00.000Z",
                "2026-12-30T01:00:00.000Z",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=-1;BYDAY=MO",
                "2026-09-16T00:00:00.000Z",
                "2026-12-28T01:00:00.000Z",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=1;WKST=SU",
                "2026-09-16T00:00:00.000Z",
                "2027-01-03T01:00:00.000Z",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=2SU",
                "2026-09-16T00:00:00.000Z",
                "2027-03-14T01:00:00.000Z",
            ),
            (
                "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYDAY=-1MO",
                "2026-09-16T00:00:00.000Z",
                "2026-12-28T01:00:00.000Z",
            ),
            (
                "DTSTART;TZID=America/New_York:19970805T090000\nRRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,SU;WKST=SU",
                "1997-08-05T12:00:00.000Z",
                "1997-08-05T13:00:00.000Z",
            ),
            (
                "DTSTART:20260101T000000Z\nRRULE:FREQ=DAILY;BYHOUR=18,9;BYMINUTE=30,10;BYSECOND=0",
                "2026-01-01T09:05:00.000Z",
                "2026-01-01T09:10:00.000Z",
            ),
            (
                "DTSTART:20260916T090000Z\nRRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1",
                "2026-09-16T00:00:00.000Z",
                "2026-09-30T09:00:00.000Z",
            ),
            (
                "DTSTART;TZID=Asia/Singapore:20260916T090000\nRRULE:FREQ=DAILY;UNTIL=20260917T010000Z",
                "2026-09-16T01:00:00.000Z",
                "2026-09-17T01:00:00.000Z",
            ),
        ];
        for (text, after, expected) in cases {
            assert_eq!(
                rrule(text).next(epoch(after)).unwrap().as_deref(),
                Some(expected),
                "{text} after {after}"
            );
        }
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
