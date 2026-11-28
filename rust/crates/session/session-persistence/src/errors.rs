//! Stable errors and refusal diagnostics shared across Session persistence backends.
//!
//! Matches `packages/session/session-persistence/src/errors.ts`.

use dsh_core::events::SESSION_FORMAT_VERSION;
use dsh_core::ids::SessionId;
use dsh_prelude::serde::{Deserialize, Serialize};
use std::path::PathBuf;
use thiserror::Error;

/// Backend-resolved, per-Session local artifact path used for diagnostics and export.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionLocation {
    pub kind: String,
    pub path: PathBuf,
}

/// Stable failures exposed by the Session persistence service and its handles.
#[derive(Debug, Error)]
pub enum SessionPersistenceError {
    #[error("session \"{session_id}\" not found")]
    NotFound { session_id: SessionId },
    #[error("session \"{session_id}\" already exists")]
    AlreadyExists { session_id: SessionId },
    #[error("session \"{session_id}\" is already owned by an active write handle")]
    AlreadyOwned { session_id: SessionId },
    #[error("session \"{session_id}\": {operation} is not available on a read handle")]
    ReadOnly {
        session_id: SessionId,
        operation: &'static str,
    },
    #[error("session \"{session_id}\": write ownership was lost; close this handle and reopen")]
    OwnershipLost { session_id: SessionId },
    #[error("session \"{session_id}\": {operation} on a closed handle")]
    HandleClosed {
        session_id: SessionId,
        operation: &'static str,
    },
    #[error("{message}")]
    Corruption { message: String },
    #[error("{message}")]
    FormatUnsupported {
        message: String,
        location: Option<SessionLocation>,
    },
    #[error("{code}: {message}")]
    Storage { code: &'static str, message: String },
    #[error("{0}")]
    InvalidArgument(String),
    #[error("session persistence I/O error: {0}")]
    Io(#[from] std::io::Error),
}

impl SessionPersistenceError {
    pub fn format_unsupported(
        reason: impl Into<String>,
        location: Option<SessionLocation>,
    ) -> Self {
        let reason = reason.into();
        let message = match &location {
            Some(loc) => format!("{reason} (raw log: {})", loc.path.display()),
            None => reason,
        };
        Self::FormatUnsupported { message, location }
    }

    pub fn corruption(message: impl Into<String>) -> Self {
        Self::Corruption {
            message: message.into(),
        }
    }

    pub fn storage(code: &'static str, message: impl Into<String>) -> Self {
        Self::Storage {
            code,
            message: message.into(),
        }
    }
}

/// Direction-aware refusal text for a stored session whose format version this
/// build does not read.
pub fn session_format_version_refusal(id: &str, version: u64) -> String {
    if version > u64::from(SESSION_FORMAT_VERSION) {
        format!(
            "session \"{id}\" uses log format v{version}, but this harness reads only v{SESSION_FORMAT_VERSION}: the log was written by a newer harness — upgrade the harness to open it"
        )
    } else {
        format!(
            "session \"{id}\" uses log format v{version}, older than the supported v{SESSION_FORMAT_VERSION}, and this build ships no upgrade path for it"
        )
    }
}
