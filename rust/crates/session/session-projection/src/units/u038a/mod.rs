//! Incremental session projection framework: the merge-extensible projection
//! unit contract (`SessionProjection`), the ref-counted `ProjectionRegistry`
//! drive, per-session watermark cells, wire views, summary key sets, and the
//! checkpoint/restore/hydrate persistence ladder.
//!
//! Ported from `packages/session/session-projection/src/index.ts` and
//! `packages/session/session-projection/src/types.ts`.
//!
//! Rust port notes (evidence-backed deviations from the TypeScript runtime):
//! - The TypeScript service is a cordis `Service` driven by `session/event`
//!   subscriptions and fiber-scoped effects. The canonical Rust registry keeps
//!   those inputs explicit as `drive` and `notify_session_created`; integration
//!   wiring is responsible for forwarding cordis/session events into them.
//! - `Object.is` reference equality is approximated by deep `serde_json::Value`
//!   equality. Deep equality suppresses strictly more change notifications
//!   than reference equality, never fewer, so no consumer can observe a
//!   missed change; a redundant recomputation of an equal view is elided.
//! - Zod schema validation is represented by the unit-implemented
//!   `validate_state` / `validate_view` predicates. The failure propagation
//!   points match the TypeScript `.parse` throw sites: view validation
//!   failures surface as errors from the reading operation, and stored-state
//!   validation failures in `view_checkpoint` skip the row exactly like the
//!   TypeScript `try/catch continue`.
//! - Sessions are identity-keyed by `SessionView::session_key` rather than a
//!   `WeakMap<Session>`; cells persist until `drop_session` because Rust has
//!   no weak-map ephemeron semantics for trait objects.
//! - Registration is synchronous: the TypeScript async handoff exists only to
//!   observe fiber disposal mid-registration, which has no Rust analogue.

pub mod core_session;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, Weak};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Offset into the session log (a count of events); the first event sits at offset 0.
pub type SessionLogOffset = u64;

/// Inclusive cursor over committed event seqs; `-1` denotes the empty log.
pub type SessionSeqCursor = i64;

/// Convert a log offset to the inclusive cursor immediately before it.
pub fn cursor_before(offset: SessionLogOffset) -> SessionSeqCursor {
    offset as SessionSeqCursor - 1
}

/// Lightweight event view consumed by pure session projections.
///
/// Mirrors the wire shape of one committed `SessionEvent`: the discriminant
/// `type`, the contiguous log `seq`, the commit `time`, the whole-value
/// `data` payload, and the surface placement marker `surfaceOp` when present.
/// A state-carrying event MUST carry the complete post-change
/// state, never a bare delta.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ProjectionEvent {
    #[serde(rename = "type")]
    pub kind: String,
    pub seq: u64,
    pub time: i64,
    #[serde(default)]
    pub data: Value,
    /// Surface placement marker of one committed surface event: the string
    /// `"append"` or the object `{op: "replace", startSeq, endSeq}`. Absent
    /// for non-surface events. The TypeScript `SessionEvent` carries this as
    /// the top-level `surfaceOp` property; projections folding the
    /// model-visible surface (token-meter's pressure and breakdown units)
    /// cannot reconstruct a replacement without it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_op: Option<Value>,
}

/// One domain's state-driven computation unit: a pure synchronous fold plus
/// declarations and an optional client view.
///
/// The framework drives `apply` on every committed session event; the domain
/// holds no subscriptions and owns only the computation. All functions MUST
/// be synchronous, and state MUST be plain JSON (the persisted-cache
/// precondition). A unit uninterested in an event MUST return an equal state —
/// equality (standing in for the TypeScript `Object.is` reference rule)
/// produces zero downstream work.
pub trait SessionProjection: Send + Sync {
    /// The projection key this unit owns.
    fn id(&self) -> &str;
    /// Non-negative persisted-cache invalidation version.
    fn version(&self) -> u32;
    /// State for the empty log when the unit does not specialize `init`.
    fn initial_state(&self) -> Value;
    /// State for the empty log and its immutable Session metadata.
    ///
    /// The default ignores the metadata and defers to `initial_state`, so
    /// units written before the metadata-aware contract keep their behavior.
    fn init(&self, header: &Value, inherited_event_count: SessionLogOffset) -> Value {
        let _ = (header, inherited_event_count);
        self.initial_state()
    }
    /// Pure transition: previous state + one committed event → next state.
    fn apply(&self, state: &Value, event: &ProjectionEvent) -> Value;
    /// Validates persisted state before it seeds a fold (the zod `stateSchema` analogue).
    fn validate_state(&self, state: &Value) -> bool {
        let _ = state;
        true
    }
    /// Validates the wire payload before it leaves the host (the zod `viewSchema` analogue).
    fn validate_view(&self, view: &Value) -> bool {
        let _ = view;
        true
    }
    /// Whether this unit declares a client view (the TypeScript `wire`
    /// presence). Units overriding `wire_view` MUST return `true` here;
    /// host-only units leave the default.
    fn has_wire_view(&self) -> bool {
        false
    }
    /// State → wire payload (the read-side projection). Only called when
    /// `has_wire_view` is `true`; the live drive compares the two latest raw
    /// results and suppresses publication across equal values.
    fn wire_view(&self, state: &Value) -> Option<Value> {
        let _ = state;
        None
    }
    /// Whether a Session summary carries this unit; `true` unless the unit
    /// declares otherwise (the TypeScript `summary?: boolean` default).
    fn wire_summary(&self) -> bool {
        true
    }
}

/// The read-only session surface the registry folds over.
///
/// This is the Rust stand-in for the TypeScript `Session` history reads
/// (`snapshotEvents`, `eventAt`, `header`, `inheritedEventCount`, `seq`).
pub trait SessionView {
    /// Stable identity key for per-session watermark cells.
    fn session_key(&self) -> &str;
    /// Immutable metadata for the Session being projected.
    fn header(&self) -> Value;
    /// Exact fork-inherited prefix length supplied to unit initialization.
    fn inherited_event_count(&self) -> SessionLogOffset;
    /// The log length: the next unwritten seq. `seq` 0 means the empty log.
    fn seq(&self) -> SessionLogOffset;
    /// Read one committed event by seq.
    fn event_at(&self, seq: u64) -> Option<ProjectionEvent>;
    /// Read the committed events in `[start, end)`, in seq order.
    fn snapshot_events(
        &self,
        start: SessionLogOffset,
        end: SessionLogOffset,
    ) -> Vec<ProjectionEvent>;
}

/// Cursor-tracked projection instance over a single session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ProjectionCursor {
    pub projection_id: String,
    pub version: u32,
    pub next_seq: u64,
    pub state: Value,
}

/// Fold a slice of events onto `cursor`, skipping already-applied seqs (`ev.seq < cursor.next_seq`).
pub fn advance_projection(
    projection: &dyn SessionProjection,
    cursor: &mut ProjectionCursor,
    events: &[ProjectionEvent],
) {
    for ev in events {
        if ev.seq < cursor.next_seq {
            continue;
        }
        cursor.state = projection.apply(&cursor.state, ev);
        cursor.next_seq = ev.seq + 1;
    }
}

/// One consistent cut over client-visible units for one session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ProjectionSnapshot {
    /// Inclusive seq of the last event the values cover; `-1` for the empty log.
    pub as_of_seq: SessionSeqCursor,
    /// Whole wire values keyed by projection key.
    pub values: BTreeMap<String, Value>,
}

/// One persisted checkpoint row: the `(ver, seq, val)` triple of one unit.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ProjectionCheckpointRow {
    /// The registering unit's `stateVersion` at fold time.
    pub ver: u32,
    /// Seq of the last event folded into `val`; `-1` for the empty log.
    pub seq: SessionSeqCursor,
    /// The unit's internal state — plain JSON per the unit contract.
    pub val: Value,
}

/// Checkpoint rows keyed by projection key (one session's persisted cache value).
pub type ProjectionCheckpoint = BTreeMap<String, ProjectionCheckpointRow>;

/// Errors raised by projection registration, drive, and restore paths.
///
/// Messages match the TypeScript throw sites verbatim so log- and wire-level
/// consumers observing the text see identical diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectionError(pub String);

impl fmt::Display for ProjectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ProjectionError {}

fn quoted(key: &str) -> String {
    dsh_prelude::serde_json::to_string(key).unwrap_or_else(|_| format!("\"{key}\""))
}

/// Per-session per-unit watermark and fixed live-drive view buffer.
#[derive(Debug, Clone)]
struct UnitCell {
    state: Value,
    /// Seq of the last event passed through `apply` (regardless of change).
    observed_seq: SessionSeqCursor,
    /// `[previous, current]` raw view comparison buffer; `None` means no cached comparison.
    views: [Option<Value>; 2],
}

/// One shared unit and its per-session cells, with live-registrant counting.
///
/// After the final release the entry stays in the table as a released
/// predecessor until its key registers again, so `checkpoint` keeps serving
/// the session's last cell and retained handles can still advance it.
struct Registration {
    def: Arc<dyn SessionProjection>,
    cells: HashMap<String, UnitCell>,
    refs: usize,
}

type SharedRegistration = Arc<Mutex<Registration>>;

/// Per-key change payload of the event-level listener.
pub type ProjectionChanges = Vec<(String, Value)>;

type ChangeListener = Arc<dyn Fn(&str, &str, &Value, u64) + Send + Sync>;
type EventChangeListener = Arc<dyn Fn(&str, &ProjectionChanges, u64) + Send + Sync>;

#[derive(Default)]
struct RegistryInner {
    registrations: BTreeMap<String, SharedRegistration>,
    /// Stable summary key set; dropped whenever the key table changes.
    summary_key_set: Option<BTreeSet<String>>,
    listeners: BTreeMap<usize, ChangeListener>,
    event_listeners: BTreeMap<usize, EventChangeListener>,
    next_listener_token: usize,
}

/// An effect-owned registration with a reader retained independently of registration.
///
/// The handle reads fold new session events with this handle's original unit
/// even after the registration is released, matching the TypeScript
/// `ProjectionHandle` retain semantics.
pub struct ProjectionHandle {
    registration: SharedRegistration,
    inner: Weak<Mutex<RegistryInner>>,
    released: bool,
}

impl ProjectionHandle {
    /// Read the current state at the session's cursor, folding new events
    /// with this handle's original unit. Do not mutate the returned value.
    pub fn state_of(&self, session: &dyn SessionView) -> Result<Value, ProjectionError> {
        let registration = self.registration.clone();
        let mut guard = registration
            .lock()
            .expect("projection registration lock poisoned");
        let def = guard.def.clone();
        Ok(cell_for(&mut guard, &def, session)?.state.clone())
    }

    /// Release one reference; the final release removes live participation.
    /// The reader stays valid after disposal, matching the TypeScript
    /// contract ("unregister … without invalidating this reader").
    pub fn dispose(&mut self) {
        self.release_once();
    }

    fn release_once(&mut self) {
        if self.released {
            return;
        }
        self.released = true;
        if let Some(inner) = self.inner.upgrade() {
            let mut guard = inner.lock().expect("projection registry lock poisoned");
            release_registration(&mut guard, &self.registration);
        }
    }
}

impl Drop for ProjectionHandle {
    fn drop(&mut self) {
        // Disposal is explicit in the TypeScript contract; dropping a handle
        // without dispose releases the reference so sessions are not stripped
        // of their projection merely by losing the handle value.
        self.release_once();
    }
}

fn release_registration(inner: &mut RegistryInner, registration: &SharedRegistration) {
    let mut guard = registration
        .lock()
        .expect("projection registration lock poisoned");
    if guard.refs == 0 {
        return;
    }
    guard.refs -= 1;
    if guard.refs == 0 {
        inner.summary_key_set = None;
    }
}

/// `ctx.sessionProjections` analogue: the projection unit table and its drive.
///
/// Unlike the TypeScript service, the eager drive is explicit: the host wiring
/// must call `drive(session, event)` for every committed session event and
/// `notify_session_created(session)` when a fresh session appears.
#[derive(Clone, Default)]
pub struct ProjectionRegistry {
    inner: Arc<Mutex<RegistryInner>>,
}

impl ProjectionRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, RegistryInner> {
        self.inner
            .lock()
            .expect("projection registry lock poisoned")
    }

    /// Seed cells for a newly created session (the `session/created` listener analogue).
    pub fn notify_session_created(&self, session: &dyn SessionView) {
        if session.seq() != 0 {
            return;
        }
        let inner = self.lock();
        for registration in inner.registrations.values() {
            let mut guard = registration
                .lock()
                .expect("projection registration lock poisoned");
            if guard.refs == 0 {
                continue;
            }
            if guard.cells.contains_key(session.session_key()) {
                continue;
            }
            let state = guard
                .def
                .init(&session.header(), session.inherited_event_count());
            guard.cells.insert(
                session.session_key().to_owned(),
                UnitCell {
                    state,
                    observed_seq: -1,
                    views: [None, None],
                },
            );
        }
    }

    /// Register one domain's unit. Registrants sharing a key share one unit
    /// and are counted; mismatched `stateVersion` or `summary` declarations
    /// are refused with the TypeScript error text.
    pub fn register(
        &self,
        definition: Arc<dyn SessionProjection>,
    ) -> Result<ProjectionHandle, ProjectionError> {
        let mut inner = self.lock();
        let key = definition.id().to_owned();
        let registration = match inner.registrations.get(&key) {
            Some(existing) => {
                let mut guard = existing
                    .lock()
                    .expect("projection registration lock poisoned");
                if guard.refs == 0 {
                    drop(guard);
                    let fresh = Arc::new(Mutex::new(Registration {
                        def: definition,
                        cells: HashMap::new(),
                        refs: 1,
                    }));
                    inner.registrations.insert(key.clone(), fresh.clone());
                    inner.summary_key_set = None;
                    fresh
                } else {
                    if guard.def.version() != definition.version() {
                        return Err(ProjectionError(format!(
                            "session projection key {} is already registered at stateVersion {}; refusing to share it with stateVersion {}",
                            quoted(&key),
                            guard.def.version(),
                            definition.version(),
                        )));
                    }
                    // The TypeScript comparison reads `wire?.summary` on both
                    // sides: `undefined` for a host-only unit, the declared
                    // boolean (defaulting true) otherwise.
                    let wire_summary_of = |def: &dyn SessionProjection| -> Option<bool> {
                        if def.has_wire_view() {
                            Some(def.wire_summary())
                        } else {
                            None
                        }
                    };
                    let existing_summary = wire_summary_of(guard.def.as_ref());
                    let new_summary = wire_summary_of(definition.as_ref());
                    if existing_summary != new_summary {
                        let render = |summary: Option<bool>| match summary {
                            None => "undefined".to_owned(),
                            Some(value) => value.to_string(),
                        };
                        return Err(ProjectionError(format!(
                            "session projection key {} is already registered with summary={}; refusing to share it with summary={}",
                            quoted(&key),
                            render(existing_summary),
                            render(new_summary),
                        )));
                    }
                    guard.refs += 1;
                    existing.clone()
                }
            }
            None => {
                let fresh = Arc::new(Mutex::new(Registration {
                    def: definition,
                    cells: HashMap::new(),
                    refs: 1,
                }));
                inner.registrations.insert(key.clone(), fresh.clone());
                inner.summary_key_set = None;
                fresh
            }
        };
        Ok(ProjectionHandle {
            registration,
            inner: Arc::downgrade(&self.inner),
            released: false,
        })
    }

    /// Read a currently registered unit after materializing every registered
    /// unit at the session cursor. A released key has no value.
    ///
    /// Deprecated in TypeScript in favor of `ProjectionHandle::state_of`;
    /// retained here for the same legacy compatibility surface.
    pub fn state_of(
        &self,
        session: &dyn SessionView,
        key: &str,
    ) -> Result<Option<Value>, ProjectionError> {
        let inner = self.lock();
        let Some(registration) = inner.registrations.get(key) else {
            return Ok(None);
        };
        {
            let guard = registration
                .lock()
                .expect("projection registration lock poisoned");
            if guard.refs == 0 {
                return Ok(None);
            }
        }
        drop(inner);
        self.materialize_cells(session)?;
        let inner = self.lock();
        let registration = inner.registrations.get(key).expect("key present").clone();
        drop(inner);
        let mut guard = registration
            .lock()
            .expect("projection registration lock poisoned");
        let def = guard.def.clone();
        Ok(Some(cell_for(&mut guard, &def, session)?.state.clone()))
    }

    /// Subscribe to the per-key change feed. Returns the token that unsubscribes
    /// when passed to `remove_on_changed`.
    pub fn on_changed(
        &self,
        listener: impl Fn(&str, &str, &Value, u64) + Send + Sync + 'static,
    ) -> usize {
        let mut inner = self.lock();
        let token = inner.next_listener_token;
        inner.next_listener_token += 1;
        inner.listeners.insert(token, Arc::new(listener));
        token
    }

    pub fn remove_on_changed(&self, token: usize) {
        self.lock().listeners.remove(&token);
    }

    /// Subscribe to the event-level change feed. The listener runs once per
    /// committed event that changed at least one client-visible unit's raw
    /// view, after every per-key listener call for that event.
    pub fn on_event_changed(
        &self,
        listener: impl Fn(&str, &ProjectionChanges, u64) + Send + Sync + 'static,
    ) -> usize {
        let mut inner = self.lock();
        let token = inner.next_listener_token;
        inner.next_listener_token += 1;
        inner.event_listeners.insert(token, Arc::new(listener));
        token
    }

    pub fn remove_on_event_changed(&self, token: usize) {
        self.lock().event_listeners.remove(&token);
    }

    /// One consistent cut over every registered client-visible unit for one
    /// session, read from the watermark cache (missing cells fold lazily).
    pub fn snapshot(
        &self,
        session: &dyn SessionView,
        keys: Option<&BTreeSet<String>>,
    ) -> Result<ProjectionSnapshot, ProjectionError> {
        let registrations = self.live_registrations();
        let mut values = BTreeMap::new();
        for registration in registrations {
            let mut guard = registration
                .lock()
                .expect("projection registration lock poisoned");
            if !has_wire(guard.def.as_ref()) {
                continue;
            }
            if let Some(selected) = keys {
                if !selected.contains(guard.def.id()) {
                    continue;
                }
            }
            let def = guard.def.clone();
            let cell = cell_for(&mut guard, &def, session)?;
            values.insert(def.id().to_owned(), view_cell(def.as_ref(), cell)?);
        }
        Ok(ProjectionSnapshot {
            as_of_seq: cursor_before(session.seq()),
            values,
        })
    }

    /// Read only already-materialized client-visible cells without folding
    /// history. Values may trail the live session; missing cells are omitted.
    pub fn cached_snapshot(
        &self,
        session: &dyn SessionView,
        keys: Option<&BTreeSet<String>>,
    ) -> Result<Option<ProjectionSnapshot>, ProjectionError> {
        let registrations = self.live_registrations();
        let mut values = BTreeMap::new();
        let mut as_of_seq: Option<SessionSeqCursor> = None;
        for registration in registrations {
            let guard = registration
                .lock()
                .expect("projection registration lock poisoned");
            if !has_wire(guard.def.as_ref()) {
                continue;
            }
            if let Some(selected) = keys {
                if !selected.contains(guard.def.id()) {
                    continue;
                }
            }
            let Some(cell) = guard.cells.get(session.session_key()) else {
                continue;
            };
            values.insert(
                guard.def.id().to_owned(),
                view_cell(guard.def.as_ref(), cell)?,
            );
            if as_of_seq.is_none_or(|cut| cell.observed_seq < cut) {
                as_of_seq = Some(cell.observed_seq);
            }
        }
        Ok(as_of_seq.map(|cut| ProjectionSnapshot {
            as_of_seq: cut,
            values,
        }))
    }

    /// The keys a Session summary carries: every registered client-visible
    /// key whose unit does not declare `summary: false`. The set is stable
    /// until a registration or release changes the key table.
    pub fn summary_keys(&self) -> BTreeSet<String> {
        let mut inner = self.lock();
        if let Some(keys) = &inner.summary_key_set {
            return keys.clone();
        }
        let mut keys = BTreeSet::new();
        for registration in inner.registrations.values() {
            let guard = registration
                .lock()
                .expect("projection registration lock poisoned");
            if guard.refs == 0 {
                continue;
            }
            if !has_wire(guard.def.as_ref()) || !guard.def.wire_summary() {
                continue;
            }
            keys.insert(guard.def.id().to_owned());
        }
        inner.summary_key_set = Some(keys.clone());
        keys
    }

    /// Whether any live or released unit still retains a cell for this
    /// session. This read does not catch up or create state, making it the
    /// memory-safe disposal probe used by integration tests.
    pub fn has_session(&self, session_key: &str) -> bool {
        let registrations = self
            .lock()
            .registrations
            .values()
            .cloned()
            .collect::<Vec<_>>();
        registrations.iter().any(|registration| {
            registration
                .lock()
                .expect("projection registration lock poisoned")
                .cells
                .contains_key(session_key)
        })
    }

    /// State-level checkpoint of every persisted unit for one session. Every
    /// `val` is a deep clone (plain JSON by the unit contract, so the clone is
    /// total and detached by construction). A released unit contributes the
    /// session's last cell when it has one.
    pub fn checkpoint(
        &self,
        session: &dyn SessionView,
    ) -> Result<ProjectionCheckpoint, ProjectionError> {
        let registrations: Vec<SharedRegistration> = {
            let inner = self.lock();
            inner.registrations.values().cloned().collect()
        };
        let mut rows = ProjectionCheckpoint::new();
        for registration in registrations {
            let mut guard = registration
                .lock()
                .expect("projection registration lock poisoned");
            let cell = if guard.refs == 0 {
                guard.cells.get(session.session_key()).cloned()
            } else {
                let def = guard.def.clone();
                Some(cell_for(&mut guard, &def, session)?.clone())
            };
            let Some(cell) = cell else {
                continue;
            };
            rows.insert(
                guard.def.id().to_owned(),
                ProjectionCheckpointRow {
                    ver: guard.def.version(),
                    seq: cell.observed_seq,
                    val: cell.state,
                },
            );
        }
        Ok(rows)
    }

    /// The stored seq a `restore` tail read over `checkpoint` must start at:
    /// one event BELOW the lowest usable watermark. Returns `None` when no
    /// live unit is registered.
    pub fn restore_floor(&self, checkpoint: &ProjectionCheckpoint) -> Option<SessionLogOffset> {
        let registrations = self.live_registrations();
        let mut floor: Option<SessionLogOffset> = None;
        for registration in registrations {
            let guard = registration
                .lock()
                .expect("projection registration lock poisoned");
            let row = checkpoint.get(guard.def.id());
            let need = match row {
                Some(row) if row.ver == guard.def.version() => {
                    (row.seq + 1).max(0) as SessionLogOffset
                }
                _ => 0,
            };
            floor = Some(match floor {
                None => need,
                Some(current) => current.min(need),
            });
        }
        floor.map(|f| f.saturating_sub(1).max(0))
    }

    /// View a checkpoint's rows without any log read: serve the validated
    /// `view` of the validated stored state for every row whose `ver` matches.
    /// Mismatched, malformed, or absent rows leave their key absent.
    pub fn view_checkpoint(
        &self,
        checkpoint: &ProjectionCheckpoint,
        keys: Option<&BTreeSet<String>>,
    ) -> Result<BTreeMap<String, Value>, ProjectionError> {
        let registrations = self.live_registrations();
        let mut values = BTreeMap::new();
        for registration in registrations {
            let guard = registration
                .lock()
                .expect("projection registration lock poisoned");
            let def = guard.def.clone();
            if !has_wire(def.as_ref()) {
                continue;
            }
            if let Some(selected) = keys {
                if !selected.contains(def.id()) {
                    continue;
                }
            }
            let Some(row) = checkpoint.get(def.id()) else {
                continue;
            };
            if row.ver != def.version() {
                continue;
            }
            if !def.validate_state(&row.val) {
                continue;
            }
            let view = def
                .wire_view(&row.val)
                .expect("has_wire_view implies a view");
            if !def.validate_view(&view) {
                return Err(ProjectionError(format!(
                    "session projection {} produced a wire view that failed validation",
                    quoted(def.id()),
                )));
            }
            values.insert(def.id().to_owned(), view);
        }
        Ok(values)
    }

    /// Cold read: fold every persisted unit over a stored log suffix, seeding
    /// each from its checkpoint row when usable. An unusable row with
    /// `base_seq > 0` throws — the caller re-reads from seq 0.
    pub fn restore(
        &self,
        checkpoint: &ProjectionCheckpoint,
        events: &[ProjectionEvent],
        base_seq: SessionLogOffset,
        header: &Value,
        inherited_event_count: SessionLogOffset,
    ) -> Result<(ProjectionSnapshot, ProjectionCheckpoint), ProjectionError> {
        let end_seq: SessionSeqCursor = events
            .last()
            .map(|ev| ev.seq as SessionSeqCursor)
            .unwrap_or_else(|| cursor_before(base_seq));
        let before_base = cursor_before(base_seq);
        let registrations = self.live_registrations();
        let mut values = BTreeMap::new();
        let mut refreshed = ProjectionCheckpoint::new();
        for registration in registrations {
            let guard = registration
                .lock()
                .expect("projection registration lock poisoned");
            let def = guard.def.clone();
            let row = checkpoint.get(def.id());
            let usable = row.is_some_and(|row| {
                row.ver == def.version() && row.seq >= before_base && row.seq <= end_seq
            });
            if !usable && base_seq > 0 {
                return Err(ProjectionError(format!(
                    "session projection {} cannot restore from seq {}: its checkpoint row is missing, version-mismatched, or beyond the supplied log end; re-read from seq 0",
                    quoted(def.id()),
                    base_seq,
                )));
            }
            let mut state = if usable {
                let row = row.expect("usable implies a row");
                if !def.validate_state(&row.val) {
                    return Err(ProjectionError(format!(
                        "session projection {} stored state failed validation",
                        quoted(def.id()),
                    )));
                }
                row.val.clone()
            } else {
                def.init(header, inherited_event_count)
            };
            let from: SessionSeqCursor = if usable {
                row.expect("usable implies a row").seq
            } else {
                before_base
            };
            let start_index = (from - base_seq as SessionSeqCursor + 1).max(0) as usize;
            for (index, event) in events.iter().enumerate().skip(start_index) {
                let expected_seq = base_seq + index as u64;
                if event.seq != expected_seq {
                    return Err(ProjectionError(format!(
                        "session projection {} cannot restore across missing seq {}",
                        quoted(def.id()),
                        expected_seq,
                    )));
                }
                state = def.apply(&state, event);
            }
            if has_wire(def.as_ref()) {
                let view = def.wire_view(&state).expect("wire checked");
                if !def.validate_view(&view) {
                    return Err(ProjectionError(format!(
                        "session projection {} produced a wire view that failed validation",
                        quoted(def.id()),
                    )));
                }
                values.insert(def.id().to_owned(), view);
            }
            refreshed.insert(
                def.id().to_owned(),
                ProjectionCheckpointRow {
                    ver: def.version(),
                    seq: end_seq,
                    val: state,
                },
            );
        }
        Ok((
            ProjectionSnapshot {
                as_of_seq: end_seq,
                values,
            },
            refreshed,
        ))
    }

    /// Restore an exact cut and install its states on the supplied prepared
    /// session. A later publication reuses these cells; ordinary live reads
    /// and event drive advance any constructor-owned suffix exactly once.
    pub fn hydrate(
        &self,
        session: &dyn SessionView,
        checkpoint: &ProjectionCheckpoint,
        events: &[ProjectionEvent],
        base_seq: SessionLogOffset,
    ) -> Result<ProjectionSnapshot, ProjectionError> {
        let end_seq: SessionSeqCursor = events
            .last()
            .map(|ev| ev.seq as SessionSeqCursor)
            .unwrap_or_else(|| cursor_before(base_seq));
        let registrations = self.live_registrations();
        let complete = registrations.iter().all(|registration| {
            let guard = registration
                .lock()
                .expect("projection registration lock poisoned");
            guard
                .cells
                .get(session.session_key())
                .is_some_and(|cell| cell.observed_seq == end_seq)
        });
        if complete {
            let mut values = BTreeMap::new();
            for registration in &registrations {
                let guard = registration
                    .lock()
                    .expect("projection registration lock poisoned");
                if !has_wire(guard.def.as_ref()) {
                    continue;
                }
                let cell = guard
                    .cells
                    .get(session.session_key())
                    .expect("complete implies a cell");
                values.insert(
                    guard.def.id().to_owned(),
                    view_cell(guard.def.as_ref(), cell)?,
                );
            }
            return Ok(ProjectionSnapshot {
                as_of_seq: end_seq,
                values,
            });
        }
        let (snapshot, refreshed) = self.restore(
            checkpoint,
            events,
            base_seq,
            &session.header(),
            session.inherited_event_count(),
        )?;
        for registration in &registrations {
            let mut guard = registration
                .lock()
                .expect("projection registration lock poisoned");
            let Some(row) = refreshed.get(guard.def.id()) else {
                continue;
            };
            if guard
                .cells
                .get(session.session_key())
                .is_some_and(|current| current.observed_seq > row.seq)
            {
                continue;
            }
            guard.cells.insert(
                session.session_key().to_owned(),
                UnitCell {
                    state: row.val.clone(),
                    observed_seq: row.seq,
                    views: [None, None],
                },
            );
        }
        Ok(snapshot)
    }

    /// Eager drive: pass one committed event through every unit; notify
    /// per-key listeners on each changed raw view, then event listeners once.
    ///
    /// When a unit throws (returns an erroring fold is impossible in the pure
    /// trait, so this applies to validation failures), the changes collected
    /// before the failure are still delivered to event listeners before the
    /// error propagates — matching the TypeScript `try/finally` shape.
    pub fn drive(
        &self,
        session: &dyn SessionView,
        event: &ProjectionEvent,
    ) -> Result<(), ProjectionError> {
        let registrations = self.live_registrations();
        let (listener_count, event_listener_count, listeners, event_listeners) = {
            let inner = self.lock();
            (
                inner.listeners.len(),
                inner.event_listeners.len(),
                inner.listeners.values().cloned().collect::<Vec<_>>(),
                inner.event_listeners.values().cloned().collect::<Vec<_>>(),
            )
        };
        let observed = listener_count > 0 || event_listener_count > 0;
        let mut changes: ProjectionChanges = Vec::new();
        let mut failure: Option<ProjectionError> = None;
        for registration in registrations {
            {
                let mut guard = registration
                    .lock()
                    .expect("projection registration lock poisoned");
                let def = guard.def.clone();
                let key_owned = session.session_key().to_owned();
                let needs_build = match guard.cells.get(&key_owned) {
                    Some(cell) => cell.observed_seq >= event.seq as SessionSeqCursor,
                    None => false,
                };
                if needs_build {
                    continue;
                }
                if !guard.cells.contains_key(&key_owned) {
                    // Late build mid-stream: fold history before this event
                    // (seq = log index, so the prefix slice is exact).
                    let history = session.snapshot_events(0, event.seq);
                    let cell = build_cell(
                        def.as_ref(),
                        &session.header(),
                        session.inherited_event_count(),
                        &history,
                    );
                    guard.cells.insert(key_owned.clone(), cell);
                } else {
                    let through = if event.seq == 0 {
                        -1
                    } else {
                        event.seq as SessionSeqCursor - 1
                    };
                    advance_cell(
                        def.as_ref(),
                        guard.cells.get_mut(&key_owned).expect("cell present"),
                        session,
                        through,
                    )?;
                }
                let cell = guard.cells.get_mut(&key_owned).expect("cell present");
                let previous_state = cell.state.clone();
                let next = def.apply(&previous_state, event);
                let changed = next != previous_state;
                cell.state = next.clone();
                cell.observed_seq = event.seq as SessionSeqCursor;
                if changed && has_wire(def.as_ref()) {
                    let views = &mut cell.views;
                    views[0] = views[1].take();
                    if observed {
                        views[1] = def.wire_view(&next);
                        if views[0] != views[1] {
                            let value = views[1].clone().expect("wire view present");
                            if !def.validate_view(&value) {
                                failure = Some(ProjectionError(format!(
                                    "session projection {} produced a wire view that failed validation",
                                    quoted(def.id()),
                                )));
                                continue;
                            }
                            changes.push((def.id().to_owned(), value.clone()));
                            for listener in &listeners {
                                listener(session.session_key(), def.id(), &value, event.seq);
                            }
                        }
                    } else {
                        views[1] = None;
                    }
                }
                // An unchanged state keeps its current view as the valid
                // comparison value for the next state change.
            }
            if failure.is_some() {
                break;
            }
        }
        if !changes.is_empty() {
            for listener in &event_listeners {
                listener(session.session_key(), &changes, event.seq);
            }
        }
        match failure {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }

    /// Drop every unit's cell for one session (the ephemeron analogue a host
    /// calls when a session is fully released).
    pub fn drop_session(&self, session_key: &str) {
        let inner = self.lock();
        for registration in inner.registrations.values() {
            registration
                .lock()
                .expect("projection registration lock poisoned")
                .cells
                .remove(session_key);
        }
    }

    /// Look up a live registration's unit by key.
    pub fn get(&self, id: &str) -> Option<Arc<dyn SessionProjection>> {
        let inner = self.lock();
        let registration = inner.registrations.get(id)?;
        let guard = registration
            .lock()
            .expect("projection registration lock poisoned");
        if guard.refs == 0 {
            return None;
        }
        Some(guard.def.clone())
    }

    /// Sorted ids of live registered units.
    pub fn ids(&self) -> Vec<String> {
        let inner = self.lock();
        inner
            .registrations
            .values()
            .filter(|r| {
                r.lock()
                    .expect("projection registration lock poisoned")
                    .refs
                    > 0
            })
            .map(|r| {
                r.lock()
                    .expect("projection registration lock poisoned")
                    .def
                    .id()
                    .to_owned()
            })
            .collect()
    }

    fn live_registrations(&self) -> Vec<SharedRegistration> {
        let inner = self.lock();
        inner
            .registrations
            .values()
            .filter(|r| {
                r.lock()
                    .expect("projection registration lock poisoned")
                    .refs
                    > 0
            })
            .cloned()
            .collect()
    }

    fn materialize_cells(&self, session: &dyn SessionView) -> Result<(), ProjectionError> {
        for registration in self.live_registrations() {
            let mut guard = registration
                .lock()
                .expect("projection registration lock poisoned");
            let def = guard.def.clone();
            cell_for(&mut guard, &def, session)?;
        }
        Ok(())
    }
}

/// Whether the unit declares a wire view.
fn has_wire(def: &dyn SessionProjection) -> bool {
    def.has_wire_view()
}

/// Return one validated wire value for a materialized cell.
fn view_cell(def: &dyn SessionProjection, cell: &UnitCell) -> Result<Value, ProjectionError> {
    let view = def.wire_view(&cell.state).ok_or_else(|| {
        ProjectionError(format!(
            "session projection {} has no wire view",
            quoted(def.id())
        ))
    })?;
    if !def.validate_view(&view) {
        return Err(ProjectionError(format!(
            "session projection {} produced a wire view that failed validation",
            quoted(def.id()),
        )));
    }
    Ok(view)
}

/// Fold one unit from init over `events`, producing a cell watermarked at the last folded event.
fn build_cell(
    def: &dyn SessionProjection,
    header: &Value,
    inherited_event_count: SessionLogOffset,
    events: &[ProjectionEvent],
) -> UnitCell {
    let mut state = def.init(header, inherited_event_count);
    for event in events {
        state = def.apply(&state, event);
    }
    UnitCell {
        state,
        observed_seq: events
            .last()
            .map(|ev| ev.seq as SessionSeqCursor)
            .unwrap_or(-1),
        views: [None, None],
    }
}

/// Advance one existing cell through a contiguous session prefix.
fn advance_cell(
    def: &dyn SessionProjection,
    cell: &mut UnitCell,
    session: &dyn SessionView,
    through_seq: SessionSeqCursor,
) -> Result<(), ProjectionError> {
    if cell.observed_seq >= through_seq {
        return Ok(());
    }
    for seq in (cell.observed_seq + 1)..=through_seq {
        let event = session.event_at(seq as u64);
        match event {
            Some(event) if event.seq == seq as u64 => {
                let next = def.apply(&cell.state, &event);
                if next != cell.state {
                    cell.views[0] = cell.views[1].take();
                    cell.views[1] = None;
                }
                cell.state = next;
                cell.observed_seq = seq;
            }
            _ => {
                return Err(ProjectionError(format!(
                    "session projection {} cannot advance across missing seq {}",
                    quoted(def.id()),
                    seq,
                )));
            }
        }
    }
    Ok(())
}

/// Read (or lazily build, folding the full in-memory log) one unit's cell.
fn cell_for<'a>(
    registration: &'a mut Registration,
    def: &Arc<dyn SessionProjection>,
    session: &dyn SessionView,
) -> Result<&'a UnitCell, ProjectionError> {
    let key = session.session_key().to_owned();
    if !registration.cells.contains_key(&key) {
        let events = session.snapshot_events(0, session.seq());
        let cell = build_cell(
            def.as_ref(),
            &session.header(),
            session.inherited_event_count(),
            &events,
        );
        registration.cells.insert(key.clone(), cell);
    } else {
        let through = cursor_before(session.seq());
        let cell = registration.cells.get_mut(&key).expect("cell present");
        advance_cell(def.as_ref(), cell, session, through)?;
    }
    Ok(registration.cells.get(&key).expect("cell present"))
}

/// Closure-shaped projection definition retained as the compatibility
/// registration surface used by the integration adapters.
///
/// The canonical registry above is trait-based; this facade adapts each
/// closure definition onto that implementation rather than maintaining a
/// parallel fold engine. Keeping this seam explicit preserves the vm4
/// hardening evidence while the central registry remains the single drive.
pub struct ProjectionDefinition {
    /// The projection key this unit owns.
    pub key: String,
    /// State for the empty log and its immutable Session metadata.
    pub init: Box<dyn Fn(&Value, u64) -> Value + Send + Sync>,
    /// Pure transition: previous state + one committed event → next state.
    pub apply: Box<dyn Fn(&Value, &ProjectionEvent) -> Value + Send + Sync>,
    /// Client view; absent for host-only units.
    pub wire: Option<ProjectionWire>,
    /// Non-negative persisted-cache invalidation version.
    pub state_version: u64,
}

/// Client view of one closure-shaped unit.
pub struct ProjectionWire {
    /// State → wire payload. Equality on the raw result suppresses
    /// publication across internal-only state changes.
    pub view: Box<dyn Fn(&Value) -> Value + Send + Sync>,
    /// Whether a Session summary carries this unit.
    pub summary: bool,
}

struct ClosureProjection {
    definition: ProjectionDefinition,
    version: u32,
}

impl SessionProjection for ClosureProjection {
    fn id(&self) -> &str {
        &self.definition.key
    }

    fn version(&self) -> u32 {
        self.version
    }

    fn initial_state(&self) -> Value {
        (self.definition.init)(&Value::Null, 0)
    }

    fn init(&self, header: &Value, inherited_event_count: SessionLogOffset) -> Value {
        (self.definition.init)(header, inherited_event_count)
    }

    fn apply(&self, state: &Value, event: &ProjectionEvent) -> Value {
        (self.definition.apply)(state, event)
    }

    fn has_wire_view(&self) -> bool {
        self.definition.wire.is_some()
    }

    fn wire_view(&self, state: &Value) -> Option<Value> {
        self.definition.wire.as_ref().map(|wire| (wire.view)(state))
    }

    fn wire_summary(&self) -> bool {
        self.definition
            .wire
            .as_ref()
            .is_none_or(|wire| wire.summary)
    }
}

/// Narrow session facade used by integration adapters.
///
/// Implementations key sessions by an opaque runtime token. The compatibility
/// registry converts that token to the canonical registry's string session
/// key at the facade boundary.
pub trait ProjectionSession: Send + Sync {
    fn token(&self) -> u64;
    fn header(&self) -> Value;
    fn inherited_event_count(&self) -> u64;
    /// Current log length.
    fn seq(&self) -> u64;
    /// Committed events in `[from, seq)` order.
    fn events_since(&self, from: u64) -> Vec<ProjectionEvent>;
}

struct ProjectionSessionView<'a> {
    session: &'a dyn ProjectionSession,
    key: String,
}

impl<'a> ProjectionSessionView<'a> {
    fn new(session: &'a dyn ProjectionSession) -> Self {
        Self {
            session,
            key: session.token().to_string(),
        }
    }
}

impl SessionView for ProjectionSessionView<'_> {
    fn session_key(&self) -> &str {
        &self.key
    }

    fn header(&self) -> Value {
        self.session.header()
    }

    fn inherited_event_count(&self) -> SessionLogOffset {
        self.session.inherited_event_count()
    }

    fn seq(&self) -> SessionLogOffset {
        self.session.seq()
    }

    fn event_at(&self, seq: u64) -> Option<ProjectionEvent> {
        self.session
            .events_since(seq)
            .into_iter()
            .find(|event| event.seq == seq)
    }

    fn snapshot_events(
        &self,
        start: SessionLogOffset,
        end: SessionLogOffset,
    ) -> Vec<ProjectionEvent> {
        self.session
            .events_since(start)
            .into_iter()
            .take(end.saturating_sub(start) as usize)
            .collect()
    }
}

/// Registration token returned by the compatibility registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectionRegistration {
    pub key: String,
}

/// Compatibility registry facade over the canonical [`ProjectionRegistry`].
///
/// Registration lifetime is effect-compatible: every closure registration is
/// represented by a retained canonical handle, and `release` drops exactly one
/// reference. Reads, checkpoints, eager drives, and change publication all use
/// the central implementation.
pub struct SessionProjectionRegistry {
    inner: ProjectionRegistry,
    handles: Mutex<HashMap<String, Vec<ProjectionHandle>>>,
}

impl SessionProjectionRegistry {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            inner: ProjectionRegistry::new(),
            handles: Mutex::new(HashMap::new()),
        })
    }

    fn view<'a>(session: &'a dyn ProjectionSession) -> ProjectionSessionView<'a> {
        ProjectionSessionView::new(session)
    }

    /// Register one closure-shaped unit through the canonical registry.
    pub fn register(
        &self,
        definition: ProjectionDefinition,
    ) -> Result<ProjectionRegistration, String> {
        let key = definition.key.clone();
        let version = u32::try_from(definition.state_version).map_err(|_| {
            format!(
                "session projection {key:?} stateVersion must fit the Rust u32 registration domain, got {}",
                definition.state_version
            )
        })?;
        self.register_projection(Arc::new(ClosureProjection {
            definition,
            version,
        }))
    }

    /// Register one canonical trait unit, preserving its state and wire
    /// validation predicates. Host composition uses this path for projection
    /// owners that implement `SessionProjection` directly; closure adapters
    /// remain only for lane folds that predate the trait owner seam.
    pub fn register_projection(
        &self,
        definition: Arc<dyn SessionProjection>,
    ) -> Result<ProjectionRegistration, String> {
        let key = definition.id().to_owned();
        let handle = self
            .inner
            .register(definition)
            .map_err(|error| error.to_string())?;
        self.handles
            .lock()
            .expect("poisoned")
            .entry(key.clone())
            .or_default()
            .push(handle);
        Ok(ProjectionRegistration { key })
    }

    /// Release one reference; the final release removes live participation.
    pub fn release(&self, key: &str) {
        let handle = self
            .handles
            .lock()
            .expect("poisoned")
            .get_mut(key)
            .and_then(Vec::pop);
        drop(handle);
    }

    /// Seed a fresh session's cells at creation.
    pub fn session_created(&self, session: &dyn ProjectionSession) {
        self.inner.notify_session_created(&Self::view(session));
    }

    /// Drive one committed event through every registered unit.
    pub fn drive(&self, session: &dyn ProjectionSession, event: &ProjectionEvent) {
        self.inner
            .drive(&Self::view(session), event)
            .expect("closure projection views are total");
    }

    /// Subscribe to per-key change notifications.
    pub fn on_change(&self, listener: Box<dyn Fn(u64, &str, &Value, i64) + Send + Sync>) {
        self.inner.on_changed(move |session_key, key, value, seq| {
            let token = session_key
                .parse::<u64>()
                .expect("compatibility projection sessions use integer tokens");
            listener(token, key, value, seq as i64);
        });
    }

    /// Subscribe to event-level change notifications. The returned token is
    /// the exact unsubscription identity used by `remove_on_event_change`.
    pub fn on_event_change(
        &self,
        listener: Box<dyn Fn(u64, &[(String, Value)], i64) + Send + Sync>,
    ) -> usize {
        self.inner
            .on_event_changed(move |session_key, changes, seq| {
                let token = session_key
                    .parse::<u64>()
                    .expect("compatibility projection sessions use integer tokens");
                listener(token, changes, seq as i64);
            })
    }

    /// Remove one event-level change subscription.
    pub fn remove_on_event_change(&self, token: usize) {
        self.inner.remove_on_event_changed(token);
    }

    /// Drop every unit cell belonging to one compatibility session. Hosts call
    /// this when the live Session is detached so per-session projection memory
    /// remains bounded by live sessions rather than process lifetime.
    pub fn drop_session(&self, session: &dyn ProjectionSession) {
        self.inner.drop_session(&session.token().to_string());
    }

    /// Whether any unit still retains per-session state. Unlike `checkpoint`
    /// and `snapshot`, this probe never creates or catches up a cell.
    pub fn has_session(&self, session: &dyn ProjectionSession) -> bool {
        self.inner.has_session(&session.token().to_string())
    }

    /// One consistent read cut over the registered client-visible units.
    pub fn snapshot(
        &self,
        session: &dyn ProjectionSession,
        keys: Option<&HashSet<String>>,
    ) -> ProjectionSnapshot {
        let keys = keys.map(|keys| keys.iter().cloned().collect::<BTreeSet<_>>());
        self.inner
            .snapshot(&Self::view(session), keys.as_ref())
            .expect("closure projection views are total")
    }

    /// Read one unit's state for a session, catching up the cell first.
    pub fn state_of(&self, key: &str, session: &dyn ProjectionSession) -> Option<Value> {
        self.inner
            .state_of(&Self::view(session), key)
            .expect("closure projection states are total")
    }

    /// View one persisted checkpoint row through the currently registered
    /// unit when its state version matches.
    pub fn view_checkpoint_row(&self, key: &str, row: &ProjectionCheckpointRow) -> Option<Value> {
        let mut checkpoint = ProjectionCheckpoint::new();
        checkpoint.insert(key.to_owned(), row.clone());
        let mut selected = BTreeSet::new();
        selected.insert(key.to_owned());
        self.inner
            .view_checkpoint(&checkpoint, Some(&selected))
            .ok()?
            .remove(key)
    }

    /// Persisted-cache rows of one session across every unit that has a cell,
    /// including released predecessors.
    pub fn checkpoint(&self, session: &dyn ProjectionSession) -> ProjectionCheckpoint {
        self.inner
            .checkpoint(&Self::view(session))
            .expect("closure projection states are total")
    }

    /// The durable tail floor required to restore one checkpoint losslessly.
    pub fn restore_floor(&self, checkpoint: &ProjectionCheckpoint) -> Option<SessionLogOffset> {
        self.inner.restore_floor(checkpoint)
    }

    /// Serve validated wire views directly from one persisted checkpoint.
    pub fn view_checkpoint(
        &self,
        checkpoint: &ProjectionCheckpoint,
        keys: Option<&HashSet<String>>,
    ) -> Result<BTreeMap<String, Value>, String> {
        let keys = keys.map(|keys| keys.iter().cloned().collect::<BTreeSet<_>>());
        self.inner
            .view_checkpoint(checkpoint, keys.as_ref())
            .map_err(|error| error.to_string())
    }

    /// Cold-fold a stored log suffix from one checkpoint without installing
    /// the result in a live session, returning the exact snapshot and the
    /// refreshed checkpoint rows.
    pub fn restore(
        &self,
        checkpoint: &ProjectionCheckpoint,
        events: &[ProjectionEvent],
        base_seq: SessionLogOffset,
        header: &Value,
        inherited_event_count: SessionLogOffset,
    ) -> Result<(ProjectionSnapshot, ProjectionCheckpoint), String> {
        self.inner
            .restore(checkpoint, events, base_seq, header, inherited_event_count)
            .map_err(|error| error.to_string())
    }

    /// Restore an exact cut and install it on one prepared live session so
    /// subsequent event drive continues from the checkpoint watermark exactly
    /// once.
    pub fn hydrate(
        &self,
        session: &dyn ProjectionSession,
        checkpoint: &ProjectionCheckpoint,
        events: &[ProjectionEvent],
        base_seq: SessionLogOffset,
    ) -> Result<ProjectionSnapshot, String> {
        self.inner
            .hydrate(&Self::view(session), checkpoint, events, base_seq)
            .map_err(|error| error.to_string())
    }

    /// Keys a session summary carries.
    pub fn summary_keys(&self) -> HashSet<String> {
        self.inner.summary_keys().into_iter().collect()
    }
}

#[cfg(test)]
mod tests;
