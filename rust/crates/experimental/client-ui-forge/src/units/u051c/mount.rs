//! Client mount logic of the forge panel.
//!
//! Port of the platform-neutral decision logic of
//! `packages/experimental/client-ui-forge/src/client/mount.ts`: the injected
//! services, the worktree row constants, the toast mapping of settled Remote
//! results, the stale-refresh gate, quote numbering, and the archive-cleanup
//! notice decision. Slot registration and GPUI mounting bind these decisions in
//! the render adapters.

use std::collections::HashMap;

/// Services required before the Remote contribution mounts, in declaration order.
pub const INJECT: [&str; 10] = [
    "remote",
    "slots",
    "locale",
    "sidebarRightTabs",
    "sidebarRight",
    "sessions",
    "configForms",
    "remoteAccess",
    "workspaces",
    "uiWorkspace",
];

/// The worktree row of the Forge bundle, whose Plugins page carries the archive cleanup switch.
pub const WORKTREE_ROW_KEY: &str = "@deepseek-ai/dsh-experimental-forge-bundle#worktree";

/// The Loader entry id the worktree service's settings namespace follows.
pub const WORKTREE_NS: &str = "worktree";

/**
 * Least time between automatic revisits of one Session, which run when the
 * Session panel opens and when the window regains focus; repeated focus changes
 * then cost one checkout inspection.
 */
pub const AUTO_REFRESH_MIN_MS: u64 = 10_000;

/// The locale namespace of the forge panel dictionaries.
pub const NS: &str = "forge-panel";

/// A Remote result as the client's `$mount` reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RemoteOutcome {
    Ok,
    Failed { code: String },
}

/**
 * Settle a Remote result into a toast decision: the key of the failure notice,
 * or None when the result is ok. A code the caller overrides wins over the
 * fallback key, as `settled` in mount.ts maps `codes[result.error.code] ?? failure`.
 */
pub fn settled_notice<'a>(
    outcome: &RemoteOutcome,
    failure: &'a str,
    codes: &HashMap<&str, &'a str>,
) -> Option<&'a str> {
    match outcome {
        RemoteOutcome::Ok => None,
        RemoteOutcome::Failed { code } => {
            Some(codes.get(code.as_str()).copied().unwrap_or(failure))
        }
    }
}

/**
 * How toasts name a change request: its number, else its title, else its URL.
 * `number_text` is the locale-formatted `#<number>` text when a number is known.
 */
pub fn name_of<'a>(number_text: Option<String>, title: Option<&'a str>, url: &'a str) -> String {
    if let Some(number) = number_text {
        return number;
    }
    if let Some(title) = title {
        return title.to_string();
    }
    url.to_string()
}

/**
 * Revisit the Session's panel on the Host unless an automatic revisit of this
 * Session ran within `AUTO_REFRESH_MIN_MS`. A refresh asked for before the Host
 * follows the panel is deferred to the first state.
 */
pub struct RefreshGate {
    refreshed_at: Option<u64>,
    deferred: bool,
}

impl Default for RefreshGate {
    fn default() -> Self {
        Self::new()
    }
}

impl RefreshGate {
    pub fn new() -> Self {
        Self {
            refreshed_at: None,
            deferred: false,
        }
    }

    /**
     * Decide what a refresh request does. `followed` is whether the panel
     * stream already published a state. Returns whether the Host's `revisit`
     * runs now.
     */
    pub fn refresh_if_stale(&mut self, followed: bool, now: u64) -> bool {
        if !followed {
            self.deferred = true;
            return false;
        }
        if let Some(at) = self.refreshed_at {
            if now.saturating_sub(at) < AUTO_REFRESH_MIN_MS {
                return false;
            }
        }
        self.refreshed_at = Some(now);
        true
    }

    /// Whether the first arrived state runs the deferred refresh once.
    pub fn take_deferred(&mut self) -> bool {
        let deferred = self.deferred;
        self.deferred = false;
        deferred
    }
}

/// The heading pattern of a review-comment quote already in the draft.
pub const USER_COMMENT_HEADING: &str = r"(?:^|\n)(?:> )?## User Comment (\d+)";
/// The heading pattern of a review-thread quote already in the draft.
pub const REVIEW_THREAD_HEADING: &str = r"(?:^|\n)(?:> )?## Review Thread (\d+)";

/**
 * The index the next quote of a heading carries: one more than the largest
 * index already in the draft, or 1 without any.
 */
pub fn next_quote_index(draft: &str, heading_pattern: &str) -> u64 {
    let pattern = regex::Regex::new(heading_pattern).unwrap();
    let mut largest = 0u64;
    for captures in pattern.captures_iter(draft) {
        if let Some(number) = captures.get(1).and_then(|m| m.as_str().parse::<u64>().ok()) {
            largest = largest.max(number);
        }
    }
    largest + 1
}

/// The worktree-cleanup status a `workspace/archive-notice` answer reports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveCleanup {
    /// Cleanup runs; the panel watches its completion.
    Scheduled,
    /// Cleanup failed; the notice is a warning.
    Failed,
    /// Anything else keeps the fallback notice.
    Other,
}

/// The notice of one cleanup answer, as the archive-notice listener picks it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveNotice {
    /// `toast.archiveCleanupScheduled` with a success tone; completion is watched.
    ScheduledSuccess,
    /// `toast.archiveCleanupFailed` with a warning tone.
    FailedWarning,
    /// The fallback notice of the listeners before.
    Fallback,
}

/**
 * Pick the archive notice of a worktree-cleanup answer: a scheduled cleanup
 * reports success and is followed up, a failed one warns, anything else keeps
 * the fallback.
 */
pub fn archive_notice_of(status: ArchiveCleanup) -> ArchiveNotice {
    match status {
        ArchiveCleanup::Scheduled => ArchiveNotice::ScheduledSuccess,
        ArchiveCleanup::Failed => ArchiveNotice::FailedWarning,
        ArchiveCleanup::Other => ArchiveNotice::Fallback,
    }
}

/**
 * The followup event of a completed cleanup: `workspace/archive-followup-failed`
 * when it failed, `workspace/archive-followup-settled` when the worktree was
 * retained, nothing otherwise.
 */
pub fn archive_followup_of(status: &str) -> Option<&'static str> {
    match status {
        "failed" => Some("workspace/archive-followup-failed"),
        "retained" => Some("workspace/archive-followup-settled"),
        _ => None,
    }
}

/**
 * The toast key an action reports, mapped as `actionReporter` composes it: the
 * done key on success; the stale key when the head moved and the action checks
 * it; `toast.actionUnknown` when the host did not confirm the outcome; the
 * failure key otherwise. The boolean is whether the action succeeded.
 */
pub fn action_toast<'a>(outcome: &RemoteOutcome, keys: &ActionToastKeys<'a>) -> (&'a str, bool) {
    match outcome {
        RemoteOutcome::Ok => (keys.done, true),
        RemoteOutcome::Failed { code } => {
            if code == "forgePanel/stale-head" && keys.stale.is_some() {
                (keys.stale.unwrap(), false)
            } else if code == "forgePanel/action-unknown" {
                ("toast.actionUnknown", false)
            } else {
                (keys.failed, false)
            }
        }
    }
}

/// The toast keys one change-request action reports with.
pub struct ActionToastKeys<'a> {
    pub done: &'a str,
    pub stale: Option<&'a str>,
    pub failed: &'a str,
}

/** The keys `markReady` reports with. */
pub const MARK_READY_KEYS: ActionToastKeys<'static> = ActionToastKeys {
    done: "toast.markedReady",
    stale: None,
    failed: "toast.markReadyFailed",
};

/** The keys `merge` reports with. */
pub const MERGE_KEYS: ActionToastKeys<'static> = ActionToastKeys {
    done: "toast.merged",
    stale: Some("toast.mergeStale"),
    failed: "toast.mergeFailed",
};

/** The keys `rerunChecks` reports with. */
pub const RERUN_KEYS: ActionToastKeys<'static> = ActionToastKeys {
    done: "toast.rerunRequested",
    stale: Some("toast.rerunStale"),
    failed: "toast.rerunFailed",
};

/** The keys `requestReviews` reports with. */
pub const REQUEST_REVIEWS_KEYS: ActionToastKeys<'static> = ActionToastKeys {
    done: "toast.reviewRequested",
    stale: None,
    failed: "toast.reviewRequestFailed",
};

/** The keys `updateBranch` reports with. */
pub const UPDATE_BRANCH_KEYS: ActionToastKeys<'static> = ActionToastKeys {
    done: "toast.branchUpdated",
    stale: Some("toast.branchUpdateStale"),
    failed: "toast.branchUpdateFailed",
};

/// The keys `settled` overrides for worktree requests: a started Session reports its own toast.
pub fn worktree_settled_codes() -> HashMap<&'static str, &'static str> {
    HashMap::from([("forgePanel/session-started", "toast.worktreeStarted")])
}

/**
 * The sign-in command an unauthenticated host names in the review page's
 * section failure, as `SectionFailure` composes it: GitHub hosts suggest `gh`.
 */
pub fn sign_in_command(forge: &str, host: &str) -> Option<String> {
    if forge == "github" {
        Some(format!("gh auth login --hostname {host}"))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settled_notice_prefers_code_overrides() {
        let codes = HashMap::from([("forgePanel/session-started", "toast.worktreeStarted")]);
        assert_eq!(
            settled_notice(&RemoteOutcome::Ok, "toast.worktreeFailed", &codes),
            None
        );
        assert_eq!(
            settled_notice(
                &RemoteOutcome::Failed {
                    code: "forgePanel/session-started".into()
                },
                "toast.worktreeFailed",
                &codes
            ),
            Some("toast.worktreeStarted")
        );
        assert_eq!(
            settled_notice(
                &RemoteOutcome::Failed {
                    code: "forgePanel/other".into()
                },
                "toast.worktreeFailed",
                &codes
            ),
            Some("toast.worktreeFailed")
        );
    }

    #[test]
    fn refresh_gate_defers_before_first_state() {
        let mut gate = RefreshGate::new();
        assert!(!gate.refresh_if_stale(false, 1_000));
        assert!(gate.take_deferred());
        assert!(!gate.take_deferred());
    }

    #[test]
    fn refresh_gate_throttles_repeated_focus_changes() {
        let mut gate = RefreshGate::new();
        assert!(gate.refresh_if_stale(true, 10_000));
        assert!(!gate.refresh_if_stale(true, 19_999));
        assert!(gate.refresh_if_stale(true, 20_000));
    }

    #[test]
    fn quote_index_follows_largest_existing() {
        assert_eq!(next_quote_index("", USER_COMMENT_HEADING), 1);
        assert_eq!(
            next_quote_index("## User Comment 2\nbody", USER_COMMENT_HEADING),
            3
        );
        assert_eq!(
            next_quote_index(
                "## User Comment 1\n## User Comment 4\n",
                USER_COMMENT_HEADING
            ),
            5
        );
        assert_eq!(
            next_quote_index("> ## Review Thread 7", REVIEW_THREAD_HEADING),
            8
        );
        assert_eq!(
            next_quote_index("## User Comment 3", REVIEW_THREAD_HEADING),
            1
        );
    }

    #[test]
    fn archive_notice_mapping() {
        assert_eq!(
            archive_notice_of(ArchiveCleanup::Scheduled),
            ArchiveNotice::ScheduledSuccess
        );
        assert_eq!(
            archive_notice_of(ArchiveCleanup::Failed),
            ArchiveNotice::FailedWarning
        );
        assert_eq!(
            archive_notice_of(ArchiveCleanup::Other),
            ArchiveNotice::Fallback
        );
        assert_eq!(
            archive_followup_of("failed"),
            Some("workspace/archive-followup-failed")
        );
        assert_eq!(
            archive_followup_of("retained"),
            Some("workspace/archive-followup-settled")
        );
        assert_eq!(archive_followup_of("done"), None);
    }

    #[test]
    fn action_toast_keys() {
        assert_eq!(
            action_toast(&RemoteOutcome::Ok, &MERGE_KEYS),
            ("toast.merged", true)
        );
        assert_eq!(
            action_toast(
                &RemoteOutcome::Failed {
                    code: "forgePanel/stale-head".into()
                },
                &MERGE_KEYS
            ),
            ("toast.mergeStale", false)
        );
        assert_eq!(
            action_toast(
                &RemoteOutcome::Failed {
                    code: "forgePanel/stale-head".into()
                },
                &MARK_READY_KEYS
            ),
            ("toast.markReadyFailed", false)
        );
        assert_eq!(
            action_toast(
                &RemoteOutcome::Failed {
                    code: "forgePanel/action-failed".into()
                },
                &RERUN_KEYS
            ),
            ("toast.rerunFailed", false)
        );
    }

    #[test]
    fn sign_in_command_only_for_github() {
        assert_eq!(
            sign_in_command("github", "github.example.com"),
            Some("gh auth login --hostname github.example.com".into())
        );
        assert_eq!(sign_in_command("gitlab", "gitlab.com"), None);
    }

    #[test]
    fn name_of_prefers_number_then_title_then_url() {
        assert_eq!(name_of(Some("#3".into()), Some("title"), "url"), "#3");
        assert_eq!(name_of(None, Some("title"), "url"), "title");
        assert_eq!(name_of(None, None, "url"), "url");
    }
}
