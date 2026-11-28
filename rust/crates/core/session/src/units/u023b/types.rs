//! Session vocabulary types ported from `packages/core/session/src/types.ts`.
//!
//! LLM payload shapes are plugin/provider-extensible JSON in the TypeScript
//! source as well; the native core keeps them as lossless JSON values while
//! enforcing the fixed envelope and validation invariants in `surface` and
//! `validation`.

use dsh_core::events::{EventEnvelope, SESSION_FORMAT_VERSION as CORE_SESSION_FORMAT_VERSION};
pub use dsh_core::ids::{
    MAX_SAFE_INTEGER, SessionId, SessionLogOffset, SessionSeq, SessionSeqCursor,
};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};

/// Current logical Session format version.
pub const SESSION_FORMAT_VERSION: u32 = CORE_SESSION_FORMAT_VERSION;

/// Brand a string as a session id.
pub fn session_id(id: impl Into<String>) -> SessionId {
    SessionId::from(id.into())
}

fn non_negative_safe_integer(value: f64) -> bool {
    value.is_finite() && value.fract() == 0.0 && value >= 0.0 && value <= MAX_SAFE_INTEGER as f64
}

fn js_number_string(value: f64) -> String {
    if value == 0.0 {
        "0".into()
    } else if value.is_finite() && value.fract() == 0.0 && value.abs() < 1e21 {
        format!("{value:.0}")
    } else if value.is_infinite() {
        if value.is_sign_negative() {
            "-Infinity".into()
        } else {
            "Infinity".into()
        }
    } else {
        value.to_string()
    }
}

/// Admit a numeric value as an existing Session event position.
pub fn session_seq(value: f64) -> Result<SessionSeq, String> {
    // JavaScript's Object.is(-0, -0) rejection is observable at the source
    // boundary. In the JSON/Rust numeric domain zero is canonical, but keep the
    // explicit signbit rejection for direct native callers.
    if !non_negative_safe_integer(value) || (value == 0.0 && value.is_sign_negative()) {
        return Err(format!(
            "SessionSeq must be a non-negative safe integer, got {}",
            js_number_string(value)
        ));
    }
    SessionSeq::try_from(value as u64).map_err(str::to_owned)
}

/// Admit a numeric value as a Session log offset.
pub fn session_log_offset(value: f64) -> Result<SessionLogOffset, String> {
    if !non_negative_safe_integer(value) || (value == 0.0 && value.is_sign_negative()) {
        return Err(format!(
            "SessionLogOffset must be a non-negative safe integer, got {}",
            js_number_string(value)
        ));
    }
    SessionLogOffset::try_from(value as u64).map_err(str::to_owned)
}

/// Inclusive event watermark, or `-1` before any event exists. Reexported from core.
pub type OptionalSessionSeq = Option<SessionSeq>;

/// Immutable validated storage metadata. Unknown keys are retained losslessly:
/// the TypeScript validator validates known fields but intentionally does not
/// strip foreign metadata from the object it freezes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionHeader {
    pub version: u32,
    pub id: SessionId,
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session: Option<SessionId>,
    pub is_seeded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegation_depth: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_preset: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl SessionHeader {
    /// Construct the fixed required fields; optional metadata starts absent.
    pub fn new(id: SessionId, created_at: u64, is_seeded: bool) -> Self {
        Self {
            version: SESSION_FORMAT_VERSION,
            id,
            created_at,
            cwd: None,
            parent_session: None,
            is_seeded,
            origin: None,
            delegation_depth: None,
            agent_preset: None,
            extra: Map::new(),
        }
    }
}

/// Caller-supplied storage fields folded by `build_session_header`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionHeaderMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session: Option<SessionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is_seeded: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegation_depth: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_preset: Option<String>,
}

/// Options for creating a session through the store.
#[derive(Debug, Clone, PartialEq)]
pub struct CreateSessionOptions {
    pub seed: Option<Vec<SessionEvent>>,
    pub inherited_event_count: Option<SessionLogOffset>,
    pub meta: Option<SessionHeaderMeta>,
}

/// Aliasing state of an adoptable Session seed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SessionSeedEventState {
    #[serde(rename = "detached")]
    Detached,
    #[serde(rename = "shared-frozen")]
    SharedFrozen,
}

/// Adoptable storage values transferred to session preparation.
#[derive(Debug, Clone, PartialEq)]
pub struct RestoredSessionOptions {
    pub seed: Vec<SessionEvent>,
    pub meta: SessionHeader,
    pub inherited_event_count: SessionLogOffset,
    pub event_state: SessionSeedEventState,
}

/// Inputs accepted while constructing an unpublished Session.
#[derive(Debug, Clone, PartialEq)]
pub enum PrepareSessionOptions {
    Create(CreateSessionOptions),
    Restored(RestoredSessionOptions),
}

/// Why an active agent driver was cancelled.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum AgentCancelCause {
    User,
    Parent,
    Hook { reason: String },
    Disposed,
}

/// Durable cancellation cause, including legacy imports with no cause.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum TurnEndCancelCause {
    User,
    Parent,
    Hook { reason: String },
    Disposed,
    Legacy,
}

/// Why a turn ended. Provider/plugin failure facts remain lossless JSON.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum TurnEndReason {
    Completed,
    Aborted { reason: TurnEndCancelCause },
    Blocked,
    Error { error: Value },
    MaxTokens,
    Interrupted,
    Forked,
}

/// Logged request state outside derived history.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EpochHeader {
    pub config: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub adapter_defaults: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<Value>>,
    // `system` is persistence-reserved retired syntax and has no representable value.
}

/// How a route incorporates updated system instructions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SystemPromptUpdate {
    #[serde(rename = "in-history")]
    InHistory,
}

/// Registration-bound metadata for one resolved model route.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RequestContext {
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_prompt_update: Option<SystemPromptUpdate>,
}

/// Why a `request/header` snapshot was appended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RequestHeaderReason {
    Initial,
    Resume,
    Change,
    Series,
}

/// One immutable entry in the session log.
pub type SessionEvent = EventEnvelope;

/// Event-type keys are merge-extensible in TypeScript. In the native port the
/// envelope carries the exact string and validators own admission.
pub type SessionEventType = String;

/// The subset of event types whose events produce LLM messages.
pub const SURFACE_EVENT_TYPES: &[&str] = &[
    "system/message",
    "developer/message",
    "user/message",
    "assistant/message",
    "tool/result",
];

/// How a session event entered the ordered surface.
///
/// The serde representation is the exact Session wire shape: the string
/// `"append"` or `{ "op": "replace", "startSeq": ..., "endSeq": ... }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SurfaceOp {
    Append,
    Replace {
        start_seq: SessionSeq,
        end_seq: SessionSeq,
    },
}

impl Serialize for SurfaceOp {
    fn serialize<S: dsh_prelude::serde::Serializer>(
        &self,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match self {
            Self::Append => serializer.serialize_str("append"),
            Self::Replace { start_seq, end_seq } => {
                use dsh_prelude::serde::ser::SerializeMap;
                let mut map = serializer.serialize_map(Some(3))?;
                map.serialize_entry("op", "replace")?;
                map.serialize_entry("startSeq", &start_seq.get())?;
                map.serialize_entry("endSeq", &end_seq.get())?;
                map.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for SurfaceOp {
    fn deserialize<D: dsh_prelude::serde::Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Self, D::Error> {
        let value = Value::deserialize(deserializer)?;
        if value.as_str() == Some("append") {
            return Ok(Self::Append);
        }
        let Some(object) = value.as_object() else {
            return Err(dsh_prelude::serde::de::Error::custom("invalid surfaceOp"));
        };
        let op = object.get("op").and_then(Value::as_str);
        let start = object.get("startSeq").and_then(Value::as_u64);
        let end = object.get("endSeq").and_then(Value::as_u64);
        if op == Some("replace") && object.len() == 3 {
            if let (Some(start), Some(end)) = (start, end) {
                let start_seq =
                    SessionSeq::try_from(start).map_err(dsh_prelude::serde::de::Error::custom)?;
                let end_seq =
                    SessionSeq::try_from(end).map_err(dsh_prelude::serde::de::Error::custom)?;
                return Ok(Self::Replace { start_seq, end_seq });
            }
        }
        Err(dsh_prelude::serde::de::Error::custom("invalid surfaceOp"))
    }
}

/// Surface placement and cited source-event seqs proposed for append.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SurfaceIntent {
    pub surface_op: SurfaceOp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_event_seqs: Option<Vec<SessionSeq>>,
}

/// One positional event proposed for append, before sequence/time assignment.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionEventInput {
    pub kind: String,
    pub data: Value,
    pub surface_op: Option<Value>,
    pub source_event_seqs: Option<Value>,
}

/// Event type of an experimental plugin record.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PluginRecordType(pub String);

/// One committed experimental plugin record.
#[derive(Debug, Clone, PartialEq)]
pub struct PluginRecord {
    pub kind: PluginRecordType,
    pub seq: SessionSeq,
    pub time: i64,
    pub data: Value,
}
