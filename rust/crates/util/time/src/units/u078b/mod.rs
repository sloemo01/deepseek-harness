//! Strict duration and wall-clock vocabulary.
//!
//! Implements exact millisecond decomposition, canonical four-digit-year RFC
//! 3339 UTC instants, strict local-calendar validation, and IANA-zone shape
//! validation without depending on process-local timezone state.

use serde::{Deserialize, Serialize};

const MS_PER_SECOND: f64 = 1_000.0;
const SECONDS_PER_DAY: i64 = 86_400;
const SECONDS_PER_HOUR: i64 = 3_600;
const SECONDS_PER_MINUTE: i64 = 60;
const MAX_SPAN_MS: f64 = 9_007_199_254_740_991.0;

/// One signed span of time in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, PartialOrd, Serialize, Deserialize)]
pub struct Duration {
    milliseconds: f64,
}

impl Duration {
    /// Build one span from an exactly representable finite millisecond count.
    pub fn from_milliseconds(milliseconds: f64) -> Result<Self, String> {
        if !milliseconds.is_finite() {
            return Err(format!(
                "duration milliseconds must be finite, got {milliseconds}"
            ));
        }
        if milliseconds.abs() > MAX_SPAN_MS {
            return Err(format!(
                "duration milliseconds must not exceed {MAX_SPAN_MS} so its parts stay exact, got {milliseconds}"
            ));
        }
        Ok(Self { milliseconds })
    }

    pub fn milliseconds(&self) -> f64 {
        self.milliseconds
    }

    /// Split a non-negative span into whole written parts.
    pub fn decompose(&self) -> Result<DurationParts, String> {
        if self.milliseconds < 0.0 {
            return Err("a negative duration has no whole-part decomposition".into());
        }
        let mut seconds = (self.milliseconds / MS_PER_SECOND).floor() as i64;
        let days = seconds / SECONDS_PER_DAY;
        seconds %= SECONDS_PER_DAY;
        let hours = seconds / SECONDS_PER_HOUR;
        seconds %= SECONDS_PER_HOUR;
        let minutes = seconds / SECONDS_PER_MINUTE;
        seconds %= SECONDS_PER_MINUTE;
        Ok(DurationParts {
            days,
            hours,
            minutes,
            seconds,
            milliseconds: self.milliseconds
                - (self.milliseconds / MS_PER_SECOND).floor() * MS_PER_SECOND,
        })
    }
}

/// Whole parts of one non-negative span.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct DurationParts {
    pub days: i64,
    pub hours: i64,
    pub minutes: i64,
    pub seconds: i64,
    pub milliseconds: f64,
}

/// Inclusive lower epoch-millisecond bound of a four-digit-year UTC instant.
pub const MIN_FOUR_DIGIT_YEAR_MS: i64 = -62_135_596_800_000;
/// Inclusive upper epoch-millisecond bound of a four-digit-year UTC instant.
pub const MAX_FOUR_DIGIT_YEAR_MS: i64 = 253_402_300_799_999;

/// Exact calendar fields of one local wall-clock value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalCalendarTime {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub millisecond: u16,
}

/// Why an RFC 3339 instant is unusable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstantRejection {
    NotRfc3339,
    OutOfRange,
    NotACalendarDate,
    InvalidNumericOffset,
}

/// Result of parsing one RFC 3339 instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstantResult {
    Accepted { epoch: i64 },
    Rejected { reason: InstantRejection },
}

/// Why a local calendar selector is unusable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalCalendarRejection {
    Malformed,
    OutOfRange,
    NotACalendarDate,
}

/// Result of parsing local calendar fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalCalendarResult {
    Accepted { time: LocalCalendarTime },
    Rejected { reason: LocalCalendarRejection },
}

fn digits(text: &str, range: std::ops::Range<usize>) -> Option<u32> {
    let slice = text.get(range.clone())?;
    (slice.len() == range.len() && slice.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| slice.parse().ok())?
}

fn leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Days from civil epoch conversion (Howard Hinnant), 1970-01-01 = 0.
fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let year = year - i32::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let mp = (i32::from(month) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i32::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    i64::from(era) * 146_097 + i64::from(doe) - 719_468
}

fn validate_calendar(time: LocalCalendarTime) -> bool {
    (1..=12).contains(&time.month)
        && time.day >= 1
        && time.day <= days_in_month(time.year, time.month)
        && time.hour <= 23
        && time.minute <= 59
        && time.second <= 59
        && time.millisecond <= 999
}

/// Read local date/time strictly without consulting a process zone.
pub fn parse_local_calendar(date: &str, time_text: &str) -> LocalCalendarResult {
    if date.len() != 10
        || date.as_bytes().get(4) != Some(&b'-')
        || date.as_bytes().get(7) != Some(&b'-')
    {
        return LocalCalendarResult::Rejected {
            reason: LocalCalendarRejection::Malformed,
        };
    }
    let (Some(year), Some(month), Some(day)) =
        (digits(date, 0..4), digits(date, 5..7), digits(date, 8..10))
    else {
        return LocalCalendarResult::Rejected {
            reason: LocalCalendarRejection::Malformed,
        };
    };
    if !(8..=12).contains(&time_text.len())
        || time_text.as_bytes().get(2) != Some(&b':')
        || time_text.as_bytes().get(5) != Some(&b':')
    {
        return LocalCalendarResult::Rejected {
            reason: LocalCalendarRejection::Malformed,
        };
    }
    let (Some(hour), Some(minute), Some(second)) = (
        digits(time_text, 0..2),
        digits(time_text, 3..5),
        digits(time_text, 6..8),
    ) else {
        return LocalCalendarResult::Rejected {
            reason: LocalCalendarRejection::Malformed,
        };
    };
    let millisecond = if time_text.len() == 8 {
        0
    } else {
        if time_text.as_bytes().get(8) != Some(&b'.') || time_text.len() > 12 {
            return LocalCalendarResult::Rejected {
                reason: LocalCalendarRejection::Malformed,
            };
        }
        let fraction = &time_text[9..];
        if fraction.is_empty()
            || fraction.len() > 3
            || !fraction.bytes().all(|byte| byte.is_ascii_digit())
        {
            return LocalCalendarResult::Rejected {
                reason: LocalCalendarRejection::Malformed,
            };
        }
        format!("{fraction:0<3}").parse().unwrap_or(0)
    };
    if year == 0 || month > 12 || day > 31 || hour > 23 || minute > 59 || second > 59 {
        return LocalCalendarResult::Rejected {
            reason: LocalCalendarRejection::OutOfRange,
        };
    }
    let time = LocalCalendarTime {
        year: year as i32,
        month: month as u8,
        day: day as u8,
        hour: hour as u8,
        minute: minute as u8,
        second: second as u8,
        millisecond,
    };
    if !validate_calendar(time) {
        return LocalCalendarResult::Rejected {
            reason: LocalCalendarRejection::NotACalendarDate,
        };
    }
    LocalCalendarResult::Accepted { time }
}

/// Parse one RFC 3339 instant with explicit zone (`Z` or numeric offset).
pub fn parse_offset_instant(text: &str) -> InstantResult {
    let rejected = |reason| InstantResult::Rejected { reason };
    if text.len() < 20
        || text.as_bytes().get(4) != Some(&b'-')
        || text.as_bytes().get(7) != Some(&b'-')
        || text.as_bytes().get(10) != Some(&b'T')
    {
        return rejected(InstantRejection::NotRfc3339);
    }
    let Some(pos) = text.rfind(['Z', '+', '-'].as_ref()).filter(|pos| *pos > 10) else {
        return rejected(InstantRejection::NotRfc3339);
    };
    if pos == 10 {
        return rejected(InstantRejection::NotRfc3339);
    }
    let date = &text[..10];
    let (time_and_fraction, zone) = text[11..].split_at(pos - 11);
    let time = format!("{date}T{time_and_fraction}");
    let date_part = &time[..10];
    let time_part = &time[11..];
    let local = match parse_local_calendar(date_part, time_part) {
        LocalCalendarResult::Accepted { time } => time,
        LocalCalendarResult::Rejected {
            reason: LocalCalendarRejection::Malformed,
        } => return rejected(InstantRejection::NotRfc3339),
        LocalCalendarResult::Rejected {
            reason: LocalCalendarRejection::OutOfRange,
        } => return rejected(InstantRejection::OutOfRange),
        LocalCalendarResult::Rejected {
            reason: LocalCalendarRejection::NotACalendarDate,
        } => return rejected(InstantRejection::NotACalendarDate),
    };
    let mut epoch = days_from_civil(local.year, local.month, local.day) * 86_400_000
        + i64::from(local.hour) * 3_600_000
        + i64::from(local.minute) * 60_000
        + i64::from(local.second) * 1_000
        + i64::from(local.millisecond);
    if zone != "Z" {
        if zone.len() != 6 || zone.as_bytes().get(3) != Some(&b':') {
            return rejected(InstantRejection::InvalidNumericOffset);
        }
        let sign = if zone.starts_with('-') { -1i64 } else { 1i64 };
        let Some(hour) = digits(zone, 1..3) else {
            return rejected(InstantRejection::InvalidNumericOffset);
        };
        let Some(minute) = digits(zone, 4..6) else {
            return rejected(InstantRejection::InvalidNumericOffset);
        };
        if hour > 23 || minute > 59 {
            return rejected(InstantRejection::InvalidNumericOffset);
        }
        epoch -= sign * (i64::from(hour) * 3_600_000 + i64::from(minute) * 60_000);
    }
    InstantResult::Accepted { epoch }
}

/// Whether an epoch lies inside the four-digit-year UTC range.
pub fn four_digit_year_epoch(epoch: i64) -> Option<i64> {
    (epoch >= MIN_FOUR_DIGIT_YEAR_MS && epoch <= MAX_FOUR_DIGIT_YEAR_MS).then_some(epoch)
}

/// Validate canonical `YYYY-MM-DDTHH:mm:ss.sssZ` spelling.
pub fn is_four_digit_year_instant(text: &str) -> bool {
    text.len() == 24
        && text.ends_with('Z')
        && text.as_bytes().get(19) == Some(&b'.')
        && matches!(parse_offset_instant(text), InstantResult::Accepted { epoch } if four_digit_year_epoch(epoch).is_some())
}

/// Validate one IANA zone selector's canonical shape. Runtime resolution of
/// aliases belongs to the host chrono-tz integration, not this lexical layer.
pub fn canonical_client_time_zone(value: &str) -> Option<String> {
    if value.trim() != value || value.is_empty() {
        return None;
    }
    let valid = value == "UTC"
        || (value.contains('/')
            && value.split('/').all(|part| {
                !part.is_empty()
                    && part.chars().all(|character| {
                        character.is_ascii_alphanumeric()
                            || matches!(character, '_' | '+' | '-' | '.')
                    })
                    && part
                        .chars()
                        .next()
                        .is_some_and(|character| character.is_ascii_alphabetic())
            }));
    valid.then(|| value.to_owned())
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
}
