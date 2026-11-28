//! Pure types of the title domain, including the durable `session/title`
//! event payload shapes this package owns through `SessionEventMap`
//! declaration merging.
//!
//! Rust port of `packages/session/session-title/src/types.ts`. Persistence
//! field names stay in the TypeScript camelCase form: these values cross the
//! session-log wire format.

use dsh_prelude::serde::{Deserialize, Serialize};

/// Session sequence number; branded in TypeScript, a validated nonnegative
/// safe integer here.
pub type SessionSeq = u64;

/// Optional session sequence number (`null` before any).
pub type OptionalSessionSeq = Option<SessionSeq>;

/// Identifies one session-title provider registration.
pub type SessionTitleProviderId = String;

/// Brand a raw provider id, mirroring the TypeScript `SessionTitleProviderId`
/// constructor. Empty ids are rejected by registration validation.
pub fn session_title_provider_id(id: &str) -> SessionTitleProviderId {
    id.to_string()
}

/// Exact auxiliary model route that produced a title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionTitleModelIdentity {
    /// Registered LLM provider route.
    pub provider: String,
    /// Provider model id.
    pub model: String,
}

/// Durable ownership record for an accepted session title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SessionTitleSource {
    /// The built-in deterministic fallback supplied the title.
    Fallback,
    /// A registered provider supplied the title.
    Provider {
        provider: SessionTitleProviderId,
        #[serde(skip_serializing_if = "Option::is_none")]
        model: Option<SessionTitleModelIdentity>,
    },
    /// Explicit user rename: pins the title — automatic generation stops
    /// scheduling.
    User,
}

/// Payload of the log-only `session/title` event.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTitleEventData {
    /// Normalized non-empty title text.
    pub title: String,
    /// Exact human `user/message` seqs used to derive this title; empty for
    /// an explicit user rename.
    #[serde(rename = "messageSeqs")]
    pub message_seqs: Vec<SessionSeq>,
    /// Whether the built-in fallback, a registered provider, or the user
    /// supplied the title.
    pub source: SessionTitleSource,
}

/// Latest folded title plus the title event's durable envelope facts.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionTitleSnapshot {
    pub title: String,
    pub message_seqs: Vec<SessionSeq>,
    pub source: SessionTitleSource,
    /// Seq of the latest `session/title` event.
    pub event_seq: SessionSeq,
    /// Timestamp of the latest `session/title` event (milliseconds).
    pub updated_at: f64,
}

/// Host title projection value.
pub type TitleProjection = SessionTitleSnapshot;

/// One eligible human text message exposed to title providers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionTitleUserMessage {
    /// Source `user/message` event seq.
    pub seq: SessionSeq,
    /// Exact concatenated text-block content.
    pub text: String,
}

/// Eligible title input stored as a bounded aggregate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TitleInputState {
    /// The oldest eligible message, or null before any.
    pub first: Option<SessionTitleUserMessage>,
    /// Total eligible messages folded so far.
    pub count: u64,
    /// Seq of the newest eligible message, or null before any.
    pub last_seq: OptionalSessionSeq,
}

pub const EMPTY_TITLE_INPUT: TitleInputState = TitleInputState {
    first: None,
    count: 0,
    last_seq: None,
};
