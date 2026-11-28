//! Archive-admission ancestry and activity-description helpers.

use std::collections::HashSet;

use dsh_core::ids::{SessionId, SessionSeq};
use dsh_core::session_header::{SessionHeader, SessionOrigin};
use dsh_prelude::serde::{Deserialize, Serialize};

use crate::units::u021a::projection_types::SubagentIdentityProjection;

/// One Workspace session-activity item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SessionActivityItem {
    pub id: SessionId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Header-only ancestry for Agents without a published Activation. Include an
/// offline direct creator; ordinary forks stop the chain and cycles terminate.
/// `header_of` is the live-agent registry lookup hook for parents after the first link.
pub fn header_ancestors<Lookup>(
    agent_header: &SessionHeader,
    mut header_of: Lookup,
) -> Vec<SessionId>
where
    Lookup: FnMut(&SessionId) -> Option<SessionHeader>,
{
    let mut ancestors = Vec::new();
    let mut visited = HashSet::from([agent_header.id.clone()]);
    let mut header = agent_header.clone();
    while header.origin == Some(SessionOrigin::Subagent)
        && let Some(parent_id) = header.parent_session.clone()
        && !visited.contains(&parent_id)
    {
        ancestors.push(parent_id.clone());
        visited.insert(parent_id.clone());
        let Some(parent) = header_of(&parent_id) else {
            break;
        };
        header = parent;
    }
    ancestors
}

/// Report the child's projected label only when its descriptor belongs to its own log.
pub fn describe_child(
    child_id: &SessionId,
    identity: Option<&SubagentIdentityProjection>,
    is_own_seq: impl Fn(SessionSeq) -> bool,
) -> SessionActivityItem {
    let label = identity.and_then(|identity| {
        if is_own_seq(identity.seq()) {
            identity.label().map(ToOwned::to_owned)
        } else {
            None
        }
    });
    SessionActivityItem {
        id: child_id.clone(),
        label,
    }
}

/// Admission decision used by `agent/pre-step`: archived ancestors reject later steps.
pub fn archived_ancestor_rejects(ancestors: &[SessionId], archived: &[SessionId]) -> bool {
    ancestors.iter().any(|id| archived.contains(id))
}
