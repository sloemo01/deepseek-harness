//! ECMAScript-compatible `Date.prototype.toISOString` formatting.
//!
//! Session headers store Unix epoch milliseconds while the tool wire format
//! carries ISO strings. This module implements the calendar conversion locally
//! instead of relying on platform timezone or locale behavior.

use super::error::InvalidTimestampError;

const MILLIS_PER_SECOND: i64 = 1_000;
const MILLIS_PER_DAY: i64 = 86_400_000;
/// ECMAScript time clipping range: exactly +/-100,000,000 days.
const MAX_ECMASCRIPT_TIME: f64 = 8_640_000_000_000_000.0;

/// Format a non-negative integer Unix epoch millisecond timestamp exactly as
/// JavaScript's `new Date(millis).toISOString()` would.
///
/// This is a convenience wrapper for the validated Session-header type. Use
/// [`format_iso8601_time_millis`] when a projected activity value retains the
/// full JavaScript number contract.
pub fn format_iso8601_millis(millis: u64) -> Result<String, InvalidTimestampError> {
    format_iso8601_time_millis(millis as f64)
}

/// Format one JavaScript Date time value exactly as
/// `new Date(value).toISOString()` would.
///
/// The conversion first applies ECMAScript time clipping: non-finite input and
/// magnitudes greater than `8.64e15` fail, while finite fractional input is
/// truncated toward zero. Years zero through 9999 use four digits; years
/// outside that interval use the expanded signed six-digit form mandated by
/// ECMAScript's ISO format.
pub fn format_iso8601_time_millis(time: f64) -> Result<String, InvalidTimestampError> {
    if !time.is_finite() || time.abs() > MAX_ECMASCRIPT_TIME {
        return Err(InvalidTimestampError::new(time));
    }

    // Date construction stores TimeClip(time), whose finite branch truncates
    // toward zero. The clipped range is far inside the exact `i64` range.
    let clipped = time.trunc() as i64;
    let days = clipped.div_euclid(MILLIS_PER_DAY);
    let mut milliseconds_of_day = clipped.rem_euclid(MILLIS_PER_DAY);
    let (year, month, day) = civil_from_days(days);

    let hour = milliseconds_of_day / (3_600 * MILLIS_PER_SECOND);
    milliseconds_of_day %= 3_600 * MILLIS_PER_SECOND;
    let minute = milliseconds_of_day / (60 * MILLIS_PER_SECOND);
    milliseconds_of_day %= 60 * MILLIS_PER_SECOND;
    let second = milliseconds_of_day / MILLIS_PER_SECOND;
    let millisecond = milliseconds_of_day % MILLIS_PER_SECOND;

    let year_text = if (0..=9_999).contains(&year) {
        format!("{year:04}")
    } else if year >= 0 {
        format!("+{year:06}")
    } else {
        format!("-{:06}", year.unsigned_abs())
    };

    Ok(format!(
        "{year_text}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millisecond:03}Z"
    ))
}

/// Convert days since 1970-01-01 to a proleptic Gregorian civil date.
///
/// This is Howard Hinnant's `civil_from_days` algorithm, evaluated in `i64`.
/// The input range here is bounded by ECMAScript time clipping, far inside
/// integer overflow range.
fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    if month <= 2 {
        year += 1;
    }
    (year, month as u32, day as u32)
}

#[cfg(test)]
mod tests {
    use super::{format_iso8601_millis, format_iso8601_time_millis};

    #[test]
    fn formats_epoch_and_millisecond_precision() {
        assert_eq!(
            format_iso8601_millis(0).unwrap(),
            "1970-01-01T00:00:00.000Z"
        );
        assert_eq!(
            format_iso8601_millis(1).unwrap(),
            "1970-01-01T00:00:00.001Z"
        );
        assert_eq!(
            format_iso8601_millis(10).unwrap(),
            "1970-01-01T00:00:00.010Z"
        );
        assert_eq!(
            format_iso8601_millis(100).unwrap(),
            "1970-01-01T00:00:00.100Z"
        );
    }

    #[test]
    fn truncates_fractional_time_like_time_clip() {
        assert_eq!(
            format_iso8601_time_millis(1.9).unwrap(),
            "1970-01-01T00:00:00.001Z"
        );
        assert_eq!(
            format_iso8601_time_millis(-1.9).unwrap(),
            "1969-12-31T23:59:59.999Z"
        );
    }

    #[test]
    fn formats_modern_zero_and_expanded_years() {
        assert_eq!(
            format_iso8601_millis(1_767_225_600_000).unwrap(),
            "2026-01-01T00:00:00.000Z"
        );
        assert_eq!(
            format_iso8601_time_millis(-62_167_219_200_000.0).unwrap(),
            "0000-01-01T00:00:00.000Z"
        );
        assert_eq!(
            format_iso8601_millis(8_640_000_000_000_000).unwrap(),
            "+275760-09-13T00:00:00.000Z"
        );
        assert_eq!(
            format_iso8601_time_millis(-8_640_000_000_000_000.0).unwrap(),
            "-271821-04-20T00:00:00.000Z"
        );
    }

    #[test]
    fn rejects_values_outside_javascript_date_range() {
        assert!(format_iso8601_millis(8_640_000_000_000_001).is_err());
        assert!(format_iso8601_time_millis(f64::NAN).is_err());
        assert!(format_iso8601_time_millis(f64::INFINITY).is_err());
    }
}
