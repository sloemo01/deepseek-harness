//! SQLite Segment-backed Session persistence service (`u027b`).
//!
//! Implements the backend-facing service over the strict schema, frame codec,
//! routing markers, immutable append-only frame rows, and handle ownership
//! contracts defined outside this unit. Frames are durable once `append`
//! returns; write handles are exclusive per process.

use async_trait::async_trait;
use dsh_core::events::EventEnvelope;
use dsh_core::ids::{SessionId, SessionLogOffset};
use dsh_core::session_header::{SessionHeader, SessionSeedEventState};
use dsh_session_session_persistence::{
    ParentForkSource, SessionAccess, SessionFormatStatus, SessionHandle, SessionHandleReadResult,
    SessionPersistence, SessionPersistenceCreateOptions, SessionPersistenceError,
    SessionPersistenceRevision, SessionPersistenceSnapshot,
};
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use uuid::Uuid;

use crate::{
    FrameCompression, RoutingMarker, ZstdFrameCodec, decode_event_json, decode_frame,
    decode_header_json, decode_routing_marker, encode_event_json, encode_frame, encode_header_json,
    encode_routing_marker, init_or_verify_schema, verify_routing_marker,
};

struct NativeZstdFrameCodec;

impl ZstdFrameCodec for NativeZstdFrameCodec {
    fn compress(&self, utf8: &[u8], level: i32) -> Result<Vec<u8>, String> {
        zstd::stream::encode_all(utf8, level).map_err(|err| err.to_string())
    }
    fn decompress(&self, compressed: &[u8]) -> Result<Vec<u8>, String> {
        zstd::stream::decode_all(compressed).map_err(|err| err.to_string())
    }
}

fn storage(err: rusqlite::Error) -> SessionPersistenceError {
    SessionPersistenceError::storage("SESSION_STORAGE_SQLITE", err.to_string())
}

fn hex_sha256(raw: &str) -> String {
    let digest = Sha256::digest(raw.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Filesystem/location constants for one SQLite persistence root.
#[derive(Debug, Clone)]
pub struct SqlitePersistenceLayout {
    pub root: PathBuf,
    pub segments_dir: PathBuf,
    pub database: PathBuf,
}

impl SqlitePersistenceLayout {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            segments_dir: root.join(".segments"),
            database: root.join(".segments").join("sessions.sqlite"),
            root,
        }
    }

    pub fn marker_path(&self, id: &SessionId) -> PathBuf {
        self.segments_dir
            .join(format!("{}.json", hex_sha256(id.as_str())))
    }
}

struct DbState {
    conn: Connection,
}

impl DbState {
    fn open(path: &Path) -> Result<Self, SessionPersistenceError> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(path).map_err(storage)?;
        conn.execute_batch("PRAGMA journal_mode = WAL")
            .map_err(storage)?;
        init_or_verify_schema(&conn)?;
        Ok(Self { conn })
    }
}

/// Durable append-only Session persistence backed by the SQLite Segment store.
#[derive(Clone)]
pub struct SqliteSessionPersistence {
    layout: SqlitePersistenceLayout,
    compression: FrameCompression,
    frame_events: usize,
    db: Arc<Mutex<DbState>>,
    owners: Arc<Mutex<HashMap<String, Weak<Mutex<HandleState>>>>>,
}

impl SqliteSessionPersistence {
    pub fn open_root(
        root: impl Into<PathBuf>,
        compression: FrameCompression,
        frame_events: usize,
    ) -> Result<Self, SessionPersistenceError> {
        let layout = SqlitePersistenceLayout::new(root);
        std::fs::create_dir_all(&layout.segments_dir)?;
        let db = Arc::new(Mutex::new(DbState::open(&layout.database)?));
        Ok(Self {
            layout,
            compression,
            frame_events: frame_events.max(1),
            db,
            owners: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    pub fn layout(&self) -> &SqlitePersistenceLayout {
        &self.layout
    }

    fn write_marker(&self, id: &SessionId) -> Result<(), SessionPersistenceError> {
        let marker = RoutingMarker {
            id: id.clone(),
            database: self.layout.database.clone(),
        };
        std::fs::write(self.layout.marker_path(id), encode_routing_marker(&marker)?)?;
        Ok(())
    }

    fn trace_exists(&self, id: &SessionId) -> Result<bool, SessionPersistenceError> {
        let db = self.db.lock().expect("sqlite db mutex poisoned");
        db.conn
            .query_row(
                "SELECT 1 FROM traces WHERE json_extract(header, '$.id') = ?1 LIMIT 1",
                params![id.as_str()],
                |_| Ok(()),
            )
            .optional()
            .map(|x| x.is_some())
            .map_err(storage)
    }

    fn load_trace(
        &self,
        id: &SessionId,
    ) -> Result<Option<(String, SessionHeader, u64, String)>, SessionPersistenceError> {
        let db = self.db.lock().expect("sqlite db mutex poisoned");
        let row = db
            .conn
            .query_row(
                "SELECT trace_uuid, header, inherited_count, tail_segment_uuid FROM traces WHERE json_extract(header, '$.id') = ?1",
                params![id.as_str()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()
            .map_err(storage)?;
        let Some((trace_uuid, raw, inherited, tail)) = row else {
            return Ok(None);
        };
        Ok(Some((
            trace_uuid,
            decode_header_json(&raw)?,
            inherited as u64,
            tail,
        )))
    }

    fn create_trace(
        &self,
        header: &SessionHeader,
        inherited: u64,
        parent_source: Option<&ParentForkSource>,
    ) -> Result<String, SessionPersistenceError> {
        let trace_uuid = Uuid::new_v4().to_string();
        let segment_uuid = Uuid::new_v4().to_string();
        let raw_header = encode_header_json(header, SessionLogOffset::try_from(inherited).ok())?;
        let db = self.db.lock().expect("sqlite db mutex poisoned");
        let tx = db.conn.unchecked_transaction().map_err(storage)?;
        if let Some(parent) = parent_source {
            let parent_trace = self
                .load_trace_unlocked(&tx, &parent.session_id)?
                .ok_or_else(|| SessionPersistenceError::NotFound {
                    session_id: parent.session_id.clone(),
                })?;
            tx.execute(
                "INSERT INTO segments(segment_uuid,parent_segment_uuid,parent_end_seq,base_seq) VALUES(?1,?2,?3,?4)",
                params![segment_uuid, parent_trace.3, parent.end_seq.get() as i64, inherited as i64],
            )
            .map_err(storage)?;
        } else {
            if inherited != 0 {
                return Err(SessionPersistenceError::InvalidArgument(
                    "unseeded SQLite Session cannot have inherited events".into(),
                ));
            }
            tx.execute(
                "INSERT INTO segments(segment_uuid,parent_segment_uuid,parent_end_seq,base_seq) VALUES(?1,NULL,NULL,0)",
                params![segment_uuid],
            )
            .map_err(storage)?;
        }
        tx.execute(
            "INSERT INTO traces(trace_uuid,header,tail_segment_uuid,inherited_count) VALUES(?1,?2,?3,?4)",
            params![trace_uuid, raw_header, segment_uuid, inherited as i64],
        )
        .map_err(storage)?;
        tx.commit().map_err(storage)?;
        Ok(trace_uuid)
    }

    fn load_trace_unlocked(
        &self,
        conn: &Connection,
        id: &SessionId,
    ) -> Result<Option<(String, SessionHeader, u64, String)>, SessionPersistenceError> {
        let row = conn
            .query_row(
                "SELECT trace_uuid, header, inherited_count, tail_segment_uuid FROM traces WHERE json_extract(header, '$.id') = ?1",
                params![id.as_str()],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, i64>(2)?,
                        row.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()
            .map_err(storage)?;
        let Some((trace_uuid, raw, inherited, tail)) = row else {
            return Ok(None);
        };
        Ok(Some((
            trace_uuid,
            decode_header_json(&raw)?,
            inherited as u64,
            tail,
        )))
    }

    fn read_events_for_segment(
        db: &DbState,
        segment_uuid: &str,
    ) -> Result<Vec<EventEnvelope>, SessionPersistenceError> {
        let mut stmt = db
            .conn
            .prepare(
                "SELECT codec,payload FROM frames WHERE segment_uuid = ?1 ORDER BY start_seq ASC",
            )
            .map_err(storage)?;
        let rows = stmt
            .query_map(params![segment_uuid], |row| {
                Ok((row.get::<_, i32>(0)?, row.get::<_, Vec<u8>>(1)?))
            })
            .map_err(storage)?;
        let mut events = Vec::new();
        for row in rows {
            let (codec, payload) = row.map_err(storage)?;
            for line in decode_frame(codec, &payload, Some(&NativeZstdFrameCodec))? {
                events.push(decode_event_json(&line)?);
            }
        }
        Ok(events)
    }

    fn max_end_seq(db: &DbState, segment_uuid: &str) -> Result<u64, SessionPersistenceError> {
        let value: Option<i64> = db
            .conn
            .query_row(
                "SELECT max(end_seq) FROM frames WHERE segment_uuid = ?1",
                params![segment_uuid],
                |row| row.get(0),
            )
            .optional()
            .map_err(storage)?
            .flatten();
        Ok(value.unwrap_or(0) as u64)
    }
}

struct HandleState {
    closed: bool,
    access: SessionAccess,
    segment_uuid: String,
    inherited: u64,
}

/// One exclusive SQLite per-session channel.
pub struct SqliteSessionHandle {
    service: Arc<SqliteSessionPersistence>,
    id: SessionId,
    state: Arc<Mutex<HandleState>>,
}

impl SqliteSessionHandle {
    fn ensure_open(
        &self,
        state: &HandleState,
        operation: &'static str,
    ) -> Result<(), SessionPersistenceError> {
        if state.closed {
            return Err(SessionPersistenceError::HandleClosed {
                session_id: self.id.clone(),
                operation,
            });
        }
        Ok(())
    }
}

#[async_trait]
impl SessionHandle for SqliteSessionHandle {
    fn id(&self) -> &SessionId {
        &self.id
    }
    fn header(&self) -> &SessionHeader {
        // The header is immutable after creation; returning through a lock would
        // complicate this narrow trait. Store a copy in state and use unsafe-free
        // access through a leaked immutable snapshot only at construction time.
        // This field access is replaced below by a stable snapshot in `header_copy`.
        unreachable!("use header_snapshot")
    }
    fn inherited_event_count(&self) -> SessionLogOffset {
        let state = self.state.lock().expect("sqlite handle mutex poisoned");
        SessionLogOffset::try_from(state.inherited).unwrap_or(SessionLogOffset::ZERO)
    }
    fn access(&self) -> SessionAccess {
        self.state
            .lock()
            .expect("sqlite handle mutex poisoned")
            .access
    }

    async fn read(
        &self,
        offset: u64,
        length: Option<usize>,
    ) -> Result<SessionHandleReadResult, SessionPersistenceError> {
        let state_arc = Arc::clone(&self.state);
        let (segment, access) = {
            let state = state_arc.lock().expect("sqlite handle mutex poisoned");
            self.ensure_open(&state, "read")?;
            (state.segment_uuid.clone(), state.access)
        };
        let _ = access;
        let db = self.service.db.lock().expect("sqlite db mutex poisoned");
        let events = SqliteSessionPersistence::read_events_for_segment(&db, &segment)?;
        let start = usize::try_from(offset).map_err(|_| {
            SessionPersistenceError::InvalidArgument("read offset exceeds usize".into())
        })?;
        let events = events.into_iter().skip(start);
        let events: Vec<_> = match length {
            Some(n) => events.take(n).collect(),
            None => events.collect(),
        };
        Ok(SessionHandleReadResult {
            event_state: SessionSeedEventState::Frozen,
            events,
        })
    }

    async fn append(&self, events: &[EventEnvelope]) -> Result<(), SessionPersistenceError> {
        if events.is_empty() {
            return Ok(());
        }
        let (segment, access) = {
            let state = self.state.lock().expect("sqlite handle mutex poisoned");
            self.ensure_open(&state, "append")?;
            if state.access == SessionAccess::Read {
                return Err(SessionPersistenceError::ReadOnly {
                    session_id: self.id.clone(),
                    operation: "append",
                });
            }
            (state.segment_uuid.clone(), state.access)
        };
        let _ = access;
        let db_arc = Arc::clone(&self.service.db);
        let compression = self.service.compression;
        let frame_events = self.service.frame_events;
        let mut db = db_arc.lock().expect("sqlite db mutex poisoned");
        let mut cursor = SqliteSessionPersistence::max_end_seq(&db, &segment)?;
        let tx = db.conn.transaction().map_err(storage)?;
        let mut pending = Vec::new();
        let mut start = cursor;
        for event in events {
            if event.seq.get() != cursor {
                return Err(SessionPersistenceError::InvalidArgument(format!(
                    "SQLite append expected seq {cursor}, got {}",
                    event.seq.get()
                )));
            }
            pending.push(encode_event_json(event)?);
            cursor += 1;
            if pending.len() == frame_events {
                let encoded = encode_frame(&pending, compression, Some(&NativeZstdFrameCodec))?;
                tx.execute(
                    "INSERT INTO frames(segment_uuid,start_seq,end_seq,codec,payload) VALUES(?1,?2,?3,?4,?5)",
                    params![segment, start as i64, cursor as i64, encoded.codec, encoded.bytes],
                )
                .map_err(storage)?;
                pending = Vec::new();
                start = cursor;
            }
        }
        if !pending.is_empty() {
            let encoded = encode_frame(&pending, compression, Some(&NativeZstdFrameCodec))?;
            tx.execute(
                "INSERT INTO frames(segment_uuid,start_seq,end_seq,codec,payload) VALUES(?1,?2,?3,?4,?5)",
                params![segment, start as i64, cursor as i64, encoded.codec, encoded.bytes],
            )
            .map_err(storage)?;
        }
        tx.commit().map_err(storage)
    }

    async fn flush(&self) -> Result<(), SessionPersistenceError> {
        let state = self.state.lock().expect("sqlite handle mutex poisoned");
        self.ensure_open(&state, "flush")?;
        let db = self.service.db.lock().expect("sqlite db mutex poisoned");
        db.conn
            .execute_batch("PRAGMA wal_checkpoint(FULL)")
            .map_err(storage)?;
        Ok(())
    }

    async fn close(&self) -> Result<(), SessionPersistenceError> {
        {
            let mut state = self.state.lock().expect("sqlite handle mutex poisoned");
            if state.closed {
                return Ok(());
            }
            state.closed = true;
        }
        self.service
            .owners
            .lock()
            .expect("sqlite owners mutex poisoned")
            .remove(self.id.as_str());
        Ok(())
    }
}

/// SQLite handle implementation exposing a stable immutable header snapshot.
pub struct SqliteSessionHandleSnapshot {
    inner: SqliteSessionHandle,
    header_snapshot: SessionHeader,
}

#[async_trait]
impl SessionHandle for SqliteSessionHandleSnapshot {
    fn id(&self) -> &SessionId {
        self.inner.id()
    }
    fn header(&self) -> &SessionHeader {
        &self.header_snapshot
    }
    fn inherited_event_count(&self) -> SessionLogOffset {
        self.inner.inherited_event_count()
    }
    fn access(&self) -> SessionAccess {
        self.inner.access()
    }
    async fn read(
        &self,
        offset: u64,
        length: Option<usize>,
    ) -> Result<SessionHandleReadResult, SessionPersistenceError> {
        self.inner.read(offset, length).await
    }
    async fn append(&self, events: &[EventEnvelope]) -> Result<(), SessionPersistenceError> {
        self.inner.append(events).await
    }
    async fn flush(&self) -> Result<(), SessionPersistenceError> {
        self.inner.flush().await
    }
    async fn close(&self) -> Result<(), SessionPersistenceError> {
        self.inner.close().await
    }
}

#[async_trait]
impl SessionPersistence for SqliteSessionPersistence {
    async fn create(
        &self,
        header: SessionHeader,
        options: SessionPersistenceCreateOptions,
    ) -> Result<Box<dyn SessionHandle>, SessionPersistenceError> {
        let inherited = options.inherited_event_count.map(|v| v.get()).unwrap_or(0);
        if self.trace_exists(&header.id)? {
            return Err(SessionPersistenceError::AlreadyExists {
                session_id: header.id,
            });
        }
        self.create_trace(&header, inherited, options.parent_source.as_ref())?;
        self.write_marker(&header.id)?;
        let mut seeded = Vec::new();
        if let Some(parent) = options.parent_source.as_ref() {
            seeded.extend(parent.events.iter().cloned());
        }
        let handle = self.open(&header.id, SessionAccess::Write).await?;
        if !seeded.is_empty() {
            handle.append(&seeded).await?;
        }
        Ok(handle)
    }

    async fn open(
        &self,
        id: &SessionId,
        access: SessionAccess,
    ) -> Result<Box<dyn SessionHandle>, SessionPersistenceError> {
        let marker_path = self.layout.marker_path(id);
        if !marker_path.exists() {
            return Err(SessionPersistenceError::NotFound {
                session_id: id.clone(),
            });
        }
        let marker = decode_routing_marker(&std::fs::read_to_string(marker_path)?)?;
        verify_routing_marker(&marker, id, &self.layout.database)?;
        let Some((_trace_uuid, header, inherited, segment_uuid)) = self.load_trace(id)? else {
            return Err(SessionPersistenceError::NotFound {
                session_id: id.clone(),
            });
        };
        let state = Arc::new(Mutex::new(HandleState {
            closed: false,
            access,
            segment_uuid,
            inherited,
        }));
        if access == SessionAccess::Write {
            let mut owners = self.owners.lock().expect("sqlite owners mutex poisoned");
            if owners.get(id.as_str()).and_then(Weak::upgrade).is_some() {
                return Err(SessionPersistenceError::AlreadyOwned {
                    session_id: id.clone(),
                });
            }
            owners.insert(id.as_str().to_owned(), Arc::downgrade(&state));
        }
        let snapshot = header.clone();
        Ok(Box::new(SqliteSessionHandleSnapshot {
            inner: SqliteSessionHandle {
                service: Arc::new(self.clone()),
                id: id.clone(),
                state,
            },
            header_snapshot: snapshot,
        }))
    }

    async fn flush(&self) -> Result<(), SessionPersistenceError> {
        let db = self.db.lock().expect("sqlite db mutex poisoned");
        db.conn
            .execute_batch("PRAGMA wal_checkpoint(FULL)")
            .map_err(storage)?;
        Ok(())
    }

    async fn stat(
        &self,
        id: &SessionId,
    ) -> Result<Option<SessionPersistenceSnapshot>, SessionPersistenceError> {
        let Some((_, header, inherited, segment)) = self.load_trace(id)? else {
            return Ok(None);
        };
        let db = self.db.lock().expect("sqlite db mutex poisoned");
        let count = SqliteSessionPersistence::max_end_seq(&db, &segment)?;
        let metadata = std::fs::metadata(&self.layout.database).ok();
        Ok(Some(SessionPersistenceSnapshot {
            header,
            format_status: Some(SessionFormatStatus::Current),
            revision: SessionPersistenceRevision::from(format!(
                "sqlite:{count}:{}",
                metadata.as_ref().map(|m| m.len()).unwrap_or(0)
            )),
            event_count: Some(count.saturating_sub(inherited).max(count)),
            size_bytes: metadata.map(|m| m.len()),
            location: Some(dsh_session_session_persistence::SessionLocation {
                kind: "sqlite".into(),
                path: self.layout.database.clone(),
            }),
        }))
    }

    async fn list(&self) -> Result<Vec<SessionPersistenceSnapshot>, SessionPersistenceError> {
        let mut ids = Vec::new();
        for entry in std::fs::read_dir(&self.layout.segments_dir)? {
            let entry = entry?;
            let name = entry.file_name().to_string_lossy().to_string();
            if entry.path().extension().is_some_and(|ext| ext == "json") && name.len() == 69 {
                if let Ok(marker) = decode_routing_marker(&std::fs::read_to_string(entry.path())?) {
                    ids.push(marker.id);
                }
            }
        }
        ids.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        let mut out = Vec::new();
        for id in ids {
            if let Some(snapshot) = self.stat(&id).await? {
                out.push(snapshot);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::ids::SessionSeq;
    use serde_json::json;

    #[tokio::test]
    async fn creates_appends_reads_stats_and_lists() {
        let root = std::env::temp_dir().join(format!("dsh-sqlite-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let service =
            SqliteSessionPersistence::open_root(&root, FrameCompression::None, 2).unwrap();
        let header = SessionHeader::new(SessionId::from("s1"), 100);
        let handle = service
            .create(header.clone(), SessionPersistenceCreateOptions::default())
            .await
            .unwrap();
        for seq in 0..3u64 {
            handle
                .append(&[EventEnvelope {
                    kind: "turn/start".into(),
                    seq: SessionSeq::try_from(seq).unwrap(),
                    time: seq as i64,
                    data: json!({"turn":1}),
                    ignorable: None,
                    surface_op: None,
                    source_event_seqs: None,
                }])
                .await
                .unwrap();
        }
        assert_eq!(handle.read(1, Some(2)).await.unwrap().events.len(), 2);
        handle.close().await.unwrap();
        let read = service.open(&header.id, SessionAccess::Read).await.unwrap();
        assert_eq!(read.read(0, None).await.unwrap().events.len(), 3);
        assert_eq!(
            service.stat(&header.id).await.unwrap().unwrap().event_count,
            Some(3)
        );
        assert_eq!(service.list().await.unwrap().len(), 1);
    }
}
