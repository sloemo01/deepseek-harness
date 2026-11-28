//! Centered review-submission decision and validation state.

use crate::units::u044::types::{ForgePendingReview, ForgeReviewEvent};
use crate::units::u048a::review::ReviewSource;
use crate::units::u048a::review_queue::ReviewQueueState;

#[derive(Clone, Debug, PartialEq)]
pub struct SubmitReviewDecision {
    pub requires_summary: bool,
    pub locked: bool,
    pub refused: bool,
    pub comment_only: bool,
    pub count: usize,
    pub blocked: bool,
    pub stale: bool,
    pub empty: bool,
    pub submit_disabled: bool,
    pub show_reconcile: bool,
}

pub fn allowed_event(events: Option<&[ForgeReviewEvent]>, event: ForgeReviewEvent) -> bool {
    events.is_none_or(|events| events.contains(&event))
}

/// Compute the modal's complete submit/lock validation rule.
pub fn submit_review_decision(
    state: &ReviewQueueState,
    url: &str,
    head_sha: &str,
    pending: Option<&ForgePendingReview>,
    events: Option<&[ForgeReviewEvent]>,
    busy: bool,
    confirming_discard: bool,
) -> SubmitReviewDecision {
    let requires_summary = state.event == ForgeReviewEvent::RequestChanges;
    let locked = busy || state.uncertain.is_some();
    let refused = !allowed_event(events, state.event);
    let comment_only =
        events.is_some_and(|events| events.len() == 1 && events[0] == ForgeReviewEvent::Comment);
    let count = pending.map_or(state.comments.len(), |pending| pending.comments as usize);
    let blocked = pending.is_some() && !state.comments.is_empty();
    let stale = pending.is_none()
        && state.comments.iter().any(|item| match &item.source {
            ReviewSource::Change {
                url: item_url,
                head_sha: item_head,
                ..
            } => item_url != url || item_head != head_sha,
            ReviewSource::Local { .. } => true,
        });
    let empty = (pending.is_none()
        && state
            .comments
            .iter()
            .any(|item| item.comment.body.trim().is_empty()))
        || (requires_summary && state.body.trim().is_empty())
        || (state.event == ForgeReviewEvent::Comment && state.body.trim().is_empty() && count == 0);
    let submit_disabled = locked
        || confirming_discard
        || blocked
        || stale
        || empty
        || refused
        || state.error.is_some();
    SubmitReviewDecision {
        requires_summary,
        locked,
        refused,
        comment_only,
        count,
        blocked,
        stale,
        empty,
        submit_disabled,
        show_reconcile: state.uncertain.is_some() && !busy,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::DiffSide;
    use crate::units::u048a::review::{ReviewComment, ReviewSelection};

    fn selection(url: &str, head: &str, body: &str) -> ReviewSelection {
        ReviewSelection {
            source: ReviewSource::Change {
                url: url.into(),
                head_sha: head.into(),
                commits: None,
            },
            comment: ReviewComment {
                path: "a.rs".into(),
                side: DiffSide::R,
                start_line: 1,
                end_line: 1,
                hunk: String::new(),
                body: body.into(),
            },
        }
    }

    #[test]
    fn empty_comment_submission_and_stale_lines_disable_submit() {
        let state = ReviewQueueState::default();
        let decision = submit_review_decision(&state, "u", "h", None, None, false, false);
        assert!(decision.empty);
        assert!(decision.submit_disabled);

        let mut state = ReviewQueueState {
            comments: vec![selection("u", "old", "line")],
            body: "overall".into(),
            ..ReviewQueueState::default()
        };
        let stale = submit_review_decision(&state, "u", "new", None, None, false, false);
        assert!(stale.stale);
        assert!(stale.submit_disabled);

        state.comments[0].comment.body = "line".into();
        let matching = submit_review_decision(&state, "u", "old", None, None, false, false);
        assert!(!matching.stale);
        assert!(!matching.submit_disabled);
    }

    #[test]
    fn request_changes_requires_summary_and_remote_pending_blocks_mixed_submission() {
        let state = ReviewQueueState {
            event: ForgeReviewEvent::RequestChanges,
            ..ReviewQueueState::default()
        };
        let decision = submit_review_decision(&state, "u", "h", None, None, false, false);
        assert!(decision.requires_summary);
        assert!(decision.empty);

        let pending = ForgePendingReview {
            id: "review-1".into(),
            comments: 2,
        };
        let state = ReviewQueueState {
            comments: vec![selection("u", "h", "line")],
            ..ReviewQueueState::default()
        };
        let decision = submit_review_decision(&state, "u", "h", Some(&pending), None, false, false);
        assert!(decision.blocked);
        assert_eq!(decision.count, 2);
        assert!(decision.submit_disabled);
    }
}
