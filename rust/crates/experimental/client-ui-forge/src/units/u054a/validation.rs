//! Input and configuration validation of the forge panel controller.
//!
//! Mirrors `isCommit`, `validComment`, `validWrite`, the reviewer check, and the
//! constructor's `Config` validation of
//! `packages/experimental/client-ui-forge/src/index.ts`, whose refusal texts are
//! wire- or log-visible and therefore part of the behavior contract.

use crate::units::u044::branch_name::branch_name_problem;
use crate::units::u044::types::{
    ChangeRequestReviewer, Config, ForgeLineComment, ForgeReviewEvent, ForgeReviewRequest,
    ForgeReviewRequestKind, ForgeReviewWrite, ForgeReviewWriteKind,
};

use super::errors::MAX_TIMER_DELAY_MS;

/**
 * Whether a value names a full commit object name: 40 or 64 hexadecimal digits.
 */
pub fn is_commit(value: &str) -> bool {
    fn hex_digits(value: &str, count: usize) -> bool {
        value.len() == count && value.bytes().all(|b| b.is_ascii_hexdigit())
    }
    hex_digits(value, 40) || hex_digits(value, 64)
}

/**
 * Whether a line comment from the client names a path, consecutive positive
 * lines, and text.
 */
pub fn valid_comment(comment: &ForgeLineComment) -> bool {
    !comment.path.is_empty()
        && !comment.body.trim().is_empty()
        && comment.start_line >= 1
        && comment.end_line >= comment.start_line
}

/**
 * Whether a review write from the client names its target and carries text
 * where the write needs it.
 */
pub fn valid_write(write: &ForgeReviewWrite) -> bool {
    match &write.kind {
        ForgeReviewWriteKind::Reply { thread, body, .. } => {
            !thread.is_empty() && !body.trim().is_empty()
        }
        ForgeReviewWriteKind::Resolve { thread, .. } => !thread.is_empty(),
        ForgeReviewWriteKind::EditComment { comment, body } => {
            !comment.is_empty() && !body.trim().is_empty()
        }
        ForgeReviewWriteKind::DeleteComment { comment } => !comment.is_empty(),
        ForgeReviewWriteKind::AddPending { comment } => valid_comment(comment),
        ForgeReviewWriteKind::SubmitPending {
            review,
            event,
            body,
        } => {
            !review.is_empty()
                && (*event != ForgeReviewEvent::RequestChanges || !body.trim().is_empty())
        }
        ForgeReviewWriteKind::DiscardPending { review } => !review.is_empty(),
    }
}

/**
 * Validate a review request the way `publishReview` does before the host sees
 * it: a full commit object name, valid line comments, and no empty explicit
 * review. Returns the plain-error text the TypeScript `Error` carries.
 */
pub fn validate_review_request(request: &ForgeReviewRequest) -> Result<(), &'static str> {
    if !is_commit(&request.head_sha) {
        return Err("Invalid review commit");
    }
    let comments: &[ForgeLineComment] = match &request.kind {
        ForgeReviewRequestKind::Comment { comment } => std::slice::from_ref(comment),
        ForgeReviewRequestKind::Review { comments, .. } => comments,
    };
    if !comments.iter().all(valid_comment) {
        return Err("Invalid review comment");
    }
    if let ForgeReviewRequestKind::Review { event, body, .. } = &request.kind {
        if *event != ForgeReviewEvent::Approve && body.trim().is_empty() && comments.is_empty() {
            return Err("Empty review");
        }
    }
    Ok(())
}

/**
 * Validate a review write the way `writeThreads` does before the host sees it.
 */
pub fn validate_review_write(write: &ForgeReviewWrite) -> Result<(), &'static str> {
    if !is_commit(&write.head_sha) {
        return Err("Invalid review commit");
    }
    if !valid_write(write) {
        return Err("Invalid review write");
    }
    Ok(())
}

/**
 * Whether a reviewer list may be requested: at least one reviewer, and no
 * blank login.
 */
pub fn valid_reviewers(reviewers: &[ChangeRequestReviewer]) -> bool {
    !reviewers.is_empty()
        && reviewers
            .iter()
            .all(|reviewer| !reviewer.login.trim().is_empty())
}

/// The timing fields bounded by `MAX_TIMER_DELAY_MS`, in the order the constructor validates them.
const TIMER_FIELDS: &[(&str, fn(&Config) -> u64)] = &[
    ("gitTimeoutMs", |c| c.git_timeout_ms),
    ("graceMs", |c| c.grace_ms),
    ("maxOutputBytes", |c| c.max_output_bytes as u64),
    ("readinessTimeoutMs", |c| c.readiness_timeout_ms),
    ("reviewRefreshMs", |c| c.review_refresh_ms),
    ("statusMaxAgeMs", |c| c.status_max_age_ms),
    ("lensTimeoutMs", |c| c.lens_timeout_ms),
    ("reviewListIntervalMs", |c| c.review_list_interval_ms),
    ("reviewCountIntervalMs", |c| c.review_count_interval_ms),
    ("reviewMaxBackoffMs", |c| c.review_max_backoff_ms),
];

/// The size and count fields that must be positive integers, in constructor validation order.
const COUNT_FIELDS: &[(&str, fn(&Config) -> u64)] = &[
    ("maxBranches", |c| c.max_branches as u64),
    ("maxDiffBytes", |c| c.max_diff_bytes as u64),
    ("maxUntrackedFiles", |c| c.max_untracked_files as u64),
    ("maxCachedDiffBytes", |c| c.max_cached_diff_bytes as u64),
    ("maxCommits", |c| c.max_commits as u64),
    ("maxCachedReviewBytes", |c| c.max_cached_review_bytes as u64),
    ("maxLensReadBytes", |c| c.max_lens_read_bytes as u64),
    ("maxCachedLensBytes", |c| c.max_cached_lens_bytes as u64),
    ("maxAnnotationsPerFile", |c| {
        c.max_annotations_per_file as u64
    }),
    ("reviewPageSize", |c| c.review_page_size as u64),
];

/**
 * Validate the controller's resolved configuration exactly as the TypeScript
 * constructor does, in the same order and with the same messages.
 *
 * Returns the first problem, or `Ok(())` when the configuration may serve.
 */
pub fn validate_config(config: &Config) -> Result<(), String> {
    if config.git_command.trim().is_empty() {
        return Err("forge-panel: gitCommand must not be empty".to_string());
    }
    for (key, read) in TIMER_FIELDS {
        let value = read(config);
        if value == 0 || value > MAX_TIMER_DELAY_MS {
            return Err(format!(
                "forge-panel: {key} must be a positive integer no greater than {MAX_TIMER_DELAY_MS}"
            ));
        }
    }
    for (key, read) in COUNT_FIELDS {
        if read(config) == 0 {
            return Err(format!("forge-panel: {key} must be a positive integer"));
        }
    }
    if config.review_max_backoff_ms
        < config
            .review_list_interval_ms
            .max(config.review_count_interval_ms)
    {
        return Err(
            "forge-panel: reviewMaxBackoffMs must be at least reviewListIntervalMs and reviewCountIntervalMs"
                .to_string(),
        );
    }
    // Generated names append hexadecimal digits, so the prefix followed by one
    // digit must be a valid branch name.
    if branch_name_problem(&format!("{}0", config.worktree_prefix)).is_some() {
        return Err("forge-panel: worktreePrefix must start a valid Git branch name".to_string());
    }
    for (key, entries) in [
        ("testPaths", &config.test_paths),
        ("interfacePaths", &config.interface_paths),
    ] {
        if entries.iter().any(|glob| glob.trim().is_empty()) {
            return Err(format!("forge-panel: {key} entries must not be empty"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::{ForgeCommentId, ForgeReviewId, ForgeThreadId, ReviewerKind};

    #[test]
    fn is_commit_accepts_full_hex_names() {
        assert!(is_commit(&"a".repeat(40)));
        assert!(is_commit(&"0123456789abcdef".repeat(4)));
        assert!(!is_commit(&"a".repeat(39)));
        assert!(!is_commit(&"g".repeat(40)));
        assert!(!is_commit(""));
    }

    fn comment(path: &str, body: &str, start: u32, end: u32) -> ForgeLineComment {
        ForgeLineComment {
            path: path.to_string(),
            start_line: start,
            end_line: end,
            side: crate::units::u044::types::DiffSide::R,
            body: body.to_string(),
        }
    }

    #[test]
    fn valid_comment_rules() {
        assert!(valid_comment(&comment("a.rs", "note", 1, 2)));
        assert!(!valid_comment(&comment("", "note", 1, 2)));
        assert!(!valid_comment(&comment("a.rs", "  ", 1, 2)));
        assert!(!valid_comment(&comment("a.rs", "note", 0, 2)));
        assert!(!valid_comment(&comment("a.rs", "note", 3, 2)));
    }

    #[test]
    fn valid_write_rules() {
        let base = |kind| ForgeReviewWrite {
            head_sha: "a".repeat(40),
            kind,
        };
        assert!(valid_write(&base(ForgeReviewWriteKind::Reply {
            thread: ForgeThreadId::from("t"),
            body: "hi".into(),
            pending: false,
        })));
        assert!(!valid_write(&base(ForgeReviewWriteKind::Reply {
            thread: ForgeThreadId::from(""),
            body: "hi".into(),
            pending: false,
        })));
        assert!(valid_write(&base(ForgeReviewWriteKind::Resolve {
            thread: ForgeThreadId::from("t"),
            resolved: true,
        })));
        assert!(valid_write(&base(ForgeReviewWriteKind::SubmitPending {
            review: ForgeReviewId::from("r"),
            event: ForgeReviewEvent::Approve,
            body: String::new(),
        })));
        assert!(!valid_write(&base(ForgeReviewWriteKind::SubmitPending {
            review: ForgeReviewId::from("r"),
            event: ForgeReviewEvent::RequestChanges,
            body: "  ".into(),
        })));
        assert!(valid_write(&base(ForgeReviewWriteKind::DeleteComment {
            comment: ForgeCommentId::from("c"),
        })));
    }

    #[test]
    fn valid_reviewers_rules() {
        let reviewer = |login: &str| ChangeRequestReviewer {
            kind: ReviewerKind::User,
            login: login.to_string(),
            avatar_url: None,
            requested: false,
            code_owner: false,
            verdict: None,
            reviewed_sha: None,
        };
        assert!(valid_reviewers(&[reviewer("octocat")]));
        assert!(!valid_reviewers(&[]));
        assert!(!valid_reviewers(&[reviewer(" ")]));
    }

    #[test]
    fn default_config_validates() {
        assert_eq!(validate_config(&Config::default()), Ok(()));
    }

    #[test]
    fn config_validation_order_and_messages() {
        let mut config = Config::default();
        config.git_command = "  ".into();
        assert_eq!(
            validate_config(&config),
            Err("forge-panel: gitCommand must not be empty".to_string())
        );

        let mut config = Config::default();
        config.grace_ms = 0;
        assert_eq!(
            validate_config(&config),
            Err(format!(
                "forge-panel: graceMs must be a positive integer no greater than {MAX_TIMER_DELAY_MS}"
            ))
        );

        let mut config = Config::default();
        config.max_branches = 0;
        assert_eq!(
            validate_config(&config),
            Err("forge-panel: maxBranches must be a positive integer".to_string())
        );

        let mut config = Config::default();
        config.review_max_backoff_ms = config.review_list_interval_ms - 1;
        assert_eq!(
            validate_config(&config),
            Err(
                "forge-panel: reviewMaxBackoffMs must be at least reviewListIntervalMs and reviewCountIntervalMs"
                    .to_string()
            )
        );

        let mut config = Config::default();
        config.worktree_prefix = "-bad".into();
        assert_eq!(
            validate_config(&config),
            Err("forge-panel: worktreePrefix must start a valid Git branch name".to_string())
        );

        let mut config = Config::default();
        config.test_paths = vec![String::new()];
        assert_eq!(
            validate_config(&config),
            Err("forge-panel: testPaths entries must not be empty".to_string())
        );
    }
}
