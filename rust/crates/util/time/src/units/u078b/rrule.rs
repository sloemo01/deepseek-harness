//! Bounded RFC 5545 DTSTART/RRULE parsing and occurrence arithmetic.
//!
//! The evaluator is native Rust and uses the same wall-time model as the
//! TypeScript implementation: BY lists operate on local wall time, gaps are
//! skipped, overlaps resolve to their earlier instant, and occurrences are
//! reported as UTC instants.

use std::collections::{BTreeSet, HashMap};

use crate::units::u078b::calendar::{Date, DateTime, format_utc_instant};
use crate::units::u078b::instant::{
    MAX_FOUR_DIGIT_YEAR_MS, TimeZoneResult, canonicalize_time_zone, is_four_digit_year_instant,
};
use crate::units::u078b::recurrence::{
    RecurrenceInputError, RecurrenceOccurrence, RecurrenceRejection, RecurrenceResult,
    recurrence_decision,
};
use crate::units::u078b::tz;

const MAX_RRULE_COUNT: i64 = 1_000;
const MAX_PERIOD_CANDIDATES: i64 = 10_080;
const MAX_SET_POSITIONS: usize = 31;
const MIN_RRULE_YEAR: i32 = 100;
const MAX_RRULE_DAY: i64 = 2_932_896;
const LAST_RRULE_WALL_MS: i64 = 253_402_300_799_000;
const WEEKDAY_NAMES: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frequency {
    Minutely,
    Hourly,
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

impl Frequency {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "MINUTELY" => Some(Self::Minutely),
            "HOURLY" => Some(Self::Hourly),
            "DAILY" => Some(Self::Daily),
            "WEEKLY" => Some(Self::Weekly),
            "MONTHLY" => Some(Self::Monthly),
            "YEARLY" => Some(Self::Yearly),
            _ => None,
        }
    }

    fn uppercase(self) -> &'static str {
        match self {
            Self::Minutely => "MINUTELY",
            Self::Hourly => "HOURLY",
            Self::Daily => "DAILY",
            Self::Weekly => "WEEKLY",
            Self::Monthly => "MONTHLY",
            Self::Yearly => "YEARLY",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct ByDay {
    ordinal: Option<i32>,
    /// Monday zero through Sunday six.
    weekday: i32,
}

#[derive(Debug, Clone)]
struct RuleValues {
    frequency: Frequency,
    interval: i64,
    count: Option<i64>,
    until: Option<i64>,
    week_start: i32,
    bysecond: Option<Vec<i32>>,
    byminute: Option<Vec<i32>>,
    byhour: Option<Vec<i32>>,
    byday: Option<Vec<ByDay>>,
    bymonthday: Option<Vec<i32>>,
    byyearday: Option<Vec<i32>>,
    byweekno: Option<Vec<i32>>,
    bymonth: Option<Vec<i32>>,
    bysetpos: Option<Vec<i32>>,
}

#[derive(Debug, Clone)]
struct PreparedRRule {
    normalized: String,
    time_zone: String,
    start_wall: i64,
    values: RuleValues,
}

fn syntax(message: impl Into<String>) -> RecurrenceInputError {
    RecurrenceInputError::syntax(message)
}

fn time_zone_error() -> RecurrenceInputError {
    RecurrenceInputError::new(
        RecurrenceRejection::TimeZone,
        "TZID must be UTC or a valid IANA Area/Location name.",
    )
}

fn density(message: impl Into<String>) -> RecurrenceInputError {
    RecurrenceInputError::new(RecurrenceRejection::Density, message)
}

fn unsigned(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn signed(text: &str) -> bool {
    let body = text.strip_prefix(['+', '-']).unwrap_or(text);
    unsigned(body)
}

fn basic_time(field: &str, text: &str) -> Result<i64, RecurrenceInputError> {
    let message =
        format!("{field} must be a real calendar date and time in years 0100 through 9999.");
    if text.len() != 15
        || !text.bytes().enumerate().all(|(index, byte)| {
            if index == 8 {
                byte == b'T'
            } else {
                byte.is_ascii_digit()
            }
        })
    {
        return Err(syntax(message));
    }
    let number = |range: std::ops::Range<usize>| text[range].parse::<i32>().unwrap_or(0);
    let year = number(0..4);
    let month = number(4..6);
    let day = number(6..8);
    let hour = number(9..11);
    let minute = number(11..13);
    let second = number(13..15);
    if year < MIN_RRULE_YEAR || month < 1 || month > 12 || hour > 23 || minute > 59 || second > 59 {
        return Err(syntax(message));
    }
    let Some(date) = Date::new(year, month as u8, day as u8) else {
        return Err(syntax(message));
    };
    Ok(DateTime {
        date,
        hour: hour as u8,
        minute: minute as u8,
        second: second as u8,
        millisecond: 0,
    }
    .wall_epoch_ms())
}

fn recurrence_lines(value: &str) -> Result<(String, String), RecurrenceInputError> {
    if !value.is_ascii() {
        return Err(syntax(
            "rrule must contain one DTSTART line followed by one RRULE line.",
        ));
    }
    let normalized_lines = value.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized_lines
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
        rejected => Err(time_zone_error().with_cause(format!("{rejected:?}"))),
    }
}

fn parse_start(line: &str) -> Result<(String, i64), RecurrenceInputError> {
    if line.starts_with("DTSTART:") && line.ends_with('Z') && line.len() == 24 {
        return Ok(("UTC".into(), basic_time("DTSTART", &line[8..23])?));
    }
    if !line.starts_with("DTSTART;TZID=") {
        return Err(syntax(
            "DTSTART must use UTC with Z or a local date-time with an explicit TZID.",
        ));
    }
    let Some(separator) = line.rfind(':') else {
        return Err(syntax(
            "DTSTART must use UTC with Z or a local date-time with an explicit TZID.",
        ));
    };
    let zone = &line[13..separator];
    let text = &line[separator + 1..];
    if zone.is_empty() || zone.contains(';') || zone.contains(':') || text.len() != 15 {
        return Err(syntax(
            "DTSTART must use UTC with Z or a local date-time with an explicit TZID.",
        ));
    }
    Ok((validated_zone(zone)?, basic_time("DTSTART", text)?))
}

fn rule_parts(line: &str) -> Result<Vec<(String, String)>, RecurrenceInputError> {
    let mut parts = Vec::new();
    let mut seen = BTreeSet::new();
    for component in line["RRULE:".len()..].split(';') {
        let Some(separator) = component.find('=') else {
            return Err(syntax("RRULE fields must be non-empty and unique."));
        };
        let key = &component[..separator];
        let text = &component[separator + 1..];
        if separator == 0 || text.is_empty() || !seen.insert(key.to_owned()) {
            return Err(syntax("RRULE fields must be non-empty and unique."));
        }
        if !matches!(
            key,
            "FREQ"
                | "INTERVAL"
                | "COUNT"
                | "UNTIL"
                | "WKST"
                | "BYSECOND"
                | "BYMINUTE"
                | "BYHOUR"
                | "BYDAY"
                | "BYMONTHDAY"
                | "BYYEARDAY"
                | "BYWEEKNO"
                | "BYMONTH"
                | "BYSETPOS"
        ) {
            return Err(syntax(
                "RRULE supports only FREQ, INTERVAL, COUNT, UNTIL, WKST, BYSECOND, BYMINUTE, BYHOUR, BYDAY, BYMONTHDAY, BYYEARDAY, BYWEEKNO, BYMONTH, BYSETPOS.",
            ));
        }
        parts.push((key.to_owned(), text.to_owned()));
    }
    Ok(parts)
}

fn positive_value(
    text: Option<&String>,
    max: i64,
    message: &str,
) -> Result<Option<i64>, RecurrenceInputError> {
    let Some(text) = text else { return Ok(None) };
    let value = text.parse::<i64>().ok();
    if !unsigned(text) || value.is_none_or(|value| value < 1 || value > max) {
        return Err(syntax(message));
    }
    Ok(value)
}

fn until_of(text: Option<&String>) -> Result<Option<i64>, RecurrenceInputError> {
    let Some(text) = text else { return Ok(None) };
    if !text.is_ascii() || text.len() != 16 || !text.ends_with('Z') {
        return Err(syntax(
            "UNTIL must be an absolute UTC date-time ending in Z.",
        ));
    }
    Ok(Some(basic_time("UNTIL", &text[..15])?))
}

fn numeric_list(
    key: &str,
    text: &str,
    min: i32,
    max: i32,
) -> Result<Vec<i32>, RecurrenceInputError> {
    let signed_range = min < 0;
    let mut values = Vec::new();
    for item in text.split(',') {
        let valid_shape = if signed_range {
            signed(item)
        } else {
            unsigned(item)
        };
        let value = item.parse::<i32>().ok();
        if !valid_shape
            || value.is_none_or(|value| value < min || value > max || (signed_range && value == 0))
        {
            return Err(syntax(format!(
                "{key} values must be integers from {min} to {max}{}.",
                if signed_range { ", excluding 0" } else { "" }
            )));
        }
        values.push(value.expect("validated list value"));
    }
    if values.iter().collect::<BTreeSet<_>>().len() != values.len() {
        return Err(syntax(format!("{key} values must be unique.")));
    }
    Ok(values)
}

fn parse_byday(text: &str) -> Result<Vec<ByDay>, RecurrenceInputError> {
    let invalid = || syntax("BYDAY contains an invalid weekday selector.");
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for selector in text.split(',') {
        if !selector.is_ascii() || selector.len() < 2 {
            return Err(invalid());
        }
        let weekday_text = &selector[selector.len() - 2..];
        let Some(weekday) = WEEKDAY_NAMES.iter().position(|name| *name == weekday_text) else {
            return Err(invalid());
        };
        let ordinal_text = &selector[..selector.len() - 2];
        let ordinal = if ordinal_text.is_empty() {
            None
        } else {
            if !signed(ordinal_text) {
                return Err(invalid());
            }
            let value = ordinal_text.parse::<i32>().map_err(|_| invalid())?;
            if value == 0 || value.abs() > 53 {
                return Err(invalid());
            }
            Some(value)
        };
        let key = format!("{}{}", ordinal.unwrap_or(0), weekday_text);
        if !seen.insert(key) {
            return Err(syntax("BYDAY values must be unique."));
        }
        out.push(ByDay {
            ordinal,
            weekday: weekday as i32,
        });
    }
    Ok(out)
}

fn get<'a>(parts: &'a HashMap<String, String>, key: &str) -> Option<&'a String> {
    parts.get(key)
}

fn rule_values(parts: &HashMap<String, String>) -> Result<RuleValues, RecurrenceInputError> {
    let frequency_text = get(parts, "FREQ").ok_or_else(|| syntax("RRULE must contain FREQ."))?;
    if frequency_text == "SECONDLY" {
        return Err(density(
            "FREQ=SECONDLY is not supported; occurrences must be at least 60 seconds apart.",
        ));
    }
    let Some(frequency) = Frequency::parse(frequency_text) else {
        return Err(syntax(
            "FREQ must be MINUTELY, HOURLY, DAILY, WEEKLY, MONTHLY, or YEARLY.",
        ));
    };
    let interval = positive_value(
        get(parts, "INTERVAL"),
        9_007_199_254_740_991,
        "INTERVAL must be a positive safe integer.",
    )?
    .unwrap_or(1);
    let count = positive_value(
        get(parts, "COUNT"),
        MAX_RRULE_COUNT,
        "COUNT must be an integer from 1 to 1000; use UNTIL for a longer finite recurrence.",
    )?;
    let until = until_of(get(parts, "UNTIL"))?;
    let week_start_text = get(parts, "WKST").map_or("MO", String::as_str);
    let Some(week_start) = WEEKDAY_NAMES
        .iter()
        .position(|name| *name == week_start_text)
    else {
        return Err(syntax("WKST must be MO, TU, WE, TH, FR, SA, or SU."));
    };
    let list = |key: &str, min: i32, max: i32| -> Result<Option<Vec<i32>>, RecurrenceInputError> {
        get(parts, key)
            .map(|text| numeric_list(key, text, min, max))
            .transpose()
    };
    Ok(RuleValues {
        frequency,
        interval,
        count,
        until,
        week_start: week_start as i32,
        bysecond: list("BYSECOND", 0, 59)?,
        byminute: list("BYMINUTE", 0, 59)?,
        byhour: list("BYHOUR", 0, 23)?,
        byday: get(parts, "BYDAY")
            .map(|text| parse_byday(text))
            .transpose()?,
        bymonthday: list("BYMONTHDAY", -31, 31)?,
        byyearday: list("BYYEARDAY", -366, 366)?,
        byweekno: list("BYWEEKNO", -53, 53)?,
        bymonth: list("BYMONTH", 1, 12)?,
        bysetpos: list("BYSETPOS", -366, 366)?,
    })
}

fn check_combination(values: &RuleValues) -> Result<(), RecurrenceInputError> {
    if values.count.is_some() && values.until.is_some() {
        return Err(syntax("RRULE must not contain both COUNT and UNTIL."));
    }
    if values.bysecond.as_ref().is_some_and(|list| list.len() > 1) {
        return Err(density(
            "BYSECOND must contain one value; occurrences must be at least 60 seconds apart.",
        ));
    }
    let any_by = values.bysecond.is_some()
        || values.byminute.is_some()
        || values.byhour.is_some()
        || values.byday.is_some()
        || values.bymonthday.is_some()
        || values.byyearday.is_some()
        || values.byweekno.is_some()
        || values.bymonth.is_some()
        || values.bysetpos.is_some();
    if matches!(values.frequency, Frequency::Minutely | Frequency::Hourly) && any_by {
        return Err(syntax(format!(
            "FREQ={} does not support BY rule parts; use FREQ=DAILY or FREQ=WEEKLY with BYHOUR and BYMINUTE.",
            values.frequency.uppercase()
        )));
    }
    if values.byweekno.is_some() && values.frequency != Frequency::Yearly {
        return Err(syntax("BYWEEKNO requires FREQ=YEARLY."));
    }
    if values.byyearday.is_some() && values.frequency != Frequency::Yearly {
        return Err(syntax("BYYEARDAY requires FREQ=YEARLY."));
    }
    if values.bymonthday.is_some()
        && !matches!(values.frequency, Frequency::Monthly | Frequency::Yearly)
    {
        return Err(syntax("BYMONTHDAY requires FREQ=MONTHLY or FREQ=YEARLY."));
    }
    let ordinals = values
        .byday
        .as_ref()
        .is_some_and(|days| days.iter().any(|day| day.ordinal.is_some()));
    if ordinals && !matches!(values.frequency, Frequency::Monthly | Frequency::Yearly) {
        return Err(syntax(
            "BYDAY ordinals require FREQ=MONTHLY or FREQ=YEARLY.",
        ));
    }
    if ordinals && values.byweekno.is_some() {
        return Err(syntax("BYDAY ordinals cannot be combined with BYWEEKNO."));
    }
    let other_by = values.bysecond.is_some()
        || values.byminute.is_some()
        || values.byhour.is_some()
        || values.byday.is_some()
        || values.bymonthday.is_some()
        || values.byyearday.is_some()
        || values.byweekno.is_some()
        || values.bymonth.is_some();
    if values.bysetpos.is_some() && !other_by {
        return Err(syntax("BYSETPOS requires another BY rule part."));
    }
    if values
        .bysetpos
        .as_ref()
        .is_some_and(|list| list.len() > MAX_SET_POSITIONS)
    {
        return Err(syntax("BYSETPOS must contain at most 31 values."));
    }
    Ok(())
}

fn byday_density(days: Option<&Vec<ByDay>>, per_weekday: i64) -> i64 {
    let Some(days) = days else {
        return i64::MAX / 4;
    };
    let ordinals = days.iter().filter(|day| day.ordinal.is_some()).count() as i64;
    ordinals + per_weekday * (days.len() as i64 - ordinals)
}

/// Apply the DTSTART-derived defaults the TypeScript implementation makes
/// explicit before measuring one period's enumeration cost.
fn density_values(values: &RuleValues, start_wall: i64) -> RuleValues {
    let mut effective = values.clone();
    if matches!(effective.frequency, Frequency::Minutely | Frequency::Hourly) {
        return effective;
    }
    let start = local_from_wall(start_wall);
    if effective.byhour.is_none() {
        effective.byhour = Some(vec![i32::from(start.hour)]);
    }
    if effective.byminute.is_none() {
        effective.byminute = Some(vec![i32::from(start.minute)]);
    }
    if effective.bysecond.is_none() {
        effective.bysecond = Some(vec![i32::from(start.second)]);
    }
    if effective.byday.is_some()
        || effective.bymonthday.is_some()
        || effective.byyearday.is_some()
        || effective.byweekno.is_some()
    {
        return effective;
    }
    if effective.frequency == Frequency::Weekly {
        effective.byday = Some(vec![ByDay {
            ordinal: None,
            weekday: i32::from(start.date.iso_weekday()) - 1,
        }]);
    }
    if matches!(effective.frequency, Frequency::Monthly | Frequency::Yearly) {
        effective.bymonthday = Some(vec![i32::from(start.date.day)]);
    }
    if effective.frequency == Frequency::Yearly && effective.bymonth.is_none() {
        effective.bymonth = Some(vec![i32::from(start.date.month)]);
    }
    effective
}

fn period_day_bound(values: &RuleValues) -> i64 {
    let infinite = i64::MAX / 4;
    let size = |list: Option<&Vec<i32>>| list.map_or(infinite, |values| values.len() as i64);
    match values.frequency {
        Frequency::Minutely | Frequency::Hourly | Frequency::Daily => 1,
        Frequency::Weekly => 7.min(byday_density(values.byday.as_ref(), 1)),
        Frequency::Monthly => 31
            .min(size(values.bymonthday.as_ref()))
            .min(byday_density(values.byday.as_ref(), 5)),
        Frequency::Yearly => {
            let byday = byday_density(values.byday.as_ref(), 53);
            match &values.bymonth {
                None => 366
                    .min(size(values.byyearday.as_ref()))
                    .min(12_i64.saturating_mul(size(values.bymonthday.as_ref())))
                    .min(9_i64.saturating_mul(size(values.byweekno.as_ref())))
                    .min(byday),
                Some(months) => {
                    let month_count = months.len() as i64;
                    31_i64
                        .saturating_mul(month_count)
                        .min(size(values.byyearday.as_ref()))
                        .min(month_count.saturating_mul(size(values.bymonthday.as_ref())))
                        .min(9_i64.saturating_mul(size(values.byweekno.as_ref())))
                        .min(month_count.saturating_mul(byday_density(values.byday.as_ref(), 5)))
                }
            }
        }
    }
}

fn density_check(values: &RuleValues, start_wall: i64) -> Result<i64, RecurrenceInputError> {
    let effective = density_values(values, start_wall);
    let times = effective.bysecond.as_ref().map_or(1, Vec::len) as i64
        * effective.byminute.as_ref().map_or(1, Vec::len) as i64
        * effective.byhour.as_ref().map_or(1, Vec::len) as i64;
    let candidates = period_day_bound(&effective).saturating_mul(times);
    if candidates > MAX_PERIOD_CANDIDATES {
        return Err(density(format!(
            "One FREQ period of this RRULE can contain up to {candidates} occurrences; the limit is {MAX_PERIOD_CANDIDATES}."
        )));
    }
    if let Some(positions) = &effective.bysetpos {
        if positions
            .iter()
            .any(|position| i64::from(position.abs()) > candidates)
        {
            return Err(syntax(format!(
                "BYSETPOS values must be from 1 to {candidates} or from -{candidates} to -1; one FREQ period of this RRULE contains at most {candidates} occurrences."
            )));
        }
    }
    Ok(candidates)
}

fn local_from_wall(wall: i64) -> DateTime {
    DateTime::from_wall_epoch_ms(wall).expect("validated RRULE wall time")
}

fn resolve_wall(wall: i64, zone: &str) -> Option<i64> {
    tz::resolve_local(local_from_wall(wall), zone)
}

fn times_for_day(values: &RuleValues, start: DateTime, day: Date) -> Vec<i64> {
    let hours: Vec<i32> = values
        .byhour
        .clone()
        .unwrap_or_else(|| vec![i32::from(start.hour)]);
    let minutes: Vec<i32> = values
        .byminute
        .clone()
        .unwrap_or_else(|| vec![i32::from(start.minute)]);
    let seconds: Vec<i32> = values
        .bysecond
        .clone()
        .unwrap_or_else(|| vec![i32::from(start.second)]);
    let mut out = Vec::new();
    for hour in hours {
        for minute in &minutes {
            for second in &seconds {
                out.push(
                    DateTime {
                        date: day,
                        hour: hour as u8,
                        minute: *minute as u8,
                        second: *second as u8,
                        millisecond: 0,
                    }
                    .wall_epoch_ms(),
                );
            }
        }
    }
    out.sort_unstable();
    out
}

fn month_days(year: i32, month: u8) -> Vec<Date> {
    (1..=crate::units::u078b::calendar::days_in_month(year, month))
        .filter_map(|day| Date::new(year, month, day))
        .collect()
}

fn select_byday_in_dates(
    dates: Vec<Date>,
    selectors: &[ByDay],
    ordinal_scope_len: usize,
) -> Vec<Date> {
    let has_ordinal = selectors.iter().any(|selector| selector.ordinal.is_some());
    let unordinal_weekdays: Vec<i32> = selectors
        .iter()
        .filter(|selector| selector.ordinal.is_none())
        .map(|selector| selector.weekday)
        .collect();
    if !has_ordinal {
        let mut selected: Vec<Date> = dates
            .into_iter()
            .filter(|date| unordinal_weekdays.contains(&(i32::from(date.iso_weekday()) - 1)))
            .collect();
        selected.sort_unstable();
        selected.dedup();
        return selected;
    }

    let mut selected = Vec::new();
    for selector in selectors {
        let Some(ordinal) = selector.ordinal else {
            continue;
        };
        let matching: Vec<Date> = dates
            .iter()
            .copied()
            .filter(|date| i32::from(date.iso_weekday()) - 1 == selector.weekday)
            .collect();
        let index = if ordinal > 0 {
            ordinal as usize - 1
        } else {
            matching
                .len()
                .checked_sub((-ordinal) as usize)
                .unwrap_or(usize::MAX)
        };
        if let Some(date) = matching.get(index) {
            selected.push(*date);
        }
    }
    // The recurrence library treats unordinal entries in a mixed MONTHLY or
    // YEARLY list as a filter over the ordinal expansion, not as another union.
    if !unordinal_weekdays.is_empty() {
        selected.retain(|date| unordinal_weekdays.contains(&(i32::from(date.iso_weekday()) - 1)));
    }
    selected.sort_unstable();
    selected.dedup();
    let _ = ordinal_scope_len;
    selected
}

fn monthday_matches(day: Date, values: &[i32]) -> bool {
    let month_len = crate::units::u078b::calendar::days_in_month(day.year, day.month) as i32;
    values.iter().any(|value| {
        if *value > 0 {
            i32::from(day.day) == *value
        } else {
            i32::from(day.day) == month_len + *value + 1
        }
    })
}

fn yearday_matches(day: Date, values: &[i32]) -> bool {
    let ordinal = (day.days() - Date::new(day.year, 1, 1).expect("valid year").days() + 1) as i32;
    let year_len = if crate::units::u078b::calendar::leap_year(day.year) {
        366
    } else {
        365
    };
    values.iter().any(|value| {
        if *value > 0 {
            ordinal == *value
        } else {
            ordinal == year_len + *value + 1
        }
    })
}

fn week_start_day(day: Date, week_start: i32) -> i64 {
    let weekday = i32::from(day.iso_weekday()) - 1;
    day.days() - i64::from((weekday - week_start).rem_euclid(7))
}

fn week_number_with_start(day: Date, week_start: i32) -> (i32, i32) {
    // RFC 5545 week numbers use the WKST-oriented week that contains January 4.
    let jan4 = Date::new(day.year, 1, 4).expect("January 4 exists");
    let week_one = week_start_day(jan4, week_start);
    let current = week_start_day(day, week_start);
    let week = ((current - week_one) / 7 + 1) as i32;
    (day.year, week)
}

fn weeks_in_year(year: i32, week_start: i32) -> i32 {
    let jan4 = Date::new(year, 1, 4).expect("January 4 exists");
    let week_one = week_start_day(jan4, week_start);
    let next_jan4 = Date::new(year + 1, 1, 4).expect("January 4 exists");
    let next_week_one = week_start_day(next_jan4, week_start);
    ((next_week_one - week_one) / 7) as i32
}

fn weekno_matches(day: Date, values: &[i32], week_start: i32) -> bool {
    let (year, raw_week) = week_number_with_start(day, week_start);
    let current_year_weeks = weeks_in_year(year, week_start);
    let (week_year, week) = if raw_week < 1 {
        let previous = year - 1;
        (previous, weeks_in_year(previous, week_start) + raw_week)
    } else if raw_week > current_year_weeks {
        (year + 1, raw_week - current_year_weeks)
    } else {
        (year, raw_week)
    };
    let year_len_weeks = weeks_in_year(week_year, week_start);
    values.iter().any(|value| {
        if *value > 0 {
            week == *value
        } else {
            week == year_len_weeks + *value + 1
        }
    })
}

fn apply_set_positions(mut candidates: Vec<i64>, positions: Option<&Vec<i32>>) -> Vec<i64> {
    candidates.sort_unstable();
    candidates.dedup();
    let Some(positions) = positions else {
        return candidates;
    };
    let mut selected = Vec::new();
    for position in positions {
        let index = if *position > 0 {
            *position as usize - 1
        } else {
            candidates
                .len()
                .checked_sub((-*position) as usize)
                .unwrap_or(usize::MAX)
        };
        if let Some(value) = candidates.get(index) {
            selected.push(*value);
        }
    }
    selected.sort_unstable();
    selected.dedup();
    selected
}

fn period_candidates(prepared: &PreparedRRule, period_index: i64) -> Vec<i64> {
    let values = &prepared.values;
    let start = local_from_wall(prepared.start_wall);
    let interval = values.interval;
    let mut dates: Vec<Date> = Vec::new();
    match values.frequency {
        Frequency::Minutely => {
            let Some(step) = period_index
                .checked_mul(interval)
                .and_then(|value| value.checked_mul(60_000))
            else {
                return Vec::new();
            };
            let Some(wall) = prepared.start_wall.checked_add(step) else {
                return Vec::new();
            };
            return if wall <= LAST_RRULE_WALL_MS {
                vec![wall]
            } else {
                Vec::new()
            };
        }
        Frequency::Hourly => {
            let Some(step) = period_index
                .checked_mul(interval)
                .and_then(|value| value.checked_mul(3_600_000))
            else {
                return Vec::new();
            };
            let Some(wall) = prepared.start_wall.checked_add(step) else {
                return Vec::new();
            };
            return if wall <= LAST_RRULE_WALL_MS {
                vec![wall]
            } else {
                Vec::new()
            };
        }
        Frequency::Daily => {
            let Some(offset) = period_index.checked_mul(interval) else {
                return Vec::new();
            };
            let day = start.date.days().saturating_add(offset);
            if day > MAX_RRULE_DAY {
                return Vec::new();
            }
            let date = Date::from_days(day);
            if values.byday.as_ref().is_none_or(|selectors| {
                selectors.iter().any(|selector| {
                    selector.ordinal.is_none()
                        && i32::from(date.iso_weekday()) - 1 == selector.weekday
                })
            }) {
                dates.push(date);
            }
        }
        Frequency::Weekly => {
            let weekday = i32::from(start.date.iso_weekday()) - 1;
            let week_start_delta = (weekday - values.week_start).rem_euclid(7);
            let first_week = start.date.add_days(-i64::from(week_start_delta));
            let Some(offset) = period_index
                .checked_mul(interval)
                .and_then(|value| value.checked_mul(7))
            else {
                return Vec::new();
            };
            let week_day = first_week.days().saturating_add(offset);
            if week_day > MAX_RRULE_DAY {
                return Vec::new();
            }
            let week = Date::from_days(week_day);
            let selectors = values.byday.clone().unwrap_or_else(|| {
                vec![ByDay {
                    ordinal: None,
                    weekday,
                }]
            });
            for selector in selectors {
                if selector.ordinal.is_none() {
                    dates.push(week.add_days(i64::from(
                        (selector.weekday - values.week_start).rem_euclid(7),
                    )));
                }
            }
        }
        Frequency::Monthly => {
            let absolute = i128::from(start.date.year) * 12
                + i128::from(start.date.month - 1)
                + i128::from(period_index) * i128::from(interval);
            if absolute.div_euclid(12) > 9_999 {
                return Vec::new();
            }
            let year = absolute.div_euclid(12) as i32;
            let month = absolute.rem_euclid(12) as u8 + 1;
            let days = month_days(year, month);
            let mut selected = days.clone();
            if let Some(monthdays) = &values.bymonthday {
                selected.retain(|day| monthday_matches(*day, monthdays));
            }
            if let Some(byday) = &values.byday {
                if byday.iter().any(|day| day.ordinal.is_some()) {
                    let ordinal_dates = select_byday_in_dates(days.clone(), byday, 31);
                    selected.retain(|day| ordinal_dates.contains(day));
                } else {
                    selected.retain(|day| {
                        byday
                            .iter()
                            .any(|selector| i32::from(day.iso_weekday()) - 1 == selector.weekday)
                    });
                }
            }
            dates.extend(selected);
        }
        Frequency::Yearly => {
            let year = start.date.year.saturating_add(
                period_index
                    .saturating_mul(interval)
                    .min(i64::from(i32::MAX)) as i32,
            );
            if year > 9999 {
                return Vec::new();
            }
            let months: Vec<i32> = values.bymonth.clone().unwrap_or_else(|| (1..=12).collect());
            let mut all_days = Vec::new();
            for month in months {
                if (1..=12).contains(&month) {
                    all_days.extend(month_days(year, month as u8));
                }
            }
            if let Some(yeardays) = &values.byyearday {
                all_days.retain(|day| yearday_matches(*day, yeardays));
            }
            if let Some(weeknos) = &values.byweekno {
                all_days.retain(|day| weekno_matches(*day, weeknos, values.week_start));
            }
            if let Some(monthdays) = &values.bymonthday {
                all_days.retain(|day| monthday_matches(*day, monthdays));
            }
            if let Some(byday) = &values.byday {
                if byday.iter().all(|day| day.ordinal.is_none()) {
                    all_days.retain(|day| {
                        byday
                            .iter()
                            .any(|selector| i32::from(day.iso_weekday()) - 1 == selector.weekday)
                    });
                } else if values.bymonth.is_some() {
                    // With explicit BYMONTH, the recurrence library expands an
                    // ordinal weekday inside each selected month rather than once
                    // across the whole year.
                    let mut ordinal_dates = Vec::new();
                    for month in values.bymonth.as_ref().expect("checked above") {
                        let month_days: Vec<Date> = all_days
                            .iter()
                            .copied()
                            .filter(|day| i32::from(day.month) == *month)
                            .collect();
                        ordinal_dates.extend(select_byday_in_dates(month_days, byday, 31));
                    }
                    ordinal_dates.sort_unstable();
                    ordinal_dates.dedup();
                    all_days = ordinal_dates;
                } else {
                    // Without BYMONTH, ordinal selectors select within the year.
                    let ordinal_dates = select_byday_in_dates(all_days.clone(), byday, 366);
                    all_days = ordinal_dates;
                }
            }
            if values.bymonthday.is_none()
                && values.byday.is_none()
                && values.byyearday.is_none()
                && values.byweekno.is_none()
            {
                all_days.retain(|day| monthday_matches(*day, &[i32::from(start.date.day)]));
            }
            dates.extend(all_days);
        }
    }
    if let Some(months) = &values.bymonth {
        dates.retain(|day| months.contains(&i32::from(day.month)));
    }
    let mut candidates = Vec::new();
    for date in dates {
        candidates.extend(times_for_day(values, start, date));
    }
    apply_set_positions(candidates, values.bysetpos.as_ref())
}

fn period_index_containing(prepared: &PreparedRRule, wall: i64) -> i64 {
    let values = &prepared.values;
    let start = local_from_wall(prepared.start_wall);
    let current = local_from_wall(wall);
    let interval = values.interval.max(1);
    match values.frequency {
        Frequency::Minutely => ((wall - prepared.start_wall) / 60_000).div_euclid(interval),
        Frequency::Hourly => ((wall - prepared.start_wall) / 3_600_000).div_euclid(interval),
        Frequency::Daily => (current.date.days() - start.date.days()).div_euclid(interval),
        Frequency::Weekly => {
            let week_start = |date: Date| {
                let weekday = i32::from(date.iso_weekday()) - 1;
                date.days() - i64::from((weekday - values.week_start).rem_euclid(7))
            };
            ((week_start(current.date) - week_start(start.date)) / 7).div_euclid(interval)
        }
        Frequency::Monthly => {
            let month = |date: Date| i64::from(date.year) * 12 + i64::from(date.month - 1);
            (month(current.date) - month(start.date)).div_euclid(interval)
        }
        Frequency::Yearly => i64::from(current.date.year - start.date.year).div_euclid(interval),
    }
}

fn wall_of_with_data(epoch: i64, zone_data: &tz::ZoneData) -> i64 {
    epoch + zone_data.offset_at(epoch)
}

fn occurrence_stream_window(prepared: &PreparedRRule, decision: i64) -> (Option<i64>, Option<i64>) {
    let mut latest = None;
    let mut next = None;
    let mut valid_count = 0_i64;
    let mut previous = None;
    let limit = prepared.values.until.unwrap_or(MAX_FOUR_DIGIT_YEAR_MS);
    let Some(zone_data) = tz::zone_data(&prepared.time_zone) else {
        return (None, None);
    };
    // Two full 400-year cycles are sufficient evidence of exhaustion for rules
    // whose sparse calendar constraints never produce a representable wall time.
    let max_periods = match prepared.values.frequency {
        Frequency::Minutely => 4_000_000,
        Frequency::Hourly => 100_000,
        Frequency::Daily => 200_000,
        Frequency::Weekly => 50_000,
        Frequency::Monthly => 120_000,
        Frequency::Yearly => 10_000,
    };
    let first_period = if prepared.values.count.is_some() {
        0
    } else {
        period_index_containing(prepared, wall_of_with_data(decision, &zone_data))
            .saturating_sub(1)
            .max(0)
    };
    for offset in 0..max_periods {
        let Some(period_index) = first_period.checked_add(offset) else {
            break;
        };
        let candidates = period_candidates(prepared, period_index);
        for wall in &candidates {
            if *wall < prepared.start_wall {
                continue;
            }
            let Some(instant) = zone_data.resolve_local(local_from_wall(*wall)) else {
                continue;
            };
            if Some(instant) == previous {
                continue;
            }
            previous = Some(instant);
            if instant > limit {
                continue;
            }
            if instant > decision {
                next = Some(instant);
                return (latest, next);
            }
            valid_count += 1;
            latest = Some(instant);
            if prepared
                .values
                .count
                .is_some_and(|count| valid_count >= count)
            {
                // Continue only far enough to know whether a successor exists; a
                // completed COUNT has no successor by definition.
                return (latest, None);
            }
        }
    }
    (latest, next)
}

fn latest_occurrence_backward(
    prepared: &PreparedRRule,
    decision: i64,
    zone_data: &tz::ZoneData,
) -> Option<i64> {
    let limit = prepared.values.until.unwrap_or(MAX_FOUR_DIGIT_YEAR_MS);
    let mut period_index =
        period_index_containing(prepared, wall_of_with_data(decision, zone_data)).saturating_add(1);
    let max_periods = match prepared.values.frequency {
        Frequency::Minutely => 4_000_i64,
        Frequency::Hourly => 10_000,
        Frequency::Daily => 200_000,
        Frequency::Weekly => 50_000,
        Frequency::Monthly => 120_000,
        Frequency::Yearly => 10_000,
    };
    for _ in 0..max_periods {
        let candidates = period_candidates(prepared, period_index);
        let mut best = None;
        for wall in candidates {
            if wall < prepared.start_wall {
                continue;
            }
            let Some(instant) = zone_data.resolve_local(local_from_wall(wall)) else {
                continue;
            };
            if instant <= decision && instant <= limit {
                best = Some(best.map_or(instant, |old: i64| old.max(instant)));
            }
        }
        if best.is_some() {
            return best;
        }
        if period_index == 0 {
            break;
        }
        period_index -= 1;
    }
    None
}

fn next_occurrence(prepared: &PreparedRRule, after: i64) -> Option<String> {
    let (_, next) = occurrence_stream_window(prepared, after);
    next.and_then(format_utc_instant)
}

/// Parsed two-line DTSTART/RRULE value with bounded occurrence arithmetic.
#[derive(Debug, Clone)]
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
    pub fn parse(expression: &str) -> RecurrenceResult<Self> {
        Self::parse_with_options(expression, false)
    }

    pub fn parse_with_options(
        expression: &str,
        reject_ineffective_set_positions: bool,
    ) -> RecurrenceResult<Self> {
        RecurrenceResult::parse((|| {
            let (start_line, rule_line) = recurrence_lines(expression)?;
            let (time_zone, start_wall) = parse_start(&start_line)?;
            if resolve_wall(start_wall, &time_zone).is_none() {
                return Err(syntax(
                    "DTSTART must be a real local date and time in its time zone.",
                ));
            }
            let ordered = rule_parts(&rule_line)?;
            let map: HashMap<String, String> = ordered.into_iter().collect();
            let values = rule_values(&map)?;
            check_combination(&values)?;
            let period_candidates_bound = density_check(&values, start_wall)?;
            if reject_ineffective_set_positions
                && values.bysetpos.is_some()
                && period_candidates_bound == 1
            {
                return Err(syntax(format!(
                    "BYSETPOS has no effect because one FREQ={} period of this RRULE contains at most 1 occurrence. BYSETPOS selects among the occurrences of one period; for example, FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1 selects the last weekday of each month.",
                    values.frequency.uppercase()
                )));
            }
            let values = density_values(&values, start_wall);
            Ok(Self {
                prepared: PreparedRRule {
                    normalized: format!("{start_line}\n{rule_line}"),
                    time_zone,
                    start_wall,
                    values,
                },
            })
        })())
    }

    /// First occurrence strictly after the explicit lower bound, or exhaustion.
    pub fn next(&self, after: f64) -> Result<Option<String>, String> {
        if !is_four_digit_year_instant(after) {
            return Err("RRULE lower bound must be a four-digit-year instant".into());
        }
        Ok(next_occurrence(&self.prepared, after as i64))
    }

    /// Latest due occurrence and first future occurrence, retaining the committed floor.
    pub fn resolve(
        &self,
        scheduled_at: &str,
        accepted_at: f64,
    ) -> Result<RecurrenceOccurrence, String> {
        let saved_target = recurrence_decision(scheduled_at, accepted_at)?;
        let accepted = accepted_at as i64;
        let zone_data = tz::zone_data(&self.prepared.time_zone);
        let latest = if self.prepared.values.count.is_some() {
            occurrence_stream_window(&self.prepared, accepted).0
        } else {
            zone_data
                .as_ref()
                .and_then(|data| latest_occurrence_backward(&self.prepared, accepted, data))
        };
        let (_, next) = occurrence_stream_window(&self.prepared, accepted);
        let occurrence_epoch = latest.unwrap_or(saved_target).max(saved_target);
        let occurrence_at = format_utc_instant(occurrence_epoch)
            .ok_or_else(|| "resolved RRULE occurrence is not representable".to_owned())?;
        let next_scheduled_at = next.and_then(format_utc_instant);
        Ok(RecurrenceOccurrence {
            occurrence_at,
            next_scheduled_at,
        })
    }
}
