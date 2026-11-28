//! Schedule domain values and the narrow service/caller facades consumed by
//! the model-facing tools.
//!
//! The Host Schedule service is owned by another migration unit. These types
//! deliberately mirror its public management contract rather than re-implement
//! storage, recurrence evaluation, delivery, or Session activation here.

use std::fmt;
use std::sync::Arc;

use async_trait::async_trait;
use dsh_core_agent::Cancellation;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub type ScheduleId = String;
pub type SessionId = String;
pub type MessageId = String;

/// Daily local-time selector accepted by creation and timing edits.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct DailyInput {
    pub time: String,
    pub time_zone: String,
}

/// Weekly local-time and weekday selector accepted by creation and timing edits.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct WeeklyInput {
    pub time: String,
    pub time_zone: String,
    pub weekdays: Vec<u8>,
}

/// Five-field cron selector accepted by creation and timing edits.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct CronInput {
    pub expression: String,
    pub time_zone: String,
}

/// Structured local-calendar input accepted by creation and timing edits.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct LocalAtInput {
    pub date: String,
    pub time: String,
    pub time_zone: String,
}

/// Absolute selector accepted by creation and timing edits.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum AtInput {
    Instant(String),
    Local(LocalAtInput),
}

/// Timing accepted by the shared Host management API. Input selector names
/// intentionally use snake_case; stored records below use camelCase.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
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

impl ScheduleTiming {
    pub fn rrule(rrule: impl Into<String>) -> Self {
        Self::Rrule {
            rrule: rrule.into(),
        }
    }
}

/// Current timing records; every kind is authoritative and uses the normal evaluator.
#[derive(Clone, Debug, Deserialize, PartialEq)]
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

impl Serialize for ScheduleRecord {
    /// Serialize record fields in the insertion order of the TypeScript domain
    /// constructors. Order is model-visible because tool content is canonical
    /// compact JSON text rather than a structurally compared object.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;

        fn common<'a, M: SerializeMap>(
            map: &mut M,
            id: &'a str,
            kind: &'static str,
            title: &'a str,
            prompt: &'a str,
        ) -> Result<(), M::Error> {
            map.serialize_entry("id", id)?;
            map.serialize_entry("kind", kind)?;
            map.serialize_entry("title", title)?;
            map.serialize_entry("prompt", prompt)?;
            Ok(())
        }

        let len = match self {
            Self::At { .. } => 5,
            Self::After { .. } | Self::Every { .. } | Self::RRule { .. } => 6,
            Self::Daily { .. } | Self::Cron { .. } => 7,
            Self::Weekly { .. } => 8,
        };
        let mut map = serializer.serialize_map(Some(len))?;
        match self {
            Self::After {
                id,
                title,
                prompt,
                after_seconds,
                scheduled_at,
            } => {
                common(&mut map, id, "after", title, prompt)?;
                map.serialize_entry("afterSeconds", after_seconds)?;
                map.serialize_entry("scheduledAt", scheduled_at)?;
            }
            Self::At {
                id,
                title,
                prompt,
                scheduled_at,
            } => {
                common(&mut map, id, "at", title, prompt)?;
                map.serialize_entry("scheduledAt", scheduled_at)?;
            }
            Self::Every {
                id,
                title,
                prompt,
                every_seconds,
                scheduled_at,
            } => {
                common(&mut map, id, "every", title, prompt)?;
                map.serialize_entry("everySeconds", every_seconds)?;
                map.serialize_entry("scheduledAt", scheduled_at)?;
            }
            Self::Daily {
                id,
                title,
                prompt,
                time,
                time_zone,
                scheduled_at,
            } => {
                common(&mut map, id, "daily", title, prompt)?;
                map.serialize_entry("time", time)?;
                map.serialize_entry("timeZone", time_zone)?;
                map.serialize_entry("scheduledAt", scheduled_at)?;
            }
            Self::Weekly {
                id,
                title,
                prompt,
                time,
                time_zone,
                weekdays,
                scheduled_at,
            } => {
                common(&mut map, id, "weekly", title, prompt)?;
                map.serialize_entry("time", time)?;
                map.serialize_entry("timeZone", time_zone)?;
                map.serialize_entry("weekdays", weekdays)?;
                map.serialize_entry("scheduledAt", scheduled_at)?;
            }
            Self::Cron {
                id,
                title,
                prompt,
                expression,
                time_zone,
                scheduled_at,
            } => {
                common(&mut map, id, "cron", title, prompt)?;
                map.serialize_entry("expression", expression)?;
                map.serialize_entry("timeZone", time_zone)?;
                map.serialize_entry("scheduledAt", scheduled_at)?;
            }
            Self::RRule {
                id,
                title,
                prompt,
                rrule,
                scheduled_at,
            } => {
                common(&mut map, id, "rrule", title, prompt)?;
                map.serialize_entry("rrule", rrule)?;
                map.serialize_entry("scheduledAt", scheduled_at)?;
            }
        }
        map.end()
    }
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

    pub fn explicit_time_zone(&self) -> Option<&str> {
        match self {
            Self::Daily { time_zone, .. }
            | Self::Weekly { time_zone, .. }
            | Self::Cron { time_zone, .. } => Some(time_zone),
            _ => None,
        }
    }

    pub fn rrule(&self) -> Option<&str> {
        match self {
            Self::RRule { rrule, .. } => Some(rrule),
            _ => None,
        }
    }
}

/// Values used when a target creates a Session.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleSessionCreateSpec {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_preset: Option<String>,
}

/// Stored delivery destination; it is independent of the Session that manages the task.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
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

/// Destination accepted by create and edit; the Host reserves the `new_once` Session id.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum ScheduleTargetRequest {
    #[serde(rename = "session", rename_all = "camelCase")]
    Session { session_id: SessionId },
    #[serde(rename = "new_once", rename_all = "camelCase")]
    NewOnce {
        #[serde(skip_serializing_if = "Option::is_none")]
        create: Option<ScheduleSessionCreateSpec>,
    },
    #[serde(rename = "new")]
    New {
        #[serde(skip_serializing_if = "Option::is_none")]
        create: Option<ScheduleSessionCreateSpec>,
    },
}

/// Durable Session inbox delivery acknowledgment, not model execution completion.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleDeliveryReceipt {
    pub scheduled_at: String,
    pub delivered_at: String,
    pub message_id: MessageId,
    pub target_session_id: SessionId,
}

/// Browser-safe Host task state. Host bookkeeping fields are retained here and
/// deliberately stripped by the model projection in this unit.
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

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ScheduleStatus {
    Active,
    Paused,
    Ended,
}

/// Host task creation request.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleCreateRequest {
    pub title: String,
    pub prompt: String,
    pub timing: ScheduleTiming,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<ScheduleTargetRequest>,
}

/// Host-wide task list request.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleListRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub offset: Option<i64>,
}

/// One page of the Host-wide task list.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleListResult {
    pub items: Vec<ScheduleCatalogEntry>,
    pub shown: u64,
    pub total: u64,
    pub limit: u64,
    pub offset: u64,
}

/// Read one task by canonical identity.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleViewRequest {
    pub id: ScheduleId,
}

/// Non-mutating miss for an unknown task identity.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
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
#[serde(rename_all = "camelCase")]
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

/// One closed edit operation.
#[derive(Clone, Debug, PartialEq)]
pub enum ScheduleEditRequest {
    Update {
        id: ScheduleId,
        patch: SchedulePatch,
        expected_updated_at: ExpectedUpdatedAt,
    },
    Delete {
        id: ScheduleId,
        expected_updated_at: ExpectedUpdatedAt,
    },
}

impl ScheduleEditRequest {
    pub fn id(&self) -> &str {
        match self {
            Self::Update { id, .. } | Self::Delete { id, .. } => id,
        }
    }
}

impl Serialize for ScheduleEditRequest {
    /// Serialize in the insertion order used by the TypeScript tool when it
    /// constructs the service request.
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;

        fn expected_len(expected: &ExpectedUpdatedAt) -> usize {
            usize::from(!matches!(expected, ExpectedUpdatedAt::Unspecified))
        }
        fn write_expected<M: SerializeMap>(
            map: &mut M,
            expected: &ExpectedUpdatedAt,
        ) -> Result<(), M::Error> {
            match expected {
                ExpectedUpdatedAt::Unspecified => {}
                ExpectedUpdatedAt::Null => {
                    map.serialize_entry("expectedUpdatedAt", &Option::<String>::None)?
                }
                ExpectedUpdatedAt::Value(value) => {
                    map.serialize_entry("expectedUpdatedAt", value)?
                }
            }
            Ok(())
        }

        match self {
            Self::Update {
                id,
                patch,
                expected_updated_at,
            } => {
                let mut map =
                    serializer.serialize_map(Some(3 + expected_len(expected_updated_at)))?;
                map.serialize_entry("id", id)?;
                map.serialize_entry("action", "update")?;
                map.serialize_entry("patch", patch)?;
                write_expected(&mut map, expected_updated_at)?;
                map.end()
            }
            Self::Delete {
                id,
                expected_updated_at,
            } => {
                let mut map =
                    serializer.serialize_map(Some(2 + expected_len(expected_updated_at)))?;
                map.serialize_entry("id", id)?;
                map.serialize_entry("action", "delete")?;
                write_expected(&mut map, expected_updated_at)?;
                map.end()
            }
        }
    }
}

/// Completed deletion.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ScheduleDeletedResult {
    pub id: ScheduleId,
    pub deleted: bool,
}

/// Non-mutating optimistic-revision refusal.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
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

/// Configured delivery limits relevant to model-facing target guidance.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleDeliveryLimits {
    pub new_session_interval_seconds: u64,
}

/// Input failure codes; every member except `internal_error` of the management error union.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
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
    pub fn as_str(self) -> &'static str {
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

/// Input failure raised by the Host service. Its message is model-safe only
/// when the calling tool declares the code.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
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

/// Failure of a Host Schedule operation. `Other` is deliberately opaque: the
/// tools always convert it to `internal_error` without exposing details.
#[derive(Debug)]
pub enum ScheduleOperationError {
    Input(ScheduleInputError),
    Other(anyhow::Error),
}

impl ScheduleOperationError {
    pub fn input(code: ScheduleInputErrorCode, message: impl Into<String>) -> Self {
        Self::Input(ScheduleInputError::new(code, message))
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::Other(anyhow::anyhow!(message.into()))
    }
}

impl fmt::Display for ScheduleOperationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Input(error) => error.fmt(f),
            Self::Other(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ScheduleOperationError {}

impl From<ScheduleInputError> for ScheduleOperationError {
    fn from(value: ScheduleInputError) -> Self {
        Self::Input(value)
    }
}

impl From<anyhow::Error> for ScheduleOperationError {
    fn from(value: anyhow::Error) -> Self {
        Self::Other(value)
    }
}

/// Narrow facade of the Host `ctx.schedule` service consumed by these tools.
///
/// The service implementation is intentionally cross-lane. It owns validation
/// of titles, prompts, rules, targets, page bounds, optimistic revisions,
/// persistence, cancellation, and delivery. This trait is exactly the surface
/// the four model tools call; no scheduling behavior is hidden in this crate.
#[async_trait]
pub trait ScheduleServiceFacade: Send + Sync {
    fn delivery_limits(&self) -> ScheduleDeliveryLimits;

    async fn create(
        &self,
        request: ScheduleCreateRequest,
        actor_session_id: SessionId,
        cancellation: Cancellation,
    ) -> Result<ScheduleCatalogEntry, ScheduleOperationError>;

    async fn list(
        &self,
        request: ScheduleListRequest,
    ) -> Result<ScheduleListResult, ScheduleOperationError>;

    async fn view(
        &self,
        request: ScheduleViewRequest,
    ) -> Result<ScheduleViewResult, ScheduleOperationError>;

    async fn edit(
        &self,
        request: ScheduleEditRequest,
        actor_session_id: SessionId,
        cancellation: Cancellation,
    ) -> Result<ScheduleEditResult, ScheduleOperationError>;
}

/// Dynamic composed-preset facade of the caller's Agent context.
///
/// The TypeScript tool resolves `agentPresets.composedPreset(agent.ctx)` only
/// when the model selects `new_once` or `new`, after argument and caller
/// validation. `Resolver` preserves that timing and lets a resolver failure
/// become the tool's opaque `internal_error`; `Resolved` is a convenience for
/// adapters that already captured the value at dispatch time.
#[derive(Clone)]
pub enum CallerAgentPreset {
    Unavailable,
    Resolved(String),
    Resolver(Arc<dyn Fn() -> Result<Option<String>, ScheduleOperationError> + Send + Sync>),
}

impl Default for CallerAgentPreset {
    fn default() -> Self {
        Self::Unavailable
    }
}

impl fmt::Debug for CallerAgentPreset {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unavailable => f.write_str("Unavailable"),
            Self::Resolved(value) => f.debug_tuple("Resolved").field(value).finish(),
            Self::Resolver(_) => f.write_str("Resolver(..)"),
        }
    }
}

impl PartialEq for CallerAgentPreset {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Unavailable, Self::Unavailable) => true,
            (Self::Resolved(left), Self::Resolved(right)) => left == right,
            (Self::Resolver(left), Self::Resolver(right)) => Arc::ptr_eq(left, right),
            _ => false,
        }
    }
}

/// Caller facts captured by the host/tool-runtime adapter at dispatch time.
///
/// This facade keeps this crate independent of the not-yet-migrated Agent,
/// Session, scope, and preset-registry types while preserving the per-call
/// semantics of the TypeScript implementation.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScheduleToolCaller {
    pub session_id: SessionId,
    pub cwd: Option<String>,
    pub agent_preset: CallerAgentPreset,
    /// JavaScript `delegationDepthOf` result. Negative, fractional, or otherwise
    /// invalid runtime depths are represented by `Invalid` so the caller defect
    /// keeps the exact failure path instead of being hidden by Rust typing.
    pub delegation_depth: CallerDelegationDepth,
}

/// Runtime delegation depth facade mirroring `delegationDepthOf`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CallerDelegationDepth {
    Root,
    Delegated,
    Invalid,
}

impl Default for CallerDelegationDepth {
    fn default() -> Self {
        Self::Root
    }
}

impl CallerDelegationDepth {
    pub fn is_delegated(self) -> bool {
        matches!(self, Self::Delegated)
    }
}

/// Immutable execution context needed by every Schedule tool.
#[derive(Clone)]
pub struct ScheduleToolRunContext {
    pub caller: Option<ScheduleToolCaller>,
    pub cancellation: Cancellation,
    /// JSON-encoded call arguments retained for parity with the host runtime;
    /// execution itself always reads the validated live value.
    pub arguments: Value,
}
