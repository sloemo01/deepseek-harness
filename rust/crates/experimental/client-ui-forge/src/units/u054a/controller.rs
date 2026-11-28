//! Core state and decision logic of the forge panel Host controller.
//!
//! Mirrors `ForgePanelController` of `packages/experimental/client-ui-forge/src/index.ts`:
//! binding resolution, staged review-conversation change requests, review-revision
//! tracking, cache amendment on review changes, cache key/version formats, worktree
//! state gates, and branch-name refusal. Async host interaction (polling, streaming,
//! git execution) binds these decisions through the traits of the embedding runtime;
//! every error code and message here is wire-visible and part of the contract.

use std::collections::HashMap;

use crate::units::u044::branch_name::branch_name_problem;
use crate::units::u044::types::{
    ChangeRequestKey, ChangeRequestRef, ChangeRequestResult, ChangeRequestReviewer,
    ChangeRequestSnapshot, ChangeRequestUpdate, ForgeReviewChange, ForgeReviewRequest,
    ForgeReviewWrite, ForgeSessionWorktree, ForgeViewedFiles, ForgeViewedState, ForgeWorktreeState,
    SessionId,
};

use super::errors::RemoteError;
use super::validation::{valid_reviewers, validate_review_request, validate_review_write};

/**
 * The stable memory key of a change request, lowercased as the TypeScript
 * `changeRequestKey` composes it: `forge:host/owner/name#number`.
 */
pub fn change_request_key(reference: &ChangeRequestRef) -> ChangeRequestKey {
    let repository = &reference.repository;
    format!(
        "{}:{}/{}#{}",
        repository.forge,
        repository.host,
        format!("{}/{}", repository.owner, repository.name),
        reference.number
    )
    .to_lowercase()
}

/// A change request a read or action addresses, with its latest polling result.
pub struct ChangeRequestTarget {
    pub reference: ChangeRequestRef,
    pub update: Option<ChangeRequestUpdate>,
}

impl ChangeRequestTarget {
    /// The snapshot the latest update read, when it read one.
    pub fn snapshot(&self) -> Option<&ChangeRequestSnapshot> {
        match self.update.as_ref().map(|update| &update.result) {
            Some(ChangeRequestResult::Snapshot { snapshot }) => Some(snapshot),
            _ => None,
        }
    }
}

/// The change request a review page URL names, or the refusal it throws.
pub fn unrecognized_url_error() -> RemoteError {
    RemoteError::new(
        "forgePanel/unrecognized-url",
        "No provider serves this change request URL",
    )
}

/// The refusal of reads and actions addressing a binding the Session does not show.
pub fn not_bound_error() -> RemoteError {
    RemoteError::new(
        "forgePanel/not-bound",
        "The change request is not bound to this Session or no provider serves it",
    )
}

/**
 * Resolve the change request a review page URL names: `forgePanel/unrecognized-url`
 * when no provider serves the URL.
 */
pub fn served(
    reference: Option<ChangeRequestRef>,
    latest: Option<ChangeRequestUpdate>,
) -> Result<ChangeRequestTarget, RemoteError> {
    match reference {
        Some(reference) => Ok(ChangeRequestTarget {
            reference,
            update: latest,
        }),
        None => Err(unrecognized_url_error()),
    }
}

/**
 * Resolve a visible binding of the Session that a provider serves, which actions
 * and reads are limited to.
 */
pub fn bound<'a>(
    entries: &'a [(String, Option<ChangeRequestRef>)],
    url: &str,
) -> Result<(usize, &'a ChangeRequestRef), RemoteError> {
    for (index, (candidate, reference)) in entries.iter().enumerate() {
        if candidate == url {
            return match reference {
                Some(reference) => Ok((index, reference)),
                None => Err(not_bound_error()),
            };
        }
    }
    Err(not_bound_error())
}

/**
 * The change requests a review conversation's draft quotes, per Session, bound
 * once its first message enters the inbox. A change request staged for a Session
 * that is disposed before its next message is never bound.
 */
#[derive(Default)]
pub struct StagedBindings {
    staged: HashMap<SessionId, String>,
}

impl StagedBindings {
    pub fn stage(&mut self, session: SessionId, url: String) {
        self.staged.insert(session, url);
    }

    /// Forget the staged draft of a disposed Session.
    pub fn session_disposed(&mut self, session: &SessionId) {
        self.staged.remove(session);
    }

    /**
     * The URL to bind once the Session's message enters its inbox, or None when
     * nothing was staged. A provider withdrawn since the draft was staged leaves
     * the message unbound: the caller passes `recognized: false` then.
     */
    pub fn take_for_inbox(
        &mut self,
        session: &SessionId,
        recognized: impl Fn(&str) -> bool,
    ) -> Option<String> {
        let url = self.staged.remove(session)?;
        if recognized(&url) { Some(url) } else { None }
    }
}

/**
 * Review changes `forge/review-changed` announced per change request, which each
 * panel entry reports as its `reviewRevision`.
 */
#[derive(Default)]
pub struct ReviewRevisions {
    revisions: HashMap<ChangeRequestKey, u64>,
}

impl ReviewRevisions {
    pub fn of(&self, key: &ChangeRequestKey) -> u64 {
        self.revisions.get(key).copied().unwrap_or(0)
    }

    fn bump(&mut self, key: &ChangeRequestKey) {
        let next = self.of(key) + 1;
        self.revisions.insert(key.clone(), next);
    }
}

/// What a review change does to the kept reads, as `reviewChanged` applies it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReviewCacheEffect {
    /// A saved viewed mark replaces the kept state of its file at the change's head.
    AmendViewed {
        key: ChangeRequestKey,
        head_sha: String,
        path: String,
        viewed: bool,
    },
    /// Any other change drops the kept threads.
    DropThreads { key: ChangeRequestKey },
}

/**
 * Apply one announced review change: the cache effect, the bumped revision, and
 * the keys of the review-page followers that must publish again. Returns the
 * effect for the caller's caches, which own the stored threads and viewed marks.
 */
pub fn review_changed(
    revisions: &mut ReviewRevisions,
    reference: &ChangeRequestRef,
    change: &ForgeReviewChange,
) -> ReviewCacheEffect {
    let key = change_request_key(reference);
    let effect = match change {
        ForgeReviewChange::Viewed {
            path,
            viewed,
            head_sha,
        } => ReviewCacheEffect::AmendViewed {
            key,
            head_sha: head_sha.clone(),
            path: path.clone(),
            viewed: *viewed,
        },
        ForgeReviewChange::Write { .. } | ForgeReviewChange::Submit { .. } => {
            ReviewCacheEffect::DropThreads { key }
        }
    };
    let key = match &effect {
        ReviewCacheEffect::AmendViewed { key, .. } => key.clone(),
        ReviewCacheEffect::DropThreads { key } => key.clone(),
    };
    revisions.bump(&key);
    effect
}

/**
 * The viewed-marks amendment of a saved mark: the file's state is replaced only
 * when the kept marks name the file, as a host lists a mark for every changed file.
 */
pub fn amend_viewed(marks: &ForgeViewedFiles, path: &str, viewed: bool) -> ForgeViewedFiles {
    if !marks.files.contains_key(path) {
        return marks.clone();
    }
    let mut files = marks.files.clone();
    files.insert(
        path.to_string(),
        if viewed {
            ForgeViewedState::Viewed
        } else {
            ForgeViewedState::Unviewed
        },
    );
    ForgeViewedFiles {
        files,
        ..marks.clone()
    }
}

/**
 * The version under which the files of a change request at one head and base
 * branch are kept: `JSON.stringify([headSha, baseBranch])`.
 */
pub fn head_files_version(head_sha: &str, base_branch: &str) -> String {
    serde_json::json!([head_sha, base_branch]).to_string()
}

/**
 * The version under which review threads at one head and update time are kept:
 * `JSON.stringify([headSha, updatedAt])`.
 */
pub fn threads_version(head_sha: &str, updated_at: &str) -> String {
    serde_json::json!([head_sha, updated_at]).to_string()
}

/**
 * The memory key of a lens result: the subject key, the version of the files,
 * the lens identity, and the lens version, as `JSON.stringify` composes them.
 */
pub fn lens_result_key(subject_key: &str, version: &str, lens: &str, lens_version: &str) -> String {
    serde_json::json!([subject_key, version, lens, lens_version]).to_string()
}

/// The subject key of a local lens request: `JSON.stringify(['local', sessionId, scope])`.
pub fn local_lens_key(session: &SessionId, scope_json: &str) -> String {
    serde_json::json!([
        "local",
        session,
        serde_json::from_str::<serde_json::Value>(scope_json).unwrap_or(serde_json::Value::Null)
    ])
    .to_string()
}

/// The subject key of a change-request lens request.
pub fn change_lens_key(
    key: &ChangeRequestKey,
    new_commit: &str,
    commits_json: Option<&str>,
) -> String {
    let commits = commits_json
        .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
        .unwrap_or(serde_json::Value::Null);
    serde_json::json!(["change", key, new_commit, commits]).to_string()
}

/**
 * Validate a review publication before the host sees it, then run `publish`.
 * The kept threads of the change request are dropped once the host answers,
 * whether the answer confirms or fails the publication.
 */
pub fn publish_review_pipeline<T>(
    request: &ForgeReviewRequest,
    publish: impl FnOnce() -> T,
) -> Result<T, &'static str> {
    validate_review_request(request)?;
    Ok(publish())
}

/**
 * Validate a review write before the host sees it. Empty reviewer lists and
 * blank logins are refused with the plain error the TypeScript throws.
 */
pub fn write_threads_pipeline<T>(
    write: &ForgeReviewWrite,
    write_review: impl FnOnce() -> T,
) -> Result<T, &'static str> {
    validate_review_write(write)?;
    Ok(write_review())
}

/// Refuse a reviewer list with no reviewer or a blank login, as `askReviews` does.
pub fn validate_asked_reviewers(reviewers: &[ChangeRequestReviewer]) -> Result<(), &'static str> {
    if valid_reviewers(reviewers) {
        Ok(())
    } else {
        Err("Invalid reviewers")
    }
}

/// The state gates a worktree mutation passes before it runs.
pub enum WorktreeGate {
    /// No worktree service is mounted.
    Unavailable,
    /// The Session has started, so its worktree can no longer change.
    Started,
    /// The worktree is being created.
    Busy,
    /// The state may still change.
    Open,
}

impl WorktreeGate {
    /// The Remote error of a closed gate, or None of an open one.
    pub fn error(&self) -> Option<RemoteError> {
        match self {
            Self::Unavailable => Some(RemoteError::new(
                "forgePanel/worktrees-unavailable",
                "No worktree service is mounted",
            )),
            Self::Started => Some(RemoteError::new(
                "forgePanel/session-started",
                "The Session has started, so its worktree can no longer change",
            )),
            Self::Busy => Some(RemoteError::new(
                "forgePanel/session-busy",
                "The worktree is being created",
            )),
            Self::Open => None,
        }
    }
}

/**
 * The worktree state gate of `changeableWorktree`: no turn started, nothing
 * created, and no attempt running.
 */
pub fn changeable_worktree(state: &ForgeWorktreeState, creation_running: bool) -> WorktreeGate {
    if state.locked || state.created.is_some() {
        return WorktreeGate::Started;
    }
    // A creation records its worktree only for the request it started from.
    if creation_running {
        return WorktreeGate::Busy;
    }
    WorktreeGate::Open
}

/**
 * The gate of `editableWorktree`, which first requires the worktree service.
 */
pub fn editable_worktree(
    state: &ForgeWorktreeState,
    creation_running: bool,
    worktrees_mounted: bool,
) -> WorktreeGate {
    if !worktrees_mounted {
        return WorktreeGate::Unavailable;
    }
    changeable_worktree(state, creation_running)
}

/**
 * The created worktree of a Session, or `forgePanel/no-worktree` without one.
 */
pub fn created_worktree(state: &ForgeWorktreeState) -> Result<&ForgeSessionWorktree, RemoteError> {
    state.created.as_ref().ok_or_else(|| {
        RemoteError::new(
            "forgePanel/no-worktree",
            "The Session has no created worktree",
        )
    })
}

/**
 * Refuse a new branch name that breaks a branch-name rule or names a local
 * branch of the Session's checkout.
 */
pub fn check_branch_name(name: &str, exists_locally: bool) -> Result<(), RemoteError> {
    if branch_name_problem(name).is_some() {
        return Err(RemoteError::new(
            "forgePanel/invalid-name",
            "The new branch name is invalid",
        ));
    }
    if exists_locally {
        return Err(RemoteError::new(
            "forgePanel/branch-exists",
            format!("A local branch named {name} exists"),
        ));
    }
    Ok(())
}

/**
 * The worktree-request verdict the client distinguishes, mapped from the error
 * code as `requestWorktree` in mount.ts reads it: a refused branch name goes
 * back to the naming dialog, any other failure to a toast.
 */
pub fn worktree_request_verdict(code: &str) -> &'static str {
    match code {
        "forgePanel/branch-exists" => "branch-exists",
        "forgePanel/invalid-name" => "invalid-name",
        _ => "failed",
    }
}

/// The error of a maintenance task the Agent refuses while it has other work.
pub fn session_busy_error(reason: &'static str) -> RemoteError {
    RemoteError::new("forgePanel/session-busy", reason)
}

/// The refusal of reads whose checkout is not inside Git.
pub fn not_a_checkout_error() -> RemoteError {
    RemoteError::new(
        "forgePanel/not-a-checkout",
        "The Session's directory is not inside a Git checkout",
    )
}

/// The refusal of a diff or review read before the change request's status was read.
pub fn status_unread_error(review: bool) -> RemoteError {
    if review {
        RemoteError::new(
            "forgePanel/review-failed",
            "The change request status has not been read yet",
        )
    } else {
        RemoteError::new(
            "forgePanel/diff-failed",
            "The change request status has not been read yet",
        )
    }
}

/// The refusal of a read at a head the change request moved past.
pub fn stale_head_error(message: impl Into<String>) -> RemoteError {
    RemoteError::new("forgePanel/stale-head", message.into())
}

/**
 * Guard a threads read at the head of the latest status, as `readThreads` does
 * before it consults memory or the host.
 */
pub fn guard_threads_head<'a>(
    target: &'a ChangeRequestTarget,
    head_sha: &str,
) -> Result<&'a ChangeRequestSnapshot, RemoteError> {
    let snapshot = target.snapshot().ok_or_else(|| status_unread_error(true))?;
    if snapshot.head_sha != head_sha {
        return Err(stale_head_error(format!(
            "The change request head moved from {head_sha} to {}",
            snapshot.head_sha
        )));
    }
    Ok(snapshot)
}

/**
 * Guard a diff read at the head of the latest status, as `readDiff` does: the
 * status must have been read.
 */
pub fn guard_diff_status(
    target: &ChangeRequestTarget,
) -> Result<&ChangeRequestSnapshot, RemoteError> {
    target.snapshot().ok_or_else(|| status_unread_error(false))
}

/**
 * Guard a checks read: the snapshot the host lists must be at the head the user
 * saw, or the change request is polled again.
 */
pub fn guard_checks_head(result_head: &str, head_sha: &str) -> Result<(), RemoteError> {
    if result_head != head_sha {
        return Err(stale_head_error(
            "The change request head changed; refresh its status",
        ));
    }
    Ok(())
}

/**
 * The frame a `reviewChangeRequest` stream publishes: the URL, the ref, the
 * forge description, the latest update and snapshot, and the review revision.
 */
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewChangeRequestFrame {
    pub url: String,
    pub forge: Option<String>,
    pub has_update: bool,
    pub has_snapshot: bool,
    pub review_revision: u64,
}

/// Compose the frame the stream emits on each publication.
pub fn review_frame_of(
    url: &str,
    target: &ChangeRequestTarget,
    forge: Option<String>,
    revisions: &ReviewRevisions,
) -> ReviewChangeRequestFrame {
    let key = change_request_key(&target.reference);
    ReviewChangeRequestFrame {
        url: url.to_string(),
        forge,
        has_update: target.update.is_some(),
        has_snapshot: target.snapshot().is_some(),
        review_revision: revisions.of(&key),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::ForgeRepository;

    fn reference() -> ChangeRequestRef {
        ChangeRequestRef {
            repository: ForgeRepository {
                forge: "github".into(),
                host: "GitHub.com".into(),
                owner: "Owner".into(),
                name: "Repo".into(),
            },
            number: 42,
        }
    }

    #[test]
    fn key_is_lowercased_and_composed() {
        assert_eq!(
            change_request_key(&reference()),
            "github:github.com/owner/repo#42"
        );
    }

    #[test]
    fn served_and_bound_refusals() {
        assert_eq!(
            served(None, None).unwrap_err().code,
            "forgePanel/unrecognized-url"
        );
        let entries = vec![("https://x".to_string(), Some(reference()))];
        assert!(bound(&entries, "https://x").is_ok());
        assert_eq!(
            bound(&entries, "https://y").unwrap_err().code,
            "forgePanel/not-bound"
        );
        let unserved = vec![("https://x".to_string(), None)];
        assert_eq!(
            bound(&unserved, "https://x").unwrap_err().code,
            "forgePanel/not-bound"
        );
    }

    #[test]
    fn staged_binding_lifecycle() {
        let mut staged = StagedBindings::default();
        staged.stage("s1".into(), "https://x".into());
        assert_eq!(
            staged.take_for_inbox(&"s1".into(), |_| true),
            Some("https://x".into())
        );
        assert_eq!(staged.take_for_inbox(&"s1".into(), |_| true), None);
        staged.stage("s1".into(), "https://y".into());
        assert_eq!(staged.take_for_inbox(&"s1".into(), |_| false), None);
        staged.stage("s2".into(), "https://z".into());
        staged.session_disposed(&"s2".into());
        assert_eq!(staged.take_for_inbox(&"s2".into(), |_| true), None);
    }

    #[test]
    fn review_change_bumps_revision_and_effects() {
        let mut revisions = ReviewRevisions::default();
        let effect = review_changed(
            &mut revisions,
            &reference(),
            &ForgeReviewChange::Viewed {
                path: "a.rs".into(),
                viewed: true,
                head_sha: "h".into(),
            },
        );
        assert!(matches!(effect, ReviewCacheEffect::AmendViewed { .. }));
        let key = change_request_key(&reference());
        assert_eq!(revisions.of(&key), 1);
        let effect = review_changed(
            &mut revisions,
            &reference(),
            &ForgeReviewChange::Submit {
                head_sha: "h".into(),
            },
        );
        assert!(matches!(effect, ReviewCacheEffect::DropThreads { .. }));
        assert_eq!(revisions.of(&key), 2);
    }

    #[test]
    fn amend_viewed_replaces_only_listed_files() {
        let mut files = HashMap::new();
        files.insert("a.rs".to_string(), ForgeViewedState::Unviewed);
        let marks = ForgeViewedFiles {
            head_sha: "h".into(),
            files,
            truncated: false,
        };
        let amended = amend_viewed(&marks, "a.rs", true);
        assert_eq!(amended.files["a.rs"], ForgeViewedState::Viewed);
        let untouched = amend_viewed(&marks, "b.rs", true);
        assert!(!untouched.files.contains_key("b.rs"));
    }

    #[test]
    fn versions_match_json_stringify() {
        assert_eq!(head_files_version("abc", "main"), "[\"abc\",\"main\"]");
        assert_eq!(
            threads_version("abc", "2024-01-01T00:00:00Z"),
            "[\"abc\",\"2024-01-01T00:00:00Z\"]"
        );
        assert_eq!(
            lens_result_key("k", "v", "lens", "1"),
            "[\"k\",\"v\",\"lens\",\"1\"]"
        );
    }

    #[test]
    fn worktree_gates() {
        let state = ForgeWorktreeState::initial(None);
        assert!(matches!(
            changeable_worktree(&state, false),
            WorktreeGate::Open
        ));
        assert!(matches!(
            changeable_worktree(&state, true),
            WorktreeGate::Busy
        ));
        assert_eq!(
            WorktreeGate::Busy.error().unwrap().message,
            "The worktree is being created"
        );
        let mut locked = ForgeWorktreeState::initial(None);
        locked.locked = true;
        assert!(matches!(
            changeable_worktree(&locked, false),
            WorktreeGate::Started
        ));
        assert!(matches!(
            editable_worktree(&state, false, false),
            WorktreeGate::Unavailable
        ));
        assert!(created_worktree(&state).is_err());
    }

    #[test]
    fn branch_name_refusals() {
        assert!(check_branch_name("feature/x", false).is_ok());
        assert_eq!(
            check_branch_name("-bad", false).unwrap_err().code,
            "forgePanel/invalid-name"
        );
        let err = check_branch_name("main", true).unwrap_err();
        assert_eq!(err.code, "forgePanel/branch-exists");
        assert_eq!(err.message, "A local branch named main exists");
    }

    #[test]
    fn verdict_mapping() {
        assert_eq!(
            worktree_request_verdict("forgePanel/branch-exists"),
            "branch-exists"
        );
        assert_eq!(
            worktree_request_verdict("forgePanel/invalid-name"),
            "invalid-name"
        );
        assert_eq!(worktree_request_verdict("forgePanel/other"), "failed");
    }
}
