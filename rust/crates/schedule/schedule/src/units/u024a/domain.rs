//! Host task decoding, timing validation, occurrence selection, and reminder
//! framing, ported from `packages/schedule/schedule/src/domain.ts`.

use dsh_prelude::serde_json;
use crate::units::u024a::cron::Cron;
use crate::units::u024a::instant::{
    InstantRejection, InstantResult, LocalCalendarResult, LocalCalendarTime,
    MAX_FOUR_DIGIT_YEAR_MS, MIN_FOUR_DIGIT_YEAR_MS, PlainDate, format_four_digit_year_instant,
    format_instant, four_digit_year_epoch, is_four_digit_year_instant, parse_local_calendar,
    parse_offset_instant, wall_epoch,
};
use crate::units::u024a::recurrence::RecurrenceResult;
use crate::units::u024a::rrule::RRule;
use crate::units::u024a::types::{
    AfterScheduleRecord, AtScheduleRecord, CronScheduleRecord, DailyScheduleRecord,
    EveryScheduleRecord, RRuleScheduleRecord, ScheduleInputErrorCode, ScheduleRecord,
    WeeklyScheduleRecord,
};
use crate::units::u024a::zone::{
    TimeZoneRejection, TimeZoneResult, canonicalize_time_zone as canonicalize_shared, local_date,
    resolve_local_instant,
};

/// Minimum supported fixed-rate interval.
pub const MIN_EVERY_INTERVAL_SECONDS: i64 = 60;

/// Maximum stored task title length.
pub const MAX_TITLE_LENGTH: usize = 120;

/// Stable diagnostic for a title that is missing or empty after trimming.
pub const REQUIRED_TITLE_MESSAGE: &str = "title is required and must be non-empty after trimming.";

const NON_CANONICAL_INSTANT_MESSAGE: &str =
    "scheduledAt must be a canonical four-digit-year RFC 3339 UTC instant";

/// Schedule failure vocabulary: durable-log corruption or stable input errors.
#[derive(Debug, Clone, PartialEq)]
pub enum ScheduleFailure {
    /// `ScheduleLogError` — code `corrupt_schedule_log`.
    Log(String),
    /// `ScheduleInputError` — stable public code and diagnostic.
    Input { code: &'static str, message: String },
}

impl ScheduleFailure {
    pub fn log(message: impl Into<String>) -> Self {
        ScheduleFailure::Log(message.into())
    }

    pub fn input(code: ScheduleInputErrorCode, message: impl Into<String>) -> Self {
        ScheduleFailure::Input {
            code: code.as_str(),
            message: message.into(),
        }
    }

    pub fn code(&self) -> &'static str {
        match self {
            ScheduleFailure::Log(_) => "corrupt_schedule_log",
            ScheduleFailure::Input { code, .. } => code,
        }
    }

    pub fn message(&self) -> &str {
        match self {
            ScheduleFailure::Log(message) => message,
            ScheduleFailure::Input { message, .. } => message,
        }
    }
}

impl std::fmt::Display for ScheduleFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.message())
    }
}

impl std::error::Error for ScheduleFailure {}

/// One latest-only recurring decision derived without enumerating a backlog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecurringOccurrence {
    /// Latest occurrence due at the decision time.
    pub occurrence_at: String,
    /// First eligible target after the decision, or exhaustion.
    pub next_scheduled_at: Option<String>,
}

/// Narrow an unknown value to a non-array object.
pub fn is_record(value: &serde_json::Value) -> bool {
    value.is_object()
}

/// Require exactly the named durable object keys.
pub fn has_exact_keys(
    value: &serde_json::Map<String, serde_json::Value>,
    expected: &[&str],
) -> bool {
    expected.iter().all(|key| value.contains_key(*key))
        && value.keys().all(|key| expected.contains(&key.as_str()))
}

/// Validate the title supplied at creation.
pub fn schedule_title(title: &str) -> Result<String, ScheduleFailure> {
    if title.trim().is_empty() {
        return Err(ScheduleFailure::input(
            ScheduleInputErrorCode::InvalidPrompt,
            REQUIRED_TITLE_MESSAGE,
        ));
    }
    let normalized = title.trim();
    if normalized.chars().count() > MAX_TITLE_LENGTH {
        return Err(ScheduleFailure::input(
            ScheduleInputErrorCode::InvalidPrompt,
            format!("title must be at most {MAX_TITLE_LENGTH} characters."),
        ));
    }
    Ok(normalized.to_owned())
}

/// Validate one required stored title at the durable boundary.
pub fn decode_stored_title(value: &serde_json::Value) -> Result<String, ScheduleFailure> {
    let Some(text) = value.as_str() else {
        return Err(ScheduleFailure::log(REQUIRED_TITLE_MESSAGE));
    };
    if text.trim().is_empty() {
        return Err(ScheduleFailure::log(REQUIRED_TITLE_MESSAGE));
    }
    if text.chars().count() > MAX_TITLE_LENGTH {
        return Err(ScheduleFailure::log(format!(
            "title must be at most {MAX_TITLE_LENGTH} characters"
        )));
    }
    if text.trim() != text {
        return Err(ScheduleFailure::log("title must be a trimmed string"));
    }
    Ok(text.to_owned())
}

/// Decode the required stored title of one durable Host record, then require its exact key set.
fn decode_record_title(
    value: &serde_json::Map<String, serde_json::Value>,
    expected: &[&str],
    message: &str,
) -> Result<String, ScheduleFailure> {
    let title = decode_stored_title(value.get("title").unwrap_or(&serde_json::Value::Null))?;
    if !has_exact_keys(value, expected) {
        return Err(ScheduleFailure::log(message));
    }
    Ok(title)
}

/// Validate one stable task id at the durable boundary.
pub fn decode_id(value: &serde_json::Value) -> Result<String, ScheduleFailure> {
    match value.as_str() {
        Some(text) if !text.is_empty() && text.trim() == text => Ok(text.to_owned()),
        _ => Err(ScheduleFailure::log(
            "schedule id must be a non-empty string without surrounding whitespace",
        )),
    }
}

/// Validate one canonical four-digit-year UTC instant at the durable boundary.
pub fn decode_instant(value: &serde_json::Value) -> Result<String, ScheduleFailure> {
    let Some(text) = value.as_str() else {
        return Err(ScheduleFailure::log(NON_CANONICAL_INSTANT_MESSAGE));
    };
    match four_digit_year_epoch(text) {
        InstantResult::Accepted { .. } => Ok(text.to_owned()),
        InstantResult::Rejected { reason } => Err(ScheduleFailure::log(instant_diagnostic(reason))),
    }
}

fn instant_diagnostic(reason: InstantRejection) -> &'static str {
    match reason {
        InstantRejection::NotACalendarDate => "scheduledAt is not a real UTC calendar instant",
        _ => NON_CANONICAL_INSTANT_MESSAGE,
    }
}

fn time_zone_error(reason: TimeZoneRejection) -> ScheduleFailure {
    match reason {
        TimeZoneRejection::NotCanonicalShape => ScheduleFailure::input(
            ScheduleInputErrorCode::InvalidTimeZone,
            "time_zone must resolve to UTC or an IANA Area/Location name.",
        ),
        _ => ScheduleFailure::input(
            ScheduleInputErrorCode::InvalidTimeZone,
            "time_zone must be UTC or a valid IANA Area/Location name.",
        ),
    }
}

/// Validate and canonicalize one raw IANA time-zone selector.
pub fn canonicalize_time_zone(value: &str) -> Result<String, ScheduleFailure> {
    match canonicalize_shared(value) {
        TimeZoneResult::Accepted { time_zone } => Ok(time_zone),
        TimeZoneResult::Rejected { reason } => Err(time_zone_error(reason)),
    }
}

fn parse_local_at(date: &str, time: &str) -> Result<LocalCalendarTime, ScheduleFailure> {
    match parse_local_calendar(date, time) {
        LocalCalendarResult::Accepted { time } => Ok(time),
        LocalCalendarResult::Rejected { reason } => {
            let message = match reason {
                crate::units::u024a::instant::LocalCalendarRejection::Malformed => {
                    "Local at requires date YYYY-MM-DD and time HH:mm:ss with optional one-to-three digit milliseconds."
                }
                crate::units::u024a::instant::LocalCalendarRejection::NotACalendarDate => {
                    "The at value must be a real ISO calendar date and time."
                }
                crate::units::u024a::instant::LocalCalendarRejection::OutOfRange => {
                    "The local at value must be a real ISO calendar date and time."
                }
            };
            Err(ScheduleFailure::input(
                ScheduleInputErrorCode::InvalidRule,
                message,
            ))
        }
    }
}

/// Resolve a local one-shot, rejecting nonexistent wall-clock times.
fn resolve_local_at(parts: LocalCalendarTime, time_zone: &str) -> Result<i64, ScheduleFailure> {
    match resolve_local_instant(parts, time_zone) {
        Some(target) => Ok(target),
        None => Err(ScheduleFailure::input(
            ScheduleInputErrorCode::InvalidRule,
            "The local at time does not exist in the selected time zone.",
        )),
    }
}

/// Require a safe, representable, strictly future UTC target.
pub fn future_instant(epoch: i64, now: i64) -> Result<String, ScheduleFailure> {
    let Some(instant) = format_four_digit_year_instant(epoch) else {
        return Err(ScheduleFailure::input(
            ScheduleInputErrorCode::TimeOutOfRange,
            "The scheduled time must be representable as a four-digit-year RFC 3339 UTC instant.",
        ));
    };
    if epoch <= now {
        return Err(ScheduleFailure::input(
            ScheduleInputErrorCode::NotFuture,
            "The scheduled time must be strictly in the future.",
        ));
    }
    Ok(instant)
}

/// Parse a strict RFC 3339 instant whose numeric offset is part of the input.
fn parse_at_offset_instant(value: &str) -> Result<i64, ScheduleFailure> {
    match parse_offset_instant(value) {
        InstantResult::Accepted { epoch } => Ok(epoch),
        InstantResult::Rejected { reason } => {
            let message = match reason {
                InstantRejection::NotRfc3339 => {
                    "at must use YYYY-MM-DDTHH:mm:ss with optional 1-3 digit fractional seconds and an explicit Z or numeric offset."
                }
                InstantRejection::InvalidNumericOffset => "The at numeric offset is invalid.",
                _ => "The at value must be a real ISO calendar date and time.",
            };
            Err(ScheduleFailure::input(
                ScheduleInputErrorCode::InvalidRule,
                message,
            ))
        }
    }
}

/// A JSON number as a safe integer, mirroring `Number.isSafeInteger` semantics:
/// integral finite doubles inside ±2^53 are accepted, as are integer-typed values.
pub fn safe_integer(value: &serde_json::Value) -> Option<i64> {
    const MAX_SAFE: i64 = 9_007_199_254_740_991;
    match value {
        serde_json::Value::Number(number) => {
            if let Some(int) = number.as_i64() {
                return (int.abs() <= MAX_SAFE).then_some(int);
            }
            if let Some(int) = number.as_u64() {
                return (int <= MAX_SAFE as u64).then_some(int as i64);
            }
            if let Some(float) = number.as_f64() {
                if float.fract() == 0.0 && float.abs() <= MAX_SAFE as f64 {
                    return Some(float as i64);
                }
            }
            None
        }
        _ => None,
    }
}

fn decode_prompt(value: &serde_json::Value, kind: &str) -> Result<String, ScheduleFailure> {
    match value.as_str() {
        Some(prompt) if !prompt.is_empty() && prompt.trim() == prompt => Ok(prompt.to_owned()),
        _ => Err(ScheduleFailure::log(format!(
            "{kind} prompt must be non-empty and already trimmed"
        ))),
    }
}

fn object<'a>(
    value: &'a serde_json::Value,
) -> Result<&'a serde_json::Map<String, serde_json::Value>, ScheduleFailure> {
    value
        .as_object()
        .ok_or_else(|| ScheduleFailure::log("schedule record must be an object"))
}

fn decode_after_record(
    value: &serde_json::Map<String, serde_json::Value>,
) -> Result<AfterScheduleRecord, ScheduleFailure> {
    let title = decode_record_title(
        value,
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
    let prompt = decode_prompt(
        value.get("prompt").unwrap_or(&serde_json::Value::Null),
        "after",
    )?;
    let after_seconds = safe_integer(
        value
            .get("afterSeconds")
            .unwrap_or(&serde_json::Value::Null),
    )
    .filter(|seconds| *seconds > 0)
    .ok_or_else(|| ScheduleFailure::log("afterSeconds must be a positive safe integer"))?;
    Ok(AfterScheduleRecord {
        id: decode_id(value.get("id").unwrap_or(&serde_json::Value::Null))?,
        kind: "after".to_owned(),
        title,
        prompt,
        after_seconds,
        scheduled_at: decode_instant(value.get("scheduledAt").unwrap_or(&serde_json::Value::Null))?,
    })
}

fn decode_at_record(
    value: &serde_json::Map<String, serde_json::Value>,
) -> Result<AtScheduleRecord, ScheduleFailure> {
    let title = decode_record_title(
        value,
        &["id", "kind", "title", "prompt", "scheduledAt"],
        "at schedule must contain exactly id, kind, title, prompt, and scheduledAt",
    )?;
    let prompt = decode_prompt(
        value.get("prompt").unwrap_or(&serde_json::Value::Null),
        "at",
    )?;
    Ok(AtScheduleRecord {
        id: decode_id(value.get("id").unwrap_or(&serde_json::Value::Null))?,
        kind: "at".to_owned(),
        title,
        prompt,
        scheduled_at: decode_instant(value.get("scheduledAt").unwrap_or(&serde_json::Value::Null))?,
    })
}

fn decode_every_record(
    value: &serde_json::Map<String, serde_json::Value>,
) -> Result<EveryScheduleRecord, ScheduleFailure> {
    let title = decode_record_title(
        value,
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
    let prompt = decode_prompt(
        value.get("prompt").unwrap_or(&serde_json::Value::Null),
        "every",
    )?;
    let seconds_value = value
        .get("everySeconds")
        .unwrap_or(&serde_json::Value::Null);
    let every_seconds = safe_integer(seconds_value)
        .filter(|seconds| *seconds >= MIN_EVERY_INTERVAL_SECONDS)
        .filter(|seconds| {
            seconds
                .checked_mul(1_000)
                .is_some_and(|ms| ms.abs() <= 9_007_199_254_740_991)
        })
        .ok_or_else(|| {
            ScheduleFailure::log(format!(
                "everySeconds must be a safe integer of at least {MIN_EVERY_INTERVAL_SECONDS}"
            ))
        })?;
    Ok(EveryScheduleRecord {
        id: decode_id(value.get("id").unwrap_or(&serde_json::Value::Null))?,
        kind: "every".to_owned(),
        title,
        prompt,
        every_seconds,
        scheduled_at: decode_instant(value.get("scheduledAt").unwrap_or(&serde_json::Value::Null))?,
    })
}

/// Parse one strict local clock time shared by the wall-clock selectors.
/// Returns `(hour, minute, second, millisecond)` and the normalized `HH:mm:ss.SSS` text.
pub fn local_clock_time(
    value: &str,
    selector: &str,
) -> Result<(LocalCalendarTime, String), ScheduleFailure> {
    let bytes = value.as_bytes();
    let shape = (value.len() == 8 || (value.len() >= 10 && value.len() <= 12))
        && bytes.get(2) == Some(&b':')
        && bytes.get(5) == Some(&b':');
    let digits = |range: std::ops::Range<usize>| {
        range
            .clone()
            .all(|index| bytes.get(index).is_some_and(|byte| byte.is_ascii_digit()))
    };
    let valid_shape = shape
        && digits(0..2)
        && digits(3..5)
        && digits(6..8)
        && if value.len() > 8 {
            bytes.get(8) == Some(&b'.') && digits(9..value.len())
        } else {
            true
        };
    if !valid_shape {
        return Err(ScheduleFailure::input(
            ScheduleInputErrorCode::InvalidRule,
            format!(
                "{selector}.time must use HH:mm:ss with optional 1-3 fractional digits, without leap seconds or 24:00."
            ),
        ));
    }
    let hour: u8 = value[0..2].parse().unwrap_or(24);
    let minute: u8 = value[3..5].parse().unwrap_or(60);
    let second: u8 = value[6..8].parse().unwrap_or(60);
    if hour > 23 || minute > 59 || second > 59 {
        return Err(ScheduleFailure::input(
            ScheduleInputErrorCode::InvalidRule,
            format!(
                "{selector}.time must use HH:mm:ss with optional 1-3 fractional digits, without leap seconds or 24:00."
            ),
        ));
    }
    let millisecond: u16 = if value.len() > 8 {
        format!("{:0<3}", &value[9..]).parse().unwrap_or(0)
    } else {
        0
    };
    let normalized = format!("{hour:02}:{minute:02}:{second:02}.{millisecond:03}");
    Ok((
        LocalCalendarTime {
            year: 2000,
            month: 1,
            day: 1,
            hour,
            minute,
            second,
            millisecond,
        },
        normalized,
    ))
}

fn daily_time(value: &str) -> Result<(LocalCalendarTime, String), ScheduleFailure> {
    local_clock_time(value, "daily")
}

/// Parse one strict local clock time accepted by the weekly selector.
pub fn weekly_time(value: &str) -> Result<(LocalCalendarTime, String), ScheduleFailure> {
    local_clock_time(value, "weekly")
}

fn rethrow_log_error(failure: ScheduleFailure) -> ScheduleFailure {
    ScheduleFailure::log(failure.message().to_owned())
}

fn decode_daily_record(
    value: &serde_json::Map<String, serde_json::Value>,
) -> Result<DailyScheduleRecord, ScheduleFailure> {
    let title = decode_record_title(
        value,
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
    let prompt = decode_prompt(
        value.get("prompt").unwrap_or(&serde_json::Value::Null),
        "daily",
    )?;
    let time = value
        .get("time")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let time_zone = value
        .get("timeZone")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let (Some(time), Some(time_zone)) = (time, time_zone) else {
        return Err(ScheduleFailure::log(
            "daily time and timeZone must be strings",
        ));
    };
    let (_, normalized) = daily_time(&time).map_err(rethrow_log_error)?;
    canonicalize_time_zone(&time_zone).map_err(rethrow_log_error)?;
    if time != normalized {
        return Err(ScheduleFailure::log(
            "daily time must be normalized to HH:mm:ss.SSS",
        ));
    }
    Ok(DailyScheduleRecord {
        id: decode_id(value.get("id").unwrap_or(&serde_json::Value::Null))?,
        kind: "daily".to_owned(),
        title,
        prompt,
        time,
        time_zone,
        scheduled_at: decode_instant(value.get("scheduledAt").unwrap_or(&serde_json::Value::Null))?,
    })
}

/// Normalize the explicit ISO weekday set of one weekly rule.
pub fn normalize_weekdays(value: &serde_json::Value) -> Result<Vec<i64>, ScheduleFailure> {
    let Some(list) = value.as_array() else {
        return Err(ScheduleFailure::input(
            ScheduleInputErrorCode::InvalidRule,
            "weekly.weekdays must be a non-empty array of ISO weekday numbers.",
        ));
    };
    if list.is_empty() {
        return Err(ScheduleFailure::input(
            ScheduleInputErrorCode::InvalidRule,
            "weekly.weekdays must be a non-empty array of ISO weekday numbers.",
        ));
    }
    let mut unique: Vec<i64> = Vec::new();
    for entry in list {
        let weekday = safe_integer(entry).filter(|day| (1..=7).contains(day)).ok_or_else(|| {
            ScheduleFailure::input(
                ScheduleInputErrorCode::InvalidRule,
                "Each weekly.weekdays entry must be an integer from 1 (Monday) through 7 (Sunday).",
            )
        })?;
        if unique.contains(&weekday) {
            return Err(ScheduleFailure::input(
                ScheduleInputErrorCode::InvalidRule,
                format!("weekly.weekdays must not repeat weekday {weekday}."),
            ));
        }
        unique.push(weekday);
    }
    unique.sort_unstable();
    Ok(unique)
}

fn decode_weekly_record(
    value: &serde_json::Map<String, serde_json::Value>,
) -> Result<WeeklyScheduleRecord, ScheduleFailure> {
    let title = decode_record_title(
        value,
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
    let prompt = decode_prompt(
        value.get("prompt").unwrap_or(&serde_json::Value::Null),
        "weekly",
    )?;
    let time = value
        .get("time")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let time_zone = value
        .get("timeZone")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let (Some(time), Some(time_zone)) = (time, time_zone) else {
        return Err(ScheduleFailure::log(
            "weekly time and timeZone must be strings",
        ));
    };
    canonicalize_time_zone(&time_zone).map_err(rethrow_log_error)?;
    let (_, normalized) = weekly_time(&time).map_err(rethrow_log_error)?;
    if time != normalized {
        return Err(ScheduleFailure::log(
            "weekly time must be normalized to HH:mm:ss.SSS",
        ));
    }
    let stored = value
        .get("weekdays")
        .cloned()
        .unwrap_or(serde_json::Value::Null);
    let weekdays = normalize_weekdays(&stored).map_err(rethrow_log_error)?;
    let stored_list = stored.as_array().cloned().unwrap_or_default();
    let stored_ints: Vec<i64> = stored_list.iter().filter_map(safe_integer).collect();
    if stored_ints.len() != weekdays.len()
        || weekdays
            .iter()
            .enumerate()
            .any(|(index, day)| stored_ints.get(index) != Some(day))
    {
        return Err(ScheduleFailure::log(
            "weekly weekdays must be normalized to unique ascending ISO weekday numbers",
        ));
    }
    Ok(WeeklyScheduleRecord {
        id: decode_id(value.get("id").unwrap_or(&serde_json::Value::Null))?,
        kind: "weekly".to_owned(),
        title,
        prompt,
        time,
        time_zone,
        weekdays,
        scheduled_at: decode_instant(value.get("scheduledAt").unwrap_or(&serde_json::Value::Null))?,
    })
}

fn decode_cron_record(
    value: &serde_json::Map<String, serde_json::Value>,
) -> Result<CronScheduleRecord, ScheduleFailure> {
    let title = decode_record_title(
        value,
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
    let prompt = decode_prompt(
        value.get("prompt").unwrap_or(&serde_json::Value::Null),
        "cron",
    )?;
    let expression = value
        .get("expression")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let time_zone = value
        .get("timeZone")
        .and_then(|v| v.as_str())
        .map(str::to_owned);
    let (Some(expression), Some(time_zone)) = (expression, time_zone) else {
        return Err(ScheduleFailure::log(
            "cron expression and timeZone must be strings",
        ));
    };
    canonicalize_time_zone(&time_zone).map_err(rethrow_log_error)?;
    let canonical = canonicalize_cron_expression(&expression).map_err(rethrow_log_error)?;
    if expression != canonical {
        return Err(ScheduleFailure::log("cron expression must be canonical"));
    }
    Ok(CronScheduleRecord {
        id: decode_id(value.get("id").unwrap_or(&serde_json::Value::Null))?,
        kind: "cron".to_owned(),
        title,
        prompt,
        expression,
        time_zone,
        scheduled_at: decode_instant(value.get("scheduledAt").unwrap_or(&serde_json::Value::Null))?,
    })
}

/// Decode one of the seven current Host timing records without recomputing its committed occurrence.
pub fn decode_schedule_record(
    value: &serde_json::Value,
) -> Result<ScheduleRecord, ScheduleFailure> {
    let object = object(value)?;
    match value.get("kind").and_then(|kind| kind.as_str()) {
        Some("after") => Ok(ScheduleRecord::After(decode_after_record(object)?)),
        Some("at") => Ok(ScheduleRecord::At(decode_at_record(object)?)),
        Some("every") => Ok(ScheduleRecord::Every(decode_every_record(object)?)),
        Some("daily") => Ok(ScheduleRecord::Daily(decode_daily_record(object)?)),
        Some("weekly") => Ok(ScheduleRecord::Weekly(decode_weekly_record(object)?)),
        Some("cron") => Ok(ScheduleRecord::Cron(decode_cron_record(object)?)),
        Some("rrule") => Ok(ScheduleRecord::RRule(decode_rrule_schedule_record(value)?)),
        _ => Err(ScheduleFailure::log(
            "schedule kind must be \"after\", \"at\", \"every\", \"daily\", \"weekly\", \"cron\", or \"rrule\"",
        )),
    }
}

/// Resolve one fixed-rate decision without enumerating missed occurrences.
pub fn resolve_every_occurrence(
    every_seconds: i64,
    scheduled_at: &str,
    accepted_at: i64,
) -> Result<RecurringOccurrence, ScheduleFailure> {
    let target = parse_canonical(scheduled_at);
    let interval = every_seconds * 1_000;
    if !is_four_digit_year_instant(accepted_at) {
        return Err(ScheduleFailure::log(
            "every acceptedAt must be a representable four-digit-year instant",
        ));
    }
    if interval <= 0 {
        return Err(ScheduleFailure::log(
            "every interval milliseconds must be a positive safe integer",
        ));
    }
    if accepted_at < target {
        return Err(ScheduleFailure::log(
            "every dispatch cannot precede the active scheduledAt",
        ));
    }
    let steps = (accepted_at - target) / interval;
    let occurrence = target + steps * interval;
    if occurrence < target || occurrence > accepted_at {
        return Err(ScheduleFailure::log(
            "every occurrence arithmetic must stay within the accepted interval",
        ));
    }
    let occurrence_at = format_instant(occurrence);
    let next = occurrence + interval;
    Ok(RecurringOccurrence {
        occurrence_at,
        next_scheduled_at: if is_four_digit_year_instant(next) {
            Some(format_instant(next))
        } else {
            None
        },
    })
}

/// Parse a canonical stored instant into epoch milliseconds; stored data is
/// pre-validated, so failure yields 0 like a never-matching sentinel.
pub fn parse_canonical(text: &str) -> i64 {
    match parse_offset_instant(text) {
        InstantResult::Accepted { epoch } => epoch,
        InstantResult::Rejected { .. } => 0,
    }
}

/// Find the first actual occurrence after now and, when supplied, after a delivered date.
fn next_matching_target(
    time: LocalCalendarTime,
    time_zone: &str,
    now: i64,
    matches: impl Fn(PlainDate) -> bool,
    after_date: Option<PlainDate>,
) -> Option<String> {
    let mut date = local_date(now, time_zone);
    let last_date = local_date(MAX_FOUR_DIGIT_YEAR_MS, "UTC").add_days(1);
    if let Some(after) = after_date {
        if date <= after {
            date = after.add_days(1);
        }
    }
    while date <= last_date {
        if matches(date) {
            let candidate = LocalCalendarTime {
                year: date.year,
                month: date.month,
                day: date.day,
                ..time
            };
            if let Some(target) = resolve_local_instant(candidate, time_zone) {
                if target > MAX_FOUR_DIGIT_YEAR_MS {
                    return None;
                }
                if target >= MIN_FOUR_DIGIT_YEAR_MS && target > now {
                    return Some(format_instant(target));
                }
            }
        }
        date = date.add_days(1);
    }
    None
}

/// Find the latest actual occurrence at or before a decision without leaving the committed floor.
fn latest_due_occurrence(
    time_zone: &str,
    matches: impl Fn(PlainDate) -> bool,
    time: LocalCalendarTime,
    accepted_at: i64,
    saved_target: i64,
) -> i64 {
    // Offsets are less than 24 hours; a date-line rollback can make the current
    // local date earlier than a due date.
    let mut date = local_date(accepted_at, "UTC").add_days(1);
    loop {
        if matches(date) {
            let candidate = LocalCalendarTime {
                year: date.year,
                month: date.month,
                day: date.day,
                ..time
            };
            if let Some(resolved) = resolve_local_instant(candidate, time_zone) {
                if resolved <= accepted_at {
                    // A committed target remains due even if current tzdata places the rule before it.
                    return resolved.max(saved_target);
                }
            }
        }
        date = date.add_days(-1);
    }
}

/// Resolve a wall-clock rule only when its decision is at a representable four-digit-year instant.
pub fn accepted_decision(selector: &str, accepted_at: i64) -> Result<i64, ScheduleFailure> {
    if !is_four_digit_year_instant(accepted_at) {
        return Err(ScheduleFailure::log(format!(
            "{selector} acceptedAt must be a representable four-digit-year instant"
        )));
    }
    Ok(accepted_at)
}

fn every_date(_date: PlainDate) -> bool {
    true
}

/// Resolve a daily decision near the decision's local date, not across its missed history.
pub fn resolve_daily_occurrence(
    record: &DailyScheduleRecord,
    accepted_at: i64,
) -> Result<RecurringOccurrence, ScheduleFailure> {
    let decision = accepted_decision("daily", accepted_at)?;
    let saved_target = parse_canonical(&record.scheduled_at);
    if decision < saved_target {
        return Err(ScheduleFailure::log(
            "daily dispatch cannot precede the active scheduledAt",
        ));
    }
    let (time, _) = daily_time(&record.time)?;
    let occurrence =
        latest_due_occurrence(&record.time_zone, every_date, time, decision, saved_target);
    let occurrence_at = format_instant(occurrence);
    let next = next_matching_target(
        time,
        &record.time_zone,
        decision,
        every_date,
        Some(local_date(occurrence, &record.time_zone)),
    );
    Ok(RecurringOccurrence {
        occurrence_at,
        next_scheduled_at: next,
    })
}

/// Resolve a weekly decision near the decision's local date, not across its missed history.
pub fn resolve_weekly_occurrence(
    record: &WeeklyScheduleRecord,
    accepted_at: i64,
) -> Result<RecurringOccurrence, ScheduleFailure> {
    let decision = accepted_decision("weekly", accepted_at)?;
    let saved_target = parse_canonical(&record.scheduled_at);
    if decision < saved_target {
        return Err(ScheduleFailure::log(
            "weekly dispatch cannot precede the active scheduledAt",
        ));
    }
    let (time, _) = weekly_time(&record.time)?;
    let weekdays =
        normalize_weekdays(&serde_json::json!(record.weekdays)).map_err(rethrow_log_error)?;
    let selected = |date: PlainDate| weekdays.contains(&i64::from(date.day_of_week()));
    let occurrence =
        latest_due_occurrence(&record.time_zone, &selected, time, decision, saved_target);
    let occurrence_at = format_instant(occurrence);
    let next = next_matching_target(
        time,
        &record.time_zone,
        decision,
        &selected,
        Some(local_date(occurrence, &record.time_zone)),
    );
    Ok(RecurringOccurrence {
        occurrence_at,
        next_scheduled_at: next,
    })
}

/// Resolve a Cron rule through the shared bounded recurrence engine.
pub fn resolve_cron_occurrence(
    record: &CronScheduleRecord,
    accepted_at: i64,
) -> Result<RecurringOccurrence, ScheduleFailure> {
    accepted_decision("cron", accepted_at)?;
    if accepted_at < parse_canonical(&record.scheduled_at) {
        return Err(ScheduleFailure::log(
            "cron dispatch cannot precede the active scheduledAt",
        ));
    }
    let rule = read_recurrence(Cron::parse(&record.expression, &record.time_zone))?;
    let resolved = rule
        .resolve(&record.scheduled_at, accepted_at)
        .map_err(ScheduleFailure::log)?;
    Ok(RecurringOccurrence {
        occurrence_at: resolved.occurrence_at,
        next_scheduled_at: resolved.next_scheduled_at,
    })
}

/// Resolve one due recurring Host record with its rule-specific calendar or interval arithmetic.
pub fn resolve_recurring_occurrence(
    record: &ScheduleRecord,
    accepted_at: i64,
) -> Result<RecurringOccurrence, ScheduleFailure> {
    match record {
        ScheduleRecord::Every(every) => {
            resolve_every_occurrence(every.every_seconds, &every.scheduled_at, accepted_at)
        }
        ScheduleRecord::Daily(daily) => resolve_daily_occurrence(daily, accepted_at),
        ScheduleRecord::Weekly(weekly) => resolve_weekly_occurrence(weekly, accepted_at),
        ScheduleRecord::Cron(cron) => resolve_cron_occurrence(cron, accepted_at),
        ScheduleRecord::RRule(rrule) => resolve_rrule_occurrence(rrule, accepted_at),
        _ => Err(ScheduleFailure::log(
            "one-shot records have no recurring occurrence",
        )),
    }
}

/// Validate that a prompt is non-empty after trimming, without normalizing it.
pub fn normalized_prompt_check(prompt: &str) -> Result<(), ScheduleFailure> {
    if prompt.trim().is_empty() {
        return Err(ScheduleFailure::input(
            ScheduleInputErrorCode::InvalidPrompt,
            "prompt must be non-empty after trimming.",
        ));
    }
    Ok(())
}

fn normalized_prompt(prompt: &str) -> Result<String, ScheduleFailure> {
    let normalized = prompt.trim();
    if normalized.is_empty() {
        return Err(ScheduleFailure::input(
            ScheduleInputErrorCode::InvalidPrompt,
            "prompt must be non-empty after trimming.",
        ));
    }
    Ok(normalized.to_owned())
}

/// Validate a model after rule and compute its durable target.
pub fn create_after_schedule_record(
    id: &str,
    prompt: &str,
    after_seconds: &serde_json::Value,
    now: i64,
    title: &str,
) -> Result<AfterScheduleRecord, ScheduleFailure> {
    let normalized_prompt = normalized_prompt(prompt)?;
    let seconds = safe_integer(after_seconds)
        .filter(|value| *value > 0)
        .ok_or_else(|| {
            ScheduleFailure::input(
                ScheduleInputErrorCode::InvalidRule,
                "after_seconds must be a positive safe integer.",
            )
        })?;
    let delay = seconds * 1_000;
    let target = now + delay;
    Ok(AfterScheduleRecord {
        id: id.to_owned(),
        kind: "after".to_owned(),
        title: schedule_title(title)?,
        prompt: normalized_prompt,
        after_seconds: seconds,
        scheduled_at: future_instant(target, now)?,
    })
}

/// Validate an absolute selector and compute its sole durable UTC target.
pub fn create_at_schedule_record(
    id: &str,
    prompt: &str,
    at: &serde_json::Value,
    now: i64,
    title: &str,
) -> Result<AtScheduleRecord, ScheduleFailure> {
    let normalized_prompt = normalized_prompt(prompt)?;
    Ok(AtScheduleRecord {
        id: id.to_owned(),
        kind: "at".to_owned(),
        title: schedule_title(title)?,
        prompt: normalized_prompt,
        scheduled_at: future_instant(parse_at_input(at)?, now)?,
    })
}

/// Parse an absolute selector without requiring it to be future.
pub fn parse_at_input(at: &serde_json::Value) -> Result<i64, ScheduleFailure> {
    if let Some(text) = at.as_str() {
        return parse_at_offset_instant(text);
    }
    if let Some(object) = at.as_object() {
        if !has_exact_keys(object, &["date", "time", "time_zone"]) {
            return Err(ScheduleFailure::input(
                ScheduleInputErrorCode::InvalidRule,
                "Local at must contain exactly date, time, and time_zone.",
            ));
        }
        let date = object.get("date").and_then(|v| v.as_str());
        let time = object.get("time").and_then(|v| v.as_str());
        let (Some(date), Some(time)) = (date, time) else {
            return Err(ScheduleFailure::input(
                ScheduleInputErrorCode::InvalidRule,
                "Local at date and time must be strings.",
            ));
        };
        let raw_zone = object
            .get("time_zone")
            .and_then(|v| v.as_str())
            .ok_or_else(|| {
                ScheduleFailure::input(
                    ScheduleInputErrorCode::InvalidTimeZone,
                    "time_zone must be a string.",
                )
            })?;
        let parts = parse_local_at(date, time)?;
        let zone = canonicalize_time_zone(raw_zone)?;
        return resolve_local_at(parts, &zone);
    }
    Err(ScheduleFailure::input(
        ScheduleInputErrorCode::InvalidRule,
        "at must be an explicit-offset string or local calendar object.",
    ))
}

/// Validate a fixed-rate selector and compute the first target of a new interval anchor.
pub fn create_every_schedule_record(
    id: &str,
    prompt: &str,
    every_seconds: &serde_json::Value,
    now: i64,
    title: &str,
) -> Result<EveryScheduleRecord, ScheduleFailure> {
    let normalized_prompt = normalized_prompt(prompt)?;
    let seconds = safe_integer(every_seconds).ok_or_else(|| {
        ScheduleFailure::input(
            ScheduleInputErrorCode::InvalidRule,
            "every_seconds must be a safe integer.",
        )
    })?;
    if seconds < MIN_EVERY_INTERVAL_SECONDS {
        return Err(ScheduleFailure::input(
            ScheduleInputErrorCode::FrequencyTooHigh,
            format!("every_seconds must be at least {MIN_EVERY_INTERVAL_SECONDS}."),
        ));
    }
    let interval = seconds * 1_000;
    let target = now + interval;
    Ok(EveryScheduleRecord {
        id: id.to_owned(),
        kind: "every".to_owned(),
        title: schedule_title(title)?,
        prompt: normalized_prompt,
        every_seconds: seconds,
        scheduled_at: future_instant(target, now)?,
    })
}

/// Normalize a daily selector without calculating a new committed target.
pub fn parse_daily_input(daily: &serde_json::Value) -> Result<(String, String), ScheduleFailure> {
    let object = daily.as_object();
    let valid = object.is_some_and(|object| {
        has_exact_keys(object, &["time", "time_zone"])
            && object.get("time").is_some_and(|v| v.is_string())
    });
    if !valid {
        return Err(ScheduleFailure::input(
            ScheduleInputErrorCode::InvalidRule,
            "daily must contain exactly time and time_zone, with time HH:mm:ss and optional 1-3 fractional digits.",
        ));
    }
    let empty = serde_json::Map::new();
    let object = object.unwrap_or(&empty);
    let time = object.get("time").and_then(|v| v.as_str()).unwrap_or("");
    let zone_value = object
        .get("time_zone")
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            ScheduleFailure::input(
                ScheduleInputErrorCode::InvalidTimeZone,
                "time_zone must be a string.",
            )
        })?;
    let (_, normalized) = daily_time(time)?;
    let zone = canonicalize_time_zone(zone_value)?;
    Ok((normalized, zone))
}

/// Normalize a weekly selector without calculating a new committed target.
pub fn parse_weekly_input(
    weekly: &serde_json::Value,
) -> Result<(String, String, Vec<i64>), ScheduleFailure> {
    let object = weekly.as_object();
    let valid = object.is_some_and(|object| {
        has_exact_keys(object, &["time", "time_zone", "weekdays"])
            && object.get("time").is_some_and(|v| v.is_string())
    });
    if !valid {
        return Err(ScheduleFailure::input(
            ScheduleInputErrorCode::InvalidRule,
            "weekly must contain exactly time, time_zone, and weekdays, with time HH:mm:ss and optional 1-3 fractional digits.",
        ));
    }
    let empty = serde_json::Map::new();
    let object = object.unwrap_or(&empty);
    let time = object.get("time").and_then(|v| v.as_str()).unwrap_or("");
    let zone_value = object
        .get("time_zone")
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            ScheduleFailure::input(
                ScheduleInputErrorCode::InvalidTimeZone,
                "time_zone must be a string.",
            )
        })?;
    let (_, normalized) = weekly_time(time)?;
    let zone = canonicalize_time_zone(zone_value)?;
    let weekdays = normalize_weekdays(object.get("weekdays").unwrap_or(&serde_json::Value::Null))?;
    Ok((normalized, zone, weekdays))
}

/// Map a shared time-parser reason into Schedule's public error vocabulary.
fn read_recurrence<T>(result: RecurrenceResult<T>) -> Result<T, ScheduleFailure> {
    match result {
        RecurrenceResult::Accepted { rule } => Ok(rule),
        RecurrenceResult::Rejected { reason, detail } => {
            let code = match reason {
                "syntax" => ScheduleInputErrorCode::InvalidRule,
                "time_zone" => ScheduleInputErrorCode::InvalidTimeZone,
                _ => ScheduleInputErrorCode::FrequencyTooHigh,
            };
            Err(ScheduleFailure::input(code, detail))
        }
    }
}

/// Canonicalize one supported five-field Cron expression.
pub fn canonicalize_cron_expression(expression: &str) -> Result<String, ScheduleFailure> {
    let rule = read_recurrence(Cron::parse(expression, "UTC"))?;
    Ok(rule.expression().to_owned())
}

/// Normalize a cron selector without calculating a new committed target.
pub fn parse_cron_input(cron: &serde_json::Value) -> Result<(String, String), ScheduleFailure> {
    let object = cron.as_object();
    let valid = object.is_some_and(|object| {
        has_exact_keys(object, &["expression", "time_zone"])
            && object.get("expression").is_some_and(|v| v.is_string())
    });
    if !valid {
        return Err(ScheduleFailure::input(
            ScheduleInputErrorCode::InvalidRule,
            "cron must contain exactly expression and time_zone, with a five-field cron expression.",
        ));
    }
    let empty = serde_json::Map::new();
    let object = object.unwrap_or(&empty);
    let expression = object
        .get("expression")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let zone_value = object
        .get("time_zone")
        .and_then(|v| v.as_str())
        .ok_or_else(|| {
            ScheduleFailure::input(
                ScheduleInputErrorCode::InvalidTimeZone,
                "time_zone must be a string.",
            )
        })?;
    Ok((
        canonicalize_cron_expression(expression)?,
        canonicalize_time_zone(zone_value)?,
    ))
}

/// Create a daily wall-clock rule with a strictly future committed UTC target.
pub fn create_daily_schedule_record(
    id: &str,
    prompt: &str,
    daily: &serde_json::Value,
    now: i64,
    title: &str,
) -> Result<DailyScheduleRecord, ScheduleFailure> {
    let normalized_prompt = normalized_prompt(prompt)?;
    let (time, time_zone) = parse_daily_input(daily)?;
    if !is_four_digit_year_instant(now) {
        return Err(ScheduleFailure::input(
            ScheduleInputErrorCode::TimeOutOfRange,
            "Daily creation time must be a representable four-digit-year UTC instant.",
        ));
    }
    let (plain, _) = daily_time(&time)?;
    let scheduled_at =
        next_matching_target(plain, &time_zone, now, every_date, None).ok_or_else(|| {
            ScheduleFailure::input(
                ScheduleInputErrorCode::TimeOutOfRange,
                "No future daily occurrence is representable as a four-digit-year UTC instant.",
            )
        })?;
    Ok(DailyScheduleRecord {
        id: id.to_owned(),
        kind: "daily".to_owned(),
        title: schedule_title(title)?,
        prompt: normalized_prompt,
        time,
        time_zone,
        scheduled_at,
    })
}

/// Create a weekly wall-clock rule with a strictly future committed UTC target.
pub fn create_weekly_schedule_record(
    id: &str,
    prompt: &str,
    weekly: &serde_json::Value,
    now: i64,
    title: &str,
) -> Result<WeeklyScheduleRecord, ScheduleFailure> {
    let normalized_prompt = normalized_prompt(prompt)?;
    let (time, time_zone, weekdays) = parse_weekly_input(weekly)?;
    if !is_four_digit_year_instant(now) {
        return Err(ScheduleFailure::input(
            ScheduleInputErrorCode::TimeOutOfRange,
            "Weekly creation time must be a representable four-digit-year UTC instant.",
        ));
    }
    let (plain, _) = weekly_time(&time)?;
    let selected = |date: PlainDate| weekdays.contains(&i64::from(date.day_of_week()));
    let scheduled_at =
        next_matching_target(plain, &time_zone, now, selected, None).ok_or_else(|| {
            ScheduleFailure::input(
                ScheduleInputErrorCode::TimeOutOfRange,
                "No future weekly occurrence is representable as a four-digit-year UTC instant.",
            )
        })?;
    Ok(WeeklyScheduleRecord {
        id: id.to_owned(),
        kind: "weekly".to_owned(),
        title: schedule_title(title)?,
        prompt: normalized_prompt,
        time,
        time_zone,
        weekdays,
        scheduled_at,
    })
}

/// Create a cron wall-clock rule with a strictly future committed UTC target.
pub fn create_cron_schedule_record(
    id: &str,
    prompt: &str,
    cron: &serde_json::Value,
    now: i64,
    title: &str,
) -> Result<CronScheduleRecord, ScheduleFailure> {
    let normalized_prompt = normalized_prompt(prompt)?;
    let (expression, time_zone) = parse_cron_input(cron)?;
    if !is_four_digit_year_instant(now) {
        return Err(ScheduleFailure::input(
            ScheduleInputErrorCode::TimeOutOfRange,
            "Cron creation time must be a representable four-digit-year UTC instant.",
        ));
    }
    let rule = read_recurrence(Cron::parse(&expression, &time_zone))?;
    let scheduled_at = rule
        .next(now)
        .map_err(ScheduleFailure::log)?
        .ok_or_else(|| {
            ScheduleFailure::input(
                ScheduleInputErrorCode::TimeOutOfRange,
                "No future cron occurrence is representable as a four-digit-year UTC instant.",
            )
        })?;
    Ok(CronScheduleRecord {
        id: id.to_owned(),
        kind: "cron".to_owned(),
        title: schedule_title(title)?,
        prompt: normalized_prompt,
        expression,
        time_zone,
        scheduled_at,
    })
}

/// Fixed model-facing origin line shared by one-shot and recurring reminder delivery.
const SCHEDULED_MESSAGE_FRAMING: &str = "This is a scheduled message from the user";

/// Render the fixed model framing for one due reminder.
pub fn render_reminder_framing(id: &str, prompt: &str, scheduled_at: &str) -> String {
    [
        "[SCHEDULE REMINDER]",
        SCHEDULED_MESSAGE_FRAMING,
        &format!(
            "schedule_id_json: {}",
            serde_json::to_string(id).unwrap_or_else(|_| "null".to_owned())
        ),
        &format!("occurrence_at: {scheduled_at}"),
        &format!(
            "reminder_prompt_json: {}",
            serde_json::to_string(prompt).unwrap_or_else(|_| "null".to_owned())
        ),
    ]
    .join("\n")
}

/// Render one recurring reminder batch in the supplied order.
pub fn render_recurring_reminder_batch_framing(reminders: &[(String, String, String)]) -> String {
    let payload: Vec<serde_json::Value> = reminders
        .iter()
        .map(|(id, occurrence_at, prompt)| {
            serde_json::json!({
                "schedule_id": id,
                "occurrence_at": occurrence_at,
                "reminder_prompt": prompt,
            })
        })
        .collect();
    [
        "[SCHEDULE REMINDER BATCH]",
        SCHEDULED_MESSAGE_FRAMING,
        &format!(
            "reminders_json: {}",
            serde_json::to_string(&payload).unwrap_or_else(|_| "[]".to_owned())
        ),
    ]
    .join("\n")
}

/// Validate and normalize the supported RFC 5545 recurrence content.
pub fn normalize_rrule(value: &str) -> Result<String, ScheduleFailure> {
    let rule = read_recurrence(RRule::parse(value, false))?;
    Ok(rule.expression().to_owned())
}

/// Create one Host task record with its first committed occurrence.
pub fn create_rrule_schedule_record(
    id: &str,
    title: &str,
    prompt: &str,
    rrule: &str,
    now: i64,
) -> Result<RRuleScheduleRecord, ScheduleFailure> {
    let normalized_title = schedule_title(title)?;
    let normalized_prompt = normalized_prompt(prompt)?;
    let prepared = read_recurrence(RRule::parse(rrule, true))?;
    first_record(id, &normalized_title, &normalized_prompt, &prepared, now)
}

fn first_record(
    id: &str,
    title: &str,
    prompt: &str,
    prepared: &RRule,
    now: i64,
) -> Result<RRuleScheduleRecord, ScheduleFailure> {
    if !is_four_digit_year_instant(now) {
        return Err(ScheduleFailure::input(
            ScheduleInputErrorCode::TimeOutOfRange,
            "The recurrence reference time is outside the supported range.",
        ));
    }
    let scheduled_at = prepared
        .next(now)
        .map_err(ScheduleFailure::log)?
        .ok_or_else(|| {
            ScheduleFailure::input(
                ScheduleInputErrorCode::NotFuture,
                "rrule must contain an occurrence strictly in the future.",
            )
        })?;
    Ok(RRuleScheduleRecord {
        id: id.to_owned(),
        kind: "rrule".to_owned(),
        title: title.to_owned(),
        prompt: prompt.to_owned(),
        rrule: prepared.expression().to_owned(),
        scheduled_at,
    })
}

/// Update descriptive fields and optionally recompute the next occurrence.
pub fn update_rrule_schedule_record(
    current: &RRuleScheduleRecord,
    title: Option<&str>,
    prompt: Option<&str>,
    rrule: Option<&str>,
    now: i64,
    recompute: bool,
) -> Result<RRuleScheduleRecord, ScheduleFailure> {
    let title = schedule_title(title.unwrap_or(&current.title))?;
    let prompt_text = prompt.unwrap_or(&current.prompt).trim().to_owned();
    if prompt_text.is_empty() {
        return Err(ScheduleFailure::input(
            ScheduleInputErrorCode::InvalidPrompt,
            "prompt must be non-empty after trimming.",
        ));
    }
    let prepared = match rrule {
        Some(text) => read_recurrence(RRule::parse(text, true))?,
        None => read_recurrence(RRule::parse(&current.rrule, false))?,
    };
    if recompute {
        return first_record(&current.id, &title, &prompt_text, &prepared, now);
    }
    Ok(RRuleScheduleRecord {
        id: current.id.clone(),
        kind: "rrule".to_owned(),
        title,
        prompt: prompt_text,
        rrule: prepared.expression().to_owned(),
        scheduled_at: current.scheduled_at.clone(),
    })
}

/// Resolve the latest due occurrence and the first later occurrence without replaying a backlog.
pub fn resolve_rrule_occurrence(
    record: &RRuleScheduleRecord,
    accepted_at: i64,
) -> Result<RecurringOccurrence, ScheduleFailure> {
    let decision = accepted_decision("rrule", accepted_at)?;
    let saved_target = parse_canonical(&record.scheduled_at);
    if decision < saved_target {
        return Err(ScheduleFailure::log(
            "rrule dispatch cannot precede the active scheduledAt",
        ));
    }
    let rule = read_recurrence(RRule::parse(&record.rrule, false))?;
    let resolved = rule
        .resolve(&record.scheduled_at, decision)
        .map_err(ScheduleFailure::log)?;
    Ok(RecurringOccurrence {
        occurrence_at: resolved.occurrence_at,
        next_scheduled_at: resolved.next_scheduled_at,
    })
}

/// Decode a current Host rrule task record.
pub fn decode_rrule_schedule_record(
    value: &serde_json::Value,
) -> Result<RRuleScheduleRecord, ScheduleFailure> {
    let object = object(value)?;
    if value.get("kind").and_then(|kind| kind.as_str()) != Some("rrule")
        || !has_exact_keys(
            object,
            &["id", "kind", "title", "prompt", "rrule", "scheduledAt"],
        )
    {
        return Err(ScheduleFailure::log(
            "rrule schedule must contain exactly id, kind, title, prompt, rrule, and scheduledAt",
        ));
    }
    let title = decode_stored_title(value.get("title").unwrap_or(&serde_json::Value::Null))?;
    let prompt = value.get("prompt").and_then(|v| v.as_str()).unwrap_or("");
    if prompt.is_empty() || prompt.trim() != prompt {
        return Err(ScheduleFailure::log(
            "schedule prompt must be non-empty and already trimmed",
        ));
    }
    let rrule = value.get("rrule").and_then(|v| v.as_str()).unwrap_or("");
    if !value.get("rrule").is_some_and(|v| v.is_string()) {
        return Err(ScheduleFailure::log("schedule rrule must be a string"));
    }
    let normalized = normalize_rrule(rrule).map_err(|failure| {
        ScheduleFailure::log(format!("invalid schedule rrule: {}", failure.message()))
    })?;
    if normalized != rrule {
        return Err(ScheduleFailure::log("schedule rrule must be normalized"));
    }
    Ok(RRuleScheduleRecord {
        id: decode_id(value.get("id").unwrap_or(&serde_json::Value::Null))?,
        kind: "rrule".to_owned(),
        title,
        prompt: prompt.to_owned(),
        rrule: rrule.to_owned(),
        scheduled_at: decode_instant(value.get("scheduledAt").unwrap_or(&serde_json::Value::Null))?,
    })
}

/// Render an instant in the authoritative zone of any timing kind; elapsed and absolute rules use UTC.
pub fn format_schedule_local_time(record: &ScheduleRecord, instant: &str) -> String {
    let time_zone = match record {
        ScheduleRecord::RRule(rrule) => match RRule::parse(&rrule.rrule, false) {
            RecurrenceResult::Accepted { rule } => rule.time_zone().to_owned(),
            RecurrenceResult::Rejected { .. } => "UTC".to_owned(),
        },
        ScheduleRecord::Daily(daily) => daily.time_zone.clone(),
        ScheduleRecord::Weekly(weekly) => weekly.time_zone.clone(),
        ScheduleRecord::Cron(cron) => cron.time_zone.clone(),
        _ => "UTC".to_owned(),
    };
    let epoch = parse_canonical(instant);
    let offset = crate::units::u024a::zone::offset_at(epoch, &time_zone).unwrap_or(0);
    let fields = crate::units::u024a::instant::calendar_of(epoch + offset);
    // Temporal `.toString({ timeZoneName: 'never', smallestUnit: 'second' })`:
    // `YYYY-MM-DDTHH:mm:ss±hh:mm` with the zone's numeric offset at that instant.
    let offset_seconds = offset / 1_000;
    let sign = if offset_seconds < 0 { '-' } else { '+' };
    let absolute = offset_seconds.abs();
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}{:02}:{:02}",
        fields.year,
        fields.month,
        fields.day,
        fields.hour,
        fields.minute,
        fields.second,
        sign,
        absolute / 3_600,
        (absolute % 3_600) / 60
    )
}

/// Epoch milliseconds of one validated wall-clock time on a date (test support and occurrence arithmetic).
pub fn wall_epoch_of(time: LocalCalendarTime) -> i64 {
    wall_epoch(time)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_trimming() {
        assert_eq!(schedule_title("  hello  ").unwrap(), "hello");
        assert!(schedule_title("   ").is_err());
        assert!(schedule_title(&"x".repeat(121)).is_err());
    }

    #[test]
    fn every_occurrence_steps() {
        let result =
            resolve_every_occurrence(300, "2024-01-01T00:00:00.000Z", 1_704_067_200_000 + 750_000)
                .unwrap();
        assert_eq!(result.occurrence_at, "2024-01-01T00:10:00.000Z");
        assert_eq!(
            result.next_scheduled_at.as_deref(),
            Some("2024-01-01T00:15:00.000Z")
        );
    }

    #[test]
    fn framing_is_stable() {
        let text =
            render_reminder_framing("sched-1", "water the plants", "2024-01-01T00:00:00.000Z");
        assert_eq!(
            text,
            "[SCHEDULE REMINDER]\nThis is a scheduled message from the user\nschedule_id_json: \"sched-1\"\noccurrence_at: 2024-01-01T00:00:00.000Z\nreminder_prompt_json: \"water the plants\""
        );
    }

    #[test]
    fn decode_rejects_unknown_kind() {
        assert!(decode_schedule_record(&serde_json::json!({"kind": "never"})).is_err());
    }

    #[test]
    fn clock_time_normalization() {
        let (_, normalized) = local_clock_time("09:30:00", "daily").unwrap();
        assert_eq!(normalized, "09:30:00.000");
        let (_, normalized) = local_clock_time("09:30:00.5", "daily").unwrap();
        assert_eq!(normalized, "09:30:00.500");
        assert!(local_clock_time("24:00:00", "daily").is_err());
    }
}
