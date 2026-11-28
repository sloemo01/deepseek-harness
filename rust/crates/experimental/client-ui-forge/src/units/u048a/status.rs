//! Status derivations shared by cards, headers, changes views, and review pages.

use chrono::DateTime;
use regex::Regex;

use crate::units::u044::types::{
    ChangeRequestCheck, ChangeRequestSnapshot, ChangeRequestState, CheckState, ChecksRollup,
    ForgeCheckoutState, ForgePanelChangeRequest, Mergeability, ReviewDecision,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeRequestTone {
    Open,
    Blocked,
    Draft,
    Merged,
    Closed,
    Unknown,
}

impl ChangeRequestTone {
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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CiSummary {
    None,
    Running,
    Passed,
    Failed { count: usize },
    Cancelled { count: usize },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CheckCounts {
    pub failed: usize,
    pub running: usize,
    pub passed: usize,
    pub cancelled: usize,
    pub other: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChangeRequestFlag {
    ChangesRequested,
    Conflicting,
    Draft,
}

/// Pick the glyph tone of a change request.
pub fn tone_of(snapshot: Option<&ChangeRequestSnapshot>) -> ChangeRequestTone {
    let Some(s) = snapshot else {
        return ChangeRequestTone::Unknown;
    };
    match s.state {
        ChangeRequestState::Merged => return ChangeRequestTone::Merged,
        ChangeRequestState::Closed => return ChangeRequestTone::Closed,
        ChangeRequestState::Open => {}
    }
    if s.draft {
        return ChangeRequestTone::Draft;
    }
    if s.checks_rollup == ChecksRollup::Failure
        || s.review_decision == ReviewDecision::ChangesRequested
        || s.mergeability == Mergeability::Conflicting
    {
        return ChangeRequestTone::Blocked;
    }
    ChangeRequestTone::Open
}

/// Count listed checks by outcome.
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

/// Summarize checks from the host's combined outcome.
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

/// Pick the flag a collapsed card names.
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

pub fn needs_attention(entry: &ForgePanelChangeRequest) -> bool {
    tone_of(entry.snapshot.as_ref()) == ChangeRequestTone::Blocked
}

pub fn default_expanded(entries: &[ForgePanelChangeRequest]) -> std::collections::HashSet<String> {
    entries
        .iter()
        .take(usize::from(entries.len() == 1))
        .map(|entry| entry.url.clone())
        .collect()
}

pub fn number_of(url: &str, reference_number: Option<u64>) -> Option<u64> {
    if let Some(number) = reference_number {
        return Some(number);
    }
    let re = Regex::new(r"/(\d+)/?(?:[?#].*)?$").expect("number regex");
    re.captures(url)?.get(1)?.as_str().parse().ok()
}

pub fn check_duration(check: &ChangeRequestCheck) -> Option<u64> {
    let started = DateTime::parse_from_rfc3339(check.started_at.as_deref()?)
        .ok()?
        .timestamp_millis();
    let completed = DateTime::parse_from_rfc3339(check.completed_at.as_deref()?)
        .ok()?
        .timestamp_millis();
    (completed >= started).then_some((completed - started) as u64)
}

pub trait ChangesPanelStateLike {
    fn checkout(&self) -> &ForgeCheckoutState;
    fn change_requests(&self) -> &[ForgePanelChangeRequest];
}

/// Find the open change request whose head is the checked-out branch.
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
