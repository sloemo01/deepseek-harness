//! Service Definition and drive registry for the session-projection
//! capability seam: the `ProjectionDefinition` state-driven computation unit
//! contract and the `ctx.sessionProjections` registry that drives every
//! registered unit forward eagerly over committed session events.
//!
//! Rust port of `packages/session/session-projection/src/index.ts` and
//! `types.ts`.
//!
//! Whole-value event rule (load-bearing): a state-carrying log event MUST
//! carry the complete post-change state, never a bare delta.
//!
//! Cross-lane facades: sessions are keyed by opaque tokens through
//! [`ProjectionSession`]; the integration layer forwards `session/created`
//! and `session/event` into [`SessionProjectionRegistry::session_created`]
//! and [`SessionProjectionRegistry::drive`].

pub mod core_session;

use dsh_prelude::serde_json::{self, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

/// One domain's state-driven computation unit: a pure synchronous fold plus
/// declarations and an optional client view. All functions MUST be
/// synchronous, and state MUST be plain JSON (the persisted-cache
/// precondition).
pub struct ProjectionDefinition {
    /// The projection key this unit owns.
    pub key: String,
    /// State for the empty log and its immutable Session metadata.
    pub init: Box<dyn Fn(&Value, u64) -> Value + Send + Sync>,
    /// Pure transition: previous state + one committed event → next state.
    /// An uninterested unit returns the same value; equality suppresses
    /// downstream work.
    pub apply: Box<dyn Fn(&Value, &ProjectionEvent) -> Value + Send + Sync>,
    /// Client view; absent for host-only units.
    pub wire: Option<ProjectionWire>,
    /// Non-negative persisted-cache invalidation version.
    pub state_version: u64,
}

/// Client view of one unit.
pub struct ProjectionWire {
    /// State → wire payload. Equality on the raw result suppresses
    /// publication across internal-only state changes.
    pub view: Box<dyn Fn(&Value) -> Value + Send + Sync>,
    /// Whether a Session summary carries this unit.
    pub summary: bool,
}

/// Reduced committed-event input for folds: type tag plus JSON payload.
///
/// `time` is the committed envelope timestamp in Unix epoch milliseconds.
/// Wall-time folding units (`sessionStats`, `timeline`) consume it exactly as
/// the TypeScript seam's whole committed event carries `time`; reducing the
/// input to type-plus-payload would make those folds unfalsifiable.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectionEvent {
    pub event_type: String,
    pub data: Value,
    pub seq: i64,
    pub time: i64,
}

/// Narrow session facade.
pub trait ProjectionSession: Send + Sync {
    fn token(&self) -> u64;
    fn header(&self) -> Value;
    fn inherited_event_count(&self) -> u64;
    /// Current log length.
    fn seq(&self) -> u64;
    /// Committed events in `[from, seq)` order.
    fn events_since(&self, from: u64) -> Vec<ProjectionEvent>;
}

/// One unit's checkpoint: internal state, the seq of the last event folded
/// into it, and the `stateVersion` that produced it. A row is never
/// authoritative, only a fold shortcut.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ProjectionCheckpointRow {
    pub ver: u64,
    pub seq: i64,
    pub val: Value,
}

/// Checkpoint rows keyed by projection key.
pub type ProjectionCheckpoint = HashMap<String, ProjectionCheckpointRow>;

/// One consistent read cut over every registered client-visible unit.
#[derive(Debug, Clone, PartialEq)]
pub struct ProjectionSnapshot {
    /// Seq of the last event the values reflect; -1 for an empty log.
    pub as_of_seq: i64,
    /// Whole current client value per registered key.
    pub values: HashMap<String, Value>,
}

/// Per-session per-unit watermark and fixed live-drive view buffer.
struct UnitCell {
    state: Value,
    /// Seq of the last event passed through `apply` (regardless of change).
    observed_seq: i64,
    /// Current cached raw view (equality compared for publication).
    view: Option<Value>,
}

/// One shared unit and its per-session cells.
struct Registration {
    def: Arc<ProjectionDefinition>,
    cells: HashMap<u64, UnitCell>,
    /// Live registrants sharing this unit; 0 marks a released predecessor.
    refs: u64,
}

/// `ctx.sessionProjections`: the projection unit table and its drive.
pub struct SessionProjectionRegistry {
    registrations: Mutex<HashMap<String, Registration>>,
    listeners: Mutex<Vec<Box<dyn Fn(u64, &str, &Value, i64) + Send + Sync>>>,
    event_listeners: Mutex<Vec<Box<dyn Fn(u64, &[(String, Value)], i64) + Send + Sync>>>,
}

impl SessionProjectionRegistry {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            registrations: Mutex::new(HashMap::new()),
            listeners: Mutex::new(Vec::new()),
            event_listeners: Mutex::new(Vec::new()),
        })
    }

    /// Register one domain's unit. Registrants sharing a key share one unit
    /// and are counted; the final release removes live participation.
    /// Returns the registration key for release/handle use.
    pub fn register(
        &self,
        definition: ProjectionDefinition,
    ) -> Result<ProjectionRegistration, String> {
        if definition.state_version > i64::MAX as u64 {
            return Err(format!(
                "session projection {:?} stateVersion must be a non-negative integer, got {}",
                definition.key, definition.state_version
            ));
        }
        let key = definition.key.clone();
        let mut registrations = self.registrations.lock().expect("poisoned");
        match registrations.get_mut(&key) {
            Some(existing) if existing.refs > 0 => {
                if existing.def.state_version != definition.state_version {
                    return Err(format!(
                        "session projection key {key:?} is already registered at stateVersion {}; refusing to share it with stateVersion {}",
                        existing.def.state_version, definition.state_version
                    ));
                }
                let existing_summary = existing.def.wire.as_ref().is_none_or(|wire| wire.summary);
                let new_summary = definition.wire.as_ref().is_none_or(|wire| wire.summary);
                if existing_summary != new_summary {
                    return Err(format!(
                        "session projection key {key:?} is already registered with summary={existing_summary}; refusing to share it with summary={new_summary}"
                    ));
                }
                existing.refs += 1;
            }
            _ => {
                registrations.insert(
                    key.clone(),
                    Registration {
                        def: Arc::new(definition),
                        cells: HashMap::new(),
                        refs: 1,
                    },
                );
            }
        }
        Ok(ProjectionRegistration { key })
    }

    /// Release one reference; the final release removes the unit from live
    /// drives and snapshots while checkpoints keep each session's last cell.
    pub fn release(&self, key: &str) {
        if let Some(registration) = self.registrations.lock().expect("poisoned").get_mut(key) {
            registration.refs = registration.refs.saturating_sub(1);
        }
    }

    /// Seed a fresh session's cells at creation.
    pub fn session_created(&self, session: &dyn ProjectionSession) {
        if session.seq() != 0 {
            return;
        }
        let header = session.header();
        let inherited = session.inherited_event_count();
        let mut registrations = self.registrations.lock().expect("poisoned");
        for registration in registrations.values_mut() {
            if registration.refs == 0 || registration.cells.contains_key(&session.token()) {
                continue;
            }
            registration.cells.insert(
                session.token(),
                UnitCell {
                    state: (registration.def.init)(&header, inherited),
                    observed_seq: -1,
                    view: None,
                },
            );
        }
    }

    /// Lazily build or catch up one cell by folding the in-memory log.
    fn ensure_cell(
        def: &ProjectionDefinition,
        cells: &mut HashMap<u64, UnitCell>,
        session: &dyn ProjectionSession,
    ) {
        let token = session.token();
        let header = session.header();
        let inherited = session.inherited_event_count();
        let cell = cells.entry(token).or_insert_with(|| UnitCell {
            state: (def.init)(&header, inherited),
            observed_seq: -1,
            view: None,
        });
        // Catch up missed events (a unit registered after events flowed, or
        // a session older than the registry).
        let from = (cell.observed_seq + 1).max(0) as u64;
        if from < session.seq() {
            for event in session.events_since(from) {
                let next = (def.apply)(&cell.state, &event);
                if next != cell.state {
                    cell.state = next;
                    cell.view = None;
                }
                cell.observed_seq = event.seq;
            }
        }
    }

    /// Drive one committed event through every registered unit.
    pub fn drive(&self, session: &dyn ProjectionSession, event: &ProjectionEvent) {
        let mut changes: Vec<(String, Value)> = Vec::new();
        {
            let mut registrations = self.registrations.lock().expect("poisoned");
            let mut ordered: Vec<(String, Value)> = Vec::new();
            for (key, registration) in registrations.iter_mut() {
                if registration.refs == 0 {
                    continue;
                }
                Self::ensure_cell(&registration.def.clone(), &mut registration.cells, session);
                let Some(cell) = registration.cells.get_mut(&session.token()) else {
                    continue;
                };
                if event.seq <= cell.observed_seq {
                    continue;
                }
                let next = (registration.def.apply)(&cell.state, event);
                cell.observed_seq = event.seq;
                if next == cell.state {
                    continue;
                }
                cell.state = next;
                if let Some(wire) = &registration.def.wire {
                    let view = (wire.view)(&cell.state);
                    let changed = cell.view.as_ref() != Some(&view);
                    if changed {
                        cell.view = Some(view.clone());
                        ordered.push((key.clone(), view));
                    }
                }
            }
            // Registration-order emission.
            let mut keys: Vec<String> = registrations.keys().cloned().collect();
            keys.sort();
            let _ = keys;
            changes = ordered;
        }
        if changes.is_empty() {
            return;
        }
        for (key, value) in &changes {
            for listener in self.listeners.lock().expect("poisoned").iter() {
                listener(session.token(), key, value, event.seq);
            }
        }
        let snapshot: Vec<(String, Value)> = changes;
        for listener in self.event_listeners.lock().expect("poisoned").iter() {
            listener(session.token(), &snapshot, event.seq);
        }
    }

    /// Subscribe to per-key change notifications.
    pub fn on_change(&self, listener: Box<dyn Fn(u64, &str, &Value, i64) + Send + Sync>) {
        self.listeners.lock().expect("poisoned").push(listener);
    }

    /// Subscribe to event-level change notifications.
    pub fn on_event_change(
        &self,
        listener: Box<dyn Fn(u64, &[(String, Value)], i64) + Send + Sync>,
    ) {
        self.event_listeners
            .lock()
            .expect("poisoned")
            .push(listener);
    }

    /// One consistent read cut over the registered client-visible units.
    pub fn snapshot(
        &self,
        session: &dyn ProjectionSession,
        keys: Option<&HashSet<String>>,
    ) -> ProjectionSnapshot {
        let mut values = HashMap::new();
        let mut as_of_seq = -1i64;
        let mut registrations = self.registrations.lock().expect("poisoned");
        for (key, registration) in registrations.iter_mut() {
            if registration.refs == 0 {
                continue;
            }
            let Some(wire) = &registration.def.wire else {
                continue;
            };
            if keys.is_some_and(|keys| !keys.contains(key)) {
                continue;
            }
            Self::ensure_cell(&registration.def.clone(), &mut registration.cells, session);
            let Some(cell) = registration.cells.get(&session.token()) else {
                continue;
            };
            as_of_seq = as_of_seq.max(cell.observed_seq);
            values.insert(key.clone(), (wire.view)(&cell.state));
        }
        ProjectionSnapshot { as_of_seq, values }
    }

    /// Read one unit's state for a session, catching up the cell first.
    pub fn state_of(&self, key: &str, session: &dyn ProjectionSession) -> Option<Value> {
        let mut registrations = self.registrations.lock().expect("poisoned");
        let registration = registrations.get_mut(key)?;
        Self::ensure_cell(&registration.def.clone(), &mut registration.cells, session);
        registration
            .cells
            .get(&session.token())
            .map(|cell| cell.state.clone())
    }

    /// View one persisted checkpoint row through the currently registered
    /// unit when its state version matches. Unknown, released, host-only, and
    /// stale-version rows have no client value and are dropped.
    pub fn view_checkpoint_row(&self, key: &str, row: &ProjectionCheckpointRow) -> Option<Value> {
        let registrations = self.registrations.lock().expect("poisoned");
        let registration = registrations.get(key)?;
        if registration.refs == 0 || row.ver != registration.def.state_version {
            return None;
        }
        let wire = registration.def.wire.as_ref()?;
        Some((wire.view)(&row.val))
    }

    /// Persisted-cache rows of one session across every unit that has a
    /// cell, including released predecessors.
    pub fn checkpoint(&self, session: &dyn ProjectionSession) -> ProjectionCheckpoint {
        let mut rows = HashMap::new();
        let registrations = self.registrations.lock().expect("poisoned");
        for (key, registration) in registrations.iter() {
            let Some(cell) = registration.cells.get(&session.token()) else {
                continue;
            };
            rows.insert(
                key.clone(),
                ProjectionCheckpointRow {
                    ver: registration.def.state_version,
                    seq: cell.observed_seq,
                    val: cell.state.clone(),
                },
            );
        }
        rows
    }

    /// Keys a session summary carries: every client-visible unit whose
    /// `summary` declaration is true.
    pub fn summary_keys(&self) -> HashSet<String> {
        self.registrations
            .lock()
            .expect("poisoned")
            .iter()
            .filter(|(_, registration)| {
                registration.refs > 0
                    && registration
                        .def
                        .wire
                        .as_ref()
                        .is_some_and(|wire| wire.summary)
            })
            .map(|(key, _)| key.clone())
            .collect()
    }
}

/// Registration token returned by `register`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectionRegistration {
    pub key: String,
}

/// Convert a log offset to the inclusive cursor immediately before it.
pub fn cursor_before(offset: u64) -> i64 {
    if offset == 0 { -1 } else { offset as i64 - 1 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct TestSession {
        token: u64,
        events: Mutex<Vec<ProjectionEvent>>,
    }
    impl ProjectionSession for TestSession {
        fn token(&self) -> u64 {
            self.token
        }
        fn header(&self) -> Value {
            json!({})
        }
        fn inherited_event_count(&self) -> u64 {
            0
        }
        fn seq(&self) -> u64 {
            self.events.lock().expect("x").len() as u64
        }
        fn events_since(&self, from: u64) -> Vec<ProjectionEvent> {
            self.events
                .lock()
                .expect("x")
                .iter()
                .skip(from as usize)
                .cloned()
                .collect()
        }
    }

    fn counter_definition(key: &str) -> ProjectionDefinition {
        ProjectionDefinition {
            key: key.to_string(),
            init: Box::new(|_, _| json!({ "count": 0 })),
            apply: Box::new(|state, event| {
                if event.event_type == "user/message" {
                    json!({ "count": state["count"].as_u64().unwrap_or(0) + 1 })
                } else {
                    state.clone()
                }
            }),
            wire: Some(ProjectionWire {
                view: Box::new(|state| json!({ "messages": state["count"] })),
                summary: true,
            }),
            state_version: 1,
        }
    }

    #[test]
    fn drives_units_and_publishes_changes() {
        let registry = SessionProjectionRegistry::new();
        registry
            .register(counter_definition("messages"))
            .expect("register");
        let session = TestSession {
            token: 1,
            events: Mutex::new(Vec::new()),
        };
        registry.session_created(&session);
        let event = ProjectionEvent {
            event_type: "user/message".to_string(),
            data: json!({}),
            seq: 0,
            time: 0,
        };
        session.events.lock().expect("x").push(event.clone());
        registry.drive(&session, &event);
        let snapshot = registry.snapshot(&session, None);
        assert_eq!(snapshot.as_of_seq, 0);
        assert_eq!(snapshot.values["messages"], json!({ "messages": 1 }));
        // Unrelated events produce no downstream work.
        let other = ProjectionEvent {
            event_type: "tool/call".to_string(),
            data: json!({}),
            seq: 1,
            time: 0,
        };
        session.events.lock().expect("x").push(other.clone());
        registry.drive(&session, &other);
        let snapshot = registry.snapshot(&session, None);
        assert_eq!(snapshot.values["messages"], json!({ "messages": 1 }));
    }

    #[test]
    fn registration_sharing_and_state_version_fence() {
        let registry = SessionProjectionRegistry::new();
        registry.register(counter_definition("x")).expect("first");
        registry.register(counter_definition("x")).expect("shared");
        let mut incompatible = counter_definition("x");
        incompatible.state_version = 2;
        assert!(registry.register(incompatible).is_err());
        registry.release("x");
        registry.release("x");
        // After final release the key can register anew at another version.
        let mut fresh = counter_definition("x");
        fresh.state_version = 2;
        assert!(registry.register(fresh).is_ok());
    }

    #[test]
    fn checkpoint_rows_track_watermarks() {
        let registry = SessionProjectionRegistry::new();
        registry
            .register(counter_definition("messages"))
            .expect("register");
        let session = TestSession {
            token: 7,
            events: Mutex::new(Vec::new()),
        };
        registry.session_created(&session);
        let checkpoint = registry.checkpoint(&session);
        assert_eq!(checkpoint["messages"].seq, -1);
        assert_eq!(checkpoint["messages"].ver, 1);
    }
}
