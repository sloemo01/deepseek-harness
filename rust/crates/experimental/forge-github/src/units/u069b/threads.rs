//! Reads the review threads of a GitHub pull request at one head commit
//! through GraphQL.

use std::collections::HashSet;

use dsh_experimental_forge::units::u075a::{
    Cancellation, ChangeRequestRef, DiffSide, ForgeAnchor, ForgeCommentAuthor, ForgeCommentId,
    ForgeFailure, ForgeFailureCode, ForgePendingReview, ForgeReviewComment, ForgeReviewData,
    ForgeReviewEvent, ForgeReviewId, ForgeReviewThread, ForgeThreadId, ThreadSubject,
};
use dsh_prelude::serde::Deserialize;
use dsh_prelude::serde_json::{self, Value};

use super::common::GraphqlReader;
use super::urls::{checked_repository, is_commit};

const PAGE_SIZE: u64 = 100;
const WRITERS: &[&str] = &["ADMIN", "MAINTAIN", "WRITE"];

const COMMENT_FIELDS: &str = "id state createdAt url body viewerCanUpdate viewerCanDelete author { __typename login avatarUrl(size: 48) }";
const COMMENT_PAGE: &str = "comments(first: 100, after: $cursor) { pageInfo { hasNextPage endCursor } nodes { id state createdAt url body viewerCanUpdate viewerCanDelete author { __typename login avatarUrl(size: 48) } } }";
const THREAD_FIELDS: &str = "id isOutdated isResolved path diffSide startDiffSide line startLine originalLine originalStartLine subjectType
  viewerCanReply viewerCanResolve viewerCanUnresolve
  root: comments(first: 1) { nodes { diffHunk commit { oid } originalCommit { oid } } }
  comments(first: 100) { pageInfo { hasNextPage endCursor } nodes { id state createdAt url body viewerCanUpdate viewerCanDelete author { __typename login avatarUrl(size: 48) } } }";

/// First thread page with the head, viewer, permission, and pending review.
pub const REVIEW_QUERY: &str = r#"query($owner: String!, $name: String!, $number: Int!, $first: Int!) {
  viewer { login }
  repository(owner: $owner, name: $name) {
    isArchived viewerPermission
    pullRequest(number: $number) {
      id headRefOid locked viewerDidAuthor
      reviews(states: PENDING, first: 100) { nodes { id viewerDidAuthor comments { totalCount } } }
      reviewThreads(first: $first) { pageInfo { hasNextPage endCursor } nodes { id isOutdated isResolved path diffSide startDiffSide line startLine originalLine originalStartLine subjectType
  viewerCanReply viewerCanResolve viewerCanUnresolve
  root: comments(first: 1) { nodes { diffHunk commit { oid } originalCommit { oid } } }
  comments(first: 100) { pageInfo { hasNextPage endCursor } nodes { id state createdAt url body viewerCanUpdate viewerCanDelete author { __typename login avatarUrl(size: 48) } } } }
    }
  }
}"#;

/// Following thread page with the head it was read at.
pub const REVIEW_THREADS_QUERY: &str = r#"query($id: ID!, $cursor: String!, $first: Int!) {
  node(id: $id) { ... on PullRequest { headRefOid reviewThreads(first: $first, after: $cursor) { pageInfo { hasNextPage endCursor } nodes { id isOutdated isResolved path diffSide startDiffSide line startLine originalLine originalStartLine subjectType
  viewerCanReply viewerCanResolve viewerCanUnresolve
  root: comments(first: 1) { nodes { diffHunk commit { oid } originalCommit { oid } } }
  comments(first: 100) { pageInfo { hasNextPage endCursor } nodes { id state createdAt url body viewerCanUpdate viewerCanDelete author { __typename login avatarUrl(size: 48) } } } } } }
}"#;

/// Following comment page of one thread.
pub const THREAD_COMMENTS_QUERY: &str = r#"query($id: ID!, $cursor: String!) {
  node(id: $id) { ... on PullRequestReviewThread { comments(first: 100, after: $cursor) { pageInfo { hasNextPage endCursor } nodes { id state createdAt url body viewerCanUpdate viewerCanDelete author { __typename login avatarUrl(size: 48) } } } } }
}"#;

/// Bounds of one review read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReviewLimits {
    pub max_review_threads: u64,
    pub max_output_bytes: usize,
}

#[derive(Clone, Debug, Deserialize)]
struct PageInfo {
    #[serde(rename = "hasNextPage")]
    has_next_page: bool,
    #[serde(rename = "endCursor")]
    end_cursor: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct CommitNode {
    oid: String,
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
struct CommentNode {
    id: String,
    state: String,
    #[serde(rename = "createdAt")]
    created_at: String,
    url: Option<String>,
    body: String,
    #[serde(rename = "viewerCanUpdate")]
    viewer_can_update: bool,
    #[serde(rename = "viewerCanDelete")]
    viewer_can_delete: bool,
    author: Option<AuthorNode>,
}

#[derive(Clone, Debug, Deserialize)]
struct CommentPage {
    #[serde(rename = "pageInfo")]
    page_info: PageInfo,
    nodes: Vec<CommentNode>,
}

#[derive(Clone, Debug, Deserialize)]
struct RootComment {
    #[serde(rename = "diffHunk")]
    diff_hunk: String,
    commit: Option<CommitNode>,
    #[serde(rename = "originalCommit")]
    original_commit: Option<CommitNode>,
}

#[derive(Clone, Debug, Deserialize)]
struct RootConnection {
    nodes: Vec<RootComment>,
}

#[derive(Clone, Debug, Deserialize)]
struct ThreadNode {
    id: String,
    #[serde(rename = "isOutdated")]
    is_outdated: bool,
    #[serde(rename = "isResolved")]
    is_resolved: bool,
    path: String,
    #[serde(rename = "diffSide")]
    diff_side: String,
    #[serde(rename = "startDiffSide")]
    start_diff_side: Option<String>,
    line: Option<u64>,
    #[serde(rename = "startLine")]
    start_line: Option<u64>,
    #[serde(rename = "originalLine")]
    original_line: Option<u64>,
    #[serde(rename = "originalStartLine")]
    original_start_line: Option<u64>,
    #[serde(rename = "subjectType")]
    subject_type: String,
    #[serde(rename = "viewerCanReply")]
    viewer_can_reply: bool,
    #[serde(rename = "viewerCanResolve")]
    viewer_can_resolve: bool,
    #[serde(rename = "viewerCanUnresolve")]
    viewer_can_unresolve: bool,
    root: RootConnection,
    comments: CommentPage,
}

#[derive(Clone, Debug, Deserialize)]
struct ThreadPage {
    #[serde(rename = "pageInfo")]
    page_info: PageInfo,
    nodes: Vec<ThreadNode>,
}

#[derive(Clone, Debug, Deserialize)]
struct PendingNode {
    id: String,
    #[serde(rename = "viewerDidAuthor")]
    viewer_did_author: bool,
    comments: PendingComments,
}

#[derive(Clone, Debug, Deserialize)]
struct PendingComments {
    #[serde(rename = "totalCount")]
    total_count: u64,
}

#[derive(Clone, Debug, Deserialize)]
struct PendingConnection {
    nodes: Vec<PendingNode>,
}

#[derive(Clone, Debug, Deserialize)]
struct PullNode {
    id: String,
    #[serde(rename = "headRefOid")]
    head_ref_oid: String,
    locked: bool,
    #[serde(rename = "viewerDidAuthor")]
    viewer_did_author: bool,
    reviews: PendingConnection,
    #[serde(rename = "reviewThreads")]
    review_threads: ThreadPage,
}

#[derive(Clone, Debug, Deserialize)]
struct ViewerNode {
    login: String,
}

#[derive(Clone, Debug, Deserialize)]
struct RepositoryNode {
    #[serde(rename = "isArchived")]
    is_archived: bool,
    #[serde(rename = "viewerPermission")]
    viewer_permission: Option<String>,
    #[serde(rename = "pullRequest")]
    pull_request: Option<PullNode>,
}

#[derive(Clone, Debug, Deserialize)]
struct FirstData {
    viewer: Option<ViewerNode>,
    repository: Option<RepositoryNode>,
}

#[derive(Clone, Debug, Deserialize)]
struct FirstPage {
    data: FirstData,
}

#[derive(Clone, Debug, Deserialize)]
struct NextThreadNode {
    #[serde(rename = "headRefOid")]
    head_ref_oid: String,
    #[serde(rename = "reviewThreads")]
    review_threads: ThreadPage,
}

#[derive(Clone, Debug, Deserialize)]
struct NextThreadData {
    node: NextThreadNode,
}

#[derive(Clone, Debug, Deserialize)]
struct NextThreadPage {
    data: NextThreadData,
}

#[derive(Clone, Debug, Deserialize)]
struct CommentsNode {
    comments: CommentPage,
}

#[derive(Clone, Debug, Deserialize)]
struct CommentsData {
    node: CommentsNode,
}

#[derive(Clone, Debug, Deserialize)]
struct CommentsPage {
    data: CommentsData,
}

fn failure(code: ForgeFailureCode, message: impl Into<String>) -> ForgeFailure {
    ForgeFailure::new(code, message)
}

fn unexpected() -> ForgeFailure {
    failure(
        ForgeFailureCode::Unavailable,
        "unexpected GitHub response to the review thread read",
    )
}

fn parse<T: for<'de> Deserialize<'de>>(body: &Value) -> Result<T, ForgeFailure> {
    serde_json::from_value(body.clone()).map_err(|_| unexpected())
}

fn valid_commits(threads: &[ThreadNode]) -> bool {
    threads.iter().all(|thread| {
        thread.root.nodes.iter().all(|root| {
            root.commit
                .as_ref()
                .is_none_or(|commit| is_commit(&commit.oid))
                && root
                    .original_commit
                    .as_ref()
                    .is_none_or(|commit| is_commit(&commit.oid))
        })
    })
}

fn anchor(commit: String, start: Option<u64>, end: u64) -> ForgeAnchor {
    ForgeAnchor {
        commit,
        start_line: match start {
            Some(start) if (1..=end).contains(&start) => start,
            _ => end,
        },
        end_line: end,
    }
}

fn to_comment(node: &CommentNode) -> ForgeReviewComment {
    ForgeReviewComment {
        id: ForgeCommentId::from(node.id.clone()),
        author: node.author.as_ref().map(|author| ForgeCommentAuthor {
            login: author.login.clone(),
            avatar_url: author.avatar_url.clone(),
            bot: author.typename == "Bot",
        }),
        body: node.body.clone(),
        created_at: node.created_at.clone(),
        pending: node.state == "PENDING",
        url: node.url.clone(),
        viewer_can_edit: node.viewer_can_update,
        viewer_can_delete: node.viewer_can_delete,
    }
}

/// Map one thread. A thread whose first comment was written on a commit the
/// head no longer is has no position at that head.
pub fn to_thread(node: &ThreadNode, comments: &[CommentNode], head: &str) -> ForgeReviewThread {
    let root = node.root.nodes.first();
    let line_subject = node.subject_type != "FILE";
    let same_side = node.start_diff_side.is_none()
        || node.start_diff_side.as_deref() == Some(node.diff_side.as_str());
    let placed = line_subject
        && !node.is_outdated
        && node.line.is_some()
        && root
            .and_then(|root| root.commit.as_ref())
            .is_some_and(|commit| commit.oid.eq_ignore_ascii_case(head));
    ForgeReviewThread {
        id: ForgeThreadId::from(node.id.clone()),
        path: node.path.clone(),
        side: if node.diff_side == "LEFT" {
            DiffSide::L
        } else {
            DiffSide::R
        },
        subject: if line_subject {
            ThreadSubject::Line
        } else {
            ThreadSubject::File
        },
        current: if placed {
            node.line.map(|line| {
                anchor(
                    head.to_owned(),
                    if same_side { node.start_line } else { None },
                    line,
                )
            })
        } else {
            None
        },
        original: if line_subject {
            match (
                node.original_line,
                root.and_then(|root| root.original_commit.as_ref()),
            ) {
                (Some(line), Some(commit)) => Some(anchor(
                    commit.oid.clone(),
                    if same_side {
                        node.original_start_line
                    } else {
                        None
                    },
                    line,
                )),
                _ => None,
            }
        } else {
            None
        },
        diff_hunk: root
            .and_then(|root| (!root.diff_hunk.is_empty()).then(|| root.diff_hunk.clone())),
        resolved: node.is_resolved,
        viewer_can_reply: node.viewer_can_reply,
        viewer_can_resolve: if node.is_resolved {
            node.viewer_can_unresolve
        } else {
            node.viewer_can_resolve
        },
        comments: comments.iter().map(to_comment).collect(),
    }
}

fn review_data(
    head_sha: &str,
    viewer: Option<String>,
    threads: Vec<ForgeReviewThread>,
    truncated: bool,
    pending_review: Option<ForgePendingReview>,
    viewer_can_review: bool,
    review_events: Vec<ForgeReviewEvent>,
) -> ForgeReviewData {
    ForgeReviewData {
        head_sha: head_sha.to_owned(),
        viewer,
        threads,
        truncated,
        pending_review,
        viewer_can_review,
        review_events,
    }
}

async fn graphql_page(
    read: &dyn GraphqlReader,
    host: &str,
    variables: &[String],
    cancellation: Cancellation,
) -> Result<(Value, usize), ForgeFailure> {
    let mut args = vec![
        "api".to_owned(),
        "graphql".to_owned(),
        "--hostname".to_owned(),
        host.to_owned(),
    ];
    args.extend(variables.iter().cloned());
    let body = read.read_graphql(&args, cancellation).await?;
    let bytes = serde_json::to_string(&body)
        .map(|text| text.len())
        .unwrap_or(usize::MAX);
    Ok((body, bytes))
}

/// Read review threads while the pull request head is `head_sha`. Every
/// following thread page names the head again; comment pages are pinned to the
/// immutable thread node and do not.
pub async fn read_review_threads(
    read: &dyn GraphqlReader,
    reference: &ChangeRequestRef,
    head_sha: &str,
    limits: ReviewLimits,
    cancellation: Cancellation,
) -> Result<ForgeReviewData, ForgeFailure> {
    let repository = checked_repository(reference)?;
    let unexpected_failure = unexpected();
    let stale = |head: &str| {
        (!head.eq_ignore_ascii_case(head_sha)).then(|| {
            failure(
                ForgeFailureCode::Stale,
                format!("the pull request head moved from {head_sha} to {head}"),
            )
        })
    };
    let first_variables = vec![
        "-f".to_owned(),
        format!("query={REVIEW_QUERY}"),
        "-f".to_owned(),
        format!("owner={}", repository.owner),
        "-f".to_owned(),
        format!("name={}", repository.name),
        "-F".to_owned(),
        format!("number={}", reference.number),
        "-F".to_owned(),
        format!("first={}", PAGE_SIZE.min(limits.max_review_threads)),
    ];
    let (first_body, mut bytes) = graphql_page(
        read,
        &repository.host,
        &first_variables,
        cancellation.clone(),
    )
    .await?;
    let first: FirstPage = parse(&first_body)?;
    let Some(repository_node) = first.data.repository else {
        return Err(failure(
            ForgeFailureCode::NotFound,
            format!("pull request {} was not found", reference.number),
        ));
    };
    let Some(pull) = repository_node.pull_request else {
        return Err(failure(
            ForgeFailureCode::NotFound,
            format!("pull request {} was not found", reference.number),
        ));
    };
    if let Some(moved) = stale(&pull.head_ref_oid) {
        return Err(moved);
    }
    if !valid_commits(&pull.review_threads.nodes) {
        return Err(unexpected_failure);
    }
    let pull_id = pull.id.clone();
    let pull_locked = pull.locked;
    let pull_viewer_did_author = pull.viewer_did_author;
    let pending_nodes = pull.reviews.nodes;
    let mut page = pull.review_threads;
    let mut threads = Vec::new();
    let viewer = first.data.viewer.map(|viewer| viewer.login);
    let pending_review = pending_nodes
        .iter()
        .find(|review| review.viewer_did_author)
        .map(|review| ForgePendingReview {
            id: ForgeReviewId::from(review.id.clone()),
            comments: review.comments.total_count,
        });
    let viewer_can_review = !repository_node.is_archived
        && (!pull_locked
            || WRITERS.contains(&repository_node.viewer_permission.as_deref().unwrap_or("")));
    let review_events = if !viewer_can_review {
        Vec::new()
    } else if pull_viewer_did_author {
        vec![ForgeReviewEvent::Comment]
    } else {
        vec![
            ForgeReviewEvent::Comment,
            ForgeReviewEvent::Approve,
            ForgeReviewEvent::RequestChanges,
        ]
    };
    let mut cursors = HashSet::new();
    loop {
        let remaining = limits
            .max_review_threads
            .saturating_sub(threads.len() as u64);
        let take = remaining.min(page.nodes.len() as u64) as usize;
        for node in page.nodes.iter().take(take) {
            let mut comments = node.comments.nodes.clone();
            let mut comment_cursors = HashSet::new();
            let mut more = node.comments.page_info.clone();
            while more.has_next_page {
                let Some(cursor) = more.end_cursor.clone() else {
                    return Err(failure(
                        ForgeFailureCode::Unavailable,
                        "GitHub review comment pagination did not advance",
                    ));
                };
                if !comment_cursors.insert(cursor.clone()) {
                    return Err(failure(
                        ForgeFailureCode::Unavailable,
                        "GitHub review comment pagination did not advance",
                    ));
                }
                let variables = vec![
                    "-f".to_owned(),
                    format!("query={THREAD_COMMENTS_QUERY}"),
                    "-f".to_owned(),
                    format!("id={}", node.id),
                    "-f".to_owned(),
                    format!("cursor={cursor}"),
                ];
                let (next_body, next_bytes) =
                    graphql_page(read, &repository.host, &variables, cancellation.clone()).await?;
                let next: CommentsPage = parse(&next_body)?;
                bytes += next_bytes;
                if bytes > limits.max_output_bytes {
                    return Ok(review_data(
                        head_sha,
                        viewer,
                        threads,
                        true,
                        pending_review,
                        viewer_can_review,
                        review_events,
                    ));
                }
                if !valid_comment_page(&next.data.node.comments.nodes) {
                    return Err(unexpected());
                }
                more = next.data.node.comments.page_info;
                comments.extend(next.data.node.comments.nodes);
            }
            if !comments.is_empty() {
                threads.push(to_thread(node, &comments, head_sha));
            }
        }
        if threads.len() as u64 >= limits.max_review_threads || !page.page_info.has_next_page {
            return Ok(review_data(
                head_sha,
                viewer,
                threads,
                page.page_info.has_next_page,
                pending_review,
                viewer_can_review,
                review_events,
            ));
        }
        let Some(cursor) = page.page_info.end_cursor.clone() else {
            return Err(failure(
                ForgeFailureCode::Unavailable,
                "GitHub review thread pagination did not advance",
            ));
        };
        if !cursors.insert(cursor.clone()) {
            return Err(failure(
                ForgeFailureCode::Unavailable,
                "GitHub review thread pagination did not advance",
            ));
        }
        let variables = vec![
            "-f".to_owned(),
            format!("query={REVIEW_THREADS_QUERY}"),
            "-f".to_owned(),
            format!("id={pull_id}"),
            "-f".to_owned(),
            format!("cursor={cursor}"),
            "-F".to_owned(),
            format!(
                "first={}",
                PAGE_SIZE.min(limits.max_review_threads - threads.len() as u64)
            ),
        ];
        let (next_body, next_bytes) =
            graphql_page(read, &repository.host, &variables, cancellation.clone()).await?;
        let next: NextThreadPage = parse(&next_body)?;
        if let Some(moved) = stale(&next.data.node.head_ref_oid) {
            return Err(moved);
        }
        if !valid_commits(&next.data.node.review_threads.nodes) {
            return Err(unexpected());
        }
        bytes += next_bytes;
        if bytes > limits.max_output_bytes {
            return Ok(review_data(
                head_sha,
                viewer,
                threads,
                true,
                pending_review,
                viewer_can_review,
                review_events,
            ));
        }
        page = next.data.node.review_threads;
    }
}

fn valid_comment_page(_nodes: &[CommentNode]) -> bool {
    true
}
