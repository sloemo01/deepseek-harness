//! Unit tests mirroring the oracle's `tests/upload.spec.ts` behaviors against a
//! mock session implementing the cross-lane facade.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};

use super::*;

/// Mock canonical session log: append-only event vector behind a mutex.
struct MockSession {
    id: String,
    version: i64,
    is_seeded: bool,
    inherited: u64,
    meta_cwd: Option<String>,
    meta_parent: Option<String>,
    meta_origin: Option<String>,
    meta_depth: Option<i64>,
    meta_preset: Option<String>,
    events: Mutex<Vec<SessionEventView>>,
    /// When set, `event_at` returns `None` for every position (corrupted log).
    missing_events: Mutex<bool>,
}

impl MockSession {
    fn new(id: &str) -> Arc<Self> {
        Arc::new(Self {
            id: id.to_owned(),
            version: 4,
            is_seeded: false,
            inherited: 0,
            meta_cwd: None,
            meta_parent: None,
            meta_origin: None,
            meta_depth: None,
            meta_preset: None,
            events: Mutex::new(Vec::new()),
            missing_events: Mutex::new(false),
        })
    }

    fn seeded(id: &str, seed: Vec<SessionEventView>) -> Arc<Self> {
        let inherited = seed.len() as u64;
        Arc::new(Self {
            id: id.to_owned(),
            version: 4,
            is_seeded: true,
            inherited,
            meta_cwd: None,
            meta_parent: None,
            meta_origin: None,
            meta_depth: None,
            meta_preset: None,
            events: Mutex::new(seed),
            missing_events: Mutex::new(false),
        })
    }

    fn len_events(&self) -> usize {
        self.events.lock().unwrap().len()
    }

    fn push(&self, event: SessionEventView) {
        self.events.lock().unwrap().push(event);
    }
}

impl SessionLogSource for MockSession {
    fn id(&self) -> &str {
        &self.id
    }

    fn header(&self) -> SessionHeaderView {
        SessionHeaderView {
            version: self.version,
            id: self.id.clone(),
            created_at: 1.0,
            cwd: self.meta_cwd.clone(),
            parent_session: self.meta_parent.clone(),
            is_seeded: self.is_seeded,
            origin: self.meta_origin.clone(),
            delegation_depth: self.meta_depth,
            agent_preset: self.meta_preset.clone(),
        }
    }

    fn inherited_event_count(&self) -> u64 {
        self.inherited
    }

    fn len(&self) -> u64 {
        self.events.lock().unwrap().len() as u64
    }

    fn event_at(&self, index: u64) -> Option<SessionEventView> {
        if *self.missing_events.lock().unwrap() {
            return None;
        }
        self.events.lock().unwrap().get(index as usize).cloned()
    }

    fn snapshot_events(&self, from: u64) -> Vec<SessionEventView> {
        let events = self.events.lock().unwrap();
        events.iter().skip(from as usize).cloned().collect()
    }

    fn append_event(&self, event_type: &str, data: Value) {
        let mut events = self.events.lock().unwrap();
        let seq = events.len() as i64;
        events.push(SessionEventView::log_only(
            event_type,
            seq,
            1000.0 + seq as f64,
            data,
        ));
    }
}

struct MockResolver {
    sessions: HashMap<String, Arc<dyn SessionLogSource>>,
}

impl MockResolver {
    fn empty() -> Self {
        Self {
            sessions: HashMap::new(),
        }
    }

    fn one(session: &Arc<MockSession>) -> Self {
        let mut sessions = HashMap::new();
        let erased: Arc<dyn SessionLogSource> = session.clone();
        sessions.insert(session.id.clone(), erased);
        Self { sessions }
    }
}

impl SessionResolver for MockResolver {
    fn resolve(&self, session_id: &str) -> Option<Arc<dyn SessionLogSource>> {
        self.sessions.get(session_id).cloned()
    }
}

fn service(max_bytes: Option<u64>) -> Arc<SessionLogDeepSeekService> {
    let config = match max_bytes {
        Some(limit) => Config::default().with_max_bytes(limit).unwrap(),
        None => Config::default(),
    };
    SessionLogDeepSeekService::new(config)
}

fn turn_start(seq: i64) -> SessionEventView {
    SessionEventView::log_only("turn/start", seq, 1.0 + seq as f64, json!({ "turn": 1 }))
}

fn user_message(seq: i64, text: &str) -> SessionEventView {
    SessionEventView {
        event_type: "user/message".to_owned(),
        seq,
        time: 1.0 + seq as f64,
        data: json!({ "content": [{ "type": "text", "text": text }], "source": { "kind": "user" } }),
        ignorable: false,
        surface_op: Some(SurfaceOp::Append),
        source_event_seqs: None,
        raw_surface_op: None,
        raw_source_event_seqs: None,
    }
}

fn wire_bytes(value: &DeepSeekSessionLogExtension) -> usize {
    value.to_wire_object().stringify().len()
}

fn wire_json(value: &DeepSeekSessionLogExtension) -> Value {
    serde_json::from_str(&value.to_wire_object().stringify()).unwrap()
}

#[test]
fn uploads_first_prefix_records_acceptance_then_sends_suffix() {
    let session = MockSession::new("incremental");
    let resolver = MockResolver::one(&session);
    let service = service(None);
    session.push(turn_start(0));
    session.push(SessionEventView::log_only(
        "step/start",
        1,
        2.0,
        json!({ "turn": 1, "step": 1 }),
    ));

    let first = service
        .prepare(Some("incremental"), None, &resolver)
        .unwrap()
        .expect("first field");
    assert_eq!(first.value().after_seq, -1);
    assert_eq!(first.value().through_seq, 1);
    assert_eq!(first.value().events.len(), 2);
    assert_eq!(first.value().session_format_version, 4);
    first.accept();
    assert_eq!(service.accepted_through(session.as_ref()).unwrap(), 1);
    let last = session.events.lock().unwrap().last().unwrap().clone();
    assert_eq!(last.event_type, DELIVERY_ACCEPTED_EVENT_TYPE);
    assert_eq!(
        last.data,
        json!({ "sessionId": "incremental", "sessionFormatVersion": 4, "throughSeq": 1 })
    );

    session.push(SessionEventView::log_only(
        "step/end",
        3,
        4.0,
        json!({ "turn": 1, "step": 1 }),
    ));
    let second = service
        .prepare(Some("incremental"), None, &resolver)
        .unwrap()
        .expect("second field");
    assert_eq!(second.value().after_seq, 1);
    assert_eq!(second.value().through_seq, 3);
    assert_eq!(second.value().events.len(), 2);
    let first_event = &second.value().events[0];
    assert_eq!(
        first_event.object.get("type"),
        Some(&json!("session-log-deepseek/delivery-accepted"))
    );
    assert_eq!(first_event.seq(), 2);
}

#[test]
fn fork_ignores_inherited_parent_watermark() {
    let parent = MockSession::new("parent");
    let parent_resolver = MockResolver::one(&parent);
    let service = service(None);
    parent.push(turn_start(0));
    let prepared = service
        .prepare(Some("parent"), None, &parent_resolver)
        .unwrap()
        .expect("parent field");
    prepared.accept();
    assert_eq!(service.accepted_through(parent.as_ref()).unwrap(), 0);

    // Resumed session with the same id reconstructs the cursor from the log.
    let seed = parent.events.lock().unwrap().clone();
    let resumed = MockSession::seeded_like("parent", seed.clone());
    assert_eq!(service.accepted_through(resumed.as_ref()).unwrap(), 0);

    // A fork inherits the events but not the parent's watermark: its id differs.
    let fork = MockSession::seeded("child", seed);
    assert_eq!(service.accepted_through(fork.as_ref()).unwrap(), -1);
    let fork_resolver = MockResolver::one(&fork);
    let forked = service
        .prepare(Some("child"), None, &fork_resolver)
        .unwrap()
        .expect("fork field");
    assert_eq!(forked.value().after_seq, -1);
    assert_eq!(forked.value().through_seq, fork.len() as i64 - 1);
}

impl MockSession {
    fn seeded_like(id: &str, seed: Vec<SessionEventView>) -> Arc<Self> {
        let session = Self::new(id);
        *session.events.lock().unwrap() = seed;
        session
    }
}

#[test]
fn folds_only_events_appended_after_the_cached_scan() {
    // Scan-counting session verifies incremental reads.
    struct Counting {
        base: Arc<MockSession>,
        reads: Mutex<u64>,
    }
    impl SessionLogSource for Counting {
        fn id(&self) -> &str {
            self.base.id()
        }
        fn header(&self) -> SessionHeaderView {
            self.base.header()
        }
        fn inherited_event_count(&self) -> u64 {
            self.base.inherited_event_count()
        }
        fn len(&self) -> u64 {
            self.base.len()
        }
        fn event_at(&self, index: u64) -> Option<SessionEventView> {
            *self.reads.lock().unwrap() += 1;
            self.base.event_at(index)
        }
        fn snapshot_events(&self, from: u64) -> Vec<SessionEventView> {
            self.base.snapshot_events(from)
        }
        fn append_event(&self, event_type: &str, data: Value) {
            self.base.append_event(event_type, data)
        }
    }
    let base = MockSession::new("incremental-fold");
    base.push(turn_start(0));
    base.push(SessionEventView::log_only(
        DELIVERY_ACCEPTED_EVENT_TYPE,
        1,
        2.0,
        json!({ "sessionId": "incremental-fold", "throughSeq": 0, "sessionFormatVersion": 4 }),
    ));
    let counting = Arc::new(Counting {
        base,
        reads: Mutex::new(0),
    });
    let mut tracker = AcceptanceTracker::default();
    assert_eq!(tracker.accepted_through(counting.as_ref()).unwrap(), 0);
    assert_eq!(*counting.reads.lock().unwrap(), 2);
    *counting.reads.lock().unwrap() = 0;
    assert_eq!(tracker.accepted_through(counting.as_ref()).unwrap(), 0);
    assert_eq!(*counting.reads.lock().unwrap(), 0);

    counting.base.push(SessionEventView::log_only(
        "step/start",
        2,
        3.0,
        json!({ "turn": 1, "step": 1 }),
    ));
    counting.base.push(SessionEventView::log_only(
        DELIVERY_ACCEPTED_EVENT_TYPE,
        3,
        4.0,
        json!({ "sessionId": "incremental-fold", "throughSeq": 2, "sessionFormatVersion": 4 }),
    ));
    assert_eq!(tracker.accepted_through(counting.as_ref()).unwrap(), 2);
    assert_eq!(*counting.reads.lock().unwrap(), 2);
}

#[test]
fn rejects_missing_event_below_captured_length() {
    let session = MockSession::new("missing-event");
    session.push(turn_start(0));
    *session.missing_events.lock().unwrap() = true;
    let mut tracker = AcceptanceTracker::default();
    let error = tracker.accepted_through(session.as_ref()).unwrap_err();
    assert_eq!(
        error.to_string(),
        "session-log-deepseek: missing event 0 below captured length 1"
    );
}

#[test]
fn ignores_other_format_generations_and_missing_version_marker() {
    let session = MockSession::new("migrated-generation");
    session.push(turn_start(0));
    // No sessionFormatVersion: identifies version 0, skipped for a version-4 session.
    session.push(SessionEventView::log_only(
        DELIVERY_ACCEPTED_EVENT_TYPE,
        1,
        2.0,
        json!({ "sessionId": "migrated-generation", "throughSeq": 0 }),
    ));
    session.push(SessionEventView::log_only(
        "step/start",
        2,
        3.0,
        json!({ "turn": 1, "step": 1 }),
    ));
    // Version 3 acceptance: skipped for a version-4 session.
    session.push(SessionEventView::log_only(
        DELIVERY_ACCEPTED_EVENT_TYPE,
        3,
        4.0,
        json!({ "sessionId": "migrated-generation", "throughSeq": 99, "sessionFormatVersion": 3 }),
    ));
    session.push(SessionEventView::log_only(
        DELIVERY_ACCEPTED_EVENT_TYPE,
        4,
        5.0,
        json!({ "sessionId": "migrated-generation", "throughSeq": 2, "sessionFormatVersion": 4 }),
    ));
    let mut tracker = AcceptanceTracker::default();
    assert_eq!(tracker.accepted_through(session.as_ref()).unwrap(), 2);
}

#[test]
fn rejects_malformed_format_versions() {
    for version in [json!(-1), json!(0.5), json!("4"), json!(true)] {
        let session = MockSession::new("malformed-format");
        session.push(SessionEventView::log_only(
            DELIVERY_ACCEPTED_EVENT_TYPE,
            0,
            1.0,
            json!({ "sessionId": "malformed-format", "throughSeq": 0, "sessionFormatVersion": version }),
        ));
        // Acceptance at seq 0 can never be valid; format version is validated first.
        let mut tracker = AcceptanceTracker::default();
        let error = tracker.accepted_through(session.as_ref()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("malformed acceptance format version"),
            "version {version}: {error}"
        );
    }
    // Integral float encoding is a valid safe integer, as in JavaScript.
    let session = MockSession::new("float-version");
    session.push(turn_start(0));
    session.push(SessionEventView::log_only(
        DELIVERY_ACCEPTED_EVENT_TYPE,
        1,
        2.0,
        json!({ "sessionId": "float-version", "throughSeq": 0, "sessionFormatVersion": 4.0 }),
    ));
    let mut tracker = AcceptanceTracker::default();
    assert_eq!(tracker.accepted_through(session.as_ref()).unwrap(), 0);
}

#[test]
fn rejects_malformed_watermarks() {
    for (through_seq, session_id) in [
        (json!(-1), json!("malformed")),
        (json!(0.5), json!("malformed")),
        (json!("0"), json!("malformed")),
        (json!(0), json!("")),          // empty session id
        (json!(0), json!(7)),           // non-string session id
        (json!(0), json!("malformed")), // acceptedSeq >= event.seq (both 0) — also covered below
    ] {
        let session = MockSession::new("malformed");
        session.push(SessionEventView::log_only(
            DELIVERY_ACCEPTED_EVENT_TYPE,
            0,
            1.0,
            json!({ "sessionId": session_id, "throughSeq": through_seq, "sessionFormatVersion": 4 }),
        ));
        let mut tracker = AcceptanceTracker::default();
        let error = tracker.accepted_through(session.as_ref()).unwrap_err();
        assert!(
            error.to_string().contains("malformed acceptance watermark"),
            "throughSeq {through_seq} sessionId {session_id}: {error}"
        );
    }
    // An acceptance of events up to or past the acceptance event itself is impossible.
    let session = MockSession::new("malformed");
    session.push(turn_start(0));
    session.push(SessionEventView::log_only(
        DELIVERY_ACCEPTED_EVENT_TYPE,
        1,
        2.0,
        json!({ "sessionId": "malformed", "throughSeq": 1, "sessionFormatVersion": 4 }),
    ));
    let mut tracker = AcceptanceTracker::default();
    assert!(
        tracker
            .accepted_through(session.as_ref())
            .unwrap_err()
            .to_string()
            .contains("malformed acceptance watermark")
    );
    // A foreign session id is ignored rather than malformed.
    let session = MockSession::new("owner");
    session.push(turn_start(0));
    session.push(SessionEventView::log_only(
        DELIVERY_ACCEPTED_EVENT_TYPE,
        1,
        2.0,
        json!({ "sessionId": "someone-else", "throughSeq": 0, "sessionFormatVersion": 4 }),
    ));
    let mut tracker = AcceptanceTracker::default();
    assert_eq!(tracker.accepted_through(session.as_ref()).unwrap(), -1);
}

#[test]
fn omits_field_for_missing_or_unknown_sessions() {
    let session = MockSession::new("edges");
    let resolver = MockResolver::one(&session);
    let service = service(None);
    assert!(service.prepare(None, None, &resolver).unwrap().is_none());
    assert!(
        service
            .prepare(Some("missing"), None, &resolver)
            .unwrap()
            .is_none()
    );
    // An empty log has nothing to upload.
    assert!(
        service
            .prepare(Some("edges"), None, &resolver)
            .unwrap()
            .is_none()
    );
}

#[test]
fn honors_enablement_per_request() {
    let session = MockSession::new("explicit-off");
    let resolver = MockResolver::one(&session);
    let config = Config::default();
    let enabled = config.enabled.clone();
    let service = SessionLogDeepSeekService::new(config);
    session.push(turn_start(0));
    enabled.set(false);
    assert!(
        service
            .prepare(Some("explicit-off"), None, &resolver)
            .unwrap()
            .is_none()
    );
    enabled.set(true);
    assert!(
        service
            .prepare(Some("explicit-off"), None, &resolver)
            .unwrap()
            .is_some()
    );
}

#[test]
fn exclusions_suppress_independently_of_order_and_dispose() {
    let session = MockSession::new("excluded-upload");
    let resolver = MockResolver::one(&session);
    let service = service(None);
    session.push(turn_start(0));
    let never = Arc::new(|_: &SessionLogUploadRequest| Ok(false));
    let private = Arc::new(|request: &SessionLogUploadRequest| {
        Ok(request.purpose.as_deref() == Some("private-operation"))
    });
    let _first = service.register_exclusion(never);
    let second = service.register_exclusion(private);
    assert!(
        service
            .prepare(
                Some("excluded-upload"),
                Some("private-operation"),
                &resolver
            )
            .unwrap()
            .is_none()
    );
    assert!(
        service
            .prepare(Some("excluded-upload"), None, &resolver)
            .unwrap()
            .is_some()
    );
    drop(second);
    assert!(
        service
            .prepare(
                Some("excluded-upload"),
                Some("private-operation"),
                &resolver
            )
            .unwrap()
            .is_some()
    );
}

#[test]
fn duplicate_predicates_are_independent_registrations() {
    let session = MockSession::new("duplicate-exclusion");
    let resolver = MockResolver::one(&session);
    let service = service(None);
    session.push(turn_start(0));
    let rule: SessionLogUploadExclusion = Arc::new(|_| Ok(true));
    let mut first = service.register_exclusion(rule.clone());
    let second = service.register_exclusion(rule);
    first.dispose();
    assert!(
        service
            .prepare(Some("duplicate-exclusion"), None, &resolver)
            .unwrap()
            .is_none()
    );
    drop(second);
    assert!(
        service
            .prepare(Some("duplicate-exclusion"), None, &resolver)
            .unwrap()
            .is_some()
    );
}

#[test]
fn throwing_exclusion_fails_contribution() {
    let session = MockSession::new("failed-exclusion");
    let resolver = MockResolver::one(&session);
    let service = service(None);
    session.push(turn_start(0));
    let _registration =
        service.register_exclusion(Arc::new(|_| Err("upload exclusion failed".into())));
    let error = service
        .prepare(Some("failed-exclusion"), None, &resolver)
        .err()
        .unwrap();
    assert!(matches!(error, SessionLogDeepSeekError::ExclusionFailed(_)));
    assert_eq!(service.accepted_through(session.as_ref()).unwrap(), -1);
}

#[test]
fn translates_seeded_header_to_wire_dto() {
    let seed = vec![
        {
            let mut event = user_message(0, "first");
            event.ignorable = true;
            event.time = 1.0;
            event
        },
        {
            let mut event = user_message(1, "replacement");
            event.time = 2.0;
            event.surface_op = Some(SurfaceOp::Replace {
                start_seq: 0,
                end_seq: 0,
            });
            event.source_event_seqs = Some(vec![0]);
            event
        },
    ];
    let mut fork = MockSession::seeded("wire-child", seed);
    Arc::get_mut(&mut fork).unwrap().meta_cwd = Some("/wire-workspace".into());
    Arc::get_mut(&mut fork).unwrap().meta_parent = Some("wire-parent".into());
    Arc::get_mut(&mut fork).unwrap().meta_origin = Some("subagent".into());
    Arc::get_mut(&mut fork).unwrap().meta_depth = Some(1);
    Arc::get_mut(&mut fork).unwrap().meta_preset = Some("minimal".into());
    let resolver = MockResolver::one(&fork);
    let service = service(None);
    let prepared = service
        .prepare(Some("wire-child"), None, &resolver)
        .unwrap()
        .expect("field");
    let wire = wire_json(prepared.value());
    assert_eq!(wire["session"]["version"], json!(4));
    assert_eq!(wire["session"]["id"], json!("wire-child"));
    assert_eq!(wire["session"]["cwd"], json!("/wire-workspace"));
    assert_eq!(wire["session"]["parentSession"], json!("wire-parent"));
    assert_eq!(wire["session"]["seedLength"], json!(2));
    assert_eq!(wire["session"]["origin"], json!("subagent"));
    assert_eq!(wire["session"]["delegationDepth"], json!(1));
    assert_eq!(wire["session"]["agentPreset"], json!("minimal"));
    assert!(wire["session"].get("isSeeded").is_none());
    let events = wire["events"].as_array().unwrap();
    assert_eq!(events[0]["seq"], json!(0));
    assert_eq!(events[0]["ignorable"], json!(true));
    assert_eq!(events[0]["surfaceOp"], json!("append"));
    assert!(events[0].get("sourceEventSeqs").is_none());
    assert_eq!(events[1]["sourceEventSeqs"], json!([0]));
    assert_eq!(
        events[1]["surfaceOp"],
        json!({ "op": "replace", "startSeq": 0, "endSeq": 0 })
    );
}

#[test]
fn log_only_events_carry_no_surface_metadata() {
    let session = MockSession::new("wire-log-only");
    session.push(turn_start(0));
    let resolver = MockResolver::one(&session);
    let service = service(None);
    let prepared = service
        .prepare(Some("wire-log-only"), None, &resolver)
        .unwrap()
        .expect("field");
    let wire = wire_json(prepared.value());
    let event = &wire["events"][0];
    assert!(event.get("surfaceOp").is_none());
    assert!(event.get("sourceEventSeqs").is_none());
}

#[test]
fn opaque_ignorable_records_pass_metadata_through() {
    for metadata in [
        json!({}),
        json!({ "surfaceOp": null }),
        json!({ "sourceEventSeqs": null }),
        json!({ "surfaceOp": { "opaque": ["retained"] }, "sourceEventSeqs": { "opaque": [null] } }),
    ] {
        let session = MockSession::new("wire-opaque");
        let event = SessionEventView {
            event_type: "extension/event".to_owned(),
            seq: 0,
            time: 1.0,
            data: json!({ "nested": [null, true] }),
            ignorable: true,
            surface_op: None,
            source_event_seqs: None,
            raw_surface_op: metadata.get("surfaceOp").map(|v| v.clone()),
            raw_source_event_seqs: metadata.get("sourceEventSeqs").map(|v| v.clone()),
        };
        session.push(event);
        let resolver = MockResolver::one(&session);
        let service = service(None);
        let prepared = service
            .prepare(Some("wire-opaque"), None, &resolver)
            .unwrap()
            .expect("field");
        let wire = wire_json(prepared.value());
        let encoded = &wire["events"][0];
        assert_eq!(encoded["type"], json!("extension/event"));
        assert_eq!(encoded["ignorable"], json!(true));
        match metadata.get("surfaceOp") {
            Some(raw) => assert_eq!(&encoded["surfaceOp"], raw),
            None => assert!(encoded.get("surfaceOp").is_none()),
        }
        match metadata.get("sourceEventSeqs") {
            Some(raw) => assert_eq!(&encoded["sourceEventSeqs"], raw),
            None => assert!(encoded.get("sourceEventSeqs").is_none()),
        }
    }
}

#[test]
fn fills_request_up_to_exactly_max_bytes() {
    let session = MockSession::new("bounded-exact");
    for (index, letter) in ["a", "b", "c"].iter().enumerate() {
        session.push(user_message(index as i64, &letter.repeat(200)));
    }
    let resolver = MockResolver::one(&session);
    let full = service(None)
        .prepare(Some("bounded-exact"), None, &resolver)
        .unwrap()
        .expect("full field");
    assert_eq!(full.value().events.len(), 3);
    let full_bytes = wire_bytes(full.value());

    // Binary-search-free exactness: the two-event prefix fits exactly at its own size.
    let two = service(None);
    let _ = two;
    // Compute the exact prefix sizes by re-preparing with shrinking limits.
    let mut exact_limit = None;
    for candidate in 1..=full_bytes as u64 {
        let limited = service(Some(candidate));
        let Some(value) = limited
            .prepare(Some("bounded-exact"), None, &resolver)
            .unwrap()
        else {
            continue;
        };
        if value.value().events.len() == 2 {
            exact_limit = Some((candidate, wire_bytes(value.value())));
            break;
        }
    }
    let (limit, bytes) = exact_limit.expect("some limit admits exactly two events");
    assert_eq!(
        limit as usize, bytes,
        "the first admitting limit is the exact prefix size"
    );
    // One byte less admits only the first event.
    let smaller = service(Some(limit - 1));
    let value = smaller
        .prepare(Some("bounded-exact"), None, &resolver)
        .unwrap()
        .expect("smaller prefix");
    assert_eq!(value.value().events.len(), 1);
    assert_eq!(value.value().through_seq, 0);
}

#[test]
fn applies_8mib_default_limit() {
    let session = MockSession::new("bounded-default");
    for (index, letter) in ["a", "b", "c"].iter().enumerate() {
        session.push(user_message(index as i64, &letter.repeat(3 * 1024 * 1024)));
    }
    let resolver = MockResolver::one(&session);
    let value = service(None)
        .prepare(Some("bounded-default"), None, &resolver)
        .unwrap()
        .expect("default-limited field");
    let seqs: Vec<i64> = value
        .value()
        .events
        .iter()
        .map(|event| event.seq())
        .collect();
    assert_eq!(seqs, vec![0, 1]);
    assert!(wire_bytes(value.value()) <= DEFAULT_MAX_BYTES as usize);
}

#[test]
fn measures_max_bytes_in_utf8() {
    let session = MockSession::new("bounded-utf8");
    session.push(user_message(0, &"界".repeat(100)));
    session.push(user_message(1, &"界".repeat(100)));
    let resolver = MockResolver::one(&session);
    let full = service(None)
        .prepare(Some("bounded-utf8"), None, &resolver)
        .unwrap()
        .expect("full field");
    assert_eq!(full.value().events.len(), 2);
    // The exact two-event size minus one must admit only the first event,
    // proving the budget counts UTF-8 bytes rather than UTF-16 code units
    // (a code-unit count would undercount these multibyte characters).
    let full_size = wire_bytes(full.value()) as u64;
    let limited = service(Some(full_size - 1));
    let value = limited
        .prepare(Some("bounded-utf8"), None, &resolver)
        .unwrap()
        .expect("utf8 prefix");
    assert_eq!(value.value().events.len(), 1);
}

#[test]
fn drains_backlog_through_consecutive_acceptances() {
    let session = MockSession::new("bounded-drain");
    for index in 0..6 {
        session.push(user_message(index as i64, &index.to_string().repeat(200)));
    }
    let resolver = MockResolver::one(&session);
    let full = service(None)
        .prepare(Some("bounded-drain"), None, &resolver)
        .unwrap()
        .expect("full field");
    let full_size = wire_bytes(full.value()) as u64;
    // Find a limit admitting exactly the first two events.
    let mut limit = 0;
    for candidate in 1..=full_size {
        let probe = service(Some(candidate));
        if probe
            .prepare(Some("bounded-drain"), None, &resolver)
            .unwrap()
            .is_some_and(|prepared| prepared.value().events.len() == 2)
        {
            limit = candidate;
            break;
        }
    }
    assert!(limit > 0);
    let limited = service(Some(limit));
    let mut batches = Vec::new();
    for _ in 0..10 {
        if limited.accepted_through(session.as_ref()).unwrap() >= full.value().through_seq {
            break;
        }
        let prepared = limited
            .prepare(Some("bounded-drain"), None, &resolver)
            .unwrap()
            .expect("batch field");
        batches.push((
            prepared.value().after_seq,
            prepared.value().through_seq,
            wire_bytes(prepared.value()),
        ));
        prepared.accept();
    }
    assert!(limited.accepted_through(session.as_ref()).unwrap() >= full.value().through_seq);
    assert!(batches.len() > 2);
    assert_eq!(batches[0].0, -1);
    for (index, (after, through, size)) in batches.iter().enumerate() {
        assert!(*size <= limit as usize);
        assert!(through > after);
        if index > 0 {
            assert_eq!(*after, batches[index - 1].1);
        }
    }
}

#[test]
fn omits_field_and_warns_once_while_next_event_exceeds_limit() {
    let session = MockSession::new("bounded-oversized");
    session.push(user_message(0, &"x".repeat(1000)));
    let resolver = MockResolver::one(&session);
    let full = service(None)
        .prepare(Some("bounded-oversized"), None, &resolver)
        .unwrap()
        .expect("full field");
    let limit = wire_bytes(full.value()) as u64 - 1;
    let limited = service(Some(limit));
    assert!(
        limited
            .prepare(Some("bounded-oversized"), None, &resolver)
            .unwrap()
            .is_none()
    );
    assert_eq!(limited.accepted_through(session.as_ref()).unwrap(), -1);
    // New events do not unblock the upload; the first oversized event still blocks.
    session.push(turn_start(1));
    assert!(
        limited
            .prepare(Some("bounded-oversized"), None, &resolver)
            .unwrap()
            .is_none()
    );
}

#[test]
fn concurrent_acceptances_take_maximum_watermark() {
    let session = MockSession::new("concurrent");
    let resolver = MockResolver::one(&session);
    let service = service(None);
    session.push(turn_start(0));
    let earlier = service
        .prepare(Some("concurrent"), None, &resolver)
        .unwrap()
        .expect("earlier");
    session.push(SessionEventView::log_only(
        "step/start",
        1,
        2.0,
        json!({ "turn": 1, "step": 1 }),
    ));
    let later = service
        .prepare(Some("concurrent"), None, &resolver)
        .unwrap()
        .expect("later");
    later.accept();
    earlier.accept();
    assert_eq!(service.accepted_through(session.as_ref()).unwrap(), 1);
}

#[test]
fn wire_member_order_and_number_semantics_match_json_stringify() {
    // Member order matches the oracle's construction order.
    let session = MockSession::new("order");
    session.push(user_message(0, "x"));
    let resolver = MockResolver::one(&session);
    let service = service(None);
    let prepared = service
        .prepare(Some("order"), None, &resolver)
        .unwrap()
        .expect("field");
    let text = prepared.value().to_wire_object().stringify();
    assert!(text.starts_with("{\"version\":1,\"sessionFormatVersion\":4,\"session\":{"));
    assert!(text.contains("\"afterSeq\":-1,\"throughSeq\":0,\"events\":["));
    let session_text = text[text.find("\"session\":{").unwrap()..].to_owned();
    assert!(
        session_text.starts_with("\"session\":{\"version\":4,\"id\":\"order\",\"createdAt\":1}")
    );
    // Integral floats print without a decimal point (createdAt is stored as f64).
    assert!(!text.contains("\"createdAt\":1.0"));
    // Events carry members in the oracle order.
    assert!(text.contains("\"events\":[{\"seq\":0,\"time\":"));
    let event_text = &text[text.find("\"events\":[{").unwrap()..];
    assert!(event_text.contains("\"type\":\"user/message\",\"surfaceOp\":\"append\""));
}

#[test]
fn stringify_matches_javascript_escaping() {
    let value = json!({ "text": "quote\"backslash\\newline\nunicode界control\u{1}" });
    let text = js_json_stringify(&value).unwrap();
    assert_eq!(
        text,
        "{\"text\":\"quote\\\"backslash\\\\newline\\nunicode界control\\u0001\"}"
    );
    // Integral f64 values print as integers.
    assert_eq!(js_json_stringify(&json!(2.0_f64)).unwrap(), "2");
    assert_eq!(js_json_stringify(&json!(0.5)).unwrap(), "0.5");
    assert_eq!(js_json_stringify(&json!(-3)).unwrap(), "-3");
}

#[test]
fn config_validates_byte_limit() {
    assert!(Config::default().with_max_bytes(0).is_err());
    assert_eq!(Config::default().with_max_bytes(1).unwrap().max_bytes, 1);
    assert_eq!(Config::default().max_bytes, DEFAULT_MAX_BYTES);
}
