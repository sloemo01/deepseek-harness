//! Persisted projection cache (`ctx.sessionProjectionCache`): durable
//! checkpoints of every projection unit's state, one record per session on
//! the `session_projcache` domain.
//!
//! Rust port of `packages/session/session-projection-cache/src/index.ts` and
//! `spec.ts`. The cache is a fold shortcut, never an authority: a row is
//! possibly stale (its `seq` says how stale) but never wrong, so every write
//! path is fail-soft and a `ver` mismatch discards the row instead of
//! migrating it.
//!
//! Cross-lane facades: [`CacheKvTable`] narrows the storage-domain table;
//! the integration layer wires the write-behind listeners (session creation,
//! `turn/end`, disposal, throttle triggers).

use dsh_prelude::serde_json::{self, Value};
use std::collections::{HashMap, HashSet};

/// Plugin config. Both throttle triggers are deployment choices; the three
/// mandatory write points (session creation, `turn/end`, session disposal)
/// are policy and always fire.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectionCacheConfig {
    /// Committed events per session that force a durable checkpoint write
    /// between mandatory points.
    pub write_every_events: u64,
    /// Longest time (ms) a dirty checkpoint may stay unwritten between
    /// mandatory points.
    pub write_interval_ms: u64,
}

impl ProjectionCacheConfig {
    pub fn validate(&self) -> Result<(), String> {
        if self.write_every_events < 1 {
            return Err("writeEveryEvents must be a positive integer".to_string());
        }
        if self.write_interval_ms < 1 {
            return Err("writeIntervalMs must be a positive integer".to_string());
        }
        Ok(())
    }
}

/// One persisted checkpoint row: `val` is the unit's internal state — plain
/// JSON by the unit contract. A row is never wrong, only possibly stale.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CacheCheckpointRow {
    pub ver: u64,
    /// Seq of the last event folded; -1 for the empty log.
    pub seq: i64,
    pub val: Value,
}

/// The stored-log identity a record is bound to: the immutable header
/// fields that distinguish one session lifecycle from another under the
/// same id.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheCheckpointIdentity {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub format_version: Option<u64>,
    pub created_at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_seeded: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inherited_event_count: Option<u64>,
}

/// One session's stored record: the log identity it was folded from plus
/// its checkpoint rows keyed by projection key. The whole record is
/// replaced on every write.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct CheckpointRecord {
    pub identity: CacheCheckpointIdentity,
    pub rows: HashMap<String, CacheCheckpointRow>,
}

/// Domain spec constants: the `session_projcache` domain stores one
/// document per session under `<root>/session_projcache/sessions/`.
pub const DOMAIN_NAME: &str = "session_projcache";
pub const DOMAIN_LAYOUT: &str = "per-record";
pub const SESSIONS_TABLE: &str = "sessions";

/// The identity a Session header alone witnesses.
#[derive(Debug, Clone, PartialEq)]
pub struct LifecycleIdentity {
    pub format_version: u64,
    pub created_at: u64,
    pub cwd: Option<String>,
    pub is_seeded: bool,
}

/// Complete identity written by the current cache generation: lifecycle
/// identity plus the exact inherited cut.
#[derive(Debug, Clone, PartialEq)]
pub struct CurrentCheckpointIdentity {
    pub lifecycle: LifecycleIdentity,
    pub inherited_event_count: u64,
}

/// Whether a stored record's identity matches the caller's lifecycle
/// exactly. An absent format generation refuses the match because no
/// current Session log can prove that record's fold semantics.
pub fn identity_matches(
    stored: &CacheCheckpointIdentity,
    expected: &CurrentCheckpointIdentity,
) -> bool {
    stored.format_version == Some(expected.lifecycle.format_version)
        && stored.created_at == expected.lifecycle.created_at
        && stored.cwd == expected.lifecycle.cwd
        && stored.is_seeded.unwrap_or(false) == expected.lifecycle.is_seeded
        && stored.inherited_event_count == Some(expected.inherited_event_count)
}

/// The listing-face identity check: lifecycle fields only, no inherited
/// cut. Within one format generation the cut is fixed at fork time.
pub fn current_lifecycle_matches(
    stored: &CacheCheckpointIdentity,
    expected: &LifecycleIdentity,
) -> bool {
    stored.format_version == Some(expected.format_version)
        && stored.created_at == expected.created_at
        && stored.cwd == expected.cwd
        && stored.is_seeded.unwrap_or(false) == expected.is_seeded
}

/// Whether a stored record is a strict predecessor generation of the
/// current lifecycle: same lifecycle lineage but an older format version.
pub fn predecessor_identity_matches(
    stored: &CacheCheckpointIdentity,
    expected: &LifecycleIdentity,
) -> bool {
    stored
        .format_version
        .is_some_and(|version| version < expected.format_version)
        && stored.created_at == expected.created_at
        && stored.cwd == expected.cwd
        && stored.is_seeded.unwrap_or(false) == expected.is_seeded
}

/// One consistent cached read cut.
#[derive(Debug, Clone, PartialEq)]
pub struct CacheSnapshot {
    /// Lowest watermark among the served rows.
    pub as_of_seq: i64,
    pub values: HashMap<String, Value>,
}

/// Narrow storage-table facade: the domain's in-memory tables serve every
/// read synchronously, and each write lands on the write chain (durability
/// first, then memory).
pub trait CacheKvTable: Send + Sync {
    fn get(&self, key: &str) -> Option<CheckpointRecord>;
    fn put(&self, key: &str, record: &CheckpointRecord) -> Result<(), String>;
    fn delete(&self, key: &str) -> Result<(), String>;
}

/// The persisted projection cache service core.
pub struct SessionProjectionCache<T: CacheKvTable> {
    table: T,
}

impl<T: CacheKvTable> SessionProjectionCache<T> {
    pub fn new(table: T) -> Self {
        Self { table }
    }

    /// The stored record for one session, accepted only when its bound log
    /// identity matches `expected`.
    pub fn record_for(
        &self,
        id: &str,
        expected: &CurrentCheckpointIdentity,
    ) -> Option<CheckpointRecord> {
        let record = self.table.get(id)?;
        if identity_matches(&record.identity, expected) {
            Some(record)
        } else {
            None
        }
    }

    /// The zero-I/O listing read: whole values viewed straight from the
    /// stored rows (version-matching keys only) of the record bound to the
    /// caller's lifecycle. `view_of(row)` supplies the unit's wire view for
    /// rows whose version matches the live unit; rows for unknown keys or
    /// mismatched versions are dropped.
    pub fn cached_snapshot(
        &self,
        session_id: &str,
        expected: &LifecycleIdentity,
        keys: Option<&HashSet<String>>,
        view_of: &dyn Fn(&str, &CacheCheckpointRow) -> Option<Value>,
    ) -> Option<CacheSnapshot> {
        let record = self.table.get(session_id)?;
        if !current_lifecycle_matches(&record.identity, expected) {
            return None;
        }
        self.view_record(&record, keys, view_of)
    }

    /// Read only a predecessor checkpoint's title as a zero-I/O listing
    /// hint.
    pub fn cached_predecessor_title(
        &self,
        session_id: &str,
        expected: &LifecycleIdentity,
        view_of: &dyn Fn(&str, &CacheCheckpointRow) -> Option<Value>,
    ) -> Option<CacheSnapshot> {
        let record = self.table.get(session_id)?;
        if !predecessor_identity_matches(&record.identity, expected) {
            return None;
        }
        let mut keys = HashSet::new();
        keys.insert("title".to_string());
        self.view_record(&record, Some(&keys), view_of)
    }

    /// View selected wire rows as one block bound to the lowest served
    /// watermark: the seq every served value has folded through at least.
    fn view_record(
        &self,
        record: &CheckpointRecord,
        keys: Option<&HashSet<String>>,
        view_of: &dyn Fn(&str, &CacheCheckpointRow) -> Option<Value>,
    ) -> Option<CacheSnapshot> {
        let mut values = HashMap::new();
        let mut watermarks: Vec<i64> = Vec::new();
        for (key, row) in &record.rows {
            if keys.is_some_and(|keys| !keys.contains(key)) {
                continue;
            }
            let Some(view) = view_of(key, row) else {
                continue;
            };
            watermarks.push(row.seq);
            values.insert(key.clone(), view);
        }
        if values.is_empty() {
            return None;
        }
        Some(CacheSnapshot {
            as_of_seq: watermarks.into_iter().min().unwrap_or(-1),
            values,
        })
    }

    /// Write one session's complete checkpoint; fail-soft at the caller.
    pub fn write_checkpoint(
        &self,
        session_id: &str,
        record: &CheckpointRecord,
    ) -> Result<(), String> {
        self.table.put(session_id, record)
    }

    /// Drop one session's record.
    pub fn remove(&self, session_id: &str) -> Result<(), String> {
        self.table.delete(session_id)
    }
}

/// Per-session write-behind bookkeeping.
#[derive(Debug, Default)]
pub struct DirtyState {
    /// Committed events since the last durable write.
    pub pending: u64,
    /// Whether the interval trigger is armed.
    pub timer_armed: bool,
}

/// Write-behind decision: whether one committed event forces a durable
/// checkpoint write now (the count trigger).
pub fn write_due(dirty: &DirtyState, config: &ProjectionCacheConfig) -> bool {
    dirty.pending >= config.write_every_events
}

/// Count-trigger bookkeeping for one committed event; returns whether the
/// write must fire.
pub fn note_event(dirty: &mut DirtyState, config: &ProjectionCacheConfig) -> bool {
    dirty.pending += 1;
    if write_due(dirty, config) {
        dirty.pending = 0;
        dirty.timer_armed = false;
        true
    } else {
        dirty.timer_armed = true;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Mutex;

    struct MemTable {
        rows: Mutex<HashMap<String, CheckpointRecord>>,
    }
    impl CacheKvTable for MemTable {
        fn get(&self, key: &str) -> Option<CheckpointRecord> {
            self.rows.lock().expect("x").get(key).cloned()
        }
        fn put(&self, key: &str, record: &CheckpointRecord) -> Result<(), String> {
            self.rows
                .lock()
                .expect("x")
                .insert(key.to_string(), record.clone());
            Ok(())
        }
        fn delete(&self, key: &str) -> Result<(), String> {
            self.rows.lock().expect("x").remove(key);
            Ok(())
        }
    }

    fn record(version: u64) -> CheckpointRecord {
        let mut rows = HashMap::new();
        rows.insert(
            "title".to_string(),
            CacheCheckpointRow {
                ver: 3,
                seq: 5,
                val: json!({ "title": "hello" }),
            },
        );
        rows.insert(
            "stale-unit".to_string(),
            CacheCheckpointRow {
                ver: 1,
                seq: 9,
                val: json!({}),
            },
        );
        CheckpointRecord {
            identity: CacheCheckpointIdentity {
                format_version: Some(version),
                created_at: 100,
                cwd: Some("/tmp".to_string()),
                is_seeded: Some(false),
                inherited_event_count: Some(0),
            },
            rows,
        }
    }

    fn lifecycle(version: u64) -> LifecycleIdentity {
        LifecycleIdentity {
            format_version: version,
            created_at: 100,
            cwd: Some("/tmp".to_string()),
            is_seeded: false,
        }
    }

    #[test]
    fn identity_matching_is_strict() {
        let identity = CacheCheckpointIdentity {
            format_version: Some(5),
            created_at: 100,
            cwd: Some("/tmp".to_string()),
            is_seeded: Some(false),
            inherited_event_count: Some(0),
        };
        let expected = CurrentCheckpointIdentity {
            lifecycle: lifecycle(5),
            inherited_event_count: 0,
        };
        assert!(identity_matches(&identity, &expected));
        let wrong_cut = CurrentCheckpointIdentity {
            lifecycle: lifecycle(5),
            inherited_event_count: 4,
        };
        assert!(!identity_matches(&identity, &wrong_cut));
        // Missing format generation refuses.
        let absent = CacheCheckpointIdentity {
            format_version: None,
            ..identity.clone()
        };
        assert!(!identity_matches(&absent, &expected));
    }

    #[test]
    fn snapshot_views_matching_rows_at_lowest_watermark() {
        let table = MemTable {
            rows: Mutex::new(HashMap::new()),
        };
        table.put("s1", &record(5)).expect("put");
        let cache = SessionProjectionCache::new(table);
        let snapshot = cache
            .cached_snapshot("s1", &lifecycle(5), None, &|key, row| {
                // Only the current-version title row views.
                if key == "title" && row.ver == 3 {
                    Some(row.val.clone())
                } else {
                    None
                }
            })
            .expect("snapshot");
        assert_eq!(snapshot.as_of_seq, 5);
        assert_eq!(snapshot.values.len(), 1);
        // Wrong lifecycle yields nothing.
        assert!(
            cache
                .cached_snapshot("s1", &lifecycle(6), None, &|_, row| Some(row.val.clone()))
                .is_none()
        );
    }

    #[test]
    fn predecessor_title_reads_older_generation() {
        let table = MemTable {
            rows: Mutex::new(HashMap::new()),
        };
        table.put("s1", &record(4)).expect("put");
        let cache = SessionProjectionCache::new(table);
        let _ = &cache;
        let snapshot = cache
            .cached_predecessor_title("s1", &lifecycle(5), &|_, row| Some(row.val.clone()))
            .expect("predecessor title");
        assert_eq!(snapshot.values["title"], json!({ "title": "hello" }));
        // Same-generation records are not predecessors.
        cache.write_checkpoint("s1", &record(5)).expect("put");
        assert!(
            cache
                .cached_predecessor_title("s1", &lifecycle(5), &|_, row| Some(row.val.clone()))
                .is_none()
        );
    }

    #[test]
    fn throttle_trigger_counts() {
        let config = ProjectionCacheConfig {
            write_every_events: 3,
            write_interval_ms: 1000,
        };
        let mut dirty = DirtyState::default();
        assert!(!note_event(&mut dirty, &config));
        assert!(!note_event(&mut dirty, &config));
        assert!(note_event(&mut dirty, &config));
        assert_eq!(dirty.pending, 0);
        assert!(config.validate().is_ok());
    }
}
