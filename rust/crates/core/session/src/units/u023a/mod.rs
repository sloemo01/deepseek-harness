//! Full Session log runtime: append-only validation, surface derivation,
//! fork seed construction, failed-step/open-turn repair, and tool history.
//!
//! Ported from `packages/core/session/src/{index,surface,validation,repair,fork,request-header,tool-history,preparation}.ts`.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use dsh_core::events::{
    EventEnvelope, EventError, SESSION_FORMAT_VERSION, is_experimental_plugin_event_type,
    is_surface_event_type, validate_event_sequence,
};
use dsh_core::ids::{SessionId, SessionLogOffset, SessionSeq};
use dsh_core::session_header::{SessionHeader, find_inherited_event_count};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Map, Value, json};

pub mod repair;
pub mod request_header;
pub mod surface;
pub mod tool_history;

pub use repair::{
    OpenTurnCloseCause, TOOL_NOT_STARTED, TOOL_OUTCOME_UNKNOWN, ToolCallRecovery,
    interrupted_turn_closers, open_turn_closers,
};
pub use request_header::{canonical_header, fold_request_header, header_equals};
pub use surface::{
    IntoMessageProjectionRegistry, MESSAGE_PROJECTION_EVENT_TYPES, ProjectedMessages,
    SessionMessageProjection, SessionMessageProjectionContext, SharedMessageProjection,
    SharedMessageProjectionRegistry, SharedSessionLog, SurfaceFoldReplacement, SurfaceFoldResult,
    SurfaceManager, SystemSurfaceNode, derive_event_message, derive_event_message_value,
    derive_message_values, fold_surface, is_append_surface_event, is_replacement_surface_event,
    is_surface_eligible_type, is_surface_event, shared_message_projections, shared_session_log,
    validate_session_event_data, validate_surface_metadata,
};
pub use tool_history::{ToolHistoryProjection, ToolHistorySnapshot, ToolHistoryUpdate};

use crate::units::u023b::types::{EpochHeader, RequestContext};

/// Release callback owned by a session provider while its prepared session is unpublished.
pub type SessionPreparationRelease = Box<dyn FnOnce() + Send + Sync + 'static>;

/// Options for a preparation whose provider retains unpublished state.
#[derive(Default)]
pub struct SessionPreparationOptions {
    release: Option<SessionPreparationRelease>,
}

impl SessionPreparationOptions {
    /// Construct empty options, matching `SessionPreparation.create(session)` in the oracle.
    pub fn new() -> Self {
        Self::default()
    }

    /// Construct options whose release callback runs once if the preparation is dropped unpublished.
    pub fn with_release(release: SessionPreparationRelease) -> Self {
        Self {
            release: Some(release),
        }
    }
}

impl std::fmt::Debug for SessionPreparationOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionPreparationOptions")
            .field("release", &self.release.as_ref().map(|_| "<release>"))
            .finish()
    }
}

/// One exact unpublished Session and the provider state that keeps it usable.
///
/// This is the Rust lifetime analogue of the oracle's synchronous `Disposable`:
/// [`SessionPreparation::dispose`] is idempotent, and dropping the preparation
/// disposes it. Publication paths that consume provider state do so through
/// their own ownership transaction; the release callback remains the single
/// rollback edge and therefore runs at most once.
pub struct SessionPreparation {
    session: LiveSession,
    release: Option<SessionPreparationRelease>,
}

impl SessionPreparation {
    /// Wrap an unpublished Session in one preparation lifetime.
    pub fn create(session: LiveSession) -> Self {
        Self::with_options(session, SessionPreparationOptions::new())
    }

    /// Wrap an unpublished Session with provider release behavior.
    pub fn with_options(session: LiveSession, options: SessionPreparationOptions) -> Self {
        Self {
            session,
            release: options.release,
        }
    }

    /// The exact Session to use for setup and publication.
    pub fn session(&self) -> &LiveSession {
        &self.session
    }

    /// Release provider state once when this preparation leaves its caller.
    pub fn dispose(&mut self) {
        if let Some(release) = self.release.take() {
            release();
        }
    }

    /// Consume the preparation without invoking its rollback release.
    ///
    /// This is the explicit native handoff used after a publication transaction
    /// has taken ownership of the provider state. The oracle instead relies on
    /// the provider's release closure becoming a no-op after that consumption;
    /// making the handoff explicit preserves the same at-most-once guarantee
    /// without a hidden global owner.
    pub fn into_published_session(mut self) -> LiveSession {
        let session = self.session.clone();
        // `release` is deliberately dropped without invocation. A boxed FnOnce
        // has no effect when dropped, which is exactly the consumed-publication
        // no-op described by the oracle contract.
        self.release.take();
        session
    }
}

impl Drop for SessionPreparation {
    fn drop(&mut self) {
        self.dispose();
    }
}

impl std::fmt::Debug for SessionPreparation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionPreparation")
            .field("session", &self.session.id().as_str())
            .field("release", &self.release.as_ref().map(|_| "<release>"))
            .finish()
    }
}

/// Error codes for session runtime operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionRuntimeError {
    Validation(String),
    ReentrantAppend,
    ForkInsideOpenTurn { open_turn_start_seq: u64 },
    ForkOutOfRange { boundary: u64, len: usize },
    SessionAlreadyExists(String),
    SessionNotFound(String),
}

impl std::fmt::Display for SessionRuntimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Validation(msg) => write!(f, "session validation error: {msg}"),
            Self::ReentrantAppend => {
                write!(f, "reentrant Session::append during observer publication")
            }
            Self::ForkInsideOpenTurn {
                open_turn_start_seq,
            } => write!(
                f,
                "cannot fork inside an open turn started at seq {open_turn_start_seq}"
            ),
            Self::ForkOutOfRange { boundary, len } => {
                write!(f, "fork boundary {boundary} exceeds session length {len}")
            }
            Self::SessionAlreadyExists(id) => write!(f, "session already exists: {id}"),
            Self::SessionNotFound(id) => write!(f, "session not found: {id}"),
        }
    }
}

impl std::error::Error for SessionRuntimeError {}

impl From<EventError> for SessionRuntimeError {
    fn from(err: EventError) -> Self {
        Self::Validation(err.to_string())
    }
}

/// Input to `LiveSession::append` before `seq` and `time` assignment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionEventInput {
    #[serde(rename = "type")]
    pub kind: String,
    pub data: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_op: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_event_seqs: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignorable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<i64>,
}

/// One committed experimental plugin record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct PluginRecord {
    #[serde(rename = "type")]
    pub kind: String,
    pub seq: SessionSeq,
    pub time: i64,
    pub data: Value,
}

/// Append one experimental plugin record as an ignorable log-only event.
///
/// Records use the `plugin:` namespace, never enter the model-visible surface,
/// and are carried through restore and fork exactly like the oracle's
/// `appendPluginRecord`. The normal append path performs atomic validation and
/// observer publication, including reentrancy containment.
pub fn append_plugin_record(
    session: &LiveSession,
    kind: &str,
    data: Value,
) -> Result<SessionSeq, SessionRuntimeError> {
    if validate_lossless_json(&data).is_err() {
        return Err(SessionRuntimeError::Validation(format!(
            "plugin record \"{kind}\" carries non-JSON-serializable data"
        )));
    }
    if !is_experimental_plugin_event_type(kind) {
        return Err(SessionRuntimeError::Validation(format!(
            "plugin record type \"{kind}\" must be \"plugin:\" followed by lowercase slash-separated segments"
        )));
    }
    session
        .append(SessionEventInput {
            kind: kind.to_owned(),
            data,
            surface_op: None,
            source_event_seqs: None,
            ignorable: Some(true),
            time: None,
        })
        .map(|event| event.seq)
}

/// Read one committed event as an experimental plugin record.
pub fn plugin_record_of(event: &EventEnvelope) -> Option<PluginRecord> {
    if event.ignorable != Some(true) || !is_experimental_plugin_event_type(&event.kind) {
        return None;
    }
    Some(PluginRecord {
        kind: event.kind.clone(),
        seq: event.seq,
        time: event.time,
        data: event.data.clone(),
    })
}

/// Canonical check for `request/header` payloads: forbids `system`, empty `tools: []`,
/// and empty `adapterDefaults: {}`.
pub fn validate_request_header_data(data: &Value) -> Result<(), SessionRuntimeError> {
    let Some(obj) = data.as_object() else {
        return Err(SessionRuntimeError::Validation(
            "request/header data must be an object".into(),
        ));
    };
    let Some(header) = obj.get("header").and_then(Value::as_object) else {
        return Err(SessionRuntimeError::Validation(
            "request/header header must be an object".into(),
        ));
    };
    if header.contains_key("system") {
        return Err(SessionRuntimeError::Validation(
            "request/header must omit header.system; use system/message".into(),
        ));
    }
    if let Some(tools) = header.get("tools")
        && tools.as_array().is_some_and(Vec::is_empty)
    {
        return Err(SessionRuntimeError::Validation(
            "request/header must omit empty `tools: []`".into(),
        ));
    }
    if let Some(defaults) = header.get("adapterDefaults")
        && defaults.as_object().is_some_and(Map::is_empty)
    {
        return Err(SessionRuntimeError::Validation(
            "request/header must omit empty `adapterDefaults: {}`".into(),
        ));
    }
    Ok(())
}

/// Validate `tool/result` error consistency: `error` is only permitted when
/// the nested result message has `isError: true`.
pub fn validate_tool_result_data(data: &Value) -> Result<(), SessionRuntimeError> {
    let Some(obj) = data.as_object() else {
        return Err(SessionRuntimeError::Validation(
            "tool/result data must be an object".into(),
        ));
    };
    if obj.get("error").is_none_or(Value::is_null) {
        return Ok(());
    }
    let is_error = obj
        .get("message")
        .and_then(|message| message.get("isError"))
        .and_then(Value::as_bool)
        == Some(true);
    if !is_error {
        return Err(SessionRuntimeError::Validation(
            "tool/result error requires message.isError === true".into(),
        ));
    }
    Ok(())
}

/// Validate lossless JSON constraints (finite numbers, no `-0`).
pub fn validate_lossless_json(value: &Value) -> Result<(), SessionRuntimeError> {
    match value {
        Value::Number(n) => {
            if let Some(f) = n.as_f64() {
                if !f.is_finite() {
                    return Err(SessionRuntimeError::Validation(
                        "non-finite number in session event".into(),
                    ));
                }
                if f == 0.0 && f.is_sign_negative() {
                    return Err(SessionRuntimeError::Validation(
                        "negative zero (-0) is forbidden in session event".into(),
                    ));
                }
            }
            Ok(())
        }
        Value::Array(items) => {
            for item in items {
                validate_lossless_json(item)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            for v in map.values() {
                validate_lossless_json(v)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

/// Derive the active model-visible surface messages from an event slice.
///
/// This is the canonical surface fold from `u023b`: positional replacement,
/// provenance, empty-head omission, and plugin projection requirements share
/// one implementation. Invalid input is reported instead of being interpreted
/// by a parallel simplified projection.
pub fn derive_messages(events: &[EventEnvelope]) -> Result<Vec<Value>, String> {
    derive_message_values(events)
}

/// Synthesize repair inputs for an open turn / unanswered tool calls on resume
/// or crash recovery. This retains the live-session input API while delegating
/// durable wording and lifecycle order to the exact [`open_turn_closers`] fold.
/// `now_ms` is only a fallback for an empty synthetic sequence; canonical
/// closers reuse the last real event's timestamp.
pub fn build_open_turn_repair_events(
    events: &[EventEnvelope],
    _now_ms: i64,
) -> Vec<SessionEventInput> {
    open_turn_closers(events, OpenTurnCloseCause::Interrupted)
        .into_iter()
        .map(|event| SessionEventInput {
            kind: event.kind,
            data: event.data,
            surface_op: event.surface_op,
            source_event_seqs: event.source_event_seqs,
            ignorable: event.ignorable,
            time: Some(event.time),
        })
        .collect()
}

/// Copy an inclusive source-event prefix, mark its inherited cut, and close an
/// open tail with forked-cause synthetic results and lifecycle boundaries.
/// Closed steps and turns are preserved unchanged. This is the exact analogue
/// of `packages/core/session/src/fork.ts`'s `buildForkSeed`.
pub fn build_fork_seed_events(
    events: &[EventEnvelope],
    boundary: u64,
) -> Result<Vec<EventEnvelope>, SessionRuntimeError> {
    let index = boundary as usize;
    if index >= events.len() || events[index].seq.get() != boundary {
        return Err(SessionRuntimeError::ForkOutOfRange {
            boundary,
            len: events.len(),
        });
    }
    let mut seeded = events[..=index].to_vec();
    seeded.push(EventEnvelope {
        kind: "session/end-seed".into(),
        seq: SessionSeq::try_from(boundary + 1)
            .map_err(|err| SessionRuntimeError::Validation(err.to_owned()))?,
        time: events[index].time,
        data: json!({ "inherited": true }),
        surface_op: None,
        source_event_seqs: None,
        ignorable: None,
    });
    seeded.extend(open_turn_closers(&seeded, OpenTurnCloseCause::Forked));
    Ok(seeded)
}

/// Build the forked child header and seeded event log through an inclusive
/// source sequence boundary. `None` selects the source log's last event.
pub fn build_fork_seed(
    source_header: &SessionHeader,
    source_events: &[EventEnvelope],
    boundary: Option<usize>,
    child_id: SessionId,
    now_ms: i64,
) -> Result<(SessionHeader, Vec<EventEnvelope>), SessionRuntimeError> {
    let inclusive = boundary
        .map(|value| value as u64)
        .or_else(|| source_events.len().checked_sub(1).map(|last| last as u64));
    let seeded = match inclusive {
        Some(inclusive) => build_fork_seed_events(source_events, inclusive)?,
        None => {
            // `SessionStore.fork` passes an explicit empty seed for an empty
            // source; snapshot construction then appends the tagged inherited
            // marker as child-owned lifecycle work at seq 0.
            vec![EventEnvelope {
                kind: "session/end-seed".into(),
                seq: SessionSeq::try_from(0).expect("0 is valid seq"),
                time: now_ms,
                data: json!({ "inherited": true }),
                surface_op: None,
                source_event_seqs: None,
                ignorable: None,
            }]
        }
    };

    // The oracle fork passes only cwd/isSeeded in construction metadata:
    // ordinary forks are lineage-related through the inherited log cut, not
    // subagent children, and do not clone origin/delegation/preset fields.
    let child_header = SessionHeader {
        version: SESSION_FORMAT_VERSION,
        id: child_id,
        created_at: now_ms.max(0) as u64,
        is_seeded: true,
        cwd: source_header.cwd.clone(),
        parent_session: None,
        origin: None,
        delegation_depth: None,
        agent_preset: None,
    };
    Ok((child_header, seeded))
}

type SessionObserver = Arc<dyn Fn(&EventEnvelope) + Send + Sync>;

struct SessionInner {
    header: SessionHeader,
    events: SharedSessionLog,
    surface_manager: SurfaceManager,
    derived_messages: Vec<Value>,
    derived_nodes: usize,
    derived_generation: u64,
    tool_history_projection: ToolHistoryProjection,
    tool_history_seq: usize,
    header_fold: Option<EpochHeader>,
    header_fold_seq: usize,
    context_fold: Option<RequestContext>,
    context_fold_seq: usize,
    publishing: bool,
    observers: Vec<(u64, SessionObserver)>,
    next_observer_id: u64,
}

static NEXT_LIVE_SESSION_TOKEN: AtomicU64 = AtomicU64::new(1);

/// Live in-memory append-only Session log with synchronous validation and observer publication.
#[derive(Clone)]
pub struct LiveSession {
    token: u64,
    inner: Arc<RwLock<SessionInner>>,
    projections: SharedMessageProjectionRegistry,
}

impl LiveSession {
    pub fn new(
        header: SessionHeader,
        seed_events: Vec<EventEnvelope>,
    ) -> Result<Self, SessionRuntimeError> {
        Self::new_with_projections(header, seed_events, shared_message_projections(Vec::new()))
    }

    /// Construct a live Session using a shared message-projection registry.
    ///
    /// The registry remains live after construction, matching the oracle's
    /// borrowed projection definitions: registrations present before an event
    /// is committed interpret it, and removal of a used definition invalidates
    /// later derivation instead of silently changing history.
    pub fn new_with_projections(
        header: SessionHeader,
        seed_events: Vec<EventEnvelope>,
        projections: SharedMessageProjectionRegistry,
    ) -> Result<Self, SessionRuntimeError> {
        let zero = SessionSeq::try_from(0).expect("0 is valid seq");
        validate_event_sequence(&seed_events, zero)?;
        for event in &seed_events {
            validate_session_event_data(
                &event.kind,
                &event.data,
                &format!("seed {} at seq {}", event.kind, event.seq.get()),
            )
            .map_err(SessionRuntimeError::Validation)?;
        }
        let events = shared_session_log();
        *events.write().expect("session events lock poisoned") = seed_events;
        let mut surface_manager =
            SurfaceManager::new(events.clone(), SessionLogOffset::ZERO, projections.clone());
        surface_manager
            .nodes()
            .map_err(SessionRuntimeError::Validation)?;
        let event_count = events.read().expect("session events lock poisoned").len();
        let mut tool_history_projection = ToolHistoryProjection::new();
        for event in events.read().expect("session events lock poisoned").iter() {
            tool_history_projection
                .apply(event)
                .map_err(SessionRuntimeError::Validation)?;
        }
        Ok(Self {
            token: NEXT_LIVE_SESSION_TOKEN.fetch_add(1, Ordering::Relaxed),
            inner: Arc::new(RwLock::new(SessionInner {
                header,
                events,
                surface_manager,
                derived_messages: Vec::new(),
                derived_nodes: 0,
                derived_generation: 0,
                tool_history_projection,
                tool_history_seq: event_count,
                header_fold: None,
                header_fold_seq: 0,
                context_fold: None,
                context_fold_seq: 0,
                publishing: false,
                observers: Vec::new(),
                next_observer_id: 1,
            })),
            projections,
        })
    }

    /// Process-unique identity of this exact live Session generation.
    /// Unlike a Session id, it is never reused when an object is disposed and
    /// another generation later appears under the same durable id.
    pub fn token(&self) -> u64 {
        self.token
    }

    /// Process-unique identity of this exact live Session object.
    ///
    /// Clones of one `LiveSession` share the value because they share the log;
    /// independently constructed sessions never do, even when they carry the
    /// same durable Session id. This is the native analogue of JavaScript
    /// object identity at seams the oracle keys with `WeakMap<Session, _>`.
    pub fn object_id(&self) -> u64 {
        self.token
    }

    pub fn id(&self) -> SessionId {
        self.inner
            .read()
            .expect("session lock poisoned")
            .header
            .id
            .clone()
    }

    pub fn header(&self) -> SessionHeader {
        self.inner
            .read()
            .expect("session lock poisoned")
            .header
            .clone()
    }

    pub fn len(&self) -> usize {
        self.inner
            .read()
            .expect("session lock poisoned")
            .events
            .read()
            .expect("session events lock poisoned")
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn events(&self) -> Vec<EventEnvelope> {
        self.inner
            .read()
            .expect("session lock poisoned")
            .events
            .read()
            .expect("session events lock poisoned")
            .clone()
    }

    /// Copy at most `limit` committed events starting at the zero-based event
    /// offset. Consumers draining a live log use this suffix view so they do
    /// not duplicate the complete history for every append batch.
    pub fn events_from(&self, offset: usize, limit: usize) -> Vec<EventEnvelope> {
        self.inner
            .read()
            .expect("session lock poisoned")
            .events
            .read()
            .expect("session events lock poisoned")
            .iter()
            .skip(offset)
            .take(limit)
            .cloned()
            .collect()
    }

    pub fn inherited_event_count(&self) -> SessionLogOffset {
        let guard = self.inner.read().expect("session lock poisoned");
        find_inherited_event_count(&guard.events.read().expect("session events lock poisoned"))
    }

    pub fn observe(&self, cb: SessionObserver) -> u64 {
        let mut guard = self.inner.write().expect("session lock poisoned");
        let id = guard.next_observer_id;
        guard.next_observer_id += 1;
        guard.observers.push((id, cb));
        id
    }

    pub fn unobserve(&self, observer_id: u64) {
        let mut guard = self.inner.write().expect("session lock poisoned");
        guard.observers.retain(|(id, _)| *id != observer_id);
    }

    /// Validate all inputs synchronously before mutating, append atomically, and notify observers.
    pub fn append_many(
        &self,
        inputs: &[SessionEventInput],
    ) -> Result<Vec<EventEnvelope>, SessionRuntimeError> {
        if inputs.is_empty() {
            return Ok(Vec::new());
        }
        let (committed, observers) = {
            let mut guard = self.inner.write().expect("session lock poisoned");
            if guard.publishing {
                return Err(SessionRuntimeError::ReentrantAppend);
            }
            let base_seq = guard
                .events
                .read()
                .expect("session events lock poisoned")
                .len() as u64;
            let mut staged = Vec::with_capacity(inputs.len());
            for (idx, input) in inputs.iter().enumerate() {
                validate_lossless_json(&input.data)?;
                validate_session_event_data(
                    &input.kind,
                    &input.data,
                    &format!("session event \"{}\"", input.kind),
                )
                .map_err(SessionRuntimeError::Validation)?;
                let is_surface = is_surface_event_type(&input.kind);
                if is_surface && input.surface_op.is_none() {
                    return Err(SessionRuntimeError::Validation(format!(
                        "surface event {} requires surfaceOp",
                        input.kind
                    )));
                }
                if !is_surface && (input.surface_op.is_some() || input.source_event_seqs.is_some())
                {
                    return Err(SessionRuntimeError::Validation(format!(
                        "non-surface event {} forbids surfaceOp/sourceEventSeqs",
                        input.kind
                    )));
                }
                if input.kind == "assistant/message" && input.source_event_seqs.is_some() {
                    return Err(SessionRuntimeError::Validation(
                        "assistant/message forbids sourceEventSeqs".into(),
                    ));
                }
                if input.kind == "request/header" {
                    validate_request_header_data(&input.data)?;
                }
                if input.kind == "tool/result" {
                    validate_tool_result_data(&input.data)?;
                }
                let seq = SessionSeq::try_from(base_seq + idx as u64)
                    .map_err(|e| SessionRuntimeError::Validation(e.to_owned()))?;
                staged.push(EventEnvelope {
                    kind: input.kind.clone(),
                    seq,
                    // Append inputs do not carry time in the oracle; seq/time are
                    // assigned by the Session when each candidate is constructed.
                    time: dsh_prelude::chrono::Utc::now().timestamp_millis(),
                    data: input.data.clone(),
                    surface_op: input.surface_op.clone(),
                    source_event_seqs: input.source_event_seqs.clone(),
                    ignorable: input.ignorable,
                });
            }
            let prepared = guard
                .surface_manager
                .prepare_batch(&staged)
                .map_err(SessionRuntimeError::Validation)?;
            guard
                .events
                .write()
                .expect("session events lock poisoned")
                .extend(staged.iter().cloned());
            guard.surface_manager.commit_prepared_batch(prepared);
            guard.publishing = true;
            let obs: Vec<SessionObserver> =
                guard.observers.iter().map(|(_, f)| f.clone()).collect();
            (staged, obs)
        };

        for ev in &committed {
            for obs in &observers {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| obs(ev)));
            }
        }
        self.inner
            .write()
            .expect("session lock poisoned")
            .publishing = false;
        Ok(committed)
    }

    pub fn append(&self, input: SessionEventInput) -> Result<EventEnvelope, SessionRuntimeError> {
        let mut out = self.append_many(&[input])?;
        Ok(out.remove(0))
    }

    pub fn derive_messages(&self) -> Result<Vec<Value>, SessionRuntimeError> {
        let mut guard = self.inner.write().expect("session lock poisoned");
        let generation = guard
            .surface_manager
            .content_generation()
            .map_err(SessionRuntimeError::Validation)?;
        if generation != guard.derived_generation {
            guard.derived_messages.clear();
            guard.derived_nodes = 0;
            guard.derived_generation = generation;
        }
        let nodes = guard
            .surface_manager
            .nodes()
            .map_err(SessionRuntimeError::Validation)?;
        for seq in nodes.iter().skip(guard.derived_nodes).copied() {
            let event = {
                let events = guard.events.read().expect("session events lock poisoned");
                events.get(seq.get() as usize).cloned()
            };
            let Some(event) = event else {
                return Err(SessionRuntimeError::Validation(format!(
                    "surface node {} is outside the session event log",
                    seq.get()
                )));
            };
            if let Some(message) = guard
                .surface_manager
                .derive_event_message(&event)
                .map_err(SessionRuntimeError::Validation)?
            {
                guard.derived_messages.push(message);
            }
        }
        guard.derived_nodes = nodes.len();
        Ok(guard.derived_messages.clone())
    }

    /// Project one event with every committed message projection applied.
    pub fn derive_event_message(
        &self,
        event: &EventEnvelope,
    ) -> Result<Option<Value>, SessionRuntimeError> {
        let mut guard = self.inner.write().expect("session lock poisoned");
        guard
            .surface_manager
            .derive_event_message(event)
            .map_err(SessionRuntimeError::Validation)
    }

    /// Read the canonical tool-history snapshot, incrementally folding newly
    /// committed events exactly as `Session.toolHistory()` does in the oracle.
    pub fn tool_history(&self) -> Result<ToolHistorySnapshot, SessionRuntimeError> {
        let mut guard = self.inner.write().expect("session lock poisoned");
        loop {
            let next = {
                let events = guard.events.read().expect("session events lock poisoned");
                events.get(guard.tool_history_seq).cloned()
            };
            let Some(event) = next else { break };
            guard
                .tool_history_projection
                .apply(&event)
                .map_err(SessionRuntimeError::Validation)?;
            guard.tool_history_seq += 1;
        }
        Ok(guard.tool_history_projection.snapshot())
    }

    /// The canonical request header in force for the next request, folded
    /// incrementally and validated into the precise [`EpochHeader`] contract.
    pub fn request_header(&self) -> Result<Option<EpochHeader>, SessionRuntimeError> {
        let mut guard = self.inner.write().expect("session lock poisoned");
        let (unseen, event_count) = {
            let events = guard.events.read().expect("session events lock poisoned");
            (
                events
                    .get(guard.header_fold_seq..)
                    .unwrap_or_default()
                    .to_vec(),
                events.len(),
            )
        };
        if guard.header_fold_seq < event_count {
            guard.header_fold = fold_request_header(&unseen, guard.header_fold.clone())
                .map_err(SessionRuntimeError::Validation)?;
            guard.header_fold_seq = event_count;
        }
        Ok(guard.header_fold.clone())
    }

    /// Latest request-route metadata, folded once per committed event as in the oracle.
    pub fn request_context(&self) -> Result<Option<RequestContext>, SessionRuntimeError> {
        let mut guard = self.inner.write().expect("session lock poisoned");
        loop {
            let next = {
                let events = guard.events.read().expect("session events lock poisoned");
                events.get(guard.context_fold_seq).cloned()
            };
            let Some(event) = next else { break };
            if event.kind == "request/context" {
                let context: RequestContext =
                    dsh_prelude::serde_json::from_value(event.data.clone()).map_err(|error| {
                        SessionRuntimeError::Validation(format!(
                            "invalid request/context payload at seq {}: {error}",
                            event.seq.get()
                        ))
                    })?;
                guard.context_fold = Some(context);
            }
            guard.context_fold_seq += 1;
        }
        Ok(guard.context_fold.clone())
    }

    pub fn fork(
        &self,
        boundary: Option<usize>,
        child_id: SessionId,
    ) -> Result<LiveSession, SessionRuntimeError> {
        self.fork_with_projections(boundary, child_id, self.projections.clone())
    }

    fn fork_with_projections(
        &self,
        boundary: Option<usize>,
        child_id: SessionId,
        projections: SharedMessageProjectionRegistry,
    ) -> Result<LiveSession, SessionRuntimeError> {
        let now_ms = dsh_prelude::chrono::Utc::now().timestamp_millis();
        let (header, events) = {
            let guard = self.inner.read().expect("session lock poisoned");
            (
                guard.header.clone(),
                guard
                    .events
                    .read()
                    .expect("session events lock poisoned")
                    .clone(),
            )
        };
        let (child_header, child_events) =
            build_fork_seed(&header, &events, boundary, child_id, now_ms)?;
        LiveSession::new_with_projections(child_header, child_events, projections)
    }
}

/// Fiber-style registration owner for one message projection definition.
///
/// Dropping the registration removes exactly that definition from the live
/// registry. Sessions that already committed events interpreted by it then
/// fail later derivation through `SurfaceManager`'s oracle-faithful lifecycle
/// check rather than silently replaying history under a missing plugin.
pub struct MessageProjectionRegistration {
    registry: SharedMessageProjectionRegistry,
    projection: SharedMessageProjection,
}

impl Drop for MessageProjectionRegistration {
    fn drop(&mut self) {
        if let Ok(mut projections) = self.registry.write() {
            projections.retain(|candidate| !Arc::ptr_eq(candidate, &self.projection));
        }
    }
}

/// Active in-memory registry of live Sessions (`ctx.sessions`).
#[derive(Clone)]
pub struct SessionStore {
    sessions: Arc<RwLock<HashMap<SessionId, LiveSession>>>,
    projections: SharedMessageProjectionRegistry,
}

impl Default for SessionStore {
    fn default() -> Self {
        Self {
            sessions: Arc::new(RwLock::new(HashMap::new())),
            projections: shared_message_projections(Vec::new()),
        }
    }
}

impl SessionStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Register one event interpreter for subsequently committed events.
    /// The returned owner removes it on drop, mirroring fiber disposal.
    pub fn register_message_projection(
        &self,
        projection: SharedMessageProjection,
    ) -> Result<MessageProjectionRegistration, SessionRuntimeError> {
        let mut projections = self
            .projections
            .write()
            .expect("session message projection registry lock poisoned");
        if projections
            .iter()
            .any(|existing| existing.event_type() == projection.event_type())
        {
            return Err(SessionRuntimeError::Validation(format!(
                "session message projection \"{}\" is already registered",
                projection.event_type()
            )));
        }
        projections.push(projection.clone());
        drop(projections);
        Ok(MessageProjectionRegistration {
            registry: self.projections.clone(),
            projection,
        })
    }

    /// Current borrowed projection definitions, in registration order.
    pub fn message_projections(&self) -> Vec<SharedMessageProjection> {
        self.projections
            .read()
            .expect("session message projection registry lock poisoned")
            .clone()
    }

    /// Create, validate, and register a live Session with this store's projection registry.
    pub fn create(
        &self,
        header: SessionHeader,
        seed_events: Vec<EventEnvelope>,
    ) -> Result<LiveSession, SessionRuntimeError> {
        let id = header.id.clone();
        if self.get(&id).is_some() {
            return Err(SessionRuntimeError::SessionAlreadyExists(id.0));
        }
        let session =
            LiveSession::new_with_projections(header, seed_events, self.projections.clone())?;
        self.register(session.clone())?;
        Ok(session)
    }

    pub fn register(&self, session: LiveSession) -> Result<(), SessionRuntimeError> {
        let id = session.id();
        let mut guard = self.sessions.write().expect("session store lock poisoned");
        if guard.contains_key(&id) {
            return Err(SessionRuntimeError::SessionAlreadyExists(id.0));
        }
        guard.insert(id, session);
        Ok(())
    }

    pub fn get(&self, id: &SessionId) -> Option<LiveSession> {
        self.sessions
            .read()
            .expect("session store lock poisoned")
            .get(id)
            .cloned()
    }

    pub fn remove(&self, id: &SessionId) -> Option<LiveSession> {
        self.sessions
            .write()
            .expect("session store lock poisoned")
            .remove(id)
    }

    pub fn list_ids(&self) -> Vec<SessionId> {
        self.sessions
            .read()
            .expect("session store lock poisoned")
            .keys()
            .cloned()
            .collect()
    }

    /// Atomically snapshot the live object registry. Consumers that need a
    /// live-preferred corpus must not race separate `list_ids` and `get` locks.
    pub fn list(&self) -> Vec<LiveSession> {
        self.sessions
            .read()
            .expect("session store lock poisoned")
            .values()
            .cloned()
            .collect()
    }

    pub fn fork(
        &self,
        source_id: &SessionId,
        boundary: Option<usize>,
        child_id: SessionId,
    ) -> Result<LiveSession, SessionRuntimeError> {
        // The duplicate-child transaction is checked before resolving or
        // validating the source, exactly as `SessionStore.fork` does.
        if self.get(&child_id).is_some() {
            return Err(SessionRuntimeError::SessionAlreadyExists(child_id.0));
        }
        let src = self
            .get(source_id)
            .ok_or_else(|| SessionRuntimeError::SessionNotFound(source_id.0.clone()))?;
        let child = src.fork_with_projections(boundary, child_id, self.projections.clone())?;
        self.register(child.clone())?;
        Ok(child)
    }
}

/// Collect unique event types observed in a log for diagnostics.
pub fn distinct_event_types(events: &[EventEnvelope]) -> HashSet<String> {
    events.iter().map(|e| e.kind.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_header(id: &str) -> SessionHeader {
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

    #[test]
    fn preparation_release_is_synchronous_idempotent_and_publication_can_consume_it() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let releases = Arc::new(AtomicUsize::new(0));
        let release_count = releases.clone();
        let session = LiveSession::new(test_header("prepared"), vec![]).unwrap();
        let mut preparation = SessionPreparation::with_options(
            session,
            SessionPreparationOptions::with_release(Box::new(move || {
                release_count.fetch_add(1, Ordering::SeqCst);
            })),
        );
        preparation.dispose();
        preparation.dispose();
        drop(preparation);
        assert_eq!(releases.load(Ordering::SeqCst), 1);

        let releases = Arc::new(AtomicUsize::new(0));
        let release_count = releases.clone();
        let session = LiveSession::new(test_header("published"), vec![]).unwrap();
        let preparation = SessionPreparation::with_options(
            session,
            SessionPreparationOptions::with_release(Box::new(move || {
                release_count.fetch_add(1, Ordering::SeqCst);
            })),
        );
        let published = preparation.into_published_session();
        assert_eq!(published.id().as_str(), "published");
        assert_eq!(releases.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn append_uses_commit_time_instead_of_caller_supplied_time() {
        let session = LiveSession::new(test_header("time"), vec![]).unwrap();
        let event = session
            .append(SessionEventInput {
                kind: "turn/start".into(),
                data: json!({ "turn": 1 }),
                surface_op: None,
                source_event_seqs: None,
                ignorable: None,
                time: Some(1),
            })
            .unwrap();
        assert_ne!(event.time, 1);
        assert_eq!(session.events()[0].time, event.time);
    }

    #[test]
    fn append_validates_surface_and_derives_with_compaction_replace() {
        let sess = LiveSession::new(test_header("s1"), vec![]).unwrap();
        let err = sess.append(SessionEventInput {
            kind: "user/message".into(),
            data: json!({ "content": [{ "type": "text", "text": "hi" }] }),
            surface_op: None,
            source_event_seqs: None,
            ignorable: None,
            time: Some(1),
        });
        assert!(err.is_err());
        assert_eq!(sess.len(), 0);

        sess.append(SessionEventInput {
            kind: "user/message".into(),
            data: json!({ "id": "u1", "role": "user", "source": { "kind": "user" }, "content": [{ "type": "text", "text": "first" }] }),
            surface_op: Some(json!("append")),
            source_event_seqs: None,
            ignorable: None,
            time: Some(1),
        })
        .unwrap();
        sess.append(SessionEventInput {
            kind: "user/message".into(),
            data: json!({ "id": "u2", "role": "user", "source": { "kind": "user" }, "content": [{ "type": "text", "text": "summary" }] }),
            surface_op: Some(json!({ "op": "replace", "startSeq": 0, "endSeq": 0 })),
            source_event_seqs: Some(json!([0])),
            ignorable: None,
            time: Some(2),
        })
        .unwrap();

        let msgs = sess.derive_messages().unwrap();
        assert_eq!(msgs.len(), 1);
        assert_eq!(msgs[0]["content"][0]["text"], "summary");
    }

    #[test]
    fn fork_closes_open_turn_and_repair_closes_unanswered_calls() {
        let sess = LiveSession::new(test_header("s2"), vec![]).unwrap();
        sess.append_many(&[
            SessionEventInput {
                kind: "turn/start".into(),
                data: json!({ "turn": 1 }),
                surface_op: None,
                source_event_seqs: None,
                ignorable: None,
                time: Some(10),
            },
            SessionEventInput {
                kind: "step/start".into(),
                data: json!({ "turn": 1, "step": 1 }),
                surface_op: None,
                source_event_seqs: None,
                ignorable: None,
                time: Some(10),
            },
            SessionEventInput {
                kind: "assistant/message".into(),
                data: json!({
                    "turn": 1,
                    "step": 1,
                    "message": {
                        "id": "a1",
                        "role": "assistant",
                        "source": { "kind": "model", "provider": "deepseek", "model": "chat" },
                        "content": [{ "type": "tool-call", "id": "tc1", "name": "bash", "arguments": "{}" }]
                    },
                    "stream": []
                }),
                surface_op: Some(json!("append")),
                source_event_seqs: None,
                ignorable: None,
                time: Some(10),
            },
            SessionEventInput {
                kind: "tool/call".into(),
                data: json!({ "callId": "tc1", "turn": 1, "step": 1, "name": "bash", "arguments": "{}" }),
                surface_op: None,
                source_event_seqs: None,
                ignorable: None,
                time: Some(11),
            },
        ])
        .unwrap();

        let open_fork = sess.fork(None, SessionId::from("open-child")).unwrap();
        let open_events = open_fork.events();
        assert_eq!(open_events.len(), 8);
        assert_eq!(open_events[4].kind, "session/end-seed");
        assert_eq!(open_events[5].data["error"]["code"], TOOL_OUTCOME_UNKNOWN);
        assert_eq!(open_events[5].data["message"]["source"]["callId"], "tc1");
        assert!(
            open_events[5].data["message"]["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("inherited by this branch")
        );
        assert_eq!(open_events[6].kind, "step/end");
        assert_eq!(open_events[7].data["reason"]["kind"], "forked");

        let repairs = build_open_turn_repair_events(&sess.events(), 20);
        assert_eq!(repairs.len(), 3);
        assert_eq!(repairs[0].kind, "tool/result");
        assert_eq!(repairs[0].data["error"]["code"], TOOL_OUTCOME_UNKNOWN);
        assert_eq!(repairs[1].kind, "step/end");
        assert_eq!(repairs[2].kind, "turn/end");
        assert_eq!(repairs[2].data["reason"]["kind"], "interrupted");

        sess.append_many(&repairs).unwrap();
        let forked = sess.fork(None, SessionId::from("child")).unwrap();
        assert!(forked.header().is_seeded);
        assert_eq!(forked.inherited_event_count().get(), 7);
        assert_eq!(forked.header().parent_session, None);
    }

    #[test]
    fn fork_empty_source_creates_independent_seeded_child() {
        let mut header = test_header("empty-parent");
        header.cwd = Some("/workspace".into());
        let source = LiveSession::new(header, vec![]).unwrap();

        let child = source.fork(None, SessionId::from("empty-child")).unwrap();

        assert_eq!(child.inherited_event_count().get(), 0);
        assert_eq!(child.header().parent_session, None);
        assert_eq!(child.header().cwd.as_deref(), Some("/workspace"));
        assert!(child.header().is_seeded);
        let events = child.events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, "session/end-seed");
        assert_eq!(events[0].seq.get(), 0);
        assert_eq!(events[0].data, json!({ "inherited": true }));
    }

    #[test]
    fn store_fork_rejects_duplicate_child_before_source_resolution() {
        let store = SessionStore::new();
        store
            .register(LiveSession::new(test_header("child"), vec![]).unwrap())
            .unwrap();

        let error = match store.fork(
            &SessionId::from("missing-source"),
            Some(99),
            SessionId::from("child"),
        ) {
            Ok(_) => panic!("duplicate child id must reject before source resolution"),
            Err(error) => error,
        };

        assert_eq!(
            error,
            SessionRuntimeError::SessionAlreadyExists("child".into())
        );
    }

    #[test]
    fn plugin_records_commit_ignorably_without_joining_surface() {
        let session = LiveSession::new(test_header("record"), vec![]).unwrap();
        session
            .append(SessionEventInput {
                kind: "user/message".into(),
                data: json!({ "id": "u1", "role": "user", "source": { "kind": "user" }, "content": [{ "type": "text", "text": "hello" }] }),
                surface_op: Some(json!("append")),
                source_event_seqs: None,
                ignorable: None,
                time: None,
            })
            .unwrap();
        let before_nodes = fold_surface(&session.events()).unwrap().nodes;

        let seq =
            append_plugin_record(&session, "plugin:test/state", json!({ "count": 1 })).unwrap();

        assert_eq!(seq.get(), 1);
        let event = &session.events()[1];
        assert_eq!(event.kind, "plugin:test/state");
        assert_eq!(event.ignorable, Some(true));
        assert_eq!(event.data, json!({ "count": 1 }));
        assert_eq!(event.surface_op, None);
        assert_eq!(fold_surface(&session.events()).unwrap().nodes, before_nodes);
        assert_eq!(session.derive_messages().unwrap().len(), 1);
        assert_eq!(
            plugin_record_of(event).map(|record| record.kind),
            Some("plugin:test/state".to_owned())
        );
    }

    #[test]
    fn plugin_records_reject_invalid_type_without_changing_log() {
        let session = LiveSession::new(test_header("grammar"), vec![]).unwrap();

        let error = append_plugin_record(&session, "plugin:Test/state", json!({})).unwrap_err();

        assert!(
            error
                .to_string()
                .contains("plugin record type \"plugin:Test/state\" must be")
        );
        assert_eq!(session.len(), 0);
        let known = EventEnvelope {
            kind: "turn/start".into(),
            seq: SessionSeq::try_from(0).unwrap(),
            time: 1,
            data: json!({ "turn": 1 }),
            surface_op: None,
            source_event_seqs: None,
            ignorable: Some(true),
        };
        assert!(plugin_record_of(&known).is_none());
    }

    struct RewriteFirstMessageProjection;

    impl SessionMessageProjection for RewriteFirstMessageProjection {
        fn event_type(&self) -> &str {
            "test/project"
        }

        fn project(
            &self,
            event: &EventEnvelope,
            _context: &SessionMessageProjectionContext,
        ) -> Result<ProjectedMessages, String> {
            let target = event
                .data
                .get("target")
                .and_then(Value::as_u64)
                .ok_or_else(|| "projection target missing".to_owned())?;
            let mut messages = ProjectedMessages::new();
            messages.insert(
                SessionSeq::try_from(target).map_err(str::to_owned)?,
                json!({
                    "id": "projected-u0",
                    "role": "user",
                    "source": { "kind": "user" },
                    "content": [{ "type": "text", "text": "projected" }]
                }),
            );
            Ok(messages)
        }
    }

    #[test]
    fn store_projections_interpret_committed_events_and_drop_invalidates_derivation() {
        let store = SessionStore::new();
        let projection: SharedMessageProjection = Arc::new(RewriteFirstMessageProjection);
        let registration = store
            .register_message_projection(projection.clone())
            .unwrap();
        assert!(
            store
                .register_message_projection(projection)
                .is_err_and(|error| error.to_string().contains("already registered"))
        );
        let session = store.create(test_header("projected"), vec![]).unwrap();
        session
            .append(SessionEventInput {
                kind: "user/message".into(),
                data: json!({ "id": "u0", "role": "user", "source": { "kind": "user" }, "content": [{ "type": "text", "text": "original" }] }),
                surface_op: Some(json!("append")),
                source_event_seqs: None,
                ignorable: None,
                time: None,
            })
            .unwrap();
        session
            .append(SessionEventInput {
                kind: "test/project".into(),
                data: json!({ "target": 0 }),
                surface_op: None,
                source_event_seqs: None,
                ignorable: None,
                time: None,
            })
            .unwrap();

        let messages = session.derive_messages().unwrap();
        assert_eq!(messages[0]["content"][0]["text"], "projected");

        drop(registration);
        assert!(
            session
                .derive_messages()
                .unwrap_err()
                .to_string()
                .contains("was removed or replaced")
        );
    }

    #[test]
    fn batch_surface_validation_is_atomic_before_any_candidate_commits() {
        let session = LiveSession::new(test_header("atomic"), vec![]).unwrap();
        session
            .append(SessionEventInput {
                kind: "user/message".into(),
                data: json!({ "id": "u0", "role": "user", "source": { "kind": "user" }, "content": [{ "type": "text", "text": "original" }] }),
                surface_op: Some(json!("append")),
                source_event_seqs: None,
                ignorable: None,
                time: None,
            })
            .unwrap();

        let error = session
            .append_many(&[
                SessionEventInput {
                    kind: "user/message".into(),
                    data: json!({ "id": "u1", "role": "user", "source": { "kind": "user" }, "content": [{ "type": "text", "text": "valid tail" }] }),
                    surface_op: Some(json!("append")),
                    source_event_seqs: None,
                    ignorable: None,
                    time: None,
                },
                SessionEventInput {
                    kind: "user/message".into(),
                    data: json!({ "id": "u2", "role": "user", "source": { "kind": "user" }, "content": [{ "type": "text", "text": "invalid replacement" }] }),
                    surface_op: Some(json!({ "op": "replace", "startSeq": 0, "endSeq": 0 })),
                    source_event_seqs: None,
                    ignorable: None,
                    time: None,
                },
            ])
            .unwrap_err();

        assert!(
            error
                .to_string()
                .contains("sourceEventSeqs must include every shadowed surface node")
        );
        assert_eq!(session.len(), 1);
        assert_eq!(
            session.derive_messages().unwrap()[0]["content"][0]["text"],
            "original"
        );
    }
}
