//! Session persistence capability definition (`SessionPersistenceBackend`, leases,
//! durable append/load contracts, and registry).
//!
//! Ported from `packages/session/session-persistence/src/index.ts`.

use std::sync::{Arc, RwLock};

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

/// Current durable session format version.
pub const SESSION_FORMAT_VERSION: u32 = 4;

/// Durable session header stored as record 0 / session row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct DurableSessionHeader {
    pub version: u32,
    pub session_id: String,
    pub created_at: i64,
    #[serde(default)]
    pub is_seeded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_session_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delegation_depth: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
}

/// Durable event envelope persisted in append-only order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct DurableEventRecord {
    #[serde(rename = "type")]
    pub kind: String,
    pub seq: u64,
    pub time: i64,
    pub data: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_op: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_event_seqs: Option<Vec<u64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignorable: Option<bool>,
}

/// Active writer lease for a session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SessionLease {
    pub session_id: String,
    pub owner_token: String,
    pub acquired_at_ms: i64,
    pub expires_at_ms: i64,
}

/// Structured session persistence errors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionPersistenceError {
    NotConfigured,
    AlreadyExists(String),
    NotFound(String),
    LeaseHeld { session_id: String, owner: String },
    NonContiguousSeq { expected: u64, actual: u64 },
    Corrupt(String),
    Io(String),
}

impl std::fmt::Display for SessionPersistenceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotConfigured => write!(f, "no session persistence backend registered"),
            Self::AlreadyExists(id) => write!(f, "session `{id}` already exists"),
            Self::NotFound(id) => write!(f, "session `{id}` not found"),
            Self::LeaseHeld { session_id, owner } => {
                write!(f, "session `{session_id}` lease held by `{owner}`")
            }
            Self::NonContiguousSeq { expected, actual } => {
                write!(
                    f,
                    "non-contiguous event seq: expected {expected}, got {actual}"
                )
            }
            Self::Corrupt(msg) => write!(f, "corrupt session data: {msg}"),
            Self::Io(msg) => write!(f, "session persistence io error: {msg}"),
        }
    }
}

impl std::error::Error for SessionPersistenceError {}

/// Trait implemented by JSONL and SQLite session persistence backends.
#[async_trait]
pub trait SessionPersistenceBackend: Send + Sync {
    async fn create_session(
        &self,
        header: &DurableSessionHeader,
    ) -> Result<(), SessionPersistenceError>;

    async fn append_events(
        &self,
        session_id: &str,
        events: &[DurableEventRecord],
    ) -> Result<(), SessionPersistenceError>;

    async fn load_session(
        &self,
        session_id: &str,
    ) -> Result<(DurableSessionHeader, Vec<DurableEventRecord>), SessionPersistenceError>;

    async fn list_sessions(&self) -> Result<Vec<String>, SessionPersistenceError>;
    async fn delete_session(&self, session_id: &str) -> Result<bool, SessionPersistenceError>;

    async fn acquire_lease(
        &self,
        session_id: &str,
        owner_token: &str,
        ttl_ms: i64,
        now_ms: i64,
    ) -> Result<SessionLease, SessionPersistenceError>;

    async fn release_lease(
        &self,
        session_id: &str,
        owner_token: &str,
    ) -> Result<bool, SessionPersistenceError>;
}

/// Registry holding the active session persistence backend.
#[derive(Clone, Default)]
pub struct SessionPersistenceRegistry {
    backend: Arc<RwLock<Option<Arc<dyn SessionPersistenceBackend>>>>,
}

impl SessionPersistenceRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_backend(&self, backend: Arc<dyn SessionPersistenceBackend>) {
        *self
            .backend
            .write()
            .expect("session persistence lock poisoned") = Some(backend);
    }

    pub fn backend(&self) -> Result<Arc<dyn SessionPersistenceBackend>, SessionPersistenceError> {
        self.backend
            .read()
            .expect("session persistence lock poisoned")
            .clone()
            .ok_or(SessionPersistenceError::NotConfigured)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_starts_unconfigured() {
        let reg = SessionPersistenceRegistry::new();
        assert_eq!(
            reg.backend().err(),
            Some(SessionPersistenceError::NotConfigured)
        );
    }
}
