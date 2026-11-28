//! The signed-in user's viewed marks on pull request files through GraphQL,
//! pinned to one head commit.

use std::collections::{BTreeMap, HashSet};

use dsh_experimental_forge::units::u075a::{
    Cancellation, ChangeRequestRef, ForgeActionFailure, ForgeFailure, ForgeFailureCode,
    ForgeViewedFiles, ForgeViewedRequest, ForgeViewedState,
};
use dsh_prelude::serde::Deserialize;
use dsh_prelude::serde_json::{self, json};

use super::common::{GraphqlMutation, GraphqlReader, GraphqlWriter};
use super::pull_request_node::pull_request_node;
use super::urls::{checked_repository, is_commit};

const PAGE: u64 = 100;

/// One page of a pull request's files with the viewer's marks and its head.
pub const VIEWED_QUERY: &str = r#"query($owner: String!, $name: String!, $number: Int!, $first: Int!, $cursor: String) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      headRefOid
      files(first: $first, after: $cursor) { totalCount pageInfo { hasNextPage endCursor } nodes { path viewerViewedState } }
    }
  }
}"#;

/// Mark one file viewed; variables `id` and `path` are sent on standard input.
pub const MARK_VIEWED_MUTATION: &str = r#"mutation($id: ID!, $path: String!) {
  markFileAsViewed(input: { pullRequestId: $id, path: $path }) { clientMutationId }
}"#;

/// Clear one file's viewed mark.
pub const UNMARK_VIEWED_MUTATION: &str = r#"mutation($id: ID!, $path: String!) {
  unmarkFileAsViewed(input: { pullRequestId: $id, path: $path }) { clientMutationId }
}"#;

#[derive(Clone, Debug, Deserialize)]
struct PageInfo {
    #[serde(rename = "hasNextPage")]
    has_next_page: bool,
    #[serde(rename = "endCursor")]
    end_cursor: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct FileNode {
    path: String,
    #[serde(rename = "viewerViewedState")]
    viewer_viewed_state: String,
}

#[derive(Clone, Debug, Deserialize)]
struct FilesNode {
    #[serde(rename = "totalCount")]
    total_count: u64,
    #[serde(rename = "pageInfo")]
    page_info: PageInfo,
    nodes: Vec<FileNode>,
}

#[derive(Clone, Debug, Deserialize)]
struct PullNode {
    #[serde(rename = "headRefOid")]
    head_ref_oid: String,
    files: Option<FilesNode>,
}

#[derive(Clone, Debug, Deserialize)]
struct RepositoryNode {
    #[serde(rename = "pullRequest")]
    pull_request: Option<PullNode>,
}

#[derive(Clone, Debug, Deserialize)]
struct DataNode {
    repository: Option<RepositoryNode>,
}

#[derive(Clone, Debug, Deserialize)]
struct ViewedPage {
    data: DataNode,
}

fn failure(code: ForgeFailureCode, message: impl Into<String>) -> ForgeFailure {
    ForgeFailure::new(code, message)
}

fn invalid_head(head_sha: &str) -> ForgeFailure {
    failure(
        ForgeFailureCode::Unavailable,
        format!("forge-github: invalid head commit {:?}", head_sha),
    )
}

fn viewed_state(state: &str) -> ForgeViewedState {
    match state {
        "VIEWED" => ForgeViewedState::Viewed,
        "DISMISSED" => ForgeViewedState::Dismissed,
        _ => ForgeViewedState::Unviewed,
    }
}

/// Read the viewer's marks on a pull request's files, at most `limit`. Every
/// page must name `head_sha` as the head and pagination must advance.
pub async fn read_viewed(
    read: &dyn GraphqlReader,
    reference: &ChangeRequestRef,
    head_sha: &str,
    limit: u64,
    cancellation: Cancellation,
) -> Result<ForgeViewedFiles, ForgeFailure> {
    let repository = checked_repository(reference)?;
    if !is_commit(head_sha) {
        return Err(invalid_head(head_sha));
    }
    let mut files = BTreeMap::new();
    let mut listed = 0_u64;
    let mut cursors = HashSet::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut args = vec![
            "api".to_owned(),
            "graphql".to_owned(),
            "--hostname".to_owned(),
            repository.host.clone(),
            "-f".to_owned(),
            format!("query={VIEWED_QUERY}"),
            "-f".to_owned(),
            format!("owner={}", repository.owner),
            "-f".to_owned(),
            format!("name={}", repository.name),
            "-F".to_owned(),
            format!("number={}", reference.number),
            "-F".to_owned(),
            format!("first={}", PAGE.min(limit.saturating_sub(listed))),
        ];
        if let Some(cursor) = &cursor {
            args.extend(["-f".to_owned(), format!("cursor={cursor}")]);
        }
        let body = read.read_graphql(&args, cancellation.clone()).await?;
        let page: ViewedPage = serde_json::from_value(body).map_err(|_| {
            failure(
                ForgeFailureCode::Unavailable,
                "unexpected GitHub response to the viewed file read",
            )
        })?;
        let Some(pull) = page
            .data
            .repository
            .and_then(|repository| repository.pull_request)
        else {
            return Err(failure(
                ForgeFailureCode::NotFound,
                format!("pull request {} was not found", reference.number),
            ));
        };
        if !pull.head_ref_oid.eq_ignore_ascii_case(head_sha) {
            return Err(failure(
                ForgeFailureCode::Stale,
                format!(
                    "the pull request head moved from {head_sha} to {}",
                    pull.head_ref_oid
                ),
            ));
        }
        let Some(list) = pull.files else {
            return Err(failure(
                ForgeFailureCode::Unavailable,
                "GitHub did not list the pull request files",
            ));
        };
        for node in &list.nodes {
            files.insert(node.path.clone(), viewed_state(&node.viewer_viewed_state));
        }
        listed += list.nodes.len() as u64;
        if !list.page_info.has_next_page || listed >= limit {
            return Ok(ForgeViewedFiles {
                head_sha: pull.head_ref_oid,
                files,
                truncated: list.total_count > listed,
            });
        }
        let Some(end_cursor) = list.page_info.end_cursor else {
            return Err(failure(
                ForgeFailureCode::Unavailable,
                "GitHub file pagination did not advance",
            ));
        };
        if !cursors.insert(end_cursor.clone()) {
            return Err(failure(
                ForgeFailureCode::Unavailable,
                "GitHub file pagination did not advance",
            ));
        }
        cursor = Some(end_cursor);
    }
}

/// Set or clear the viewer's mark on one file after confirming the head.
pub async fn write_viewed(
    read: &dyn GraphqlReader,
    write: &dyn GraphqlWriter,
    reference: &ChangeRequestRef,
    request: &ForgeViewedRequest,
    cancellation: Cancellation,
) -> Result<Option<ForgeActionFailure>, ForgeFailure> {
    if !is_commit(&request.head_sha) {
        return Err(invalid_head(&request.head_sha));
    }
    let id = match pull_request_node(
        read,
        reference,
        Some(&request.head_sha),
        cancellation.clone(),
    )
    .await
    {
        Ok(id) => id,
        Err(failure) => return Ok(Some(failure)),
    };
    let mut variables = BTreeMap::new();
    variables.insert("id".to_owned(), json!(id));
    variables.insert("path".to_owned(), json!(request.path.as_str()));
    let mutation = if request.viewed {
        GraphqlMutation::new(MARK_VIEWED_MUTATION, "markFileAsViewed", variables)
    } else {
        GraphqlMutation::new(UNMARK_VIEWED_MUTATION, "unmarkFileAsViewed", variables)
    };
    Ok(write
        .write_graphql(&reference.repository.host, mutation, cancellation)
        .await)
}
