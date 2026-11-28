//! Public records for exact reads and relationship traces over the
//! live-preferred logical session corpus.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::cursor::SessionSearchCursor;

pub type SessionId = String;
pub type SessionSeq = i64;
pub type OptionalSessionSeq = i64;
pub type SessionLogOffset = i64;
pub type SessionEventType = String;

/// Immutable identity metadata of one logical Session.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionHeader {
    pub version: u32,
    pub id: SessionId,
    pub created_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_session: Option<SessionId>,
    pub is_seeded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delegation_depth: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_preset: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// Surface mutation marker carried by message-producing events.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SurfaceOp {
    Append(String),
    Replace {
        op: String,
        #[serde(rename = "startSeq")]
        start_seq: SessionSeq,
        #[serde(rename = "endSeq")]
        end_seq: SessionSeq,
    },
}

impl SurfaceOp {
    pub fn replacement(&self) -> Option<(SessionSeq, SessionSeq)> {
        match self {
            Self::Replace {
                start_seq, end_seq, ..
            } => Some((*start_seq, *end_seq)),
            _ => None,
        }
    }
}

/// Durable session event envelope. Event payloads remain plugin-owned JSON.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEvent {
    #[serde(rename = "type")]
    pub event_type: SessionEventType,
    pub seq: SessionSeq,
    pub time: i64,
    pub data: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface_op: Option<SurfaceOp>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub source_event_seqs: Vec<SessionSeq>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// Persisted hints used to summarize a cold Session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionListMetadata {
    /// Whether the folded prefix contains no turn.
    pub blank: bool,
    /// Latest human-authored prompt time in the folded prefix.
    pub last_prompt_at: Option<i64>,
}

/// Whether an event is current model context, replaced context, or raw-log-only.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SessionEventSurface {
    Current,
    Shadowed,
    LogOnly,
}

/// Lightweight identity and source availability for one logical session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRecord {
    pub header: SessionHeader,
    pub live: bool,
    pub persisted: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format_status: Option<String>,
}

/// One atomic live-preferred observation of a session's current model surface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSurfaceSnapshot {
    pub session: SessionHeader,
    pub inherited_event_count: SessionLogOffset,
    pub captured_through_seq: Option<SessionSeq>,
    pub events: Vec<SessionEvent>,
}

/// One validated detached observation of a logical session's complete raw log.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionLogSnapshot {
    pub session: SessionHeader,
    pub inherited_event_count: SessionLogOffset,
    pub events: Vec<SessionEvent>,
}

/// Lightweight metadata for one event within a logical session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventRecord {
    pub session_id: SessionId,
    pub seq: SessionSeq,
    #[serde(rename = "type")]
    pub event_type: SessionEventType,
    pub time: i64,
    pub surface: SessionEventSurface,
}

/// Recursive descendant node in a session-lineage trace.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionLineageNode {
    pub session: SessionRecord,
    pub descendants: Vec<SessionLineageNode>,
}

/// Known ancestry and descendants for one logical session.  `complete` selects
/// whether `root` or `unresolvedParentId` is populated, matching the TS union.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionLineageTrace {
    pub target: SessionRecord,
    pub ancestors: Vec<SessionRecord>,
    pub descendants: Vec<SessionLineageNode>,
    pub complete: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root: Option<Box<SessionRecord>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unresolved_parent_id: Option<SessionId>,
}

/// Request for direct surface replacements and source relationships around one event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventTraceRequest {
    pub session_id: SessionId,
    pub seq: SessionSeq,
}

/// Direct surface replacements and relationships to cited source events.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventTrace {
    pub target: SessionEventRecord,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaced_by: Option<SessionSeq>,
    pub replacement_chain: Vec<SessionSeq>,
    pub replaced_event_seqs: Vec<SessionSeq>,
    pub source_event_seqs: Vec<SessionSeq>,
    pub derived_event_seqs: Vec<SessionSeq>,
}

/// Event relationships bound to the same session-header observation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventTraceObservation {
    pub session: SessionHeader,
    #[serde(flatten)]
    pub trace: SessionEventTrace,
}

/// Request for one event plus raw neighboring log context.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventReadRequest {
    pub session_id: SessionId,
    pub seq: SessionSeq,
    #[serde(default)]
    pub before: Option<u64>,
    #[serde(default)]
    pub after: Option<u64>,
}

/// Full target event and a bounded raw-log window.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventWindow {
    pub session: SessionHeader,
    pub inherited_event_count: SessionLogOffset,
    pub target: SessionEvent,
    pub events: Vec<SessionEvent>,
    pub start_seq: SessionSeq,
    pub end_seq: SessionSeq,
}

/// Durable ownership record for an accepted session title.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum SessionTitleSource {
    Fallback,
    Provider {
        provider: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        model: Option<Value>,
    },
    User,
}

/// Latest folded title bound to the title event's durable envelope facts.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTitleSnapshot {
    pub title: String,
    pub message_seqs: Vec<SessionSeq>,
    pub source: SessionTitleSource,
    pub event_seq: SessionSeq,
    pub updated_at: i64,
}

/// Latest folded title bound to the same session-header observation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTitleObservation {
    pub session: SessionHeader,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<SessionTitleSnapshot>,
}

/// One ordered result from a batch title observation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum SessionTitleObservationResult {
    Fulfilled {
        #[serde(rename = "sessionId")]
        session_id: SessionId,
        value: SessionTitleObservation,
    },
    Rejected {
        #[serde(rename = "sessionId")]
        session_id: SessionId,
        reason: Value,
    },
}

/// Inclusive numeric interval used by time and sequence filters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionResultRange {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<f64>,
}

/// Source availability predicates understood by logical-session filters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SessionAvailability {
    Live,
    Persisted,
}

/// One logical-session predicate. A filter array is ANDed; `values` within a clause are ORed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum SessionResultFilter {
    Id {
        values: Vec<SessionId>,
    },
    Cwd {
        values: Vec<Option<String>>,
    },
    CreatedAt {
        #[serde(skip_serializing_if = "Option::is_none")]
        from: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        to: Option<f64>,
    },
    Parent {
        values: Vec<Option<SessionId>>,
    },
    Availability {
        values: Vec<SessionAvailability>,
    },
}

/// One event predicate. A filter array is ANDed; list-valued clauses are ORed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum SessionEventResultFilter {
    Seq {
        #[serde(skip_serializing_if = "Option::is_none")]
        from: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        to: Option<f64>,
    },
    Time {
        #[serde(skip_serializing_if = "Option::is_none")]
        from: Option<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        to: Option<f64>,
    },
    Type {
        values: Vec<SessionEventType>,
    },
    Surface {
        values: Vec<SessionEventSurface>,
    },
    Text {
        text: String,
    },
}

/// Searchable semantic document derived from one session event.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventSearchDocument {
    #[serde(flatten)]
    pub record: SessionEventRecord,
    pub text: String,
}

/// One cursor-paginated result page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSearchPage<T> {
    pub items: Vec<T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<SessionSearchCursor>,
}

/// Event-search results bound to the indexed target-session observation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventSearchPage {
    pub session: SessionHeader,
    pub items: Vec<SessionEventSearchHit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<SessionSearchCursor>,
}

/// Cross-session full-text search request.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionSearchRequest {
    pub query: String,
    #[serde(default)]
    pub session_filters: Vec<SessionResultFilter>,
    #[serde(default)]
    pub event_filters: Vec<SessionEventResultFilter>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<SessionSearchCursor>,
}

/// Within-session full-text search request.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionEventSearchRequest {
    pub session_id: SessionId,
    pub query: String,
    #[serde(default)]
    pub filters: Vec<SessionEventResultFilter>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<SessionSearchCursor>,
}

/// One event full-text search hit with a bounded plain-text excerpt.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventSearchHit {
    #[serde(flatten)]
    pub record: SessionEventRecord,
    pub snippet: String,
}

/// One grouped cross-session hit, ranked by its strongest matching event.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSearchHit {
    #[serde(flatten)]
    pub record: SessionRecord,
    pub best_match: SessionEventSearchHit,
}
