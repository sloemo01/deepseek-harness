//! Log-backed session title service, deterministic fallback, and provider
//! contract.
//!
//! Rust port of `packages/session/session-title/src/index.ts`.
//!
//! Cross-lane facades (documented, narrow):
//! - [`TitleEvent`]: the integration layer reduces full session-log events
//!   into the three event shapes this service reads (`user/message`,
//!   `session/title`, `request/header`), including the `dsh-llm` text
//!   extraction for message content.
//! - [`TitleSession`]: the live-session surface the service uses (identity,
//!   liveness, header facts, event append and snapshot).
//! - [`TitleLogger`]: `ctx.logger` warnings.

pub mod live;
pub mod normalize;
pub mod types;

pub use live::*;
pub use normalize::{fallback_session_title, normalize_session_title, truncate_title_utf8};
pub use types::{
    EMPTY_TITLE_INPUT, OptionalSessionSeq, SessionSeq, SessionTitleEventData,
    SessionTitleModelIdentity, SessionTitleProviderId, SessionTitleSnapshot, SessionTitleSource,
    SessionTitleUserMessage, TitleInputState, TitleProjection, session_title_provider_id,
};

use dsh_prelude::{async_trait, tokio};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};

use types::TitleInputState as InputState;

/// Automatic generation cadence owned by a registered provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionTitleAutomaticMode {
    FirstPrompt,
    AllPrompts,
}

/// Rejection of an explicit user title whose text normalizes to empty — the
/// one [`SessionTitleService::rename`] failure that blames the input.
#[derive(Debug, dsh_prelude::thiserror::Error)]
#[error("session title must contain visible characters")]
pub struct SessionTitleInvalidError;

/// Service failure.
#[derive(Debug, dsh_prelude::thiserror::Error)]
#[error("{0}")]
pub struct SessionTitleError(pub String);

/// Reduced session-log event consumed by the title domain. The integration
/// layer projects full session events into this shape; `UserMessage` carries
/// the text extracted with the `'\n'` separator and the source kind string.
#[derive(Debug, Clone, PartialEq)]
pub enum TitleEvent {
    UserMessage {
        seq: SessionSeq,
        source_kind: String,
        text: String,
    },
    Title {
        seq: SessionSeq,
        time: f64,
        data: SessionTitleEventData,
    },
    RequestHeader {
        seq: SessionSeq,
        provider: String,
        model: String,
    },
    /// Every other event; only ordering through seq matters here.
    Other { seq: SessionSeq },
}

impl TitleEvent {
    pub fn seq(&self) -> SessionSeq {
        match self {
            Self::UserMessage { seq, .. }
            | Self::Title { seq, .. }
            | Self::RequestHeader { seq, .. }
            | Self::Other { seq } => *seq,
        }
    }
}

/// Extract one eligible human text message from a reduced session event.
pub fn session_title_user_message_of(event: &TitleEvent) -> Option<SessionTitleUserMessage> {
    let TitleEvent::UserMessage {
        seq,
        source_kind,
        text,
    } = event
    else {
        return None;
    };
    if source_kind != "user" {
        return None;
    }
    if normalize_session_title(text, usize::MAX).is_empty() {
        return None;
    }
    Some(SessionTitleUserMessage {
        seq: *seq,
        text: text.clone(),
    })
}

/// Collect eligible human text messages from a session log, in seq order.
/// The full eligible prefix is only materialized for one provider generation,
/// so it is scanned from the log at execution time rather than retained by
/// the O(1) `titleInput` projection.
pub fn collect_session_title_messages(
    events: &[TitleEvent],
    through_seq: Option<SessionSeq>,
) -> Vec<SessionTitleUserMessage> {
    let mut messages = Vec::new();
    for event in events {
        if through_seq.is_some_and(|bound| event.seq() > bound) {
            break;
        }
        if let Some(message) = session_title_user_message_of(event) {
            messages.push(message);
        }
    }
    messages
}

/// Fold the latest logged title without consulting mutable metadata.
/// Returns the latest immutable title snapshot, or `None`.
pub fn fold_session_title(events: &[TitleEvent]) -> Option<SessionTitleSnapshot> {
    events.iter().rev().find_map(|event| {
        if let TitleEvent::Title { seq, time, data } = event {
            Some(SessionTitleSnapshot {
                title: data.title.clone(),
                message_seqs: data.message_seqs.clone(),
                source: data.source.clone(),
                event_seq: *seq,
                updated_at: *time,
            })
        } else {
            None
        }
    })
}

/// `title` projection fold: latest `session/title` text (last-wins), or
/// `None` before the first title lands.
pub fn title_projection_apply(state: Option<String>, event: &TitleEvent) -> Option<String> {
    match event {
        TitleEvent::Title { data, .. } => Some(data.title.clone()),
        _ => state,
    }
}

/// `titleInput` projection fold (stateVersion 3).
pub fn title_input_apply(state: &InputState, event: &TitleEvent) -> InputState {
    let Some(message) = session_title_user_message_of(event) else {
        return state.clone();
    };
    InputState {
        first: state.first.clone().or(Some(message.clone())),
        count: state.count + 1,
        last_seq: Some(message.seq),
    }
}

/// Narrow cross-lane facade for the live session the service titles.
#[async_trait]
pub trait TitleSession: Send + Sync {
    /// Stable session id.
    fn id(&self) -> String;
    /// Process-local object identity token replacing JavaScript `===` for
    /// trait objects. Implementations must keep this stable for one exact live
    /// object and distinct across independently materialized objects.
    fn object_identity(&self) -> usize;
    /// Reduced event log snapshot.
    fn events(&self) -> Vec<TitleEvent>;
    /// Append a `session/title` event. The oracle's `Session.append` throws
    /// for invalid payloads, detached stores, and append reentrancy; the native
    /// facade exposes that failure rather than swallowing it.
    fn append_title(&self, data: SessionTitleEventData) -> Result<(), SessionTitleError>;
    /// `session.header.isSeeded`.
    fn is_seeded(&self) -> bool;
    /// `session.header.origin`; `'subagent'` suppresses first-prompt scheduling.
    fn origin(&self) -> Option<String>;
    /// Exact current logged main-request route, when one has been recorded.
    fn request_route(&self) -> Option<SessionTitleModelIdentity>;
}

/// Narrow cross-lane facade for the session store liveness check.
pub trait TitleSessionStore: Send + Sync {
    /// Whether the exact session is live in this store.
    fn is_live(&self, session: &Arc<dyn TitleSession>) -> bool;
}

/// Narrow cross-lane facade for `ctx.logger` warnings.
pub trait TitleLogger: Send + Sync {
    fn warn(&self, message: &str);
}

/// Immutable input supplied to one title-provider call.
pub struct SessionTitleProviderRequest {
    /// Live session being titled.
    pub session: Arc<dyn TitleSession>,
    /// All eligible human messages through this generation revision.
    pub messages: Vec<SessionTitleUserMessage>,
    /// Exact current logged main-request route, when one has been recorded.
    pub route: Option<SessionTitleModelIdentity>,
    /// Latest accepted title captured at invocation, including an accepted
    /// fallback whose event may follow the last eligible message.
    pub current_title: Option<SessionTitleSnapshot>,
    /// Cancellation for supersession, disposal, timeout composition, or the
    /// explicit caller.
    pub signal: TitleAbortSignal,
}

/// Provider output before service-owned normalization and log acceptance.
pub struct SessionTitleProviderResult {
    /// Proposed title text.
    pub title: String,
    /// Exact seqs from `request.messages` used by this result.
    pub message_seqs: Vec<SessionSeq>,
    /// Auxiliary LLM route, when generation used a model.
    pub model: Option<SessionTitleModelIdentity>,
}

/// One optional asynchronous title implementation registered with the service.
#[async_trait]
pub trait SessionTitleProvider: Send + Sync {
    /// Stable id of the provider recorded with the title.
    fn id(&self) -> &str;
    /// When new human prompts start automatic generation.
    fn automatic(&self) -> SessionTitleAutomaticMode;
    /// Produce one title revision.
    async fn generate(
        &self,
        request: SessionTitleProviderRequest,
    ) -> Result<SessionTitleProviderResult, String>;
}

/// Narrow cancellation facade over the composite abort graph the TypeScript
/// implementation builds with `AbortSignal.any`.
#[derive(Clone, Default)]
pub struct TitleAbortSignal {
    aborted: Arc<AtomicBool>,
    notify: Arc<tokio::sync::Notify>,
}

impl TitleAbortSignal {
    pub fn aborted(&self) -> bool {
        self.aborted.load(AtomicOrdering::SeqCst)
    }

    pub fn abort(&self) {
        self.aborted.store(true, AtomicOrdering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn throw_if_aborted(&self) -> Result<(), SessionTitleError> {
        if self.aborted() {
            return Err(SessionTitleError("title generation aborted".to_string()));
        }
        Ok(())
    }

    /// Composite of several signals: aborts when any source aborts.
    pub fn any(sources: &[TitleAbortSignal]) -> TitleAbortSignal {
        let composite = TitleAbortSignal::default();
        if sources.iter().any(TitleAbortSignal::aborted) {
            composite.abort();
            return composite;
        }
        for source in sources {
            let source = source.clone();
            let composite = composite.clone();
            tokio::spawn(async move {
                loop {
                    if source.aborted() {
                        composite.abort();
                        return;
                    }
                    source.notify.notified().await;
                }
            });
        }
        composite
    }
}

/// Required deterministic fallback and accepted-title limits.
#[derive(Debug, Clone, Copy)]
pub struct SessionTitleConfig {
    /// Maximum whitespace-delimited words in the built-in fallback.
    pub fallback_max_words: usize,
    /// Maximum UTF-8 bytes in the built-in fallback.
    pub fallback_max_bytes: usize,
    /// Maximum UTF-8 bytes in any accepted title.
    pub max_title_bytes: usize,
}

impl SessionTitleConfig {
    pub fn validate(&self) -> Result<(), SessionTitleError> {
        for (name, value) in [
            ("fallbackMaxWords", self.fallback_max_words),
            ("fallbackMaxBytes", self.fallback_max_bytes),
            ("maxTitleBytes", self.max_title_bytes),
        ] {
            if value == 0 {
                return Err(SessionTitleError(format!(
                    "session-title: {name} must be a positive integer"
                )));
            }
        }
        if self.fallback_max_bytes > self.max_title_bytes {
            return Err(SessionTitleError(
                "session-title: fallbackMaxBytes must not exceed maxTitleBytes".to_string(),
            ));
        }
        Ok(())
    }
}

/// Automatic work waiting for the matching main-request header.
#[derive(Clone)]
struct PendingAutomaticWork {
    revision: u64,
    through_seq: SessionSeq,
}

/// Provider call currently allowed to commit for one session.
struct ActiveProviderWork {
    revision: u64,
    through_seq: SessionSeq,
    controller: TitleAbortSignal,
    signal: TitleAbortSignal,
    registration_id: u64,
}

/// Mutable concurrency state scoped to one live session.
#[derive(Default)]
struct SessionTitleWorkState {
    revision: u64,
    pending: Option<PendingAutomaticWork>,
    active_revision: Option<u64>,
}

struct Registration {
    provider: Arc<dyn SessionTitleProvider>,
    id: u64,
    closing: AtomicBool,
}

/// Log-backed title fold plus asynchronous fallback generation.
///
/// The Rust port keeps the TypeScript service's externally visible contract:
/// deterministic fallback derivation, single optional provider with
/// supersession, user-rename pinning, and durable `session/title` appends.
/// Scheduling hooks (`on_user_message`, `on_request_header`,
/// `on_main_request`) are invoked by the integration layer from the cordis
/// event wiring the host owns.
pub struct SessionTitleService {
    config: SessionTitleConfig,
    store: Arc<dyn TitleSessionStore>,
    logger: Arc<dyn TitleLogger>,
    registration: Mutex<Option<Arc<Registration>>>,
    next_registration_id: Mutex<u64>,
    work: Mutex<HashMap<String, SessionTitleWorkState>>,
    work_signals: Mutex<HashMap<String, Arc<Mutex<Option<ActiveProviderWork>>>>>,
    lifetime: TitleAbortSignal,
}

impl SessionTitleService {
    pub fn new(
        config: SessionTitleConfig,
        store: Arc<dyn TitleSessionStore>,
        logger: Arc<dyn TitleLogger>,
    ) -> Result<Arc<Self>, SessionTitleError> {
        config.validate()?;
        Ok(Arc::new(Self {
            config,
            store,
            logger,
            registration: Mutex::new(None),
            next_registration_id: Mutex::new(1),
            work: Mutex::new(HashMap::new()),
            work_signals: Mutex::new(HashMap::new()),
            lifetime: TitleAbortSignal::default(),
        }))
    }

    /// Service disposal: aborts every active and pending revision.
    pub fn dispose(&self) {
        self.lifetime.abort();
        if let Some(registration) = self
            .registration
            .lock()
            .expect("registration poisoned")
            .as_ref()
        {
            registration.closing.store(true, AtomicOrdering::SeqCst);
        }
        let signals = self.work_signals.lock().expect("work poisoned");
        for cell in signals.values() {
            if let Some(active) = cell.lock().expect("active poisoned").as_ref() {
                active.controller.abort();
            }
        }
    }

    fn assert_service_active(&self) -> Result<(), SessionTitleError> {
        if self.lifetime.aborted() {
            return Err(SessionTitleError(
                "session-title service disposed".to_string(),
            ));
        }
        Ok(())
    }

    fn service_active(&self) -> bool {
        !self.lifetime.aborted()
    }

    /// Read the latest folded title from one live or replayed session.
    pub fn get(&self, session: &Arc<dyn TitleSession>) -> Option<SessionTitleSnapshot> {
        fold_session_title(&session.events())
    }

    /// Accept an explicit user title. Appends a `session/title` event with the
    /// `user` source, which pins the title: in-flight automatic generation is
    /// superseded and later user messages schedule none.
    pub fn rename(
        &self,
        session: &Arc<dyn TitleSession>,
        title: &str,
    ) -> Result<SessionTitleSnapshot, SessionTitleError> {
        self.assert_service_active()?;
        if !self.store.is_live(session) {
            return Err(SessionTitleError(format!(
                "session \"{}\" is not live in this store",
                session.id()
            )));
        }
        let normalized = normalize_session_title(title, self.config.max_title_bytes);
        if normalized.is_empty() {
            return Err(SessionTitleError(format!(
                "session title must contain visible characters: {title}"
            )));
        }
        self.supersede(&session.id());
        session.append_title(SessionTitleEventData {
            title: normalized,
            message_seqs: Vec::new(),
            source: SessionTitleSource::User,
        })?;
        self.get(session)
            .ok_or_else(|| SessionTitleError("renamed title failed to fold".to_string()))
    }

    /// Validate and normalize provider output against the supplied message
    /// snapshot, mirroring `validateResult` exactly.
    pub fn validate_result(
        &self,
        result: &SessionTitleProviderResult,
        messages: &[SessionTitleUserMessage],
    ) -> Result<SessionTitleProviderResult, SessionTitleError> {
        let title = normalize_session_title(&result.title, self.config.max_title_bytes);
        if title.is_empty() {
            return Err(SessionTitleError(
                "session-title provider returned an empty title".to_string(),
            ));
        }
        if result.message_seqs.is_empty() {
            return Err(SessionTitleError(
                "session-title provider must identify at least one source message seq".to_string(),
            ));
        }
        let order: HashMap<SessionSeq, usize> = messages
            .iter()
            .enumerate()
            .map(|(index, message)| (message.seq, index))
            .collect();
        let mut message_seqs = Vec::new();
        let mut previous: i64 = -1;
        for seq in &result.message_seqs {
            let index = order.get(seq);
            match index {
                Some(index) if (*index as i64) > previous => {
                    message_seqs.push(*seq);
                    previous = *index as i64;
                }
                _ => {
                    return Err(SessionTitleError(
                        "session-title provider messageSeqs must be unique, ordered seqs from the request"
                            .to_string(),
                    ));
                }
            }
        }
        if let Some(model) = &result.model {
            if model.provider.is_empty() || model.model.is_empty() {
                return Err(SessionTitleError(
                    "session-title provider result model must contain non-empty provider and model strings"
                        .to_string(),
                ));
            }
        }
        Ok(SessionTitleProviderResult {
            title,
            message_seqs,
            model: result.model.clone(),
        })
    }

    /// Register the sole optional title provider. A replacement may register
    /// once disposal of the predecessor has started; the closing provider's
    /// late results never commit.
    pub fn register(
        &self,
        provider: Arc<dyn SessionTitleProvider>,
    ) -> Result<SessionTitleRegistrationDisposer, SessionTitleError> {
        if provider.id().is_empty() {
            return Err(SessionTitleError(
                "session-title provider id must be a non-empty string".to_string(),
            ));
        }
        let mut slot = self.registration.lock().expect("registration poisoned");
        if let Some(existing) = slot.as_ref() {
            if !existing.closing.load(AtomicOrdering::SeqCst) {
                return Err(SessionTitleError(format!(
                    "session-title provider \"{}\" is already registered",
                    existing.provider.id()
                )));
            }
        }
        let mut ids = self.next_registration_id.lock().expect("ids poisoned");
        let id = *ids;
        *ids += 1;
        let registration = Arc::new(Registration {
            provider,
            id,
            closing: AtomicBool::new(false),
        });
        *slot = Some(registration.clone());
        drop(ids);
        drop(slot);
        Ok(SessionTitleRegistrationDisposer { registration })
    }

    fn registration(&self) -> Option<Arc<Registration>> {
        self.registration
            .lock()
            .expect("registration poisoned")
            .clone()
    }

    /// Abort older active work and reserve the next session-local revision.
    fn supersede(&self, session_id: &str) -> u64 {
        let mut work = self.work.lock().expect("work poisoned");
        let state = work.entry(session_id.to_string()).or_default();
        state.pending = None;
        state.revision += 1;
        let revision = state.revision;
        if let Some(cell) = self
            .work_signals
            .lock()
            .expect("signals poisoned")
            .get(session_id)
        {
            if let Some(active) = cell.lock().expect("active poisoned").as_ref() {
                active.controller.abort();
            }
        }
        revision
    }

    /// Execute and accept one current provider revision: the shared tail of
    /// automatic and explicit generation.
    pub async fn run_provider(
        &self,
        session: Arc<dyn TitleSession>,
        registration: Arc<Registration>,
        revision: u64,
        through_seq: SessionSeq,
        route: Option<SessionTitleModelIdentity>,
        upstream: Option<TitleAbortSignal>,
    ) -> Result<Option<SessionTitleSnapshot>, SessionTitleError> {
        self.assert_service_active()?;
        self.ensure_fallback(&session).await?;
        let events = session.events();
        let messages = collect_session_title_messages(&events, Some(through_seq));
        let current_title = fold_session_title(&events);
        let controller = TitleAbortSignal::default();
        let mut sources = vec![controller.clone(), self.lifetime.clone()];
        if let Some(upstream) = upstream {
            sources.push(upstream);
        }
        let signal = TitleAbortSignal::any(&sources);
        {
            let cell = self
                .work_signals
                .lock()
                .expect("signals poisoned")
                .entry(session.id())
                .or_insert_with(|| Arc::new(Mutex::new(None)))
                .clone();
            *cell.lock().expect("active poisoned") = Some(ActiveProviderWork {
                revision,
                through_seq,
                controller: controller.clone(),
                signal: signal.clone(),
                registration_id: registration.id,
            });
        }
        let result = registration
            .provider
            .generate(SessionTitleProviderRequest {
                session: session.clone(),
                messages: messages.clone(),
                route,
                current_title,
                signal: signal.clone(),
            })
            .await;
        {
            // Publish completion before acceptance; a stale revision never commits.
            let cell = self
                .work_signals
                .lock()
                .expect("signals poisoned")
                .get(&session.id())
                .cloned();
            if let Some(cell) = cell {
                let mut guard = cell.lock().expect("active poisoned");
                if guard.as_ref().is_some_and(|active| {
                    active.revision == revision && active.registration_id == registration.id
                }) {
                    *guard = None;
                }
            }
        }
        signal.throw_if_aborted()?;
        self.assert_current(&session, &registration, revision)?;
        let result = result.map_err(SessionTitleError)?;
        let accepted = self.validate_result(&result, &messages)?;
        session.append_title(SessionTitleEventData {
            title: accepted.title,
            message_seqs: accepted.message_seqs,
            source: SessionTitleSource::Provider {
                provider: registration.provider.id().to_string(),
                model: accepted.model,
            },
        })?;
        Ok(self.get(&session))
    }

    /// Fail a completion whose provider, revision, session, or signal is stale.
    fn assert_current(
        &self,
        session: &Arc<dyn TitleSession>,
        registration: &Arc<Registration>,
        revision: u64,
    ) -> Result<(), SessionTitleError> {
        self.assert_service_active()?;
        if !self.store.is_live(session) {
            return Err(SessionTitleError(
                "session title generation state changed without cancellation".to_string(),
            ));
        }
        let current = self.registration();
        if current.as_ref().map(|current| current.id) != Some(registration.id) {
            return Err(SessionTitleError(
                "session title generation state changed without cancellation".to_string(),
            ));
        }
        let work = self.work.lock().expect("work poisoned");
        if work.get(&session.id()).map(|state| state.revision) != Some(revision) {
            return Err(SessionTitleError(
                "session title generation state changed without cancellation".to_string(),
            ));
        }
        Ok(())
    }

    /// Derive and append the deterministic fallback title over whatever
    /// stands. An underivable fallback (empty after the caps) appends nothing.
    pub fn append_fallback(
        &self,
        session: &Arc<dyn TitleSession>,
        first: &SessionTitleUserMessage,
    ) -> Result<(), SessionTitleError> {
        let title = fallback_session_title(
            &first.text,
            self.config.fallback_max_words,
            self.config.fallback_max_bytes,
        );
        if title.is_empty() {
            return Ok(());
        }
        session.append_title(SessionTitleEventData {
            title,
            message_seqs: vec![first.seq],
            source: SessionTitleSource::Fallback,
        })
    }

    /// Create the first deterministic fallback if the session still lacks a title.
    pub async fn ensure_fallback(
        &self,
        session: &Arc<dyn TitleSession>,
    ) -> Result<Option<SessionTitleSnapshot>, SessionTitleError> {
        self.assert_service_active()?;
        if let Some(current) = self.get(session) {
            return Ok(Some(current));
        }
        let first = self.title_input_of(session).first.clone();
        let Some(first) = first else {
            return Ok(None);
        };
        let title = fallback_session_title(
            &first.text,
            self.config.fallback_max_words,
            self.config.fallback_max_bytes,
        );
        if title.is_empty() {
            return Ok(None);
        }
        if !self.store.is_live(session) {
            return Err(SessionTitleError(format!(
                "session \"{}\" is not live in this store",
                session.id()
            )));
        }
        if let Some(accepted) = self.get(session) {
            return Ok(Some(accepted));
        }
        session.append_title(SessionTitleEventData {
            title,
            message_seqs: vec![first.seq],
            source: SessionTitleSource::Fallback,
        })?;
        Ok(self.get(session))
    }

    /// The O(1) `titleInput` projection read: the integration layer maintains
    /// the fold with [`title_input_apply`]; until then the service derives the
    /// same value from the event snapshot.
    pub fn title_input_of(&self, session: &Arc<dyn TitleSession>) -> InputState {
        let mut state = EMPTY_TITLE_INPUT;
        for event in session.events() {
            state = title_input_apply(&state, &event);
        }
        state
    }

    /// Explicitly retry the registered provider, or materialize the built-in
    /// fallback when no provider is registered.
    pub async fn refresh(
        &self,
        session: Arc<dyn TitleSession>,
    ) -> Result<Option<SessionTitleSnapshot>, SessionTitleError> {
        self.assert_service_active()?;
        if !self.store.is_live(&session) {
            return Err(SessionTitleError(format!(
                "session \"{}\" is not live in this store",
                session.id()
            )));
        }
        let registration = self.registration();
        let input = self.title_input_of(&session);
        let closing = registration
            .as_ref()
            .is_none_or(|registration| registration.closing.load(AtomicOrdering::SeqCst));
        if registration.is_none() || closing || input.last_seq.is_none() {
            // Explicit refresh is the unpin even without a provider: a standing
            // user title must not short-circuit ensureFallback into a no-op.
            let current = self.get(&session);
            if current
                .as_ref()
                .is_some_and(|c| c.source == SessionTitleSource::User)
            {
                if let Some(first) = input.first.clone() {
                    self.append_fallback(&session, &first)?;
                    return Ok(self.get(&session));
                }
            }
            return self.ensure_fallback(&session).await;
        }
        let registration = registration.expect("checked above");
        let revision = self.supersede(&session.id());
        let route = session.request_route();
        self.run_provider(
            session,
            registration,
            revision,
            input.last_seq.expect("checked above"),
            route,
            None,
        )
        .await
    }

    /// `user/message` hook: schedule current-provider work; activation-time
    /// messages only request the fallback. Returns the pending revision the
    /// integration layer pairs with the next request header, when scheduled.
    pub fn on_user_message(
        &self,
        session: &Arc<dyn TitleSession>,
        seq: SessionSeq,
    ) -> Option<(u64, SessionSeq)> {
        if !self.service_active() {
            return None;
        }
        // A user rename pins the title: no automatic revision may override it.
        if self
            .get(session)
            .is_some_and(|snapshot| snapshot.source == SessionTitleSource::User)
        {
            return None;
        }
        let registration = self.registration()?;
        if registration.closing.load(AtomicOrdering::SeqCst) {
            return None;
        }
        let count = self.title_input_of(session).count;
        let is_first_prompt = !session.is_seeded()
            && session.origin().as_deref() != Some("subagent")
            && count == 1
            && self.get(session).is_none();
        let should_schedule = registration.provider.automatic()
            == SessionTitleAutomaticMode::AllPrompts
            || (registration.provider.automatic() == SessionTitleAutomaticMode::FirstPrompt
                && is_first_prompt);
        if !should_schedule {
            return None;
        }
        let revision = self.supersede(&session.id());
        let mut work = self.work.lock().expect("work poisoned");
        let state = work.entry(session.id()).or_default();
        state.pending = Some(PendingAutomaticWork {
            revision,
            through_seq: seq,
        });
        Some((revision, seq))
    }

    /// `request/header` hook: consume pending automatic work once its exact
    /// main-request route is logged. Returns the activation inputs for the
    /// integration layer to drive [`Self::run_provider`].
    pub fn on_request_header(
        &self,
        session: &Arc<dyn TitleSession>,
        header_seq: SessionSeq,
    ) -> Option<(u64, SessionSeq)> {
        if !self.service_active() {
            return None;
        }
        let mut work = self.work.lock().expect("work poisoned");
        let state = work.get_mut(&session.id())?;
        let pending = state.pending.clone()?;
        if pending.through_seq >= header_seq {
            return None;
        }
        state.pending = None;
        Some((pending.revision, pending.through_seq))
    }

    /// `session/disposed` hook: abort active work and drop session state.
    pub fn on_session_disposed(&self, session_id: &str) {
        if let Some(cell) = self
            .work_signals
            .lock()
            .expect("signals poisoned")
            .get(session_id)
        {
            if let Some(active) = cell.lock().expect("active poisoned").as_ref() {
                active.controller.abort();
            }
        }
        self.work.lock().expect("work poisoned").remove(session_id);
    }
}

/// Exact disposer mirroring the TypeScript effect disposal: closing starts
/// immediately and late results never commit.
pub struct SessionTitleRegistrationDisposer {
    registration: Arc<Registration>,
}

impl SessionTitleRegistrationDisposer {
    pub fn dispose(&self) {
        self.registration
            .closing
            .store(true, AtomicOrdering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestSession {
        id: String,
        events: Mutex<Vec<TitleEvent>>,
        next_seq: Mutex<u64>,
    }

    impl TestSession {
        fn new(id: &str) -> Arc<Self> {
            Arc::new(Self {
                id: id.to_string(),
                events: Mutex::new(Vec::new()),
                next_seq: Mutex::new(1),
            })
        }

        fn push_user(self: &Arc<Self>, text: &str) {
            let mut seq = self.next_seq.lock().expect("seq");
            let events_len = self.events.lock().expect("events").len();
            let _ = events_len;
            self.events
                .lock()
                .expect("events")
                .push(TitleEvent::UserMessage {
                    seq: *seq,
                    source_kind: "user".to_string(),
                    text: text.to_string(),
                });
            *seq += 1;
        }
    }

    #[async_trait]
    impl TitleSession for TestSession {
        fn id(&self) -> String {
            self.id.clone()
        }
        fn object_identity(&self) -> usize {
            self as *const Self as usize
        }
        fn events(&self) -> Vec<TitleEvent> {
            self.events.lock().expect("events").clone()
        }
        fn append_title(&self, data: SessionTitleEventData) -> Result<(), SessionTitleError> {
            let mut seq = self.next_seq.lock().expect("seq");
            self.events.lock().expect("events").push(TitleEvent::Title {
                seq: *seq,
                time: 0.0,
                data,
            });
            *seq += 1;
            Ok(())
        }
        fn is_seeded(&self) -> bool {
            false
        }
        fn origin(&self) -> Option<String> {
            None
        }
        fn request_route(&self) -> Option<SessionTitleModelIdentity> {
            None
        }
    }

    struct LiveStore;
    impl TitleSessionStore for LiveStore {
        fn is_live(&self, _session: &Arc<dyn TitleSession>) -> bool {
            true
        }
    }

    struct WarnLog;
    impl TitleLogger for WarnLog {
        fn warn(&self, _message: &str) {}
    }

    fn service() -> Arc<SessionTitleService> {
        SessionTitleService::new(
            SessionTitleConfig {
                fallback_max_words: 8,
                fallback_max_bytes: 200,
                max_title_bytes: 400,
            },
            Arc::new(LiveStore),
            Arc::new(WarnLog),
        )
        .expect("config")
    }

    #[test]
    fn fold_finds_latest_title() {
        let events = vec![
            TitleEvent::Title {
                seq: 3,
                time: 10.0,
                data: SessionTitleEventData {
                    title: "first".to_string(),
                    message_seqs: vec![1],
                    source: SessionTitleSource::Fallback,
                },
            },
            TitleEvent::Other { seq: 4 },
            TitleEvent::Title {
                seq: 5,
                time: 20.0,
                data: SessionTitleEventData {
                    title: "latest".to_string(),
                    message_seqs: vec![],
                    source: SessionTitleSource::User,
                },
            },
        ];
        let snapshot = fold_session_title(&events).expect("snapshot");
        assert_eq!(snapshot.title, "latest");
        assert_eq!(snapshot.event_seq, 5);
        assert_eq!(snapshot.updated_at, 20.0);
    }

    #[test]
    fn collects_eligible_messages_through_watermark() {
        let events = vec![
            TitleEvent::UserMessage {
                seq: 1,
                source_kind: "user".to_string(),
                text: "hello".to_string(),
            },
            TitleEvent::UserMessage {
                seq: 2,
                source_kind: "system".to_string(),
                text: "not eligible".to_string(),
            },
            TitleEvent::UserMessage {
                seq: 3,
                source_kind: "user".to_string(),
                text: "world".to_string(),
            },
        ];
        let all = collect_session_title_messages(&events, None);
        assert_eq!(all.len(), 2);
        let bounded = collect_session_title_messages(&events, Some(1));
        assert_eq!(bounded.len(), 1);
        assert_eq!(bounded[0].text, "hello");
    }

    #[tokio::test]
    async fn rename_pins_and_fallback_unpins() {
        let service = service();
        let session = TestSession::new("s1");
        session.push_user("fix the flaky test");
        let session: Arc<dyn TitleSession> = session;
        let snapshot = service.rename(&session, "  My Title  ").expect("rename");
        assert_eq!(snapshot.title, "My Title");
        assert_eq!(snapshot.source, SessionTitleSource::User);
        // Automatic scheduling stops after a user rename.
        assert!(service.on_user_message(&session, 1).is_none());
        // Explicit refresh re-derives the fallback over the pin.
        let refreshed = service
            .refresh(session.clone())
            .await
            .expect("refresh")
            .expect("title");
        assert_eq!(refreshed.source, SessionTitleSource::Fallback);
        assert_eq!(refreshed.title, "fix the flaky test");
    }

    #[tokio::test]
    async fn fallback_derivation_on_first_message() {
        let service = service();
        let session = TestSession::new("s2");
        session.push_user("alpha beta gamma");
        let session: Arc<dyn TitleSession> = session;
        let snapshot = service
            .ensure_fallback(&session)
            .await
            .expect("fallback")
            .expect("some");
        assert_eq!(snapshot.title, "alpha beta gamma");
        assert_eq!(snapshot.message_seqs, vec![1]);
    }

    #[test]
    fn validate_result_reorders_and_rejects() {
        let service = service();
        let messages = vec![
            SessionTitleUserMessage {
                seq: 2,
                text: "a".to_string(),
            },
            SessionTitleUserMessage {
                seq: 5,
                text: "b".to_string(),
            },
        ];
        let ok = service.validate_result(
            &SessionTitleProviderResult {
                title: "  Title  ".to_string(),
                message_seqs: vec![2, 5],
                model: None,
            },
            &messages,
        );
        assert!(ok.is_ok());
        let bad = service.validate_result(
            &SessionTitleProviderResult {
                title: "Title".to_string(),
                message_seqs: vec![5, 2],
                model: None,
            },
            &messages,
        );
        assert!(bad.is_err());
        let unknown = service.validate_result(
            &SessionTitleProviderResult {
                title: "Title".to_string(),
                message_seqs: vec![9],
                model: None,
            },
            &messages,
        );
        assert!(unknown.is_err());
    }
}
