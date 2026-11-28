//! Durable and model-facing Schedule value types with exact wire
//! representation, ported from `packages/schedule/schedule/src/types.ts`.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json;

/// Stable globally unique reminder identity (branded string in TypeScript).
pub type ScheduleId = String;
/// Session identity (branded string in TypeScript).
pub type SessionId = String;
/// Delivered message identity (branded string in TypeScript).
pub type MessageId = String;

/// Durable one-shot reminder created from a positive delay.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct AfterScheduleRecord {
    pub id: ScheduleId,
    pub kind: String,
    pub title: String,
    pub prompt: String,
    #[serde(rename = "afterSeconds")]
    pub after_seconds: i64,
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
}

/// Durable one-shot reminder created from an absolute instant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct AtScheduleRecord {
    pub id: ScheduleId,
    pub kind: String,
    pub title: String,
    pub prompt: String,
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
}

/// Durable fixed-rate reminder aligned to creation or its most recent interval edit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct EveryScheduleRecord {
    pub id: ScheduleId,
    pub kind: String,
    pub title: String,
    pub prompt: String,
    #[serde(rename = "everySeconds")]
    pub every_seconds: i64,
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
}

/// Durable daily wall-clock reminder; gaps skip a date and overlaps use the earlier instant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DailyScheduleRecord {
    pub id: ScheduleId,
    pub kind: String,
    pub title: String,
    pub prompt: String,
    pub time: String,
    #[serde(rename = "timeZone")]
    pub time_zone: String,
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
}

/// Durable weekly wall-clock reminder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WeeklyScheduleRecord {
    pub id: ScheduleId,
    pub kind: String,
    pub title: String,
    pub prompt: String,
    pub time: String,
    #[serde(rename = "timeZone")]
    pub time_zone: String,
    pub weekdays: Vec<i64>,
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
}

/// Durable cron wall-clock reminder.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct CronScheduleRecord {
    pub id: ScheduleId,
    pub kind: String,
    pub title: String,
    pub prompt: String,
    pub expression: String,
    #[serde(rename = "timeZone")]
    pub time_zone: String,
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
}

/// RFC 5545 timing with an explicit DTSTART anchor and zone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct RRuleScheduleRecord {
    pub kind: String,
    pub id: ScheduleId,
    pub title: String,
    pub prompt: String,
    pub rrule: String,
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
}

/// Current timing records; every kind is authoritative and uses the normal evaluator.
#[derive(Debug, Clone, PartialEq)]
pub enum ScheduleRecord {
    After(AfterScheduleRecord),
    At(AtScheduleRecord),
    Every(EveryScheduleRecord),
    Daily(DailyScheduleRecord),
    Weekly(WeeklyScheduleRecord),
    Cron(CronScheduleRecord),
    RRule(RRuleScheduleRecord),
}

impl ScheduleRecord {
    pub fn kind(&self) -> &'static str {
        match self {
            ScheduleRecord::After(_) => "after",
            ScheduleRecord::At(_) => "at",
            ScheduleRecord::Every(_) => "every",
            ScheduleRecord::Daily(_) => "daily",
            ScheduleRecord::Weekly(_) => "weekly",
            ScheduleRecord::Cron(_) => "cron",
            ScheduleRecord::RRule(_) => "rrule",
        }
    }

    pub fn id(&self) -> &str {
        match self {
            ScheduleRecord::After(record) => &record.id,
            ScheduleRecord::At(record) => &record.id,
            ScheduleRecord::Every(record) => &record.id,
            ScheduleRecord::Daily(record) => &record.id,
            ScheduleRecord::Weekly(record) => &record.id,
            ScheduleRecord::Cron(record) => &record.id,
            ScheduleRecord::RRule(record) => &record.id,
        }
    }

    pub fn title(&self) -> &str {
        match self {
            ScheduleRecord::After(record) => &record.title,
            ScheduleRecord::At(record) => &record.title,
            ScheduleRecord::Every(record) => &record.title,
            ScheduleRecord::Daily(record) => &record.title,
            ScheduleRecord::Weekly(record) => &record.title,
            ScheduleRecord::Cron(record) => &record.title,
            ScheduleRecord::RRule(record) => &record.title,
        }
    }

    pub fn prompt(&self) -> &str {
        match self {
            ScheduleRecord::After(record) => &record.prompt,
            ScheduleRecord::At(record) => &record.prompt,
            ScheduleRecord::Every(record) => &record.prompt,
            ScheduleRecord::Daily(record) => &record.prompt,
            ScheduleRecord::Weekly(record) => &record.prompt,
            ScheduleRecord::Cron(record) => &record.prompt,
            ScheduleRecord::RRule(record) => &record.prompt,
        }
    }

    pub fn scheduled_at(&self) -> &str {
        match self {
            ScheduleRecord::After(record) => &record.scheduled_at,
            ScheduleRecord::At(record) => &record.scheduled_at,
            ScheduleRecord::Every(record) => &record.scheduled_at,
            ScheduleRecord::Daily(record) => &record.scheduled_at,
            ScheduleRecord::Weekly(record) => &record.scheduled_at,
            ScheduleRecord::Cron(record) => &record.scheduled_at,
            ScheduleRecord::RRule(record) => &record.scheduled_at,
        }
    }

    /// Serialize exactly as the durable JSON row shape, with the record's own
    /// field order irrelevant to the wire but key names exact.
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            ScheduleRecord::After(record) => serde_json::json!({
                "id": record.id,
                "kind": "after",
                "title": record.title,
                "prompt": record.prompt,
                "afterSeconds": record.after_seconds,
                "scheduledAt": record.scheduled_at,
            }),
            ScheduleRecord::At(record) => serde_json::json!({
                "id": record.id,
                "kind": "at",
                "title": record.title,
                "prompt": record.prompt,
                "scheduledAt": record.scheduled_at,
            }),
            ScheduleRecord::Every(record) => serde_json::json!({
                "id": record.id,
                "kind": "every",
                "title": record.title,
                "prompt": record.prompt,
                "everySeconds": record.every_seconds,
                "scheduledAt": record.scheduled_at,
            }),
            ScheduleRecord::Daily(record) => serde_json::json!({
                "id": record.id,
                "kind": "daily",
                "title": record.title,
                "prompt": record.prompt,
                "time": record.time,
                "timeZone": record.time_zone,
                "scheduledAt": record.scheduled_at,
            }),
            ScheduleRecord::Weekly(record) => serde_json::json!({
                "id": record.id,
                "kind": "weekly",
                "title": record.title,
                "prompt": record.prompt,
                "time": record.time,
                "timeZone": record.time_zone,
                "weekdays": record.weekdays,
                "scheduledAt": record.scheduled_at,
            }),
            ScheduleRecord::Cron(record) => serde_json::json!({
                "id": record.id,
                "kind": "cron",
                "title": record.title,
                "prompt": record.prompt,
                "expression": record.expression,
                "timeZone": record.time_zone,
                "scheduledAt": record.scheduled_at,
            }),
            ScheduleRecord::RRule(record) => serde_json::json!({
                "kind": "rrule",
                "id": record.id,
                "title": record.title,
                "prompt": record.prompt,
                "rrule": record.rrule,
                "scheduledAt": record.scheduled_at,
            }),
        }
    }
}

/// Recurring Host task variants.
impl ScheduleRecord {
    pub fn is_recurring(&self) -> bool {
        matches!(
            self,
            ScheduleRecord::Every(_)
                | ScheduleRecord::Daily(_)
                | ScheduleRecord::Weekly(_)
                | ScheduleRecord::Cron(_)
                | ScheduleRecord::RRule(_)
        )
    }
}

/// Daily local-time selector accepted by creation and timing edits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DailyInput {
    pub time: String,
    pub time_zone: String,
}

/// Weekly local-time and weekday selector accepted by creation and timing edits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WeeklyInput {
    pub time: String,
    pub time_zone: String,
    pub weekdays: Vec<i64>,
}

/// Five-field cron selector accepted by creation and timing edits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct CronInput {
    pub expression: String,
    pub time_zone: String,
}

/// Structured local-calendar input accepted by creation and timing edits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct LocalAtInput {
    pub date: String,
    pub time: String,
    pub time_zone: String,
}

/// Absolute selector accepted by creation and timing edits.
#[derive(Debug, Clone, PartialEq)]
pub enum AtInput {
    Instant(String),
    Local(LocalAtInput),
}

/// Timing accepted by the shared management API.
#[derive(Debug, Clone, PartialEq)]
pub enum ScheduleTiming {
    After { after_seconds: serde_json::Value },
    At { at: AtInput },
    Every { every_seconds: serde_json::Value },
    Daily { daily: serde_json::Value },
    Weekly { weekly: serde_json::Value },
    Cron { cron: serde_json::Value },
    RRule { rrule: String },
}

/// Values used when a target creates a Session.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ScheduleSessionCreateSpec {
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub cwd: Option<String>,
    #[serde(
        rename = "agentPreset",
        skip_serializing_if = "Option::is_none",
        default
    )]
    pub agent_preset: Option<String>,
}

/// Stored delivery destination; independent of the Session that manages the task.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(tag = "kind")]
pub enum ScheduleTarget {
    #[serde(rename = "session")]
    Session {
        #[serde(rename = "sessionId")]
        session_id: SessionId,
    },
    #[serde(rename = "new_once")]
    NewOnce {
        #[serde(rename = "sessionId")]
        session_id: SessionId,
        create: ScheduleSessionCreateSpec,
    },
    #[serde(rename = "new")]
    New { create: ScheduleSessionCreateSpec },
}

/// Durable Session inbox delivery acknowledgment, not model execution completion.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ScheduleDeliveryRecord {
    #[serde(rename = "scheduledAt")]
    pub scheduled_at: String,
    #[serde(rename = "deliveredAt")]
    pub delivered_at: String,
    #[serde(rename = "messageId")]
    pub message_id: MessageId,
    #[serde(rename = "targetSessionId")]
    pub target_session_id: SessionId,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub prompt: Option<String>,
}

/// Configured limits applied when appending one task's delivery receipt.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DeliveryRetentionBounds {
    /// Retained window in days, measured back from the acknowledgment being appended.
    pub days: f64,
    /// Maximum retained records per task; the newest survive.
    pub records: usize,
}

/// Bounded newest-first query over the saved deliveries of one task.
#[derive(Debug, Clone, PartialEq)]
pub struct ScheduleDeliveryHistoryRequest {
    pub id: ScheduleId,
    pub limit: usize,
    pub before: Option<MessageId>,
}

/// One newest-first page of saved deliveries.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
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

/// Non-mutating miss: the task or the page cursor does not exist.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ScheduleDeliveryHistoryMiss {
    pub id: ScheduleId,
    pub code: &'static str,
}

/// One saved-delivery page, or a non-mutating lookup miss.
#[derive(Debug, Clone, PartialEq)]
pub enum ScheduleDeliveryHistoryResult {
    Page(Box<ScheduleDeliveryHistoryPage>),
    Miss(ScheduleDeliveryHistoryMiss),
}

/// Browser-safe Host task state.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ScheduleCatalogEntry {
    #[serde(flatten)]
    pub record_json: serde_json::Value,
    pub target: ScheduleTarget,
    #[serde(rename = "involvedSessionIds")]
    pub involved_session_ids: Vec<SessionId>,
    pub status: &'static str,
    #[serde(rename = "createdAt", skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(rename = "updatedAt", skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(rename = "executionActive", skip_serializing_if = "Option::is_none")]
    pub execution_active: Option<bool>,
    #[serde(
        rename = "deliveryFloorEndsAt",
        skip_serializing_if = "Option::is_none"
    )]
    pub delivery_floor_ends_at: Option<String>,
    #[serde(rename = "lastDelivery", skip_serializing_if = "Option::is_none")]
    pub last_delivery: Option<ScheduleDeliveryReceipt>,
}

/// Stable management error vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduleInputErrorCode {
    InvalidPrompt,
    InvalidSelector,
    InvalidRule,
    InvalidTimeZone,
    NotFuture,
    TimeOutOfRange,
    FrequencyTooHigh,
    SubagentSession,
}

impl ScheduleInputErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            ScheduleInputErrorCode::InvalidPrompt => "invalid_prompt",
            ScheduleInputErrorCode::InvalidSelector => "invalid_selector",
            ScheduleInputErrorCode::InvalidRule => "invalid_rule",
            ScheduleInputErrorCode::InvalidTimeZone => "invalid_time_zone",
            ScheduleInputErrorCode::NotFuture => "not_future",
            ScheduleInputErrorCode::TimeOutOfRange => "time_out_of_range",
            ScheduleInputErrorCode::FrequencyTooHigh => "frequency_too_high",
            ScheduleInputErrorCode::SubagentSession => "subagent_session",
        }
    }
}
