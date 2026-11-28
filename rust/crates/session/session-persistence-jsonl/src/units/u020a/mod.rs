//! JSONL session persistence (`v4/<sessionId>.jsonl`): exclusive create, append-only
//! contiguous sequence enforcement, trailing-line crash recovery, and lockfile leases.
//!
//! Ported from `packages/session/session-persistence-jsonl/src/index.ts`.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{self, Value};

pub const JSONL_FORMAT_VERSION: u32 = 4;

/// Line 1 header record in a `v4/<sessionId>.jsonl` file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct JsonlSessionHeader {
    pub version: u32,
    pub session_id: String,
    pub created_at: i64,
    #[serde(default)]
    pub is_seeded: bool,
}

/// Event line inside a JSONL session file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct JsonlSessionEvent {
    #[serde(rename = "type")]
    pub kind: String,
    pub seq: u64,
    pub time: i64,
    pub data: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_op: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignorable: Option<bool>,
}

/// Result of loading a JSONL session, including whether a torn trailing line was truncated.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedJsonlSession {
    pub header: JsonlSessionHeader,
    pub events: Vec<JsonlSessionEvent>,
    pub recovered_torn_tail: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsonlError {
    AlreadyExists(String),
    NotFound(String),
    InvalidSessionId(String),
    VersionMismatch { expected: u32, actual: u32 },
    NonContiguousSeq { expected: u64, actual: u64 },
    CorruptHeader(String),
    LeaseHeld(String),
    Io(String),
}

impl std::fmt::Display for JsonlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AlreadyExists(id) => write!(f, "jsonl session `{id}` already exists"),
            Self::NotFound(id) => write!(f, "jsonl session `{id}` not found"),
            Self::InvalidSessionId(id) => write!(f, "invalid session id `{id}`"),
            Self::VersionMismatch { expected, actual } => {
                write!(
                    f,
                    "jsonl version mismatch: expected {expected}, got {actual}"
                )
            }
            Self::NonContiguousSeq { expected, actual } => {
                write!(f, "non-contiguous seq: expected {expected}, got {actual}")
            }
            Self::CorruptHeader(msg) => write!(f, "corrupt jsonl header: {msg}"),
            Self::LeaseHeld(id) => write!(f, "lease already held for `{id}`"),
            Self::Io(msg) => write!(f, "jsonl io error: {msg}"),
        }
    }
}

impl std::error::Error for JsonlError {}

fn validate_session_id(id: &str) -> Result<(), JsonlError> {
    if id.is_empty()
        || id.contains('/')
        || id.contains('\\')
        || id.contains("..")
        || id.contains('\0')
    {
        return Err(JsonlError::InvalidSessionId(id.into()));
    }
    Ok(())
}

/// Generation-scoped JSONL session store rooted at `<root>/v4/`.
#[derive(Debug, Clone)]
pub struct JsonlSessionStore {
    gen_dir: PathBuf,
}

impl JsonlSessionStore {
    pub fn new(root: impl AsRef<Path>) -> Result<Self, JsonlError> {
        let gen_dir = root.as_ref().join(format!("v{JSONL_FORMAT_VERSION}"));
        fs::create_dir_all(&gen_dir).map_err(|e| JsonlError::Io(e.to_string()))?;
        Ok(Self { gen_dir })
    }

    pub fn session_path(&self, session_id: &str) -> Result<PathBuf, JsonlError> {
        validate_session_id(session_id)?;
        Ok(self.gen_dir.join(format!("{session_id}.jsonl")))
    }

    fn lock_path(&self, session_id: &str) -> Result<PathBuf, JsonlError> {
        validate_session_id(session_id)?;
        Ok(self.gen_dir.join(format!("{session_id}.lock")))
    }

    pub fn create(&self, header: &JsonlSessionHeader) -> Result<(), JsonlError> {
        if header.version != JSONL_FORMAT_VERSION {
            return Err(JsonlError::VersionMismatch {
                expected: JSONL_FORMAT_VERSION,
                actual: header.version,
            });
        }
        let path = self.session_path(&header.session_id)?;
        let line =
            serde_json::to_string(header).map_err(|e| JsonlError::CorruptHeader(e.to_string()))?;
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    JsonlError::AlreadyExists(header.session_id.clone())
                } else {
                    JsonlError::Io(e.to_string())
                }
            })?;
        writeln!(f, "{line}").map_err(|e| JsonlError::Io(e.to_string()))?;
        Ok(())
    }

    pub fn append(&self, session_id: &str, events: &[JsonlSessionEvent]) -> Result<(), JsonlError> {
        let loaded = self.load(session_id)?;
        let mut expected = loaded.events.len() as u64;
        let mut buf = String::new();
        for ev in events {
            if ev.seq != expected {
                return Err(JsonlError::NonContiguousSeq {
                    expected,
                    actual: ev.seq,
                });
            }
            let line = serde_json::to_string(ev).map_err(|e| JsonlError::Io(e.to_string()))?;
            buf.push_str(&line);
            buf.push('\n');
            expected += 1;
        }
        let path = self.session_path(session_id)?;
        let mut f = OpenOptions::new()
            .append(true)
            .open(&path)
            .map_err(|e| JsonlError::Io(e.to_string()))?;
        f.write_all(buf.as_bytes())
            .map_err(|e| JsonlError::Io(e.to_string()))?;
        Ok(())
    }

    /// Load a session, preserving the longest valid contiguous prefix if the final line is torn.
    pub fn load(&self, session_id: &str) -> Result<LoadedJsonlSession, JsonlError> {
        let path = self.session_path(session_id)?;
        if !path.exists() {
            return Err(JsonlError::NotFound(session_id.into()));
        }
        let raw = fs::read_to_string(&path).map_err(|e| JsonlError::Io(e.to_string()))?;
        let mut lines = raw.lines();
        let first = lines
            .next()
            .ok_or_else(|| JsonlError::CorruptHeader("empty jsonl file".into()))?;
        let header: JsonlSessionHeader =
            serde_json::from_str(first).map_err(|e| JsonlError::CorruptHeader(e.to_string()))?;
        if header.version != JSONL_FORMAT_VERSION {
            return Err(JsonlError::VersionMismatch {
                expected: JSONL_FORMAT_VERSION,
                actual: header.version,
            });
        }

        let remaining: Vec<&str> = lines.collect();
        let mut events = Vec::with_capacity(remaining.len());
        let mut recovered_torn_tail = false;

        for (i, line) in remaining.iter().enumerate() {
            if line.trim().is_empty() {
                continue;
            }
            match serde_json::from_str::<JsonlSessionEvent>(line) {
                Ok(ev) if ev.seq == events.len() as u64 => events.push(ev),
                _ if i + 1 == remaining.len() => {
                    recovered_torn_tail = true;
                    break;
                }
                Ok(ev) => {
                    return Err(JsonlError::NonContiguousSeq {
                        expected: events.len() as u64,
                        actual: ev.seq,
                    });
                }
                Err(e) => return Err(JsonlError::CorruptHeader(e.to_string())),
            }
        }

        Ok(LoadedJsonlSession {
            header,
            events,
            recovered_torn_tail,
        })
    }

    pub fn acquire_lock(&self, session_id: &str, owner: &str) -> Result<(), JsonlError> {
        let lock = self.lock_path(session_id)?;
        let mut f = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&lock)
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    JsonlError::LeaseHeld(session_id.into())
                } else {
                    JsonlError::Io(e.to_string())
                }
            })?;
        writeln!(f, "{owner}").map_err(|e| JsonlError::Io(e.to_string()))
    }

    pub fn release_lock(&self, session_id: &str) -> Result<(), JsonlError> {
        let lock = self.lock_path(session_id)?;
        if lock.exists() {
            fs::remove_file(&lock).map_err(|e| JsonlError::Io(e.to_string()))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn create_append_lock_and_recover_torn_trailing_line() {
        let dir = std::env::temp_dir().join(format!(
            "dsh-jsonl-test-{}",
            dsh_prelude::uuid::Uuid::new_v4().simple()
        ));
        let store = JsonlSessionStore::new(&dir).unwrap();
        store
            .create(&JsonlSessionHeader {
                version: 4,
                session_id: "s1".into(),
                created_at: 1000,
                is_seeded: false,
            })
            .unwrap();
        store
            .append(
                "s1",
                &[JsonlSessionEvent {
                    kind: "turn/start".into(),
                    seq: 0,
                    time: 1001,
                    data: json!({ "turn": 1 }),
                    surface_op: None,
                    ignorable: None,
                }],
            )
            .unwrap();

        // Simulate crash leaving a torn trailing JSON line.
        let p = store.session_path("s1").unwrap();
        let mut f = OpenOptions::new().append(true).open(&p).unwrap();
        write!(f, "{{\"type\":\"turn/end\",\"seq\":1").unwrap();

        let loaded = store.load("s1").unwrap();
        assert_eq!(loaded.events.len(), 1);
        assert!(loaded.recovered_torn_tail);

        store.acquire_lock("s1", "pid-1").unwrap();
        assert!(matches!(
            store.acquire_lock("s1", "pid-2"),
            Err(JsonlError::LeaseHeld(_))
        ));
        store.release_lock("s1").unwrap();

        let _ = fs::remove_dir_all(&dir);
    }
}
