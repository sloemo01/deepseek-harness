//! Batched pull-request status documents and their exact mapping into
//! provider-neutral snapshots and briefs.

use std::collections::{HashMap, HashSet};

use dsh_experimental_forge::units::u075a::*;
use dsh_prelude::serde::Deserialize;
use dsh_prelude::serde_json::{self, Value};

use super::{GitHubProvider, failure, has_graphql_fields, parse_json, response_failure};
use crate::units::u069b::urls::{checked_repository, is_commit};

const PAGE_SIZE: u64 = 100;
const OVERVIEW_PAGE: usize = 25;

const CHECK_FIELDS: &str = "pageInfo { hasNextPage endCursor }
  nodes {
    __typename
    ... on CheckRun {
      id databaseId name status conclusion detailsUrl startedAt completedAt
      checkSuite { app { id } workflowRun { databaseId event workflow { id name } } }
    }
    ... on StatusContext { context state targetUrl createdAt }
  }";

const THREAD_FIELDS: &str = "pageInfo { hasNextPage endCursor } nodes { isResolved }";
const REVIEW_FIELDS: &str =
    "totalCount nodes { state commit { oid } author { __typename login avatarUrl } }";
const REPOSITORY_FIELDS: &str = "squashMergeAllowed mergeCommitAllowed rebaseMergeAllowed viewerPermission viewerDefaultMergeMethod";
const BRIEF_FIELDS: &str = "url title state isDraft mergeable reviewDecision commits(last: 1) { nodes { commit { statusCheckRollup { state } } } }";

fn pull_request_fields(threads: u64) -> String {
    format!(
        "id number url title state isDraft updatedAt closedAt
  author {{ login }}
  headRefName headRefOid baseRefName baseRefOid additions deletions mergeable mergeStateStatus reviewDecision viewerCanUpdateBranch
  canBeRebased
  reviewThreads(first: {threads}) {{ {THREAD_FIELDS} }}
  reviewRequests(first: {OVERVIEW_PAGE}) {{ totalCount nodes {{ asCodeOwner requestedReviewer {{
    __typename ... on User {{ login avatarUrl }} ... on Bot {{ login avatarUrl }} ... on Team {{ combinedSlug avatarUrl }}
  }} }} }}
  latestReviews(first: {OVERVIEW_PAGE}) {{ {REVIEW_FIELDS} }}
  latestOpinionatedReviews(first: {OVERVIEW_PAGE}) {{ {REVIEW_FIELDS} }}
  closingIssuesReferences(first: {OVERVIEW_PAGE}) {{ totalCount nodes {{ number title state url repository {{ name owner {{ login }} }} }} }}
  commits(last: 1) {{ nodes {{ commit {{ statusCheckRollup {{ id state contexts(first: {PAGE_SIZE}) {{
    {CHECK_FIELDS}
  }} }} }} }} }}"
    )
}

pub(crate) const CHECKS_QUERY: &str = r#"query($id: ID!, $cursor: String!) {
  node(id: $id) { ... on StatusCheckRollup { contexts(first: 100, after: $cursor) { pageInfo { hasNextPage endCursor }
  nodes {
    __typename
    ... on CheckRun {
      id databaseId name status conclusion detailsUrl startedAt completedAt
      checkSuite { app { id } workflowRun { databaseId event workflow { id name } } }
    }
    ... on StatusContext { context state targetUrl createdAt }
  } } } }
}"#;

pub(crate) const THREADS_QUERY: &str = r#"query($id: ID!, $cursor: String!, $first: Int!) {
  node(id: $id) { ... on PullRequest { reviewThreads(first: $first, after: $cursor) { pageInfo { hasNextPage endCursor } nodes { isResolved } } } }
}"#;

pub(crate) const HEAD_QUERY: &str = r#"query($owner: String!, $name: String!, $branch: String!) {
  repository(owner: $owner, name: $name) {
    defaultBranchRef { name }
    pullRequests(headRefName: $branch, states: OPEN, first: 20, orderBy: { field: CREATED_AT, direction: DESC }) { nodes { number isCrossRepository } }
  }
}"#;

pub(crate) const PULL_REQUEST_COMMITS_QUERY: &str = r#"query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) { pullRequest(number: $number) { headRefOid baseRefOid } }
}"#;

#[derive(Clone, Debug)]
pub(crate) struct StatusQuery {
    pub document: String,
    pub targets: Vec<(String, ChangeRequestRef)>,
}

#[derive(Clone, Debug)]
pub(crate) struct SnapshotQuery {
    pub base: StatusQuery,
    pub max_review_threads: u64,
}

fn status_query(
    references: &[ChangeRequestRef],
    repository_fields: &str,
    pull_request_selection: &str,
) -> Result<StatusQuery, ForgeFailure> {
    let mut repositories: Vec<(String, ForgeRepository, Vec<(u64, ChangeRequestRef)>)> = Vec::new();
    for reference in references {
        let repository = checked_repository(reference)?;
        let id = format!("{}/{}", repository.owner, repository.name).to_lowercase();
        let index = match repositories.iter().position(|(key, _, _)| key == &id) {
            Some(index) => index,
            None => {
                repositories.push((id, repository, Vec::new()));
                repositories.len() - 1
            }
        };
        let numbers = &mut repositories[index].2;
        if !numbers
            .iter()
            .any(|(number, _)| *number == reference.number)
        {
            numbers.push((reference.number, reference.clone()));
        }
    }
    let mut targets = Vec::new();
    let mut fields = Vec::new();
    for (r, (_, repository, numbers)) in repositories.iter().enumerate() {
        let mut pulls = Vec::new();
        for (p, (number, reference)) in numbers.iter().enumerate() {
            pulls.push(format!(
                "p{p}: pullRequest(number: {number}) {{ ...ChangeRequestFields }}"
            ));
            targets.push((format!("r{r}.p{p}"), reference.clone()));
        }
        let owner = serde_json::to_string(&repository.owner).unwrap_or_else(|_| "\"\"".into());
        let name = serde_json::to_string(&repository.name).unwrap_or_else(|_| "\"\"".into());
        fields.push(format!(
            "r{r}: repository(owner: {owner}, name: {name}) {{ {repository_fields} {} }}",
            pulls.join(" ")
        ));
    }
    Ok(StatusQuery {
        document: format!(
            "query {{ {} }}\nfragment ChangeRequestFields on PullRequest {{ {pull_request_selection} }}",
            fields.join(" ")
        ),
        targets,
    })
}

pub(crate) fn snapshot_query(
    references: &[ChangeRequestRef],
    max_review_threads: u64,
) -> Result<SnapshotQuery, ForgeFailure> {
    Ok(SnapshotQuery {
        base: status_query(
            references,
            REPOSITORY_FIELDS,
            &pull_request_fields(PAGE_SIZE.min(max_review_threads)),
        )?,
        max_review_threads,
    })
}

pub(crate) fn brief_query(references: &[ChangeRequestRef]) -> Result<StatusQuery, ForgeFailure> {
    status_query(references, "", BRIEF_FIELDS)
}

#[derive(Clone, Debug, Deserialize)]
struct PageInfo {
    #[serde(rename = "hasNextPage")]
    has_next_page: bool,
    #[serde(rename = "endCursor")]
    end_cursor: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct ThreadCountNode {
    #[serde(rename = "isResolved")]
    is_resolved: bool,
}

#[derive(Clone, Debug, Deserialize)]
struct ThreadCountPage {
    #[serde(rename = "pageInfo")]
    page_info: PageInfo,
    nodes: Vec<ThreadCountNode>,
}

#[derive(Clone, Debug, Deserialize)]
struct CheckPage {
    #[serde(rename = "pageInfo")]
    page_info: PageInfo,
    nodes: Vec<Value>,
}

#[derive(Clone, Debug, Deserialize)]
struct Actor {
    #[serde(rename = "__typename")]
    typename: String,
    login: String,
    #[serde(rename = "avatarUrl")]
    avatar_url: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct ReviewCommit {
    oid: String,
}

#[derive(Clone, Debug, Deserialize)]
struct ReviewNode {
    state: String,
    commit: Option<ReviewCommit>,
    author: Option<Actor>,
}

#[derive(Clone, Debug, Deserialize)]
struct ReviewsConnection {
    #[serde(rename = "totalCount")]
    total_count: u64,
    nodes: Vec<ReviewNode>,
}

#[derive(Clone, Debug, Deserialize)]
struct RequestedReviewer {
    #[serde(rename = "__typename")]
    typename: String,
    login: Option<String>,
    #[serde(rename = "combinedSlug")]
    combined_slug: Option<String>,
    #[serde(rename = "avatarUrl")]
    avatar_url: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct ReviewRequestNode {
    #[serde(rename = "asCodeOwner")]
    as_code_owner: bool,
    #[serde(rename = "requestedReviewer")]
    requested_reviewer: Option<RequestedReviewer>,
}

#[derive(Clone, Debug, Deserialize)]
struct ReviewRequests {
    #[serde(rename = "totalCount")]
    total_count: u64,
    nodes: Vec<ReviewRequestNode>,
}

#[derive(Clone, Debug, Deserialize)]
struct IssueOwner {
    login: String,
}

#[derive(Clone, Debug, Deserialize)]
struct IssueRepository {
    name: String,
    owner: IssueOwner,
}

#[derive(Clone, Debug, Deserialize)]
struct ClosingIssueNode {
    number: u64,
    title: String,
    state: String,
    url: String,
    repository: IssueRepository,
}

#[derive(Clone, Debug, Deserialize)]
struct ClosingIssues {
    #[serde(rename = "totalCount")]
    total_count: u64,
    nodes: Vec<ClosingIssueNode>,
}

#[derive(Clone, Debug, Deserialize)]
struct Rollup {
    id: String,
    state: String,
    contexts: CheckPage,
}

#[derive(Clone, Debug, Deserialize)]
struct StatusCommit {
    #[serde(rename = "statusCheckRollup")]
    status_check_rollup: Option<Rollup>,
}

#[derive(Clone, Debug, Deserialize)]
struct CommitWrapper {
    commit: StatusCommit,
}

#[derive(Clone, Debug, Deserialize)]
struct Commits {
    nodes: Vec<CommitWrapper>,
}

#[derive(Clone, Debug, Deserialize)]
struct PullAuthor {
    login: String,
}

#[derive(Clone, Debug, Deserialize)]
struct SnapshotPull {
    id: String,
    #[allow(dead_code)]
    number: u64,
    url: String,
    title: String,
    state: String,
    #[serde(rename = "isDraft")]
    is_draft: bool,
    #[serde(rename = "updatedAt")]
    updated_at: String,
    #[serde(rename = "closedAt")]
    closed_at: Option<String>,
    author: Option<PullAuthor>,
    #[serde(rename = "headRefName")]
    head_ref_name: String,
    #[serde(rename = "headRefOid")]
    head_ref_oid: String,
    #[serde(rename = "baseRefName")]
    base_ref_name: String,
    #[serde(rename = "baseRefOid")]
    base_ref_oid: Value,
    additions: u64,
    deletions: u64,
    mergeable: String,
    #[serde(rename = "mergeStateStatus")]
    merge_state_status: String,
    #[serde(rename = "reviewDecision")]
    review_decision: Option<String>,
    #[serde(rename = "viewerCanUpdateBranch")]
    viewer_can_update_branch: bool,
    #[serde(rename = "canBeRebased")]
    can_be_rebased: bool,
    #[serde(rename = "reviewThreads")]
    review_threads: ThreadCountPage,
    #[serde(rename = "reviewRequests")]
    review_requests: ReviewRequests,
    #[serde(rename = "latestReviews")]
    latest_reviews: ReviewsConnection,
    #[serde(rename = "latestOpinionatedReviews")]
    latest_opinionated_reviews: ReviewsConnection,
    #[serde(rename = "closingIssuesReferences")]
    closing_issues_references: ClosingIssues,
    commits: Commits,
}

#[derive(Clone, Debug, Deserialize)]
struct RepositorySettings {
    #[serde(rename = "squashMergeAllowed")]
    squash_merge_allowed: bool,
    #[serde(rename = "mergeCommitAllowed")]
    merge_commit_allowed: bool,
    #[serde(rename = "rebaseMergeAllowed")]
    rebase_merge_allowed: bool,
    #[serde(rename = "viewerPermission")]
    viewer_permission: Option<String>,
    #[serde(rename = "viewerDefaultMergeMethod")]
    viewer_default_merge_method: String,
}

#[derive(Clone, Debug, Deserialize)]
struct BriefPull {
    url: String,
    title: String,
    state: String,
    #[serde(rename = "isDraft")]
    is_draft: bool,
    mergeable: String,
    #[serde(rename = "reviewDecision")]
    review_decision: Option<String>,
    commits: CommitsBrief,
}

#[derive(Clone, Debug, Deserialize)]
struct CommitsBrief {
    nodes: Vec<CommitBriefWrapper>,
}

#[derive(Clone, Debug, Deserialize)]
struct CommitBriefWrapper {
    commit: CommitBrief,
}

#[derive(Clone, Debug, Deserialize)]
struct CommitBrief {
    #[serde(rename = "statusCheckRollup")]
    status_check_rollup: Option<BriefRollup>,
}

#[derive(Clone, Debug, Deserialize)]
struct BriefRollup {
    state: String,
}

fn state_value(value: &str) -> ChangeRequestState {
    match value {
        "CLOSED" => ChangeRequestState::Closed,
        "MERGED" => ChangeRequestState::Merged,
        _ => ChangeRequestState::Open,
    }
}

fn mergeability(value: &str) -> Mergeability {
    match value {
        "MERGEABLE" => Mergeability::Mergeable,
        "CONFLICTING" => Mergeability::Conflicting,
        _ => Mergeability::Unknown,
    }
}

pub(crate) fn review_decision(value: Option<&str>) -> ReviewDecision {
    match value {
        Some("APPROVED") => ReviewDecision::Approved,
        Some("CHANGES_REQUESTED") => ReviewDecision::ChangesRequested,
        Some("REVIEW_REQUIRED") => ReviewDecision::ReviewRequired,
        _ => ReviewDecision::None,
    }
}

pub(crate) fn checks_rollup(value: Option<&str>) -> ChecksRollup {
    match value {
        None => ChecksRollup::None,
        Some("SUCCESS") => ChecksRollup::Success,
        Some("FAILURE" | "ERROR") => ChecksRollup::Failure,
        Some(_) => ChecksRollup::Pending,
    }
}

fn verdict(value: &str) -> Option<ReviewVerdict> {
    match value {
        "APPROVED" => Some(ReviewVerdict::Approved),
        "CHANGES_REQUESTED" => Some(ReviewVerdict::ChangesRequested),
        "COMMENTED" => Some(ReviewVerdict::Commented),
        "DISMISSED" => Some(ReviewVerdict::Dismissed),
        _ => None,
    }
}

#[derive(Clone, Debug, Deserialize)]
struct CheckRun {
    id: String,
    #[serde(rename = "databaseId")]
    database_id: Option<u64>,
    name: String,
    status: String,
    conclusion: Option<String>,
    #[serde(rename = "detailsUrl")]
    details_url: Option<String>,
    #[serde(rename = "startedAt")]
    started_at: Option<String>,
    #[serde(rename = "completedAt")]
    completed_at: Option<String>,
    #[serde(rename = "checkSuite")]
    check_suite: Option<CheckSuite>,
}

#[derive(Clone, Debug, Deserialize)]
struct CheckSuite {
    app: Option<CheckApp>,
    #[serde(rename = "workflowRun")]
    workflow_run: Option<WorkflowRun>,
}

#[derive(Clone, Debug, Deserialize)]
struct CheckApp {
    id: String,
}

#[derive(Clone, Debug, Deserialize)]
struct WorkflowRun {
    #[serde(rename = "databaseId")]
    database_id: Option<u64>,
    event: String,
    workflow: Workflow,
}

#[derive(Clone, Debug, Deserialize)]
struct Workflow {
    id: String,
    name: String,
}

#[derive(Clone, Debug, Deserialize)]
struct StatusContext {
    context: String,
    #[serde(rename = "createdAt")]
    created_at: String,
    state: String,
    #[serde(rename = "targetUrl")]
    target_url: Option<String>,
}

fn check_run_state(status: &str, conclusion: Option<&str>) -> CheckState {
    if status != "COMPLETED" {
        return CheckState::Pending;
    }
    match conclusion {
        Some("SUCCESS") => CheckState::Success,
        Some("ACTION_REQUIRED" | "FAILURE" | "TIMED_OUT" | "STARTUP_FAILURE") => {
            CheckState::Failure
        }
        Some("CANCELLED") => CheckState::Cancelled,
        Some("SKIPPED") => CheckState::Skipped,
        Some("NEUTRAL") => CheckState::Neutral,
        _ => CheckState::Pending,
    }
}

fn status_context_state(state: &str) -> CheckState {
    match state {
        "SUCCESS" => CheckState::Success,
        "FAILURE" | "ERROR" => CheckState::Failure,
        _ => CheckState::Pending,
    }
}

pub(crate) fn actions_run(run: u64) -> ForgeCheckId {
    ForgeCheckId::from(format!("actions:{run}"))
}

pub(crate) fn actions_run_of(id: &ForgeCheckId) -> Option<u64> {
    let digits = id.0.strip_prefix("actions:")?;
    if digits.is_empty() || digits.len() > 15 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn timestamp_millis(value: &str) -> Option<i64> {
    dsh_prelude::chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|time| time.timestamp_millis())
}

fn retain_check(
    latest: &mut Vec<(String, u64, ChangeRequestCheck)>,
    key: String,
    order: u64,
    check: ChangeRequestCheck,
) {
    if let Some(existing) = latest.iter_mut().find(|(existing, _, _)| existing == &key) {
        if order > existing.1 {
            existing.1 = order;
            existing.2 = check;
        }
    } else {
        latest.push((key, order, check));
    }
}

fn merge_methods(settings: &RepositorySettings) -> Vec<MergeMethod> {
    let mut allowed = Vec::new();
    if settings.squash_merge_allowed {
        allowed.push((MergeMethod::Squash, "SQUASH"));
    }
    if settings.merge_commit_allowed {
        allowed.push((MergeMethod::Merge, "MERGE"));
    }
    if settings.rebase_merge_allowed {
        allowed.push((MergeMethod::Rebase, "REBASE"));
    }
    let mut ordered = Vec::new();
    if let Some(index) = allowed
        .iter()
        .position(|(_, name)| *name == settings.viewer_default_merge_method)
    {
        ordered.push(allowed[index].0);
    }
    for (method, _) in allowed {
        if !ordered.contains(&method) {
            ordered.push(method);
        }
    }
    ordered
}

fn reviewers_of(node: &SnapshotPull) -> Vec<ChangeRequestReviewer> {
    let mut reviewers: Vec<(String, ChangeRequestReviewer)> = Vec::new();
    let key_of =
        |kind: ReviewerKind, login: &str| format!("{}:{}", kind.as_str(), login.to_lowercase());
    for request in &node.review_requests.nodes {
        let Some(reviewer) = &request.requested_reviewer else {
            continue;
        };
        let Some((kind, login)) = (match reviewer.typename.as_str() {
            "User" => reviewer
                .login
                .as_ref()
                .map(|login| (ReviewerKind::User, login)),
            "Bot" => reviewer
                .login
                .as_ref()
                .map(|login| (ReviewerKind::Bot, login)),
            "Team" => reviewer
                .combined_slug
                .as_ref()
                .map(|login| (ReviewerKind::Team, login)),
            _ => None,
        }) else {
            continue;
        };
        let key = key_of(kind, login);
        if reviewers.iter().any(|(existing, _)| existing == &key) {
            continue;
        }
        reviewers.push((
            key,
            ChangeRequestReviewer {
                kind,
                login: login.clone(),
                avatar_url: reviewer.avatar_url.clone(),
                requested: true,
                code_owner: request.as_code_owner,
                verdict: None,
                reviewed_sha: None,
            },
        ));
    }
    let author = node
        .author
        .as_ref()
        .map(|author| author.login.to_lowercase());
    for review in node
        .latest_reviews
        .nodes
        .iter()
        .chain(node.latest_opinionated_reviews.nodes.iter())
    {
        let Some(verdict_value) = verdict(&review.state) else {
            continue;
        };
        let Some(account) = &review.author else {
            continue;
        };
        if Some(account.login.to_lowercase()) == author {
            continue;
        }
        let kind = if account.typename == "Bot" {
            ReviewerKind::Bot
        } else {
            ReviewerKind::User
        };
        let key = key_of(kind, &account.login);
        let value = if let Some((_, existing)) =
            reviewers.iter_mut().find(|(existing, _)| existing == &key)
        {
            if existing.avatar_url.is_none() {
                existing.avatar_url = account.avatar_url.clone();
            }
            existing.verdict = Some(verdict_value);
            existing.reviewed_sha = review.commit.as_ref().map(|commit| commit.oid.clone());
            continue;
        } else {
            ChangeRequestReviewer {
                kind,
                login: account.login.clone(),
                avatar_url: account.avatar_url.clone(),
                requested: false,
                code_owner: false,
                verdict: Some(verdict_value),
                reviewed_sha: review.commit.as_ref().map(|commit| commit.oid.clone()),
            }
        };
        reviewers.push((key, value));
    }
    reviewers
        .into_iter()
        .map(|(_, reviewer)| reviewer)
        .collect()
}

fn to_snapshot(
    reference: &ChangeRequestRef,
    node: &SnapshotPull,
    settings: Option<&RepositorySettings>,
) -> ForgeRead<ChangeRequestSnapshot> {
    let rollup = node
        .commits
        .nodes
        .first()
        .and_then(|commit| commit.commit.status_check_rollup.as_ref());
    let mut latest: Vec<(String, u64, ChangeRequestCheck)> = Vec::new();
    let mut unknown_context = false;
    if let Some(rollup) = rollup {
        for context in &rollup.contexts.nodes {
            let typename = context.get("__typename").and_then(Value::as_str);
            match typename {
                Some("CheckRun") => {
                    let run: CheckRun = serde_json::from_value(context.clone()).map_err(|_| {
                        failure(
                            ForgeFailureCode::Unavailable,
                            "unexpected GitHub check fields",
                        )
                    })?;
                    let CheckRun {
                        id,
                        database_id,
                        name,
                        status,
                        conclusion,
                        details_url,
                        started_at,
                        completed_at,
                        check_suite,
                    } = run;
                    let workflow = check_suite
                        .as_ref()
                        .and_then(|suite| suite.workflow_run.as_ref());
                    let key = if database_id.is_none() {
                        serde_json::json!(["unranked-run", id]).to_string()
                    } else {
                        serde_json::json!([
                            "run",
                            name,
                            check_suite
                                .as_ref()
                                .and_then(|suite| suite.app.as_ref())
                                .map(|app| &app.id),
                            workflow.map(|workflow| &workflow.workflow.id),
                            workflow.map(|workflow| &workflow.event),
                        ])
                        .to_string()
                    };
                    retain_check(
                        &mut latest,
                        key,
                        database_id.unwrap_or(0),
                        ChangeRequestCheck {
                            name,
                            state: check_run_state(&status, conclusion.as_deref()),
                            url: details_url,
                            workflow: workflow.map(|workflow| workflow.workflow.name.clone()),
                            started_at,
                            completed_at,
                            rerun: workflow
                                .and_then(|workflow| workflow.database_id)
                                .map(actions_run),
                        },
                    );
                }
                Some("StatusContext") => {
                    let status: StatusContext =
                        serde_json::from_value(context.clone()).map_err(|_| {
                            failure(
                                ForgeFailureCode::Unavailable,
                                "unexpected GitHub check fields",
                            )
                        })?;
                    let Some(order) = timestamp_millis(&status.created_at) else {
                        return Err(failure(
                            ForgeFailureCode::Unavailable,
                            "unexpected GitHub check fields",
                        ));
                    };
                    retain_check(
                        &mut latest,
                        serde_json::json!(["status", &status.context]).to_string(),
                        order.max(0) as u64,
                        ChangeRequestCheck {
                            name: status.context,
                            state: status_context_state(&status.state),
                            url: status.target_url,
                            workflow: None,
                            started_at: None,
                            completed_at: None,
                            rerun: None,
                        },
                    );
                }
                Some(_) => unknown_context = true,
                None => unknown_context = true,
            }
        }
    }
    let checks: Vec<_> = latest.into_iter().map(|(_, _, check)| check).collect();
    let incomplete =
        rollup.is_some_and(|rollup| rollup.contexts.page_info.has_next_page) || unknown_context;
    let summary = if incomplete || checks.is_empty() {
        checks_rollup(rollup.map(|rollup| rollup.state.as_str()))
    } else if checks
        .iter()
        .any(|check| matches!(check.state, CheckState::Failure | CheckState::Cancelled))
    {
        ChecksRollup::Failure
    } else if checks
        .iter()
        .any(|check| check.state == CheckState::Pending)
    {
        ChecksRollup::Pending
    } else {
        ChecksRollup::Success
    };
    let permission = settings
        .and_then(|settings| settings.viewer_permission.as_deref())
        .unwrap_or("");
    let mergers = ["ADMIN", "MAINTAIN", "WRITE"];
    let triagers = ["ADMIN", "MAINTAIN", "WRITE", "TRIAGE"];
    let open = node.state == "OPEN";
    let merge_ready = settings.is_some()
        && mergers.contains(&permission)
        && open
        && !node.is_draft
        && ["CLEAN", "HAS_HOOKS", "UNSTABLE"].contains(&node.merge_state_status.as_str());
    let base_sha = node
        .base_ref_oid
        .as_str()
        .filter(|value| is_commit(value))
        .map(str::to_owned);
    Ok(ChangeRequestSnapshot {
        reference: reference.clone(),
        url: node.url.clone(),
        title: node.title.clone(),
        state: state_value(&node.state),
        draft: node.is_draft,
        author: node.author.as_ref().map(|author| author.login.clone()),
        head_branch: node.head_ref_name.clone(),
        head_sha: node.head_ref_oid.clone(),
        base_branch: node.base_ref_name.clone(),
        base_sha,
        additions: node.additions,
        deletions: node.deletions,
        mergeability: mergeability(&node.mergeable),
        merge_ready,
        merge_methods: settings.map(merge_methods).unwrap_or_default(),
        branch_updates: if !open
            || !node.viewer_can_update_branch
            || node.mergeable == "CONFLICTING"
        {
            Vec::new()
        } else if node.can_be_rebased {
            vec![BranchUpdateMethod::Merge, BranchUpdateMethod::Rebase]
        } else {
            vec![BranchUpdateMethod::Merge]
        },
        review_decision: review_decision(node.review_decision.as_deref()),
        reviewers: reviewers_of(node),
        reviewers_truncated: [
            node.review_requests.total_count > node.review_requests.nodes.len() as u64,
            node.latest_reviews.total_count > node.latest_reviews.nodes.len() as u64,
            node.latest_opinionated_reviews.total_count
                > node.latest_opinionated_reviews.nodes.len() as u64,
        ]
        .into_iter()
        .any(|truncated| truncated),
        can_request_reviews: open && triagers.contains(&permission),
        checks_rollup: summary,
        checks,
        checks_truncated: rollup.is_some_and(|rollup| rollup.contexts.page_info.has_next_page),
        can_rerun_checks: mergers.contains(&permission),
        unresolved_threads: node
            .review_threads
            .nodes
            .iter()
            .filter(|thread| !thread.is_resolved)
            .count() as u64,
        threads_truncated: node.review_threads.page_info.has_next_page,
        closing_issues: node
            .closing_issues_references
            .nodes
            .iter()
            .map(|issue| ChangeRequestIssue {
                repository: ForgeRepository::new(
                    reference.repository.forge.clone(),
                    reference.repository.host.clone(),
                    issue.repository.owner.login.clone(),
                    issue.repository.name.clone(),
                ),
                number: issue.number,
                title: issue.title.clone(),
                state: if issue.state == "OPEN" {
                    IssueState::Open
                } else {
                    IssueState::Closed
                },
                url: issue.url.clone(),
            })
            .collect(),
        closing_issues_truncated: node.closing_issues_references.total_count
            > node.closing_issues_references.nodes.len() as u64,
        updated_at: node.updated_at.clone(),
        closed_at: node.closed_at.clone(),
    })
}

struct StatusTarget<'a> {
    reference: &'a ChangeRequestRef,
    key: ChangeRequestKey,
    node: Option<Value>,
    repository: Option<Value>,
    failure: ForgeFailure,
}

fn valid_response_shape(body: &Value) -> bool {
    body.as_object()
        .is_some_and(|object| object.contains_key("data") || object.contains_key("errors"))
}

fn error_entries(body: &Value) -> Option<Vec<&Value>> {
    match body.get("errors") {
        None | Some(Value::Null) => Some(Vec::new()),
        Some(Value::Array(errors))
            if errors
                .iter()
                .all(|error| error.get("message").and_then(Value::as_str).is_some()) =>
        {
            Some(errors.iter().collect())
        }
        _ => None,
    }
}

fn path_entry<'a>(error: &'a Value, index: usize) -> Option<&'a str> {
    error.get("path")?.as_array()?.get(index)?.as_str()
}

fn status_targets<'a>(body: &Value, query: &'a StatusQuery) -> Vec<StatusTarget<'a>> {
    let repositories: HashSet<&str> = query
        .targets
        .iter()
        .filter_map(|(alias, _)| alias.split('.').next())
        .collect();
    let shape_valid = valid_response_shape(body) && error_entries(body).is_some();
    query
        .targets
        .iter()
        .map(|(alias, reference)| {
            let key = change_request_key(reference);
            if !shape_valid {
                return StatusTarget {
                    reference,
                    key,
                    node: None,
                    repository: None,
                    failure: failure(ForgeFailureCode::Unavailable, "unexpected GitHub response"),
                };
            }
            let repository_alias = alias.split('.').next().unwrap_or("");
            let pull_alias = alias.split('.').nth(1).unwrap_or("");
            let errors = error_entries(body).unwrap_or_default();
            let error = errors
                .iter()
                .copied()
                .find(|error| {
                    path_entry(error, 0) == Some(repository_alias)
                        && error
                            .get("path")
                            .and_then(Value::as_array)
                            .is_some_and(|path| {
                                path.len() == 1 || path_entry(error, 1) == Some(pull_alias)
                            })
                })
                .or_else(|| {
                    errors.iter().copied().find(|error| {
                        error.get("path").is_none()
                            || error
                                .get("path")
                                .and_then(Value::as_array)
                                .and_then(|path| path.first())
                                .and_then(Value::as_str)
                                .is_none_or(|first| !repositories.contains(first))
                    })
                });
            let repository = body
                .get("data")
                .and_then(|data| data.get(repository_alias))
                .cloned();
            let node = repository
                .as_ref()
                .and_then(|repository| repository.get(pull_alias))
                .cloned();
            let failure = if let Some(error) = error {
                let kind = error.get("type").and_then(Value::as_str);
                failure(
                    if kind == Some("NOT_FOUND") {
                        ForgeFailureCode::NotFound
                    } else if kind == Some("RATE_LIMITED") {
                        ForgeFailureCode::RateLimited
                    } else {
                        ForgeFailureCode::Unavailable
                    },
                    error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("unexpected GitHub response"),
                )
            } else if node.as_ref().is_none_or(Value::is_null) {
                failure(ForgeFailureCode::NotFound, "pull request not found")
            } else {
                failure(
                    ForgeFailureCode::Unavailable,
                    "unexpected pull request fields",
                )
            };
            StatusTarget {
                reference,
                key,
                node,
                repository,
                failure,
            }
        })
        .collect()
}

async fn continuation_body(
    provider: &GitHubProvider,
    host: &str,
    variables: &[String],
    cancellation: Cancellation,
    complete_checks: bool,
    bytes: &mut usize,
) -> Result<Value, ForgeFailure> {
    let output = provider
        .status_output(host, variables, cancellation)
        .await?;
    if complete_checks {
        *bytes += output.stdout.len();
        if *bytes > provider.limits().max_output_bytes {
            return Err(failure(
                ForgeFailureCode::TooLarge,
                "GitHub check details exceed the output size limit",
            ));
        }
    }
    let body = parse_json(&output.stdout);
    match body {
        Some(body) if has_graphql_fields(&body) => Ok(body),
        other => Err(response_failure(&output, other.as_ref())),
    }
}

fn continuation_failure(body: &Value, label: &str) -> ForgeFailure {
    let message = body
        .get("errors")
        .and_then(Value::as_array)
        .and_then(|errors| errors.first())
        .and_then(|error| error.get("message"))
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("GitHub {label} page is unavailable"));
    failure(ForgeFailureCode::Unavailable, message)
}

fn map_thread_page(body: &Value) -> Result<ThreadCountPage, ForgeFailure> {
    let node = body.get("data").and_then(|data| data.get("node"));
    if body
        .get("errors")
        .and_then(Value::as_array)
        .is_some_and(|errors| !errors.is_empty())
        || node.is_none_or(Value::is_null)
    {
        return Err(continuation_failure(body, "review thread"));
    }
    serde_json::from_value::<ThreadCountPage>(
        node.and_then(|node| node.get("reviewThreads"))
            .cloned()
            .unwrap_or(Value::Null),
    )
    .map_err(|_| {
        failure(
            ForgeFailureCode::Unavailable,
            "unexpected GitHub review thread page",
        )
    })
}

fn map_check_page(body: &Value) -> Result<CheckPage, ForgeFailure> {
    let node = body.get("data").and_then(|data| data.get("node"));
    if body
        .get("errors")
        .and_then(Value::as_array)
        .is_some_and(|errors| !errors.is_empty())
        || node.is_none_or(Value::is_null)
    {
        return Err(continuation_failure(body, "check"));
    }
    serde_json::from_value::<CheckPage>(
        node.and_then(|node| node.get("contexts"))
            .cloned()
            .unwrap_or(Value::Null),
    )
    .map_err(|_| {
        failure(
            ForgeFailureCode::Unavailable,
            "unexpected GitHub check page",
        )
    })
}

async fn map_snapshot_response(
    provider: &GitHubProvider,
    body: &Value,
    query: &SnapshotQuery,
    host: &str,
    cancellation: Cancellation,
    complete_checks: bool,
    bytes: &mut usize,
) -> HashMap<ChangeRequestKey, ForgeRead<ChangeRequestSnapshot>> {
    let mut results = HashMap::new();
    for target in status_targets(body, &query.base) {
        let node = target.node.clone().unwrap_or(Value::Null);
        let node: SnapshotPull = match serde_json::from_value(node) {
            Ok(node) => node,
            Err(_) => {
                results.insert(target.key, Err(target.failure));
                continue;
            }
        };
        if !matches!(node.state.as_str(), "OPEN" | "CLOSED" | "MERGED") {
            results.insert(target.key, Err(target.failure));
            continue;
        }
        let settings = target
            .repository
            .clone()
            .and_then(|repository| serde_json::from_value::<RepositorySettings>(repository).ok());
        let mut review_threads = node.review_threads.clone();
        let mut page_failure = None;
        let mut cursors = HashSet::new();
        while review_threads.page_info.has_next_page
            && (review_threads.nodes.len() as u64) < query.max_review_threads
        {
            let Some(cursor) = review_threads.page_info.end_cursor.clone() else {
                page_failure = Some(failure(
                    ForgeFailureCode::Unavailable,
                    "GitHub review thread pagination did not advance",
                ));
                break;
            };
            if !cursors.insert(cursor.clone()) {
                page_failure = Some(failure(
                    ForgeFailureCode::Unavailable,
                    "GitHub review thread pagination did not advance",
                ));
                break;
            }
            let variables = vec![
                "-f".into(),
                format!("query={THREADS_QUERY}"),
                "-f".into(),
                format!("id={}", node.id),
                "-f".into(),
                format!("cursor={cursor}"),
                "-F".into(),
                format!(
                    "first={}",
                    PAGE_SIZE.min(query.max_review_threads - review_threads.nodes.len() as u64)
                ),
            ];
            match continuation_body(
                provider,
                host,
                &variables,
                cancellation.clone(),
                complete_checks,
                bytes,
            )
            .await
            .and_then(|body| map_thread_page(&body))
            {
                Ok(next) => {
                    review_threads.nodes.extend(next.nodes);
                    review_threads.page_info = next.page_info;
                }
                Err(error) => {
                    page_failure = Some(error);
                    break;
                }
            }
        }
        let mut pull_with_pages = node;
        pull_with_pages.review_threads = review_threads;
        if page_failure.is_none() && complete_checks {
            if let Some(rollup) = pull_with_pages
                .commits
                .nodes
                .first()
                .and_then(|commit| commit.commit.status_check_rollup.clone())
            {
                let mut contexts = rollup.contexts.clone();
                let mut cursors = HashSet::new();
                while contexts.page_info.has_next_page {
                    let Some(cursor) = contexts.page_info.end_cursor.clone() else {
                        page_failure = Some(failure(
                            ForgeFailureCode::Unavailable,
                            "GitHub check pagination did not advance",
                        ));
                        break;
                    };
                    if !cursors.insert(cursor.clone()) {
                        page_failure = Some(failure(
                            ForgeFailureCode::Unavailable,
                            "GitHub check pagination did not advance",
                        ));
                        break;
                    }
                    let variables = vec![
                        "-f".into(),
                        format!("query={CHECKS_QUERY}"),
                        "-f".into(),
                        format!("id={}", rollup.id),
                        "-f".into(),
                        format!("cursor={cursor}"),
                    ];
                    match continuation_body(
                        provider,
                        host,
                        &variables,
                        cancellation.clone(),
                        complete_checks,
                        bytes,
                    )
                    .await
                    .and_then(|body| map_check_page(&body))
                    {
                        Ok(next) => {
                            contexts.nodes.extend(next.nodes);
                            contexts.page_info = next.page_info;
                        }
                        Err(error) => {
                            page_failure = Some(error);
                            break;
                        }
                    }
                }
                if let Some(first) = pull_with_pages.commits.nodes.first_mut() {
                    if let Some(current) = first.commit.status_check_rollup.as_mut() {
                        current.contexts = contexts;
                    }
                }
            }
        }
        let result = match page_failure {
            Some(error) => Err(error),
            None => to_snapshot(target.reference, &pull_with_pages, settings.as_ref()),
        };
        results.insert(target.key, result);
    }
    results
}

fn fail_all_snapshot(
    query: &SnapshotQuery,
    failure_value: ForgeFailure,
) -> HashMap<ChangeRequestKey, ForgeRead<ChangeRequestSnapshot>> {
    query
        .base
        .targets
        .iter()
        .map(|(_, reference)| (change_request_key(reference), Err(failure_value.clone())))
        .collect()
}

fn fail_all_status(
    query: &StatusQuery,
    failure_value: ForgeFailure,
) -> HashMap<ChangeRequestKey, ForgeRead<ChangeRequestBrief>> {
    query
        .targets
        .iter()
        .map(|(_, reference)| (change_request_key(reference), Err(failure_value.clone())))
        .collect()
}

async fn fetch_snapshots(
    provider: &GitHubProvider,
    host: &str,
    query: &SnapshotQuery,
    cancellation: Cancellation,
    complete_checks: bool,
) -> HashMap<ChangeRequestKey, ForgeRead<ChangeRequestSnapshot>> {
    let output = match provider
        .status_output(
            host,
            &["-f".into(), format!("query={}", query.base.document)],
            cancellation.clone(),
        )
        .await
    {
        Ok(output) => output,
        Err(error) => return fail_all_snapshot(query, error),
    };
    let body = parse_json(&output.stdout);
    let mut bytes = output.stdout.len();
    let too_large = || {
        fail_all_snapshot(
            query,
            failure(
                ForgeFailureCode::TooLarge,
                "GitHub check details exceed the output size limit",
            ),
        )
    };
    if !complete_checks && body.as_ref().is_some_and(has_graphql_fields) {
        return map_snapshot_response(
            provider,
            body.as_ref().expect("checked body"),
            query,
            host,
            cancellation,
            complete_checks,
            &mut bytes,
        )
        .await;
    }
    if complete_checks && bytes > provider.limits().max_output_bytes {
        return too_large();
    }
    if let Some(body) = body.clone().filter(has_graphql_fields) {
        map_snapshot_response(
            provider,
            &body,
            query,
            host,
            cancellation,
            complete_checks,
            &mut bytes,
        )
        .await
    } else {
        fail_all_snapshot(query, response_failure(&output, body.as_ref()))
    }
}

fn status_queries<Query>(
    provider: &GitHubProvider,
    references: &[ChangeRequestRef],
    size: usize,
    build: impl Fn(&[ChangeRequestRef]) -> Result<Query, ForgeFailure>,
    query_of: impl Fn(&Query) -> &StatusQuery,
) -> (Vec<(String, Query)>, Vec<(ChangeRequestKey, ForgeFailure)>) {
    let mut failures = Vec::new();
    let mut by_host: Vec<(String, Vec<ChangeRequestRef>)> = Vec::new();
    for reference in references {
        if let Some(host_failure) = provider.host_failure(&reference.repository.host) {
            failures.push((change_request_key(reference), host_failure));
            continue;
        }
        if let Err(error) = checked_repository(reference) {
            failures.push((change_request_key(reference), error));
            continue;
        }
        let host = reference.repository.host.clone();
        if let Some((_, group)) = by_host.iter_mut().find(|(existing, _)| existing == &host) {
            group.push(reference.clone());
        } else {
            by_host.push((host, vec![reference.clone()]));
        }
    }
    let mut queries = Vec::new();
    let size = size.max(1);
    for (host, group) in by_host {
        let mut start = 0;
        while start < group.len() {
            let end = (start + size).min(group.len());
            match build(&group[start..end]) {
                Ok(query) => queries.push((host.clone(), query)),
                Err(error) => {
                    for reference in &group[start..end] {
                        failures.push((change_request_key(reference), error.clone()));
                    }
                }
            }
            start = end;
        }
    }
    let _ = query_of;
    (queries, failures)
}

pub(crate) async fn fetch_impl(
    provider: &GitHubProvider,
    references: &[ChangeRequestRef],
    cancellation: Cancellation,
) -> HashMap<ChangeRequestKey, ForgeRead<ChangeRequestSnapshot>> {
    fetch_snapshot_impl(provider, references, cancellation, false).await
}

pub(crate) async fn fetch_checks_impl(
    provider: &GitHubProvider,
    reference: &ChangeRequestRef,
    cancellation: Cancellation,
) -> ForgeRead<ChangeRequestSnapshot> {
    let query = match snapshot_query(
        std::slice::from_ref(reference),
        provider.limits().max_review_threads,
    ) {
        Ok(query) => query,
        Err(error) => return Err(error),
    };
    let results = fetch_snapshots(
        provider,
        &reference.repository.host,
        &query,
        cancellation,
        true,
    )
    .await;
    results
        .into_iter()
        .next()
        .map(|(_, result)| result)
        .unwrap_or_else(|| {
            Err(failure(
                ForgeFailureCode::Unavailable,
                "unexpected GitHub response",
            ))
        })
}

async fn fetch_snapshot_impl(
    provider: &GitHubProvider,
    references: &[ChangeRequestRef],
    cancellation: Cancellation,
    complete_checks: bool,
) -> HashMap<ChangeRequestKey, ForgeRead<ChangeRequestSnapshot>> {
    let mut results = HashMap::new();
    let max_threads = provider.limits().max_review_threads;
    let (queries, failures) = status_queries(
        provider,
        references,
        provider.limits().snapshot_batch_size,
        |chunk| snapshot_query(chunk, max_threads),
        |query: &SnapshotQuery| &query.base,
    );
    for (key, error) in failures {
        results.insert(key, Err(error));
    }
    for (host, query) in queries {
        for (key, result) in fetch_snapshots(
            provider,
            &host,
            &query,
            cancellation.clone(),
            complete_checks,
        )
        .await
        {
            results.insert(key, result);
        }
    }
    results
}

fn brief_failure_or_value(target: &StatusTarget<'_>) -> ForgeRead<ChangeRequestBrief> {
    let node = target.node.clone().unwrap_or(Value::Null);
    let node: BriefPull = serde_json::from_value(node).map_err(|_| target.failure.clone())?;
    if !matches!(node.state.as_str(), "OPEN" | "CLOSED" | "MERGED") {
        return Err(target.failure.clone());
    }
    Ok(ChangeRequestBrief {
        reference: target.reference.clone(),
        url: node.url,
        title: node.title,
        state: state_value(&node.state),
        draft: node.is_draft,
        mergeability: mergeability(&node.mergeable),
        review_decision: review_decision(node.review_decision.as_deref()),
        checks_rollup: checks_rollup(
            node.commits
                .nodes
                .first()
                .and_then(|commit| commit.commit.status_check_rollup.as_ref())
                .map(|rollup| rollup.state.as_str()),
        ),
    })
}

pub(crate) async fn fetch_briefs_impl(
    provider: &GitHubProvider,
    references: &[ChangeRequestRef],
    cancellation: Cancellation,
) -> HashMap<ChangeRequestKey, ForgeRead<ChangeRequestBrief>> {
    let mut results = HashMap::new();
    let (queries, failures) = status_queries(
        provider,
        references,
        provider.limits().brief_batch_size,
        brief_query,
        |query: &StatusQuery| query,
    );
    for (key, error) in failures {
        results.insert(key, Err(error));
    }
    for (host, query) in queries {
        let output = match provider
            .status_output(
                &host,
                &["-f".into(), format!("query={}", query.document)],
                cancellation.clone(),
            )
            .await
        {
            Ok(output) => output,
            Err(error) => {
                for (key, result) in fail_all_status(&query, error) {
                    results.insert(key, result);
                }
                continue;
            }
        };
        let body = parse_json(&output.stdout);
        if body.as_ref().is_some_and(has_graphql_fields) {
            for target in status_targets(body.as_ref().expect("checked body"), &query) {
                results.insert(target.key.clone(), brief_failure_or_value(&target));
            }
        } else {
            for (key, result) in fail_all_status(&query, response_failure(&output, body.as_ref())) {
                results.insert(key, result);
            }
        }
    }
    results
}
