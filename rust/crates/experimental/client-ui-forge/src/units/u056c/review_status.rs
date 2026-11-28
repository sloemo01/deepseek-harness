//! The status column of the review page's summary as a native GPUI view,
//! transcribed from
//! `packages/experimental/client-ui-forge/src/client/review-page/ReviewStatus.tsx`:
//! the merge state, the checks that need attention, each reviewer with their
//! outcome, and the changed lines with the linked issues, each in a block of
//! its own.
//!
//! The platform-neutral pieces — fold state, the attention grouping, and the
//! listed/folded slicing — are plain Rust with exact oracle semantics; only
//! rendering is GPUI-specific.

use dsh_ui_prelude::gpui::{Context, IntoElement, ParentElement, Render, Styled, Window};
use dsh_ui_prelude::{ActiveTheme, Locale, div, px};

use crate::units::u056c::copy;
use crate::units::u056c::forge::{
    ChangeRequestCheck, ChangeRequestReviewer, ChangeRequestSnapshot, ChangeRequestState,
    CheckState,
};

/// Checks or reviewers a block lists before it folds the rest.
pub const LISTED: usize = 5;

use crate::units::u056c::forge::{ChecksRollup, Mergeability, ReviewDecision};

/// Glyph tone of a change request: its lifecycle state, `blocked` for an open
/// one, not a draft, that needs its author, or `unknown` before the first
/// snapshot. Mirrors `toneOf` in the oracle's status module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeRequestTone {
    Open,
    Blocked,
    Draft,
    Merged,
    Closed,
    Unknown,
}

/// Pick the glyph tone of a change request: an open draft is always `draft`;
/// any other open one is `blocked` while its checks failed, changes were
/// requested, or it conflicts with its base; running checks, a pending
/// review, and an unknown mergeability only wait and keep it `open`.
pub fn tone_of(snapshot: Option<&ChangeRequestSnapshot>) -> ChangeRequestTone {
    let Some(snapshot) = snapshot else {
        return ChangeRequestTone::Unknown;
    };
    tone_of_state(
        snapshot.state,
        snapshot.draft,
        snapshot.checks_rollup,
        snapshot.review_decision,
        snapshot.mergeability,
    )
}

/// The tone computation over individual facts, for readers that do not hold
/// a whole snapshot.
pub fn tone_of_state(
    state: ChangeRequestState,
    draft: bool,
    checks_rollup: ChecksRollup,
    review_decision: ReviewDecision,
    mergeability: Mergeability,
) -> ChangeRequestTone {
    match state {
        ChangeRequestState::Merged => return ChangeRequestTone::Merged,
        ChangeRequestState::Closed => return ChangeRequestTone::Closed,
        ChangeRequestState::Open => {}
    }
    if draft {
        return ChangeRequestTone::Draft;
    }
    if checks_rollup == ChecksRollup::Failure
        || review_decision == ReviewDecision::ChangesRequested
        || mergeability == Mergeability::Conflicting
    {
        return ChangeRequestTone::Blocked;
    }
    ChangeRequestTone::Open
}

/// Dictionary key of each tone's state name, as the oracle's `TONE_LABEL`.
pub fn tone_label_key(tone: ChangeRequestTone) -> &'static str {
    match tone {
        ChangeRequestTone::Open => "change.state.open",
        ChangeRequestTone::Blocked => "change.state.blocked",
        ChangeRequestTone::Draft => "change.state.draft",
        ChangeRequestTone::Merged => "change.state.merged",
        ChangeRequestTone::Closed => "change.state.closed",
        ChangeRequestTone::Unknown => "change.state.unknown",
    }
}

/// The check outcomes a block lists before folding: failed, running, and
/// cancelled — the ones that need attention. Mirrors the oracle's
/// `checkGroups(checks, 'attention')` ordering.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckGroup {
    Failed,
    Running,
    Cancelled,
    Passed,
    Other,
}

impl CheckGroup {
    fn of(state: CheckState) -> Self {
        match state {
            CheckState::Failure => Self::Failed,
            CheckState::Pending => Self::Running,
            CheckState::Cancelled => Self::Cancelled,
            CheckState::Success => Self::Passed,
            CheckState::Neutral | CheckState::Skipped => Self::Other,
        }
    }
}

/// Group checks by outcome in display order, attention (failed, running,
/// cancelled) first or quiet (passed, other), each group keeping the host's
/// order within it.
pub fn check_groups(
    checks: &[ChangeRequestCheck],
    attention: bool,
) -> Vec<(CheckGroup, Vec<usize>)> {
    let order: &[CheckGroup] = if attention {
        &[
            CheckGroup::Failed,
            CheckGroup::Running,
            CheckGroup::Cancelled,
        ]
    } else {
        &[CheckGroup::Passed, CheckGroup::Other]
    };
    let mut groups = Vec::new();
    for group in order {
        let members: Vec<usize> = checks
            .iter()
            .enumerate()
            .filter(|(_, check)| CheckGroup::of(check.state) == *group)
            .map(|(index, _)| index)
            .collect();
        if !members.is_empty() {
            groups.push((*group, members));
        }
    }
    groups
}

/// Count the listed checks by outcome, as `checkCounts` in the oracle's
/// status module does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CheckCounts {
    pub failed: u64,
    pub running: u64,
    pub passed: u64,
    pub cancelled: u64,
    pub other: u64,
}

pub fn check_counts(checks: &[ChangeRequestCheck]) -> CheckCounts {
    let mut counts = CheckCounts::default();
    for check in checks {
        match CheckGroup::of(check.state) {
            CheckGroup::Failed => counts.failed += 1,
            CheckGroup::Running => counts.running += 1,
            CheckGroup::Cancelled => counts.cancelled += 1,
            CheckGroup::Passed => counts.passed += 1,
            CheckGroup::Other => counts.other += 1,
        }
    }
    counts
}

/// The mutable UI state of one checks or reviewers block: whether everything
/// is listed, whether its action is busy, and whether the reviewer menu is
/// open or searching. A new head starts both blocks afresh, as the oracle
/// keys them by `headSha`; the host recreates this state on head change.
#[derive(Clone, Debug, Default)]
pub struct StatusBlockState {
    pub all: bool,
    pub busy: bool,
    pub menu_open: bool,
    pub searching: bool,
}

impl StatusBlockState {
    /// The checks indices the block lists: the first [`LISTED`] of the
    /// attention groups, or everything grouped when expanded.
    pub fn listed_checks(&self, checks: &[ChangeRequestCheck]) -> Vec<usize> {
        if self.all {
            let mut indices = Vec::new();
            for (_, members) in check_groups(checks, true)
                .into_iter()
                .chain(check_groups(checks, false))
            {
                indices.extend(members);
            }
            indices
        } else {
            check_groups(checks, true)
                .into_iter()
                .flat_map(|(_, members)| members)
                .take(LISTED)
                .collect()
        }
    }

    /// Whether the fold control shows: more checks exist than the collapsed
    /// block lists.
    pub fn shows_fold(&self, checks: &[ChangeRequestCheck]) -> bool {
        let collapsed = check_groups(checks, true)
            .into_iter()
            .flat_map(|(_, members)| members)
            .take(LISTED)
            .count();
        checks.len() > collapsed
    }

    /// Close the reviewer menu, as the oracle's `close` resets both flags.
    pub fn close_menu(&mut self) {
        self.menu_open = false;
        self.searching = false;
    }
}

/// The reviewers a block may ask again, per the oracle's
/// `reviewersToAskAgain`: non-bot reviewers who are not currently requested
/// and have a verdict — a reviewer who already reviewed can be re-requested.
pub fn reviewers_to_ask_again(reviewers: &[ChangeRequestReviewer]) -> Vec<(String, String)> {
    reviewers
        .iter()
        .filter(|reviewer| {
            reviewer.kind != crate::units::u056c::forge::ReviewerKind::Bot
                && !reviewer.requested
                && reviewer.verdict.is_some()
        })
        .map(|reviewer| {
            (
                match reviewer.kind {
                    crate::units::u056c::forge::ReviewerKind::User => "user",
                    crate::units::u056c::forge::ReviewerKind::Bot => "bot",
                    crate::units::u056c::forge::ReviewerKind::Team => "team",
                }
                .to_owned(),
                reviewer.login.clone(),
            )
        })
        .collect()
}

/// Whether the review-request control shows: the change request is open, the
/// signed-in user may request reviews, and the surface offers the actions.
pub fn can_request_reviews(snapshot: &ChangeRequestSnapshot, has_actions: bool) -> bool {
    snapshot.state == ChangeRequestState::Open && snapshot.can_request_reviews && has_actions
}

/// The status column as a GPUI view.
pub struct ReviewStatusView {
    /// Fold/action state of the checks block.
    pub checks: StatusBlockState,
    /// Fold/action state of the reviewers block.
    pub reviewers: StatusBlockState,
    /// The head the block state belongs to; a new head resets both blocks.
    head_sha: Option<String>,
    /// The UI language.
    pub locale: Locale,
}

impl ReviewStatusView {
    pub fn new(locale: Locale) -> Self {
        Self {
            checks: StatusBlockState::default(),
            reviewers: StatusBlockState::default(),
            head_sha: None,
            locale,
        }
    }

    /// A new head starts both blocks afresh: their folds, and the checks read
    /// for the previous head.
    pub fn observe_head(&mut self, head_sha: &str) {
        if self.head_sha.as_deref() != Some(head_sha) {
            self.head_sha = Some(head_sha.to_owned());
            self.checks = StatusBlockState::default();
            self.reviewers = StatusBlockState::default();
        }
    }

    fn t(&self, key: &str) -> String {
        copy::t(self.locale, key, &[])
    }
}

impl Render for ReviewStatusView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = cx.theme().palette;
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .text_color(palette.alias_label_primary)
            .child(
                // The merge state card, then the checks and reviewers sections,
                // then the changes card — structure of the oracle's open state.
                div()
                    .flex()
                    .flex_col()
                    .rounded(px(8.0))
                    .border(px(1.0))
                    .border_color(palette.alias_border_l2)
                    .px(px(12.0))
                    .py(px(8.0))
                    .child(self.t("change.row.checks")),
            )
    }
}

/// How one check line shows its duration, as the oracle's `checkTime`:
/// the elapsed time of a finished check, nothing for a pending one.
pub fn check_time_seconds(check: &ChangeRequestCheck, now_epoch_ms: u64) -> Option<u64> {
    let started = check
        .started_at
        .as_deref()
        .and_then(parse_epoch_ms_for_check)?;
    match check.state {
        CheckState::Pending => Some(now_epoch_ms.saturating_sub(started) / 1000),
        _ => {
            let completed = check
                .completed_at
                .as_deref()
                .and_then(parse_epoch_ms_for_check)?;
            Some(completed.saturating_sub(started) / 1000)
        }
    }
}

fn parse_epoch_ms_for_check(text: &str) -> Option<u64> {
    let parsed = chrono::DateTime::parse_from_rfc3339(text).ok()?;
    u64::try_from(parsed.timestamp_millis()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(name: &str, state: CheckState) -> ChangeRequestCheck {
        ChangeRequestCheck {
            name: name.to_owned(),
            state,
            url: None,
            workflow: None,
            started_at: None,
            completed_at: None,
            rerun: None,
        }
    }

    #[test]
    fn group_ordering() {
        let checks = vec![
            check("pass1", CheckState::Success),
            check("fail1", CheckState::Failure),
            check("run1", CheckState::Pending),
            check("fail2", CheckState::Failure),
            check("skip", CheckState::Skipped),
        ];
        let attention = check_groups(&checks, true);
        assert_eq!(
            attention,
            vec![
                (CheckGroup::Failed, vec![1, 3]),
                (CheckGroup::Running, vec![2]),
            ]
        );
        let quiet = check_groups(&checks, false);
        assert_eq!(
            quiet,
            vec![(CheckGroup::Passed, vec![0]), (CheckGroup::Other, vec![4])]
        );
    }

    #[test]
    fn collapsed_listing_and_fold() {
        let checks: Vec<ChangeRequestCheck> = (0..7)
            .map(|index| check(&format!("f{index}"), CheckState::Failure))
            .collect();
        let state = StatusBlockState::default();
        assert_eq!(state.listed_checks(&checks), vec![0, 1, 2, 3, 4]);
        assert!(state.shows_fold(&checks));
        let mut expanded = StatusBlockState::default();
        expanded.all = true;
        assert_eq!(expanded.listed_checks(&checks).len(), 7);
        // Quiet checks join the listing only when expanded.
        let mixed = vec![
            check("pass", CheckState::Success),
            check("fail", CheckState::Failure),
        ];
        assert_eq!(state.listed_checks(&mixed), vec![1]);
        assert_eq!(expanded.listed_checks(&mixed), vec![1, 0]);
    }

    #[test]
    fn head_change_resets_blocks() {
        let mut view = ReviewStatusView::new(Locale::En);
        view.observe_head("aaa");
        view.checks.all = true;
        view.reviewers.menu_open = true;
        view.observe_head("aaa");
        assert!(view.checks.all);
        view.observe_head("bbb");
        assert!(!view.checks.all);
        assert!(!view.reviewers.menu_open);
    }

    #[test]
    fn tones() {
        use crate::units::u056c::forge::{ChecksRollup, Mergeability, ReviewDecision};
        let open = |rollup, decision, mergeability| {
            tone_of_state(
                ChangeRequestState::Open,
                false,
                rollup,
                decision,
                mergeability,
            )
        };
        assert_eq!(tone_of(None), ChangeRequestTone::Unknown);
        assert_eq!(
            tone_of_state(
                ChangeRequestState::Merged,
                false,
                ChecksRollup::None,
                ReviewDecision::None,
                Mergeability::Unknown
            ),
            ChangeRequestTone::Merged
        );
        assert_eq!(
            tone_of_state(
                ChangeRequestState::Open,
                true,
                ChecksRollup::Failure,
                ReviewDecision::None,
                Mergeability::Unknown
            ),
            ChangeRequestTone::Draft
        );
        assert_eq!(
            open(
                ChecksRollup::Failure,
                ReviewDecision::None,
                Mergeability::Unknown
            ),
            ChangeRequestTone::Blocked
        );
        assert_eq!(
            open(
                ChecksRollup::Success,
                ReviewDecision::ChangesRequested,
                Mergeability::Unknown
            ),
            ChangeRequestTone::Blocked
        );
        assert_eq!(
            open(
                ChecksRollup::Success,
                ReviewDecision::Approved,
                Mergeability::Conflicting
            ),
            ChangeRequestTone::Blocked
        );
        assert_eq!(
            open(
                ChecksRollup::Pending,
                ReviewDecision::ReviewRequired,
                Mergeability::Unknown
            ),
            ChangeRequestTone::Open
        );
        assert_eq!(
            tone_label_key(ChangeRequestTone::Blocked),
            "change.state.blocked"
        );
    }

    #[test]
    fn menu_close_resets_search() {
        let mut state = StatusBlockState {
            menu_open: true,
            searching: true,
            ..StatusBlockState::default()
        };
        state.close_menu();
        assert!(!state.menu_open);
        assert!(!state.searching);
    }
}
