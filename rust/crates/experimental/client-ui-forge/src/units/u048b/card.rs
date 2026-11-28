//! Platform-neutral logic of the change request card: names, notices, status
//! text, the merge menu model, and the actions menu model, exactly as
//! `ChangeRequestCard.tsx` derives them.

use crate::units::u044::types::{
    ChangeRequestResult, ChangeRequestSnapshot, ChangeRequestState, CheckState, ChecksRollup,
    ForgeFailure, ForgeFailureCode, ForgePanelChangeRequest, MergeMethod, Mergeability,
    ReviewDecision,
};
use crate::units::u048a::format::format_ago;
use crate::units::u048a::locales;
use crate::units::u048a::status::{self, ChangeRequestTone, CiSummary};

/// Interpolate `{name}` placeholders of a locale template with string values.
pub fn interpolate(template: &str, values: &[(&str, &str)]) -> String {
    let mut out = template.to_string();
    for (key, value) in values {
        out = out.replace(&format!("{{{key}}}"), value);
    }
    out
}

/// Translate one forge panel key with string interpolations; falls back to the key.
pub fn t(locale: &str, key: &str, values: &[(&str, &str)]) -> String {
    match locales::copy(locale, key) {
        Some(template) => interpolate(template, values),
        None => key.to_string(),
    }
}

/// Locale-aware grouping of a count, as `toLocaleString` shows it.
///
/// GPUI has no ICU; grouping with thousands separators matches the `en` and
/// `zh` forms the panel ships, whose grouping is the same for these magnitudes.
pub fn grouped(count: u64) -> String {
    let digits = count.to_string();
    let mut out = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// The review decision's copy key.
pub fn review_key(decision: ReviewDecision) -> &'static str {
    match decision {
        ReviewDecision::Approved => "change.review.approved",
        ReviewDecision::ChangesRequested => "change.review.changesRequested",
        ReviewDecision::ReviewRequired => "change.review.required",
        ReviewDecision::None => "change.review.none",
    }
}

/// The failure's copy key; most failures share the unavailable copy.
pub fn failure_key(code: ForgeFailureCode) -> &'static str {
    match code {
        ForgeFailureCode::NotFound => "change.failure.notFound",
        ForgeFailureCode::Unauthenticated => "change.failure.unauthenticated",
        ForgeFailureCode::RateLimited => "change.failure.rateLimited",
        _ => "change.failure.unavailable",
    }
}

/// The check state the head-end mark shows for a rollup.
pub fn rollup_state(rollup: ChecksRollup) -> CheckState {
    match rollup {
        ChecksRollup::None => CheckState::Neutral,
        ChecksRollup::Pending => CheckState::Pending,
        ChecksRollup::Success => CheckState::Success,
        ChecksRollup::Failure => CheckState::Failure,
    }
}

/// The unresolved thread count, with `+` when the provider counted only some threads.
pub fn thread_count(snapshot: &ChangeRequestSnapshot) -> String {
    let count = grouped(snapshot.unresolved_threads);
    if snapshot.threads_truncated {
        format!("{count}+")
    } else {
        count
    }
}

/// The failure of the entry's latest read, if the read failed.
pub fn failure_of(entry: &ForgePanelChangeRequest) -> Option<&ForgeFailure> {
    match &entry.update {
        Some(update) => match &update.result {
            ChangeRequestResult::Failure { failure } => Some(failure),
            _ => None,
        },
        None => None,
    }
}

/// The changed lines as the row shows them: `+added` and `−deleted` grouped in the locale.
pub fn diff_size(snapshot: &ChangeRequestSnapshot) -> (String, String) {
    (
        format!("+{}", grouped(snapshot.additions)),
        format!("−{}", grouped(snapshot.deletions)),
    )
}

/// The merged or closed fact with its time, such as `已合并到 main · 2 小时前`.
pub fn finished(snapshot: &ChangeRequestSnapshot, now: i64, locale: &str) -> String {
    let state = if snapshot.state == ChangeRequestState::Merged {
        t(
            locale,
            "change.mergedTo",
            &[("base", &snapshot.base_branch)],
        )
    } else {
        t(locale, "change.state.closed", &[])
    };
    let ago = snapshot
        .closed_at
        .as_deref()
        .and_then(|at| format_ago(at, now, locale));
    match ago {
        Some(time) => t(
            locale,
            "time.finished",
            &[("state", &state), ("time", &time)],
        ),
        None => state,
    }
}

/// What the head-end `Mark` shows after the number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardMark {
    /// A spinner before the first read.
    Ongoing,
    /// The combined outcome of an open change request that has checks.
    Check(CheckState),
    /// Nothing: a finished change request whose glyph already says how it ended.
    Hidden,
}

/// The checks outcome after the number.
pub fn mark_of(snapshot: Option<&ChangeRequestSnapshot>) -> CardMark {
    let Some(snapshot) = snapshot else {
        return CardMark::Ongoing;
    };
    if snapshot.state != ChangeRequestState::Open {
        return CardMark::Hidden;
    }
    let ci = status::ci_summary(snapshot);
    if ci == CiSummary::None {
        return CardMark::Hidden;
    }
    let state = if matches!(ci, CiSummary::Cancelled { .. }) {
        CheckState::Cancelled
    } else {
        rollup_state(snapshot.checks_rollup)
    };
    CardMark::Check(state)
}

/// The status in words: the checks and the most urgent flag of an open change
/// request, or the merge or close time.
pub fn status_text(snapshot: &ChangeRequestSnapshot, now: i64, locale: &str) -> String {
    if snapshot.state != ChangeRequestState::Open {
        return finished(snapshot, now, locale);
    }
    let ci = status::ci_summary(snapshot);
    let checks = match ci {
        CiSummary::Failed { count } => {
            if count > 0 {
                t(locale, "change.ci.failed", &[("count", &count.to_string())])
            } else {
                t(locale, "change.ci.failedUnlisted", &[])
            }
        }
        CiSummary::Cancelled { count } => t(
            locale,
            "change.ci.cancelled",
            &[("count", &count.to_string())],
        ),
        CiSummary::None => t(locale, "change.ci.none", &[]),
        CiSummary::Running => t(locale, "change.ci.running", &[]),
        CiSummary::Passed => t(locale, "change.ci.passed", &[]),
    };
    match status::flag_of(snapshot) {
        Some(flag) => {
            let key = match flag {
                status::ChangeRequestFlag::ChangesRequested => "change.flag.changesRequested",
                status::ChangeRequestFlag::Conflicting => "change.flag.conflicting",
                status::ChangeRequestFlag::Draft => "change.flag.draft",
            };
            format!("{} · {}", checks, t(locale, key, &[]))
        }
        None => checks,
    }
}

/// The state dot of the hover card: red for what needs the user, and a spinner
/// while the checks run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DotState {
    Error,
    Done,
    Idle,
    Ongoing,
}

pub fn dot_of(tone: ChangeRequestTone, snapshot: &ChangeRequestSnapshot) -> DotState {
    if tone == ChangeRequestTone::Blocked {
        return DotState::Error;
    }
    if snapshot.state != ChangeRequestState::Open {
        return if snapshot.state == ChangeRequestState::Merged {
            DotState::Done
        } else {
            DotState::Idle
        };
    }
    match snapshot.checks_rollup {
        ChecksRollup::Pending => DotState::Ongoing,
        ChecksRollup::Success => DotState::Done,
        _ => DotState::Idle,
    }
}

/// The hover card's line under the title: the number, draft state, and the
/// head and base branches.
pub fn identity(
    number: Option<u64>,
    snapshot: Option<&ChangeRequestSnapshot>,
    locale: &str,
) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    if let Some(number) = number {
        parts.push(t(
            locale,
            "change.number",
            &[("number", &number.to_string())],
        ));
    }
    if let Some(snapshot) = snapshot {
        if snapshot.state == ChangeRequestState::Open && snapshot.draft {
            parts.push(t(locale, "change.state.draft", &[]));
        }
    }
    if let Some(snapshot) = snapshot {
        parts.push(format!(
            "{} → {}",
            snapshot.head_branch, snapshot.base_branch
        ));
    }
    if parts.is_empty() {
        Vec::new()
    } else {
        vec![parts.join(" · ")]
    }
}

/// The notice replacing the status: unserved change request or a failed read.
pub fn notice_of(entry: &ForgePanelChangeRequest) -> Option<&'static str> {
    if entry.r#ref.is_none() {
        return Some("change.unserved");
    }
    failure_of(entry).map(|failure| failure_key(failure.code))
}

/// How the card's line names the change request in menus and aria labels.
pub fn card_name(
    number: Option<u64>,
    snapshot: Option<&ChangeRequestSnapshot>,
    url: &str,
    locale: &str,
) -> String {
    match number {
        None => snapshot
            .map(|s| s.title.clone())
            .unwrap_or_else(|| url.to_string()),
        Some(number) => t(locale, "change.number", &[("number", &number.to_string())]),
    }
}

/// The card title: the snapshot's title, else the URL without its scheme.
pub fn card_title(snapshot: Option<&ChangeRequestSnapshot>, url: &str) -> String {
    match snapshot {
        Some(snapshot) => snapshot.title.clone(),
        None => {
            let lower = url.to_lowercase();
            if lower.starts_with("https://") {
                url[8..].to_string()
            } else if lower.starts_with("http://") {
                url[7..].to_string()
            } else {
                url.to_string()
            }
        }
    }
}

/// The aggregate review outcome of an open change request in words, with its tone.
pub fn review_outcome(
    snapshot: &ChangeRequestSnapshot,
    locale: &str,
) -> (String, Option<&'static str>) {
    let tone = match snapshot.review_decision {
        ReviewDecision::ChangesRequested => Some("error"),
        ReviewDecision::Approved => Some("success"),
        _ => None,
    };
    (t(locale, review_key(snapshot.review_decision), &[]), tone)
}

/// The merge state value of the merge row: conflicts with the base, or unknown.
pub fn merge_state_text(snapshot: &ChangeRequestSnapshot, locale: &str) -> String {
    match snapshot.mergeability {
        Mergeability::Mergeable => t(locale, "change.merge.mergeable", &[]),
        Mergeability::Conflicting => t(
            locale,
            "change.merge.conflicting",
            &[("base", &snapshot.base_branch)],
        ),
        Mergeability::Unknown => t(locale, "change.merge.unknown", &[]),
    }
}

/// The merge menu of the card's primary action: a title row, one row per
/// method with the chosen one checked, and the confirmation, which is refused
/// once the head moved after the menu opened.
#[derive(Clone, Debug)]
pub struct MergeMenuModel {
    /// Head commit the confirmation still merges.
    pub confirmed_head: String,
    /// The chosen method, which may no longer be allowed.
    pub chosen: MergeMethod,
}

impl MergeMenuModel {
    /// Capture the head when the menu opens; the usual method starts chosen.
    pub fn open(snapshot: &ChangeRequestSnapshot) -> Option<Self> {
        let usual = *snapshot.merge_methods.first()?;
        Some(Self {
            confirmed_head: snapshot.head_sha.clone(),
            chosen: usual,
        })
    }

    /// The method the confirmation uses: the choice the repository still
    /// allows, else the usual one.
    pub fn method(&self, snapshot: &ChangeRequestSnapshot) -> MergeMethod {
        if snapshot.merge_methods.contains(&self.chosen) {
            self.chosen
        } else {
            // The first method is the usual one by construction.
            snapshot
                .merge_methods
                .first()
                .copied()
                .unwrap_or(self.chosen)
        }
    }

    /// Whether the head moved after the menu opened, refusing the confirmation.
    pub fn stale(&self, snapshot: &ChangeRequestSnapshot) -> bool {
        self.confirmed_head != snapshot.head_sha
    }
}

/// Whether the primary merge action shows: an open, non-draft change request
/// the host would merge now, on a surface that offers merging.
pub fn merge_primary_shows(snapshot: &ChangeRequestSnapshot, offers_merge: bool) -> bool {
    snapshot.state == ChangeRequestState::Open
        && !snapshot.draft
        && snapshot.merge_ready
        && !snapshot.merge_methods.is_empty()
        && offers_merge
}

/// One item of the card's actions menu, carrying the action it runs so a
/// selection never reaches another item's action.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardMenuItem {
    /// Open the changes view.
    Changes,
    /// Open on the host.
    Open,
    /// Copy the link.
    Copy,
    /// Mark an open draft ready.
    Ready,
    /// Remove the binding, separated from the other actions.
    Remove,
}

impl CardMenuItem {
    pub fn label_key(self) -> &'static str {
        match self {
            Self::Changes => "change.viewChanges",
            Self::Open => "change.view",
            Self::Copy => "change.copy",
            Self::Ready => "change.markReady",
            Self::Remove => "change.remove",
        }
    }
}

/// What the surface offers the card menu; mirrors the optional actions.
#[derive(Clone, Copy, Debug, Default)]
pub struct CardMenuSurface {
    pub view_changes: bool,
    pub mark_ready: bool,
    pub remove: bool,
    /// Whether the surface offers merging, which gates the primary action.
    pub merge: bool,
}

/// Build the card menu's items in order, exactly as the TSX assembles them:
/// view the changes of a served change request, open on the host, copy the
/// link, mark an open draft ready, and remove the binding apart behind a
/// separator.
pub fn card_menu_items(
    entry: &ForgePanelChangeRequest,
    surface: CardMenuSurface,
) -> Vec<CardMenuItem> {
    let snapshot = entry.snapshot.as_ref();
    let mut items = Vec::new();
    if surface.view_changes && snapshot.is_some() && entry.r#ref.is_some() {
        items.push(CardMenuItem::Changes);
    }
    items.push(CardMenuItem::Open);
    items.push(CardMenuItem::Copy);
    if surface.mark_ready
        && snapshot.is_some_and(|s| s.state == ChangeRequestState::Open && s.draft)
    {
        items.push(CardMenuItem::Ready);
    }
    if surface.remove {
        items.push(CardMenuItem::Remove);
    }
    items
}

/// The threads trailing of the changes row: the unresolved count in words and digits.
pub fn threads_trailing(
    snapshot: &ChangeRequestSnapshot,
    locale: &str,
) -> Option<(String, String)> {
    if snapshot.unresolved_threads == 0 && !snapshot.threads_truncated {
        return None;
    }
    let count = thread_count(snapshot);
    let text = t(locale, "change.threads", &[("count", &count)]);
    Some((text, count))
}

/// The aria label of the changes row when it opens the changes view.
pub fn view_changes_aria(name: &str, snapshot: &ChangeRequestSnapshot, locale: &str) -> String {
    t(
        locale,
        "change.viewChangesAria",
        &[
            ("name", name),
            ("added", &grouped(snapshot.additions)),
            ("deleted", &grouped(snapshot.deletions)),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::{
        ChangeRequestRef, ChangeRequestReviewer, ForgeRepository, ReviewerKind,
    };

    fn repository() -> ForgeRepository {
        ForgeRepository {
            forge: "github".into(),
            host: "github.com".into(),
            owner: "octo".into(),
            name: "repo".into(),
        }
    }

    fn snapshot() -> ChangeRequestSnapshot {
        ChangeRequestSnapshot {
            r#ref: ChangeRequestRef {
                repository: repository(),
                number: 42,
            },
            url: "https://github.com/octo/repo/pull/42".into(),
            title: "A change".into(),
            state: ChangeRequestState::Open,
            draft: false,
            author: Some("octo".into()),
            head_branch: "feature".into(),
            head_sha: "abc123".into(),
            base_branch: "main".into(),
            base_sha: None,
            additions: 1234,
            deletions: 56,
            mergeability: Mergeability::Mergeable,
            merge_ready: true,
            merge_methods: vec![MergeMethod::Merge, MergeMethod::Squash],
            branch_updates: vec![],
            review_decision: ReviewDecision::None,
            reviewers: Vec::<ChangeRequestReviewer>::new(),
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
    fn thread_count_marks_truncation() {
        let mut s = snapshot();
        s.unresolved_threads = 1234;
        assert_eq!(thread_count(&s), "1,234");
        s.threads_truncated = true;
        assert_eq!(thread_count(&s), "1,234+");
    }

    #[test]
    fn diff_size_uses_minus_sign() {
        let s = snapshot();
        assert_eq!(diff_size(&s), ("+1,234".to_string(), "−56".to_string()));
    }

    #[test]
    fn mark_hidden_for_finished() {
        let mut s = snapshot();
        assert_eq!(mark_of(None), CardMark::Ongoing);
        assert_eq!(mark_of(Some(&s)), CardMark::Hidden);
        s.checks_rollup = ChecksRollup::Pending;
        assert_eq!(mark_of(Some(&s)), CardMark::Check(CheckState::Pending));
        s.state = ChangeRequestState::Merged;
        assert_eq!(mark_of(Some(&s)), CardMark::Hidden);
    }

    #[test]
    fn merge_menu_falls_back_to_usual() {
        let mut s = snapshot();
        let mut model = MergeMenuModel::open(&s).unwrap();
        assert_eq!(model.method(&s), MergeMethod::Merge);
        model.chosen = MergeMethod::Squash;
        assert_eq!(model.method(&s), MergeMethod::Squash);
        s.merge_methods = vec![MergeMethod::Merge];
        assert_eq!(model.method(&s), MergeMethod::Merge);
        assert!(!model.stale(&s));
        s.head_sha = "def456".into();
        assert!(model.stale(&s));
    }

    #[test]
    fn card_menu_items_order_and_separator() {
        let entry = ForgePanelChangeRequest {
            url: "https://github.com/octo/repo/pull/42".into(),
            origin: crate::units::u044::types::BindingOrigin::Tracked,
            r#ref: None,
            update: None,
            forge: None,
            snapshot: Some(snapshot()),
            review_revision: 0,
        };
        // Unserved (no ref): no changes item even when offered.
        let items = card_menu_items(
            &entry,
            CardMenuSurface {
                view_changes: true,
                mark_ready: true,
                remove: true,
                merge: true,
            },
        );
        assert_eq!(
            items,
            vec![CardMenuItem::Open, CardMenuItem::Copy, CardMenuItem::Remove]
        );
        let mut served = entry.clone();
        served.r#ref = Some(ChangeRequestRef {
            repository: repository(),
            number: 42,
        });
        let items = card_menu_items(
            &served,
            CardMenuSurface {
                view_changes: true,
                mark_ready: true,
                remove: true,
                merge: true,
            },
        );
        assert_eq!(
            items,
            vec![
                CardMenuItem::Changes,
                CardMenuItem::Open,
                CardMenuItem::Copy,
                CardMenuItem::Remove
            ]
        );
        // Draft open change request offers ready before remove.
        let mut draft = served.clone();
        draft.snapshot.as_mut().unwrap().draft = true;
        let items = card_menu_items(
            &draft,
            CardMenuSurface {
                view_changes: true,
                mark_ready: true,
                remove: true,
                merge: true,
            },
        );
        assert_eq!(
            items,
            vec![
                CardMenuItem::Changes,
                CardMenuItem::Open,
                CardMenuItem::Copy,
                CardMenuItem::Ready,
                CardMenuItem::Remove
            ]
        );
    }

    #[test]
    fn card_title_strips_scheme() {
        assert_eq!(
            card_title(None, "https://github.com/octo/repo/pull/42"),
            "github.com/octo/repo/pull/42"
        );
        assert_eq!(card_title(None, "http://x.test/a"), "x.test/a");
    }

    #[test]
    fn identity_joins_parts() {
        let s = snapshot();
        let lines = identity(Some(42), Some(&s), "en");
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("feature → main"));
        assert!(lines[0].starts_with("#42"));
    }

    #[test]
    fn reviewer_kind_unused_import_guard() {
        // Silence unused warnings for fixtures used by sibling modules.
        let _ = ReviewerKind::User;
    }
}
