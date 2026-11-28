//! Public session-reference request, candidate, preparation, and wire records.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value};

/// Opaque session identity. The Rust representation is branded at the type
/// boundary while serializing as the exact JavaScript string.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", transparent)]
pub struct SessionId(String);

impl SessionId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

impl std::fmt::Display for SessionId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<String> for SessionId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for SessionId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

/// JSON-compatible content block. Unknown provider/multimodal block fields are
/// preserved through the flattened object instead of being re-typed here.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ContentBlock {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl ContentBlock {
    pub fn text(text: impl Into<String>) -> Self {
        Self {
            kind: "text".to_owned(),
            text: Some(text.into()),
            extra: Map::new(),
        }
    }

    pub fn is_text(&self) -> bool {
        self.kind == "text"
    }
}

/// User-role conversation message. `source` remains lossless JSON because the
/// source map is merge-extensible across plugin boundaries.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct UserMessage {
    pub id: String,
    pub content: Vec<ContentBlock>,
    pub source: Value,
    pub role: String,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl UserMessage {
    pub fn new(content: Vec<ContentBlock>, source: Value) -> Self {
        Self {
            id: dsh_prelude::uuid::Uuid::new_v4().to_string(),
            content,
            source,
            role: "user".to_owned(),
            extra: Map::new(),
        }
    }
}

/// Durable source session, cited event seqs, and snapshot facts for prepared
/// cross-session context.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionReferenceSource {
    pub kind: String,
    pub form: String,
    pub version: u8,
    pub references: Vec<SessionReferenceSourceEntry>,
}

impl SessionReferenceSource {
    pub fn new(references: Vec<SessionReferenceSourceEntry>) -> Self {
        Self {
            kind: "session-reference".to_owned(),
            form: "recall".to_owned(),
            version: 1,
            references,
        }
    }
}

/// One retained-reference fact in the durable message source.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionReferenceSourceEntry {
    pub session_id: SessionId,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub captured_format_version: Option<u64>,
    pub captured_through_seq: Option<u64>,
    pub compacted: bool,
    pub original_messages: u64,
    pub retained_messages: u64,
    pub omitted_messages: u64,
    pub omitted_bytes: u64,
    pub truncated: bool,
    pub input_index: u64,
}

/// One source session selected by a host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionReferenceInput {
    /// Opaque source session identity.
    pub session_id: SessionId,
    /// Optional user-facing mention label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl SessionReferenceInput {
    pub fn unlabelled(session_id: impl Into<SessionId>) -> Self {
        Self {
            session_id: session_id.into(),
            label: None,
        }
    }
}

/// One host-facing candidate from exact session metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionReferenceCandidate {
    /// Opaque source session identity.
    pub session_id: SessionId,
    /// Latest log-backed title, falling back to the opaque session id.
    pub label: String,
    /// Display and canonical-mention text, preferring a subagent's durable creation label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub display_title: Option<String>,
    /// Source session working directory, when recorded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// Whether the source working directory is recorded and equals the requester's.
    pub same_workspace: bool,
    /// Source session creation time in Unix epoch milliseconds.
    pub created_at: u64,
}

/// One discovery candidate carrying its canonical prompt mention.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionReferenceMentionCandidate {
    #[serde(flatten)]
    pub candidate: SessionReferenceCandidate,
    /// Canonical `@[label](dsh-session:…)` mention serialized into the prompt draft.
    pub mention: String,
}

/// Direct message content and optional referenced-session context.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct PreparedReferencedMessage {
    /// Readable message content after host mention tokens are removed.
    pub content: Vec<ContentBlock>,
    /// Aggregated untrusted snapshot, absent when the message has no references.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub additional_context: Option<UserMessage>,
}

/// Text-only projected conversation item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct ReferencedConversationItem {
    /// Original message role.
    pub role: String,
    /// Visible text retained from that message.
    pub text: String,
}

/// Minimal validated session-header face needed by exact reads and discovery.
/// Unmentioned header fields are retained losslessly.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionHeader {
    pub version: u64,
    pub id: SessionId,
    pub created_at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Lightweight identity and source availability for one logical session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionRecord {
    pub header: SessionHeader,
    pub live: bool,
    pub persisted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format_status: Option<String>,
}

/// One surface event as a lossless JSON payload plus the fields the projection reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SurfaceEvent {
    #[serde(rename = "type")]
    pub kind: String,
    pub seq: u64,
    pub time: u64,
    pub data: Value,
    pub surface_op: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_event_seqs: Option<Vec<u64>>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// One atomic observation of a session's current model surface.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionSurfaceSnapshot {
    pub session: SessionHeader,
    pub inherited_event_count: u64,
    pub captured_through_seq: Option<u64>,
    pub events: Vec<SurfaceEvent>,
}

/// Small target-agent face used by the resolver. Integration adapters construct
/// it from the complete core-agent object without widening this crate's ownership.
#[derive(Debug, Clone, PartialEq)]
pub struct ReferenceTargetAgent {
    pub id: SessionId,
    pub session_id: SessionId,
    pub session_cwd: Option<String>,
}

impl ReferenceTargetAgent {
    pub fn from_header(header: &SessionHeader) -> Self {
        Self {
            id: header.id.clone(),
            session_id: header.id.clone(),
            session_cwd: header.cwd.clone(),
        }
    }
}
