//! Cross-surface schedule links, ported from `session-link.ts`: a created
//! task card and the catalog agree on which session one reminder belongs to,
//! and the catalog's involved sessions link back to their conversations.

use super::model::{ScheduleCatalogEntry, ScheduleTarget};

/// Session ids one catalog entry involves: its owning session plus every
/// session a delivery ran in.
pub fn involved_sessions(entry: &ScheduleCatalogEntry) -> Vec<&str> {
    entry
        .involved_session_ids
        .iter()
        .map(|id| id.as_str())
        .collect()
}

/// Whether one session may read this entry in its own catalog view.
pub fn involves_session(entry: &ScheduleCatalogEntry, session_id: &str) -> bool {
    entry.involved_session_ids.iter().any(|id| id == session_id)
}

/// The session a task-created card navigates to: the owning session of a
/// session-scoped target, or `None` for host-wide reminders.
pub fn owning_session(entry: &ScheduleCatalogEntry) -> Option<&str> {
    match &entry.target {
        ScheduleTarget::Session { session_id } => Some(session_id.as_str()),
        ScheduleTarget::NewOnce { .. } | ScheduleTarget::New { .. } => None,
    }
}
