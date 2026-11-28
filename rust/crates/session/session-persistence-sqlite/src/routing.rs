//! Routing marker codec for `<sessionsRoot>/.segments/<sha256(sessionId)>.json`.
//!
//! Matches `packages/session/session-persistence-sqlite/src/persistence.ts`.

use dsh_core::ids::SessionId;
use dsh_session_session_persistence::SessionPersistenceError;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Strict JSON payload stored in `.segments/<sha256(sessionId)>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoutingMarker {
    pub id: SessionId,
    pub database: PathBuf,
}

/// Encode a routing marker as JSON.
pub fn encode_routing_marker(marker: &RoutingMarker) -> Result<String, SessionPersistenceError> {
    serde_json::to_string(marker)
        .map_err(|err| SessionPersistenceError::InvalidArgument(err.to_string()))
}

/// Decode a strict routing marker from JSON.
pub fn decode_routing_marker(raw: &str) -> Result<RoutingMarker, SessionPersistenceError> {
    serde_json::from_str(raw).map_err(|err| {
        SessionPersistenceError::corruption(format!("invalid SQLite routing marker JSON: {err}"))
    })
}

/// Verify that a routing marker matches the requested `sessionId` and SQLite database path.
pub fn verify_routing_marker(
    marker: &RoutingMarker,
    expected_id: &SessionId,
    expected_database: &Path,
) -> Result<(), SessionPersistenceError> {
    if &marker.id != expected_id || marker.database != expected_database {
        return Err(SessionPersistenceError::storage(
            "SESSION_STORAGE_IDENTITY",
            format!(
                "routing marker mismatch for session \"{}\": expected database {}, got id \"{}\" at {}",
                expected_id.as_str(),
                expected_database.display(),
                marker.id.as_str(),
                marker.database.display()
            ),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_verifies_routing_marker() {
        let marker = RoutingMarker {
            id: SessionId::from("s1"),
            database: PathBuf::from("/tmp/.segments/sessions.sqlite"),
        };
        let raw = encode_routing_marker(&marker).unwrap();
        let decoded = decode_routing_marker(&raw).unwrap();
        assert_eq!(decoded, marker);
        assert!(
            verify_routing_marker(
                &decoded,
                &SessionId::from("s1"),
                Path::new("/tmp/.segments/sessions.sqlite")
            )
            .is_ok()
        );
        assert!(matches!(
            verify_routing_marker(
                &decoded,
                &SessionId::from("s1"),
                Path::new("/other/sessions.sqlite")
            ),
            Err(SessionPersistenceError::Storage {
                code: "SESSION_STORAGE_IDENTITY",
                ..
            })
        ));
    }
}
