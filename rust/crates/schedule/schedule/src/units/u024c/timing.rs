//! Timing validation, occurrence arithmetic, durable record decoding, and
//! reminder framing shared by management updates and the delivery runtime.
//!
//! Cron/RRULE enumeration lives in the sibling `cron` and `rrule` modules,
//! which are direct native ports of the shared TypeScript time implementation.

use jiff::civil::{Date, DateTime, Weekday};
use jiff::tz::TimeZone;
use serde_json::{Map, Value};

use super::cron::{
    self, MAX_FOUR_DIGIT_YEAR_MS, MIN_FOUR_DIGIT_YEAR_MS, format_four_digit_year_instant,
    is_four_digit_year_instant, parse_instant_ms,
};
use super::rrule::{RRule, RRuleRejection};
use super::types::{
    AtInput, CronInput, DailyInput, InputResult, LocalAtInput, LogResult, MAX_TITLE_LENGTH,
    MIN_EVERY_INTERVAL_SECONDS, REQUIRED_TITLE_MESSAGE, ScheduleInputError, ScheduleInputErrorCode,
    ScheduleLogError, ScheduleRecord, ScheduleTiming, WeeklyInput,
};

/// One latest-only recurring decision derived without enumerating a backlog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecurringOccurrence {
    pub occurrence_at: String,
    pub next_scheduled_at: Option<String>,
}

fn input<T>(code: ScheduleInputErrorCode, message: impl Into<String>) -> InputResult<T> {
    Err(ScheduleInputError::new(code, message))
}

fn log<T>(message: impl Into<String>) -> LogResult<T> {
    Err(ScheduleLogError::new(message))
}

fn now_instant(epoch: i64) -> String {
    format_four_digit_year_instant(epoch).expect("validated four digit year instant")
}

/// Brand a raw task id without changing its runtime value.
pub fn schedule_id(value: impl Into<String>) -> String {
    value.into()
}

/// Validate the title supplied at creation, returning its trimmed form.
pub fn schedule_title(title: &str) -> InputResult<String> {
    if title.trim().is_empty() {
        return input(
            ScheduleInputErrorCode::InvalidPrompt,
            REQUIRED_TITLE_MESSAGE,
        );
    }
    let normalized = title.trim();
    if normalized.chars().count() > MAX_TITLE_LENGTH {
        return input(
            ScheduleInputErrorCode::InvalidPrompt,
            format!("title must be at most {MAX_TITLE_LENGTH} characters."),
        );
    }
    Ok(normalized.to_owned())
}

/// Validate one required stored title at the durable boundary.
pub fn decode_stored_title(value: Option<&Value>) -> LogResult<String> {
    let Some(value) = value.and_then(Value::as_str) else {
        return log(REQUIRED_TITLE_MESSAGE);
    };
    if value.trim().is_empty() {
        return log(REQUIRED_TITLE_MESSAGE);
    }
    if value.chars().count() > MAX_TITLE_LENGTH {
        return log(format!(
            "title must be at most {MAX_TITLE_LENGTH} characters"
        ));
    }
    if value.trim() != value {
        return log("title must be a trimmed string");
    }
    Ok(value.to_owned())
}

/// Validate one stable task id at the durable boundary.
pub fn decode_id(value: Option<&Value>) -> LogResult<String> {
    let Some(value) = value.and_then(Value::as_str) else {
        return log("schedule id must be a non-empty string without surrounding whitespace");
    };
    if value.is_empty() || value.trim() != value {
        return log("schedule id must be a non-empty string without surrounding whitespace");
    }
    Ok(value.to_owned())
}

const NON_CANONICAL_INSTANT_MESSAGE: &str =
    "scheduledAt must be a canonical four-digit-year RFC 3339 UTC instant";

/// Validate one canonical four-digit-year UTC instant at the durable boundary.
pub fn decode_instant(value: Option<&Value>) -> LogResult<String> {
    let Some(value) = value.and_then(Value::as_str) else {
        return log(NON_CANONICAL_INSTANT_MESSAGE);
    };
    if parse_instant_ms(value).is_none() {
        // The shared parser distinguishes malformed dates, but every malformed
        // durable value in this profile carries the stable non-canonical text
        // except a grammatically valid nonexistent date.
        if looks_like_rfc3339(value) {
            return log("scheduledAt is not a real UTC calendar instant");
        }
        return log(NON_CANONICAL_INSTANT_MESSAGE);
    }
    Ok(value.to_owned())
}

fn looks_like_rfc3339(value: &str) -> bool {
    value.len() >= 20 && value.as_bytes().get(4) == Some(&b'-') && value.contains('T')
}

fn canonicalize_zone_input(value: &str) -> InputResult<String> {
    cron::canonicalize_time_zone(value).map_err(|reason| {
        let message = if matches!(reason, cron::TimeZoneRejection::NotCanonicalShape) {
            "time_zone must resolve to UTC or an IANA Area/Location name."
        } else {
            "time_zone must be UTC or a valid IANA Area/Location name."
        };
        ScheduleInputError::new(ScheduleInputErrorCode::InvalidTimeZone, message)
    })
}

/// Validate and canonicalize one raw IANA time-zone selector.
pub fn canonicalize_time_zone(value: &str) -> InputResult<String> {
    canonicalize_zone_input(value)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ClockTime {
    hour: i8,
    minute: i8,
    second: i8,
    millisecond: i16,
}

impl ClockTime {
    fn normalized(self) -> String {
        format!(
            "{:02}:{:02}:{:02}.{:03}",
            self.hour, self.minute, self.second, self.millisecond
        )
    }
}

fn parse_clock_time(value: &str, selector: &str) -> InputResult<ClockTime> {
    let invalid = || {
        ScheduleInputError::new(
            ScheduleInputErrorCode::InvalidRule,
            format!(
                "{selector}.time must use HH:mm:ss with optional 1-3 fractional digits, without leap seconds or 24:00."
            ),
        )
    };
    let (hms, fraction) = value.split_once('.').unwrap_or((value, ""));
    let parts: Vec<&str> = hms.split(':').collect();
    if parts.len() != 3
        || parts[0].len() != 2
        || parts[1].len() != 2
        || parts[2].len() != 2
        || (!fraction.is_empty() && !(1..=3).contains(&fraction.len()))
        || (value.contains('.') && fraction.is_empty())
    {
        return Err(invalid());
    }
    if !parts
        .iter()
        .all(|part| part.bytes().all(|byte| byte.is_ascii_digit()))
        || !fraction.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(invalid());
    }
    let hour = parts[0].parse::<i8>().map_err(|_| invalid())?;
    let minute = parts[1].parse::<i8>().map_err(|_| invalid())?;
    let second = parts[2].parse::<i8>().map_err(|_| invalid())?;
    if hour > 23 || minute > 59 || second > 59 {
        return Err(invalid());
    }
    let millisecond = if fraction.is_empty() {
        0
    } else {
        let mut padded = fraction.to_owned();
        while padded.len() < 3 {
            padded.push('0');
        }
        padded.parse::<i16>().map_err(|_| invalid())?
    };
    Ok(ClockTime {
        hour,
        minute,
        second,
        millisecond,
    })
}

/// Normalize a strict daily clock time.
pub fn daily_time(value: &str) -> InputResult<String> {
    Ok(parse_clock_time(value, "daily")?.normalized())
}

/// Normalize a strict weekly clock time.
pub fn weekly_time(value: &str) -> InputResult<String> {
    Ok(parse_clock_time(value, "weekly")?.normalized())
}

fn parse_clock(value: &str, selector: &str) -> InputResult<ClockTime> {
    parse_clock_time(value, selector)
}

fn time_zone(zone: &str) -> InputResult<TimeZone> {
    let name = canonicalize_zone_input(zone)?;
    TimeZone::get(&name).map_err(|_| {
        ScheduleInputError::new(
            ScheduleInputErrorCode::InvalidTimeZone,
            "time_zone must be UTC or a valid IANA Area/Location name.",
        )
    })
}

fn local_datetime(date: Date, time: ClockTime) -> Option<DateTime> {
    DateTime::new(
        date.year(),
        date.month(),
        date.day(),
        time.hour,
        time.minute,
        time.second,
        i32::from(time.millisecond) * 1_000_000,
    )
    .ok()
}

fn zoned_date(epoch: i64, zone: &TimeZone) -> Date {
    jiff::Timestamp::from_millisecond(epoch)
        .expect("validated timestamp")
        .to_zoned_datetime(zone.clone())
        .date()
}

fn resolve_local(date: Date, time: ClockTime, zone: &TimeZone) -> Option<i64> {
    let local = local_datetime(date, time)?;
    cron::resolve_local_instant(local, zone)
}

/// Normalize the explicit ISO weekday set of one weekly rule.
pub fn normalize_weekdays(weekdays: &[u8]) -> InputResult<Vec<u8>> {
    if weekdays.is_empty() {
        return input(
            ScheduleInputErrorCode::InvalidRule,
            "weekly.weekdays must be a non-empty array of ISO weekday numbers.",
        );
    }
    let mut unique = Vec::new();
    for weekday in weekdays {
        if !(1..=7).contains(weekday) {
            return input(
                ScheduleInputErrorCode::InvalidRule,
                "Each weekly.weekdays entry must be an integer from 1 (Monday) through 7 (Sunday).",
            );
        }
        if unique.contains(weekday) {
            return input(
                ScheduleInputErrorCode::InvalidRule,
                format!("weekly.weekdays must not repeat weekday {weekday}."),
            );
        }
        unique.push(*weekday);
    }
    unique.sort_unstable();
    Ok(unique)
}

/// Require a safe, representable, strictly future UTC target.
pub fn future_instant(epoch: i64, now: i64) -> InputResult<String> {
    if !is_four_digit_year_instant(now) || !is_four_digit_year_instant(epoch) {
        return input(
            ScheduleInputErrorCode::TimeOutOfRange,
            "The scheduled time must be representable as a four-digit-year RFC 3339 UTC instant.",
        );
    }
    if epoch <= now {
        return input(
            ScheduleInputErrorCode::NotFuture,
            "The scheduled time must be strictly in the future.",
        );
    }
    Ok(now_instant(epoch))
}

/// Parse a strict RFC 3339 instant whose numeric offset is part of the input.
fn parse_at_offset_instant(value: &str) -> InputResult<i64> {
    // jiff accepts fractional digits beyond milliseconds; the oracle accepts at
    // most three. Reject a longer fractional component before parsing.
    let fraction_too_long = value
        .split_once('.')
        .map(|(_, rest)| {
            rest.bytes()
                .take_while(|byte| byte.is_ascii_digit())
                .count()
                > 3
        })
        .unwrap_or(false);
    if fraction_too_long {
        return input(
            ScheduleInputErrorCode::InvalidRule,
            "at must use YYYY-MM-DDTHH:mm:ss with optional 1-3 digit fractional seconds and an explicit Z or numeric offset.",
        );
    }
    let timestamp: jiff::Timestamp = value.parse().map_err(|_| {
        ScheduleInputError::new(
            ScheduleInputErrorCode::InvalidRule,
            "at must use YYYY-MM-DDTHH:mm:ss with optional 1-3 digit fractional seconds and an explicit Z or numeric offset.",
        )
    })?;
    let epoch = timestamp.as_millisecond();
    if !is_four_digit_year_instant(epoch) {
        return input(
            ScheduleInputErrorCode::InvalidRule,
            "The at value must be a real ISO calendar date and time.",
        );
    }
    Ok(epoch)
}

fn parse_local_calendar_date(value: &str) -> InputResult<Date> {
    let parts: Vec<&str> = value.split('-').collect();
    let valid_shape = parts.len() == 3
        && parts[0].len() == 4
        && parts[1].len() == 2
        && parts[2].len() == 2
        && parts
            .iter()
            .all(|part| part.bytes().all(|byte| byte.is_ascii_digit()));
    if !valid_shape {
        return input(
            ScheduleInputErrorCode::InvalidRule,
            "Local at requires date YYYY-MM-DD and time HH:mm:ss with optional one-to-three digit milliseconds.",
        );
    }
    let year = parts[0].parse::<i16>().unwrap_or(0);
    let month = parts[1].parse::<i8>().unwrap_or(0);
    let day = parts[2].parse::<i8>().unwrap_or(0);
    Date::new(year, month, day).map_err(|_| {
        ScheduleInputError::new(
            ScheduleInputErrorCode::InvalidRule,
            "The at value must be a real ISO calendar date and time.",
        )
    })
}

fn parse_local_at(value: &LocalAtInput) -> InputResult<(Date, ClockTime)> {
    let date = parse_local_calendar_date(&value.date)?;
    let time = parse_clock_time(&value.time, "Local at")
        .map_err(|_| ScheduleInputError::new(ScheduleInputErrorCode::InvalidRule, "Local at requires date YYYY-MM-DD and time HH:mm:ss with optional one-to-three digit milliseconds."))?;
    Ok((date, time))
}

/// Parse an absolute selector without requiring it to be future.
pub fn parse_at_input(at: &AtInput) -> InputResult<i64> {
    match at {
        AtInput::Instant(value) => parse_at_offset_instant(value),
        AtInput::Local(local) => {
            let (date, time) = parse_local_at(local)?;
            let zone = time_zone(&local.time_zone)?;
            resolve_local(date, time, &zone).ok_or_else(|| {
                ScheduleInputError::new(
                    ScheduleInputErrorCode::InvalidRule,
                    "The local at time does not exist in the selected time zone.",
                )
            })
        }
    }
}

fn normalized_prompt(prompt: &str) -> InputResult<String> {
    let normalized = prompt.trim();
    if normalized.is_empty() {
        return input(
            ScheduleInputErrorCode::InvalidPrompt,
            "prompt must be non-empty after trimming.",
        );
    }
    Ok(normalized.to_owned())
}

/// Validate a model after rule and compute its durable target.
pub fn create_after_schedule_record(
    id: &str,
    prompt: &str,
    after_seconds: u64,
    now: i64,
    title: &str,
) -> InputResult<ScheduleRecord> {
    let prompt = normalized_prompt(prompt)?;
    if after_seconds == 0 {
        return input(
            ScheduleInputErrorCode::InvalidRule,
            "after_seconds must be a positive safe integer.",
        );
    }
    let target = now.saturating_add((after_seconds as i64).saturating_mul(1_000));
    Ok(ScheduleRecord::After {
        id: id.to_owned(),
        title: schedule_title(title)?,
        prompt,
        after_seconds,
        scheduled_at: future_instant(target, now)?,
    })
}

/// Validate an absolute selector and compute its sole durable UTC target.
pub fn create_at_schedule_record(
    id: &str,
    prompt: &str,
    at: &AtInput,
    now: i64,
    title: &str,
) -> InputResult<ScheduleRecord> {
    let prompt = normalized_prompt(prompt)?;
    Ok(ScheduleRecord::At {
        id: id.to_owned(),
        title: schedule_title(title)?,
        prompt,
        scheduled_at: future_instant(parse_at_input(at)?, now)?,
    })
}

/// Validate a fixed-rate selector and compute the first target of a new interval anchor.
pub fn create_every_schedule_record(
    id: &str,
    prompt: &str,
    every_seconds: u64,
    now: i64,
    title: &str,
) -> InputResult<ScheduleRecord> {
    let prompt = normalized_prompt(prompt)?;
    if every_seconds < MIN_EVERY_INTERVAL_SECONDS {
        return input(
            ScheduleInputErrorCode::FrequencyTooHigh,
            format!("every_seconds must be at least {MIN_EVERY_INTERVAL_SECONDS}."),
        );
    }
    let target = now.saturating_add((every_seconds as i64).saturating_mul(1_000));
    Ok(ScheduleRecord::Every {
        id: id.to_owned(),
        title: schedule_title(title)?,
        prompt,
        every_seconds,
        scheduled_at: future_instant(target, now)?,
    })
}

fn next_matching_target(
    time: ClockTime,
    zone: &TimeZone,
    now: i64,
    matches: impl Fn(Date) -> bool,
    after_date: Option<Date>,
) -> Option<String> {
    let mut date = zoned_date(now, zone);
    let max_zone_date = zoned_date(MAX_FOUR_DIGIT_YEAR_MS, &TimeZone::UTC);
    let last_date = max_zone_date.checked_add(jiff::Span::new().days(1)).ok()?;
    if let Some(after) = after_date {
        if date <= after {
            date = after.checked_add(jiff::Span::new().days(1)).ok()?;
        }
    }
    while date <= last_date {
        if matches(date) {
            if let Some(target) = resolve_local(date, time, zone) {
                if target > MAX_FOUR_DIGIT_YEAR_MS {
                    return None;
                }
                if target >= MIN_FOUR_DIGIT_YEAR_MS && target > now {
                    return Some(now_instant(target));
                }
            }
        }
        date = date.checked_add(jiff::Span::new().days(1)).ok()?;
    }
    None
}

fn next_daily_target(
    time: ClockTime,
    zone: &TimeZone,
    now: i64,
    after_date: Option<Date>,
) -> Option<String> {
    next_matching_target(time, zone, now, |_| true, after_date)
}

fn next_weekly_target(
    time: ClockTime,
    zone: &TimeZone,
    weekdays: &[u8],
    now: i64,
    after_date: Option<Date>,
) -> Option<String> {
    next_matching_target(
        time,
        zone,
        now,
        |date| {
            let iso = match date.weekday() {
                Weekday::Monday => 1,
                Weekday::Tuesday => 2,
                Weekday::Wednesday => 3,
                Weekday::Thursday => 4,
                Weekday::Friday => 5,
                Weekday::Saturday => 6,
                Weekday::Sunday => 7,
            };
            weekdays.contains(&iso)
        },
        after_date,
    )
}

/// Normalize a daily selector without calculating a new committed target.
pub fn parse_daily_input(daily: &DailyInput) -> InputResult<(String, String)> {
    Ok((
        daily_time(&daily.time)?,
        canonicalize_zone_input(&daily.time_zone)?,
    ))
}

/// Normalize a weekly selector without calculating a new committed target.
pub fn parse_weekly_input(weekly: &WeeklyInput) -> InputResult<(String, String, Vec<u8>)> {
    Ok((
        weekly_time(&weekly.time)?,
        canonicalize_zone_input(&weekly.time_zone)?,
        normalize_weekdays(&weekly.weekdays)?,
    ))
}

fn read_cron(expression: &str, zone: &str) -> InputResult<cron::Cron> {
    cron::Cron::parse(expression, zone).map_err(|error| match error {
        cron::CronRejection::Syntax(message) => {
            ScheduleInputError::new(ScheduleInputErrorCode::InvalidRule, message)
        }
        cron::CronRejection::TimeZone => ScheduleInputError::new(
            ScheduleInputErrorCode::InvalidTimeZone,
            "time_zone must be UTC or a valid IANA Area/Location name.",
        ),
    })
}

/// Canonicalize one supported five-field Cron expression.
pub fn canonicalize_cron_expression(expression: &str) -> InputResult<String> {
    Ok(read_cron(expression, "UTC")?.expression().to_owned())
}

/// Normalize a cron selector without calculating a new committed target.
pub fn parse_cron_input(cron_input: &CronInput) -> InputResult<(String, String)> {
    let zone = canonicalize_zone_input(&cron_input.time_zone)?;
    Ok((canonicalize_cron_expression(&cron_input.expression)?, zone))
}

/// Create a daily wall-clock rule with a strictly future committed UTC target.
pub fn create_daily_schedule_record(
    id: &str,
    prompt: &str,
    daily: &DailyInput,
    now: i64,
    title: &str,
) -> InputResult<ScheduleRecord> {
    let prompt = normalized_prompt(prompt)?;
    let (time_text, zone_name) = parse_daily_input(daily)?;
    if !is_four_digit_year_instant(now) {
        return input(
            ScheduleInputErrorCode::TimeOutOfRange,
            "Daily creation time must be a representable four-digit-year UTC instant.",
        );
    }
    let clock = parse_clock(&time_text, "daily")?;
    let zone = time_zone(&zone_name)?;
    let scheduled_at = next_daily_target(clock, &zone, now, None).ok_or_else(|| {
        ScheduleInputError::new(
            ScheduleInputErrorCode::TimeOutOfRange,
            "No future daily occurrence is representable as a four-digit-year UTC instant.",
        )
    })?;
    Ok(ScheduleRecord::Daily {
        id: id.to_owned(),
        title: schedule_title(title)?,
        prompt,
        time: time_text,
        time_zone: zone_name,
        scheduled_at,
    })
}

/// Create a weekly wall-clock rule with a strictly future committed UTC target.
pub fn create_weekly_schedule_record(
    id: &str,
    prompt: &str,
    weekly: &WeeklyInput,
    now: i64,
    title: &str,
) -> InputResult<ScheduleRecord> {
    let prompt = normalized_prompt(prompt)?;
    let (time_text, zone_name, weekdays) = parse_weekly_input(weekly)?;
    if !is_four_digit_year_instant(now) {
        return input(
            ScheduleInputErrorCode::TimeOutOfRange,
            "Weekly creation time must be a representable four-digit-year UTC instant.",
        );
    }
    let clock = parse_clock(&time_text, "weekly")?;
    let zone = time_zone(&zone_name)?;
    let scheduled_at = next_weekly_target(clock, &zone, &weekdays, now, None).ok_or_else(|| {
        ScheduleInputError::new(
            ScheduleInputErrorCode::TimeOutOfRange,
            "No future weekly occurrence is representable as a four-digit-year UTC instant.",
        )
    })?;
    Ok(ScheduleRecord::Weekly {
        id: id.to_owned(),
        title: schedule_title(title)?,
        prompt,
        time: time_text,
        time_zone: zone_name,
        weekdays,
        scheduled_at,
    })
}

/// Create a cron wall-clock rule with a strictly future committed UTC target.
pub fn create_cron_schedule_record(
    id: &str,
    prompt: &str,
    cron_input: &CronInput,
    now: i64,
    title: &str,
) -> InputResult<ScheduleRecord> {
    let prompt = normalized_prompt(prompt)?;
    let (expression, zone_name) = parse_cron_input(cron_input)?;
    if !is_four_digit_year_instant(now) {
        return input(
            ScheduleInputErrorCode::TimeOutOfRange,
            "Cron creation time must be a representable four-digit-year UTC instant.",
        );
    }
    let rule = read_cron(&expression, &zone_name)?;
    let scheduled_at = rule.next(now).ok_or_else(|| {
        ScheduleInputError::new(
            ScheduleInputErrorCode::TimeOutOfRange,
            "No future cron occurrence is representable as a four-digit-year UTC instant.",
        )
    })?;
    Ok(ScheduleRecord::Cron {
        id: id.to_owned(),
        title: schedule_title(title)?,
        prompt,
        expression,
        time_zone: zone_name,
        scheduled_at,
    })
}

fn read_rrule(value: &str, strict_setpos: bool) -> InputResult<RRule> {
    RRule::parse_with(value, strict_setpos).map_err(|error| match error {
        RRuleRejection::Syntax(message) => {
            ScheduleInputError::new(ScheduleInputErrorCode::InvalidRule, message)
        }
        RRuleRejection::Density(message) => {
            ScheduleInputError::new(ScheduleInputErrorCode::FrequencyTooHigh, message)
        }
        RRuleRejection::TimeZone(message) => {
            ScheduleInputError::new(ScheduleInputErrorCode::InvalidTimeZone, message)
        }
    })
}

fn first_rrule_record(
    id: &str,
    title: &str,
    prompt: &str,
    prepared: &RRule,
    now: i64,
) -> InputResult<ScheduleRecord> {
    if !is_four_digit_year_instant(now) {
        return input(
            ScheduleInputErrorCode::TimeOutOfRange,
            "The recurrence reference time is outside the supported range.",
        );
    }
    let scheduled_at = prepared.next(now).ok_or_else(|| {
        ScheduleInputError::new(
            ScheduleInputErrorCode::NotFuture,
            "rrule must contain an occurrence strictly in the future.",
        )
    })?;
    Ok(ScheduleRecord::RRule {
        id: id.to_owned(),
        title: title.to_owned(),
        prompt: prompt.to_owned(),
        rrule: prepared.expression().to_owned(),
        scheduled_at,
    })
}

/// Validate and normalize supported RFC 5545 recurrence content.
pub fn normalize_rrule(value: &str) -> InputResult<String> {
    Ok(read_rrule(value, false)?.expression().to_owned())
}

/// Create one Host task record with its first committed RRULE occurrence.
pub fn create_rrule_schedule_record(
    id: &str,
    title: &str,
    prompt: &str,
    rrule: &str,
    now: i64,
) -> InputResult<ScheduleRecord> {
    let title = schedule_title(title)?;
    let prompt = normalized_prompt(prompt)?;
    let prepared = read_rrule(rrule, true)?;
    first_rrule_record(id, &title, &prompt, &prepared, now)
}

/// Update RRULE descriptive fields and optionally recompute the next occurrence.
pub fn update_rrule_schedule_record(
    current: &ScheduleRecord,
    title: &str,
    prompt: &str,
    rrule: Option<&str>,
    now: i64,
    recompute: bool,
) -> InputResult<ScheduleRecord> {
    let ScheduleRecord::RRule {
        id,
        rrule: current_rrule,
        ..
    } = current
    else {
        return input(
            ScheduleInputErrorCode::InvalidRule,
            "current schedule record is not an rrule record.",
        );
    };
    let title = schedule_title(title)?;
    let prompt = normalized_prompt(prompt)?;
    let prepared = read_rrule(rrule.unwrap_or(current_rrule), rrule.is_some())?;
    if recompute {
        return first_rrule_record(id, &title, &prompt, &prepared, now);
    }
    Ok(ScheduleRecord::RRule {
        id: id.clone(),
        title,
        prompt,
        rrule: prepared.expression().to_owned(),
        scheduled_at: current.scheduled_at().to_owned(),
    })
}

fn accepted_decision(selector: &str, accepted_at: i64) -> LogResult<i64> {
    if !is_four_digit_year_instant(accepted_at) {
        return log(format!(
            "{selector} acceptedAt must be a representable four-digit-year instant"
        ));
    }
    Ok(accepted_at)
}

fn saved_target(record: &ScheduleRecord, selector: &str, accepted_at: i64) -> LogResult<i64> {
    let target = parse_instant_ms(record.scheduled_at())
        .ok_or_else(|| ScheduleLogError::new(NON_CANONICAL_INSTANT_MESSAGE))?;
    if accepted_at < target {
        return log(format!(
            "{selector} dispatch cannot precede the active scheduledAt"
        ));
    }
    Ok(target)
}

fn occurrence(occurrence: i64, next: Option<i64>) -> RecurringOccurrence {
    RecurringOccurrence {
        occurrence_at: now_instant(occurrence),
        next_scheduled_at: next.and_then(format_four_digit_year_instant),
    }
}

/// Resolve one fixed-rate decision without enumerating missed occurrences.
pub fn resolve_every_occurrence(
    every_seconds: u64,
    scheduled_at: &str,
    accepted_at: i64,
) -> LogResult<RecurringOccurrence> {
    accepted_decision("every", accepted_at)?;
    let target = parse_instant_ms(scheduled_at)
        .ok_or_else(|| ScheduleLogError::new(NON_CANONICAL_INSTANT_MESSAGE))?;
    if accepted_at < target {
        return log("every dispatch cannot precede the active scheduledAt");
    }
    let interval = (every_seconds as i64)
        .checked_mul(1_000)
        .filter(|value| *value > 0)
        .ok_or_else(|| {
            ScheduleLogError::new("every interval milliseconds must be a positive safe integer")
        })?;
    let steps = (accepted_at - target) / interval;
    let occurrence_at = target + steps * interval;
    if occurrence_at < target || occurrence_at > accepted_at {
        return log("every occurrence arithmetic must stay within the accepted interval");
    }
    let next = occurrence_at
        .checked_add(interval)
        .filter(|value| is_four_digit_year_instant(*value));
    Ok(occurrence(occurrence_at, next))
}

fn latest_wallclock_occurrence(
    zone: &TimeZone,
    matches: impl Fn(Date) -> bool,
    time: ClockTime,
    accepted_at: i64,
    saved_target: i64,
) -> i64 {
    // Offsets are less than 24 hours; a date-line rollback can make the current
    // local date earlier than a due date, exactly as in the oracle.
    let mut date = zoned_date(accepted_at, &TimeZone::UTC)
        .checked_add(jiff::Span::new().days(1))
        .unwrap_or_else(|_| zoned_date(accepted_at, &TimeZone::UTC));
    loop {
        if matches(date) {
            if let Some(candidate) = resolve_local(date, time, zone) {
                if candidate <= accepted_at {
                    return candidate.max(saved_target);
                }
            }
        }
        match date.checked_sub(jiff::Span::new().days(1)) {
            Ok(previous) => date = previous,
            Err(_) => return saved_target,
        }
    }
}

/// Resolve a daily decision near the decision's local date, not across missed history.
pub fn resolve_daily_occurrence(
    time_text: &str,
    zone_name: &str,
    scheduled_at: &str,
    accepted_at: i64,
) -> LogResult<RecurringOccurrence> {
    let decision = accepted_decision("daily", accepted_at)?;
    let record = ScheduleRecord::Daily {
        id: String::new(),
        title: String::new(),
        prompt: String::new(),
        time: time_text.to_owned(),
        time_zone: zone_name.to_owned(),
        scheduled_at: scheduled_at.to_owned(),
    };
    let target = saved_target(&record, "daily", decision)?;
    let clock =
        parse_clock(time_text, "daily").map_err(|error| ScheduleLogError::new(error.message))?;
    let zone = time_zone(zone_name).map_err(|error| ScheduleLogError::new(error.message))?;
    let occurrence_at = latest_wallclock_occurrence(&zone, |_| true, clock, decision, target);
    let occurrence_date = zoned_date(occurrence_at, &zone);
    let next = next_daily_target(clock, &zone, decision, Some(occurrence_date))
        .and_then(|value| parse_instant_ms(&value));
    Ok(occurrence(occurrence_at, next))
}

fn iso_weekday(date: Date) -> u8 {
    match date.weekday() {
        Weekday::Monday => 1,
        Weekday::Tuesday => 2,
        Weekday::Wednesday => 3,
        Weekday::Thursday => 4,
        Weekday::Friday => 5,
        Weekday::Saturday => 6,
        Weekday::Sunday => 7,
    }
}

/// Resolve a weekly decision near the decision's local date, not across missed history.
pub fn resolve_weekly_occurrence(
    time_text: &str,
    zone_name: &str,
    weekdays: &[u8],
    scheduled_at: &str,
    accepted_at: i64,
) -> LogResult<RecurringOccurrence> {
    let decision = accepted_decision("weekly", accepted_at)?;
    let record = ScheduleRecord::Weekly {
        id: String::new(),
        title: String::new(),
        prompt: String::new(),
        time: time_text.to_owned(),
        time_zone: zone_name.to_owned(),
        weekdays: weekdays.to_vec(),
        scheduled_at: scheduled_at.to_owned(),
    };
    let target = saved_target(&record, "weekly", decision)?;
    let clock =
        parse_clock(time_text, "weekly").map_err(|error| ScheduleLogError::new(error.message))?;
    let weekdays =
        normalize_weekdays(weekdays).map_err(|error| ScheduleLogError::new(error.message))?;
    let zone = time_zone(zone_name).map_err(|error| ScheduleLogError::new(error.message))?;
    let occurrence_at = latest_wallclock_occurrence(
        &zone,
        |date| weekdays.contains(&iso_weekday(date)),
        clock,
        decision,
        target,
    );
    let occurrence_date = zoned_date(occurrence_at, &zone);
    let next = next_weekly_target(clock, &zone, &weekdays, decision, Some(occurrence_date))
        .and_then(|value| parse_instant_ms(&value));
    Ok(occurrence(occurrence_at, next))
}

/// Resolve a Cron rule through bounded recurrence arithmetic.
pub fn resolve_cron_occurrence(
    expression: &str,
    zone_name: &str,
    scheduled_at: &str,
    accepted_at: i64,
) -> LogResult<RecurringOccurrence> {
    accepted_decision("cron", accepted_at)?;
    let target = parse_instant_ms(scheduled_at)
        .ok_or_else(|| ScheduleLogError::new(NON_CANONICAL_INSTANT_MESSAGE))?;
    if accepted_at < target {
        return log("cron dispatch cannot precede the active scheduledAt");
    }
    let rule =
        read_cron(expression, zone_name).map_err(|error| ScheduleLogError::new(error.message))?;
    let (occurrence_at, next) = rule.resolve(scheduled_at, accepted_at);
    Ok(occurrence(occurrence_at, next))
}

/// Resolve the latest due RRULE occurrence and first later occurrence.
pub fn resolve_rrule_occurrence(
    rrule: &str,
    scheduled_at: &str,
    accepted_at: i64,
) -> LogResult<RecurringOccurrence> {
    let decision = accepted_decision("rrule", accepted_at)?;
    let target = parse_instant_ms(scheduled_at)
        .ok_or_else(|| ScheduleLogError::new(NON_CANONICAL_INSTANT_MESSAGE))?;
    if decision < target {
        return log("rrule dispatch cannot precede the active scheduledAt");
    }
    let rule = read_rrule(rrule, false).map_err(|error| ScheduleLogError::new(error.message))?;
    let (occurrence_at, next) = rule.resolve(scheduled_at, decision);
    Ok(occurrence(occurrence_at, next))
}

/// Resolve one due recurring Host record with rule-specific arithmetic.
pub fn resolve_recurring_occurrence(
    record: &ScheduleRecord,
    accepted_at: i64,
) -> LogResult<RecurringOccurrence> {
    match record {
        ScheduleRecord::Every {
            every_seconds,
            scheduled_at,
            ..
        } => resolve_every_occurrence(*every_seconds, scheduled_at, accepted_at),
        ScheduleRecord::Daily {
            time,
            time_zone,
            scheduled_at,
            ..
        } => resolve_daily_occurrence(time, time_zone, scheduled_at, accepted_at),
        ScheduleRecord::Weekly {
            time,
            time_zone,
            weekdays,
            scheduled_at,
            ..
        } => resolve_weekly_occurrence(time, time_zone, weekdays, scheduled_at, accepted_at),
        ScheduleRecord::Cron {
            expression,
            time_zone,
            scheduled_at,
            ..
        } => resolve_cron_occurrence(expression, time_zone, scheduled_at, accepted_at),
        ScheduleRecord::RRule {
            rrule,
            scheduled_at,
            ..
        } => resolve_rrule_occurrence(rrule, scheduled_at, accepted_at),
        ScheduleRecord::After { .. } | ScheduleRecord::At { .. } => {
            log("one-shot schedule records do not resolve recurring occurrences")
        }
    }
}

fn exact_keys(object: &Map<String, Value>, expected: &[&str]) -> bool {
    object.len() == expected.len() && expected.iter().all(|key| object.contains_key(*key))
}

fn decode_prompt(object: &Map<String, Value>, kind: &str) -> LogResult<String> {
    let Some(prompt) = object.get("prompt").and_then(Value::as_str) else {
        return log(format!(
            "{kind} prompt must be non-empty and already trimmed"
        ));
    };
    if prompt.is_empty() || prompt.trim() != prompt {
        return log(format!(
            "{kind} prompt must be non-empty and already trimmed"
        ));
    }
    Ok(prompt.to_owned())
}

fn decode_record_title(
    object: &Map<String, Value>,
    expected: &[&str],
    message: &str,
) -> LogResult<String> {
    let title = decode_stored_title(object.get("title"))?;
    if !exact_keys(object, expected) {
        return log(message);
    }
    Ok(title)
}

fn decode_u64(object: &Map<String, Value>, key: &str) -> Option<u64> {
    object.get(key).and_then(Value::as_u64)
}

fn decode_str<'a>(object: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    object.get(key).and_then(Value::as_str)
}

fn normalize_zone_at_log(zone: &str) -> LogResult<String> {
    canonicalize_time_zone(zone).map_err(|error| ScheduleLogError::new(error.message))
}

/// Decode one current Host timing record without recomputing its committed occurrence.
pub fn decode_schedule_record(value: &Value) -> LogResult<ScheduleRecord> {
    let Some(object) = value.as_object() else {
        return log("schedule record must be an object");
    };
    match object.get("kind").and_then(Value::as_str) {
        Some("after") => {
            let title = decode_record_title(
                object,
                &[
                    "id",
                    "kind",
                    "title",
                    "prompt",
                    "afterSeconds",
                    "scheduledAt",
                ],
                "after schedule must contain exactly id, kind, title, prompt, afterSeconds, and scheduledAt",
            )?;
            let prompt = decode_prompt(object, "after")?;
            let after_seconds = decode_u64(object, "afterSeconds")
                .filter(|value| *value > 0)
                .ok_or_else(|| {
                    ScheduleLogError::new("afterSeconds must be a positive safe integer")
                })?;
            Ok(ScheduleRecord::After {
                id: decode_id(object.get("id"))?,
                title,
                prompt,
                after_seconds,
                scheduled_at: decode_instant(object.get("scheduledAt"))?,
            })
        }
        Some("at") => {
            let title = decode_record_title(
                object,
                &["id", "kind", "title", "prompt", "scheduledAt"],
                "at schedule must contain exactly id, kind, title, prompt, and scheduledAt",
            )?;
            Ok(ScheduleRecord::At {
                id: decode_id(object.get("id"))?,
                title,
                prompt: decode_prompt(object, "at")?,
                scheduled_at: decode_instant(object.get("scheduledAt"))?,
            })
        }
        Some("every") => {
            let title = decode_record_title(
                object,
                &[
                    "id",
                    "kind",
                    "title",
                    "prompt",
                    "everySeconds",
                    "scheduledAt",
                ],
                "every schedule must contain exactly id, kind, title, prompt, everySeconds, and scheduledAt",
            )?;
            let every_seconds = decode_u64(object, "everySeconds")
                .filter(|value| *value >= MIN_EVERY_INTERVAL_SECONDS)
                .ok_or_else(|| ScheduleLogError::new(format!("everySeconds must be a safe integer of at least {MIN_EVERY_INTERVAL_SECONDS}")))?;
            Ok(ScheduleRecord::Every {
                id: decode_id(object.get("id"))?,
                title,
                prompt: decode_prompt(object, "every")?,
                every_seconds,
                scheduled_at: decode_instant(object.get("scheduledAt"))?,
            })
        }
        Some("daily") => {
            let title = decode_record_title(
                object,
                &[
                    "id",
                    "kind",
                    "title",
                    "prompt",
                    "time",
                    "timeZone",
                    "scheduledAt",
                ],
                "daily schedule must contain exactly id, kind, title, prompt, time, timeZone, and scheduledAt",
            )?;
            let time = decode_str(object, "time")
                .ok_or_else(|| ScheduleLogError::new("daily time and timeZone must be strings"))?;
            let zone = decode_str(object, "timeZone")
                .ok_or_else(|| ScheduleLogError::new("daily time and timeZone must be strings"))?;
            normalize_zone_at_log(zone)?;
            let normalized =
                daily_time(time).map_err(|error| ScheduleLogError::new(error.message))?;
            if time != normalized {
                return log("daily time must be normalized to HH:mm:ss.SSS");
            }
            Ok(ScheduleRecord::Daily {
                id: decode_id(object.get("id"))?,
                title,
                prompt: decode_prompt(object, "daily")?,
                time: time.to_owned(),
                time_zone: zone.to_owned(),
                scheduled_at: decode_instant(object.get("scheduledAt"))?,
            })
        }
        Some("weekly") => {
            let title = decode_record_title(
                object,
                &[
                    "id",
                    "kind",
                    "title",
                    "prompt",
                    "time",
                    "timeZone",
                    "weekdays",
                    "scheduledAt",
                ],
                "weekly schedule must contain exactly id, kind, title, prompt, time, timeZone, weekdays, and scheduledAt",
            )?;
            let time = decode_str(object, "time")
                .ok_or_else(|| ScheduleLogError::new("weekly time and timeZone must be strings"))?;
            let zone = decode_str(object, "timeZone")
                .ok_or_else(|| ScheduleLogError::new("weekly time and timeZone must be strings"))?;
            normalize_zone_at_log(zone)?;
            let normalized =
                weekly_time(time).map_err(|error| ScheduleLogError::new(error.message))?;
            if time != normalized {
                return log("weekly time must be normalized to HH:mm:ss.SSS");
            }
            let raw_weekdays = object
                .get("weekdays")
                .and_then(Value::as_array)
                .ok_or_else(|| {
                    ScheduleLogError::new(
                        "weekly.weekdays must be a non-empty array of ISO weekday numbers.",
                    )
                })?;
            let mut weekdays = Vec::with_capacity(raw_weekdays.len());
            for value in raw_weekdays {
                let Some(number) = value.as_u64() else {
                    return log(
                        "Each weekly.weekdays entry must be an integer from 1 (Monday) through 7 (Sunday).",
                    );
                };
                if number > u8::MAX as u64 {
                    return log(
                        "Each weekly.weekdays entry must be an integer from 1 (Monday) through 7 (Sunday).",
                    );
                }
                weekdays.push(number as u8);
            }
            let normalized_weekdays = normalize_weekdays(&weekdays)
                .map_err(|error| ScheduleLogError::new(error.message))?;
            if normalized_weekdays != weekdays {
                return log(
                    "weekly weekdays must be normalized to unique ascending ISO weekday numbers",
                );
            }
            Ok(ScheduleRecord::Weekly {
                id: decode_id(object.get("id"))?,
                title,
                prompt: decode_prompt(object, "weekly")?,
                time: time.to_owned(),
                time_zone: zone.to_owned(),
                weekdays,
                scheduled_at: decode_instant(object.get("scheduledAt"))?,
            })
        }
        Some("cron") => {
            let title = decode_record_title(
                object,
                &[
                    "id",
                    "kind",
                    "title",
                    "prompt",
                    "expression",
                    "timeZone",
                    "scheduledAt",
                ],
                "cron schedule must contain exactly id, kind, title, prompt, expression, timeZone, and scheduledAt",
            )?;
            let expression = decode_str(object, "expression").ok_or_else(|| {
                ScheduleLogError::new("cron expression and timeZone must be strings")
            })?;
            let zone = decode_str(object, "timeZone").ok_or_else(|| {
                ScheduleLogError::new("cron expression and timeZone must be strings")
            })?;
            normalize_zone_at_log(zone)?;
            let canonical = canonicalize_cron_expression(expression)
                .map_err(|error| ScheduleLogError::new(error.message))?;
            if expression != canonical {
                return log("cron expression must be canonical");
            }
            Ok(ScheduleRecord::Cron {
                id: decode_id(object.get("id"))?,
                title,
                prompt: decode_prompt(object, "cron")?,
                expression: expression.to_owned(),
                time_zone: zone.to_owned(),
                scheduled_at: decode_instant(object.get("scheduledAt"))?,
            })
        }
        Some("rrule") => {
            if !exact_keys(
                object,
                &["id", "kind", "title", "prompt", "rrule", "scheduledAt"],
            ) {
                return log(
                    "rrule schedule must contain exactly id, kind, title, prompt, rrule, and scheduledAt",
                );
            }
            let title = decode_stored_title(object.get("title"))?;
            let Some(rrule_text) = decode_str(object, "rrule") else {
                return log("schedule rrule must be a string");
            };
            let normalized = normalize_rrule(rrule_text).map_err(|error| {
                ScheduleLogError::new(format!("invalid schedule rrule: {}", error.message))
            })?;
            if normalized != rrule_text {
                return log("schedule rrule must be normalized");
            }
            Ok(ScheduleRecord::RRule {
                id: decode_id(object.get("id"))?,
                title,
                prompt: decode_prompt(object, "schedule")?,
                rrule: rrule_text.to_owned(),
                scheduled_at: decode_instant(object.get("scheduledAt"))?,
            })
        }
        _ => log(
            "schedule kind must be \"after\", \"at\", \"every\", \"daily\", \"weekly\", \"cron\", or \"rrule\"",
        ),
    }
}

/// Fixed model-facing origin line shared by one-shot and recurring reminder delivery.
const SCHEDULED_MESSAGE_FRAMING: &str = "This is a scheduled message from the user";

/// Render the fixed model framing for one due reminder.
pub fn render_reminder_framing(id: &str, prompt: &str, occurrence_at: &str) -> String {
    [
        "[SCHEDULE REMINDER]".to_owned(),
        SCHEDULED_MESSAGE_FRAMING.to_owned(),
        format!(
            "schedule_id_json: {}",
            serde_json::to_string(id).expect("string JSON")
        ),
        format!("occurrence_at: {occurrence_at}"),
        format!(
            "reminder_prompt_json: {}",
            serde_json::to_string(prompt).expect("string JSON")
        ),
    ]
    .join("\n")
}

/// Render one recurring reminder batch in the supplied order.
pub fn render_recurring_reminder_batch_framing(reminders: &[(String, String, String)]) -> String {
    let payload: Vec<Value> = reminders
        .iter()
        .map(|(id, prompt, occurrence_at)| {
            serde_json::json!({
                "schedule_id": id,
                "occurrence_at": occurrence_at,
                "reminder_prompt": prompt,
            })
        })
        .collect();
    [
        "[SCHEDULE REMINDER BATCH]".to_owned(),
        SCHEDULED_MESSAGE_FRAMING.to_owned(),
        format!(
            "reminders_json: {}",
            serde_json::to_string(&payload).expect("array JSON")
        ),
    ]
    .join("\n")
}

/// Render an instant in the authoritative zone of any timing kind; elapsed and
/// absolute rules use UTC. Output matches Temporal's second-precision,
/// numeric-offset rendering.
pub fn format_schedule_local_time(record: &ScheduleRecord, instant: &str) -> InputResult<String> {
    let zone_name = match record {
        ScheduleRecord::RRule { rrule, .. } => read_rrule(rrule, false)?.time_zone().to_owned(),
        ScheduleRecord::Daily { time_zone, .. }
        | ScheduleRecord::Weekly { time_zone, .. }
        | ScheduleRecord::Cron { time_zone, .. } => time_zone.clone(),
        _ => "UTC".to_owned(),
    };
    let timestamp: jiff::Timestamp = instant.parse().map_err(|_| {
        ScheduleInputError::new(
            ScheduleInputErrorCode::InvalidRule,
            "instant must be a canonical RFC 3339 UTC instant.",
        )
    })?;
    let zone = time_zone(&zone_name)?;
    let local = timestamp.to_zoned_datetime(zone);
    let dt = local.datetime();
    let offset_seconds = local.offset().seconds();
    let sign = if offset_seconds < 0 { '-' } else { '+' };
    let abs = offset_seconds.abs();
    Ok(format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}{:02}:{:02}",
        dt.year(),
        dt.month(),
        dt.day(),
        dt.hour(),
        dt.minute(),
        dt.second(),
        sign,
        abs / 3600,
        (abs % 3600) / 60
    ))
}

/// Timing input accepted by management. This helper is used by exact-key
/// validation in the update module.
pub fn timing_selector_name(timing: &ScheduleTiming) -> &'static str {
    match timing {
        ScheduleTiming::After { .. } => "after_seconds",
        ScheduleTiming::At { .. } => "at",
        ScheduleTiming::Every { .. } => "every_seconds",
        ScheduleTiming::Daily { .. } => "daily",
        ScheduleTiming::Weekly { .. } => "weekly",
        ScheduleTiming::Cron { .. } => "cron",
        ScheduleTiming::Rrule { .. } => "rrule",
    }
}
