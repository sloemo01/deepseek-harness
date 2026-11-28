//! Browser-safe Session Controller wire vocabulary.
//!
//! These types preserve the TypeScript Remote contract. Payloads owned by the
//! Session and LLM domains remain JSON values here so merge-extensible events
//! and content blocks round-trip byte-for-byte rather than being re-typed by
//! this controller.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;
use std::collections::BTreeMap;

/// Maximum number of sessions returned by one search.
pub const SESSION_SEARCH_RESULT_LIMIT: usize = 20;
/// Maximum search snippet length in Unicode code points.
pub const SESSION_SEARCH_SNIPPET_MAX_CODE_POINTS: usize = 240;
/// Message budget applied when a history request omits `maxMessages`.
pub const DEFAULT_MAX_MESSAGES: usize = 50;

pub type SessionId = String;
pub type MessageId = String;
pub type SessionRequestId = String;
pub type LlmAttemptId = String;
pub type WorkspaceId = String;
pub type JsonMap = BTreeMap<String, Value>;

/// Browser-submitted prompt content.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", tag = "type", rename_all = "camelCase")]
pub enum PromptContentPart {
    Text {
        text: String,
    },
    Image {
        #[serde(rename = "mediaType")]
        media_type: String,
        data: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    File {
        #[serde(rename = "receiptId")]
        receipt_id: String,
    },
}

/// Complete model selection for one Session.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct ModelSelection {
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
}

/// One adapter-owned reasoning effort for an exact model route.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde")]
pub struct ModelReasoningEffort {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Selectable reasoning metadata for one exact model route.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct ModelReasoning {
    pub efforts: Vec<ModelReasoningEffort>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_effort: Option<String>,
}

/// One model displayed inside its provider group.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde")]
pub struct ModelCatalogModel {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<ModelReasoning>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<Value>,
}

/// One provider and its successfully loaded model catalog.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde")]
pub struct ModelProviderGroup {
    pub id: String,
    pub name: String,
    pub models: Vec<ModelCatalogModel>,
}

/// One provider whose model catalog lookup failed.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde")]
pub struct ModelCatalogFailure {
    pub id: String,
    pub name: String,
    pub message: String,
}

/// Host-generation model catalog and the default used by unconfigured Sessions.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct ModelCatalog {
    pub default: ModelSelection,
    pub routable_providers: Vec<String>,
    pub groups: Vec<ModelProviderGroup>,
    pub failures: Vec<ModelCatalogFailure>,
}

/// One client-requested mutation of a still-pending queue item.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", tag = "kind", rename_all = "camelCase")]
pub enum QueueAction {
    Edit { content: Vec<PromptContentPart> },
    Remove,
    Steer,
}

/// Summary wire values a Session-list row carries.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionProjectionHints {
    pub kind: ProjectionHintKind,
    pub as_of_seq: i64,
    pub values: JsonMap,
}

/// Which sequence space a projection hint watermark belongs to.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub enum ProjectionHintKind {
    Cached,
    Sequenced,
}

/// Complete projection values at an exact Session event cursor.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionProjectionBaseline {
    pub as_of_seq: i64,
    pub values: JsonMap,
}

/// One Session list entry.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionSummary {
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

/// Persistence format state visible in a cold list row.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SessionFormatStatus {
    Current,
    MigrationRequired,
}

/// Session origin marker; absence means an ordinary session.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SessionOrigin {
    Subagent,
}

/// One session-content search result.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionSearchItem {
    pub session_id: SessionId,
    pub snippet: String,
}

/// Session search response value.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionSearchValue {
    pub items: Vec<SessionSearchItem>,
    pub has_more: bool,
}

/// Session list request.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionListRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

/// Session list response value.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionListValue {
    pub items: Vec<SessionSummary>,
}

/// Session search request.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionSearchRequest {
    pub query: String,
}

/// Session-addressed request for the human-invocable skill catalog.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SkillListRequest {
    pub session_id: SessionId,
}

/// One skill available to the Session's human-facing composer.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SkillEntry {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub name: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when_to_use: Option<String>,
    pub model_invocable: bool,
}

/// Human-invocable skills visible through one Session's composition.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SkillListValue {
    pub skills: Vec<SkillEntry>,
}

/// Request for a Session for a new conversation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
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

/// Session creation response value.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionCreateValue {
    pub session_id: SessionId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_preset: Option<String>,
}

/// Session model-selection request.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionSelectModelRequest {
    pub session_id: SessionId,
    pub provider: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
}

/// Accepted model selection after Host resolution.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde")]
pub struct SessionSelectModelValue {
    pub selected: ModelSelection,
}

/// Session rename request.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionRenameRequest {
    pub session_id: SessionId,
    pub title: String,
}

/// Normalized title and durable event position that committed it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde")]
pub struct SessionRenameValue {
    pub title: String,
    pub seq: i64,
}

/// Session fork request.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionForkRequest {
    pub session_id: SessionId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_seq: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_migration: Option<bool>,
}

/// Identity of a newly forked Session.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionForkValue {
    pub session_id: SessionId,
}

/// Session prompt request.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionPromptRequest {
    pub request_id: SessionRequestId,
    pub session_id: SessionId,
    pub mode: PromptMode,
    pub content: Vec<PromptContentPart>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_time_zone: Option<String>,
}

/// Prompt delivery mode.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub enum PromptMode {
    Queue,
    Steer,
}

/// Receipt after one prompt enters the target Agent inbox.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde")]
pub struct SessionPromptValue {
    pub accepted: bool,
}

/// Durable image read request. `sessionId` is a gateway permission scope;
/// the attachment itself is the complete opaque image reference.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionAttachmentRequest {
    pub session_id: SessionId,
    pub attachment: Value,
}

/// Durable image read request/response values.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionAttachmentValue {
    pub attachment: Value,
    pub data: String,
}

/// Pending queue mutation request.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionUpdateQueueRequest {
    pub session_id: SessionId,
    pub item_id: MessageId,
    pub action: QueueAction,
}

/// Receipt after one pending queue mutation commits.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde")]
pub struct SessionUpdateQueueValue {
    pub accepted: bool,
}

/// Active-turn cancellation request.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionCancelRequest {
    pub session_id: SessionId,
}

/// Receipt after cancellation is admitted to the live Agent.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde")]
pub struct SessionCancelValue {
    pub accepted: bool,
}

/// Request to open one Session-resolved path on the Host desktop.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionOpenWorkspacePathRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application: Option<String>,
    pub path: String,
}

/// Confirmation that the Host handed a workspace path to its native opener.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde")]
pub struct SessionOpenWorkspacePathValue {
    pub opened: bool,
}

/// One non-activating Session projection read.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionProjectionsRequest {
    pub session_id: SessionId,
}

/// Exact projections, sequence-free migration cache hints, or absence.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", untagged)]
pub enum SessionProjectionsValue {
    Sequenced {
        kind: String,
        #[serde(rename = "asOfSeq")]
        as_of_seq: i64,
        values: JsonMap,
    },
    MigrationRequired {
        kind: String,
        values: JsonMap,
    },
    Null,
}

/// Durable identity selecting an ordinary Session or one direct subagent child.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", tag = "kind", rename_all = "camelCase")]
pub enum SessionAddress {
    Session {
        #[serde(rename = "sessionId")]
        session_id: SessionId,
    },
    Subagent {
        #[serde(rename = "parentSessionId")]
        parent_session_id: SessionId,
        #[serde(rename = "childSessionId")]
        child_session_id: SessionId,
        mode: SubagentMode,
    },
}

/// Subagent address mode.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SubagentMode {
    OneShot,
    Continuable,
    Unknown,
}

impl SessionAddress {
    /// Session whose log this address reads.
    pub fn session_id(&self) -> &SessionId {
        match self {
            Self::Session { session_id } => session_id,
            Self::Subagent {
                child_session_id, ..
            } => child_session_id,
        }
    }
}

/// Current logical Session metadata carried on the browser wire.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionWireHeader {
    pub version: i64,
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
    pub delegation_depth: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent_preset: Option<String>,
}

/// Exact Session event envelope accepted by the Client journal adapter.
///
/// `surfaceOp` and `sourceEventSeqs` intentionally remain JSON: surface data is
/// owned by the Session core and unknown ignorable events preserve it opaquely.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(
    crate = "::dsh_prelude::serde",
    rename_all = "camelCase",
    deny_unknown_fields
)]
pub struct SessionWireEvent {
    #[serde(rename = "type")]
    pub event_type: String,
    pub seq: i64,
    pub time: i64,
    pub data: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignorable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_event_seqs: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_op: Option<Value>,
}

impl SessionWireEvent {
    /// Whether this is an append-origin surface event.
    pub fn is_append_surface_event(&self) -> bool {
        matches!(
            self.event_type.as_str(),
            "system/message"
                | "developer/message"
                | "user/message"
                | "assistant/message"
                | "tool/result"
        ) && self.surface_op.as_ref().and_then(Value::as_str) == Some("append")
    }

    /// Earlier surface sources, when encoded as a sequence array.
    pub fn source_seqs(&self) -> Vec<i64> {
        self.source_event_seqs
            .as_ref()
            .and_then(Value::as_array)
            .map(|items| items.iter().filter_map(Value::as_i64).collect())
            .unwrap_or_default()
    }
}

/// One raw Session event in the Remote journal.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde")]
pub struct SessionEventEntry {
    #[serde(rename = "type")]
    pub entry_type: String,
    pub event: SessionWireEvent,
}

impl SessionEventEntry {
    pub fn event(event: SessionWireEvent) -> Self {
        Self {
            entry_type: "event".to_owned(),
            event,
        }
    }
}

/// One history-page record with compact Assistant streams embedded inside events.
pub type SessionHistoryRecord = SessionEventEntry;

/// Optional turn-boundary stop rule.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionTurnWindow {
    pub min_messages: usize,
    pub min_turns: usize,
}

/// One message-aligned backwards-history request.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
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

/// One live event request for a durable Session address.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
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

/// Complete opening window followed by ordered durable events and opted-in assistant frames.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", tag = "type", rename_all = "camelCase")]
pub enum SessionFollowFrame {
    Snapshot {
        header: SessionWireHeader,
        cursor: i64,
        records: Vec<SessionHistoryRecord>,
        #[serde(rename = "hasMore")]
        has_more: bool,
        projections: SessionProjectionBaseline,
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            rename = "assistantStream"
        )]
        assistant_stream: Option<SessionAssistantStreamBaseline>,
    },
    Event {
        event: SessionWireEvent,
    },
    AssistantStream {
        frame: SessionAssistantStreamFrame,
    },
}

/// Address for a passive event subscription.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionObserveEventRequest {
    pub address: SessionAddress,
}

/// Subscription readiness followed by durable events.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", tag = "type", rename_all = "camelCase")]
pub enum SessionEventFrame {
    Ready,
    Event { event: SessionWireEvent },
}

/// Subscription readiness followed by projection changes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", tag = "type", rename_all = "camelCase")]
pub enum SessionProjectionFrame {
    Ready,
    Projection {
        seq: i64,
        changes: Vec<ProjectionChange>,
    },
}

/// One contiguous backwards page of a Session log.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionPage {
    pub records: Vec<SessionHistoryRecord>,
    pub has_more: bool,
}

/// A `session.events` page with its inclusive cut.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde")]
pub struct SessionEventsPage {
    pub cursor: i64,
    pub records: Vec<SessionHistoryRecord>,
    #[serde(rename = "hasMore")]
    pub has_more: bool,
}

/// One active assistant attempt in a reconnect opening snapshot.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionAssistantStreamAttempt {
    pub attempt_id: LlmAttemptId,
    pub started_after_seq: i64,
    pub turn: i64,
    pub step: i64,
    pub next_index: usize,
    pub stream: Vec<Value>,
}

/// Complete process-local assistant state at one follow opening.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionAssistantStreamBaseline {
    pub revision: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_attempt: Option<SessionAssistantStreamAttempt>,
}

/// Browser wire form of one process-local assistant frame.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", tag = "type", rename_all = "camelCase")]
pub enum SessionAssistantStreamFrame {
    Start {
        #[serde(rename = "attemptId")]
        attempt_id: LlmAttemptId,
        revision: u64,
        #[serde(rename = "startedAfterSeq")]
        started_after_seq: i64,
        turn: i64,
        step: i64,
    },
    Chunk {
        #[serde(rename = "attemptId")]
        attempt_id: LlmAttemptId,
        revision: u64,
        index: usize,
        time: i64,
        chunk: Value,
    },
    End {
        #[serde(rename = "attemptId")]
        attempt_id: LlmAttemptId,
        revision: u64,
        index: usize,
        outcome: SessionAssistantStreamOutcome,
    },
}

/// Terminal outcome of one assistant stream attempt.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", tag = "kind", rename_all = "camelCase")]
pub enum SessionAssistantStreamOutcome {
    Committed {
        #[serde(rename = "eventType")]
        event_type: String,
        seq: i64,
    },
    Abandoned,
}

/// Projection changes caused by one committed event.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde")]
pub struct SessionProjectionUpdate {
    #[serde(rename = "sessionId")]
    pub session_id: SessionId,
    pub seq: i64,
    pub changes: Vec<ProjectionChange>,
}

/// One changed projection key/value pair.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde")]
pub struct ProjectionChange {
    pub key: String,
    pub val: Value,
}

/// Host-wide live state stream frame.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", tag = "type", rename_all = "camelCase")]
pub enum SessionControlFrame {
    Baseline {
        value: SessionControlBaseline,
    },
    Projection {
        #[serde(rename = "sessionId")]
        session_id: SessionId,
        seq: i64,
        changes: Vec<ProjectionChange>,
    },
}

/// Complete live control baseline emitted once per control stream generation.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde")]
pub struct SessionControlBaseline {
    pub projections: BTreeMap<SessionId, SessionProjectionBaseline>,
}

/// One pending live-Agent inbox item, preserving placement and content order.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde")]
pub struct SessionQueuedItem {
    pub id: MessageId,
    pub placement: QueuePlacement,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rpc_id: Option<SessionRequestId>,
    pub content: Vec<Value>,
}

/// Queue placement of one pending input.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub enum QueuePlacement {
    Queued,
    Steering,
    Context,
}

/// State-owned classification of pending forwarded Remote events.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub enum SessionPendingInput {
    Approval,
    Question,
    Other,
}

/// Passive Session state; a missing live Agent has no readable queue.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionState {
    pub cursor: i64,
    pub active: bool,
    pub running: bool,
    pub queue: Option<Vec<SessionQueuedItem>>,
    pub pending_input: Vec<SessionPendingInput>,
}

/// Session identity for a passive state read or subscription.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionStateRequest {
    pub session_id: SessionId,
}

/// Wait bounds and assistant output window.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionWaitRequest {
    pub session_id: SessionId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_seq: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_messages: Option<usize>,
}

/// Assistant messages after `afterSeq` through the stopping state's cursor.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde")]
pub struct SessionWaitOutput {
    pub records: Vec<SessionHistoryRecord>,
    pub truncated: bool,
}

/// A stopping condition, the last complete passive state and bounded output.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(crate = "::dsh_prelude::serde")]
pub struct SessionWaitValue {
    pub reason: SessionWaitReason,
    pub state: SessionState,
    pub output: SessionWaitOutput,
}

/// Reason a Session wait completed.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "::dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SessionWaitReason {
    Idle,
    InputRequired,
    Timeout,
}
