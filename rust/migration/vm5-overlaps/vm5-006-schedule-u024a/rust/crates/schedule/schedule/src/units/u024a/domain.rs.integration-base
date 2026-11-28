//! Host task decoding, timing validation, occurrence selection, and reminder framing.

use chrono::{DateTime, Datelike, Duration, TimeZone, Timelike, Utc, Weekday};
use uuid::Uuid;

use super::errors::{InputResult, ScheduleInputError, ScheduleLogError};
use super::types::{ScheduleInputErrorCode, ScheduleRecord};

pub const MIN_EVERY_INTERVAL_SECONDS: u64 = 60;
pub const MAX_TITLE_LENGTH: usize = 120;
pub const REQUIRED_TITLE_MESSAGE: &str = "title is required and must be non-empty after trimming.";

fn input(code: ScheduleInputErrorCode, message: impl Into<String>) -> ScheduleInputError {
    ScheduleInputError::new(code, message)
}

pub fn schedule_title(title: &str) -> InputResult<String> {
    let normalized = title.trim();
    if normalized.is_empty() {
        return Err(input(
            ScheduleInputErrorCode::InvalidPrompt,
            REQUIRED_TITLE_MESSAGE,
        ));
    }
    if normalized.chars().count() > MAX_TITLE_LENGTH {
        return Err(input(
            ScheduleInputErrorCode::InvalidPrompt,
            format!("title must be at most {MAX_TITLE_LENGTH} characters."),
        ));
    }
    Ok(normalized.to_owned())
}

pub fn validate_prompt(prompt: &str) -> InputResult<String> {
    if prompt.is_empty() || prompt.trim() != prompt {
        return Err(input(
            ScheduleInputErrorCode::InvalidPrompt,
            "prompt must be non-empty and already trimmed.",
        ));
    }
    Ok(prompt.to_owned())
}

pub fn decode_stored_title(value: Option<&serde_json::Value>) -> Result<String, ScheduleLogError> {
    let Some(value) = value.and_then(serde_json::Value::as_str) else {
        return Err(ScheduleLogError(REQUIRED_TITLE_MESSAGE.into()));
    };
    if value.trim().is_empty() {
        return Err(ScheduleLogError(REQUIRED_TITLE_MESSAGE.into()));
    }
    if value.chars().count() > MAX_TITLE_LENGTH {
        return Err(ScheduleLogError(format!(
            "title must be at most {MAX_TITLE_LENGTH} characters"
        )));
    }
    if value.trim() != value {
        return Err(ScheduleLogError("title must be a trimmed string".into()));
    }
    Ok(value.to_owned())
}

pub fn decode_id(value: Option<&serde_json::Value>) -> Result<String, ScheduleLogError> {
    let Some(value) = value.and_then(serde_json::Value::as_str) else {
        return Err(ScheduleLogError(
            "schedule id must be a non-empty string without surrounding whitespace".into(),
        ));
    };
    if value.is_empty() || value.trim() != value {
        return Err(ScheduleLogError(
            "schedule id must be a non-empty string without surrounding whitespace".into(),
        ));
    }
    Ok(value.to_owned())
}

pub fn new_schedule_id() -> String {
    Uuid::new_v4().to_string()
}

/// Canonicalize an RFC3339 timestamp to milliseconds UTC with `Z` and no more
/// precision than milliseconds. Four-digit years are enforced.
pub fn canonical_instant(value: &str) -> Result<DateTime<Utc>, ScheduleInputError> {
    let parsed = DateTime::parse_from_rfc3339(value).map_err(|_| input(ScheduleInputErrorCode::InvalidRule, "at must use YYYY-MM-DDTHH:mm:ss with optional 1-3 digit fractional seconds and an explicit Z or numeric offset."))?;
    let utc = parsed.with_timezone(&Utc);
    if !(0..=9999).contains(&utc.year()) {
        return Err(input(
            ScheduleInputErrorCode::TimeOutOfRange,
            "The scheduled time must be representable as a four-digit-year RFC 3339 UTC instant.",
        ));
    }
    Ok(utc)
}

pub fn format_instant(instant: DateTime<Utc>) -> String {
    instant.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()
}

pub fn future_instant(instant: DateTime<Utc>, now: DateTime<Utc>) -> InputResult<String> {
    if !(0..=9999).contains(&instant.year()) {
        return Err(input(
            ScheduleInputErrorCode::TimeOutOfRange,
            "The scheduled time must be representable as a four-digit-year RFC 3339 UTC instant.",
        ));
    }
    if instant <= now {
        return Err(input(
            ScheduleInputErrorCode::NotFuture,
            "The scheduled time must be strictly in the future.",
        ));
    }
    Ok(format_instant(instant))
}

pub fn normalize_clock_time(value: &str, selector: &str) -> InputResult<String> {
    let parts: Vec<&str> = value.split(':').collect();
    if parts.len() != 3 {
        return Err(input(
            ScheduleInputErrorCode::InvalidRule,
            format!(
                "{selector}.time must use HH:mm:ss with optional 1-3 fractional digits, without leap seconds or 24:00."
            ),
        ));
    }
    let hour: u32 = parts[0].parse().ok().filter(|v| *v < 24).ok_or_else(|| input(ScheduleInputErrorCode::InvalidRule, format!("{selector}.time must use HH:mm:ss with optional 1-3 fractional digits, without leap seconds or 24:00.")))?;
    let minute: u32 = parts[1].parse().ok().filter(|v| *v < 60).ok_or_else(|| input(ScheduleInputErrorCode::InvalidRule, format!("{selector}.time must use HH:mm:ss with optional 1-3 fractional digits, without leap seconds or 24:00.")))?;
    let secfrac: Vec<&str> = parts[2].split('.').collect();
    if secfrac.len() > 2 || secfrac[0].len() != 2 {
        return Err(input(
            ScheduleInputErrorCode::InvalidRule,
            format!(
                "{selector}.time must use HH:mm:ss with optional 1-3 fractional digits, without leap seconds or 24:00."
            ),
        ));
    }
    let second: u32 = secfrac[0].parse().ok().filter(|v| *v < 60).ok_or_else(|| input(ScheduleInputErrorCode::InvalidRule, format!("{selector}.time must use HH:mm:ss with optional 1-3 fractional digits, without leap seconds or 24:00.")))?;
    let millis = if secfrac.len() == 2 {
        let frac = secfrac[1];
        if frac.is_empty() || frac.len() > 3 || !frac.bytes().all(|b| b.is_ascii_digit()) {
            return Err(input(
                ScheduleInputErrorCode::InvalidRule,
                format!(
                    "{selector}.time must use HH:mm:ss with optional 1-3 fractional digits, without leap seconds or 24:00."
                ),
            ));
        }
        format!("{:0<3}", frac).parse::<u32>().unwrap()
    } else {
        0
    };
    Ok(format!("{hour:02}:{minute:02}:{second:02}.{millis:03}"))
}

/// Validate and canonicalize one explicit zone. Platform IANA resolution is
/// integration-owned; domain accepts canonical UTC and Area/Location spelling.
pub fn canonicalize_time_zone(value: &str) -> InputResult<String> {
    if value == "UTC" {
        return Ok("UTC".into());
    }
    let valid = value.len() >= 3
        && !value.starts_with('/')
        && !value.ends_with('/')
        && value.split('/').count() == 2
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'/' | b'+'));
    if !valid {
        return Err(input(
            ScheduleInputErrorCode::InvalidTimeZone,
            "time_zone must be UTC or a valid IANA Area/Location name.",
        ));
    }
    Ok(value.to_owned())
}

pub fn normalize_weekdays(weekdays: &[u8]) -> InputResult<Vec<u8>> {
    if weekdays.is_empty() {
        return Err(input(
            ScheduleInputErrorCode::InvalidRule,
            "weekly.weekdays must be a non-empty array of ISO weekday numbers.",
        ));
    }
    let mut unique = Vec::new();
    for weekday in weekdays {
        if !(1..=7).contains(weekday) {
            return Err(input(
                ScheduleInputErrorCode::InvalidRule,
                "Each weekly.weekdays entry must be an integer from 1 (Monday) through 7 (Sunday).",
            ));
        }
        if unique.contains(weekday) {
            return Err(input(
                ScheduleInputErrorCode::InvalidRule,
                format!("weekly.weekdays must not repeat weekday {weekday}."),
            ));
        }
        unique.push(*weekday);
    }
    unique.sort_unstable();
    Ok(unique)
}

/// Create a delayed one-shot record aligned to the decision instant.
pub fn create_after(
    title: &str,
    prompt: &str,
    after_seconds: u64,
    now: DateTime<Utc>,
) -> InputResult<ScheduleRecord> {
    if after_seconds == 0 {
        return Err(input(
            ScheduleInputErrorCode::InvalidRule,
            "afterSeconds must be a positive safe integer",
        ));
    }
    let target = now + Duration::seconds(after_seconds as i64);
    Ok(ScheduleRecord::After {
        id: new_schedule_id(),
        title: schedule_title(title)?,
        prompt: validate_prompt(prompt)?,
        after_seconds,
        scheduled_at: future_instant(target, now)?,
    })
}

pub fn create_at(
    title: &str,
    prompt: &str,
    at: &str,
    now: DateTime<Utc>,
) -> InputResult<ScheduleRecord> {
    Ok(ScheduleRecord::At {
        id: new_schedule_id(),
        title: schedule_title(title)?,
        prompt: validate_prompt(prompt)?,
        scheduled_at: future_instant(canonical_instant(at)?, now)?,
    })
}

pub fn create_every(
    title: &str,
    prompt: &str,
    every_seconds: u64,
    now: DateTime<Utc>,
) -> InputResult<ScheduleRecord> {
    if every_seconds < MIN_EVERY_INTERVAL_SECONDS {
        return Err(input(
            ScheduleInputErrorCode::InvalidRule,
            format!("everySeconds must be a safe integer of at least {MIN_EVERY_INTERVAL_SECONDS}"),
        ));
    }
    let target = now + Duration::seconds(every_seconds as i64);
    Ok(ScheduleRecord::Every {
        id: new_schedule_id(),
        title: schedule_title(title)?,
        prompt: validate_prompt(prompt)?,
        every_seconds,
        scheduled_at: future_instant(target, now)?,
    })
}

fn local_candidate(day: chrono::NaiveDate, time: &str) -> InputResult<DateTime<Utc>> {
    let normalized = normalize_clock_time(time, "daily")?;
    let naive_date = day.and_time(chrono::NaiveTime::parse_from_str(&normalized, "%H:%M:%S%.3f").map_err(|_| input(ScheduleInputErrorCode::InvalidRule, "daily.time must use HH:mm:ss with optional 1-3 fractional digits, without leap seconds or 24:00."))?);
    Ok(Utc.from_utc_datetime(&naive_date))
}

pub fn create_daily(
    title: &str,
    prompt: &str,
    time: &str,
    time_zone: &str,
    now: DateTime<Utc>,
) -> InputResult<ScheduleRecord> {
    let time = normalize_clock_time(time, "daily")?;
    let zone = canonicalize_time_zone(time_zone)?;
    let mut day = now.date_naive();
    let mut target = local_candidate(day, &time)?;
    if target <= now {
        day += Duration::days(1);
        target = local_candidate(day, &time)?;
    }
    Ok(ScheduleRecord::Daily {
        id: new_schedule_id(),
        title: schedule_title(title)?,
        prompt: validate_prompt(prompt)?,
        time,
        time_zone: zone,
        scheduled_at: future_instant(target, now)?,
    })
}

pub fn create_weekly(
    title: &str,
    prompt: &str,
    time: &str,
    time_zone: &str,
    weekdays: &[u8],
    now: DateTime<Utc>,
) -> InputResult<ScheduleRecord> {
    let time = normalize_clock_time(time, "weekly")?;
    let zone = canonicalize_time_zone(time_zone)?;
    let weekdays = normalize_weekdays(weekdays)?;
    let mut target = None;
    for ahead in 0..=14 {
        let day = now.date_naive() + Duration::days(ahead);
        let iso = day.weekday().number_from_monday() as u8;
        if !weekdays.contains(&iso) {
            continue;
        }
        let candidate = local_candidate(day, &time)?;
        if candidate > now {
            target = Some(candidate);
            break;
        }
    }
    let target = target.ok_or_else(|| {
        input(
            ScheduleInputErrorCode::InvalidRule,
            "weekly rule has no future occurrence",
        )
    })?;
    Ok(ScheduleRecord::Weekly {
        id: new_schedule_id(),
        title: schedule_title(title)?,
        prompt: validate_prompt(prompt)?,
        time,
        time_zone: zone,
        weekdays,
        scheduled_at: future_instant(target, now)?,
    })
}

fn parse_cron_field(field: &str, min: u32, max: u32) -> InputResult<Vec<u32>> {
    let mut values = Vec::new();
    for part in field.split(',') {
        if part == "*" {
            values.extend(min..=max);
            continue;
        }
        let (range, step) = part
            .split_once('/')
            .map(|(r, s)| (r, s.parse::<u32>().ok()))
            .unwrap_or((part, None));
        if matches!(step, Some(0)) {
            return Err(input(
                ScheduleInputErrorCode::InvalidRule,
                "cron step must be positive",
            ));
        }
        let (start, end) = if range == "*" {
            (min, max)
        } else if let Some((a, b)) = range.split_once('-') {
            (
                a.parse()
                    .ok()
                    .filter(|v| (min..=max).contains(v))
                    .ok_or_else(|| {
                        input(
                            ScheduleInputErrorCode::InvalidRule,
                            "cron field value is out of range",
                        )
                    })?,
                b.parse()
                    .ok()
                    .filter(|v| (min..=max).contains(v))
                    .ok_or_else(|| {
                        input(
                            ScheduleInputErrorCode::InvalidRule,
                            "cron field value is out of range",
                        )
                    })?,
            )
        } else {
            let one = range
                .parse()
                .ok()
                .filter(|v| (min..=max).contains(v))
                .ok_or_else(|| {
                    input(
                        ScheduleInputErrorCode::InvalidRule,
                        "cron field value is out of range",
                    )
                })?;
            (one, one)
        };
        if start > end {
            return Err(input(
                ScheduleInputErrorCode::InvalidRule,
                "cron range start must not exceed end",
            ));
        }
        let step = step.unwrap_or(1);
        let mut value = start;
        while value <= end {
            values.push(value);
            value += step;
        }
    }
    values.sort_unstable();
    values.dedup();
    if values.is_empty() {
        return Err(input(
            ScheduleInputErrorCode::InvalidRule,
            "cron field selects no values",
        ));
    }
    Ok(values)
}

/// Canonical five-field cron validation; day-of-week accepts 0-6 plus 7 as Sunday.
pub fn validate_cron(expression: &str) -> InputResult<String> {
    let fields: Vec<&str> = expression.split_whitespace().collect();
    if fields.len() != 5 {
        return Err(input(
            ScheduleInputErrorCode::InvalidRule,
            "cron.expression must contain exactly five fields: minute hour day-of-month month day-of-week.",
        ));
    }
    parse_cron_field(fields[0], 0, 59)?;
    parse_cron_field(fields[1], 0, 23)?;
    parse_cron_field(fields[2], 1, 31)?;
    parse_cron_field(fields[3], 1, 12)?;
    parse_cron_field(fields[4], 0, 7)?;
    Ok(fields.join(" "))
}

fn cron_next(expression: &str, after: DateTime<Utc>) -> InputResult<DateTime<Utc>> {
    let canonical = validate_cron(expression)?;
    let fields: Vec<&str> = canonical.split_whitespace().collect();
    let minutes = parse_cron_field(fields[0], 0, 59)?;
    let hours = parse_cron_field(fields[1], 0, 23)?;
    let dom = parse_cron_field(fields[2], 1, 31)?;
    let months = parse_cron_field(fields[3], 1, 12)?;
    let dow = parse_cron_field(fields[4], 0, 7)?;
    let mut candidate = after + Duration::minutes(1);
    candidate = candidate
        .with_second(0)
        .and_then(|v| v.with_nanosecond(0))
        .unwrap();
    // Bounded scan: five years minute resolution is excessive. Fast-forward days
    // and only minute scan matching dates; malformed dom/month pairs terminate.
    for _ in 0..(366 * 5) {
        let month = candidate.month();
        let day = candidate.day();
        let weekday = candidate.weekday().num_days_from_sunday();
        let dom_match = dom.contains(&day);
        let dow_match = dow.contains(&weekday) || (weekday == 0 && dow.contains(&7));
        // Standard Vixie cron OR semantics when both fields are restricted.
        let dom_restricted = fields[2] != "*";
        let dow_restricted = fields[4] != "*";
        let day_match = if dom_restricted && dow_restricted {
            dom_match || dow_match
        } else {
            dom_match && dow_match
        };
        if months.contains(&month) && day_match {
            for hour in &hours {
                for minute in &minutes {
                    if let Some(time) = candidate
                        .date_naive()
                        .and_hms_opt(*hour, *minute, 0)
                        .map(|dt| Utc.from_utc_datetime(&dt))
                    {
                        if time > after {
                            return Ok(time);
                        }
                    }
                }
            }
        }
        candidate = (candidate.date_naive() + Duration::days(1))
            .and_hms_opt(0, 0, 0)
            .map(|dt| Utc.from_utc_datetime(&dt))
            .unwrap();
    }
    Err(input(
        ScheduleInputErrorCode::InvalidRule,
        "cron rule has no occurrence within five years",
    ))
}

pub fn create_cron(
    title: &str,
    prompt: &str,
    expression: &str,
    time_zone: &str,
    now: DateTime<Utc>,
) -> InputResult<ScheduleRecord> {
    let expression = validate_cron(expression)?;
    let zone = canonicalize_time_zone(time_zone)?;
    let target = cron_next(&expression, now)?;
    Ok(ScheduleRecord::Cron {
        id: new_schedule_id(),
        title: schedule_title(title)?,
        prompt: validate_prompt(prompt)?,
        expression,
        time_zone: zone,
        scheduled_at: future_instant(target, now)?,
    })
}

/// Latest-only recurring decision: choose the latest due occurrence and first
/// later committed target. Missed backlog is never replayed.
pub fn advance_recurring(
    record: &mut ScheduleRecord,
    accepted_at: DateTime<Utc>,
) -> InputResult<bool> {
    let due = canonical_instant(record.scheduled_at()).map_err(|e| e)? <= accepted_at;
    if !due {
        return Ok(false);
    }
    match record.clone() {
        ScheduleRecord::Every { every_seconds, .. } => {
            let interval = Duration::seconds(every_seconds as i64);
            let mut next = canonical_instant(record.scheduled_at()).unwrap();
            while next <= accepted_at {
                next += interval;
            }
            record.set_scheduled_at(format_instant(next));
        }
        ScheduleRecord::Daily { time, .. } => {
            let mut next = canonical_instant(record.scheduled_at()).unwrap();
            while next <= accepted_at {
                next = local_candidate(next.date_naive() + Duration::days(1), &time)?;
            }
            record.set_scheduled_at(format_instant(next));
        }
        ScheduleRecord::Weekly { time, weekdays, .. } => {
            let mut next = canonical_instant(record.scheduled_at()).unwrap();
            while next <= accepted_at {
                let mut found = None;
                for ahead in 1..=8 {
                    let day = next.date_naive() + Duration::days(ahead);
                    if weekdays.contains(&(day.weekday().number_from_monday() as u8)) {
                        found = Some(local_candidate(day, &time)?);
                        break;
                    }
                }
                next = found.ok_or_else(|| {
                    input(
                        ScheduleInputErrorCode::InvalidRule,
                        "weekly rule has no future occurrence",
                    )
                })?;
            }
            record.set_scheduled_at(format_instant(next));
        }
        ScheduleRecord::Cron { expression, .. } => {
            let mut next = canonical_instant(record.scheduled_at()).unwrap();
            while next <= accepted_at {
                next = cron_next(&expression, next)?;
            }
            record.set_scheduled_at(format_instant(next));
        }
        ScheduleRecord::RRule { .. } => {
            return Err(input(
                ScheduleInputErrorCode::InvalidRule,
                "rrule evaluation is not available in this runtime facade",
            ));
        }
        _ => return Ok(false),
    }
    Ok(true)
}

pub fn weekday_name(day: Weekday) -> &'static str {
    match day {
        Weekday::Mon => "Monday",
        Weekday::Tue => "Tuesday",
        Weekday::Wed => "Wednesday",
        Weekday::Thu => "Thursday",
        Weekday::Fri => "Friday",
        Weekday::Sat => "Saturday",
        Weekday::Sun => "Sunday",
    }
}
