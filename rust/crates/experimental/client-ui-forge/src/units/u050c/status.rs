//! Status derivations shared by the header entry, the change request cards, and the changes view.

use chrono::DateTime;
use regex::Regex;

use crate::units::u044::types::{
    ChangeRequestCheck, ChangeRequestSnapshot, ChangeRequestState, CheckState, ChecksRollup,
    ForgeCheckoutState, ForgePanelChangeRequest, Mergeability, ReviewDecision,
};

/// Glyph tone of a change request: its lifecycle state, `blocked` for an open
/// one, not a draft, that needs its author, or `unknown` before the first snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ChangeRequestTone {
    Open,
    Blocked,
    Draft,
    Merged,
    Closed,
    Unknown,
}

impl ChangeRequestTone {
    /// Dictionary key of the tone's state name.
    pub fn label_key(self) -> &'static str {
        match self {
            Self::Open => "change.state.open",
            Self::Blocked => "change.state.blocked",
            Self::Draft => "change.state.draft",
            Self::Merged => "change.state.merged",
            Self::Closed => "change.state.closed",
            Self::Unknown => "change.state.unknown",
        }
    }

    /// `data-tone`/`data-forge-glyph` attribute value of the tone.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Blocked => "blocked",
            Self::Draft => "draft",
            Self::Merged => "merged",
            Self::Closed => "closed",
            Self::Unknown => "unknown",
        }
    }
}

/// Combined check outcome shown on a collapsed card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CiSummary {
    None,
    Running,
    Passed,
    /// `count` is the number of failed checks the host listed, which can be
    /// zero when the list is truncated.
    Failed {
        count: usize,
    },
    Cancelled {
        count: usize,
    },
}

/// Checks grouped by outcome; `other` holds neutral and skipped checks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CheckCounts {
    pub failed: usize,
    pub running: usize,
    pub passed: usize,
    pub cancelled: usize,
    pub other: usize,
}

/// The most urgent fact of an open change request that the collapsed card names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeRequestFlag {
    ChangesRequested,
    Conflicting,
    Draft,
}

/// The facts of a change request that decide its tone.
pub struct ToneFacts {
    pub state: ChangeRequestState,
    pub draft: bool,
    pub checks_rollup: ChecksRollup,
    pub review_decision: ReviewDecision,
    pub mergeability: Mergeability,
}

impl ToneFacts {
    pub fn of(snapshot: &ChangeRequestSnapshot) -> Self {
        Self {
            state: snapshot.state,
            draft: snapshot.draft,
            checks_rollup: snapshot.checks_rollup,
            review_decision: snapshot.review_decision,
            mergeability: snapshot.mergeability,
        }
    }
}

/// Pick the glyph tone of a change request: an open draft is always `draft`;
/// any other open one is `blocked` while its checks failed, changes were
/// requested, or it conflicts with its base, and running checks, a pending
/// review, and an unknown mergeability only wait and keep it `open`.
pub fn tone_of(snapshot: Option<&ToneFacts>) -> ChangeRequestTone {
    let Some(snapshot) = snapshot else {
        return ChangeRequestTone::Unknown;
    };
    match snapshot.state {
        ChangeRequestState::Merged => return ChangeRequestTone::Merged,
        ChangeRequestState::Closed => return ChangeRequestTone::Closed,
        ChangeRequestState::Open => {}
    }
    if snapshot.draft {
        return ChangeRequestTone::Draft;
    }
    if snapshot.checks_rollup == ChecksRollup::Failure
        || snapshot.review_decision == ReviewDecision::ChangesRequested
        || snapshot.mergeability == Mergeability::Conflicting
    {
        return ChangeRequestTone::Blocked;
    }
    ChangeRequestTone::Open
}

/// Count the listed checks by outcome.
pub fn check_counts(checks: &[ChangeRequestCheck]) -> CheckCounts {
    let mut out = CheckCounts::default();
    for check in checks {
        match check.state {
            CheckState::Failure => out.failed += 1,
            CheckState::Pending => out.running += 1,
            CheckState::Success => out.passed += 1,
            CheckState::Cancelled => out.cancelled += 1,
            _ => {}
        }
    }
    out.other = checks.len() - out.failed - out.running - out.passed - out.cancelled;
    out
}

/// Summarize the checks of a change request from the host's combined outcome.
pub fn ci_summary(snapshot: &ChangeRequestSnapshot) -> CiSummary {
    if snapshot.checks_rollup == ChecksRollup::Failure {
        if snapshot.checks_truncated {
            return CiSummary::Failed { count: 0 };
        }
        let counts = check_counts(&snapshot.checks);
        if counts.failed == 0 && counts.cancelled > 0 {
            CiSummary::Cancelled {
                count: counts.cancelled,
            }
        } else {
            CiSummary::Failed {
                count: counts.failed,
            }
        }
    } else {
        match snapshot.checks_rollup {
            ChecksRollup::None => CiSummary::None,
            ChecksRollup::Pending => CiSummary::Running,
            ChecksRollup::Success => CiSummary::Passed,
            ChecksRollup::Failure => unreachable!(),
        }
    }
}

/// Pick the flag a collapsed card names: requested changes before merge
/// conflicts before draft state; only open change requests carry one.
pub fn flag_of(snapshot: &ChangeRequestSnapshot) -> Option<ChangeRequestFlag> {
    if snapshot.state != ChangeRequestState::Open {
        return None;
    }
    if snapshot.review_decision == ReviewDecision::ChangesRequested {
        Some(ChangeRequestFlag::ChangesRequested)
    } else if snapshot.mergeability == Mergeability::Conflicting {
        Some(ChangeRequestFlag::Conflicting)
    } else if snapshot.draft {
        Some(ChangeRequestFlag::Draft)
    } else {
        None
    }
}

/// Whether a change request needs the user, the condition its card draws as `blocked`.
pub fn needs_attention(entry: &ForgePanelChangeRequest) -> bool {
    tone_of(entry.snapshot.as_ref().map(ToneFacts::of).as_ref()) == ChangeRequestTone::Blocked
}

/// Pick the cards a session's panel opens before the user expands or collapses
/// one: the card of the only bound change request, whatever its state; none
/// while the session binds several.
pub fn default_expanded(entries: &[ForgePanelChangeRequest]) -> std::collections::HashSet<String> {
    entries
        .iter()
        .take(usize::from(entries.len() == 1))
        .map(|entry| entry.url.clone())
        .collect()
}

/// Find the open change request, drafts included, whose head is the checked-out branch.
pub fn open_change_request_of<'a>(
    checkout: &ForgeCheckoutState,
    entries: &'a [ForgePanelChangeRequest],
) -> Option<&'a ForgePanelChangeRequest> {
    let ForgeCheckoutState::Ready { checkout } = checkout else {
        return None;
    };
    let branch = checkout.branch.as_deref()?;
    entries.iter().find(|entry| {
        entry
            .snapshot
            .as_ref()
            .is_some_and(|s| s.state == ChangeRequestState::Open && s.head_branch == branch)
    })
}

/// Read the change request number: the provider's reference, else the number at
/// the end of the URL path.
pub fn number_of(url: &str, reference_number: Option<u64>) -> Option<u64> {
    if let Some(number) = reference_number {
        return Some(number);
    }
    let re = Regex::new(r"/(\d+)/?(?:[?#].*)?$").expect("number regex");
    let digits = re.captures(url)?.get(1)?.as_str();
    digits.parse().ok()
}

/// Measure how long a completed check ran.
pub fn check_duration(check: &ChangeRequestCheck) -> Option<u64> {
    let started = DateTime::parse_from_rfc3339(check.started_at.as_deref()?)
        .ok()?
        .timestamp_millis();
    let completed = DateTime::parse_from_rfc3339(check.completed_at.as_deref()?)
        .ok()?
        .timestamp_millis();
    (completed >= started).then_some((completed - started) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::ChangeRequestCheck;

    fn check(state: CheckState) -> ChangeRequestCheck {
        ChangeRequestCheck {
            name: "ci".into(),
            state,
            url: None,
            workflow: None,
            started_at: None,
            completed_at: None,
            rerun: None,
        }
    }

    #[test]
    fn counts_group_neutral_and_skipped_as_other() {
        let counts = check_counts(&[
            check(CheckState::Failure),
            check(CheckState::Pending),
            check(CheckState::Success),
            check(CheckState::Cancelled),
            check(CheckState::Neutral),
            check(CheckState::Skipped),
        ]);
        assert_eq!(
            counts,
            CheckCounts {
                failed: 1,
                running: 1,
                passed: 1,
                cancelled: 1,
                other: 2
            }
        );
    }

    #[test]
    fn reads_number_from_url_end() {
        assert_eq!(
            number_of("https://github.com/octo/demo/pull/7", None),
            Some(7)
        );
        assert_eq!(
            number_of("https://github.com/octo/demo/pull/7/", None),
            Some(7)
        );
        assert_eq!(
            number_of("https://github.com/octo/demo/pull/7?x=1#y", None),
            Some(7)
        );
        assert_eq!(number_of("https://github.com/octo/demo", None), None);
        assert_eq!(number_of("https://x/1", Some(3)), Some(3));
    }
}
