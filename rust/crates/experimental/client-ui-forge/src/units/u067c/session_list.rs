//! Forge facts shown by a row in the Session list.

use std::collections::HashMap;

use crate::units::u044::types::{
    ChangeRequestState, ChecksRollup, ForgeChangeRequestListState, ForgeSessionWorktree,
    Mergeability, ReviewDecision,
};
use crate::units::u048a::status::ChangeRequestTone;

/// One visible change request of a Session with its last polled state, when known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionListChangeRequest {
    pub url: String,
    pub state: Option<ForgeChangeRequestListState>,
    pub tone: ChangeRequestTone,
}

/// What a Session row and its hover card show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionForgeFacts {
    pub worktree: Option<ForgeSessionWorktree>,
    pub change_requests: Vec<SessionListChangeRequest>,
}

/// Binding projection values consumed by the TypeScript row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForgeSessionBinding {
    pub url: String,
    pub dismissed: bool,
}

/// Values of one listed Session projection relevant to this package.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionProjectionForgeValues {
    pub forge_worktree: Option<ForgeSessionWorktree>,
    pub forge_change_requests: Vec<ForgeSessionBinding>,
}

fn urgency(tone: ChangeRequestTone) -> u8 {
    match tone {
        ChangeRequestTone::Blocked => 0,
        ChangeRequestTone::Open => 1,
        ChangeRequestTone::Draft => 2,
        ChangeRequestTone::Unknown => 3,
        ChangeRequestTone::Merged => 4,
        ChangeRequestTone::Closed => 5,
    }
}

/// `toneOf` for the poll-list state shape (the same six fact fields as a full snapshot).
pub fn tone_of_list_state(state: Option<&ForgeChangeRequestListState>) -> ChangeRequestTone {
    let Some(state) = state else {
        return ChangeRequestTone::Unknown;
    };
    match state.state {
        ChangeRequestState::Merged => return ChangeRequestTone::Merged,
        ChangeRequestState::Closed => return ChangeRequestTone::Closed,
        ChangeRequestState::Open => {}
    }
    if state.draft {
        return ChangeRequestTone::Draft;
    }
    if state.checks_rollup == ChecksRollup::Failure
        || state.review_decision == ReviewDecision::ChangesRequested
        || state.mergeability == Mergeability::Conflicting
    {
        return ChangeRequestTone::Blocked;
    }
    ChangeRequestTone::Open
}

/// Derive a Session's facts. Stable sorting preserves binding order among equally urgent rows.
pub fn session_forge_facts(
    values: Option<&SessionProjectionForgeValues>,
    states: &HashMap<String, ForgeChangeRequestListState>,
) -> SessionForgeFacts {
    let worktree = values.and_then(|values| values.forge_worktree.clone());
    let mut change_requests: Vec<_> = values
        .map(|values| values.forge_change_requests.as_slice())
        .unwrap_or(&[])
        .iter()
        .filter(|binding| !binding.dismissed)
        .map(|binding| {
            let state = states.get(&binding.url).cloned();
            SessionListChangeRequest {
                url: binding.url.clone(),
                tone: tone_of_list_state(state.as_ref()),
                state,
            }
        })
        .collect();
    change_requests.sort_by_key(|entry| urgency(entry.tone));
    SessionForgeFacts {
        worktree,
        change_requests,
    }
}
