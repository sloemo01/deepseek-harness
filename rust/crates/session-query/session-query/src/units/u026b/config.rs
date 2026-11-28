//! Public configuration and typed failures for the combined session-query service.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Default maximum `before`/`after` raw-event window.
pub const SESSION_QUERY_READ_WINDOW_MAX: u64 = 50;
/// Default maximum number of concurrent persisted-log reads in one batch read.
pub const SESSION_QUERY_DEFAULT_PERSISTED_INSPECT_CONCURRENCY: usize = 4;
/// Default maximum number of cold prepared-Session observations retained for reuse.
pub const SESSION_QUERY_DEFAULT_PREPARED_SESSION_CACHE_SIZE: usize = 5;

/// Backend-independent configuration inherited by every session-query implementation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    /// Maximum accepted raw read context on either side. Defaults to 50.
    pub read_window_max: Option<u64>,
    /// Maximum concurrent persisted-log reads in one batch read. Defaults to 4.
    pub persisted_read_concurrency: Option<usize>,
    /// Maximum cold prepared-Session observations retained for reuse. Defaults to 5.
    pub prepared_session_cache_size: Option<usize>,
}

/// Stable machine-routable failure taxonomy for session reads, traces, and search.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SessionQueryErrorCode {
    #[serde(rename = "SESSION_QUERY_ABORTED")]
    Aborted,
    #[serde(rename = "SESSION_QUERY_CORRUPT_SESSION")]
    CorruptSession,
    #[serde(rename = "SESSION_QUERY_EVENT_NOT_FOUND")]
    EventNotFound,
    #[serde(rename = "SESSION_QUERY_INDEX_FAILED")]
    IndexFailed,
    #[serde(rename = "SESSION_QUERY_INVALID_CONFIG")]
    InvalidConfig,
    #[serde(rename = "SESSION_QUERY_INVALID_CURSOR")]
    InvalidCursor,
    #[serde(rename = "SESSION_QUERY_INVALID_FILTER")]
    InvalidFilter,
    #[serde(rename = "SESSION_QUERY_INVALID_LIMIT")]
    InvalidLimit,
    #[serde(rename = "SESSION_QUERY_INVALID_QUERY")]
    InvalidQuery,
    #[serde(rename = "SESSION_QUERY_INVALID_LINEAGE")]
    InvalidLineage,
    #[serde(rename = "SESSION_QUERY_INVALID_SURFACE")]
    InvalidSurface,
    #[serde(rename = "SESSION_QUERY_INVALID_WINDOW")]
    InvalidWindow,
    #[serde(rename = "SESSION_QUERY_PERSISTENCE_FAILED")]
    PersistenceFailed,
    #[serde(rename = "SESSION_QUERY_SEARCH_DISABLED")]
    SearchDisabled,
    #[serde(rename = "SESSION_QUERY_SESSION_NOT_FOUND")]
    SessionNotFound,
    #[serde(rename = "SESSION_QUERY_STALE_CURSOR")]
    StaleCursor,
    #[serde(rename = "SESSION_QUERY_SOURCE_CONFLICT")]
    SourceConflict,
}

/// Typed session-query failure whose `code` is one closed taxonomy member.
#[derive(Clone, Debug, Error, PartialEq, Eq)]
#[error("{message}")]
pub struct SessionQueryError {
    pub message: String,
    pub code: SessionQueryErrorCode,
}

impl SessionQueryError {
    pub fn new(message: impl Into<String>, code: SessionQueryErrorCode) -> Self {
        Self {
            message: message.into(),
            code,
        }
    }

    pub fn invalid_filter(detail: impl Into<String>) -> Self {
        Self::new(
            format!("session {}", detail.into()),
            SessionQueryErrorCode::InvalidFilter,
        )
    }

    pub fn not_found(session_id: &str) -> Self {
        Self::new(
            format!("session \"{session_id}\" not found"),
            SessionQueryErrorCode::SessionNotFound,
        )
    }
}

pub type SessionQueryResult<T> = Result<T, SessionQueryError>;

/// Cancellation token used by the Rust query seams. Query providers receive
/// clones so caller waiting and provider work interrupt together. The inner
/// token is the same tokio-util token used by tool callers, so adapters can
/// forward cancellation without a lossy polling bridge.
#[derive(Clone, Debug, Default)]
pub struct CancellationToken {
    inner: tokio_util::sync::CancellationToken,
}

impl CancellationToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_tokio(inner: tokio_util::sync::CancellationToken) -> Self {
        Self { inner }
    }

    pub fn as_tokio(&self) -> &tokio_util::sync::CancellationToken {
        &self.inner
    }

    pub fn cancel(&self) {
        self.inner.cancel()
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner.is_cancelled()
    }

    pub fn throw_if_aborted(&self) -> SessionQueryResult<()> {
        if self.is_cancelled() {
            return Err(SessionQueryError::new(
                "session query was aborted",
                SessionQueryErrorCode::Aborted,
            ));
        }
        Ok(())
    }
}

pub fn optional_throw(signal: Option<&CancellationToken>) -> SessionQueryResult<()> {
    if let Some(signal) = signal {
        signal.throw_if_aborted()?;
    }
    Ok(())
}

/// Validate backend-independent configuration.
pub fn validate_config(config: Config) -> SessionQueryResult<(u64, usize, usize)> {
    let read_window_max = config
        .read_window_max
        .unwrap_or(SESSION_QUERY_READ_WINDOW_MAX);
    let persisted = config
        .persisted_read_concurrency
        .unwrap_or(SESSION_QUERY_DEFAULT_PERSISTED_INSPECT_CONCURRENCY);
    if persisted == 0 {
        return Err(SessionQueryError::new(
            "session-query: persistedReadConcurrency must be a positive safe integer",
            SessionQueryErrorCode::InvalidConfig,
        ));
    }
    let cache = config
        .prepared_session_cache_size
        .unwrap_or(SESSION_QUERY_DEFAULT_PREPARED_SESSION_CACHE_SIZE);
    if cache == 0 {
        return Err(SessionQueryError::new(
            "session-query: preparedSessionCacheSize must be a positive safe integer",
            SessionQueryErrorCode::InvalidConfig,
        ));
    }
    Ok((read_window_max, persisted, cache))
}
