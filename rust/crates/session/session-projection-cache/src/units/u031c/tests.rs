use super::*;
use dsh_prelude::async_trait;
use dsh_prelude::serde_json::{self, Map, json};
use std::fs;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering as AtomicOrdering};

struct TempRoot(PathBuf);

impl TempRoot {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "dsh-projcache-rust-{name}-{}",
            dsh_prelude::uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _remove_test_root = fs::remove_dir_all(&self.0);
    }
}

fn header(id: &str, created_at: u64) -> SessionHeader {
    SessionHeader {
        version: SESSION_FORMAT_VERSION,
        id: SessionId::from(id),
        created_at,
        is_seeded: false,
        cwd: None,
        parent_session: None,
        origin: None,
        delegation_depth: None,
        agent_preset: None,
    }
}

fn live(id: &str) -> SessionRef {
    Arc::new(MemorySession::new(header(id, 0), vec![]).unwrap())
}

fn event(kind: &str, seq: u64) -> EventEnvelope {
    EventEnvelope {
        kind: kind.to_owned(),
        seq: SessionSeq::try_from(seq).unwrap(),
        time: seq as i64,
        data: json!({ "marks": ["x"] }),
        ignorable: None,
        surface_op: None,
        source_event_seqs: None,
    }
}

fn row(seq: i64, val: Value) -> CheckpointRow {
    CheckpointRow {
        ver: 1,
        seq: SessionSeqCursor::try_from(seq).unwrap(),
        val,
    }
}

fn rows(entries: impl IntoIterator<Item = (&'static str, CheckpointRow)>) -> ProjectionCheckpoint {
    let mut rows = ProjectionCheckpoint::new();
    for (key, row) in entries {
        rows.insert(key.to_owned(), row);
    }
    rows
}

fn current_identity(created_at: u64) -> CheckpointIdentity {
    CheckpointIdentity {
        format_version: Some(u64::from(SESSION_FORMAT_VERSION)),
        created_at,
        cwd: None,
        is_seeded: Some(false),
        inherited_event_count: Some(SessionLogOffset::ZERO),
    }
}

struct TestProjections;

impl ProjectionRegistryPort for TestProjections {
    fn view_checkpoint(
        &self,
        checkpoint: &ProjectionCheckpoint,
        keys: Option<&[String]>,
    ) -> ProjectionValues {
        let mut values = Map::new();
        for (key, row) in checkpoint {
            if row.ver != 1 {
                continue;
            }
            if keys.is_some_and(|selection| !selection.iter().any(|selected| selected == key)) {
                continue;
            }
            values.insert(key.clone(), row.val.clone());
        }
        values
    }

    fn checkpoint(&self, session: &SessionRef) -> ProjectionCheckpoint {
        let len = session
            .as_any()
            .downcast_ref::<MemorySession>()
            .map_or(0, MemorySession::len) as i64;
        rows([("marks", row(len - 1, json!({ "marks": ["live"] })))])
    }

    fn hydrate(
        &self,
        session: &SessionRef,
        checkpoint: &ProjectionCheckpoint,
        events: &[EventEnvelope],
        base_seq: SessionLogOffset,
    ) -> Result<ProjectionSnapshot, String> {
        self.restore(
            checkpoint,
            events,
            base_seq,
            &session.header(),
            session.inherited_event_count(),
        )
        .map(|restored| restored.snapshot)
    }

    fn restore(
        &self,
        checkpoint: &ProjectionCheckpoint,
        events: &[EventEnvelope],
        base_seq: SessionLogOffset,
        _header: &SessionHeader,
        _inherited_event_count: SessionLogOffset,
    ) -> Result<RestoredProjection, String> {
        let end = events.last().map(|event| event.seq).map_or_else(
            || {
                if base_seq.get() == 0 {
                    SessionSeqCursor::EMPTY
                } else {
                    SessionSeqCursor::try_from(base_seq.get() as i64 - 1).unwrap()
                }
            },
            SessionSeqCursor::from_seq,
        );
        let seeded = checkpoint
            .get("marks")
            .cloned()
            .unwrap_or_else(|| row(-1, Value::Null));
        let val = events
            .last()
            .map(|event| event.data.clone())
            .unwrap_or(seeded.val);
        let checkpoint = rows([(
            "marks",
            CheckpointRow {
                ver: 1,
                seq: end,
                val: val.clone(),
            },
        )]);
        let mut values = Map::new();
        values.insert("marks".to_owned(), val);
        Ok(RestoredProjection {
            snapshot: ProjectionSnapshot {
                as_of_seq: end,
                values,
            },
            checkpoint,
        })
    }
}

struct TestSessions {
    flushes: Arc<AtomicUsize>,
}

#[async_trait]
impl SessionStorePort for TestSessions {
    async fn flush_live_session(&self, _session: &SessionRef) -> Result<(), String> {
        self.flushes.fetch_add(1, AtomicOrdering::SeqCst);
        Ok(())
    }
}

async fn harness(root: &TempRoot) -> (Arc<SessionProjectionCache>, Arc<AtomicUsize>) {
    let flushes = Arc::new(AtomicUsize::new(0));
    let cache = SessionProjectionCache::open(
        &root.0,
        Arc::new(TestProjections),
        Arc::new(TestSessions {
            flushes: flushes.clone(),
        }),
        Config::new(2, 100).unwrap(),
    )
    .await
    .unwrap();
    (cache, flushes)
}

#[test]
fn scaffold_cache_invalidates_on_version_or_seq_mismatch() {
    let cache = SessionProjectionCache::new();
    cache.put(CachedProjectionRecord {
        session_id: "s1".into(),
        projection_id: "stats".into(),
        projection_version: 2,
        next_seq: 10,
        state: json!({ "turns": 3 }),
        updated_at_ms: 100,
    });
    assert!(cache.get("s1", "stats", 2, 10).is_some());
    assert!(cache.get("s1", "stats", 3, 10).is_none());
    assert!(cache.get("s1", "stats", 2, 9).is_none());
    cache.invalidate_session("s1");
    assert!(cache.get("s1", "stats", 2, 10).is_none());
}

#[test]
fn checkpoint_identity_and_rows_use_exact_wire_names_and_preserve_opaque_keys() {
    let value: CheckpointRecord = serde_json::from_value(json!({
        "identity": {
            "formatVersion": 4,
            "createdAt": 42,
            "cwd": "/work",
            "isSeeded": false,
            "inheritedEventCount": 0
        },
        "rows": {
            "opaque": {
                "ver": 1,
                "seq": 0,
                "val": {
                    "__proto__": { "retained": true },
                    "constructor": { "retained": false }
                }
            }
        }
    }))
    .unwrap();
    assert_eq!(value.identity.format_version, Some(4));
    assert!(
        value.rows["opaque"].val["__proto__"]["retained"]
            .as_bool()
            .unwrap()
    );
    let encoded = serde_json::to_value(&value).unwrap();
    assert!(encoded["identity"].get("formatVersion").is_some());
    assert!(encoded["identity"].get("format_version").is_none());
}

#[test]
fn identity_rules_match_current_predecessor_and_lineage_exactly() {
    let meta = header("identity", 10);
    let expected = identity_of(&meta, SessionLogOffset::ZERO).unwrap();
    let stored = current_identity(10);
    assert!(identity_matches(&stored, &expected));

    let mut foreign = stored.clone();
    foreign.created_at = 11;
    assert!(!identity_matches(&foreign, &expected));

    let mut lineageless = stored.clone();
    lineageless.is_seeded = None;
    lineageless.inherited_event_count = None;
    assert!(identity_matches(&lineageless, &expected));

    let lifecycle = lifecycle_identity_of(&meta);
    assert!(current_lifecycle_matches(&stored, &lifecycle));
    let mut predecessor = stored.clone();
    predecessor.format_version = Some(u64::from(SESSION_FORMAT_VERSION) - 1);
    assert!(predecessor_identity_matches(&predecessor, &lifecycle));
    assert!(!current_lifecycle_matches(&predecessor, &lifecycle));
    assert!(!predecessor_identity_matches(&stored, &lifecycle));

    let invalid = identity_of(&meta, SessionLogOffset::try_from(1).unwrap()).unwrap_err();
    assert_eq!(
        invalid.to_string(),
        "unseeded projection-cache identity inherited event count must be 0"
    );
}

#[test]
fn negative_zero_is_not_lossless_checkpoint_json() {
    let negative_zero = dsh_prelude::serde_json::Number::from_f64(-0.0).unwrap();
    assert!(!is_lossless_json_value(&Value::Number(negative_zero)));
    assert!(is_lossless_json_value(
        &json!({ "nested": [null, true, 0, "x"] })
    ));
}

#[dsh_prelude::tokio::test]
async fn cached_snapshot_uses_lowest_served_watermark_and_key_selection() {
    let root = TempRoot::new("watermark");
    let (cache, _) = harness(&root).await;
    let identity = current_identity(0);
    cache
        .put_checkpoint(
            "watermark",
            identity,
            rows([
                ("marks", row(4, json!({ "marks": ["primary"] }))),
                ("secondary", row(2, json!({ "marks": ["secondary"] }))),
            ]),
        )
        .await
        .unwrap();

    let block = cache
        .cached_snapshot(&header("watermark", 0), None)
        .unwrap();
    assert_eq!(block.as_of_seq.get(), 2);
    assert_eq!(block.values.len(), 2);

    let selected = cache
        .cached_snapshot(&header("watermark", 0), Some(&["marks".to_owned()]))
        .unwrap();
    assert_eq!(selected.as_of_seq.get(), 4);
    assert!(selected.values.contains_key("marks"));
    assert!(!selected.values.contains_key("secondary"));

    assert!(
        cache
            .cached_snapshot(&header("watermark", 99), None)
            .is_none()
    );
}

#[dsh_prelude::tokio::test]
async fn predecessor_title_is_listing_only_and_never_serves_current_rows() {
    let root = TempRoot::new("predecessor");
    let (cache, _) = harness(&root).await;
    let mut identity = current_identity(0);
    identity.format_version = Some(u64::from(SESSION_FORMAT_VERSION) - 1);
    cache
        .put_checkpoint(
            "older",
            identity,
            rows([
                ("title", row(3, Value::String("older title".to_owned()))),
                ("marks", row(3, json!({ "marks": ["hidden"] }))),
            ]),
        )
        .await
        .unwrap();

    let meta = header("older", 0);
    assert!(cache.cached_snapshot(&meta, None).is_none());
    let title = cache.cached_predecessor_title(&meta).unwrap();
    assert_eq!(title.as_of_seq.get(), 3);
    assert_eq!(title.values.len(), 1);
    assert_eq!(title.values["title"], "older title");
}

#[dsh_prelude::tokio::test]
async fn durable_document_preserves_checkpoint_row_insertion_order() {
    let root = TempRoot::new("row-order");
    let store = ProjectionCacheStore::open(&root.0).unwrap();
    let record = CheckpointRecord {
        identity: current_identity(42),
        rows: rows([("z-last", row(3, json!(1))), ("a-first", row(4, json!(2)))]),
    };
    store.put("ordered", record).await.unwrap();
    let text = fs::read_to_string(
        root.0
            .join(PROJECTION_CACHE_DOMAIN_NAME)
            .join(PROJECTION_CACHE_TABLE)
            .join("ordered.json"),
    )
    .unwrap();
    let z_index = text.find("\"z-last\"").unwrap();
    let a_index = text.find("\"a-first\"").unwrap();
    assert!(z_index < a_index, "{text}");
}

#[dsh_prelude::tokio::test]
async fn write_flushes_log_before_landing_a_current_durable_record() {
    let root = TempRoot::new("write");
    let (cache, flushes) = harness(&root).await;
    let session = live("written");
    cache.write(&session).await.unwrap();
    assert_eq!(flushes.load(AtomicOrdering::SeqCst), 1);

    let path = root
        .0
        .join(PROJECTION_CACHE_DOMAIN_NAME)
        .join(PROJECTION_CACHE_TABLE)
        .join("written.json");
    let document: Value = serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap();
    assert_eq!(document["version"], PROJECTION_CACHE_DOMAIN_VERSION);
    assert_eq!(
        document["record"]["identity"]["formatVersion"],
        u64::from(SESSION_FORMAT_VERSION)
    );
    assert_eq!(document["record"]["rows"]["marks"]["seq"], -1);

    let record = ProjectionCacheStore::open(&root.0)
        .unwrap()
        .get("written")
        .unwrap();
    assert_eq!(record.rows["marks"].val, json!({ "marks": ["live"] }));
}

#[dsh_prelude::tokio::test]
async fn count_trigger_uses_write_behind_and_event_path_is_fail_soft() {
    let root = TempRoot::new("count");
    let (cache, _) = harness(&root).await;
    let session = live("counted");
    cache.session_event(session.clone(), &event("test/mark", 0));
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(cache.parts().0.get("counted").is_none());

    cache.session_event(session, &event("test/mark", 1));
    for _ in 0..40 {
        if cache.parts().0.get("counted").is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert!(cache.parts().0.get("counted").is_some());
}

#[dsh_prelude::tokio::test]
async fn cold_snapshot_returns_cut_and_writes_back_refreshed_checkpoint() {
    let root = TempRoot::new("cold");
    let (cache, _) = harness(&root).await;
    let meta = header("cold-read", 0);
    let snapshot = cache
        .cold_snapshot(&meta, SessionLogOffset::ZERO, &[event("test/mark", 0)])
        .unwrap();
    assert_eq!(snapshot.as_of_seq.get(), 0);

    for _ in 0..40 {
        if cache.parts().0.get("cold-read").is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let record = cache.parts().0.get("cold-read").unwrap();
    assert_eq!(record.rows["marks"].seq.get(), 0);
}

#[test]
fn invalid_accepted_record_is_backed_up_and_skipped() {
    let root = TempRoot::new("invalid");
    let sessions = root
        .0
        .join(PROJECTION_CACHE_DOMAIN_NAME)
        .join(PROJECTION_CACHE_TABLE);
    fs::create_dir_all(&sessions).unwrap();
    fs::write(
        sessions.join("broken.json"),
        r#"{"version":7,"record":{"identity":{"createdAt":"bad"},"rows":"bad"}}"#,
    )
    .unwrap();

    let store = ProjectionCacheStore::open(&root.0).unwrap();
    assert!(store.get("broken").is_none());
    let backup = fs::read_dir(&sessions)
        .unwrap()
        .filter_map(Result::ok)
        .any(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with("broken.json.bak.")
        });
    assert!(backup);
}

#[test]
fn legacy_whole_unit_archive_bootstraps_current_per_record_documents() {
    let root = TempRoot::new("legacy");
    let record = json!({
        "identity": { "createdAt": 9 },
        "rows": { "title": { "ver": 1, "seq": 2, "val": "legacy title" } }
    });
    fs::write(
        root.0.join(format!("{PROJECTION_CACHE_DOMAIN_NAME}.json")),
        serde_json::to_string_pretty(&json!({
            "unit": { "name": PROJECTION_CACHE_DOMAIN_NAME, "version": 3 },
            "global": null,
            "tables": { "sessions": { "legacy": record } }
        }))
        .unwrap(),
    )
    .unwrap();

    let store = ProjectionCacheStore::open(&root.0).unwrap();
    assert_eq!(
        store.get("legacy").unwrap().rows["title"].val,
        "legacy title"
    );
    let migrated = fs::read_to_string(
        root.0
            .join(PROJECTION_CACHE_DOMAIN_NAME)
            .join(PROJECTION_CACHE_TABLE)
            .join("legacy.json"),
    )
    .unwrap();
    assert!(migrated.contains("\"version\": 7"));
}
