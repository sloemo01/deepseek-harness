//! SQLite event lists keyed by `trace_uuid`, projected through Session persistence handles.
//!
//! Deep port of `packages/session/session-persistence-sqlite/src/sqlite.ts`.
//! The store owns the private predecessor-linked Segment schema, append-only
//! frames, pending-create identity, fork prefix sharing, routing publication,
//! and write-handle ownership. Database work is serialized through one
//! `Mutex<Connection>` because rusqlite exposes SQLite's synchronous API; the
//! public methods remain async at the persistence boundary.

use async_trait::async_trait;
use dsh_core::events::{EventEnvelope, is_known_session_event_type, validate_event_sequence};
use dsh_core::ids::{MAX_SAFE_INTEGER, SessionId, SessionLogOffset};
use dsh_core::session_header::{SessionHeader, SessionSeedEventState};
use dsh_session_session_persistence::{
    ParentForkSource, SessionAccess, SessionFormatStatus, SessionHandle, SessionHandleReadResult,
    SessionLocation, SessionPersistence, SessionPersistenceCreateOptions, SessionPersistenceError,
    SessionPersistenceRevision, SessionPersistenceSnapshot, assert_contiguous,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};
use uuid::Uuid;

use crate::{
    FrameCompression, ZstdFrameCodec, decode_event_json, decode_frame, decode_header_json,
    encode_event_json, encode_frame, encode_header_json, init_or_verify_schema,
};

use super::lease::{OwnedWriteLease, SessionLease, acquire_session_write_lease, session_dir};

/// Private Segment storage database schema version; incompatible versions are refused, never reset.
pub const SCHEMA_VERSION: u32 = 1;
pub const APPLICATION_ID: i32 = 0x4453_5043;
pub const READ_DECODE_GROUP_FRAMES: usize = 8;
pub const BUSY_TIMEOUT_MS: u64 = 5000;
pub const LIVE_WRITE_BATCH_MAX_DELAY_MS: u64 = 200;
pub const LIVE_WRITE_BATCH_MAX_EVENTS: usize = 256;
pub const COMMIT_GROUP_MAX_EVENTS: usize = 1024;

const TRACE_METADATA_SQL: &str = "SELECT t.trace_uuid, header, tail_segment_uuid, inherited_count, base_seq,
  base_seq + COALESCE((SELECT end_seq FROM frames WHERE segment_uuid = s.segment_uuid ORDER BY start_seq DESC LIMIT 1), 0) AS event_count
  FROM traces t LEFT JOIN segments s ON s.segment_uuid = t.tail_segment_uuid";

/// Branded Segment identity. It is storage-private and never appears in snapshots.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SegmentId(String);

impl SegmentId {
    fn new() -> Self {
        Self(Uuid::new_v4().to_string())
    }
    fn raw(value: String) -> Self {
        Self(value)
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SegmentId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone)]
struct Metadata {
    header: String,
    event_count: u64,
    base_seq: u64,
    tail_segment_uuid: SegmentId,
    inherited_count: u64,
}

#[derive(Debug, Clone)]
struct Segment {
    segment_uuid: SegmentId,
    parent_segment_uuid: Option<SegmentId>,
    parent_end_seq: Option<u64>,
    base_seq: u64,
    event_count: u64,
}

#[derive(Debug)]
struct PendingCreate {
    header: SessionHeader,
    inherited_count: u64,
    head: SegmentId,
}

/// One appended batch, encoded before it queued, with the settlement of its caller's append.
struct PendingAppend {
    header: SessionHeader,
    batch: Vec<EventEnvelope>,
    frames: Vec<crate::EncodedFrame>,
    resolve: tokio::sync::oneshot::Sender<Result<(), SessionPersistenceError>>,
}

type BoxedResultFuture<T> =
    Pin<Box<dyn Future<Output = Result<T, SessionPersistenceError>> + Send>>;
pub type PublishHook = Arc<dyn Fn(SessionId) -> BoxedResultFuture<()> + Send + Sync>;
pub type AcquireCreationLeaseHook =
    Arc<dyn Fn(SessionHeader) -> BoxedResultFuture<Box<dyn SessionLease>> + Send + Sync>;
pub type ReportHook = Arc<dyn Fn(SessionId, &SessionPersistenceError) + Send + Sync>;

/// Resolved settings and provider callbacks for one SQLite Segment store.
pub struct SqliteStoreOptions {
    /// Absolute database path.
    pub path: PathBuf,
    /// JSONL root holding per-Session write-lock directories and `.segments` routing records.
    pub legacy_root: PathBuf,
    /// Physical frame encoding for new writes; stored frames decode by their own codec.
    pub compression: FrameCompression,
    /// Maximum events per new frame; stored frames keep their written size.
    pub frame_events: usize,
    /// Publish a Session's routing record after its first commit.
    pub publish: PublishHook,
    /// Claim a new Session across the provider's physical backends.
    pub acquire_creation_lease: AcquireCreationLeaseHook,
    /// Observe a background live-write failure.
    pub report: ReportHook,
}

impl fmt::Debug for SqliteStoreOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SqliteStoreOptions")
            .field("path", &self.path)
            .field("legacy_root", &self.legacy_root)
            .field("compression", &self.compression)
            .field("frame_events", &self.frame_events)
            .finish_non_exhaustive()
    }
}

/// Result of scanning durable and pending SQLite metadata.
#[derive(Debug)]
pub struct SqliteScanResult {
    pub entries: Vec<SessionPersistenceSnapshot>,
    pub omitted: HashSet<SessionId>,
}

fn sqlite_error(error: rusqlite::Error) -> SessionPersistenceError {
    SessionPersistenceError::storage("SESSION_STORAGE_SQLITE", error.to_string())
}

fn corruption(message: impl Into<String>) -> SessionPersistenceError {
    SessionPersistenceError::corruption(message)
}

fn invalid_u64(context: &str, value: i64) -> Result<u64, SessionPersistenceError> {
    if value < 0 {
        return Err(corruption(format!(
            "{context} must be a non-negative integer"
        )));
    }
    u64::try_from(value).map_err(|_| corruption(format!("{context} exceeds u64")))
}

fn unknown_outcome_error(detail: impl AsRef<str>) -> SessionPersistenceError {
    let detail = detail.as_ref();
    let message = if detail.is_empty() {
        "SQLite transaction outcome is unknown; Segment storage is unusable until the session persistence plugin restarts".to_owned()
    } else {
        format!(
            "SQLite transaction outcome is unknown; Segment storage is unusable until the session persistence plugin restarts: {detail}"
        )
    };
    SessionPersistenceError::storage("SESSION_STORAGE_UNKNOWN", message)
}

fn storage_closed() -> SessionPersistenceError {
    SessionPersistenceError::storage("SESSION_STORAGE_CLOSED", "SQLite persistence is closing")
}

fn is_publication_failure(error: &SessionPersistenceError) -> bool {
    matches!(
        error,
        SessionPersistenceError::Storage {
            code: "SESSION_STORAGE_PUBLICATION",
            ..
        }
    )
}

fn failure_error(code: &str, message: &str) -> SessionPersistenceError {
    match code {
        "SESSION_STORAGE_UNKNOWN" => {
            SessionPersistenceError::storage("SESSION_STORAGE_UNKNOWN", message)
        }
        "SESSION_STORAGE_PUBLICATION" => {
            SessionPersistenceError::storage("SESSION_STORAGE_PUBLICATION", message)
        }
        "SESSION_STORAGE_CLOSED" => {
            SessionPersistenceError::storage("SESSION_STORAGE_CLOSED", message)
        }
        _ => SessionPersistenceError::storage("SESSION_STORAGE_FAILED", message),
    }
}

/// Reconstitute a failure for each member of a rejected commit group. The
/// TypeScript implementation can share one Error object; Rust errors are not
/// cloneable, so each caller receives an equivalent typed copy.
fn clone_persistence_error(error: &SessionPersistenceError) -> SessionPersistenceError {
    match error {
        SessionPersistenceError::NotFound { session_id } => SessionPersistenceError::NotFound {
            session_id: session_id.clone(),
        },
        SessionPersistenceError::AlreadyExists { session_id } => {
            SessionPersistenceError::AlreadyExists {
                session_id: session_id.clone(),
            }
        }
        SessionPersistenceError::AlreadyOwned { session_id } => {
            SessionPersistenceError::AlreadyOwned {
                session_id: session_id.clone(),
            }
        }
        SessionPersistenceError::ReadOnly {
            session_id,
            operation,
        } => SessionPersistenceError::ReadOnly {
            session_id: session_id.clone(),
            operation,
        },
        SessionPersistenceError::OwnershipLost { session_id } => {
            SessionPersistenceError::OwnershipLost {
                session_id: session_id.clone(),
            }
        }
        SessionPersistenceError::HandleClosed {
            session_id,
            operation,
        } => SessionPersistenceError::HandleClosed {
            session_id: session_id.clone(),
            operation,
        },
        SessionPersistenceError::Corruption { message } => {
            SessionPersistenceError::corruption(message.clone())
        }
        SessionPersistenceError::FormatUnsupported { message, location } => {
            SessionPersistenceError::FormatUnsupported {
                message: message.clone(),
                location: location.clone(),
            }
        }
        SessionPersistenceError::Storage { code, message } => {
            SessionPersistenceError::storage(code, message.clone())
        }
        SessionPersistenceError::InvalidArgument(message) => {
            SessionPersistenceError::InvalidArgument(message.clone())
        }
        SessionPersistenceError::Io(error) => {
            SessionPersistenceError::Io(std::io::Error::new(error.kind(), error.to_string()))
        }
    }
}

fn sha256_hex(raw: &str) -> String {
    Sha256::digest(raw.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
fn no_report() -> ReportHook {
    Arc::new(|_, _| {})
}

struct StoreSharedState {
    failure: Option<(String, String)>,
    pending_creates: HashMap<String, PendingCreate>,
    /// Insertion order of pending creates; scan exposes it after sorted durable rows.
    pending_order: Vec<String>,
    /// Appended batches awaiting the next group commit, in arrival order.
    commit_queue: VecDeque<PendingAppend>,
    commit_drain_active: bool,
    writers: HashSet<String>,
    handles: Vec<Weak<SqliteSessionHandleShared>>,
}

impl StoreSharedState {
    fn pending_insert(&mut self, id: &SessionId, pending: PendingCreate) {
        let key = id.as_str().to_owned();
        if !self.pending_creates.contains_key(&key) {
            self.pending_order.push(key.clone());
        }
        self.pending_creates.insert(key, pending);
    }

    fn pending_remove(&mut self, id: &str) -> Option<PendingCreate> {
        let removed = self.pending_creates.remove(id);
        if removed.is_some() {
            self.pending_order.retain(|key| key != id);
        }
        removed
    }
}

struct StoreState {
    conn: Option<Connection>,
    closing: bool,
    shared: StoreSharedState,
}

struct SqliteStoreInner {
    options: SqliteStoreOptions,
    state: Mutex<StoreState>,
    close_lock: tokio::sync::Mutex<()>,
}

struct NativeZstdFrameCodec;

impl ZstdFrameCodec for NativeZstdFrameCodec {
    fn compress(&self, utf8: &[u8], level: i32) -> Result<Vec<u8>, String> {
        zstd::stream::encode_all(utf8, level).map_err(|error| error.to_string())
    }

    fn decompress(&self, compressed: &[u8]) -> Result<Vec<u8>, String> {
        zstd::stream::decode_all(compressed).map_err(|error| error.to_string())
    }
}

/// Trace persistence over private predecessor-linked Segments in one SQLite database.
#[derive(Clone)]
pub struct SqliteStore {
    inner: Arc<SqliteStoreInner>,
}

impl SqliteStore {
    pub fn new(mut options: SqliteStoreOptions) -> Self {
        options.frame_events = options.frame_events.max(1);
        Self {
            inner: Arc::new(SqliteStoreInner {
                options,
                close_lock: tokio::sync::Mutex::new(()),
                state: Mutex::new(StoreState {
                    conn: None,
                    closing: false,
                    shared: StoreSharedState {
                        failure: None,
                        pending_creates: HashMap::new(),
                        pending_order: Vec::new(),
                        commit_queue: VecDeque::new(),
                        commit_drain_active: false,
                        writers: HashSet::new(),
                        handles: Vec::new(),
                    },
                }),
            }),
        }
    }

    /// Absolute database path, recorded in routing records.
    pub fn path(&self) -> &Path {
        &self.inner.options.path
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, StoreState> {
        self.inner
            .state
            .lock()
            .expect("sqlite store mutex poisoned")
    }

    fn state_error(state: &StoreState) -> Result<(), SessionPersistenceError> {
        if let Some((code, message)) = &state.shared.failure {
            return Err(failure_error(code, message));
        }
        Ok(())
    }

    fn check_state(state: &StoreState) -> Result<(), SessionPersistenceError> {
        if state.closing {
            return Err(storage_closed());
        }
        Self::state_error(state)
    }

    fn check_ready(&self) -> Result<(), SessionPersistenceError> {
        Self::check_state(&self.lock_state())
    }

    fn database_file_exists(&self) -> Result<bool, SessionPersistenceError> {
        match std::fs::metadata(&self.inner.options.path) {
            Ok(_) => Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error.into()),
        }
    }

    /// Whether a filesystem rejection reports a missing path.
    pub fn is_absent(error: &std::io::Error) -> bool {
        error.kind() == std::io::ErrorKind::NotFound
    }

    /// Refuse use or creation while routing records claim a database that is missing.
    pub async fn assert_routing_database(&self) -> Result<(), SessionPersistenceError> {
        if self.lock_state().conn.is_some() || self.database_file_exists()? {
            return Ok(());
        }
        let routing = self.inner.options.legacy_root.join(".segments");
        let entries = match std::fs::read_dir(&routing) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let mut has_record = false;
        for entry in entries {
            let entry = entry?;
            if entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "json")
            {
                has_record = true;
                break;
            }
        }
        if !has_record || self.database_file_exists()? {
            return Ok(());
        }
        Err(SessionPersistenceError::storage(
            "SESSION_STORAGE_MISSING",
            "The Segment database is missing but routing records remain; restore the database before using Sessions",
        ))
    }

    fn ensure_posix_directory(target: &Path) -> Result<(), SessionPersistenceError> {
        #[cfg(windows)]
        {
            // Windows cannot fsync a directory handle. Namespace durability is
            // instead supplied by write-through MoveFileExW publication of each
            // missing leaf, matching the oracle's win32 helper.
            let text = target.to_string_lossy();
            super::win32::ensure_durable_directory_win32_blocking(&text).map_err(|error| {
                SessionPersistenceError::storage("SESSION_STORAGE_SQLITE", error.to_string())
            })?;
            return Ok(());
        }
        #[cfg(not(windows))]
        {
            let mut missing = Vec::new();
            let mut cursor = target;
            while !cursor.exists() {
                missing.push(cursor.to_path_buf());
                let Some(parent) = cursor.parent() else { break };
                cursor = parent;
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                let mut builder = std::fs::DirBuilder::new();
                builder.recursive(true).mode(0o700);
                builder.create(target)?;
            }
            #[cfg(not(unix))]
            std::fs::create_dir_all(target)?;
            // Persist newly created directory entries by fsyncing each parent chain.
            // Directory fsync is meaningful on POSIX and intentionally skipped on Windows.
            for created in missing.iter().rev() {
                let Some(parent) = created.parent() else {
                    continue;
                };
                let directory = std::fs::File::open(parent)?;
                directory.sync_all()?;
            }
            if let Some(parent) = target.parent() {
                let directory = std::fs::File::open(parent)?;
                directory.sync_all()?;
            }
            Ok(())
        }
    }

    fn open_database_file(&self) -> Result<Connection, SessionPersistenceError> {
        let path = &self.inner.options.path;
        if let Some(parent) = path.parent() {
            Self::ensure_posix_directory(parent)?;
        }
        Self::ensure_posix_directory(&self.inner.options.legacy_root.join(".segments"))?;
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
        {
            Ok(file) => drop(file),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error.into()),
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut permissions = std::fs::metadata(path)?.permissions();
            permissions.set_mode(0o600);
            std::fs::set_permissions(path, permissions)?;
        }
        let conn = Connection::open(path).map_err(sqlite_error)?;
        conn.busy_timeout(Duration::from_millis(BUSY_TIMEOUT_MS))
            .map_err(sqlite_error)?;
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA synchronous = FULL;")
            .map_err(sqlite_error)?;
        let deadline = Instant::now() + Duration::from_millis(BUSY_TIMEOUT_MS);
        loop {
            match conn.execute_batch("PRAGMA journal_mode = WAL") {
                Ok(()) => break,
                Err(error) => {
                    let busy = match &error {
                        rusqlite::Error::SqliteFailure(code, _) => code.extended_code & 0xff == 5,
                        _ => false,
                    };
                    if !busy || Instant::now() >= deadline {
                        return Err(sqlite_error(error));
                    }
                    std::thread::yield_now();
                }
            }
        }
        init_or_verify_schema(&conn)?;
        Ok(conn)
    }

    fn ensure_connection(&self) -> Result<(), SessionPersistenceError> {
        let state = self.lock_state();
        Self::check_state(&state)?;
        if state.conn.is_some() {
            return Ok(());
        }
        drop(state);
        // The routing check and database creation happen outside the mutex; the
        // second existence check inside the mutex prevents duplicate initialization.
        let database_exists = self.database_file_exists()?;
        if !database_exists {
            // assertRoutingDatabase is a no-op for an absent routing directory.
            let routing = self.inner.options.legacy_root.join(".segments");
            let mut has_record = false;
            match std::fs::read_dir(&routing) {
                Ok(entries) => {
                    for entry in entries {
                        if entry?
                            .path()
                            .extension()
                            .is_some_and(|extension| extension == "json")
                        {
                            has_record = true;
                            break;
                        }
                    }
                }
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(error.into()),
            }
            if has_record && !self.database_file_exists()? {
                return Err(SessionPersistenceError::storage(
                    "SESSION_STORAGE_MISSING",
                    "The Segment database is missing but routing records remain; restore the database before using Sessions",
                ));
            }
        }
        let conn = self.open_database_file()?;
        let mut state = self.lock_state();
        Self::check_state(&state)?;
        if state.conn.is_none() {
            state.conn = Some(conn);
        }
        Ok(())
    }

    fn transaction<T>(
        conn: &Connection,
        state: &mut StoreSharedState,
        mode: &str,
        operation: impl FnOnce(&mut StoreSharedState) -> Result<T, SessionPersistenceError>,
    ) -> Result<T, SessionPersistenceError> {
        if let Some((code, message)) = &state.failure {
            return Err(failure_error(code, message));
        }
        conn.execute_batch(&format!("BEGIN {mode}"))
            .map_err(sqlite_error)?;
        let result = match operation(state) {
            Ok(result) => result,
            Err(error) => {
                if !conn.is_autocommit()
                    && let Err(rollback) = conn.execute_batch("ROLLBACK")
                {
                    let detail =
                        format!("SQLite operation and rollback failed: {error}; {rollback}");
                    let unknown = unknown_outcome_error(detail);
                    if let SessionPersistenceError::Storage { code, message } = &unknown {
                        state.failure = Some(((*code).to_owned(), message.clone()));
                    }
                    return Err(unknown);
                }
                return Err(error);
            }
        };
        match conn.execute_batch("COMMIT") {
            Ok(()) => Ok(result),
            Err(commit) => {
                let mut detail = format!("SQLite COMMIT failed: {commit}");
                if !conn.is_autocommit()
                    && let Err(rollback) = conn.execute_batch("ROLLBACK")
                {
                    detail = format!("SQLite COMMIT and ROLLBACK failed: {commit}; {rollback}");
                }
                let unknown = unknown_outcome_error(detail);
                if let SessionPersistenceError::Storage { code, message } = &unknown {
                    state.failure = Some(((*code).to_owned(), message.clone()));
                }
                Err(unknown)
            }
        }
    }

    fn with_connection<T>(
        &self,
        operation: impl FnOnce(&Connection, &mut StoreSharedState) -> Result<T, SessionPersistenceError>,
    ) -> Result<T, SessionPersistenceError> {
        self.ensure_connection()?;
        let mut state = self.lock_state();
        Self::check_state(&state)?;
        let conn = state.conn.take().ok_or_else(|| {
            SessionPersistenceError::storage(
                "SESSION_STORAGE_CLOSED",
                "SQLite persistence is closing",
            )
        })?;
        let result = operation(&conn, &mut state.shared);
        state.conn = Some(conn);
        result
    }

    fn parse_metadata_row(row: &rusqlite::Row<'_>) -> Result<Metadata, SessionPersistenceError> {
        let header: String = row.get(1).map_err(sqlite_error)?;
        let tail: String = row.get(2).map_err(sqlite_error)?;
        let inherited: i64 = row.get(3).map_err(sqlite_error)?;
        let base: i64 = row.get(4).map_err(sqlite_error)?;
        let count: i64 = row.get(5).map_err(sqlite_error)?;
        Ok(Metadata {
            header,
            event_count: invalid_u64("stored SQLite trace event_count", count)?,
            base_seq: invalid_u64("stored SQLite trace base_seq", base)?,
            tail_segment_uuid: SegmentId::raw(tail),
            inherited_count: invalid_u64("stored SQLite inherited_count", inherited)?,
        })
    }

    fn row(conn: &Connection, id: &SessionId) -> Result<Option<Metadata>, SessionPersistenceError> {
        conn.query_row(
            &format!("{TRACE_METADATA_SQL} WHERE t.trace_uuid = ?1"),
            params![id.as_str()],
            |row| Ok(Self::parse_metadata_row(row)),
        )
        .optional()
        .map_err(sqlite_error)?
        .transpose()
    }

    fn parse_segment_row(row: &rusqlite::Row<'_>) -> Result<Segment, SessionPersistenceError> {
        let segment_uuid = SegmentId::raw(row.get::<_, String>(0).map_err(sqlite_error)?);
        let parent_segment_uuid = row
            .get::<_, Option<String>>(1)
            .map_err(sqlite_error)?
            .map(SegmentId::raw);
        let parent_end_seq = row.get::<_, Option<i64>>(2).map_err(sqlite_error)?;
        let base_seq = row.get::<_, i64>(3).map_err(sqlite_error)?;
        let event_count = row.get::<_, i64>(4).map_err(sqlite_error)?;
        let segment = Segment {
            segment_uuid,
            parent_segment_uuid,
            parent_end_seq: parent_end_seq
                .map(|value| invalid_u64("stored SQLite parent_end_seq", value))
                .transpose()?,
            base_seq: invalid_u64("stored SQLite segment base_seq", base_seq)?,
            event_count: invalid_u64("stored SQLite segment event_count", event_count)?,
        };
        match (&segment.parent_segment_uuid, segment.parent_end_seq) {
            (None, None) if segment.base_seq == 0 => {}
            (Some(parent), Some(_)) if parent != &segment.segment_uuid => {}
            _ => {
                return Err(corruption(format!(
                    "stored SQLite segment \"{}\" metadata is invalid",
                    segment.segment_uuid
                )));
            }
        }
        Ok(segment)
    }

    fn segment(conn: &Connection, id: &SegmentId) -> Result<Segment, SessionPersistenceError> {
        conn.query_row(
            "SELECT s.segment_uuid, s.parent_segment_uuid, s.parent_end_seq, s.base_seq,
              COALESCE((SELECT end_seq FROM frames WHERE segment_uuid = s.segment_uuid ORDER BY start_seq DESC LIMIT 1), 0) AS event_count
              FROM segments s WHERE segment_uuid = ?1",
            params![id.as_str()],
            |row| Ok(Self::parse_segment_row(row)),
        )
        .optional()
        .map_err(sqlite_error)?
        .ok_or_else(|| corruption("Trace references a missing segment"))?
    }

    fn indexed_parent(
        conn: &Connection,
        id: &SegmentId,
        offset: u64,
    ) -> Result<Vec<Segment>, SessionPersistenceError> {
        let mut statement = conn
            .prepare(
                "SELECT s.segment_uuid, s.parent_segment_uuid, s.parent_end_seq, s.base_seq,
                  COALESCE((SELECT end_seq FROM frames WHERE segment_uuid = s.segment_uuid ORDER BY start_seq DESC LIMIT 1), 0) AS event_count
                  FROM segment_ancestors a JOIN segments s ON s.segment_uuid = a.ancestor_uuid
                  WHERE a.segment_uuid = ?1 AND (s.base_seq > ?2 OR s.base_seq + a.end_seq > ?2)",
            )
            .map_err(sqlite_error)?;
        let rows = statement
            .query_map(params![id.as_str(), offset as i64], |row| {
                Ok(Self::parse_segment_row(row))
            })
            .map_err(sqlite_error)?;
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(sqlite_error)?
            .into_iter()
            .collect::<Result<Vec<_>, _>>()
    }

    fn new_segment(
        conn: &Connection,
        id: &SegmentId,
        parent: Option<&Segment>,
        end: u64,
    ) -> Result<(), SessionPersistenceError> {
        let base = parent.map_or(0, |parent| parent.base_seq + end);
        conn.execute(
            "INSERT INTO segments VALUES (?1, ?2, ?3, ?4)",
            params![
                id.as_str(),
                parent.map(|parent| parent.segment_uuid.as_str()),
                parent.map(|_| end as i64),
                base as i64
            ],
        )
        .map_err(sqlite_error)?;
        Ok(())
    }

    fn insert_frames(
        conn: &Connection,
        segment: &SegmentId,
        start: u64,
        frames: &[crate::EncodedFrame],
    ) -> Result<(), SessionPersistenceError> {
        let mut sequence = start;
        for frame in frames {
            let end = sequence + frame.count as u64;
            conn.execute(
                "INSERT INTO frames (segment_uuid, start_seq, end_seq, codec, payload) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![segment.as_str(), sequence as i64, end as i64, frame.codec, frame.bytes],
            )
            .map_err(sqlite_error)?;
            sequence = end;
        }
        Ok(())
    }

    fn insert_trace(
        conn: &Connection,
        header: &SessionHeader,
        head: &SegmentId,
        inherited_count: u64,
        frames: &[crate::EncodedFrame],
    ) -> Result<(), SessionPersistenceError> {
        let inherited = SessionLogOffset::try_from(inherited_count)
            .map_err(|error| SessionPersistenceError::InvalidArgument(error.to_owned()))?;
        let encoded_header = encode_header_json(header, Some(inherited))?;
        conn.execute(
            "INSERT INTO traces VALUES (?1, ?2, ?3, ?4)",
            params![
                header.id.as_str(),
                encoded_header,
                head.as_str(),
                inherited_count as i64
            ],
        )
        .map_err(sqlite_error)?;
        Self::insert_frames(conn, head, 0, frames)
    }

    /// Return durable metadata, materializing a pending create in the caller's transaction.
    fn ensure_row(
        conn: &Connection,
        state: &mut StoreSharedState,
        header: &SessionHeader,
    ) -> Result<Metadata, SessionPersistenceError> {
        if let Some(row) = Self::row(conn, &header.id)? {
            if state.pending_creates.contains_key(header.id.as_str()) {
                return Err(SessionPersistenceError::AlreadyExists {
                    session_id: header.id.clone(),
                });
            }
            return Ok(row);
        }
        let Some(pending) = state.pending_creates.get(header.id.as_str()) else {
            return Err(SessionPersistenceError::NotFound {
                session_id: header.id.clone(),
            });
        };
        let head = pending.head.clone();
        Self::new_segment(conn, &head, None, 0)?;
        Self::insert_trace(conn, &pending.header, &head, pending.inherited_count, &[])?;
        Self::row(conn, &header.id)?
            .ok_or_else(|| corruption("Committed Session metadata is unavailable"))
    }

    fn encode_batch(
        &self,
        batch: &[EventEnvelope],
    ) -> Result<Vec<crate::EncodedFrame>, SessionPersistenceError> {
        let mut frames = Vec::new();
        for chunk in batch.chunks(self.inner.options.frame_events.max(1)) {
            let mut lines = Vec::with_capacity(chunk.len());
            for event in chunk {
                lines.push(encode_event_json(event)?);
            }
            frames.push(encode_frame(
                &lines,
                self.inner.options.compression,
                Some(&NativeZstdFrameCodec),
            )?);
        }
        Ok(frames)
    }

    fn materialize_header(
        header: &SessionHeader,
        inherited_count: u64,
    ) -> Result<SessionHeader, SessionPersistenceError> {
        let inherited = SessionLogOffset::try_from(inherited_count)
            .map_err(|error| SessionPersistenceError::InvalidArgument(error.to_owned()))?;
        let raw = encode_header_json(header, Some(inherited))?;
        decode_header_json(&raw)
    }

    fn parse_header(
        &self,
        id: &SessionId,
        text: &str,
    ) -> Result<SessionHeader, SessionPersistenceError> {
        match decode_header_json(text) {
            Ok(header) => Ok(header),
            Err(error @ SessionPersistenceError::FormatUnsupported { .. }) => Err(error),
            Err(SessionPersistenceError::Corruption { message }) => Err(corruption(format!(
                "session \"{id}\": stored SQLite header is invalid: {message}"
            ))),
            Err(error) => Err(error),
        }
    }

    /// Locate the Segment a fork of `source` at `end` attaches to through the ancestor index.
    fn cut(
        conn: &Connection,
        source: &Metadata,
        end: u64,
    ) -> Result<(Option<Segment>, u64), SessionPersistenceError> {
        if end == 0 {
            return Ok((None, 0));
        }
        let tail = Self::segment(conn, &source.tail_segment_uuid)?;
        if end >= tail.base_seq {
            return Ok((Some(tail.clone()), end - tail.base_seq));
        }
        let raw = conn
            .query_row(
                "SELECT s.segment_uuid, s.parent_segment_uuid, s.parent_end_seq, s.base_seq,
                  COALESCE((SELECT end_seq FROM frames WHERE segment_uuid = s.segment_uuid ORDER BY start_seq DESC LIMIT 1), 0) AS event_count,
                  a.end_seq AS visible_end
                  FROM segment_ancestors a JOIN segments s ON s.segment_uuid = a.ancestor_uuid
                  WHERE a.segment_uuid = ?1 AND s.base_seq <= ?2 ORDER BY s.base_seq DESC, a.end_seq DESC LIMIT 1",
                params![tail.segment_uuid.as_str(), end as i64],
                |row| {
                    let visible: i64 = row.get(5)?;
                    Ok((Self::parse_segment_row(row), visible))
                },
            )
            .optional()
            .map_err(sqlite_error)?
            .ok_or_else(|| corruption("Invalid Trace segment chain"))?;
        let (parent, visible) = raw;
        let parent = parent?;
        let visible = invalid_u64("stored SQLite predecessor visible_end", visible)?;
        let within = end.saturating_sub(parent.base_seq);
        if within > visible || within > parent.event_count {
            return Err(corruption("Invalid segment offset"));
        }
        Ok((Some(parent), within))
    }

    /// Reserve a fresh Trace, or commit fork history and its shared prefix in one transaction.
    pub async fn create(
        &self,
        header: SessionHeader,
        options: SessionPersistenceCreateOptions,
    ) -> Result<SqliteSessionHandle, SessionPersistenceError> {
        self.check_ready()?;
        let inherited = options
            .inherited_event_count
            .map_or(0, SessionLogOffset::get);
        let meta = Self::materialize_header(&header, inherited)?;
        {
            let state = self.lock_state();
            if state.shared.pending_creates.contains_key(meta.id.as_str())
                || state.shared.writers.contains(meta.id.as_str())
            {
                return Err(SessionPersistenceError::AlreadyExists {
                    session_id: meta.id,
                });
            }
        }
        if self.stat(&meta.id).await?.is_some() {
            return Err(SessionPersistenceError::AlreadyExists {
                session_id: meta.id,
            });
        }
        self.assert_routing_database().await?;
        self.check_ready()?;
        if options.parent_source.is_some() {
            return self
                .create_fork(
                    meta,
                    inherited,
                    options.parent_source.expect("checked above"),
                )
                .await;
        }
        let head = SegmentId::new();
        {
            let mut state = self.lock_state();
            state.shared.pending_insert(
                &meta.id,
                PendingCreate {
                    header: meta.clone(),
                    inherited_count: inherited,
                    head,
                },
            );
        }
        match self
            .admit(meta.clone(), SessionAccess::Write, inherited, true, None)
            .await
        {
            Ok(handle) => Ok(handle),
            Err(error) => {
                self.lock_state().shared.pending_remove(meta.id.as_str());
                Err(error)
            }
        }
    }

    async fn create_fork(
        &self,
        header: SessionHeader,
        inherited_count: u64,
        source: ParentForkSource,
    ) -> Result<SqliteSessionHandle, SessionPersistenceError> {
        // A live parent writer drains its admitted events first so the shared
        // prefix is durable; an already-closing writer is joined instead.
        let parent_writer = {
            let state = self.lock_state();
            state.shared.handles.iter().find_map(|weak| {
                let shared = weak.upgrade()?;
                (shared.access == SessionAccess::Write && shared.header.id == source.session_id)
                    .then_some(shared)
            })
        };
        if let Some(shared) = parent_writer {
            let close_started = {
                let state = shared.state.lock().expect("sqlite handle mutex poisoned");
                state.closing || state.closed
            };
            if close_started {
                drop(shared.close_lock.lock().await);
            } else {
                SqliteSessionHandle { shared }.flush().await?;
            }
        }
        // `parentSource.events` is the complete child history from seq 0; the
        // sharing backend persists only the private suffix after `endSeq` and
        // references the parent's durable prefix through Segment ancestry.
        let end_index = usize::try_from(source.end_seq.get()).map_err(|_| {
            SessionPersistenceError::InvalidArgument("fork endSeq exceeds usize".into())
        })?;
        let events = source.events.get(end_index..).unwrap_or(&[]).to_vec();
        let cursor = SessionLogOffset::try_from(source.end_seq.get())
            .map_err(|error| SessionPersistenceError::InvalidArgument(error.to_owned()))?;
        assert_contiguous(&header.id, &events, cursor)?;
        let frames = self.encode_batch(&events)?;
        let lease = self.acquire_write_lease(&header, true).await?;
        let handle = self
            .admit(
                header.clone(),
                SessionAccess::Write,
                inherited_count,
                false,
                Some(lease),
            )
            .await?;
        let result = self.with_connection(|conn, state| {
            Self::transaction(conn, state, "IMMEDIATE", |_state| {
                if Self::row(conn, &header.id)?.is_some() {
                    return Err(SessionPersistenceError::AlreadyExists {
                        session_id: header.id.clone(),
                    });
                }
                let parent = Self::row(conn, &source.session_id)?.ok_or_else(|| {
                    SessionPersistenceError::NotFound {
                        session_id: source.session_id.clone(),
                    }
                })?;
                if source.end_seq.get() > parent.event_count {
                    return Err(SessionPersistenceError::storage(
                        "SESSION_FORK_PREFIX_NOT_PERSISTED",
                        format!(
                            "Parent Session \"{}\" is not persisted through {} events",
                            source.session_id,
                            source.end_seq.get()
                        ),
                    ));
                }
                let (parent_segment, within) = Self::cut(conn, &parent, source.end_seq.get())?;
                let head = SegmentId::new();
                Self::new_segment(conn, &head, parent_segment.as_ref(), within)?;
                Self::insert_trace(conn, &header, &head, inherited_count, &frames)
            })
        });
        match result {
            Ok(()) => {
                self.route(&header.id).await?;
                Ok(handle)
            }
            Err(error) => {
                let close_error = handle.close().await.err();
                if let Some(close_error) = close_error {
                    return Err(SessionPersistenceError::storage(
                        "SESSION_STORAGE_FAILED",
                        format!("Fork creation and handle cleanup failed: {error}; {close_error}"),
                    ));
                }
                Err(error)
            }
        }
    }

    /// Acquire a handle over the original stored identity.
    pub async fn open(
        &self,
        id: &SessionId,
        access: SessionAccess,
    ) -> Result<SqliteSessionHandle, SessionPersistenceError> {
        self.open_with_ownership(id, access, None).await
    }

    /// Open while transferring an already-held import/write ownership lease.
    pub async fn open_with_ownership(
        &self,
        id: &SessionId,
        access: SessionAccess,
        ownership: Option<OwnedWriteLease>,
    ) -> Result<SqliteSessionHandle, SessionPersistenceError> {
        self.check_ready()?;
        if access == SessionAccess::Read {
            // Readers join a write handle's already-started close before they
            // inspect metadata, so no final live batch can commit behind them.
            let writer = {
                let state = self.lock_state();
                state.shared.handles.iter().find_map(|weak| {
                    let shared = weak.upgrade()?;
                    (shared.access == SessionAccess::Write && shared.header.id == *id)
                        .then_some(shared)
                })
            };
            if let Some(shared) = writer {
                let close_started = {
                    let state = shared.state.lock().expect("sqlite handle mutex poisoned");
                    state.closing || state.closed
                };
                if close_started {
                    drop(shared.close_lock.lock().await);
                }
            }
        }
        let pending = {
            let state = self.lock_state();
            state
                .shared
                .pending_creates
                .get(id.as_str())
                .map(|pending| (pending.header.clone(), pending.inherited_count))
        };
        if let Some((header, inherited)) = pending {
            return self.admit(header, access, inherited, true, ownership).await;
        }
        if !self.database_file_exists()? {
            return Err(SessionPersistenceError::NotFound {
                session_id: id.clone(),
            });
        }
        self.ensure_connection()?;
        let (row, header) = self.with_connection(|conn, _state| {
            let row = Self::row(conn, id)?.ok_or_else(|| SessionPersistenceError::NotFound {
                session_id: id.clone(),
            })?;
            let header = self.parse_header(id, &row.header)?;
            if header.id != *id {
                return Err(corruption("SQLite Trace identity mismatch"));
            }
            Ok((row, header))
        })?;
        let handle = self
            .admit(
                header.clone(),
                access,
                row.inherited_count,
                false,
                ownership,
            )
            .await?;
        if access == SessionAccess::Write {
            match self.read_events(&header, 0, usize::MAX).await {
                Ok(events) => handle.prime(events),
                Err(error) => {
                    let close_error = handle.close().await.err();
                    if let Some(close_error) = close_error {
                        return Err(SessionPersistenceError::storage(
                            "SESSION_STORAGE_FAILED",
                            format!(
                                "SQLite open and handle cleanup failed: {error}; {close_error}"
                            ),
                        ));
                    }
                    return Err(error);
                }
            }
        }
        Ok(handle)
    }

    /// Claim existing Session ownership for a legacy import and subsequent write open.
    pub async fn acquire_session_lease(
        &self,
        header: &SessionHeader,
    ) -> Result<OwnedWriteLease, SessionPersistenceError> {
        self.check_ready()?;
        self.acquire_write_lease(header, false).await
    }

    /// Import a validated legacy log as one independent root Segment under caller-held ownership.
    pub async fn import_legacy(
        &self,
        header: &SessionHeader,
        inherited_count: SessionLogOffset,
        events: &[EventEnvelope],
    ) -> Result<(), SessionPersistenceError> {
        self.check_ready()?;
        let stored_header = Self::materialize_header(header, inherited_count.get())?;
        assert_contiguous(&header.id, events, SessionLogOffset::ZERO)?;
        let frames = self.encode_batch(events)?;
        self.with_connection(|conn, state| {
            Self::transaction(conn, state, "IMMEDIATE", |_state| {
                if Self::row(conn, &header.id)?.is_some() {
                    return Err(SessionPersistenceError::AlreadyExists {
                        session_id: header.id.clone(),
                    });
                }
                let head = SegmentId::new();
                Self::new_segment(conn, &head, None, 0)?;
                Self::insert_trace(conn, &stored_header, &head, inherited_count.get(), &frames)
            })
        })?;
        self.route(&header.id).await
    }

    async fn route(&self, id: &SessionId) -> Result<(), SessionPersistenceError> {
        let publish = Arc::clone(&self.inner.options.publish);
        if let Err(_error) = publish(id.clone()).await {
            return Err(SessionPersistenceError::storage(
                "SESSION_STORAGE_PUBLICATION",
                "Session history committed, but routing publication failed; close and reopen the Session",
            ));
        }
        Ok(())
    }

    async fn acquire_write_lease(
        &self,
        header: &SessionHeader,
        created: bool,
    ) -> Result<OwnedWriteLease, SessionPersistenceError> {
        self.ensure_connection()?;
        let database = std::fs::canonicalize(&self.inner.options.path)?;
        let database_text = database.to_string_lossy();
        let shared_dir = PathBuf::from(format!("{database_text}.session-locks"))
            .join(sha256_hex(header.id.as_str()));
        let shared = acquire_session_write_lease(&shared_dir, &header.id).await?;
        let artifact = if created {
            let acquire = Arc::clone(&self.inner.options.acquire_creation_lease);
            acquire(header.clone()).await
        } else {
            let dir = session_dir(
                &self.inner.options.legacy_root,
                header.cwd.as_deref(),
                &header.id,
            )?;
            acquire_session_write_lease(dir, &header.id).await
        };
        match artifact {
            Ok(artifact) => Ok(OwnedWriteLease::new(vec![artifact, shared])),
            Err(error) => {
                if let Err(release_error) = OwnedWriteLease::single(shared).release().await {
                    return Err(SessionPersistenceError::storage(
                        "SESSION_STORAGE_FAILED",
                        format!(
                            "SQLite write ownership acquisition and rollback failed: {error}; {release_error}"
                        ),
                    ));
                }
                Err(error)
            }
        }
    }

    async fn admit(
        &self,
        header: SessionHeader,
        access: SessionAccess,
        inherited_count: u64,
        created: bool,
        ownership: Option<OwnedWriteLease>,
    ) -> Result<SqliteSessionHandle, SessionPersistenceError> {
        if access == SessionAccess::Write
            && self
                .lock_state()
                .shared
                .writers
                .contains(header.id.as_str())
        {
            return Err(SessionPersistenceError::AlreadyOwned {
                session_id: header.id,
            });
        }
        let lease = if access == SessionAccess::Write && !created {
            match ownership {
                Some(lease) => Some(lease),
                None => Some(self.acquire_write_lease(&header, false).await?),
            }
        } else {
            ownership
        };
        let shared = Arc::new(SqliteSessionHandleShared {
            store: self.clone(),
            header: header.clone(),
            access,
            inherited_event_count: SessionLogOffset::try_from(inherited_count)
                .map_err(|error| SessionPersistenceError::InvalidArgument(error.to_owned()))?,
            state: Mutex::new(HandleState::default()),
            live: Mutex::new(Vec::new()),
            primed: Mutex::new(None),
            lease: Mutex::new(lease),
            write_lock: tokio::sync::Mutex::new(()),
            drain_lock: tokio::sync::Mutex::new(()),
            close_lock: tokio::sync::Mutex::new(()),
        });
        {
            let mut state = self.lock_state();
            state.shared.handles.push(Arc::downgrade(&shared));
            if access == SessionAccess::Write {
                state.shared.writers.insert(header.id.as_str().to_owned());
            }
        }
        Ok(SqliteSessionHandle { shared })
    }

    fn location(&self) -> SessionLocation {
        SessionLocation {
            kind: "sqlite".into(),
            path: self.inner.options.path.clone(),
        }
    }

    /// Apply the common stored-event refusal rules before adopting a decoded window.
    /// This intentionally stays local rather than using the persistence crate's
    /// whole-log sequence helper: SQLite supports nonzero offset windows, while
    /// that helper currently assumes a complete prefix.
    fn validate_stored_vocabulary(
        &self,
        header: &SessionHeader,
        events: &[EventEnvelope],
    ) -> Result<(), SessionPersistenceError> {
        for event in events {
            if !is_known_session_event_type(&event.kind) && event.ignorable != Some(true) {
                return Err(SessionPersistenceError::format_unsupported(
                    format!(
                        "session \"{}\" contains event type \"{}\" (seq {}) unknown to this harness and not marked ignorable; refusing to interpret the log — it was likely written by a newer harness",
                        header.id,
                        event.kind,
                        event.seq.get()
                    ),
                    Some(self.location()),
                ));
            }
            if event.kind == "request/header"
                && event
                    .data
                    .as_object()
                    .and_then(|data| data.get("reason"))
                    .and_then(|reason| reason.as_str())
                    == Some("fallback")
            {
                return Err(SessionPersistenceError::format_unsupported(
                    format!(
                        "session \"{}\" contains a request/header event (seq {}) with the unsupported legacy reason \"fallback\"; refusing to interpret the log — it was written by a retired pre-release harness",
                        header.id,
                        event.seq.get()
                    ),
                    Some(self.location()),
                ));
            }
        }
        Ok(())
    }

    /// Validate a complete restored V4 artifact through the format crate. Keeping
    /// this behind the cross-crate API lets the owning v3-to-v4 unit strengthen
    /// lifecycle validation without a storage API change.
    fn validate_complete_v4_artifact(
        header: &SessionHeader,
        inherited_count: u64,
        events: &[EventEnvelope],
    ) -> Result<(), SessionPersistenceError> {
        use dsh_session_session_format::SessionFormatError;
        use dsh_session_session_format::units::u034a::SessionFormatArtifact;

        let header_value = serde_json::to_value(header).map_err(|error| {
            corruption(format!(
                "session \"{}\": stored header cannot be restored as JSON: {error}",
                header.id
            ))
        })?;
        let mut header_object = header_value.as_object().cloned().ok_or_else(|| {
            corruption(format!(
                "session \"{}\": stored header cannot be restored as JSON object",
                header.id
            ))
        })?;
        header_object.insert(
            "delegationDepth".into(),
            serde_json::Value::from(header.delegation_depth.unwrap_or(0)),
        );
        let mut event_objects = Vec::with_capacity(events.len());
        for event in events {
            let value = serde_json::to_value(event).map_err(|error| {
                corruption(format!(
                    "session \"{}\": stored event at seq {} cannot be restored as JSON: {error}",
                    header.id,
                    event.seq.get()
                ))
            })?;
            let object = value.as_object().cloned().ok_or_else(|| {
                corruption(format!(
                    "session \"{}\": stored event at seq {} cannot be restored as JSON object",
                    header.id,
                    event.seq.get()
                ))
            })?;
            event_objects.push(object);
        }
        let known = dsh_core::events::KNOWN_SESSION_EVENT_TYPES
            .iter()
            .map(|kind| (*kind).to_owned())
            .collect::<HashSet<String>>();
        let artifact = SessionFormatArtifact {
            header: header_object,
            inherited_event_count: inherited_count,
            events: event_objects,
        };
        dsh_session_session_format_v3_to_v4::units::u034b::restore_released_v4_artifact(
            artifact, &known,
        )
        .map(|_| ())
        .map_err(|error| match error {
            SessionFormatError::UnsupportedMigration(message) => {
                SessionPersistenceError::FormatUnsupported {
                    message,
                    location: None,
                }
            }
            other => corruption(format!(
                "session \"{}\": stored V4 relationships are invalid: {other}",
                header.id
            )),
        })
    }

    /// Read only the requested indexed list slice, validating the decoded event vocabulary.
    pub async fn read_events(
        &self,
        header: &SessionHeader,
        offset: u64,
        length: usize,
    ) -> Result<Vec<EventEnvelope>, SessionPersistenceError> {
        struct StoredFrameSlice {
            codec: i32,
            payload: Vec<u8>,
            skip: usize,
            take: usize,
        }
        struct StoredReadWindow {
            frames: Vec<StoredFrameSlice>,
            inherited_count: u64,
            complete: bool,
        }

        if offset > MAX_SAFE_INTEGER {
            return Err(SessionPersistenceError::InvalidArgument(
                "read offset must be a non-negative safe integer".into(),
            ));
        }
        if self
            .lock_state()
            .shared
            .pending_creates
            .contains_key(header.id.as_str())
        {
            return Ok(Vec::new());
        }
        let stored = self.with_connection(|conn, state| {
            Self::transaction(conn, state, "DEFERRED", |_state| {
                let meta = Self::row(conn, &header.id)?.ok_or_else(|| {
                    SessionPersistenceError::NotFound {
                        session_id: header.id.clone(),
                    }
                })?;
                let mut visited = HashSet::new();
                let mut nodes: HashMap<SegmentId, Segment> = HashMap::new();
                let mut ranges: Vec<(Segment, u64)> = Vec::new();
                let mut current = Self::segment(conn, &meta.tail_segment_uuid)?;
                let mut end = meta.event_count as i128 - current.base_seq as i128;
                nodes.insert(current.segment_uuid.clone(), current.clone());
                loop {
                    if visited.contains(&current.segment_uuid)
                        || end < 0
                        || end > current.event_count as i128
                    {
                        return Err(corruption("Invalid Trace segment chain"));
                    }
                    visited.insert(current.segment_uuid.clone());
                    let current_end = end as u64;
                    ranges.push((current.clone(), current_end));
                    if current.parent_segment_uuid.is_none() || current.base_seq <= offset {
                        break;
                    }
                    let child = current.clone();
                    let parent_id = child.parent_segment_uuid.clone().expect("checked above");
                    if !nodes.contains_key(&parent_id) {
                        for segment in Self::indexed_parent(conn, &child.segment_uuid, offset)? {
                            nodes.insert(segment.segment_uuid.clone(), segment);
                        }
                    }
                    current = match nodes.get(&parent_id) {
                        Some(segment) => segment.clone(),
                        None => Self::segment(conn, &parent_id)?,
                    };
                    nodes.insert(current.segment_uuid.clone(), current.clone());
                    end = child
                        .parent_end_seq
                        .ok_or_else(|| corruption("Invalid Trace segment chain"))?
                        as i128;
                    if current.base_seq as i128 + end != child.base_seq as i128 {
                        return Err(corruption("Invalid segment offset"));
                    }
                }
                ranges.reverse();
                let available = meta.event_count.saturating_sub(offset);
                let take = available.min(length as u64);
                let stop = offset.saturating_add(take);
                let mut frames = Vec::new();
                for (segment, visible_end) in ranges {
                    let start = offset.saturating_sub(segment.base_seq);
                    let finish = if stop <= segment.base_seq {
                        0
                    } else {
                        visible_end.min(stop - segment.base_seq)
                    };
                    if finish <= start {
                        continue;
                    }
                    let mut expected = start;
                    let mut statement = conn
                        .prepare(
                            "SELECT start_seq, end_seq, codec, payload FROM frames
                             WHERE segment_uuid = ?1 AND end_seq > ?2 AND start_seq < ?3 ORDER BY start_seq",
                        )
                        .map_err(sqlite_error)?;
                    let rows = statement
                        .query_map(
                            params![segment.segment_uuid.as_str(), start as i64, finish as i64],
                            |row| {
                                Ok((
                                    row.get::<_, i64>(0)?,
                                    row.get::<_, i64>(1)?,
                                    row.get::<_, i32>(2)?,
                                    row.get::<_, Vec<u8>>(3)?,
                                ))
                            },
                        )
                        .map_err(sqlite_error)?;
                    for row in rows {
                        let (frame_start, frame_end, codec, payload) = row.map_err(sqlite_error)?;
                        let frame_start = invalid_u64("stored SQLite frame start_seq", frame_start)?;
                        let frame_end = invalid_u64("stored SQLite frame end_seq", frame_end)?;
                        if frame_start > expected {
                            break;
                        }
                        let until = finish.min(frame_end);
                        if until <= expected {
                            continue;
                        }
                        let skip = usize::try_from(expected - frame_start).map_err(|_| {
                            corruption("SQLite frame offset overflows usize")
                        })?;
                        let take = usize::try_from(until - expected).map_err(|_| {
                            corruption("SQLite frame length overflows usize")
                        })?;
                        frames.push(StoredFrameSlice {
                            codec,
                            payload,
                            skip,
                            take,
                        });
                        expected = until;
                    }
                    if expected != finish {
                        return Err(corruption("SQLite segment is incomplete"));
                    }
                }
                Ok(StoredReadWindow {
                    frames,
                    inherited_count: meta.inherited_count,
                    complete: offset == 0 && stop == meta.event_count,
                })
            })
        })?;

        // Frame bytes were selected in one synchronous transaction. Decode them
        // in groups of eight and yield between groups so very long histories do
        // not monopolize the executor, matching the oracle's event-loop shape.
        let mut decoded = Vec::new();
        for group_start in (0..stored.frames.len()).step_by(READ_DECODE_GROUP_FRAMES) {
            if group_start > 0 {
                tokio::task::yield_now().await;
            }
            let group_end = (group_start + READ_DECODE_GROUP_FRAMES).min(stored.frames.len());
            let group = &stored.frames[group_start..group_end];
            let group_decoded_base = decoded.len();
            let mut texts = Vec::with_capacity(group.len());
            for (index, frame) in group.iter().enumerate() {
                let lines = decode_frame(frame.codec, &frame.payload, Some(&NativeZstdFrameCodec))
                    .map_err(|error| {
                        corruption(format!(
                            "session \"{}\": stored frame holding event {} cannot be decoded: {error}",
                            header.id,
                            offset + (group_decoded_base + index) as u64
                        ))
                    })?;
                if lines.len() < frame.skip + frame.take {
                    return Err(corruption(
                        "SQLite frame is shorter than its recorded range",
                    ));
                }
                texts.push(lines);
            }
            for (index, lines) in texts.iter().enumerate() {
                let frame = &group[index];
                for text in lines.iter().skip(frame.skip).take(frame.take) {
                    let event_index = offset + decoded.len() as u64;
                    let event = decode_event_json(text).map_err(|error| match error {
                        unsupported @ SessionPersistenceError::FormatUnsupported { .. } => {
                            unsupported
                        }
                        other => corruption(format!(
                            "session \"{}\": stored event at index {event_index} is invalid: {other}",
                            header.id
                        )),
                    })?;
                    decoded.push(event);
                }
            }
        }

        self.validate_stored_vocabulary(header, &decoded)?;
        if stored.complete {
            Self::validate_complete_v4_artifact(header, stored.inherited_count, &decoded)?;
        }
        if let Some(first) = decoded.first() {
            validate_event_sequence(&decoded, first.seq).map_err(|error| {
                corruption(format!(
                    "stored session \"{}\" failed validation: {error}",
                    header.id
                ))
            })?;
        }
        assert_contiguous(
            &header.id,
            &decoded,
            SessionLogOffset::try_from(offset)
                .map_err(|error| SessionPersistenceError::InvalidArgument(error.to_owned()))?,
        )?;
        Ok(decoded)
    }

    /// Queue a new suffix for the next atomic group commit. The yield before each
    /// group lets same-turn writers share one SQLite transaction; per-batch
    /// savepoints isolate refusals while preserving arrival order.
    pub async fn append(
        &self,
        header: &SessionHeader,
        batch: &[EventEnvelope],
    ) -> Result<(), SessionPersistenceError> {
        if batch.is_empty() {
            return Ok(());
        }
        self.ensure_connection()?;
        let frames = self.encode_batch(batch)?;
        let (resolve, response) = tokio::sync::oneshot::channel();
        let start_drain = {
            let mut state = self.lock_state();
            Self::check_state(&state)?;
            state.shared.commit_queue.push_back(PendingAppend {
                header: header.clone(),
                batch: batch.to_vec(),
                frames,
                resolve,
            });
            if state.shared.commit_drain_active {
                false
            } else {
                state.shared.commit_drain_active = true;
                true
            }
        };
        if start_drain {
            let store = self.clone();
            tokio::spawn(async move {
                store.drain_commits().await;
            });
        }
        response.await.map_err(|_| {
            SessionPersistenceError::storage(
                "SESSION_STORAGE_CLOSED",
                "SQLite persistence closed before the append commit completed",
            )
        })?
    }

    /// Dequeue the next group: consecutive batches up to the event cap, always at least one.
    fn take_commit_group(state: &mut StoreSharedState) -> Vec<PendingAppend> {
        let mut events = 0usize;
        let mut count = 0usize;
        for entry in &state.commit_queue {
            if count > 0 && events + entry.batch.len() > COMMIT_GROUP_MAX_EVENTS {
                break;
            }
            events += entry.batch.len();
            count += 1;
        }
        state.commit_queue.drain(..count).collect()
    }

    /// Commit queued batches a group at a time, yielding before every group.
    async fn drain_commits(&self) {
        loop {
            tokio::task::yield_now().await;
            let group = {
                let mut state = self.lock_state();
                Self::take_commit_group(&mut state.shared)
            };
            if group.is_empty() {
                let mut state = self.lock_state();
                if state.shared.commit_queue.is_empty() {
                    state.shared.commit_drain_active = false;
                    return;
                }
                continue;
            }
            let failures = self.commit_group(&group);
            match failures {
                Ok(failures) => {
                    for (entry, failure) in group.into_iter().zip(failures) {
                        if let Some(failure) = failure {
                            let _ = entry.resolve.send(Err(failure));
                            continue;
                        }
                        self.lock_state()
                            .shared
                            .pending_remove(entry.header.id.as_str());
                        let store = self.clone();
                        let id = entry.header.id.clone();
                        tokio::spawn(async move {
                            let routed = store.route(&id).await;
                            let _ = entry.resolve.send(routed);
                        });
                    }
                }
                Err(error) => {
                    for entry in group {
                        let _ = entry.resolve.send(Err(clone_persistence_error(&error)));
                    }
                }
            }
        }
    }

    /// Commit one group in one IMMEDIATE transaction. Each batch is protected by
    /// a savepoint so a noncontiguous or otherwise refused batch rejects alone.
    fn commit_group(
        &self,
        group: &[PendingAppend],
    ) -> Result<Vec<Option<SessionPersistenceError>>, SessionPersistenceError> {
        self.with_connection(|conn, state| {
            Self::transaction(conn, state, "IMMEDIATE", |state| {
                let mut failures = Vec::with_capacity(group.len());
                for entry in group {
                    conn.execute_batch("SAVEPOINT batch").map_err(sqlite_error)?;
                    let result = (|| {
                        let row = Self::ensure_row(conn, state, &entry.header)?;
                        let cursor = SessionLogOffset::try_from(row.event_count).map_err(|error| {
                            SessionPersistenceError::InvalidArgument(error.to_owned())
                        })?;
                        assert_contiguous(&entry.header.id, &entry.batch, cursor)?;
                        Self::insert_frames(
                            conn,
                            &row.tail_segment_uuid,
                            row.event_count.saturating_sub(row.base_seq),
                            &entry.frames,
                        )?;
                        conn.execute_batch("RELEASE batch").map_err(sqlite_error)
                    })();
                    match result {
                        Ok(()) => failures.push(None),
                        Err(error) => {
                            if conn.is_autocommit() {
                                return Err(error);
                            }
                            if let Err(rollback) =
                                conn.execute_batch("ROLLBACK TO batch; RELEASE batch")
                            {
                                return Err(SessionPersistenceError::storage(
                                    "SESSION_STORAGE_SQLITE",
                                    format!(
                                        "SQLite batch and its savepoint rollback failed: {error}; {rollback}"
                                    ),
                                ));
                            }
                            failures.push(Some(error));
                        }
                    }
                }
                Ok(failures)
            })
        })
    }

    /// Materialize a pending empty Session at its explicit durability barrier.
    pub async fn materialize(&self, header: &SessionHeader) -> Result<(), SessionPersistenceError> {
        self.check_ready()?;
        let exists_pending = self
            .lock_state()
            .shared
            .pending_creates
            .contains_key(header.id.as_str());
        if !exists_pending {
            return Ok(());
        }
        self.with_connection(|conn, state| {
            Self::transaction(conn, state, "IMMEDIATE", |state| {
                Self::ensure_row(conn, state, header).map(|_| ())
            })?;
            state.pending_remove(header.id.as_str());
            Ok(())
        })?;
        self.route(&header.id).await
    }

    /// Observe metadata without querying event payloads.
    pub async fn stat(
        &self,
        id: &SessionId,
    ) -> Result<Option<SessionPersistenceSnapshot>, SessionPersistenceError> {
        self.check_ready()?;
        if let Some(pending) = self.lock_state().shared.pending_creates.get(id.as_str()) {
            return Ok(Some(SessionPersistenceSnapshot {
                header: pending.header.clone(),
                format_status: Some(SessionFormatStatus::Current),
                revision: SessionPersistenceRevision::from(format!("pending:{}", pending.head)),
                event_count: Some(0),
                size_bytes: None,
                location: None,
            }));
        }
        if !self.database_file_exists()? {
            return Ok(None);
        }
        self.ensure_connection()?;
        self.with_connection(|conn, _state| {
            let Some(row) = Self::row(conn, id)? else {
                return Ok(None);
            };
            let header = self.parse_header(id, &row.header)?;
            if header.id != *id {
                return Err(corruption("SQLite Trace identity mismatch"));
            }
            Ok(Some(SessionPersistenceSnapshot {
                header,
                format_status: Some(SessionFormatStatus::Current),
                event_count: Some(row.event_count),
                revision: SessionPersistenceRevision::from(format!(
                    "{}:{}",
                    row.tail_segment_uuid, row.event_count
                )),
                size_bytes: None,
                location: None,
            }))
        })
    }

    /// Open or create the configured database and validate its schema.
    pub async fn start(&self) -> Result<(), SessionPersistenceError> {
        self.check_ready()?;
        self.ensure_connection()
    }

    /// Whether the configured database file exists without opening or creating it.
    pub async fn has_database(&self) -> Result<bool, SessionPersistenceError> {
        Ok(self.lock_state().conn.is_some() || self.database_file_exists()?)
    }

    /// List Sessions, omitting rows whose stored header is corrupt or unsupported.
    pub async fn scan(&self) -> Result<SqliteScanResult, SessionPersistenceError> {
        self.check_ready()?;
        let mut entries = Vec::new();
        let mut omitted = HashSet::new();
        let mut seen = HashSet::new();
        if self.database_file_exists()? {
            self.ensure_connection()?;
            self.with_connection(|conn, state| {
                Self::transaction(conn, state, "DEFERRED", |_state| {
                    let mut statement = conn
                        .prepare(&format!("{TRACE_METADATA_SQL} ORDER BY t.trace_uuid"))
                        .map_err(sqlite_error)?;
                    let rows = statement
                        .query_map([], |row| {
                            let id: String = row.get(0)?;
                            Ok((id, Self::parse_metadata_row(row)))
                        })
                        .map_err(sqlite_error)?;
                    for row in rows {
                        let (raw_id, metadata) = row.map_err(sqlite_error)?;
                        let id = SessionId::from(raw_id);
                        seen.insert(id.clone());
                        let metadata = metadata?;
                        match self.parse_header(&id, &metadata.header) {
                            Ok(header) => {
                                if header.id != id {
                                    return Err(corruption("SQLite Trace identity mismatch"));
                                }
                                entries.push(SessionPersistenceSnapshot {
                                    header,
                                    format_status: Some(SessionFormatStatus::Current),
                                    event_count: Some(metadata.event_count),
                                    revision: SessionPersistenceRevision::from(format!(
                                        "{}:{}",
                                        metadata.tail_segment_uuid, metadata.event_count
                                    )),
                                    size_bytes: None,
                                    location: None,
                                });
                            }
                            Err(SessionPersistenceError::Corruption { .. })
                            | Err(SessionPersistenceError::FormatUnsupported { .. }) => {
                                omitted.insert(id);
                            }
                            Err(error) => return Err(error),
                        }
                    }
                    Ok(())
                })
            })?;
        }
        let pending: Vec<(SessionHeader, u64, SegmentId)> = {
            let state = self.lock_state();
            state
                .shared
                .pending_order
                .iter()
                .filter_map(|id| state.shared.pending_creates.get(id))
                .map(|pending| {
                    (
                        pending.header.clone(),
                        pending.inherited_count,
                        pending.head.clone(),
                    )
                })
                .collect()
        };
        for (header, _inherited, head) in pending {
            if seen.contains(&header.id) {
                continue;
            }
            entries.push(SessionPersistenceSnapshot {
                header,
                format_status: Some(SessionFormatStatus::Current),
                revision: SessionPersistenceRevision::from(format!("pending:{head}")),
                event_count: Some(0),
                size_bytes: None,
                location: None,
            });
        }
        Ok(SqliteScanResult { entries, omitted })
    }

    /// Report a background failure while retaining the rejected durability state.
    pub fn report_failure(&self, id: &SessionId, error: &SessionPersistenceError) {
        (self.inner.options.report)(id.clone(), error);
    }

    /// Join all admitted writer durability barriers.
    pub async fn flush(&self) -> Result<(), SessionPersistenceError> {
        self.check_ready()?;
        let handles = self.live_handles();
        let mut failures = Vec::new();
        for shared in handles {
            if shared.access != SessionAccess::Write {
                continue;
            }
            let handle = SqliteSessionHandle {
                shared: shared.clone(),
            };
            if let Err(error) = handle.flush().await {
                if matches!(error, SessionPersistenceError::HandleClosed { .. }) {
                    let _ = handle.close().await;
                } else {
                    failures.push(error.to_string());
                }
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(SessionPersistenceError::storage(
                "SESSION_STORAGE_FAILED",
                format!("SQLite flush failed: {}", failures.join("; ")),
            ))
        }
    }

    fn live_handles(&self) -> Vec<Arc<SqliteSessionHandleShared>> {
        let mut state = self.lock_state();
        let mut live = Vec::new();
        state.shared.handles.retain(|weak| {
            if let Some(shared) = weak.upgrade() {
                live.push(shared);
                true
            } else {
                false
            }
        });
        live
    }

    /// Drain admitted handles before closing the database connection.
    pub async fn close(&self) -> Result<(), SessionPersistenceError> {
        // Concurrent disposal callers join the same close critical section.
        let _close = self.inner.close_lock.lock().await;
        {
            let mut state = self.lock_state();
            if state.closing {
                return Ok(());
            }
            state.closing = true;
        }
        let mut failures = Vec::new();
        for shared in self.live_handles() {
            let handle = SqliteSessionHandle { shared };
            if let Err(error) = handle.close().await {
                failures.push(error.to_string());
            }
        }
        let conn = {
            let mut state = self.lock_state();
            state.conn.take()
        };
        if let Some(conn) = conn
            && let Err((_conn, error)) = conn.close()
        {
            failures.push(error.to_string());
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(SessionPersistenceError::storage(
                "SESSION_STORAGE_FAILED",
                format!("SQLite disposal failed: {}", failures.join("; ")),
            ))
        }
    }
}

#[derive(Default)]
struct HandleState {
    closed: bool,
    closing: bool,
    failure: Option<(String, String)>,
    timer_scheduled: bool,
    paused: bool,
}

struct SqliteSessionHandleShared {
    store: SqliteStore,
    header: SessionHeader,
    access: SessionAccess,
    inherited_event_count: SessionLogOffset,
    state: Mutex<HandleState>,
    live: Mutex<Vec<EventEnvelope>>,
    primed: Mutex<Option<Vec<EventEnvelope>>>,
    lease: Mutex<Option<OwnedWriteLease>>,
    write_lock: tokio::sync::Mutex<()>,
    drain_lock: tokio::sync::Mutex<()>,
    close_lock: tokio::sync::Mutex<()>,
}

/// One SessionHandle over a logical SQLite event stream.
#[derive(Clone)]
pub struct SqliteSessionHandle {
    shared: Arc<SqliteSessionHandleShared>,
}

impl SqliteSessionHandle {
    pub fn id(&self) -> &SessionId {
        &self.shared.header.id
    }

    pub fn header(&self) -> &SessionHeader {
        &self.shared.header
    }

    pub fn access(&self) -> SessionAccess {
        self.shared.access
    }

    pub fn inherited_event_count(&self) -> SessionLogOffset {
        self.shared.inherited_event_count
    }

    fn lock_handle_state(&self) -> std::sync::MutexGuard<'_, HandleState> {
        self.shared
            .state
            .lock()
            .expect("sqlite handle mutex poisoned")
    }

    fn check(&self, operation: &'static str) -> Result<(), SessionPersistenceError> {
        {
            let state = self.lock_handle_state();
            if state.closing || state.closed {
                return Err(SessionPersistenceError::HandleClosed {
                    session_id: self.id().clone(),
                    operation,
                });
            }
            if let Some((code, message)) = &state.failure {
                return Err(failure_error(code, message));
            }
        }
        self.shared.store.check_ready()
    }

    /// Retain the validated write-open prefix for the immediate restore read.
    pub fn prime(&self, events: Vec<EventEnvelope>) {
        *self
            .shared
            .primed
            .lock()
            .expect("sqlite primed mutex poisoned") = Some(events);
    }

    fn clear_prime(&self) {
        *self
            .shared
            .primed
            .lock()
            .expect("sqlite primed mutex poisoned") = None;
    }

    /// Admit one live event into the bounded batching window. Admission is immediate;
    /// durability requires `flush` or close.
    pub fn receive(&self, event: EventEnvelope) -> Result<(), SessionPersistenceError> {
        self.shared.store.check_ready()?;
        {
            let state = self.lock_handle_state();
            if state.closed {
                return Err(SessionPersistenceError::HandleClosed {
                    session_id: self.id().clone(),
                    operation: "receive",
                });
            }
        }
        self.clear_prime();
        let length = {
            let mut live = self.shared.live.lock().expect("sqlite live mutex poisoned");
            live.push(event);
            live.len()
        };
        let mut state = self.lock_handle_state();
        if state.paused {
            return Ok(());
        }
        if length >= LIVE_WRITE_BATCH_MAX_EVENTS {
            drop(state);
            self.spawn_drain(false);
        } else if !state.timer_scheduled {
            state.timer_scheduled = true;
            drop(state);
            self.spawn_drain(true);
        }
        Ok(())
    }

    fn spawn_drain(&self, delayed: bool) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let handle = self.clone();
        runtime.spawn(async move {
            if delayed {
                tokio::time::sleep(Duration::from_millis(LIVE_WRITE_BATCH_MAX_DELAY_MS)).await;
                handle.lock_handle_state().timer_scheduled = false;
            }
            if let Err(error) = handle.drain_live().await {
                handle
                    .shared
                    .store
                    .report_failure(&handle.id().clone(), &error);
            }
        });
    }

    async fn ensure_write_lease(&self) -> Result<(), SessionPersistenceError> {
        if self
            .shared
            .lease
            .lock()
            .expect("sqlite lease mutex poisoned")
            .is_some()
        {
            return Ok(());
        }
        let lease = self
            .shared
            .store
            .acquire_write_lease(&self.shared.header, true)
            .await?;
        *self
            .shared
            .lease
            .lock()
            .expect("sqlite lease mutex poisoned") = Some(lease);
        Ok(())
    }

    fn note_write_failure(&self, error: &SessionPersistenceError) {
        if is_publication_failure(error)
            && let SessionPersistenceError::Storage { code, message } = error
        {
            self.lock_handle_state().failure = Some(((*code).to_owned(), message.clone()));
        }
    }

    async fn persist_batch(&self, batch: &[EventEnvelope]) -> Result<(), SessionPersistenceError> {
        let _write = self.shared.write_lock.lock().await;
        self.shared.store.check_ready()?;
        {
            let state = self.lock_handle_state();
            if let Some((code, message)) = &state.failure {
                return Err(failure_error(code, message));
            }
        }
        self.ensure_write_lease().await?;
        let result = self.shared.store.append(&self.shared.header, batch).await;
        if let Err(error) = &result {
            self.note_write_failure(error);
        }
        result
    }

    /// Drain admitted live records without forcing an unused empty Session to materialize.
    pub async fn drain_live(&self) -> Result<(), SessionPersistenceError> {
        let _drain = self.shared.drain_lock.lock().await;
        // An explicit drain is the retry barrier: it clears automatic-write pause
        // before committing retained events, as in LiveWriteBuffer.drain().
        self.lock_handle_state().paused = false;
        loop {
            let batch: Vec<EventEnvelope> = {
                let mut live = self.shared.live.lock().expect("sqlite live mutex poisoned");
                if live.is_empty() {
                    return Ok(());
                }
                let count = live.len().min(LIVE_WRITE_BATCH_MAX_EVENTS);
                live.drain(..count).collect()
            };
            if let Err(error) = self.persist_batch(&batch).await {
                if !is_publication_failure(&error) {
                    let mut live = self.shared.live.lock().expect("sqlite live mutex poisoned");
                    let mut restored = batch;
                    restored.extend(live.drain(..));
                    *live = restored;
                }
                self.lock_handle_state().paused = true;
                return Err(error);
            }
        }
    }

    /// Read a detached event slice.
    pub async fn read(
        &self,
        offset: u64,
        length: Option<usize>,
    ) -> Result<SessionHandleReadResult, SessionPersistenceError> {
        self.check("read")?;
        if offset > MAX_SAFE_INTEGER {
            return Err(SessionPersistenceError::InvalidArgument(
                "read offset and length must be non-negative safe integers".into(),
            ));
        }
        // Join previously queued writes before reading.
        let _write = self.shared.write_lock.lock().await;
        self.check("read")?;
        let primed = self
            .shared
            .primed
            .lock()
            .expect("sqlite primed mutex poisoned")
            .take();
        let length = length.unwrap_or(usize::MAX);
        let events = match primed {
            Some(events) => events
                .into_iter()
                .skip(usize::try_from(offset).map_err(|_| {
                    SessionPersistenceError::InvalidArgument("read offset exceeds usize".into())
                })?)
                .take(length)
                .collect(),
            None => {
                self.shared
                    .store
                    .read_events(&self.shared.header, offset, length)
                    .await?
            }
        };
        Ok(SessionHandleReadResult {
            event_state: SessionSeedEventState::Detached,
            events,
        })
    }

    /// Append an explicit batch after draining admitted live events.
    pub async fn append(&self, events: &[EventEnvelope]) -> Result<(), SessionPersistenceError> {
        self.check("append")?;
        if self.shared.access != SessionAccess::Write {
            return Err(SessionPersistenceError::ReadOnly {
                session_id: self.id().clone(),
                operation: "append",
            });
        }
        if events.is_empty() {
            return Ok(());
        }
        self.drain_live().await?;
        while !self
            .shared
            .live
            .lock()
            .expect("sqlite live mutex poisoned")
            .is_empty()
        {
            self.drain_live().await?;
        }
        self.clear_prime();
        self.persist_batch(events).await
    }

    /// Durability barrier: drain live events and materialize pending metadata.
    pub async fn flush(&self) -> Result<(), SessionPersistenceError> {
        self.check("flush")?;
        if self.shared.access != SessionAccess::Write {
            return Err(SessionPersistenceError::ReadOnly {
                session_id: self.id().clone(),
                operation: "flush",
            });
        }
        self.drain_live().await?;
        let _write = self.shared.write_lock.lock().await;
        self.shared.store.check_ready()?;
        self.ensure_write_lease().await?;
        let result = self.shared.store.materialize(&self.shared.header).await;
        if let Err(error) = &result {
            self.note_write_failure(error);
        }
        result
    }

    /// Close the handle: drain admitted events, release in-process ownership and kernel leases.
    pub async fn close(&self) -> Result<(), SessionPersistenceError> {
        // Serialize close so concurrent callers join the same drain/release
        // critical section instead of observing a half-closed handle.
        let _close = self.shared.close_lock.lock().await;
        {
            let mut state = self.lock_handle_state();
            if state.closed {
                return Ok(());
            }
            if state.closing {
                return Ok(());
            }
            state.closing = true;
        }
        let mut failures = Vec::new();
        // Admission remains legal while close is draining. Alternate the live
        // drain with the explicit-write barrier until no event admitted during
        // either wait remains, then join the barrier one final time.
        loop {
            if let Err(error) = self.drain_live().await {
                failures.push(error.to_string());
                break;
            }
            drop(self.shared.write_lock.lock().await);
            if self
                .shared
                .live
                .lock()
                .expect("sqlite live mutex poisoned")
                .is_empty()
            {
                break;
            }
        }
        drop(self.shared.write_lock.lock().await);
        {
            let mut state = self.lock_handle_state();
            state.closed = true;
            if let Some((code, message)) = &state.failure {
                failures.push(failure_error(code, message).to_string());
            }
        }
        self.shared.store.unregister_handle(&self.shared);
        let lease = self
            .shared
            .lease
            .lock()
            .expect("sqlite lease mutex poisoned")
            .take();
        if let Some(lease) = lease
            && let Err(error) = lease.release().await
        {
            failures.push(error.to_string());
        }
        if failures.len() > 1 {
            return Err(SessionPersistenceError::storage(
                "SESSION_STORAGE_FAILED",
                format!(
                    "session \"{}\": close failed to drain and release: {}",
                    self.id(),
                    failures.join("; ")
                ),
            ));
        }
        if let Some(failure) = failures.pop() {
            return Err(SessionPersistenceError::storage(
                "SESSION_STORAGE_FAILED",
                failure,
            ));
        }
        Ok(())
    }
}

impl SqliteStore {
    fn unregister_handle(&self, shared: &Arc<SqliteSessionHandleShared>) {
        let mut state = self.lock_state();
        state.shared.handles.retain(|weak| {
            weak.upgrade()
                .is_some_and(|candidate| !Arc::ptr_eq(&candidate, shared))
        });
        if shared.access == SessionAccess::Write {
            state.shared.writers.remove(shared.header.id.as_str());
            state.shared.pending_remove(shared.header.id.as_str());
        }
    }
}

#[async_trait]
impl SessionHandle for SqliteSessionHandle {
    fn id(&self) -> &SessionId {
        SqliteSessionHandle::id(self)
    }

    fn header(&self) -> &SessionHeader {
        SqliteSessionHandle::header(self)
    }

    fn inherited_event_count(&self) -> SessionLogOffset {
        SqliteSessionHandle::inherited_event_count(self)
    }

    fn access(&self) -> SessionAccess {
        SqliteSessionHandle::access(self)
    }

    async fn read(
        &self,
        offset: u64,
        length: Option<usize>,
    ) -> Result<SessionHandleReadResult, SessionPersistenceError> {
        SqliteSessionHandle::read(self, offset, length).await
    }

    async fn append(&self, events: &[EventEnvelope]) -> Result<(), SessionPersistenceError> {
        SqliteSessionHandle::append(self, events).await
    }

    async fn flush(&self) -> Result<(), SessionPersistenceError> {
        SqliteSessionHandle::flush(self).await
    }

    async fn close(&self) -> Result<(), SessionPersistenceError> {
        SqliteSessionHandle::close(self).await
    }
}

/// SQLite backend plugin configuration. `root` is the same durable Sessions
/// root used by the JSONL layout; SQLite data lives in its `.segments` child.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub root: String,
    #[serde(default)]
    pub compression: Option<FrameCompression>,
    #[serde(default)]
    pub list_concurrency: Option<usize>,
    #[serde(default)]
    pub frame_events: Option<usize>,
}

fn publish_routing_marker(
    directory: &Path,
    database: &Path,
    id: SessionId,
) -> Result<(), SessionPersistenceError> {
    std::fs::create_dir_all(directory)?;
    let digest = sha256_hex(id.as_str());
    let target = directory.join(format!("{digest}.json"));
    let temporary = directory.join(format!("{digest}.{}.tmp", Uuid::new_v4()));
    let marker = crate::RoutingMarker {
        id,
        database: database.to_path_buf(),
    };
    let encoded = crate::encode_routing_marker(&marker)?;
    {
        use std::io::Write;
        let mut file = std::fs::File::create(&temporary)?;
        file.write_all(encoded.as_bytes())?;
        file.sync_all()?;
    }
    std::fs::rename(&temporary, &target)?;
    if let Ok(parent) = std::fs::File::open(directory) {
        let _ = parent.sync_all();
    }
    Ok(())
}

fn absolute_root(root: &str) -> Result<PathBuf, SessionPersistenceError> {
    let path = PathBuf::from(root);
    if path.is_absolute() {
        return Ok(path);
    }
    Ok(std::env::current_dir()?.join(path))
}

/// Cordis provider for SQLite Segment persistence. The plugin starts the
/// database eagerly so profile startup refuses an unusable durable root before
/// any agent can run, then publishes the standard persistence/runtime services.
pub struct SqliteSessionPersistencePlugin {
    config: Config,
}

impl SqliteSessionPersistencePlugin {
    pub const PACKAGE_NAME: &'static str = "@deepseek-ai/dsh-session-persistence-sqlite";

    pub fn new(config: Config) -> Self {
        Self { config }
    }

    pub fn from_value(config: serde_json::Value) -> Result<Self, serde_json::Error> {
        serde_json::from_value(config).map(Self::new)
    }

    fn store(&self) -> Result<SqliteStore, SessionPersistenceError> {
        let root = absolute_root(&self.config.root)?;
        let directory = root.join(".segments");
        let database = directory.join("sessions.sqlite");
        let publish_directory = directory.clone();
        let publish_database = database.clone();
        let lease_root = root.clone();
        let store = SqliteStore::new(SqliteStoreOptions {
            path: database,
            legacy_root: root,
            compression: self.config.compression.unwrap_or(FrameCompression::Zstd),
            frame_events: self
                .config
                .frame_events
                .unwrap_or(crate::DEFAULT_FRAME_EVENTS),
            publish: Arc::new(move |id| {
                let directory = publish_directory.clone();
                let database = publish_database.clone();
                Box::pin(async move { publish_routing_marker(&directory, &database, id) })
            }),
            acquire_creation_lease: Arc::new(move |header| {
                let root = lease_root.clone();
                Box::pin(async move {
                    let dir = session_dir(&root, header.cwd.as_deref(), &header.id)?;
                    acquire_session_write_lease(&dir, &header.id).await
                })
            }),
            report: Arc::new(|_, _| {}),
        });
        Ok(store)
    }
}

#[async_trait]
impl dsh_cordis::Plugin for SqliteSessionPersistencePlugin {
    fn name(&self) -> &'static str {
        "session-persistence-sqlite"
    }

    async fn apply(&self, ctx: &dsh_cordis::Context) -> dsh_prelude::anyhow::Result<()> {
        let store = self.store()?;
        store.start().await?;
        dsh_session_session_persistence::runtime::install_in_context(ctx, Arc::new(store))?;
        Ok(())
    }
}

#[async_trait]
impl SessionPersistence for SqliteStore {
    async fn create(
        &self,
        header: SessionHeader,
        options: SessionPersistenceCreateOptions,
    ) -> Result<Box<dyn SessionHandle>, SessionPersistenceError> {
        Ok(Box::new(SqliteStore::create(self, header, options).await?))
    }

    async fn open(
        &self,
        id: &SessionId,
        access: SessionAccess,
    ) -> Result<Box<dyn SessionHandle>, SessionPersistenceError> {
        Ok(Box::new(SqliteStore::open(self, id, access).await?))
    }

    async fn flush(&self) -> Result<(), SessionPersistenceError> {
        SqliteStore::flush(self).await
    }

    async fn stat(
        &self,
        id: &SessionId,
    ) -> Result<Option<SessionPersistenceSnapshot>, SessionPersistenceError> {
        SqliteStore::stat(self, id).await
    }

    async fn list(&self) -> Result<Vec<SessionPersistenceSnapshot>, SessionPersistenceError> {
        Ok(SqliteStore::scan(self).await?.entries)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FrameCompression;
    use dsh_core::ids::SessionSeq;
    use serde_json::json;

    struct TestLease;

    #[async_trait]
    impl SessionLease for TestLease {
        async fn release(self: Box<Self>) -> Result<(), SessionPersistenceError> {
            Ok(())
        }
    }

    fn options(root: &Path) -> SqliteStoreOptions {
        SqliteStoreOptions {
            path: root.join(".segments").join("sessions.sqlite"),
            legacy_root: root.to_path_buf(),
            compression: FrameCompression::None,
            frame_events: 2,
            publish: Arc::new(|_| Box::pin(async { Ok(()) })),
            acquire_creation_lease: Arc::new(|_| {
                Box::pin(async { Ok(Box::new(TestLease) as Box<dyn SessionLease>) })
            }),
            report: no_report(),
        }
    }

    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!(
            "dsh-u027c-{name}-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        let _ = std::fs::remove_dir_all(&root);
        root
    }

    fn event(seq: u64) -> EventEnvelope {
        EventEnvelope {
            kind: "turn/start".into(),
            seq: SessionSeq::try_from(seq).unwrap(),
            time: 100 + seq as i64,
            data: json!({"turn": seq}),
            ignorable: None,
            surface_op: None,
            source_event_seqs: None,
        }
    }

    fn inherited_marker(seq: u64) -> EventEnvelope {
        EventEnvelope {
            kind: "session/end-seed".into(),
            seq: SessionSeq::try_from(seq).unwrap(),
            time: 100 + seq as i64,
            data: json!({"inherited": true}),
            ignorable: None,
            surface_op: None,
            source_event_seqs: None,
        }
    }

    #[tokio::test]
    async fn creates_appends_reads_stats_scans_and_reopens() {
        let root = temp_root("basic");
        let mut options = options(&root);
        options.frame_events = 1;
        let store = SqliteStore::new(options);
        let header = SessionHeader::new(SessionId::from("s1"), 100);
        let handle = store
            .create(header.clone(), SessionPersistenceCreateOptions::default())
            .await
            .unwrap();
        assert_eq!(
            store
                .stat(&header.id)
                .await
                .unwrap()
                .unwrap()
                .revision
                .as_str()
                .starts_with("pending:"),
            true
        );
        handle
            .append(&(0..11).map(event).collect::<Vec<_>>())
            .await
            .unwrap();
        let slice = handle.read(1, Some(2)).await.unwrap();
        assert_eq!(slice.event_state, SessionSeedEventState::Detached);
        assert_eq!(slice.events.len(), 2);
        assert_eq!(slice.events[0].seq.get(), 1);
        handle.close().await.unwrap();

        let reopened = store.open(&header.id, SessionAccess::Read).await.unwrap();
        assert_eq!(reopened.read(0, None).await.unwrap().events.len(), 11);
        let snapshot = store.stat(&header.id).await.unwrap().unwrap();
        assert_eq!(snapshot.event_count, Some(11));
        assert!(!snapshot.revision.as_str().starts_with("pending:"));
        let scan = store.scan().await.unwrap();
        assert_eq!(scan.entries.len(), 1);
        assert!(scan.omitted.is_empty());
        store.close().await.unwrap();
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn complete_read_refuses_unknown_required_event_types() {
        let root = temp_root("unknown-event");
        let store = SqliteStore::new(options(&root));
        let header = SessionHeader::new(SessionId::from("unknown"), 100);
        let handle = store
            .create(header.clone(), SessionPersistenceCreateOptions::default())
            .await
            .unwrap();
        let mut unknown = event(0);
        unknown.kind = "future/event".into();
        handle.append(&[unknown]).await.unwrap();
        let error = handle.read(0, None).await.unwrap_err();
        assert!(matches!(
            error,
            SessionPersistenceError::FormatUnsupported { .. }
        ));
        handle.close().await.unwrap();
        store.close().await.unwrap();
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn live_events_drain_before_explicit_append_and_close_releases_writer() {
        let root = temp_root("live");
        let store = SqliteStore::new(options(&root));
        let header = SessionHeader::new(SessionId::from("live"), 100);
        let handle = store
            .create(header.clone(), SessionPersistenceCreateOptions::default())
            .await
            .unwrap();
        handle.receive(event(0)).unwrap();
        handle.append(&[event(1)]).await.unwrap();
        assert_eq!(handle.read(0, None).await.unwrap().events.len(), 2);
        handle.close().await.unwrap();
        let writer = store.open(&header.id, SessionAccess::Write).await.unwrap();
        writer.append(&[event(2)]).await.unwrap();
        assert_eq!(writer.read(0, None).await.unwrap().events.len(), 3);
        writer.close().await.unwrap();
        store.close().await.unwrap();
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn fork_shares_prefix_and_appends_private_suffix() {
        let root = temp_root("fork");
        let store = SqliteStore::new(options(&root));
        let parent_header = SessionHeader::new(SessionId::from("parent"), 100);
        let parent = store
            .create(
                parent_header.clone(),
                SessionPersistenceCreateOptions::default(),
            )
            .await
            .unwrap();
        parent
            .append(&(0..5).map(event).collect::<Vec<_>>())
            .await
            .unwrap();
        parent.flush().await.unwrap();

        let mut child_header = SessionHeader::new(SessionId::from("child"), 200);
        child_header.is_seeded = true;
        let child = store
            .create(
                child_header,
                SessionPersistenceCreateOptions {
                    inherited_event_count: Some(SessionLogOffset::try_from(3).unwrap()),
                    parent_source: Some(ParentForkSource {
                        session_id: parent_header.id.clone(),
                        end_seq: SessionLogOffset::try_from(3).unwrap(),
                        events: vec![event(0), event(1), event(2), inherited_marker(3)],
                    }),
                },
            )
            .await
            .unwrap();
        child.flush().await.unwrap();
        let child_events = child.read(0, None).await.unwrap().events;
        assert_eq!(child_events.len(), 4);
        assert_eq!(child_events[3].kind, "session/end-seed");
        assert_eq!(child_events[3].seq.get(), 3);
        assert_eq!(parent.read(0, None).await.unwrap().events.len(), 5);
        child.close().await.unwrap();
        parent.close().await.unwrap();
        store.close().await.unwrap();
        let _ = std::fs::remove_dir_all(root);
    }

    #[tokio::test]
    async fn refuses_missing_database_with_routing_records() {
        let root = temp_root("missing");
        let routing = root.join(".segments");
        std::fs::create_dir_all(&routing).unwrap();
        std::fs::write(routing.join("route.json"), "{}").unwrap();
        let store = SqliteStore::new(options(&root));
        let error = store.start().await.unwrap_err();
        assert!(matches!(
            error,
            SessionPersistenceError::Storage {
                code: "SESSION_STORAGE_MISSING",
                ..
            }
        ));
        let _ = std::fs::remove_dir_all(root);
    }
}
