//! Narrow cross-lane facade for the schedule management wire types not yet
//! owned by another migrated unit. Field names and serde shapes are the exact
//! `packages/schedule/schedule/src/types.ts` contract; integration replaces
//! these definitions with the schedule crate's canonical types when that lane
//! lands, without changing behavior here.

use serde::{Deserialize, Serialize};

use super::super::u148a::model::{
    ScheduleId, ScheduleSessionCreateSpec, ScheduleTiming, SessionId,
};

/// Delivery destination accepted by create and edit; the Host reserves the
/// `new_once` Session id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum ScheduleTargetRequest {
    /// Deliver to one existing Session that is not a delegated child.
    #[serde(rename = "session")]
    Session {
        #[serde(rename = "sessionId")]
        session_id: SessionId,
    },
    /// Create one Session at the first delivery.
    #[serde(rename = "new_once")]
    NewOnce {
        #[serde(skip_serializing_if = "Option::is_none")]
        create: Option<ScheduleSessionCreateSpec>,
    },
    /// Create a fresh Session at each delivery.
    #[serde(rename = "new")]
    New {
        #[serde(skip_serializing_if = "Option::is_none")]
        create: Option<ScheduleSessionCreateSpec>,
    },
}

/// Fields changed together by one atomic update; omitted fields keep their
/// stored values.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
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

/// Host task creation request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ScheduleCreateRequest {
    pub title: String,
    pub prompt: String,
    pub timing: ScheduleTiming,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<ScheduleTargetRequest>,
}

/// Bounded newest-first delivery-history query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleDeliveryHistoryRequest {
    pub id: ScheduleId,
    pub limit: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
}

/// Non-mutating history miss: unknown task or unknown page cursor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScheduleDeliveryHistoryMiss {
    pub id: ScheduleId,
    pub code: ScheduleDeliveryHistoryMissCode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScheduleDeliveryHistoryMissCode {
    #[serde(rename = "schedule_not_found")]
    ScheduleNotFound,
    #[serde(rename = "delivery_cursor_not_found")]
    DeliveryCursorNotFound,
}

/// Remote answer envelope used by the web client (`RemoteResult<T>`).
#[derive(Debug, Clone, PartialEq)]
pub enum RemoteResult<T> {
    Ok(T),
    Err,
}

impl<T> RemoteResult<T> {
    pub fn ok(value: T) -> Self {
        Self::Ok(value)
    }
}
