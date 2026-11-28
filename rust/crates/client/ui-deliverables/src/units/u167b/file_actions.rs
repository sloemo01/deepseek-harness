//! Native file-action contribution shared by delivery cards and change
//! review, ported from `client/file-actions.ts`.
//!
//! The oracle declares two list-scope slots whose owner payload is identical:
//! `deliverables.file.actions` under the turn tail and
//! `deliverables.review.file.actions` under the review tab. The slots engine
//! is a cross-lane dependency, so the slot registration itself lives in the
//! composition adapter; the owner contract — the complete data and callback
//! surface a contributed action control reads — is unit-owned here.

use crate::units::u167a::wire::PresentedAction;

pub use crate::units::u167a::host::PresentedOpenOutcome;
pub use crate::units::u167a::review::FileActionOwner;

/// The slot names exactly as declared in the oracle's `SlotMap` augmentation.
pub const FILE_ACTIONS_SLOT: &str = "deliverables.file.actions";
pub const REVIEW_FILE_ACTIONS_SLOT: &str = "deliverables.review.file.actions";

/// One native-action invocation as the owner callback receives it: the
/// selected action plus the registered handler identifier for an explicit
/// application choice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileActionRequest {
    pub action: PresentedAction,
    pub application: Option<String>,
}

impl FileActionRequest {
    pub fn open() -> Self {
        Self {
            action: PresentedAction::Open,
            application: None,
        }
    }

    pub fn reveal() -> Self {
        Self {
            action: PresentedAction::Reveal,
            application: None,
        }
    }
}

/// Build the owner payload both slots share, exactly the object literal the
/// oracle passes to `renderSlot`: the authenticated document-relative action
/// route carrying Session event coordinates, native availability, the
/// in-flight derivation, and the action callback's inputs.
pub fn file_action_owner(action_url: String, available: bool, pending: bool) -> FileActionOwner {
    FileActionOwner {
        action_url,
        available,
        pending,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_payload_carries_the_exact_fields() {
        let owner = file_action_owner(
            "api/present.open?sessionId=s&seq=1&index=0".into(),
            true,
            false,
        );
        assert_eq!(
            owner.action_url,
            "api/present.open?sessionId=s&seq=1&index=0"
        );
        assert!(owner.available);
        assert!(!owner.pending);
    }

    #[test]
    fn default_requests_match_the_oracle_action_default() {
        // `action: PresentedAction = 'open'` in the oracle's open/openChanged.
        assert_eq!(FileActionRequest::open().action, PresentedAction::Open);
        assert_eq!(FileActionRequest::reveal().action, PresentedAction::Reveal);
        assert_eq!(FileActionRequest::open().application, None);
    }
}
