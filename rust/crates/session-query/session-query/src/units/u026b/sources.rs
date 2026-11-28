//! Shared immutable-header checks for logical session source observers.

use super::config::{SessionQueryError, SessionQueryErrorCode, SessionQueryResult};
use super::types::SessionHeader;

/// Reject incompatible observations of one logical session source.
pub fn assert_session_headers_compatible(
    a: &SessionHeader,
    b: &SessionHeader,
) -> SessionQueryResult<()> {
    if a.id != b.id
        || a.created_at != b.created_at
        || a.cwd != b.cwd
        || a.parent_session != b.parent_session
        || a.is_seeded != b.is_seeded
        || a.delegation_depth.unwrap_or(0) != b.delegation_depth.unwrap_or(0)
    {
        return Err(SessionQueryError::new(
            format!("session source headers conflict for session \"{}\"", a.id),
            SessionQueryErrorCode::SourceConflict,
        ));
    }
    Ok(())
}
