//! Time spans, strict instants, local calendar vocabulary, and cron/recurrence parsing.

use chrono::{DateTime, Datelike, NaiveDate, Timelike, Utc};

const MAX_SPAN_MS: f64 = 9_007_199_254_740_991.0;

/// Whole parts of one non-negative span.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DurationParts {
    pub days: u64,
    pub hours: u64,
    pub minutes: u64,
    pub seconds: u64,
    /// Fractional milliseconds left after whole seconds, below 1000.
    pub milliseconds: f64,
}

/// One span of time in milliseconds. Instances are immutable and signed.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd)]
pub struct Duration(f64);

impl Duration {
    /// Build one span from finite, exactly representable milliseconds.
    pub fn from_milliseconds(milliseconds: f64) -> Result<Self, TypeError> {
        if !milliseconds.is_finite() {
            return Err(TypeError(format!(
                "duration milliseconds must be finite, got {milliseconds}"
            )));
        }
        if milliseconds.abs() > MAX_SPAN_MS {
            return Err(TypeError(format!(
                "duration milliseconds must not exceed {MAX_SPAN_MS} so its parts stay exact, got {milliseconds}"
            )));
        }
        Ok(Self(milliseconds))
    }

    pub fn milliseconds(self) -> f64 {
        self.0
    }

    /// Split into whole days/hours/minutes/seconds and fractional milliseconds.
    /// A negative interval has no single whole-part decomposition.
    pub fn decompose(self) -> Result<DurationParts, RangeError> {
        if self.0 < 0.0 {
            return Err(RangeError(
                "a negative duration has no whole-part decomposition".to_string(),
            ));
        }
        let mut seconds = (self.0 / 1000.0).floor() as u64;
        let days = seconds / 86_400;
        seconds %= 86_400;
        let hours = seconds / 3_600;
        seconds %= 3_600;
        let minutes = seconds / 60;
        seconds %= 60;
        let milliseconds = self.0 - (self.0 / 1000.0).floor() * 1000.0;
        Ok(DurationParts {
            days,
            hours,
            minutes,
            seconds,
            milliseconds,
        })
    }

    pub fn saturating_zero_elapsed(self) -> Self {
        Self(self.0.max(0.0))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeError(pub String);
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangeError(pub String);

/// Inclusive lower/upper epoch-millisecond bounds of four-digit-year UTC instants.
pub const MIN_FOUR_DIGIT_YEAR_MS: i64 = -62_135_596_800_000;
pub const MAX_FOUR_DIGIT_YEAR_MS: i64 = 253_402_300_799_999;

/// Exact calendar fields of one local wall-clock value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalCalendarTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub millisecond: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstantRejection {
    NotRfc3339,
    OutOfRange,
    NotACalendarDate,
    InvalidNumericOffset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalCalendarRejection {
    Malformed,
    OutOfRange,
    NotACalendarDate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TimeZoneRejection {
    Blank,
    Padded,
    NotAreaLocation,
    Unsupported,
    NotCanonicalShape,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstantResult {
    Accepted { epoch: i64 },
    Rejected { reason: InstantRejection },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalCalendarResult {
    Accepted { time: LocalCalendarTime },
    Rejected { reason: LocalCalendarRejection },
}

/// Whether epoch milliseconds fall in the four-digit-year inclusive range.
pub fn is_four_digit_year_instant(epoch: i64) -> bool {
    (MIN_FOUR_DIGIT_YEAR_MS..=MAX_FOUR_DIGIT_YEAR_MS).contains(&epoch)
}

/// Format an accepted instant as canonical four-digit-year RFC 3339 UTC with milliseconds.
pub fn format_four_digit_year_instant(epoch: i64) -> Option<String> {
    if !is_four_digit_year_instant(epoch) {
        return None;
    }
    DateTime::<Utc>::from_timestamp_millis(epoch)
        .map(|time| time.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
}

fn valid_date(year: i32, month: u32, day: u32) -> bool {
    NaiveDate::from_ymd_opt(year, month, day).is_some()
}

/// Parse an RFC 3339 instant with mandatory date, time, explicit zone, and up
/// to milliseconds precision. Output uses epoch milliseconds exactly.
pub fn parse_rfc3339_instant(text: &str) -> InstantResult {
    if text.len() < 20 || !text.contains('T') {
        return InstantResult::Rejected {
            reason: InstantRejection::NotRfc3339,
        };
    }
    let zone_len = if text.ends_with('Z') { 1 } else { 6 };
    let date_time = &text[..text.len().saturating_sub(zone_len)];
    let Some((date, time)) = date_time.split_once('T') else {
        return InstantResult::Rejected {
            reason: InstantRejection::NotRfc3339,
        };
    };
    let date_parts: Vec<_> = date.split('-').collect();
    let time_parts: Vec<_> = time.split(':').collect();
    if date_parts.len() != 3 || time_parts.len() != 3 {
        return InstantResult::Rejected {
            reason: InstantRejection::NotRfc3339,
        };
    }
    let year = date_parts[0].parse::<i32>();
    let month = date_parts[1].parse::<u32>();
    let day = date_parts[2].parse::<u32>();
    let hour = time_parts[0].parse::<u32>();
    let minute = time_parts[1].parse::<u32>();
    let (second, millis) = if let Some((second, fraction)) = time_parts[2].split_once('.') {
        let Ok(fraction_value) = fraction.parse::<u32>() else {
            return InstantResult::Rejected {
                reason: InstantRejection::NotRfc3339,
            };
        };
        if fraction.len() > 3 {
            return InstantResult::Rejected {
                reason: InstantRejection::NotRfc3339,
            };
        }
        (
            second.parse::<u32>(),
            fraction_value * 10u32.pow(3 - fraction.len() as u32),
        )
    } else {
        (time_parts[2].parse::<u32>(), 0)
    };
    let (Ok(year), Ok(month), Ok(day), Ok(hour), Ok(minute), Ok(second)) =
        (year, month, day, hour, minute, second)
    else {
        return InstantResult::Rejected {
            reason: InstantRejection::NotRfc3339,
        };
    };
    if year == 0 || hour > 23 || minute > 59 || second > 59 {
        return InstantResult::Rejected {
            reason: InstantRejection::OutOfRange,
        };
    }
    if !valid_date(year, month, day) {
        return InstantResult::Rejected {
            reason: InstantRejection::NotACalendarDate,
        };
    }
    let Some(local) = NaiveDate::from_ymd_opt(year, month, day)
        .and_then(|date| date.and_hms_milli_opt(hour, minute, second, millis))
    else {
        return InstantResult::Rejected {
            reason: InstantRejection::NotACalendarDate,
        };
    };
    let offset_seconds = if text.ends_with('Z') {
        0
    } else {
        let zone = &text[text.len() - 6..];
        let bytes = zone.as_bytes();
        if bytes.len() != 6 || !matches!(bytes[0], b'+' | b'-') || bytes[3] != b':' {
            return InstantResult::Rejected {
                reason: InstantRejection::InvalidNumericOffset,
            };
        }
        let (Ok(oh), Ok(om)) = (zone[1..3].parse::<i32>(), zone[4..6].parse::<i32>()) else {
            return InstantResult::Rejected {
                reason: InstantRejection::InvalidNumericOffset,
            };
        };
        if oh > 23 || om > 59 {
            return InstantResult::Rejected {
                reason: InstantRejection::InvalidNumericOffset,
            };
        }
        let sign = if bytes[0] == b'-' { -1 } else { 1 };
        sign * (oh * 3600 + om * 60)
    };
    let epoch = local.and_utc().timestamp_millis() - offset_seconds as i64 * 1000;
    InstantResult::Accepted { epoch }
}

/// Parse a strict four-digit ISO calendar date.
pub fn parse_local_calendar_date(text: &str) -> LocalCalendarResult {
    let parts: Vec<_> = text.split('-').collect();
    if parts.len() != 3 {
        return LocalCalendarResult::Rejected {
            reason: LocalCalendarRejection::Malformed,
        };
    }
    let (Ok(year), Ok(month), Ok(day)) = (
        parts[0].parse::<i32>(),
        parts[1].parse::<u32>(),
        parts[2].parse::<u32>(),
    ) else {
        return LocalCalendarResult::Rejected {
            reason: LocalCalendarRejection::Malformed,
        };
    };
    if year == 0 || !(1..=12).contains(&month) || day == 0 {
        return LocalCalendarResult::Rejected {
            reason: LocalCalendarRejection::OutOfRange,
        };
    }
    if !valid_date(year, month, day) {
        return LocalCalendarResult::Rejected {
            reason: LocalCalendarRejection::NotACalendarDate,
        };
    }
    LocalCalendarResult::Accepted {
        time: LocalCalendarTime {
            year,
            month,
            day,
            hour: 0,
            minute: 0,
            second: 0,
            millisecond: 0,
        },
    }
}

/// Strict browser-zone profile: UTC or an IANA Area/Location-style identifier.
pub fn validate_time_zone_selector(text: &str) -> Result<String, TimeZoneRejection> {
    if text.is_empty() {
        return Err(TimeZoneRejection::Blank);
    }
    if text != text.trim() {
        return Err(TimeZoneRejection::Padded);
    }
    if text == "UTC" {
        return Ok(text.to_string());
    }
    if !text.contains('/')
        || !text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '+' | '.' | '-'))
    {
        return Err(TimeZoneRejection::NotAreaLocation);
    }
    // The Oracle uses Temporal for IANA database validation. Native Rust keeps
    // shape validation narrow and leaves offset interpretation to a tzdata owner.
    if text
        .split('/')
        .any(|part| part.is_empty() || part.starts_with('.') || part.ends_with('.'))
    {
        return Err(TimeZoneRejection::NotCanonicalShape);
    }
    Ok(text.to_string())
}

/// Resolve UTC or fixed local wall clock fields. Full IANA DST interpretation is
/// intentionally owned by the scheduler integration rather than guessed here.
pub fn resolve_local_instant(time: LocalCalendarTime, time_zone: &str) -> Result<i64, RangeError> {
    validate_time_zone_selector(time_zone)
        .map_err(|error| RangeError(format!("unknown time zone: {error:?}")))?;
    if time_zone != "UTC" {
        return Err(RangeError(
            "IANA zone resolution requires the zone-aware scheduler facade".to_string(),
        ));
    }
    if !valid_date(time.year, time.month, time.day)
        || time.hour > 23
        || time.minute > 59
        || time.second > 59
        || time.millisecond > 999
    {
        return Err(RangeError(
            "calendar fields do not name a real local instant".to_string(),
        ));
    }
    NaiveDate::from_ymd_opt(time.year, time.month, time.day)
        .and_then(|date| {
            date.and_hms_milli_opt(time.hour, time.minute, time.second, time.millisecond)
        })
        .map(|date_time| date_time.and_utc().timestamp_millis())
        .ok_or_else(|| RangeError("calendar fields do not name a real local instant".to_string()))
}

/// Repetition rules supported by recurrence input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecurrenceRule {
    Once,
    Daily {
        hour: u32,
        minute: u32,
    },
    Weekly {
        weekdays: Vec<u32>,
        hour: u32,
        minute: u32,
    },
    Cron(CronExpression),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecurrenceInputError {
    pub kind: &'static str,
    pub message: String,
}

/// One parsed occurrence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecurrenceOccurrence {
    pub epoch: i64,
    pub time_zone: (),
}

/// Strict parsed five-field cron expression.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronExpression {
    pub minute: CronField,
    pub hour: CronField,
    pub day_of_month: CronField,
    pub month: CronField,
    pub day_of_week: CronField,
    pub canonical: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CronField {
    pub values: Vec<u32>,
    pub canonical: String,
    pub star: bool,
}

fn parse_cron_field(
    raw: &str,
    name: &str,
    min: u32,
    max: u32,
    canonical_max: u32,
) -> Result<CronField, RecurrenceInputError> {
    let invalid = |element: &str| RecurrenceInputError {
        kind: "syntax",
        message: format!(
            "cron.expression {name} field element {element:?} must be *, a value, a-b, */n, a-b/n, or a comma-separated list of those."
        ),
    };
    let mut values = Vec::new();
    for element in raw.split(',') {
        if element.is_empty() {
            return Err(RecurrenceInputError {
                kind: "syntax",
                message: format!(
                    "cron.expression {name} field must not contain an empty list element."
                ),
            });
        }
        let (base, step) = if let Some((base, step)) = element.split_once('/') {
            let step = step
                .parse::<u32>()
                .ok()
                .filter(|value| *value >= 1)
                .ok_or_else(|| RecurrenceInputError {
                    kind: "syntax",
                    message: format!(
                        "cron.expression {name} field step must be a positive integer."
                    ),
                })?;
            (base, step)
        } else {
            (element, 1)
        };
        let (start, end) = if base == "*" {
            (min, max)
        } else if let Some((start, end)) = base.split_once('-') {
            let start = start.parse::<u32>().map_err(|_| invalid(element))?;
            let end = end.parse::<u32>().map_err(|_| invalid(element))?;
            if start > end {
                return Err(RecurrenceInputError {
                    kind: "syntax",
                    message: format!(
                        "cron.expression {name} field range {start}-{end} is inverted."
                    ),
                });
            }
            (start, end)
        } else {
            if element.contains('/') {
                return Err(invalid(element));
            }
            let value = base.parse::<u32>().map_err(|_| invalid(element))?;
            if value < min || value > max {
                return Err(RecurrenceInputError {
                    kind: "syntax",
                    message: format!(
                        "cron.expression {name} field value {base} is outside {min}-{max}."
                    ),
                });
            }
            values.push(if name == "day-of-week" && value == 7 {
                0
            } else {
                value
            });
            continue;
        };
        if start < min || end > max {
            return Err(RecurrenceInputError {
                kind: "syntax",
                message: format!("cron.expression {name} field value is outside {min}-{max}."),
            });
        }
        let mut value = start;
        while value <= end {
            values.push(if name == "day-of-week" && value == 7 {
                0
            } else {
                value
            });
            value += step;
        }
    }
    values.retain(|value| *value <= canonical_max);
    values.sort_unstable();
    values.dedup();
    if values.is_empty() {
        return Err(invalid(raw));
    }
    let canonical = if raw == "*" {
        "*".to_string()
    } else {
        raw.to_string()
    };
    Ok(CronField {
        values,
        canonical,
        star: raw.starts_with('*'),
    })
}

/// Parse exactly five whitespace-separated cron fields.
pub fn parse_cron_expression(expression: &str) -> Result<CronExpression, RecurrenceInputError> {
    let fields: Vec<_> = expression.split_whitespace().collect();
    if fields.len() != 5 {
        return Err(RecurrenceInputError { kind: "syntax", message: "cron.expression must contain exactly minute, hour, day-of-month, month, and day-of-week fields.".to_string() });
    }
    let minute = parse_cron_field(fields[0], "minute", 0, 59, 59)?;
    let hour = parse_cron_field(fields[1], "hour", 0, 23, 23)?;
    let day_of_month = parse_cron_field(fields[2], "day-of-month", 1, 31, 31)?;
    let month = parse_cron_field(fields[3], "month", 1, 12, 12)?;
    let day_of_week = parse_cron_field(fields[4], "day-of-week", 0, 7, 6)?;
    Ok(CronExpression {
        canonical: format!(
            "{} {} {} {} {}",
            minute.canonical,
            hour.canonical,
            day_of_month.canonical,
            month.canonical,
            day_of_week.canonical
        ),
        minute,
        hour,
        day_of_month,
        month,
        day_of_week,
    })
}

/// Match one UTC date-time against cron field sets with Vixie DOM/DOW star logic.
pub fn cron_matches(expression: &CronExpression, time: DateTime<Utc>) -> bool {
    let dom_star = expression.day_of_month.star;
    let dow_star = expression.day_of_week.star;
    let dom = expression.day_of_month.values.contains(&time.day());
    // chrono weekday is Monday=0; cron Sunday=0.
    let cron_weekday = (time.weekday().num_days_from_sunday()) as u32;
    let dow = expression.day_of_week.values.contains(&cron_weekday);
    let day_matches = if dom_star && dow_star {
        true
    } else if dom_star {
        dow
    } else if dow_star {
        dom
    } else {
        dom || dow
    };
    expression.minute.values.contains(&time.minute())
        && expression.hour.values.contains(&time.hour())
        && expression.month.values.contains(&time.month())
        && day_matches
}

/// Compute the next UTC minute occurrence at or after `epoch_ms`, scanning a
/// bounded minute horizon rather than unbounded loops. Zone-aware evaluation is
/// projected by callers before this arithmetic.
pub fn next_cron_occurrence_utc(
    expression: &CronExpression,
    epoch_ms: i64,
    horizon_minutes: i64,
) -> Option<i64> {
    let start = epoch_ms.div_euclid(60_000)
        + if epoch_ms.rem_euclid(60_000) == 0 {
            0
        } else {
            1
        };
    for minute in start..start + horizon_minutes {
        let at = minute * 60_000;
        if let Some(time) = DateTime::<Utc>::from_timestamp_millis(at) {
            if cron_matches(expression, time) {
                return Some(at);
            }
        }
    }
    None
}

/// Parse supported recurrence aliases into their explicit rule.
pub fn parse_recurrence(expression: &str) -> Result<RecurrenceRule, RecurrenceInputError> {
    let cron = parse_cron_expression(expression)?;
    if expression.split_whitespace().collect::<Vec<_>>() == ["0", "0", "*", "*", "*"] {
        return Ok(RecurrenceRule::Daily { hour: 0, minute: 0 });
    }
    Ok(RecurrenceRule::Cron(cron))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_decomposition_is_exact() {
        let duration = Duration::from_milliseconds(90_061.25).unwrap();
        assert_eq!(
            duration.decompose().unwrap(),
            DurationParts {
                days: 0,
                hours: 0,
                minutes: 1,
                seconds: 30,
                milliseconds: 61.25
            }
        );
        assert!(
            Duration::from_milliseconds(-1.0)
                .unwrap()
                .decompose()
                .is_err()
        );
    }

    #[test]
    fn strict_instant_parse_and_format_round_trip() {
        let InstantResult::Accepted { epoch } = parse_rfc3339_instant("2024-02-29T12:34:56.789Z")
        else {
            panic!("accepted")
        };
        assert_eq!(
            format_four_digit_year_instant(epoch).unwrap(),
            "2024-02-29T12:34:56.789Z"
        );
        assert!(matches!(
            parse_rfc3339_instant("2023-02-29T00:00:00Z"),
            InstantResult::Rejected {
                reason: InstantRejection::NotACalendarDate
            }
        ));
    }

    #[test]
    fn cron_fields_expand_steps_and_sunday() {
        let cron = parse_cron_expression("*/15 1-3 1 * 0,7").unwrap();
        assert_eq!(cron.minute.values, vec![0, 15, 30, 45]);
        assert_eq!(cron.day_of_week.values, vec![0]);
        assert!(
            next_cron_occurrence_utc(
                &cron,
                DateTime::parse_from_rfc3339("2024-01-07T00:59:00Z")
                    .unwrap()
                    .timestamp_millis(),
                10_000
            )
            .is_some()
        );
    }
}
