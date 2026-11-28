//! Lists of the signed-in user's open pull requests through the GitHub
//! GraphQL search.

use std::collections::HashMap;

use dsh_experimental_forge::units::u075a::{
    Cancellation, ChangeRequestIssue, ChangeRequestRef, ChangeRequestSummary,
    ChangeRequestViewerReview, ChecksRollup, ForgeCommentAuthor, ForgeFailure, ForgeFailureCode,
    ForgeRepository, ForgeViewerFilter, ForgeViewerList, ForgeViewerQuery, IssueState,
    ReviewDecision, ReviewVerdict, ViewerRequest,
};
use dsh_prelude::serde::Deserialize;
use dsh_prelude::serde_json::{self, Value};

use super::common::GraphqlReader;
use super::urls::is_segment;

/// The lists GitHub search reads, each the same search the GitHub pull
/// request page offers.
pub const VIEWER_FILTERS: [ForgeViewerFilter; 3] = [
    ForgeViewerFilter::ReviewRequested,
    ForgeViewerFilter::Authored,
    ForgeViewerFilter::Involved,
];

const CLOSING_ISSUES: usize = 3;

fn qualifier(filter: ForgeViewerFilter) -> &'static str {
    match filter {
        ForgeViewerFilter::ReviewRequested => "review-requested:@me",
        ForgeViewerFilter::Authored => "author:@me",
        ForgeViewerFilter::Involved => "involves:@me -author:@me -review-requested:@me",
    }
}

/// One page of one list with the signed-in user.
pub const VIEWER_LIST_QUERY: &str = r#"query($q: String!, $first: Int!) {
  viewer { login }
  search(type: ISSUE, query: $q, first: $first) { issueCount nodes { __typename ... on PullRequest { number title url isDraft updatedAt headRefOid reviewDecision
  repository { name owner { login } }
  author { __typename login avatarUrl }
  commits(last: 1) { nodes { commit { statusCheckRollup { state } } } }
  viewerLatestReview { state commit { oid } }
  viewerLatestReviewRequest { requestedReviewer { __typename ... on Team { combinedSlug } } }
  closingIssuesReferences(first: 3) { totalCount nodes { number title state url repository { name owner { login } } } } } }
}"#;

/// The size of every list in one request.
pub const VIEWER_COUNT_QUERY: &str = r#"query($review: String!, $authored: String!, $involved: String!) {
  review: search(type: ISSUE, query: $review, first: 0) { issueCount }
  authored: search(type: ISSUE, query: $authored, first: 0) { issueCount }
  involved: search(type: ISSUE, query: $involved, first: 0) { issueCount }
}"#;

#[derive(Clone, Debug, Deserialize)]
struct OwnerNode {
    login: String,
}

#[derive(Clone, Debug, Deserialize)]
struct RepositoryNode {
    name: String,
    owner: OwnerNode,
}

#[derive(Clone, Debug, Deserialize)]
struct AuthorNode {
    #[serde(rename = "__typename")]
    typename: String,
    login: String,
    #[serde(rename = "avatarUrl")]
    avatar_url: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct RollupNode {
    state: String,
}

#[derive(Clone, Debug, Deserialize)]
struct CommitValue {
    #[serde(rename = "statusCheckRollup")]
    status_check_rollup: Option<RollupNode>,
}

#[derive(Clone, Debug, Deserialize)]
struct CommitWrapper {
    commit: CommitValue,
}

#[derive(Clone, Debug, Deserialize)]
struct CommitsNode {
    nodes: Vec<CommitWrapper>,
}

#[derive(Clone, Debug, Deserialize)]
struct ReviewCommit {
    oid: String,
}

#[derive(Clone, Debug, Deserialize)]
struct LatestReview {
    state: String,
    commit: Option<ReviewCommit>,
}

#[derive(Clone, Debug, Deserialize)]
struct RequestedReviewer {
    #[serde(rename = "__typename")]
    typename: String,
    #[serde(rename = "combinedSlug")]
    combined_slug: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct LatestReviewRequest {
    #[serde(rename = "requestedReviewer")]
    requested_reviewer: Option<RequestedReviewer>,
}

#[derive(Clone, Debug, Deserialize)]
struct ClosingIssue {
    number: u64,
    title: String,
    state: String,
    url: String,
    repository: RepositoryNode,
}

#[derive(Clone, Debug, Deserialize)]
struct ClosingIssues {
    #[serde(rename = "totalCount")]
    total_count: u64,
    nodes: Vec<ClosingIssue>,
}

#[derive(Clone, Debug, Deserialize)]
struct RowNode {
    #[serde(rename = "__typename")]
    typename: String,
    number: u64,
    title: String,
    url: String,
    #[serde(rename = "isDraft")]
    is_draft: bool,
    #[serde(rename = "updatedAt")]
    updated_at: String,
    #[serde(rename = "headRefOid")]
    head_ref_oid: String,
    #[serde(rename = "reviewDecision")]
    review_decision: Option<String>,
    repository: RepositoryNode,
    author: Option<AuthorNode>,
    commits: CommitsNode,
    #[serde(rename = "viewerLatestReview")]
    viewer_latest_review: Option<LatestReview>,
    #[serde(rename = "viewerLatestReviewRequest")]
    viewer_latest_review_request: Option<LatestReviewRequest>,
    #[serde(rename = "closingIssuesReferences")]
    closing_issues_references: ClosingIssues,
}

#[derive(Clone, Debug, Deserialize)]
struct SearchNode {
    #[serde(rename = "issueCount")]
    issue_count: u64,
    nodes: Vec<Value>,
}

#[derive(Clone, Debug, Deserialize)]
struct ViewerData {
    viewer: ViewerLogin,
    search: SearchNode,
}

#[derive(Clone, Debug, Deserialize)]
struct ViewerLogin {
    login: String,
}

#[derive(Clone, Debug, Deserialize)]
struct ListPage {
    data: ViewerData,
}

#[derive(Clone, Debug, Deserialize)]
struct CountSearch {
    #[serde(rename = "issueCount")]
    issue_count: u64,
}

#[derive(Clone, Debug, Deserialize)]
struct CountData {
    review: CountSearch,
    authored: CountSearch,
    involved: CountSearch,
}

#[derive(Clone, Debug, Deserialize)]
struct CountPage {
    data: CountData,
}

fn failure(code: ForgeFailureCode, message: impl Into<String>) -> ForgeFailure {
    ForgeFailure::new(code, message)
}

/// Build the search text of one list, most recently updated first.
pub fn search_text(
    filter: ForgeViewerFilter,
    repository: Option<&dsh_experimental_forge::units::u075a::ViewerRepository>,
) -> Option<String> {
    if let Some(repository) = repository {
        if !is_segment(&repository.owner) || !is_segment(&repository.name) {
            return None;
        }
    }
    let scope = repository
        .map(|repository| format!(" repo:{}/{}", repository.owner, repository.name))
        .unwrap_or_default();
    Some(format!(
        "is:pr is:open archived:false {}{scope} sort:updated-desc",
        qualifier(filter)
    ))
}

fn checks_rollup(state: Option<&str>) -> ChecksRollup {
    match state {
        None => ChecksRollup::None,
        Some("SUCCESS") => ChecksRollup::Success,
        Some("FAILURE" | "ERROR") => ChecksRollup::Failure,
        Some(_) => ChecksRollup::Pending,
    }
}

fn review_decision(value: Option<&str>) -> ReviewDecision {
    match value {
        Some("APPROVED") => ReviewDecision::Approved,
        Some("CHANGES_REQUESTED") => ReviewDecision::ChangesRequested,
        Some("REVIEW_REQUIRED") => ReviewDecision::ReviewRequired,
        _ => ReviewDecision::None,
    }
}

fn verdict(state: &str) -> Option<ReviewVerdict> {
    match state {
        "APPROVED" => Some(ReviewVerdict::Approved),
        "CHANGES_REQUESTED" => Some(ReviewVerdict::ChangesRequested),
        "COMMENTED" => Some(ReviewVerdict::Commented),
        "DISMISSED" => Some(ReviewVerdict::Dismissed),
        _ => None,
    }
}

/// Map one search result, omitting repositories this provider cannot address.
pub fn summary_of(host: &str, row: &RowNode) -> Option<ChangeRequestSummary> {
    let owner = row.repository.owner.login.clone();
    let name = row.repository.name.clone();
    if !is_segment(&owner) || !is_segment(&name) {
        return None;
    }
    let repository = ForgeRepository::new("github", host, owner, name);
    let review = row.viewer_latest_review.as_ref();
    let review_verdict = review.and_then(|review| verdict(&review.state));
    let reviewer = row
        .viewer_latest_review_request
        .as_ref()
        .and_then(|request| request.requested_reviewer.as_ref());
    let closing_issues = row
        .closing_issues_references
        .nodes
        .iter()
        .filter_map(|issue| {
            let issue_owner = issue.repository.owner.login.clone();
            let issue_name = issue.repository.name.clone();
            if !is_segment(&issue_owner) || !is_segment(&issue_name) {
                return None;
            }
            Some(ChangeRequestIssue {
                repository: ForgeRepository::new("github", host, issue_owner, issue_name),
                number: issue.number,
                title: issue.title.clone(),
                state: if issue.state == "OPEN" {
                    IssueState::Open
                } else {
                    IssueState::Closed
                },
                url: issue.url.clone(),
            })
        })
        .collect::<Vec<_>>();
    Some(ChangeRequestSummary {
        reference: ChangeRequestRef {
            repository,
            number: row.number,
        },
        url: row.url.clone(),
        title: row.title.clone(),
        draft: row.is_draft,
        author: row.author.as_ref().map(|author| ForgeCommentAuthor {
            login: author.login.clone(),
            avatar_url: author.avatar_url.clone(),
            bot: author.typename == "Bot",
        }),
        head_sha: row.head_ref_oid.clone(),
        checks_rollup: checks_rollup(
            row.commits
                .nodes
                .first()
                .and_then(|node| node.commit.status_check_rollup.as_ref())
                .map(|rollup| rollup.state.as_str()),
        ),
        review_decision: review_decision(row.review_decision.as_deref()),
        viewer_review: match (review, review_verdict) {
            (Some(review), Some(verdict)) => Some(ChangeRequestViewerReview {
                verdict,
                reviewed_sha: review.commit.as_ref().map(|commit| commit.oid.clone()),
            }),
            _ => None,
        },
        viewer_request: reviewer.map(|reviewer| ViewerRequest {
            team: if reviewer.typename == "Team" {
                reviewer.combined_slug.clone()
            } else {
                None
            },
        }),
        closing_issues_truncated: row.closing_issues_references.total_count
            > row.closing_issues_references.nodes.len() as u64,
        closing_issues,
        updated_at: row.updated_at.clone(),
    })
}

/// Read one viewer list through one search request. Search rows that are not
/// pull requests this provider can address are left out.
pub async fn read_viewer_list(
    read: &dyn GraphqlReader,
    query: &ForgeViewerQuery,
    cancellation: Cancellation,
) -> Result<ForgeViewerList, ForgeFailure> {
    let Some(text) = search_text(query.filter, query.repository.as_ref()) else {
        return Err(failure(
            ForgeFailureCode::NotFound,
            "the repository name cannot be searched",
        ));
    };
    let args = vec![
        "api".to_owned(),
        "graphql".to_owned(),
        "--hostname".to_owned(),
        query.host.clone(),
        "-f".to_owned(),
        format!("query={VIEWER_LIST_QUERY}"),
        "-f".to_owned(),
        format!("q={text}"),
        "-F".to_owned(),
        format!("first={}", query.limit),
    ];
    let body = read.read_graphql(&args, cancellation).await?;
    let page: ListPage = serde_json::from_value(body).map_err(|_| {
        failure(
            ForgeFailureCode::Unavailable,
            "unexpected GitHub response to the pull request search",
        )
    })?;
    let mut items = Vec::new();
    for node in page.data.search.nodes {
        let Ok(row) = serde_json::from_value::<RowNode>(node) else {
            continue;
        };
        if row.typename != "PullRequest" || row.number == 0 {
            continue;
        }
        if let Some(item) = summary_of(&query.host, &row) {
            items.push(item);
        }
    }
    Ok(ForgeViewerList {
        viewer: page.data.viewer.login,
        items,
        total: page.data.search.issue_count,
    })
}

/// Count every viewer list on one host in one request.
pub async fn count_viewer_lists(
    read: &dyn GraphqlReader,
    host: &str,
    cancellation: Cancellation,
) -> Result<HashMap<ForgeViewerFilter, u64>, ForgeFailure> {
    let text =
        |filter: ForgeViewerFilter| format!("is:pr is:open archived:false {}", qualifier(filter));
    let args = vec![
        "api".to_owned(),
        "graphql".to_owned(),
        "--hostname".to_owned(),
        host.to_owned(),
        "-f".to_owned(),
        format!("query={VIEWER_COUNT_QUERY}"),
        "-f".to_owned(),
        format!("review={}", text(ForgeViewerFilter::ReviewRequested)),
        "-f".to_owned(),
        format!("authored={}", text(ForgeViewerFilter::Authored)),
        "-f".to_owned(),
        format!("involved={}", text(ForgeViewerFilter::Involved)),
    ];
    let body = read.read_graphql(&args, cancellation).await?;
    let page: CountPage = serde_json::from_value(body).map_err(|_| {
        failure(
            ForgeFailureCode::Unavailable,
            "unexpected GitHub response to the pull request count",
        )
    })?;
    Ok(HashMap::from([
        (
            ForgeViewerFilter::ReviewRequested,
            page.data.review.issue_count,
        ),
        (ForgeViewerFilter::Authored, page.data.authored.issue_count),
        (ForgeViewerFilter::Involved, page.data.involved.issue_count),
    ]))
}
