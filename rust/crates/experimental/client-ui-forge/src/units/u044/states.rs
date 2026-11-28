//! Session-list change-request state derivation and durable keying.

use sha2::{Digest, Sha256};

use super::types::{ChangeRequestBrief, ForgeChangeRequestListState};

/// Path-safe storage key of a change request URL: lowercase hex SHA-256.
pub fn stored_key(url: &str) -> String {
    let digest = Sha256::digest(url.as_bytes());
    hex::encode(digest)
}

/// Convert one provider brief into the compact row state persisted for session lists.
pub fn list_state_of(brief: &ChangeRequestBrief, url: &str) -> ForgeChangeRequestListState {
    ForgeChangeRequestListState {
        url: url.to_string(),
        number: brief.r#ref.number,
        title: brief.title.clone(),
        state: brief.state,
        draft: brief.draft,
        checks_rollup: brief.checks_rollup,
        review_decision: brief.review_decision,
        mergeability: brief.mergeability,
    }
}

/// Equality of the fields users see, exactly as the TypeScript updater checks.
pub fn same_state(
    left: Option<&ForgeChangeRequestListState>,
    right: &ForgeChangeRequestListState,
) -> bool {
    left.is_some_and(|left| {
        left.title == right.title
            && left.state == right.state
            && left.draft == right.draft
            && left.checks_rollup == right.checks_rollup
            && left.review_decision == right.review_decision
            && left.mergeability == right.mergeability
            && left.number == right.number
    })
}

/// Coalesce updates by URL; newer states replace undelivered older states.
#[derive(Default)]
pub struct StateCoalescer {
    pending: Vec<ForgeChangeRequestListState>,
}

impl StateCoalescer {
    pub fn push(&mut self, state: ForgeChangeRequestListState) {
        self.pending.retain(|old| old.url != state.url);
        self.pending.push(state);
    }
    pub fn take(&mut self) -> Vec<ForgeChangeRequestListState> {
        std::mem::take(&mut self.pending)
    }
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn key_is_sha256() {
        assert_eq!(
            stored_key("abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
    #[test]
    fn coalesces_by_url() {
        fn state(title: &str) -> ForgeChangeRequestListState {
            ForgeChangeRequestListState {
                url: "a".into(),
                title: title.into(),
                state: crate::units::u044::types::ChangeRequestState::Open,
                draft: false,
                checks_rollup: crate::units::u044::types::ChecksRollup::None,
                review_decision: crate::units::u044::types::ReviewDecision::None,
                mergeability: crate::units::u044::types::Mergeability::Unknown,
                number: 1,
            }
        }
        let mut c = StateCoalescer::default();
        let mut a = state("one");
        c.push(a.clone());
        a.title = "two".into();
        c.push(a.clone());
        let states = c.take();
        assert_eq!(states.len(), 1);
        assert_eq!(states[0].title, "two");
    }
}
