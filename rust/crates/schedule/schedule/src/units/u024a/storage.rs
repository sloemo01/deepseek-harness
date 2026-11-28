//! Durable Host-wide Schedule task decoding, ported from
//! `packages/schedule/schedule/src/storage.ts`.
//!
//! The version-2 task schema accepts version-1 rows; decoding normalizes the
//! saved destination, backfills receipt targets, and maps the retired
//! `inactive` status onto `ended` without ever writing during a read.

use dsh_prelude::serde_json;
use crate::units::u024a::domain::{ScheduleFailure, decode_schedule_record};
use crate::units::u024a::sha256::sha256_hex;
use crate::units::u024a::types::ScheduleDeliveryRecord;
use crate::units::u024a::types::{
    ScheduleDeliveryReceipt, ScheduleRecord, ScheduleSessionCreateSpec, ScheduleTarget,
};

/// Saved deliveries of one task with retention provenance.
#[derive(Debug, Clone, PartialEq)]
pub struct DeliveryHistory {
    pub records: Vec<ScheduleDeliveryRecord>,
    pub earlier_records_unavailable: bool,
    pub earlier_records_pruned: bool,
}

/// Normalized persistent task value; a delivery receipt does not record model execution completion.
#[derive(Debug, Clone, PartialEq)]
pub struct ScheduleTask {
    pub record: ScheduleRecord,
    pub target: ScheduleTarget,
    pub involved_session_ids: Vec<String>,
    /// `active`, `paused`, or `ended`; stored `inactive` reads as `ended`.
    pub status: &'static str,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    pub last_delivery: Option<ScheduleDeliveryReceipt>,
    pub delivery_history: DeliveryHistory,
    pub pending_delivery: Option<String>,
}

fn invalid(message: impl Into<String>) -> ScheduleFailure {
    ScheduleFailure::log(message.into())
}

/// Require no unexpected keys (`z.strict()` behavior); presence of required
/// keys is checked separately at each call site because several schemas carry
/// optional members.
fn strict_keys(
    object: &serde_json::Map<String, serde_json::Value>,
    expected: &[&str],
    what: &str,
) -> Result<(), ScheduleFailure> {
    for key in object.keys() {
        if !expected.contains(&key.as_str()) {
            return Err(invalid(format!("{what} contains unexpected key {key}")));
        }
    }
    Ok(())
}

fn require_keys(
    object: &serde_json::Map<String, serde_json::Value>,
    required: &[&str],
    what: &str,
) -> Result<(), ScheduleFailure> {
    for key in required {
        if !object.contains_key(*key) {
            return Err(invalid(format!("{what} is missing required key {key}")));
        }
    }
    Ok(())
}

/// `z.iso.datetime({ precision: 3 })` shape: RFC 3339 date-time with exactly
/// three fractional digits and `Z` or a numeric offset; the refine rejects a
/// leading `0000-` year.
fn decode_instant_schema(value: &serde_json::Value, what: &str) -> Result<String, ScheduleFailure> {
    let Some(text) = value.as_str() else {
        return Err(invalid(format!(
            "{what} must be a canonical millisecond UTC instant"
        )));
    };
    // Exactly three fractional digits.
    let bytes = text.as_bytes();
    let shape = text.len() >= 23
        && bytes.get(4) == Some(&b'-')
        && bytes.get(7) == Some(&b'-')
        && bytes.get(10) == Some(&b'T')
        && bytes.get(13) == Some(&b':')
        && bytes.get(16) == Some(&b':')
        && bytes.get(19) == Some(&b'.')
        && text[20..23].bytes().all(|byte| byte.is_ascii_digit());
    let zone = if shape { &text[23..] } else { "" };
    let zone_ok = zone == "Z"
        || (zone.len() == 6
            && matches!(zone.as_bytes()[0], b'+' | b'-')
            && zone.as_bytes()[3] == b':'
            && zone[1..3].bytes().all(|byte| byte.is_ascii_digit())
            && zone[4..6].bytes().all(|byte| byte.is_ascii_digit()));
    if !shape || !zone_ok {
        return Err(invalid(format!(
            "{what} must be a canonical millisecond UTC instant"
        )));
    }
    match crate::units::u024a::instant::parse_offset_instant(text) {
        crate::units::u024a::instant::InstantResult::Accepted { .. } => {}
        _ => {
            return Err(invalid(format!(
                "{what} must be a canonical millisecond UTC instant"
            )));
        }
    }
    if text.starts_with("0000-") {
        return Err(invalid(
            "Expected a canonical four-digit-year UTC calendar instant",
        ));
    }
    Ok(text.to_owned())
}

fn decode_message_id(value: &serde_json::Value) -> Result<String, ScheduleFailure> {
    match value.as_str() {
        Some(text) if !text.is_empty() && text.trim() == text => Ok(text.to_owned()),
        _ => Err(invalid(
            "messageId must be a non-empty string without surrounding whitespace",
        )),
    }
}

fn decode_session_id(value: &serde_json::Value) -> Result<String, ScheduleFailure> {
    match value.as_str() {
        Some(text) if !text.is_empty() => Ok(text.to_owned()),
        _ => Err(invalid("sessionId must be a non-empty string")),
    }
}

struct RawReceipt {
    scheduled_at: String,
    delivered_at: String,
    message_id: String,
    target_session_id: Option<String>,
}

fn decode_receipt(
    value: &serde_json::Value,
    with_prompt: bool,
) -> Result<(RawReceipt, Option<String>), ScheduleFailure> {
    let Some(object) = value.as_object() else {
        return Err(invalid("delivery receipt must be an object"));
    };
    let mut keys = vec!["scheduledAt", "deliveredAt", "messageId", "targetSessionId"];
    if with_prompt {
        keys.push("prompt");
    }
    strict_keys(object, &keys, "delivery receipt")?;
    require_keys(
        object,
        &["scheduledAt", "deliveredAt", "messageId"],
        "delivery receipt",
    )?;
    let prompt = if with_prompt {
        match object.get("prompt") {
            None => None,
            Some(value) => Some(
                value
                    .as_str()
                    .ok_or_else(|| invalid("delivery record prompt must be a string"))?
                    .to_owned(),
            ),
        }
    } else {
        None
    };
    Ok((
        RawReceipt {
            scheduled_at: decode_instant_schema(
                object
                    .get("scheduledAt")
                    .unwrap_or(&serde_json::Value::Null),
                "scheduledAt",
            )?,
            delivered_at: decode_instant_schema(
                object
                    .get("deliveredAt")
                    .unwrap_or(&serde_json::Value::Null),
                "deliveredAt",
            )?,
            message_id: decode_message_id(
                object.get("messageId").unwrap_or(&serde_json::Value::Null),
            )?,
            target_session_id: match object.get("targetSessionId") {
                None => None,
                Some(value) => Some(decode_session_id(value)?),
            },
        },
        prompt,
    ))
}

/// Stable reservation for a task without a saved destination; reads never allocate or persist a Session.
pub fn default_session_id(id: &str) -> String {
    format!("session-schedule-{}", sha256_hex(id.as_bytes()))
}

fn decode_create_spec(
    value: &serde_json::Value,
) -> Result<ScheduleSessionCreateSpec, ScheduleFailure> {
    let Some(object) = value.as_object() else {
        return Err(invalid("target create must be an object"));
    };
    strict_keys(object, &["cwd", "agentPreset"], "target create")?;
    let cwd = match object.get("cwd") {
        None => None,
        Some(value) => {
            let text = value
                .as_str()
                .filter(|text| !text.is_empty())
                .ok_or_else(|| invalid("cwd must be a non-empty string"))?;
            Some(text.to_owned())
        }
    };
    let agent_preset = match object.get("agentPreset") {
        None => None,
        Some(value) => {
            let text = value
                .as_str()
                .filter(|text| !text.is_empty())
                .ok_or_else(|| invalid("agentPreset must be a non-empty string"))?;
            Some(text.to_owned())
        }
    };
    Ok(ScheduleSessionCreateSpec { cwd, agent_preset })
}

struct RawTarget {
    kind: String,
    session_id: Option<String>,
    create: ScheduleSessionCreateSpec,
}

fn decode_target(value: &serde_json::Value) -> Result<RawTarget, ScheduleFailure> {
    let Some(object) = value.as_object() else {
        return Err(invalid("target must be an object"));
    };
    let kind = object
        .get("kind")
        .and_then(|kind| kind.as_str())
        .unwrap_or("")
        .to_owned();
    match kind.as_str() {
        "session" => {
            strict_keys(object, &["kind", "sessionId"], "session target")?;
            require_keys(object, &["kind", "sessionId"], "session target")?;
            Ok(RawTarget {
                kind,
                session_id: Some(decode_session_id(
                    object.get("sessionId").unwrap_or(&serde_json::Value::Null),
                )?),
                create: ScheduleSessionCreateSpec::default(),
            })
        }
        "new_once" | "new" => {
            let expected: &[&str] = if kind == "new_once" {
                &["kind", "sessionId", "create"]
            } else {
                &["kind", "create"]
            };
            strict_keys(object, expected, "target")?;
            let session_id = match object.get("sessionId") {
                None => None,
                Some(value) => Some(decode_session_id(value)?),
            };
            let create = match object.get("create") {
                None => ScheduleSessionCreateSpec::default(),
                Some(value) => decode_create_spec(value)?,
            };
            Ok(RawTarget {
                kind,
                session_id,
                create,
            })
        }
        _ => Err(invalid("target kind must be session, new_once, or new")),
    }
}

/// Decode one durable task row, accepting version-1 rows through the
/// normalization the zod transform applies.
pub fn decode_schedule_task(value: &serde_json::Value) -> Result<ScheduleTask, ScheduleFailure> {
    let Some(object) = value.as_object() else {
        return Err(invalid("schedule task must be an object"));
    };
    strict_keys(
        object,
        &[
            "record",
            "sessionId",
            "target",
            "involvedSessionIds",
            "status",
            "createdAt",
            "updatedAt",
            "lastDelivery",
            "deliveryHistory",
            "pendingDelivery",
        ],
        "schedule task",
    )?;
    require_keys(object, &["record"], "schedule task")?;
    let record = decode_schedule_record(object.get("record").unwrap_or(&serde_json::Value::Null))?;
    let status_raw = object
        .get("status")
        .and_then(|status| status.as_str())
        .unwrap_or("active");
    if !matches!(status_raw, "active" | "paused" | "ended" | "inactive") {
        return Err(invalid("status must be active, paused, ended, or inactive"));
    }
    let status: &'static str = match status_raw {
        "paused" => "paused",
        "ended" | "inactive" => "ended",
        _ => "active",
    };
    let saved_target = match object.get("target") {
        None => None,
        Some(target) => Some(decode_target(target)?),
    };
    let binding_valid = if saved_target.is_none() && object.contains_key("sessionId") {
        match decode_session_id(object.get("sessionId").unwrap_or(&serde_json::Value::Null)) {
            Ok(binding) => Some(Some(binding)),
            Err(_) => {
                return Err(invalid(
                    "A missing target requires a valid stored Session binding",
                ));
            }
        }
    } else {
        None
    };
    let target: ScheduleTarget = match &saved_target {
        None => match &binding_valid {
            Some(Some(binding)) => ScheduleTarget::Session {
                session_id: binding.clone(),
            },
            _ => ScheduleTarget::NewOnce {
                session_id: default_session_id(record.id()),
                create: ScheduleSessionCreateSpec::default(),
            },
        },
        Some(raw) if raw.kind == "new_once" => ScheduleTarget::NewOnce {
            session_id: raw
                .session_id
                .clone()
                .unwrap_or_else(|| default_session_id(record.id())),
            create: raw.create.clone(),
        },
        Some(raw) if raw.kind == "session" => ScheduleTarget::Session {
            session_id: raw.session_id.clone().unwrap_or_default(),
        },
        Some(raw) => ScheduleTarget::New {
            create: raw.create.clone(),
        },
    };
    let has_receipt_target = match &saved_target {
        None => binding_valid.is_some(),
        Some(raw) => raw.kind != "new" && raw.session_id.is_some(),
    };

    let last_delivery_raw = match object.get("lastDelivery") {
        None => None,
        Some(last) => Some(decode_receipt(last, false)?.0),
    };
    let history_value = object.get("deliveryHistory");
    let mut history_records_raw: Vec<(RawReceipt, Option<String>)> = Vec::new();
    let mut earlier_unavailable = false;
    let mut earlier_pruned = false;
    if let Some(history) = history_value {
        let Some(history_object) = history.as_object() else {
            return Err(invalid("deliveryHistory must be an object"));
        };
        strict_keys(
            history_object,
            &[
                "records",
                "earlierRecordsUnavailable",
                "earlierRecordsPruned",
            ],
            "deliveryHistory",
        )?;
        if !history_object.contains_key("records")
            || !history_object.contains_key("earlierRecordsUnavailable")
        {
            return Err(invalid(
                "deliveryHistory requires records and earlierRecordsUnavailable",
            ));
        }
        let Some(records) = history_object
            .get("records")
            .and_then(|records| records.as_array())
        else {
            return Err(invalid("deliveryHistory records must be an array"));
        };
        for entry in records {
            history_records_raw.push(decode_receipt(entry, true)?);
        }
        let mut seen: Vec<&str> = Vec::new();
        for (receipt, _) in &history_records_raw {
            if seen.contains(&receipt.message_id.as_str()) {
                return Err(invalid(
                    "Delivery history message identities must be unique within a task",
                ));
            }
            seen.push(&receipt.message_id);
        }
        earlier_unavailable = history_object
            .get("earlierRecordsUnavailable")
            .and_then(|value| value.as_bool())
            .ok_or_else(|| invalid("earlierRecordsUnavailable must be a boolean"))?;
        earlier_pruned = history_object
            .get("earlierRecordsPruned")
            .and_then(|value| value.as_bool())
            .unwrap_or(false);
    }
    // Every saved delivery without an existing destination must name its target Session.
    let any_receipt_missing_target = last_delivery_raw
        .iter()
        .chain(history_records_raw.iter().map(|(receipt, _)| receipt))
        .any(|receipt| receipt.target_session_id.is_none());
    if !has_receipt_target && any_receipt_missing_target {
        return Err(invalid(
            "A saved delivery without an existing destination must name its target Session",
        ));
    }
    let resolve = |receipt: &RawReceipt| -> Result<String, ScheduleFailure> {
        if let Some(target_session) = &receipt.target_session_id {
            return Ok(target_session.clone());
        }
        match &target {
            ScheduleTarget::New { .. } => Err(invalid(
                "A delivery to a fresh Session must name its target Session",
            )),
            ScheduleTarget::Session { session_id } => Ok(session_id.clone()),
            ScheduleTarget::NewOnce { session_id, .. } => Ok(session_id.clone()),
        }
    };
    let last_delivery = match &last_delivery_raw {
        None => None,
        Some(receipt) => Some(ScheduleDeliveryReceipt {
            scheduled_at: receipt.scheduled_at.clone(),
            delivered_at: receipt.delivered_at.clone(),
            message_id: receipt.message_id.clone(),
            target_session_id: resolve(receipt)?,
        }),
    };
    let delivery_history = if history_value.is_none() {
        DeliveryHistory {
            records: match &last_delivery {
                None => Vec::new(),
                Some(receipt) => vec![ScheduleDeliveryRecord {
                    scheduled_at: receipt.scheduled_at.clone(),
                    delivered_at: receipt.delivered_at.clone(),
                    message_id: receipt.message_id.clone(),
                    target_session_id: receipt.target_session_id.clone(),
                    prompt: None,
                }],
            },
            earlier_records_unavailable: true,
            earlier_records_pruned: false,
        }
    } else {
        let mut records = Vec::new();
        for (receipt, prompt) in &history_records_raw {
            records.push(ScheduleDeliveryRecord {
                scheduled_at: receipt.scheduled_at.clone(),
                delivered_at: receipt.delivered_at.clone(),
                message_id: receipt.message_id.clone(),
                target_session_id: resolve(receipt)?,
                prompt: prompt.clone(),
            });
        }
        DeliveryHistory {
            records,
            earlier_records_unavailable: earlier_unavailable,
            earlier_records_pruned: earlier_pruned,
        }
    };
    // Last delivery must match the latest saved delivery receipt.
    let latest = delivery_history.records.last();
    match latest {
        None => {
            if last_delivery.is_some() {
                return Err(invalid(
                    "Last delivery must match the latest saved delivery receipt",
                ));
            }
        }
        Some(latest_record) => {
            let matches = match &last_delivery {
                None => false,
                Some(receipt) => {
                    receipt.scheduled_at == latest_record.scheduled_at
                        && receipt.delivered_at == latest_record.delivered_at
                        && receipt.message_id == latest_record.message_id
                        && receipt.target_session_id == latest_record.target_session_id
                }
            };
            if !matches {
                return Err(invalid(
                    "Last delivery must match the latest saved delivery receipt",
                ));
            }
        }
    }
    let involved_session_ids = match object.get("involvedSessionIds") {
        None => match &target {
            ScheduleTarget::New { .. } => Vec::new(),
            ScheduleTarget::Session { session_id } => vec![session_id.clone()],
            ScheduleTarget::NewOnce { session_id, .. } => vec![session_id.clone()],
        },
        Some(value) => {
            let Some(list) = value.as_array() else {
                return Err(invalid("involvedSessionIds must be an array"));
            };
            let mut ids = Vec::new();
            for entry in list {
                ids.push(decode_session_id(entry)?);
            }
            ids
        }
    };
    let created_at = match object.get("createdAt") {
        None => None,
        Some(value) => Some(decode_instant_schema(value, "createdAt")?),
    };
    let updated_at = match object.get("updatedAt") {
        None => None,
        Some(value) => Some(decode_instant_schema(value, "updatedAt")?),
    };
    let pending_delivery = match object.get("pendingDelivery") {
        None => None,
        Some(value) => {
            let Some(pending) = value.as_object() else {
                return Err(invalid("pendingDelivery must be an object"));
            };
            strict_keys(pending, &["targetSessionId"], "pendingDelivery")?;
            if !pending.contains_key("targetSessionId") {
                return Err(invalid("pendingDelivery requires targetSessionId"));
            }
            Some(decode_session_id(
                pending
                    .get("targetSessionId")
                    .unwrap_or(&serde_json::Value::Null),
            )?)
        }
    };
    Ok(ScheduleTask {
        record,
        target,
        involved_session_ids,
        status,
        created_at,
        updated_at,
        last_delivery,
        delivery_history,
        pending_delivery,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_new_once_target_from_sha256() {
        let task = serde_json::json!({
            "record": {
                "id": "sched-1",
                "kind": "at",
                "title": "t",
                "prompt": "p",
                "scheduledAt": "2024-01-01T00:00:00.000Z",
            },
        });
        let decoded = decode_schedule_task(&task).unwrap();
        let ScheduleTarget::NewOnce { session_id, .. } = decoded.target else {
            panic!("expected new_once target");
        };
        assert_eq!(session_id, default_session_id("sched-1"));
        assert_eq!(decoded.involved_session_ids, vec![session_id]);
        assert_eq!(decoded.status, "active");
    }

    #[test]
    fn reads_version_one_binding() {
        let task = serde_json::json!({
            "record": {
                "id": "sched-1",
                "kind": "at",
                "title": "t",
                "prompt": "p",
                "scheduledAt": "2024-01-01T00:00:00.000Z",
            },
            "sessionId": "session-42",
        });
        let decoded = decode_schedule_task(&task).unwrap();
        assert_eq!(
            decoded.target,
            ScheduleTarget::Session {
                session_id: "session-42".to_owned()
            }
        );
    }

    #[test]
    fn inactive_reads_as_ended() {
        let task = serde_json::json!({
            "record": {
                "id": "sched-1",
                "kind": "at",
                "title": "t",
                "prompt": "p",
                "scheduledAt": "2024-01-01T00:00:00.000Z",
            },
            "status": "inactive",
        });
        let decoded = decode_schedule_task(&task).unwrap();
        assert_eq!(decoded.status, "ended");
    }

    #[test]
    fn last_delivery_must_match_history_tail() {
        let task = serde_json::json!({
            "record": {
                "id": "sched-1",
                "kind": "at",
                "title": "t",
                "prompt": "p",
                "scheduledAt": "2024-01-01T00:00:00.000Z",
            },
            "target": {"kind": "session", "sessionId": "s"},
            "lastDelivery": {
                "scheduledAt": "2024-01-01T00:00:00.000Z",
                "deliveredAt": "2024-01-01T00:00:01.000Z",
                "messageId": "m1",
                "targetSessionId": "s",
            },
            "deliveryHistory": {
                "records": [{
                    "scheduledAt": "2024-01-01T00:00:00.000Z",
                    "deliveredAt": "2024-01-01T00:00:01.000Z",
                    "messageId": "different",
                    "targetSessionId": "s",
                }],
                "earlierRecordsUnavailable": false,
            },
        });
        assert!(decode_schedule_task(&task).is_err());
    }

    #[test]
    fn receipt_target_backfilled_from_target() {
        let task = serde_json::json!({
            "record": {
                "id": "sched-1",
                "kind": "at",
                "title": "t",
                "prompt": "p",
                "scheduledAt": "2024-01-01T00:00:00.000Z",
            },
            "target": {"kind": "session", "sessionId": "s"},
            "lastDelivery": {
                "scheduledAt": "2024-01-01T00:00:00.000Z",
                "deliveredAt": "2024-01-01T00:00:01.000Z",
                "messageId": "m1",
            },
        });
        let decoded = decode_schedule_task(&task).unwrap();
        assert_eq!(
            decoded
                .last_delivery
                .map(|receipt| receipt.target_session_id),
            Some("s".to_owned())
        );
    }
}
