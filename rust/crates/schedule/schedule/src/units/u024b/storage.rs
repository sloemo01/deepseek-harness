//! Durable Host-wide Schedule tasks, independently of Session activation.
//!
//! The decoder accepts version-1 rows without writing them back, while every
//! normalized value is the current version-2 shape. This mirrors the zod
//! transform/refinement pipeline in `storage.ts`, including stable reserved
//! `new_once` Session identities and receipt/history consistency checks.

use std::collections::{BTreeMap, HashSet};

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

use crate::units::u024c::timing::{decode_instant, decode_schedule_record};
use crate::units::u024c::types::{
    DeliveryRetentionBounds, LogResult, ScheduleDeliveryHistory, ScheduleDeliveryReceipt,
    ScheduleDeliveryRecord, ScheduleId, ScheduleLogError, ScheduleRecord, ScheduleStatus,
    ScheduleTarget, SessionId,
};

/// Persistent task value; a delivery receipt does not record model execution completion.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleTask {
    pub record: ScheduleRecord,
    pub target: ScheduleTarget,
    pub involved_session_ids: Vec<SessionId>,
    pub status: ScheduleStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_delivery: Option<ScheduleDeliveryReceipt>,
    pub delivery_history: ScheduleDeliveryHistory,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_delivery: Option<PendingDelivery>,
}

impl ScheduleTask {
    pub fn id(&self) -> &str {
        self.record.id()
    }
}

/// Reserved target of a `new` delivery persisted before Session creation.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PendingDelivery {
    pub target_session_id: SessionId,
}

fn log<T>(message: impl Into<String>) -> LogResult<T> {
    Err(ScheduleLogError::new(message))
}

fn object<'a>(value: &'a Value, what: &str) -> LogResult<&'a Map<String, Value>> {
    value
        .as_object()
        .ok_or_else(|| ScheduleLogError::new(format!("{what} must be an object")))
}

fn exact_keys(object: &Map<String, Value>, expected: &[&str], what: &str) -> LogResult<()> {
    if object.len() == expected.len() && expected.iter().all(|key| object.contains_key(*key)) {
        Ok(())
    } else {
        log(format!(
            "{what} must contain exactly {}",
            expected.join(", ")
        ))
    }
}

fn only_keys(object: &Map<String, Value>, allowed: &[&str], what: &str) -> LogResult<()> {
    if object.keys().all(|key| allowed.contains(&key.as_str())) {
        Ok(())
    } else {
        log(format!("{what} contains an unsupported key"))
    }
}

fn non_empty_string(value: Option<&Value>, message: &str) -> LogResult<String> {
    let Some(value) = value.and_then(Value::as_str) else {
        return log(message);
    };
    if value.is_empty() {
        return log(message);
    }
    Ok(value.to_owned())
}

fn session_id(value: Option<&Value>) -> LogResult<SessionId> {
    non_empty_string(value, "Session identity must be a non-empty string")
}

fn message_id(value: Option<&Value>) -> LogResult<String> {
    let value = non_empty_string(value, "Delivery message identity must be non-empty")?;
    if value.trim() != value {
        return log("Delivery message identity must not carry surrounding whitespace");
    }
    Ok(value)
}

fn canonical_stored_instant(value: Option<&Value>) -> LogResult<String> {
    // Storage admits canonical millisecond UTC only, stricter than the general
    // record parser's RFC3339 vocabulary.
    let text = value.and_then(Value::as_str).ok_or_else(|| {
        ScheduleLogError::new("Expected a canonical four-digit-year UTC calendar instant")
    })?;
    let decoded = decode_instant(Some(&Value::String(text.to_owned())))?;
    if !is_canonical_millisecond_utc(&decoded) {
        return log("Expected a canonical four-digit-year UTC calendar instant");
    }
    Ok(decoded)
}

fn is_canonical_millisecond_utc(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.len() != 24 || !text.ends_with('Z') || bytes.get(23) != Some(&b'Z') {
        return false;
    }
    let shape = bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[10] == b'T'
        && bytes[13] == b':'
        && bytes[16] == b':'
        && bytes[19] == b'.';
    if !shape || text.starts_with("0000-") {
        return false;
    }
    let digits =
        |mut range: std::ops::Range<usize>| range.all(|index| bytes[index].is_ascii_digit());
    digits(0..4)
        && digits(5..7)
        && digits(8..10)
        && digits(11..13)
        && digits(14..16)
        && digits(17..19)
        && digits(20..23)
}

fn boolean(value: Option<&Value>, message: &str) -> LogResult<bool> {
    value
        .and_then(Value::as_bool)
        .ok_or_else(|| ScheduleLogError::new(message))
}

fn decode_create_spec(
    value: Option<&Value>,
) -> LogResult<crate::units::u024c::types::ScheduleSessionCreateSpec> {
    use crate::units::u024c::types::ScheduleSessionCreateSpec;
    if value.is_none() {
        return Ok(ScheduleSessionCreateSpec::default());
    }
    let object = object(value.expect("checked"), "target create")?;
    only_keys(object, &["cwd", "agentPreset"], "target create")?;
    let cwd = match object.get("cwd") {
        None => None,
        Some(value) => Some(non_empty_string(
            Some(value),
            "target create cwd must be non-empty when present",
        )?),
    };
    let agent_preset = match object.get("agentPreset") {
        None => None,
        Some(value) => Some(non_empty_string(
            Some(value),
            "target create agentPreset must be non-empty when present",
        )?),
    };
    Ok(ScheduleSessionCreateSpec { cwd, agent_preset })
}

fn decode_target(value: &Value) -> LogResult<(ScheduleTarget, bool)> {
    let object = object(value, "schedule target")?;
    match object.get("kind").and_then(Value::as_str) {
        Some("session") => {
            exact_keys(object, &["kind", "sessionId"], "session target")?;
            Ok((
                ScheduleTarget::Session {
                    session_id: session_id(object.get("sessionId"))?,
                },
                true,
            ))
        }
        Some("new_once") => {
            only_keys(object, &["kind", "sessionId", "create"], "new_once target")?;
            if !object.contains_key("kind") {
                return log("new_once target must name its kind");
            }
            let session_id = match object.get("sessionId") {
                None => None,
                present => Some(session_id(present)?),
            };
            let had_session = session_id.is_some();
            Ok((
                ScheduleTarget::NewOnce {
                    session_id: session_id.unwrap_or_default(),
                    create: decode_create_spec(object.get("create"))?,
                },
                had_session,
            ))
        }
        Some("new") => {
            only_keys(object, &["kind", "create"], "new target")?;
            Ok((
                ScheduleTarget::New {
                    create: decode_create_spec(object.get("create"))?,
                },
                false,
            ))
        }
        _ => log("schedule target kind must be session, new_once, or new"),
    }
}

/// Stable reservation for a task without a saved destination; reads never allocate or persist a Session.
pub fn default_session_id(id: &str) -> SessionId {
    let digest = Sha256::digest(id.as_bytes());
    format!("session-schedule-{}", hex_lower(&digest))
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

fn decode_receipt(value: &Value, history: bool) -> LogResult<(ScheduleDeliveryRecord, bool)> {
    let object = object(value, "delivery receipt")?;
    let allowed: &[&str] = if history {
        &[
            "scheduledAt",
            "deliveredAt",
            "messageId",
            "targetSessionId",
            "prompt",
        ]
    } else {
        &["scheduledAt", "deliveredAt", "messageId", "targetSessionId"]
    };
    only_keys(object, allowed, "delivery receipt")?;
    for required in ["scheduledAt", "deliveredAt", "messageId"] {
        if !object.contains_key(required) {
            return log(format!("delivery receipt must contain {required}"));
        }
    }
    let prompt = if history {
        match object.get("prompt") {
            None | Some(Value::Null) => None,
            Some(value) => Some(
                value
                    .as_str()
                    .ok_or_else(|| ScheduleLogError::new("delivery prompt must be a string"))?
                    .to_owned(),
            ),
        }
    } else {
        None
    };
    let had_target = object
        .get("targetSessionId")
        .and_then(Value::as_str)
        .is_some();
    Ok((
        ScheduleDeliveryRecord {
            scheduled_at: canonical_stored_instant(object.get("scheduledAt"))?,
            delivered_at: canonical_stored_instant(object.get("deliveredAt"))?,
            message_id: message_id(object.get("messageId"))?,
            target_session_id: object
                .get("targetSessionId")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            prompt,
        },
        had_target,
    ))
}

fn decode_history(value: &Value) -> LogResult<ScheduleDeliveryHistory> {
    let object = object(value, "delivery history")?;
    only_keys(
        object,
        &[
            "records",
            "earlierRecordsUnavailable",
            "earlierRecordsPruned",
        ],
        "delivery history",
    )?;
    if !object.contains_key("records") || !object.contains_key("earlierRecordsUnavailable") {
        return log("delivery history requires records and earlierRecordsUnavailable");
    }
    let Some(records) = object.get("records").and_then(Value::as_array) else {
        return log("delivery history records must be an array");
    };
    let mut decoded = Vec::with_capacity(records.len());
    let mut ids = HashSet::new();
    for record in records {
        let (record, _) = decode_receipt(record, true)?;
        if !ids.insert(record.message_id.clone()) {
            return log("Delivery history message identities must be unique within a task");
        }
        decoded.push(record);
    }
    Ok(ScheduleDeliveryHistory {
        records: decoded,
        earlier_records_unavailable: boolean(
            object.get("earlierRecordsUnavailable"),
            "delivery history earlierRecordsUnavailable must be boolean",
        )?,
        earlier_records_pruned: match object.get("earlierRecordsPruned") {
            None => false,
            value => boolean(
                value,
                "delivery history earlierRecordsPruned must be boolean",
            )?,
        },
    })
}

fn receipt_eq(left: &ScheduleDeliveryRecord, right: &ScheduleDeliveryReceipt) -> bool {
    left.scheduled_at == right.scheduled_at
        && left.delivered_at == right.delivered_at
        && left.message_id == right.message_id
        && left.target_session_id == right.target_session_id
}

/// Decode and normalize one durable task row. The input may be version 1 or
/// current version 2; the output is always current and detached.
pub fn decode_schedule_task(value: &Value) -> LogResult<ScheduleTask> {
    let object = object(value, "schedule task")?;
    only_keys(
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
    let Some(record_value) = object.get("record") else {
        return log("schedule task requires a record");
    };
    let record = decode_schedule_record(record_value)?;

    let raw_target = match object.get("target") {
        None => None,
        Some(Value::Null) => return log("schedule task target must be an object when present"),
        Some(value) => Some(decode_target(value)?),
    };
    let raw_target_had_session = raw_target.as_ref().is_some_and(|(_, had)| *had);
    // Version-1 compatibility reads the old top-level binding only when no
    // explicit target exists; an explicit target ignores even a malformed old
    // binding exactly as the zod transform does.
    let binding = if raw_target.is_none() {
        match object.get("sessionId") {
            None | Some(Value::Null) => None,
            present => Some(session_id(present).map_err(|_| {
                ScheduleLogError::new("A missing target requires a valid stored Session binding")
            })?),
        }
    } else {
        None
    };

    let target: ScheduleTarget = match raw_target {
        None => match binding.clone() {
            Some(session_id) => ScheduleTarget::Session { session_id },
            None => ScheduleTarget::NewOnce {
                session_id: default_session_id(record.id()),
                create: Default::default(),
            },
        },
        Some((ScheduleTarget::NewOnce { session_id, create }, _)) => ScheduleTarget::NewOnce {
            session_id: if session_id.is_empty() {
                default_session_id(record.id())
            } else {
                session_id
            },
            create,
        },
        Some((target, _)) => target,
    };

    let has_receipt_target = if object.get("target").is_none() {
        binding.is_some()
    } else {
        raw_target_had_session
    };

    let mut last_delivery = None;
    if let Some(value) = object.get("lastDelivery").filter(|value| !value.is_null()) {
        let (mut receipt, had_target) = decode_receipt(value, false)?;
        if !had_target {
            if !has_receipt_target {
                return log(
                    "A saved delivery without an existing destination must name its target Session",
                );
            }
            receipt.target_session_id = target
                .session_id()
                .ok_or_else(|| {
                    ScheduleLogError::new(
                        "A delivery to a fresh Session must name its target Session",
                    )
                })?
                .to_owned();
        }
        last_delivery = Some(receipt.receipt());
    }

    let mut history = match object
        .get("deliveryHistory")
        .filter(|value| !value.is_null())
    {
        None => ScheduleDeliveryHistory {
            records: last_delivery
                .as_ref()
                .map(|receipt| ScheduleDeliveryRecord {
                    scheduled_at: receipt.scheduled_at.clone(),
                    delivered_at: receipt.delivered_at.clone(),
                    message_id: receipt.message_id.clone(),
                    target_session_id: receipt.target_session_id.clone(),
                    prompt: None,
                })
                .into_iter()
                .collect(),
            earlier_records_unavailable: true,
            earlier_records_pruned: false,
        },
        Some(value) => decode_history(value)?,
    };
    for receipt in &mut history.records {
        if receipt.target_session_id.is_empty() {
            if !has_receipt_target {
                return log(
                    "A saved delivery without an existing destination must name its target Session",
                );
            }
            receipt.target_session_id = target
                .session_id()
                .ok_or_else(|| {
                    ScheduleLogError::new(
                        "A delivery to a fresh Session must name its target Session",
                    )
                })?
                .to_owned();
        }
    }

    if let Some(latest) = history.records.last() {
        match &last_delivery {
            Some(last) if receipt_eq(latest, last) => {}
            _ => return log("Last delivery must match the latest saved delivery receipt"),
        }
    } else if last_delivery.is_some() {
        return log("Last delivery must match the latest saved delivery receipt");
    }

    let involved_session_ids = match object
        .get("involvedSessionIds")
        .filter(|value| !value.is_null())
    {
        None => target
            .session_id()
            .map(|id| vec![id.to_owned()])
            .unwrap_or_default(),
        Some(value) => {
            let Some(values) = value.as_array() else {
                return log("involvedSessionIds must be an array of Session identities");
            };
            let mut ids = Vec::with_capacity(values.len());
            for value in values {
                ids.push(session_id(Some(value))?);
            }
            ids
        }
    };
    let status = match object.get("status").and_then(Value::as_str) {
        None => ScheduleStatus::Active,
        Some("active") => ScheduleStatus::Active,
        Some("paused") => ScheduleStatus::Paused,
        Some("ended") | Some("inactive") => ScheduleStatus::Ended,
        _ => return log("schedule task status must be active, paused, ended, or inactive"),
    };
    let created_at = match object.get("createdAt").filter(|value| !value.is_null()) {
        None => None,
        value => Some(canonical_stored_instant(value)?),
    };
    let updated_at = match object.get("updatedAt").filter(|value| !value.is_null()) {
        None => None,
        value => Some(canonical_stored_instant(value)?),
    };
    let pending_delivery = match object
        .get("pendingDelivery")
        .filter(|value| !value.is_null())
    {
        None => None,
        Some(value) => {
            let pending = self::object(value, "pending delivery")?;
            exact_keys(pending, &["targetSessionId"], "pending delivery")?;
            Some(PendingDelivery {
                target_session_id: session_id(pending.get("targetSessionId"))?,
            })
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
        delivery_history: history,
        pending_delivery,
    })
}

/// Validate a typed task by round-tripping through the same durable schema.
pub fn validate_schedule_task(task: &ScheduleTask) -> LogResult<ScheduleTask> {
    let value = serde_json::to_value(task).map_err(|error| {
        ScheduleLogError::new(format!("schedule task serialization failed: {error}"))
    })?;
    decode_schedule_task(&value)
}

/// Validate one durable JSON value and return its normalized JSON encoding.
pub fn validate_schedule_task_json(value: &Value) -> Result<Value, String> {
    let task = decode_schedule_task(value).map_err(|error| error.message)?;
    serde_json::to_value(&task).map_err(|error| error.to_string())
}

/// Storage seam used by the service. Implementations commit whole rows; the
/// service/runtime owns FIFO ordering above this seam.
#[async_trait]
pub trait ScheduleStore: Send + Sync {
    async fn list(&self) -> Result<Vec<ScheduleTask>, String>;
    async fn get(&self, id: &str) -> Result<Option<ScheduleTask>, String>;
    async fn put(&self, task: &ScheduleTask) -> Result<(), String>;
    async fn delete(&self, id: &str) -> Result<bool, String>;
    async fn delete_many(&self, ids: &[String]) -> Result<usize, String>;
    async fn close(&self) -> Result<(), String> {
        Ok(())
    }
}

/// Transactional in-memory implementation used by tests and embeddings that
/// mount a non-durable backend. Rows are validated at the same boundary.
#[derive(Default)]
pub struct MemoryScheduleStore {
    rows: Mutex<BTreeMap<ScheduleId, ScheduleTask>>,
}

#[async_trait]
impl ScheduleStore for MemoryScheduleStore {
    async fn list(&self) -> Result<Vec<ScheduleTask>, String> {
        Ok(self.rows.lock().await.values().cloned().collect())
    }

    async fn get(&self, id: &str) -> Result<Option<ScheduleTask>, String> {
        Ok(self.rows.lock().await.get(id).cloned())
    }

    async fn put(&self, task: &ScheduleTask) -> Result<(), String> {
        let task = validate_schedule_task(task).map_err(|error| error.message)?;
        self.rows
            .lock()
            .await
            .insert(task.record.id().to_owned(), task);
        Ok(())
    }

    async fn delete(&self, id: &str) -> Result<bool, String> {
        Ok(self.rows.lock().await.remove(id).is_some())
    }

    async fn delete_many(&self, ids: &[String]) -> Result<usize, String> {
        let mut rows = self.rows.lock().await;
        let mut deleted = 0;
        for id in ids.iter().collect::<HashSet<_>>() {
            if rows.remove(id).is_some() {
                deleted += 1;
            }
        }
        Ok(deleted)
    }
}

impl MemoryScheduleStore {
    /// Seed rows through the durable decoder, including version-1 normalization.
    pub async fn seed_json(
        &self,
        rows: impl IntoIterator<Item = (String, Value)>,
    ) -> Result<(), String> {
        for (key, value) in rows {
            let task = decode_schedule_task(&value).map_err(|error| error.message)?;
            if key != task.record.id() {
                return Err(format!(
                    "schedule: stored task key {key:?} differs from record id {:?}",
                    task.record.id()
                ));
            }
            self.rows.lock().await.insert(key, task);
        }
        Ok(())
    }
}

/// Adapter over the migrated storage-domain table handle. Values cross the
/// table as normalized JSON exactly as they do in the TypeScript domain.
pub struct DomainScheduleStore {
    table: dsh_storage_storage_domain::units::u032c::KvTable,
    domain: Option<dsh_storage_storage_domain::units::u032c::Domain>,
}

impl DomainScheduleStore {
    /// Adapt the authoritative `tasks` table of one already open domain.
    pub fn open(domain: dsh_storage_storage_domain::units::u032c::Domain) -> Result<Self, String> {
        let table = domain.table("tasks").map_err(|error| error.to_string())?;
        Ok(Self {
            table,
            domain: Some(domain),
        })
    }

    /// Adapt a table handle whose close lifecycle is owned by the caller.
    pub fn new(table: dsh_storage_storage_domain::units::u032c::KvTable) -> Self {
        Self {
            table,
            domain: None,
        }
    }
}

#[async_trait]
impl ScheduleStore for DomainScheduleStore {
    async fn list(&self) -> Result<Vec<ScheduleTask>, String> {
        self.table
            .entries()
            .map_err(|error| error.to_string())?
            .into_iter()
            .map(|(key, value)| {
                let task = decode_schedule_task(&value).map_err(|error| error.message)?;
                if key != task.record.id() {
                    return Err(format!(
                        "schedule: stored task key {:?} differs from record id {:?}",
                        key,
                        task.record.id()
                    ));
                }
                Ok(task)
            })
            .collect()
    }

    async fn get(&self, id: &str) -> Result<Option<ScheduleTask>, String> {
        self.table
            .get(id)
            .map_err(|error| error.to_string())?
            .map(|value| decode_schedule_task(&value).map_err(|error| error.message))
            .transpose()
    }

    async fn put(&self, task: &ScheduleTask) -> Result<(), String> {
        let normalized = validate_schedule_task(task).map_err(|error| error.message)?;
        let value = serde_json::to_value(&normalized).map_err(|error| error.to_string())?;
        self.table
            .put(task.record.id(), value)
            .await
            .map_err(|error| error.to_string())
    }

    async fn delete(&self, id: &str) -> Result<bool, String> {
        self.table
            .delete(id)
            .await
            .map_err(|error| error.to_string())
    }

    async fn delete_many(&self, ids: &[String]) -> Result<usize, String> {
        self.table
            .delete_many(ids)
            .await
            .map_err(|error| error.to_string())
    }

    async fn close(&self) -> Result<(), String> {
        if let Some(domain) = &self.domain {
            domain.close().await.map_err(|error| error.to_string())
        } else {
            Ok(())
        }
    }
}

/// Static authoritative Host task domain declaration. Version 2 accepts
/// version 1 through compatibleVersions; reads never write.
pub fn schedule_domain_spec() -> dsh_storage_storage_domain::units::u032c::DomainSpec {
    let mut tables = std::collections::HashMap::new();
    tables.insert(
        "tasks".to_owned(),
        dsh_storage_storage_domain::units::u032c::domain_table(|value| {
            validate_schedule_task_json(value)
        }),
    );
    dsh_storage_storage_domain::units::u032c::DomainSpec {
        name: "schedule".to_owned(),
        version: 2,
        layout: None,
        compatible_versions: vec![1],
        invalid_records: None,
        global: None,
        tables,
    }
}

/// Prepare one real inbox acknowledgment for the same task write as its status and target.
pub fn append_delivery(
    task: &ScheduleTask,
    receipt: &ScheduleDeliveryReceipt,
    bounds: DeliveryRetentionBounds,
) -> (ScheduleDeliveryReceipt, ScheduleDeliveryHistory) {
    const DAY_MS: i64 = 86_400_000;
    let history = &task.delivery_history;
    let mut appended = history.records.clone();
    appended.push(ScheduleDeliveryRecord {
        scheduled_at: receipt.scheduled_at.clone(),
        delivered_at: receipt.delivered_at.clone(),
        message_id: receipt.message_id.clone(),
        target_session_id: receipt.target_session_id.clone(),
        prompt: Some(task.record.prompt().to_owned()),
    });
    let delivered_at =
        crate::units::u024c::cron::parse_instant_ms(&receipt.delivered_at).unwrap_or(0);
    let floor = delivered_at - i64::from(bounds.days) * DAY_MS;
    let mut retained: Vec<ScheduleDeliveryRecord> = appended
        .iter()
        .filter(|record| {
            crate::units::u024c::cron::parse_instant_ms(&record.delivered_at).unwrap_or(0) >= floor
        })
        .cloned()
        .collect();
    if retained.len() > bounds.records {
        retained = retained.split_off(retained.len() - bounds.records);
    }
    let pruned = retained.len() != appended.len();
    (
        receipt.clone(),
        ScheduleDeliveryHistory {
            records: retained,
            earlier_records_unavailable: history.earlier_records_unavailable || pruned,
            earlier_records_pruned: history.earlier_records_pruned || pruned,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn version_one_row_defaults_to_stable_new_once_target() {
        let row = json!({
            "record": {
                "id": "schedule-a", "kind": "at", "title": "Title", "prompt": "Prompt",
                "scheduledAt": "2026-01-01T00:00:00.000Z"
            }
        });
        let task = decode_schedule_task(&row).unwrap();
        let ScheduleTarget::NewOnce { session_id, .. } = task.target else {
            panic!("default target")
        };
        assert!(session_id.starts_with("session-schedule-"));
        assert_eq!(task.status, ScheduleStatus::Active);
        assert!(task.delivery_history.earlier_records_unavailable);
    }

    #[test]
    fn history_latest_receipt_must_match_last_delivery() {
        let row = json!({
            "record": {
                "id": "schedule-a", "kind": "at", "title": "Title", "prompt": "Prompt",
                "scheduledAt": "2026-01-01T00:00:00.000Z"
            },
            "target": {"kind": "session", "sessionId": "session-a"},
            "lastDelivery": {
                "scheduledAt": "2026-01-01T00:00:00.000Z", "deliveredAt": "2026-01-01T00:00:01.000Z",
                "messageId": "message-a", "targetSessionId": "session-a"
            },
            "deliveryHistory": {"records": [], "earlierRecordsUnavailable": false}
        });
        assert!(decode_schedule_task(&row).is_err());
    }

    #[test]
    fn default_session_id_is_sha256_hex() {
        assert_eq!(
            default_session_id(&"schedule-a".to_owned()),
            "session-schedule-094548cae54127777bffe963f86efdafb6a8ec9b79740c5c550814b54bec2217"
        );
    }
}
