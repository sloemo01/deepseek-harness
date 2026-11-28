//! Admission gate for archived Sessions and their subagent descendants.

use crate::units::u003::wire::{SessionId, SessionOrigin, SessionWireHeader};
use std::collections::HashSet;

/// Plugin metadata for the Host composition seam.
///
/// The actual Cordis waterfall registration belongs to the host integration
/// crate. When a registered pre-step observer evaluates to `Reject`, the agent
/// loop ends the proposed step as blocked without issuing a model request.
pub struct ArchivedSessionGate;

impl ArchivedSessionGate {
    pub const NAME: &'static str = "archived-session-gate";
    pub const INJECT: [&'static str; 3] = ["agents", "sessions", "workspaceRegistry"];
}

/// Decision the pre-step waterfall adapter publishes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveAdmission {
    Reject,
    Continue,
}

/// Whether the Agent's Session, or a Session above it in its subagent lineage,
/// is archived. This header-only check follows durable parent links through
/// subagent-origin Sessions only: a fork of an archived Session is independent.
/// A missing parent is treated as archived exactly when the workspace archive
/// set names that parent.
pub fn under_archived_session<F>(
    first_header: &SessionWireHeader,
    archived_session_ids: &HashSet<SessionId>,
    mut header_for: F,
) -> bool
where
    F: FnMut(&SessionId) -> Option<SessionWireHeader>,
{
    let mut header = first_header.clone();
    let mut visited = HashSet::new();
    while !visited.contains(&header.id) {
        if archived_session_ids.contains(&header.id) {
            return true;
        }
        visited.insert(header.id.clone());
        if header.origin != Some(SessionOrigin::Subagent) || header.parent_session.is_none() {
            return false;
        }
        let parent_id = header.parent_session.clone().expect("checked above");
        match header_for(&parent_id) {
            Some(parent) => header = parent,
            None => return archived_session_ids.contains(&parent_id),
        }
    }
    false
}

/// Evaluate the admission decision installed by the gate.
pub fn archive_admission<F>(
    first_header: &SessionWireHeader,
    archived_session_ids: &HashSet<SessionId>,
    header_for: F,
) -> ArchiveAdmission
where
    F: FnMut(&SessionId) -> Option<SessionWireHeader>,
{
    if under_archived_session(first_header, archived_session_ids, header_for) {
        ArchiveAdmission::Reject
    } else {
        ArchiveAdmission::Continue
    }
}

#[cfg(test)]
mod tests {
    use super::under_archived_session;
    use crate::units::u003::wire::{SessionId, SessionOrigin, SessionWireHeader};
    use std::collections::HashSet;

    fn header(id: &str, origin: Option<SessionOrigin>, parent: Option<&str>) -> SessionWireHeader {
        SessionWireHeader {
            version: 1,
            id: SessionId::from(id),
            created_at: 0,
            cwd: None,
            parent_session: parent.map(SessionId::from),
            is_seeded: false,
            origin,
            delegation_depth: None,
            agent_preset: None,
        }
    }

    #[test]
    fn walks_only_subagent_parentage_and_detects_missing_archived_parent() {
        let child = header("child", Some(SessionOrigin::Subagent), Some("parent"));
        let parent = header("parent", Some(SessionOrigin::Subagent), Some("missing"));
        let archived = HashSet::from([SessionId::from("missing")]);
        assert!(under_archived_session(&child, &archived, |id| {
            (id.as_str() == "parent").then(|| parent.clone())
        }));
    }

    #[test]
    fn fork_parentage_does_not_inherit_archive() {
        let child = header("child", None, Some("archived"));
        let archived = HashSet::from([SessionId::from("archived")]);
        assert!(!under_archived_session(&child, &archived, |_| None));
    }
}
