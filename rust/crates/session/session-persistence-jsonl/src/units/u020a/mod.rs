//! JSONL filesystem-backed Session persistence service (`u020a`).
//!
//! Implements canonical project/session path layout, immutable generation
//! filenames, torn-tail reads, exclusive POSIX write leases, append validation,
//! Zstd physical compression, and snapshot/list behavior. Historical immutable
//! generations are never overwritten by this unit.

use async_trait::async_trait;
use dsh_core::events::EventEnvelope;
use dsh_core::ids::{SessionId, SessionLogOffset};
use dsh_core::session_header::{SessionHeader, SessionSeedEventState};
use dsh_session_session_persistence::{
    SessionAccess, SessionFormatStatus, SessionHandle, SessionHandleReadResult, SessionLocation,
    SessionPersistence, SessionPersistenceCreateOptions, SessionPersistenceError,
    SessionPersistenceRevision, SessionPersistenceSnapshot, validate_create_header,
};
use std::collections::{HashMap, HashSet};
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::MetadataExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, Weak};

use crate::{
    JsonlCompression, decode_event_line, encode_event_line, encode_header_line,
    generation_log_path, scan_log, session_dir,
};

const LOCK_EX: i32 = 2;
const LOCK_NB: i32 = 4;
const LOCK_UN: i32 = 8;

unsafe extern "C" {
    fn flock(fd: i32, operation: i32) -> i32;
}

/// POSIX non-blocking inode-verified write lease on `session.lock`.
pub struct JsonlWriteLease {
    file: File,
    session_id: SessionId,
}

impl JsonlWriteLease {
    pub fn acquire(
        session_directory: &std::path::Path,
        session_id: &SessionId,
    ) -> Result<Self, SessionPersistenceError> {
        std::fs::create_dir_all(session_directory)?;
        let path = session_directory.join("session.lock");
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .open(&path)?;
        let result = unsafe { flock(file.as_raw_fd(), LOCK_EX | LOCK_NB) };
        if result != 0 {
            return Err(SessionPersistenceError::AlreadyOwned {
                session_id: session_id.clone(),
            });
        }
        let before = file.metadata()?;
        let after = std::fs::metadata(&path)?;
        if before.dev() != after.dev() || before.ino() != after.ino() {
            unsafe { flock(file.as_raw_fd(), LOCK_UN) };
            return Err(SessionPersistenceError::OwnershipLost {
                session_id: session_id.clone(),
            });
        }
        Ok(Self {
            file,
            session_id: session_id.clone(),
        })
    }

    pub fn verify(
        &self,
        session_directory: &std::path::Path,
    ) -> Result<(), SessionPersistenceError> {
        let path = session_directory.join("session.lock");
        let before = self.file.metadata()?;
        let after =
            std::fs::metadata(path).map_err(|_| SessionPersistenceError::OwnershipLost {
                session_id: self.session_id.clone(),
            })?;
        if before.dev() != after.dev() || before.ino() != after.ino() {
            return Err(SessionPersistenceError::OwnershipLost {
                session_id: self.session_id.clone(),
            });
        }
        Ok(())
    }
}

impl Drop for JsonlWriteLease {
    fn drop(&mut self) {
        unsafe { flock(self.file.as_raw_fd(), LOCK_UN) };
    }
}

fn read_physical(
    path: &std::path::Path,
    compression: JsonlCompression,
) -> Result<Vec<u8>, SessionPersistenceError> {
    let mut bytes = Vec::new();
    File::open(path)?.read_to_end(&mut bytes)?;
    if compression == JsonlCompression::Zstd {
        zstd::stream::decode_all(bytes.as_slice()).map_err(|err| {
            SessionPersistenceError::corruption(format!("cannot decompress JSONL session: {err}"))
        })
    } else {
        Ok(bytes)
    }
}

fn write_physical(
    path: &std::path::Path,
    compression: JsonlCompression,
    bytes: &[u8],
) -> Result<(), SessionPersistenceError> {
    let bytes = if compression == JsonlCompression::Zstd {
        zstd::stream::encode_all(bytes, 3).map_err(|err| {
            SessionPersistenceError::storage("SESSION_STORAGE_COMPRESS", err.to_string())
        })?
    } else {
        bytes.to_vec()
    };
    std::fs::write(path, bytes)?;
    Ok(())
}

fn revision(path: &std::path::Path) -> SessionPersistenceRevision {
    let metadata = std::fs::metadata(path).ok();
    SessionPersistenceRevision::from(match metadata {
        Some(meta) => format!(
            "{}:{}:{}:{}",
            meta.dev(),
            meta.ino(),
            meta.len(),
            meta.mtime_nsec()
        ),
        None => "missing".into(),
    })
}

/// Durable append-only JSONL Session persistence root.
#[derive(Clone)]
pub struct JsonlSessionPersistence {
    root: PathBuf,
    compression: JsonlCompression,
    owners: Arc<Mutex<HashMap<String, Weak<Mutex<HandleState>>>>>,
}

impl JsonlSessionPersistence {
    pub fn open_root(
        root: impl Into<PathBuf>,
        compression: JsonlCompression,
    ) -> Result<Self, SessionPersistenceError> {
        let root = root.into();
        std::fs::create_dir_all(&root)?;
        Ok(Self {
            root,
            compression,
            owners: Arc::new(Mutex::new(HashMap::new())),
        })
    }

    fn target_path(&self, header: &SessionHeader) -> Result<PathBuf, SessionPersistenceError> {
        generation_log_path(
            &self.root,
            header.cwd.as_deref(),
            &header.id,
            4,
            self.compression,
        )
    }

    fn read_scan(
        &self,
        header: &SessionHeader,
    ) -> Result<crate::SessionLogScan, SessionPersistenceError> {
        let path = self.target_path(header)?;
        let bytes = read_physical(&path, self.compression)?;
        scan_log(&bytes)
    }

    fn find_header_by_id(
        &self,
        id: &SessionId,
    ) -> Result<Option<(SessionHeader, PathBuf)>, SessionPersistenceError> {
        for entry in std::fs::read_dir(&self.root)? {
            let project = entry?.path();
            if !project.is_dir() || project.file_name().is_some_and(|x| x == ".segments") {
                continue;
            }
            for session in std::fs::read_dir(project)? {
                let dir = session?.path();
                if !dir.is_dir() {
                    continue;
                }
                let file = dir.join(
                    crate::generation_log_filename(4, self.compression)
                        .map_err(|e| SessionPersistenceError::InvalidArgument(e.to_string()))?,
                );
                if !file.exists() {
                    continue;
                }
                let scan = scan_log(&read_physical(&file, self.compression)?)?;
                if scan.meta.id == *id {
                    return Ok(Some((scan.meta, file)));
                }
            }
        }
        Ok(None)
    }
}

struct HandleState {
    closed: bool,
    access: SessionAccess,
    path: PathBuf,
    header: SessionHeader,
    inherited: u64,
    lease: Option<JsonlWriteLease>,
}

/// One JSONL per-session handle.
pub struct JsonlSessionHandle {
    service: Arc<JsonlSessionPersistence>,
    id: SessionId,
    state: Arc<Mutex<HandleState>>,
    header_snapshot: SessionHeader,
}

impl JsonlSessionHandle {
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

    fn decoded_events(
        &self,
        state: &HandleState,
    ) -> Result<Vec<EventEnvelope>, SessionPersistenceError> {
        let bytes = read_physical(&state.path, self.service.compression)?;
        Ok(scan_log(&bytes)?.events)
    }
}

#[async_trait]
impl SessionHandle for JsonlSessionHandle {
    fn id(&self) -> &SessionId {
        &self.id
    }
    fn header(&self) -> &SessionHeader {
        &self.header_snapshot
    }
    fn inherited_event_count(&self) -> SessionLogOffset {
        let state = self.state.lock().expect("jsonl handle mutex poisoned");
        SessionLogOffset::try_from(state.inherited).unwrap_or(SessionLogOffset::ZERO)
    }
    fn access(&self) -> SessionAccess {
        self.state
            .lock()
            .expect("jsonl handle mutex poisoned")
            .access
    }

    async fn read(
        &self,
        offset: u64,
        length: Option<usize>,
    ) -> Result<SessionHandleReadResult, SessionPersistenceError> {
        let state = self.state.lock().expect("jsonl handle mutex poisoned");
        self.ensure_open(&state, "read")?;
        let all = self.decoded_events(&state)?;
        let start = usize::try_from(offset).map_err(|_| {
            SessionPersistenceError::InvalidArgument("read offset exceeds usize".into())
        })?;
        let iter = all.into_iter().skip(start);
        let events = match length {
            Some(length) => iter.take(length).collect(),
            None => iter.collect(),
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
        let (path, is_write) = {
            let state = self.state.lock().expect("jsonl handle mutex poisoned");
            self.ensure_open(&state, "append")?;
            if state.access == SessionAccess::Read {
                return Err(SessionPersistenceError::ReadOnly {
                    session_id: self.id.clone(),
                    operation: "append",
                });
            }
            if let Some(lease) = &state.lease {
                lease.verify(
                    state
                        .path
                        .parent()
                        .unwrap_or_else(|| std::path::Path::new("/")),
                )?;
            }
            (state.path.clone(), state.access == SessionAccess::Write)
        };
        if !is_write {
            return Err(SessionPersistenceError::ReadOnly {
                session_id: self.id.clone(),
                operation: "append",
            });
        }
        let mut existing = read_physical(&path, self.service.compression)?;
        let scan = scan_log(&existing)?;
        let mut cursor = scan.events.len() as u64;
        if !existing.ends_with(b"\n") {
            existing.truncate(scan.committed_bytes);
        }
        for event in events {
            if event.seq.get() != cursor {
                return Err(SessionPersistenceError::InvalidArgument(format!(
                    "JSONL append expected seq {cursor}, got {}",
                    event.seq.get()
                )));
            }
            let line = encode_event_line(event)?;
            existing.extend_from_slice(line.as_bytes());
            existing.push(b'\n');
            // Validate every committed row at the durable boundary before writing.
            decode_event_line(line.as_bytes())?;
            cursor += 1;
        }
        write_physical(&path, self.service.compression, &existing)?;
        Ok(())
    }

    async fn flush(&self) -> Result<(), SessionPersistenceError> {
        let state = self.state.lock().expect("jsonl handle mutex poisoned");
        self.ensure_open(&state, "flush")?;
        File::open(&state.path)?.sync_all()?;
        if let Some(parent) = state.path.parent() {
            File::open(parent)?.sync_all()?;
        }
        Ok(())
    }

    async fn close(&self) -> Result<(), SessionPersistenceError> {
        {
            let mut state = self.state.lock().expect("jsonl handle mutex poisoned");
            if state.closed {
                return Ok(());
            }
            state.closed = true;
            state.lease = None;
        }
        self.service
            .owners
            .lock()
            .expect("jsonl owners mutex poisoned")
            .remove(self.id.as_str());
        Ok(())
    }
}

#[async_trait]
impl SessionPersistence for JsonlSessionPersistence {
    async fn create(
        &self,
        header: SessionHeader,
        options: SessionPersistenceCreateOptions,
    ) -> Result<Box<dyn SessionHandle>, SessionPersistenceError> {
        let inherited = options.inherited_event_count.map(|v| v.get()).unwrap_or(0);
        validate_create_header(&header, options.inherited_event_count)?;
        if self.find_header_by_id(&header.id)?.is_some() {
            return Err(SessionPersistenceError::AlreadyExists {
                session_id: header.id,
            });
        }
        let path = self.target_path(&header)?;
        if path.exists() {
            return Err(SessionPersistenceError::AlreadyExists {
                session_id: header.id,
            });
        }
        let dir = session_dir(&self.root, header.cwd.as_deref(), &header.id)?;
        std::fs::create_dir_all(&dir)?;
        let mut bytes = encode_header_line(&header, options.inherited_event_count)?.into_bytes();
        bytes.push(b'\n');
        write_physical(&path, self.compression, &bytes)?;
        let handle = self.open(&header.id, SessionAccess::Write).await?;
        if let Some(parent) = options.parent_source {
            if parent.events.len() as u64 != inherited {
                return Err(SessionPersistenceError::InvalidArgument(
                    "fork parent source events must exactly match inherited_event_count".into(),
                ));
            }
            handle.append(&parent.events).await?;
        }
        Ok(handle)
    }

    async fn open(
        &self,
        id: &SessionId,
        access: SessionAccess,
    ) -> Result<Box<dyn SessionHandle>, SessionPersistenceError> {
        let Some((header, path)) = self.find_header_by_id(id)? else {
            return Err(SessionPersistenceError::NotFound {
                session_id: id.clone(),
            });
        };
        let scan = scan_log(&read_physical(&path, self.compression)?)?;
        let lease = if access == SessionAccess::Write {
            let dir = path.parent().ok_or_else(|| {
                SessionPersistenceError::corruption("session log has no parent directory")
            })?;
            let lease = JsonlWriteLease::acquire(dir, id)?;
            let owners = self.owners.lock().expect("jsonl owners mutex poisoned");
            if owners.get(id.as_str()).and_then(Weak::upgrade).is_some() {
                return Err(SessionPersistenceError::AlreadyOwned {
                    session_id: id.clone(),
                });
            }
            Some(lease)
        } else {
            None
        };
        let state = Arc::new(Mutex::new(HandleState {
            closed: false,
            access,
            path,
            header: header.clone(),
            inherited: scan.inherited_event_count.get(),
            lease,
        }));
        if access == SessionAccess::Write {
            self.owners
                .lock()
                .expect("jsonl owners mutex poisoned")
                .insert(id.as_str().to_owned(), Arc::downgrade(&state));
        }
        Ok(Box::new(JsonlSessionHandle {
            service: Arc::new(self.clone()),
            id: id.clone(),
            state,
            header_snapshot: header,
        }))
    }

    async fn flush(&self) -> Result<(), SessionPersistenceError> {
        File::open(&self.root)?.sync_all()?;
        Ok(())
    }

    async fn stat(
        &self,
        id: &SessionId,
    ) -> Result<Option<SessionPersistenceSnapshot>, SessionPersistenceError> {
        let Some((header, path)) = self.find_header_by_id(id)? else {
            return Ok(None);
        };
        let scan = scan_log(&read_physical(&path, self.compression)?)?;
        let size = std::fs::metadata(&path).ok().map(|m| m.len());
        Ok(Some(SessionPersistenceSnapshot {
            header,
            format_status: Some(SessionFormatStatus::Current),
            revision: revision(&path),
            event_count: Some(scan.events.len() as u64),
            size_bytes: size,
            location: Some(SessionLocation {
                kind: "jsonl".into(),
                path,
            }),
        }))
    }

    async fn list(&self) -> Result<Vec<SessionPersistenceSnapshot>, SessionPersistenceError> {
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        if !self.root.exists() {
            return Ok(out);
        }
        for entry in std::fs::read_dir(&self.root)? {
            let project = entry?.path();
            if !project.is_dir() {
                continue;
            }
            for session in std::fs::read_dir(project)? {
                let dir = session?.path();
                if !dir.is_dir() {
                    continue;
                }
                let path = dir.join(
                    crate::generation_log_filename(4, self.compression)
                        .map_err(|e| SessionPersistenceError::InvalidArgument(e.to_string()))?,
                );
                if !path.exists() || !seen.insert(path.clone()) {
                    continue;
                }
                let bytes = read_physical(&path, self.compression)?;
                if let Ok(scan) = scan_log(&bytes) {
                    out.push(SessionPersistenceSnapshot {
                        header: scan.meta,
                        format_status: Some(SessionFormatStatus::Current),
                        revision: revision(&path),
                        event_count: Some(scan.events.len() as u64),
                        size_bytes: std::fs::metadata(&path).ok().map(|m| m.len()),
                        location: Some(SessionLocation {
                            kind: "jsonl".into(),
                            path,
                        }),
                    });
                }
            }
        }
        out.sort_by(|left, right| left.header.id.as_str().cmp(right.header.id.as_str()));
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::ids::SessionSeq;
    use serde_json::json;

    fn tempdir(name: &str) -> PathBuf {
        let path =
            std::env::temp_dir().join(format!("dsh-jsonl-test-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    #[tokio::test]
    async fn creates_appends_reads_stats_and_reopens() {
        let root = tempdir("roundtrip");
        let service = JsonlSessionPersistence::open_root(&root, JsonlCompression::None).unwrap();
        let header = SessionHeader::new(SessionId::from("s1"), 100);
        let handle = service
            .create(header.clone(), SessionPersistenceCreateOptions::default())
            .await
            .unwrap();
        handle
            .append(&[EventEnvelope {
                kind: "turn/start".into(),
                seq: SessionSeq::try_from(0).unwrap(),
                time: 1,
                data: json!({"turn":1}),
                ignorable: None,
                surface_op: None,
                source_event_seqs: None,
            }])
            .await
            .unwrap();
        let read = handle.read(0, None).await.unwrap();
        assert_eq!(read.events.len(), 1);
        handle.close().await.unwrap();
        let reopened = service.open(&header.id, SessionAccess::Read).await.unwrap();
        assert_eq!(reopened.read(0, None).await.unwrap().events.len(), 1);
        assert_eq!(
            service.stat(&header.id).await.unwrap().unwrap().event_count,
            Some(1)
        );
        assert_eq!(service.list().await.unwrap().len(), 1);
    }
}
