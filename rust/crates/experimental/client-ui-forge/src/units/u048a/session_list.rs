//! Forge facts shown by a row in the session list.

use std::collections::HashMap;

use super::status::{ChangeRequestTone, tone_of};
use crate::units::u044::types::{ForgeChangeRequestListState, ForgeSessionWorktree};

pub struct SessionListChangeRequest {
    pub url: String,
    pub state: Option<ForgeChangeRequestListState>,
    pub tone: ChangeRequestTone,
}
pub struct SessionForgeFacts {
    pub worktree: Option<ForgeSessionWorktree>,
    pub change_requests: Vec<SessionListChangeRequest>,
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

/// Sort visible bindings most urgently first; stable sort preserves binding order among equals.
pub fn session_forge_facts(
    worktree: Option<ForgeSessionWorktree>,
    bindings: &[(
        String,
        bool,
        Option<crate::units::u044::types::ChangeRequestSnapshot>,
    )],
    states: &HashMap<String, ForgeChangeRequestListState>,
) -> SessionForgeFacts {
    let mut change_requests: Vec<_> = bindings
        .iter()
        .filter(|(_, dismissed, _)| !dismissed)
        .map(|(url, _, snapshot)| {
            let state = states.get(url).cloned();
            SessionListChangeRequest {
                url: url.clone(),
                state,
                tone: tone_of(snapshot.as_ref()),
            }
        })
        .collect();
    change_requests.sort_by_key(|entry| urgency(entry.tone));
    SessionForgeFacts {
        worktree,
        change_requests,
    }
}
