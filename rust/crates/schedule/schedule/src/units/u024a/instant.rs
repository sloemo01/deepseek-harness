//! Strict instant and local-calendar vocabulary mirroring `dsh-util-time`'s
//! instant semantics: canonical four-digit-year RFC 3339 UTC instants, strict
//! local-calendar validation, and explicit-offset parsing.
//!
//! Epoch values are milliseconds as `i64`; the TypeScript safe-integer domain
//! is narrower than `i64`, so every representable value fits.

/// Inclusive lower epoch-millisecond bound of a four-digit-year RFC 3339 UTC instant.
pub const MIN_FOUR_DIGIT_YEAR_MS: i64 = -62_135_596_800_000;
/// Inclusive upper epoch-millisecond bound of a four-digit-year RFC 3339 UTC instant.
pub const MAX_FOUR_DIGIT_YEAR_MS: i64 = 253_402_300_799_999;

/// Milliseconds in one day.
pub const DAY_MS: i64 = 86_400_000;

/// Exact calendar fields of one local wall-clock value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalCalendarTime {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub millisecond: u16,
}

/// Why an RFC 3339 instant string is unusable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstantRejection {
    NotRfc3339,
    OutOfRange,
    NotACalendarDate,
    InvalidNumericOffset,
}

/// Why a local calendar selector is unusable.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalCalendarRejection {
    Malformed,
    OutOfRange,
    NotACalendarDate,
}

/// Discriminated result of parsing one RFC 3339 instant string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstantResult {
    Accepted { epoch: i64 },
    Rejected { reason: InstantRejection },
}

/// Discriminated result of parsing one local calendar selector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalCalendarResult {
    Accepted { time: LocalCalendarTime },
    Rejected { reason: LocalCalendarRejection },
}

pub fn leap_year(year: i32) -> bool {
    year % 4 == 0 && (year % 100 != 0 || year % 400 == 0)
}

pub fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if leap_year(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// Days from civil epoch conversion (Howard Hinnant), 1970-01-01 = 0.
pub fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let year = year - i32::from(month <= 2);
    let era = if year >= 0 { year } else { year - 399 } / 400;
    let yoe = year - era * 400;
    let mp = (i32::from(month) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i32::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    i64::from(era) * 146_097 + i64::from(doe) - 719_468
}

/// Inverse of `days_from_civil`: civil date of one epoch day.
pub fn civil_from_days(day: i64) -> (i32, u8, u8) {
    let day = day + 719_468;
    let era = if day >= 0 { day } else { day - 146_096 } / 146_097;
    let doe = day - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = year + i64::from(m <= 2);
    (year as i32, m as u8, d as u8)
}

/// Whether one calendar date-time combination exists in the proleptic Gregorian calendar.
pub fn valid_calendar(time: LocalCalendarTime) -> bool {
    (1..=12).contains(&time.month)
        && time.day >= 1
        && time.day <= days_in_month(time.year, time.month)
        && time.hour <= 23
        && time.minute <= 59
        && time.second <= 59
        && time.millisecond <= 999
}

/// UTC-shaped epoch milliseconds of one valid local calendar value.
pub fn wall_epoch(time: LocalCalendarTime) -> i64 {
    days_from_civil(time.year, time.month, time.day) * DAY_MS
        + i64::from(time.hour) * 3_600_000
        + i64::from(time.minute) * 60_000
        + i64::from(time.second) * 1_000
        + i64::from(time.millisecond)
}

/// Calendar fields of one epoch interpreted as UTC-shaped wall time.
pub fn calendar_of(epoch: i64) -> LocalCalendarTime {
    let days = epoch.div_euclid(DAY_MS);
    let within = epoch.rem_euclid(DAY_MS);
    let (year, month, day) = civil_from_days(days);
    LocalCalendarTime {
        year,
        month,
        day,
        hour: (within / 3_600_000) as u8,
        minute: ((within % 3_600_000) / 60_000) as u8,
        second: ((within % 60_000) / 1_000) as u8,
        millisecond: (within % 1_000) as u16,
    }
}

fn digits2(text: &str, index: usize) -> Option<u32> {
    let bytes = text.as_bytes();
    let pair = [bytes.get(index)?, bytes.get(index + 1)?];
    if pair.iter().all(|byte| byte.is_ascii_digit()) {
        Some((pair[0] - b'0') as u32 * 10 + (pair[1] - b'0') as u32)
    } else {
        None
    }
}

fn digits4(text: &str, index: usize) -> Option<u32> {
    let bytes = text.as_bytes();
    let slice = bytes.get(index..index + 4)?;
    if slice.len() == 4 && slice.iter().all(|byte| byte.is_ascii_digit()) {
        slice.iter().fold(Some(0u32), |acc, byte| {
            acc.map(|value| value * 10 + (byte - b'0') as u32)
        })
    } else {
        None
    }
}

/// Read one local calendar selector strictly, without consulting a process zone.
pub fn parse_local_calendar(date: &str, time: &str) -> LocalCalendarResult {
    let malformed = LocalCalendarResult::Rejected {
        reason: LocalCalendarRejection::Malformed,
    };
    if date.len() != 10
        || date.as_bytes().get(4) != Some(&b'-')
        || date.as_bytes().get(7) != Some(&b'-')
    {
        return malformed;
    }
    if !(8..=12).contains(&time.len())
        || time.as_bytes().get(2) != Some(&b':')
        || time.as_bytes().get(5) != Some(&b':')
    {
        return malformed;
    }
    let (Some(year), Some(month), Some(day)) =
        (digits4(date, 0), digits2(date, 5), digits2(date, 8))
    else {
        return malformed;
    };
    let (Some(hour), Some(minute), Some(second)) =
        (digits2(time, 0), digits2(time, 3), digits2(time, 6))
    else {
        return malformed;
    };
    let millisecond = if time.len() == 8 {
        0
    } else {
        if time.as_bytes().get(8) != Some(&b'.') || time.len() > 12 {
            return malformed;
        }
        let fraction = &time[9..];
        if fraction.is_empty()
            || fraction.len() > 3
            || !fraction.bytes().all(|byte| byte.is_ascii_digit())
        {
            return malformed;
        }
        format!("{fraction:0<3}").parse::<u16>().unwrap_or(0)
    };
    if year == 0 || hour > 23 || minute > 59 || second > 59 {
        return LocalCalendarResult::Rejected {
            reason: LocalCalendarRejection::OutOfRange,
        };
    }
    let parts = LocalCalendarTime {
        year: year as i32,
        month: month as u8,
        day: day as u8,
        hour: hour as u8,
        minute: minute as u8,
        second: second as u8,
        millisecond,
    };
    if !valid_calendar(parts) {
        return LocalCalendarResult::Rejected {
            reason: LocalCalendarRejection::NotACalendarDate,
        };
    }
    LocalCalendarResult::Accepted { time: parts }
}

/// Parse one RFC 3339 instant whose numeric offset is part of the input.
///
/// Mirrors `parseOffsetInstant`: the strict profile requires `YYYY-MM-DD`,
/// `THH:mm:ss`, optional 1-3 digit fraction, and `Z` or a numeric offset.
pub fn parse_offset_instant(value: &str) -> InstantResult {
    let rejected = |reason| InstantResult::Rejected { reason };
    // Strict shape: year(4)-month(2)-day(2)T hour(2):minute(2):second(2) [.fff] (Z|+hh:mm|-hh:mm)
    let bytes = value.as_bytes();
    if value.len() < 20
        || bytes.get(4) != Some(&b'-')
        || bytes.get(7) != Some(&b'-')
        || bytes.get(10) != Some(&b'T')
        || bytes.get(13) != Some(&b':')
        || bytes.get(16) != Some(&b':')
    {
        return rejected(InstantRejection::NotRfc3339);
    }
    let (Some(year), Some(month), Some(day)) =
        (digits4(value, 0), digits2(value, 5), digits2(value, 8))
    else {
        return rejected(InstantRejection::NotRfc3339);
    };
    let (Some(hour), Some(minute), Some(second)) =
        (digits2(value, 11), digits2(value, 14), digits2(value, 17))
    else {
        return rejected(InstantRejection::NotRfc3339);
    };
    let mut cursor = 19usize;
    let mut millisecond = 0u16;
    if bytes.get(cursor) == Some(&b'.') {
        let fraction_start = cursor + 1;
        let mut end = fraction_start;
        while end < value.len() && bytes[end].is_ascii_digit() {
            end += 1;
        }
        let count = end - fraction_start;
        if !(1..=3).contains(&count) {
            return rejected(InstantRejection::NotRfc3339);
        }
        let fraction = &value[fraction_start..end];
        millisecond = format!("{fraction:0<3}").parse::<u16>().unwrap_or(0);
        cursor = end;
    }
    let zone = &value[cursor..];
    if zone != "Z"
        && !(zone.len() == 6
            && matches!(zone.as_bytes()[0], b'+' | b'-')
            && zone.as_bytes()[3] == b':'
            && zone[1..3].bytes().all(|byte| byte.is_ascii_digit())
            && zone[4..6].bytes().all(|byte| byte.is_ascii_digit()))
    {
        return rejected(InstantRejection::NotRfc3339);
    }
    if year == 0 || hour > 23 || minute > 59 || second > 59 {
        return rejected(InstantRejection::OutOfRange);
    }
    let parts = LocalCalendarTime {
        year: year as i32,
        month: month as u8,
        day: day as u8,
        hour: hour as u8,
        minute: minute as u8,
        second: second as u8,
        millisecond,
    };
    if !valid_calendar(parts) {
        return rejected(InstantRejection::NotACalendarDate);
    }
    let local_epoch = wall_epoch(parts);
    if zone == "Z" {
        return InstantResult::Accepted { epoch: local_epoch };
    }
    let offset_hour = zone[1..3].parse::<i64>().unwrap_or(0);
    let offset_minute = zone[4..6].parse::<i64>().unwrap_or(0);
    if offset_hour > 23
        || offset_minute > 59
        || (zone.starts_with('-') && offset_hour == 0 && offset_minute == 0)
    {
        return rejected(InstantRejection::InvalidNumericOffset);
    }
    let direction: i64 = if zone.starts_with('+') { 1 } else { -1 };
    InstantResult::Accepted {
        epoch: local_epoch - direction * (offset_hour * 60 + offset_minute) * 60_000,
    }
}

/// Whether an integral epoch is inside the four-digit-year range.
pub fn in_four_digit_year_range(epoch: i64) -> bool {
    epoch >= MIN_FOUR_DIGIT_YEAR_MS && epoch <= MAX_FOUR_DIGIT_YEAR_MS
}

/// Whether an epoch is representable as a canonical four-digit-year RFC 3339 UTC instant.
pub fn is_four_digit_year_instant(epoch: i64) -> bool {
    in_four_digit_year_range(epoch)
}

/// Format one epoch as the canonical four-digit-year RFC 3339 UTC instant,
/// exactly as `new Date(epoch).toISOString()` renders in-range values.
pub fn format_instant(epoch: i64) -> String {
    let parts = calendar_of(epoch);
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        parts.year,
        parts.month,
        parts.day,
        parts.hour,
        parts.minute,
        parts.second,
        parts.millisecond
    )
}

/// Format one epoch inside the four-digit-year range, or `None` when unrepresentable.
pub fn format_four_digit_year_instant(epoch: i64) -> Option<String> {
    if !in_four_digit_year_range(epoch) {
        return None;
    }
    Some(format_instant(epoch))
}

/// Validate one canonical four-digit-year RFC 3339 UTC instant, mirroring `fourDigitYearEpoch`.
pub fn four_digit_year_epoch(value: &str) -> InstantResult {
    let bytes = value.as_bytes();
    let shape = value.len() == 24
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[10] == b'T'
        && bytes[13] == b':'
        && bytes[16] == b':'
        && bytes[19] == b'.'
        && bytes[23] == b'Z'
        && !value.starts_with("0000")
        && digits4(value, 0).is_some()
        && digits2(value, 5).is_some_and(|month| (1..=12).contains(&month))
        && digits2(value, 8).is_some_and(|day| (1..=31).contains(&day))
        && digits2(value, 11).is_some_and(|hour| hour <= 23)
        && digits2(value, 14).is_some_and(|minute| minute <= 59)
        && digits2(value, 17).is_some_and(|second| second <= 59)
        && value[20..23].bytes().all(|byte| byte.is_ascii_digit());
    if !shape {
        return InstantResult::Rejected {
            reason: InstantRejection::NotRfc3339,
        };
    }
    match parse_offset_instant(value) {
        InstantResult::Accepted { epoch } => {
            if in_four_digit_year_range(epoch) && format_instant(epoch) == value {
                InstantResult::Accepted { epoch }
            } else {
                InstantResult::Rejected {
                    reason: InstantRejection::NotACalendarDate,
                }
            }
        }
        InstantResult::Rejected { .. } => InstantResult::Rejected {
            reason: InstantRejection::NotACalendarDate,
        },
    }
}

/// One calendar date as an epoch-day ordinal with Gregorian arithmetic.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct PlainDate {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl PlainDate {
    pub fn from_epoch_day(day: i64) -> Self {
        let (year, month, d) = civil_from_days(day);
        Self {
            year,
            month,
            day: d,
        }
    }

    pub fn epoch_day(self) -> i64 {
        days_from_civil(self.year, self.month, self.day)
    }

    /// ISO weekday: Monday 1 through Sunday 7. Epoch day 0 (1970-01-01) is a Thursday.
    pub fn day_of_week(self) -> u8 {
        ((self.epoch_day() + 3).rem_euclid(7) + 1) as u8
    }

    pub fn add_days(self, days: i64) -> Self {
        Self::from_epoch_day(self.epoch_day() + days)
    }

    /// Add whole months, clamping the day into the target month (Temporal's `overflow: constrain` default).
    pub fn add_months(self, months: i64) -> Self {
        let total = i64::from(self.year) * 12 + i64::from(self.month) - 1 + months;
        let year = total.div_euclid(12) as i32;
        let month = (total.rem_euclid(12) + 1) as u8;
        let day = self.day.min(days_in_month(year, month));
        Self { year, month, day }
    }

    pub fn add_years(self, years: i64) -> Self {
        self.add_months(years * 12)
    }

    /// Replace the day of month, clamping into the month like Temporal `.with()` constrained arithmetic.
    pub fn with_day(self, day: u8) -> Self {
        let clamped = day.min(days_in_month(self.year, self.month));
        Self {
            day: clamped,
            ..self
        }
    }

    /// The first of this date's month.
    pub fn first_of_month(self) -> Self {
        Self { day: 1, ..self }
    }
}

/// Project an explicit instant into a calendar date using a zone offset in milliseconds.
pub fn date_in_offset(epoch: i64, offset_ms: i64) -> PlainDate {
    let shifted = epoch + offset_ms;
    PlainDate::from_epoch_day(shifted.div_euclid(DAY_MS))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_epoch_zero() {
        assert_eq!(format_instant(0), "1970-01-01T00:00:00.000Z");
    }

    #[test]
    fn parses_canonical_round_trip() {
        let value = "2024-02-29T12:30:45.123Z";
        match four_digit_year_epoch(value) {
            InstantResult::Accepted { epoch } => assert_eq!(format_instant(epoch), value),
            other => panic!("expected acceptance, got {other:?}"),
        }
    }

    #[test]
    fn rejects_year_zero_canonical() {
        assert!(matches!(
            four_digit_year_epoch("0000-01-01T00:00:00.000Z"),
            InstantResult::Rejected {
                reason: InstantRejection::NotRfc3339
            }
        ));
    }

    #[test]
    fn offset_applies_sign() {
        match parse_offset_instant("2024-01-01T01:00:00+01:00") {
            InstantResult::Accepted { epoch } => assert_eq!(epoch, 1_704_067_200_000),
            other => panic!("expected acceptance, got {other:?}"),
        }
    }

    #[test]
    fn negative_zero_offset_rejected() {
        assert!(matches!(
            parse_offset_instant("2024-01-01T01:00:00-00:00"),
            InstantResult::Rejected {
                reason: InstantRejection::InvalidNumericOffset
            }
        ));
    }

    #[test]
    fn weekday_epoch_is_thursday() {
        assert_eq!(PlainDate::from_epoch_day(0).day_of_week(), 4);
    }
}
