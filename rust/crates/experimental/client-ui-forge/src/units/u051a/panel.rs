//! Pure Session-panel derivation and narrow host facades.
//!
//! The concrete Cordis services (`forge`, `forgeSession`, `workingDirectory`,
//! filesystem, sandbox policy, projection stores, and worktree creation
//! service) are cross-lane dependencies. They are represented here only by the
//! operations `panel.ts` needs; no other crate is edited or assumed.

use std::collections::HashMap;

use crate::units::u044::types::{
    ChangeRequestRef, ChangeRequestSnapshot, ForgeMissingWorktree, ForgePanelState,
    ForgePanelWorktree, ForgeRepository, ForgeWorktreeBlocker, ForgeWorktreeCreation,
    ForgeWorktreeFailure, ForgeWorktreeRestoration, ForgeWorktreeState, ForgeWorktreeWaiting,
};

pub use crate::units::u044::panel::{
    blocker_of, discovery_key, host_of, local_measurement, missing_worktree, recognize, upstream_of,
};

/// What the panel of a Session leaves when its last follower left.
#[derive(Clone, Debug, PartialEq)]
pub struct KeptPanel {
    pub state: ForgePanelState,
    pub snapshots: HashMap<String, ChangeRequestSnapshot>,
    pub blocker: Option<ForgeWorktreeBlocker>,
    pub missing: Option<ForgeMissingWorktree>,
    /// Remote URL and branch of the upstream the last branch lookup covered,
    /// joined by `\n` exactly as `panel.ts` keys it.
    pub discovered: Option<String>,
}

/// Structural equality of the worktree projection. Rust's typed equality is
/// the direct equivalent of the source's deep-strict comparison.
pub fn same_worktree(left: &ForgePanelWorktree, right: &ForgePanelWorktree) -> bool {
    left == right
}

/// Reads the live worktree facts a panel projection publishes.
pub trait WorktreeCreationsFacade {
    fn creation_of(&self) -> Option<ForgeWorktreeCreation>;
    fn restoration_of(&self) -> Option<ForgeWorktreeRestoration>;
    fn failure_of(&self) -> Option<ForgeWorktreeFailure>;
    fn waiting_of(&self) -> Option<ForgeWorktreeWaiting>;
}

/// Assemble the `forgeWorktree` section in exactly the field order and with
/// exactly the editability rule of `panel.ts`.
pub fn panel_worktree(
    state: &ForgeWorktreeState,
    worktrees_available: bool,
    blocker: Option<ForgeWorktreeBlocker>,
    missing: Option<ForgeMissingWorktree>,
    name_prefix: &str,
    creations: &impl WorktreeCreationsFacade,
) -> ForgePanelWorktree {
    ForgePanelWorktree {
        editable: worktrees_available && !state.locked && state.created.is_none(),
        blocker,
        name_prefix: name_prefix.to_string(),
        request: state.request.clone(),
        created: state.created.clone(),
        creation: creations.creation_of(),
        failure: creations.failure_of(),
        missing,
        restoration: creations.restoration_of(),
        waiting: creations.waiting_of(),
    }
}

/// Whether a change-request entry refresh is needed on revisit.
pub fn refresh_due(fetched_at_ms: Option<u64>, now_ms: u64, max_age_ms: u64) -> bool {
    fetched_at_ms.map_or(true, |at| now_ms.saturating_sub(at) >= max_age_ms)
}

/// Host identity used to decide whether readiness/authentication answers still apply.
pub fn same_host(left: &ForgeRepository, right: &ForgeRepository) -> bool {
    host_of(left) == host_of(right)
}

/// Key used to suppress duplicate branch discovery until refresh/revisit.
pub fn upstream_discovery_key(remote: &str, branch: &str) -> String {
    discovery_key(remote, branch)
}

/// Extract the review revision used by panel entries; absent references have zero.
pub fn review_revision_of(
    reference: Option<&ChangeRequestRef>,
    revision: impl Fn(&ChangeRequestRef) -> u64,
) -> u64 {
    reference.map_or(0, revision)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoCreations;
    impl WorktreeCreationsFacade for NoCreations {
        fn creation_of(&self) -> Option<ForgeWorktreeCreation> {
            None
        }
        fn restoration_of(&self) -> Option<ForgeWorktreeRestoration> {
            None
        }
        fn failure_of(&self) -> Option<ForgeWorktreeFailure> {
            None
        }
        fn waiting_of(&self) -> Option<ForgeWorktreeWaiting> {
            None
        }
    }

    #[test]
    fn worktree_editability_requires_unlocked_service_and_no_created_tree() {
        let state = ForgeWorktreeState::initial(None);
        let panel = panel_worktree(&state, true, None, None, "dsh/", &NoCreations);
        assert!(panel.editable);
        let locked = ForgeWorktreeState {
            locked: true,
            ..state.clone()
        };
        assert!(!panel_worktree(&locked, true, None, None, "dsh/", &NoCreations).editable);
        assert!(!panel_worktree(&state, false, None, None, "dsh/", &NoCreations).editable);
    }

    #[test]
    fn refresh_age_uses_missing_as_due() {
        assert!(refresh_due(None, 10, 5));
        assert!(refresh_due(Some(4), 10, 5));
        assert!(!refresh_due(Some(6), 10, 5));
    }
}
