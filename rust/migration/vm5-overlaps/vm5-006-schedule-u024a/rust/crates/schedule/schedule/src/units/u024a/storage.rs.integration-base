//! Durable Schedule storage seam and transactional in-memory implementation.

use async_trait::async_trait;
use chrono::{DateTime, Utc};

use super::domain::decode_stored_title;
use super::errors::{LogResult, ScheduleLogError};
use super::types::{ScheduleEnvelope, ScheduleId, ScheduleRecord};

/// Narrow durable backend contract: rows are committed or replaced whole and
/// mutation order is serialized by the runtime before this seam is called.
#[async_trait]
pub trait ScheduleStorage: Send + Sync {
    async fn list(&self) -> Result<Vec<ScheduleEnvelope>, String>;
    async fn get(&self, id: &ScheduleId) -> Result<Option<ScheduleEnvelope>, String>;
    async fn put(&self, envelope: ScheduleEnvelope) -> Result<(), String>;
    async fn delete(&self, id: &ScheduleId) -> Result<bool, String>;
    async fn close(&self) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Default)]
pub struct MemoryScheduleStorage {
    rows: tokio::sync::Mutex<std::collections::BTreeMap<ScheduleId, ScheduleEnvelope>>,
}

#[async_trait]
impl ScheduleStorage for MemoryScheduleStorage {
    async fn list(&self) -> Result<Vec<ScheduleEnvelope>, String> {
        Ok(self.rows.lock().await.values().cloned().collect())
    }
    async fn get(&self, id: &ScheduleId) -> Result<Option<ScheduleEnvelope>, String> {
        Ok(self.rows.lock().await.get(id).cloned())
    }
    async fn put(&self, envelope: ScheduleEnvelope) -> Result<(), String> {
        self.rows.lock().await.insert(envelope.id.clone(), envelope);
        Ok(())
    }
    async fn delete(&self, id: &ScheduleId) -> Result<bool, String> {
        Ok(self.rows.lock().await.remove(id).is_some())
    }
}

/// Decode one envelope from JSON at the durable boundary. Exact key admission is
/// serde-owned here; malformed titles/records fail as corrupt logs, never coerce.
pub fn decode_envelope(value: &serde_json::Value) -> LogResult<ScheduleEnvelope> {
    let envelope: ScheduleEnvelope = serde_json::from_value(value.clone())
        .map_err(|error| ScheduleLogError(format!("schedule envelope is malformed: {error}")))?;
    if envelope.version != 2 || !envelope.compatible_versions.contains(&1) {
        return Err(ScheduleLogError(
            "schedule envelope must be version 2 compatible with version 1".into(),
        ));
    }
    decode_stored_title(value.get("schedule").and_then(|s| s.get("title")).or(Some(
        &serde_json::Value::String(envelope.schedule.title().into()),
    )))?;
    if envelope.id != envelope.schedule.id() {
        return Err(ScheduleLogError(
            "schedule envelope id must match its record id".into(),
        ));
    }
    if envelope.created_at.is_empty() || envelope.updated_at.is_empty() {
        return Err(ScheduleLogError(
            "schedule envelope timestamps must be canonical instants".into(),
        ));
    }
    Ok(envelope)
}

pub fn new_envelope(schedule: ScheduleRecord, now: DateTime<Utc>) -> ScheduleEnvelope {
    ScheduleEnvelope {
        version: 2,
        compatible_versions: vec![1],
        id: schedule.id().to_owned(),
        target: Some(Default::default()),
        session_id: None,
        created_at: super::domain::format_instant(now),
        updated_at: super::domain::format_instant(now),
        disabled: false,
        pending_delivery: None,
        schedule,
    }
}
