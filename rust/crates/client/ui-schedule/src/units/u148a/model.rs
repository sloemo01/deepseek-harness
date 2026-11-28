//! Browser-safe Schedule vocabulary, ported from
//! `packages/schedule/schedule/src/types.ts`. Field names keep the wire spelling
//! so serialized catalog entries and management payloads round-trip exactly.

use serde::{Deserialize, Serialize};

/// Stable globally unique reminder identity.
pub type ScheduleId = String;
/// Session identity (branded in the oracle; opaque here).
pub type SessionId = String;
/// Message identity.
pub type MessageId = String;

/// Durable one-shot reminder created from a positive delay.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AfterScheduleRecord {
    pub id: ScheduleId,
    pub title: String,
    pub prompt: String,
    #[serde(rename = "afterSeconds")]
    pub after_seconds: u64,
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
}

/// Durable one-shot reminder created from an absolute instant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtScheduleRecord {
    pub id: ScheduleId,
    pub title: String,
    pub prompt: String,
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
}

/// Durable fixed-rate reminder aligned to creation or its most recent interval edit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EveryScheduleRecord {
    pub id: ScheduleId,
    pub title: String,
    pub prompt: String,
    #[serde(rename = "everySeconds")]
    pub every_seconds: u64,
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
}

/// Durable daily wall-clock reminder; gaps skip a date and overlaps use the earlier instant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DailyScheduleRecord {
    pub id: ScheduleId,
    pub title: String,
    pub prompt: String,
    /// Local time normalized to HH:mm:ss.SSS.
    pub time: String,
    #[serde(rename = "timeZone")]
    pub time_zone: String,
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
}

/// Durable weekly wall-clock reminder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WeeklyScheduleRecord {
    pub id: ScheduleId,
    pub title: String,
    pub prompt: String,
    pub time: String,
    #[serde(rename = "timeZone")]
    pub time_zone: String,
    /// Unique ascending ISO weekdays, Monday 1 through Sunday 7.
    pub weekdays: Vec<u32>,
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
}

/// Durable cron wall-clock reminder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CronScheduleRecord {
    pub id: ScheduleId,
    pub title: String,
    pub prompt: String,
    /// Canonical five-field cron expression.
    pub expression: String,
    #[serde(rename = "timeZone")]
    pub time_zone: String,
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
}

/// RFC 5545 timing with an explicit DTSTART anchor and zone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RRuleScheduleRecord {
    pub id: ScheduleId,
    pub title: String,
    pub prompt: String,
    /// One normalized DTSTART line and one RRULE line.
    pub rrule: String,
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
}

/// Current timing records; every kind is authoritative.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum ScheduleRecord {
    #[serde(rename = "after")]
    After(AfterScheduleRecord),
    #[serde(rename = "at")]
    At(AtScheduleRecord),
    #[serde(rename = "every")]
    Every(EveryScheduleRecord),
    #[serde(rename = "daily")]
    Daily(DailyScheduleRecord),
    #[serde(rename = "weekly")]
    Weekly(WeeklyScheduleRecord),
    #[serde(rename = "cron")]
    Cron(CronScheduleRecord),
    #[serde(rename = "rrule")]
    RRule(RRuleScheduleRecord),
}

impl ScheduleRecord {
    /// The record's identity.
    pub fn id(&self) -> &str {
        match self {
            Self::After(r) => &r.id,
            Self::At(r) => &r.id,
            Self::Every(r) => &r.id,
            Self::Daily(r) => &r.id,
            Self::Weekly(r) => &r.id,
            Self::Cron(r) => &r.id,
            Self::RRule(r) => &r.id,
        }
    }

    /// The stored title.
    pub fn title(&self) -> &str {
        match self {
            Self::After(r) => &r.title,
            Self::At(r) => &r.title,
            Self::Every(r) => &r.title,
            Self::Daily(r) => &r.title,
            Self::Weekly(r) => &r.title,
            Self::Cron(r) => &r.title,
            Self::RRule(r) => &r.title,
        }
    }

    /// The committed next UTC instant while active, or final occurrence when inactive.
    pub fn scheduled_at(&self) -> &str {
        match self {
            Self::After(r) => &r.scheduled_at,
            Self::At(r) => &r.scheduled_at,
            Self::Every(r) => &r.scheduled_at,
            Self::Daily(r) => &r.scheduled_at,
            Self::Weekly(r) => &r.scheduled_at,
            Self::Cron(r) => &r.scheduled_at,
            Self::RRule(r) => &r.scheduled_at,
        }
    }
}

/// Daily local-time selector accepted by creation and timing edits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DailyInput {
    pub time: String,
    pub time_zone: String,
}

/// Weekly local-time and weekday selector accepted by creation and timing edits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WeeklyInput {
    pub time: String,
    pub time_zone: String,
    pub weekdays: Vec<u32>,
}

/// Five-field cron selector accepted by creation and timing edits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CronInput {
    pub expression: String,
    pub time_zone: String,
}

/// Structured local-calendar input accepted by creation and timing edits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalAtInput {
    pub date: String,
    pub time: String,
    pub time_zone: String,
}

/// Absolute selector accepted by creation and timing edits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AtInput {
    Instant(String),
    Local(LocalAtInput),
}

/// Timing accepted by the shared management API.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum ScheduleTiming {
    #[serde(rename = "after")]
    After {
        after_seconds: u64,
    },
    #[serde(rename = "at")]
    At {
        at: AtInput,
    },
    #[serde(rename = "every")]
    Every {
        every_seconds: u64,
    },
    #[serde(rename = "daily")]
    Daily {
        daily: DailyInput,
    },
    #[serde(rename = "weekly")]
    Weekly {
        weekly: WeeklyInput,
    },
    #[serde(rename = "cron")]
    Cron {
        cron: CronInput,
    },
    #[serde(rename = "rrule")]
    RRule {
        rrule: String,
    },
}

/// Values used when a target creates a Session.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleSessionCreateSpec {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(rename = "agentPreset", skip_serializing_if = "Option::is_none")]
    pub agent_preset: Option<String>,
}

/// Stored delivery destination.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum ScheduleTarget {
    /// Every occurrence goes to one existing Session.
    #[serde(rename = "session")]
    Session {
        #[serde(rename = "sessionId")]
        session_id: SessionId,
    },
    /// The first delivery creates one Session; later deliveries go to that Session.
    #[serde(rename = "new_once")]
    NewOnce {
        #[serde(rename = "sessionId")]
        session_id: SessionId,
        create: ScheduleSessionCreateSpec,
    },
    /// Every delivery creates a fresh Session.
    #[serde(rename = "new")]
    New { create: ScheduleSessionCreateSpec },
}

/// Durable Session inbox delivery acknowledgment, not model execution completion.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleDeliveryReceipt {
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
    #[serde(rename = "deliveredAt")]
    pub delivered_at: String,
    #[serde(rename = "messageId")]
    pub message_id: MessageId,
    #[serde(rename = "targetSessionId")]
    pub target_session_id: SessionId,
}

/// Saved inbox delivery with its immutable sent prompt when recorded by this Host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleDeliveryRecord {
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
    #[serde(rename = "deliveredAt")]
    pub delivered_at: String,
    #[serde(rename = "messageId")]
    pub message_id: MessageId,
    #[serde(rename = "targetSessionId")]
    pub target_session_id: SessionId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
}

/// Configured limits applied when appending one task's delivery receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeliveryRetentionBounds {
    pub days: u32,
    pub records: u32,
}

/// One newest-first page of saved deliveries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleDeliveryHistoryPage {
    pub id: ScheduleId,
    pub records: Vec<ScheduleDeliveryRecord>,
    #[serde(rename = "earlierRecordsUnavailable")]
    pub earlier_records_unavailable: bool,
    #[serde(rename = "earlierRecordsPruned")]
    pub earlier_records_pruned: bool,
    pub retention: DeliveryRetentionBounds,
    #[serde(rename = "nextBefore", skip_serializing_if = "Option::is_none")]
    pub next_before: Option<MessageId>,
}

/// Browser-safe Host task state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScheduleCatalogEntry {
    #[serde(flatten)]
    pub record: ScheduleRecord,
    pub target: ScheduleTarget,
    #[serde(rename = "involvedSessionIds")]
    pub involved_session_ids: Vec<SessionId>,
    /// Only `active` tasks have a timer obligation.
    pub status: CatalogStatus,
    #[serde(rename = "createdAt", skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(rename = "updatedAt", skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    /// The latest delivery is queued or running in its reused target Session.
    #[serde(rename = "executionActive", skip_serializing_if = "Option::is_none")]
    pub execution_active: Option<bool>,
    /// The delivery floor this task holds back its actions until, when set.
    #[serde(rename = "deliveryFloorEndsAt", skip_serializing_if = "Option::is_none")]
    pub delivery_floor_ends_at: Option<String>,
    /// Latest durable delivery receipt, when the task has delivered.
    #[serde(rename = "lastDelivery", skip_serializing_if = "Option::is_none")]
    pub last_delivery: Option<ScheduleDeliveryReceipt>,
    /// Whether the record is retained after its final occurrence.
    #[serde(rename = "endedReason", skip_serializing_if = "Option::is_none")]
    pub ended_reason: Option<String>,
}

impl ScheduleCatalogEntry {
    /// The record identity.
    pub fn id(&self) -> &str {
        self.record.id()
    }

    /// The stored title.
    pub fn title(&self) -> &str {
        self.record.title()
    }

    /// The committed next UTC instant while active.
    pub fn scheduled_at(&self) -> &str {
        self.record.scheduled_at()
    }
}

/// Only `active` tasks have a timer obligation; `paused` and `ended` tasks stay visible.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CatalogStatus {
    Active,
    Paused,
    Ended,
}

/// Deletion outcome, including the non-mutating not-found result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ScheduleDeleteResult {
    Deleted { id: ScheduleId },
    Missing { id: ScheduleId, code: String },
}

/// Bulk ended-task removal answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleDeleteInactiveResult {
    pub deleted: u64,
}
