//! ISO-shaped time-context timestamp formatting shared by production and
//! replay validation.
//!
//! Rust port of `packages/context/time-context/src/timestamp.ts`, plus the
//! `canonicalizeTimeZone` contract it consumes from `dsh-util-time` (a narrow
//! cross-lane facade: the integration layer may substitute the owner crate's
//! implementation; the observable accept/refuse behavior is identical).

use super::request_zone::TimeZoneRejection;
use dsh_prelude::chrono::{Offset, TimeZone, Utc};

/// Validate a time zone as canonical UTC or an IANA `Area/Location` name.
///
/// Mirrors `canonicalizeTimeZone` from `dsh-util-time`:
/// - blank strings are `Blank`;
/// - whitespace-padded names are `Padded`;
/// - names without the `Area/Location` shape (other than UTC) are
///   `NotAreaLocation`;
/// - names the platform tz database cannot resolve are `Unsupported`.
pub fn canonicalize_time_zone(value: &str) -> Result<String, TimeZoneRejection> {
    if value.is_empty() {
        return Err(TimeZoneRejection::Blank);
    }
    if value.trim() != value {
        return Err(TimeZoneRejection::Padded);
    }
    if value == "UTC" {
        return Ok("UTC".to_string());
    }
    if !value.contains('/') {
        return Err(TimeZoneRejection::NotAreaLocation);
    }
    match value.parse::<chrono_tz::Tz>() {
        Ok(_) => Ok(value.to_string()),
        Err(_) => Err(TimeZoneRejection::Unsupported),
    }
}

/// Resolve a display zone: the explicit zone, or the process fallback (UTC
/// when the host zone cannot be determined in a sandboxed runtime).
/// Returns the canonical zone label.
pub fn resolve_time_zone(time_zone: Option<&str>) -> Result<String, String> {
    match time_zone {
        Some(zone) => match canonicalize_time_zone(zone) {
            Ok(canonical) => Ok(canonical),
            Err(_) => Err(format!(
                "time-context: invalid IANA timeZone {}",
                dsh_prelude::serde_json::to_string(&zone).expect("serialization is total")
            )),
        },
        None => Ok("UTC".to_string()),
    }
}

fn format_offset(seconds: i32) -> String {
    if seconds == 0 {
        return "+00:00".to_string();
    }
    let sign = if seconds < 0 { '-' } else { '+' };
    let absolute = seconds.unsigned_abs();
    format!("{sign}{:02}:{:02}", absolute / 3600, (absolute % 3600) / 60)
}

fn format_parts(
    naive: dsh_prelude::chrono::NaiveDateTime,
    offset_seconds: i32,
    zone_label: &str,
) -> String {
    format!(
        "{}T{}[{}]",
        naive.format("%Y-%m-%d"),
        format!(
            "{}{}",
            naive.format("%H:%M:%S"),
            format_offset(offset_seconds)
        ),
        zone_label
    )
}

/// Format an epoch millisecond value as an ISO-shaped timestamp with offset
/// and IANA zone, matching the `en-US`/`h23`/`longOffset` parts composition
/// of the TypeScript formatter: `YYYY-MM-DDTHH:MM:SS±HH:MM[Zone]`.
pub fn format_timestamp(now_ms: f64, time_zone: &str) -> String {
    let millis = now_ms as i64;
    let utc = Utc
        .timestamp_millis_opt(millis)
        .single()
        .unwrap_or_else(Utc::now);
    if time_zone == "UTC" {
        return format_parts(utc.naive_local(), 0, "UTC");
    }
    match time_zone.parse::<chrono_tz::Tz>() {
        Ok(zone) => {
            let zoned = utc.with_timezone(&zone);
            format_parts(
                zoned.naive_local(),
                zoned.offset().fix().local_minus_utc(),
                time_zone,
            )
        }
        Err(_) => format_parts(utc.naive_local(), 0, "UTC"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonicalization() {
        assert_eq!(canonicalize_time_zone("UTC").as_deref(), Ok("UTC"));
        assert_eq!(
            canonicalize_time_zone("Europe/Berlin").as_deref(),
            Ok("Europe/Berlin")
        );
        assert_eq!(canonicalize_time_zone(""), Err(TimeZoneRejection::Blank));
        assert_eq!(
            canonicalize_time_zone(" UTC"),
            Err(TimeZoneRejection::Padded)
        );
        assert_eq!(
            canonicalize_time_zone("Berlin"),
            Err(TimeZoneRejection::NotAreaLocation)
        );
        assert_eq!(
            canonicalize_time_zone("Nowhere/Place"),
            Err(TimeZoneRejection::Unsupported)
        );
    }

    #[test]
    fn timestamp_shape_utc() {
        // 2024-01-15T12:30:45Z = 1705321845000 ms
        let text = format_timestamp(1_705_321_845_000.0, "UTC");
        assert_eq!(text, "2024-01-15T12:30:45+00:00[UTC]");
    }

    #[test]
    fn timestamp_shape_zoned() {
        // Europe/Berlin is UTC+1 in January.
        let text = format_timestamp(1_705_321_845_000.0, "Europe/Berlin");
        assert_eq!(text, "2024-01-15T13:30:45+01:00[Europe/Berlin]");
    }
}
