//! Original-Session link availability, ported from `session-link.ts`.

/// Arrival lifecycle of the Host session list projection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionListPhase {
    Pending,
    Ready,
}

/// The small public projection this link reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionListProjection {
    /// Host list order; membership in this list is authoritative.
    pub ids: Vec<String>,
    pub phase: SessionListPhase,
}

/// Workspace-list read state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceReadState {
    Idle,
    Loading,
    Error,
}

/// Monotone Workspace-list lifecycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceListPhase {
    Pending,
    Ready,
}

/// The small Workspace/archive projection this link reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceProjection {
    pub archived_session_ids: Vec<String>,
    pub state: WorkspaceReadState,
    pub phase: WorkspaceListPhase,
}

/// Navigation state shown beside the retained task's original Session id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SessionLinkState {
    Available,
    Loading,
    Archived,
    Unavailable,
}

/// Check Host-list membership and archive state without activating or restoring anything.
///
/// `sessions.ids` is deliberately the membership authority. A locally retained
/// fallback row does not make a Session the Host list dropped navigable.
pub fn session_link_state(
    id: &str,
    sessions: &SessionListProjection,
    workspaces: &WorkspaceProjection,
) -> SessionLinkState {
    if workspaces.state == WorkspaceReadState::Error {
        return SessionLinkState::Unavailable;
    }
    if sessions.phase == SessionListPhase::Pending
        || workspaces.phase == WorkspaceListPhase::Pending
    {
        return SessionLinkState::Loading;
    }
    if workspaces
        .archived_session_ids
        .iter()
        .any(|entry| entry == id)
    {
        return SessionLinkState::Archived;
    }
    if !sessions.ids.iter().any(|entry| entry == id) {
        return SessionLinkState::Unavailable;
    }
    SessionLinkState::Available
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sessions(phase: SessionListPhase, ids: &[&str]) -> SessionListProjection {
        SessionListProjection {
            ids: ids.iter().map(|id| (*id).to_owned()).collect(),
            phase,
        }
    }

    fn workspaces(
        state: WorkspaceReadState,
        phase: WorkspaceListPhase,
        archived: &[&str],
    ) -> WorkspaceProjection {
        WorkspaceProjection {
            archived_session_ids: archived.iter().map(|id| (*id).to_owned()).collect(),
            state,
            phase,
        }
    }

    #[test]
    fn preserves_the_oracles_decision_order() {
        let ready = sessions(SessionListPhase::Ready, &["s"]);
        assert_eq!(
            session_link_state(
                "s",
                &ready,
                &workspaces(
                    WorkspaceReadState::Error,
                    WorkspaceListPhase::Pending,
                    &["s"]
                ),
            ),
            SessionLinkState::Unavailable,
        );
        assert_eq!(
            session_link_state(
                "s",
                &sessions(SessionListPhase::Pending, &["s"]),
                &workspaces(WorkspaceReadState::Idle, WorkspaceListPhase::Ready, &[]),
            ),
            SessionLinkState::Loading,
        );
        assert_eq!(
            session_link_state(
                "s",
                &sessions(SessionListPhase::Ready, &["s"]),
                &workspaces(
                    WorkspaceReadState::Loading,
                    WorkspaceListPhase::Pending,
                    &[]
                ),
            ),
            SessionLinkState::Loading,
        );
        assert_eq!(
            session_link_state(
                "s",
                &ready,
                &workspaces(WorkspaceReadState::Idle, WorkspaceListPhase::Ready, &["s"]),
            ),
            SessionLinkState::Archived,
        );
        assert_eq!(
            session_link_state(
                "missing",
                &ready,
                &workspaces(WorkspaceReadState::Idle, WorkspaceListPhase::Ready, &[]),
            ),
            SessionLinkState::Unavailable,
        );
        assert_eq!(
            session_link_state(
                "s",
                &ready,
                &workspaces(WorkspaceReadState::Idle, WorkspaceListPhase::Ready, &[]),
            ),
            SessionLinkState::Available,
        );
    }
}
