//! Identity-bearing live Agent object and its object-identity-preserving
//! registry.
//!
//! Ported from the oracle contract in `packages/core/agent/src/index.ts`
//! (`AgentRegistry` enter/announce/detach semantics), `runtime-types.ts`
//! (the live `Agent` interface), and `packages/core/agent-loop/src/agent.ts`
//! (`ReactLoopAgent` phase machine) plus `inbox.ts` (`ReactLoopInbox` durable
//! splice semantics).
//!
//! Residual contract gaps versus the TypeScript oracle, by design:
//!
//! * There is no turn driver attached to this object: waking input is durably
//!   recorded in the inbox and wake observers are notified, but no model
//!   execution begins. Attaching the `dsh-core-agent-loop` driver is the
//!   integration lane's work.
//! * Cordis fiber scoped contexts do not exist in this tree; activation is
//!   represented by the per-agent disposal flag, so `assert_active` is the
//!   faithful `fiber.assertActive()` equivalent for consumers that validate
//!   mid-operation liveness.
//! * `agent/created` / `agent/disposed` cordis event dispatch has no event
//!   plane here; lifecycle observers registered on the registry receive the
//!   same edges synchronously instead.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};

use dsh_core::events::EventEnvelope;
use dsh_core::ids::{SessionId, SessionLogOffset};
use dsh_core::session_header::SessionHeader;
use dsh_core_scope::units::u041a::ScopeKey;
use dsh_core_session::units::u023a::{LiveSession, SessionEventInput, SessionRuntimeError};
use dsh_prelude::serde_json::{Value, json};
use dsh_prelude::tokio::sync::watch;
use dsh_prelude::uuid::Uuid;

use crate::cancellation::{CancelCause, CancelSource, Cancellation};
use crate::units::u031b::{AgentOptions, AgentRuntimeStatus, TurnBoundaryProjection};

/// Every failure the live Agent runtime reports.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentError {
    /// The agent or its owning scope was disposed (`fiber.assertActive` failure).
    InactiveContext,
    /// The session log rejected the durable mutation.
    Session(String),
    /// The inbox splice was invalid against the current pending state.
    InvalidSplice(String),
    /// Durable inbox history failed validation while composing the agent.
    InvalidInboxHistory(String),
    /// Agent options failed validation.
    InvalidOptions(String),
    /// Turn-driving or another maintenance task already owns the agent.
    Busy(String),
    /// `run_maintenance` was called outside a tokio runtime.
    NoRuntime,
    /// The id is already live in the registry.
    AlreadyRegistered(SessionId),
    /// Agent id and session id disagree.
    IdentityMismatch {
        agent: SessionId,
        session: SessionId,
    },
}

impl std::fmt::Display for AgentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InactiveContext => write!(f, "inactive context"),
            Self::Session(message) => write!(f, "{message}"),
            Self::InvalidSplice(message) => write!(f, "invalid inbox splice: {message}"),
            Self::InvalidInboxHistory(message) => write!(f, "{message}"),
            Self::InvalidOptions(message) => write!(f, "{message}"),
            Self::Busy(message) => write!(f, "{message}"),
            Self::NoRuntime => write!(f, "run_maintenance requires a tokio runtime"),
            Self::AlreadyRegistered(id) => write!(f, "agent \"{id}\" is already registered"),
            Self::IdentityMismatch { agent, session } => write!(
                f,
                "agent id \"{agent}\" does not match session id \"{session}\""
            ),
        }
    }
}

impl std::error::Error for AgentError {}

impl From<SessionRuntimeError> for AgentError {
    fn from(error: SessionRuntimeError) -> Self {
        Self::Session(error.to_string())
    }
}

/// Inbox delivery target (`next-turn` vs `next-step`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InboxTarget {
    NextTurn,
    NextStep,
}

impl InboxTarget {
    /// Durable event spelling (`next-turn` / `next-step`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NextTurn => "next-turn",
            Self::NextStep => "next-step",
        }
    }

    fn parse(raw: &str) -> Option<Self> {
        match raw {
            "next-turn" => Some(Self::NextTurn),
            "next-step" => Some(Self::NextStep),
            _ => None,
        }
    }
}

/// One identified user message exactly as it round-trips the session log.
///
/// The representation keeps the complete JSON object so the durable inbox is
/// lossless; construction validates only the identity field the splice fold
/// requires.
#[derive(Debug, Clone, PartialEq)]
pub struct UserMessage(Value);

impl UserMessage {
    /// Wrap one persisted message object. The value must be an object with a
    /// string `id`; every other field is preserved verbatim.
    pub fn from_value(value: Value) -> Result<Self, AgentError> {
        let valid = value
            .as_object()
            .and_then(|object| object.get("id"))
            .and_then(Value::as_str)
            .is_some();
        if !valid {
            return Err(AgentError::InvalidSplice(
                "inbox message must be an object with a string id".into(),
            ));
        }
        Ok(Self(value))
    }

    /// Create one identified user-role text message, mirroring the oracle's
    /// `createUserMessage({ content: [{ type: 'text', text }], source: { kind } })`.
    pub fn new_text(text: &str, source_kind: &str) -> Self {
        Self(json!({
            "id": Uuid::new_v4().to_string(),
            "role": "user",
            "content": [{ "type": "text", "text": text }],
            "source": { "kind": source_kind },
        }))
    }

    /// Stable message identity used by splice validation.
    pub fn id(&self) -> &str {
        self.0
            .as_object()
            .and_then(|object| object.get("id"))
            .and_then(Value::as_str)
            .expect("UserMessage construction validates id")
    }

    /// The complete message object.
    pub fn as_value(&self) -> &Value {
        &self.0
    }

    /// Consume into the complete message object.
    pub fn into_value(self) -> Value {
        self.0
    }
}

/// Complete pending inbox state reconstructed from durable splices.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct InboxState {
    pub next_turn: Vec<UserMessage>,
    pub next_step: Vec<UserMessage>,
}

impl InboxState {
    pub fn has_pending(&self) -> bool {
        !self.next_turn.is_empty() || !self.next_step.is_empty()
    }

    fn lane(&self, target: InboxTarget) -> &Vec<UserMessage> {
        match target {
            InboxTarget::NextTurn => &self.next_turn,
            InboxTarget::NextStep => &self.next_step,
        }
    }

    fn lane_mut(&mut self, target: InboxTarget) -> &mut Vec<UserMessage> {
        match target {
            InboxTarget::NextTurn => &mut self.next_turn,
            InboxTarget::NextStep => &mut self.next_step,
        }
    }

    /// Standard splice semantics plus cross-lane id uniqueness, mirroring the
    /// oracle's inbox projection validation.
    fn splice(
        &mut self,
        target: InboxTarget,
        start: usize,
        removed_count: usize,
        inserted: Vec<UserMessage>,
    ) -> Result<Vec<UserMessage>, String> {
        let lane_len = self.lane(target).len();
        if start > lane_len || start + removed_count > lane_len {
            return Err("invalid inbox splice".into());
        }
        // Stage the mutation on a copied lane so a validation failure never
        // commits partial state, matching the oracle projection's atomic fold.
        let mut staged_lane = self.lane(target).clone();
        let removed: Vec<UserMessage> = staged_lane
            .splice(start..start + removed_count, inserted)
            .collect();
        let (next_turn, next_step) = match target {
            InboxTarget::NextTurn => (&staged_lane, &self.next_step),
            InboxTarget::NextStep => (&self.next_turn, &staged_lane),
        };
        let mut ids = std::collections::HashSet::new();
        for message in next_turn.iter().chain(next_step.iter()) {
            if !ids.insert(message.id().to_owned()) {
                return Err(format!("message \"{}\" is already pending", message.id()));
            }
        }
        *self.lane_mut(target) = staged_lane;
        Ok(removed)
    }
}

/// Replay durable `agent/inbox/spliced` history into a pending state, matching
/// the oracle projection's failure semantics for invalid persisted splices.
pub fn fold_inbox_events(events: &[EventEnvelope]) -> Result<InboxState, AgentError> {
    let mut state = InboxState::default();
    for event in events {
        if event.kind != "agent/inbox/spliced" {
            continue;
        }
        let data = &event.data;
        let result = (|| -> Result<(), String> {
            let target = data
                .get("target")
                .and_then(Value::as_str)
                .and_then(InboxTarget::parse)
                .ok_or_else(|| "invalid inbox splice target".to_owned())?;
            let start = data
                .get("start")
                .and_then(Value::as_u64)
                .filter(|start| *start <= usize::MAX as u64)
                .ok_or_else(|| "invalid inbox splice".to_owned())? as usize;
            let removed_count = data
                .get("removedCount")
                .and_then(Value::as_u64)
                .unwrap_or(0) as usize;
            let inserted = data
                .get("inserted")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .map(|value| {
                    UserMessage::from_value(value)
                        .map_err(|_| "invalid inbox splice message".to_owned())
                })
                .collect::<Result<Vec<_>, _>>()?;
            state.splice(target, start, removed_count, inserted)?;
            Ok(())
        })();
        if let Err(error) = result {
            return Err(AgentError::InvalidInboxHistory(format!(
                "invalid persisted inbox splice at session seq {}: {}",
                event.seq.get(),
                error
            )));
        }
    }
    Ok(state)
}

/// One normalized splice committed to the session log.
#[derive(Debug, Clone, PartialEq)]
pub struct InboxSplice {
    pub target: InboxTarget,
    pub start: usize,
    pub removed_count: usize,
    pub inserted: Vec<UserMessage>,
    pub outcome_canceled: bool,
}

impl InboxSplice {
    fn event_data(&self) -> Value {
        let mut object = dsh_prelude::serde_json::Map::new();
        object.insert("target".into(), Value::String(self.target.as_str().into()));
        object.insert("start".into(), json!(self.start));
        if self.removed_count != 0 {
            object.insert("removedCount".into(), json!(self.removed_count));
        }
        object.insert(
            "inserted".into(),
            Value::Array(
                self.inserted
                    .iter()
                    .map(|message| message.as_value().clone())
                    .collect(),
            ),
        );
        if self.outcome_canceled {
            object.insert("outcome".into(), Value::String("canceled".into()));
        }
        Value::Object(object)
    }
}

/// Inbox lifecycle notification, the process-local analogue of the oracle's
/// `agent/inbox/inserted` / `claimed` / `discarded` scope-filtered emits.
#[derive(Debug, Clone, PartialEq)]
pub enum InboxNotification {
    Inserted(UserMessage),
    Claimed { message: UserMessage, turn: u64 },
    Discarded(UserMessage),
}

/// Phase of the agent's activity machine (oracle `Phase` in agent.ts).
enum Phase {
    Idle {
        last_turn: u64,
    },
    Maintenance {
        cancel: CancelSource,
        last_turn: u64,
        wake_requested: bool,
    },
    Running {
        cancel: CancelSource,
        turn: u64,
        wake_requested: bool,
    },
}

impl Phase {
    fn is_idle(&self) -> bool {
        matches!(self, Self::Idle { .. })
    }
}

struct AgentInner {
    session: LiveSession,
    scope_key: ScopeKey,
    options: RwLock<AgentOptions>,
    phase: Mutex<PhaseState>,
    inbox: Mutex<InboxState>,
    inbox_publishing: Mutex<bool>,
    status_observers: Mutex<Vec<Box<dyn Fn(AgentRuntimeStatus) + Send + Sync>>>,
    wake_observers: Mutex<Vec<Box<dyn Fn() + Send + Sync>>>,
    inbox_observers: Mutex<Vec<Box<dyn Fn(InboxNotification) + Send + Sync>>>,
    idle_watch: watch::Sender<bool>,
    disposed: Mutex<bool>,
}

struct PhaseState {
    phase: Phase,
}

fn normalize_splice_start(start: f64, lane_len: usize) -> usize {
    let truncated = start.trunc();
    let resolved = if truncated.is_nan() {
        0.0
    } else if truncated < 0.0 {
        (lane_len as f64 + truncated).max(0.0)
    } else {
        truncated.min(lane_len as f64)
    };
    resolved as usize
}

fn normalize_splice_delete_count(delete_count: f64, available: usize) -> usize {
    let truncated = delete_count.trunc();
    let resolved = if truncated.is_nan() {
        0.0
    } else {
        truncated.max(0.0).min(available as f64)
    };
    resolved as usize
}

/// The identity-bearing live Agent object.
///
/// Identity is object identity: consumers hold `Arc<Agent>` and the registry
/// returns the same `Arc` allocation on every lookup of one live agent, so
/// `Arc::ptr_eq` is the equality test the oracle's `===` expresses.
///
/// The session log is the durable source of truth: inbox mutations are
/// validated against the live fold, committed through `Session.append`, and
/// applied to the fold only after the commit succeeds — the same ordering the
/// oracle's session-projection registry guarantees.
pub struct Agent {
    inner: Arc<AgentInner>,
}

impl std::fmt::Debug for Agent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Agent")
            .field("id", &self.id())
            .field("status", &self.status())
            .finish()
    }
}

impl Agent {
    /// Compose a live agent over an already-materialized session. Durable
    /// inbox history is folded and validated before the object exists, which
    /// is the cold-session activation path: a resumed session reconstructs
    /// pending input exactly where it left off or fails loudly.
    pub fn compose(session: LiveSession, options: AgentOptions) -> Result<Arc<Self>, AgentError> {
        Self::compose_with_scope(session, options, ScopeKey::new())
    }

    /// Compose with an explicit execution-scope key. The scope key is the
    /// process-local execution-scope identity oracle consumers read through
    /// the agent's scoped context.
    pub fn compose_with_scope(
        session: LiveSession,
        options: AgentOptions,
        scope_key: ScopeKey,
    ) -> Result<Arc<Self>, AgentError> {
        options.validate().map_err(AgentError::InvalidOptions)?;
        let inbox = fold_inbox_events(&session.events())?;
        let last_turn = TurnBoundaryProjection::from_events(&session.events()).last_turn;
        let (idle_watch, _) = watch::channel(true);
        Ok(Arc::new(Self {
            inner: Arc::new(AgentInner {
                session,
                scope_key,
                options: RwLock::new(options),
                phase: Mutex::new(PhaseState {
                    phase: Phase::Idle { last_turn },
                }),
                inbox: Mutex::new(inbox),
                inbox_publishing: Mutex::new(false),
                status_observers: Mutex::new(Vec::new()),
                wake_observers: Mutex::new(Vec::new()),
                inbox_observers: Mutex::new(Vec::new()),
                idle_watch,
                disposed: Mutex::new(false),
            }),
        }))
    }

    /// Session-backed agent identity; equals `session().id()` by construction.
    pub fn id(&self) -> SessionId {
        self.inner.session.id()
    }

    /// The live session this agent drives; its log is the durable source of truth.
    pub fn session(&self) -> LiveSession {
        self.inner.session.clone()
    }

    /// Exact immutable execution-scope identity.
    pub fn scope_key(&self) -> ScopeKey {
        self.inner.scope_key
    }

    /// Whether the session header records subagent origin.
    pub fn is_subagent(&self) -> bool {
        self.inner.session.header().origin
            == Some(dsh_core::session_header::SessionOrigin::Subagent)
    }

    /// The immutable session header snapshot.
    pub fn header(&self) -> SessionHeader {
        self.inner.session.header()
    }

    /// The durable event log in append order.
    pub fn events(&self) -> Vec<EventEnvelope> {
        self.inner.session.events()
    }

    /// Exact fork-inherited prefix length, when the session is a seeded fork.
    pub fn inherited_event_count(&self) -> SessionLogOffset {
        self.inner.session.inherited_event_count()
    }

    /// Commit one durable event through the session's own validation. The
    /// agent identity does not weaken the session append contract. Surface
    /// events (`user/message` and the other message-producing types) require
    /// [`Agent::append_surface_event`] — the session rejects them here exactly
    /// as the oracle does.
    pub fn append_event(&self, kind: &str, data: Value) -> Result<EventEnvelope, AgentError> {
        self.append_event_inner(kind, data, None, None)
    }

    /// Commit one durable surface event with its exact surface intent, the
    /// `surfaceOp`/`sourceEventSeqs` metadata the oracle requires for every
    /// message-producing event.
    pub fn append_surface_event(
        &self,
        kind: &str,
        data: Value,
        surface_op: Value,
        source_event_seqs: Option<Value>,
    ) -> Result<EventEnvelope, AgentError> {
        self.append_event_inner(kind, data, Some(surface_op), source_event_seqs)
    }

    fn append_event_inner(
        &self,
        kind: &str,
        data: Value,
        surface_op: Option<Value>,
        source_event_seqs: Option<Value>,
    ) -> Result<EventEnvelope, AgentError> {
        Ok(self.inner.session.append(SessionEventInput {
            kind: kind.to_owned(),
            data,
            surface_op,
            source_event_seqs,
            ignorable: None,
            time: None,
        })?)
    }

    /// `agent.session.requestHeader()?.config` — the folded latest canonical
    /// request header, when any request has been recorded.
    pub fn request_header(&self) -> Option<Value> {
        self.inner
            .session
            .request_header()
            .ok()
            .flatten()
            .and_then(|header| dsh_prelude::serde_json::to_value(header).ok())
    }

    /// The `config` member of the folded request header, when present.
    pub fn request_header_config(&self) -> Option<Value> {
        self.request_header()
            .and_then(|header| header.get("config").cloned())
    }

    /// Route fallback and output controls. Live until the session records a
    /// selection or request; step preparation captures their value.
    pub fn options(&self) -> AgentOptions {
        self.inner
            .options
            .read()
            .expect("agent options lock poisoned")
            .clone()
    }

    /// Replace the live route fallback options. Validation failures reject
    /// without mutating.
    pub fn set_options(&self, options: AgentOptions) -> Result<(), AgentError> {
        options.validate().map_err(AgentError::InvalidOptions)?;
        *self
            .inner
            .options
            .write()
            .expect("agent options lock poisoned") = options;
        Ok(())
    }

    /// Turn and step positions recorded in the session.
    pub fn turn_boundary(&self) -> TurnBoundaryProjection {
        TurnBoundaryProjection::from_events(&self.inner.session.events())
    }

    /// `agent.model.current()` — the detached model choice for the next step:
    /// recorded pending selection, then the last recorded request, then the
    /// live options route fallback.
    pub fn model_current(&self) -> Option<crate::units::u031b::ModelSelection> {
        let mut projection = crate::units::u031b::ModelSelectionProjectionState::default();
        for event in self.inner.session.events() {
            projection.apply(&event);
        }
        projection.current(&self.options())
    }

    /// The current lifecycle state: `running` while turn-driving owns the
    /// agent, `idle` otherwise (maintenance does not publish `running`).
    pub fn status(&self) -> AgentRuntimeStatus {
        let guard = self.inner.phase.lock().expect("agent phase lock poisoned");
        match &guard.phase {
            Phase::Running { .. } => AgentRuntimeStatus::Running,
            Phase::Idle { .. } | Phase::Maintenance { .. } => AgentRuntimeStatus::Idle,
        }
    }

    /// The turn number of the running driver phase, when one owns the agent.
    pub fn active_turn(&self) -> Option<u64> {
        let guard = self.inner.phase.lock().expect("agent phase lock poisoned");
        match &guard.phase {
            Phase::Running { turn, .. } => Some(*turn),
            _ => None,
        }
    }

    /// Complete pending inbox state.
    pub fn inbox_state(&self) -> InboxState {
        self.inner
            .inbox
            .lock()
            .expect("agent inbox lock poisoned")
            .clone()
    }

    /// Whether the agent's owning scope has been disposed.
    pub fn is_disposed(&self) -> bool {
        *self
            .inner
            .disposed
            .lock()
            .expect("agent disposal lock poisoned")
    }

    /// `fiber.assertActive` equivalent: rejects mid-operation work when the
    /// agent's scope was disposed. The error spelling matches the cordis
    /// fiber inactivity failure.
    pub fn assert_active(&self) -> Result<(), AgentError> {
        if self.is_disposed() {
            return Err(AgentError::InactiveContext);
        }
        Ok(())
    }

    /// Subscribe to status transitions. Observers are invoked synchronously
    /// after each transition commits, mirroring the `agent/status` emit mode.
    pub fn observe_status(&self, observer: impl Fn(AgentRuntimeStatus) + Send + Sync + 'static) {
        self.inner
            .status_observers
            .lock()
            .expect("status observer lock poisoned")
            .push(Box::new(observer));
    }

    /// Subscribe to driver wake requests. With no turn driver attached in
    /// this tree, observers are the integration point the loop driver will
    /// consume; notifications fire after the waking splice commits.
    pub fn observe_wake(&self, observer: impl Fn() + Send + Sync + 'static) {
        self.inner
            .wake_observers
            .lock()
            .expect("wake observer lock poisoned")
            .push(Box::new(observer));
    }

    /// Subscribe to inbox lifecycle notifications.
    pub fn observe_inbox(&self, observer: impl Fn(InboxNotification) + Send + Sync + 'static) {
        self.inner
            .inbox_observers
            .lock()
            .expect("inbox observer lock poisoned")
            .push(Box::new(observer));
    }

    /// Apply standard splice semantics and durably record the normalized
    /// result, exactly the oracle `Inbox.splice` contract: validation happens
    /// against the live fold, the commit goes through `Session.append`, and
    /// the fold mutates only after a successful commit. Returns the removed
    /// messages.
    ///
    /// This unsigned convenience accepts the coordinates Rust callers already
    /// hold. Use [`Agent::splice_inbox_numeric`] when porting a caller whose
    /// coordinates use the oracle's JavaScript number domain (negative,
    /// fractional, NaN, or infinite values).
    pub fn splice_inbox(
        &self,
        target: InboxTarget,
        start: usize,
        removed_count: usize,
        inserted: Vec<UserMessage>,
    ) -> Result<Vec<UserMessage>, AgentError> {
        self.splice_inbox_numeric(target, start as f64, removed_count as f64, inserted)
    }

    /// Oracle-exact numeric splice coordinates: truncate toward zero, resolve
    /// negative starts from the lane end, clamp both coordinates into range,
    /// treat NaN as zero, and do not commit a no-op mutation.
    pub fn splice_inbox_numeric(
        &self,
        target: InboxTarget,
        start: f64,
        removed_count: f64,
        inserted: Vec<UserMessage>,
    ) -> Result<Vec<UserMessage>, AgentError> {
        self.splice_inbox_inner(target, start, removed_count, inserted, true)
    }

    /// Replace one pending message in place by identity, searching next-turn
    /// before next-step exactly as the oracle does. Returns `false` when the
    /// identity is no longer pending; duplicate identities introduced by the
    /// replacement remain validation errors.
    pub fn replace_inbox_message(
        &self,
        message_id: &str,
        replacement: UserMessage,
    ) -> Result<bool, AgentError> {
        let Some((target, index)) = self.locate_inbox_message(message_id) else {
            return Ok(false);
        };
        self.splice_inbox(target, index, 1, vec![replacement])?;
        Ok(true)
    }

    /// Remove one pending message by identity. The durable splice carries the
    /// oracle's cancellation outcome because user-visible removal withdraws
    /// queued work.
    pub fn remove_inbox_message(&self, message_id: &str) -> Result<bool, AgentError> {
        let Some((target, index)) = self.locate_inbox_message(message_id) else {
            return Ok(false);
        };
        self.splice_inbox(target, index, 1, Vec::new())?;
        Ok(true)
    }

    fn locate_inbox_message(&self, message_id: &str) -> Option<(InboxTarget, usize)> {
        let state = self.inbox_state();
        for (target, lane) in [
            (InboxTarget::NextTurn, &state.next_turn),
            (InboxTarget::NextStep, &state.next_step),
        ] {
            if let Some(index) = lane.iter().position(|message| message.id() == message_id) {
                return Some((target, index));
            }
        }
        None
    }

    fn splice_inbox_inner(
        &self,
        target: InboxTarget,
        start: f64,
        removed_count: f64,
        inserted: Vec<UserMessage>,
        outcome_canceled: bool,
    ) -> Result<Vec<UserMessage>, AgentError> {
        let lane_len = self.inbox_state().lane(target).len();
        let start = normalize_splice_start(start, lane_len);
        let removed_count = normalize_splice_delete_count(removed_count, lane_len - start);
        if removed_count == 0 && inserted.is_empty() {
            return Ok(Vec::new());
        }
        let outcome_canceled = outcome_canceled && removed_count != 0;
        // Reentrancy guard: session append publishes synchronously, and an
        // observer re-entering this method must fail rather than deadlock,
        // matching the session's own ReentrantAppend semantics.
        {
            let mut publishing = self
                .inner
                .inbox_publishing
                .lock()
                .expect("inbox publishing lock poisoned");
            if *publishing {
                return Err(AgentError::Session(
                    "reentrant inbox splice during observer publication".into(),
                ));
            }
            *publishing = true;
        }
        let result =
            self.splice_inbox_guarded(target, start, removed_count, inserted, outcome_canceled);
        *self
            .inner
            .inbox_publishing
            .lock()
            .expect("inbox publishing lock poisoned") = false;
        result
    }

    fn splice_inbox_guarded(
        &self,
        target: InboxTarget,
        start: usize,
        removed_count: usize,
        inserted: Vec<UserMessage>,
        outcome_canceled: bool,
    ) -> Result<Vec<UserMessage>, AgentError> {
        let mut inbox = self.inner.inbox.lock().expect("agent inbox lock poisoned");
        // Validate against a clone so a failed commit leaves the live fold
        // untouched; the oracle validates inside the projection fold.
        let mut staged = inbox.clone();
        let removed = staged
            .splice(target, start, removed_count, inserted.clone())
            .map_err(AgentError::InvalidSplice)?;
        let splice = InboxSplice {
            target,
            start,
            removed_count,
            inserted: inserted.clone(),
            outcome_canceled,
        };
        self.inner.session.append(SessionEventInput {
            kind: "agent/inbox/spliced".into(),
            data: splice.event_data(),
            surface_op: None,
            source_event_seqs: None,
            ignorable: None,
            time: None,
        })?;
        *inbox = staged;
        drop(inbox);
        let mut notifications = Vec::new();
        if outcome_canceled {
            notifications.extend(removed.iter().cloned().map(InboxNotification::Discarded));
        }
        notifications.extend(inserted.iter().cloned().map(InboxNotification::Inserted));
        self.emit_inbox(notifications);
        Ok(removed)
    }

    fn emit_inbox(&self, notifications: Vec<InboxNotification>) {
        if notifications.is_empty() {
            return;
        }
        let guard = self
            .inner
            .inbox_observers
            .lock()
            .expect("inbox observer lock poisoned");
        for notification in notifications {
            for observer in guard.iter() {
                observer(notification.clone());
            }
        }
    }

    /// Durably cancel all pending input, clearing next-step before next-turn.
    /// Mirrors oracle `Inbox.clear()`.
    pub fn clear_inbox(&self) -> Result<(), AgentError> {
        let state = self.inbox_state();
        if !state.next_step.is_empty() {
            self.splice_inbox_inner(
                InboxTarget::NextStep,
                0.0,
                state.next_step.len() as f64,
                Vec::new(),
                true,
            )?;
        }
        let state = self.inbox_state();
        if !state.next_turn.is_empty() {
            self.splice_inbox_inner(
                InboxTarget::NextTurn,
                0.0,
                state.next_turn.len() as f64,
                Vec::new(),
                true,
            )?;
        }
        Ok(())
    }

    /// Append one message to a pending list.
    pub fn inbox_append(
        &self,
        target: InboxTarget,
        message: UserMessage,
    ) -> Result<(), AgentError> {
        let len = self.inbox_state().lane(target).len();
        self.splice_inbox(target, len, 0, vec![message])?;
        Ok(())
    }

    /// Prepend one message to a pending list.
    pub fn inbox_prepend(
        &self,
        target: InboxTarget,
        message: UserMessage,
    ) -> Result<(), AgentError> {
        self.splice_inbox(target, 0, 0, vec![message])?;
        Ok(())
    }

    /// Remove and return the complete batch proposed for one step, mirroring
    /// oracle `Inbox.claim`: next-step input first, then at most one queued
    /// turn when the boundary consumes turns.
    pub fn claim_inbox(
        &self,
        target: InboxTarget,
        turn: u64,
    ) -> Result<Vec<UserMessage>, AgentError> {
        let mut claimed = Vec::new();
        let next_step_len = self.inbox_state().next_step.len();
        if next_step_len != 0 {
            claimed.extend(self.splice_inbox_inner(
                InboxTarget::NextStep,
                0.0,
                next_step_len as f64,
                Vec::new(),
                false,
            )?);
        }
        if target == InboxTarget::NextTurn && !self.inbox_state().next_turn.is_empty() {
            claimed.extend(self.splice_inbox_inner(
                InboxTarget::NextTurn,
                0.0,
                1.0,
                Vec::new(),
                false,
            )?);
        }
        self.emit_inbox(
            claimed
                .iter()
                .cloned()
                .map(|message| InboxNotification::Claimed { message, turn })
                .collect(),
        );
        Ok(claimed)
    }

    /// Route identified input to an inbox boundary and optionally wake the
    /// driver, mirroring oracle `Agent.send`. Waking input submitted after
    /// active cancellation is reclassified to the next-turn lane. The wake
    /// itself is delivered to wake observers after the splice commits; no
    /// turn driver exists in this tree yet.
    pub fn send(
        &self,
        message: UserMessage,
        target: InboxTarget,
        wakeup: bool,
    ) -> Result<(), AgentError> {
        let waking_after_abort = wakeup && {
            let guard = self.inner.phase.lock().expect("agent phase lock poisoned");
            match &guard.phase {
                Phase::Idle { .. } => false,
                Phase::Maintenance { cancel, .. } | Phase::Running { cancel, .. } => {
                    cancel.is_cancelled()
                }
            }
        };
        let resolved = if waking_after_abort {
            InboxTarget::NextTurn
        } else {
            target
        };
        self.inbox_append(resolved, message)?;
        if wakeup {
            if waking_after_abort {
                let mut guard = self.inner.phase.lock().expect("agent phase lock poisoned");
                match &mut guard.phase {
                    Phase::Maintenance { wake_requested, .. }
                    | Phase::Running { wake_requested, .. } => *wake_requested = true,
                    Phase::Idle { .. } => {}
                }
            }
            self.emit_wake();
        }
        Ok(())
    }

    fn emit_wake(&self) {
        let guard = self
            .inner
            .wake_observers
            .lock()
            .expect("wake observer lock poisoned");
        for observer in guard.iter() {
            observer();
        }
    }

    /// Queue an ordinary follow-up turn and wake the driver.
    pub fn followup(&self, message: UserMessage) -> Result<(), AgentError> {
        self.send(message, InboxTarget::NextTurn, true)
    }

    /// Submit steering for the nearest step.
    pub fn steer(&self, message: UserMessage) -> Result<(), AgentError> {
        self.send(message, InboxTarget::NextStep, true)
    }

    /// Queue model-facing context for the next pre-step without waking.
    pub fn inject(&self, message: UserMessage) -> Result<(), AgentError> {
        self.send(message, InboxTarget::NextStep, false)
    }

    /// `agent.inject(createUserMessage({ content: [{ type: 'text', text }],
    /// source: { kind } }))` as one call — the exact shape working-directory
    /// and similar producers queue.
    pub fn inject_user_message(&self, text: &str, source_kind: &str) -> Result<(), AgentError> {
        self.inject(UserMessage::new_text(text, source_kind))
    }

    /// Clear queued and steering work — unless `keep_inbox` — and abort the
    /// active turn or between-turn task. First cause wins. Queue-write
    /// failures still abort the activity and propagate to the caller.
    pub fn cancel(&self, cause: CancelCause, keep_inbox: bool) -> Result<(), AgentError> {
        let mut result = Ok(());
        if !keep_inbox {
            result = self.clear_inbox();
        }
        let mut guard = self.inner.phase.lock().expect("agent phase lock poisoned");
        match &mut guard.phase {
            Phase::Idle { .. } => {}
            Phase::Maintenance {
                cancel,
                wake_requested,
                ..
            }
            | Phase::Running {
                cancel,
                wake_requested,
                ..
            } => {
                if !keep_inbox {
                    *wake_requested = false;
                }
                cancel.cancel(cause);
            }
        }
        result
    }

    /// Resolve after the current whole-agent activity reaches quiescence.
    pub async fn when_idle(&self) {
        let mut receiver = self.inner.idle_watch.subscribe();
        let _ = receiver.wait_for(|idle| *idle).await;
    }

    /// Run one non-turn maintenance task from the true idle phase. The task
    /// starts on the current tokio runtime after claiming that phase; later
    /// waking input stays in the inbox until the task settles, and public
    /// status stays `idle`. The task receives a signal aborted by `cancel`.
    pub async fn run_maintenance<T, F, Fut>(&self, task: F) -> Result<T, AgentError>
    where
        F: FnOnce(Cancellation) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        let runtime = dsh_prelude::tokio::runtime::Handle::try_current()
            .map_err(|_| AgentError::NoRuntime)?;
        let (cancel, signal) = CancelSource::new();
        {
            let mut guard = self.inner.phase.lock().expect("agent phase lock poisoned");
            if !guard.phase.is_idle() {
                return Err(AgentError::Busy(format!(
                    "agent \"{}\" already has active work",
                    self.id()
                )));
            }
            let last_turn = match &guard.phase {
                Phase::Idle { last_turn } => *last_turn,
                _ => unreachable!(),
            };
            guard.phase = Phase::Maintenance {
                cancel,
                last_turn,
                wake_requested: false,
            };
        }
        self.inner.idle_watch.send_replace(false);
        let inner = self.inner.clone();
        let join = runtime.spawn(async move { task(signal).await });
        let outcome = join.await;
        // Settlement: restore the idle phase, then re-wake when input arrived
        // during a non-disposed cancellation or while the task ran.
        let (wake, has_pending) = {
            let mut guard = inner.phase.lock().expect("agent phase lock poisoned");
            let (wake_requested, last_turn) = match &guard.phase {
                Phase::Maintenance {
                    wake_requested,
                    last_turn,
                    ..
                } => (*wake_requested, *last_turn),
                _ => (false, 0),
            };
            let cancelled = match &guard.phase {
                Phase::Maintenance { cancel, .. } => cancel.cause(),
                _ => None,
            };
            guard.phase = Phase::Idle { last_turn };
            let disposed = *inner.disposed.lock().expect("agent disposal lock poisoned");
            let wake = wake_requested && !disposed && cancelled != Some(CancelCause::Disposed);
            (
                wake,
                inner.inbox.lock().expect("inbox poisoned").has_pending(),
            )
        };
        inner.idle_watch.send_replace(true);
        if wake && has_pending {
            let guard = inner
                .wake_observers
                .lock()
                .expect("wake observer lock poisoned");
            for observer in guard.iter() {
                observer();
            }
        }
        outcome.map_err(|_| AgentError::Session("maintenance task worker stopped".into()))
    }

    /// Mark the agent running under a driver. This is the seam the future
    /// agent-loop integration uses; it is public because the driver lives in
    /// another crate. Returns an error when the agent is not idle.
    pub fn begin_driver_turn(&self, turn: u64) -> Result<Cancellation, AgentError> {
        let (cancel, signal) = CancelSource::new();
        let mut guard = self.inner.phase.lock().expect("agent phase lock poisoned");
        if !guard.phase.is_idle() {
            return Err(AgentError::Busy(format!(
                "agent \"{}\" already has active work",
                self.id()
            )));
        }
        guard.phase = Phase::Running {
            cancel,
            turn,
            wake_requested: false,
        };
        drop(guard);
        self.inner.idle_watch.send_replace(false);
        self.publish_status();
        Ok(signal)
    }

    /// Release a running phase back to idle after the driver retires.
    /// `last_turn` is the last committed turn number.
    pub fn end_driver_turn(&self, last_turn: u64) {
        let wake_requested = {
            let mut guard = self.inner.phase.lock().expect("agent phase lock poisoned");
            let requested = match &guard.phase {
                Phase::Running { wake_requested, .. } => *wake_requested,
                _ => false,
            };
            guard.phase = Phase::Idle { last_turn };
            requested
        };
        self.inner.idle_watch.send_replace(true);
        self.publish_status();
        if wake_requested && self.inbox_state().has_pending() {
            self.emit_wake();
        }
    }

    fn publish_status(&self) {
        let status = self.status();
        let guard = self
            .inner
            .status_observers
            .lock()
            .expect("status observer lock poisoned");
        for observer in guard.iter() {
            observer(status);
        }
    }

    /// Dispose the agent's scope: abort active work with the `disposed`
    /// cause, mark the scope inactive, and leave the durable log untouched.
    /// Idempotent; registry removal is the registry's own concern.
    pub fn dispose(&self) {
        {
            let mut disposed = self
                .inner
                .disposed
                .lock()
                .expect("agent disposal lock poisoned");
            if *disposed {
                return;
            }
            *disposed = true;
        }
        let _ = self.cancel(CancelCause::Disposed, false);
        self.inner.idle_watch.send_replace(true);
    }
}

/// Lifecycle edge published by the registry, the process-local analogue of
/// the oracle's serial `agent/created` and emit `agent/disposed` dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentLifecycleEdge {
    Created,
    Disposed,
}

/// The live-agent registry (`ctx.agents`). Object identity is the contract:
/// repeated `get` of one live agent returns clones of one `Arc` allocation,
/// so `Arc::ptr_eq` is faithful oracle `===` semantics.
#[derive(Clone, Default)]
pub struct LiveAgentRegistry {
    agents: Arc<RwLock<HashMap<SessionId, Arc<Agent>>>>,
    observers: Arc<Mutex<Vec<Box<dyn Fn(&Arc<Agent>, AgentLifecycleEdge) + Send + Sync>>>>,
}

impl LiveAgentRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert an already-composed agent, mirroring oracle `enter`: the agent
    /// id must match its session id, and one exact id may be live only once.
    /// The created edge is published after insertion commits.
    pub fn register(&self, agent: Arc<Agent>) -> Result<(), AgentError> {
        if agent.is_disposed() {
            return Err(AgentError::InactiveContext);
        }
        {
            let mut guard = self.agents.write().expect("agent registry poisoned");
            if guard.contains_key(&agent.id()) {
                return Err(AgentError::AlreadyRegistered(agent.id()));
            }
            guard.insert(agent.id(), agent.clone());
        }
        self.publish(&agent, AgentLifecycleEdge::Created);
        Ok(())
    }

    /// Compose and register one agent over an already-materialized session in
    /// a single transaction: composition validation failure or a registration
    /// collision leaves nothing published. This is both the fresh-creation
    /// path (new empty session) and the cold-resume activation path (session
    /// reconstructed from persistence): inbox state, turn position, and
    /// header lineage are recovered from the durable log either way.
    pub fn activate(
        &self,
        session: LiveSession,
        options: AgentOptions,
    ) -> Result<Arc<Agent>, AgentError> {
        let agent = Agent::compose(session, options)?;
        self.register(agent.clone())?;
        Ok(agent)
    }

    /// Compose and register with an explicit execution-scope key.
    pub fn activate_with_scope(
        &self,
        session: LiveSession,
        options: AgentOptions,
        scope_key: ScopeKey,
    ) -> Result<Arc<Agent>, AgentError> {
        let agent = Agent::compose_with_scope(session, options, scope_key)?;
        self.register(agent.clone())?;
        Ok(agent)
    }

    /// Look up a live agent. The returned `Arc` is the same allocation on
    /// every lookup of one live registration.
    pub fn get(&self, id: &SessionId) -> Option<Arc<Agent>> {
        self.agents
            .read()
            .expect("agent registry poisoned")
            .get(id)
            .cloned()
    }

    /// All live agents, in no guaranteed order.
    pub fn list(&self) -> Vec<Arc<Agent>> {
        self.agents
            .read()
            .expect("agent registry poisoned")
            .values()
            .cloned()
            .collect()
    }

    /// Dispose and remove one live agent. The agent's scope is disposed
    /// before removal publishes the disposed edge, mirroring the oracle
    /// ordering (driver quiescence, scope unwind, then `agent/disposed`).
    /// Idempotent: removing an absent id returns `None`.
    pub fn dispose(&self, id: &SessionId) -> Option<Arc<Agent>> {
        let agent = self
            .agents
            .write()
            .expect("agent registry poisoned")
            .remove(id);
        if let Some(agent) = &agent {
            agent.dispose();
            self.publish(agent, AgentLifecycleEdge::Disposed);
        }
        agent
    }

    /// Subscribe to lifecycle edges. Created edges fire after insertion;
    /// disposed edges after the agent's own disposal settles.
    pub fn observe_lifecycle(
        &self,
        observer: impl Fn(&Arc<Agent>, AgentLifecycleEdge) + Send + Sync + 'static,
    ) {
        self.observers
            .lock()
            .expect("lifecycle observer lock poisoned")
            .push(Box::new(observer));
    }

    fn publish(&self, agent: &Arc<Agent>, edge: AgentLifecycleEdge) {
        let guard = self
            .observers
            .lock()
            .expect("lifecycle observer lock poisoned");
        for observer in guard.iter() {
            observer(agent, edge);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::events::SESSION_FORMAT_VERSION;
    use dsh_core::session_header::{SessionHeader, SessionOrigin};
    use dsh_prelude::serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn header(id: &str) -> SessionHeader {
        SessionHeader {
            version: SESSION_FORMAT_VERSION,
            id: SessionId::from(id),
            created_at: 1_700_000_000_000,
            is_seeded: false,
            cwd: Some("/tmp".into()),
            parent_session: None,
            origin: None,
            delegation_depth: Some(0),
            agent_preset: None,
        }
    }

    fn session(id: &str) -> LiveSession {
        LiveSession::new(header(id), vec![]).unwrap()
    }

    fn compose(id: &str) -> Arc<Agent> {
        Agent::compose(session(id), AgentOptions::default()).unwrap()
    }

    // ---- identity semantics (oracle: store.get(id)?.agent identity) ----

    #[test]
    fn registry_preserves_object_identity_across_lookups() {
        let registry = LiveAgentRegistry::new();
        let agent = compose("s-1");
        registry.register(agent.clone()).unwrap();
        let first = registry.get(&SessionId::from("s-1")).unwrap();
        let second = registry.get(&SessionId::from("s-1")).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        assert!(Arc::ptr_eq(&first, &agent));
        let listed = registry.list();
        assert_eq!(listed.len(), 1);
        assert!(Arc::ptr_eq(&listed[0], &agent));
    }

    #[test]
    fn registry_rejects_id_collision_and_reattaches_after_disposal() {
        let registry = LiveAgentRegistry::new();
        registry.register(compose("s-1")).unwrap();
        let collision = registry.register(compose("s-1"));
        assert!(matches!(collision, Err(AgentError::AlreadyRegistered(_))));
        // Removal of one exact entry frees the id for a later lifecycle.
        let removed = registry.dispose(&SessionId::from("s-1")).unwrap();
        assert!(removed.is_disposed());
        assert!(registry.get(&SessionId::from("s-1")).is_none());
        registry.register(compose("s-1")).unwrap();
        assert!(registry.get(&SessionId::from("s-1")).is_some());
    }

    #[test]
    fn registry_publishes_created_and_disposed_edges_in_order() {
        let registry = LiveAgentRegistry::new();
        let edges = Arc::new(Mutex::new(Vec::new()));
        let sink = edges.clone();
        registry.observe_lifecycle(move |_agent, edge| {
            sink.lock().unwrap().push(edge);
        });
        registry.register(compose("s-1")).unwrap();
        registry.dispose(&SessionId::from("s-1"));
        assert_eq!(
            *edges.lock().unwrap(),
            vec![AgentLifecycleEdge::Created, AgentLifecycleEdge::Disposed]
        );
    }

    // ---- session binding ----

    #[test]
    fn agent_identity_is_session_identity() {
        let agent = compose("s-9");
        assert_eq!(agent.id(), SessionId::from("s-9"));
        assert_eq!(agent.session().id(), agent.id());
        assert!(!agent.is_subagent());
    }

    #[test]
    fn subagent_origin_is_read_from_the_session_header() {
        let mut subagent_header = header("sub-1");
        subagent_header.origin = Some(SessionOrigin::Subagent);
        let session = LiveSession::new(subagent_header, vec![]).unwrap();
        let agent = Agent::compose(session, AgentOptions::default()).unwrap();
        assert!(agent.is_subagent());
    }

    #[test]
    fn append_event_commits_through_session_validation() {
        let agent = compose("s-2");
        agent
            .append_event(
                "model/selection",
                json!({ "provider": "deepseek", "model": "deepseek-chat" }),
            )
            .unwrap();
        assert_eq!(agent.events().len(), 1);
        assert_eq!(agent.events()[0].kind, "model/selection");
        // Non-surface events forbid surfaceOp, but the agent append path does
        // not weaken validation: invalid lossless JSON is rejected.
        let err = agent
            .append_event("request/header", json!({ "header": { "system": "x" } }))
            .unwrap_err();
        assert!(matches!(err, AgentError::Session(_)));
        assert_eq!(agent.events().len(), 1);
    }

    #[test]
    fn request_header_config_folds_latest_recorded_header() {
        let agent = compose("s-3");
        assert!(agent.request_header().is_none());
        agent
            .append_event(
                "request/header",
                json!({ "header": { "config": { "provider": "deepseek", "model": "deepseek-chat" } }, "reason": "initial" }),
            )
            .unwrap();
        let config = agent.request_header_config().unwrap();
        assert_eq!(config["provider"], "deepseek");
        assert_eq!(config["model"], "deepseek-chat");
    }

    // ---- durable inbox semantics (oracle inbox.ts + projection fold) ----

    #[test]
    fn inject_records_durable_splice_and_notifies_without_waking() {
        let agent = compose("s-4");
        let wakes = Arc::new(AtomicUsize::new(0));
        let counter = wakes.clone();
        agent.observe_wake(move || {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        let inserted = Arc::new(Mutex::new(Vec::new()));
        let sink = inserted.clone();
        agent.observe_inbox(move |notification| {
            if let InboxNotification::Inserted(message) = notification {
                sink.lock().unwrap().push(message.id().to_owned());
            }
        });
        agent
            .inject_user_message("directory changed", "working-directory")
            .unwrap();
        assert_eq!(wakes.load(Ordering::SeqCst), 0);
        let state = agent.inbox_state();
        assert_eq!(state.next_step.len(), 1);
        assert!(state.next_turn.is_empty());
        let message = &state.next_step[0];
        assert_eq!(message.as_value()["role"], "user");
        assert_eq!(message.as_value()["source"]["kind"], "working-directory");
        assert_eq!(
            message.as_value()["content"][0]["text"],
            "directory changed"
        );
        // The splice is durable: one agent/inbox/spliced event committed.
        assert_eq!(agent.events().len(), 1);
        assert_eq!(agent.events()[0].kind, "agent/inbox/spliced");
        assert_eq!(agent.events()[0].data["target"], "next-step");
        assert_eq!(inserted.lock().unwrap().len(), 1);
    }

    #[test]
    fn cold_activation_reconstructs_pending_inbox_from_the_log() {
        let session = session("s-5");
        let warm = Agent::compose(session.clone(), AgentOptions::default()).unwrap();
        warm.inject_user_message("first", "user").unwrap();
        warm.followup(UserMessage::new_text("second", "user"))
            .unwrap();
        drop(warm);
        // Cold activation: a fresh object over the same durable log recovers
        // both lanes exactly where the previous lifecycle left them.
        let cold = Agent::compose(session, AgentOptions::default()).unwrap();
        let state = cold.inbox_state();
        assert_eq!(state.next_step.len(), 1);
        assert_eq!(state.next_turn.len(), 1);
        assert_eq!(state.next_step[0].as_value()["content"][0]["text"], "first");
        assert_eq!(
            state.next_turn[0].as_value()["content"][0]["text"],
            "second"
        );
    }

    #[test]
    fn invalid_persisted_splice_history_fails_composition_loudly() {
        let session = session("s-6");
        session
            .append(dsh_core_session::units::u023a::SessionEventInput {
                kind: "agent/inbox/spliced".into(),
                // start beyond the lane length: exactly the oracle fold's rejection.
                data: json!({ "target": "next-turn", "start": 5, "inserted": [] }),
                surface_op: None,
                source_event_seqs: None,
                ignorable: None,
                time: None,
            })
            .unwrap();
        let err = Agent::compose(session, AgentOptions::default()).unwrap_err();
        assert!(matches!(err, AgentError::InvalidInboxHistory(_)));
        assert!(err.to_string().contains("session seq 0"));
    }

    #[test]
    fn duplicate_message_id_is_rejected_without_committing() {
        let agent = compose("s-7");
        let message = UserMessage::new_text("hello", "user");
        let duplicate = UserMessage::from_value(message.as_value().clone()).unwrap();
        agent.inbox_append(InboxTarget::NextTurn, message).unwrap();
        let before = agent.events().len();
        let err = agent
            .inbox_append(InboxTarget::NextStep, duplicate)
            .unwrap_err();
        assert!(matches!(err, AgentError::InvalidSplice(_)));
        assert!(err.to_string().contains("is already pending"));
        // No durable event committed and the live fold is untouched.
        assert_eq!(agent.events().len(), before);
        assert!(agent.inbox_state().next_step.is_empty());
        assert_eq!(agent.inbox_state().next_turn.len(), 1);
    }

    #[test]
    fn clear_cancels_next_step_before_next_turn() {
        let agent = compose("s-8");
        agent
            .followup(UserMessage::new_text("turn", "user"))
            .unwrap();
        agent.steer(UserMessage::new_text("step", "user")).unwrap();
        agent.cancel(CancelCause::User, false).unwrap();
        assert!(agent.inbox_state().next_turn.is_empty());
        assert!(agent.inbox_state().next_step.is_empty());
        let events = agent.events();
        let kinds: Vec<(&str, &str)> = events
            .iter()
            .filter(|event| event.kind == "agent/inbox/spliced")
            .map(|event| {
                (
                    event.data["target"].as_str().unwrap_or(""),
                    event.data["outcome"].as_str().unwrap_or(""),
                )
            })
            .collect();
        // Insertions first, then the two cancellation splices in oracle order.
        assert_eq!(
            kinds,
            vec![
                ("next-turn", ""),
                ("next-step", ""),
                ("next-step", "canceled"),
                ("next-turn", "canceled"),
            ]
        );
    }

    #[test]
    fn cancel_with_keep_inbox_preserves_pending_work() {
        let agent = compose("s-10");
        agent
            .followup(UserMessage::new_text("kept", "user"))
            .unwrap();
        agent.cancel(CancelCause::User, true).unwrap();
        assert_eq!(agent.inbox_state().next_turn.len(), 1);
    }

    #[test]
    fn splice_marks_removals_canceled_and_notifies_replacement_insertions() {
        let agent = compose("splice-oracle");
        let notifications = Arc::new(Mutex::new(Vec::new()));
        let sink = notifications.clone();
        agent.observe_inbox(move |notification| {
            sink.lock().unwrap().push(notification);
        });
        let first = UserMessage::new_text("first", "user");
        let second = UserMessage::new_text("second", "user");
        let replacement = UserMessage::new_text("replacement", "user");
        agent
            .splice_inbox(InboxTarget::NextTurn, 0, 0, vec![first, second])
            .unwrap();
        let removed = agent
            .splice_inbox(InboxTarget::NextTurn, 1, 1, vec![replacement.clone()])
            .unwrap();

        assert_eq!(removed.len(), 1);
        let events = agent.events();
        let replacement_event = events.last().unwrap();
        assert_eq!(replacement_event.data["outcome"], "canceled");
        let replacement_id = replacement.id().to_owned();
        let removed_id = removed[0].id().to_owned();
        let observed = notifications.lock().unwrap();
        assert!(
            observed
                .iter()
                .any(|notification| matches!(notification, InboxNotification::Discarded(message) if message.id() == removed_id))
        );
        assert!(
            observed
                .iter()
                .any(|notification| matches!(notification, InboxNotification::Inserted(message) if message.id() == replacement_id))
        );
    }

    #[test]
    fn numeric_splice_coordinates_normalize_like_the_oracle() {
        let agent = compose("splice-numeric");
        let first = UserMessage::new_text("first", "user");
        let second = UserMessage::new_text("second", "user");
        agent
            .splice_inbox_numeric(
                InboxTarget::NextTurn,
                f64::NAN,
                f64::NAN,
                vec![first.clone(), second.clone()],
            )
            .unwrap();
        assert_eq!(agent.inbox_state().next_turn.len(), 2);

        let removed = agent
            .splice_inbox_numeric(InboxTarget::NextTurn, -1.0, 1.0, Vec::new())
            .unwrap();
        assert_eq!(removed, vec![second]);
        assert_eq!(agent.inbox_state().next_turn, vec![first]);

        let appended = UserMessage::new_text("appended", "user");
        agent
            .splice_inbox_numeric(
                InboxTarget::NextTurn,
                f64::INFINITY,
                f64::INFINITY,
                vec![appended.clone()],
            )
            .unwrap();
        assert_eq!(agent.inbox_state().next_turn[1], appended);
    }

    #[test]
    fn no_op_splice_does_not_commit_or_notify() {
        let agent = compose("splice-noop");
        let notifications = Arc::new(AtomicUsize::new(0));
        let counter = notifications.clone();
        agent.observe_inbox(move |_| {
            counter.fetch_add(1, Ordering::SeqCst);
        });
        let removed = agent
            .splice_inbox(InboxTarget::NextTurn, 0, 0, Vec::new())
            .unwrap();
        assert!(removed.is_empty());
        assert!(agent.events().is_empty());
        assert_eq!(notifications.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn replace_and_remove_pending_messages_by_identity() {
        let agent = compose("splice-identity");
        let original = UserMessage::new_text("original", "user");
        let replacement = UserMessage::new_text("replacement", "user");
        agent
            .inbox_append(InboxTarget::NextStep, original.clone())
            .unwrap();

        assert!(
            agent
                .replace_inbox_message(original.id(), replacement.clone())
                .unwrap()
        );
        assert!(
            !agent
                .replace_inbox_message(original.id(), UserMessage::new_text("missing", "user"))
                .unwrap()
        );
        assert_eq!(agent.inbox_state().next_step[0].id(), replacement.id());
        assert!(agent.remove_inbox_message(replacement.id()).unwrap());
        assert!(!agent.remove_inbox_message(replacement.id()).unwrap());
        assert!(agent.inbox_state().next_step.is_empty());
    }

    #[test]
    fn claim_takes_next_step_then_one_turn() {
        let agent = compose("s-11");
        agent.steer(UserMessage::new_text("steer", "user")).unwrap();
        agent
            .followup(UserMessage::new_text("first", "user"))
            .unwrap();
        agent
            .followup(UserMessage::new_text("second", "user"))
            .unwrap();
        let claimed = agent.claim_inbox(InboxTarget::NextTurn, 1).unwrap();
        assert_eq!(claimed.len(), 2);
        assert_eq!(claimed[0].as_value()["content"][0]["text"], "steer");
        assert_eq!(claimed[1].as_value()["content"][0]["text"], "first");
        // One queued turn survives for its own turn boundary.
        assert_eq!(agent.inbox_state().next_turn.len(), 1);
    }

    // ---- lifecycle and activation ----

    #[test]
    fn assert_active_rejects_after_disposal_with_fiber_spelling() {
        let agent = compose("s-12");
        assert!(agent.assert_active().is_ok());
        agent.dispose();
        assert!(agent.is_disposed());
        let err = agent.assert_active().unwrap_err();
        assert_eq!(err, AgentError::InactiveContext);
        assert_eq!(err.to_string(), "inactive context");
    }

    #[test]
    fn status_transitions_publish_to_observers() {
        let agent = compose("s-13");
        assert_eq!(agent.status(), AgentRuntimeStatus::Idle);
        let transitions = Arc::new(Mutex::new(Vec::new()));
        let sink = transitions.clone();
        agent.observe_status(move |status| {
            sink.lock().unwrap().push(status);
        });
        agent.begin_driver_turn(1).unwrap();
        assert_eq!(agent.status(), AgentRuntimeStatus::Running);
        assert_eq!(agent.active_turn(), Some(1));
        // A second driver cannot claim the agent.
        assert!(matches!(
            agent.begin_driver_turn(2),
            Err(AgentError::Busy(_))
        ));
        agent.end_driver_turn(1);
        assert_eq!(agent.status(), AgentRuntimeStatus::Idle);
        assert_eq!(agent.active_turn(), None);
        assert_eq!(
            *transitions.lock().unwrap(),
            vec![AgentRuntimeStatus::Running, AgentRuntimeStatus::Idle]
        );
    }

    #[test]
    fn waking_input_after_abort_is_reclassified_to_next_turn() {
        let agent = compose("s-14");
        agent.begin_driver_turn(1).unwrap();
        agent.cancel(CancelCause::User, false).unwrap();
        // Oracle send(): waking input cannot join an aborted activity.
        agent
            .send(
                UserMessage::new_text("late", "user"),
                InboxTarget::NextStep,
                true,
            )
            .unwrap();
        assert_eq!(agent.inbox_state().next_turn.len(), 1);
        assert!(agent.inbox_state().next_step.is_empty());
    }

    #[test]
    fn options_roundtrip_and_validation() {
        let agent = compose("s-15");
        assert!(agent.options().provider.is_none());
        agent
            .set_options(AgentOptions {
                provider: Some("deepseek".into()),
                model: Some("deepseek-chat".into()),
                reasoning_effort: None,
                max_tokens: Some(4096),
            })
            .unwrap();
        assert_eq!(agent.options().model.as_deref(), Some("deepseek-chat"));
        assert!(
            agent
                .set_options(AgentOptions {
                    max_tokens: Some(0),
                    ..AgentOptions::default()
                })
                .is_err()
        );
        // Failed validation did not mutate the live options.
        assert_eq!(agent.options().model.as_deref(), Some("deepseek-chat"));
    }

    #[dsh_prelude::tokio::test]
    async fn maintenance_claims_idle_and_releases_to_wake() {
        let agent = compose("s-16");
        let signal_seen = Arc::new(AtomicUsize::new(0));
        let seen = signal_seen.clone();
        let result = agent
            .run_maintenance(move |signal| {
                seen.fetch_add(1, Ordering::SeqCst);
                async move { signal.cause().is_none() }
            })
            .await;
        assert_eq!(result.unwrap(), true);
        assert_eq!(signal_seen.load(Ordering::SeqCst), 1);
        assert_eq!(agent.status(), AgentRuntimeStatus::Idle);
    }

    #[dsh_prelude::tokio::test]
    async fn when_idle_resolves_after_activity() {
        let agent = compose("s-17");
        agent.begin_driver_turn(1).unwrap();
        let clone = agent.clone();
        let waiter = dsh_prelude::tokio::spawn(async move {
            clone.when_idle().await;
        });
        dsh_prelude::tokio::task::yield_now().await;
        assert!(!waiter.is_finished());
        agent.end_driver_turn(1);
        waiter.await.unwrap();
    }
}

#[cfg(test)]
mod model_selection_tests {
    use super::*;
    use dsh_core::events::SESSION_FORMAT_VERSION;
    use dsh_core::session_header::SessionHeader;
    use dsh_prelude::serde_json::json;

    #[test]
    fn model_current_precedence_recorded_then_header_then_options() {
        let header = SessionHeader {
            version: SESSION_FORMAT_VERSION,
            id: SessionId::from("m-1"),
            created_at: 1,
            is_seeded: false,
            cwd: None,
            parent_session: None,
            origin: None,
            delegation_depth: None,
            agent_preset: None,
        };
        let session = LiveSession::new(header, vec![]).unwrap();
        let agent = Agent::compose(
            session,
            AgentOptions {
                provider: Some("deepseek".into()),
                model: Some("deepseek-chat".into()),
                reasoning_effort: None,
                max_tokens: None,
            },
        )
        .unwrap();
        // Live options supply the route before any recording.
        assert_eq!(agent.model_current().unwrap().model, "deepseek-chat");
        agent
            .append_event(
                "model/selection",
                json!({ "provider": "deepseek", "model": "deepseek-reasoner" }),
            )
            .unwrap();
        assert_eq!(agent.model_current().unwrap().model, "deepseek-reasoner");
    }
}
