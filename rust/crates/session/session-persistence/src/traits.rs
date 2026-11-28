//! Backend-agnostic Session persistence traits and handle contracts.
//!
//! Matches `packages/session/session-persistence/src/handle.ts`, `index.ts`,
//! and `revision.ts`.

use crate::errors::{SessionLocation, SessionPersistenceError};
use async_trait::async_trait;
use dsh_core::events::EventEnvelope;
use dsh_core::ids::{SessionId, SessionLogOffset};
use dsh_core::session_header::{SessionHeader, SessionSeedEventState};
use serde::{Deserialize, Serialize};

/// Opaque change token returned by `stat` and `list`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionPersistenceRevision(pub String);

impl SessionPersistenceRevision {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<String> for SessionPersistenceRevision {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for SessionPersistenceRevision {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

/// Log access granted by an open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionAccess {
    Read,
    Write,
}

/// Header-only format classification reported on snapshots.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SessionFormatStatus {
    Current,
    MigrationRequired,
}

/// Lightweight stored-session observation returned by `stat` and `list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionPersistenceSnapshot {
    pub header: SessionHeader,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format_status: Option<SessionFormatStatus>,
    pub revision: SessionPersistenceRevision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub event_count: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size_bytes: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<SessionLocation>,
}

/// Fork history supplied to `SessionPersistence::create`.
#[derive(Debug, Clone)]
pub struct ParentForkSource {
    pub session_id: SessionId,
    pub end_seq: SessionLogOffset,
    pub events: Vec<EventEnvelope>,
}

/// Options for `SessionPersistence::create`.
#[derive(Debug, Clone, Default)]
pub struct SessionPersistenceCreateOptions {
    pub inherited_event_count: Option<SessionLogOffset>,
    pub parent_source: Option<ParentForkSource>,
}

/// One persistence event slice returned by `SessionHandle::read`.
#[derive(Debug, Clone)]
pub struct SessionHandleReadResult {
    pub event_state: SessionSeedEventState,
    pub events: Vec<EventEnvelope>,
}

/// Complete validated logical session read.
#[derive(Debug, Clone)]
pub struct SessionInspection {
    pub meta: SessionHeader,
    pub inherited_event_count: SessionLogOffset,
    pub events: Vec<EventEnvelope>,
}

/// Per-session storage handle: one open channel onto an append-only event log.
#[async_trait]
pub trait SessionHandle: Send + Sync {
    fn id(&self) -> &SessionId;
    fn header(&self) -> &SessionHeader;
    fn inherited_event_count(&self) -> SessionLogOffset;
    fn access(&self) -> SessionAccess;

    async fn read(
        &self,
        offset: u64,
        length: Option<usize>,
    ) -> Result<SessionHandleReadResult, SessionPersistenceError>;

    async fn append(&self, events: &[EventEnvelope]) -> Result<(), SessionPersistenceError>;

    async fn flush(&self) -> Result<(), SessionPersistenceError>;

    async fn close(&self) -> Result<(), SessionPersistenceError>;
}

/// Durable append-only Session storage service trait (JSONL, SQLite, etc.).
#[async_trait]
pub trait SessionPersistence: Send + Sync {
    async fn create(
        &self,
        header: SessionHeader,
        options: SessionPersistenceCreateOptions,
    ) -> Result<Box<dyn SessionHandle>, SessionPersistenceError>;

    async fn open(
        &self,
        id: &SessionId,
        access: SessionAccess,
    ) -> Result<Box<dyn SessionHandle>, SessionPersistenceError>;

    async fn flush(&self) -> Result<(), SessionPersistenceError>;

    async fn stat(
        &self,
        id: &SessionId,
    ) -> Result<Option<SessionPersistenceSnapshot>, SessionPersistenceError>;

    async fn list(&self) -> Result<Vec<SessionPersistenceSnapshot>, SessionPersistenceError>;
}
