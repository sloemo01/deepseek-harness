//! Public records for exact reads and relationship traces over the
//! live-preferred logical session corpus.
//!
//! Rust port of `packages/session-query/session-query/src/types.ts`. The
//! serde representation preserves the TypeScript property names because these
//! records cross host/API and persistence-adjacent boundaries.

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as DeError};
use serde_json::Value;

pub use crate::units::u026b::config::CancellationToken;
pub use crate::units::u026b::cursor::SessionSearchCursor;

/// Maximum exact integer supported by the JavaScript Session log format.
pub const MAX_SAFE_INTEGER: u64 = (1 << 53) - 1;

/// Current logical Session format version stamped into session headers.
pub const SESSION_FORMAT_VERSION: u32 = 4;

/// Identifies one session in the store and its persistence artifacts.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionId(pub String);

impl SessionId {
    pub fn as_str(&self) -> &str {
        &self.0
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

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Sequence number of one existing event in a Session log.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "u64", into = "u64")]
pub struct SessionSeq(u64);

impl SessionSeq {
    pub fn get(self) -> u64 {
        self.0
    }
}

impl TryFrom<u64> for SessionSeq {
    type Error = &'static str;

    fn try_from(value: u64) -> Result<Self, Self::Error> {
        if value > MAX_SAFE_INTEGER {
            return Err("SessionSeq must be a non-negative safe integer");
        }
        Ok(Self(value))
    }
}

impl From<SessionSeq> for u64 {
    fn from(value: SessionSeq) -> Self {
        value.get()
    }
}

/// A Session log gap, prefix length, or read offset, which may equal the event count.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(try_from = "u64", into = "u64")]
pub struct SessionLogOffset(u64);

impl SessionLogOffset {
    pub const ZERO: Self = Self(0);

    pub fn get(self) -> u64 {
        self.0
    }
}

impl TryFrom<u64> for SessionLogOffset {
    type Error = &'static str;

    fn try_from(value: u64) -> Result<Self, Self::Error> {
        if value > MAX_SAFE_INTEGER {
            return Err("SessionLogOffset must be a non-negative safe integer");
        }
        Ok(Self(value))
    }
}

impl From<SessionLogOffset> for u64 {
    fn from(value: SessionLogOffset) -> Self {
        value.get()
    }
}

/// One existing Session event position, or explicit absence.
pub type OptionalSessionSeq = Option<SessionSeq>;

/// Coarse product classification for a session created as a subagent child.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionOrigin {
    Subagent,
}

/// Immutable validated storage metadata kept outside the conversation event log.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionHeader {
    pub version: u32,
    pub id: SessionId,
    pub created_at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_session: Option<SessionId>,
    pub is_seeded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin: Option<SessionOrigin>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delegation_depth: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub agent_preset: Option<String>,
    /// Unknown header fields retained by the TypeScript runtime snapshot.
    #[serde(default, flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl SessionHeader {
    /// Build a minimal current-format unseeded header.
    pub fn new(id: SessionId, created_at: u64) -> Self {
        Self {
            version: SESSION_FORMAT_VERSION,
            id,
            created_at,
            cwd: None,
            parent_session: None,
            is_seeded: false,
            origin: None,
            delegation_depth: None,
            agent_preset: None,
            extra: BTreeMap::new(),
        }
    }
}

/// Appendable event-type key. TypeScript represents this as the merge-extensible
/// `keyof SessionEventMap`; Rust keeps the open string vocabulary at this boundary.
pub type SessionEventType = String;

/// How a session event entered the ordered surface.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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

/// One immutable entry in the session log. Event payloads remain owner-typed JSON
/// at this package boundary, as they do behind TypeScript's discriminated union.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SessionEvent {
    #[serde(rename = "type")]
    pub event_type: SessionEventType,
    /// Monotonic sequence number within the session.
    pub seq: SessionSeq,
    /// Unix epoch milliseconds.
    pub time: i64,
    pub data: Value,
    /// Marks an event a reader may safely skip when it does not recognize `type`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ignorable: Option<bool>,
    /// Surface placement, present only on message-producing events.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface_op: Option<SurfaceOp>,
    /// Complete non-empty set of known earlier source-event seqs when present.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_event_seqs: Option<Vec<SessionSeq>>,
}

/// A message-producing event carrying its required surface operation. Rust
/// cannot encode the TypeScript conditional event narrowing in a type alias;
/// producers and replay validation enforce the narrower invariant.
pub type SurfaceEvent = SessionEvent;

/// Projection key declared by the TypeScript `SessionProjectionMap` merge for
/// persisted facts used to summarize a Session without activating it.
pub const SESSION_LIST_METADATA_PROJECTION_KEY: &str = "sessionListMetadata";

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

/// Persistence format status reported for a logical session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SessionFormatStatus {
    Current,
    MigrationRequired,
}

/// Lightweight identity and source availability for one logical session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRecord {
    /// Cloned session header selected from the live-preferred corpus.
    pub header: SessionHeader,
    /// Whether the id currently exists in `ctx.sessions`.
    pub live: bool,
    /// Whether the active persistence backend currently lists the id.
    pub persisted: bool,
    /// Current for live Sessions; otherwise the persistence format status when reported.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format_status: Option<SessionFormatStatus>,
}

/// One atomic live-preferred observation of a session's current model surface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSurfaceSnapshot {
    /// Cloned session header selected from the same corpus observation as `events`.
    pub session: SessionHeader,
    /// Exact number of fork-inherited events in the observed log.
    pub inherited_event_count: SessionLogOffset,
    /// Highest raw-log seq included in the observation, or `null` for an empty log.
    pub captured_through_seq: OptionalSessionSeq,
    /// Cloned current surface events in model-history order.
    pub events: Vec<SurfaceEvent>,
}

/// One validated detached observation of a logical session's complete raw log.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionLogSnapshot {
    /// Cloned session header selected from the same observation as `events`.
    pub session: SessionHeader,
    /// Exact number of fork-inherited events in the observed log.
    pub inherited_event_count: SessionLogOffset,
    /// Cloned contiguous raw events after interrupted-turn balancing and replay validation.
    pub events: Vec<SessionEvent>,
}

/// Lightweight metadata for one event within a logical session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventRecord {
    /// Session that owns the event.
    pub session_id: SessionId,
    /// Monotonic event seq within the session.
    pub seq: SessionSeq,
    /// Discriminant of the session event.
    #[serde(rename = "type")]
    pub event_type: SessionEventType,
    /// Event timestamp in Unix epoch milliseconds.
    pub time: i64,
    /// Event placement in the folded session surface.
    pub surface: SessionEventSurface,
}

/// Recursive descendant node in a session-lineage trace.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionLineageNode {
    /// Detached logical-corpus record for this descendant.
    pub session: SessionRecord,
    /// Direct children, each carrying its own recursive descendants.
    pub descendants: Vec<SessionLineageNode>,
}

/// Known ancestry and descendants for one logical session.
///
/// The enum discriminant is the TypeScript union's required boolean `complete`
/// property on the wire. Complete traces carry `root`; incomplete traces carry
/// `unresolvedParentId` instead.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionLineageTrace {
    Complete {
        target: SessionRecord,
        ancestors: Vec<SessionRecord>,
        descendants: Vec<SessionLineageNode>,
        root: SessionRecord,
    },
    Incomplete {
        target: SessionRecord,
        ancestors: Vec<SessionRecord>,
        descendants: Vec<SessionLineageNode>,
        unresolved_parent_id: SessionId,
    },
}

impl SessionLineageTrace {
    pub fn is_complete(&self) -> bool {
        matches!(self, Self::Complete { .. })
    }

    pub fn target(&self) -> &SessionRecord {
        match self {
            Self::Complete { target, .. } | Self::Incomplete { target, .. } => target,
        }
    }

    pub fn ancestors(&self) -> &[SessionRecord] {
        match self {
            Self::Complete { ancestors, .. } | Self::Incomplete { ancestors, .. } => ancestors,
        }
    }

    pub fn descendants(&self) -> &[SessionLineageNode] {
        match self {
            Self::Complete { descendants, .. } | Self::Incomplete { descendants, .. } => {
                descendants
            }
        }
    }
}

impl Serialize for SessionLineageTrace {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        use serde::ser::SerializeStruct as _;

        let mut state = serializer.serialize_struct("SessionLineageTrace", 5)?;
        state.serialize_field("target", self.target())?;
        state.serialize_field("ancestors", self.ancestors())?;
        state.serialize_field("descendants", self.descendants())?;
        state.serialize_field("complete", &self.is_complete())?;
        match self {
            Self::Complete { root, .. } => state.serialize_field("root", root)?,
            Self::Incomplete {
                unresolved_parent_id,
                ..
            } => state.serialize_field("unresolvedParentId", unresolved_parent_id)?,
        }
        state.end()
    }
}

impl<'de> Deserialize<'de> for SessionLineageTrace {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Wire {
            target: SessionRecord,
            ancestors: Vec<SessionRecord>,
            descendants: Vec<SessionLineageNode>,
            complete: bool,
            root: Option<SessionRecord>,
            unresolved_parent_id: Option<SessionId>,
        }

        let wire = Wire::deserialize(deserializer)?;
        match (wire.complete, wire.root, wire.unresolved_parent_id) {
            (true, Some(root), None) => Ok(Self::Complete {
                target: wire.target,
                ancestors: wire.ancestors,
                descendants: wire.descendants,
                root,
            }),
            (false, None, Some(unresolved_parent_id)) => Ok(Self::Incomplete {
                target: wire.target,
                ancestors: wire.ancestors,
                descendants: wire.descendants,
                unresolved_parent_id,
            }),
            (true, _, _) => Err(D::Error::custom(
                "complete session lineage trace requires root and forbids unresolvedParentId",
            )),
            (false, _, _) => Err(D::Error::custom(
                "incomplete session lineage trace requires unresolvedParentId and forbids root",
            )),
        }
    }
}

/// Request for direct surface replacements and relationships to cited source events around one event.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventTraceRequest {
    /// Session that owns the target event.
    pub session_id: SessionId,
    /// Target event seq.
    pub seq: SessionSeq,
}

/// Direct surface replacements and relationships to cited source events for one event.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventTrace {
    /// Lightweight target record.
    pub target: SessionEventRecord,
    /// Immediate positional replacement event, when the target was shadowed.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaced_by: Option<SessionSeq>,
    /// Positional replacers from the immediate replacement to the final replacement.
    pub replacement_chain: Vec<SessionSeq>,
    /// Surface nodes directly removed when the target itself performed a replacement.
    pub replaced_event_seqs: Vec<SessionSeq>,
    /// Earlier events cited directly as sources, in their recorded order.
    pub source_event_seqs: Vec<SessionSeq>,
    /// Later events that directly cite the target as a source, in log order.
    pub derived_event_seqs: Vec<SessionSeq>,
}

/// Event relationships bound to the same session-header observation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventTraceObservation {
    /// Cloned header selected with the event log used for the trace.
    pub session: SessionHeader,
    #[serde(flatten)]
    pub trace: SessionEventTrace,
}

/// Request for one event plus raw neighboring log context.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventReadRequest {
    /// Session that owns the target event.
    pub session_id: SessionId,
    /// Target event seq.
    pub seq: SessionSeq,
    /// Number of preceding raw events to include.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<f64>,
    /// Number of following raw events to include.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub after: Option<f64>,
}

/// Full target event and a bounded raw-log window.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventWindow {
    /// Cloned header for the live-preferred source read.
    pub session: SessionHeader,
    /// Exact number of fork-inherited events in the observed log.
    pub inherited_event_count: SessionLogOffset,
    /// Full cloned target event.
    pub target: SessionEvent,
    /// Full cloned events from `startSeq` through `endSeq`.
    pub events: Vec<SessionEvent>,
    /// First seq included in `events`.
    pub start_seq: SessionSeq,
    /// Last seq included in `events`.
    pub end_seq: SessionSeq,
}

/// Identifies one session-title provider registration.
pub type SessionTitleProviderId = String;

/// Exact auxiliary model route that produced a title.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionTitleModelIdentity {
    /// Registered LLM provider route.
    pub provider: String,
    /// Provider model id.
    pub model: String,
}

/// Durable ownership record for an accepted session title.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SessionTitleSource {
    Fallback,
    Provider {
        provider: SessionTitleProviderId,
        #[serde(skip_serializing_if = "Option::is_none")]
        model: Option<SessionTitleModelIdentity>,
    },
    User,
}

/// Latest title snapshot, absent when the observed log has no title.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTitleSnapshot {
    /// Normalized non-empty title text.
    pub title: String,
    /// Exact human `user/message` seqs used to derive this title.
    pub message_seqs: Vec<SessionSeq>,
    /// Whether the fallback, a registered provider, or the user supplied the title.
    pub source: SessionTitleSource,
    /// Seq of the latest `session/title` event.
    pub event_seq: SessionSeq,
    /// Timestamp of the latest `session/title` event.
    pub updated_at: i64,
}

/// Latest folded title bound to the same session-header observation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTitleObservation {
    /// Cloned header selected with the event log used for the title fold.
    pub session: SessionHeader,
    /// Latest title snapshot, absent when the observed log has no title.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<SessionTitleSnapshot>,
}

/// One ordered result from a batch title observation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum SessionTitleObservationResult {
    Fulfilled {
        /// Requested session id.
        #[serde(rename = "sessionId")]
        session_id: SessionId,
        /// Header and optional latest title from one logical source.
        value: SessionTitleObservation,
    },
    Rejected {
        /// Requested session id.
        #[serde(rename = "sessionId")]
        session_id: SessionId,
        /// Original failure from logical-source resolution or title folding.
        reason: Value,
    },
}

/// Inclusive numeric interval used by time and sequence filters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionResultRange {
    /// Inclusive lower bound.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<f64>,
    /// Inclusive upper bound.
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
/// Text is a literal, case-insensitive, whitespace-flexible semantic-text scan.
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

/// Event predicates a full-text provider can apply before relevance ranking.
/// This is the TypeScript `Exclude<SessionEventResultFilter, { kind: 'text' }>` union.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum SessionEventMetadataFilter {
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
}

impl From<SessionEventMetadataFilter> for SessionEventResultFilter {
    fn from(value: SessionEventMetadataFilter) -> Self {
        match value {
            SessionEventMetadataFilter::Seq { from, to } => Self::Seq { from, to },
            SessionEventMetadataFilter::Time { from, to } => Self::Time { from, to },
            SessionEventMetadataFilter::Type { values } => Self::Type { values },
            SessionEventMetadataFilter::Surface { values } => Self::Surface { values },
        }
    }
}

impl TryFrom<SessionEventResultFilter> for SessionEventMetadataFilter {
    type Error = SessionEventResultFilter;

    fn try_from(value: SessionEventResultFilter) -> Result<Self, Self::Error> {
        match value {
            SessionEventResultFilter::Seq { from, to } => Ok(Self::Seq { from, to }),
            SessionEventResultFilter::Time { from, to } => Ok(Self::Time { from, to }),
            SessionEventResultFilter::Type { values } => Ok(Self::Type { values }),
            SessionEventResultFilter::Surface { values } => Ok(Self::Surface { values }),
            text @ SessionEventResultFilter::Text { .. } => Err(text),
        }
    }
}

/// Searchable semantic document derived from one session event.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventSearchDocument {
    #[serde(flatten)]
    pub record: SessionEventRecord,
    /// First-party semantic text used by scan filters and full-text indexes.
    pub text: String,
}

/// One cursor-paginated result page.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSearchPage<T> {
    /// Results for this page in contract-defined order.
    pub items: Vec<T>,
    /// Opaque continuation cursor, absent on the final page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<SessionSearchCursor>,
}

/// Event-search results bound to the indexed target-session observation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventSearchPage {
    /// Cloned target header from the same indexed generation as `items`.
    pub session: SessionHeader,
    /// Results for this page in contract-defined order.
    pub items: Vec<SessionEventSearchHit>,
    /// Opaque continuation cursor, absent on the final page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<SessionSearchCursor>,
}

/// Rust equivalent of the TypeScript `AbortSignal` execution-context field.
pub type AbortSignal = CancellationToken;

/// Controls shared by cross-session and within-session search calls.
#[derive(Clone, Debug, Default)]
pub struct SessionSearchExecContext {
    /// Abort caller waiting and interrupt provider work where supported.
    pub signal: Option<AbortSignal>,
}

/// Cross-session full-text search request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSearchRequest {
    /// Full-text query interpreted as data, never executable FTS syntax.
    pub query: String,
    /// Logical-session predicates applied before event ranking.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_filters: Option<Vec<SessionResultFilter>>,
    /// Event predicates applied before event ranking.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event_filters: Option<Vec<SessionEventMetadataFilter>>,
    /// Maximum sessions in this page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    /// Opaque cursor returned for the identical normalized request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<SessionSearchCursor>,
}

/// Within-session full-text search request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventSearchRequest {
    /// Session whose live-preferred logical log is searched.
    pub session_id: SessionId,
    /// Full-text query interpreted as data, never executable FTS syntax.
    pub query: String,
    /// Event predicates applied before ranking.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filters: Option<Vec<SessionEventMetadataFilter>>,
    /// Maximum events in this page.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub limit: Option<f64>,
    /// Opaque cursor returned for the identical normalized request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cursor: Option<SessionSearchCursor>,
}

/// One event full-text search hit with a bounded plain-text excerpt.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionEventSearchHit {
    #[serde(flatten)]
    pub record: SessionEventRecord,
    /// Plain text excerpt selected around the match.
    pub snippet: String,
}

/// One grouped cross-session hit, ranked by its strongest matching event.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionSearchHit {
    #[serde(flatten)]
    pub record: SessionRecord,
    /// Strongest matching event for this session.
    pub best_match: SessionEventSearchHit,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json, to_value};

    fn seq(value: u64) -> SessionSeq {
        SessionSeq::try_from(value).unwrap()
    }

    fn header(id: &str) -> SessionHeader {
        SessionHeader::new(SessionId::from(id), 100)
    }

    fn record(id: &str) -> SessionRecord {
        SessionRecord {
            header: header(id),
            live: true,
            persisted: true,
            format_status: None,
        }
    }

    fn event_record() -> SessionEventRecord {
        SessionEventRecord {
            session_id: SessionId::from("s1"),
            seq: seq(3),
            event_type: "user/message".to_owned(),
            time: 1725000000100,
            surface: SessionEventSurface::Current,
        }
    }

    #[test]
    fn inherited_records_flatten_to_the_typescript_wire_shape() {
        let document = SessionEventSearchDocument {
            record: event_record(),
            text: "hello session".to_owned(),
        };
        let wire = json!({
            "sessionId": "s1",
            "seq": 3,
            "type": "user/message",
            "time": 1725000000100_i64,
            "surface": "current",
            "text": "hello session"
        });
        assert_eq!(to_value(&document).unwrap(), wire);
        let decoded: SessionEventSearchDocument = from_value(wire).unwrap();
        assert_eq!(decoded, document);
    }

    #[test]
    fn lineage_wire_uses_the_complete_boolean_union_discriminant() {
        let complete = SessionLineageTrace::Complete {
            target: record("child"),
            ancestors: vec![record("parent")],
            descendants: Vec::new(),
            root: record("parent"),
        };
        let wire = to_value(&complete).unwrap();
        assert_eq!(wire["complete"], json!(true));
        assert!(wire.get("root").is_some());
        assert!(wire.get("unresolvedParentId").is_none());
        assert_eq!(from_value::<SessionLineageTrace>(wire).unwrap(), complete);

        let incomplete = SessionLineageTrace::Incomplete {
            target: record("child"),
            ancestors: Vec::new(),
            descendants: Vec::new(),
            unresolved_parent_id: SessionId::from("missing"),
        };
        let wire = to_value(&incomplete).unwrap();
        assert_eq!(wire["complete"], json!(false));
        assert_eq!(wire["unresolvedParentId"], json!("missing"));
        assert!(wire.get("root").is_none());
        assert_eq!(from_value::<SessionLineageTrace>(wire).unwrap(), incomplete);
    }

    #[test]
    fn metadata_filters_exclude_text_but_keep_the_same_variant_encoding() {
        let filter = SessionEventMetadataFilter::Seq {
            from: Some(2.0),
            to: None,
        };
        assert_eq!(to_value(&filter).unwrap(), json!({"kind":"seq","from":2.0}));
        let widened = SessionEventResultFilter::from(filter.clone());
        assert_eq!(
            to_value(&widened).unwrap(),
            json!({"kind":"seq","from":2.0})
        );
        assert_eq!(
            SessionEventMetadataFilter::try_from(widened).unwrap(),
            filter
        );
        let text = SessionEventResultFilter::Text {
            text: "query".to_owned(),
        };
        assert!(SessionEventMetadataFilter::try_from(text).is_err());
    }

    #[test]
    fn optional_request_fields_are_absent_not_empty_or_null() {
        let request = SessionSearchRequest {
            query: "needle".to_owned(),
            session_filters: None,
            event_filters: None,
            limit: None,
            cursor: None,
        };
        assert_eq!(to_value(&request).unwrap(), json!({"query":"needle"}));

        let read = SessionEventReadRequest {
            session_id: SessionId::from("s1"),
            seq: seq(1),
            before: None,
            after: Some(2.0),
        };
        assert_eq!(
            to_value(&read).unwrap(),
            json!({"sessionId":"s1","seq":1,"after":2.0})
        );
    }

    #[test]
    fn abort_signal_clones_share_cancellation_state() {
        let signal = AbortSignal::default();
        let clone = signal.clone();
        assert!(!clone.is_cancelled());
        signal.cancel();
        assert!(clone.is_cancelled());
    }
}
