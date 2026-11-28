//! GitHub writes to review threads and the pending review through GraphQL
//! mutations, each after a check of the head.

use std::collections::BTreeMap;
use std::sync::Arc;

use dsh_experimental_forge::units::u075a::{
    Cancellation, ForgeFailure, ForgeLineComment, ForgeReviewEvent, ForgeReviewWrite,
    ForgeReviewWriteResult, WriteFailureCode,
};
use dsh_prelude::serde_json::{Map, Value, json};

use super::common::{GhRunner, GraphqlMutation, GraphqlReader, MutationResult, send_mutation};
use super::urls::checked_repository;

/// The pull request, its head, and the signed-in user's pending review.
pub const WRITE_CHECK_QUERY: &str = r#"query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) { pullRequest(number: $number) { id headRefOid reviews(states: PENDING, first: 100) { nodes { id viewerDidAuthor } } } }
}"#;

/// The same check plus the pull request that holds the thread or comment target.
pub const WRITE_TARGET_CHECK_QUERY: &str = r#"query($owner: String!, $name: String!, $number: Int!, $target: ID!) {
  repository(owner: $owner, name: $name) { pullRequest(number: $number) { id headRefOid reviews(states: PENDING, first: 100) { nodes { id viewerDidAuthor } } } }
  target: node(id: $target) { ... on PullRequestReviewThread { pullRequest { id } } ... on PullRequestReviewComment { pullRequest { id } } }
}"#;

/// Start a pending review at a commit, with the line threads of `threads`.
pub const ADD_REVIEW_MUTATION: &str = r#"mutation($pull: ID!, $commit: GitObjectID!, $threads: [DraftPullRequestReviewThread]) {
  addPullRequestReview(input: { pullRequestId: $pull, commitOID: $commit, threads: $threads }) { pullRequestReview { id } }
}"#;

/// Add one line thread to a pending review.
pub const ADD_THREAD_MUTATION: &str = r#"mutation($review: ID!, $path: String!, $body: String!, $line: Int!, $side: DiffSide!, $startLine: Int, $startSide: DiffSide) {
  addPullRequestReviewThread(input: {
    pullRequestReviewId: $review, path: $path, body: $body, line: $line, side: $side, startLine: $startLine, startSide: $startSide
  }) { thread { id } }
}"#;

/// Reply to a thread, inside the pending review `review` when it is set.
pub const REPLY_MUTATION: &str = r#"mutation($thread: ID!, $body: String!, $review: ID) {
  addPullRequestReviewThreadReply(input: { pullRequestReviewThreadId: $thread, body: $body, pullRequestReviewId: $review }) { comment { id } }
}"#;

/// Mark a thread resolved.
pub const RESOLVE_MUTATION: &str = "mutation($thread: ID!) { resolveReviewThread(input: { threadId: $thread }) { thread { id } } }";

/// Mark a thread unresolved.
pub const UNRESOLVE_MUTATION: &str = "mutation($thread: ID!) { unresolveReviewThread(input: { threadId: $thread }) { thread { id } } }";

/// Replace the text of a review comment.
pub const EDIT_COMMENT_MUTATION: &str = r#"mutation($comment: ID!, $body: String!) {
  updatePullRequestReviewComment(input: { pullRequestReviewCommentId: $comment, body: $body }) { pullRequestReviewComment { id } }
}"#;

/// Delete a review comment.
pub const DELETE_COMMENT_MUTATION: &str = "mutation($comment: ID!) { deletePullRequestReviewComment(input: { id: $comment }) { clientMutationId } }";

/// Submit a pending review with a decision and summary.
pub const SUBMIT_REVIEW_MUTATION: &str = r#"mutation($review: ID!, $event: PullRequestReviewEvent!, $body: String) {
  submitPullRequestReview(input: { pullRequestReviewId: $review, event: $event, body: $body }) { pullRequestReview { id } }
}"#;

/// Delete a pending review with its comments.
pub const DELETE_REVIEW_MUTATION: &str = "mutation($review: ID!) { deletePullRequestReview(input: { pullRequestReviewId: $review }) { pullRequestReview { id } } }";

fn event_name(event: ForgeReviewEvent) -> &'static str {
    match event {
        ForgeReviewEvent::Comment => "COMMENT",
        ForgeReviewEvent::Approve => "APPROVE",
        ForgeReviewEvent::RequestChanges => "REQUEST_CHANGES",
    }
}

fn write_failure(code: WriteFailureCode, message: impl Into<String>) -> ForgeReviewWriteResult {
    ForgeReviewWriteResult::failed(code, message)
}

fn done(sent: MutationResult) -> ForgeReviewWriteResult {
    match sent {
        MutationResult::Ok { .. } => ForgeReviewWriteResult::Ok,
        MutationResult::Failed { message } => write_failure(WriteFailureCode::Failed, message),
        MutationResult::Unknown { message } => write_failure(WriteFailureCode::Unknown, message),
    }
}

fn object<const N: usize>(entries: [(&str, Value); N]) -> BTreeMap<String, Value> {
    entries
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
}

async fn send_one(
    gh: &Arc<dyn GhRunner>,
    host: &str,
    mutation_value: GraphqlMutation,
    cancellation: Cancellation,
) -> MutationResult {
    send_mutation(gh, host, &mutation_value, cancellation).await
}

fn mutation(query: &str, field: &str, variables: BTreeMap<String, Value>) -> GraphqlMutation {
    GraphqlMutation::new(query, field, variables)
}

fn missing_review(review: &str) -> ForgeReviewWriteResult {
    write_failure(
        WriteFailureCode::Failed,
        format!("the pending review {review} is no longer the signed-in user's pending review"),
    )
}

/// The thread or comment a write changes, or `None` for a write to the pull
/// request's pending review.
pub fn target_of(write: &ForgeReviewWrite) -> Option<String> {
    match write {
        ForgeReviewWrite::Reply { thread, .. } | ForgeReviewWrite::Resolve { thread, .. } => {
            Some(thread.0.clone())
        }
        ForgeReviewWrite::EditComment { comment, .. }
        | ForgeReviewWrite::DeleteComment { comment, .. } => Some(comment.0.clone()),
        ForgeReviewWrite::AddPending { .. }
        | ForgeReviewWrite::SubmitPending { .. }
        | ForgeReviewWrite::DiscardPending { .. } => None,
    }
}

/// The fields of a line thread in a pending review, for one side of the diff.
pub fn draft_thread(comment: &ForgeLineComment) -> Map<String, Value> {
    let side = if comment.side == dsh_experimental_forge::units::u075a::DiffSide::L {
        "LEFT"
    } else {
        "RIGHT"
    };
    let mut draft = Map::new();
    draft.insert("path".into(), json!(comment.path));
    draft.insert("body".into(), json!(comment.body));
    draft.insert("line".into(), json!(comment.end_line));
    draft.insert("side".into(), json!(side));
    if comment.start_line == comment.end_line {
        draft.insert("startLine".into(), Value::Null);
        draft.insert("startSide".into(), Value::Null);
    } else {
        draft.insert("startLine".into(), json!(comment.start_line));
        draft.insert("startSide".into(), json!(side));
    }
    draft
}

struct CheckedPull {
    id: String,
    head: String,
    pending: Option<String>,
    target_pull: Option<String>,
    target_was_queried: bool,
}

fn parse_check(body: &Value, target_was_queried: bool) -> Option<CheckedPull> {
    let pull = body.get("data")?.get("repository")?.get("pullRequest")?;
    if pull.is_null() {
        return None;
    }
    let id = pull.get("id")?.as_str()?.to_owned();
    let head = pull.get("headRefOid")?.as_str()?.to_owned();
    let nodes = pull.get("reviews")?.get("nodes")?.as_array()?;
    let mut pending = None;
    for review in nodes {
        let review_id = review.get("id")?.as_str()?;
        let authored = review.get("viewerDidAuthor")?.as_bool()?;
        if authored && pending.is_none() {
            pending = Some(review_id.to_owned());
        }
    }
    let target_pull = if target_was_queried {
        let target = body.get("data")?.get("target");
        match target {
            None | Some(Value::Null) => None,
            Some(value) => value
                .get("pullRequest")
                .and_then(|pull| pull.get("id"))
                .and_then(Value::as_str)
                .map(str::to_owned),
        }
    } else {
        None
    };
    Some(CheckedPull {
        id,
        head,
        pending,
        target_pull,
        target_was_queried,
    })
}

/// Write to the review threads or the pending review of a pull request. Every
/// mutation is sent once as JSON on stdin and ambiguous outcomes stay unknown.
pub async fn write_github_review(
    read: &dyn GraphqlReader,
    gh: &Arc<dyn GhRunner>,
    reference: &dsh_experimental_forge::units::u075a::ChangeRequestRef,
    write: &ForgeReviewWrite,
    cancellation: Cancellation,
) -> Result<ForgeReviewWriteResult, ForgeFailure> {
    let repository = match checked_repository(reference) {
        Ok(repository) => repository,
        Err(error) => return Ok(write_failure(WriteFailureCode::Failed, error.message)),
    };
    let target = target_of(write);
    let query = if target.is_none() {
        WRITE_CHECK_QUERY
    } else {
        WRITE_TARGET_CHECK_QUERY
    };
    let mut args = vec![
        "api".to_owned(),
        "graphql".to_owned(),
        "--hostname".to_owned(),
        repository.host.clone(),
        "-f".to_owned(),
        format!("query={query}"),
        "-f".to_owned(),
        format!("owner={}", repository.owner),
        "-f".to_owned(),
        format!("name={}", repository.name),
        "-F".to_owned(),
        format!("number={}", reference.number),
    ];
    if let Some(target) = &target {
        args.extend(["-f".to_owned(), format!("target={target}")]);
    }
    let body = match read.read_graphql(&args, cancellation.clone()).await {
        Ok(body) => body,
        Err(failure) => return Ok(write_failure(WriteFailureCode::Failed, failure.message)),
    };
    let Some(pull) = parse_check(&body, target.is_some()) else {
        return Ok(write_failure(
            WriteFailureCode::Failed,
            "unexpected GitHub response to the pull request check",
        ));
    };
    let head_sha = write.head_sha();
    if !pull.head.eq_ignore_ascii_case(head_sha) {
        return Ok(write_failure(
            WriteFailureCode::Stale,
            format!(
                "the pull request head moved from {head_sha} to {}",
                pull.head
            ),
        ));
    }
    if let Some(target) = &target {
        if pull.target_pull.as_deref() != Some(pull.id.as_str()) {
            return Ok(write_failure(
                WriteFailureCode::Failed,
                format!(
                    "{target} is not a review thread or comment of pull request {}",
                    reference.number
                ),
            ));
        }
    }
    cancellation.throw_if_cancelled()?;

    let pending_review = |head_sha: String, pull_id: String, pending: Option<String>| {
        let gh = Arc::clone(gh);
        let host = repository.host.clone();
        let cancellation = cancellation.clone();
        async move {
            if let Some(pending) = pending {
                return Ok(pending);
            }
            let started = send_one(
                &gh,
                &host,
                mutation(
                    ADD_REVIEW_MUTATION,
                    "addPullRequestReview",
                    object([
                        ("pull", json!(pull_id)),
                        ("commit", json!(head_sha)),
                        ("threads", Value::Null),
                    ]),
                ),
                cancellation,
            )
            .await;
            match started {
                MutationResult::Ok { payload } => payload
                    .get("pullRequestReview")
                    .and_then(|review| review.get("id"))
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or_else(|| {
                        write_failure(
                            WriteFailureCode::Unknown,
                            "unexpected GitHub response to starting a pending review",
                        )
                    }),
                MutationResult::Failed { message } => {
                    Err(write_failure(WriteFailureCode::Failed, message))
                }
                MutationResult::Unknown { message } => {
                    Err(write_failure(WriteFailureCode::Unknown, message))
                }
            }
        }
    };

    let result = match write {
        ForgeReviewWrite::Reply {
            thread,
            body,
            pending: wants_pending,
            ..
        } => {
            if !wants_pending && pull.pending.is_some() {
                return Ok(write_failure(
                    WriteFailureCode::Failed,
                    "GitHub adds a reply to the pending review while one exists; submit or discard it first",
                ));
            }
            let review_id = if *wants_pending {
                match pending_review(head_sha.to_owned(), pull.id.clone(), pull.pending.clone())
                    .await
                {
                    Ok(id) => Value::String(id),
                    Err(result) => return Ok(result),
                }
            } else {
                Value::Null
            };
            done(
                send_one(
                    gh,
                    &repository.host,
                    mutation(
                        REPLY_MUTATION,
                        "addPullRequestReviewThreadReply",
                        object([
                            ("thread", json!(thread.0.as_str())),
                            ("body", json!(body)),
                            ("review", review_id),
                        ]),
                    ),
                    cancellation.clone(),
                )
                .await,
            )
        }
        ForgeReviewWrite::Resolve {
            thread, resolved, ..
        } => {
            let (query, field) = if *resolved {
                (RESOLVE_MUTATION, "resolveReviewThread")
            } else {
                (UNRESOLVE_MUTATION, "unresolveReviewThread")
            };
            done(
                send_one(
                    gh,
                    &repository.host,
                    mutation(query, field, object([("thread", json!(thread.0.as_str()))])),
                    cancellation.clone(),
                )
                .await,
            )
        }
        ForgeReviewWrite::EditComment { comment, body, .. } => done(
            send_one(
                gh,
                &repository.host,
                mutation(
                    EDIT_COMMENT_MUTATION,
                    "updatePullRequestReviewComment",
                    object([
                        ("comment", json!(comment.0.as_str())),
                        ("body", json!(body)),
                    ]),
                ),
                cancellation.clone(),
            )
            .await,
        ),
        ForgeReviewWrite::DeleteComment { comment, .. } => done(
            send_one(
                gh,
                &repository.host,
                mutation(
                    DELETE_COMMENT_MUTATION,
                    "deletePullRequestReviewComment",
                    object([("comment", json!(comment.0.as_str()))]),
                ),
                cancellation.clone(),
            )
            .await,
        ),
        ForgeReviewWrite::AddPending { comment, .. } => {
            let draft = draft_thread(comment);
            let sent = if let Some(pending) = &pull.pending {
                let mut variables = object([("review", json!(pending))]);
                for (key, value) in draft {
                    variables.insert(key, value);
                }
                send_one(
                    gh,
                    &repository.host,
                    mutation(ADD_THREAD_MUTATION, "addPullRequestReviewThread", variables),
                    cancellation.clone(),
                )
                .await
            } else {
                send_one(
                    gh,
                    &repository.host,
                    mutation(
                        ADD_REVIEW_MUTATION,
                        "addPullRequestReview",
                        object([
                            ("pull", json!(pull.id)),
                            ("commit", json!(head_sha)),
                            ("threads", json!([Value::Object(draft)])),
                        ]),
                    ),
                    cancellation.clone(),
                )
                .await
            };
            done(sent)
        }
        ForgeReviewWrite::SubmitPending {
            review,
            event,
            body,
            ..
        } => {
            if pull.pending.as_deref() != Some(review.0.as_str()) {
                return Ok(missing_review(&review.0));
            }
            done(
                send_one(
                    gh,
                    &repository.host,
                    mutation(
                        SUBMIT_REVIEW_MUTATION,
                        "submitPullRequestReview",
                        object([
                            ("review", json!(review.0.as_str())),
                            ("event", json!(event_name(*event))),
                            ("body", json!(body)),
                        ]),
                    ),
                    cancellation.clone(),
                )
                .await,
            )
        }
        ForgeReviewWrite::DiscardPending { review, .. } => {
            if pull.pending.as_deref() != Some(review.0.as_str()) {
                return Ok(missing_review(&review.0));
            }
            done(
                send_one(
                    gh,
                    &repository.host,
                    mutation(
                        DELETE_REVIEW_MUTATION,
                        "deletePullRequestReview",
                        object([("review", json!(review.0.as_str()))]),
                    ),
                    cancellation.clone(),
                )
                .await,
            )
        }
    };
    Ok(result)
}
