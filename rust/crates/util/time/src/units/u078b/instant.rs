//! Strict instant and local-calendar parsing.

use serde::{Deserialize, Serialize};

use crate::units::u078b::calendar::{self, Date, DateTime};
use crate::units::u078b::tz;

/// Inclusive lower epoch-millisecond bound of a four-digit-year UTC instant.
pub const MIN_FOUR_DIGIT_YEAR_MS: i64 = -62_135_596_800_000;
/// Inclusive upper epoch-millisecond bound of a four-digit-year UTC instant.
pub const MAX_FOUR_DIGIT_YEAR_MS: i64 = 253_402_300_799_999;
const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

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

impl LocalCalendarTime {
    pub fn date_time(self) -> DateTime {
        DateTime {
            date: Date {
                year: self.year,
                month: self.month,
                day: self.day,
            },
            hour: self.hour,
            minute: self.minute,
            second: self.second,
            millisecond: self.millisecond,
        }
    }
}

/// Why an RFC 3339 instant is unusable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstantRejection {
    NotRfc3339,
    OutOfRange,
    NotACalendarDate,
    InvalidNumericOffset,
}

/// Why a local calendar selector is unusable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocalCalendarRejection {
    Malformed,
    OutOfRange,
    NotACalendarDate,
}

/// Why one IANA zone selector is unusable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TimeZoneRejection {
    Blank,
    Padded,
    NotAreaLocation,
    Unsupported,
    NotCanonicalShape,
}

/// Result of parsing one RFC 3339 instant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum InstantResult {
    Accepted { epoch: i64 },
    Rejected { reason: InstantRejection },
}

impl InstantResult {
    pub fn accepted(&self) -> bool {
        matches!(self, Self::Accepted { .. })
    }

    pub fn epoch(&self) -> Option<i64> {
        match self {
            Self::Accepted { epoch } => Some(*epoch),
            Self::Rejected { .. } => None,
        }
    }
}

/// Result of parsing local calendar fields.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum LocalCalendarResult {
    Accepted { time: LocalCalendarTime },
    Rejected { reason: LocalCalendarRejection },
}

/// Result of resolving one raw IANA zone selector.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum TimeZoneResult {
    Accepted {
        time_zone: String,
    },
    Rejected {
        reason: TimeZoneRejection,
        #[serde(skip_serializing_if = "Option::is_none")]
        cause: Option<String>,
    },
}

fn digits(text: &str, range: std::ops::Range<usize>) -> Option<u32> {
    let slice = text.get(range.clone())?;
    (slice.len() == range.len() && slice.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| slice.parse().ok())?
}

fn parse_date(date: &str) -> Option<(u32, u32, u32)> {
    if date.len() != 10
        || date.as_bytes().get(4) != Some(&b'-')
        || date.as_bytes().get(7) != Some(&b'-')
    {
        return None;
    }
    Some((
        digits(date, 0..4)?,
        digits(date, 5..7)?,
        digits(date, 8..10)?,
    ))
}

fn parse_time(time_text: &str) -> Option<(u32, u32, u32, u16)> {
    if !(8..=12).contains(&time_text.len())
        || time_text.as_bytes().get(2) != Some(&b':')
        || time_text.as_bytes().get(5) != Some(&b':')
    {
        return None;
    }
    let hour = digits(time_text, 0..2)?;
    let minute = digits(time_text, 3..5)?;
    let second = digits(time_text, 6..8)?;
    let millisecond = if time_text.len() == 8 {
        0
    } else {
        if time_text.as_bytes().get(8) != Some(&b'.') {
            return None;
        }
        let fraction = &time_text[9..];
        if fraction.is_empty()
            || fraction.len() > 3
            || !fraction.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        format!("{fraction:0<3}").parse().ok()?
    };
    Some((hour, minute, second, millisecond))
}

fn real_calendar_date(time: LocalCalendarTime) -> bool {
    Date::new(time.year, time.month, time.day).is_some()
}

/// Read local date/time strictly without consulting a process zone.
pub fn parse_local_calendar(date: &str, time_text: &str) -> LocalCalendarResult {
    if !date.is_ascii() || !time_text.is_ascii() {
        return LocalCalendarResult::Rejected {
            reason: LocalCalendarRejection::Malformed,
        };
    }
    let Some((year, month, day)) = parse_date(date) else {
        return LocalCalendarResult::Rejected {
            reason: LocalCalendarRejection::Malformed,
        };
    };
    let Some((hour, minute, second, millisecond)) = parse_time(time_text) else {
        return LocalCalendarResult::Rejected {
            reason: LocalCalendarRejection::Malformed,
        };
    };
    if year == 0 || hour > 23 || minute > 59 || second > 59 {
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
    if !real_calendar_date(time) {
        return LocalCalendarResult::Rejected {
            reason: LocalCalendarRejection::NotACalendarDate,
        };
    }
    LocalCalendarResult::Accepted { time }
}

/// Parse one RFC 3339 instant with explicit zone (`Z` or numeric offset).
pub fn parse_offset_instant(value: &str) -> InstantResult {
    fn rejected(reason: InstantRejection) -> InstantResult {
        InstantResult::Rejected { reason }
    }
    if !value.is_ascii() || value.len() < 20 {
        return rejected(InstantRejection::NotRfc3339);
    }
    let zone_pos = if value.ends_with('Z') {
        value.len() - 1
    } else {
        if value.len() < 25 {
            return rejected(InstantRejection::NotRfc3339);
        }
        let pos = value.len() - 6;
        let bytes = value.as_bytes();
        if !matches!(bytes.get(pos), Some(b'+') | Some(b'-')) || bytes.get(pos + 3) != Some(&b':') {
            return rejected(InstantRejection::NotRfc3339);
        }
        pos
    };
    if zone_pos < 19 || value.as_bytes().get(10) != Some(&b'T') {
        return rejected(InstantRejection::NotRfc3339);
    }
    let date = &value[..10];
    let time = &value[11..zone_pos];
    let local = match parse_local_calendar(date, time) {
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
    let local_epoch = local.date_time().wall_epoch_ms();
    let zone = &value[zone_pos..];
    if zone == "Z" {
        return InstantResult::Accepted { epoch: local_epoch };
    }
    if zone.len() != 6 {
        return rejected(InstantRejection::InvalidNumericOffset);
    }
    let sign = if zone.starts_with('-') { -1i64 } else { 1i64 };
    let (Some(hour), Some(minute)) = (digits(zone, 1..3), digits(zone, 4..6)) else {
        return rejected(InstantRejection::InvalidNumericOffset);
    };
    if hour > 23 || minute > 59 || (sign == -1 && hour == 0 && minute == 0) {
        return rejected(InstantRejection::InvalidNumericOffset);
    }
    InstantResult::Accepted {
        epoch: local_epoch - sign * (i64::from(hour) * 3_600_000 + i64::from(minute) * 60_000),
    }
}

fn safe_integral(epoch: f64) -> bool {
    epoch.is_finite() && epoch.fract() == 0.0 && epoch.abs() <= MAX_SAFE_INTEGER
}

/// Validate canonical `YYYY-MM-DDTHH:mm:ss.sssZ` spelling and calendar reality.
pub fn four_digit_year_epoch(value: &str) -> InstantResult {
    let profile = value.len() == 24
        && value.ends_with('Z')
        && value.as_bytes().get(4) == Some(&b'-')
        && value.as_bytes().get(7) == Some(&b'-')
        && value.as_bytes().get(10) == Some(&b'T')
        && value.as_bytes().get(13) == Some(&b':')
        && value.as_bytes().get(16) == Some(&b':')
        && value.as_bytes().get(19) == Some(&b'.')
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 4 | 7 | 10 | 13 | 16 | 19 | 23) {
                true
            } else {
                byte.is_ascii_digit()
            }
        })
        && digits(value, 0..4).is_some_and(|year| year != 0)
        && digits(value, 5..7).is_some_and(|month| (1..=12).contains(&month))
        && digits(value, 8..10).is_some_and(|day| (1..=31).contains(&day))
        && digits(value, 11..13).is_some_and(|hour| hour <= 23)
        && digits(value, 14..16).is_some_and(|minute| minute <= 59)
        && digits(value, 17..19).is_some_and(|second| second <= 59);
    if !profile {
        return InstantResult::Rejected {
            reason: InstantRejection::NotRfc3339,
        };
    }
    let parsed = parse_offset_instant(value);
    let InstantResult::Accepted { epoch } = parsed else {
        return parsed;
    };
    if calendar::format_utc_instant(epoch).as_deref() != Some(value) {
        return InstantResult::Rejected {
            reason: InstantRejection::NotACalendarDate,
        };
    }
    InstantResult::Accepted { epoch }
}

/// Whether an epoch is representable in the four-digit-year UTC range.
pub fn is_four_digit_year_instant(epoch: f64) -> bool {
    safe_integral(epoch)
        && epoch >= MIN_FOUR_DIGIT_YEAR_MS as f64
        && epoch <= MAX_FOUR_DIGIT_YEAR_MS as f64
}

/// Format one epoch as canonical UTC RFC 3339 text.
pub fn format_four_digit_year_instant(epoch: f64) -> Option<String> {
    if !is_four_digit_year_instant(epoch) {
        return None;
    }
    calendar::format_utc_instant(epoch as i64)
}

/// Validate and canonicalize one raw IANA zone selector.
pub fn canonicalize_time_zone(value: &str) -> TimeZoneResult {
    if value.is_empty() {
        return TimeZoneResult::Rejected {
            reason: TimeZoneRejection::Blank,
            cause: None,
        };
    }
    if value.trim() != value {
        return TimeZoneResult::Rejected {
            reason: TimeZoneRejection::Padded,
            cause: None,
        };
    }
    if !tz::valid_zone_shape(value) {
        return TimeZoneResult::Rejected {
            reason: TimeZoneRejection::NotAreaLocation,
            cause: None,
        };
    }
    match tz::canonical_zone(value) {
        Some(time_zone) if time_zone == "UTC" || tz::valid_zone_shape(&time_zone) => {
            TimeZoneResult::Accepted { time_zone }
        }
        Some(_) => TimeZoneResult::Rejected {
            reason: TimeZoneRejection::NotCanonicalShape,
            cause: None,
        },
        None => TimeZoneResult::Rejected {
            reason: TimeZoneRejection::Unsupported,
            cause: Some("platform tzdata does not contain the zone".into()),
        },
    }
}

/// Resolve one local wall-clock value, choosing the earlier overlap and refusing gaps.
pub fn resolve_local_instant(
    time: LocalCalendarTime,
    time_zone: &str,
) -> Result<Option<i64>, String> {
    if !real_calendar_date(time)
        || time.hour > 23
        || time.minute > 59
        || time.second > 59
        || time.millisecond > 999
    {
        return Err("calendar value does not exist".into());
    }
    match canonicalize_time_zone(time_zone) {
        TimeZoneResult::Accepted { time_zone } => {
            Ok(tz::resolve_local(time.date_time(), &time_zone))
        }
        TimeZoneResult::Rejected { reason, .. } => Err(format!(
            "time zone is not a known canonical zone: {reason:?}"
        )),
    }
}
