//! The directory one Session works in, as the Client knows it.

use crate::units::u003::service::SessionListState;
use crate::units::u003::wire::{SessionId, SessionProjectionValues};
use serde_json::Value;

/// Read a projected string value by key from an open projection-values object.
pub fn projected_string(values: Option<&SessionProjectionValues>, key: &str) -> Option<String> {
    values
        .and_then(|values| values.get(key))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// Select a Session's directory from a list snapshot.
///
/// The projected `workingDirectory` wins over the header directory. The second
/// projection read preserves compatibility with rows hydrated before the
/// dedicated projection snapshot map existed.
pub fn select_session_directory(
    state: &SessionListState,
    session_id: &SessionId,
) -> Option<String> {
    projected_string(
        state
            .projections_by_session
            .get(session_id)
            .map(|projection| &projection.values),
        "workingDirectory",
    )
    .or_else(|| {
        projected_string(
            state
                .by_id
                .get(session_id)
                .and_then(|row| row.projection_values.as_ref()),
            "workingDirectory",
        )
    })
    .or_else(|| state.by_id.get(session_id).and_then(|row| row.cwd.clone()))
}

/// Narrow Sessions face needed for gesture-time directory reads.
pub trait SessionDirectorySessions {
    /// Snapshot of the connected Session's `workingDirectory` projection face.
    fn live_working_directory(&self, session_id: &SessionId) -> Option<Value>;
    /// Current catalog/list snapshot.
    fn list_snapshot(&self) -> SessionListState;
}

/// Read a Session's directory at gesture time: the connected Session's
/// projection face first, then the list snapshot.
pub fn session_directory<S: SessionDirectorySessions + ?Sized>(
    sessions: &S,
    session_id: &SessionId,
) -> Option<String> {
    sessions
        .live_working_directory(session_id)
        .as_ref()
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| select_session_directory(&sessions.list_snapshot(), session_id))
}
