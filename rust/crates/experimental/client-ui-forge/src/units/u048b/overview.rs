//! Platform-neutral logic of the change request overview rows: checks grouped
//! by outcome, review decision with reviewers, merge state, linked issues, the
//! complete-checks read machine, and the reviewer search machine, exactly as
//! `ChangeRequestOverview.tsx` derives them.

use crate::units::u044::types::{
    BranchUpdateMethod, ChangeRequestCheck, ChangeRequestIssue, ChangeRequestReviewer,
    ChangeRequestSnapshot, ChangeRequestState, CheckState, ReviewVerdict, ReviewerKind,
};
use crate::units::u048a::format::format_duration;
use crate::units::u048a::status::{check_counts, check_duration};

use super::card::t;

/// Milliseconds between the last keystroke of a reviewer search and the listing it reads.
pub const SEARCH_DELAY_MS: u64 = 150;

/// Avatars the review row shows before it counts the rest.
pub const AVATARS: usize = 3;

/// The outcome group of one check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckGroup {
    Failed,
    Running,
    Cancelled,
    Passed,
    Other,
}

impl CheckGroup {
    pub fn label_key(self) -> &'static str {
        match self {
            Self::Failed => "checks.group.failed",
            Self::Running => "checks.group.running",
            Self::Cancelled => "checks.group.cancelled",
            Self::Passed => "checks.group.passed",
            Self::Other => "checks.group.other",
        }
    }
}

/// Groups that need attention, listed whenever the menu opens.
pub const ATTENTION: [CheckGroup; 3] = [
    CheckGroup::Failed,
    CheckGroup::Running,
    CheckGroup::Cancelled,
];

/// Groups the menu lists only on request.
pub const QUIET: [CheckGroup; 2] = [CheckGroup::Passed, CheckGroup::Other];

pub fn group_of(check: &ChangeRequestCheck) -> CheckGroup {
    match check.state {
        CheckState::Failure => CheckGroup::Failed,
        CheckState::Pending => CheckGroup::Running,
        CheckState::Success => CheckGroup::Passed,
        CheckState::Cancelled => CheckGroup::Cancelled,
        CheckState::Neutral | CheckState::Skipped => CheckGroup::Other,
    }
}

/// Checks of one outcome group, in display order.
pub struct CheckGroupList<'a> {
    pub group: CheckGroup,
    pub checks: Vec<&'a ChangeRequestCheck>,
}

/// Group checks by outcome, leaving out empty groups.
pub fn check_groups<'a>(
    checks: &'a [ChangeRequestCheck],
    attention: bool,
) -> Vec<CheckGroupList<'a>> {
    let order: &[CheckGroup] = if attention { &ATTENTION } else { &QUIET };
    order
        .iter()
        .map(|group| CheckGroupList {
            group: *group,
            checks: checks
                .iter()
                .filter(|check| group_of(check) == *group)
                .collect(),
        })
        .filter(|entry| !entry.checks.is_empty())
        .collect()
}

/// How long a check took, or that it is queued or running; empty for a finished
/// check without times.
pub fn check_time(check: &ChangeRequestCheck, locale: &str) -> String {
    if check.state == CheckState::Pending {
        return t(
            locale,
            if check.started_at.is_none() {
                "change.check.queued"
            } else {
                "change.check.running"
            },
            &[],
        );
    }
    match check_duration(check) {
        Some(elapsed) => format_duration(elapsed, locale),
        None => String::new(),
    }
}

/// The checks outcome in a few words: what needs attention, else that all passed.
pub fn checks_value(snapshot: &ChangeRequestSnapshot, locale: &str) -> String {
    if snapshot.checks_truncated {
        return t(
            locale,
            "change.checks.truncated",
            &[("count", &snapshot.checks.len().to_string())],
        );
    }
    let counts = check_counts(&snapshot.checks);
    let mut parts: Vec<String> = Vec::new();
    if counts.failed > 0 {
        parts.push(t(
            locale,
            "change.checks.failed",
            &[("count", &counts.failed.to_string())],
        ));
    }
    if counts.running > 0 {
        parts.push(t(
            locale,
            "change.checks.running",
            &[("count", &counts.running.to_string())],
        ));
    }
    if counts.cancelled > 0 {
        parts.push(t(
            locale,
            "change.checks.cancelled",
            &[("count", &counts.cancelled.to_string())],
        ));
    }
    if !parts.is_empty() {
        return parts.join(" · ");
    }
    t(
        locale,
        "checks.allPassed",
        &[("count", &(counts.passed + counts.other).to_string())],
    )
}

/// Whether a failed check names a rerun that none of the checks sharing it
/// still waits for, as a rerun of checks in progress cannot start.
pub fn rerunnable(checks: &[ChangeRequestCheck]) -> bool {
    let running: std::collections::HashSet<&str> = checks
        .iter()
        .filter(|check| check.state == CheckState::Pending)
        .filter_map(|check| check.rerun.as_deref())
        .collect();
    checks.iter().any(|check| {
        check.state == CheckState::Failure
            && check
                .rerun
                .as_deref()
                .is_some_and(|rerun| !running.contains(rerun))
    })
}

/// Whether the rerun of failed checks is offered: the change request is open,
/// the signed-in user may rerun, a rerun can start, and the surface offers it.
pub fn rerun_of(displayed: &ChangeRequestSnapshot, surface_offers: bool) -> bool {
    displayed.state == ChangeRequestState::Open
        && displayed.can_rerun_checks
        && rerunnable(&displayed.checks)
        && surface_offers
}

/// One action at a time per control: it stays disabled until the previous
/// action settles, as `useBusy` enforces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Busy {
    busy: bool,
}

impl Busy {
    pub fn new() -> Self {
        Self { busy: false }
    }

    /// Whether an action runs.
    pub fn is_busy(self) -> bool {
        self.busy
    }

    /// Begin an action; the control disables until `settle`.
    pub fn begin(&mut self) {
        self.busy = true;
    }

    /// Settle the running action, whatever its outcome.
    pub fn settle(&mut self) {
        self.busy = false;
    }
}

/// The state of a complete-checks read that has not finished.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckRead {
    Idle,
    Loading,
    Ready,
    Failed { message: String },
}

/// Complete a check list the poll read only in part: while the menu is open,
/// read the complete list of the snapshot's head independently of polling.
///
/// This machine models the hook's decision logic; the async read itself is
/// owned by the surface that drives `begin`/`finish`/`fail`.
#[derive(Clone, Debug)]
pub struct CompleteChecks {
    pub read: CheckRead,
    pub attempt: u64,
    /// Snapshot read in full, kept only while its head matches the poll's.
    pub snapshot: Option<ChangeRequestSnapshot>,
}

impl Default for CompleteChecks {
    fn default() -> Self {
        Self::new()
    }
}

impl CompleteChecks {
    pub fn new() -> Self {
        Self {
            read: CheckRead::Idle,
            attempt: 0,
            snapshot: None,
        }
    }

    /// Whether a read should start for the polled snapshot: the menu is open,
    /// the poll read the list only in part, and the surface can read.
    pub fn should_read(active: bool, snapshot: &ChangeRequestSnapshot, can_read: bool) -> bool {
        active && snapshot.checks_truncated && can_read
    }

    /// Begin a read attempt.
    pub fn begin(&mut self) {
        self.read = CheckRead::Loading;
    }

    /// Settle a successful read.
    pub fn finish(&mut self, snapshot: ChangeRequestSnapshot) {
        self.read = CheckRead::Ready;
        self.snapshot = Some(snapshot);
    }

    /// Settle a failed read with the host's message.
    pub fn fail(&mut self, message: String) {
        self.read = CheckRead::Failed { message };
    }

    /// Abandon the read when the menu closes or the head moves.
    pub fn reset(&mut self) {
        self.read = CheckRead::Idle;
        self.snapshot = None;
    }

    /// Read again after a failure.
    pub fn retry(&mut self) {
        self.attempt += 1;
    }

    /// The snapshot to display: a complete read of the same head, else the poll's.
    pub fn displayed<'a>(&'a self, polled: &'a ChangeRequestSnapshot) -> &'a ChangeRequestSnapshot {
        if self.read == CheckRead::Ready {
            if let Some(snapshot) = &self.snapshot {
                if snapshot.head_sha == polled.head_sha {
                    return snapshot;
                }
            }
        }
        polled
    }
}

/// The verdict's copy key and tone.
pub fn verdict_of(verdict: ReviewVerdict) -> (&'static str, Option<&'static str>) {
    match verdict {
        ReviewVerdict::Approved => ("reviewers.approved", Some("success")),
        ReviewVerdict::ChangesRequested => ("reviewers.changesRequested", Some("error")),
        ReviewVerdict::Commented => ("reviewers.commented", None),
        ReviewVerdict::Dismissed => ("reviewers.dismissed", None),
    }
}

/// The avatar fallback letter: the first alphanumeric of the login, uppercase.
pub fn avatar_initial(login: &str) -> String {
    login
        .chars()
        .find(|ch| ch.is_ascii_alphanumeric())
        .map(|ch| ch.to_ascii_uppercase().to_string())
        .unwrap_or_default()
}

/// The reviewers a review can be asked of again: people who reviewed and are
/// not asked now. Bots review on their own triggers.
pub fn reviewers_to_ask_again(reviewers: &[ChangeRequestReviewer]) -> Vec<&ChangeRequestReviewer> {
    reviewers
        .iter()
        .filter(|reviewer| {
            reviewer.kind != ReviewerKind::Bot && !reviewer.requested && reviewer.verdict.is_some()
        })
        .collect()
}

/// What kind of reviewer, in words: code owner first, then team or bot.
pub fn reviewer_kind_text(reviewer: &ChangeRequestReviewer, locale: &str) -> Option<String> {
    if reviewer.code_owner {
        Some(t(locale, "reviewers.codeOwner", &[]))
    } else if reviewer.kind == ReviewerKind::Team {
        Some(t(locale, "reviewers.team", &[]))
    } else if reviewer.kind == ReviewerKind::Bot {
        Some(t(locale, "reviewers.bot", &[]))
    } else {
        None
    }
}

/// Whether a shown outcome is older than the head; a requested review hides the outcome.
pub fn outcome_is_older(reviewer: &ChangeRequestReviewer, head_sha: &str) -> bool {
    !reviewer.requested
        && reviewer.verdict.is_some()
        && reviewer
            .reviewed_sha
            .as_deref()
            .is_some_and(|sha| !sha.eq_ignore_ascii_case(head_sha))
}

/// One line of the reviewer list: login, kind, outcome or pending request, and age.
pub struct ReviewerLineModel {
    pub login: String,
    pub kind: Option<String>,
    /// Outcome text with its tone, or the pending marker.
    pub outcome: Option<(String, Option<&'static str>)>,
    pub pending: bool,
    pub older: bool,
}

/// Derive one reviewer's line, exactly as `ReviewerLine` does.
pub fn reviewer_line(
    reviewer: &ChangeRequestReviewer,
    head_sha: &str,
    locale: &str,
) -> ReviewerLineModel {
    let older = outcome_is_older(reviewer, head_sha);
    let (outcome, pending) = if reviewer.requested {
        (None, true)
    } else {
        (
            reviewer.verdict.map(|verdict| {
                let (key, tone) = verdict_of(verdict);
                (t(locale, key, &[]), tone)
            }),
            false,
        )
    };
    ReviewerLineModel {
        login: reviewer.login.clone(),
        kind: reviewer_kind_text(reviewer, locale),
        outcome,
        pending,
        older,
    }
}

/// The accounts a reviewer search listed for one query, or that the listing failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Listing {
    Loading,
    Failed,
    Empty,
    Candidates(usize),
}

/// The reviewer search machine: a listing of an earlier query is never shown
/// or chosen from, so Enter cannot request a review from an account the
/// current query no longer names.
#[derive(Clone, Debug)]
pub struct ReviewerSearch {
    pub query: String,
    pub attempt: u64,
    /// Query the settled listing answers, with its outcome.
    settled: Option<(String, Result<usize, ()>)>,
}

impl Default for ReviewerSearch {
    fn default() -> Self {
        Self::new()
    }
}

impl ReviewerSearch {
    pub fn new() -> Self {
        Self {
            query: String::new(),
            attempt: 0,
            settled: None,
        }
    }

    /// Milliseconds before the listing of the current query is read: instant
    /// for the empty initial query, debounced otherwise.
    pub fn delay(&self) -> u64 {
        if self.query.is_empty() {
            0
        } else {
            SEARCH_DELAY_MS
        }
    }

    /// Record the settled listing of a query: the number of candidates, or failure.
    pub fn settle(&mut self, query: &str, result: Result<usize, ()>) {
        self.settled = Some((query.to_string(), result));
    }

    /// Retry a failed listing.
    pub fn retry(&mut self) {
        self.attempt += 1;
    }

    /// The listing of the current query; stale listings never show.
    pub fn current(&self) -> Listing {
        match &self.settled {
            Some((query, result)) if *query == self.query => match result {
                Ok(0) => Listing::Empty,
                Ok(count) => Listing::Candidates(*count),
                Err(()) => Listing::Failed,
            },
            _ => Listing::Loading,
        }
    }
}

/// The update-branch menu of the merge row: a title, one row per method, and
/// the confirmation, refused once the head moved after the menu opened.
#[derive(Clone, Debug)]
pub struct BranchUpdateModel {
    pub confirmed_head: String,
    pub chosen: BranchUpdateMethod,
}

impl BranchUpdateModel {
    /// Capture the head when the menu opens.
    pub fn open(snapshot: &ChangeRequestSnapshot) -> Option<Self> {
        let usual = *snapshot.branch_updates.first()?;
        Some(Self {
            confirmed_head: snapshot.head_sha.clone(),
            chosen: usual,
        })
    }

    /// The method the confirmation uses: the choice still allowed, else the usual one.
    pub fn method(&self, snapshot: &ChangeRequestSnapshot) -> BranchUpdateMethod {
        if snapshot.branch_updates.contains(&self.chosen) {
            self.chosen
        } else {
            snapshot
                .branch_updates
                .first()
                .copied()
                .unwrap_or(self.chosen)
        }
    }

    /// Whether the head moved after the menu opened.
    pub fn stale(&self, snapshot: &ChangeRequestSnapshot) -> bool {
        self.confirmed_head != snapshot.head_sha
    }
}

/// The merge row's value: the conflict status, and whether the head is behind its base.
pub fn merge_row_text(value: &str, snapshot: &ChangeRequestSnapshot, locale: &str) -> String {
    if snapshot.branch_updates.is_empty() {
        value.to_string()
    } else {
        format!(
            "{} · {}",
            value,
            t(locale, "branch.behind", &[("base", &snapshot.base_branch)])
        )
    }
}

/// The issue's label: `#n` within the change request's repository, else `owner/name#n`.
pub fn issue_label(issue: &ChangeRequestIssue, snapshot: &ChangeRequestSnapshot) -> String {
    let repo = &snapshot.r#ref.repository;
    let same = issue.repository.owner.eq_ignore_ascii_case(&repo.owner)
        && issue.repository.name.eq_ignore_ascii_case(&repo.name);
    if same {
        format!("#{}", issue.number)
    } else {
        format!(
            "{}/{}#{}",
            issue.repository.owner, issue.repository.name, issue.number
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::{
        ChangeRequestRef, ChecksRollup, ForgeRepository, MergeMethod, Mergeability, ReviewDecision,
    };

    fn check(name: &str, state: CheckState, rerun: Option<&str>) -> ChangeRequestCheck {
        ChangeRequestCheck {
            name: name.into(),
            state,
            url: None,
            workflow: None,
            started_at: None,
            completed_at: None,
            rerun: rerun.map(str::to_string),
        }
    }

    fn reviewer(
        kind: ReviewerKind,
        login: &str,
        requested: bool,
        verdict: Option<ReviewVerdict>,
    ) -> ChangeRequestReviewer {
        ChangeRequestReviewer {
            kind,
            login: login.into(),
            avatar_url: None,
            requested,
            code_owner: false,
            verdict,
            reviewed_sha: None,
        }
    }

    fn snapshot() -> ChangeRequestSnapshot {
        ChangeRequestSnapshot {
            r#ref: ChangeRequestRef {
                repository: ForgeRepository {
                    forge: "github".into(),
                    host: "github.com".into(),
                    owner: "Octo".into(),
                    name: "Repo".into(),
                },
                number: 1,
            },
            url: "https://github.com/octo/repo/pull/1".into(),
            title: "t".into(),
            state: ChangeRequestState::Open,
            draft: false,
            author: None,
            head_branch: "h".into(),
            head_sha: "abc".into(),
            base_branch: "main".into(),
            base_sha: None,
            additions: 1,
            deletions: 1,
            mergeability: Mergeability::Mergeable,
            merge_ready: true,
            merge_methods: vec![MergeMethod::Merge],
            branch_updates: vec![],
            review_decision: ReviewDecision::None,
            reviewers: vec![],
            reviewers_truncated: false,
            can_request_reviews: true,
            checks: vec![],
            checks_rollup: ChecksRollup::None,
            checks_truncated: false,
            can_rerun_checks: false,
            unresolved_threads: 0,
            threads_truncated: false,
            closing_issues: vec![],
            closing_issues_truncated: false,
            updated_at: "2024-01-01T00:00:00Z".into(),
            closed_at: None,
        }
    }

    #[test]
    fn groups_skip_empty() {
        let checks = vec![
            check("a", CheckState::Failure, None),
            check("b", CheckState::Success, None),
            check("c", CheckState::Skipped, None),
        ];
        let attention = check_groups(&checks, true);
        assert_eq!(attention.len(), 1);
        assert_eq!(attention[0].group, CheckGroup::Failed);
        let quiet = check_groups(&checks, false);
        assert_eq!(quiet.len(), 2);
        assert_eq!(quiet[0].group, CheckGroup::Passed);
        assert_eq!(quiet[1].group, CheckGroup::Other);
    }

    #[test]
    fn rerunnable_waits_for_running_sharing() {
        let checks = vec![
            check("a", CheckState::Failure, Some("job")),
            check("b", CheckState::Pending, Some("job")),
        ];
        assert!(!rerunnable(&checks));
        let checks = vec![
            check("a", CheckState::Failure, Some("job")),
            check("b", CheckState::Pending, Some("other")),
        ];
        assert!(rerunnable(&checks));
        assert!(!rerunnable(&[check("a", CheckState::Failure, None)]));
    }

    #[test]
    fn ask_again_filters_bots_and_requested() {
        let reviewers = vec![
            reviewer(
                ReviewerKind::User,
                "ann",
                false,
                Some(ReviewVerdict::Approved),
            ),
            reviewer(
                ReviewerKind::Bot,
                "ci-bot",
                false,
                Some(ReviewVerdict::Approved),
            ),
            reviewer(
                ReviewerKind::User,
                "ben",
                true,
                Some(ReviewVerdict::Commented),
            ),
            reviewer(ReviewerKind::User, "cat", false, None),
        ];
        let again = reviewers_to_ask_again(&reviewers);
        assert_eq!(again.len(), 1);
        assert_eq!(again[0].login, "ann");
    }

    #[test]
    fn avatar_initial_skips_punctuation() {
        assert_eq!(avatar_initial("-octo"), "O");
        assert_eq!(avatar_initial("octo"), "O");
        assert_eq!(avatar_initial(""), "");
    }

    #[test]
    fn older_outcome_compares_sha_caselessly() {
        let mut r = reviewer(
            ReviewerKind::User,
            "ann",
            false,
            Some(ReviewVerdict::Approved),
        );
        r.reviewed_sha = Some("ABC".into());
        assert!(!outcome_is_older(&r, "abc"));
        r.reviewed_sha = Some("def".into());
        assert!(outcome_is_older(&r, "abc"));
        r.requested = true;
        assert!(!outcome_is_older(&r, "abc"));
    }

    #[test]
    fn search_never_shows_stale_listing() {
        let mut search = ReviewerSearch::new();
        assert_eq!(search.delay(), 0);
        search.query = "ann".into();
        assert_eq!(search.delay(), 150);
        search.settle("ann", Ok(3));
        assert_eq!(search.current(), Listing::Candidates(3));
        search.query = "anna".into();
        assert_eq!(search.current(), Listing::Loading);
        search.settle("anna", Err(()));
        assert_eq!(search.current(), Listing::Failed);
        search.settle("anna", Ok(0));
        assert_eq!(search.current(), Listing::Empty);
    }

    #[test]
    fn issue_label_qualifies_other_repositories() {
        let s = snapshot();
        let same = ChangeRequestIssue {
            repository: ForgeRepository {
                forge: "github".into(),
                host: "github.com".into(),
                owner: "octo".into(),
                name: "repo".into(),
            },
            number: 7,
            title: "x".into(),
            state: crate::units::u044::types::ChangeRequestIssueState::Open,
            url: "u".into(),
        };
        assert_eq!(issue_label(&same, &s), "#7");
        let mut other = same.clone();
        other.repository.name = "other".into();
        assert_eq!(issue_label(&other, &s), "octo/other#7");
    }

    #[test]
    fn branch_update_stale_and_fallback() {
        let mut s = snapshot();
        s.branch_updates = vec![BranchUpdateMethod::Merge, BranchUpdateMethod::Rebase];
        let mut model = BranchUpdateModel::open(&s).unwrap();
        assert_eq!(model.method(&s), BranchUpdateMethod::Merge);
        model.chosen = BranchUpdateMethod::Rebase;
        assert_eq!(model.method(&s), BranchUpdateMethod::Rebase);
        s.branch_updates = vec![BranchUpdateMethod::Merge];
        assert_eq!(model.method(&s), BranchUpdateMethod::Merge);
        s.head_sha = "moved".into();
        assert!(model.stale(&s));
    }

    #[test]
    fn complete_checks_displayed_follows_head() {
        let s = snapshot();
        let mut machine = CompleteChecks::new();
        assert!(std::ptr::eq(machine.displayed(&s), &s));
        let mut full = s.clone();
        machine.begin();
        assert_eq!(machine.read, CheckRead::Loading);
        full.checks_truncated = false;
        machine.finish(full);
        assert!(!std::ptr::eq(machine.displayed(&s), &s));
        // A read of an earlier head is never displayed.
        let mut moved = s.clone();
        moved.head_sha = "next".into();
        assert!(std::ptr::eq(machine.displayed(&moved), &moved));
    }

    #[test]
    fn check_time_queued_and_running() {
        let queued = check("a", CheckState::Pending, None);
        assert_eq!(check_time(&queued, "en"), "Queued");
        let mut running = queued.clone();
        running.started_at = Some("2024-01-01T00:00:00Z".into());
        assert_eq!(check_time(&running, "en"), "Running");
    }
}
