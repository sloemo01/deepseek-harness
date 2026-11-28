//! GitLab URL parsing and response projection helpers.
//!
//! These pure transformations are the Rust counterpart of the GitLab package's
//! `urls`, status mapping, and review/discussion normalization. They are kept
//! independent from process execution so API, UI, and tests share exactly the
//! same externally visible interpretations.

use std::collections::BTreeMap;

use dsh_experimental_forge::units::u075a::*;
use dsh_prelude::serde_json::Value;

/// Characters GitLab permits in one group or project path segment.
pub fn is_segment(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

/// Host, namespace, and project addressed by a URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitLabLocation {
    pub host: String,
    pub owner: String,
    pub name: String,
}

fn location(host: &str, parts: &[&str]) -> Option<GitLabLocation> {
    if parts.len() < 2 || !parts.iter().all(|part| is_segment(part)) {
        return None;
    }
    Some(GitLabLocation {
        host: host.to_ascii_lowercase(),
        owner: parts[..parts.len() - 1].join("/"),
        name: parts[parts.len() - 1].to_owned(),
    })
}

pub fn repository_of(location: &GitLabLocation) -> ForgeRepository {
    ForgeRepository::new(
        "gitlab",
        location.host.clone(),
        location.owner.clone(),
        location.name.clone(),
    )
}

/// Validate a merge request before its path is inlined into an API path or GraphQL variable.
pub fn checked_project(reference: &ChangeRequestRef) -> Result<String, ForgeFailure> {
    let repository = &reference.repository;
    if !repository.owner.split('/').all(is_segment) || !is_segment(&repository.name) {
        return Err(ForgeFailure::new(
            ForgeFailureCode::Unavailable,
            format!("forge-gitlab: invalid project {:?}", repository.full_name()),
        ));
    }
    if reference.number == 0 {
        return Err(ForgeFailure::new(
            ForgeFailureCode::Unavailable,
            format!(
                "forge-gitlab: invalid merge request number {}",
                reference.number
            ),
        ));
    }
    Ok(repository.full_name())
}

pub fn encode_component(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// The REST path prefix of a merge request, with the project path percent-encoded as GitLab requires.
pub fn merge_request_path(reference: &ChangeRequestRef) -> Result<String, ForgeFailure> {
    Ok(format!(
        "projects/{}/merge_requests/{}",
        encode_component(&checked_project(reference)?),
        reference.number
    ))
}

/// Percent-encode each segment of a repository-relative path while retaining `/` separators.
pub fn encoded_path(path: &str) -> String {
    path.split('/')
        .map(encode_component)
        .collect::<Vec<_>>()
        .join("/")
}

/// Parse a Git remote URL, including nested GitLab groups.
pub fn parse_remote_url(url: &str) -> Option<GitLabLocation> {
    let trimmed = url.trim();
    let (host, path) = if let Some(rest) = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
    {
        let rest = rest.rsplit('@').next()?;
        let (host, path) = rest.split_once('/')?;
        (host, path)
    } else if let Some((scheme, rest)) = trimmed.split_once("://") {
        if !scheme.eq_ignore_ascii_case("ssh") && !scheme.eq_ignore_ascii_case("git") {
            return None;
        }
        let rest = rest.rsplit('@').next()?;
        let (hostport, path) = rest.split_once('/')?;
        (hostport.split(':').next()?, path)
    } else {
        let rest = trimmed.rsplit('@').next().unwrap_or(trimmed);
        let (host, path) = rest.split_once(':')?;
        if path.starts_with("//") {
            return None;
        }
        (host, path)
    };
    let clean = path.trim_end_matches('/');
    let clean = clean
        .strip_suffix(".git")
        .or_else(|| clean.strip_suffix(".GIT"))
        .unwrap_or(clean);
    location(host, &clean.split('/').collect::<Vec<_>>())
}

/// Parse a merge request web URL such as `https://gitlab.com/group/project/-/merge_requests/12/diffs`.
pub fn parse_merge_request_url(url: &str) -> Option<(GitLabLocation, u64)> {
    let rest = url
        .trim()
        .strip_prefix("https://")
        .or_else(|| url.trim().strip_prefix("http://"))?;
    let (host, path) = rest.split_once('/')?;
    let (project, suffix) = path.split_once("/-/merge_requests/")?;
    let digits = suffix.split(['/', '?', '#']).next()?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let location = location(host, &project.split('/').collect::<Vec<_>>())?;
    Some((location, digits.parse::<u64>().ok()?.max(1)))
}

/// Parse an issue or work-item web URL.
pub fn parse_issue_url(url: &str) -> Option<(GitLabLocation, u64)> {
    let rest = url
        .trim()
        .strip_prefix("https://")
        .or_else(|| url.trim().strip_prefix("http://"))?;
    let (host, path) = rest.split_once('/')?;
    let (project, suffix) = path
        .split_once("/-/issues/")
        .or_else(|| path.split_once("/-/work_items/"))?;
    let digits = suffix.split(['/', '?', '#']).next()?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some((
        location(host, &project.split('/').collect::<Vec<_>>())?,
        digits.parse().ok()?,
    ))
}

/// Resolve an avatar URL GitLab names by its path on the host.
pub fn avatar_url_of(host: &str, value: Option<&str>) -> Option<String> {
    let value = value?;
    if value.starts_with("https://") || value.starts_with("http://") {
        Some(value.to_owned())
    } else if value.starts_with('/') {
        Some(format!("https://{host}{value}"))
    } else {
        Some(value.to_owned())
    }
}

pub fn is_commit(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn text(value: &Value, key: &str) -> Option<String> {
    value.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn boolean(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn number(value: &Value, key: &str) -> u64 {
    value.get(key).and_then(Value::as_u64).unwrap_or(0)
}

fn nested<'a>(value: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut current = value;
    for key in path {
        current = current.get(*key)?;
    }
    Some(current)
}

/// Normalize one GitLab pipeline job state.
pub fn gitlab_check_state(status: Option<&str>) -> CheckState {
    match status.unwrap_or("") {
        "created"
        | "waiting_for_resource"
        | "preparing"
        | "pending"
        | "running"
        | "scheduled"
        | "manual" => CheckState::Pending,
        "success" => CheckState::Success,
        "failed" => CheckState::Failure,
        "canceled" => CheckState::Cancelled,
        "skipped" => CheckState::Skipped,
        _ => CheckState::Neutral,
    }
}

/// Normalize a GitLab pipeline rollup.
pub fn gitlab_rollup(status: Option<&str>) -> ChecksRollup {
    match status.unwrap_or("") {
        "created" | "waiting_for_resource" | "preparing" | "pending" | "running" | "scheduled" => {
            ChecksRollup::Pending
        }
        "success" => ChecksRollup::Success,
        "failed" | "canceled" => ChecksRollup::Failure,
        _ => ChecksRollup::None,
    }
}

fn merge_status(node: &Value) -> Mergeability {
    let detailed = text(node, "detailedMergeStatus")
        .or_else(|| text(node, "detailed_merge_status"))
        .unwrap_or_else(|| "UNCHECKED".into());
    let merge_status = text(node, "mergeStatusEnum")
        .or_else(|| text(node, "merge_status"))
        .unwrap_or_default();
    if matches!(
        detailed.as_str(),
        "UNCHECKED" | "CHECKING" | "PREPARING" | "APPROVALS_SYNCING"
    ) || matches!(
        merge_status.as_str(),
        "UNCHECKED" | "CANNOT_BE_MERGED_RECHECK" | "CHECKING"
    ) {
        Mergeability::Unknown
    } else if boolean(node, "conflicts") || detailed == "CONFLICT" {
        Mergeability::Conflicting
    } else {
        Mergeability::Mergeable
    }
}

fn gitlab_state(value: Option<&str>) -> ChangeRequestState {
    match value.unwrap_or("opened") {
        "merged" => ChangeRequestState::Merged,
        "closed" => ChangeRequestState::Closed,
        _ => ChangeRequestState::Open,
    }
}

fn reviewer_kind(bot: bool) -> ReviewerKind {
    if bot {
        ReviewerKind::Bot
    } else {
        ReviewerKind::User
    }
}

fn verdict(value: Option<&str>, approved: bool) -> Option<ReviewVerdict> {
    match value.unwrap_or("") {
        "REQUESTED_CHANGES" => Some(ReviewVerdict::ChangesRequested),
        "REVIEWED" if approved => Some(ReviewVerdict::Approved),
        "REVIEWED" | "REVIEW_STARTED" => Some(ReviewVerdict::Commented),
        _ => None,
    }
}

fn person(host: &str, node: &Value) -> Option<(String, Option<String>, bool)> {
    let username = text(node, "username").or_else(|| text(node, "login"))?;
    Some((
        username,
        avatar_url_of(
            host,
            text(node, "avatarUrl")
                .or_else(|| text(node, "avatar_url"))
                .as_deref(),
        ),
        boolean(node, "bot"),
    ))
}

/// Merge methods from the project fast-forward setting and merge request squash settings.
pub fn gitlab_merge_methods(
    fast_forward_only: bool,
    squash: bool,
    squash_on_merge: bool,
    squash_read_only: bool,
) -> Vec<MergeMethod> {
    let base = if fast_forward_only {
        MergeMethod::Rebase
    } else {
        MergeMethod::Merge
    };
    if squash_read_only {
        vec![if squash_on_merge {
            MergeMethod::Squash
        } else {
            base
        }]
    } else if squash {
        vec![MergeMethod::Squash, base]
    } else {
        vec![base, MergeMethod::Squash]
    }
}

/// Map the GraphQL merge request shape used by the TypeScript implementation.
pub fn snapshot_from_graphql(
    reference: &ChangeRequestRef,
    project: &Value,
    closing_issues: Vec<ChangeRequestIssue>,
    closing_issues_truncated: bool,
) -> ForgeRead<ChangeRequestSnapshot> {
    let node = project.get("mergeRequest").cloned().unwrap_or(Value::Null);
    if node.is_null() {
        return Err(ForgeFailure::new(
            ForgeFailureCode::NotFound,
            "merge request not found",
        ));
    }
    let diff_refs = node.get("diffRefs").cloned().unwrap_or(Value::Null);
    let Some(head_sha) = text(&diff_refs, "headSha") else {
        return Err(ForgeFailure::new(
            ForgeFailureCode::Unavailable,
            format!("merge request {} has no diff yet", reference.number),
        ));
    };
    let host = &reference.repository.host;
    let pipeline = node.get("headPipeline").cloned().unwrap_or(Value::Null);
    let rerun = text(&pipeline, "id").map(ForgeCheckId::from);
    let mut checks = Vec::new();
    if let Some(jobs) = nested(&pipeline, &["jobs", "nodes"]).and_then(Value::as_array) {
        for job in jobs {
            checks.push(ChangeRequestCheck {
                name: text(job, "name").unwrap_or_else(|| "job".into()),
                state: gitlab_check_state(text(job, "status").as_deref()),
                url: text(job, "webPath").map(|path| format!("https://{host}{path}")),
                workflow: nested(job, &["stage", "name"])
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                started_at: text(job, "startedAt"),
                completed_at: text(job, "finishedAt"),
                rerun: rerun.clone(),
            });
        }
    }
    let state = gitlab_state(text(&node, "state").as_deref());
    let mergeability = merge_status(&node);
    let detailed = text(&node, "detailedMergeStatus").unwrap_or_default();
    let permissions = node.get("userPermissions").cloned().unwrap_or(Value::Null);
    let can_update = boolean(&permissions, "updateMergeRequest");
    let mut reviewers = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let author = nested(&node, &["author", "username"])
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    if let Some(nodes) = nested(&node, &["reviewers", "nodes"]).and_then(Value::as_array) {
        for reviewer_node in nodes {
            let Some((login, avatar, bot)) = person(host, reviewer_node) else {
                continue;
            };
            if login.to_ascii_lowercase() == author || !seen.insert(login.to_ascii_lowercase()) {
                continue;
            }
            let state = nested(reviewer_node, &["mergeRequestInteraction", "reviewState"])
                .and_then(Value::as_str);
            reviewers.push(ChangeRequestReviewer {
                kind: reviewer_kind(bot),
                login,
                avatar_url: avatar,
                requested: matches!(state, Some("UNREVIEWED" | "REVIEW_STARTED") | None),
                code_owner: false,
                verdict: verdict(state, false),
                reviewed_sha: None,
            });
        }
    }
    if let Some(nodes) = nested(&node, &["approvedBy", "nodes"]).and_then(Value::as_array) {
        for approver in nodes {
            let Some((login, avatar, bot)) = person(host, approver) else {
                continue;
            };
            if login.to_ascii_lowercase() == author || !seen.insert(login.to_ascii_lowercase()) {
                continue;
            }
            reviewers.push(ChangeRequestReviewer {
                kind: reviewer_kind(bot),
                login,
                avatar_url: avatar,
                requested: false,
                code_owner: false,
                verdict: Some(ReviewVerdict::Approved),
                reviewed_sha: None,
            });
        }
    }
    let ff_only = boolean(project, "mergeRequestsFfOnlyEnabled");
    let rebase = state == ChangeRequestState::Open
        && boolean(&node, "divergedFromTargetBranch")
        && !boolean(&node, "rebaseInProgress")
        && mergeability != Mergeability::Conflicting
        && boolean(&permissions, "pushToSourceBranch");
    let review_decision = if reviewers
        .iter()
        .any(|reviewer| reviewer.verdict == Some(ReviewVerdict::ChangesRequested))
    {
        ReviewDecision::ChangesRequested
    } else if boolean(&node, "approved") {
        ReviewDecision::Approved
    } else if detailed == "NOT_APPROVED" {
        ReviewDecision::ReviewRequired
    } else {
        ReviewDecision::None
    };
    Ok(ChangeRequestSnapshot {
        reference: reference.clone(),
        url: text(&node, "webUrl").unwrap_or_default(),
        title: text(&node, "title").unwrap_or_default(),
        state,
        draft: boolean(&node, "draft"),
        author: nested(&node, &["author", "username"])
            .and_then(Value::as_str)
            .map(str::to_owned),
        head_branch: text(&node, "sourceBranch").unwrap_or_default(),
        head_sha,
        base_branch: text(&node, "targetBranch").unwrap_or_default(),
        base_sha: text(&diff_refs, "baseSha"),
        additions: nested(&node, &["diffStatsSummary", "additions"])
            .and_then(Value::as_u64)
            .unwrap_or(0),
        deletions: nested(&node, &["diffStatsSummary", "deletions"])
            .and_then(Value::as_u64)
            .unwrap_or(0),
        mergeability,
        merge_ready: state == ChangeRequestState::Open
            && !boolean(&node, "draft")
            && detailed == "MERGEABLE"
            && mergeability == Mergeability::Mergeable
            && boolean(&permissions, "canMerge"),
        merge_methods: gitlab_merge_methods(
            ff_only,
            boolean(&node, "squash"),
            boolean(&node, "squashOnMerge"),
            boolean(&node, "squashReadOnly"),
        ),
        branch_updates: if rebase {
            vec![BranchUpdateMethod::Rebase]
        } else {
            Vec::new()
        },
        review_decision,
        reviewers_truncated: nested(&node, &["reviewers", "pageInfo", "hasNextPage"])
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || nested(&node, &["approvedBy", "pageInfo", "hasNextPage"])
                .and_then(Value::as_bool)
                .unwrap_or(false),
        reviewers,
        can_request_reviews: state == ChangeRequestState::Open && can_update,
        checks_rollup: gitlab_rollup(text(&pipeline, "status").as_deref()),
        checks_truncated: nested(&pipeline, &["jobs", "pageInfo", "hasNextPage"])
            .and_then(Value::as_bool)
            .unwrap_or(false),
        checks,
        can_rerun_checks: state == ChangeRequestState::Open
            && nested(&pipeline, &["userPermissions", "updatePipeline"])
                .and_then(Value::as_bool)
                .unwrap_or(false),
        unresolved_threads: number(&node, "resolvableDiscussionsCount")
            .saturating_sub(number(&node, "resolvedDiscussionsCount")),
        threads_truncated: false,
        closing_issues,
        closing_issues_truncated,
        updated_at: text(&node, "updatedAt").unwrap_or_default(),
        closed_at: if state == ChangeRequestState::Merged {
            text(&node, "mergedAt").or_else(|| text(&node, "closedAt"))
        } else if state == ChangeRequestState::Closed {
            text(&node, "closedAt")
        } else {
            None
        },
    })
}

/// Map a REST merge request into the same snapshot vocabulary. This is used as
/// a narrow fallback when a self-managed GitLab version rejects the GraphQL
/// shape; it intentionally omits fields GitLab's REST payload does not expose.
pub fn snapshot_from_rest(
    reference: &ChangeRequestRef,
    node: &Value,
) -> ForgeRead<ChangeRequestSnapshot> {
    let Some(head_sha) = text(node, "sha") else {
        return Err(ForgeFailure::new(
            ForgeFailureCode::Unavailable,
            format!("merge request {} has no diff yet", reference.number),
        ));
    };
    let state = gitlab_state(text(node, "state").as_deref());
    let mergeability = match text(node, "merge_status").as_deref() {
        Some("can_be_merged") => Mergeability::Mergeable,
        Some("cannot_be_merged") => Mergeability::Conflicting,
        _ => Mergeability::Unknown,
    };
    let pipeline = node.get("head_pipeline").cloned().unwrap_or(Value::Null);
    Ok(ChangeRequestSnapshot {
        reference: reference.clone(),
        url: text(node, "web_url").unwrap_or_default(),
        title: text(node, "title").unwrap_or_default(),
        state,
        draft: boolean(node, "draft") || boolean(node, "work_in_progress"),
        author: nested(node, &["author", "username"])
            .and_then(Value::as_str)
            .map(str::to_owned),
        head_branch: text(node, "source_branch").unwrap_or_default(),
        head_sha,
        base_branch: text(node, "target_branch").unwrap_or_default(),
        base_sha: nested(node, &["diff_refs", "base_sha"])
            .and_then(Value::as_str)
            .map(str::to_owned),
        additions: 0,
        deletions: 0,
        mergeability,
        merge_ready: false,
        merge_methods: vec![MergeMethod::Merge, MergeMethod::Squash],
        branch_updates: Vec::new(),
        review_decision: ReviewDecision::None,
        reviewers: Vec::new(),
        reviewers_truncated: false,
        can_request_reviews: false,
        checks: Vec::new(),
        checks_rollup: gitlab_rollup(text(&pipeline, "status").as_deref()),
        checks_truncated: false,
        can_rerun_checks: false,
        unresolved_threads: 0,
        threads_truncated: false,
        closing_issues: Vec::new(),
        closing_issues_truncated: false,
        updated_at: text(node, "updated_at").unwrap_or_default(),
        closed_at: text(node, "closed_at"),
    })
}

fn parse_position_file(node: &Value) -> (String, DiffSide) {
    let new_path = text(node, "new_path").unwrap_or_default();
    let old_path = text(node, "old_path").unwrap_or_else(|| new_path.clone());
    if text(node, "new_line").is_some() {
        (new_path, DiffSide::R)
    } else {
        (old_path, DiffSide::L)
    }
}

/// Map one GitLab discussion to a forge thread. Non-position discussions are
/// retained as file-level threads only when GitLab attaches a path; ordinary
/// merge-request comments are not review threads and are omitted.
pub fn thread_from_discussion(
    host: &str,
    head_sha: &str,
    discussion: &Value,
    viewer: Option<&str>,
) -> Option<ForgeReviewThread> {
    let notes = discussion.get("notes").and_then(Value::as_array)?;
    let first = notes.first()?;
    let position = first.get("position").cloned().unwrap_or(Value::Null);
    let (path, side) = if position.is_object() {
        parse_position_file(&position)
    } else {
        return None;
    };
    let comments = notes
        .iter()
        .filter_map(|note| {
            let author = note.get("author").cloned().unwrap_or(Value::Null);
            let login = text(&author, "username");
            Some(ForgeReviewComment {
                id: ForgeCommentId::from(number(note, "id").to_string()),
                author: login.as_ref().map(|login| ForgeCommentAuthor {
                    bot: boolean(&author, "bot"),
                    avatar_url: avatar_url_of(host, text(&author, "avatar_url").as_deref()),
                    login: login.clone(),
                }),
                body: text(note, "body").unwrap_or_default(),
                created_at: text(note, "created_at").unwrap_or_default(),
                pending: false,
                url: None,
                viewer_can_edit: viewer.is_some() && login.as_deref() == viewer,
                viewer_can_delete: viewer.is_some() && login.as_deref() == viewer,
            })
        })
        .collect::<Vec<_>>();
    let start = nested(&position, &["new_line"])
        .or_else(|| nested(&position, &["old_line"]))
        .and_then(Value::as_u64);
    let line_count = text(first, "body")
        .map(|body| body.lines().count().max(1) as u64)
        .unwrap_or(1);
    let anchor = start.map(|line| ForgeAnchor {
        commit: head_sha.into(),
        start_line: line,
        end_line: line.saturating_add(line_count.saturating_sub(1)),
    });
    Some(ForgeReviewThread {
        id: ForgeThreadId::from(text(discussion, "id").unwrap_or_default()),
        path,
        side,
        subject: if anchor.is_some() {
            ThreadSubject::Line
        } else {
            ThreadSubject::File
        },
        current: anchor.clone(),
        original: anchor,
        diff_hunk: None,
        resolved: boolean(discussion, "resolved") || boolean(first, "resolved"),
        viewer_can_reply: true,
        viewer_can_resolve: boolean(discussion, "resolvable") || boolean(first, "resolvable"),
        comments,
    })
}

/// Build the viewed-file state map GitLab does not persist server-side. The
/// native implementation keeps the explicit `unviewed` entries so clients can
/// distinguish a listed file from absent data.
pub fn viewed_files_from_paths(
    head_sha: &str,
    paths: impl IntoIterator<Item = String>,
    viewed: &BTreeMap<String, ForgeViewedState>,
    truncated: bool,
) -> ForgeViewedFiles {
    let mut files = BTreeMap::new();
    for path in paths {
        files.insert(
            path.clone(),
            viewed
                .get(&path)
                .copied()
                .unwrap_or(ForgeViewedState::Unviewed),
        );
    }
    ForgeViewedFiles {
        head_sha: head_sha.into(),
        files,
        truncated,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_remote_and_merge_request_urls() {
        let remote = parse_remote_url("git@gitlab.com:group/sub/project.git").unwrap();
        assert_eq!(remote.owner, "group/sub");
        assert_eq!(remote.name, "project");
        let (_, number) = parse_merge_request_url(
            "https://gitlab.com/group/sub/project/-/merge_requests/7/diffs",
        )
        .unwrap();
        assert_eq!(number, 7);
    }

    #[test]
    fn merge_method_order_matches_gitlab_rules() {
        assert_eq!(
            gitlab_merge_methods(false, true, false, false),
            vec![MergeMethod::Squash, MergeMethod::Merge]
        );
        assert_eq!(
            gitlab_merge_methods(true, false, false, false),
            vec![MergeMethod::Rebase, MergeMethod::Squash]
        );
        assert_eq!(
            gitlab_merge_methods(false, false, true, true),
            vec![MergeMethod::Squash]
        );
    }
}
