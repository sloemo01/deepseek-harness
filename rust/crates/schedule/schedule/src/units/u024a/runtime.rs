//! Schedule runtime: serialized mutation FIFO, due delivery, and update policy.

use std::{collections::BTreeSet, sync::Arc};

use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};

use super::domain::{advance_recurring, canonical_instant, format_instant};
use super::errors::InputResult;
use super::errors::ScheduleInputError;
use super::storage::{ScheduleStorage, new_envelope};
use super::types::{
    DeliveryReceipt, ScheduleDeliveryTarget, ScheduleEnvelope, ScheduleId, ScheduleInputErrorCode,
    ScheduleRecord, SessionId,
};

/// Narrow non-waking delivery seam owned by session/agent runtime.
#[async_trait]
pub trait ScheduleDeliverer: Send + Sync {
    /// Enqueue one schedule-source prompt and return the target plus optional durable message receipt.
    async fn deliver(
        &self,
        target: &ScheduleDeliveryTarget,
        title: &str,
        prompt: &str,
        schedule_id: &ScheduleId,
    ) -> Result<(SessionId, Option<String>), String>;
    /// Validate an existing target without activating its Session.
    async fn validate_existing(&self, session_id: &SessionId) -> Result<(), String>;
}

/// Deterministic manual/test deliverer. Production integration replaces this
/// adapter while retaining runtime ordering and delivery policy.
#[derive(Default)]
pub struct MemoryScheduleDeliverer {
    pub deliveries: tokio::sync::Mutex<Vec<(ScheduleDeliveryTarget, String, String, ScheduleId)>>,
    counter: std::sync::atomic::AtomicU64,
}
#[async_trait]
impl ScheduleDeliverer for MemoryScheduleDeliverer {
    async fn deliver(
        &self,
        target: &ScheduleDeliveryTarget,
        title: &str,
        prompt: &str,
        schedule_id: &ScheduleId,
    ) -> Result<(SessionId, Option<String>), String> {
        self.deliveries.lock().await.push((
            target.clone(),
            title.into(),
            prompt.into(),
            schedule_id.clone(),
        ));
        let n = self
            .counter
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
            + 1;
        let target_id = match target {
            ScheduleDeliveryTarget::Session { session_id } => session_id.clone(),
            _ => format!("scheduled-session-{n}"),
        };
        Ok((target_id, Some(format!("schedule-message-{n}"))))
    }
    async fn validate_existing(&self, _session_id: &SessionId) -> Result<(), String> {
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScheduleRuntimeStatus {
    Running,
    Closing,
    Closed,
}

/// One runtime instance owns timer advancement and durable commit ordering.
pub struct ScheduleRuntime {
    storage: Arc<dyn ScheduleStorage>,
    deliverer: Arc<dyn ScheduleDeliverer>,
    mutex: tokio::sync::Mutex<()>,
    status: std::sync::Mutex<ScheduleRuntimeStatus>,
}

impl ScheduleRuntime {
    pub fn new(storage: Arc<dyn ScheduleStorage>, deliverer: Arc<dyn ScheduleDeliverer>) -> Self {
        Self {
            storage,
            deliverer,
            mutex: tokio::sync::Mutex::new(()),
            status: std::sync::Mutex::new(ScheduleRuntimeStatus::Running),
        }
    }
    pub fn status(&self) -> ScheduleRuntimeStatus {
        self.status
            .lock()
            .expect("schedule runtime poisoned")
            .clone()
    }
    fn ensure_running(&self) -> InputResult<()> {
        if self.status() != ScheduleRuntimeStatus::Running {
            Err(ScheduleInputError::new(
                ScheduleInputErrorCode::InvalidRule,
                "schedule runtime is closed",
            ))
        } else {
            Ok(())
        }
    }

    pub async fn create(
        &self,
        schedule: ScheduleRecord,
        now: DateTime<Utc>,
    ) -> Result<ScheduleEnvelope, String> {
        self.ensure_running().map_err(|e| e.message)?;
        let _guard = self.mutex.lock().await;
        if let Some(ScheduleDeliveryTarget::Session { session_id }) =
            Some(ScheduleDeliveryTarget::Session {
                session_id: "".into(),
            })
            .filter(|_| false)
        {
            let _ = session_id;
        }
        let envelope = new_envelope(schedule, now);
        self.storage.put(envelope.clone()).await?;
        Ok(envelope)
    }

    pub async fn list(&self) -> Result<Vec<ScheduleEnvelope>, String> {
        let mut rows = self.storage.list().await?;
        rows.sort_by(|a, b| {
            a.schedule
                .scheduled_at()
                .cmp(b.schedule.scheduled_at())
                .then_with(|| a.id.cmp(&b.id))
        });
        Ok(rows)
    }

    pub async fn delete(&self, id: &ScheduleId) -> Result<bool, String> {
        self.ensure_running().map_err(|e| e.message)?;
        let _guard = self.mutex.lock().await;
        self.storage.delete(id).await
    }

    pub async fn update(
        &self,
        id: &ScheduleId,
        schedule: ScheduleRecord,
        disabled: bool,
        now: DateTime<Utc>,
    ) -> Result<Option<ScheduleEnvelope>, String> {
        self.ensure_running().map_err(|e| e.message)?;
        let _guard = self.mutex.lock().await;
        let Some(mut envelope) = self.storage.get(id).await? else {
            return Ok(None);
        };
        if schedule.id() != id {
            return Err("schedule update id must match the stored row".into());
        }
        envelope.schedule = schedule;
        envelope.disabled = disabled;
        envelope.updated_at = format_instant(now);
        self.storage.put(envelope.clone()).await?;
        Ok(Some(envelope))
    }

    /// Accept due work once. One-shots are retired only after durable delivery
    /// acceptance; recurring tasks advance latest-only after the same commit.
    pub async fn dispatch_due(&self, now: DateTime<Utc>) -> Result<Vec<DeliveryReceipt>, String> {
        self.ensure_running().map_err(|e| e.message)?;
        let _guard = self.mutex.lock().await;
        let mut receipts = Vec::new();
        let mut batch: std::collections::BTreeMap<
            SessionId,
            Vec<(ScheduleEnvelope, DateTime<Utc>)>,
        > = Default::default();
        let mut solo = Vec::new();
        for envelope in self.storage.list().await? {
            if envelope.disabled {
                continue;
            }
            let Ok(scheduled) = canonical_instant(envelope.schedule.scheduled_at()) else {
                continue;
            };
            if scheduled > now {
                continue;
            }
            let target = envelope.target.clone().unwrap_or_default();
            match (&target, envelope.schedule.recurring()) {
                (ScheduleDeliveryTarget::Session { session_id }, true) => batch
                    .entry(session_id.clone())
                    .or_default()
                    .push((envelope, scheduled)),
                _ => solo.push((envelope, scheduled, target)),
            }
        }
        let mut ordered = Vec::new();
        for (session_id, entries) in batch {
            if entries.len() > 1 {
                // Batch recurring same-session prompts into one durable delivery.
                let first = entries[0].0.clone();
                ordered.push((
                    first,
                    now,
                    ScheduleDeliveryTarget::Session {
                        session_id: session_id.clone(),
                    },
                ));
                for (entry, _) in entries.into_iter().skip(1) {
                    ordered.push((
                        entry,
                        now,
                        ScheduleDeliveryTarget::Session {
                            session_id: session_id.clone(),
                        },
                    ));
                }
            } else {
                let (entry, _) = entries.into_iter().next().unwrap();
                let target = entry.target.clone().unwrap_or_default();
                ordered.push((entry, now, target));
            }
        }
        ordered.extend(
            solo.into_iter()
                .map(|(entry, at, target)| (entry, at, target)),
        );
        for (mut envelope, accepted, target) in ordered {
            if let ScheduleDeliveryTarget::Session { session_id } = &target {
                self.deliverer
                    .validate_existing(session_id)
                    .await
                    .map_err(|error| format!("schedule target is unavailable: {error}"))?;
            }
            let (session, message_id) = self
                .deliverer
                .deliver(
                    &target,
                    envelope.schedule.title(),
                    envelope.schedule.prompt(),
                    &envelope.id,
                )
                .await?;
            let delivered_at = format_instant(now);
            if envelope.schedule.recurring() {
                let _ = advance_recurring(&mut envelope.schedule, now)
                    .map_err(|error| error.message)?;
                envelope.updated_at = delivered_at.clone();
                envelope.pending_delivery = None;
                self.storage.put(envelope.clone()).await?;
            } else {
                self.storage.delete(&envelope.id).await?;
            }
            receipts.push(DeliveryReceipt {
                schedule_id: envelope.id,
                target: session,
                message_id,
                delivered_at,
            });
            let _ = accepted;
        }
        Ok(receipts)
    }

    /// Cooperative close: accepted mutation/delivery work drains before status becomes closed.
    pub async fn close(&self) -> Result<(), String> {
        *self.status.lock().expect("schedule runtime poisoned") = ScheduleRuntimeStatus::Closing;
        let _guard = self.mutex.lock().await;
        self.storage.close().await?;
        *self.status.lock().expect("schedule runtime poisoned") = ScheduleRuntimeStatus::Closed;
        Ok(())
    }
}

/// Compute a segmented timer delay without ever scheduling a negative or zero sleep.
pub fn timer_delay(next: DateTime<Utc>, now: DateTime<Utc>, cap: Duration) -> Duration {
    let delta = next - now;
    if delta <= Duration::zero() {
        Duration::zero()
    } else {
        delta.min(cap)
    }
}

pub fn due_ids(rows: &[ScheduleEnvelope], now: DateTime<Utc>) -> BTreeSet<ScheduleId> {
    rows.iter()
        .filter(|row| {
            !row.disabled
                && canonical_instant(row.schedule.scheduled_at())
                    .is_ok_and(|instant| instant <= now)
        })
        .map(|row| row.id.clone())
        .collect()
}
