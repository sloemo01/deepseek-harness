//! Durable and model-facing Schedule value types.
use serde::{Deserialize, Serialize};

pub type ScheduleId = String;
pub type SessionId = String;
pub type MessageId = String;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ScheduleDeliveryTarget {
    #[serde(rename = "session")]
    Session { session_id: SessionId },
    #[serde(rename = "new_once")]
    NewOnce { session_id: Option<SessionId> },
    #[serde(rename = "new")]
    New,
}
impl Default for ScheduleDeliveryTarget {
    fn default() -> Self {
        Self::NewOnce { session_id: None }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ScheduleRecord {
    #[serde(rename = "after")]
    After {
        id: ScheduleId,
        title: String,
        prompt: String,
        after_seconds: u64,
        scheduled_at: String,
    },
    #[serde(rename = "at")]
    At {
        id: ScheduleId,
        title: String,
        prompt: String,
        scheduled_at: String,
    },
    #[serde(rename = "every")]
    Every {
        id: ScheduleId,
        title: String,
        prompt: String,
        every_seconds: u64,
        scheduled_at: String,
    },
    #[serde(rename = "daily")]
    Daily {
        id: ScheduleId,
        title: String,
        prompt: String,
        time: String,
        time_zone: String,
        scheduled_at: String,
    },
    #[serde(rename = "weekly")]
    Weekly {
        id: ScheduleId,
        title: String,
        prompt: String,
        time: String,
        time_zone: String,
        weekdays: Vec<u8>,
        scheduled_at: String,
    },
    #[serde(rename = "cron")]
    Cron {
        id: ScheduleId,
        title: String,
        prompt: String,
        expression: String,
        time_zone: String,
        scheduled_at: String,
    },
    #[serde(rename = "rrule")]
    RRule {
        id: ScheduleId,
        title: String,
        prompt: String,
        rule: String,
        time_zone: String,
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
    pub fn set_scheduled_at(&mut self, value: String) {
        match self {
            Self::After { scheduled_at, .. }
            | Self::At { scheduled_at, .. }
            | Self::Every { scheduled_at, .. }
            | Self::Daily { scheduled_at, .. }
            | Self::Weekly { scheduled_at, .. }
            | Self::Cron { scheduled_at, .. }
            | Self::RRule { scheduled_at, .. } => *scheduled_at = value,
        }
    }
    pub fn recurring(&self) -> bool {
        !matches!(self, Self::After { .. } | Self::At { .. })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleEnvelope {
    pub version: u32,
    pub compatible_versions: Vec<u32>,
    pub id: ScheduleId,
    pub target: Option<ScheduleDeliveryTarget>,
    pub session_id: Option<SessionId>,
    pub schedule: ScheduleRecord,
    pub created_at: String,
    pub updated_at: String,
    pub disabled: bool,
    pub pending_delivery: Option<SessionId>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeliveryReceipt {
    pub schedule_id: ScheduleId,
    pub target: SessionId,
    pub message_id: Option<MessageId>,
    pub delivered_at: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleInputErrorCode {
    InvalidPrompt,
    InvalidSelector,
    InvalidRule,
    InvalidTimeZone,
    NotFuture,
    TimeOutOfRange,
    SessionNotFound,
    SessionUnavailable,
}
