//! Integration layer for the session-projection capability seam.
//!
//! This module owns the composition the TypeScript host performs implicitly:
//! one [`SessionProjectionRegistry`] instance per runtime, the
//! `session/created` and `session/event` forwarding into
//! [`SessionProjectionRegistry::session_created`] and
//! [`SessionProjectionRegistry::drive`], and the registration of every
//! implementation-ready projection unit against the real registry.
//!
//! Forwarding contract (matching the oracle host):
//!
//! - attaching a [`LiveSession`] calls `session_created` once; seeded forks
//!   arrive with a non-empty log, so the registry's lazy catch-up
//!   (`ensure_cell`) folds their inherited prefix exactly as the TypeScript
//!   checkpointless cold start does — no separate fork path is required;
//! - every committed event publication on the session is forwarded into
//!   `drive` synchronously, in commit order;
//! - repair and fork-tail closures are ordinary appends, so they flow through
//!   the same `drive` path with no special handling.
//!
//! Registration uses each unit lane's own fold, key, state version, and
//! summary declaration — nothing is duplicated here beyond the mechanical
//! JSON/state codec adapters the registry's plain-JSON contract requires.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use dsh_core::events::EventEnvelope;
use dsh_core::ids::{SessionId, SessionSeq};
use dsh_core_session::units::u023a::LiveSession;
use dsh_experimental_timeline::units::u057a::{
    TIMELINE_PROJECTION_KEY, TIMELINE_STATE_VERSION, TimelineProjection, TimelineSessionEvent,
    TimelineSessionHeader, TimelineState,
};
use dsh_llm_token_meter::units::u090b::{
    MeasurementProjectionDefinition, MeasurementState, TokenMeterEvent,
};
use dsh_prelude::serde_json::{self, Value};
use dsh_session_query_session_query::list_metadata_projection::{
    SESSION_LIST_METADATA_PROJECTION_KEY, SESSION_LIST_METADATA_STATE_VERSION,
    apply_session_list_metadata, initial_session_list_metadata_state,
};
use dsh_session_session_stats::units::u028c::{
    SessionStatsProjectionDefinition, SessionStatsState,
};
use dsh_session_session_turn_outline::units::u032b as turn_outline;
use dsh_todo_tool_todo::units::u026c::projection as todos_projection;
use dsh_todo_tool_todo::units::u026c::types::TODOS_PROJECTION_KEY;

use crate::units::u038a::{
    ProjectionDefinition, ProjectionEvent, ProjectionRegistration, ProjectionSession,
    ProjectionWire, SessionProjection, SessionProjectionRegistry,
};

/// Convert one committed session-log envelope into the registry's reduced
/// fold input.
pub fn projection_event(event: &EventEnvelope) -> ProjectionEvent {
    ProjectionEvent {
        kind: event.kind.clone(),
        seq: event.seq.get(),
        time: event.time,
        data: event.data.clone(),
        surface_op: event.surface_op.clone(),
    }
}

/// [`ProjectionSession`] facade over the canonical in-memory Session.
///
/// The token is an opaque runtime-assigned integer; object identity of one
/// attachment corresponds to exactly one token, matching the TypeScript
/// seam's Session-object keying. The header is exposed as the camelCase JSON
/// record of the durable Session v4 header, exactly as TypeScript folds read
/// it.
pub struct LiveProjectionSession {
    token: u64,
    session: LiveSession,
}

impl std::fmt::Debug for LiveProjectionSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LiveProjectionSession")
            .field("token", &self.token)
            .field("id", &self.session.id())
            .finish()
    }
}

impl LiveProjectionSession {
    /// The underlying live session.
    pub fn session(&self) -> &LiveSession {
        &self.session
    }
}

impl ProjectionSession for LiveProjectionSession {
    fn token(&self) -> u64 {
        self.token
    }

    fn header(&self) -> Value {
        serde_json::to_value(self.session.header()).unwrap_or(Value::Null)
    }

    fn inherited_event_count(&self) -> u64 {
        self.session.inherited_event_count().get()
    }

    fn seq(&self) -> u64 {
        self.session.len() as u64
    }

    fn events_since(&self, from: u64) -> Vec<ProjectionEvent> {
        self.session
            .events()
            .iter()
            .skip(from as usize)
            .map(projection_event)
            .collect()
    }
}

/// One attached session: dropping it detaches the drive forwarding.
pub struct AttachedSession {
    facade: Arc<LiveProjectionSession>,
    session: LiveSession,
    observer_id: u64,
    registry: Arc<SessionProjectionRegistry>,
}

impl AttachedSession {
    /// The projection facade of this attachment.
    pub fn facade(&self) -> &Arc<LiveProjectionSession> {
        &self.facade
    }
}

impl Drop for AttachedSession {
    fn drop(&mut self) {
        self.session.unobserve(self.observer_id);
        self.registry.drop_session(self.facade.as_ref());
    }
}

/// The integration owner: one registry, token allocation, live-session
/// attachments, and the registration records of every wired unit.
pub struct SessionProjectionRuntime {
    registry: Arc<SessionProjectionRegistry>,
    next_token: AtomicU64,
    sessions: Mutex<HashMap<SessionId, Weak<LiveProjectionSession>>>,
    attachments: Mutex<HashMap<SessionId, AttachedSession>>,
    registrations: Mutex<Vec<ProjectionRegistration>>,
}

impl SessionProjectionRuntime {
    /// A runtime over a fresh registry with nothing registered yet.
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            registry: SessionProjectionRegistry::new(),
            next_token: AtomicU64::new(1),
            sessions: Mutex::new(HashMap::new()),
            attachments: Mutex::new(HashMap::new()),
            registrations: Mutex::new(Vec::new()),
        })
    }

    /// The owned registry.
    pub fn registry(&self) -> &Arc<SessionProjectionRegistry> {
        &self.registry
    }

    /// Register one definition, recording the registration for the runtime's
    /// lifetime. Sharing/conflict failures propagate unchanged.
    pub fn register(
        &self,
        definition: ProjectionDefinition,
    ) -> Result<ProjectionRegistration, String> {
        let registration = self.registry.register(definition)?;
        self.registrations
            .lock()
            .expect("poisoned")
            .push(registration.clone());
        Ok(registration)
    }

    /// Register one canonical trait-implementing unit. This is the host
    /// composition path for owner crates whose folds implement
    /// `SessionProjection` directly; their validation predicates survive
    /// registration unchanged.
    pub fn register_projection(
        &self,
        definition: Arc<dyn SessionProjection>,
    ) -> Result<ProjectionRegistration, String> {
        let registration = self.registry.register_projection(definition)?;
        self.registrations
            .lock()
            .expect("poisoned")
            .push(registration.clone());
        Ok(registration)
    }

    /// Register every implementation-ready projection unit: `todos`
    /// (tool-todo `u026c`), `turnOutline` (session-turn-outline `u032b`),
    /// `sessionStats` (session-stats `u028c`), `timeline` (timeline `u057a`),
    /// token-meter's measurement/usage/pressure/breakdown units, and
    /// `sessionListMetadata` (session-query). Returns the registered keys in
    /// registration order.
    pub fn register_ready_units(&self) -> Result<Vec<String>, String> {
        let mut keys = Vec::new();
        for definition in [
            todos_definition(),
            turn_outline_definition(),
            session_stats_definition(),
            timeline_definition(),
            token_measurement_definition(),
            token_usage_definition(),
            context_pressure_definition(),
            context_breakdown_definition(),
            session_list_metadata_definition(),
        ] {
            keys.push(self.register(definition)?.key);
        }
        Ok(keys)
    }

    /// Attach one live session: seed its cells (`session/created` forwarding)
    /// and forward every committed event into the drive (`session/event`
    /// forwarding) until the returned handle drops.
    ///
    /// Attaching a session that already carries events — a resumed or forked
    /// log — is correct without a separate path: `session_created` declines
    /// non-empty logs and the first driven event lazily folds the backlog in
    /// commit order before the live event, exactly the oracle's catch-up.
    pub fn attach(self: &Arc<Self>, session: &LiveSession) -> AttachedSession {
        let token = self.next_token.fetch_add(1, Ordering::Relaxed);
        let facade = Arc::new(LiveProjectionSession {
            token,
            session: session.clone(),
        });
        self.sessions
            .lock()
            .expect("poisoned")
            .insert(session.id(), Arc::downgrade(&facade));
        self.registry.session_created(facade.as_ref());
        let registry = Arc::clone(&self.registry);
        let weak = Arc::downgrade(&facade);
        let observer_id = session.observe(Arc::new(move |event: &EventEnvelope| {
            if let Some(facade) = weak.upgrade() {
                registry.drive(facade.as_ref(), &projection_event(event));
            }
        }));
        AttachedSession {
            facade,
            session: session.clone(),
            observer_id,
            registry: Arc::clone(&self.registry),
        }
    }

    /// Attach a session and retain the attachment on this runtime. Production
    /// composition uses this path; tests that need explicit ownership can still
    /// use [`Self::attach`] and hold the returned handle themselves.
    pub fn attach_retained(self: &Arc<Self>, session: &LiveSession) {
        let attachment = self.attach(session);
        self.attachments
            .lock()
            .expect("poisoned")
            .insert(session.id(), attachment);
        self.sessions
            .lock()
            .expect("poisoned")
            .retain(|_, facade| facade.upgrade().is_some());
    }

    /// Detach one retained session, removing its observer, facade index entry,
    /// and every per-unit projection cell. This keeps registry memory bounded
    /// by live sessions rather than process lifetime.
    pub fn detach(&self, id: &SessionId) {
        let attachment = self.attachments.lock().expect("poisoned").remove(id);
        if let Some(attachment) = attachment {
            self.sessions.lock().expect("poisoned").remove(id);
            self.registry.drop_session(attachment.facade.as_ref());
        }
    }

    /// Facades of every currently attached live session, with dead weak entries
    /// reaped opportunistically. The result is one allocation per baseline or
    /// reconciliation pass and retains no session data itself.
    pub fn attached_facades(&self) -> Vec<Arc<LiveProjectionSession>> {
        let mut sessions = self.sessions.lock().expect("poisoned");
        sessions.retain(|_, facade| facade.upgrade().is_some());
        sessions
            .values()
            .filter_map(Weak::upgrade)
            .collect::<Vec<_>>()
    }

    /// The live projection facade for one attached session id, when the
    /// session is still attached.
    pub fn facade_of(&self, id: &SessionId) -> Option<Arc<LiveProjectionSession>> {
        self.sessions
            .lock()
            .expect("poisoned")
            .get(id)
            .and_then(Weak::upgrade)
    }
}

/// The `todos` projection unit of `dsh-todo-tool-todo` (`u026c`) adapted onto
/// the central registration contract. Key, state version, summary exclusion,
/// and fold semantics are the unit lane's own.
///
/// The registry fold is total where the lane fold can fail decoding a
/// malformed durable `todo/write` payload; a payload that fails the durable
/// decode keeps the previous state rather than partially applying, the same
/// no-op totalization the TypeScript equality gate produces for foreign
/// events.
pub fn todos_definition() -> ProjectionDefinition {
    ProjectionDefinition {
        key: TODOS_PROJECTION_KEY.to_string(),
        init: Box::new(|_, _| {
            serde_json::to_value(todos_projection::init()).unwrap_or(Value::Null)
        }),
        apply: Box::new(|state, event| {
            let decoded =
                serde_json::from_value(state.clone()).unwrap_or_else(|_| todos_projection::init());
            match todos_projection::apply(decoded, &event.kind, &event.data) {
                Ok(next) => serde_json::to_value(next).unwrap_or(Value::Null),
                Err(_) => state.clone(),
            }
        }),
        wire: Some(ProjectionWire {
            view: Box::new(|state| state.clone()),
            summary: todos_projection::SUMMARY_INCLUDED,
        }),
        state_version: u64::from(todos_projection::STATE_VERSION),
    }
}

fn turn_outline_envelope(event: &ProjectionEvent) -> Option<EventEnvelope> {
    Some(EventEnvelope {
        kind: event.kind.clone(),
        seq: SessionSeq::try_from(event.seq).ok()?,
        time: event.time,
        data: event.data.clone(),
        surface_op: None,
        source_event_seqs: None,
        ignorable: None,
    })
}

/// The `turnOutline` projection unit of `dsh-session-session-turn-outline`
/// (`u032b`) adapted onto the central registration contract.
///
/// `time` is carried through the reconstructed envelope faithfully; the lane
/// fold reads only kind/seq/data, so no information it consumes is lost.
/// Malformed recognized payloads — loud parser-boundary failures inside the
/// lane — keep the previous state here because the registry fold contract is
/// total; the validation failure remains loud at the durable validation lane
/// that admits the event.
pub fn turn_outline_definition() -> ProjectionDefinition {
    ProjectionDefinition {
        key: turn_outline::PROJECTION_KEY.to_string(),
        init: Box::new(|_, _| {
            serde_json::to_value(turn_outline::TurnOutlineProjectionDefinition.init())
                .unwrap_or(Value::Null)
        }),
        apply: Box::new(|state, event| {
            let Ok(decoded) = turn_outline::decode_state(state) else {
                return state.clone();
            };
            let Some(envelope) = turn_outline_envelope(event) else {
                return state.clone();
            };
            match turn_outline::TurnOutlineProjectionDefinition.apply(&decoded, &envelope) {
                Ok(Cow::Borrowed(_)) => state.clone(),
                Ok(Cow::Owned(next)) => {
                    serde_json::to_value(next).unwrap_or_else(|_| state.clone())
                }
                Err(_) => state.clone(),
            }
        }),
        wire: Some(ProjectionWire {
            view: Box::new(|state| {
                let Ok(decoded) = turn_outline::decode_state(state) else {
                    return Value::Null;
                };
                let view = turn_outline::TurnOutlineProjectionDefinition.view(&decoded);
                serde_json::to_value(view.as_slice()).unwrap_or(Value::Null)
            }),
            summary: turn_outline::TurnOutlineProjectionDefinition.summary(),
        }),
        state_version: turn_outline::STATE_VERSION,
    }
}

/// The `sessionStats` projection unit of `dsh-session-session-stats`
/// (`u028c`) adapted onto the central registration contract. Wall-time folds
/// consume the committed envelope timestamp carried by [`ProjectionEvent`].
pub fn session_stats_definition() -> ProjectionDefinition {
    ProjectionDefinition {
        key: SessionStatsProjectionDefinition::KEY.to_string(),
        init: Box::new(|_, _| {
            serde_json::to_value(SessionStatsProjectionDefinition::init()).unwrap_or(Value::Null)
        }),
        apply: Box::new(|state, event| {
            let Ok(decoded) = serde_json::from_value::<SessionStatsState>(state.clone()) else {
                return state.clone();
            };
            let next = SessionStatsProjectionDefinition::apply(
                &decoded,
                &event.kind,
                event.time,
                &event.data,
            );
            serde_json::to_value(next).unwrap_or_else(|_| state.clone())
        }),
        wire: Some(ProjectionWire {
            view: Box::new(|state| {
                let Ok(decoded) = serde_json::from_value::<SessionStatsState>(state.clone()) else {
                    return Value::Null;
                };
                serde_json::to_value(SessionStatsProjectionDefinition::view(&decoded))
                    .unwrap_or(Value::Null)
            }),
            summary: SessionStatsProjectionDefinition::SUMMARY,
        }),
        state_version: u64::from(SessionStatsProjectionDefinition::STATE_VERSION),
    }
}

/// Convert the registry event view into token-meter's lossless event envelope.
fn token_meter_event(event: &ProjectionEvent) -> TokenMeterEvent {
    TokenMeterEvent {
        kind: event.kind.clone(),
        seq: event.seq,
        time: event.time,
        data: event.data.clone(),
        surface_op: event.surface_op.clone(),
        source_event_seqs: None,
        ignorable: None,
    }
}

/// The host-only `tokenMeasurement` projection of token-meter (`u090b`).
pub fn token_measurement_definition() -> ProjectionDefinition {
    ProjectionDefinition {
        key: MeasurementProjectionDefinition::KEY.to_string(),
        init: Box::new(|_, _| {
            serde_json::to_value(MeasurementProjectionDefinition::init()).unwrap_or(Value::Null)
        }),
        apply: Box::new(|state, event| {
            let Ok(decoded) = serde_json::from_value::<MeasurementState>(state.clone()) else {
                return state.clone();
            };
            let next = MeasurementProjectionDefinition::apply(&decoded, &token_meter_event(event));
            serde_json::to_value(next).unwrap_or_else(|_| state.clone())
        }),
        wire: None,
        state_version: u64::from(MeasurementProjectionDefinition::STATE_VERSION),
    }
}

/// The canonical oracle-owned `tokenUsage` projection fold.
pub fn token_usage_definition() -> ProjectionDefinition {
    let unit = dsh_llm_token_meter::usage_projection::token_usage_projection_definition();
    ProjectionDefinition {
        key: unit.id().to_string(),
        init: Box::new(move |_, _| unit.initial_state()),
        apply: Box::new(move |state, event| unit.apply(state, &token_meter_event(event))),
        wire: Some(ProjectionWire {
            view: Box::new(move |state| unit.wire_view(state).unwrap_or(Value::Null)),
            summary: true,
        }),
        state_version: u64::from(unit.version()),
    }
}

/// The canonical oracle-owned `contextPressure` projection fold.
pub fn context_pressure_definition() -> ProjectionDefinition {
    let unit = dsh_llm_token_meter::pressure_projection::context_pressure_projection_definition();
    ProjectionDefinition {
        key: unit.id().to_string(),
        init: Box::new(move |_, _| unit.initial_state()),
        apply: Box::new(move |state, event| unit.apply(state, &token_meter_event(event))),
        wire: Some(ProjectionWire {
            view: Box::new(move |state| unit.wire_view(state).unwrap_or(Value::Null)),
            summary: false,
        }),
        state_version: u64::from(unit.version()),
    }
}

/// The canonical oracle-owned `contextBreakdown` projection fold.
pub fn context_breakdown_definition() -> ProjectionDefinition {
    let unit = dsh_llm_token_meter::breakdown_projection::context_breakdown_projection_definition();
    ProjectionDefinition {
        key: unit.id().to_string(),
        init: Box::new(move |_, _| unit.initial_state()),
        apply: Box::new(move |state, event| unit.apply(state, &token_meter_event(event))),
        wire: Some(ProjectionWire {
            view: Box::new(move |state| unit.wire_view(state).unwrap_or(Value::Null)),
            summary: false,
        }),
        state_version: u64::from(unit.version()),
    }
}

/// The `sessionListMetadata` projection of session-query, registered here in
/// the same central runtime as the other session folds.
pub fn session_list_metadata_definition() -> ProjectionDefinition {
    ProjectionDefinition {
        key: SESSION_LIST_METADATA_PROJECTION_KEY.to_string(),
        init: Box::new(|_, _| {
            serde_json::to_value(initial_session_list_metadata_state()).unwrap_or(Value::Null)
        }),
        apply: Box::new(|state, event| {
            let Ok(decoded) = serde_json::from_value::<
                dsh_session_query_session_query::units::u026c::types::SessionListMetadata,
            >(state.clone()) else {
                return state.clone();
            };
            let next = apply_session_list_metadata(&decoded, &event.kind, event.time, &event.data);
            serde_json::to_value(next).unwrap_or_else(|_| state.clone())
        }),
        wire: Some(ProjectionWire {
            view: Box::new(|state| state.clone()),
            summary: true,
        }),
        state_version: u64::from(SESSION_LIST_METADATA_STATE_VERSION),
    }
}

/// Map one committed event into the timeline lane's session-event vocabulary.
/// Plugin record kinds (`plugin:<plugin>/<type>`) are stored in the log under
/// their record type name; foreign record types parse to no-ops inside the
/// lane fold exactly as the oracle's zod `safeParse` gate does.
pub fn timeline_session_event(event: &ProjectionEvent) -> TimelineSessionEvent {
    let seq = event.seq;
    let time = event.time as f64;
    match event.kind.as_str() {
        "session/end-seed" => TimelineSessionEvent::EndSeed {
            inherited: event
                .data
                .get("inherited")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        },
        "turn/start" => TimelineSessionEvent::TurnStart { seq, time },
        "turn/end" => TimelineSessionEvent::TurnEnd { seq, time },
        "tool/call" => TimelineSessionEvent::ToolCall { seq },
        "agent/inbox/spliced" => TimelineSessionEvent::InboxInserted {
            seq,
            ids: event
                .data
                .get("inserted")
                .and_then(Value::as_array)
                .map(|inserted| {
                    inserted
                        .iter()
                        .filter_map(|message| {
                            message.get("id").and_then(Value::as_str).map(str::to_owned)
                        })
                        .collect()
                })
                .unwrap_or_default(),
        },
        kind if kind.starts_with("plugin:") => TimelineSessionEvent::PluginRecord {
            seq,
            type_name: kind.to_string(),
            data: event.data.clone(),
        },
        _ => TimelineSessionEvent::Other { seq },
    }
}

/// The `timeline` projection unit of `dsh-experimental-timeline` (`u057a`)
/// adapted onto the central registration contract. The initializer reads the
/// camelCase header record the oracle passes; a missing or malformed header
/// field yields the zero value of its type rather than a fabrication.
pub fn timeline_definition() -> ProjectionDefinition {
    let projection = TimelineProjection;
    ProjectionDefinition {
        key: TIMELINE_PROJECTION_KEY.to_string(),
        init: Box::new(move |header, inherited| {
            let lane_header = TimelineSessionHeader {
                id: header
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                created_at: header
                    .get("createdAt")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0),
                is_seeded: header
                    .get("isSeeded")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            };
            serde_json::to_value(projection.init(&lane_header, inherited)).unwrap_or(Value::Null)
        }),
        apply: Box::new(|state, event| {
            let Ok(decoded) = serde_json::from_value::<TimelineState>(state.clone()) else {
                return state.clone();
            };
            let next = dsh_experimental_timeline::units::u057a::apply_session_event(
                &decoded,
                &timeline_session_event(event),
            );
            serde_json::to_value(next).unwrap_or_else(|_| state.clone())
        }),
        wire: Some(ProjectionWire {
            view: Box::new(|state| {
                let Ok(decoded) = serde_json::from_value::<TimelineState>(state.clone()) else {
                    return Value::Null;
                };
                serde_json::to_value(TimelineProjection.wire_view(&decoded)).unwrap_or(Value::Null)
            }),
            summary: TimelineProjection.wire_summary(),
        }),
        state_version: u64::from(TIMELINE_STATE_VERSION),
    }
}

/// Adapter implementing the timeline lane's cross-lane registration facade
/// (`dsh-experimental-timeline` `u057a::SessionProjectionRegistry`) over the
/// central runtime. This is the seam implementation the lane's facade
/// anticipates: registration enters the real registry, and the returned
/// reader serves synchronous reads out of live session cells.
pub struct TimelineRegistrationAdapter {
    runtime: Arc<SessionProjectionRuntime>,
}

impl TimelineRegistrationAdapter {
    pub fn new(runtime: Arc<SessionProjectionRuntime>) -> Self {
        Self { runtime }
    }
}

impl dsh_experimental_timeline::units::u057a::SessionProjectionRegistry
    for TimelineRegistrationAdapter
{
    fn register_timeline_projection(
        &self,
        _projection: TimelineProjection,
    ) -> Arc<dyn dsh_experimental_timeline::units::u057a::TimelineReader> {
        // Sharing the key at the same version is the oracle's idempotent
        // re-registration; only a foreign registration at a conflicting
        // version or summary can fail, and that deployment misconfiguration
        // must be loud.
        self.runtime
            .register(timeline_definition())
            .expect("timeline projection registration conflict");
        Arc::new(TimelineRuntimeReader {
            runtime: Arc::clone(&self.runtime),
        })
    }
}

/// Synchronous timeline reader over the runtime's live cells. Reads for a
/// session that is not attached — cold or detached — yield the projection's
/// initial state for that id, the same value an empty log would fold to;
/// attached sessions always read through the registry's catch-up path.
struct TimelineRuntimeReader {
    runtime: Arc<SessionProjectionRuntime>,
}

impl dsh_experimental_timeline::units::u057a::TimelineReader for TimelineRuntimeReader {
    fn state_of(&self, session_id: &str) -> TimelineState {
        let initial = |inherited: u64| TimelineState::new(session_id, 0.0, inherited, false);
        let id = SessionId::from(session_id);
        let Some(facade) = self.runtime.facade_of(&id) else {
            return initial(0);
        };
        let inherited = facade.inherited_event_count();
        self.runtime
            .registry()
            .state_of(TIMELINE_PROJECTION_KEY, facade.as_ref())
            .and_then(|value| serde_json::from_value::<TimelineState>(value).ok())
            .unwrap_or_else(|| initial(inherited))
    }
}

/// Adapter implementing the turn-outline lane's cordis-facing registration
/// facade (`dsh-session-session-turn-outline` `u032b::SessionProjectionRegistryFacade`)
/// over the central runtime. Registration is effect-owned exactly as the lane
/// contract requires: the returned registration reference is released when
/// the plugin fiber's effects dispose, removing `turnOutline` from live
/// participation after its final release.
pub struct TurnOutlineRegistrationAdapter {
    runtime: Arc<SessionProjectionRuntime>,
}

impl TurnOutlineRegistrationAdapter {
    pub fn new(runtime: Arc<SessionProjectionRuntime>) -> Self {
        Self { runtime }
    }

    /// The service wrapper value a host mounts under the lane's
    /// `sessionProjections` injection key.
    pub fn into_service(self) -> turn_outline::SessionProjectionRegistryService {
        turn_outline::SessionProjectionRegistryService::new(Arc::new(self))
    }
}

#[dsh_prelude::async_trait]
impl turn_outline::SessionProjectionRegistryFacade for TurnOutlineRegistrationAdapter {
    async fn register_turn_outline(
        &self,
        ctx: &dsh_cordis::Context,
        _definition: turn_outline::TurnOutlineProjectionDefinition,
    ) -> anyhow::Result<()> {
        self.runtime
            .register(turn_outline_definition())
            .map_err(anyhow::Error::msg)?;
        let registry = Arc::clone(self.runtime.registry());
        ctx.effect(move || async move {
            registry.release(turn_outline::PROJECTION_KEY);
        })
        .map_err(|error| anyhow::anyhow!("turnOutline registration effect: {error}"))?;
        Ok(())
    }
}

/// Adapter implementing the tool-todo lane's registration seam
/// (`dsh-todo-tool-todo` `u026c::SessionProjectionsFacade`) over the central
/// runtime. The lane's registration payload is authoritative for key,
/// version, and summary; the fold itself is the lane's own.
pub struct TodosRegistrationAdapter {
    runtime: Arc<SessionProjectionRuntime>,
}

impl TodosRegistrationAdapter {
    pub fn new(runtime: Arc<SessionProjectionRuntime>) -> Self {
        Self { runtime }
    }
}

impl dsh_todo_tool_todo::units::u026c::SessionProjectionsFacade for TodosRegistrationAdapter {
    fn register_todos(
        &mut self,
        registration: dsh_todo_tool_todo::units::u026c::TodosProjectionRegistration,
    ) {
        // The facade trait cannot fail; a conflicting foreign registration of
        // the same key is deployment misconfiguration and must be loud.
        debug_assert_eq!(registration.key, TODOS_PROJECTION_KEY);
        self.runtime
            .register(todos_definition())
            .expect("todos projection registration conflict");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::session_header::SessionHeader;
    use dsh_core_session::units::u023a::SessionEventInput;
    use dsh_prelude::serde_json::json;

    fn header(id: &str) -> SessionHeader {
        SessionHeader {
            version: dsh_core::events::SESSION_FORMAT_VERSION,
            id: SessionId::from(id),
            created_at: 1000,
            is_seeded: false,
            cwd: None,
            parent_session: None,
            origin: None,
            delegation_depth: None,
            agent_preset: None,
        }
    }

    fn input(kind: &str, data: Value) -> SessionEventInput {
        SessionEventInput {
            kind: kind.to_string(),
            data,
            surface_op: None,
            source_event_seqs: None,
            ignorable: None,
            time: None,
        }
    }

    fn surface_input(kind: &str, data: Value) -> SessionEventInput {
        SessionEventInput {
            kind: kind.to_string(),
            data,
            surface_op: Some(json!("append")),
            source_event_seqs: None,
            ignorable: None,
            time: None,
        }
    }

    #[test]
    fn ready_units_drive_from_committed_events() {
        let runtime = SessionProjectionRuntime::new();
        let keys = runtime.register_ready_units().expect("register");
        assert_eq!(
            keys,
            vec![
                "todos",
                "turnOutline",
                "sessionStats",
                "timeline",
                "tokenMeasurement",
                "tokenUsage",
                "contextPressure",
                "contextBreakdown",
                "sessionListMetadata",
            ]
        );

        let session = LiveSession::new(header("018f4f3c-9b7a-7c8a-8f3a-2c9a1b4d5e6f"), Vec::new())
            .expect("session");
        let attached = runtime.attach(&session);

        session
            .append(input("turn/start", json!({ "turn": 1 })))
            .expect("append");
        session
            .append(input(
                "todo/write",
                json!({ "todos": [{ "content": "wire it", "status": "in_progress" }] }),
            ))
            .expect("append");
        session
            .append(input(
                "turn/end",
                json!({ "turn": 1, "reason": { "kind": "completed" } }),
            ))
            .expect("append");

        let snapshot = runtime
            .registry()
            .snapshot(attached.facade().as_ref(), None);
        assert_eq!(snapshot.as_of_seq, 2);
        let todos = &snapshot.values["todos"];
        assert_eq!(todos[0]["content"], json!("wire it"));
        let stats = &snapshot.values["sessionStats"];
        assert_eq!(stats["steps"], json!(0));
        let timeline = &snapshot.values["timeline"];
        assert!(timeline.is_object());
    }

    #[test]
    fn token_and_list_metadata_projections_drive_from_committed_events() {
        let runtime = SessionProjectionRuntime::new();
        runtime.register_ready_units().expect("register");
        let session = LiveSession::new(header("018f4f3c-9b7a-7c8a-8f3a-2c9a1b4d5e77"), Vec::new())
            .expect("session");
        let attached = runtime.attach(&session);

        session
            .append(surface_input(
                "user/message",
                json!({
                    "id": "u1",
                    "role": "user",
                    "content": [{ "type": "text", "text": "abcd" }],
                    "source": { "kind": "user" },
                }),
            ))
            .expect("append user");
        session
            .append(input("turn/start", json!({ "turn": 1 })))
            .expect("append turn");
        session
            .append(input("step/start", json!({ "turn": 1, "step": 0 })))
            .expect("append step start");
        session
            .append(surface_input(
                "assistant/message",
                json!({
                    "turn": 1,
                    "step": 0,
                    "stream": [],
                    "message": {
                        "id": "a1",
                        "role": "assistant",
                        "content": [{ "type": "text", "text": "abcd" }],
                        "source": { "kind": "model", "provider": "mock", "model": "mock" },
                    },
                    "usage": { "inputTokens": 100, "outputTokens": 10 },
                }),
            ))
            .expect("append assistant");
        session
            .append(input("step/end", json!({ "turn": 1, "step": 0 })))
            .expect("append step end");

        let snapshot = runtime
            .registry()
            .snapshot(attached.facade().as_ref(), None);
        assert_eq!(
            snapshot.values["tokenUsage"],
            json!({
                "uncachedInputTokens": 100,
                "outputTokens": 10,
                "cacheReadTokens": 0,
                "cacheWriteTokens": 0,
            })
        );
        assert_eq!(
            snapshot.values["contextPressure"]["pressureTokens"],
            json!(100)
        );
        assert_eq!(
            snapshot.values["contextPressure"]["projectedTokens"],
            json!(109)
        );
        assert_eq!(
            snapshot.values["contextBreakdown"]["messageTokens"],
            json!(18)
        );
        assert_eq!(
            snapshot.values["sessionListMetadata"]["blank"],
            json!(false)
        );
        assert!(snapshot.values["sessionListMetadata"]["lastPromptAt"].is_number());

        let checkpoint = runtime.registry().checkpoint(attached.facade().as_ref());
        assert_eq!(checkpoint["tokenMeasurement"].ver, 2);
        assert_eq!(checkpoint["tokenUsage"].ver, 2);
        assert_eq!(checkpoint["contextPressure"].ver, 6);
        assert_eq!(checkpoint["contextBreakdown"].ver, 7);
        assert_eq!(checkpoint["sessionListMetadata"].ver, 1);
    }

    #[test]
    fn turn_start_clears_todos_and_stats_count_steps() {
        let runtime = SessionProjectionRuntime::new();
        runtime.register_ready_units().expect("register");
        let session = LiveSession::new(header("018f4f3c-9b7a-7c8a-8f3a-2c9a1b4d5e70"), Vec::new())
            .expect("session");
        let attached = runtime.attach(&session);

        session
            .append(input("turn/start", json!({ "turn": 1 })))
            .expect("append");
        session
            .append(input("step/start", json!({ "turn": 1, "step": 0 })))
            .expect("append");
        session
            .append(input("step/end", json!({ "turn": 1, "step": 0 })))
            .expect("append");
        session
            .append(input(
                "todo/write",
                json!({ "todos": [{ "content": "done", "status": "completed" }] }),
            ))
            .expect("append");
        session
            .append(input(
                "turn/end",
                json!({ "turn": 1, "reason": { "kind": "completed" } }),
            ))
            .expect("append");
        // Next turn start clears the standing todo list.
        session
            .append(input("turn/start", json!({ "turn": 2 })))
            .expect("append");

        let snapshot = runtime
            .registry()
            .snapshot(attached.facade().as_ref(), None);
        assert_eq!(snapshot.values["todos"], json!(null));
        assert_eq!(snapshot.values["sessionStats"]["steps"], json!(1));
        assert_eq!(snapshot.values["sessionStats"]["turns"], json!(1));
    }

    #[test]
    fn seeded_fork_catches_up_through_first_drive() {
        let runtime = SessionProjectionRuntime::new();
        runtime.register_ready_units().expect("register");
        let source = LiveSession::new(header("018f4f3c-9b7a-7c8a-8f3a-2c9a1b4d5e71"), Vec::new())
            .expect("session");
        let _attached_source = runtime.attach(&source);
        source
            .append(input("turn/start", json!({ "turn": 1 })))
            .expect("append");
        source
            .append(input(
                "todo/write",
                json!({ "todos": [{ "content": "inherited", "status": "pending" }] }),
            ))
            .expect("append");
        source
            .append(input(
                "turn/end",
                json!({ "turn": 1, "reason": { "kind": "completed" } }),
            ))
            .expect("append");

        let fork = source
            .fork(
                None,
                SessionId::from("018f4f3c-9b7a-7c8a-8f3a-2c9a1b4d5e72"),
            )
            .expect("fork");
        let attached = runtime.attach(&fork);
        // The fork seed is already non-empty at attach time; the first live
        // event must catch the inherited prefix up before folding it.
        fork.append(input("turn/start", json!({ "turn": 2 })))
            .expect("append");

        let snapshot = runtime
            .registry()
            .snapshot(attached.facade().as_ref(), None);
        // turn/start of turn 2 clears the inherited standing list.
        assert_eq!(snapshot.values["todos"], json!(null));
        let checkpoint = runtime.registry().checkpoint(attached.facade().as_ref());
        assert!(checkpoint.contains_key("todos"));
        assert!(checkpoint["todos"].seq >= 0);
    }

    #[test]
    fn timeline_registration_adapter_registers_and_reads() {
        let runtime = SessionProjectionRuntime::new();
        runtime.register_ready_units().expect("register");
        let adapter = TimelineRegistrationAdapter::new(Arc::clone(&runtime));
        let reader = <TimelineRegistrationAdapter as dsh_experimental_timeline::units::u057a::SessionProjectionRegistry>::register_timeline_projection(
            &adapter,
            TimelineProjection,
        );

        let id = "018f4f3c-9b7a-7c8a-8f3a-2c9a1b4d5e73";
        let session = LiveSession::new(header(id), Vec::new()).expect("session");
        let _attached = runtime.attach(&session);
        session
            .append(input("turn/start", json!({ "turn": 1 })))
            .expect("append");
        session
            .append(input(
                "tool/call",
                json!({ "turn": 1, "step": 0, "callId": "c1", "name": "bash", "arguments": "{}" }),
            ))
            .expect("append");

        let state = reader.state_of(id);
        assert_eq!(state.tool_count, 1);
        assert!(state.has_turn);
    }

    #[test]
    fn surface_events_reach_turn_outline() {
        let runtime = SessionProjectionRuntime::new();
        runtime.register_ready_units().expect("register");
        let session = LiveSession::new(header("018f4f3c-9b7a-7c8a-8f3a-2c9a1b4d5e74"), Vec::new())
            .expect("session");
        let attached = runtime.attach(&session);

        session
            .append(input("turn/start", json!({ "turn": 1 })))
            .expect("append");
        session
            .append(surface_input(
                "user/message",
                json!({
                    "id": "u-outline",
                    "role": "user",
                    "source": { "kind": "user" },
                    "content": [{ "type": "text", "text": "hello outline" }],
                }),
            ))
            .expect("append");
        session
            .append(input(
                "turn/end",
                json!({ "turn": 1, "reason": { "kind": "completed" } }),
            ))
            .expect("append");

        let snapshot = runtime
            .registry()
            .snapshot(attached.facade().as_ref(), None);
        let outline = &snapshot.values["turnOutline"];
        assert_eq!(outline[0]["prompt"], json!("hello outline"));
        assert_eq!(outline[0]["turn"], json!(1));
    }

    struct ProjectionsProvider {
        service: Arc<turn_outline::SessionProjectionRegistryService>,
    }

    #[dsh_prelude::async_trait]
    impl dsh_cordis::Plugin for ProjectionsProvider {
        fn name(&self) -> &'static str {
            "test-projections-provider"
        }

        async fn apply(&self, ctx: &dsh_cordis::Context) -> anyhow::Result<()> {
            ctx.provide(
                turn_outline::SESSION_PROJECTIONS_SERVICE_KEY,
                Arc::clone(&self.service),
            )?;
            Ok(())
        }
    }

    #[tokio::test]
    async fn turn_outline_plugin_registration_is_effect_owned() {
        let runtime = SessionProjectionRuntime::new();
        let service =
            Arc::new(TurnOutlineRegistrationAdapter::new(Arc::clone(&runtime)).into_service());
        let mut cordis = dsh_cordis::Runtime::new();
        cordis
            .mount(&ProjectionsProvider { service })
            .await
            .expect("mount provider");
        cordis
            .mount(&turn_outline::TurnOutlinePlugin)
            .await
            .expect("mount turn-outline");

        let session = LiveSession::new(header("018f4f3c-9b7a-7c8a-8f3a-2c9a1b4d5e75"), Vec::new())
            .expect("session");
        let attached = runtime.attach(&session);
        session
            .append(input("turn/start", json!({ "turn": 1 })))
            .expect("append");
        let snapshot = runtime
            .registry()
            .snapshot(attached.facade().as_ref(), None);
        assert!(
            snapshot.values.contains_key("turnOutline"),
            "mounted plugin registers the live unit"
        );

        cordis.shutdown().await;
        session
            .append(input(
                "turn/end",
                json!({ "turn": 1, "reason": { "kind": "completed" } }),
            ))
            .expect("append");
        let snapshot = runtime
            .registry()
            .snapshot(attached.facade().as_ref(), None);
        assert!(
            !snapshot.values.contains_key("turnOutline"),
            "fiber teardown releases the registration"
        );
    }

    #[test]
    fn todos_facade_adapter_registers_lane_payload() {
        use dsh_todo_tool_todo::units::u026c::{
            SessionProjectionsFacade, TodosProjectionRegistration,
        };
        let runtime = SessionProjectionRuntime::new();
        let mut adapter = TodosRegistrationAdapter::new(Arc::clone(&runtime));
        adapter.register_todos(TodosProjectionRegistration::default());

        let session = LiveSession::new(header("018f4f3c-9b7a-7c8a-8f3a-2c9a1b4d5e76"), Vec::new())
            .expect("session");
        let attached = runtime.attach(&session);
        session
            .append(input(
                "todo/write",
                json!({ "todos": [{ "content": "via facade", "status": "pending" }] }),
            ))
            .expect("append");
        let snapshot = runtime
            .registry()
            .snapshot(attached.facade().as_ref(), None);
        assert_eq!(snapshot.values["todos"][0]["content"], json!("via facade"));
    }
}
