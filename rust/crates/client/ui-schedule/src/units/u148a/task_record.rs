//! Catalog vocabulary shared by the Session surfaces and Host task management,
//! ported from `task-record.ts`.

use super::model::{ScheduleCatalogEntry, ScheduleRecord, ScheduleTarget};
use super::text::rrule_rule_fields;

/// Earliest scheduled delivery after applying the Host's current admission interval:
/// the later of the occurrence and delivery floor, without changing the stored rule.
pub fn task_next_run_at(scheduled_at: &str, delivery_floor_ends_at: Option<&str>) -> String {
    if let Some(floor) = delivery_floor_ends_at {
        let floor_ms = super::cron::parse_instant_ms_lenient(floor);
        let scheduled_ms = super::cron::parse_instant_ms_lenient(scheduled_at);
        if floor_ms > scheduled_ms {
            return floor.to_owned();
        }
    }
    scheduled_at.to_owned()
}

/// The reusable target Session, or the latest per-execution Session when one exists.
pub fn task_session_id<'a>(
    target: &'a ScheduleTarget,
    last_delivery: Option<&'a super::model::ScheduleDeliveryReceipt>,
) -> Option<&'a str> {
    match target {
        ScheduleTarget::New { .. } => {
            last_delivery.map(|delivery| delivery.target_session_id.as_str())
        }
        ScheduleTarget::Session { session_id } | ScheduleTarget::NewOnce { session_id, .. } => {
            Some(session_id)
        }
    }
}

/// Guided timing choices; rules that cannot round-trip through the form stay custom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostFrequencyKind {
    Once,
    Minutely,
    Hourly,
    Daily,
    Weekly,
    Monthly,
    Custom,
}

impl HostFrequencyKind {
    /// The oracle's string discriminants.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Once => "once",
            Self::Minutely => "minutely",
            Self::Hourly => "hourly",
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
            Self::Custom => "custom",
        }
    }
}

/// Guided timing kind of one stored RRULE record; unsupported rules stay custom.
pub fn host_frequency_kind(rrule_text: &str) -> HostFrequencyKind {
    // DTSTART(?:;TZID=...)?:\d{8}T\d{4}(\d{2})Z? — capture the seconds field.
    let Some(anchor_seconds) = dtstart_seconds(rrule_text) else {
        return HostFrequencyKind::Custom;
    };
    let fields = rrule_rule_fields(rrule_text);
    let freq = fields.get("FREQ").map(String::as_str);
    let get = |key: &str| fields.get(key).map(String::as_str);
    if get("COUNT") == Some("1") && fields.len() == 2 && freq == Some("DAILY") {
        return HostFrequencyKind::Once;
    }
    if fields.contains_key("COUNT")
        || fields.contains_key("UNTIL")
        || fields.contains_key("BYSECOND")
    {
        return HostFrequencyKind::Custom;
    }
    let keys: Vec<&str> = fields.keys().map(String::as_str).collect();
    let allowed = |names: &[&str]| keys.iter().all(|key| names.contains(key));
    let one_or_two_digits = |text: &str| {
        !text.is_empty() && text.len() <= 2 && text.bytes().all(|b| b.is_ascii_digit())
    };
    if freq == Some("MINUTELY") && allowed(&["FREQ", "INTERVAL"]) {
        return HostFrequencyKind::Minutely;
    }
    if freq == Some("HOURLY") && allowed(&["FREQ", "INTERVAL"]) {
        return HostFrequencyKind::Hourly;
    }
    if freq == Some("DAILY")
        && anchor_seconds == "00"
        && allowed(&["FREQ", "INTERVAL", "BYHOUR", "BYMINUTE", "BYSETPOS"])
        && ((!fields.contains_key("BYHOUR")
            && !fields.contains_key("BYMINUTE")
            && !fields.contains_key("BYSETPOS"))
            || (one_or_two_digits(get("BYHOUR").unwrap_or(""))
                && one_or_two_digits(get("BYMINUTE").unwrap_or(""))
                && (!fields.contains_key("BYSETPOS") || get("BYSETPOS") == Some("1"))))
    {
        return HostFrequencyKind::Daily;
    }
    if freq == Some("WEEKLY")
        && allowed(&["FREQ", "INTERVAL", "BYDAY"])
        && get("BYDAY")
            .unwrap_or("")
            .split(',')
            .all(|day| matches!(day, "MO" | "TU" | "WE" | "TH" | "FR" | "SA" | "SU"))
    {
        return HostFrequencyKind::Weekly;
    }
    if freq == Some("MONTHLY")
        && allowed(&["FREQ", "INTERVAL", "BYMONTHDAY", "BYSETPOS"])
        && get("BYSETPOS") == Some("1")
        && is_monthday_pair(get("BYMONTHDAY").unwrap_or(""))
    {
        return HostFrequencyKind::Monthly;
    }
    HostFrequencyKind::Custom
}

fn is_monthday_pair(text: &str) -> bool {
    // /^\d{1,2},-1$/
    let Some((first, second)) = text.split_once(',') else {
        return false;
    };
    second == "-1"
        && !first.is_empty()
        && first.len() <= 2
        && first.bytes().all(|b| b.is_ascii_digit())
}

/// The two seconds digits captured from the DTSTART anchor, validating its shape.
fn dtstart_seconds(rrule_text: &str) -> Option<String> {
    for line in rrule_text.lines() {
        if let Some(rest) = line.strip_prefix("DTSTART") {
            let value = if let Some(v) = rest.strip_prefix(':') {
                v
            } else if rest.starts_with(";TZID=") {
                rest.split_once(':')?.1
            } else {
                continue;
            };
            // \d{8}T\d{4}(\d{2})Z?
            if value.len() >= 15
                && value[..8].bytes().all(|b| b.is_ascii_digit())
                && value.as_bytes().get(8) == Some(&b'T')
                && value[9..15].bytes().all(|b| b.is_ascii_digit())
                && (value.len() == 15 || value.len() == 16 && value.ends_with('Z'))
            {
                return Some(value[13..15].to_owned());
            }
        }
    }
    None
}

/// Convenience record-level accessors used by the catalog surfaces.
pub struct TaskView<'a> {
    pub entry: &'a ScheduleCatalogEntry,
}

impl TaskView<'_> {
    /// `taskNextRunAt` over the catalog entry.
    pub fn next_run_at(&self) -> String {
        task_next_run_at(
            self.entry.scheduled_at(),
            self.entry.delivery_floor_ends_at.as_deref(),
        )
    }

    /// `taskSessionId` over the catalog entry.
    pub fn session_id(&self) -> Option<&str> {
        task_session_id(&self.entry.target, self.entry.last_delivery.as_ref())
    }
}

/// Whether one record kind stores a wall-clock zone.
pub fn record_time_zone(record: &ScheduleRecord) -> Option<String> {
    match record {
        ScheduleRecord::RRule(r) => rrule_tzid(&r.rrule),
        ScheduleRecord::After(_) | ScheduleRecord::At(_) | ScheduleRecord::Every(_) => None,
        ScheduleRecord::Daily(r) => Some(r.time_zone.clone()),
        ScheduleRecord::Weekly(r) => Some(r.time_zone.clone()),
        ScheduleRecord::Cron(r) => Some(r.time_zone.clone()),
    }
}

/// `/^DTSTART;TZID=([^:]+):/m` over the stored rule text.
fn rrule_tzid(rrule_text: &str) -> Option<String> {
    for line in rrule_text.lines() {
        if let Some(rest) = line.strip_prefix("DTSTART;TZID=") {
            if let Some((zone, _)) = rest.split_once(':') {
                return Some(zone.to_owned());
            }
        }
    }
    None
}
