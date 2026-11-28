//! Capture coordinator ported from `packages/session/session-telemetry/src/coordinator.ts`.
//!
//! The TypeScript coordinator reads cordis' session store and named event bus
//! directly.  Those runtime APIs are owned by other migration lanes, so this
//! unit defines deliberately narrow facades for exactly the members consumed
//! by the oracle: snapshot/identity reads on a Session, the five capture
//! notifications, and the already-live session sweep.  No capture policy lives
//! behind those facades; all ordering, cursor, severity, redaction, lifecycle,
//! and containment behavior below is implemented here.

use super::types::{
    SessionTelemetryAttributes, SessionTelemetryChannel, SessionTelemetryRecord,
    SessionTelemetryResult, SessionTelemetrySeverity, SessionTelemetrySink,
    SessionTelemetrySourceEnvelope, SessionTelemetrySourceEvent,
};
use dsh_core::{
    AgentId, SessionId, SessionLogOffset, SessionSeq, SessionSeqCursor, events::EventEnvelope,
    session_header::SessionHeader,
};
use dsh_prelude::{
    chrono::Utc,
    serde::{Deserialize, Serialize},
    serde_json::{Value, json},
};
use std::{
    collections::HashMap,
    error::Error,
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

/// Disposer returned by a listener or redaction-rule registration.
pub type Registration = Box<dyn FnOnce() + Send>;

pub type SessionListener = Arc<dyn Fn(Arc<dyn SessionTelemetrySession>) + Send + Sync>;
pub type SessionEventListener =
    Arc<dyn Fn(Arc<dyn SessionTelemetrySession>, EventEnvelope) + Send + Sync>;
pub type AgentErrorListener = Arc<dyn Fn(AgentErrorReport) + Send + Sync>;

/// Narrow read surface of one canonical Session object.
///
/// Implementations must return snapshots in canonical sequence order and keep
/// `first_lifecycle_seq` exactly as the core Session constructor computes it:
/// the fork-inherited cut for a fresh seeded fork, otherwise the first live
/// sequence after the constructor seed.  Object identity is supplied by the
/// `Arc` implementing this trait; no extra key method is required.
pub trait SessionTelemetrySession: Send + Sync + 'static {
    fn id(&self) -> SessionId;
    fn header(&self) -> SessionHeader;
    fn inherited_event_count(&self) -> SessionLogOffset;
    fn first_lifecycle_seq(&self) -> SessionLogOffset;
    fn snapshot_events(&self, from: SessionLogOffset) -> Vec<EventEnvelope>;
}

/// Narrow identity surface of the agent that produced `agent/error`.
pub trait SessionTelemetryAgent: Send + Sync + 'static {
    fn id(&self) -> AgentId;
    fn session(&self) -> Arc<dyn SessionTelemetrySession>;
}

/// Normalized form of the live bus' arbitrary thrown value.
///
/// Rust has no JS `Error` object with a mutable `name` property.  Producers
/// can preserve a precise error name through [`ThrownError::named`], while
/// [`ThrownError::from_error`] supplies the JS-compatible fallback name `Error`;
/// use [`ThrownError::from_typed_error`] to preserve a concrete Rust type name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThrownError {
    pub name: String,
    pub message: String,
}

impl ThrownError {
    /// Normalize a non-Error-like value; equivalent to `new Error(String(value))` in JS.
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            name: "Error".to_owned(),
            message: message.into(),
        }
    }

    /// Preserve an exact operational-record identity.
    pub fn named(name: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            message: message.into(),
        }
    }

    /// Normalize a type-erased Rust error value.  Concrete type identity is not
    /// recoverable from `dyn Error`; use [`ThrownError::named`] or
    /// [`ThrownError::from_typed_error`] when the operational name matters.
    pub fn from_error(error: &(dyn Error + 'static)) -> Self {
        Self::new(error.to_string())
    }

    /// Normalize a concrete Rust error using its unqualified Rust type name.
    pub fn from_typed_error<E>(error: &E) -> Self
    where
        E: Error + 'static,
    {
        let qualified = std::any::type_name::<E>();
        let name = qualified.rsplit("::").next().unwrap_or(qualified);
        Self::named(name, error.to_string())
    }
}

/// One `agent/error` bus emission normalized at the bus boundary.
#[derive(Clone)]
pub struct AgentErrorReport {
    pub agent: Arc<dyn SessionTelemetryAgent>,
    pub turn: u64,
    pub step: u64,
    pub error: ThrownError,
}

/// Narrow capture bus consumed by the coordinator.
///
/// Registration order is invocation order.  Disposing a registration removes
/// exactly that listener.  Callbacks are synchronous, matching cordis' emit
/// contract; the coordinator contains panics and returned backend/redaction
/// errors inside every callback.
pub trait SessionTelemetryBus: Send + Sync {
    fn list_sessions(&self) -> Vec<Arc<dyn SessionTelemetrySession>>;
    fn on_session_created(&self, listener: SessionListener) -> Registration;
    fn on_session_disposed(&self, listener: SessionListener) -> Registration;
    fn on_session_event(&self, listener: SessionEventListener) -> Registration;
    fn on_session_flush(&self, listener: SessionListener) -> Registration;
    fn on_agent_error(&self, listener: AgentErrorListener) -> Registration;
}

/// Deployment-selected capture mode and history policy.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTelemetryCaptureOptions {
    /// Follow live events, or wait for explicit capture; defaults to live.
    #[serde(default)]
    pub capture: SessionTelemetryCapture,
    /// Include inherited fork history and stored history from earlier lifecycles.
    #[serde(default)]
    pub include_history: bool,
}

/// Whether capture follows live events or reads the canonical log only when requested.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SessionTelemetryCapture {
    #[default]
    Live,
    OnDemand,
}

/// Logger seam matching cordis' `ctx.logger.warn` use.
pub trait SessionTelemetryLogger: Send + Sync + 'static {
    fn warn(&self, message: &str);
}

/// Default logger backed by `tracing`.
pub struct TracingSessionTelemetryLogger;

impl SessionTelemetryLogger for TracingSessionTelemetryLogger {
    fn warn(&self, message: &str) {
        dsh_prelude::tracing::warn!("{message}");
    }
}

/// Redaction extension point for `session-telemetry/record`.
///
/// Listeners stack outermost-first in registration order.  Calling `next`
/// delegates to the remaining listeners and ultimately returns the unchanged
/// candidate clone; not calling it replaces everything beneath.  A listener
/// returns an error to withhold that one record fail-closed.
pub trait SessionTelemetryRecordRule: Send + Sync + 'static {
    fn redact(
        &self,
        record: &SessionTelemetryRecord,
        next: SessionTelemetryRecordNext<'_>,
    ) -> SessionTelemetryResult<SessionTelemetryRecord>;
}

impl<F> SessionTelemetryRecordRule for F
where
    F: for<'a> Fn(
            &SessionTelemetryRecord,
            SessionTelemetryRecordNext<'a>,
        ) -> SessionTelemetryResult<SessionTelemetryRecord>
        + Send
        + Sync
        + 'static,
{
    fn redact(
        &self,
        record: &SessionTelemetryRecord,
        next: SessionTelemetryRecordNext<'_>,
    ) -> SessionTelemetryResult<SessionTelemetryRecord> {
        self(record, next)
    }
}

/// One-shot continuation into the remaining redaction layers.
///
/// Dropping it replaces everything beneath the current listener, exactly like
/// a cordis waterfall listener that returns without calling `next()`.
pub struct SessionTelemetryRecordNext<'a>(
    Box<dyn FnOnce() -> SessionTelemetryResult<SessionTelemetryRecord> + 'a>,
);

impl<'a> SessionTelemetryRecordNext<'a> {
    fn new(
        continuation: impl FnOnce() -> SessionTelemetryResult<SessionTelemetryRecord> + 'a,
    ) -> Self {
        Self(Box::new(continuation))
    }

    pub fn run(self) -> SessionTelemetryResult<SessionTelemetryRecord> {
        (self.0)()
    }
}

type SharedRule = Arc<dyn SessionTelemetryRecordRule>;

/// Instance-owned synchronous redaction waterfall.
#[derive(Default)]
pub struct SessionTelemetryRecordWaterfall {
    next_id: AtomicU64,
    rules: Arc<Mutex<Vec<(u64, SharedRule)>>>,
}

impl SessionTelemetryRecordWaterfall {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append a rule as the new innermost layer.  The returned disposer removes it.
    pub fn register_rule(&self, rule: impl SessionTelemetryRecordRule) -> Registration {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.rules
            .lock()
            .expect("telemetry redaction rules poisoned")
            .push((id, Arc::new(rule)));
        let rules = self.rules.clone();
        Box::new(move || {
            rules
                .lock()
                .expect("telemetry redaction rules poisoned")
                .retain(|(candidate, _)| *candidate != id);
        })
    }

    /// Dispatch the candidate through a snapshot of the currently mounted rules.
    pub fn redact(
        &self,
        record: &SessionTelemetryRecord,
    ) -> SessionTelemetryResult<SessionTelemetryRecord> {
        let rules = self
            .rules
            .lock()
            .expect("telemetry redaction rules poisoned")
            .iter()
            .map(|(_, rule)| rule.clone())
            .collect::<Vec<_>>();
        dispatch_rules(&rules, 0, record)
    }
}

fn dispatch_rules(
    rules: &[SharedRule],
    index: usize,
    record: &SessionTelemetryRecord,
) -> SessionTelemetryResult<SessionTelemetryRecord> {
    let Some(rule) = rules.get(index) else {
        return Ok(record.clone());
    };
    rule.redact(
        record,
        SessionTelemetryRecordNext::new(move || dispatch_rules(rules, index + 1, record)),
    )
}

/// Insertion-ordered adopted set, matching JavaScript `Set<Session>` iteration.
#[derive(Default)]
struct AdoptedSessions {
    entries: Vec<(usize, Arc<dyn SessionTelemetrySession>)>,
}

impl AdoptedSessions {
    fn contains(&self, key: usize) -> bool {
        self.entries.iter().any(|(candidate, _)| *candidate == key)
    }

    fn insert(&mut self, key: usize, session: Arc<dyn SessionTelemetrySession>) -> bool {
        if self.contains(key) {
            return false;
        }
        self.entries.push((key, session));
        true
    }

    fn remove(&mut self, key: usize) -> bool {
        let Some(position) = self
            .entries
            .iter()
            .position(|(candidate, _)| *candidate == key)
        else {
            return false;
        };
        self.entries.remove(position);
        true
    }

    fn snapshot(&self) -> Vec<Arc<dyn SessionTelemetrySession>> {
        self.entries
            .iter()
            .map(|(_, session)| session.clone())
            .collect()
    }

    fn clear(&mut self) {
        self.entries.clear();
    }
}

struct HandoffEntry {
    session: Weak<dyn SessionTelemetrySession>,
    cursor: SessionSeqCursor,
}

type HandoffCursors = Mutex<HashMap<usize, HandoffEntry>>;

fn handoff_cursors() -> &'static HandoffCursors {
    static CURSORS: OnceLock<HandoffCursors> = OnceLock::new();
    CURSORS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn session_key(session: &Arc<dyn SessionTelemetrySession>) -> usize {
    Arc::as_ptr(session) as *const () as usize
}

fn lookup_cursor(session: &Arc<dyn SessionTelemetrySession>) -> Option<SessionSeqCursor> {
    let key = session_key(session);
    let mut cursors = handoff_cursors()
        .lock()
        .expect("telemetry handoff cursors poisoned");
    cursors.retain(|_, entry| entry.session.upgrade().is_some());
    let entry = cursors.get(&key)?;
    let existing = entry.session.upgrade()?;
    if Arc::ptr_eq(&existing, session) {
        Some(entry.cursor)
    } else {
        None
    }
}

fn store_cursor(session: &Arc<dyn SessionTelemetrySession>, cursor: SessionSeqCursor) {
    let key = session_key(session);
    let mut cursors = handoff_cursors()
        .lock()
        .expect("telemetry handoff cursors poisoned");
    cursors.retain(|_, entry| entry.session.upgrade().is_some());
    cursors.insert(
        key,
        HandoffEntry {
            session: Arc::downgrade(session),
            cursor,
        },
    );
}

struct CoordinatorInner {
    backend: Arc<dyn SessionTelemetrySink>,
    redaction: Arc<SessionTelemetryRecordWaterfall>,
    logger: Arc<dyn SessionTelemetryLogger>,
    options: SessionTelemetryCaptureOptions,
    adopted: Mutex<AdoptedSessions>,
}

impl CoordinatorInner {
    fn adopt(&self, session: Arc<dyn SessionTelemetrySession>) {
        let key = session_key(&session);
        {
            let mut adopted = self
                .adopted
                .lock()
                .expect("telemetry adopted sessions poisoned");
            if !adopted.insert(key, session.clone()) {
                return;
            }
        }
        self.capture_session(session, None);
    }

    fn adopted_contains(&self, session: &Arc<dyn SessionTelemetrySession>) -> bool {
        self.adopted
            .lock()
            .expect("telemetry adopted sessions poisoned")
            .contains(session_key(session))
    }

    fn retire_adopted(&self, session: &Arc<dyn SessionTelemetrySession>) -> bool {
        self.adopted
            .lock()
            .expect("telemetry adopted sessions poisoned")
            .remove(session_key(session))
    }

    fn adopted_snapshot(&self) -> Vec<Arc<dyn SessionTelemetrySession>> {
        self.adopted
            .lock()
            .expect("telemetry adopted sessions poisoned")
            .snapshot()
    }

    fn clear_adopted(&self) {
        self.adopted
            .lock()
            .expect("telemetry adopted sessions poisoned")
            .clear();
    }

    fn capture_session(
        &self,
        session: Arc<dyn SessionTelemetrySession>,
        through_seq: Option<SessionSeq>,
    ) {
        let start = session.first_lifecycle_seq().get();
        let initial = if self.options.include_history || start == 0 {
            SessionSeqCursor::EMPTY
        } else {
            SessionSeqCursor::try_from(start as i64 - 1)
                .expect("firstLifecycleSeq is a validated safe sequence boundary")
        };
        let cursor = lookup_cursor(&session).unwrap_or(initial);
        let from = u64::try_from(cursor.get() + 1)
            .ok()
            .and_then(|offset| SessionLogOffset::try_from(offset).ok())
            .unwrap_or(SessionLogOffset::ZERO);
        for event in session.snapshot_events(from) {
            if through_seq.is_some_and(|through| event.seq > through) {
                break;
            }
            let session = session.clone();
            self.contain(move || self.capture_event(session, event));
        }
    }

    fn capture_event(
        &self,
        session: Arc<dyn SessionTelemetrySession>,
        event: EventEnvelope,
    ) -> SessionTelemetryResult {
        let candidate = SessionTelemetryRecord {
            source_event: Some(SessionTelemetrySourceEvent {
                session_id: session.id(),
                envelope: SessionTelemetrySourceEnvelope::from(&event),
            }),
            channel: SessionTelemetryChannel::Ledger,
            time: event.time,
            severity: severity_of(&event),
            attributes: identity_of(session.as_ref(), &event),
            // `serde_json::Value` cloning is a deep copy, preserving the exact
            // mutable-copy isolation of TypeScript `structuredClone(data)`.
            body: event.data.clone(),
        };
        let redacted = self.redaction.redact(&candidate)?;
        self.deliver(session, redacted, Some(event.seq))
    }

    fn deliver(
        &self,
        session: Arc<dyn SessionTelemetrySession>,
        record: SessionTelemetryRecord,
        seq: Option<SessionSeq>,
    ) -> SessionTelemetryResult {
        self.backend.emit(record)?;
        if let Some(seq) = seq {
            store_cursor(&session, SessionSeqCursor::from_seq(seq));
        }
        Ok(())
    }

    fn hint_flush(&self, session: Arc<dyn SessionTelemetrySession>) -> SessionTelemetryResult {
        if self.adopted_contains(&session) {
            self.backend.flush()?;
        }
        Ok(())
    }

    fn relay_agent_error(&self, report: AgentErrorReport) -> SessionTelemetryResult {
        let session = report.agent.session();
        let mut attributes = SessionTelemetryAttributes::new();
        attributes.insert("telemetry.op".to_owned(), "agent-error".into());
        attributes.insert("session.id".to_owned(), session.id().to_string().into());
        attributes.insert("agent.id".to_owned(), report.agent.id().to_string().into());
        attributes.insert("error.name".to_owned(), report.error.name.clone().into());
        attributes.insert("turn".to_owned(), report.turn.into());
        attributes.insert("step".to_owned(), report.step.into());
        let record = SessionTelemetryRecord {
            source_event: None,
            channel: SessionTelemetryChannel::Ops,
            time: now_millis(),
            severity: SessionTelemetrySeverity::Error,
            attributes,
            body: json!({
                "name": report.error.name,
                "message": report.error.message,
            }),
        };
        let redacted = self.redaction.redact(&record)?;
        self.deliver(session, redacted, None)
    }

    fn shutdown_record(
        &self,
        session: &Arc<dyn SessionTelemetrySession>,
    ) -> SessionTelemetryRecord {
        let mut attributes = SessionTelemetryAttributes::new();
        attributes.insert("telemetry.op".to_owned(), "shutdown".into());
        attributes.insert("session.id".to_owned(), session.id().to_string().into());
        SessionTelemetryRecord {
            source_event: None,
            channel: SessionTelemetryChannel::Ops,
            time: now_millis(),
            severity: SessionTelemetrySeverity::Info,
            attributes,
            body: json!({ "op": "shutdown" }),
        }
    }

    fn deliver_shutdown(
        &self,
        session: Arc<dyn SessionTelemetrySession>,
    ) -> SessionTelemetryResult {
        let record = self.shutdown_record(&session);
        let redacted = self.redaction.redact(&record)?;
        self.deliver(session, redacted, None)
    }

    fn contain(&self, step: impl FnOnce() -> SessionTelemetryResult) {
        let outcome = catch_unwind(AssertUnwindSafe(step));
        let failure = match outcome {
            Ok(Ok(())) => return,
            Ok(Err(error)) => error.to_string(),
            Err(payload) => panic_message(payload.as_ref()),
        };
        self.logger
            .warn(&format!("telemetry: capture step failed: {failure}"));
    }
}

/// Capture coordinator for one backend.
///
/// Dropping the coordinator unregisters its live listeners but cannot await the
/// backend.  Integrations must call [`Self::shutdown`] at their fiber disposal
/// edge to reproduce the oracle's shutdown-marker and drain ordering.
pub struct SessionTelemetryCoordinator {
    inner: Arc<CoordinatorInner>,
    registrations: Mutex<Vec<Registration>>,
    shutdown_started: AtomicBool,
}

impl SessionTelemetryCoordinator {
    /// Install capture using tracing-backed warnings.
    pub fn new(
        bus: Arc<dyn SessionTelemetryBus>,
        backend: Arc<dyn SessionTelemetrySink>,
        redaction: Arc<SessionTelemetryRecordWaterfall>,
        options: SessionTelemetryCaptureOptions,
    ) -> Self {
        Self::with_logger(
            bus,
            backend,
            redaction,
            Arc::new(TracingSessionTelemetryLogger),
            options,
        )
    }

    /// Install capture with an explicit logger (the integration seam for cordis).
    pub fn with_logger(
        bus: Arc<dyn SessionTelemetryBus>,
        backend: Arc<dyn SessionTelemetrySink>,
        redaction: Arc<SessionTelemetryRecordWaterfall>,
        logger: Arc<dyn SessionTelemetryLogger>,
        options: SessionTelemetryCaptureOptions,
    ) -> Self {
        let inner = Arc::new(CoordinatorInner {
            backend,
            redaction,
            logger,
            options,
            adopted: Mutex::new(AdoptedSessions::default()),
        });
        let mut registrations = Vec::new();

        if options.capture == SessionTelemetryCapture::Live {
            let weak = Arc::downgrade(&inner);
            registrations.push(bus.on_session_created(Arc::new(move |session| {
                if let Some(inner) = weak.upgrade() {
                    let step_inner = inner.clone();
                    inner.contain(move || {
                        step_inner.adopt(session);
                        Ok(())
                    });
                }
            })));

            let weak = Arc::downgrade(&inner);
            registrations.push(bus.on_session_disposed(Arc::new(move |session| {
                if let Some(inner) = weak.upgrade() {
                    let step_inner = inner.clone();
                    inner.contain(move || {
                        if step_inner.retire_adopted(&session) {
                            step_inner.deliver_shutdown(session)?;
                        }
                        Ok(())
                    });
                }
            })));

            let weak = Arc::downgrade(&inner);
            registrations.push(bus.on_session_event(Arc::new(move |session, event| {
                if let Some(inner) = weak.upgrade() {
                    let step_inner = inner.clone();
                    inner.contain(move || step_inner.capture_event(session, event));
                }
            })));

            let weak = Arc::downgrade(&inner);
            registrations.push(bus.on_session_flush(Arc::new(move |session| {
                if let Some(inner) = weak.upgrade() {
                    let step_inner = inner.clone();
                    inner.contain(move || step_inner.hint_flush(session));
                }
            })));

            let weak = Arc::downgrade(&inner);
            registrations.push(bus.on_agent_error(Arc::new(move |report| {
                if let Some(inner) = weak.upgrade() {
                    let step_inner = inner.clone();
                    inner.contain(move || step_inner.relay_agent_error(report));
                }
            })));

            // The constructor sweep runs after listener installation, preserving
            // the enter/announce overlap semantics of the TypeScript oracle.
            for session in bus.list_sessions() {
                let step_inner = inner.clone();
                inner.contain(move || {
                    step_inner.adopt(session);
                    Ok(())
                });
            }
        }

        Self {
            inner,
            registrations: Mutex::new(registrations),
            shutdown_started: AtomicBool::new(false),
        }
    }

    /// Copy, redact, and hand over the canonical-log suffix after the handoff cursor.
    ///
    /// `through_seq` is an inclusive boundary.  Failures are contained per event,
    /// so one rejected record never starves later events in the same replay.
    pub fn capture_session(
        &self,
        session: Arc<dyn SessionTelemetrySession>,
        through_seq: Option<SessionSeq>,
    ) {
        self.inner.capture_session(session, through_seq)
    }

    /// Emit markers for still-live adopted sessions, unregister listeners, and drain the backend.
    ///
    /// Backend shutdown failure is logged as a warning and never fails application teardown.
    pub async fn shutdown(&self) {
        if self.shutdown_started.swap(true, Ordering::SeqCst) {
            return;
        }
        for session in self.inner.adopted_snapshot() {
            self.inner
                .contain(move || self.inner.deliver_shutdown(session));
        }
        self.inner.clear_adopted();
        self.unregister();
        if let Err(error) = self.inner.backend.shutdown().await {
            self.inner
                .logger
                .warn(&format!("telemetry: backend shutdown failed: {error}"));
        }
    }

    fn unregister(&self) {
        let mut registrations = self
            .registrations
            .lock()
            .expect("telemetry registrations poisoned");
        while let Some(unregister) = registrations.pop() {
            let _ = catch_unwind(AssertUnwindSafe(unregister));
        }
    }
}

/// Install a coordinator on a cordis fiber and forward fiber disposal to [`SessionTelemetryCoordinator::shutdown`].
///
/// The session/event notification surfaces are still supplied through the narrow
/// bus facade because the Rust session-store lane has not landed its named event
/// registry.  Capture listeners are fiber-independent registrations on that bus;
/// disposal ordering and backend quiescence are owned by the cordis effect here.
pub fn install_session_telemetry(
    ctx: &dsh_cordis::Context,
    bus: Arc<dyn SessionTelemetryBus>,
    backend: Arc<dyn SessionTelemetrySink>,
    redaction: Arc<SessionTelemetryRecordWaterfall>,
    options: SessionTelemetryCaptureOptions,
) -> Result<Arc<SessionTelemetryCoordinator>, dsh_cordis::ContextError> {
    install_session_telemetry_with_logger(
        ctx,
        bus,
        backend,
        redaction,
        Arc::new(TracingSessionTelemetryLogger),
        options,
    )
}

/// Install a coordinator on a cordis fiber with the host logger adapter.
pub fn install_session_telemetry_with_logger(
    ctx: &dsh_cordis::Context,
    bus: Arc<dyn SessionTelemetryBus>,
    backend: Arc<dyn SessionTelemetrySink>,
    redaction: Arc<SessionTelemetryRecordWaterfall>,
    logger: Arc<dyn SessionTelemetryLogger>,
    options: SessionTelemetryCaptureOptions,
) -> Result<Arc<SessionTelemetryCoordinator>, dsh_cordis::ContextError> {
    let coordinator = Arc::new(SessionTelemetryCoordinator::with_logger(
        bus, backend, redaction, logger, options,
    ));
    let effect_coordinator = coordinator.clone();
    ctx.effect(move || async move {
        effect_coordinator.shutdown().await;
    })?;
    Ok(coordinator)
}

impl Drop for SessionTelemetryCoordinator {
    fn drop(&mut self) {
        let mut registrations = self
            .registrations
            .lock()
            .expect("telemetry registrations poisoned");
        while let Some(unregister) = registrations.pop() {
            let _ = catch_unwind(AssertUnwindSafe(unregister));
        }
    }
}

/// Severity mapping owned by capture, not by receivers.
pub(crate) fn severity_of(event: &EventEnvelope) -> SessionTelemetrySeverity {
    match event.kind.as_str() {
        "tool/result"
            if event
                .data
                .get("message")
                .and_then(Value::as_object)
                .and_then(|message| message.get("isError"))
                .and_then(Value::as_bool)
                == Some(true) =>
        {
            SessionTelemetrySeverity::Error
        }
        "turn/end"
            if event
                .data
                .get("reason")
                .and_then(Value::as_object)
                .and_then(|reason| reason.get("kind"))
                .and_then(Value::as_str)
                == Some("error") =>
        {
            SessionTelemetrySeverity::Error
        }
        _ => SessionTelemetrySeverity::Info,
    }
}

/// Minimal identity attributes: envelope plus self-contained header facts.
pub(crate) fn identity_of(
    session: &dyn SessionTelemetrySession,
    event: &EventEnvelope,
) -> SessionTelemetryAttributes {
    let header = session.header();
    let mut attributes = SessionTelemetryAttributes::new();
    attributes.insert("session.id".to_owned(), session.id().to_string().into());
    attributes.insert("session.format_version".to_owned(), header.version.into());
    attributes.insert("event.type".to_owned(), event.kind.clone().into());
    attributes.insert("event.seq".to_owned(), u64::from(event.seq).into());
    if let Some(cwd) = header.cwd {
        attributes.insert("session.cwd".to_owned(), cwd.into());
    }
    if let Some(parent) = header.parent_session {
        attributes.insert("session.parent_id".to_owned(), parent.to_string().into());
    }
    if header.is_seeded {
        attributes.insert(
            "session.seed_length".to_owned(),
            session.inherited_event_count().get().into(),
        );
    }
    attributes
}

fn now_millis() -> i64 {
    Utc::now().timestamp_millis()
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "unknown panic".to_owned()
    }
}

#[derive(Default)]
struct BusState {
    sessions: Vec<Arc<dyn SessionTelemetrySession>>,
    created: Vec<(u64, SessionListener)>,
    disposed: Vec<(u64, SessionListener)>,
    events: Vec<(u64, SessionEventListener)>,
    flush: Vec<(u64, SessionListener)>,
    agent_errors: Vec<(u64, AgentErrorListener)>,
}

/// In-memory implementation of the narrow bus facade.
///
/// This is both test infrastructure and the small adapter contract a session-store
/// lane can drive directly: store lifecycle operations call the corresponding
/// `emit_*` methods after updating the visible session set.
pub struct InMemorySessionTelemetryBus {
    next_listener: AtomicU64,
    state: Arc<Mutex<BusState>>,
}

impl Default for InMemorySessionTelemetryBus {
    fn default() -> Self {
        Self {
            next_listener: AtomicU64::new(1),
            state: Arc::new(Mutex::new(BusState::default())),
        }
    }
}

impl InMemorySessionTelemetryBus {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn announce_session(&self, session: Arc<dyn SessionTelemetrySession>) {
        let listeners = {
            let mut state = self.state.lock().expect("telemetry bus poisoned");
            state.sessions.push(session.clone());
            state
                .created
                .iter()
                .map(|(_, listener)| listener.clone())
                .collect::<Vec<_>>()
        };
        for listener in listeners {
            listener(session.clone());
        }
    }

    pub fn emit_session_disposed(&self, session: Arc<dyn SessionTelemetrySession>) {
        let listeners = {
            let mut state = self.state.lock().expect("telemetry bus poisoned");
            state
                .sessions
                .retain(|candidate| !Arc::ptr_eq(candidate, &session));
            state
                .disposed
                .iter()
                .map(|(_, listener)| listener.clone())
                .collect::<Vec<_>>()
        };
        for listener in listeners {
            listener(session.clone());
        }
    }

    pub fn emit_session_event(
        &self,
        session: Arc<dyn SessionTelemetrySession>,
        event: EventEnvelope,
    ) {
        let listeners = self
            .state
            .lock()
            .expect("telemetry bus poisoned")
            .events
            .iter()
            .map(|(_, listener)| listener.clone())
            .collect::<Vec<_>>();
        for listener in listeners {
            listener(session.clone(), event.clone());
        }
    }

    pub fn emit_session_flush(&self, session: Arc<dyn SessionTelemetrySession>) {
        let listeners = self
            .state
            .lock()
            .expect("telemetry bus poisoned")
            .flush
            .iter()
            .map(|(_, listener)| listener.clone())
            .collect::<Vec<_>>();
        for listener in listeners {
            listener(session.clone());
        }
    }

    pub fn emit_agent_error(&self, report: AgentErrorReport) {
        let listeners = self
            .state
            .lock()
            .expect("telemetry bus poisoned")
            .agent_errors
            .iter()
            .map(|(_, listener)| listener.clone())
            .collect::<Vec<_>>();
        for listener in listeners {
            listener(report.clone());
        }
    }

    fn register_session_listener(
        &self,
        select: impl FnOnce(&mut BusState) -> &mut Vec<(u64, SessionListener)>,
        listener: SessionListener,
    ) -> Registration {
        let id = self.next_listener.fetch_add(1, Ordering::Relaxed);
        let state = self.state.clone();
        {
            let mut guard = state.lock().expect("telemetry bus poisoned");
            select(&mut guard).push((id, listener));
        }
        Box::new(move || {
            let mut guard = state.lock().expect("telemetry bus poisoned");
            // Removing from every listener vector keeps the disposer independent of
            // moving listener registrations across bus internals.
            guard.created.retain(|(candidate, _)| *candidate != id);
            guard.disposed.retain(|(candidate, _)| *candidate != id);
            guard.flush.retain(|(candidate, _)| *candidate != id);
        })
    }
}

impl SessionTelemetryBus for InMemorySessionTelemetryBus {
    fn list_sessions(&self) -> Vec<Arc<dyn SessionTelemetrySession>> {
        self.state
            .lock()
            .expect("telemetry bus poisoned")
            .sessions
            .clone()
    }

    fn on_session_created(&self, listener: SessionListener) -> Registration {
        self.register_session_listener(|state| &mut state.created, listener)
    }

    fn on_session_disposed(&self, listener: SessionListener) -> Registration {
        self.register_session_listener(|state| &mut state.disposed, listener)
    }

    fn on_session_event(&self, listener: SessionEventListener) -> Registration {
        let id = self.next_listener.fetch_add(1, Ordering::Relaxed);
        let state = self.state.clone();
        state
            .lock()
            .expect("telemetry bus poisoned")
            .events
            .push((id, listener));
        Box::new(move || {
            state
                .lock()
                .expect("telemetry bus poisoned")
                .events
                .retain(|(candidate, _)| *candidate != id);
        })
    }

    fn on_session_flush(&self, listener: SessionListener) -> Registration {
        self.register_session_listener(|state| &mut state.flush, listener)
    }

    fn on_agent_error(&self, listener: AgentErrorListener) -> Registration {
        let id = self.next_listener.fetch_add(1, Ordering::Relaxed);
        let state = self.state.clone();
        state
            .lock()
            .expect("telemetry bus poisoned")
            .agent_errors
            .push((id, listener));
        Box::new(move || {
            state
                .lock()
                .expect("telemetry bus poisoned")
                .agent_errors
                .retain(|(candidate, _)| *candidate != id);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u038a::SessionTelemetryAttributeValue;
    use dsh_prelude::async_trait;
    use std::sync::Mutex as StdMutex;

    struct TestSession {
        header: SessionHeader,
        inherited: SessionLogOffset,
        first_lifecycle: SessionLogOffset,
        events: StdMutex<Vec<EventEnvelope>>,
    }

    impl TestSession {
        fn new(id: &str, events: Vec<EventEnvelope>) -> Self {
            Self::with_lifecycle(
                id,
                events,
                SessionLogOffset::ZERO,
                SessionLogOffset::ZERO,
                false,
            )
        }

        fn with_lifecycle(
            id: &str,
            events: Vec<EventEnvelope>,
            inherited: SessionLogOffset,
            first_lifecycle: SessionLogOffset,
            seeded: bool,
        ) -> Self {
            let mut header = SessionHeader::new(SessionId::from(id), 1);
            header.is_seeded = seeded;
            header.cwd = Some("/tmp/project".to_owned());
            header.parent_session = Some(SessionId::from("parent"));
            Self {
                header,
                inherited,
                first_lifecycle,
                events: StdMutex::new(events),
            }
        }

        fn append(&self, event: EventEnvelope) {
            self.events
                .lock()
                .expect("test session events poisoned")
                .push(event);
        }
    }

    impl SessionTelemetrySession for TestSession {
        fn id(&self) -> SessionId {
            self.header.id.clone()
        }

        fn header(&self) -> SessionHeader {
            self.header.clone()
        }

        fn inherited_event_count(&self) -> SessionLogOffset {
            self.inherited
        }

        fn first_lifecycle_seq(&self) -> SessionLogOffset {
            self.first_lifecycle
        }

        fn snapshot_events(&self, from: SessionLogOffset) -> Vec<EventEnvelope> {
            self.events
                .lock()
                .expect("test session events poisoned")
                .iter()
                .skip(from.get() as usize)
                .cloned()
                .collect()
        }
    }

    struct TestAgent {
        id: AgentId,
        session: Arc<dyn SessionTelemetrySession>,
    }

    impl SessionTelemetryAgent for TestAgent {
        fn id(&self) -> AgentId {
            self.id.clone()
        }

        fn session(&self) -> Arc<dyn SessionTelemetrySession> {
            self.session.clone()
        }
    }

    struct MemoryBackend {
        records: StdMutex<Vec<SessionTelemetryRecord>>,
        flushes: StdMutex<usize>,
        shutdown_called: StdMutex<bool>,
        reject_seq: StdMutex<Option<u64>>,
    }

    impl MemoryBackend {
        fn new() -> Self {
            Self {
                records: StdMutex::new(Vec::new()),
                flushes: StdMutex::new(0),
                shutdown_called: StdMutex::new(false),
                reject_seq: StdMutex::new(None),
            }
        }

        fn records(&self) -> Vec<SessionTelemetryRecord> {
            self.records
                .lock()
                .expect("test backend records poisoned")
                .clone()
        }
    }

    #[async_trait]
    impl SessionTelemetrySink for MemoryBackend {
        fn emit(&self, record: SessionTelemetryRecord) -> SessionTelemetryResult {
            let reject = *self
                .reject_seq
                .lock()
                .expect("test backend reject state poisoned");
            if let Some(seq) = reject
                && record.attributes.get("event.seq")
                    == Some(&SessionTelemetryAttributeValue::from(seq))
            {
                return Err(dsh_prelude::anyhow::anyhow!("backend rejected seq {seq}"));
            }
            self.records
                .lock()
                .expect("test backend records poisoned")
                .push(record);
            Ok(())
        }

        fn flush(&self) -> SessionTelemetryResult {
            *self.flushes.lock().expect("test backend flushes poisoned") += 1;
            Ok(())
        }

        async fn shutdown(&self) -> SessionTelemetryResult {
            *self
                .shutdown_called
                .lock()
                .expect("test backend shutdown state poisoned") = true;
            Ok(())
        }
    }

    struct MemoryLogger {
        warnings: StdMutex<Vec<String>>,
    }

    impl SessionTelemetryLogger for MemoryLogger {
        fn warn(&self, message: &str) {
            self.warnings
                .lock()
                .expect("test logger warnings poisoned")
                .push(message.to_owned());
        }
    }

    fn seq(value: u64) -> SessionSeq {
        SessionSeq::try_from(value).expect("test sequence is safe")
    }

    fn offset(value: u64) -> SessionLogOffset {
        SessionLogOffset::try_from(value).expect("test offset is safe")
    }

    fn event(sequence: u64, kind: &str, data: Value) -> EventEnvelope {
        EventEnvelope {
            kind: kind.to_owned(),
            seq: seq(sequence),
            time: 1_000 + sequence as i64,
            data,
            ignorable: None,
            surface_op: Some(json!("append")),
            source_event_seqs: None,
        }
    }

    fn test_session_arc(session: TestSession) -> Arc<TestSession> {
        Arc::new(session)
    }

    #[test]
    fn live_capture_mirrors_envelope_identity_and_severity() {
        let bus = Arc::new(InMemorySessionTelemetryBus::new());
        let backend = Arc::new(MemoryBackend::new());
        let redaction = Arc::new(SessionTelemetryRecordWaterfall::new());
        let coordinator = SessionTelemetryCoordinator::new(
            bus.clone(),
            backend.clone(),
            redaction,
            SessionTelemetryCaptureOptions::default(),
        );
        let session = test_session_arc(TestSession::new("cap", Vec::new()));
        bus.announce_session(session.clone());

        let error_tool = event(
            0,
            "tool/result",
            json!({"message": {"isError": true}, "turn": 1}),
        );
        let end = event(
            1,
            "turn/end",
            json!({"turn": 1, "reason": {"kind": "error"}}),
        );
        session.append(error_tool.clone());
        bus.emit_session_event(session.clone(), error_tool);
        session.append(end.clone());
        bus.emit_session_event(session.clone(), end);

        let records = backend.records();
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].severity, SessionTelemetrySeverity::Error);
        assert_eq!(records[1].severity, SessionTelemetrySeverity::Error);
        assert_eq!(records[0].time, 1_000);
        assert_eq!(records[0].attributes.get("session.id"), Some(&"cap".into()));
        assert_eq!(
            records[0].attributes.get("session.cwd"),
            Some(&"/tmp/project".into())
        );
        assert_eq!(
            records[0].attributes.get("session.parent_id"),
            Some(&"parent".into())
        );
        assert_eq!(records[0].attributes.get("event.seq"), Some(&0_u64.into()));
        let source = records[0].source_event.as_ref().expect("ledger source");
        assert_eq!(source.session_id.as_str(), "cap");
        assert_eq!(source.envelope.kind, "tool/result");
        assert_eq!(source.envelope.surface_op, Some(json!("append")));
        assert_eq!(records[0].body["message"]["isError"], json!(true));
        drop(coordinator);
    }

    #[test]
    fn on_demand_capture_uses_inclusive_prefix_and_cursor_without_duplicates() {
        let events = vec![
            event(0, "turn/start", json!({"turn": 1})),
            event(1, "user/message", json!({"content": []})),
            event(
                2,
                "assistant/message",
                json!({"stream": [{"type": "chunk"}]}),
            ),
            event(
                3,
                "assistant/message",
                json!({"stream": [{"type": "finish"}]}),
            ),
            event(4, "turn/end", json!({"reason": {"kind": "completed"}})),
        ];
        let session = test_session_arc(TestSession::new("demand", events));
        let bus = Arc::new(InMemorySessionTelemetryBus::new());
        let backend = Arc::new(MemoryBackend::new());
        let coordinator = SessionTelemetryCoordinator::new(
            bus,
            backend.clone(),
            Arc::new(SessionTelemetryRecordWaterfall::new()),
            SessionTelemetryCaptureOptions {
                capture: SessionTelemetryCapture::OnDemand,
                include_history: false,
            },
        );

        coordinator.capture_session(session.clone(), Some(seq(2)));
        coordinator.capture_session(session.clone(), Some(seq(2)));
        assert_eq!(
            backend
                .records()
                .iter()
                .map(|record| record.attributes["event.seq"].clone())
                .collect::<Vec<_>>(),
            vec![0_u64.into(), 1_u64.into(), 2_u64.into()]
        );
        coordinator.capture_session(session.clone(), None);
        coordinator.capture_session(session, None);
        assert_eq!(backend.records().len(), 5);
        assert_eq!(
            backend.records()[3].body["stream"][0]["type"],
            json!("finish")
        );
    }

    #[test]
    fn lifecycle_boundary_and_include_history_match_fork_capture_rules() {
        let events = vec![
            event(0, "turn/start", json!({})),
            event(1, "user/message", json!({})),
            event(2, "session/end-seed", json!({"inherited": true})),
            event(3, "turn/end", json!({"reason": {"kind": "completed"}})),
        ];
        for include_history in [false, true] {
            let session = test_session_arc(TestSession::with_lifecycle(
                if include_history {
                    "fork-full"
                } else {
                    "fork-own"
                },
                events.clone(),
                offset(2),
                offset(2),
                true,
            ));
            let backend = Arc::new(MemoryBackend::new());
            let coordinator = SessionTelemetryCoordinator::new(
                Arc::new(InMemorySessionTelemetryBus::new()),
                backend.clone(),
                Arc::new(SessionTelemetryRecordWaterfall::new()),
                SessionTelemetryCaptureOptions {
                    capture: SessionTelemetryCapture::OnDemand,
                    include_history,
                },
            );
            coordinator.capture_session(session, None);
            let expected = if include_history { 4 } else { 2 };
            assert_eq!(backend.records().len(), expected);
            let first = backend.records()[0].attributes["event.seq"].clone();
            assert_eq!(
                first,
                if include_history {
                    0_u64.into()
                } else {
                    2_u64.into()
                }
            );
            assert_eq!(
                backend.records()[0].attributes.get("session.seed_length"),
                Some(&2_u64.into())
            );
        }
    }

    #[test]
    fn redaction_stacks_outer_first_and_can_replace_or_withhold() {
        let redaction = Arc::new(SessionTelemetryRecordWaterfall::new());
        let order = Arc::new(StdMutex::new(Vec::new()));
        let outer_order = order.clone();
        let _outer_registration = redaction.register_rule(
            move |_record: &SessionTelemetryRecord, next: SessionTelemetryRecordNext<'_>| {
                outer_order
                    .lock()
                    .expect("test order poisoned")
                    .push("outer-before");
                let mut record = next.run()?;
                record.attributes.insert("outer".to_owned(), 1_u64.into());
                outer_order
                    .lock()
                    .expect("test order poisoned")
                    .push("outer-after");
                Ok(record)
            },
        );
        let inner_order = order.clone();
        let _inner_registration = redaction.register_rule(
            move |_record: &SessionTelemetryRecord, next: SessionTelemetryRecordNext<'_>| {
                inner_order
                    .lock()
                    .expect("test order poisoned")
                    .push("inner");
                let mut record = next.run()?;
                record.attributes.insert("inner".to_owned(), 1_u64.into());
                Ok(record)
            },
        );

        let session = test_session_arc(TestSession::new(
            "redacted",
            vec![event(0, "turn/start", json!({"turn": 1}))],
        ));
        let backend = Arc::new(MemoryBackend::new());
        let coordinator = SessionTelemetryCoordinator::new(
            Arc::new(InMemorySessionTelemetryBus::new()),
            backend.clone(),
            redaction.clone(),
            SessionTelemetryCaptureOptions {
                capture: SessionTelemetryCapture::OnDemand,
                include_history: false,
            },
        );
        coordinator.capture_session(session.clone(), None);
        assert_eq!(
            *order.lock().expect("test order poisoned"),
            vec!["outer-before", "inner", "outer-after"]
        );
        let record = &backend.records()[0];
        assert_eq!(record.attributes.get("outer"), Some(&1_u64.into()));
        assert_eq!(record.attributes.get("inner"), Some(&1_u64.into()));

        let veto = redaction.register_rule(
            |_record: &SessionTelemetryRecord, _next: SessionTelemetryRecordNext<'_>| {
                Err(dsh_prelude::anyhow::anyhow!("withheld"))
            },
        );
        let before = backend.records().len();
        session.append(event(
            1,
            "turn/end",
            json!({"reason": {"kind": "completed"}}),
        ));
        coordinator.capture_session(session, None);
        assert_eq!(backend.records().len(), before);
        drop(veto);
    }

    #[test]
    fn backend_failure_is_contained_per_event_and_later_events_advance_cursor() {
        let events = vec![
            event(0, "turn/start", json!({})),
            event(1, "user/message", json!({})),
            event(2, "turn/end", json!({"reason": {"kind": "completed"}})),
        ];
        let session = test_session_arc(TestSession::new("partial", events));
        let backend = Arc::new(MemoryBackend::new());
        *backend
            .reject_seq
            .lock()
            .expect("test backend reject state poisoned") = Some(1);
        let logger = Arc::new(MemoryLogger {
            warnings: StdMutex::new(Vec::new()),
        });
        let coordinator = SessionTelemetryCoordinator::with_logger(
            Arc::new(InMemorySessionTelemetryBus::new()),
            backend.clone(),
            Arc::new(SessionTelemetryRecordWaterfall::new()),
            logger.clone(),
            SessionTelemetryCaptureOptions {
                capture: SessionTelemetryCapture::OnDemand,
                include_history: false,
            },
        );
        coordinator.capture_session(session.clone(), None);
        assert_eq!(backend.records().len(), 2);
        assert_eq!(backend.records()[0].attributes["event.seq"], 0_u64.into());
        assert_eq!(backend.records()[1].attributes["event.seq"], 2_u64.into());
        assert!(
            logger
                .warnings
                .lock()
                .expect("test logger warnings poisoned")
                .iter()
                .any(|warning| warning.contains("backend rejected seq 1"))
        );

        *backend
            .reject_seq
            .lock()
            .expect("test backend reject state poisoned") = None;
        coordinator.capture_session(session, None);
        assert_eq!(backend.records().len(), 2);
    }

    #[test]
    fn same_object_re_adoption_resumes_after_handoff_cursor() {
        let bus = Arc::new(InMemorySessionTelemetryBus::new());
        let session = test_session_arc(TestSession::new("hmr", Vec::new()));
        bus.announce_session(session.clone());
        let first_backend = Arc::new(MemoryBackend::new());
        let first = SessionTelemetryCoordinator::new(
            bus.clone(),
            first_backend,
            Arc::new(SessionTelemetryRecordWaterfall::new()),
            SessionTelemetryCaptureOptions::default(),
        );
        let initial = event(0, "turn/start", json!({"turn": 1}));
        session.append(initial.clone());
        bus.emit_session_event(session.clone(), initial);
        dsh_prelude::futures::executor::block_on(first.shutdown());
        drop(first);

        // The reload window: this append has no live telemetry listener.
        let continued = event(
            1,
            "turn/end",
            json!({"turn": 1, "reason": {"kind": "completed"}}),
        );
        session.append(continued);
        let second_backend = Arc::new(MemoryBackend::new());
        let _second = SessionTelemetryCoordinator::new(
            bus,
            second_backend.clone(),
            Arc::new(SessionTelemetryRecordWaterfall::new()),
            SessionTelemetryCaptureOptions::default(),
        );
        let ledger = second_backend
            .records()
            .into_iter()
            .filter(|record| record.channel == SessionTelemetryChannel::Ledger)
            .collect::<Vec<_>>();
        assert_eq!(ledger.len(), 1);
        assert_eq!(ledger[0].attributes["event.seq"], 1_u64.into());
        assert_eq!(ledger[0].attributes["event.type"], "turn/end".into());
    }

    #[test]
    fn serialized_record_preserves_oracle_wire_shape() {
        let session = test_session_arc(TestSession::new(
            "wire",
            vec![event(0, "user/message", json!({"content": []}))],
        ));
        let backend = Arc::new(MemoryBackend::new());
        let coordinator = SessionTelemetryCoordinator::new(
            Arc::new(InMemorySessionTelemetryBus::new()),
            backend.clone(),
            Arc::new(SessionTelemetryRecordWaterfall::new()),
            SessionTelemetryCaptureOptions {
                capture: SessionTelemetryCapture::OnDemand,
                include_history: false,
            },
        );
        coordinator.capture_session(session, None);
        let wire = dsh_prelude::serde_json::to_value(&backend.records()[0])
            .expect("telemetry record serializes");
        assert_eq!(wire["channel"], json!("ledger"));
        assert_eq!(wire["severity"], json!("info"));
        assert_eq!(wire["sourceEvent"]["sessionId"], json!("wire"));
        assert_eq!(
            wire["sourceEvent"]["envelope"]["type"],
            json!("user/message")
        );
        assert_eq!(
            wire["sourceEvent"]["envelope"]["surfaceOp"],
            json!("append")
        );
        assert!(wire["sourceEvent"]["envelope"].get("data").is_none());
        assert_eq!(wire["attributes"]["session.format_version"], json!(4));
        assert_eq!(wire["body"], json!({"content": []}));
    }

    #[test]
    fn live_flush_disposal_agent_error_and_shutdown_ops_follow_lifecycle() {
        let bus = Arc::new(InMemorySessionTelemetryBus::new());
        let backend = Arc::new(MemoryBackend::new());
        let coordinator = SessionTelemetryCoordinator::new(
            bus.clone(),
            backend.clone(),
            Arc::new(SessionTelemetryRecordWaterfall::new()),
            SessionTelemetryCaptureOptions::default(),
        );
        let first = test_session_arc(TestSession::new("first-live", Vec::new()));
        let second = test_session_arc(TestSession::new("second-live", Vec::new()));
        bus.announce_session(first.clone());
        bus.announce_session(second.clone());
        bus.emit_session_flush(first.clone());
        assert_eq!(
            *backend
                .flushes
                .lock()
                .expect("test backend flushes poisoned"),
            1
        );

        let agent = Arc::new(TestAgent {
            id: AgentId::from("agent-1"),
            session: first.clone(),
        });
        bus.emit_agent_error(AgentErrorReport {
            agent,
            turn: 3,
            step: 2,
            error: ThrownError::named("TypeError", "adapter exploded"),
        });
        let error_record = backend
            .records()
            .into_iter()
            .find(|record| record.channel == SessionTelemetryChannel::Ops)
            .expect("agent error ops record");
        assert_eq!(error_record.severity, SessionTelemetrySeverity::Error);
        assert_eq!(
            error_record.attributes["telemetry.op"],
            "agent-error".into()
        );
        assert_eq!(error_record.attributes["error.name"], "TypeError".into());
        assert_eq!(error_record.attributes["turn"], 3_u64.into());
        assert_eq!(
            error_record.body,
            json!({"name":"TypeError","message":"adapter exploded"})
        );

        bus.emit_session_disposed(first);
        dsh_prelude::futures::executor::block_on(coordinator.shutdown());
        let ops = backend
            .records()
            .into_iter()
            .filter(|record| record.channel == SessionTelemetryChannel::Ops)
            .collect::<Vec<_>>();
        let shutdowns = ops
            .iter()
            .filter(|record| record.attributes["telemetry.op"] == "shutdown".into())
            .collect::<Vec<_>>();
        assert_eq!(shutdowns.len(), 2);
        assert_eq!(shutdowns[0].attributes["session.id"], "first-live".into());
        assert_eq!(shutdowns[1].attributes["session.id"], "second-live".into());
        assert!(
            *backend
                .shutdown_called
                .lock()
                .expect("test backend shutdown state poisoned")
        );
    }
}
