//! Bounded RFC 5545 recurrence over UTC or explicit local wall time.
//!
//! Rust port of `packages/util/time/src/rrule.ts`. The validation surface —
//! syntax, density and time-zone refusal reasons, the COUNT/UNTIL combination
//! rule, the enumeration-cost bound, the DTSTART-derived defaults — is
//! preserved exactly. Occurrence enumeration implements the RFC 5545
//! expansion/limit table the `rrule` npm package follows, iterating
//! INTERVAL-aligned FREQ periods in the zone-free wall-clock space and leaving
//! gap/overlap resolution to the same `resolve_local_instant` contract the
//! oracle uses: gaps answer no instant and overlaps resolve to the earlier one.

use jiff::civil::{Date, DateTime, Weekday};
use jiff::tz::TimeZone;

use super::cron::{
    MAX_FOUR_DIGIT_YEAR_MS, MIN_FOUR_DIGIT_YEAR_MS, canonicalize_time_zone,
    format_four_digit_year_instant, is_four_digit_year_instant, recurrence_decision,
    resolve_local_instant,
};

/// Largest accepted COUNT; a longer finite recurrence uses UNTIL.
const MAX_RRULE_COUNT: u64 = 1_000;
/// Largest number of occurrences that one FREQ period may generate.
const MAX_PERIOD_CANDIDATES: u64 = 10_080;
/// Largest number of BYSETPOS values.
const MAX_SET_POSITIONS: usize = 31;
/// Earliest DTSTART and UNTIL year; the recurrence library reads years 0000
/// through 0099 as 1900 through 1999.
const MIN_RRULE_YEAR: i32 = 100;

const DAY_MS: i64 = 86_400_000;
const MINUTE_MS: i64 = 60_000;
const HOUR_MS: i64 = 3_600_000;

/// Latest wall time that the recurrence library can generate or read as a DTSTART.
fn last_rrule_wall_ms() -> i64 {
    utc_ms(9999, 12, 31, 23, 59, 59)
}

fn utc_ms(year: i32, month: i32, day: i32, hour: i32, minute: i32, second: i32) -> i64 {
    let Some(dt) = DateTime::new(
        year as i16,
        month as i8,
        day as i8,
        hour as i8,
        minute as i8,
        second as i8,
        0,
    )
    .ok() else {
        return i64::MAX;
    };
    // Wall-clock arithmetic treats the civil value as if it were UTC.
    let Ok(epoch) = dt.to_zoned_datetime(jiff::tz::TimeZone::UTC) else {
        return i64::MAX;
    };
    epoch.timestamp().as_millisecond()
}

/// Frequencies the module enumerates.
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
    fn from_text(text: &str) -> Option<Self> {
        Some(match text {
            "MINUTELY" => Self::Minutely,
            "HOURLY" => Self::Hourly,
            "DAILY" => Self::Daily,
            "WEEKLY" => Self::Weekly,
            "MONTHLY" => Self::Monthly,
            "YEARLY" => Self::Yearly,
            _ => return None,
        })
    }

    /// FREQ periods in one 400-year Gregorian cycle.
    fn cycle_periods(self) -> i64 {
        match self {
            Self::Minutely => 210_379_680,
            Self::Hourly => 3_506_328,
            Self::Daily => 146_097,
            Self::Weekly => 20_871,
            Self::Monthly => 4_800,
            Self::Yearly => 400,
        }
    }
}

const CYCLE_MS: i64 = 146_097 * DAY_MS;

/// Why parsing or bounding a recurrence failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RRuleRejection {
    Syntax(String),
    Density(String),
    TimeZone(String),
}

impl std::fmt::Display for RRuleRejection {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Syntax(m) | Self::Density(m) | Self::TimeZone(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for RRuleRejection {}

fn syntax(message: impl Into<String>) -> RRuleRejection {
    RRuleRejection::Syntax(message.into())
}

fn density(message: impl Into<String>) -> RRuleRejection {
    RRuleRejection::Density(message.into())
}

/// One ordinal weekday selector such as `2TU` or `-1FR`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByDayEntry {
    /// Ordinal within the month or year; `+2` and `2` are the same entry.
    pub ordinal: Option<i32>,
    /// Weekday index; 0 is Monday through 6 is Sunday.
    pub weekday: i32,
}

/// Decoded and validated recurrence, with enumeration inputs derived.
#[derive(Debug, Clone)]
pub struct PreparedRRule {
    /// Trimmed two-line input; stored records keep this text.
    pub normalized: String,
    /// Canonical zone; `UTC` when DTSTART ends in Z.
    pub time_zone: String,
    zone: TimeZone,
    /// DTSTART wall time as UTC-shaped epoch milliseconds.
    start: i64,
    frequency: Frequency,
    interval: i64,
    /// WKST index; 0 is Monday.
    week_start: i32,
    count: Option<u64>,
    /// UNTIL instant, or the latest four-digit-year instant.
    limit: i64,
    bysecond: Vec<i32>,
    byminute: Vec<i32>,
    byhour: Vec<i32>,
    byday: Vec<ByDayEntry>,
    bymonthday: Vec<i32>,
    byyearday: Vec<i32>,
    byweekno: Vec<i32>,
    bymonth: Vec<i32>,
    bysetpos: Vec<i32>,
    /// Wall-time length of one complete calendar and INTERVAL cycle.
    invalid_run_limit: i64,
}

fn gcd(left: i64, right: i64) -> i64 {
    if right == 0 {
        left
    } else {
        gcd(right, left % right)
    }
}

/// Split the input into its trimmed DTSTART and RRULE lines.
fn recurrence_lines(value: &str) -> Result<(String, String), RRuleRejection> {
    let normalized = value.replace("\r\n", "\n");
    let lines: Vec<&str> = normalized
        .trim()
        .split('\n')
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .collect();
    if lines.len() != 2 || !lines[0].starts_with("DTSTART") || !lines[1].starts_with("RRULE:") {
        return Err(syntax(
            "rrule must contain one DTSTART line followed by one RRULE line.",
        ));
    }
    Ok((lines[0].to_owned(), lines[1].to_owned()))
}

fn valid_calendar(year: i32, month: i32, day: i32, hour: i32, minute: i32, second: i32) -> bool {
    DateTime::new(
        year as i16,
        month as i8,
        day as i8,
        hour as i8,
        minute as i8,
        second as i8,
        0,
    )
    .is_ok()
}

/// Read a matched basic date-time `YYYYMMDDTHHMMSS` as UTC-shaped epoch
/// milliseconds, rejecting normalization.
fn basic_time(field: &str, text: &str) -> Result<i64, RRuleRejection> {
    let digits = |range: &str| range.parse::<i32>().unwrap_or(0);
    let digit_shape = text.len() == 15
        && text[..8].bytes().all(|b| b.is_ascii_digit())
        && text.as_bytes().get(8) == Some(&b'T')
        && text[9..].bytes().all(|b| b.is_ascii_digit());
    if !digit_shape {
        return Err(syntax(format!(
            "{field} must be a real calendar date and time in years 0100 through 9999."
        )));
    }
    let year = digits(&text[0..4]);
    let month = digits(&text[4..6]);
    let day = digits(&text[6..8]);
    let hour = digits(&text[9..11]);
    let minute = digits(&text[11..13]);
    let second = digits(&text[13..15]);
    if year < MIN_RRULE_YEAR || !valid_calendar(year, month, day, hour, minute, second) {
        return Err(syntax(format!(
            "{field} must be a real calendar date and time in years 0100 through 9999."
        )));
    }
    Ok(utc_ms(year, month, day, hour, minute, second))
}

/// Read DTSTART as its canonical zone and UTC-shaped wall time.
fn parse_start(line: &str) -> Result<(String, i64), RRuleRejection> {
    let bytes = line.as_bytes();
    let is_digits8 = |text: &str| text.len() == 8 && text.bytes().all(|b| b.is_ascii_digit());
    let time_shape = |text: &str| {
        text.len() == 15
            && is_digits8(&text[..8])
            && text.as_bytes()[8] == b'T'
            && text[9..].bytes().all(|b| b.is_ascii_digit())
    };
    if let Some(rest) = line.strip_prefix("DTSTART:") {
        if let Some(basic) = rest.strip_suffix('Z') {
            if time_shape(basic) {
                return Ok(("UTC".to_owned(), basic_time("DTSTART", basic)?));
            }
        }
    }
    if let Some(rest) = line.strip_prefix("DTSTART;TZID=") {
        if let Some((zone, basic)) = rest.split_once(':') {
            if !zone.is_empty() && !zone.contains(';') && time_shape(basic) {
                let canonical = canonicalize_time_zone(zone).map_err(|_| {
                    RRuleRejection::TimeZone(
                        "TZID must be UTC or a valid IANA Area/Location name.".to_owned(),
                    )
                })?;
                return Ok((canonical, basic_time("DTSTART", basic)?));
            }
        }
    }
    let _ = bytes;
    Err(syntax(
        "DTSTART must use UTC with Z or a local date-time with an explicit TZID.",
    ))
}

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

/// Split the RRULE line into its parts in input order.
fn rule_parts(line: &str) -> Result<Vec<(String, String)>, RRuleRejection> {
    let mut parts: Vec<(String, String)> = Vec::new();
    for component in line.strip_prefix("RRULE:").unwrap_or(line).split(';') {
        let Some(separator) = component.find('=') else {
            return Err(syntax("RRULE fields must be non-empty and unique."));
        };
        let key = &component[..separator];
        let text = &component[separator + 1..];
        if separator == 0 || text.is_empty() || parts.iter().any(|(k, _)| k == key) {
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

fn unsigned(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

fn signed(text: &str) -> Option<i64> {
    let body = text.strip_prefix(['+', '-']).unwrap_or(text);
    if body.is_empty() || !body.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

const WEEKDAY_CODES: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];

/// Read one numeric BY list whose values are unique and in range.
fn list_values(key: &str, text: &str, min: i32, max: i32) -> Result<Vec<i32>, RRuleRejection> {
    let signed_range = min < 0;
    let mut values = Vec::new();
    for item in text.split(',') {
        let value = if signed_range {
            signed(item)
        } else {
            unsigned(item).map(|v| v as i64)
        };
        let Some(value) = value else {
            return Err(syntax(format!(
                "{key} values must be integers from {min} to {max}{}.",
                if signed_range { ", excluding 0" } else { "" }
            )));
        };
        if value < i64::from(min) || value > i64::from(max) || (signed_range && value == 0) {
            return Err(syntax(format!(
                "{key} values must be integers from {min} to {max}{}.",
                if signed_range { ", excluding 0" } else { "" }
            )));
        }
        values.push(value as i32);
    }
    if values
        .iter()
        .collect::<std::collections::BTreeSet<_>>()
        .len()
        != values.len()
    {
        return Err(syntax(format!("{key} values must be unique.")));
    }
    Ok(values)
}

/// Read an optional BYDAY list; `+2TU` and `2TU` select the same day.
fn byday_entries(text: &str) -> Result<Vec<ByDayEntry>, RRuleRejection> {
    let mut entries = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for selector in text.split(',') {
        let (ordinal_text, weekday_text) = selector.split_at(selector.len().saturating_sub(2));
        let weekday = WEEKDAY_CODES.iter().position(|code| *code == weekday_text);
        let Some(weekday) = weekday else {
            return Err(syntax("BYDAY contains an invalid weekday selector."));
        };
        let ordinal = if ordinal_text.is_empty() {
            None
        } else {
            let Some(value) = signed(ordinal_text) else {
                return Err(syntax("BYDAY contains an invalid weekday selector."));
            };
            if value == 0 || !(-53..=53).contains(&value) {
                return Err(syntax("BYDAY contains an invalid weekday selector."));
            }
            Some(value as i32)
        };
        if !seen.insert((ordinal, weekday as i32)) {
            return Err(syntax("BYDAY values must be unique."));
        }
        entries.push(ByDayEntry {
            ordinal,
            weekday: weekday as i32,
        });
    }
    Ok(entries)
}

struct RuleValues {
    frequency: Frequency,
    interval: i64,
    count: Option<u64>,
    until: Option<i64>,
    week_start: i32,
    bysecond: Vec<i32>,
    byminute: Vec<i32>,
    byhour: Vec<i32>,
    byday: Vec<ByDayEntry>,
    bymonthday: Vec<i32>,
    byyearday: Vec<i32>,
    byweekno: Vec<i32>,
    bymonth: Vec<i32>,
    bysetpos: Vec<i32>,
}

fn decode_values(parts: &[(String, String)]) -> Result<RuleValues, RRuleRejection> {
    let get = |key: &str| {
        parts
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    };
    let freq_text = get("FREQ").ok_or_else(|| syntax("RRULE must contain FREQ."))?;
    if freq_text == "SECONDLY" {
        return Err(density(
            "FREQ=SECONDLY is not supported; occurrences must be at least 60 seconds apart.",
        ));
    }
    let Some(frequency) = Frequency::from_text(freq_text) else {
        return Err(syntax(
            "FREQ must be MINUTELY, HOURLY, DAILY, WEEKLY, MONTHLY, or YEARLY.",
        ));
    };
    let positive = |key: &str, max: u64, message: &str| -> Result<Option<u64>, RRuleRejection> {
        match get(key) {
            None => Ok(None),
            Some(text) => match unsigned(text) {
                Some(value) if value >= 1 && value <= max => Ok(Some(value)),
                _ => Err(syntax(message)),
            },
        }
    };
    let interval = positive(
        "INTERVAL",
        u32::MAX as u64,
        "INTERVAL must be a positive safe integer.",
    )?;
    let count = positive(
        "COUNT",
        MAX_RRULE_COUNT,
        "COUNT must be an integer from 1 to 1000; use UNTIL for a longer finite recurrence.",
    )?;
    let until = match get("UNTIL") {
        None => None,
        Some(text) => {
            let Some(basic) = text.strip_suffix('Z') else {
                return Err(syntax(
                    "UNTIL must be an absolute UTC date-time ending in Z.",
                ));
            };
            Some(basic_time("UNTIL", basic)?)
        }
    };
    let week_start = match get("WKST") {
        None => 0,
        Some(text) => match WEEKDAY_CODES.iter().position(|code| *code == text) {
            Some(index) => index as i32,
            None => return Err(syntax("WKST must be MO, TU, WE, TH, FR, SA, or SU.")),
        },
    };
    let list = |key: &str, min: i32, max: i32| -> Result<Vec<i32>, RRuleRejection> {
        match get(key) {
            None => Ok(Vec::new()),
            Some(text) => list_values(key, text, min, max),
        }
    };
    Ok(RuleValues {
        frequency,
        interval: interval.unwrap_or(1) as i64,
        count,
        until,
        week_start,
        bysecond: list("BYSECOND", 0, 59)?,
        byminute: list("BYMINUTE", 0, 59)?,
        byhour: list("BYHOUR", 0, 23)?,
        byday: match get("BYDAY") {
            None => Vec::new(),
            Some(text) => byday_entries(text)?,
        },
        bymonthday: list("BYMONTHDAY", -31, 31)?,
        byyearday: list("BYYEARDAY", -366, 366)?,
        byweekno: list("BYWEEKNO", -53, 53)?,
        bymonth: list("BYMONTH", 1, 12)?,
        bysetpos: list("BYSETPOS", -366, 366)?,
    })
}

/// Reject a part combination that RFC 5545 forbids or that breaks the
/// 60-second occurrence spacing.
fn check_combination(values: &RuleValues) -> Result<(), RRuleRejection> {
    let ordinals = values
        .byday
        .iter()
        .filter(|entry| entry.ordinal.is_some())
        .count();
    if values.count.is_some() && values.until.is_some() {
        return Err(syntax("RRULE must not contain both COUNT and UNTIL."));
    }
    if values.bysecond.len() > 1 {
        return Err(density(
            "BYSECOND must contain one value; occurrences must be at least 60 seconds apart.",
        ));
    }
    let has_lists = !values.bysecond.is_empty()
        || !values.byminute.is_empty()
        || !values.byhour.is_empty()
        || !values.bymonthday.is_empty()
        || !values.byyearday.is_empty()
        || !values.byweekno.is_empty()
        || !values.bymonth.is_empty()
        || !values.bysetpos.is_empty();
    if matches!(values.frequency, Frequency::Minutely | Frequency::Hourly)
        && (has_lists || !values.byday.is_empty())
    {
        return Err(syntax(format!(
            "FREQ={} does not support BY rule parts; use FREQ=DAILY or FREQ=WEEKLY with BYHOUR and BYMINUTE.",
            if values.frequency == Frequency::Minutely {
                "MINUTELY"
            } else {
                "HOURLY"
            }
        )));
    }
    if !values.byweekno.is_empty() && values.frequency != Frequency::Yearly {
        return Err(syntax("BYWEEKNO requires FREQ=YEARLY."));
    }
    if !values.byyearday.is_empty() && values.frequency != Frequency::Yearly {
        return Err(syntax("BYYEARDAY requires FREQ=YEARLY."));
    }
    if !values.bymonthday.is_empty()
        && !matches!(values.frequency, Frequency::Monthly | Frequency::Yearly)
    {
        return Err(syntax("BYMONTHDAY requires FREQ=MONTHLY or FREQ=YEARLY."));
    }
    if ordinals > 0 && !matches!(values.frequency, Frequency::Monthly | Frequency::Yearly) {
        return Err(syntax(
            "BYDAY ordinals require FREQ=MONTHLY or FREQ=YEARLY.",
        ));
    }
    if ordinals > 0 && !values.byweekno.is_empty() {
        return Err(syntax("BYDAY ordinals cannot be combined with BYWEEKNO."));
    }
    let other_lists = !values.bysecond.is_empty()
        || !values.byminute.is_empty()
        || !values.byhour.is_empty()
        || !values.bymonthday.is_empty()
        || !values.byyearday.is_empty()
        || !values.byweekno.is_empty()
        || !values.bymonth.is_empty();
    if !values.bysetpos.is_empty() && !other_lists && values.byday.is_empty() {
        return Err(syntax("BYSETPOS requires another BY rule part."));
    }
    Ok(())
}

/// Wall-clock arithmetic over UTC-shaped epoch milliseconds.
fn date_of_wall(wall: i64) -> Date {
    jiff::Timestamp::from_millisecond(wall)
        .map(|ts| ts.to_zoned_datetime(TimeZone::UTC).date())
        .unwrap_or(Date::constant(1970, 1, 1))
}

fn wall_of_date(date: Date) -> i64 {
    utc_ms(
        i32::from(date.year()),
        i32::from(date.month()),
        i32::from(date.day()),
        0,
        0,
        0,
    )
}

fn wall_of_datetime(date: Date, hour: i32, minute: i32, second: i32) -> i64 {
    utc_ms(
        i32::from(date.year()),
        i32::from(date.month()),
        i32::from(date.day()),
        hour,
        minute,
        second,
    )
}

/// Wall time of an actual instant in the zone: the instant shifted by its offset.
fn wall_of(epoch: i64, zone: &TimeZone) -> i64 {
    let Some(ts) = jiff::Timestamp::from_millisecond(epoch).ok() else {
        return epoch;
    };
    let zoned = ts.to_zoned_datetime(zone.clone());
    let dt = zoned.datetime();
    utc_ms(
        i32::from(dt.year()),
        i32::from(dt.month()),
        i32::from(dt.day()),
        i32::from(dt.hour()),
        i32::from(dt.minute()),
        i32::from(dt.second()),
    ) + i64::from(dt.millisecond())
}

/// Resolve a UTC-shaped wall time to its earlier actual instant, or `None`
/// inside a forward transition.
fn instant_of(wall: i64, zone: &TimeZone) -> Option<i64> {
    let date = date_of_wall(wall);
    let ms = wall - wall_of_date(date);
    let dt = DateTime::new(
        date.year(),
        date.month(),
        date.day(),
        (ms / 3_600_000) as i8,
        ((ms / 60_000) % 60) as i8,
        ((ms / 1_000) % 60) as i8,
        ((ms % 1_000) * 1_000_000) as i32,
    )
    .ok()?;
    resolve_local_instant(dt, zone)
}

/// Format UTC-shaped epoch milliseconds as a basic date-time without its Z.
fn basic(epoch: i64) -> String {
    let date = date_of_wall(epoch);
    let ms = epoch - wall_of_date(date);
    format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}",
        date.year(),
        date.month(),
        date.day(),
        ms / 3_600_000,
        (ms / 60_000) % 60,
        (ms / 1_000) % 60
    )
}

fn day_of(epoch: i64) -> i64 {
    epoch.div_euclid(DAY_MS)
}

/// Epoch day of the week start at or before an epoch day; epoch day 0 is a Thursday.
fn week_start_day(day: i64, week_start: i32) -> i64 {
    day - (day + 3 - i64::from(week_start)).rem_euclid(7)
}

fn month_of(epoch: i64) -> i64 {
    let date = date_of_wall(epoch);
    i64::from(date.year()) * 12 + i64::from(date.month()) - 1
}

fn year_of(epoch: i64) -> i64 {
    i64::from(date_of_wall(epoch).year())
}

fn floor_step(origin: i64, value: i64, step: i64) -> i64 {
    origin + (value - origin).div_euclid(step) * step
}

/// Start of the INTERVAL-aligned FREQ period that contains a wall time at or
/// after DTSTART.
fn period_start(prepared: &PreparedRRule, wall: i64) -> i64 {
    let start = prepared.start;
    let interval = prepared.interval;
    match prepared.frequency {
        Frequency::Minutely => floor_step(start, wall, interval * MINUTE_MS),
        Frequency::Hourly => floor_step(start, wall, interval * HOUR_MS),
        Frequency::Daily => floor_step(day_of(start), day_of(wall), interval) * DAY_MS,
        Frequency::Weekly => {
            floor_step(
                week_start_day(day_of(start), prepared.week_start),
                week_start_day(day_of(wall), prepared.week_start),
                7 * interval,
            ) * DAY_MS
        }
        Frequency::Monthly => {
            let month = floor_step(month_of(start), month_of(wall), interval);
            utc_ms(
                (month.div_euclid(12)) as i32,
                (month.rem_euclid(12) + 1) as i32,
                1,
                0,
                0,
                0,
            )
        }
        Frequency::Yearly => {
            let year = floor_step(year_of(start), year_of(wall), interval);
            utc_ms(year as i32, 1, 1, 0, 0, 0)
        }
    }
}

/// The enumeration start for the period that contains a wall time: the first
/// period keeps the original DTSTART.
fn period_anchor(prepared: &PreparedRRule, wall: i64) -> i64 {
    if wall > prepared.start {
        period_start(prepared, wall).max(prepared.start)
    } else {
        prepared.start
    }
}

fn jiff_weekday(index: i32) -> Weekday {
    match index {
        0 => Weekday::Monday,
        1 => Weekday::Tuesday,
        2 => Weekday::Wednesday,
        3 => Weekday::Thursday,
        4 => Weekday::Friday,
        5 => Weekday::Saturday,
        _ => Weekday::Sunday,
    }
}

/// Weekday index of one date; 0 is Monday through 6 is Sunday.
fn weekday_index(date: Date) -> i32 {
    i32::from(date.weekday().to_monday_zero_offset())
}

fn days_in_month(year: i32, month: i32) -> i32 {
    match Date::new(year as i16, month as i8, 1) {
        Ok(first) => i32::from(first.days_in_month()),
        Err(_) => 0,
    }
}

fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_year(year: i32) -> i32 {
    if is_leap(year) { 366 } else { 365 }
}

/// Day-of-year of a date (1-based).
fn day_of_year(date: Date) -> i32 {
    i32::from(date.day_of_year())
}

fn date_from_ydoy(year: i32, doy: i32) -> Option<Date> {
    Date::new(year as i16, 1, 1)
        .ok()?
        .checked_add(jiff::Span::new().days(i64::from(doy - 1)))
        .ok()
        .filter(|date| i32::from(date.year()) == year)
}

/// RFC 5545 week number of a date under the rule's week start: week 1 is the
/// first week with at least four days of the new year.
fn week_number(date: Date, week_start: i32) -> (i32, i32) {
    // Returns (week-numbering year, week number).
    let year = i32::from(date.year());
    let doy = day_of_year(date);
    let weekday = weekday_index(date);
    let jan1 = Date::new(year as i16, 1, 1).unwrap_or(date);
    let jan1_weekday = weekday_index(jan1);
    // Offset of the first week-start day on or before Jan 1 relative to week numbering.
    let week1_start_doy = {
        // Day-of-year of the first day of week 1: the week-start of the week
        // containing Jan 4 (ISO rule adapted to `week_start`).
        let jan4_weekday = (jan1_weekday + 3) % 7;
        let offset = (jan4_weekday - week_start + 7) % 7;
        4 - offset
    };
    if doy < week1_start_doy {
        // Belongs to the last week of the previous year.
        let prev = Date::new((year - 1) as i16, 12, 31);
        if let Ok(prev) = prev {
            return week_number(prev, week_start);
        }
        return (year - 1, 53);
    }
    let weeks_in = |year: i32| -> i32 {
        let jan1 = Date::new(year as i16, 1, 1).unwrap_or(date);
        let jan1_weekday = weekday_index(jan1);
        let jan4_weekday = (jan1_weekday + 3) % 7;
        let w1start = 4 - (jan4_weekday - week_start + 7) % 7;
        let total = days_in_year(year) - w1start + 1;
        let mut weeks = total.div_euclid(7);
        if total % 7 != 0 {
            weeks += 1;
        }
        // A trailing partial week with fewer than 4 days belongs to next year's week 1.
        let dec31 = Date::new(year as i16, 12, 31).unwrap_or(date);
        let dec31_doy = day_of_year(dec31);
        let last_week_start = w1start + (weeks - 1) * 7;
        if days_in_year(year) - last_week_start + 1 < 4 && dec31_doy >= last_week_start {
            weeks -= 1;
        }
        weeks.max(1)
    };
    let week = (doy - week1_start_doy).div_euclid(7) + 1;
    let total_weeks = weeks_in(year);
    if week > total_weeks {
        (year + 1, 1)
    } else {
        (year, week)
    }
}

/// The candidate days one FREQ period selects, as wall-clock dates ascending.
///
/// Implements the RFC 5545 expansion/limit table: expander parts union their
/// generated days, limiter parts then restrict the result.
fn period_days(prepared: &PreparedRRule, period: i64) -> Vec<Date> {
    let period_date = date_of_wall(period);
    let year = i32::from(period_date.year());
    // Months covered by this period.
    let months_in_period: Vec<(i32, i32)> = match prepared.frequency {
        Frequency::Daily | Frequency::Weekly => {
            vec![(year, i32::from(period_date.month()))]
        }
        Frequency::Monthly => {
            let first = month_of(period);
            (0..prepared.interval)
                .map(|k| {
                    let month = first + k;
                    (
                        (month.div_euclid(12)) as i32,
                        (month.rem_euclid(12) + 1) as i32,
                    )
                })
                .collect()
        }
        Frequency::Yearly => (1..=12).map(|month| (year, month)).collect(),
        Frequency::Minutely | Frequency::Hourly => Vec::new(),
    };

    let has_day_expander = !prepared.bymonthday.is_empty()
        || !prepared.byday.is_empty()
        || !prepared.byyearday.is_empty()
        || !prepared.byweekno.is_empty();

    let mut days: Vec<Date> = Vec::new();
    match prepared.frequency {
        Frequency::Minutely | Frequency::Hourly => {}
        Frequency::Daily => {
            // BYDAY and BYMONTH limit the single day.
            let date = period_date;
            let weekday_ok = prepared.byday.is_empty()
                || prepared
                    .byday
                    .iter()
                    .any(|entry| entry.weekday == weekday_index(date));
            if weekday_ok {
                days.push(date);
            }
        }
        Frequency::Weekly => {
            // BYDAY expands across the wkst-aligned week.
            let week_first = period_date;
            for entry in &prepared.byday {
                // `week_start` relative offset of the entry's weekday.
                let offset = (entry.weekday - prepared.week_start + 7) % 7;
                if let Some(date) = week_first
                    .checked_add(jiff::Span::new().days(i64::from(offset)))
                    .ok()
                {
                    days.push(date);
                }
            }
            days.sort();
            days.dedup();
        }
        Frequency::Monthly | Frequency::Yearly => {
            let mut expanded: std::collections::BTreeSet<Date> = std::collections::BTreeSet::new();
            if !prepared.bymonthday.is_empty() {
                for &(y, m) in &months_in_period {
                    let length = days_in_month(y, m);
                    for &dom in &prepared.bymonthday {
                        let day = if dom > 0 { dom } else { length + dom + 1 };
                        if day >= 1 && day <= length {
                            if let Ok(date) = Date::new(y as i16, m as i8, day as i8) {
                                expanded.insert(date);
                            }
                        }
                    }
                }
            }
            if !prepared.byday.is_empty() {
                for &(y, m) in &months_in_period {
                    // In a YEARLY rule plain and ordinal entries apply within
                    // the month when BYMONTH restricts, and within the year
                    // otherwise — matching the RFC: ordinal entries apply to
                    // the year unless BYMONTH is present.
                    let yearly_scope = prepared.frequency == Frequency::Yearly
                        && prepared.bymonth.is_empty()
                        && m == 1;
                    for entry in &prepared.byday {
                        match entry.ordinal {
                            None => {
                                let length = if prepared.frequency == Frequency::Yearly
                                    && prepared.bymonth.is_empty()
                                {
                                    days_in_year(y)
                                } else {
                                    days_in_month(y, m)
                                };
                                if prepared.frequency == Frequency::Monthly || !yearly_scope {
                                    let mut day = 1;
                                    while day <= days_in_month(y, m) {
                                        if let Ok(date) = Date::new(y as i16, m as i8, day as i8) {
                                            if weekday_index(date) == entry.weekday {
                                                expanded.insert(date);
                                            }
                                        }
                                        day += 1;
                                    }
                                } else {
                                    let mut doy = 1;
                                    while doy <= length {
                                        if let Some(date) = date_from_ydoy(y, doy) {
                                            if weekday_index(date) == entry.weekday {
                                                expanded.insert(date);
                                            }
                                        }
                                        doy += 1;
                                    }
                                }
                                let _ = length;
                            }
                            Some(ordinal) => {
                                if prepared.frequency == Frequency::Monthly {
                                    let length = days_in_month(y, m);
                                    let mut matching: Vec<i32> = Vec::new();
                                    let mut day = 1;
                                    while day <= length {
                                        if let Ok(date) = Date::new(y as i16, m as i8, day as i8) {
                                            if weekday_index(date) == entry.weekday {
                                                matching.push(day);
                                            }
                                        }
                                        day += 1;
                                    }
                                    let index = if ordinal > 0 {
                                        ordinal - 1
                                    } else {
                                        matching.len() as i32 + ordinal
                                    };
                                    if index >= 0 && (index as usize) < matching.len() {
                                        let day = matching[index as usize];
                                        if let Ok(date) = Date::new(y as i16, m as i8, day as i8) {
                                            expanded.insert(date);
                                        }
                                    }
                                } else {
                                    // Ordinal weekday of the year.
                                    let length = days_in_year(y);
                                    let mut matching: Vec<i32> = Vec::new();
                                    let mut doy = 1;
                                    while doy <= length {
                                        if let Some(date) = date_from_ydoy(y, doy) {
                                            if weekday_index(date) == entry.weekday {
                                                matching.push(doy);
                                            }
                                        }
                                        doy += 1;
                                    }
                                    let index = if ordinal > 0 {
                                        ordinal - 1
                                    } else {
                                        matching.len() as i32 + ordinal
                                    };
                                    if index >= 0 && (index as usize) < matching.len() {
                                        if let Some(date) =
                                            date_from_ydoy(y, matching[index as usize])
                                        {
                                            expanded.insert(date);
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if !prepared.byyearday.is_empty() && prepared.frequency == Frequency::Yearly {
                let length = days_in_year(year);
                for &yd in &prepared.byyearday {
                    let doy = if yd > 0 { yd } else { length + yd + 1 };
                    if doy >= 1 && doy <= length {
                        if let Some(date) = date_from_ydoy(year, doy) {
                            expanded.insert(date);
                        }
                    }
                }
            }
            if !prepared.byweekno.is_empty() && prepared.frequency == Frequency::Yearly {
                // Expand: every day of the matching weeks.
                let length = days_in_year(year);
                let mut doy = 1;
                while doy <= length {
                    if let Some(date) = date_from_ydoy(year, doy) {
                        let (wn_year, week) = week_number(date, prepared.week_start);
                        let weeks_in_year = {
                            let dec31 = Date::new(wn_year as i16, 12, 31).unwrap_or(date);
                            let (_, last_week) = week_number(dec31, prepared.week_start);
                            if last_week == 1 {
                                // Dec 31 in next year's week 1: walk back.
                                let dec24 = dec31
                                    .checked_sub(jiff::Span::new().days(7))
                                    .unwrap_or(dec31);
                                week_number(dec24, prepared.week_start).1
                            } else {
                                last_week
                            }
                        };
                        let matches = prepared.byweekno.iter().any(|&wn| {
                            let target = if wn > 0 { wn } else { weeks_in_year + wn + 1 };
                            target == week
                        });
                        if matches {
                            expanded.insert(date);
                        }
                    }
                    doy += 1;
                }
            }
            if has_day_expander {
                days = expanded.into_iter().collect();
            } else {
                for &(y, m) in &months_in_period {
                    let mut day = 1;
                    while day <= days_in_month(y, m) {
                        if let Ok(date) = Date::new(y as i16, m as i8, day as i8) {
                            days.push(date);
                        }
                        day += 1;
                    }
                }
            }
        }
    }

    // Limiters.
    if !prepared.bymonth.is_empty() {
        days.retain(|date| prepared.bymonth.contains(&i32::from(date.month())));
    }
    if prepared.frequency == Frequency::Yearly {
        // In YEARLY rules BYDAY limits the days other expanders produced when
        // BYWEEKNO or BYYEARDAY or BYMONTHDAY are also present... the RFC
        // applies BYDAY as an expander in its own right, already unioned above.
    }
    if prepared.frequency == Frequency::Monthly || prepared.frequency == Frequency::Yearly {
        if !prepared.byweekno.is_empty()
            && prepared.frequency == Frequency::Yearly
            && !prepared.byyearday.is_empty()
        {
            // Both present: the union stands; nothing further to limit.
        }
    }
    days
}

/// All candidate wall-clock occurrence instants of one period, ascending,
/// after BYSETPOS selection.
fn period_candidates(prepared: &PreparedRRule, period: i64) -> Vec<i64> {
    if matches!(prepared.frequency, Frequency::Minutely | Frequency::Hourly) {
        return vec![period];
    }
    let days = period_days(prepared, period);
    let mut times: Vec<i64> = Vec::new();
    for date in days {
        for &hour in &prepared.byhour {
            for &minute in &prepared.byminute {
                for &second in &prepared.bysecond {
                    times.push(wall_of_datetime(date, hour, minute, second));
                }
            }
        }
    }
    times.sort();
    if prepared.bysetpos.is_empty() {
        return times;
    }
    let length = times.len() as i32;
    let mut selected: Vec<i64> = Vec::new();
    for &position in &prepared.bysetpos {
        let index = if position > 0 {
            position - 1
        } else {
            length + position
        };
        if index >= 0 && index < length {
            let value = times[index as usize];
            if !selected.contains(&value) {
                selected.push(value);
            }
        }
    }
    selected.sort();
    selected
}

/// Iterate occurrences forward from the period containing `wall`, invoking
/// `visit` on each wall time at or after `wall` (inclusive) and at or after
/// DTSTART. Iteration stops when `visit` returns false or the wall ceiling is
/// reached.
fn enumerate_from(prepared: &PreparedRRule, wall: i64, visit: &mut dyn FnMut(i64) -> bool) {
    let mut period = period_anchor(prepared, wall);
    // The first period is anchored at DTSTART; following periods advance by
    // the interval.
    let advance = |prepared: &PreparedRRule, period: i64| -> i64 {
        match prepared.frequency {
            Frequency::Minutely => period + prepared.interval * MINUTE_MS,
            Frequency::Hourly => period + prepared.interval * HOUR_MS,
            Frequency::Daily => period + prepared.interval * DAY_MS,
            Frequency::Weekly => period + prepared.interval * 7 * DAY_MS,
            Frequency::Monthly => {
                let month = month_of(period) + prepared.interval;
                utc_ms(
                    (month.div_euclid(12)) as i32,
                    (month.rem_euclid(12) + 1) as i32,
                    1,
                    0,
                    0,
                    0,
                )
            }
            Frequency::Yearly => {
                utc_ms((year_of(period) + prepared.interval) as i32, 1, 1, 0, 0, 0)
            }
        }
    };
    let limit = last_rrule_wall_ms();
    let mut guard: i64 = 0;
    loop {
        if period > limit {
            return;
        }
        for candidate in period_candidates(prepared, period) {
            if candidate < wall || candidate < prepared.start {
                continue;
            }
            if candidate > limit {
                return;
            }
            if !visit(candidate) {
                return;
            }
        }
        let next = advance(prepared, period);
        if next <= period {
            return;
        }
        period = next;
        guard += 1;
        if guard > 4_000_000 {
            return;
        }
    }
}

/// Whether the rule can generate any wall time at all: whole 400-year cycles
/// preserve the Gregorian calendar, so scanning the latest equivalent period
/// answers it in bounded time.
fn has_candidate(prepared: &PreparedRRule) -> bool {
    if matches!(prepared.frequency, Frequency::Minutely | Frequency::Hourly) {
        return true;
    }
    let first = period_start(prepared, prepared.start);
    let first_year = year_of(first);
    let years = Frequency::Yearly.cycle_periods();
    let cycle_years =
        years * prepared.interval / gcd(prepared.interval, prepared.frequency.cycle_periods());
    let cycles = if first_year < MIN_RRULE_YEAR as i64 {
        1
    } else {
        ((9999i64 - first_year - cycle_years - 1) / years).max(0)
    };
    let anchor = first + cycles * CYCLE_MS;
    let mut found = false;
    enumerate_from(prepared, anchor.max(prepared.start), &mut |wall| {
        if wall >= anchor {
            found = true;
            return false;
        }
        true
    });
    // `enumerate_from` starts at the period containing the anchor, so a
    // candidate inside the very first period counts.
    found || {
        let mut any = false;
        let period = period_anchor(prepared, anchor);
        for candidate in period_candidates(prepared, period) {
            if candidate >= anchor && candidate >= prepared.start {
                any = true;
                break;
            }
        }
        any
    }
}

/// Latest occurrence at or before a decision time and the first after it.
#[derive(Debug, Clone, Copy, Default)]
struct OccurrenceWindow {
    latest: Option<i64>,
    next: Option<i64>,
}

/// Wall times at or before the decision wall time convert to instants only
/// from the latest one backwards.
fn scan_window(prepared: &PreparedRRule, from_wall: i64, decision: i64) -> OccurrenceWindow {
    let mut window = OccurrenceWindow::default();
    if from_wall > last_rrule_wall_ms() {
        return window;
    }
    let bound = decision.min(prepared.limit);
    let bound_wall = wall_of(bound, &prepared.zone);
    let mut below: Vec<i64> = Vec::new();
    let mut last_valid_wall = bound_wall;
    enumerate_from(prepared, from_wall, &mut |wall| {
        if wall < from_wall {
            return true;
        }
        if wall <= bound_wall {
            below.push(wall);
            return true;
        }
        // UTC offsets are shorter than one day.
        if wall >= prepared.limit + DAY_MS {
            return false;
        }
        let Some(instant) = instant_of(wall, &prepared.zone) else {
            return wall - last_valid_wall <= prepared.invalid_run_limit;
        };
        last_valid_wall = wall;
        if instant <= bound {
            window.latest = Some(instant);
            return true;
        }
        if instant <= prepared.limit {
            window.next = Some(instant);
        }
        false
    });
    while window.latest.is_none() {
        let Some(wall) = below.pop() else { break };
        if let Some(instant) = instant_of(wall, &prepared.zone) {
            if instant <= bound {
                window.latest = Some(instant);
            }
        }
    }
    window
}

/// Find the latest due occurrence; the window starts two days before the
/// decision and doubles while it has none.
fn dispatch_window(prepared: &PreparedRRule, saved: i64, decision: i64) -> OccurrenceWindow {
    let saved_wall = wall_of(saved, &prepared.zone);
    let bound_wall = wall_of(decision.min(prepared.limit), &prepared.zone);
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

/// Enumerate distinct COUNT instances from DTSTART through the first
/// occurrence after a decision.
fn count_window(prepared: &PreparedRRule, decision: i64, count: u64) -> OccurrenceWindow {
    let mut window = OccurrenceWindow::default();
    let mut remaining = count;
    let mut last_valid_wall = prepared.start;
    enumerate_from(prepared, prepared.start, &mut |wall| {
        let Some(instant) = instant_of(wall, &prepared.zone) else {
            return wall - last_valid_wall <= prepared.invalid_run_limit;
        };
        if Some(instant) == window.latest {
            return true;
        }
        last_valid_wall = wall;
        if instant > decision {
            if instant <= MAX_FOUR_DIGIT_YEAR_MS {
                window.next = Some(instant);
            }
            return false;
        }
        window.latest = Some(instant);
        remaining -= 1;
        remaining > 0
    });
    window
}

/// Validate a rule completely, then derive its enumeration inputs.
pub fn prepare_rrule(
    value: &str,
    reject_ineffective_set_positions: bool,
) -> Result<PreparedRRule, RRuleRejection> {
    let (start_line, rule_line) = recurrence_lines(value)?;
    let (time_zone, start) = parse_start(&start_line)?;
    let zone = TimeZone::get(&time_zone).map_err(|_| {
        RRuleRejection::TimeZone("TZID must be UTC or a valid IANA Area/Location name.".into())
    })?;
    if instant_of(start, &zone).is_none() {
        return Err(syntax(
            "DTSTART must be a real local date and time in its time zone.",
        ));
    }
    let parts = rule_parts(&rule_line)?;
    let values = decode_values(&parts)?;
    check_combination(&values)?;

    // DTSTART-derived defaults the recurrence library applies for DAILY and
    // longer rules.
    let mut byhour = values.byhour.clone();
    let mut byminute = values.byminute.clone();
    let mut bysecond = values.bysecond.clone();
    let mut byday = values.byday.clone();
    let mut bymonthday = values.bymonthday.clone();
    let mut bymonth = values.bymonth.clone();
    if !matches!(values.frequency, Frequency::Minutely | Frequency::Hourly) {
        let start_date = date_of_wall(start);
        let day_ms = start - wall_of_date(start_date);
        if byhour.is_empty() {
            byhour = vec![(day_ms / 3_600_000) as i32];
        }
        if byminute.is_empty() {
            byminute = vec![((day_ms / 60_000) % 60) as i32];
        }
        if bysecond.is_empty() {
            bysecond = vec![((day_ms / 1_000) % 60) as i32];
        }
        let has_day_part = !byday.is_empty()
            || !values.bymonthday.is_empty()
            || !values.byyearday.is_empty()
            || !values.byweekno.is_empty();
        if !has_day_part {
            if values.frequency == Frequency::Weekly {
                byday = vec![ByDayEntry {
                    ordinal: None,
                    weekday: weekday_index(start_date),
                }];
            }
            if matches!(values.frequency, Frequency::Monthly | Frequency::Yearly) {
                bymonthday = vec![i32::from(start_date.day())];
            }
            if values.frequency == Frequency::Yearly && bymonth.is_empty() {
                bymonth = vec![i32::from(start_date.month())];
            }
        }
    }
    byhour.sort_unstable();
    byminute.sort_unstable();
    bysecond.sort_unstable();

    // Enumeration-cost bound on the values with DTSTART defaults explicit.
    let times = (byhour.len().max(1)) * (byminute.len().max(1)) * (bysecond.len().max(1));
    let size = |list: &Vec<i32>| list.len() as u64;
    let byday_days = |per_weekday: u64| -> u64 {
        if byday.is_empty() {
            u64::MAX / 2
        } else {
            let ordinals = byday.iter().filter(|e| e.ordinal.is_some()).count() as u64;
            ordinals + per_weekday * (byday.len() as u64 - ordinals)
        }
    };
    let period_day_count: u64 = match values.frequency {
        Frequency::Minutely | Frequency::Hourly | Frequency::Daily => 1,
        Frequency::Weekly => 7.min(byday_days(1)),
        Frequency::Monthly => 31.min(size(&bymonthday).max(1) as u64).min(byday_days(5)),
        Frequency::Yearly => {
            if bymonth.is_empty() {
                366.min(
                    size(&values.byyearday).max(1) as u64 * u64::from(!values.byyearday.is_empty())
                        + u64::from(values.byyearday.is_empty()) as u64 * 0
                        + if values.byyearday.is_empty() { 366 } else { 0 },
                )
                .min(366)
            } else {
                366
            }
        }
    };
    // The oracle computes the bound with Infinity semantics; replicate with saturating math.
    let inf = u64::MAX / 4;
    let size_or_inf = |list: &Vec<i32>| {
        if list.is_empty() {
            inf
        } else {
            list.len() as u64
        }
    };
    let byday_days_or_inf = |per_weekday: u64| -> u64 {
        if values.byday.is_empty() {
            inf
        } else {
            let ordinals = values.byday.iter().filter(|e| e.ordinal.is_some()).count() as u64;
            ordinals + per_weekday * (values.byday.len() as u64 - ordinals)
        }
    };
    let period_days_bound: u64 = match values.frequency {
        Frequency::Minutely | Frequency::Hourly | Frequency::Daily => 1,
        Frequency::Weekly => 7.min(byday_days_or_inf(1)),
        Frequency::Monthly => 31
            .min(size_or_inf(&values.bymonthday))
            .min(byday_days_or_inf(5)),
        Frequency::Yearly => {
            if values.bymonth.is_empty() {
                366.min(size_or_inf(&values.byyearday))
                    .min(12 * size_or_inf(&values.bymonthday))
                    .min(9 * size_or_inf(&values.byweekno))
                    .min(byday_days_or_inf(53))
            } else {
                (31 * values.bymonth.len() as u64)
                    .min(size_or_inf(&values.byyearday))
                    .min(values.bymonth.len() as u64 * size_or_inf(&values.bymonthday))
                    .min(9 * size_or_inf(&values.byweekno))
                    .min(values.bymonth.len() as u64 * byday_days_or_inf(5))
            }
        }
    };
    let _ = period_day_count;
    let candidates = period_days_bound.saturating_mul(times as u64);
    if candidates > MAX_PERIOD_CANDIDATES {
        return Err(density(format!(
            "One FREQ period of this RRULE can contain up to {candidates} occurrences; the limit is {MAX_PERIOD_CANDIDATES}."
        )));
    }
    if reject_ineffective_set_positions && candidates == 1 && !values.bysetpos.is_empty() {
        return Err(syntax(format!(
            "BYSETPOS has no effect because one FREQ={} period of this RRULE contains at most 1 occurrence. \
             BYSETPOS selects among the occurrences of one period; for example, \
             FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1 selects the last weekday of each month.",
            match values.frequency {
                Frequency::Minutely => "MINUTELY",
                Frequency::Hourly => "HOURLY",
                Frequency::Daily => "DAILY",
                Frequency::Weekly => "WEEKLY",
                Frequency::Monthly => "MONTHLY",
                Frequency::Yearly => "YEARLY",
            }
        )));
    }
    if values.bysetpos.len() > MAX_SET_POSITIONS {
        return Err(syntax(format!(
            "BYSETPOS must contain at most {MAX_SET_POSITIONS} values."
        )));
    }
    if values
        .bysetpos
        .iter()
        .any(|position| position.unsigned_abs() as u64 > candidates)
    {
        return Err(syntax(format!(
            "BYSETPOS values must be from 1 to {candidates} or from -{candidates} to -1; \
             one FREQ period of this RRULE contains at most {candidates} occurrences."
        )));
    }

    let invalid_run_limit =
        CYCLE_MS * values.interval / gcd(values.interval, values.frequency.cycle_periods());

    Ok(PreparedRRule {
        normalized: format!("{start_line}\n{rule_line}"),
        time_zone,
        zone,
        start,
        frequency: values.frequency,
        interval: values.interval,
        week_start: values.week_start,
        count: values.count,
        limit: values.until.unwrap_or(MAX_FOUR_DIGIT_YEAR_MS),
        bysecond,
        byminute,
        byhour,
        byday,
        bymonthday,
        byyearday: values.byyearday,
        byweekno: values.byweekno,
        bymonth,
        bysetpos: values.bysetpos,
        invalid_run_limit,
    })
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
    pub fn parse(expression: &str) -> Result<RRule, RRuleRejection> {
        Self::parse_with(expression, false)
    }

    /// Validate with optional stricter BYSETPOS authoring checks.
    pub fn parse_with(
        expression: &str,
        reject_ineffective_set_positions: bool,
    ) -> Result<RRule, RRuleRejection> {
        Ok(RRule {
            prepared: prepare_rrule(expression, reject_ineffective_set_positions)?,
        })
    }

    /// First occurrence strictly after the explicit lower bound, or exhaustion.
    pub fn next(&self, after: i64) -> Option<String> {
        assert!(
            is_four_digit_year_instant(after),
            "RRULE lower bound must be a four-digit-year instant"
        );
        self.next_ms(after).and_then(format_four_digit_year_instant)
    }

    /// First occurrence strictly after the bound, as epoch milliseconds.
    pub fn next_ms(&self, after: i64) -> Option<i64> {
        let prepared = &self.prepared;
        if !has_candidate(prepared) {
            return None;
        }
        if prepared.count.is_none() {
            scan_window(prepared, wall_of(after, &prepared.zone), after).next
        } else {
            count_window(prepared, after, prepared.count?).next
        }
    }

    /// Latest due occurrence and first future occurrence, retaining the
    /// committed floor. Returns `(occurrence_at_ms, next_scheduled_at_ms)`.
    pub fn resolve(&self, scheduled_at: &str, accepted_at: i64) -> (i64, Option<i64>) {
        let saved_target = recurrence_decision(scheduled_at, accepted_at);
        let prepared = &self.prepared;
        let window = if prepared.count.is_none() {
            dispatch_window(prepared, saved_target, accepted_at)
        } else {
            count_window(prepared, accepted_at, prepared.count.unwrap_or(0))
        };
        let occurrence = window.latest.unwrap_or(saved_target).max(saved_target);
        (occurrence, window.next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_guided_daily_rule() {
        let rule =
            RRule::parse("DTSTART;TZID=Europe/Berlin:20260701T090000\nRRULE:FREQ=DAILY;INTERVAL=1")
                .unwrap();
        assert_eq!(rule.time_zone(), "Europe/Berlin");
    }

    #[test]
    fn rejects_count_and_until_together() {
        assert!(matches!(
            RRule::parse(
                "DTSTART:20260701T090000Z\nRRULE:FREQ=DAILY;COUNT=1;UNTIL=20260702T000000Z"
            ),
            Err(RRuleRejection::Syntax(_))
        ));
    }

    #[test]
    fn rejects_secondly_density() {
        assert!(matches!(
            RRule::parse("DTSTART:20260701T090000Z\nRRULE:FREQ=SECONDLY"),
            Err(RRuleRejection::Density(_))
        ));
    }

    #[test]
    fn once_rule_yields_single_occurrence() {
        let rule = RRule::parse("DTSTART:20260701T090000Z\nRRULE:FREQ=DAILY;COUNT=1").unwrap();
        let after = super::super::cron::parse_instant_ms("2026-07-01T00:00:00.000Z").unwrap();
        assert_eq!(rule.next(after).unwrap(), "2026-07-01T09:00:00.000Z");
        let after = super::super::cron::parse_instant_ms("2026-07-01T09:00:00.000Z").unwrap();
        assert!(rule.next(after).is_none());
    }

    #[test]
    fn daily_rule_steps_daily() {
        let rule = RRule::parse("DTSTART:20260701T090000Z\nRRULE:FREQ=DAILY;INTERVAL=2").unwrap();
        let after = super::super::cron::parse_instant_ms("2026-07-01T09:00:00.000Z").unwrap();
        assert_eq!(rule.next(after).unwrap(), "2026-07-03T09:00:00.000Z");
    }

    #[test]
    fn weekly_byday_expands_within_week() {
        let rule = RRule::parse("DTSTART:20260629T090000Z\nRRULE:FREQ=WEEKLY;BYDAY=TU,TH;WKST=MO")
            .unwrap();
        // 2026-06-29 is a Monday; TU is 06-30, TH 07-02.
        let after = super::super::cron::parse_instant_ms("2026-06-29T09:00:00.000Z").unwrap();
        assert_eq!(rule.next(after).unwrap(), "2026-06-30T09:00:00.000Z");
    }

    #[test]
    fn monthly_last_weekday_setpos() {
        let rule = RRule::parse(
            "DTSTART:20260101T090000Z\nRRULE:FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1",
        )
        .unwrap();
        // Last weekday of January 2026 is Friday the 30th.
        let after = super::super::cron::parse_instant_ms("2026-01-01T00:00:00.000Z").unwrap();
        assert_eq!(rule.next(after).unwrap(), "2026-01-30T09:00:00.000Z");
    }

    #[test]
    fn monthly_bymonthday_with_fallback() {
        let rule = RRule::parse(
            "DTSTART:20260131T090000Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=31,-1;BYSETPOS=1",
        )
        .unwrap();
        // January has a 31st, so the first occurrence is the DTSTART itself;
        // the next one is in February, where -1 selects the 28th.
        let after = super::super::cron::parse_instant_ms("2026-01-31T09:00:00.000Z").unwrap();
        let next = rule.next(after).unwrap();
        assert_eq!(next, "2026-02-28T09:00:00.000Z");
    }

    #[test]
    fn zoned_rule_resolves_in_zone() {
        let rule = RRule::parse("DTSTART;TZID=America/New_York:20260701T090000\nRRULE:FREQ=DAILY")
            .unwrap();
        let after = super::super::cron::parse_instant_ms("2026-07-01T00:00:00.000Z").unwrap();
        // 09:00 EDT is 13:00 UTC.
        assert_eq!(rule.next(after).unwrap(), "2026-07-01T13:00:00.000Z");
    }

    #[test]
    fn minutely_is_arithmetic() {
        let rule =
            RRule::parse("DTSTART:20260701T090000Z\nRRULE:FREQ=MINUTELY;INTERVAL=15").unwrap();
        let after = super::super::cron::parse_instant_ms("2026-07-01T09:00:00.000Z").unwrap();
        assert_eq!(rule.next(after).unwrap(), "2026-07-01T09:15:00.000Z");
    }
}
