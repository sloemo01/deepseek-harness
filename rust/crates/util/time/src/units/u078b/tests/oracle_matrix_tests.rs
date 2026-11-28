use super::*;

fn epoch_lenient(text: &str) -> f64 {
    match parse_offset_instant(text) {
        InstantResult::Accepted { epoch } => epoch as f64,
        InstantResult::Rejected { reason } => panic!("bad matrix instant {text}: {reason:?}"),
    }
}

#[test]
fn rrule_oracle_matrix() {
    let cases: &[(&str, &str, Option<&str>)] = &[
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;INTERVAL=3",
            "2026-09-16T00:00:00.000Z",
            Some("2026-09-16T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;BYDAY=SU",
            "2026-09-16T00:00:00.000Z",
            Some("2026-09-20T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;BYMONTH=1;BYDAY=MO",
            "2026-09-16T00:00:00.000Z",
            Some("2027-01-04T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;BYHOUR=0,23;BYMINUTE=0,30;BYSECOND=59",
            "2026-09-16T00:00:00.000Z",
            Some("2026-09-16T23:00:59.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;BYDAY=MO,TU,WE,TH,FR,SA,SU;BYHOUR=0,23",
            "2026-09-16T00:00:00.000Z",
            Some("2026-09-16T23:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;INTERVAL=3;BYDAY=SU;WKST=WE",
            "2026-09-16T00:00:00.000Z",
            Some("2026-09-20T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;BYDAY=MO;BYMONTH=2",
            "2026-09-16T00:00:00.000Z",
            Some("2027-02-01T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=1,15,-1",
            "2026-09-16T00:00:00.000Z",
            Some("2026-09-30T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;INTERVAL=2;BYMONTHDAY=31",
            "2026-09-16T00:00:00.000Z",
            Some("2027-01-31T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYDAY=MO",
            "2026-09-16T00:00:00.000Z",
            Some("2026-09-21T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYDAY=1MO,-1FR",
            "2026-09-16T00:00:00.000Z",
            Some("2026-09-25T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYDAY=MO;BYMONTHDAY=1,15",
            "2026-09-16T00:00:00.000Z",
            Some("2027-02-01T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYMONTH=1;BYDAY=MO",
            "2026-09-16T00:00:00.000Z",
            Some("2027-01-04T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYDAY=MO,TU;BYSETPOS=1,-1",
            "2026-09-16T00:00:00.000Z",
            Some("2026-09-29T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=29",
            "2026-09-16T00:00:00.000Z",
            Some("2028-02-29T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTHDAY=1",
            "2026-09-16T00:00:00.000Z",
            Some("2026-10-01T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTHDAY=-31",
            "2026-09-16T00:00:00.000Z",
            Some("2026-10-01T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYYEARDAY=1,-1",
            "2026-09-16T00:00:00.000Z",
            Some("2026-12-31T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYYEARDAY=100;BYMONTH=4",
            "2026-09-16T00:00:00.000Z",
            Some("2027-04-10T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=1",
            "2026-09-16T00:00:00.000Z",
            Some("2027-01-04T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=-1",
            "2026-09-16T00:00:00.000Z",
            Some("2026-12-28T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=1,-1;BYDAY=SU",
            "2026-09-16T00:00:00.000Z",
            Some("2027-01-03T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=2;WKST=SU",
            "2026-09-16T00:00:00.000Z",
            Some("2027-01-10T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYDAY=MO",
            "2026-09-16T00:00:00.000Z",
            Some("2026-09-21T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYDAY=1MO",
            "2026-09-16T00:00:00.000Z",
            Some("2027-01-04T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYDAY=-1MO",
            "2026-09-16T00:00:00.000Z",
            Some("2026-12-28T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=1MO",
            "2026-09-16T00:00:00.000Z",
            Some("2027-03-01T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=3,4;BYDAY=-1FR",
            "2026-09-16T00:00:00.000Z",
            Some("2027-03-26T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=12;BYMONTHDAY=25;BYDAY=MO",
            "2026-09-16T00:00:00.000Z",
            Some("2028-12-25T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=29;BYDAY=MO",
            "2026-09-16T00:00:00.000Z",
            Some("2044-02-29T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYDAY=MO;BYSETPOS=1,-1",
            "2026-09-16T00:00:00.000Z",
            Some("2026-12-28T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;INTERVAL=2;BYMONTH=9",
            "2026-09-16T00:00:00.000Z",
            Some("2026-09-16T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;INTERVAL=3",
            "2027-06-15T12:00:00.000Z",
            Some("2027-06-16T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;BYDAY=SU",
            "2027-06-15T12:00:00.000Z",
            Some("2027-06-20T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=1,15,-1",
            "2027-06-15T12:00:00.000Z",
            Some("2027-06-30T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYDAY=MO",
            "2027-06-15T12:00:00.000Z",
            Some("2027-06-21T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=29",
            "2027-06-15T12:00:00.000Z",
            Some("2028-02-29T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=1",
            "2027-06-15T12:00:00.000Z",
            Some("2028-01-03T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYDAY=MO",
            "2027-06-15T12:00:00.000Z",
            Some("2027-06-21T01:00:00.000Z"),
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=29;BYDAY=MO",
            "2027-06-15T12:00:00.000Z",
            Some("2044-02-29T01:00:00.000Z"),
        ),
    ];
    for (text, after, expected) in cases {
        assert_eq!(
            rrule(text).next(epoch(after)).unwrap().as_deref(),
            *expected,
            "{text} after {after}"
        );
    }
}

#[test]
fn rrule_oracle_rejects_duplicate_normalized_signed_values() {
    let result = RRule::parse("DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=5,+5,05");
    assert!(matches!(
        result,
        RecurrenceResult::Rejected {
            reason: RecurrenceRejection::Syntax,
            ..
        }
    ));
}

#[test]
fn cron_oracle_matrix() {
    let cases: &[(&str, &str, &str, Option<&str>)] = &[
        (
            "2026-09-16T09:29:59.999Z",
            "30 9 * * *",
            "UTC",
            Some("2026-09-16T09:30:00.000Z"),
        ),
        (
            "2026-09-16T09:30:00.000Z",
            "30 9 * * *",
            "UTC",
            Some("2026-09-17T09:30:00.000Z"),
        ),
        (
            "2026-04-01T00:00:00Z",
            "0 0 31 * *",
            "UTC",
            Some("2026-05-31T00:00:00.000Z"),
        ),
        (
            "2026-01-01T00:00:00Z",
            "0 0 29 2 *",
            "UTC",
            Some("2028-02-29T00:00:00.000Z"),
        ),
        (
            "2026-09-16T00:00:00Z",
            "0 0 * 1 *",
            "UTC",
            Some("2027-01-01T00:00:00.000Z"),
        ),
        (
            "2026-03-01T00:00:00Z",
            "30 2 * 3 0",
            "America/New_York",
            Some("2026-03-01T07:30:00.000Z"),
        ),
        (
            "2026-10-25T00:00:00Z",
            "30 1 * 11 0",
            "America/New_York",
            Some("2026-11-01T05:30:00.000Z"),
        ),
        (
            "2026-09-01T00:00:00Z",
            "0 0 13 * 5",
            "UTC",
            Some("2026-09-04T00:00:00.000Z"),
        ),
        (
            "2026-09-12T00:00:00Z",
            "0 0 13 * 5",
            "UTC",
            Some("2026-09-13T00:00:00.000Z"),
        ),
        (
            "2026-09-01T00:00:00Z",
            "0 9 */2 * 1",
            "UTC",
            Some("2026-09-07T09:00:00.000Z"),
        ),
        (
            "2026-09-13T00:00:00Z",
            "0 9 */2 * 1",
            "UTC",
            Some("2026-09-21T09:00:00.000Z"),
        ),
        (
            "2026-09-02T00:00:00Z",
            "0 9 1-31 * */2",
            "UTC",
            Some("2026-09-03T09:00:00.000Z"),
        ),
        (
            "2026-09-02T00:00:00Z",
            "0 9 */2 * */2",
            "UTC",
            Some("2026-09-03T09:00:00.000Z"),
        ),
        (
            "2026-09-13T00:00:00Z",
            "0 9 * * 1",
            "UTC",
            Some("2026-09-14T09:00:00.000Z"),
        ),
        (
            "0001-01-01T00:00:00Z",
            "0 0 * * *",
            "Etc/GMT-1",
            Some("0001-01-01T23:00:00.000Z"),
        ),
        (
            "9999-12-31T23:00:00Z",
            "* * * * *",
            "UTC",
            Some("9999-12-31T23:01:00.000Z"),
        ),
        (
            "2026-01-01T00:00:00Z",
            "8,0,1,4,7 9 * * *",
            "UTC",
            Some("2026-01-01T09:00:00.000Z"),
        ),
    ];
    for (floor, expression, zone, expected) in cases {
        let RecurrenceResult::Accepted { rule } = Cron::parse(expression, zone) else {
            panic!("valid cron matrix rule {expression}")
        };
        assert_eq!(
            rule.next(epoch_lenient(floor)).unwrap().as_deref(),
            *expected,
            "{expression} in {zone} after {floor}"
        );
    }
}

#[test]
fn rrule_resolve_oracle_matrix() {
    let cases: &[(&str, &str, &str, &str, &str, Option<&str>)] = &[
        (
            "yearly_sparse",
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY",
            "2026-09-16T01:00:00.000Z",
            "2026-12-01T00:00:00.000Z",
            "2026-09-16T01:00:00.000Z",
            Some("2027-09-16T01:00:00.000Z"),
        ),
        (
            "minutely_dense",
            "DTSTART:20260101T000000Z\nRRULE:FREQ=MINUTELY",
            "2026-01-01T00:00:00.000Z",
            "2026-10-01T01:02:03.000Z",
            "2026-10-01T01:02:00.000Z",
            Some("2026-10-01T01:03:00.000Z"),
        ),
        (
            "gap_count",
            "DTSTART;TZID=America/New_York:20260307T023000\nRRULE:FREQ=DAILY;COUNT=3",
            "2026-03-07T07:30:00.000Z",
            "2026-03-08T12:00:00.000Z",
            "2026-03-07T07:30:00.000Z",
            Some("2026-03-09T06:30:00.000Z"),
        ),
        (
            "gap_endless",
            "DTSTART;TZID=America/New_York:20260307T023000\nRRULE:FREQ=DAILY",
            "2026-03-07T07:30:00.000Z",
            "2026-03-08T05:00:00.000Z",
            "2026-03-07T07:30:00.000Z",
            Some("2026-03-09T06:30:00.000Z"),
        ),
        (
            "overlap",
            "DTSTART;TZID=America/New_York:20261101T013000\nRRULE:FREQ=DAILY",
            "2026-11-01T05:30:00.000Z",
            "2026-11-01T06:15:00.000Z",
            "2026-11-01T05:30:00.000Z",
            Some("2026-11-02T06:30:00.000Z"),
        ),
        (
            "until",
            "DTSTART;TZID=Asia/Singapore:20260916T090000\nRRULE:FREQ=DAILY;UNTIL=20260917T010000Z",
            "2026-09-16T01:00:00.000Z",
            "2026-09-18T01:00:00.000Z",
            "2026-09-17T01:00:00.000Z",
            None,
        ),
        (
            "committed_before",
            "DTSTART:20260916T090000Z\nRRULE:FREQ=DAILY",
            "2026-09-16T08:00:00.000Z",
            "2026-09-16T08:30:00.000Z",
            "2026-09-16T08:00:00.000Z",
            Some("2026-09-16T09:00:00.000Z"),
        ),
        (
            "later_start",
            "DTSTART;TZID=Asia/Singapore:20300916T090000\nRRULE:FREQ=DAILY",
            "2026-09-16T01:00:00.000Z",
            "2026-09-16T01:00:00.000Z",
            "2026-09-16T01:00:00.000Z",
            Some("2030-09-16T01:00:00.000Z"),
        ),
    ];
    for (name, text, saved, decision, occurrence, next) in cases {
        let resolved = rrule(text).resolve(saved, epoch_lenient(decision)).unwrap();
        assert_eq!(resolved.occurrence_at, *occurrence, "{name}");
        assert_eq!(resolved.next_scheduled_at.as_deref(), *next, "{name}");
    }
}

#[test]
fn rrule_extra_oracle_matrix() {
    let cases: &[(&str, &str, &str)] = &[
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MINUTELY;BYSECOND=0,30,59",
            "2026-09-16T00:00:00.000Z",
            "REJECT:density:BYSECOND must contain one value; occurrences must be at least 60 seconds apart.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MINUTELY;INTERVAL=7;BYSECOND=30",
            "2026-09-16T00:00:00.000Z",
            "REJECT:syntax:FREQ=MINUTELY does not support BY rule parts; use FREQ=DAILY or FREQ=WEEKLY with BYHOUR and BYMINUTE.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=HOURLY;BYMINUTE=15,45;BYSECOND=10,50",
            "2026-09-16T00:00:00.000Z",
            "REJECT:density:BYSECOND must contain one value; occurrences must be at least 60 seconds apart.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=HOURLY;INTERVAL=5;BYMINUTE=3",
            "2026-09-16T00:00:00.000Z",
            "REJECT:syntax:FREQ=HOURLY does not support BY rule parts; use FREQ=DAILY or FREQ=WEEKLY with BYHOUR and BYMINUTE.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;BYHOUR=1,13;BYMINUTE=30;BYSECOND=20",
            "2026-09-16T00:00:00.000Z",
            "2026-09-16T01:30:20.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;INTERVAL=4;BYHOUR=0",
            "2026-09-16T00:00:00.000Z",
            "2026-09-20T00:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;BYDAY=MO,WE,FR;BYHOUR=9,17",
            "2026-09-16T00:00:00.000Z",
            "2026-09-16T09:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,SU;WKST=SU",
            "2026-09-16T00:00:00.000Z",
            "2026-09-27T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,SU;WKST=WE",
            "2026-09-16T00:00:00.000Z",
            "2026-09-20T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=2,4,6;BYDAY=MO,TU,WE,TH,FR",
            "2026-09-16T00:00:00.000Z",
            "2026-10-02T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=-1;BYHOUR=23,1",
            "2026-09-16T00:00:00.000Z",
            "2026-09-30T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;INTERVAL=6;BYDAY=2TU",
            "2026-09-16T00:00:00.000Z",
            "2027-03-09T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR,SA,SU;BYSETPOS=1",
            "2026-09-16T00:00:00.000Z",
            "2026-10-01T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1",
            "2026-09-16T00:00:00.000Z",
            "2026-09-30T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=1,2,3,4,5,6,7,8,9,10;BYSETPOS=3,-3",
            "2026-09-16T00:00:00.000Z",
            "2026-10-03T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYDAY=SA;BYSETPOS=2",
            "2026-09-16T00:00:00.000Z",
            "2026-10-10T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYYEARDAY=1,-1",
            "2026-09-16T00:00:00.000Z",
            "2026-12-31T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYYEARDAY=-100",
            "2026-09-16T00:00:00.000Z",
            "2026-09-23T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYYEARDAY=100;BYMONTH=1,2,3,4,5",
            "2026-09-16T00:00:00.000Z",
            "2027-04-10T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=29",
            "2026-09-16T00:00:00.000Z",
            "2028-02-29T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=9,10;BYMONTHDAY=16,17;BYDAY=WE,TH",
            "2026-09-16T00:00:00.000Z",
            "2026-09-16T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYDAY=1MO",
            "2026-09-16T00:00:00.000Z",
            "2027-01-04T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYDAY=-1MO",
            "2026-09-16T00:00:00.000Z",
            "2026-12-28T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYDAY=1MO,2MO,-1MO",
            "2026-09-16T00:00:00.000Z",
            "2026-12-28T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=3,4;BYDAY=1MO,-1FR",
            "2026-09-16T00:00:00.000Z",
            "2027-03-01T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=1;BYDAY=MO",
            "2026-09-16T00:00:00.000Z",
            "2027-01-04T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=-2;BYDAY=SU",
            "2026-09-16T00:00:00.000Z",
            "2026-12-27T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=20,21;BYDAY=MO,FR",
            "2026-09-16T00:00:00.000Z",
            "2027-05-17T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=1;WKST=TH;BYDAY=WE,TH,FR,SA,SU",
            "2026-09-16T00:00:00.000Z",
            "2026-12-31T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=1;BYWEEKNO=1;BYDAY=MO,TU,WE,TH,FR,SA,SU",
            "2026-09-16T00:00:00.000Z",
            "2027-01-04T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=12;BYWEEKNO=-1;BYDAY=MO,TU,WE,TH,FR,SA,SU",
            "2026-09-16T00:00:00.000Z",
            "2026-12-28T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYDAY=MO;BYSETPOS=1",
            "2026-09-16T00:00:00.000Z",
            "2027-01-04T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYDAY=MO;BYSETPOS=-1",
            "2026-09-16T00:00:00.000Z",
            "2026-12-28T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=3,4;BYDAY=FR;BYSETPOS=1,-1",
            "2026-09-16T00:00:00.000Z",
            "2027-03-05T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYYEARDAY=1,100,200,-1;BYSETPOS=2,-2",
            "2026-09-16T00:00:00.000Z",
            "2027-04-10T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;INTERVAL=3",
            "2026-09-16T00:59:59.999Z",
            "2026-09-16T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;INTERVAL=3",
            "2026-09-16T01:00:00.000Z",
            "2026-09-19T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=16",
            "2026-09-16T00:59:59.999Z",
            "2026-09-16T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=16",
            "2026-09-16T01:00:00.000Z",
            "2026-10-16T01:00:00.000Z",
        ),
        (
            "DTSTART;TZID=America/New_York:20260307T023000\nRRULE:FREQ=DAILY",
            "2026-03-07T08:00:00Z",
            "2026-03-09T06:30:00.000Z",
        ),
        (
            "DTSTART;TZID=America/New_York:20261101T013000\nRRULE:FREQ=DAILY",
            "2026-11-01T04:00:00Z",
            "2026-11-01T05:30:00.000Z",
        ),
        (
            "DTSTART;TZID=Australia/Sydney:20260916T010000\nRRULE:FREQ=WEEKLY;BYDAY=SU",
            "2026-09-16T00:00:00.000Z",
            "2026-09-19T15:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;COUNT=1",
            "2026-09-16T00:00:00.000Z",
            "2026-09-16T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;COUNT=2",
            "2026-09-16T01:00:00.000Z",
            "2026-09-17T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;UNTIL=20260916T010000Z",
            "2026-09-16T00:00:00.000Z",
            "2026-09-16T01:00:00.000Z",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;UNTIL=20260917T010000Z",
            "2026-09-16T01:00:00.000Z",
            "2026-09-17T01:00:00.000Z",
        ),
    ];
    for (text, after, expected) in cases {
        if let Some(detail) = expected.strip_prefix("REJECT:") {
            let RecurrenceResult::Rejected {
                reason,
                detail: actual,
                ..
            } = RRule::parse(text)
            else {
                panic!("expected rejection for {text}")
            };
            assert!(
                detail.starts_with(&format!("{reason:?}").to_lowercase()),
                "{text}"
            );
            assert_eq!(
                actual.as_str(),
                detail.split_once(':').map_or("", |x| x.1),
                "{text}"
            );
        } else {
            let expected = if expected == &"null" {
                None
            } else {
                Some(*expected)
            };
            assert_eq!(
                rrule(text).next(epoch_lenient(after)).unwrap().as_deref(),
                expected,
                "{text} after {after}"
            );
        }
    }
}

#[test]
fn rrule_mixed_ordinal_weekdays_match_rrule_library() {
    let cases: &[(&str, Option<&str>)] = &[
        ("FREQ=YEARLY;BYDAY=MO,1TU", None),
        ("FREQ=YEARLY;BYDAY=1TU,MO", None),
        ("FREQ=YEARLY;BYMONTH=3,4;BYDAY=MO,1TU", None),
        ("FREQ=MONTHLY;BYDAY=MO,1TU", None),
        (
            "FREQ=MONTHLY;BYDAY=TU,1TU",
            Some("2026-10-06T01:00:00.000Z"),
        ),
        ("FREQ=YEARLY;BYDAY=TU,2TU", Some("2027-01-12T01:00:00.000Z")),
        (
            "FREQ=YEARLY;BYMONTH=3;BYDAY=TU,1TU",
            Some("2027-03-02T01:00:00.000Z"),
        ),
    ];
    for (rule, expected) in cases {
        let text = format!("DTSTART:20260916T010000Z\nRRULE:{rule}");
        assert_eq!(
            rrule(&text)
                .next(epoch_lenient("2026-09-16T00:00:00.000Z"))
                .unwrap()
                .as_deref(),
            *expected,
            "{rule}"
        );
    }
}

#[test]
fn rrule_oracle_sequences() {
    let cases: &[(&str, &[&str])] = &[
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;INTERVAL=3;BYHOUR=1,13;BYMINUTE=30;BYSECOND=20",
            &[
                "2026-09-16T01:30:20.000Z",
                "2026-09-16T13:30:20.000Z",
                "2026-09-19T01:30:20.000Z",
                "2026-09-19T13:30:20.000Z",
                "2026-09-22T01:30:20.000Z",
                "2026-09-22T13:30:20.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,SU;WKST=SU",
            &[
                "2026-09-27T01:00:00.000Z",
                "2026-09-29T01:00:00.000Z",
                "2026-10-11T01:00:00.000Z",
                "2026-10-13T01:00:00.000Z",
                "2026-10-25T01:00:00.000Z",
                "2026-10-27T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,SU;WKST=WE",
            &[
                "2026-09-20T01:00:00.000Z",
                "2026-09-22T01:00:00.000Z",
                "2026-10-04T01:00:00.000Z",
                "2026-10-06T01:00:00.000Z",
                "2026-10-18T01:00:00.000Z",
                "2026-10-20T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=1,15,-1",
            &[
                "2026-09-30T01:00:00.000Z",
                "2026-10-01T01:00:00.000Z",
                "2026-10-15T01:00:00.000Z",
                "2026-10-31T01:00:00.000Z",
                "2026-11-01T01:00:00.000Z",
                "2026-11-15T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;INTERVAL=2;BYMONTHDAY=31",
            &[
                "2027-01-31T01:00:00.000Z",
                "2027-03-31T01:00:00.000Z",
                "2027-05-31T01:00:00.000Z",
                "2027-07-31T01:00:00.000Z",
                "2028-01-31T01:00:00.000Z",
                "2028-03-31T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYDAY=1MO,-1FR",
            &[
                "2026-09-25T01:00:00.000Z",
                "2026-10-05T01:00:00.000Z",
                "2026-10-30T01:00:00.000Z",
                "2026-11-02T01:00:00.000Z",
                "2026-11-27T01:00:00.000Z",
                "2026-12-07T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYDAY=MO,TU;BYSETPOS=1,-1",
            &[
                "2026-09-29T01:00:00.000Z",
                "2026-10-05T01:00:00.000Z",
                "2026-10-27T01:00:00.000Z",
                "2026-11-02T01:00:00.000Z",
                "2026-11-30T01:00:00.000Z",
                "2026-12-01T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYYEARDAY=1,-1",
            &[
                "2026-12-31T01:00:00.000Z",
                "2027-01-01T01:00:00.000Z",
                "2027-12-31T01:00:00.000Z",
                "2028-01-01T01:00:00.000Z",
                "2028-12-31T01:00:00.000Z",
                "2029-01-01T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=3,4;BYDAY=1MO,-1FR",
            &[
                "2027-03-01T01:00:00.000Z",
                "2027-03-26T01:00:00.000Z",
                "2027-04-05T01:00:00.000Z",
                "2027-04-30T01:00:00.000Z",
                "2028-03-06T01:00:00.000Z",
                "2028-03-31T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=1,-1;BYDAY=SU",
            &[
                "2027-01-03T01:00:00.000Z",
                "2027-01-10T01:00:00.000Z",
                "2028-01-02T01:00:00.000Z",
                "2028-01-09T01:00:00.000Z",
                "2028-12-31T01:00:00.000Z",
                "2029-01-07T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=29",
            &[
                "2028-02-29T01:00:00.000Z",
                "2032-02-29T01:00:00.000Z",
                "2036-02-29T01:00:00.000Z",
                "2040-02-29T01:00:00.000Z",
                "2044-02-29T01:00:00.000Z",
                "2048-02-29T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYYEARDAY=1,100,200,-1;BYSETPOS=2,-2",
            &[
                "2027-04-10T01:00:00.000Z",
                "2027-07-19T01:00:00.000Z",
                "2028-04-09T01:00:00.000Z",
                "2028-07-18T01:00:00.000Z",
                "2029-04-10T01:00:00.000Z",
                "2029-07-19T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;COUNT=3",
            &[
                "2026-09-16T01:00:00.000Z",
                "2026-09-17T01:00:00.000Z",
                "2026-09-18T01:00:00.000Z",
            ],
        ),
    ];
    for (text, expected) in cases {
        let rule = rrule(text);
        let mut after = epoch_lenient("2026-09-16T00:00:00.000Z");
        let mut actual = Vec::new();
        for _ in 0..6 {
            let Some(next) = rule.next(after).unwrap() else {
                break;
            };
            after = epoch_lenient(&next);
            actual.push(next);
        }
        assert_eq!(actual, *expected, "{text}");
    }
}

#[test]
fn timezone_offsets_match_temporal_matrix() {
    let cases: &[(&str, &[(&str, i64)])] = &[
        (
            "UTC",
            &[
                ("1900-01-01T00:00:00.000Z", 0),
                ("1940-01-01T00:00:00.000Z", 0),
                ("2000-01-01T00:00:00.000Z", 0),
                ("2011-12-30T00:00:00.000Z", 0),
                ("2026-01-01T00:00:00.000Z", 0),
                ("2026-04-05T00:00:00.000Z", 0),
                ("2026-07-01T00:00:00.000Z", 0),
                ("2026-10-25T00:00:00.000Z", 0),
                ("2038-01-01T00:00:00.000Z", 0),
                ("2100-07-01T00:00:00.000Z", 0),
                ("9999-12-01T00:00:00.000Z", 0),
            ],
        ),
        (
            "America/New_York",
            &[
                ("1900-01-01T00:00:00.000Z", -18000000),
                ("1940-01-01T00:00:00.000Z", -18000000),
                ("2000-01-01T00:00:00.000Z", -18000000),
                ("2011-12-30T00:00:00.000Z", -18000000),
                ("2026-01-01T00:00:00.000Z", -18000000),
                ("2026-04-05T00:00:00.000Z", -14400000),
                ("2026-07-01T00:00:00.000Z", -14400000),
                ("2026-10-25T00:00:00.000Z", -14400000),
                ("2038-01-01T00:00:00.000Z", -18000000),
                ("2100-07-01T00:00:00.000Z", -14400000),
                ("9999-12-01T00:00:00.000Z", -18000000),
            ],
        ),
        (
            "America/St_Johns",
            &[
                ("1900-01-01T00:00:00.000Z", -12652000),
                ("1940-01-01T00:00:00.000Z", -12600000),
                ("2000-01-01T00:00:00.000Z", -12600000),
                ("2011-12-30T00:00:00.000Z", -12600000),
                ("2026-01-01T00:00:00.000Z", -12600000),
                ("2026-04-05T00:00:00.000Z", -9000000),
                ("2026-07-01T00:00:00.000Z", -9000000),
                ("2026-10-25T00:00:00.000Z", -9000000),
                ("2038-01-01T00:00:00.000Z", -12600000),
                ("2100-07-01T00:00:00.000Z", -9000000),
                ("9999-12-01T00:00:00.000Z", -12600000),
            ],
        ),
        (
            "Australia/Lord_Howe",
            &[
                ("1900-01-01T00:00:00.000Z", 36000000),
                ("1940-01-01T00:00:00.000Z", 36000000),
                ("2000-01-01T00:00:00.000Z", 39600000),
                ("2011-12-30T00:00:00.000Z", 39600000),
                ("2026-01-01T00:00:00.000Z", 39600000),
                ("2026-04-05T00:00:00.000Z", 37800000),
                ("2026-07-01T00:00:00.000Z", 37800000),
                ("2026-10-25T00:00:00.000Z", 39600000),
                ("2038-01-01T00:00:00.000Z", 39600000),
                ("2100-07-01T00:00:00.000Z", 37800000),
                ("9999-12-01T00:00:00.000Z", 39600000),
            ],
        ),
        (
            "Australia/Sydney",
            &[
                ("1900-01-01T00:00:00.000Z", 36000000),
                ("1940-01-01T00:00:00.000Z", 36000000),
                ("2000-01-01T00:00:00.000Z", 39600000),
                ("2011-12-30T00:00:00.000Z", 39600000),
                ("2026-01-01T00:00:00.000Z", 39600000),
                ("2026-04-05T00:00:00.000Z", 36000000),
                ("2026-07-01T00:00:00.000Z", 36000000),
                ("2026-10-25T00:00:00.000Z", 39600000),
                ("2038-01-01T00:00:00.000Z", 39600000),
                ("2100-07-01T00:00:00.000Z", 36000000),
                ("9999-12-01T00:00:00.000Z", 39600000),
            ],
        ),
        (
            "Pacific/Apia",
            &[
                ("1900-01-01T00:00:00.000Z", -41216000),
                ("1940-01-01T00:00:00.000Z", -41400000),
                ("2000-01-01T00:00:00.000Z", -39600000),
                ("2011-12-30T00:00:00.000Z", -36000000),
                ("2026-01-01T00:00:00.000Z", 46800000),
                ("2026-04-05T00:00:00.000Z", 46800000),
                ("2026-07-01T00:00:00.000Z", 46800000),
                ("2026-10-25T00:00:00.000Z", 46800000),
                ("2038-01-01T00:00:00.000Z", 46800000),
                ("2100-07-01T00:00:00.000Z", 46800000),
                ("9999-12-01T00:00:00.000Z", 46800000),
            ],
        ),
        (
            "Asia/Kathmandu",
            &[
                ("1900-01-01T00:00:00.000Z", 20476000),
                ("1940-01-01T00:00:00.000Z", 19800000),
                ("2000-01-01T00:00:00.000Z", 20700000),
                ("2011-12-30T00:00:00.000Z", 20700000),
                ("2026-01-01T00:00:00.000Z", 20700000),
                ("2026-04-05T00:00:00.000Z", 20700000),
                ("2026-07-01T00:00:00.000Z", 20700000),
                ("2026-10-25T00:00:00.000Z", 20700000),
                ("2038-01-01T00:00:00.000Z", 20700000),
                ("2100-07-01T00:00:00.000Z", 20700000),
                ("9999-12-01T00:00:00.000Z", 20700000),
            ],
        ),
        (
            "Africa/Casablanca",
            &[
                ("1900-01-01T00:00:00.000Z", -1820000),
                ("1940-01-01T00:00:00.000Z", 0),
                ("2000-01-01T00:00:00.000Z", 0),
                ("2011-12-30T00:00:00.000Z", 0),
                ("2026-01-01T00:00:00.000Z", 3600000),
                ("2026-04-05T00:00:00.000Z", 3600000),
                ("2026-07-01T00:00:00.000Z", 3600000),
                ("2026-10-25T00:00:00.000Z", 3600000),
                ("2038-01-01T00:00:00.000Z", 3600000),
                ("2100-07-01T00:00:00.000Z", 3600000),
                ("9999-12-01T00:00:00.000Z", 3600000),
            ],
        ),
        (
            "Europe/Dublin",
            &[
                ("1900-01-01T00:00:00.000Z", -1521000),
                ("1940-01-01T00:00:00.000Z", 0),
                ("2000-01-01T00:00:00.000Z", 0),
                ("2011-12-30T00:00:00.000Z", 0),
                ("2026-01-01T00:00:00.000Z", 0),
                ("2026-04-05T00:00:00.000Z", 3600000),
                ("2026-07-01T00:00:00.000Z", 3600000),
                ("2026-10-25T00:00:00.000Z", 3600000),
                ("2038-01-01T00:00:00.000Z", 0),
                ("2100-07-01T00:00:00.000Z", 3600000),
                ("9999-12-01T00:00:00.000Z", 0),
            ],
        ),
        (
            "Antarctica/Troll",
            &[
                ("1900-01-01T00:00:00.000Z", 0),
                ("1940-01-01T00:00:00.000Z", 0),
                ("2000-01-01T00:00:00.000Z", 0),
                ("2011-12-30T00:00:00.000Z", 0),
                ("2026-01-01T00:00:00.000Z", 0),
                ("2026-04-05T00:00:00.000Z", 7200000),
                ("2026-07-01T00:00:00.000Z", 7200000),
                ("2026-10-25T00:00:00.000Z", 7200000),
                ("2038-01-01T00:00:00.000Z", 0),
                ("2100-07-01T00:00:00.000Z", 7200000),
                ("9999-12-01T00:00:00.000Z", 0),
            ],
        ),
        (
            "America/Santiago",
            &[
                ("1900-01-01T00:00:00.000Z", -16965000),
                ("1940-01-01T00:00:00.000Z", -14400000),
                ("2000-01-01T00:00:00.000Z", -10800000),
                ("2011-12-30T00:00:00.000Z", -10800000),
                ("2026-01-01T00:00:00.000Z", -10800000),
                ("2026-04-05T00:00:00.000Z", -10800000),
                ("2026-07-01T00:00:00.000Z", -14400000),
                ("2026-10-25T00:00:00.000Z", -10800000),
                ("2038-01-01T00:00:00.000Z", -10800000),
                ("2100-07-01T00:00:00.000Z", -14400000),
                ("9999-12-01T00:00:00.000Z", -10800000),
            ],
        ),
        (
            "Asia/Beirut",
            &[
                ("1900-01-01T00:00:00.000Z", 7200000),
                ("1940-01-01T00:00:00.000Z", 7200000),
                ("2000-01-01T00:00:00.000Z", 7200000),
                ("2011-12-30T00:00:00.000Z", 7200000),
                ("2026-01-01T00:00:00.000Z", 7200000),
                ("2026-04-05T00:00:00.000Z", 10800000),
                ("2026-07-01T00:00:00.000Z", 10800000),
                ("2026-10-25T00:00:00.000Z", 7200000),
                ("2038-01-01T00:00:00.000Z", 7200000),
                ("2100-07-01T00:00:00.000Z", 10800000),
                ("9999-12-01T00:00:00.000Z", 7200000),
            ],
        ),
        (
            "Pacific/Chatham",
            &[
                ("1900-01-01T00:00:00.000Z", 44100000),
                ("1940-01-01T00:00:00.000Z", 44100000),
                ("2000-01-01T00:00:00.000Z", 49500000),
                ("2011-12-30T00:00:00.000Z", 49500000),
                ("2026-01-01T00:00:00.000Z", 49500000),
                ("2026-04-05T00:00:00.000Z", 45900000),
                ("2026-07-01T00:00:00.000Z", 45900000),
                ("2026-10-25T00:00:00.000Z", 49500000),
                ("2038-01-01T00:00:00.000Z", 49500000),
                ("2100-07-01T00:00:00.000Z", 45900000),
                ("9999-12-01T00:00:00.000Z", 49500000),
            ],
        ),
        (
            "America/Godthab",
            &[
                ("1900-01-01T00:00:00.000Z", -12416000),
                ("1940-01-01T00:00:00.000Z", -10800000),
                ("2000-01-01T00:00:00.000Z", -10800000),
                ("2011-12-30T00:00:00.000Z", -10800000),
                ("2026-01-01T00:00:00.000Z", -7200000),
                ("2026-04-05T00:00:00.000Z", -3600000),
                ("2026-07-01T00:00:00.000Z", -3600000),
                ("2026-10-25T00:00:00.000Z", -3600000),
                ("2038-01-01T00:00:00.000Z", -7200000),
                ("2100-07-01T00:00:00.000Z", -3600000),
                ("9999-12-01T00:00:00.000Z", -7200000),
            ],
        ),
    ];
    for (zone, offsets) in cases {
        let data = crate::units::u078b::tz::zone_data(zone).expect("matrix zone");
        for (time, expected) in *offsets {
            assert_eq!(
                data.offset_at(epoch_lenient(time) as i64),
                *expected,
                "{zone} at {time}"
            );
        }
    }
}

#[test]
fn local_instant_resolution_matches_temporal_transitions() {
    let cases: &[(&str, [i32; 7], Option<i64>)] = &[
        (
            "America/New_York",
            [2026, 3, 8, 1, 29, 0, 0],
            Some(1772951340000),
        ),
        (
            "America/New_York",
            [2026, 3, 8, 1, 44, 0, 0],
            Some(1772952240000),
        ),
        (
            "America/New_York",
            [2026, 3, 8, 1, 59, 0, 0],
            Some(1772953140000),
        ),
        ("America/New_York", [2026, 3, 8, 2, 14, 0, 0], None),
        ("America/New_York", [2026, 3, 8, 2, 29, 0, 0], None),
        ("America/New_York", [2026, 3, 8, 2, 44, 0, 0], None),
        ("America/New_York", [2026, 3, 8, 2, 59, 0, 0], None),
        (
            "America/New_York",
            [2026, 3, 8, 3, 14, 0, 0],
            Some(1772954040000),
        ),
        (
            "America/New_York",
            [2026, 3, 8, 3, 29, 0, 0],
            Some(1772954940000),
        ),
        (
            "America/New_York",
            [2026, 11, 1, 0, 30, 0, 0],
            Some(1793507400000),
        ),
        (
            "America/New_York",
            [2026, 11, 1, 0, 45, 0, 0],
            Some(1793508300000),
        ),
        (
            "America/New_York",
            [2026, 11, 1, 1, 0, 0, 0],
            Some(1793509200000),
        ),
        (
            "America/New_York",
            [2026, 11, 1, 1, 15, 0, 0],
            Some(1793510100000),
        ),
        (
            "America/New_York",
            [2026, 11, 1, 1, 30, 0, 0],
            Some(1793511000000),
        ),
        (
            "America/New_York",
            [2026, 11, 1, 1, 45, 0, 0],
            Some(1793511900000),
        ),
        (
            "America/New_York",
            [2026, 11, 1, 2, 0, 0, 0],
            Some(1793516400000),
        ),
        (
            "America/New_York",
            [2026, 11, 1, 2, 15, 0, 0],
            Some(1793517300000),
        ),
        (
            "Australia/Lord_Howe",
            [2026, 4, 5, 1, 0, 0, 0],
            Some(1775311200000),
        ),
        (
            "Australia/Lord_Howe",
            [2026, 4, 5, 1, 15, 0, 0],
            Some(1775312100000),
        ),
        (
            "Australia/Lord_Howe",
            [2026, 4, 5, 1, 30, 0, 0],
            Some(1775313000000),
        ),
        (
            "Australia/Lord_Howe",
            [2026, 4, 5, 1, 45, 0, 0],
            Some(1775313900000),
        ),
        (
            "Australia/Lord_Howe",
            [2026, 4, 5, 2, 0, 0, 0],
            Some(1775316600000),
        ),
        (
            "Australia/Lord_Howe",
            [2026, 4, 5, 2, 15, 0, 0],
            Some(1775317500000),
        ),
        (
            "Australia/Lord_Howe",
            [2026, 10, 4, 1, 29, 0, 0],
            Some(1791039540000),
        ),
        (
            "Australia/Lord_Howe",
            [2026, 10, 4, 1, 44, 0, 0],
            Some(1791040440000),
        ),
        (
            "Australia/Lord_Howe",
            [2026, 10, 4, 1, 59, 0, 0],
            Some(1791041340000),
        ),
        ("Australia/Lord_Howe", [2026, 10, 4, 2, 14, 0, 0], None),
        ("Australia/Lord_Howe", [2026, 10, 4, 2, 29, 0, 0], None),
        (
            "Australia/Lord_Howe",
            [2026, 10, 4, 2, 44, 0, 0],
            Some(1791042240000),
        ),
        (
            "Australia/Lord_Howe",
            [2026, 10, 4, 2, 59, 0, 0],
            Some(1791043140000),
        ),
        (
            "Australia/Sydney",
            [2026, 4, 5, 1, 30, 0, 0],
            Some(1775313000000),
        ),
        (
            "Australia/Sydney",
            [2026, 4, 5, 1, 45, 0, 0],
            Some(1775313900000),
        ),
        (
            "Australia/Sydney",
            [2026, 4, 5, 2, 0, 0, 0],
            Some(1775314800000),
        ),
        (
            "Australia/Sydney",
            [2026, 4, 5, 2, 15, 0, 0],
            Some(1775315700000),
        ),
        (
            "Australia/Sydney",
            [2026, 4, 5, 2, 30, 0, 0],
            Some(1775316600000),
        ),
        (
            "Australia/Sydney",
            [2026, 4, 5, 2, 45, 0, 0],
            Some(1775317500000),
        ),
        (
            "Australia/Sydney",
            [2026, 4, 5, 3, 0, 0, 0],
            Some(1775322000000),
        ),
        (
            "Australia/Sydney",
            [2026, 4, 5, 3, 15, 0, 0],
            Some(1775322900000),
        ),
        (
            "Australia/Sydney",
            [2026, 10, 4, 1, 29, 0, 0],
            Some(1791041340000),
        ),
        (
            "Australia/Sydney",
            [2026, 10, 4, 1, 44, 0, 0],
            Some(1791042240000),
        ),
        (
            "Australia/Sydney",
            [2026, 10, 4, 1, 59, 0, 0],
            Some(1791043140000),
        ),
        ("Australia/Sydney", [2026, 10, 4, 2, 14, 0, 0], None),
        ("Australia/Sydney", [2026, 10, 4, 2, 29, 0, 0], None),
        ("Australia/Sydney", [2026, 10, 4, 2, 44, 0, 0], None),
        ("Australia/Sydney", [2026, 10, 4, 2, 59, 0, 0], None),
        (
            "Australia/Sydney",
            [2026, 10, 4, 3, 14, 0, 0],
            Some(1791044040000),
        ),
        (
            "Australia/Sydney",
            [2026, 10, 4, 3, 29, 0, 0],
            Some(1791044940000),
        ),
        (
            "America/Santiago",
            [2026, 4, 4, 22, 30, 0, 0],
            Some(1775352600000),
        ),
        (
            "America/Santiago",
            [2026, 4, 4, 22, 45, 0, 0],
            Some(1775353500000),
        ),
        (
            "America/Santiago",
            [2026, 4, 4, 23, 0, 0, 0],
            Some(1775354400000),
        ),
        (
            "America/Santiago",
            [2026, 4, 4, 23, 15, 0, 0],
            Some(1775355300000),
        ),
        (
            "America/Santiago",
            [2026, 4, 4, 23, 30, 0, 0],
            Some(1775356200000),
        ),
        (
            "America/Santiago",
            [2026, 4, 4, 23, 45, 0, 0],
            Some(1775357100000),
        ),
        (
            "America/Santiago",
            [2026, 4, 5, 0, 0, 0, 0],
            Some(1775361600000),
        ),
        (
            "America/Santiago",
            [2026, 4, 5, 0, 15, 0, 0],
            Some(1775362500000),
        ),
        (
            "America/Santiago",
            [2026, 9, 5, 23, 29, 0, 0],
            Some(1788665340000),
        ),
        (
            "America/Santiago",
            [2026, 9, 5, 23, 44, 0, 0],
            Some(1788666240000),
        ),
        (
            "America/Santiago",
            [2026, 9, 5, 23, 59, 0, 0],
            Some(1788667140000),
        ),
        ("America/Santiago", [2026, 9, 6, 0, 14, 0, 0], None),
        ("America/Santiago", [2026, 9, 6, 0, 29, 0, 0], None),
        ("America/Santiago", [2026, 9, 6, 0, 44, 0, 0], None),
        ("America/Santiago", [2026, 9, 6, 0, 59, 0, 0], None),
        (
            "America/Santiago",
            [2026, 9, 6, 1, 14, 0, 0],
            Some(1788668040000),
        ),
        (
            "America/Santiago",
            [2026, 9, 6, 1, 29, 0, 0],
            Some(1788668940000),
        ),
        (
            "Pacific/Chatham",
            [2026, 4, 5, 2, 15, 0, 0],
            Some(1775305800000),
        ),
        (
            "Pacific/Chatham",
            [2026, 4, 5, 2, 30, 0, 0],
            Some(1775306700000),
        ),
        (
            "Pacific/Chatham",
            [2026, 4, 5, 2, 45, 0, 0],
            Some(1775307600000),
        ),
        (
            "Pacific/Chatham",
            [2026, 4, 5, 3, 0, 0, 0],
            Some(1775308500000),
        ),
        (
            "Pacific/Chatham",
            [2026, 4, 5, 3, 15, 0, 0],
            Some(1775309400000),
        ),
        (
            "Pacific/Chatham",
            [2026, 4, 5, 3, 30, 0, 0],
            Some(1775310300000),
        ),
        (
            "Pacific/Chatham",
            [2026, 4, 5, 3, 45, 0, 0],
            Some(1775314800000),
        ),
        (
            "Pacific/Chatham",
            [2026, 4, 5, 4, 0, 0, 0],
            Some(1775315700000),
        ),
        (
            "Pacific/Chatham",
            [2026, 9, 27, 2, 14, 0, 0],
            Some(1790429340000),
        ),
        (
            "Pacific/Chatham",
            [2026, 9, 27, 2, 29, 0, 0],
            Some(1790430240000),
        ),
        (
            "Pacific/Chatham",
            [2026, 9, 27, 2, 44, 0, 0],
            Some(1790431140000),
        ),
        ("Pacific/Chatham", [2026, 9, 27, 2, 59, 0, 0], None),
        ("Pacific/Chatham", [2026, 9, 27, 3, 14, 0, 0], None),
        ("Pacific/Chatham", [2026, 9, 27, 3, 29, 0, 0], None),
        ("Pacific/Chatham", [2026, 9, 27, 3, 44, 0, 0], None),
        (
            "Pacific/Chatham",
            [2026, 9, 27, 3, 59, 0, 0],
            Some(1790432040000),
        ),
        (
            "Pacific/Chatham",
            [2026, 9, 27, 4, 14, 0, 0],
            Some(1790432940000),
        ),
        (
            "Europe/Dublin",
            [2026, 3, 29, 0, 29, 0, 0],
            Some(1774744140000),
        ),
        (
            "Europe/Dublin",
            [2026, 3, 29, 0, 44, 0, 0],
            Some(1774745040000),
        ),
        (
            "Europe/Dublin",
            [2026, 3, 29, 0, 59, 0, 0],
            Some(1774745940000),
        ),
        ("Europe/Dublin", [2026, 3, 29, 1, 14, 0, 0], None),
        ("Europe/Dublin", [2026, 3, 29, 1, 29, 0, 0], None),
        ("Europe/Dublin", [2026, 3, 29, 1, 44, 0, 0], None),
        ("Europe/Dublin", [2026, 3, 29, 1, 59, 0, 0], None),
        (
            "Europe/Dublin",
            [2026, 3, 29, 2, 14, 0, 0],
            Some(1774746840000),
        ),
        (
            "Europe/Dublin",
            [2026, 3, 29, 2, 29, 0, 0],
            Some(1774747740000),
        ),
        (
            "Europe/Dublin",
            [2026, 10, 25, 0, 30, 0, 0],
            Some(1792884600000),
        ),
        (
            "Europe/Dublin",
            [2026, 10, 25, 0, 45, 0, 0],
            Some(1792885500000),
        ),
        (
            "Europe/Dublin",
            [2026, 10, 25, 1, 0, 0, 0],
            Some(1792886400000),
        ),
        (
            "Europe/Dublin",
            [2026, 10, 25, 1, 15, 0, 0],
            Some(1792887300000),
        ),
        (
            "Europe/Dublin",
            [2026, 10, 25, 1, 30, 0, 0],
            Some(1792888200000),
        ),
        (
            "Europe/Dublin",
            [2026, 10, 25, 1, 45, 0, 0],
            Some(1792889100000),
        ),
        (
            "Europe/Dublin",
            [2026, 10, 25, 2, 0, 0, 0],
            Some(1792893600000),
        ),
        (
            "Europe/Dublin",
            [2026, 10, 25, 2, 15, 0, 0],
            Some(1792894500000),
        ),
        (
            "Africa/Casablanca",
            [2026, 2, 15, 1, 30, 0, 0],
            Some(1771115400000),
        ),
        (
            "Africa/Casablanca",
            [2026, 2, 15, 1, 45, 0, 0],
            Some(1771116300000),
        ),
        (
            "Africa/Casablanca",
            [2026, 2, 15, 2, 0, 0, 0],
            Some(1771117200000),
        ),
        (
            "Africa/Casablanca",
            [2026, 2, 15, 2, 15, 0, 0],
            Some(1771118100000),
        ),
        (
            "Africa/Casablanca",
            [2026, 2, 15, 2, 30, 0, 0],
            Some(1771119000000),
        ),
        (
            "Africa/Casablanca",
            [2026, 2, 15, 2, 45, 0, 0],
            Some(1771119900000),
        ),
        (
            "Africa/Casablanca",
            [2026, 2, 15, 3, 0, 0, 0],
            Some(1771124400000),
        ),
        (
            "Africa/Casablanca",
            [2026, 2, 15, 3, 15, 0, 0],
            Some(1771125300000),
        ),
        (
            "Africa/Casablanca",
            [2026, 3, 22, 1, 29, 0, 0],
            Some(1774142940000),
        ),
        (
            "Africa/Casablanca",
            [2026, 3, 22, 1, 44, 0, 0],
            Some(1774143840000),
        ),
        (
            "Africa/Casablanca",
            [2026, 3, 22, 1, 59, 0, 0],
            Some(1774144740000),
        ),
        ("Africa/Casablanca", [2026, 3, 22, 2, 14, 0, 0], None),
        ("Africa/Casablanca", [2026, 3, 22, 2, 29, 0, 0], None),
        ("Africa/Casablanca", [2026, 3, 22, 2, 44, 0, 0], None),
        ("Africa/Casablanca", [2026, 3, 22, 2, 59, 0, 0], None),
        (
            "Africa/Casablanca",
            [2026, 3, 22, 3, 14, 0, 0],
            Some(1774145640000),
        ),
        (
            "Africa/Casablanca",
            [2026, 3, 22, 3, 29, 0, 0],
            Some(1774146540000),
        ),
        (
            "America/St_Johns",
            [2026, 3, 8, 1, 29, 0, 0],
            Some(1772945940000),
        ),
        (
            "America/St_Johns",
            [2026, 3, 8, 1, 44, 0, 0],
            Some(1772946840000),
        ),
        (
            "America/St_Johns",
            [2026, 3, 8, 1, 59, 0, 0],
            Some(1772947740000),
        ),
        ("America/St_Johns", [2026, 3, 8, 2, 14, 0, 0], None),
        ("America/St_Johns", [2026, 3, 8, 2, 29, 0, 0], None),
        ("America/St_Johns", [2026, 3, 8, 2, 44, 0, 0], None),
        ("America/St_Johns", [2026, 3, 8, 2, 59, 0, 0], None),
        (
            "America/St_Johns",
            [2026, 3, 8, 3, 14, 0, 0],
            Some(1772948640000),
        ),
        (
            "America/St_Johns",
            [2026, 3, 8, 3, 29, 0, 0],
            Some(1772949540000),
        ),
        (
            "America/St_Johns",
            [2026, 11, 1, 0, 30, 0, 0],
            Some(1793502000000),
        ),
        (
            "America/St_Johns",
            [2026, 11, 1, 0, 45, 0, 0],
            Some(1793502900000),
        ),
        (
            "America/St_Johns",
            [2026, 11, 1, 1, 0, 0, 0],
            Some(1793503800000),
        ),
        (
            "America/St_Johns",
            [2026, 11, 1, 1, 15, 0, 0],
            Some(1793504700000),
        ),
        (
            "America/St_Johns",
            [2026, 11, 1, 1, 30, 0, 0],
            Some(1793505600000),
        ),
        (
            "America/St_Johns",
            [2026, 11, 1, 1, 45, 0, 0],
            Some(1793506500000),
        ),
        (
            "America/St_Johns",
            [2026, 11, 1, 2, 0, 0, 0],
            Some(1793511000000),
        ),
        (
            "America/St_Johns",
            [2026, 11, 1, 2, 15, 0, 0],
            Some(1793511900000),
        ),
        (
            "Antarctica/Troll",
            [2026, 3, 29, 0, 29, 0, 0],
            Some(1774744140000),
        ),
        (
            "Antarctica/Troll",
            [2026, 3, 29, 0, 44, 0, 0],
            Some(1774745040000),
        ),
        (
            "Antarctica/Troll",
            [2026, 3, 29, 0, 59, 0, 0],
            Some(1774745940000),
        ),
        ("Antarctica/Troll", [2026, 3, 29, 1, 14, 0, 0], None),
        ("Antarctica/Troll", [2026, 3, 29, 1, 29, 0, 0], None),
        ("Antarctica/Troll", [2026, 3, 29, 1, 44, 0, 0], None),
        ("Antarctica/Troll", [2026, 3, 29, 1, 59, 0, 0], None),
        ("Antarctica/Troll", [2026, 3, 29, 2, 14, 0, 0], None),
        ("Antarctica/Troll", [2026, 3, 29, 2, 29, 0, 0], None),
        ("Antarctica/Troll", [2026, 3, 29, 2, 44, 0, 0], None),
        ("Antarctica/Troll", [2026, 3, 29, 2, 59, 0, 0], None),
        (
            "Antarctica/Troll",
            [2026, 3, 29, 3, 14, 0, 0],
            Some(1774746840000),
        ),
        (
            "Antarctica/Troll",
            [2026, 3, 29, 3, 29, 0, 0],
            Some(1774747740000),
        ),
        (
            "Antarctica/Troll",
            [2026, 10, 25, 0, 30, 0, 0],
            Some(1792881000000),
        ),
        (
            "Antarctica/Troll",
            [2026, 10, 25, 0, 45, 0, 0],
            Some(1792881900000),
        ),
        (
            "Antarctica/Troll",
            [2026, 10, 25, 1, 0, 0, 0],
            Some(1792882800000),
        ),
        (
            "Antarctica/Troll",
            [2026, 10, 25, 1, 15, 0, 0],
            Some(1792883700000),
        ),
        (
            "Antarctica/Troll",
            [2026, 10, 25, 1, 30, 0, 0],
            Some(1792884600000),
        ),
        (
            "Antarctica/Troll",
            [2026, 10, 25, 1, 45, 0, 0],
            Some(1792885500000),
        ),
        (
            "Antarctica/Troll",
            [2026, 10, 25, 2, 0, 0, 0],
            Some(1792886400000),
        ),
        (
            "Antarctica/Troll",
            [2026, 10, 25, 2, 15, 0, 0],
            Some(1792887300000),
        ),
        (
            "Antarctica/Troll",
            [2026, 10, 25, 2, 30, 0, 0],
            Some(1792888200000),
        ),
        (
            "Antarctica/Troll",
            [2026, 10, 25, 2, 45, 0, 0],
            Some(1792889100000),
        ),
        (
            "Antarctica/Troll",
            [2026, 10, 25, 3, 0, 0, 0],
            Some(1792897200000),
        ),
        (
            "Antarctica/Troll",
            [2026, 10, 25, 3, 15, 0, 0],
            Some(1792898100000),
        ),
    ];
    for (zone, fields, expected) in cases {
        let [year, month, day, hour, minute, second, millisecond] = *fields;
        let time = LocalCalendarTime {
            year,
            month: month as u8,
            day: day as u8,
            hour: hour as u8,
            minute: minute as u8,
            second: second as u8,
            millisecond: millisecond as u16,
        };
        assert_eq!(
            resolve_local_instant(time, zone).unwrap(),
            *expected,
            "{zone} {fields:?}"
        );
    }
}

#[test]
fn rrule_full_oracle_validation_matrix() {
    let cases: &[(&str, &str)] = &[
        (
            "",
            "rrule must contain one DTSTART line followed by one RRULE line.",
        ),
        (
            "RRULE:FREQ=DAILY",
            "rrule must contain one DTSTART line followed by one RRULE line.",
        ),
        (
            "RRULE:FREQ=DAILY\nDTSTART:20260916T010000Z",
            "rrule must contain one DTSTART line followed by one RRULE line.",
        ),
        (
            "DTSTART:20260916T010000Z\nEXDATE:20260917T010000Z",
            "rrule must contain one DTSTART line followed by one RRULE line.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY\nDTSTART:20260916T010000Z\nRRULE:FREQ=DAILY",
            "rrule must contain one DTSTART line followed by one RRULE line.",
        ),
        (
            "DTSTART:20260916T010000\nRRULE:FREQ=DAILY",
            "DTSTART must use UTC with Z or a local date-time with an explicit TZID.",
        ),
        (
            "DTSTART;VALUE=DATE:20260916\nRRULE:FREQ=DAILY",
            "DTSTART must use UTC with Z or a local date-time with an explicit TZID.",
        ),
        (
            "DTSTART:00991231T000000Z\nRRULE:FREQ=DAILY",
            "DTSTART must be a real calendar date and time in years 0100 through 9999.",
        ),
        (
            "DTSTART:20260230T010000Z\nRRULE:FREQ=DAILY",
            "DTSTART must be a real calendar date and time in years 0100 through 9999.",
        ),
        (
            "DTSTART;TZID=UTC:20260916T240000\nRRULE:FREQ=DAILY",
            "DTSTART must be a real calendar date and time in years 0100 through 9999.",
        ),
        (
            "DTSTART;TZID=America/New_York:20260308T023000\nRRULE:FREQ=DAILY",
            "DTSTART must be a real local date and time in its time zone.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:NOT_A_RULE",
            "RRULE fields must be non-empty and unique.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:=DAILY",
            "RRULE fields must be non-empty and unique.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=",
            "RRULE fields must be non-empty and unique.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;",
            "RRULE fields must be non-empty and unique.",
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
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;BYEASTER=0",
            "RRULE supports only FREQ, INTERVAL, COUNT, UNTIL, WKST, BYSECOND, BYMINUTE, BYHOUR, BYDAY, BYMONTHDAY, BYYEARDAY, BYWEEKNO, BYMONTH, BYSETPOS.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:INTERVAL=2",
            "RRULE must contain FREQ.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=NOTREAL",
            "FREQ must be MINUTELY, HOURLY, DAILY, WEEKLY, MONTHLY, or YEARLY.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=constructor",
            "FREQ must be MINUTELY, HOURLY, DAILY, WEEKLY, MONTHLY, or YEARLY.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;INTERVAL=0",
            "INTERVAL must be a positive safe integer.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;INTERVAL=-1",
            "INTERVAL must be a positive safe integer.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;INTERVAL=9007199254740992",
            "INTERVAL must be a positive safe integer.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;COUNT=0",
            "COUNT must be an integer from 1 to 1000; use UNTIL for a longer finite recurrence.",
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
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;UNTIL=20260230T010000Z",
            "UNTIL must be a real calendar date and time in years 0100 through 9999.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;UNTIL=00991231T000000Z",
            "UNTIL must be a real calendar date and time in years 0100 through 9999.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;WKST=XX",
            "WKST must be MO, TU, WE, TH, FR, SA, or SU.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;BYSECOND=-1",
            "BYSECOND values must be integers from 0 to 59.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;BYMINUTE=60",
            "BYMINUTE values must be integers from 0 to 59.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;BYHOUR=9,",
            "BYHOUR values must be integers from 0 to 23.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=0",
            "BYMONTHDAY values must be integers from -31 to 31, excluding 0.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYYEARDAY=367",
            "BYYEARDAY values must be integers from -366 to 366, excluding 0.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=+54",
            "BYWEEKNO values must be integers from -53 to 53, excluding 0.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=13",
            "BYMONTH values must be integers from 1 to 12.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYDAY=MO;BYSETPOS=0",
            "BYSETPOS values must be integers from -366 to 366, excluding 0.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;BYHOUR=12,12",
            "BYHOUR values must be unique.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=1,+1",
            "BYMONTHDAY values must be unique.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;BYDAY=XX",
            "BYDAY contains an invalid weekday selector.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYDAY=0MO",
            "BYDAY contains an invalid weekday selector.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYDAY=54MO",
            "BYDAY contains an invalid weekday selector.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYDAY=2TU,+2TU",
            "BYDAY values must be unique.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;COUNT=2;UNTIL=20261001T000000Z",
            "RRULE must not contain both COUNT and UNTIL.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MINUTELY;BYSECOND=0",
            "FREQ=MINUTELY does not support BY rule parts; use FREQ=DAILY or FREQ=WEEKLY with BYHOUR and BYMINUTE.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=HOURLY;BYDAY=MO",
            "FREQ=HOURLY does not support BY rule parts; use FREQ=DAILY or FREQ=WEEKLY with BYHOUR and BYMINUTE.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYWEEKNO=1",
            "BYWEEKNO requires FREQ=YEARLY.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;BYYEARDAY=1",
            "BYYEARDAY requires FREQ=YEARLY.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;BYMONTHDAY=1",
            "BYMONTHDAY requires FREQ=MONTHLY or FREQ=YEARLY.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;BYDAY=1MO",
            "BYDAY ordinals require FREQ=MONTHLY or FREQ=YEARLY.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=1;BYDAY=1MO",
            "BYDAY ordinals cannot be combined with BYWEEKNO.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYSETPOS=1",
            "BYSETPOS requires another BY rule part.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYDAY=MO;BYSETPOS=1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32",
            "BYSETPOS must contain at most 31 values.",
        ),
    ];
    for (input, detail) in cases {
        let RecurrenceResult::Rejected { detail: actual, .. } = RRule::parse(input) else {
            panic!("accepted invalid fixture {input}")
        };
        assert_eq!(actual, *detail, "{input}");
    }
}

#[test]
fn rrule_oracle_density_and_setpos_bounds() {
    let density_cases: &[(&str, &str)] = &[
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=SECONDLY;INTERVAL=300",
            "FREQ=SECONDLY is not supported; occurrences must be at least 60 seconds apart.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=SECONDLY;BYSECOND=0",
            "FREQ=SECONDLY is not supported; occurrences must be at least 60 seconds apart.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;BYSECOND=0,30",
            "BYSECOND must contain one value; occurrences must be at least 60 seconds apart.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=1,2,3,4,5,6,7,8;BYHOUR=0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23;BYMINUTE=0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,33,34,35,36,37,38,39,40,41,42,43,44,45,46,47,48,49,50,51,52,53,54,55,56,57,58,59",
            "One FREQ period of this RRULE can contain up to 11520 occurrences; the limit is 10080.",
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR,SA,SU;BYHOUR=0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23;BYMINUTE=0,1,2,3,4,5,6,7,8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23,24,25,26,27,28,29,30,31,32,33,34,35,36,37,38,39,40,41,42,43,44,45,46,47,48,49,50,51,52,53,54,55,56,57,58,59",
            "One FREQ period of this RRULE can contain up to 44640 occurrences; the limit is 10080.",
        ),
    ];
    for (input, detail) in density_cases {
        let RecurrenceResult::Rejected {
            reason,
            detail: actual,
            ..
        } = RRule::parse(input)
        else {
            panic!("accepted invalid density fixture")
        };
        assert_eq!(reason, RecurrenceRejection::Density);
        assert_eq!(actual, *detail);
    }
    let bounds: &[(&str, i32)] = &[
        ("FREQ=DAILY;BYHOUR=9,17", 2),
        ("FREQ=WEEKLY;BYDAY=MO,WE", 2),
        ("FREQ=MONTHLY;BYDAY=MO", 5),
        ("FREQ=MONTHLY;BYMONTHDAY=1,15;BYDAY=MO", 2),
        ("FREQ=YEARLY;BYMONTH=2;BYMONTHDAY=29,30", 2),
        ("FREQ=YEARLY;BYWEEKNO=1", 9),
        ("FREQ=YEARLY;BYWEEKNO=1;BYDAY=MO", 9),
        ("FREQ=YEARLY;BYYEARDAY=1,2", 2),
        ("FREQ=YEARLY;BYMONTHDAY=1", 12),
        ("FREQ=YEARLY;BYDAY=MO", 53),
        ("FREQ=YEARLY;BYMONTH=1,2;BYDAY=MO", 10),
        ("FREQ=YEARLY;BYMONTH=1;BYYEARDAY=1", 1),
        ("FREQ=YEARLY;BYMONTH=1;BYWEEKNO=1", 9),
        ("FREQ=YEARLY;BYMONTH=1", 1),
        ("FREQ=YEARLY;BYHOUR=1", 1),
    ];
    for (body, bound) in bounds {
        for sign in ["", "-"] {
            let accepted = format!("DTSTART:20260916T010000Z\nRRULE:{body};BYSETPOS={sign}{bound}");
            assert!(
                matches!(RRule::parse(&accepted), RecurrenceResult::Accepted { .. }),
                "{accepted}"
            );
        }
        let rejected = format!(
            "DTSTART:20260916T010000Z\nRRULE:{body};BYSETPOS={}",
            bound + 1
        );
        let expected = format!(
            "BYSETPOS values must be from 1 to {bound} or from -{bound} to -1; one FREQ period of this RRULE contains at most {bound} occurrences."
        );
        let RecurrenceResult::Rejected { detail, .. } = RRule::parse(&rejected) else {
            panic!("accepted out-of-bound BYSETPOS {rejected}")
        };
        assert_eq!(detail, expected, "{rejected}");
    }
}

#[test]
fn cron_full_oracle_canonicalization_matrix() {
    let cases: &[(&str, &str)] = &[
        ("0 0 * * *", "0 0 * * *"),
        ("*/15 9-17 * * 1-5", "*/15 9-17 * * 1-5"),
        ("30,10,20 * * * *", "10-30/10 * * * *"),
        ("1,2,5 0 * * *", "1-2,5 0 * * *"),
        ("20,30,10 * * * *", "10-30/10 * * * *"),
        ("0,0,30 * * * *", "0-30/30 * * * *"),
        ("*/1 * * * *", "* * * * *"),
        ("0 0 */2 * *", "0 0 */2 * *"),
        ("0-59/1 0 * * *", "0-59 0 * * *"),
        ("0-59 0-23 1-31 1-12 0-7", "0-59 0-23 1-31 1-12 0-6"),
        ("0 0 * * 0", "0 0 * * 0"),
        ("0 0 * * 7", "0 0 * * 0"),
        ("0 0 * * 1-2,3-4", "0 0 * * 1-4"),
        ("0 0 * * 5-7", "0 0 * * 0,5-6"),
        ("1,3,5 * * * *", "1-5/2 * * * *"),
        ("1-5/2 * * * *", "1-5/2 * * * *"),
        ("00 09 * * 5,4,3,2,1", "0 9 * * 1-5"),
        ("0 0 1-15/2 * *", "0 0 1-15/2 * *"),
        ("0 0 * * */7", "0 0 * * */7"),
        ("0 0 * * */3", "0 0 * * */3"),
        ("0 9 1-31 * */7", "0 9 1-31 * */7"),
        ("0 9 * * */7", "0 9 * * */7"),
        ("0 9 * * */2", "0 9 * * */2"),
        ("0 9 */31 * 1", "0 9 */31 * 1"),
        ("0 9 */2 * 1", "0 9 */2 * 1"),
        ("0 9 */2,4 * *", "0 9 */2,4 * *"),
        ("0 9 1-31/2 * 1", "0 9 1-31/2 * 1"),
        ("0 9 * * 1", "0 9 * * 1"),
        ("* * * * *", "* * * * *"),
        ("*,5 0 * * *", "* 0 * * *"),
        ("5,* 0 * * *", "0-59 0 * * *"),
    ];
    for (input, canonical) in cases {
        let RecurrenceResult::Accepted { rule } = Cron::parse(input, "UTC") else {
            panic!("rejected valid cron {input}")
        };
        assert_eq!(rule.expression(), *canonical, "{input}");
        let RecurrenceResult::Accepted { rule: reparsed } = Cron::parse(canonical, "UTC") else {
            panic!("rejected canonical cron {canonical}")
        };
        assert_eq!(reparsed.expression(), *canonical, "idempotence {canonical}");
    }
}

#[test]
fn cron_oracle_resolution_matrix() {
    let overlap = Cron::parse("45 1 * * 0", "America/New_York");
    let RecurrenceResult::Accepted { rule: overlap } = overlap else {
        panic!("valid overlap cron")
    };
    let first = overlap
        .next(epoch_lenient("2026-10-25T05:45:00.000Z"))
        .unwrap()
        .unwrap();
    assert_eq!(
        overlap
            .resolve(&first, epoch_lenient("2026-11-01T06:30:00.000Z"))
            .unwrap()
            .occurrence_at,
        "2026-11-01T05:45:00.000Z"
    );

    let RecurrenceResult::Accepted { rule: dateline } =
        Cron::parse("30 0 * * *", "Pacific/Kiritimati")
    else {
        panic!("valid dateline cron")
    };
    let first = dateline
        .next(epoch_lenient("2025-12-31T00:00:00.000Z"))
        .unwrap()
        .unwrap();
    assert_eq!(
        dateline
            .resolve(&first, epoch_lenient("2026-01-01T11:00:00.000Z"))
            .unwrap()
            .occurrence_at,
        "2026-01-01T10:30:00.000Z"
    );

    let cases: &[(&str, &str, &str, &str, &str, Option<&str>)] = &[
        (
            "2026-03-01T00:00:00Z",
            "30 2 * 3 0",
            "America/New_York",
            "2026-03-08T12:00:00Z",
            "2026-03-01T07:30:00.000Z",
            Some("2026-03-15T06:30:00.000Z"),
        ),
        (
            "2026-10-25T00:00:00Z",
            "30 1 * 11 0",
            "America/New_York",
            "2026-11-01T06:30:00Z",
            "2026-11-01T05:30:00.000Z",
            Some("2026-11-08T06:30:00.000Z"),
        ),
        (
            "2026-09-15T00:00:00Z",
            "0 9,17 * * *",
            "UTC",
            "2026-09-15T20:00:00Z",
            "2026-09-15T17:00:00.000Z",
            Some("2026-09-16T09:00:00.000Z"),
        ),
        (
            "2026-06-01T00:00:00Z",
            "0 9 * * 1-5",
            "UTC",
            "2026-09-16T08:59:59Z",
            "2026-09-15T09:00:00.000Z",
            Some("2026-09-16T09:00:00.000Z"),
        ),
    ];
    for (floor, expression, zone, decision, occurrence, next) in cases {
        let RecurrenceResult::Accepted { rule } = Cron::parse(expression, zone) else {
            panic!("valid cron {expression}")
        };
        let first = rule.next(epoch_lenient(floor)).unwrap().unwrap();
        let resolved = rule.resolve(&first, epoch_lenient(decision)).unwrap();
        assert_eq!(resolved.occurrence_at, *occurrence, "{expression}");
        assert_eq!(resolved.next_scheduled_at.as_deref(), *next, "{expression}");
    }

    let RecurrenceResult::Accepted { rule: impossible } = Cron::parse("0 0 30 2 *", "UTC") else {
        panic!("valid impossible cron")
    };
    let resolved = impossible.resolve(
        "2026-09-15T00:00:00.000Z",
        epoch_lenient("2026-09-16T00:00:00Z"),
    );
    assert!(resolved.is_err() || resolved.unwrap().occurrence_at == "2026-09-15T00:00:00.000Z");
}

#[test]
fn rrule_generated_oracle_sequences() {
    let cases: &[(&str, &[&str])] = &[
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;INTERVAL=1;BYHOUR=0,3,23;BYMINUTE=23,24;BYSECOND=0",
            &[
                "2026-09-16T03:23:00.000Z",
                "2026-09-16T03:24:00.000Z",
                "2026-09-16T23:23:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;INTERVAL=2;BYHOUR=3,20;BYMINUTE=12,30;BYSECOND=30",
            &[
                "2026-09-16T03:12:30.000Z",
                "2026-09-16T03:30:30.000Z",
                "2026-09-16T20:12:30.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;INTERVAL=3;BYHOUR=16;BYMINUTE=14;BYSECOND=59",
            &[
                "2026-09-16T16:14:59.000Z",
                "2026-09-19T16:14:59.000Z",
                "2026-09-22T16:14:59.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;INTERVAL=7;BYHOUR=5,10,19;BYMINUTE=42;BYSECOND=30",
            &[
                "2026-09-16T05:42:30.000Z",
                "2026-09-16T10:42:30.000Z",
                "2026-09-16T19:42:30.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;INTERVAL=3;BYHOUR=6;BYMINUTE=1,9;BYSECOND=15",
            &[
                "2026-09-16T06:01:15.000Z",
                "2026-09-16T06:09:15.000Z",
                "2026-09-19T06:01:15.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;INTERVAL=7;BYHOUR=8,9,20;BYMINUTE=44;BYSECOND=15",
            &[
                "2026-09-16T08:44:15.000Z",
                "2026-09-16T09:44:15.000Z",
                "2026-09-16T20:44:15.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;INTERVAL=1;BYHOUR=11,15;BYMINUTE=3;BYSECOND=15",
            &[
                "2026-09-16T11:03:15.000Z",
                "2026-09-16T15:03:15.000Z",
                "2026-09-17T11:03:15.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;INTERVAL=7;BYHOUR=2;BYMINUTE=49;BYSECOND=0",
            &[
                "2026-09-16T02:49:00.000Z",
                "2026-09-23T02:49:00.000Z",
                "2026-09-30T02:49:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;INTERVAL=2;BYHOUR=3,23;BYMINUTE=25;BYSECOND=0",
            &[
                "2026-09-16T03:25:00.000Z",
                "2026-09-16T23:25:00.000Z",
                "2026-09-18T03:25:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;INTERVAL=1;BYHOUR=11,17,19;BYMINUTE=10,52;BYSECOND=0",
            &[
                "2026-09-16T11:10:00.000Z",
                "2026-09-16T11:52:00.000Z",
                "2026-09-16T17:10:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;INTERVAL=3;BYHOUR=17;BYMINUTE=35;BYSECOND=15",
            &[
                "2026-09-16T17:35:15.000Z",
                "2026-09-19T17:35:15.000Z",
                "2026-09-22T17:35:15.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=DAILY;INTERVAL=1;BYHOUR=12,15,19;BYMINUTE=23;BYSECOND=30",
            &[
                "2026-09-16T12:23:30.000Z",
                "2026-09-16T15:23:30.000Z",
                "2026-09-16T19:23:30.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;INTERVAL=1;BYDAY=TH,SA,SU;WKST=SA",
            &[
                "2026-09-17T01:00:00.000Z",
                "2026-09-19T01:00:00.000Z",
                "2026-09-20T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=SA;WKST=TH",
            &[
                "2026-09-26T01:00:00.000Z",
                "2026-10-10T01:00:00.000Z",
                "2026-10-24T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=MO;WKST=TH",
            &[
                "2026-09-28T01:00:00.000Z",
                "2026-10-12T01:00:00.000Z",
                "2026-10-26T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;INTERVAL=3;BYDAY=MO,WE,SU;WKST=FR",
            &[
                "2026-09-16T01:00:00.000Z",
                "2026-10-04T01:00:00.000Z",
                "2026-10-05T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=TU,WE,TH;WKST=TH",
            &[
                "2026-09-16T01:00:00.000Z",
                "2026-09-24T01:00:00.000Z",
                "2026-09-29T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;INTERVAL=1;BYDAY=MO,FR,SU;WKST=SU",
            &[
                "2026-09-18T01:00:00.000Z",
                "2026-09-20T01:00:00.000Z",
                "2026-09-21T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=FR;WKST=MO",
            &[
                "2026-09-18T01:00:00.000Z",
                "2026-10-02T01:00:00.000Z",
                "2026-10-16T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;INTERVAL=1;BYDAY=SU;WKST=TU",
            &[
                "2026-09-20T01:00:00.000Z",
                "2026-09-27T01:00:00.000Z",
                "2026-10-04T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=WE,TH;WKST=SA",
            &[
                "2026-09-16T01:00:00.000Z",
                "2026-09-17T01:00:00.000Z",
                "2026-09-30T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;INTERVAL=1;BYDAY=SA;WKST=SU",
            &[
                "2026-09-19T01:00:00.000Z",
                "2026-09-26T01:00:00.000Z",
                "2026-10-03T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;INTERVAL=2;BYDAY=SA,SU;WKST=FR",
            &[
                "2026-09-26T01:00:00.000Z",
                "2026-09-27T01:00:00.000Z",
                "2026-10-10T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=WEEKLY;INTERVAL=3;BYDAY=TH;WKST=FR",
            &[
                "2026-09-17T01:00:00.000Z",
                "2026-10-08T01:00:00.000Z",
                "2026-10-29T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;INTERVAL=1;BYMONTHDAY=1,13,19",
            &[
                "2026-09-19T01:00:00.000Z",
                "2026-10-01T01:00:00.000Z",
                "2026-10-13T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=15,17;BYDAY=TH",
            &[
                "2026-09-17T01:00:00.000Z",
                "2026-10-15T01:00:00.000Z",
                "2026-12-17T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;INTERVAL=1;BYDAY=-1MO",
            &[
                "2026-09-28T01:00:00.000Z",
                "2026-10-26T01:00:00.000Z",
                "2026-11-30T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYDAY=MO,SU;BYSETPOS=1",
            &[
                "2026-10-04T01:00:00.000Z",
                "2026-11-01T01:00:00.000Z",
                "2026-12-06T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;INTERVAL=2;BYMONTHDAY=16,17",
            &[
                "2026-09-16T01:00:00.000Z",
                "2026-09-17T01:00:00.000Z",
                "2026-11-16T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=17,20;BYDAY=SU,TH,SA,MO,TU",
            &[
                "2026-09-17T01:00:00.000Z",
                "2026-09-20T01:00:00.000Z",
                "2026-10-17T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;INTERVAL=1;BYDAY=2TU",
            &[
                "2026-10-13T01:00:00.000Z",
                "2026-11-10T01:00:00.000Z",
                "2026-12-08T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYDAY=FR,TH;BYSETPOS=-1",
            &[
                "2026-09-25T01:00:00.000Z",
                "2026-10-30T01:00:00.000Z",
                "2026-11-27T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;INTERVAL=3;BYMONTHDAY=21,27",
            &[
                "2026-09-21T01:00:00.000Z",
                "2026-09-27T01:00:00.000Z",
                "2026-12-21T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=5,11;BYDAY=SA,FR",
            &[
                "2026-12-05T01:00:00.000Z",
                "2026-12-11T01:00:00.000Z",
                "2027-02-05T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;INTERVAL=1;BYDAY=2SA",
            &[
                "2026-10-10T01:00:00.000Z",
                "2026-11-14T01:00:00.000Z",
                "2026-12-12T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYDAY=WE,SA,MO,FR,SU;BYSETPOS=2",
            &[
                "2026-10-03T01:00:00.000Z",
                "2026-11-02T01:00:00.000Z",
                "2026-12-04T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;INTERVAL=2;BYMONTHDAY=8,18",
            &[
                "2026-09-18T01:00:00.000Z",
                "2026-11-08T01:00:00.000Z",
                "2026-11-18T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=10,19;BYDAY=WE,TU",
            &[
                "2026-11-10T01:00:00.000Z",
                "2027-01-19T01:00:00.000Z",
                "2027-02-10T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=5,9,10;BYMONTHDAY=4,22",
            &[
                "2026-09-22T01:00:00.000Z",
                "2026-10-04T01:00:00.000Z",
                "2026-10-22T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYYEARDAY=211",
            &[
                "2027-07-30T01:00:00.000Z",
                "2028-07-29T01:00:00.000Z",
                "2029-07-30T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=35;BYDAY=WE;WKST=TU",
            &[
                "2027-08-25T01:00:00.000Z",
                "2028-08-30T01:00:00.000Z",
                "2029-08-29T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=2,9;BYDAY=-1SU",
            &[
                "2026-09-27T01:00:00.000Z",
                "2027-02-28T01:00:00.000Z",
                "2027-09-26T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYDAY=TU,FR;BYSETPOS=-1",
            &[
                "2026-12-29T01:00:00.000Z",
                "2027-12-31T01:00:00.000Z",
                "2028-12-29T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=2,3,6;BYMONTHDAY=16",
            &[
                "2027-02-16T01:00:00.000Z",
                "2027-03-16T01:00:00.000Z",
                "2027-06-16T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYYEARDAY=139",
            &[
                "2027-05-19T01:00:00.000Z",
                "2028-05-18T01:00:00.000Z",
                "2029-05-19T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=8,12;BYDAY=TU,WE;WKST=FR",
            &[
                "2027-02-23T01:00:00.000Z",
                "2027-02-24T01:00:00.000Z",
                "2027-03-23T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=5,11;BYDAY=-1SA",
            &[
                "2026-11-28T01:00:00.000Z",
                "2027-05-29T01:00:00.000Z",
                "2027-11-27T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYDAY=TU,SA,FR;BYSETPOS=-1",
            &[
                "2026-12-29T01:00:00.000Z",
                "2027-12-31T01:00:00.000Z",
                "2028-12-30T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=7,8,10;BYMONTHDAY=5,27",
            &[
                "2026-10-05T01:00:00.000Z",
                "2026-10-27T01:00:00.000Z",
                "2027-07-05T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYYEARDAY=81,251",
            &[
                "2027-03-22T01:00:00.000Z",
                "2027-09-08T01:00:00.000Z",
                "2028-03-21T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=16;BYDAY=MO;WKST=TH",
            &[
                "2027-04-19T01:00:00.000Z",
                "2028-04-17T01:00:00.000Z",
                "2029-04-23T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=8;BYDAY=1WE",
            &[
                "2027-08-04T01:00:00.000Z",
                "2028-08-02T01:00:00.000Z",
                "2029-08-01T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYDAY=MO,TH;BYSETPOS=1",
            &[
                "2027-01-04T01:00:00.000Z",
                "2028-01-03T01:00:00.000Z",
                "2029-01-01T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=5,11;BYMONTHDAY=25",
            &[
                "2026-11-25T01:00:00.000Z",
                "2027-05-25T01:00:00.000Z",
                "2027-11-25T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYYEARDAY=225,311",
            &[
                "2026-11-07T01:00:00.000Z",
                "2027-08-13T01:00:00.000Z",
                "2027-11-07T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYWEEKNO=38;BYDAY=SU,MO;WKST=TH",
            &[
                "2026-09-20T01:00:00.000Z",
                "2026-09-21T01:00:00.000Z",
                "2027-09-19T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYMONTH=2,9;BYDAY=1SU",
            &[
                "2027-02-07T01:00:00.000Z",
                "2027-09-05T01:00:00.000Z",
                "2028-02-06T01:00:00.000Z",
            ],
        ),
        (
            "DTSTART:20260916T010000Z\nRRULE:FREQ=YEARLY;BYDAY=MO;BYSETPOS=-1",
            &[
                "2026-12-28T01:00:00.000Z",
                "2027-12-27T01:00:00.000Z",
                "2028-12-25T01:00:00.000Z",
            ],
        ),
    ];
    for (text, expected) in cases {
        let rule = rrule(text);
        let mut after = epoch_lenient("2026-09-16T00:00:00.000Z");
        let mut actual = Vec::new();
        for _ in 0..3 {
            let Some(next) = rule.next(after).unwrap() else {
                break;
            };
            after = epoch_lenient(&next);
            actual.push(next);
        }
        assert_eq!(actual, *expected, "{text}");
    }
}

#[test]
fn rrule_reject_ineffective_set_positions_option_matches_oracle() {
    let text = "DTSTART:20260916T090000Z\nRRULE:FREQ=DAILY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1";
    assert!(matches!(
        RRule::parse(text),
        RecurrenceResult::Accepted { .. }
    ));
    assert!(matches!(
        RRule::parse_with_options(text, true),
        RecurrenceResult::Rejected {
            reason: RecurrenceRejection::Syntax,
            ..
        }
    ));
}

#[test]
fn duration_error_text_matches_javascript() {
    assert_eq!(
        Duration::from_milliseconds(f64::INFINITY).unwrap_err(),
        "duration milliseconds must be finite, got Infinity"
    );
    assert_eq!(
        Duration::from_milliseconds(f64::NEG_INFINITY).unwrap_err(),
        "duration milliseconds must be finite, got -Infinity"
    );
    assert_eq!(
        Duration::from_milliseconds(f64::NAN).unwrap_err(),
        "duration milliseconds must be finite, got NaN"
    );
    assert_eq!(
        Duration::from_milliseconds(9_007_199_254_740_992.0).unwrap_err(),
        "duration milliseconds must not exceed 9007199254740991 so its parts stay exact, got 9007199254740992"
    );
}
