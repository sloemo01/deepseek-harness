//! Cross-lane facade types mirroring the session-title and LLM domain.
//!
//! These types mirror `packages/session/session-title/src/types.ts` (owned by
//! migration unit `u037c` of crate `dsh-session-session-title`) and the
//! provider-facing response contract of
//! `packages/session/session-title-llm/src/index.ts` (unit `u027c` of crate
//! `dsh-session-session-title-llm`). Both neighboring units are placeholders
//! at the time of writing, so this unit defines the narrow slice it consumes;
//! the integrator should replace these definitions with the real cross-crate
//! types once those units land. Shape and semantics follow the oracle.

use serde::{Deserialize, Serialize};

/// Exact auxiliary model route that produced a title.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionTitleModelIdentity {
    /// Registered LLM provider route.
    pub provider: String,
    /// Provider model id.
    pub model: String,
}

/// Durable ownership record for an accepted session title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionTitleSource {
    /// The built-in deterministic fallback produced the title.
    Fallback,
    /// A registered provider produced the title.
    Provider {
        /// Registered provider identity; this plugin registers
        /// `"session-title-all-prompts-llm"`.
        provider: String,
        /// Auxiliary model route, when generation used a model.
        model: Option<SessionTitleModelIdentity>,
    },
    /// Explicit user rename: pins the title — automatic generation stops.
    User,
}

impl SessionTitleSource {
    /// The oracle's `source.kind` discriminant.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Fallback => "fallback",
            Self::Provider { .. } => "provider",
            Self::User => "user",
        }
    }
}

/// Latest folded title plus the title event's durable envelope facts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionTitleSnapshot {
    /// Normalized non-empty title text.
    pub title: String,
    /// Exact human `user/message` seqs used to derive this title.
    pub message_seqs: Vec<u64>,
    /// Whether the built-in fallback, a registered provider, or the user supplied the title.
    pub source: SessionTitleSource,
    /// Seq of the latest `session/title` event.
    pub event_seq: u64,
    /// Timestamp of the latest `session/title` event.
    pub updated_at: u64,
}

/// One eligible human text message exposed to title providers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionTitleUserMessage {
    /// Source `user/message` event seq.
    pub seq: u64,
    /// Exact concatenated text-block content.
    pub text: String,
}

/// Immutable input supplied to one title-provider call, minus the live
/// `Session` handle (owned by the service lane — the executor facade receives
/// it opaquely through this struct's `session_id`).
#[derive(Clone, Debug)]
pub struct SessionTitleProviderRequest {
    /// Opaque id of the live session being titled.
    pub session_id: String,
    /// All eligible human messages through this generation revision.
    pub messages: Vec<SessionTitleUserMessage>,
    /// Exact current logged main-request route, when one has been recorded.
    pub route: Option<SessionTitleModelIdentity>,
    /// Latest accepted title captured at invocation.
    pub current_title: Option<SessionTitleSnapshot>,
}

/// One assembled content block of the auxiliary response. Only the variants
/// this provider interprets are modeled: text blocks carry text; every other
/// block type is represented structurally so the tool-call rejection in the
/// oracle can distinguish it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ContentBlock {
    /// One streamed text block.
    Text {
        /// Exact text content of the block.
        text: String,
    },
    /// A tool-call block; rejected by this provider.
    ToolCall,
    /// Any other block type, accepted neutrally like the oracle does.
    Other,
}

/// Terminal finish kinds forwarded to a provider for its own interpretation.
/// Mirrors `SessionTitleLlmFinish` in the oracle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionTitleLlmFinish {
    /// Natural stop.
    Stop,
    /// Terminal tool-call outcome.
    ToolCalls,
    /// Output-token cap reached.
    MaxTokens,
}

impl SessionTitleLlmFinish {
    /// The oracle's `finish.kind` discriminant.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Stop => "stop",
            Self::ToolCalls => "tool-calls",
            Self::MaxTokens => "max-tokens",
        }
    }
}

/// Assembled auxiliary model response for one provider to interpret.
/// Mirrors `SessionTitleLlmResponse` in the oracle.
#[derive(Clone, Debug)]
pub struct SessionTitleLlmResponse {
    /// Assembled content blocks in stream order.
    pub blocks: Vec<ContentBlock>,
    /// Terminal finish reason forwarded without title-output interpretation.
    pub finish: SessionTitleLlmFinish,
    /// Exact auxiliary model route that produced the response.
    pub model: SessionTitleModelIdentity,
}

/// Provider-prepared model input forwarded to the executor.
/// Mirrors `SessionTitleLlmPreparedRequest` in the oracle except the
/// reasoning-effort selector, which is fixed to the oracle's
/// `selectReasoningEffort` (the route's least supported effort) inside this
/// provider and therefore does not need to be carried.
#[derive(Clone, Debug)]
pub struct SessionTitleLlmPreparedRequest {
    /// Exact system prompt supplied by the provider.
    pub system: String,
    /// Exact user message text supplied by the provider, including any framing.
    pub input: String,
    /// Exact human `user/message` seqs represented by `input`, in log order.
    pub message_seqs: Vec<u64>,
}
