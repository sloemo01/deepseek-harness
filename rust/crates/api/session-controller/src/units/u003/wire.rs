//! Browser/Host wire vocabulary for the Session Controller.
//!
//! These types intentionally mirror `packages/api/session-controller/src/types.ts`
//! field-for-field.  They are plain JSON data; behavior lives in the client,
//! manager, service, and host modules of this unit.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::collections::BTreeMap;
use std::fmt;

/// JSON-compatible value used throughout the session wire format.
pub type JsonValue = Value;
/// Host-computed projection values keyed by projection-unit key.
pub type SessionProjectionValues = BTreeMap<String, JsonValue>;

macro_rules! branded_string {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(
            Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }
    };
}

branded_string!(SessionId, "Opaque durable Session identity.");
branded_string!(WorkspaceId, "Opaque Workspace identity.");
branded_string!(MessageId, "Opaque Agent inbox message identity.");
branded_string!(LlmAttemptId, "Process-local LLM attempt identity.");
branded_string!(
    SessionRequestId,
    "Client-minted prompt correlation identity."
);
branded_string!(
    FileUploadReceiptId,
    "Opaque staged file upload receipt identity."
);

/// Non-negative durable session event sequence.
pub type SessionSeq = i64;
/// Prefix length/cursor in the session log.
pub type SessionLogOffset = i64;
/// Either a sequence or `-1` for the beginning of the log.
pub type SessionSeqCursor = i64;
/// Unix epoch milliseconds as carried by the TypeScript wire contract.
pub type UnixMillis = i64;

pub const SESSION_SEARCH_RESULT_LIMIT: usize = 20;
pub const SESSION_SEARCH_SNIPPET_MAX_CODE_POINTS: usize = 240;

/// Remote failure shape used by Typert.  This local facade is deliberately
/// small; the Typert owner crate is expected to provide the authoritative type
/// during integration.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteFailure {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub details: JsonValue,
}

impl RemoteFailure {
    pub fn new(code: impl Into<String>, message: impl Into<String>, details: JsonValue) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details,
        }
    }

    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(
            "gateway/internal",
            message,
            Value::Object(Default::default()),
        )
    }

    pub fn bad_request(message: impl Into<String>) -> Self {
        Self::new(
            "gateway/bad-request",
            message,
            Value::Object(Default::default()),
        )
    }

    pub fn cancelled(message: impl Into<String>) -> Self {
        Self::new(
            "gateway/cancelled",
            message,
            Value::Object(Default::default()),
        )
    }
}

impl fmt::Display for RemoteFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for RemoteFailure {}

/// Rust-native form of TypeScript's `RemoteResult<T>` union.
pub type RemoteResult<T> = Result<T, RemoteFailure>;

/// Image media types accepted by the prompt endpoint.  Additional values are
/// preserved because attachment providers own the exact closed set.
pub type ImageMediaType = String;

/// Durable image reference.  Width/height are display metadata; `bytes` is the
/// storage-verified byte length, not image content.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageAttachmentRef {
    pub id: String,
    pub media_type: ImageMediaType,
    pub bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Durable file reference staged through file upload.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileAttachmentRef {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_type: Option<String>,
    pub bytes: u64,
}

/// Image-intake limits exposed through projections.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageAttachmentLimits {
    pub max_count: u32,
    pub max_bytes: u64,
    pub max_width: u32,
    pub max_height: u32,
}

/// Summary wire values a Session-list row carries.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionProjectionHints {
    pub kind: SessionProjectionHintsKind,
    pub as_of_seq: i64,
    #[serde(default)]
    pub values: SessionProjectionValues,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionProjectionHintsKind {
    Cached,
    Sequenced,
}

/// Complete projection values at an exact Session event cursor.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionProjectionBaseline {
    pub as_of_seq: i64,
    #[serde(default)]
    pub values: SessionProjectionValues,
}

/// Browser-submitted prompt content.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum PromptContentPart {
    Text {
        text: String,
    },
    Image {
        media_type: ImageMediaType,
        data: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    File {
        receipt_id: FileUploadReceiptId,
    },
}

/// Complete model selection for one Session.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelSelection {
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelReasoningEffort {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelReasoning {
    #[serde(default)]
    pub efforts: Vec<ModelReasoningEffort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
}

/// Provider-authored label shown beside a model name.  The shape is owned by
/// the LLM catalog unit; preserving open JSON is required for wire parity.
pub type LlmModelBadge = JsonValue;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCatalogModel {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<ModelReasoning>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<LlmModelBadge>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelProviderGroup {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub models: Vec<ModelCatalogModel>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCatalogFailure {
    pub id: String,
    pub name: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelCatalog {
    pub default: ModelSelection,
    #[serde(default)]
    pub routable_providers: Vec<String>,
    #[serde(default)]
    pub groups: Vec<ModelProviderGroup>,
    #[serde(default)]
    pub failures: Vec<ModelCatalogFailure>,
}

/// Text block owned by the LLM package.  The queue wire treats it as open JSON
/// so future block kinds cross this package unchanged.
pub type TextBlock = JsonValue;

/// One client-requested mutation of a still-pending queue item.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum QueueAction {
    Edit { content: Vec<TextBlock> },
    Remove,
    Steer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SessionFormatStatus {
    Current,
    MigrationRequired,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionOrigin {
    Subagent,
}

/// One Session list entry.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSummaryWire {
    pub agent_available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format_status: Option<SessionFormatStatus>,
    pub session_id: SessionId,
    pub updated_at: i64,
    pub running: bool,
    pub blank: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<SessionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<SessionOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projections: Option<SessionProjectionHints>,
}

/// Backwards-compatible Rust name for the TypeScript `SessionSummary` wire row.
pub type SessionSummary = SessionSummaryWire;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSearchItem {
    pub session_id: SessionId,
    pub snippet: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillListRequest {
    pub session_id: SessionId,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub name: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when_to_use: Option<String>,
    pub model_invocable: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillListValue {
    #[serde(default)]
    pub skills: Vec<SkillEntry>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionListRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionListValue {
    #[serde(default)]
    pub items: Vec<SessionSummary>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSearchRequest {
    pub query: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSearchValue {
    #[serde(default)]
    pub items: Vec<SessionSearchItem>,
    pub has_more: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionCreateRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workspace_id: Option<WorkspaceId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<SessionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_preset: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionCreateValue {
    pub session_id: SessionId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_preset: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSelectModelRequest {
    pub session_id: SessionId,
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSelectModelValue {
    pub selected: ModelSelection,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRenameRequest {
    pub session_id: SessionId,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRenameValue {
    pub title: String,
    pub seq: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionForkRequest {
    pub session_id: SessionId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_seq: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_migration: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionForkValue {
    pub session_id: SessionId,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPromptRequest {
    pub request_id: SessionRequestId,
    pub session_id: SessionId,
    pub mode: PromptMode,
    #[serde(default)]
    pub content: Vec<PromptContentPart>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_time_zone: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PromptMode {
    Queue,
    Steer,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPromptValue {
    pub accepted: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionAttachmentRequest {
    pub session_id: SessionId,
    pub attachment: ImageAttachmentRef,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionAttachmentValue {
    pub attachment: ImageAttachmentRef,
    /// Base64-encoded image bytes, exactly as the browser wire carries them.
    pub data: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionUpdateQueueRequest {
    pub session_id: SessionId,
    pub item_id: MessageId,
    pub action: QueueAction,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptedValue {
    pub accepted: bool,
}

pub type SessionUpdateQueueValue = AcceptedValue;
pub type SessionCancelValue = AcceptedValue;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionCancelRequest {
    pub session_id: SessionId,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionOpenWorkspacePathRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<OpenWorkspacePathAction>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application: Option<String>,
    pub path: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum OpenWorkspacePathAction {
    Reveal,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionOpenWorkspacePathValue {
    pub opened: bool,
}

/// Application metadata returned by the serving desktop for one file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWorkspacePathApplication {
    pub id: String,
    pub name: String,
    pub default: bool,
    pub icon: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SubagentMode {
    OneShot,
    Continuable,
    Unknown,
    External,
}

/// Durable identity selecting an ordinary Session or one direct subagent child.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SessionAddress {
    Session {
        session_id: SessionId,
    },
    Subagent {
        parent_session_id: SessionId,
        child_session_id: SessionId,
        mode: SubagentMode,
    },
}

/// Parent/child route used by the object layer.  It is the address payload
/// without the leading `kind` discriminator.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubagentAddress {
    pub parent_session_id: SessionId,
    pub child_session_id: SessionId,
    pub mode: SubagentMode,
}

impl SubagentAddress {
    pub fn wire_address(&self) -> SessionAddress {
        SessionAddress::Subagent {
            parent_session_id: self.parent_session_id.clone(),
            child_session_id: self.child_session_id.clone(),
            mode: self.mode,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionProjectionsRequest {
    pub session_id: SessionId,
}

/// Exact projections, migration-deferred cached hints, or absence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SessionProjectionsValue {
    Sequenced {
        as_of_seq: i64,
        #[serde(default)]
        values: SessionProjectionValues,
    },
    MigrationRequired {
        #[serde(default)]
        values: SessionProjectionValues,
    },
}

/// Current logical Session metadata carried on the browser wire.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWireHeader {
    pub version: u32,
    pub id: SessionId,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session: Option<SessionId>,
    pub is_seeded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<SessionOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegation_depth: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_preset: Option<String>,
}

/// Browser wire surface operation; replacement endpoints are inclusive event seqs.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionWireSurfaceOp {
    Append,
    Replace { start_seq: i64, end_seq: i64 },
}

impl Serialize for SessionWireSurfaceOp {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Self::Append => serializer.serialize_str("append"),
            Self::Replace { start_seq, end_seq } => {
                #[derive(Serialize)]
                struct Replace<'a> {
                    op: &'static str,
                    #[serde(rename = "startSeq")]
                    start_seq: &'a i64,
                    #[serde(rename = "endSeq")]
                    end_seq: &'a i64,
                }
                Replace {
                    op: "replace",
                    start_seq,
                    end_seq,
                }
                .serialize(serializer)
            }
        }
    }
}

impl<'de> Deserialize<'de> for SessionWireSurfaceOp {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Str(String),
            Replace {
                op: String,
                #[serde(rename = "startSeq")]
                start_seq: i64,
                #[serde(rename = "endSeq")]
                end_seq: i64,
            },
        }
        match Repr::deserialize(deserializer)? {
            Repr::Str(value) if value == "append" => Ok(Self::Append),
            Repr::Str(value) => Err(serde::de::Error::custom(format!(
                "unknown surface op {value}"
            ))),
            Repr::Replace {
                op,
                start_seq,
                end_seq,
            } if op == "replace" => Ok(Self::Replace { start_seq, end_seq }),
            Repr::Replace { op, .. } => {
                Err(serde::de::Error::custom(format!("unknown surface op {op}")))
            }
        }
    }
}

/// Exact Session event envelope accepted by the Client journal adapter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWireEvent {
    #[serde(rename = "type")]
    pub event_type: String,
    pub seq: i64,
    pub time: i64,
    pub data: JsonValue,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignorable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_event_seqs: Option<JsonValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_op: Option<JsonValue>,
}

/// One raw Session event in the Remote journal.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "event")]
pub struct SessionEventEntry {
    pub event: SessionWireEvent,
}

pub type SessionHistoryRecord = SessionEventEntry;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTurnWindow {
    pub min_messages: usize,
    pub min_turns: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPageRequest {
    pub address: SessionAddress,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub through_seq: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before_seq: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_messages: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_window: Option<SessionTurnWindow>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionFollowRequest {
    pub address: SessionAddress,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activate: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assistant_stream: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_messages: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_window: Option<SessionTurnWindow>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionAssistantStreamAttempt {
    pub attempt_id: LlmAttemptId,
    pub started_after_seq: SessionSeqCursor,
    pub turn: u32,
    pub step: u32,
    pub next_index: u64,
    #[serde(default)]
    pub stream: Vec<JsonValue>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionAssistantStreamBaseline {
    pub revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_attempt: Option<SessionAssistantStreamAttempt>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum AssistantStreamOutcome {
    Committed {
        event_type: AssistantCommitEventType,
        seq: i64,
    },
    Abandoned,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AssistantCommitEventType {
    #[serde(rename = "assistant/message")]
    Message,
    #[serde(rename = "assistant/attempt")]
    Attempt,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SessionAssistantStreamFrame {
    Start {
        attempt_id: LlmAttemptId,
        revision: u64,
        started_after_seq: SessionSeqCursor,
        turn: u32,
        step: u32,
    },
    Chunk {
        attempt_id: LlmAttemptId,
        revision: u64,
        index: u64,
        time: i64,
        chunk: JsonValue,
    },
    End {
        attempt_id: LlmAttemptId,
        revision: u64,
        index: u64,
        outcome: AssistantStreamOutcome,
    },
}

/// One contiguous backwards page of a Session log.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPage {
    #[serde(default)]
    pub records: Vec<SessionHistoryRecord>,
    pub has_more: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SessionFollowFrame {
    Snapshot {
        header: SessionWireHeader,
        cursor: i64,
        #[serde(default)]
        records: Vec<SessionHistoryRecord>,
        has_more: bool,
        projections: SessionProjectionBaseline,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        assistant_stream: Option<SessionAssistantStreamBaseline>,
    },
    #[serde(rename = "event")]
    Event { event: SessionWireEvent },
    #[serde(rename = "assistant-stream")]
    AssistantStream { frame: SessionAssistantStreamFrame },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionControlBaseline {
    #[serde(default)]
    pub projections: BTreeMap<SessionId, SessionProjectionBaseline>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionProjectionChangeValue {
    pub key: String,
    pub val: JsonValue,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionProjectionUpdate {
    pub session_id: SessionId,
    pub seq: i64,
    #[serde(default)]
    pub changes: Vec<SessionProjectionChangeValue>,
}

/// Host-wide live state stream. Each generation starts with exactly one baseline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum SessionControlFrame {
    Baseline {
        value: SessionControlBaseline,
    },
    Projection {
        session_id: SessionId,
        seq: i64,
        #[serde(default)]
        changes: Vec<SessionProjectionChangeValue>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InboxPlacement {
    Queued,
    Steering,
    Context,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionQueuedItem {
    pub id: MessageId,
    pub placement: InboxPlacement,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rpc_id: Option<SessionRequestId>,
    #[serde(default)]
    pub content: Vec<JsonValue>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SessionPendingInput {
    Approval,
    Question,
    Other,
}

/// Passive Session state; a missing live Agent has no readable queue.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStateWire {
    pub cursor: i64,
    pub active: bool,
    pub running: bool,
    pub queue: Option<Vec<SessionQueuedItem>>,
    #[serde(default)]
    pub pending_input: Vec<SessionPendingInput>,
}

pub type SessionState = SessionStateWire;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionStateRequest {
    pub session_id: SessionId,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWaitRequest {
    pub session_id: SessionId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_seq: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_messages: Option<usize>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWaitOutput {
    #[serde(default)]
    pub records: Vec<SessionHistoryRecord>,
    pub truncated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SessionWaitReason {
    Idle,
    InputRequired,
    Timeout,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionWaitValue {
    pub reason: SessionWaitReason,
    pub state: SessionState,
    pub output: SessionWaitOutput,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventsPage {
    #[serde(default)]
    pub records: Vec<SessionHistoryRecord>,
    pub has_more: bool,
    pub cursor: i64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionObserveEventRequest {
    pub address: SessionAddress,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SessionEventFrame {
    Ready,
    #[serde(rename = "event")]
    Event {
        event: SessionWireEvent,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum SessionProjectionFrame {
    Ready,
    Projection {
        seq: i64,
        #[serde(default)]
        changes: Vec<SessionProjectionChangeValue>,
    },
}

/// Session list metadata projection value.  Only the fields consumed by this
/// package are typed; additional projection-owned fields remain available in
/// the open JSON value.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionListMetadata {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blank: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_prompt_at: Option<i64>,
}
