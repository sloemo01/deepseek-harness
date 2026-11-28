//! Behavioral tests ported from `packages/session/session-projection/tests/registry.spec.ts`
//! and `summary.spec.ts`: eager drive with lazy cell build, equality no-change
//! gates, snapshot consistency, ref-counted duplicate-key registration,
//! summary key derivation, and the checkpoint/restore/hydrate ladder.

use super::*;
use dsh_prelude::serde_json::json;
use std::sync::Mutex as StdMutex;

/// In-memory `SessionView` harness standing in for the TypeScript `Session`.
struct MemorySession {
    key: String,
    header: Value,
    inherited_event_count: SessionLogOffset,
    events: StdMutex<Vec<ProjectionEvent>>,
}

impl MemorySession {
    fn new(key: &str) -> Self {
        Self {
            key: key.to_owned(),
            header: json!({ "version": 7, "id": key, "createdAt": 0, "isSeeded": false }),
            inherited_event_count: 0,
            events: StdMutex::new(Vec::new()),
        }
    }

    fn push(&self, kind: &str, data: Value) -> ProjectionEvent {
        let mut events = self.events.lock().unwrap();
        let event = ProjectionEvent {
            kind: kind.to_owned(),
            seq: events.len() as u64,
            time: events.len() as i64,
            data,
            surface_op: None,
        };
        events.push(event.clone());
        event
    }

    fn events_from(&self, start: u64) -> Vec<ProjectionEvent> {
        self.events.lock().unwrap()[start as usize..].to_vec()
    }
}

impl SessionView for MemorySession {
    fn session_key(&self) -> &str {
        &self.key
    }
    fn header(&self) -> Value {
        self.header.clone()
    }
    fn inherited_event_count(&self) -> SessionLogOffset {
        self.inherited_event_count
    }
    fn seq(&self) -> SessionLogOffset {
        self.events.lock().unwrap().len() as u64
    }
    fn event_at(&self, seq: u64) -> Option<ProjectionEvent> {
        self.events.lock().unwrap().get(seq as usize).cloned()
    }
    fn snapshot_events(
        &self,
        start: SessionLogOffset,
        end: SessionLogOffset,
    ) -> Vec<ProjectionEvent> {
        let events = self.events.lock().unwrap();
        events[start as usize..end.min(events.len() as u64) as usize].to_vec()
    }
}

/// Whole-value unit: latest test/mark event wins; unrelated events return an equal state.
struct MarksUnit;
impl SessionProjection for MarksUnit {
    fn id(&self) -> &str {
        "test/marks"
    }
    fn version(&self) -> u32 {
        1
    }
    fn initial_state(&self) -> Value {
        Value::Null
    }
    fn apply(&self, state: &Value, event: &ProjectionEvent) -> Value {
        if event.kind == "test/mark" {
            event.data.clone()
        } else {
            state.clone()
        }
    }
    fn validate_state(&self, state: &Value) -> bool {
        state.is_null() || state.get("marks").is_some_and(|m| m.is_array())
    }
    fn has_wire_view(&self) -> bool {
        true
    }
    fn wire_view(&self, state: &Value) -> Option<Value> {
        Some(match state {
            Value::Null => json!({ "marks": [] }),
            other => other.clone(),
        })
    }
    fn validate_view(&self, view: &Value) -> bool {
        view.get("marks").is_some_and(|m| m.is_array())
    }
}

/// Host-only counting unit over every event — state changes on each apply.
struct CountUnit;
impl SessionProjection for CountUnit {
    fn id(&self) -> &str {
        "test/count"
    }
    fn version(&self) -> u32 {
        1
    }
    fn initial_state(&self) -> Value {
        json!(0)
    }
    fn apply(&self, state: &Value, _event: &ProjectionEvent) -> Value {
        json!(state.as_u64().unwrap_or(0) + 1)
    }
}

/// Host-only unit whose initial state proves the exact inherited cut.
struct CutUnit;
impl SessionProjection for CutUnit {
    fn id(&self) -> &str {
        "test/cut"
    }
    fn version(&self) -> u32 {
        1
    }
    fn initial_state(&self) -> Value {
        json!(0)
    }
    fn init(&self, _header: &Value, inherited_event_count: SessionLogOffset) -> Value {
        json!(inherited_event_count)
    }
    fn apply(&self, state: &Value, _event: &ProjectionEvent) -> Value {
        state.clone()
    }
}

/// Unit whose wire opts out of Session summaries.
struct QuietMarksUnit;
impl SessionProjection for QuietMarksUnit {
    fn id(&self) -> &str {
        "test/quiet"
    }
    fn version(&self) -> u32 {
        1
    }
    fn initial_state(&self) -> Value {
        Value::Null
    }
    fn apply(&self, state: &Value, event: &ProjectionEvent) -> Value {
        if event.kind == "test/mark" {
            event.data.clone()
        } else {
            state.clone()
        }
    }
    fn has_wire_view(&self) -> bool {
        true
    }
    fn wire_view(&self, state: &Value) -> Option<Value> {
        Some(state.clone())
    }
    fn wire_summary(&self) -> bool {
        false
    }
}

fn registry() -> ProjectionRegistry {
    ProjectionRegistry::new()
}

fn ev(kind: &str, seq: u64, data: Value) -> ProjectionEvent {
    ProjectionEvent {
        kind: kind.to_owned(),
        seq,
        time: seq as i64,
        data,
        surface_op: None,
    }
}

#[test]
fn incremental_fold_skips_already_applied_seqs() {
    let proj = CountUnit;
    let mut cursor = ProjectionCursor {
        projection_id: proj.id().into(),
        version: proj.version(),
        next_seq: 0,
        state: proj.initial_state(),
    };
    let evs = vec![ev("turn/start", 0, json!({})), ev("turn/end", 1, json!({}))];
    advance_projection(&proj, &mut cursor, &evs);
    advance_projection(&proj, &mut cursor, &evs);
    assert_eq!(cursor.next_seq, 2);
    assert_eq!(cursor.state, json!(2));
}

#[test]
fn drives_a_registered_unit_over_committed_events_and_snapshots_the_current_value() {
    let registry = registry();
    let _handle = registry.register(Arc::new(MarksUnit)).unwrap();
    let session = MemorySession::new("s1");
    registry.notify_session_created(&session);
    let first = session.push("test/mark", json!({ "marks": ["a"] }));
    registry.drive(&session, &first).unwrap();
    let second = session.push("test/mark", json!({ "marks": ["b"] }));
    registry.drive(&session, &second).unwrap();
    let snapshot = registry.snapshot(&session, None).unwrap();
    assert_eq!(snapshot.as_of_seq, 1);
    assert_eq!(snapshot.values["test/marks"], json!({ "marks": ["b"] }));
    // Host-only units are absent from the client cut.
    assert!(!snapshot.values.contains_key("test/count"));
}

#[test]
fn builds_the_cell_lazily_from_the_full_log_for_a_unit_registered_after_events_flowed() {
    let registry = registry();
    let session = MemorySession::new("s1");
    session.push("test/mark", json!({ "marks": ["early"] }));
    let _handle = registry.register(Arc::new(MarksUnit)).unwrap();
    let snapshot = registry.snapshot(&session, None).unwrap();
    assert_eq!(snapshot.as_of_seq, 0);
    assert_eq!(snapshot.values["test/marks"], json!({ "marks": ["early"] }));
}

#[test]
fn serves_init_derived_state_and_asofseq_minus_one_for_an_empty_log() {
    let registry = registry();
    let _handle = registry.register(Arc::new(MarksUnit)).unwrap();
    let session = MemorySession::new("s1");
    let snapshot = registry.snapshot(&session, None).unwrap();
    assert_eq!(snapshot.as_of_seq, -1);
    assert_eq!(snapshot.values["test/marks"], json!({ "marks": [] }));
}

#[test]
fn notifies_on_changed_with_the_validated_view_and_the_causing_seq_and_skips_equal_states() {
    let registry = registry();
    let _handle = registry.register(Arc::new(MarksUnit)).unwrap();
    let hits = Arc::new(StdMutex::new(Vec::<(String, Value, u64)>::new()));
    let sink = hits.clone();
    registry.on_changed(move |_session, key, value, seq| {
        sink.lock()
            .unwrap()
            .push((key.to_owned(), value.clone(), seq));
    });
    let session = MemorySession::new("s1");
    registry.notify_session_created(&session);
    let mark = session.push("test/mark", json!({ "marks": ["x"] }));
    registry.drive(&session, &mark).unwrap();
    // An unrelated event produces an equal state: zero downstream work.
    let noise = session.push("turn/start", json!({}));
    registry.drive(&session, &noise).unwrap();
    let hits = hits.lock().unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].0, "test/marks");
    assert_eq!(hits[0].1, json!({ "marks": ["x"] }));
    assert_eq!(hits[0].2, 0);
}

#[test]
fn notifies_on_event_changed_once_per_event_with_every_changed_key() {
    let registry = registry();
    let _marks = registry.register(Arc::new(MarksUnit)).unwrap();
    let hits = Arc::new(StdMutex::new(Vec::<(ProjectionChanges, u64)>::new()));
    let sink = hits.clone();
    registry.on_event_changed(move |_session, changes, seq| {
        sink.lock().unwrap().push((changes.clone(), seq));
    });
    let session = MemorySession::new("s1");
    registry.notify_session_created(&session);
    let mark = session.push("test/mark", json!({ "marks": ["y"] }));
    registry.drive(&session, &mark).unwrap();
    let noise = session.push("turn/start", json!({}));
    registry.drive(&session, &noise).unwrap();
    let hits = hits.lock().unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].0.len(), 1);
    assert_eq!(hits[0].0[0].0, "test/marks");
    assert_eq!(hits[0].1, 0);
}

#[test]
fn does_not_compute_a_view_while_no_change_listener_exists() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct CountingViewUnit {
        calls: Arc<AtomicUsize>,
    }
    impl SessionProjection for CountingViewUnit {
        fn id(&self) -> &str {
            "test/counting-view"
        }
        fn version(&self) -> u32 {
            1
        }
        fn initial_state(&self) -> Value {
            json!(0)
        }
        fn apply(&self, state: &Value, event: &ProjectionEvent) -> Value {
            if event.kind == "turn/start" {
                json!(state.as_u64().unwrap_or(0) + 1)
            } else {
                state.clone()
            }
        }
        fn has_wire_view(&self) -> bool {
            true
        }
        fn wire_view(&self, state: &Value) -> Option<Value> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Some(state.clone())
        }
    }
    let calls = Arc::new(AtomicUsize::new(0));
    let registry = registry();
    let _handle = registry
        .register(Arc::new(CountingViewUnit {
            calls: calls.clone(),
        }))
        .unwrap();
    let session = MemorySession::new("s1");
    registry.notify_session_created(&session);
    let start = session.push("turn/start", json!({}));
    registry.drive(&session, &start).unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn publishes_the_first_view_after_an_unobserved_state_change() {
    let registry = registry();
    let _handle = registry.register(Arc::new(MarksUnit)).unwrap();
    let session = MemorySession::new("s1");
    registry.notify_session_created(&session);
    // State changes while unobserved: the cached comparison is dropped.
    let first = session.push("test/mark", json!({ "marks": ["unseen"] }));
    registry.drive(&session, &first).unwrap();
    let hits = Arc::new(StdMutex::new(Vec::<Value>::new()));
    let sink = hits.clone();
    registry.on_changed(move |_session, _key, value, _seq| {
        sink.lock().unwrap().push(value.clone());
    });
    let second = session.push("test/mark", json!({ "marks": ["seen"] }));
    registry.drive(&session, &second).unwrap();
    assert_eq!(hits.lock().unwrap().len(), 1);
}

#[test]
fn summary_keys_exclude_host_only_and_summary_false_units() {
    let registry = registry();
    let _marks = registry.register(Arc::new(MarksUnit)).unwrap();
    let _count = registry.register(Arc::new(CountUnit)).unwrap();
    let _quiet = registry.register(Arc::new(QuietMarksUnit)).unwrap();
    let keys = registry.summary_keys();
    assert!(keys.contains("test/marks"));
    assert!(!keys.contains("test/count"));
    assert!(!keys.contains("test/quiet"));
    // The cached set is stable across calls.
    assert_eq!(registry.summary_keys(), keys);
}

#[test]
fn duplicate_key_shares_one_unit_and_counts_references() {
    let registry = registry();
    let mut first = registry.register(Arc::new(MarksUnit)).unwrap();
    let mut second = registry.register(Arc::new(MarksUnit)).unwrap();
    assert!(registry.ids().contains(&"test/marks".to_owned()));
    first.dispose();
    // The first release leaves the unit live for the second registrant.
    assert!(registry.get("test/marks").is_some());
    second.dispose();
    // The final release removes live participation; the predecessor row stays.
    assert!(registry.get("test/marks").is_none());
    assert!(!registry.ids().contains(&"test/marks".to_owned()));
}

#[test]
fn duplicate_key_rejects_stateversion_mismatch_with_typescript_error_text() {
    struct MarksV2;
    impl SessionProjection for MarksV2 {
        fn id(&self) -> &str {
            "test/marks"
        }
        fn version(&self) -> u32 {
            2
        }
        fn initial_state(&self) -> Value {
            Value::Null
        }
        fn apply(&self, state: &Value, _event: &ProjectionEvent) -> Value {
            state.clone()
        }
    }
    let registry = registry();
    let _first = registry.register(Arc::new(MarksUnit)).unwrap();
    let error = registry.register(Arc::new(MarksV2)).err().unwrap();
    assert_eq!(
        error.0,
        "session projection key \"test/marks\" is already registered at stateVersion 1; refusing to share it with stateVersion 2"
    );
}

#[test]
fn duplicate_key_rejects_summary_mismatch() {
    struct LoudMarks;
    impl SessionProjection for LoudMarks {
        fn id(&self) -> &str {
            "test/quiet"
        }
        fn version(&self) -> u32 {
            1
        }
        fn initial_state(&self) -> Value {
            Value::Null
        }
        fn apply(&self, state: &Value, _event: &ProjectionEvent) -> Value {
            state.clone()
        }
        fn has_wire_view(&self) -> bool {
            true
        }
        fn wire_view(&self, state: &Value) -> Option<Value> {
            Some(state.clone())
        }
    }
    let registry = registry();
    let _first = registry.register(Arc::new(QuietMarksUnit)).unwrap();
    let error = registry.register(Arc::new(LoudMarks)).err().unwrap();
    assert_eq!(
        error.0,
        "session projection key \"test/quiet\" is already registered with summary=false; refusing to share it with summary=true"
    );
}

#[test]
fn handle_reads_survive_release_and_still_fold_new_events() {
    let registry = registry();
    let mut handle = registry.register(Arc::new(MarksUnit)).unwrap();
    let session = MemorySession::new("s1");
    registry.notify_session_created(&session);
    let first = session.push("test/mark", json!({ "marks": ["one"] }));
    registry.drive(&session, &first).unwrap();
    let state = handle.state_of(&session).unwrap();
    assert_eq!(state, json!({ "marks": ["one"] }));
    handle.dispose();
    // The registry-level read reports no value for a released key.
    assert!(registry.state_of(&session, "test/marks").unwrap().is_none());
    // A retained handle read advances the released cell over new events with
    // the original unit, and the checkpoint writer keeps that latest state.
    session.push("test/mark", json!({ "marks": ["two"] }));
    let state = handle.state_of(&session).unwrap();
    assert_eq!(state, json!({ "marks": ["two"] }));
    let checkpoint = registry.checkpoint(&session).unwrap();
    assert_eq!(checkpoint["test/marks"].val, json!({ "marks": ["two"] }));
}

#[test]
fn supplies_the_exact_inherited_cut_to_projection_initialization() {
    let registry = registry();
    let _handle = registry.register(Arc::new(CutUnit)).unwrap();
    let mut session = MemorySession::new("s1");
    session.inherited_event_count = 7;
    registry.notify_session_created(&session);
    let state = registry.state_of(&session, "test/cut").unwrap().unwrap();
    assert_eq!(state, json!(7));
}

#[test]
fn snapshot_key_selection_computes_only_selected_units() {
    let registry = registry();
    let _marks = registry.register(Arc::new(MarksUnit)).unwrap();
    let _quiet = registry.register(Arc::new(QuietMarksUnit)).unwrap();
    let session = MemorySession::new("s1");
    registry.notify_session_created(&session);
    let mut selected = BTreeSet::new();
    selected.insert("test/marks".to_owned());
    let snapshot = registry.snapshot(&session, Some(&selected)).unwrap();
    assert!(snapshot.values.contains_key("test/marks"));
    assert!(!snapshot.values.contains_key("test/quiet"));
}

#[test]
fn checkpoint_rows_carry_ver_seq_val_and_restore_floor_anchors_one_below() {
    let registry = registry();
    let _marks = registry.register(Arc::new(MarksUnit)).unwrap();
    let session = MemorySession::new("s1");
    registry.notify_session_created(&session);
    for seq in 0..3u64 {
        let event = session.push("test/mark", json!({ "marks": [seq.to_string()] }));
        registry.drive(&session, &event).unwrap();
    }
    let checkpoint = registry.checkpoint(&session).unwrap();
    let row = &checkpoint["test/marks"];
    assert_eq!(row.ver, 1);
    assert_eq!(row.seq, 2);
    assert_eq!(row.val, json!({ "marks": ["2"] }));
    // One below the watermark (row.seq + 1 = 3): the tail re-read proves the
    // stored log end, so the floor anchors at 2.
    assert_eq!(registry.restore_floor(&checkpoint), Some(2));
    // A missing or version-mismatched row pulls the floor to 0 — full refold.
    let mut stale = checkpoint.clone();
    stale.get_mut("test/marks").unwrap().ver = 99;
    assert_eq!(registry.restore_floor(&stale), Some(0));
    // No live units: no read needed at all.
    let empty = ProjectionRegistry::new();
    assert_eq!(empty.restore_floor(&checkpoint), None);
}

#[test]
fn view_checkpoint_serves_validated_views_without_log_reads() {
    let registry = registry();
    let _marks = registry.register(Arc::new(MarksUnit)).unwrap();
    let session = MemorySession::new("s1");
    registry.notify_session_created(&session);
    let event = session.push("test/mark", json!({ "marks": ["v"] }));
    registry.drive(&session, &event).unwrap();
    let checkpoint = registry.checkpoint(&session).unwrap();
    let views = registry.view_checkpoint(&checkpoint, None).unwrap();
    assert_eq!(views["test/marks"], json!({ "marks": ["v"] }));
    // A version-mismatched row leaves its key absent.
    let mut stale = checkpoint.clone();
    stale.get_mut("test/marks").unwrap().ver = 42;
    assert!(registry.view_checkpoint(&stale, None).unwrap().is_empty());
    // A malformed stored state is skipped like the zod parse failure.
    let mut bad = checkpoint.clone();
    bad.get_mut("test/marks").unwrap().val = json!("not-a-state");
    assert!(registry.view_checkpoint(&bad, None).unwrap().is_empty());
}

#[test]
fn restore_seeds_from_a_usable_row_and_refreshes_the_checkpoint() {
    let registry = registry();
    let _marks = registry.register(Arc::new(MarksUnit)).unwrap();
    let session = MemorySession::new("s1");
    registry.notify_session_created(&session);
    for seq in 0..4u64 {
        let event = session.push("test/mark", json!({ "marks": [seq.to_string()] }));
        registry.drive(&session, &event).unwrap();
    }
    // Checkpoint at seq 1, then cold-restore the tail [1, 4).
    let mut partial_checkpoint = ProjectionCheckpoint::new();
    partial_checkpoint.insert(
        "test/marks".to_owned(),
        ProjectionCheckpointRow {
            ver: 1,
            seq: 1,
            val: json!({ "marks": ["1"] }),
        },
    );
    let floor = registry.restore_floor(&partial_checkpoint).unwrap();
    assert_eq!(floor, 1);
    let tail = session.events_from(floor);
    let (snapshot, refreshed) = registry
        .restore(&partial_checkpoint, &tail, floor, &session.header(), 0)
        .unwrap();
    assert_eq!(snapshot.as_of_seq, 3);
    assert_eq!(snapshot.values["test/marks"], json!({ "marks": ["3"] }));
    assert_eq!(refreshed["test/marks"].seq, 3);
    assert_eq!(refreshed["test/marks"].val, json!({ "marks": ["3"] }));
}

#[test]
fn restore_rejects_an_unusable_row_when_base_seq_is_positive() {
    let registry = registry();
    let _marks = registry.register(Arc::new(MarksUnit)).unwrap();
    let empty = ProjectionCheckpoint::new();
    let error = registry.restore(&empty, &[], 3, &json!({}), 0).unwrap_err();
    assert_eq!(
        error.0,
        "session projection \"test/marks\" cannot restore from seq 3: its checkpoint row is missing, version-mismatched, or beyond the supplied log end; re-read from seq 0"
    );
}

#[test]
fn restore_rejects_a_gap_in_the_supplied_tail() {
    let registry = registry();
    let _marks = registry.register(Arc::new(MarksUnit)).unwrap();
    let events = vec![
        ev("test/mark", 0, json!({ "marks": [] })),
        ev("test/mark", 2, json!({ "marks": [] })),
    ];
    let error = registry
        .restore(&ProjectionCheckpoint::new(), &events, 0, &json!({}), 0)
        .err()
        .unwrap();
    assert_eq!(
        error.0,
        "session projection \"test/marks\" cannot restore across missing seq 1"
    );
}

#[test]
fn hydrate_installs_restored_cells_that_live_reads_reuse() {
    let registry = registry();
    let _marks = registry.register(Arc::new(MarksUnit)).unwrap();
    let session = MemorySession::new("s1");
    for seq in 0..3u64 {
        session.push("test/mark", json!({ "marks": [seq.to_string()] }));
    }
    let events = session.events_from(0);
    let snapshot = registry
        .hydrate(&session, &ProjectionCheckpoint::new(), &events, 0)
        .unwrap();
    assert_eq!(snapshot.as_of_seq, 2);
    assert_eq!(snapshot.values["test/marks"], json!({ "marks": ["2"] }));
    // A repeat hydrate of the exact cut serves the installed cells.
    let again = registry
        .hydrate(&session, &ProjectionCheckpoint::new(), &events, 0)
        .unwrap();
    assert_eq!(again, snapshot);
    // The live snapshot read reuses the hydrated cells without refolding.
    let live = registry.snapshot(&session, None).unwrap();
    assert_eq!(live.values["test/marks"], json!({ "marks": ["2"] }));
}

#[test]
fn cached_snapshot_reflects_only_materialized_cells() {
    let registry = registry();
    let _marks = registry.register(Arc::new(MarksUnit)).unwrap();
    let session = MemorySession::new("s1");
    // Nothing materialized yet: no cached cut exists.
    assert!(registry.cached_snapshot(&session, None).unwrap().is_none());
    let event = session.push("test/mark", json!({ "marks": ["c"] }));
    registry.drive(&session, &event).unwrap();
    let cached = registry.cached_snapshot(&session, None).unwrap().unwrap();
    assert_eq!(cached.as_of_seq, 0);
    assert_eq!(cached.values["test/marks"], json!({ "marks": ["c"] }));
}

#[test]
fn checkpoint_includes_released_predecessor_cells_but_restore_omits_them() {
    let registry = registry();
    let session = MemorySession::new("s1");
    {
        let handle = registry.register(Arc::new(MarksUnit)).unwrap();
        registry.notify_session_created(&session);
        let event = session.push("test/mark", json!({ "marks": ["kept"] }));
        registry.drive(&session, &event).unwrap();
        assert!(handle.state_of(&session).is_ok());
        let mut handle = handle;
        handle.dispose();
    }
    let checkpoint = registry.checkpoint(&session).unwrap();
    assert_eq!(checkpoint["test/marks"].val, json!({ "marks": ["kept"] }));
    // A released unit is not part of a cold restore: no rows, no values.
    let events = session.events_from(0);
    let (snapshot, refreshed) = registry
        .restore(&checkpoint, &events, 0, &session.header(), 0)
        .unwrap();
    assert!(snapshot.values.is_empty());
    assert!(refreshed.is_empty());
}

#[test]
fn drop_session_clears_watermark_cells() {
    let registry = registry();
    let _marks = registry.register(Arc::new(MarksUnit)).unwrap();
    let session = MemorySession::new("s1");
    registry.notify_session_created(&session);
    let event = session.push("test/mark", json!({ "marks": ["d"] }));
    registry.drive(&session, &event).unwrap();
    registry.drop_session("s1");
    assert!(registry.cached_snapshot(&session, None).unwrap().is_none());
}

#[test]
fn listeners_unsubscribe_by_token() {
    let registry = registry();
    let _marks = registry.register(Arc::new(MarksUnit)).unwrap();
    let hits = Arc::new(StdMutex::new(0usize));
    let sink = hits.clone();
    let token = registry.on_changed(move |_s, _k, _v, _seq| {
        *sink.lock().unwrap() += 1;
    });
    let session = MemorySession::new("s1");
    registry.notify_session_created(&session);
    let first = session.push("test/mark", json!({ "marks": ["1"] }));
    registry.drive(&session, &first).unwrap();
    assert_eq!(*hits.lock().unwrap(), 1);
    registry.remove_on_changed(token);
    let second = session.push("test/mark", json!({ "marks": ["2"] }));
    registry.drive(&session, &second).unwrap();
    assert_eq!(*hits.lock().unwrap(), 1);
}

#[test]
fn cursor_before_zero_is_minus_one() {
    assert_eq!(cursor_before(0), -1);
    assert_eq!(cursor_before(5), 4);
}
