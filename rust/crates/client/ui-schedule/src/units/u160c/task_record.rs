//! Catalog vocabulary shared by Session surfaces and Host task management,
//! ported from `task-record.ts`.

use std::collections::BTreeMap;

use crate::units::u148a::cron::parse_instant_ms;
use crate::units::u148a::model::{RRuleScheduleRecord, ScheduleTarget};

/// Earliest scheduled delivery after applying the Host's current admission interval.
///
/// Invalid instants compare as JavaScript `NaN`: they cannot order before or
/// after another value, so the stored occurrence is retained.
pub fn task_next_run_at(scheduled_at: &str, delivery_floor_ends_at: Option<&str>) -> String {
    if let Some(floor) = delivery_floor_ends_at {
        match (parse_instant_ms(floor), parse_instant_ms(scheduled_at)) {
            (Some(floor_ms), Some(scheduled_ms)) if floor_ms > scheduled_ms => {
                return floor.to_owned();
            }
            _ => {}
        }
    }
    scheduled_at.to_owned()
}

/// The reusable target Session, or the latest per-execution Session when one exists.
pub fn task_session_id<'a>(
    target: &'a ScheduleTarget,
    last_delivery: Option<&'a crate::units::u148a::model::ScheduleDeliveryReceipt>,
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

/// RRULE fields read for presentation; dispatch remains owned by the Host.
///
/// Values are optional because the oracle's unchecked tuple cast can insert
/// `undefined` for a malformed field while still making `has(key)` true.
pub fn rule_fields(rrule: &str) -> BTreeMap<String, Option<String>> {
    let mut fields = BTreeMap::new();
    for line in rrule.lines() {
        if let Some(rest) = line.strip_prefix("RRULE:") {
            if !rest.is_empty() {
                for field in rest.split(';') {
                    let mut parts = field.split('=');
                    let key = parts.next().unwrap_or_default().to_owned();
                    let value = parts.next().map(str::to_owned);
                    fields.insert(key, value);
                }
            }
            break;
        }
    }
    fields
}

fn field<'a>(fields: &'a BTreeMap<String, Option<String>>, key: &str) -> Option<&'a str> {
    fields.get(key).and_then(|value| value.as_deref())
}

fn one_or_two_digits(text: &str) -> bool {
    !text.is_empty() && text.len() <= 2 && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn valid_weekday_list(text: &str) -> bool {
    text.split(',')
        .all(|day| matches!(day, "MO" | "TU" | "WE" | "TH" | "FR" | "SA" | "SU"))
}

fn valid_monthday_pair(text: &str) -> bool {
    let Some((day, last)) = text.split_once(',') else {
        return false;
    };
    last == "-1" && one_or_two_digits(day)
}

/// Seconds captured from a strict whole-line DTSTART anchor, or `None` when the
/// anchor is absent or malformed.
fn dtstart_anchor_seconds(rrule: &str) -> Option<&str> {
    for line in rrule.lines() {
        let Some(rest) = line.strip_prefix("DTSTART") else {
            continue;
        };
        let value = if let Some(value) = rest.strip_prefix(':') {
            value
        } else if rest.starts_with(";TZID=") {
            let Some((zone, value)) = rest.split_once(':') else {
                continue;
            };
            if zone.len() <= ";TZID=".len() {
                continue;
            }
            value
        } else {
            continue;
        };
        // ^\d{8}T\d{4}(\d{2})Z?$ — the regex anchors the whole line.
        if value.len() == 15 || value.len() == 16 && value.ends_with('Z') {
            let bytes = value.as_bytes();
            if bytes[..8].iter().all(|byte| byte.is_ascii_digit())
                && bytes[8] == b'T'
                && bytes[9..15].iter().all(|byte| byte.is_ascii_digit())
            {
                return Some(&value[13..15]);
            }
        }
    }
    None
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
    pub const fn as_str(self) -> &'static str {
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

/// Guided timing kind of one authoritative RRULE record.
pub fn host_frequency_kind(task: &RRuleScheduleRecord) -> HostFrequencyKind {
    let Some(anchor_seconds) = dtstart_anchor_seconds(&task.rrule) else {
        return HostFrequencyKind::Custom;
    };
    let fields = rule_fields(&task.rrule);
    let freq = field(&fields, "FREQ");
    if field(&fields, "COUNT") == Some("1") && fields.len() == 2 && freq == Some("DAILY") {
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
            || (one_or_two_digits(field(&fields, "BYHOUR").unwrap_or(""))
                && one_or_two_digits(field(&fields, "BYMINUTE").unwrap_or(""))
                && (!fields.contains_key("BYSETPOS") || field(&fields, "BYSETPOS") == Some("1"))))
    {
        return HostFrequencyKind::Daily;
    }
    if freq == Some("WEEKLY")
        && allowed(&["FREQ", "INTERVAL", "BYDAY"])
        && valid_weekday_list(field(&fields, "BYDAY").unwrap_or(""))
    {
        return HostFrequencyKind::Weekly;
    }
    if freq == Some("MONTHLY")
        && allowed(&["FREQ", "INTERVAL", "BYMONTHDAY", "BYSETPOS"])
        && field(&fields, "BYSETPOS") == Some("1")
        && valid_monthday_pair(field(&fields, "BYMONTHDAY").unwrap_or(""))
    {
        return HostFrequencyKind::Monthly;
    }
    HostFrequencyKind::Custom
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u148a::model::{ScheduleDeliveryReceipt, ScheduleSessionCreateSpec};

    fn rrule(rrule: &str) -> RRuleScheduleRecord {
        RRuleScheduleRecord {
            id: "task".into(),
            title: "title".into(),
            prompt: "prompt".into(),
            rrule: rrule.into(),
            scheduled_at: "2026-07-01T09:00:00.000Z".into(),
        }
    }

    #[test]
    fn next_run_uses_later_floor() {
        assert_eq!(
            task_next_run_at("2026-07-01T09:00:00.000Z", Some("2026-07-01T10:00:00.000Z"),),
            "2026-07-01T10:00:00.000Z",
        );
        assert_eq!(
            task_next_run_at("2026-07-01T11:00:00.000Z", Some("2026-07-01T10:00:00.000Z"),),
            "2026-07-01T11:00:00.000Z",
        );
    }

    #[test]
    fn target_session_prefers_reused_or_latest_session() {
        let receipt = ScheduleDeliveryReceipt {
            scheduled_at: "a".into(),
            delivered_at: "b".into(),
            message_id: "m".into(),
            target_session_id: "latest".into(),
        };
        assert_eq!(
            task_session_id(
                &ScheduleTarget::New {
                    create: ScheduleSessionCreateSpec::default(),
                },
                Some(&receipt),
            ),
            Some("latest"),
        );
        assert_eq!(
            task_session_id(
                &ScheduleTarget::NewOnce {
                    session_id: "fixed".into(),
                    create: ScheduleSessionCreateSpec::default(),
                },
                Some(&receipt),
            ),
            Some("fixed"),
        );
    }

    #[test]
    fn rule_fields_match_rrule_line_only() {
        let fields = rule_fields("X-RRULE:FREQ=NOPE\nRRULE:FREQ=DAILY;INTERVAL=2");
        assert_eq!(field(&fields, "FREQ"), Some("DAILY"));
        assert_eq!(field(&fields, "INTERVAL"), Some("2"));
    }

    #[test]
    fn frequency_kinds_round_trip_guided_rules() {
        assert_eq!(
            host_frequency_kind(&rrule("DTSTART:20260701T090000Z\nRRULE:FREQ=DAILY;COUNT=1")),
            HostFrequencyKind::Once,
        );
        assert_eq!(
            host_frequency_kind(&rrule(
                "DTSTART:20260701T090000Z\nRRULE:FREQ=MINUTELY;INTERVAL=15"
            )),
            HostFrequencyKind::Minutely,
        );
        assert_eq!(
            host_frequency_kind(&rrule(
                "DTSTART;TZID=UTC:20260701T090000Z\nRRULE:FREQ=DAILY;BYHOUR=9;BYMINUTE=0;BYSETPOS=1"
            )),
            HostFrequencyKind::Daily,
        );
        assert_eq!(
            host_frequency_kind(&rrule(
                "DTSTART:20260701T090000Z\nRRULE:FREQ=WEEKLY;BYDAY=MO,FR"
            )),
            HostFrequencyKind::Weekly,
        );
        assert_eq!(
            host_frequency_kind(&rrule(
                "DTSTART:20260701T090000Z\nRRULE:FREQ=MONTHLY;BYMONTHDAY=15,-1;BYSETPOS=1"
            )),
            HostFrequencyKind::Monthly,
        );
        assert_eq!(
            host_frequency_kind(&rrule(
                "DTSTART:20260701T090000Z\nRRULE:FREQ=DAILY;UNTIL=20260801T000000Z"
            )),
            HostFrequencyKind::Custom,
        );
    }
}
