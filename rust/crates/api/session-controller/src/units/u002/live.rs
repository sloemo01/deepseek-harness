//! Native live-Agent adapters for API Session activation.
//!
//! The adapter preserves the oracle's object-identity contract: one live
//! registry entry yields one `Arc<Agent>`, and this module's cache yields one
//! `Arc<LiveAgentFacade>` for that exact allocation. Persistence-backed Hosts
//! construct, observe, repair, and resume durable Sessions through
//! [`SessionPersistenceRuntime`]; the legacy in-memory constructor remains for
//! tests and embeddings that deliberately materialize Sessions elsewhere.
//! Projection-registry computation and Cordis scoped-world setup remain
//! explicit neighboring-lane gaps.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex, RwLock, Weak};

use dsh_core::events::{EventEnvelope, SESSION_FORMAT_VERSION};
use dsh_core::ids::{MAX_SAFE_INTEGER, SessionId as CoreSessionId, SessionLogOffset, SessionSeq};
use dsh_core::session_header::{
    SessionHeader as CoreSessionHeader, SessionOrigin as CoreSessionOrigin,
    needs_inherited_seed_marker, validate_inherited_cut,
};
use dsh_core_agent::units::u031b::{AgentOptions, AgentRuntimeStatus};
use dsh_core_agent::{
    Agent, AgentError, AgentLifecycleEdge, CancelCause, LiveAgentRegistry, UserMessage,
};
use dsh_core_scope::units::u041a::ScopeKey;
use dsh_core_session::units::u023a::{LiveSession, SessionStore};
use dsh_fs_fs::FileSystem;
use dsh_prelude::async_trait;
use dsh_prelude::serde_json::{Value, json};
use dsh_session_session_persistence::{
    ParentForkSource, SessionInspection, SessionPersistenceRuntime, SessionPersistenceRuntimeError,
};
use dsh_session_session_projection::units::u038a::{
    ProjectionEvent, ProjectionRegistry, SessionView,
};

use crate::units::u002::agent::{
    AgentCompositionRequest, AgentFacade, AgentHostFacade, AgentServiceFailure, ObserveFailure,
    SessionObservation,
};
use crate::units::u002::commands::{
    CommandAgentFacade, CommandAgentResolver, CommandInboxSnapshot, CommandQueuedMessage,
};
use crate::units::u002::composer::{AgentTurnComposer, TurnCompositionServices};
use crate::units::u002::error::RemoteError;
use crate::units::u002::presets::LiveAgentPresetRegistryFacade;
use crate::units::u002::wire::{
    JsonMap, ModelSelection, SessionOrigin, SessionProjectionBaseline, SessionWireEvent,
    SessionWireHeader,
};

/// Convert a core Session header into the exact browser wire shape.
pub fn core_header_to_wire(header: &CoreSessionHeader) -> SessionWireHeader {
    SessionWireHeader {
        version: i64::from(header.version),
        id: header.id.as_str().to_owned(),
        created_at: header.created_at as i64,
        cwd: header.cwd.clone(),
        parent_session: header
            .parent_session
            .as_ref()
            .map(|id| id.as_str().to_owned()),
        is_seeded: header.is_seeded,
        origin: header.origin.map(|origin| match origin {
            CoreSessionOrigin::Subagent => SessionOrigin::Subagent,
        }),
        delegation_depth: header.delegation_depth.map(|depth| depth as i64),
        agent_preset: header.agent_preset.clone(),
    }
}

/// Convert a core event envelope into the exact browser wire shape.
pub fn core_event_to_wire(event: &EventEnvelope) -> SessionWireEvent {
    SessionWireEvent {
        event_type: event.kind.clone(),
        seq: event.seq.get() as i64,
        time: event.time,
        data: event.data.clone(),
        ignorable: event.ignorable,
        source_event_seqs: event.source_event_seqs.clone(),
        surface_op: event.surface_op.clone(),
    }
}

/// Convert one wire event back into the core envelope, validating the numeric
/// boundary without interpreting owner-domain payload data.
pub fn wire_event_to_core(event: &SessionWireEvent) -> Result<EventEnvelope, String> {
    if event.seq < 0 {
        return Err(format!(
            "session event seq {} must be non-negative",
            event.seq
        ));
    }
    if event.time.unsigned_abs() > MAX_SAFE_INTEGER {
        return Err("session event time must be a safe integer".into());
    }
    let seq = SessionSeq::try_from(event.seq as u64).map_err(str::to_owned)?;
    Ok(EventEnvelope {
        kind: event.event_type.clone(),
        seq,
        time: event.time,
        data: event.data.clone(),
        ignorable: event.ignorable,
        surface_op: event.surface_op.clone(),
        source_event_seqs: event.source_event_seqs.clone(),
    })
}

/// API Session facade over the identity-bearing live Agent object.
pub struct LiveAgentFacade {
    agent: Arc<Agent>,
    composer: Option<Arc<AgentTurnComposer>>,
}

impl LiveAgentFacade {
    fn new(agent: Arc<Agent>, composer: Option<Arc<AgentTurnComposer>>) -> Self {
        Self { agent, composer }
    }

    /// The exact underlying live Agent object.
    pub fn agent(&self) -> Arc<Agent> {
        self.agent.clone()
    }

    /// The composed production turn driver, when present.
    pub fn turn_composer(&self) -> Option<Arc<AgentTurnComposer>> {
        self.composer.clone()
    }

    fn require_composed(&self) -> Result<(), String> {
        self.composer
            .is_some()
            .then_some(())
            .ok_or_else(|| "agent has no production turn composition services".into())
    }
}

impl CommandAgentFacade for LiveAgentFacade {
    fn id(&self) -> String {
        self.agent.id().as_str().to_owned()
    }

    fn header(&self) -> SessionWireHeader {
        core_header_to_wire(&self.agent.header())
    }

    fn status(&self) -> String {
        <Self as AgentFacade>::status(self)
    }

    fn session_events(&self) -> Vec<SessionWireEvent> {
        <Self as AgentFacade>::events(self)
    }

    fn inherited_event_count(&self) -> usize {
        <Self as AgentFacade>::inherited_event_count(self)
    }

    fn current_model(&self) -> Option<ModelSelection> {
        self.agent.model_current().map(|selection| ModelSelection {
            provider: selection.provider,
            model: selection.model,
            reasoning_effort: selection.reasoning_effort,
        })
    }

    fn select_model(&self, selection: &ModelSelection) -> Result<(), String> {
        let mut data = dsh_prelude::serde_json::Map::new();
        data.insert("provider".into(), selection.provider.clone().into());
        data.insert("model".into(), selection.model.clone().into());
        if let Some(effort) = &selection.reasoning_effort {
            data.insert("reasoningEffort".into(), effort.clone().into());
        }
        self.agent
            .append_event("model/selection", Value::Object(data))
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn inbox_snapshot(&self) -> CommandInboxSnapshot {
        let state = self.agent.inbox_state();
        let convert = |messages: &[UserMessage]| {
            messages
                .iter()
                .map(|message| CommandQueuedMessage {
                    id: message.id().to_owned(),
                    raw: message.as_value().clone(),
                })
                .collect()
        };
        CommandInboxSnapshot {
            next_turn: convert(&state.next_turn),
            next_step: convert(&state.next_step),
        }
    }

    fn run_maintenance(
        &self,
        operation: &mut dyn FnMut() -> crate::units::u002::error::RemoteResult<
            crate::units::u002::wire::SessionPromptValue,
        >,
    ) -> crate::units::u002::error::RemoteResult<crate::units::u002::wire::SessionPromptValue> {
        operation()
    }

    fn followup(&self, message: Value) -> Result<(), String> {
        self.require_composed()?;
        let message = UserMessage::from_value(message).map_err(|error| error.to_string())?;
        self.agent
            .followup(message)
            .map_err(|error| error.to_string())
    }

    fn steer(&self, message: Value) -> Result<(), String> {
        self.require_composed()?;
        let message = UserMessage::from_value(message).map_err(|error| error.to_string())?;
        self.agent.steer(message).map_err(|error| error.to_string())
    }

    fn replace_inbox(&self, item_id: &str, content: Vec<Value>) -> Result<(), String> {
        let state = self.agent.inbox_state();
        for lane in [&state.next_turn, &state.next_step] {
            if let Some(position) = lane.iter().position(|message| message.id() == item_id) {
                let mut raw = lane[position].as_value().clone();
                raw.as_object_mut()
                    .ok_or_else(|| "inbox message must be an object".to_owned())?
                    .insert("content".into(), Value::Array(content));
                let replacement =
                    UserMessage::from_value(raw).map_err(|error| error.to_string())?;
                return self
                    .agent
                    .replace_inbox_message(item_id, replacement)
                    .map(|_| ())
                    .map_err(|error| error.to_string());
            }
        }
        Err(format!("inbox message \"{item_id}\" not found"))
    }

    fn remove_inbox(&self, item_id: &str) -> Result<(), String> {
        let state = self.agent.inbox_state();
        if state
            .next_turn
            .iter()
            .chain(state.next_step.iter())
            .any(|message| message.id() == item_id)
        {
            return self
                .agent
                .remove_inbox_message(item_id)
                .map(|_| ())
                .map_err(|error| error.to_string());
        }
        Err(format!("inbox message \"{item_id}\" not found"))
    }

    fn cancel_user_keep_inbox(&self) -> Result<(), String> {
        self.agent
            .cancel(CancelCause::User, true)
            .map_err(|error| error.to_string())
    }
}

#[async_trait]
impl AgentFacade for LiveAgentFacade {
    fn id(&self) -> String {
        self.agent.id().as_str().to_owned()
    }

    fn header(&self) -> SessionWireHeader {
        core_header_to_wire(&self.agent.header())
    }

    fn events(&self) -> Vec<SessionWireEvent> {
        self.agent.events().iter().map(core_event_to_wire).collect()
    }

    fn inherited_event_count(&self) -> usize {
        self.agent.inherited_event_count().get() as usize
    }

    fn preset_scope_key(&self) -> Option<u64> {
        Some(self.agent.scope_key().id())
    }

    fn status(&self) -> String {
        match self.agent.status() {
            AgentRuntimeStatus::Idle => "idle",
            AgentRuntimeStatus::Running => "running",
        }
        .to_owned()
    }

    async fn append_event(&self, event_type: &str, data: Value) -> Result<(), String> {
        self.agent
            .append_event(event_type, data)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}

#[derive(Default)]
struct FacadeCache {
    by_agent: Mutex<HashMap<usize, Weak<LiveAgentFacade>>>,
}

impl FacadeCache {
    fn facade_for(
        &self,
        agent: Arc<Agent>,
        composer: Option<Arc<AgentTurnComposer>>,
    ) -> Arc<LiveAgentFacade> {
        let key = Arc::as_ptr(&agent) as *const () as usize;
        let mut cache = self.by_agent.lock().expect("agent facade cache poisoned");
        if let Some(existing) = cache.get(&key).and_then(Weak::upgrade) {
            return existing;
        }
        let facade = Arc::new(LiveAgentFacade::new(agent, composer));
        cache.insert(key, Arc::downgrade(&facade));
        facade
    }
}

/// Source of already-materialized live Sessions.
///
/// This trait is deliberately not a persistence interface. It cannot read a
/// durable log, acquire a writer, or repair a cold tail; implementors return a
/// `LiveSession` after those operations have already happened elsewhere.
pub trait MaterializedSessionProvider: Send + Sync {
    fn materialized_session(&self, session_id: &CoreSessionId) -> Option<LiveSession>;
}

impl MaterializedSessionProvider for SessionPersistenceRuntime {
    fn materialized_session(&self, session_id: &CoreSessionId) -> Option<LiveSession> {
        SessionPersistenceRuntime::materialized_session(self, session_id)
    }
}

/// Process-local materialized-session index used by composition tests and by
/// integrators that deliberately materialize sessions outside persistence.
#[derive(Default)]
pub struct MaterializedSessionMap {
    sessions: RwLock<HashMap<CoreSessionId, LiveSession>>,
}

impl MaterializedSessionMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&self, session: LiveSession) -> Option<LiveSession> {
        self.sessions
            .write()
            .expect("materialized session map poisoned")
            .insert(session.id(), session)
    }

    pub fn remove(&self, session_id: &CoreSessionId) -> Option<LiveSession> {
        self.sessions
            .write()
            .expect("materialized session map poisoned")
            .remove(session_id)
    }
}

impl MaterializedSessionProvider for MaterializedSessionMap {
    fn materialized_session(&self, session_id: &CoreSessionId) -> Option<LiveSession> {
        self.sessions
            .read()
            .expect("materialized session map poisoned")
            .get(session_id)
            .cloned()
    }
}

/// Live default-model provider. Unlike a copied value, this seam preserves the
/// oracle's getter semantics: an unconfigured Session follows default changes.
pub trait DefaultModelProvider: Send + Sync {
    fn current_model(&self) -> ModelSelection;
}

impl<F> DefaultModelProvider for F
where
    F: Fn() -> ModelSelection + Send + Sync,
{
    fn current_model(&self) -> ModelSelection {
        self()
    }
}

/// Static default model useful for tests and fixed-profile deployments.
pub struct StaticDefaultModel(pub ModelSelection);

impl DefaultModelProvider for StaticDefaultModel {
    fn current_model(&self) -> ModelSelection {
        self.0.clone()
    }
}

fn options_from_model(model: &ModelSelection) -> AgentOptions {
    AgentOptions {
        provider: Some(model.provider.clone()),
        model: Some(model.model.clone()),
        reasoning_effort: model.reasoning_effort.clone(),
        max_tokens: None,
    }
}

fn writer_held(session_id: &str) -> AgentServiceFailure {
    AgentServiceFailure::AlreadyOwned(format!(
        "session \"{session_id}\" is already owned by an active write handle"
    ))
}

fn activation_error(session_id: &str, error: AgentError) -> AgentServiceFailure {
    match error {
        AgentError::AlreadyRegistered(_) => writer_held(session_id),
        other => AgentServiceFailure::Internal(other.to_string()),
    }
}

fn inherited_count(value: usize) -> Result<SessionLogOffset, String> {
    let value = u64::try_from(value).map_err(|_| "inherited event count exceeds u64".to_owned())?;
    SessionLogOffset::try_from(value).map_err(str::to_owned)
}

fn now_ms() -> i64 {
    dsh_prelude::chrono::Utc::now().timestamp_millis()
}

fn append_constructor_end_seed(
    events: &mut Vec<EventEnvelope>,
    inherited: bool,
) -> Result<(), String> {
    let seq = SessionSeq::try_from(events.len() as u64).map_err(str::to_owned)?;
    events.push(EventEnvelope {
        kind: "session/end-seed".into(),
        seq,
        time: now_ms(),
        data: if inherited {
            json!({ "inherited": true })
        } else {
            json!({})
        },
        ignorable: None,
        surface_op: None,
        source_event_seqs: None,
    });
    Ok(())
}

/// Validate a constructor seed and append the constructor-owned end-seed
/// marker exactly as the oracle `Session.create` snapshot mode does.
fn prepare_constructor_seed(
    header: &CoreSessionHeader,
    seed_events: Option<Vec<EventEnvelope>>,
    supplied_inherited_count: Option<SessionLogOffset>,
) -> Result<Vec<EventEnvelope>, String> {
    header
        .validate(Some(&header.id))
        .map_err(|error| error.to_string())?;
    let has_seed = seed_events.is_some();
    let mut events = seed_events.unwrap_or_default();
    let inherited =
        validate_inherited_cut(header, has_seed, supplied_inherited_count, &events, true)
            .map_err(|error| error.to_string())?;
    if has_seed {
        if needs_inherited_seed_marker(header, &events, inherited) {
            append_constructor_end_seed(&mut events, true)?;
        } else if !header.is_seeded
            && events
                .last()
                .is_none_or(|event| event.kind != "session/end-seed")
        {
            append_constructor_end_seed(&mut events, false)?;
        }
    }
    Ok(events)
}

fn agent_preset_projection(
    header: &CoreSessionHeader,
    events: &[EventEnvelope],
) -> Result<Value, String> {
    let mut preset = header.agent_preset.clone();
    for event in events {
        if event.kind != "agent-preset/selected" {
            continue;
        }
        let Some(selected) = event.data.get("agentPreset").and_then(Value::as_str) else {
            return Err(format!(
                "agent-preset/selected at seq {} requires a string agentPreset",
                event.seq.get()
            ));
        };
        preset = Some(selected.to_owned());
    }
    Ok(preset.map_or(Value::Null, Value::String))
}

fn projection_baseline(
    header: &CoreSessionHeader,
    events: &[EventEnvelope],
    cursor: i64,
) -> Result<SessionProjectionBaseline, String> {
    let mut values = JsonMap::new();
    values.insert(
        "agentPreset".to_owned(),
        agent_preset_projection(header, events)?,
    );
    Ok(SessionProjectionBaseline {
        as_of_seq: cursor,
        values,
    })
}

struct LiveSessionProjectionView {
    session: LiveSession,
    key: String,
}

impl LiveSessionProjectionView {
    fn new(session: LiveSession) -> Self {
        let key = session.id().as_str().to_owned();
        Self { session, key }
    }
}

fn projection_event(event: &EventEnvelope) -> ProjectionEvent {
    ProjectionEvent {
        kind: event.kind.clone(),
        seq: event.seq.get(),
        time: event.time,
        data: event.data.clone(),
        surface_op: event.surface_op.clone(),
    }
}

impl SessionView for LiveSessionProjectionView {
    fn session_key(&self) -> &str {
        &self.key
    }

    fn header(&self) -> Value {
        dsh_prelude::serde_json::to_value(self.session.header())
            .unwrap_or(Value::Object(Default::default()))
    }

    fn inherited_event_count(&self) -> u64 {
        self.session.inherited_event_count().get()
    }

    fn seq(&self) -> u64 {
        self.session.len() as u64
    }

    fn event_at(&self, seq: u64) -> Option<ProjectionEvent> {
        self.session
            .events()
            .get(usize::try_from(seq).ok()?)
            .map(projection_event)
    }

    fn snapshot_events(&self, start: u64, end: u64) -> Vec<ProjectionEvent> {
        let start = usize::try_from(start).unwrap_or(usize::MAX);
        let end = usize::try_from(end).unwrap_or(usize::MAX);
        let events = self.session.events();
        events[start.min(events.len())..end.min(events.len())]
            .iter()
            .map(projection_event)
            .collect()
    }
}

fn observation_from_events(
    header: &CoreSessionHeader,
    events: &[EventEnvelope],
    inherited_event_count: SessionLogOffset,
    source: crate::units::u002::agent::ObservationSource,
) -> Result<SessionObservation, ObserveFailure> {
    let wire_events = events.iter().map(core_event_to_wire).collect::<Vec<_>>();
    let cursor = events
        .last()
        .map(|event| event.seq.get() as i64)
        .unwrap_or(-1);
    let projections =
        projection_baseline(header, events, cursor).map_err(ObserveFailure::Internal)?;
    let persisted_event_count = match source {
        crate::units::u002::agent::ObservationSource::Live => None,
        crate::units::u002::agent::ObservationSource::Cold => Some(events.len()),
    };
    Ok(SessionObservation {
        header: core_header_to_wire(header),
        events: wire_events,
        cursor,
        inherited_event_count: inherited_event_count.get() as usize,
        persisted_event_count,
        projections: Some(projections),
        source,
    })
}

fn persistence_activation_error(
    session_id: &str,
    error: SessionPersistenceRuntimeError,
) -> AgentServiceFailure {
    match error {
        SessionPersistenceRuntimeError::AlreadyOwned(_) => writer_held(session_id),
        SessionPersistenceRuntimeError::NotFound(_) => {
            AgentServiceFailure::NotFound(format!("session \"{session_id}\" not found"))
        }
        SessionPersistenceRuntimeError::AlreadyExists(_) => {
            AgentServiceFailure::Internal(format!("session \"{session_id}\" already exists"))
        }
        other => AgentServiceFailure::Internal(other.to_string()),
    }
}

/// Host adapter over the live Agent registry, a live Session store, and
/// already-materialized cold Sessions.
#[derive(Clone)]
pub struct LiveAgentHost {
    registry: LiveAgentRegistry,
    sessions: SessionStore,
    materialized: Arc<dyn MaterializedSessionProvider>,
    default_model: Arc<dyn DefaultModelProvider>,
    fs: Option<Arc<dyn FileSystem>>,
    facades: Arc<FacadeCache>,
    turn_composition: Option<TurnCompositionServices>,
    presets: Option<Arc<LiveAgentPresetRegistryFacade>>,
    projections: Option<ProjectionRegistry>,
    projection_observers: Arc<Mutex<HashMap<String, u64>>>,
    persistence: Option<SessionPersistenceRuntime>,
    composers: Arc<Mutex<HashMap<CoreSessionId, Arc<AgentTurnComposer>>>>,
}

impl LiveAgentHost {
    pub fn new(
        registry: LiveAgentRegistry,
        materialized: Arc<dyn MaterializedSessionProvider>,
        default_model: Arc<dyn DefaultModelProvider>,
        fs: Option<Arc<dyn FileSystem>>,
    ) -> Self {
        Self::with_session_store(
            registry,
            SessionStore::new(),
            materialized,
            default_model,
            fs,
        )
    }

    /// Construct the production Host adapter over the durable persistence
    /// lifecycle owner. The owner supplies the exact live Session store and
    /// Agent registry, so creation, resume, disposal, flush, and facade object
    /// identity share one ownership plane instead of parallel registries.
    pub fn with_persistence_runtime(
        runtime: SessionPersistenceRuntime,
        default_model: Arc<dyn DefaultModelProvider>,
        fs: Option<Arc<dyn FileSystem>>,
    ) -> Self {
        let mut host = Self::with_session_store(
            runtime.agents(),
            runtime.sessions(),
            Arc::new(runtime.clone()),
            default_model,
            fs,
        );
        host.persistence = Some(runtime);
        host
    }

    pub fn with_session_store(
        registry: LiveAgentRegistry,
        sessions: SessionStore,
        materialized: Arc<dyn MaterializedSessionProvider>,
        default_model: Arc<dyn DefaultModelProvider>,
        fs: Option<Arc<dyn FileSystem>>,
    ) -> Self {
        let disposal_sessions = sessions.clone();
        let projection_observers = Arc::new(Mutex::new(HashMap::new()));
        let disposal_projection_observers = projection_observers.clone();
        let composers = Arc::new(Mutex::new(HashMap::new()));
        let disposal_composers = composers.clone();
        registry.observe_lifecycle(move |agent, edge| {
            if edge == AgentLifecycleEdge::Disposed {
                disposal_sessions.remove(&agent.id());
                if let Some(observer) = disposal_projection_observers
                    .lock()
                    .expect("projection observer map poisoned")
                    .remove(agent.id().as_str())
                {
                    agent.session().unobserve(observer);
                }
                disposal_composers
                    .lock()
                    .expect("agent turn composers poisoned")
                    .remove(&agent.id());
            }
        });
        Self {
            registry,
            sessions,
            materialized,
            default_model,
            fs,
            facades: Arc::new(FacadeCache::default()),
            turn_composition: None,
            presets: None,
            projections: None,
            projection_observers,
            persistence: None,
            composers,
        }
    }

    /// Attach production turn-execution services to every facade this host creates.
    pub fn with_turn_composition(mut self, services: TurnCompositionServices) -> Self {
        self.turn_composition = Some(services);
        self
    }

    /// Attach exact preset composition to every activation. The binder runs
    /// before Agent registration, so failure leaves neither a live Agent nor
    /// a retained revision binding.
    pub fn with_presets(mut self, presets: Arc<LiveAgentPresetRegistryFacade>) -> Self {
        self.presets = Some(presets);
        self
    }

    /// Attach the durable session-projection host. Activation subscribes each
    /// live Session exactly once; observation reads whole wire snapshots that
    /// replay cold history through the registered units.
    pub fn with_projection_registry(mut self, projections: ProjectionRegistry) -> Self {
        self.projections = Some(projections);
        self
    }

    /// The underlying identity-preserving registry.
    pub fn live_registry(&self) -> LiveAgentRegistry {
        self.registry.clone()
    }

    /// The live Session store this host enters activated Sessions into.
    pub fn session_store(&self) -> SessionStore {
        self.sessions.clone()
    }

    fn composer_for(&self, agent: &Arc<Agent>) -> Option<Arc<AgentTurnComposer>> {
        let services = self.turn_composition.as_ref()?;
        let mut composers = self
            .composers
            .lock()
            .expect("agent turn composers poisoned");
        if let Some(composer) = composers.get(&agent.id()) {
            return Some(composer.clone());
        }
        let composer = AgentTurnComposer::install(agent.clone(), services.clone());
        composers.insert(agent.id(), composer.clone());
        Some(composer)
    }

    /// Wrap one exact live Agent through the canonical facade cache.
    pub fn facade_for(&self, agent: Arc<Agent>) -> Arc<LiveAgentFacade> {
        let composer = self.composer_for(&agent);
        self.facades.facade_for(agent, composer)
    }

    fn attach_session(&self, session: &LiveSession) -> Result<bool, AgentServiceFailure> {
        let id = session.id();
        if let Some(existing) = self.sessions.get(&id) {
            if existing.object_id() == session.object_id() {
                return Ok(false);
            }
            return Err(writer_held(id.as_str()));
        }
        self.sessions
            .register(session.clone())
            .map_err(|_| writer_held(id.as_str()))?;
        Ok(true)
    }

    fn attach_projection_drive(&self, session: &LiveSession) {
        let Some(projections) = &self.projections else {
            return;
        };
        let view = LiveSessionProjectionView::new(session.clone());
        projections.notify_session_created(&view);
        let projections = projections.clone();
        let observer = session.observe(Arc::new(move |event| {
            let event = projection_event(event);
            if let Err(error) = projections.drive(&view, &event) {
                dsh_prelude::tracing::warn!(%error, "session projection drive failed");
            }
        }));
        self.projection_observers
            .lock()
            .expect("projection observer map poisoned")
            .insert(session.id().as_str().to_owned(), observer);
    }

    fn detach_projection_drive(&self, session: &LiveSession) {
        if let Some(observer) = self
            .projection_observers
            .lock()
            .expect("projection observer map poisoned")
            .remove(session.id().as_str())
        {
            session.unobserve(observer);
        }
    }

    async fn activate_session(
        &self,
        session: LiveSession,
        options: AgentOptions,
        agent_preset: Option<&str>,
    ) -> Result<Arc<LiveAgentFacade>, AgentServiceFailure> {
        let id = session.id();
        if self.registry.get(&id).is_some() {
            return Err(writer_held(id.as_str()));
        }
        let inserted = self.attach_session(&session)?;
        self.attach_projection_drive(&session);
        let scope_key = ScopeKey::new();
        let preset_binding = match &self.presets {
            Some(presets) => Some(
                presets
                    .bind_unpublished_scope(agent_preset, scope_key.id())
                    .await
                    .map_err(|error| {
                        self.detach_projection_drive(&session);
                        if inserted {
                            self.sessions.remove(&id);
                        }
                        AgentServiceFailure::Internal(error)
                    })?,
            ),
            None => None,
        };
        match self
            .registry
            .activate_with_scope(session.clone(), options, scope_key)
        {
            Ok(agent) => {
                if let (Some(presets), Some((_, owner))) = (&self.presets, preset_binding) {
                    presets.adopt_scope(id.as_str(), owner);
                }
                Ok(self.facade_for(agent))
            }
            Err(error) => {
                self.detach_projection_drive(&session);
                if inserted {
                    self.sessions.remove(&id);
                }
                // Dropping the owner releases the temporary exact-revision
                // binding before the failure becomes visible.
                drop(preset_binding);
                Err(activation_error(id.as_str(), error))
            }
        }
    }

    fn observe_materialized(
        &self,
        session: LiveSession,
        source: crate::units::u002::agent::ObservationSource,
    ) -> Result<SessionObservation, ObserveFailure> {
        let header = session.header();
        let events = session.events();
        if let Some(registry) = &self.projections {
            let view = LiveSessionProjectionView::new(session.clone());
            let snapshot = registry
                .snapshot(&view, None)
                .map_err(|error| ObserveFailure::Internal(error.to_string()))?;
            let wire_events = events.iter().map(core_event_to_wire).collect::<Vec<_>>();
            let cursor = events
                .last()
                .map(|event| event.seq.get() as i64)
                .unwrap_or(-1);
            let persisted_event_count = match source {
                crate::units::u002::agent::ObservationSource::Live => None,
                crate::units::u002::agent::ObservationSource::Cold => Some(events.len()),
            };
            return Ok(SessionObservation {
                header: core_header_to_wire(&header),
                events: wire_events,
                cursor,
                inherited_event_count: session.inherited_event_count().get() as usize,
                persisted_event_count,
                projections: Some(SessionProjectionBaseline {
                    as_of_seq: snapshot.as_of_seq,
                    values: snapshot.values.into_iter().collect::<JsonMap>(),
                }),
                source,
            });
        }
        observation_from_events(&header, &events, session.inherited_event_count(), source)
    }

    fn observe_inspection(
        inspection: &SessionInspection,
    ) -> Result<SessionObservation, ObserveFailure> {
        observation_from_events(
            &inspection.meta,
            &inspection.events,
            inspection.inherited_event_count,
            crate::units::u002::agent::ObservationSource::Cold,
        )
    }
}

#[async_trait]
impl AgentHostFacade for LiveAgentHost {
    fn live_agent(&self, session_id: &str) -> Option<Arc<dyn AgentFacade>> {
        let id = CoreSessionId::from(session_id);
        self.registry
            .get(&id)
            .map(|agent| self.facade_for(agent) as Arc<dyn AgentFacade>)
    }

    fn attached_header(&self, session_id: &str) -> Option<SessionWireHeader> {
        let id = CoreSessionId::from(session_id);
        if let Some(session) = self.sessions.get(&id) {
            return Some(core_header_to_wire(&session.header()));
        }
        self.registry
            .get(&id)
            .map(|agent| core_header_to_wire(&agent.header()))
    }

    async fn observe_session(
        &self,
        session_id: &str,
    ) -> Result<SessionObservation, ObserveFailure> {
        let id = CoreSessionId::from(session_id);
        if let Some(session) = self.sessions.get(&id) {
            return self
                .observe_materialized(session, crate::units::u002::agent::ObservationSource::Live);
        }
        if let Some(agent) = self.registry.get(&id) {
            return self.observe_materialized(
                agent.session(),
                crate::units::u002::agent::ObservationSource::Live,
            );
        }
        if let Some(persistence) = &self.persistence {
            return match persistence.inspect_session(&id).await {
                Ok(inspection) => Self::observe_inspection(&inspection),
                Err(SessionPersistenceRuntimeError::NotFound(_)) => Err(ObserveFailure::NotFound(
                    format!("session \"{session_id}\" not found"),
                )),
                Err(error) => Err(ObserveFailure::Internal(error.to_string())),
            };
        }
        let Some(session) = self.materialized.materialized_session(&id) else {
            return Err(ObserveFailure::NotFound(format!(
                "session \"{session_id}\" not found"
            )));
        };
        self.observe_materialized(session, crate::units::u002::agent::ObservationSource::Cold)
    }

    async fn create_agent(
        &self,
        request: AgentCompositionRequest,
    ) -> Result<Arc<dyn AgentFacade>, AgentServiceFailure> {
        let id = CoreSessionId::from(request.session_id.as_str());
        if self.registry.get(&id).is_some() || self.sessions.get(&id).is_some() {
            return Err(writer_held(&request.session_id));
        }
        if self.materialized.materialized_session(&id).is_some() {
            return Err(AgentServiceFailure::Internal(format!(
                "session \"{}\" already exists",
                request.session_id
            )));
        }
        if let (Some((_, parent_end)), Some(inherited)) =
            (&request.parent_source, request.inherited_event_count)
            && *parent_end != inherited
        {
            return Err(AgentServiceFailure::Internal(format!(
                "parent source end {parent_end} does not match inherited event count {inherited}"
            )));
        }
        let seed_events = request
            .seed_events
            .as_ref()
            .map(|events| {
                events
                    .iter()
                    .map(wire_event_to_core)
                    .collect::<Result<Vec<_>, _>>()
            })
            .transpose()
            .map_err(AgentServiceFailure::Internal)?;
        let inherited = request
            .inherited_event_count
            .map(inherited_count)
            .transpose()
            .map_err(AgentServiceFailure::Internal)?;
        let header = CoreSessionHeader {
            version: SESSION_FORMAT_VERSION,
            id: id.clone(),
            created_at: now_ms().max(0) as u64,
            is_seeded: request.is_seeded,
            cwd: request.cwd.clone(),
            // `parentSource` is persistence lineage, not Session header
            // metadata. Ordinary API forks do not become subagent children.
            parent_session: None,
            origin: None,
            delegation_depth: None,
            agent_preset: request.agent_preset.clone(),
        };
        let events = prepare_constructor_seed(&header, seed_events, inherited)
            .map_err(AgentServiceFailure::Internal)?;
        if let Some(persistence) = &self.persistence {
            let parent_source = request
                .parent_source
                .as_ref()
                .map(|(parent_id, end)| {
                    Ok::<ParentForkSource, AgentServiceFailure>(ParentForkSource {
                        session_id: CoreSessionId::from(parent_id.as_str()),
                        end_seq: inherited_count(*end).map_err(AgentServiceFailure::Internal)?,
                        events: events.clone(),
                    })
                })
                .transpose()?;
            let session = persistence
                .create_session_with_seed(header, events, inherited, parent_source)
                .await
                .map_err(|error| persistence_activation_error(&request.session_id, error))?;
            let facade = self
                .activate_session(
                    session,
                    options_from_model(&request.model),
                    request.agent_preset.as_deref(),
                )
                .await?;
            return Ok(facade as Arc<dyn AgentFacade>);
        }
        let session = LiveSession::new(header, events)
            .map_err(|error| AgentServiceFailure::Internal(error.to_string()))?;
        let facade = self
            .activate_session(
                session,
                options_from_model(&request.model),
                request.agent_preset.as_deref(),
            )
            .await?;
        Ok(facade as Arc<dyn AgentFacade>)
    }

    async fn resume_agent(
        &self,
        request: AgentCompositionRequest,
    ) -> Result<Arc<dyn AgentFacade>, AgentServiceFailure> {
        let id = CoreSessionId::from(request.session_id.as_str());
        if self.registry.get(&id).is_some() {
            return Err(writer_held(&request.session_id));
        }
        if let Some(persistence) = &self.persistence {
            let session = persistence
                .resume_session(&id)
                .await
                .map_err(|error| persistence_activation_error(&request.session_id, error))?;
            let facade = self
                .activate_session(
                    session,
                    options_from_model(&request.model),
                    request.agent_preset.as_deref(),
                )
                .await?;
            return Ok(facade as Arc<dyn AgentFacade>);
        }
        let Some(session) = self.materialized.materialized_session(&id) else {
            return Err(AgentServiceFailure::NotFound(format!(
                "session \"{}\" not found",
                request.session_id
            )));
        };
        if session.id() != id {
            return Err(AgentServiceFailure::Internal(format!(
                "materialized session id \"{}\" does not match requested id \"{}\"",
                session.id(),
                request.session_id
            )));
        }
        let facade = self
            .activate_session(
                session,
                options_from_model(&request.model),
                request.agent_preset.as_deref(),
            )
            .await?;
        Ok(facade as Arc<dyn AgentFacade>)
    }

    fn current_default_model(&self) -> ModelSelection {
        self.default_model.current_model()
    }

    fn is_blank(&self, agent: &Arc<dyn AgentFacade>) -> bool {
        let events = agent.events();
        let mut open_turn = false;
        let mut last_turn = 0_u64;
        for event in events {
            match event.event_type.as_str() {
                "turn/start" => {
                    open_turn = true;
                    if let Some(turn) = event.data.get("turn").and_then(Value::as_u64) {
                        last_turn = turn;
                    }
                }
                "turn/end" => open_turn = false,
                _ => {}
            }
        }
        !open_turn && last_turn == 0
    }

    async fn canonical_path(&self, path: &str) -> Result<String, String> {
        let Some(fs) = &self.fs else {
            return Ok(path.to_owned());
        };
        fs.resolve(Path::new(path))
            .map(|target| target.key.to_string_lossy().into_owned())
            .map_err(|error| error.to_string())
    }
}

#[async_trait]
impl CommandAgentResolver for LiveAgentHost {
    fn live_agent(&self, session_id: &str) -> Option<Arc<dyn CommandAgentFacade>> {
        let id = CoreSessionId::from(session_id);
        self.registry
            .get(&id)
            .map(|agent| self.facade_for(agent) as Arc<dyn CommandAgentFacade>)
    }

    async fn resolve_agent(
        &self,
        session_id: &str,
    ) -> Result<Arc<dyn CommandAgentFacade>, RemoteError> {
        if let Some(agent) = CommandAgentResolver::live_agent(self, session_id) {
            return Ok(agent);
        }
        let observation = self
            .observe_session(session_id)
            .await
            .map_err(|error| match error {
                ObserveFailure::NotFound(_) => RemoteError::session_not_found(session_id),
                ObserveFailure::Internal(message) => RemoteError::internal(message),
            })?;
        let request = AgentCompositionRequest {
            session_id: session_id.to_owned(),
            cwd: observation.header.cwd,
            seed_events: None,
            parent_source: None,
            inherited_event_count: None,
            agent_preset: observation.header.agent_preset,
            model: self.default_model.current_model(),
            is_seeded: observation.header.is_seeded,
        };
        <Self as AgentHostFacade>::resume_agent(self, request)
            .await
            .map_err(|error| match error {
                AgentServiceFailure::NotFound(message) => RemoteError::new(
                    "session/not-found",
                    message,
                    json!({ "sessionId": session_id }),
                ),
                other => RemoteError::internal(other.to_string()),
            })?;
        CommandAgentResolver::live_agent(self, session_id)
            .ok_or_else(|| RemoteError::internal("activated agent missing from live registry"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u002::agent::{
        AgentHostFacade, AgentPresetRegistryFacade, ApiSessionAgentController,
        ApiSessionCreateRequest,
    };
    use dsh_core_session::units::u023a::{SessionEventInput, build_fork_seed_events};
    use dsh_session_session_persistence::{SessionAccess, SessionPersistence};
    use dsh_session_session_persistence_jsonl::JsonlCompression;
    use dsh_session_session_persistence_jsonl::units::u020b::JsonlSessionPersistence;
    use std::path::PathBuf;

    fn model() -> ModelSelection {
        ModelSelection {
            provider: "fixture".into(),
            model: "fixture-model".into(),
            reasoning_effort: None,
        }
    }

    fn harness() -> (LiveAgentHost, Arc<MaterializedSessionMap>) {
        let sessions = Arc::new(MaterializedSessionMap::new());
        let host = LiveAgentHost::new(
            LiveAgentRegistry::new(),
            sessions.clone(),
            Arc::new(StaticDefaultModel(model())),
            None,
        );
        (host, sessions)
    }

    fn core_header(id: &str) -> CoreSessionHeader {
        CoreSessionHeader {
            version: SESSION_FORMAT_VERSION,
            id: CoreSessionId::from(id),
            created_at: 1,
            is_seeded: false,
            cwd: Some("/tmp".into()),
            parent_session: None,
            origin: None,
            delegation_depth: None,
            agent_preset: None,
        }
    }

    fn composition(id: &str) -> AgentCompositionRequest {
        AgentCompositionRequest {
            session_id: id.into(),
            cwd: Some("/tmp".into()),
            seed_events: None,
            parent_source: None,
            inherited_event_count: None,
            agent_preset: None,
            model: model(),
            is_seeded: false,
        }
    }

    fn tempdir(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "dsh-api-persistence-{name}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn persistence_harness(
        root: &std::path::Path,
    ) -> (
        LiveAgentHost,
        SessionPersistenceRuntime,
        JsonlSessionPersistence,
    ) {
        let backend = JsonlSessionPersistence::open_root(root, JsonlCompression::None).unwrap();
        let runtime = SessionPersistenceRuntime::new(Arc::new(backend.clone()));
        let host = LiveAgentHost::with_persistence_runtime(
            runtime.clone(),
            Arc::new(StaticDefaultModel(model())),
            None,
        );
        (host, runtime, backend)
    }

    #[tokio::test]
    async fn create_agent_preserves_identity_header_events_and_blankness() {
        let (host, _) = harness();
        let created = host.create_agent(composition("created")).await.unwrap();
        assert_eq!(created.id(), "created");
        assert_eq!(created.header().cwd.as_deref(), Some("/tmp"));
        assert_eq!(created.status(), "idle");
        assert!(host.is_blank(&created));
        created
            .append_event(
                "agent-preset/selected",
                json!({ "agentPreset": "standard" }),
            )
            .await
            .unwrap();
        let events = created.events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].event_type, "agent-preset/selected");
        assert_eq!(events[0].seq, 0);

        let again = AgentHostFacade::live_agent(&host, "created").unwrap();
        assert!(Arc::ptr_eq(&created, &again));
        assert_eq!(host.attached_header("created").unwrap().id, "created");
    }

    #[tokio::test]
    async fn turn_start_makes_agent_non_blank() {
        let (host, _) = harness();
        let agent = host.create_agent(composition("started")).await.unwrap();
        agent
            .append_event("turn/start", json!({ "turn": 1 }))
            .await
            .unwrap();
        assert!(!host.is_blank(&agent));
    }

    #[tokio::test]
    async fn absent_filesystem_preserves_requested_spelling_and_model_provider_is_live() {
        let current = Arc::new(Mutex::new(model()));
        let read_current = current.clone();
        let sessions = Arc::new(MaterializedSessionMap::new());
        let host = LiveAgentHost::new(
            LiveAgentRegistry::new(),
            sessions,
            Arc::new(move || read_current.lock().unwrap().clone()),
            None,
        );
        assert_eq!(
            host.canonical_path("relative/request-spelling")
                .await
                .unwrap(),
            "relative/request-spelling"
        );
        current.lock().unwrap().model = "changed".into();
        assert_eq!(host.current_default_model().model, "changed");
    }

    #[tokio::test]
    async fn cold_observation_projects_exact_agent_preset_and_resume_recovers_inbox() {
        let (host, sessions) = harness();
        let session = LiveSession::new(core_header("cold"), vec![]).unwrap();
        let warm = Agent::compose(session.clone(), AgentOptions::default()).unwrap();
        warm.inject_user_message("pending", "user").unwrap();
        warm.append_event(
            "agent-preset/selected",
            json!({ "agentPreset": "standard" }),
        )
        .unwrap();
        drop(warm);
        sessions.insert(session);

        let observation = host.observe_session("cold").await.unwrap();
        assert_eq!(
            observation.source,
            crate::units::u002::agent::ObservationSource::Cold
        );
        assert_eq!(observation.persisted_event_count, Some(2));
        assert_eq!(
            observation.projections.unwrap().values["agentPreset"],
            Value::String("standard".into())
        );

        let resumed = host.resume_agent(composition("cold")).await.unwrap();
        let again = AgentHostFacade::live_agent(&host, "cold").unwrap();
        assert!(Arc::ptr_eq(&resumed, &again));
        let live = host
            .live_registry()
            .get(&CoreSessionId::from("cold"))
            .unwrap();
        assert_eq!(live.inbox_state().next_step.len(), 1);
        let live_observation = host.observe_session("cold").await.unwrap();
        assert_eq!(
            live_observation.source,
            crate::units::u002::agent::ObservationSource::Live
        );
        assert_eq!(live_observation.persisted_event_count, None);
    }

    #[tokio::test]
    async fn resume_missing_session_is_not_found() {
        let (host, _) = harness();
        let error = match host.resume_agent(composition("missing")).await {
            Ok(_) => panic!("missing session unexpectedly resumed"),
            Err(error) => error,
        };
        assert!(matches!(error, AgentServiceFailure::NotFound(_)));
        assert_eq!(error.to_string(), "session \"missing\" not found");
    }

    #[tokio::test]
    async fn duplicate_activation_maps_to_writer_held() {
        let (host, _) = harness();
        host.create_agent(composition("owned")).await.unwrap();
        let error = match host.resume_agent(composition("owned")).await {
            Ok(_) => panic!("owned session unexpectedly resumed"),
            Err(error) => error,
        };
        assert!(matches!(error, AgentServiceFailure::AlreadyOwned(_)));
        assert_eq!(
            error.to_string(),
            "session \"owned\" is already owned by an active write handle"
        );
    }

    #[tokio::test]
    async fn invalid_inbox_history_fails_resume_loudly_without_attachment() {
        let (host, sessions) = harness();
        let session = LiveSession::new(core_header("invalid"), vec![]).unwrap();
        session
            .append(SessionEventInput {
                kind: "agent/inbox/spliced".into(),
                data: json!({ "target": "next-turn", "start": 4, "inserted": [] }),
                surface_op: None,
                source_event_seqs: None,
                ignorable: None,
                time: None,
            })
            .unwrap();
        sessions.insert(session);
        let error = match host.resume_agent(composition("invalid")).await {
            Ok(_) => panic!("invalid inbox unexpectedly resumed"),
            Err(error) => error,
        };
        assert!(matches!(error, AgentServiceFailure::Internal(_)));
        assert!(error.to_string().contains("invalid persisted inbox splice"));
        assert!(AgentHostFacade::live_agent(&host, "invalid").is_none());
        assert!(host.attached_header("invalid").is_none());
    }

    #[tokio::test]
    async fn seeded_creation_preserves_inherited_cut_and_parent_lineage() {
        let (host, _) = harness();
        let parent = LiveSession::new(core_header("parent"), vec![]).unwrap();
        parent
            .append(SessionEventInput {
                kind: "turn/start".into(),
                data: json!({ "turn": 1 }),
                surface_op: None,
                source_event_seqs: None,
                ignorable: None,
                time: Some(10),
            })
            .unwrap();
        parent
            .append(SessionEventInput {
                kind: "turn/end".into(),
                data: json!({ "turn": 1, "reason": { "kind": "completed" } }),
                surface_op: None,
                source_event_seqs: None,
                ignorable: None,
                time: Some(11),
            })
            .unwrap();
        let seed = build_fork_seed_events(&parent.events(), 1).unwrap();
        let inherited = parent.events().len();
        let wire_seed = seed.iter().map(core_event_to_wire).collect::<Vec<_>>();
        let mut request = composition("child");
        request.seed_events = Some(wire_seed);
        request.parent_source = Some(("parent".into(), inherited));
        request.inherited_event_count = Some(inherited);
        request.is_seeded = true;

        let child = host.create_agent(request).await.unwrap();
        assert_eq!(child.inherited_event_count(), inherited);
        assert_eq!(child.header().parent_session, None);
        assert!(child.header().is_seeded);
        assert_eq!(child.events()[inherited].event_type, "session/end-seed");
    }

    #[tokio::test]
    async fn persistence_runtime_create_observe_resume_roundtrip_through_jsonl() {
        let root = tempdir("roundtrip");
        let (host, runtime, _) = persistence_harness(&root);
        let created = host.create_agent(composition("durable")).await.unwrap();
        for index in 0..70 {
            created
                .append_event(
                    "agent-preset/selected",
                    json!({ "agentPreset": format!("preset-{index}") }),
                )
                .await
                .unwrap();
        }
        runtime.flush_all().await.unwrap();
        runtime.close_all().await.unwrap();

        let verify_backend =
            JsonlSessionPersistence::open_root(&root, JsonlCompression::None).unwrap();
        let reader = verify_backend
            .open(&CoreSessionId::from("durable"), SessionAccess::Read)
            .await
            .unwrap();
        assert_eq!(reader.read(0, None).await.unwrap().events.len(), 70);
        reader.close().await.unwrap();

        let verify_runtime = SessionPersistenceRuntime::new(Arc::new(verify_backend));
        let verify_host = LiveAgentHost::with_persistence_runtime(
            verify_runtime.clone(),
            Arc::new(StaticDefaultModel(model())),
            None,
        );
        let observation = verify_host.observe_session("durable").await.unwrap();
        assert_eq!(
            observation.source,
            crate::units::u002::agent::ObservationSource::Cold
        );
        assert_eq!(observation.events.len(), 70);
        assert_eq!(observation.persisted_event_count, Some(70));

        let resumed = verify_host
            .resume_agent(composition("durable"))
            .await
            .unwrap();
        assert_eq!(resumed.events().len(), 70);
        let live = AgentHostFacade::live_agent(&verify_host, "durable").unwrap();
        assert!(Arc::ptr_eq(&resumed, &live));
        verify_runtime.close_all().await.unwrap();
    }

    #[tokio::test]
    async fn persistence_runtime_resume_repairs_interrupted_tail_before_activation() {
        let root = tempdir("repair");
        let (host, runtime, _) = persistence_harness(&root);
        let created = host.create_agent(composition("interrupted")).await.unwrap();
        created
            .append_event("turn/start", json!({ "turn": 1 }))
            .await
            .unwrap();
        runtime.flush_all().await.unwrap();
        runtime.close_all().await.unwrap();

        let verify_backend =
            JsonlSessionPersistence::open_root(&root, JsonlCompression::None).unwrap();
        let verify_runtime = SessionPersistenceRuntime::new(Arc::new(verify_backend));
        let verify_host = LiveAgentHost::with_persistence_runtime(
            verify_runtime.clone(),
            Arc::new(StaticDefaultModel(model())),
            None,
        );
        let observation = verify_host.observe_session("interrupted").await.unwrap();
        assert_eq!(observation.events.len(), 1);

        let resumed = verify_host
            .resume_agent(composition("interrupted"))
            .await
            .unwrap();
        let events = resumed.events();
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].event_type, "turn/end");
        assert_eq!(events[1].data["reason"]["kind"], "interrupted");
        verify_runtime.close_all().await.unwrap();
    }

    #[tokio::test]
    async fn persistence_runtime_seeded_create_stores_parent_source_through_jsonl() {
        let root = tempdir("fork");
        let (host, runtime, _) = persistence_harness(&root);
        let parent_agent = host.create_agent(composition("parent")).await.unwrap();
        parent_agent
            .append_event("turn/start", json!({ "turn": 1 }))
            .await
            .unwrap();
        parent_agent
            .append_event(
                "turn/end",
                json!({ "turn": 1, "reason": { "kind": "completed" } }),
            )
            .await
            .unwrap();
        runtime.flush_all().await.unwrap();
        let parent = runtime
            .materialized_session(&CoreSessionId::from("parent"))
            .unwrap();
        let seed = build_fork_seed_events(&parent.events(), 1).unwrap();
        let inherited = parent.events().len();
        let mut request = composition("child");
        request.seed_events = Some(seed.iter().map(core_event_to_wire).collect());
        request.parent_source = Some(("parent".into(), inherited));
        request.inherited_event_count = Some(inherited);
        request.is_seeded = true;
        let child = host.create_agent(request).await.unwrap();
        assert_eq!(child.inherited_event_count(), inherited);
        runtime.flush_all().await.unwrap();
        runtime.close_all().await.unwrap();

        let verify_backend =
            JsonlSessionPersistence::open_root(&root, JsonlCompression::None).unwrap();
        let reader = verify_backend
            .open(&CoreSessionId::from("child"), SessionAccess::Read)
            .await
            .unwrap();
        assert_eq!(reader.inherited_event_count().get() as usize, inherited);
        let stored = reader.read(0, None).await.unwrap().events;
        assert_eq!(stored.len(), seed.len());
        assert_eq!(stored[inherited].kind, "session/end-seed");
        reader.close().await.unwrap();
    }

    #[tokio::test]
    async fn controller_create_and_resolve_share_one_facade_object() {
        let (host, _) = harness();
        let controller = ApiSessionAgentController::new(Arc::new(host), None);
        let created = controller
            .create_session(ApiSessionCreateRequest {
                session_id: Some("reuse-me".into()),
                cwd: "/tmp".into(),
                agent_preset: None,
                reusable: |_| true,
            })
            .await
            .unwrap();
        let resolved = controller.resolve_agent("reuse-me").await.unwrap();
        assert!(Arc::ptr_eq(&created.agent, &resolved));

        let reused = controller
            .create_session(ApiSessionCreateRequest {
                session_id: Some("reuse-me".into()),
                cwd: "/tmp".into(),
                agent_preset: None,
                reusable: |_| true,
            })
            .await
            .unwrap();
        assert!(Arc::ptr_eq(&created.agent, &reused.agent));
    }

    struct CaptureContext {
        captured: Arc<Mutex<Option<dsh_cordis::Context>>>,
    }

    #[async_trait]
    impl dsh_cordis::Plugin for CaptureContext {
        fn name(&self) -> &'static str {
            "capture-context"
        }

        async fn apply(&self, ctx: &dsh_cordis::Context) -> dsh_prelude::anyhow::Result<()> {
            *self.captured.lock().unwrap() = Some(ctx.clone());
            Ok(())
        }
    }

    struct PresetTestMounter;

    struct PresetTestMount;

    #[async_trait]
    impl dsh_preset_agent_preset_registry::units::u103b::PresetMounter for PresetTestMounter {
        async fn mount(
            &self,
            _ctx: &dsh_cordis::Context,
            _definition: &dsh_preset_agent_preset_registry::units::u103b::Definition,
        ) -> dsh_prelude::anyhow::Result<
            Arc<dyn dsh_preset_agent_preset_registry::units::u103b::MountedPreset>,
        > {
            Ok(Arc::new(PresetTestMount))
        }
    }

    #[async_trait]
    impl dsh_preset_agent_preset_registry::units::u103b::MountedPreset for PresetTestMount {
        async fn diagnostic(&self) -> Option<String> {
            None
        }

        fn bind(&self, _agent: &dsh_cordis::Context) -> dsh_prelude::anyhow::Result<()> {
            Ok(())
        }

        async fn dispose(&self) {}
    }

    async fn preset_registry() -> (
        Arc<dsh_preset_agent_preset_registry::units::u103b::AgentPresetRegistry>,
        dsh_cordis::Runtime,
    ) {
        let mut runtime = dsh_cordis::Runtime::new();
        let captured = Arc::new(Mutex::new(None));
        runtime
            .mount(&CaptureContext {
                captured: captured.clone(),
            })
            .await
            .unwrap();
        let ctx = captured.lock().unwrap().clone().unwrap();
        let registry = Arc::new(
            dsh_preset_agent_preset_registry::units::u103b::AgentPresetRegistry::new(
                Arc::new(PresetTestMounter),
                "standard".into(),
                None,
            ),
        );
        for id in ["standard", "other"] {
            registry
                .register(
                    &ctx,
                    dsh_preset_agent_preset_registry::units::u103b::Definition {
                        id: id.into(),
                        name: None,
                        description: None,
                        order: None,
                        plugins: json!([{"name":"tool"}]),
                    },
                )
                .await
                .unwrap();
        }
        (registry, runtime)
    }

    #[tokio::test]
    async fn preset_integration_binds_activation_and_selects_blank_sessions() {
        let (presets, runtime) = preset_registry().await;
        let agents = LiveAgentRegistry::new();
        let (preset_facade, _) =
            crate::units::u002::presets::live_agent_preset_integration(presets.clone(), &agents);
        let sessions = Arc::new(MaterializedSessionMap::new());
        let host = LiveAgentHost::new(
            agents.clone(),
            sessions,
            Arc::new(StaticDefaultModel(model())),
            None,
        )
        .with_presets(preset_facade.clone());
        let mut request = composition("preset-session");
        request.agent_preset = Some("standard".into());
        let agent = host.create_agent(request).await.unwrap();
        let scope_key = agent.preset_scope_key().unwrap();
        assert_eq!(
            presets.composed_preset_for_scope(scope_key),
            Some("standard".into())
        );
        preset_facade.select(&agent, "other").await.unwrap();
        assert_eq!(
            presets.composed_preset_for_scope(scope_key),
            Some("other".into())
        );
        assert_eq!(
            preset_facade.preset_for_session(&agent),
            Some("other".into())
        );
        agents.dispose(&CoreSessionId::from("preset-session"));
        for _ in 0..20 {
            dsh_prelude::tokio::task::yield_now().await;
            if presets.composed_preset_for_scope(scope_key).is_none() {
                break;
            }
        }
        assert_eq!(presets.composed_preset_for_scope(scope_key), None);
        runtime.shutdown().await;
    }
}
