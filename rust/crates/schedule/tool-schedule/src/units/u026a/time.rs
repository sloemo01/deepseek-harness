//! Local-time projection used by model-facing task results.

use std::fmt;
use std::str::FromStr;

use chrono::DateTime;
use chrono_tz::Tz;

use crate::units::u026a::types::ScheduleRecord;

/// Failure to project an instant into a timing record's authoritative zone.
/// The tool layer treats this as an internal Host failure, exactly like a
/// Temporal exception escaping `modelTask` in TypeScript.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScheduleTimeFormatError {
    message: String,
}

impl ScheduleTimeFormatError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for ScheduleTimeFormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ScheduleTimeFormatError {}

fn parse_zone(zone: &str) -> Result<Tz, ScheduleTimeFormatError> {
    Tz::from_str(zone)
        .map_err(|_| ScheduleTimeFormatError::new(format!("invalid schedule time zone {zone:?}")))
}

/// Read the zone committed by the DTSTART line of a normalized supported RRULE.
pub fn rrule_time_zone(rrule: &str) -> Result<String, ScheduleTimeFormatError> {
    let dtstart = rrule.lines().next().ok_or_else(|| {
        ScheduleTimeFormatError::new("schedule rrule must contain one DTSTART line")
    })?;
    if let Some(rest) = dtstart.strip_prefix("DTSTART;TZID=") {
        let (zone, value) = rest.split_once(':').ok_or_else(|| {
            ScheduleTimeFormatError::new("schedule DTSTART TZID must precede its local time")
        })?;
        if value.is_empty() {
            return Err(ScheduleTimeFormatError::new(
                "schedule DTSTART must carry a local time",
            ));
        }
        parse_zone(zone)?;
        return Ok(zone.to_owned());
    }
    if let Some(value) = dtstart.strip_prefix("DTSTART:") {
        if value.ends_with('Z') {
            return Ok("UTC".to_owned());
        }
    }
    Err(ScheduleTimeFormatError::new(
        "schedule DTSTART must end in Z or carry TZID",
    ))
}

/// Render an instant in the authoritative zone of any timing kind; elapsed and
/// absolute rules use UTC. Output uses second precision and a numeric offset,
/// matching `Temporal.ZonedDateTime.toString({ timeZoneName: 'never', smallestUnit: 'second' })`.
pub fn format_schedule_local_time(
    record: &ScheduleRecord,
    instant: &str,
) -> Result<String, ScheduleTimeFormatError> {
    let zone_name = if let Some(rrule) = record.rrule() {
        rrule_time_zone(rrule)?
    } else {
        record.explicit_time_zone().unwrap_or("UTC").to_owned()
    };
    let zone = parse_zone(&zone_name)?;
    let instant = DateTime::parse_from_rfc3339(instant).map_err(|error| {
        ScheduleTimeFormatError::new(format!("invalid schedule instant {instant:?}: {error}"))
    })?;
    let local = instant.with_timezone(&zone);
    // `%:z` is the colon-separated numeric offset required by Temporal's
    // timeZoneName-never rendering (`+00:00`, `+08:00`), not chrono's Display
    // offset spelling (`UTC`, `+08`).
    Ok(local.format("%Y-%m-%dT%H:%M:%S%:z").to_string())
}
