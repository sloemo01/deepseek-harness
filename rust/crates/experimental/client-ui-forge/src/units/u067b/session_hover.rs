//! Forge section of a Session row's hover card.

use crate::units::u044::branch_name::branch_label;
use crate::units::u044::types::{ChecksRollup, ForgeSessionWorktree};
use crate::units::u048a::status::ChangeRequestTone;
use crate::units::u067b::session_row::row_checks;
use crate::units::u067c::session_list::SessionForgeFacts;

/// Change requests the hover card lists before naming how many more there are.
pub const HOVER_CHANGE_REQUEST_LIMIT: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionHoverWorktree {
    pub branch: String,
    pub base: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionHoverChange {
    pub url: String,
    pub title: String,
    pub tone: ChangeRequestTone,
    pub tone_key: &'static str,
    pub checks: ChecksRollup,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionHoverModel {
    pub worktree: Option<SessionHoverWorktree>,
    pub changes: Vec<SessionHoverChange>,
    pub omitted: usize,
}

pub fn worktree_hover(worktree: &ForgeSessionWorktree) -> SessionHoverWorktree {
    SessionHoverWorktree {
        branch: worktree.branch.clone(),
        base: worktree.from.as_deref().map_or_else(
            || worktree.base_commit.chars().take(7).collect(),
            |reference| branch_label(reference).to_string(),
        ),
    }
}

/// Derive the hover section. It is empty exactly when both worktree and change requests are absent.
pub fn session_hover_model(facts: &SessionForgeFacts) -> Option<SessionHoverModel> {
    if facts.worktree.is_none() && facts.change_requests.is_empty() {
        return None;
    }
    let shown = facts
        .change_requests
        .iter()
        .take(HOVER_CHANGE_REQUEST_LIMIT)
        .map(|entry| SessionHoverChange {
            url: entry.url.clone(),
            title: entry.state.as_ref().map_or_else(
                || entry.url.clone(),
                |state| format!("#{} {}", state.number, state.title),
            ),
            tone: entry.tone,
            tone_key: entry.tone.label_key(),
            checks: row_checks(entry),
        })
        .collect::<Vec<_>>();
    Some(SessionHoverModel {
        worktree: facts.worktree.as_ref().map(worktree_hover),
        changes: shown,
        omitted: facts
            .change_requests
            .len()
            .saturating_sub(HOVER_CHANGE_REQUEST_LIMIT),
    })
}
