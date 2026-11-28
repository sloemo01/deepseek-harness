//! Management facade shared by Browser and Agent callers.

use chrono::{DateTime, Utc};
use std::sync::Arc;

use super::runtime::ScheduleRuntime;
use super::types::{ScheduleEnvelope, ScheduleId, ScheduleRecord};

pub struct ScheduleClient {
    runtime: Arc<ScheduleRuntime>,
}
impl ScheduleClient {
    pub fn new(runtime: Arc<ScheduleRuntime>) -> Self {
        Self { runtime }
    }
    pub async fn list(&self) -> Result<Vec<ScheduleEnvelope>, String> {
        self.runtime.list().await
    }
    pub async fn create(
        &self,
        record: ScheduleRecord,
        now: DateTime<Utc>,
    ) -> Result<ScheduleEnvelope, String> {
        self.runtime.create(record, now).await
    }
    pub async fn update(
        &self,
        id: ScheduleId,
        record: ScheduleRecord,
        disabled: bool,
        now: DateTime<Utc>,
    ) -> Result<Option<ScheduleEnvelope>, String> {
        self.runtime.update(&id, record, disabled, now).await
    }
    pub async fn delete(&self, id: &ScheduleId) -> Result<bool, String> {
        self.runtime.delete(id).await
    }
}
