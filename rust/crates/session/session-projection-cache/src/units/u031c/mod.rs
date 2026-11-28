//! Persisted projection cache (`session_projcache` domain, version 7).
//!
//! Ported from `packages/session/session-projection-cache/src/index.ts` and
//! `src/spec.ts`. The cache is a fold shortcut, never an authority: rows can
//! be stale but are never allowed to cross a Session lifecycle, format
//! generation, inherited-cut, or unit-state-version boundary.

mod ports;
mod session_types;
mod spec;
mod store;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;
use dsh_prelude::tokio;

pub use ports::{ProjectionRegistryPort, RestoredProjection, SessionStorePort};
pub use session_types::{
    EventEnvelope, EventEnvelope as SessionEvent, MAX_SAFE_INTEGER, MemorySession,
    SESSION_FORMAT_VERSION, SessionHeader, SessionId, SessionLogOffset, SessionRef, SessionSeq,
    SessionSeqCursor, SessionView,
};
pub use spec::{
    CheckpointIdentity, CheckpointRecord, CheckpointRow, CurrentCheckpointIdentity,
    LifecycleIdentity, PREDECESSOR_TITLE_KEY, PROJECTION_CACHE_COMPATIBLE_VERSIONS,
    PROJECTION_CACHE_DOMAIN_NAME, PROJECTION_CACHE_DOMAIN_SPEC, PROJECTION_CACHE_DOMAIN_VERSION,
    PROJECTION_CACHE_TABLE, ProjectionCacheDomainSpec, ProjectionCheckpoint, ProjectionSnapshot,
    ProjectionValues, accepts_domain_version, current_lifecycle_matches, empty_checkpoint,
    identity_matches, identity_of, is_lossless_json_value, lifecycle_identity_matches,
    lifecycle_identity_of, predecessor_identity_matches, validate_checkpoint_record,
    validate_checkpoint_rows,
};
pub use store::{ProjectionCacheChange, ProjectionCacheStore};

/// Plugin configuration: both throttle triggers are deployment choices and
/// therefore explicit, while creation, `turn/end`, and detach writes are
/// mandatory policy points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct Config {
    pub write_every_events: u64,
    pub write_interval_ms: u64,
}

impl Config {
    pub fn new(
        write_every_events: u64,
        write_interval_ms: u64,
    ) -> Result<Self, ProjectionCacheError> {
        let config = Self {
            write_every_events,
            write_interval_ms,
        };
        config.validate()?;
        Ok(config)
    }

    pub fn validate(&self) -> Result<(), ProjectionCacheError> {
        if self.write_every_events == 0 {
            return Err(ProjectionCacheError::InvalidConfig(
                "writeEveryEvents must be a positive integer".to_owned(),
            ));
        }
        if self.write_interval_ms == 0 {
            return Err(ProjectionCacheError::InvalidConfig(
                "writeIntervalMs must be a positive integer".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Errors surfaced by the cache's durable and fold-facing operations.
#[derive(Debug)]
pub enum ProjectionCacheError {
    InvalidConfig(String),
    InvalidIdentity(String),
    NotInitialized,
    NonJsonCheckpoint,
    UnsafeKey(String),
    Closed,
    ProjectionRegistry(String),
    SessionStore(String),
    Serialization(String),
    Io {
        operation: &'static str,
        path: PathBuf,
        message: String,
    },
}

impl std::fmt::Display for ProjectionCacheError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidConfig(message) => f.write_str(message),
            Self::InvalidIdentity(message) => f.write_str(message),
            Self::NotInitialized => f.write_str("session projection cache is not initialized"),
            Self::NonJsonCheckpoint => f.write_str(
                "projection checkpoint is not losslessly JSON-serializable (a unit state violates the plain-JSON contract)",
            ),
            Self::UnsafeKey(key) => write!(
                f,
                "unit '{PROJECTION_CACHE_DOMAIN_NAME}': per-record key '{key}' is not path-safe (must match /^[a-zA-Z0-9_-]+$/)"
            ),
            Self::Closed => write!(f, "unit '{PROJECTION_CACHE_DOMAIN_NAME}' is closed"),
            Self::ProjectionRegistry(message) | Self::SessionStore(message) => f.write_str(message),
            Self::Serialization(message) => f.write_str(message),
            Self::Io {
                operation,
                path,
                message,
            } => write!(f, "{operation} '{}': {message}", path.display()),
        }
    }
}

impl std::error::Error for ProjectionCacheError {}

/// Compatibility record retained from the first scaffold implementation.
///
/// This ephemeral per-projection shape is not the durable `session_projcache`
/// wire format; new code should use [`CheckpointRecord`] and the domain store.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct CachedProjectionRecord {
    pub session_id: String,
    pub projection_id: String,
    pub projection_version: u32,
    pub next_seq: u64,
    pub state: Value,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct SessionDirtyKey {
    object: usize,
}

impl SessionDirtyKey {
    fn of(session: &SessionRef) -> Self {
        Self {
            // The TypeScript dirty map keys the exact Session object. Retaining
            // the Arc inside DirtyState keeps this allocation live, so its data
            // pointer is an exact object-identity key for the same lifetime.
            object: Arc::as_ptr(session) as *const () as usize,
        }
    }
}

struct DirtyState {
    pending: u64,
    timer: Option<tokio::task::JoinHandle<()>>,
    _session: SessionRef,
}

struct PreparedWrite {
    session: SessionRef,
    identity: CheckpointIdentity,
    rows: ProjectionCheckpoint,
}

/// The persisted projection cache service.
///
/// The full constructor is [`SessionProjectionCache::open`] or
/// [`SessionProjectionCache::with_store`]. [`SessionProjectionCache::new`]
/// preserves the scaffold's isolated in-memory compatibility surface; calling
/// domain-backed faces before initialization fails exactly like the source
/// service's uninitialized table guard.
pub struct SessionProjectionCache {
    legacy_entries: Arc<RwLock<HashMap<(String, String), CachedProjectionRecord>>>,
    store: Option<ProjectionCacheStore>,
    projections: Option<Arc<dyn ProjectionRegistryPort>>,
    sessions: Option<Arc<dyn SessionStorePort>>,
    config: Config,
    dirty: Mutex<HashMap<SessionDirtyKey, DirtyState>>,
    accepting: AtomicBool,
}

impl SessionProjectionCache {
    /// Create the scaffold-compatible ephemeral cache with no durable backing.
    pub fn new() -> Self {
        Self {
            legacy_entries: Arc::new(RwLock::new(HashMap::new())),
            store: None,
            projections: None,
            sessions: None,
            config: Config {
                write_every_events: 1,
                write_interval_ms: 1,
            },
            dirty: Mutex::new(HashMap::new()),
            accepting: AtomicBool::new(false),
        }
    }

    /// Open the durable per-record cache under one JSON storage root.
    pub async fn open(
        root: impl Into<PathBuf>,
        projections: Arc<dyn ProjectionRegistryPort>,
        sessions: Arc<dyn SessionStorePort>,
        config: Config,
    ) -> Result<Arc<Self>, ProjectionCacheError> {
        let root = root.into();
        let store = tokio::task::spawn_blocking(move || ProjectionCacheStore::open(root))
            .await
            .map_err(|error| ProjectionCacheError::Io {
                operation: "open",
                path: PathBuf::new(),
                message: format!("storage initialization task failed: {error}"),
            })??;
        Self::with_store(store, projections, sessions, config)
    }

    /// Attach the service to an already opened coherent cache store.
    pub fn with_store(
        store: ProjectionCacheStore,
        projections: Arc<dyn ProjectionRegistryPort>,
        sessions: Arc<dyn SessionStorePort>,
        config: Config,
    ) -> Result<Arc<Self>, ProjectionCacheError> {
        config.validate()?;
        Ok(Arc::new(Self {
            legacy_entries: Arc::new(RwLock::new(HashMap::new())),
            store: Some(store),
            projections: Some(projections),
            sessions: Some(sessions),
            config,
            dirty: Mutex::new(HashMap::new()),
            accepting: AtomicBool::new(true),
        }))
    }

    /// Scaffold compatibility read for the original ephemeral per-projection cache.
    pub fn get(
        &self,
        session_id: &str,
        projection_id: &str,
        expected_version: u32,
        max_valid_seq: u64,
    ) -> Option<CachedProjectionRecord> {
        let guard = self.legacy_entries.read().expect("projcache lock poisoned");
        let record = guard.get(&(session_id.to_owned(), projection_id.to_owned()))?;
        if record.projection_version != expected_version || record.next_seq > max_valid_seq {
            return None;
        }
        Some(record.clone())
    }

    /// Scaffold compatibility write for the original ephemeral per-projection cache.
    pub fn put(&self, record: CachedProjectionRecord) {
        self.legacy_entries
            .write()
            .expect("projcache lock poisoned")
            .insert(
                (record.session_id.clone(), record.projection_id.clone()),
                record,
            );
    }

    /// Scaffold compatibility invalidation for the original ephemeral cache.
    pub fn invalidate_session(&self, session_id: &str) {
        self.legacy_entries
            .write()
            .expect("projcache lock poisoned")
            .retain(|(stored_session, _), _| stored_session != session_id);
    }

    /// Zero-I/O listing read of the current-format cached rows bound to this
    /// exact lifecycle. `keys` narrows the client-visible selection; the
    /// block watermark is the lowest watermark among served rows only.
    pub fn cached_snapshot(
        &self,
        meta: &SessionHeader,
        keys: Option<&[String]>,
    ) -> Option<ProjectionSnapshot> {
        let expected = lifecycle_identity_of(meta);
        let (store, _) = self.parts();
        let record = store.get(meta.id.as_str())?;
        if !current_lifecycle_matches(&record.identity, &expected) {
            return None;
        }
        self.view_record(&record, keys)
    }

    /// Read only a predecessor generation's compatible title as a listing hint.
    pub fn cached_predecessor_title(&self, meta: &SessionHeader) -> Option<ProjectionSnapshot> {
        let expected = lifecycle_identity_of(meta);
        let (store, _) = self.parts();
        let record = store.get(meta.id.as_str())?;
        if !predecessor_identity_matches(&record.identity, &expected) {
            return None;
        }
        let title_key = [PREDECESSOR_TITLE_KEY.to_owned()];
        self.view_record(&record, Some(&title_key))
    }

    /// View selected wire rows as one block bound to the lowest served watermark.
    fn view_record(
        &self,
        record: &CheckpointRecord,
        keys: Option<&[String]>,
    ) -> Option<ProjectionSnapshot> {
        let (_, projections) = self.parts();
        let values = projections.view_checkpoint(&record.rows, keys);
        let mut as_of_seq: Option<SessionSeqCursor> = None;
        for (key, row) in &record.rows {
            if !values.contains_key(key) {
                continue;
            }
            if as_of_seq.is_none_or(|watermark| row.seq < watermark) {
                as_of_seq = Some(row.seq);
            }
        }
        as_of_seq.map(|watermark| ProjectionSnapshot {
            as_of_seq: watermark,
            values,
        })
    }

    /// Hydrate projection cells for a prepared Session, retrying from the exact
    /// log when a disposable cached row cannot seed the registry fold.
    pub fn hydrate_prepared(
        &self,
        session: &SessionRef,
        events: &[EventEnvelope],
    ) -> Result<ProjectionSnapshot, ProjectionCacheError> {
        let (_, projections) = self.parts();
        let expected = identity_of(&session.header(), session.inherited_event_count())?;
        let record = self.record_for(session.id().as_str(), &expected);
        if let Some(record) = record {
            if let Ok(snapshot) =
                projections.hydrate(session, &record.rows, events, SessionLogOffset::ZERO)
            {
                return Ok(snapshot);
            }
        }
        projections
            .hydrate(session, &empty_checkpoint(), events, SessionLogOffset::ZERO)
            .map_err(ProjectionCacheError::ProjectionRegistry)
    }

    /// Cold-read projections from a complete log and queue a fail-soft
    /// write-back of the refreshed checkpoint.
    pub fn cold_snapshot(
        self: &Arc<Self>,
        meta: &SessionHeader,
        inherited_event_count: SessionLogOffset,
        events: &[EventEnvelope],
    ) -> Result<ProjectionSnapshot, ProjectionCacheError> {
        let (_, projections) = self.parts();
        let identity = identity_of(meta, inherited_event_count)?;
        let rows = self
            .record_for(meta.id.as_str(), &identity)
            .map(|record| record.rows)
            .unwrap_or_else(empty_checkpoint);
        let restored = projections
            .restore(
                &rows,
                events,
                SessionLogOffset::ZERO,
                meta,
                inherited_event_count,
            )
            .map_err(ProjectionCacheError::ProjectionRegistry)?;

        let cache = Arc::clone(self);
        let session_id = meta.id.as_str().to_owned();
        let stored_identity = identity.as_checkpoint_identity();
        let checkpoint = restored.checkpoint.clone();
        tokio::spawn(async move {
            if let Err(error) = cache
                .put_checkpoint(&session_id, stored_identity, checkpoint)
                .await
            {
                dsh_prelude::tracing::warn!(
                    "session projection cache: cold-read write-back for \"{}\" failed (cache stays stale): {}",
                    session_id,
                    error,
                );
            }
        });
        Ok(restored.snapshot)
    }

    /// Durably checkpoint one live session now. This is intentionally not
    /// fail-soft; event-path callers contain failures through `flush_soft`.
    pub async fn write(&self, session: &SessionRef) -> Result<(), ProjectionCacheError> {
        let prepared = self.prepare_write(session)?;
        self.finish_write(prepared).await
    }

    fn prepare_write(&self, session: &SessionRef) -> Result<PreparedWrite, ProjectionCacheError> {
        let (_, projections, _) = self.service_parts()?;
        let rows = projections.checkpoint(session);
        self.mark_clean(session);
        let identity = identity_of(&session.header(), session.inherited_event_count())?
            .as_checkpoint_identity();
        Ok(PreparedWrite {
            session: session.clone(),
            identity,
            rows,
        })
    }

    async fn finish_write(&self, prepared: PreparedWrite) -> Result<(), ProjectionCacheError> {
        let (_, _, sessions) = self.service_parts()?;
        sessions
            .flush_live_session(&prepared.session)
            .await
            .map_err(ProjectionCacheError::SessionStore)?;
        self.put_checkpoint(
            prepared.session.id().as_str(),
            prepared.identity,
            prepared.rows,
        )
        .await
    }

    /// Replace one session record after validating the checkpoint's plain-JSON contract.
    pub async fn put_checkpoint(
        &self,
        id: &str,
        identity: CheckpointIdentity,
        rows: ProjectionCheckpoint,
    ) -> Result<(), ProjectionCacheError> {
        validate_checkpoint_rows(&rows)?;
        let (store, _) = self.parts();
        store.put(id, CheckpointRecord { identity, rows }).await
    }

    /// Write-behind entry for one committed session event. Integration wires
    /// this to `session/event`; it implements the source service's count and
    /// interval triggers plus the mandatory `turn/end` write.
    pub fn session_event(self: &Arc<Self>, session: SessionRef, event: &EventEnvelope) {
        if !self.accepting.load(Ordering::SeqCst) {
            return;
        }
        if event.kind == "turn/end" {
            self.spawn_flush_soft(session, "turn/end");
            return;
        }

        let key = dirty_key(&session);
        let mut flush_count = false;
        {
            let mut dirty = self
                .dirty
                .lock()
                .expect("projection cache dirty lock poisoned");
            let state = dirty.entry(key).or_insert_with(|| DirtyState {
                pending: 0,
                timer: None,
                _session: session.clone(),
            });
            state.pending += 1;
            if state.pending >= self.config.write_every_events {
                flush_count = true;
            } else if state.timer.is_none() {
                let cache = Arc::clone(self);
                let timer_session = session.clone();
                let delay = Duration::from_millis(self.config.write_interval_ms);
                state.timer = Some(tokio::spawn(async move {
                    tokio::time::sleep(delay).await;
                    cache.spawn_flush_soft(timer_session, "interval");
                }));
            }
        }
        if flush_count {
            self.spawn_flush_soft(session, "count threshold");
        }
    }

    /// Mandatory creation write. Integration wires this to `session/created`.
    pub fn session_created(self: &Arc<Self>, session: SessionRef) {
        if self.accepting.load(Ordering::SeqCst) {
            self.spawn_flush_soft(session, "create");
        }
    }

    /// Mandatory detach write. Integration wires this to `session/disposed`.
    pub fn session_disposed(self: &Arc<Self>, session: SessionRef) {
        if !self.accepting.load(Ordering::SeqCst) {
            return;
        }
        self.spawn_flush_soft(session.clone(), "detach");
        self.mark_clean(&session);
        let key = dirty_key(&session);
        self.dirty
            .lock()
            .expect("projection cache dirty lock poisoned")
            .remove(&key);
    }

    /// Stop accepting write-behind work, clear timers, and drain durable writes.
    pub async fn close(&self) {
        self.accepting.store(false, Ordering::SeqCst);
        self.clear_dirty();
        if let Some(store) = &self.store {
            store.close().await;
        }
    }

    fn spawn_flush_soft(self: &Arc<Self>, session: SessionRef, trigger: &'static str) {
        let session_id = session.id().as_str().to_owned();
        let prepared = match self.prepare_write(&session) {
            Ok(prepared) => prepared,
            Err(error) => {
                dsh_prelude::tracing::warn!(
                    "session projection cache: {} write for \"{}\" failed (cache stays stale): {}",
                    trigger,
                    session_id,
                    error,
                );
                return;
            }
        };
        let cache = Arc::clone(self);
        tokio::spawn(async move {
            if let Err(error) = cache.finish_write(prepared).await {
                dsh_prelude::tracing::warn!(
                    "session projection cache: {} write for \"{}\" failed (cache stays stale): {}",
                    trigger,
                    session_id,
                    error,
                );
            }
        });
    }

    fn mark_clean(&self, session: &SessionRef) {
        let key = dirty_key(session);
        let mut dirty = self
            .dirty
            .lock()
            .expect("projection cache dirty lock poisoned");
        if let Some(state) = dirty.get_mut(&key) {
            state.pending = 0;
            if let Some(timer) = state.timer.take() {
                timer.abort();
            }
        }
    }

    fn clear_dirty(&self) {
        let mut dirty = self
            .dirty
            .lock()
            .expect("projection cache dirty lock poisoned");
        for state in dirty.values_mut() {
            if let Some(timer) = state.timer.take() {
                timer.abort();
            }
        }
        dirty.clear();
    }

    fn record_for(
        &self,
        id: &str,
        expected: &CurrentCheckpointIdentity,
    ) -> Option<CheckpointRecord> {
        let (store, _) = self.parts();
        let record = store.get(id)?;
        identity_matches(&record.identity, expected).then_some(record)
    }

    fn parts(&self) -> (&ProjectionCacheStore, &Arc<dyn ProjectionRegistryPort>) {
        let Some(store) = &self.store else {
            panic!("session projection cache is not initialized");
        };
        let Some(projections) = &self.projections else {
            panic!("session projection cache is not initialized");
        };
        (store, projections)
    }

    fn service_parts(
        &self,
    ) -> Result<
        (
            &ProjectionCacheStore,
            &Arc<dyn ProjectionRegistryPort>,
            &Arc<dyn SessionStorePort>,
        ),
        ProjectionCacheError,
    > {
        let (store, projections) = self.parts();
        let Some(sessions) = &self.sessions else {
            return Err(ProjectionCacheError::NotInitialized);
        };
        Ok((store, projections, sessions))
    }
}

impl Default for SessionProjectionCache {
    fn default() -> Self {
        Self::new()
    }
}

fn dirty_key(session: &SessionRef) -> SessionDirtyKey {
    SessionDirtyKey::of(session)
}

#[cfg(test)]
mod tests;
