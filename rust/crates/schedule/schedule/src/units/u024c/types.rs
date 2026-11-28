//! Durable and model-facing Schedule value types.
//!
//! This module mirrors the public management and persistence vocabulary of
//! `packages/schedule/schedule/src/types.ts`. String identities remain opaque
//! at this boundary, as they are in TypeScript after branding.

use std::fmt;

use serde::{Deserialize, Serialize};

pub type ScheduleId = String;
pub type SessionId = String;
pub type MessageId = String;

pub const MIN_EVERY_INTERVAL_SECONDS: u64 = 60;
pub const MAX_TITLE_LENGTH: usize = 120;
pub const REQUIRED_TITLE_MESSAGE: &str = "title is required and must be non-empty after trimming.";

/// Input failure codes; every public management validation failure except the
/// deliberately opaque internal fallback.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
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
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InvalidPrompt => "invalid_prompt",
            Self::InvalidSelector => "invalid_selector",
            Self::InvalidRule => "invalid_rule",
            Self::InvalidTimeZone => "invalid_time_zone",
            Self::NotFuture => "not_future",
            Self::TimeOutOfRange => "time_out_of_range",
            Self::FrequencyTooHigh => "frequency_too_high",
            Self::SubagentSession => "subagent_session",
        }
    }
}

/// Error from a model-supplied schedule rule, edit, or target that cannot be
/// accepted. The code is stable across the remote transport.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScheduleInputError {
    pub code: ScheduleInputErrorCode,
    pub message: String,
}

impl ScheduleInputError {
    pub fn new(code: ScheduleInputErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for ScheduleInputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ScheduleInputError {}

/// Error from malformed or transition-invalid durable Schedule data.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScheduleLogError {
    pub message: String,
}

impl ScheduleLogError {
    pub const CODE: &'static str = "corrupt_schedule_log";

    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for ScheduleLogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for ScheduleLogError {}

pub type InputResult<T> = Result<T, ScheduleInputError>;
pub type LogResult<T> = Result<T, ScheduleLogError>;

/// Daily local-time selector accepted by creation and timing edits.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct DailyInput {
    pub time: String,
    pub time_zone: String,
}

/// Weekly local-time and weekday selector accepted by creation and timing edits.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct WeeklyInput {
    pub time: String,
    pub time_zone: String,
    pub weekdays: Vec<u8>,
}

/// Five-field cron selector accepted by creation and timing edits.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct CronInput {
    pub expression: String,
    pub time_zone: String,
}

/// Structured local-calendar input accepted by creation and timing edits.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct LocalAtInput {
    pub date: String,
    pub time: String,
    pub time_zone: String,
}

/// Absolute selector accepted by creation and timing edits.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(untagged)]
pub enum AtInput {
    Instant(String),
    Local(LocalAtInput),
}

/// Timing accepted by the shared management API.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ScheduleTiming {
    After { after_seconds: u64 },
    At { at: AtInput },
    Every { every_seconds: u64 },
    Daily { daily: DailyInput },
    Weekly { weekly: WeeklyInput },
    Cron { cron: CronInput },
    Rrule { rrule: String },
}

impl<'de> Deserialize<'de> for ScheduleTiming {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error;

        let value = serde_json::Value::deserialize(deserializer)?;
        let object = value.as_object().ok_or_else(|| {
            D::Error::custom("timing must contain exactly kind and its matching selector.")
        })?;
        let kind = object
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| {
                D::Error::custom("timing must contain exactly kind and its matching selector.")
            })?;
        let selector = match kind {
            "after" => "after_seconds",
            "at" => "at",
            "every" => "every_seconds",
            "daily" => "daily",
            "weekly" => "weekly",
            "cron" => "cron",
            "rrule" => "rrule",
            _ => {
                return Err(D::Error::custom(
                    "timing must contain exactly kind and its matching selector.",
                ));
            }
        };
        if object.len() != 2 || !object.contains_key(selector) {
            return Err(D::Error::custom(
                "timing must contain exactly kind and its matching selector.",
            ));
        }
        let payload = object.get(selector).expect("selector checked").clone();
        match kind {
            "after" => Ok(Self::After {
                after_seconds: serde_json::from_value(payload).map_err(D::Error::custom)?,
            }),
            "at" => Ok(Self::At {
                at: serde_json::from_value(payload).map_err(D::Error::custom)?,
            }),
            "every" => Ok(Self::Every {
                every_seconds: serde_json::from_value(payload).map_err(D::Error::custom)?,
            }),
            "daily" => Ok(Self::Daily {
                daily: serde_json::from_value(payload).map_err(D::Error::custom)?,
            }),
            "weekly" => Ok(Self::Weekly {
                weekly: serde_json::from_value(payload).map_err(D::Error::custom)?,
            }),
            "cron" => Ok(Self::Cron {
                cron: serde_json::from_value(payload).map_err(D::Error::custom)?,
            }),
            "rrule" => Ok(Self::Rrule {
                rrule: serde_json::from_value(payload).map_err(D::Error::custom)?,
            }),
            _ => unreachable!("kind selector checked"),
        }
    }
}

/// Current timing records; every kind is authoritative and uses the normal evaluator.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind")]
pub enum ScheduleRecord {
    #[serde(rename = "after", rename_all = "camelCase")]
    After {
        id: ScheduleId,
        title: String,
        prompt: String,
        after_seconds: u64,
        scheduled_at: String,
    },
    #[serde(rename = "at", rename_all = "camelCase")]
    At {
        id: ScheduleId,
        title: String,
        prompt: String,
        scheduled_at: String,
    },
    #[serde(rename = "every", rename_all = "camelCase")]
    Every {
        id: ScheduleId,
        title: String,
        prompt: String,
        every_seconds: u64,
        scheduled_at: String,
    },
    #[serde(rename = "daily", rename_all = "camelCase")]
    Daily {
        id: ScheduleId,
        title: String,
        prompt: String,
        time: String,
        time_zone: String,
        scheduled_at: String,
    },
    #[serde(rename = "weekly", rename_all = "camelCase")]
    Weekly {
        id: ScheduleId,
        title: String,
        prompt: String,
        time: String,
        time_zone: String,
        weekdays: Vec<u8>,
        scheduled_at: String,
    },
    #[serde(rename = "cron", rename_all = "camelCase")]
    Cron {
        id: ScheduleId,
        title: String,
        prompt: String,
        expression: String,
        time_zone: String,
        scheduled_at: String,
    },
    #[serde(rename = "rrule", rename_all = "camelCase")]
    RRule {
        id: ScheduleId,
        title: String,
        prompt: String,
        rrule: String,
        scheduled_at: String,
    },
}

impl ScheduleRecord {
    pub fn id(&self) -> &str {
        match self {
            Self::After { id, .. }
            | Self::At { id, .. }
            | Self::Every { id, .. }
            | Self::Daily { id, .. }
            | Self::Weekly { id, .. }
            | Self::Cron { id, .. }
            | Self::RRule { id, .. } => id,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::After { .. } => "after",
            Self::At { .. } => "at",
            Self::Every { .. } => "every",
            Self::Daily { .. } => "daily",
            Self::Weekly { .. } => "weekly",
            Self::Cron { .. } => "cron",
            Self::RRule { .. } => "rrule",
        }
    }

    pub fn title(&self) -> &str {
        match self {
            Self::After { title, .. }
            | Self::At { title, .. }
            | Self::Every { title, .. }
            | Self::Daily { title, .. }
            | Self::Weekly { title, .. }
            | Self::Cron { title, .. }
            | Self::RRule { title, .. } => title,
        }
    }

    pub fn prompt(&self) -> &str {
        match self {
            Self::After { prompt, .. }
            | Self::At { prompt, .. }
            | Self::Every { prompt, .. }
            | Self::Daily { prompt, .. }
            | Self::Weekly { prompt, .. }
            | Self::Cron { prompt, .. }
            | Self::RRule { prompt, .. } => prompt,
        }
    }

    pub fn scheduled_at(&self) -> &str {
        match self {
            Self::After { scheduled_at, .. }
            | Self::At { scheduled_at, .. }
            | Self::Every { scheduled_at, .. }
            | Self::Daily { scheduled_at, .. }
            | Self::Weekly { scheduled_at, .. }
            | Self::Cron { scheduled_at, .. }
            | Self::RRule { scheduled_at, .. } => scheduled_at,
        }
    }

    pub fn with_scheduled_at(&self, value: String) -> Self {
        let mut next = self.clone();
        match &mut next {
            Self::After { scheduled_at, .. }
            | Self::At { scheduled_at, .. }
            | Self::Every { scheduled_at, .. }
            | Self::Daily { scheduled_at, .. }
            | Self::Weekly { scheduled_at, .. }
            | Self::Cron { scheduled_at, .. }
            | Self::RRule { scheduled_at, .. } => *scheduled_at = value,
        }
        next
    }

    pub fn with_title_prompt(&self, title: String, prompt: String) -> Self {
        let mut next = self.clone();
        match &mut next {
            Self::After {
                title: t,
                prompt: p,
                ..
            }
            | Self::At {
                title: t,
                prompt: p,
                ..
            }
            | Self::Every {
                title: t,
                prompt: p,
                ..
            }
            | Self::Daily {
                title: t,
                prompt: p,
                ..
            }
            | Self::Weekly {
                title: t,
                prompt: p,
                ..
            }
            | Self::Cron {
                title: t,
                prompt: p,
                ..
            }
            | Self::RRule {
                title: t,
                prompt: p,
                ..
            } => {
                *t = title;
                *p = prompt;
            }
        }
        next
    }

    pub fn recurring(&self) -> bool {
        matches!(
            self,
            Self::Every { .. }
                | Self::Daily { .. }
                | Self::Weekly { .. }
                | Self::Cron { .. }
                | Self::RRule { .. }
        )
    }
}

/// One-shot task variants.
pub type OneShotScheduleRecord = ScheduleRecord;

/// Historical Session-local reminder creation.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ScheduleCreateChange {
    pub version: u8,
    pub operation: String,
    pub schedule: serde_json::Value,
}

/// Historical Session-local reminder deletion.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ScheduleDeleteChange {
    pub version: u8,
    pub operation: String,
    pub id: ScheduleId,
}

/// Historical one-shot reminder dispatch.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct OneShotScheduleDispatchChange {
    pub version: u8,
    pub operation: String,
    pub id: ScheduleId,
}

/// Historical fixed-rate reminder dispatch.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EveryScheduleDispatchChange {
    pub version: u8,
    pub operation: String,
    pub id: ScheduleId,
    pub accepted_at: String,
}

/// Frozen version-1 Schedule mutation union retained in Session event types.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum ScheduleChange {
    Create(ScheduleCreateChange),
    Delete(ScheduleDeleteChange),
    DispatchOneShot(OneShotScheduleDispatchChange),
    DispatchEvery(EveryScheduleDispatchChange),
}

/// Configured limits applied when appending one task's delivery receipt.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct DeliveryRetentionBounds {
    pub days: u32,
    pub records: usize,
}

/// Values used when a target creates a Session.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleSessionCreateSpec {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_preset: Option<String>,
}

/// Stored delivery destination; it is independent of the Session that manages the task.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind")]
pub enum ScheduleTarget {
    #[serde(rename = "session", rename_all = "camelCase")]
    Session { session_id: SessionId },
    #[serde(rename = "new_once", rename_all = "camelCase")]
    NewOnce {
        session_id: SessionId,
        create: ScheduleSessionCreateSpec,
    },
    #[serde(rename = "new")]
    New { create: ScheduleSessionCreateSpec },
}

impl ScheduleTarget {
    pub fn session_id(&self) -> Option<&str> {
        match self {
            Self::Session { session_id } | Self::NewOnce { session_id, .. } => Some(session_id),
            Self::New { .. } => None,
        }
    }

    pub fn creates_session(&self) -> bool {
        !matches!(self, Self::Session { .. })
    }
}

/// Destination accepted by create and edit; the Host reserves the `new_once` Session id.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind")]
pub enum ScheduleTargetRequest {
    #[serde(rename = "session", rename_all = "camelCase")]
    Session { session_id: SessionId },
    #[serde(rename = "new_once", rename_all = "camelCase")]
    NewOnce {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        create: Option<ScheduleSessionCreateSpec>,
    },
    #[serde(rename = "new")]
    New {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        create: Option<ScheduleSessionCreateSpec>,
    },
}

/// Durable Session inbox delivery acknowledgment, not model execution completion.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleDeliveryReceipt {
    pub scheduled_at: String,
    pub delivered_at: String,
    pub message_id: MessageId,
    pub target_session_id: SessionId,
}

/// Saved inbox delivery with its immutable sent prompt when recorded by this Host.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleDeliveryRecord {
    pub scheduled_at: String,
    pub delivered_at: String,
    pub message_id: MessageId,
    pub target_session_id: SessionId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
}

impl ScheduleDeliveryRecord {
    pub fn receipt(&self) -> ScheduleDeliveryReceipt {
        ScheduleDeliveryReceipt {
            scheduled_at: self.scheduled_at.clone(),
            delivered_at: self.delivered_at.clone(),
            message_id: self.message_id.clone(),
            target_session_id: self.target_session_id.clone(),
        }
    }
}

/// Bounded retained delivery history stored with one task.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleDeliveryHistory {
    pub records: Vec<ScheduleDeliveryRecord>,
    pub earlier_records_unavailable: bool,
    #[serde(default)]
    pub earlier_records_pruned: bool,
}

/// Bounded newest-first query over the saved deliveries of one task.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScheduleDeliveryHistoryRequest {
    pub id: ScheduleId,
    pub limit: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<MessageId>,
}

/// One newest-first page of saved deliveries.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleDeliveryHistoryPage {
    pub id: ScheduleId,
    pub records: Vec<ScheduleDeliveryRecord>,
    pub earlier_records_unavailable: bool,
    pub earlier_records_pruned: bool,
    pub retention: DeliveryRetentionBounds,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_before: Option<MessageId>,
}

/// Non-mutating delivery-history lookup miss.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScheduleDeliveryHistoryMiss {
    pub id: ScheduleId,
    pub code: ScheduleDeliveryHistoryMissCode,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleDeliveryHistoryMissCode {
    ScheduleNotFound,
    DeliveryCursorNotFound,
}

/// One saved-delivery page, or a non-mutating lookup miss.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum ScheduleDeliveryHistoryResult {
    Page(ScheduleDeliveryHistoryPage),
    Miss(ScheduleDeliveryHistoryMiss),
}

/// Browser-safe Host task state.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleCatalogEntry {
    #[serde(flatten)]
    pub record: ScheduleRecord,
    pub target: ScheduleTarget,
    pub involved_session_ids: Vec<SessionId>,
    pub status: ScheduleStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub execution_active: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivery_floor_ends_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_delivery: Option<ScheduleDeliveryReceipt>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "lowercase")]
pub enum ScheduleStatus {
    Active,
    Paused,
    Ended,
}

/// Host task creation request.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ScheduleCreateRequest {
    pub title: String,
    pub prompt: String,
    pub timing: ScheduleTiming,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<ScheduleTargetRequest>,
}

/// Host-wide task list request.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScheduleListRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<u32>,
}

/// One page of the Host-wide task list.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ScheduleListResult {
    pub items: Vec<ScheduleCatalogEntry>,
    pub shown: usize,
    pub total: usize,
    pub limit: u32,
    pub offset: u32,
}

/// Read one task by canonical identity.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScheduleViewRequest {
    pub id: ScheduleId,
}

/// Non-mutating miss for an unknown task identity.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScheduleNotFoundResult {
    pub id: ScheduleId,
    pub code: ScheduleNotFoundCode,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleNotFoundCode {
    ScheduleNotFound,
}

/// Current task state, or a lookup miss.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum ScheduleViewResult {
    Entry(ScheduleCatalogEntry),
    NotFound(ScheduleNotFoundResult),
}

/// Fields changed together by one atomic update; an omitted field keeps its stored value.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct SchedulePatch {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timing: Option<ScheduleTiming>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<ScheduleTargetRequest>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
}

impl SchedulePatch {
    pub fn is_empty(&self) -> bool {
        self.title.is_none()
            && self.prompt.is_none()
            && self.timing.is_none()
            && self.target.is_none()
            && self.active.is_none()
    }
}

/// JavaScript/JSON tri-state of `expectedUpdatedAt`: absent, explicit null, or a string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExpectedUpdatedAt {
    Unspecified,
    Null,
    Value(String),
}

impl Default for ExpectedUpdatedAt {
    fn default() -> Self {
        Self::Unspecified
    }
}

impl ExpectedUpdatedAt {
    pub fn specified(&self) -> bool {
        !matches!(self, Self::Unspecified)
    }

    pub fn matches_stored(&self, stored: Option<&str>) -> bool {
        match self {
            Self::Unspecified => true,
            Self::Null => stored.is_none(),
            Self::Value(value) => stored == Some(value.as_str()),
        }
    }
}

impl Serialize for ExpectedUpdatedAt {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Unspecified | Self::Null => serializer.serialize_none(),
            Self::Value(value) => serializer.serialize_str(value),
        }
    }
}

impl<'de> Deserialize<'de> for ExpectedUpdatedAt {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = Option::<String>::deserialize(deserializer)?;
        Ok(value.map_or(Self::Null, Self::Value))
    }
}

/// One closed edit operation.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "action", rename_all = "camelCase")]
pub enum ScheduleEditRequest {
    #[serde(rename = "update")]
    Update {
        id: ScheduleId,
        patch: SchedulePatch,
        #[serde(
            rename = "expectedUpdatedAt",
            default = "ExpectedUpdatedAt::unspecified",
            skip_serializing_if = "ExpectedUpdatedAt::is_unspecified"
        )]
        expected_updated_at: ExpectedUpdatedAt,
    },
    #[serde(rename = "delete")]
    Delete {
        id: ScheduleId,
        #[serde(
            rename = "expectedUpdatedAt",
            default = "ExpectedUpdatedAt::unspecified",
            skip_serializing_if = "ExpectedUpdatedAt::is_unspecified"
        )]
        expected_updated_at: ExpectedUpdatedAt,
    },
}

impl ExpectedUpdatedAt {
    fn unspecified() -> Self {
        Self::Unspecified
    }
    fn is_unspecified(&self) -> bool {
        matches!(self, Self::Unspecified)
    }
}

impl ScheduleEditRequest {
    pub fn id(&self) -> &str {
        match self {
            Self::Update { id, .. } | Self::Delete { id, .. } => id,
        }
    }

    pub fn expected_updated_at(&self) -> &ExpectedUpdatedAt {
        match self {
            Self::Update {
                expected_updated_at,
                ..
            }
            | Self::Delete {
                expected_updated_at,
                ..
            } => expected_updated_at,
        }
    }
}

/// Completed deletion.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScheduleDeletedResult {
    pub id: ScheduleId,
    pub deleted: bool,
}

/// Non-mutating optimistic-revision refusal.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScheduleConflictResult {
    pub id: ScheduleId,
    pub code: ScheduleConflictCode,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleConflictCode {
    ScheduleConflict,
}

/// Updated task state, a completed deletion, or a non-mutating miss or conflict.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum ScheduleEditResult {
    Entry(ScheduleCatalogEntry),
    Deleted(ScheduleDeletedResult),
    NotFound(ScheduleNotFoundResult),
    Conflict(ScheduleConflictResult),
}

/// Manual execution request from the human task manager.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScheduleRunRequest {
    pub id: ScheduleId,
}

/// Non-mutating refusal: one execution already owns this task's admission slot.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScheduleExecutionPendingResult {
    pub id: ScheduleId,
    pub code: ScheduleExecutionPendingCode,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleExecutionPendingCode {
    ScheduleExecutionPending,
}

/// Task state after a manual delivery, or a non-mutating miss or refusal.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum ScheduleRunResult {
    Entry(ScheduleCatalogEntry),
    NotFound(ScheduleNotFoundResult),
    ExecutionPending(ScheduleExecutionPendingResult),
}

/// Successful Host-wide removal of every ended task.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ScheduleDeleteInactiveResult {
    pub deleted: usize,
}

/// Resolved delivery limits exposed to management callers.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleDeliveryLimits {
    pub new_session_interval_seconds: u64,
}

/// Resolved deployment limits of one runtime.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleRuntimeLimits {
    pub retention: DeliveryRetentionBounds,
    pub new_session_interval_ms: u64,
}

/// Host Schedule deployment configuration.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivery_history_days: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delivery_history_records: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub new_session_interval_seconds: Option<u64>,
}

/// Management change announced to involved Sessions.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ScheduleChangeKind {
    Created,
    Updated,
    Deleted,
}

impl ScheduleChangeKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Updated => "updated",
            Self::Deleted => "deleted",
        }
    }
}
