//! Bounded RFC 5545 recurrence over UTC or explicit local wall time, ported
//! from `dsh-util-time`'s `rrule.ts` with a self-contained enumeration engine
//! replacing the `rrule` npm package.
//!
//! The enumeration reproduces the library contract the TypeScript layer relies
//! on: occurrences are UTC-shaped wall times of the DTSTART zone, enumerated in
//! ascending order, combining the time lists in ascending order within each
//! day, deduplicating instants, honoring WKST week starts, BYSETPOS position
//! selection, and DTSTART-derived defaults (already explicit in the prepared
//! recurrence line).

use crate::units::u024a::instant::{
    DAY_MS, LocalCalendarTime, MAX_FOUR_DIGIT_YEAR_MS, PlainDate, calendar_of, days_in_month,
    format_instant, is_four_digit_year_instant, leap_year,
};
use crate::units::u024a::recurrence::{
    RecurrenceInputError, RecurrenceOccurrence, RecurrenceResult, parse_recurrence,
    recurrence_decision,
};
use crate::units::u024a::zone::{
    TimeZoneResult, canonicalize_time_zone, offset_at, resolve_local_instant,
};

/// Largest accepted COUNT; a longer finite recurrence uses UNTIL.
const MAX_RRULE_COUNT: i64 = 1_000;
/// Largest number of occurrences that one FREQ period may generate: every minute of one week.
const MAX_PERIOD_CANDIDATES: i64 = 10_080;
/// Largest number of BYSETPOS values.
const MAX_SET_POSITIONS: usize = 31;
/// Earliest DTSTART and UNTIL year; the recurrence library reads years 0000-0099 as 1900-1999.
const MIN_RRULE_YEAR: i32 = 100;
/// Latest wall time that the recurrence library can generate or read as a DTSTART.
const LAST_RRULE_WALL_MS: i64 = 253_402_300_799_000; // Date.UTC(9999, 11, 31, 23, 59, 59)

const SUPPORTED_PARTS: [&str; 14] = [
    "FREQ",
    "INTERVAL",
    "COUNT",
    "UNTIL",
    "WKST",
    "BYSECOND",
    "BYMINUTE",
    "BYHOUR",
    "BYDAY",
    "BYMONTHDAY",
    "BYYEARDAY",
    "BYWEEKNO",
    "BYMONTH",
    "BYSETPOS",
];

/// Frequencies in ascending period size; SECONDLY is rejected as too dense.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Frequency {
    Minutely,
    Hourly,
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

impl Frequency {
    fn parse(text: &str) -> Option<Frequency> {
        match text {
            "MINUTELY" => Some(Frequency::Minutely),
            "HOURLY" => Some(Frequency::Hourly),
            "DAILY" => Some(Frequency::Daily),
            "WEEKLY" => Some(Frequency::Weekly),
            "MONTHLY" => Some(Frequency::Monthly),
            "YEARLY" => Some(Frequency::Yearly),
            _ => None,
        }
    }

    /// FREQ periods in one 400-year Gregorian cycle.
    fn cycle_periods(self) -> i64 {
        match self {
            Frequency::Minutely => 210_379_680,
            Frequency::Hourly => 3_506_328,
            Frequency::Daily => 146_097,
            Frequency::Weekly => 20_871,
            Frequency::Monthly => 4_800,
            Frequency::Yearly => 400,
        }
    }
}

const CYCLE_MS: i64 = 146_097 * DAY_MS;

/// One ordinal-or-plain weekday selector of a BYDAY entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ByDaySelector {
    /// Ordinal like the 2 in `2TU`; zero means every matching weekday.
    ordinal: i64,
    /// ISO weekday: Monday 1 through Sunday 7.
    weekday: u8,
}

/// Decoded RRULE values used by the combination and cost checks.
struct RuleValues {
    frequency: Frequency,
    interval: i64,
    count: Option<i64>,
    /// UNTIL instant in epoch milliseconds.
    until: Option<i64>,
    /// WKST index; 0 is Monday (ISO 1) through 6 (Sunday).
    week_start: u8,
    seconds: Vec<i64>,
    minutes: Vec<i64>,
    hours: Vec<i64>,
    monthdays: Vec<i64>,
    yeardays: Vec<i64>,
    weeknos: Vec<i64>,
    months: Vec<i64>,
    setpos: Vec<i64>,
    byday: Vec<ByDaySelector>,
    has_byday: bool,
}

/// One validated rule and the inputs for its UTC-shaped local wall-time enumeration.
struct PreparedRRule {
    /// Trimmed two-line input; stored records keep this text.
    normalized: String,
    /// Canonical zone; `UTC` when DTSTART ends in Z.
    time_zone: String,
    /// DTSTART wall time as UTC-shaped epoch milliseconds.
    start: i64,
    frequency: Frequency,
    interval: i64,
    week_start: u8,
    count: Option<i64>,
    /// UNTIL instant, or the latest four-digit-year instant.
    limit: i64,
    values: RuleValues,
    /// Wall-time length of one complete calendar and INTERVAL cycle.
    invalid_run_limit: i64,
}

fn err(reason: &'static str, message: impl Into<String>) -> RecurrenceInputError {
    RecurrenceInputError::new(reason, message)
}

fn syntax(message: impl Into<String>) -> RecurrenceInputError {
    err("syntax", message)
}

/// Read a matched basic date-time `YYYYMMDDTHHMMSS` as UTC-shaped epoch milliseconds.
fn basic_time(field: &str, text: &str) -> Result<i64, RecurrenceInputError> {
    let message =
        format!("{field} must be a real calendar date and time in years 0100 through 9999.");
    let digit_shape = text.len() == 15
        && text.as_bytes().get(8) == Some(&b'T')
        && text
            .bytes()
            .enumerate()
            .all(|(index, byte)| index == 8 || byte.is_ascii_digit());
    if !digit_shape {
        return Err(syntax(message));
    }
    let number = |range: std::ops::Range<usize>| -> i64 { text[range].parse().unwrap_or(-1) };
    let year = number(0..4) as i32;
    let month = number(4..6) as u8;
    let day = number(6..8) as u8;
    let hour = number(9..11) as u8;
    let minute = number(11..13) as u8;
    let second = number(13..15) as u8;
    if year < MIN_RRULE_YEAR {
        return Err(syntax(message));
    }
    let calendar = LocalCalendarTime {
        year,
        month,
        day,
        hour,
        minute,
        second,
        millisecond: 0,
    };
    if !crate::units::u024a::instant::valid_calendar(calendar) {
        return Err(syntax(message));
    }
    Ok(crate::units::u024a::instant::wall_epoch(calendar))
}

/// Split the input into its trimmed DTSTART and RRULE lines.
fn recurrence_lines(value: &str) -> Result<(String, String), RecurrenceInputError> {
    let normalized = value.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized
        .trim()
        .split('\n')
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    if lines.len() != 2 || !lines[0].starts_with("DTSTART") || !lines[1].starts_with("RRULE:") {
        return Err(syntax(
            "rrule must contain one DTSTART line followed by one RRULE line.",
        ));
    }
    Ok((lines[0].to_owned(), lines[1].to_owned()))
}

fn validated_zone(value: &str) -> Result<String, RecurrenceInputError> {
    match canonicalize_time_zone(value) {
        TimeZoneResult::Accepted { time_zone } => Ok(time_zone),
        TimeZoneResult::Rejected { .. } => Err(err(
            "time_zone",
            "TZID must be UTC or a valid IANA Area/Location name.",
        )),
    }
}

fn basic_utc_shape(text: &str) -> bool {
    text.len() == 16
        && text.ends_with('Z')
        && text[..15]
            .bytes()
            .all(|byte| byte.is_ascii_digit() || byte == b'T')
        && text.as_bytes()[8] == b'T'
}

/// Read DTSTART as its canonical zone and UTC-shaped wall time.
fn parse_start(line: &str) -> Result<(String, i64), RecurrenceInputError> {
    if line.len() == "DTSTART:".len() + 16
        && line.starts_with("DTSTART:")
        && basic_utc_shape(&line["DTSTART:".len()..])
    {
        let body = &line["DTSTART:".len()..];
        return Ok(("UTC".to_owned(), basic_time("DTSTART", &body[..15])?));
    }
    if !line.starts_with("DTSTART;TZID=") {
        return Err(syntax(
            "DTSTART must use UTC with Z or a local date-time with an explicit TZID.",
        ));
    }
    let rest = &line["DTSTART;TZID=".len()..];
    let Some(colon) = rest.find(':') else {
        return Err(syntax(
            "DTSTART must use UTC with Z or a local date-time with an explicit TZID.",
        ));
    };
    let zone = &rest[..colon];
    let body = &rest[colon + 1..];
    if zone.is_empty()
        || zone.contains(';')
        || body.len() != 15
        || body
            .bytes()
            .any(|byte| !byte.is_ascii_digit() && byte != b'T')
    {
        return Err(syntax(
            "DTSTART must use UTC with Z or a local date-time with an explicit TZID.",
        ));
    }
    Ok((validated_zone(zone)?, basic_time("DTSTART", body)?))
}

/// Split the RRULE line into its parts in input order.
fn rule_parts(line: &str) -> Result<Vec<(String, String)>, RecurrenceInputError> {
    let mut parts: Vec<(String, String)> = Vec::new();
    for component in line["RRULE:".len()..].split(';') {
        let Some(separator) = component.find('=') else {
            return Err(syntax("RRULE fields must be non-empty and unique."));
        };
        let key = &component[..separator];
        let text = &component[separator + 1..];
        if separator == 0 || text.is_empty() || parts.iter().any(|(existing, _)| existing == key) {
            return Err(syntax("RRULE fields must be non-empty and unique."));
        }
        if !SUPPORTED_PARTS.contains(&key) {
            return Err(syntax(format!(
                "RRULE supports only {}.",
                SUPPORTED_PARTS.join(", ")
            )));
        }
        parts.push((key.to_owned(), text.to_owned()));
    }
    Ok(parts)
}

fn frequency_of(parts: &[(String, String)]) -> Result<Frequency, RecurrenceInputError> {
    let Some((_, text)) = parts.iter().find(|(key, _)| key == "FREQ") else {
        return Err(syntax("RRULE must contain FREQ."));
    };
    if text == "SECONDLY" {
        return Err(err(
            "density",
            "FREQ=SECONDLY is not supported; occurrences must be at least 60 seconds apart.",
        ));
    }
    Frequency::parse(text)
        .ok_or_else(|| syntax("FREQ must be MINUTELY, HOURLY, DAILY, WEEKLY, MONTHLY, or YEARLY."))
}

fn positive_value(
    parts: &[(String, String)],
    key: &str,
    max: i64,
    message: &str,
) -> Result<Option<i64>, RecurrenceInputError> {
    let Some((_, text)) = parts.iter().find(|(part, _)| part == key) else {
        return Ok(None);
    };
    let valid = !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit());
    let value: i64 = text.parse().unwrap_or(0);
    if !valid || value < 1 || value > max {
        return Err(syntax(message));
    }
    Ok(Some(value))
}

fn until_of(parts: &[(String, String)]) -> Result<Option<i64>, RecurrenceInputError> {
    let Some((_, text)) = parts.iter().find(|(key, _)| key == "UNTIL") else {
        return Ok(None);
    };
    if !basic_utc_shape(text) {
        return Err(syntax(
            "UNTIL must be an absolute UTC date-time ending in Z.",
        ));
    }
    Ok(Some(basic_time("UNTIL", &text[..15])?))
}

fn week_start_of(parts: &[(String, String)]) -> Result<u8, RecurrenceInputError> {
    let text = parts
        .iter()
        .find(|(key, _)| key == "WKST")
        .map(|(_, text)| text.as_str())
        .unwrap_or("MO");
    let index = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"]
        .iter()
        .position(|day| *day == text);
    match index {
        Some(index) => Ok(index as u8),
        None => Err(syntax("WKST must be MO, TU, WE, TH, FR, SA, or SU.")),
    }
}

fn list_values(
    key: &str,
    text: &str,
    min: i64,
    max: i64,
) -> Result<Vec<i64>, RecurrenceInputError> {
    let signed = min < 0;
    let mut values = Vec::new();
    for item in text.split(',') {
        let valid = if signed {
            let body = item.strip_prefix(['+', '-']).unwrap_or(item);
            !body.is_empty() && body.bytes().all(|byte| byte.is_ascii_digit())
        } else {
            !item.is_empty() && item.bytes().all(|byte| byte.is_ascii_digit())
        };
        let value: i64 = item.parse().unwrap_or(i64::MAX);
        if !valid || value < min || value > max || (signed && value == 0) {
            return Err(syntax(format!(
                "{key} values must be integers from {min} to {max}{}.",
                if signed { ", excluding 0" } else { "" }
            )));
        }
        values.push(value);
    }
    let mut dedup = values.clone();
    dedup.sort_unstable();
    dedup.dedup();
    if dedup.len() != values.len() {
        return Err(syntax(format!("{key} values must be unique.")));
    }
    Ok(values)
}

/// Read an optional BYDAY list; `+2TU` and `2TU` select the same day.
fn byday_of(parts: &[(String, String)]) -> Result<Vec<ByDaySelector>, RecurrenceInputError> {
    let Some((_, text)) = parts.iter().find(|(key, _)| key == "BYDAY") else {
        return Ok(Vec::new());
    };
    let weekday_code = |code: &str| -> Option<u8> {
        match code {
            "MO" => Some(1),
            "TU" => Some(2),
            "WE" => Some(3),
            "TH" => Some(4),
            "FR" => Some(5),
            "SA" => Some(6),
            "SU" => Some(7),
            _ => None,
        }
    };
    let mut selectors = Vec::new();
    let mut seen: Vec<String> = Vec::new();
    for selector in text.split(',') {
        if selector.len() < 2 {
            return Err(syntax("BYDAY contains an invalid weekday selector."));
        }
        let code = &selector[selector.len() - 2..];
        let Some(weekday) = weekday_code(code) else {
            return Err(syntax("BYDAY contains an invalid weekday selector."));
        };
        let ordinal_text = &selector[..selector.len() - 2];
        let ordinal = if ordinal_text.is_empty() {
            0
        } else {
            let body = ordinal_text
                .strip_prefix(['+', '-'])
                .unwrap_or(ordinal_text);
            let valid = !body.is_empty() && body.bytes().all(|byte| byte.is_ascii_digit());
            let value: i64 = ordinal_text.parse().unwrap_or(0);
            if !valid || value == 0 || value.abs() > 53 {
                return Err(syntax("BYDAY contains an invalid weekday selector."));
            }
            value
        };
        let key = format!("{ordinal}{code}");
        if seen.contains(&key) {
            return Err(syntax("BYDAY values must be unique."));
        }
        seen.push(key);
        selectors.push(ByDaySelector { ordinal, weekday });
    }
    Ok(selectors)
}

fn list_range(key: &str) -> Option<(i64, i64)> {
    match key {
        "BYSECOND" => Some((0, 59)),
        "BYMINUTE" => Some((0, 59)),
        "BYHOUR" => Some((0, 23)),
        "BYMONTHDAY" => Some((-31, 31)),
        "BYYEARDAY" => Some((-366, 366)),
        "BYWEEKNO" => Some((-53, 53)),
        "BYMONTH" => Some((1, 12)),
        "BYSETPOS" => Some((-366, 366)),
        _ => None,
    }
}

/// Decode every RRULE part value.
fn rule_values(parts: &[(String, String)]) -> Result<RuleValues, RecurrenceInputError> {
    let frequency = frequency_of(parts)?;
    let interval = positive_value(
        parts,
        "INTERVAL",
        9_007_199_254_740_991,
        "INTERVAL must be a positive safe integer.",
    )?;
    let count = positive_value(
        parts,
        "COUNT",
        MAX_RRULE_COUNT,
        &format!(
            "COUNT must be an integer from 1 to {MAX_RRULE_COUNT}; use UNTIL for a longer finite recurrence."
        ),
    )?;
    let until = until_of(parts)?;
    let week_start = week_start_of(parts)?;
    let get_list = |key: &str| -> Result<Vec<i64>, RecurrenceInputError> {
        if let Some((_, text)) = parts.iter().find(|(part, _)| part == key) {
            let (min, max) = list_range(key).unwrap_or((0, 0));
            list_values(key, text, min, max)
        } else {
            Ok(Vec::new())
        }
    };
    Ok(RuleValues {
        frequency,
        interval: interval.unwrap_or(1),
        count,
        until,
        week_start,
        seconds: get_list("BYSECOND")?,
        minutes: get_list("BYMINUTE")?,
        hours: get_list("BYHOUR")?,
        monthdays: get_list("BYMONTHDAY")?,
        yeardays: get_list("BYYEARDAY")?,
        weeknos: get_list("BYWEEKNO")?,
        months: get_list("BYMONTH")?,
        setpos: get_list("BYSETPOS")?,
        byday: byday_of(parts)?,
        has_byday: parts.iter().any(|(key, _)| key == "BYDAY"),
    })
}

/// Reject a part combination that RFC 5545 forbids or that breaks the 60-second occurrence spacing.
fn check_combination(values: &RuleValues) -> Result<(), RecurrenceInputError> {
    let ordinals = values
        .byday
        .iter()
        .filter(|selector| selector.ordinal != 0)
        .count();
    if values.count.is_some() && values.until.is_some() {
        return Err(syntax("RRULE must not contain both COUNT and UNTIL."));
    }
    if values.seconds.len() > 1 {
        return Err(err(
            "density",
            "BYSECOND must contain one value; occurrences must be at least 60 seconds apart.",
        ));
    }
    let has_any_by = !values.seconds.is_empty()
        || !values.minutes.is_empty()
        || !values.hours.is_empty()
        || !values.monthdays.is_empty()
        || !values.yeardays.is_empty()
        || !values.weeknos.is_empty()
        || !values.months.is_empty()
        || !values.setpos.is_empty()
        || values.has_byday;
    if matches!(values.frequency, Frequency::Minutely | Frequency::Hourly) && has_any_by {
        return Err(syntax(format!(
            "FREQ={} does not support BY rule parts; use FREQ=DAILY or FREQ=WEEKLY with BYHOUR and BYMINUTE.",
            frequency_text(values.frequency)
        )));
    }
    for key in ["BYWEEKNO", "BYYEARDAY"] {
        let present = if key == "BYWEEKNO" {
            !values.weeknos.is_empty()
        } else {
            !values.yeardays.is_empty()
        };
        if present && values.frequency != Frequency::Yearly {
            return Err(syntax(format!("{key} requires FREQ=YEARLY.")));
        }
    }
    if !values.monthdays.is_empty()
        && !matches!(values.frequency, Frequency::Monthly | Frequency::Yearly)
    {
        return Err(syntax("BYMONTHDAY requires FREQ=MONTHLY or FREQ=YEARLY."));
    }
    if ordinals > 0 && !matches!(values.frequency, Frequency::Monthly | Frequency::Yearly) {
        return Err(syntax(
            "BYDAY ordinals require FREQ=MONTHLY or FREQ=YEARLY.",
        ));
    }
    if ordinals > 0 && !values.weeknos.is_empty() {
        return Err(syntax("BYDAY ordinals cannot be combined with BYWEEKNO."));
    }
    let by_count = [
        !values.seconds.is_empty(),
        !values.minutes.is_empty(),
        !values.hours.is_empty(),
        !values.monthdays.is_empty(),
        !values.yeardays.is_empty(),
        !values.weeknos.is_empty(),
        !values.months.is_empty(),
        !values.setpos.is_empty(),
    ]
    .iter()
    .filter(|present| **present)
    .count();
    if !values.setpos.is_empty() && by_count == 1 && !values.has_byday {
        return Err(syntax("BYSETPOS requires another BY rule part."));
    }
    Ok(())
}

fn frequency_text(frequency: Frequency) -> &'static str {
    match frequency {
        Frequency::Minutely => "MINUTELY",
        Frequency::Hourly => "HOURLY",
        Frequency::Daily => "DAILY",
        Frequency::Weekly => "WEEKLY",
        Frequency::Monthly => "MONTHLY",
        Frequency::Yearly => "YEARLY",
    }
}

/// Upper bound on BYDAY days in one month or year, or a large sentinel without BYDAY.
fn byday_days(values: &RuleValues, per_weekday: i64) -> i64 {
    if values.byday.is_empty() {
        return i64::MAX / 4;
    }
    let ordinals = values
        .byday
        .iter()
        .filter(|selector| selector.ordinal != 0)
        .count() as i64;
    ordinals + per_weekday * (values.byday.len() as i64 - ordinals)
}

/// Upper bound on the days that one FREQ period selects.
fn period_days(values: &RuleValues) -> i64 {
    let size = |list: &Vec<i64>| -> i64 {
        if list.is_empty() {
            i64::MAX / 8
        } else {
            list.len() as i64
        }
    };
    match values.frequency {
        Frequency::Minutely | Frequency::Hourly | Frequency::Daily => 1,
        Frequency::Weekly => byday_days(values, 1).min(7),
        Frequency::Monthly => size(&values.monthdays).min(byday_days(values, 5)).min(31),
        Frequency::Yearly => {
            if values.months.is_empty() {
                size(&values.yeardays)
                    .min(12 * size(&values.monthdays))
                    .min(9 * size(&values.weeknos))
                    .min(byday_days(values, 53))
                    .min(366)
            } else {
                let months = values.months.len() as i64;
                (31 * months)
                    .min(size(&values.yeardays))
                    .min(months * size(&values.monthdays))
                    .min(9 * size(&values.weeknos))
                    .min(months * byday_days(values, 5))
            }
        }
    }
}

/// Reject a rule whose FREQ period can generate more occurrences than one enumeration may visit.
fn check_cost(
    values: &RuleValues,
    reject_ineffective_set_positions: bool,
) -> Result<(), RecurrenceInputError> {
    let times = [&values.hours, &values.minutes, &values.seconds]
        .iter()
        .fold(1i64, |product, list| {
            product
                * if list.is_empty() {
                    1
                } else {
                    list.len() as i64
                }
        });
    let candidates = period_days(values).min(i64::MAX / 16) * times;
    let candidates = candidates.min(i64::MAX / 2);
    if candidates > MAX_PERIOD_CANDIDATES {
        return Err(err(
            "density",
            format!(
                "One FREQ period of this RRULE can contain up to {candidates} occurrences; the limit is {MAX_PERIOD_CANDIDATES}."
            ),
        ));
    }
    if reject_ineffective_set_positions && candidates == 1 && !values.setpos.is_empty() {
        return Err(syntax(format!(
            "BYSETPOS has no effect because one FREQ={} period of this RRULE contains at most 1 occurrence. BYSETPOS selects among the occurrences of one period; for example, FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1 selects the last weekday of each month.",
            frequency_text(values.frequency)
        )));
    }
    if values.setpos.len() > MAX_SET_POSITIONS {
        return Err(syntax(format!(
            "BYSETPOS must contain at most {MAX_SET_POSITIONS} values."
        )));
    }
    if values
        .setpos
        .iter()
        .any(|position| position.abs() > candidates)
    {
        return Err(syntax(format!(
            "BYSETPOS values must be from 1 to {candidates} or from -{candidates} to -1; one FREQ period of this RRULE contains at most {candidates} occurrences.",
        )));
    }
    Ok(())
}

fn gcd(left: i64, right: i64) -> i64 {
    if right == 0 {
        left
    } else {
        gcd(right, left % right)
    }
}

/// Return the parts that the recurrence library derives from DTSTART when a
/// DAILY or longer rule omits them.
fn start_defaults(values: &RuleValues, start: i64) -> Vec<(String, String)> {
    let mut defaults = Vec::new();
    if matches!(values.frequency, Frequency::Minutely | Frequency::Hourly) {
        return defaults;
    }
    let date = calendar_of(start);
    if values.hours.is_empty() {
        defaults.push(("BYHOUR".to_owned(), date.hour.to_string()));
    }
    if values.minutes.is_empty() {
        defaults.push(("BYMINUTE".to_owned(), date.minute.to_string()));
    }
    if values.seconds.is_empty() {
        defaults.push(("BYSECOND".to_owned(), date.second.to_string()));
    }
    if values.has_byday
        || !values.monthdays.is_empty()
        || !values.yeardays.is_empty()
        || !values.weeknos.is_empty()
    {
        return defaults;
    }
    if values.frequency == Frequency::Weekly {
        let weekday =
            ["MO", "TU", "WE", "TH", "FR", "SA", "SU"][((date_weekday(start) + 6) % 7) as usize];
        defaults.push(("BYDAY".to_owned(), weekday.to_owned()));
    }
    if matches!(values.frequency, Frequency::Monthly | Frequency::Yearly) {
        defaults.push(("BYMONTHDAY".to_owned(), date.day.to_string()));
    }
    if values.frequency == Frequency::Yearly && values.months.is_empty() {
        defaults.push(("BYMONTH".to_owned(), date.month.to_string()));
    }
    defaults
}

/// ISO weekday Monday 1..Sunday 7 of a UTC-shaped epoch.
fn date_weekday(epoch: i64) -> i64 {
    PlainDate::from_epoch_day(epoch.div_euclid(DAY_MS)).day_of_week() as i64
}

/// Validate a rule completely, then derive its enumeration inputs.
fn prepare_rrule(
    value: &str,
    reject_ineffective_set_positions: bool,
) -> Result<PreparedRRule, RecurrenceInputError> {
    let (start_line, rule_line) = recurrence_lines(value)?;
    let (time_zone, start) = parse_start(&start_line)?;
    if instant_of(start, &time_zone).is_none() {
        return Err(syntax(
            "DTSTART must be a real local date and time in its time zone.",
        ));
    }
    let parts = rule_parts(&rule_line)?;
    let values = rule_values(&parts)?;
    check_combination(&values)?;
    // Merge DTSTART-derived defaults without overriding explicit parts.
    let mut merged = parts.clone();
    for (key, text) in start_defaults(&values, start) {
        if !merged.iter().any(|(existing, _)| *existing == key) {
            merged.push((key, text));
        }
    }
    let recurrence_values = rule_values(&merged)?;
    check_cost(&recurrence_values, reject_ineffective_set_positions)?;
    // Sort the time lists ascending so enumeration visits each day in time order.
    let mut sorted = recurrence_values;
    sorted.hours.sort_unstable();
    sorted.minutes.sort_unstable();
    sorted.seconds.sort_unstable();
    let invalid_run_limit =
        CYCLE_MS * sorted.interval / gcd(sorted.interval, sorted.frequency.cycle_periods());
    Ok(PreparedRRule {
        normalized: format!("{start_line}\n{rule_line}"),
        time_zone,
        start,
        frequency: sorted.frequency,
        interval: sorted.interval,
        week_start: sorted.week_start,
        count: values.count,
        limit: values.until.unwrap_or(MAX_FOUR_DIGIT_YEAR_MS),
        values: sorted,
        invalid_run_limit,
    })
}

/// Resolve a UTC-shaped wall time to its earlier actual instant, or `None` inside a forward transition.
fn instant_of(wall: i64, time_zone: &str) -> Option<i64> {
    let fields = calendar_of(wall);
    resolve_local_instant(fields, time_zone)
}

/// Express an actual instant as UTC-shaped wall time in a zone.
fn wall_of(epoch: i64, time_zone: &str) -> i64 {
    epoch + offset_at(epoch, time_zone).unwrap_or(0)
}

/// Return the epoch day of the week start at or before an epoch day; epoch day 0 is a Thursday.
fn week_start_day(day: i64, week_start: u8) -> i64 {
    day - (((day + 3 - i64::from(week_start)) % 7 + 7) % 7)
}

fn floor_step(origin: i64, value: i64, step: i64) -> i64 {
    origin + (value - origin).div_euclid(step) * step
}

/// Absolute month number of UTC-shaped epoch milliseconds.
fn month_of(epoch: i64) -> i64 {
    let fields = calendar_of(epoch);
    i64::from(fields.year) * 12 + i64::from(fields.month) - 1
}

fn year_of(epoch: i64) -> i64 {
    i64::from(calendar_of(epoch).year)
}

/// Start of the INTERVAL-aligned FREQ period containing a wall time at or after DTSTART.
fn period_start(prepared: &PreparedRRule, wall: i64) -> i64 {
    let start = prepared.start;
    let interval = prepared.interval;
    match prepared.frequency {
        Frequency::Minutely => floor_step(start, wall, interval * 60_000),
        Frequency::Hourly => floor_step(start, wall, interval * 3_600_000),
        Frequency::Daily => {
            floor_step(start.div_euclid(DAY_MS), wall.div_euclid(DAY_MS), interval) * DAY_MS
        }
        Frequency::Weekly => {
            floor_step(
                week_start_day(start.div_euclid(DAY_MS), prepared.week_start),
                week_start_day(wall.div_euclid(DAY_MS), prepared.week_start),
                7 * interval,
            ) * DAY_MS
        }
        Frequency::Monthly => {
            let month = floor_step(month_of(start), month_of(wall), interval);
            let year = month.div_euclid(12) as i32;
            let month_index = month.rem_euclid(12) as u8 + 1;
            crate::units::u024a::instant::days_from_civil(year, month_index, 1) * DAY_MS
        }
        Frequency::Yearly => {
            let year = floor_step(year_of(start), year_of(wall), interval) as i32;
            crate::units::u024a::instant::days_from_civil(year, 1, 1) * DAY_MS
        }
    }
}

/// Enumeration start for the period containing a wall time; the first period keeps DTSTART.
fn period_anchor(prepared: &PreparedRRule, wall: i64) -> i64 {
    if wall > prepared.start {
        period_start(prepared, wall).max(prepared.start)
    } else {
        prepared.start
    }
}

/// The week number of a date under the generalized ISO rule with a WKST start:
/// week 1 is the first week with at least four days in the new year.
/// Returns (week-numbering year, week number starting at 1).
fn week_number(date: PlainDate, week_start: u8) -> (i32, i64) {
    // Weekday index relative to the week start: 0 = week start day.
    fn week1_start(year: i32, week_start: u8) -> i64 {
        // The week containing January 4 determines week 1.
        let jan4 = PlainDate {
            year,
            month: 1,
            day: 4,
        }
        .epoch_day();
        week_start_day(jan4, week_start)
    }
    let day = date.epoch_day();
    let mut year = date.year;
    if day < week1_start(year, week_start) {
        year -= 1;
    } else if day >= week1_start(year + 1, week_start) {
        year += 1;
    }
    let number = (day - week1_start(year, week_start)) / 7 + 1;
    (year, number)
}

/// Number of weeks in one week-numbering year (52 or 53).
fn weeks_in_year(year: i32, week_start: u8) -> i64 {
    let jan4 = PlainDate {
        year,
        month: 1,
        day: 4,
    }
    .epoch_day();
    let start = week_start_day(jan4, week_start);
    let next_jan4 = PlainDate {
        year: year + 1,
        month: 1,
        day: 4,
    }
    .epoch_day();
    let next_start = week_start_day(next_jan4, week_start);
    (next_start - start) / 7
}

/// Enumerate the distinct occurrence wall times of one FREQ period, ascending.
///
/// `period` is the period start wall time as produced by `period_start`; for
/// the first period the DTSTART wall time itself, which truncates earlier
/// candidates of the partial first period.
fn period_occurrences(prepared: &PreparedRRule, period_wall: i64) -> Vec<i64> {
    let values = &prepared.values;
    let mut days: Vec<i64> = Vec::new();
    match prepared.frequency {
        Frequency::Minutely | Frequency::Hourly => {
            // The period is exactly one minute/hour step; the only candidate is
            // the period start itself.
            return vec![period_wall];
        }
        Frequency::Daily => {
            days.push(period_wall.div_euclid(DAY_MS));
        }
        Frequency::Weekly => {
            // The period is the WKST-aligned week containing the period wall time,
            // which matters for a first period anchored mid-week at DTSTART.
            let first_day = week_start_day(period_wall.div_euclid(DAY_MS), prepared.week_start);
            for offset in 0..7 {
                let day = first_day + offset;
                let date = PlainDate::from_epoch_day(day);
                let matches = if values.byday.is_empty() {
                    true
                } else {
                    values.byday.iter().any(|selector| {
                        selector.ordinal == 0 && date.day_of_week() == selector.weekday
                    })
                };
                if matches {
                    days.push(day);
                }
            }
        }
        Frequency::Monthly => {
            let first = PlainDate::from_epoch_day(period_wall.div_euclid(DAY_MS));
            let month_len = i64::from(days_in_month(first.year, first.month));
            for day_number in 1..=month_len {
                let date = PlainDate {
                    year: first.year,
                    month: first.month,
                    day: day_number as u8,
                };
                if monthly_day_matches(values, date) {
                    days.push(date.epoch_day());
                }
            }
        }
        Frequency::Yearly => {
            let first = PlainDate::from_epoch_day(period_wall.div_euclid(DAY_MS));
            let year_days = if leap_year(first.year) { 366 } else { 365 };
            let mut selected: Vec<i64> = Vec::new();
            for ordinal in 0..year_days {
                let date = PlainDate {
                    year: first.year,
                    month: 1,
                    day: 1,
                }
                .add_days(ordinal);
                if yearly_day_matches(values, date, week_start_of_prepared(prepared)) {
                    selected.push(date.epoch_day());
                }
            }
            days.append(&mut selected);
        }
    }
    if days.is_empty() {
        return Vec::new();
    }
    // Combine each day with the cartesian product of the time lists, ascending.
    let mut times: Vec<i64> = Vec::new();
    for hour in &values.hours {
        for minute in &values.minutes {
            for second in &values.seconds {
                times.push(hour * 3_600_000 + minute * 60_000 + second * 1_000);
            }
        }
    }
    times.sort_unstable();
    times.dedup();
    let mut occurrences: Vec<i64> = Vec::new();
    for day in &days {
        for time in &times {
            occurrences.push(day * DAY_MS + time);
        }
    }
    occurrences.sort_unstable();
    occurrences.dedup();
    // BYSETPOS selects positions within the period's occurrence list.
    if !values.setpos.is_empty() {
        let count = occurrences.len() as i64;
        let mut picked: Vec<i64> = Vec::new();
        for position in &values.setpos {
            let index = if *position > 0 {
                *position - 1
            } else {
                count + *position
            };
            if index >= 0 && index < count {
                picked.push(occurrences[index as usize]);
            }
        }
        picked.sort_unstable();
        picked.dedup();
        occurrences = picked;
    }
    occurrences
}

fn week_start_of_prepared(prepared: &PreparedRRule) -> u8 {
    prepared.week_start
}

/// Whether one date of a month matches the MONTHLY day selectors (intersection semantics).
fn monthly_day_matches(values: &RuleValues, date: PlainDate) -> bool {
    let month_len = i64::from(days_in_month(date.year, date.month));
    if !values.monthdays.is_empty() {
        let day = i64::from(date.day);
        let matches = values.monthdays.iter().any(|entry| {
            if *entry > 0 {
                day == *entry
            } else {
                day == month_len + 1 + entry
            }
        });
        if !matches {
            return false;
        }
    }
    if values.has_byday {
        let matches = values.byday.iter().any(|selector| {
            if date.day_of_week() != selector.weekday {
                return false;
            }
            if selector.ordinal == 0 {
                return true;
            }
            // Ordinal within the month: positive counts forward, negative backward.
            let position = (i64::from(date.day) - 1) / 7 + 1;
            let total = (month_len - i64::from(date.day)) / 7 + position;
            if selector.ordinal > 0 {
                position == selector.ordinal
            } else {
                position - total - 1 == selector.ordinal
            }
        });
        if !matches {
            return false;
        }
    }
    true
}

/// Whether one date of a year matches the YEARLY selectors (intersection semantics).
fn yearly_day_matches(values: &RuleValues, date: PlainDate, week_start: u8) -> bool {
    let year_len = if leap_year(date.year) { 366i64 } else { 365 };
    let year_ordinal = PlainDate {
        year: date.year,
        month: 1,
        day: 1,
    }
    .epoch_day();
    let day_of_year = date.epoch_day() - year_ordinal + 1;
    if !values.months.is_empty() && !values.months.contains(&i64::from(date.month)) {
        return false;
    }
    if !values.yeardays.is_empty() {
        let matches = values.yeardays.iter().any(|entry| {
            if *entry > 0 {
                day_of_year == *entry
            } else {
                day_of_year == year_len + 1 + entry
            }
        });
        if !matches {
            return false;
        }
    }
    if !values.weeknos.is_empty() {
        let (week_year, number) = week_number(date, week_start);
        let total = weeks_in_year(week_year, week_start);
        let matches = values.weeknos.iter().any(|entry| {
            if *entry > 0 {
                number == *entry
            } else {
                number == total + 1 + entry
            }
        });
        if !matches {
            return false;
        }
    }
    if !values.monthdays.is_empty() {
        let month_len = i64::from(days_in_month(date.year, date.month));
        let day = i64::from(date.day);
        let matches = values.monthdays.iter().any(|entry| {
            if *entry > 0 {
                day == *entry
            } else {
                day == month_len + 1 + entry
            }
        });
        if !matches {
            return false;
        }
    }
    if values.has_byday {
        let matches = values.byday.iter().any(|selector| {
            if date.day_of_week() != selector.weekday {
                return false;
            }
            if selector.ordinal == 0 {
                return true;
            }
            // YEARLY ordinals count within the year, or within the month when BYMONTH is present.
            if !values.months.is_empty() {
                let month_len = i64::from(days_in_month(date.year, date.month));
                let position = (i64::from(date.day) - 1) / 7 + 1;
                let total = (month_len - i64::from(date.day)) / 7 + position;
                if selector.ordinal > 0 {
                    position == selector.ordinal
                } else {
                    position - total - 1 == selector.ordinal
                }
            } else {
                // Count the weekday's ordinal across the whole year.
                let mut position = 0i64;
                let mut cursor = PlainDate {
                    year: date.year,
                    month: 1,
                    day: 1,
                };
                while cursor.epoch_day() <= date.epoch_day() {
                    if cursor.day_of_week() == selector.weekday {
                        position += 1;
                    }
                    cursor = cursor.add_days(1);
                }
                let mut total = position;
                let mut rest = date.add_days(1);
                while rest.year == date.year {
                    if rest.day_of_week() == selector.weekday {
                        total += 1;
                    }
                    rest = rest.add_days(1);
                }
                if selector.ordinal > 0 {
                    position == selector.ordinal
                } else {
                    position - total - 1 == selector.ordinal
                }
            }
        });
        if !matches {
            return false;
        }
    }
    true
}

/// Lazily enumerate occurrence wall times of a prepared rule forward from an
/// anchor, in ascending order, mirroring the library enumeration.
struct OccurrenceIter<'a> {
    prepared: &'a PreparedRRule,
    anchor: i64,
    /// Current period start being expanded, or `None` before the first step.
    period: Option<i64>,
    /// Buffered occurrences of the current period not yet emitted.
    buffer: Vec<i64>,
    buffer_index: usize,
}

impl<'a> OccurrenceIter<'a> {
    fn new(prepared: &'a PreparedRRule, anchor: i64) -> Self {
        Self {
            prepared,
            anchor,
            period: None,
            buffer: Vec::new(),
            buffer_index: 0,
        }
    }

    fn step_period(&mut self) {
        let next = match self.period {
            None => self.anchor,
            Some(current) => self.next_period(current),
        };
        self.period = Some(next);
        self.buffer = period_occurrences(self.prepared, next)
            .into_iter()
            .filter(|wall| *wall >= self.anchor)
            .collect();
        self.buffer_index = 0;
    }

    fn next_period(&self, current: i64) -> i64 {
        match self.prepared.frequency {
            Frequency::Minutely => current + self.prepared.interval * 60_000,
            Frequency::Hourly => current + self.prepared.interval * 3_600_000,
            Frequency::Daily => current + self.prepared.interval * DAY_MS,
            Frequency::Weekly => current + self.prepared.interval * 7 * DAY_MS,
            Frequency::Monthly => {
                let month = month_of(current) + self.prepared.interval;
                let year = month.div_euclid(12) as i32;
                let month_index = month.rem_euclid(12) as u8 + 1;
                crate::units::u024a::instant::days_from_civil(year, month_index, 1) * DAY_MS
            }
            Frequency::Yearly => {
                let year = year_of(current) + self.prepared.interval;
                crate::units::u024a::instant::days_from_civil(year as i32, 1, 1) * DAY_MS
            }
        }
    }
}

impl Iterator for OccurrenceIter<'_> {
    type Item = i64;

    fn next(&mut self) -> Option<i64> {
        loop {
            if self.period.is_none() {
                self.step_period();
            }
            if self.buffer_index < self.buffer.len() {
                let wall = self.buffer[self.buffer_index];
                self.buffer_index += 1;
                return Some(wall);
            }
            let current = self.period?;
            // Hard ceiling: no period beyond the representable range.
            if current > LAST_RRULE_WALL_MS + DAY_MS {
                return None;
            }
            self.period = Some(current);
            let next = self.next_period(current);
            self.period = Some(next);
            self.buffer = period_occurrences(self.prepared, next)
                .into_iter()
                .filter(|wall| *wall >= self.anchor)
                .collect();
            self.buffer_index = 0;
        }
    }
}

/// Latest occurrence at or before a decision time and the first occurrence after it.
#[derive(Default)]
struct OccurrenceWindow {
    latest: Option<i64>,
    next: Option<i64>,
}

/// Whether the rule can generate any wall time; the scan starts at the latest
/// equivalent period that leaves one complete calendar and INTERVAL cycle before 9999.
fn has_candidate(prepared: &PreparedRRule) -> bool {
    if matches!(prepared.frequency, Frequency::Minutely | Frequency::Hourly) {
        return true;
    }
    let first = period_start(prepared, prepared.start);
    let first_year = year_of(first);
    let years = 400i64;
    let cycle_years =
        years * prepared.interval / gcd(prepared.interval, prepared.frequency.cycle_periods());
    let cycles = ((9999 - first_year - cycle_years - 1) / years).max(
        if first_year < i64::from(MIN_RRULE_YEAR) {
            1
        } else {
            0
        },
    );
    let anchor = first + cycles * CYCLE_MS;
    let mut iter = OccurrenceIter::new(prepared, period_anchor(prepared, anchor));
    iter.any(|wall| wall >= anchor)
}

/// Find the latest occurrence at or before a decision among wall times from one start, and the first later.
fn scan_window(prepared: &PreparedRRule, from_wall: i64, decision: i64) -> OccurrenceWindow {
    let mut window = OccurrenceWindow::default();
    if from_wall > LAST_RRULE_WALL_MS {
        return window;
    }
    let bound = decision.min(prepared.limit);
    let bound_wall = wall_of(bound, &prepared.time_zone);
    let mut below: Vec<i64> = Vec::new();
    let mut last_valid_wall = bound_wall;
    let anchor = period_anchor(prepared, from_wall);
    for wall in OccurrenceIter::new(prepared, anchor) {
        if wall < from_wall {
            continue;
        }
        if wall <= bound_wall {
            below.push(wall);
            continue;
        }
        // UTC offsets are shorter than one day.
        if wall >= prepared.limit + DAY_MS {
            break;
        }
        let Some(instant) = instant_of(wall, &prepared.time_zone) else {
            if wall - last_valid_wall > prepared.invalid_run_limit {
                break;
            }
            continue;
        };
        last_valid_wall = wall;
        if instant <= bound {
            window.latest = Some(instant);
            continue;
        }
        if instant <= prepared.limit {
            window.next = Some(instant);
        }
        break;
    }
    while window.latest.is_none() {
        let Some(wall) = below.pop() else { break };
        if let Some(instant) = instant_of(wall, &prepared.time_zone) {
            if instant <= bound {
                window.latest = Some(instant);
            }
        }
    }
    window
}

/// Find the latest due occurrence; the window starts two days before the decision and doubles while it has none.
fn dispatch_window(prepared: &PreparedRRule, saved: i64, decision: i64) -> OccurrenceWindow {
    let saved_wall = wall_of(saved, &prepared.time_zone);
    let bound_wall = wall_of(decision.min(prepared.limit), &prepared.time_zone);
    let mut span = 2 * DAY_MS;
    loop {
        let from_wall = (bound_wall - span).max(saved_wall);
        let window = scan_window(prepared, from_wall, decision);
        if window.latest.is_some() || from_wall == saved_wall {
            return window;
        }
        span *= 2;
    }
}

/// Enumerate distinct COUNT instances from DTSTART through the first occurrence after a decision.
fn count_window(prepared: &PreparedRRule, decision: i64, count: i64) -> OccurrenceWindow {
    let mut window = OccurrenceWindow::default();
    let mut remaining = count;
    let mut last_valid_wall = prepared.start;
    for wall in OccurrenceIter::new(prepared, prepared.start) {
        let Some(instant) = instant_of(wall, &prepared.time_zone) else {
            if wall - last_valid_wall > prepared.invalid_run_limit {
                break;
            }
            continue;
        };
        if Some(instant) == window.latest {
            continue;
        }
        last_valid_wall = wall;
        if instant > decision {
            if instant <= MAX_FOUR_DIGIT_YEAR_MS {
                window.next = Some(instant);
            }
            break;
        }
        window.latest = Some(instant);
        remaining -= 1;
        if remaining <= 0 {
            break;
        }
    }
    window
}

/// Format the first occurrence strictly after a representable reference time.
fn next_occurrence(prepared: &PreparedRRule, after: i64) -> Option<String> {
    if !has_candidate(prepared) {
        return None;
    }
    let next = match prepared.count {
        None => scan_window(prepared, wall_of(after, &prepared.time_zone), after).next,
        Some(count) => count_window(prepared, after, count).next,
    };
    next.map(format_instant)
}

/// Parsed two-line DTSTART/RRULE value with bounded occurrence arithmetic.
pub struct RRule {
    prepared: PreparedRRule,
}

impl RRule {
    /// Trimmed two-line expression; DTSTART owns the zone and recurrence anchor.
    pub fn expression(&self) -> &str {
        &self.prepared.normalized
    }

    /// Canonical zone from DTSTART, or UTC for a Z start.
    pub fn time_zone(&self) -> &str {
        &self.prepared.time_zone
    }

    /// Validate syntax and enumeration cost before any occurrence search.
    pub fn parse(
        expression: &str,
        reject_ineffective_set_positions: bool,
    ) -> RecurrenceResult<RRule> {
        parse_recurrence(|| {
            prepare_rrule(expression, reject_ineffective_set_positions)
                .map(|prepared| RRule { prepared })
        })
    }

    /// First occurrence strictly after the explicit lower bound, or exhaustion.
    pub fn next(&self, after: i64) -> Result<Option<String>, String> {
        if !is_four_digit_year_instant(after) {
            return Err("RRULE lower bound must be a four-digit-year instant".to_owned());
        }
        // scan_window finds occurrences strictly after `after` because wall times
        // at or before the decision are only candidates for `latest`.
        Ok(next_occurrence(&self.prepared, after))
    }

    /// Latest due occurrence and first future occurrence, retaining the committed floor.
    pub fn resolve(
        &self,
        scheduled_at: &str,
        accepted_at: i64,
    ) -> Result<RecurrenceOccurrence, String> {
        let saved_target = recurrence_decision(scheduled_at, accepted_at)?;
        let prepared = &self.prepared;
        let window = match prepared.count {
            None => dispatch_window(prepared, saved_target, accepted_at),
            Some(count) => count_window(prepared, accepted_at, count),
        };
        let occurrence_at = format_instant(window.latest.unwrap_or(saved_target).max(saved_target));
        Ok(RecurrenceOccurrence {
            occurrence_at,
            next_scheduled_at: window.next.map(format_instant),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accepted(text: &str) -> RRule {
        match RRule::parse(text, false) {
            RecurrenceResult::Accepted { rule } => rule,
            RecurrenceResult::Rejected { detail, .. } => panic!("expected acceptance: {detail}"),
        }
    }

    #[test]
    fn daily_rule_enumerates() {
        let rule = accepted("DTSTART:20240101T090000Z\nRRULE:FREQ=DAILY");
        let next = rule.next(1_704_067_200_000).unwrap();
        assert_eq!(next, Some("2024-01-01T09:00:00.000Z".to_owned()));
    }

    #[test]
    fn count_limits_recurrence() {
        let rule = accepted("DTSTART:20240101T090000Z\nRRULE:FREQ=DAILY;COUNT=2");
        // After both occurrences are spent, next is exhaustion.
        let jan2 = 1_704_182_400_000 + 32_400_000 + 1; // after 2024-01-02T09:00Z
        let next = rule.next(jan2).unwrap();
        assert_eq!(next, None);
    }

    #[test]
    fn rejects_secondly() {
        assert!(matches!(
            RRule::parse("DTSTART:20240101T090000Z\nRRULE:FREQ=SECONDLY", false),
            RecurrenceResult::Rejected {
                reason: "density",
                ..
            }
        ));
    }

    #[test]
    fn rejects_count_and_until() {
        assert!(matches!(
            RRule::parse(
                "DTSTART:20240101T090000Z\nRRULE:FREQ=DAILY;COUNT=2;UNTIL=20240201T000000Z",
                false
            ),
            RecurrenceResult::Rejected {
                reason: "syntax",
                ..
            }
        ));
    }

    #[test]
    fn monthly_bysetpos_last_weekday() {
        let rule = accepted(
            "DTSTART:20240101T090000Z\nRRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1",
        );
        // January 2024's last weekday is the 31st.
        let next = rule.next(1_704_067_200_000).unwrap();
        assert_eq!(next, Some("2024-01-31T09:00:00.000Z".to_owned()));
    }

    #[test]
    fn weekly_default_uses_dtstart_weekday() {
        // 2024-01-01 is a Monday.
        let rule = accepted("DTSTART:20240101T090000Z\nRRULE:FREQ=WEEKLY");
        let next = rule.next(1_704_067_200_000 + 32_400_000).unwrap();
        assert_eq!(next, Some("2024-01-08T09:00:00.000Z".to_owned()));
    }
}
