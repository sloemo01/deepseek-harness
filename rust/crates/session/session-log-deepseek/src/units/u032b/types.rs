//! Wire types for lossless incremental DeepSeek session-log upload, plus the
//! narrow cross-lane session facade this unit consumes.
//!
//! Cross-lane facade note: `dsh-core-session` is still a migration placeholder
//! in this workspace, so the `Session` surface this unit needs (header,
//! event access, append) is defined here as the narrow `SessionLogSource`
//! trait exactly matching the reads and writes the TypeScript oracle performs
//! on a live `Session`. When the core session port lands, its `Session`
//! should implement this trait (or an adapter should), and this facade can be
//! retired. The same applies to `SessionResolver`, which narrows the
//! `ctx.sessions.get(id)` lookup the oracle performs per request.

use serde_json::Value;

use super::wire::JsObject;

/// `session-log-deepseek/delivery-accepted`: records that the configured
/// endpoint accepted one delivery through `throughSeq`.
pub const DELIVERY_ACCEPTED_EVENT_TYPE: &str = "session-log-deepseek/delivery-accepted";

/// The sole surface event types: only these may carry `surfaceOp`, and all but
/// `assistant/message` may cite earlier sources through `sourceEventSeqs`.
pub const SURFACE_EVENT_TYPES_WITH_SOURCES: [&str; 4] = [
    "developer/message",
    "system/message",
    "user/message",
    "tool/result",
];

pub const ASSISTANT_MESSAGE_EVENT_TYPE: &str = "assistant/message";

/// Every `SessionEventMap` member declared in the oracle repository — the event
/// vocabulary the TypeScript build understands, mirrored verbatim from
/// `packages/core/session/src/known-event-types.ts` (generated there). Events
/// outside this set are opaque when ignorable.
pub const KNOWN_SESSION_EVENT_TYPES: [&str; 65] = [
    "action-cards/decision",
    "agent-preset/selected",
    "agent/inbox/spliced",
    "approval/asked",
    "approval/decided",
    "approval/policy",
    "assistant/attempt",
    "assistant/message",
    "command/done",
    "command/run",
    "compaction/end",
    "compaction/prune",
    "compaction/start",
    "compaction/summary",
    "deliverables/presented",
    "developer/message",
    "feedback/message-delete",
    "feedback/message-put",
    "feedback/record",
    "goal/change",
    "hook/invoked",
    "hook/result",
    "image/offload",
    "job/registered",
    "job/settled",
    "llm/retry",
    "llm/retry-started",
    "model/selection",
    "permission/preset",
    "plan/mode",
    "request/context",
    "request/header",
    "sandbox/mode",
    "schedule/change",
    "session-log-deepseek/delivery-accepted",
    "session/end-seed",
    "session/title",
    "session/title-llm-request",
    "step/end",
    "step/start",
    "subagent/catalog",
    "subagent/descriptor",
    "subagent/model-selection-policy",
    "system/message",
    "team/member",
    "team/message/delivered",
    "team/message/queued",
    "team/mode",
    "team/task",
    "todo/write",
    "tool-workflow/agent-end",
    "tool-workflow/agent-start",
    "tool-workflow/run-end",
    "tool-workflow/run-start",
    "tool/call",
    "tool/ptc-dispatch",
    "tool/ptc-dispatch-start",
    "tool/result",
    "turn/end",
    "turn/start",
    "user/message",
    "web/deepseek-search-llm-request",
    "working-directory/change",
    "workspace-root/change",
    "workspace/changes",
];

pub fn is_known_session_event_type(event_type: &str) -> bool {
    KNOWN_SESSION_EVENT_TYPES.contains(&event_type)
}

/// How a session event entered the ordered surface, as read from the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceOp {
    /// Added to the tail — the normal path for user/assistant/tool messages.
    Append,
    /// Replaces surface nodes from `start_seq` (inclusive) through `end_seq`
    /// (inclusive) with this node.
    Replace { start_seq: i64, end_seq: i64 },
}

/// One immutable session-log entry as this unit reads it. Narrow mirror of the
/// oracle's `SessionEvent` envelope: typed surface metadata is populated for
/// the five surface event types, while the raw members are retained verbatim
/// so unknown ignorable records upload their opaque metadata untouched.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionEventView {
    pub event_type: String,
    /// Monotonic sequence number within the session.
    pub seq: i64,
    /// Unix epoch milliseconds.
    pub time: f64,
    pub data: Value,
    /// Marks an event a reader may safely skip when it does not recognize the type.
    pub ignorable: bool,
    /// Typed surface placement; required on surface events, absent otherwise.
    pub surface_op: Option<SurfaceOp>,
    /// Typed numeric source-event citations on non-assistant surface events.
    pub source_event_seqs: Option<Vec<i64>>,
    /// Raw `surfaceOp` member exactly as stored, for opaque passthrough.
    /// `Some(Value::Null)` is a present JSON null, distinct from an absent member.
    pub raw_surface_op: Option<Value>,
    /// Raw `sourceEventSeqs` member exactly as stored, for opaque passthrough.
    pub raw_source_event_seqs: Option<Value>,
}

impl SessionEventView {
    /// Convenience constructor for a plain log-only event.
    pub fn log_only(event_type: &str, seq: i64, time: f64, data: Value) -> Self {
        Self {
            event_type: event_type.to_owned(),
            seq,
            time,
            data,
            ignorable: false,
            surface_op: None,
            source_event_seqs: None,
            raw_surface_op: None,
            raw_source_event_seqs: None,
        }
    }
}

/// Immutable validated storage metadata, narrow mirror of the oracle's `SessionHeader`.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionHeaderView {
    /// Current logical Session format generation.
    pub version: i64,
    pub id: String,
    /// Non-negative Unix epoch milliseconds when the session was created.
    pub created_at: f64,
    pub cwd: Option<String>,
    pub parent_session: Option<String>,
    /// Whether this Session contains a fork-inherited event prefix.
    pub is_seeded: bool,
    pub origin: Option<String>,
    pub delegation_depth: Option<i64>,
    pub agent_preset: Option<String>,
}

/// Narrow cross-lane facade for the live `Session` reads and writes the oracle
/// performs. See the module documentation for the integration contract.
///
/// The log is append-only: `len()` never shrinks and `event_at` results for
/// existing positions never change, which is what makes the acceptance fold's
/// incremental scan cache sound.
pub trait SessionLogSource: Send + Sync {
    /// The session's id (mirrors the header id).
    fn id(&self) -> &str;
    fn header(&self) -> SessionHeaderView;
    /// Exact inherited prefix length; meaningful only when the header is seeded.
    fn inherited_event_count(&self) -> u64;
    /// Session length (`session.seq`): the count of events in the canonical log.
    fn len(&self) -> u64;
    /// Read the event at one existing position, or `None` when the position is
    /// missing below the current length (a corrupted log the fold rejects).
    fn event_at(&self, index: u64) -> Option<SessionEventView>;
    /// Contiguous events from `from` through the current tail.
    fn snapshot_events(&self, from: u64) -> Vec<SessionEventView>;
    /// Append one `session-log-deepseek/delivery-accepted` event with the given
    /// already-encoded payload. The append is the acceptance commit point.
    fn append_event(&self, event_type: &str, data: Value);
}

/// Narrow cross-lane facade for the `ctx.sessions` lookup the oracle performs:
/// resolve a live session by id, returning `None` for direct or stale requests.
pub trait SessionResolver: Send + Sync {
    fn resolve(&self, session_id: &str) -> Option<std::sync::Arc<dyn SessionLogSource>>;
}

/// Request identity inspected before preparing a Session-log contribution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionLogUploadRequest {
    /// Live Session whose canonical log would be contributed.
    pub session_id: String,
    /// Auxiliary request classification; absent for ordinary conversation requests.
    pub purpose: Option<String>,
}

/// Session header fields serialized as raw JSON primitives on the external request wire.
#[derive(Clone, Debug, PartialEq)]
pub struct DeepSeekSessionLogWireHeader {
    pub version: i64,
    pub id: String,
    pub created_at: f64,
    pub cwd: Option<String>,
    pub parent_session: Option<String>,
    /// Exact inherited prefix length; absent for an unseeded Session.
    pub seed_length: Option<u64>,
    pub origin: Option<String>,
    pub delegation_depth: Option<i64>,
    pub agent_preset: Option<String>,
}

impl DeepSeekSessionLogWireHeader {
    /// Encode in the oracle's exact member order:
    /// version, id, createdAt, cwd?, parentSession?, seedLength?, origin?,
    /// delegationDepth?, agentPreset?.
    pub fn to_wire_object(&self) -> JsObject {
        let mut object = JsObject::new();
        object.push_number("version", self.version as f64);
        object.push_string("id", &self.id);
        object.push_number("createdAt", self.created_at);
        if let Some(cwd) = &self.cwd {
            object.push_string("cwd", cwd);
        }
        if let Some(parent) = &self.parent_session {
            object.push_string("parentSession", parent);
        }
        if let Some(seed_length) = self.seed_length {
            object.push_number("seedLength", seed_length as f64);
        }
        if let Some(origin) = &self.origin {
            object.push_string("origin", origin);
        }
        if let Some(depth) = self.delegation_depth {
            object.push_number("delegationDepth", depth as f64);
        }
        if let Some(preset) = &self.agent_preset {
            object.push_string("agentPreset", preset);
        }
        object
    }
}

/// One canonical event translated to raw JSON primitives for upload. Because
/// the oracle union spans typed surface members and fully opaque passthrough
/// members, the encoded form is the wire object itself; construction goes
/// through `wire_event`, which owns the exact conditional-member behavior.
#[derive(Clone, Debug, PartialEq)]
pub struct DeepSeekSessionLogWireEvent {
    pub object: JsObject,
}

impl DeepSeekSessionLogWireEvent {
    /// Highest sequence this event occupies (its own `seq`).
    pub fn seq(&self) -> i64 {
        match self.object.get("seq").and_then(Value::as_i64) {
            Some(seq) => seq,
            None => unreachable!("wire events always carry an integer seq"),
        }
    }
}

/// Versioned incremental session-log field carried by an official DeepSeek request.
#[derive(Clone, Debug, PartialEq)]
pub struct DeepSeekSessionLogExtension {
    /// Session format generation represented by this suffix.
    pub session_format_version: i64,
    pub session: DeepSeekSessionLogWireHeader,
    /// Highest sequence durably recorded as accepted before this request, or `-1`.
    pub after_seq: i64,
    /// Highest sequence represented by `events`.
    pub through_seq: i64,
    /// Complete canonical event envelopes from `afterSeq + 1` through `throughSeq`.
    pub events: Vec<DeepSeekSessionLogWireEvent>,
}

impl DeepSeekSessionLogExtension {
    /// Encode in the oracle's exact member order: version, sessionFormatVersion,
    /// session, afterSeq, throughSeq, events.
    pub fn to_wire_object(&self) -> JsObject {
        Self::encode(
            self.session_format_version,
            &self.session,
            self.after_seq,
            self.through_seq,
            &self.events,
        )
    }

    /// Shared encoder so the byte-budget probe can serialize the empty-events
    /// envelope with a `throughSeq` of `0` exactly as the oracle does.
    pub(crate) fn encode(
        session_format_version: i64,
        session: &DeepSeekSessionLogWireHeader,
        after_seq: i64,
        through_seq: i64,
        events: &[DeepSeekSessionLogWireEvent],
    ) -> JsObject {
        let mut object = JsObject::new();
        object.push_number("version", 1.0);
        object.push_number("sessionFormatVersion", session_format_version as f64);
        object.push_object("session", session.to_wire_object());
        object.push_number("afterSeq", after_seq as f64);
        object.push_number("throughSeq", through_seq as f64);
        let mut list = Vec::with_capacity(events.len());
        for event in events {
            list.push(Value::Object(event.object.inner().clone()));
        }
        object.push_value("events", Value::Array(list));
        object
    }
}
