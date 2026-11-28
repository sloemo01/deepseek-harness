//! Narrow executable facades for capability seams owned by other migration lanes.
//!
//! The TypeScript package is a Cordis service whose Agent, Session projection,
//! scope-filtered waterfall, and inbox are supplied by separate packages. Those
//! owners are still independent migration units. These facades deliberately keep
//! the decision points executable here without pretending to be those packages:
//! native integrations must bridge the real owners to these traits/stores.

use dsh_core::events::EventEnvelope;
use dsh_core::ids::{AgentId, SessionId, ToolCallId};
use serde_json::Value;
use std::collections::HashMap;
use std::pin::Pin;
use std::sync::{Arc, RwLock};

use crate::units::u006c::error::ProviderFailure;
use crate::units::u006c::projection::{
    UserQuestionProjectionDefinition, UserQuestionProjectionState,
};
use crate::units::u006c::signal::AbortSignal;
use crate::units::u006c::types::{
    AskUserQuestionAnswer, AskUserQuestionItem, AskUserQuestionWait, UserMessage,
};

/// Exact live-agent operations the user-questions service may use.
///
/// The real implementation is owned by the Agent migration lane. Implementations
/// must expose the two durable inbox slices together (`nextTurn` and `nextStep`)
/// through `inbox_contains_user_question_reply`, and `steer` must have the same
/// enqueue semantics as `Agent.steer` in TypeScript.
pub trait AgentRuntime: Send + Sync {
    /// Stable live Agent identity.
    fn id(&self) -> AgentId;
    /// Owning Session identity.
    fn session_id(&self) -> SessionId;
    /// Whether the Session header declares `origin: "subagent"`.
    fn is_subagent_origin(&self) -> bool;
    /// Whether either durable inbox slice already carries this call's user-question reply.
    fn inbox_contains_user_question_reply(&self, call_id: &ToolCallId) -> bool;
    /// Steer a user message into the running turn. Failure must occur before admission.
    fn steer(&self, message: UserMessage) -> Result<(), crate::units::u006c::error::ErrorFacts>;
}

/// Native object-identity registry facade for live agents.
///
/// TypeScript compares object identity (`agents.get(id) === agent`). Rust uses
/// `Arc` allocation identity for the same guarantee: an independently constructed
/// object with the same id is stale and must fail `CALLER_NOT_LIVE`.
#[derive(Default)]
pub struct LiveAgentRegistry {
    agents: RwLock<HashMap<AgentId, Arc<dyn AgentRuntime>>>,
}

impl LiveAgentRegistry {
    /// Create an empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Enter one live agent, replacing any previous object with the same id.
    pub fn enter(&self, agent: Arc<dyn AgentRuntime>) {
        if let Ok(mut agents) = self.agents.write() {
            agents.insert(agent.id(), agent);
        }
    }

    /// Remove the exact live object. Stale objects never remove their replacement.
    pub fn leave(&self, agent: &Arc<dyn AgentRuntime>) {
        if let Ok(mut agents) = self.agents.write()
            && agents
                .get(&agent.id())
                .is_some_and(|live| Arc::ptr_eq(live, agent))
        {
            agents.remove(&agent.id());
        }
    }

    /// Fetch the exact live object by id.
    pub fn get(&self, id: &AgentId) -> Option<Arc<dyn AgentRuntime>> {
        self.agents.read().ok()?.get(id).cloned()
    }

    /// Whether `agent` is the registry's exact live instance, not merely an equal id.
    pub fn is_exact_live(&self, agent: &Arc<dyn AgentRuntime>) -> bool {
        self.agents
            .read()
            .ok()
            .and_then(|agents| agents.get(&agent.id()).cloned())
            .is_some_and(|live| Arc::ptr_eq(&live, agent))
    }
}

/// Session-projection store facade used by this unit.
///
/// The full Session projection registry owns subscription, checkpointing, wire
/// fanout, fork inheritance, and persistence. This store is only the executable
/// per-session fold needed by `answer`: events must be appended in Session order
/// through `apply_event` by the integrating registry/session lane.
#[derive(Default)]
pub struct UserQuestionProjectionStore {
    states: RwLock<HashMap<SessionId, UserQuestionProjectionState>>,
}

impl UserQuestionProjectionStore {
    /// Create an empty store.
    pub fn new() -> Self {
        Self::default()
    }

    /// Ensure a Session state exists at the given inherited-event boundary.
    pub fn ensure_session(
        &self,
        session_id: SessionId,
        inherited_event_count: dsh_core::ids::SessionLogOffset,
    ) {
        if let Ok(mut states) = self.states.write() {
            states
                .entry(session_id)
                .or_insert_with(|| UserQuestionProjectionDefinition::init(inherited_event_count));
        }
    }

    /// Apply one Session event in append order.
    pub fn apply_event(&self, session_id: &SessionId, event: &EventEnvelope) {
        if let Ok(mut states) = self.states.write() {
            let state = states.entry(session_id.clone()).or_insert_with(|| {
                UserQuestionProjectionDefinition::init(dsh_core::ids::SessionLogOffset::ZERO)
            });
            *state = UserQuestionProjectionDefinition::apply(state, event);
        }
    }

    /// Current state. A missing Session is the empty initial state; integration
    /// owners are responsible for having replayed its log before answering.
    pub fn state_of(&self, session_id: &SessionId) -> UserQuestionProjectionState {
        self.states
            .read()
            .ok()
            .and_then(|states| states.get(session_id).cloned())
            .unwrap_or_else(|| {
                UserQuestionProjectionDefinition::init(dsh_core::ids::SessionLogOffset::ZERO)
            })
    }
}

/// Client-safe plus process-local payload of the user-question answerer waterfall.
///
/// `questions` and `wait` are the wire payload. `agent` and `signal` are native
/// process-local capabilities corresponding to TypeScript's object and AbortSignal;
/// remote integrations project them rather than serializing the trait object.
#[derive(Clone)]
pub struct AskUserQuestionRequest {
    /// Questions to display.
    pub questions: Vec<AskUserQuestionItem>,
    /// Live owner agent, when the caller supplied one.
    pub agent: Option<Arc<dyn AgentRuntime>>,
    /// Cancellation lifetime of the pending request.
    pub signal: Option<AbortSignal>,
    /// Tool call the Client card is keyed by, plus timedness.
    pub wait: Option<AskUserQuestionWait>,
}

impl AskUserQuestionRequest {
    /// Construct a request carrying only questions.
    pub fn new(questions: Vec<AskUserQuestionItem>) -> Self {
        Self {
            questions,
            agent: None,
            signal: None,
            wait: None,
        }
    }
}

/// Client-safe waterfall payload name used by the TypeScript contract.
/// In this native representation the same struct also carries the process-local
/// agent/signal capabilities that TypeScript type-checks but never serializes.
pub type AskUserQuestionRequestEvent = AskUserQuestionRequest;

/// Boxed answer future used by dynamic answerer composition.
pub type AnswerFuture =
    Pin<Box<dyn Future<Output = Result<AskUserQuestionAnswer, ProviderFailure>> + Send>>;

/// One-shot delegation callback. Calling it invokes the next composed answerer.
pub type NextAnswerer = Box<dyn FnOnce(AskUserQuestionRequest) -> AnswerFuture + Send>;

/// One composed answerer. Implementations either return an answer/error or call `next`.
///
/// This is the executable Rust equivalent of the `user-questions/request`
/// waterfall listener contract. The full Cordis lane owns plugin lifetime and
/// scope routing; this unit preserves registration order and exact delegation behavior.
pub trait UserQuestionAnswerer: Send + Sync {
    /// Ask for a structured answer or delegate through `next`.
    fn ask(&self, request: AskUserQuestionRequest, next: NextAnswerer) -> AnswerFuture;
}

/// Simple direct-answer provider useful for in-process integrations and tests.
pub struct DirectAnswerer<F> {
    /// Closure receiving the request and producing a boxed answer future.
    pub ask: F,
}

impl<F> UserQuestionAnswerer for DirectAnswerer<F>
where
    F: Fn(AskUserQuestionRequest) -> AnswerFuture + Send + Sync,
{
    fn ask(&self, request: AskUserQuestionRequest, _next: NextAnswerer) -> AnswerFuture {
        (self.ask)(request)
    }
}

/// Inbox/session event facts needed to release queued-reply reservations.
///
/// The full Agent lane emits richer events; this narrow structure is all the
/// user-questions state machine is allowed to read.
#[derive(Clone, Debug, PartialEq)]
pub struct InboxMessageEvent {
    /// Agent owning the inbox.
    pub agent_id: AgentId,
    /// Session owning the inbox.
    pub session_id: SessionId,
    /// Claimed or discarded message.
    pub message: UserMessage,
}

/// Decode a JSON error projection used by integrations that cannot preserve native error identity.
pub fn error_facts_from_value(value: &Value) -> crate::units::u006c::error::ErrorFacts {
    crate::units::u006c::error::ErrorFacts {
        name: value.get("name").and_then(Value::as_str).map(str::to_owned),
        code: value.get("code").and_then(Value::as_str).map(str::to_owned),
        message: value
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("the user-questions answerer failed before the user answered")
            .to_owned(),
        value: Some(value.clone()),
    }
}
