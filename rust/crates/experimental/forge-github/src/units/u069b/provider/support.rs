//! Pull-request support operations used by the GitHub provider: commits,
//! comparisons, descriptions, overview writes, reruns, and branch lookups.

use std::collections::{BTreeMap, HashSet};

use dsh_experimental_forge::units::u075a::*;
use dsh_prelude::serde::Deserialize;
use dsh_prelude::serde_json::{self, Value, json};

use super::status::{HEAD_QUERY, PULL_REQUEST_COMMITS_QUERY, actions_run_of, fetch_checks_impl};
use super::{GitHubProvider, Transport, failure, has_graphql_fields, parse_json};
use crate::units::u069b::common::{GraphqlMutation, GraphqlReader, GraphqlWriter};
use crate::units::u069b::pull_request_node::pull_request_node;
use crate::units::u069b::urls::{checked_repository, is_commit};

const COMMIT_PAGE: u64 = 100;

pub(crate) const COMMITS_QUERY: &str = r#"query($owner: String!, $name: String!, $number: Int!, $first: Int!, $cursor: String) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) {
      headRefOid
      commits(first: $first, after: $cursor) {
        totalCount
        pageInfo { hasNextPage endCursor }
        nodes { commit { oid messageHeadline authoredDate author { name user { login } } parents(first: 1) { nodes { oid } } } }
      }
    }
  }
}"#;

#[derive(Clone, Debug, Deserialize)]
struct PageInfo {
    #[serde(rename = "hasNextPage")]
    has_next_page: bool,
    #[serde(rename = "endCursor")]
    end_cursor: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct CommitUser {
    login: String,
}

#[derive(Clone, Debug, Deserialize)]
struct CommitAuthor {
    name: Option<String>,
    user: Option<CommitUser>,
}

#[derive(Clone, Debug, Deserialize)]
struct ParentNode {
    oid: String,
}

#[derive(Clone, Debug, Deserialize)]
struct Parents {
    nodes: Vec<ParentNode>,
}

#[derive(Clone, Debug, Deserialize)]
struct ListedCommit {
    oid: String,
    #[serde(rename = "messageHeadline")]
    message_headline: String,
    #[serde(rename = "authoredDate")]
    authored_date: String,
    author: Option<CommitAuthor>,
    parents: Parents,
}

#[derive(Clone, Debug, Deserialize)]
struct CommitNode {
    commit: ListedCommit,
}

#[derive(Clone, Debug, Deserialize)]
struct CommitConnection {
    #[serde(rename = "totalCount")]
    total_count: u64,
    #[serde(rename = "pageInfo")]
    page_info: PageInfo,
    nodes: Vec<CommitNode>,
}

#[derive(Clone, Debug, Deserialize)]
struct CommitPull {
    #[serde(rename = "headRefOid")]
    head_ref_oid: String,
    commits: CommitConnection,
}

#[derive(Clone, Debug, Deserialize)]
struct CommitRepository {
    #[serde(rename = "pullRequest")]
    pull_request: Option<CommitPull>,
}

#[derive(Clone, Debug, Deserialize)]
struct CommitData {
    repository: Option<CommitRepository>,
}

#[derive(Clone, Debug, Deserialize)]
struct CommitPage {
    data: CommitData,
}

/// List a pull request's commits oldest first, at most `limit`, pinned to one
/// head and one commit count across pages.
pub(crate) async fn list_commits(
    read: &dyn GraphqlReader,
    reference: &ChangeRequestRef,
    limit: u64,
    cancellation: Cancellation,
) -> ForgeRead<ForgeCommitList> {
    let repository = checked_repository(reference)?;
    let mut commits = Vec::new();
    let mut cursors = HashSet::new();
    let mut first: Option<(String, u64)> = None;
    let mut cursor: Option<String> = None;
    loop {
        let mut args = vec![
            "api".to_owned(),
            "graphql".to_owned(),
            "--hostname".to_owned(),
            repository.host.clone(),
            "-f".to_owned(),
            format!("query={COMMITS_QUERY}"),
            "-f".to_owned(),
            format!("owner={}", repository.owner),
            "-f".to_owned(),
            format!("name={}", repository.name),
            "-F".to_owned(),
            format!("number={}", reference.number),
            "-F".to_owned(),
            format!(
                "first={}",
                COMMIT_PAGE.min(limit.saturating_sub(commits.len() as u64))
            ),
        ];
        if let Some(cursor) = &cursor {
            args.extend(["-f".to_owned(), format!("cursor={cursor}")]);
        }
        let body = read.read_graphql(&args, cancellation.clone()).await?;
        let page: CommitPage = serde_json::from_value(body).map_err(|_| {
            failure(
                ForgeFailureCode::Unavailable,
                "unexpected GitHub response to the commit listing",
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
        let head = pull.head_ref_oid;
        let total = pull.commits.total_count;
        if let Some((first_head, first_total)) = &first {
            if first_head != &head || first_total != &total {
                return Err(failure(
                    ForgeFailureCode::Unavailable,
                    "The pull request head changed while its commits were read",
                ));
            }
        } else {
            first = Some((head.clone(), total));
        }
        for node in pull.commits.nodes {
            let commit = node.commit;
            commits.push(ForgeCommit {
                sha: commit.oid,
                parent: commit
                    .parents
                    .nodes
                    .first()
                    .map(|parent| parent.oid.clone()),
                title: commit.message_headline,
                author: commit
                    .author
                    .as_ref()
                    .and_then(|author| author.user.as_ref().map(|user| user.login.clone()))
                    .or_else(|| {
                        commit
                            .author
                            .as_ref()
                            .and_then(|author| author.name.clone())
                    }),
                authored_at: commit.authored_date,
            });
        }
        if !pull.commits.page_info.has_next_page || commits.len() as u64 >= limit {
            return Ok(ForgeCommitList {
                head_sha: head,
                truncated: total > commits.len() as u64,
                commits,
            });
        }
        let Some(end_cursor) = pull.commits.page_info.end_cursor else {
            return Err(failure(
                ForgeFailureCode::Unavailable,
                "GitHub commit pagination did not advance",
            ));
        };
        if !cursors.insert(end_cursor.clone()) {
            return Err(failure(
                ForgeFailureCode::Unavailable,
                "GitHub commit pagination did not advance",
            ));
        }
        cursor = Some(end_cursor);
    }
}

/// Read the unified patch from the merge base of `base` and `head` to `head`.
pub(crate) async fn read_comparison(
    transport: &Transport,
    repository: &ForgeRepository,
    base: &str,
    head: &str,
    cancellation: Cancellation,
) -> ForgeRead<String> {
    for commit in [base, head] {
        if !is_commit(commit) {
            return Err(failure(
                ForgeFailureCode::Unavailable,
                format!("forge-github: invalid commit {commit:?}"),
            ));
        }
    }
    let request = [
        "-H".to_owned(),
        "Accept: application/vnd.github.diff".to_owned(),
        format!(
            "repos/{}/{}/compare/{base}...{head}",
            repository.owner, repository.name
        ),
    ];
    let mut args = vec![
        "api".to_owned(),
        "--hostname".to_owned(),
        repository.host.clone(),
        "--allow-escape-sequences".to_owned(),
    ];
    args.extend(request.iter().cloned());
    let patch = transport.read_text(&args, cancellation.clone()).await;
    match patch {
        Err(error)
            if error
                .message
                .starts_with("unknown flag: --allow-escape-sequences") =>
        {
            let mut fallback = vec![
                "api".to_owned(),
                "--hostname".to_owned(),
                repository.host.clone(),
            ];
            fallback.extend(request);
            transport.read_text(&fallback, cancellation).await
        }
        other => other,
    }
}

/// Read the pull request head and base recorded by GitHub, then its diff at a
/// fixed head. When a plausible base is supplied, the comparison starts
/// concurrently and is discarded if the recorded base differs.
pub(crate) async fn diff_impl(
    provider: &GitHubProvider,
    reference: &ChangeRequestRef,
    head_sha: &str,
    cancellation: Cancellation,
    base: Option<&str>,
) -> ForgeRead<String> {
    let repository = checked_repository(reference)?;
    let speculation = Cancellation::new();
    let early = base.map(|base| {
        let transport = provider.transport().clone();
        let repository = repository.clone();
        let base = base.to_owned();
        let head = head_sha.to_owned();
        let operation = speculation.clone();
        (
            base.clone(),
            dsh_prelude::tokio::spawn(async move {
                read_comparison(&transport, &repository, &base, &head, operation).await
            }),
        )
    });
    let query_args = vec![
        "api".to_owned(),
        "graphql".to_owned(),
        "--hostname".to_owned(),
        repository.host.clone(),
        "-f".to_owned(),
        format!("query={PULL_REQUEST_COMMITS_QUERY}"),
        "-f".to_owned(),
        format!("owner={}", repository.owner),
        "-f".to_owned(),
        format!("name={}", repository.name),
        "-F".to_owned(),
        format!("number={}", reference.number),
    ];
    let output = provider
        .transport()
        .read_text(&query_args, cancellation.clone())
        .await;
    let output = match output {
        Ok(output) => output,
        Err(error) => {
            speculation.cancel();
            if let Some((_, task)) = early {
                let _ = task.await;
            }
            return Err(error);
        }
    };
    let body = parse_json(&output);
    let commits = body.as_ref().and_then(|body| {
        let pull = body.get("data")?.get("repository")?.get("pullRequest")?;
        let head = pull.get("headRefOid")?.as_str()?;
        let base = pull.get("baseRefOid")?.as_str()?;
        (is_commit(head) && is_commit(base)).then(|| (head.to_owned(), base.to_owned()))
    });
    let Some((head, recorded_base)) = commits else {
        speculation.cancel();
        if let Some((_, task)) = early {
            let _ = task.await;
        }
        return Err(failure(
            ForgeFailureCode::Unavailable,
            "unexpected GitHub response to the pull request commit read",
        ));
    };
    if !head.eq_ignore_ascii_case(head_sha) {
        speculation.cancel();
        if let Some((_, task)) = early {
            let _ = task.await;
        }
        return Err(failure(
            ForgeFailureCode::Stale,
            format!("the pull request head moved from {head_sha} to {head}"),
        ));
    }
    if let Some((early_base, task)) = early {
        if early_base.eq_ignore_ascii_case(&recorded_base) {
            return task.await.unwrap_or_else(|_| {
                Err(failure(
                    ForgeFailureCode::Unavailable,
                    "GitHub comparison task failed",
                ))
            });
        }
        speculation.cancel();
        let _ = task.await;
    }
    read_comparison(
        provider.transport(),
        &repository,
        &recorded_base,
        head_sha,
        cancellation,
    )
    .await
}

pub(crate) const DESCRIPTION_QUERY: &str = r#"query($owner: String!, $name: String!, $number: Int!) {
  repository(owner: $owner, name: $name) {
    pullRequest(number: $number) { body bodyHTML createdAt labels(first: 100) { totalCount nodes { name color } } }
  }
}"#;

#[derive(Clone, Debug, Deserialize)]
struct LabelNode {
    name: String,
    color: String,
}

#[derive(Clone, Debug, Deserialize)]
struct Labels {
    #[serde(rename = "totalCount")]
    total_count: u64,
    nodes: Vec<LabelNode>,
}

#[derive(Clone, Debug, Deserialize)]
struct DescriptionPull {
    body: String,
    #[serde(rename = "bodyHTML")]
    body_html: String,
    #[serde(rename = "createdAt")]
    created_at: String,
    labels: Labels,
}

#[derive(Clone, Debug, Deserialize)]
struct DescriptionRepository {
    #[serde(rename = "pullRequest")]
    pull_request: Option<DescriptionPull>,
}

#[derive(Clone, Debug, Deserialize)]
struct DescriptionData {
    repository: Option<DescriptionRepository>,
}

#[derive(Clone, Debug, Deserialize)]
struct DescriptionPage {
    data: DescriptionData,
}

fn uuid_at(text: &str, start: usize) -> bool {
    let bytes = text.as_bytes();
    if start + 36 > bytes.len() {
        return false;
    }
    for (offset, expected_dash) in [(8, true), (13, true), (18, true), (23, true)] {
        if bytes[start + offset] != b'-' && expected_dash {
            return false;
        }
    }
    bytes[start..start + 36]
        .iter()
        .enumerate()
        .all(|(index, byte)| matches!(index, 8 | 13 | 18 | 23) || byte.is_ascii_hexdigit())
}

fn attachment_matches(body: &str) -> Vec<(String, String)> {
    let lower = body.to_ascii_lowercase();
    let mut matches = Vec::new();
    let mut offset = 0;
    while let Some(index) = lower[offset..].find("https://").map(|index| index + offset) {
        let mut end = index + 8;
        while end < body.len() {
            let ch = body.as_bytes()[end];
            if ch.is_ascii_whitespace() || matches!(ch, b'\'' | b'"' | b'(' | b')' | b'<' | b'>') {
                break;
            }
            end += 1;
        }
        let address = &body[index..end];
        if let Some(marker) = address
            .to_ascii_lowercase()
            .find("/user-attachments/assets/")
            .map(|position| position + "/user-attachments/assets/".len())
        {
            if uuid_at(address, marker) {
                matches.push((
                    address.to_owned(),
                    address[marker..marker + 36].to_ascii_lowercase(),
                ));
            }
        }
        offset = end.max(index + 8);
    }
    matches
}

fn base64url_decode(text: &str) -> Option<Vec<u8>> {
    let mut bits = 0_u32;
    let mut bit_count = 0_u32;
    let mut output = Vec::new();
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            b'=' => continue,
            _ => return None,
        } as u32;
        bits = (bits << 6) | value;
        bit_count += 6;
        if bit_count >= 8 {
            bit_count -= 8;
            output.push((bits >> bit_count) as u8);
            bits &= (1 << bit_count) - 1;
        }
    }
    Some(output)
}

fn expiry_of(token: &str) -> Option<i64> {
    let payload = token.split('.').nth(1)?;
    let bytes = base64url_decode(payload)?;
    let claims: Value = serde_json::from_slice(&bytes).ok()?;
    claims.get("exp").and_then(Value::as_i64)
}

fn signed_images(body: &str, html: &str) -> (BTreeMap<String, String>, Option<String>) {
    let mut signed = BTreeMap::<String, (String, Option<i64>)>::new();
    let lower = html.to_ascii_lowercase();
    let mut offset = 0;
    while let Some(tag) = lower[offset..].find("<img").map(|index| index + offset) {
        let tag_end = lower[tag..]
            .find('>')
            .map(|index| tag + index)
            .unwrap_or(html.len());
        let segment = &lower[tag..tag_end];
        if let Some(src_position) = segment.find("src=\"") {
            let start = tag + src_position + 5;
            let Some(end) = html[start..].find('"').map(|index| start + index) else {
                break;
            };
            let raw = &html[start..end];
            let lower_url = raw.to_ascii_lowercase();
            if lower_url.starts_with("https://") {
                for index in 0..lower_url.len().saturating_sub(38) {
                    if !uuid_at(&lower_url, index)
                        || index == 0
                        || lower_url.as_bytes()[index - 1] != b'-'
                    {
                        continue;
                    }
                    let after = index + 36;
                    let Some(rest) = lower_url.get(after..) else {
                        continue;
                    };
                    if !rest.starts_with('.') {
                        continue;
                    }
                    let Some(query) = rest.find('?').map(|query| &rest[query + 1..]) else {
                        continue;
                    };
                    if !rest[1..rest.find('?').unwrap_or(rest.len())]
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric())
                    {
                        continue;
                    }
                    let token = query.split('&').find_map(|part| part.strip_prefix("jwt="));
                    if let Some(token) = token {
                        let url = raw.replace("&amp;", "&");
                        signed.insert(
                            lower_url[index..index + 36].to_owned(),
                            (url, expiry_of(token)),
                        );
                    }
                }
            }
            offset = end;
        } else {
            offset = tag_end.max(tag + 4);
        }
    }
    let mut images = BTreeMap::new();
    let mut earliest: Option<i64> = None;
    for (address, uuid) in attachment_matches(body) {
        if let Some((url, expires)) = signed.get(&uuid) {
            images.insert(address, url.clone());
            if let Some(expires) = expires {
                earliest = Some(earliest.map_or(*expires, |current| current.min(*expires)));
            }
        }
    }
    let expires_at = earliest.and_then(|seconds| {
        dsh_prelude::chrono::DateTime::from_timestamp_millis(seconds * 1000)
            .map(|time| time.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
    });
    (images, expires_at)
}

/// Read a pull request description and its labels, mapping uploaded attachment
/// Markdown addresses to the signed image addresses in GitHub's rendering.
pub(crate) async fn read_description(
    read: &dyn GraphqlReader,
    reference: &ChangeRequestRef,
    cancellation: Cancellation,
) -> ForgeRead<ChangeRequestDescription> {
    let repository = checked_repository(reference)?;
    let args = vec![
        "api".to_owned(),
        "graphql".to_owned(),
        "--hostname".to_owned(),
        repository.host.clone(),
        "-f".to_owned(),
        format!("query={DESCRIPTION_QUERY}"),
        "-f".to_owned(),
        format!("owner={}", repository.owner),
        "-f".to_owned(),
        format!("name={}", repository.name),
        "-F".to_owned(),
        format!("number={}", reference.number),
    ];
    let body = read.read_graphql(&args, cancellation).await?;
    let page: DescriptionPage = serde_json::from_value(body).map_err(|_| {
        failure(
            ForgeFailureCode::Unavailable,
            "unexpected GitHub response to the description read",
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
    let (images, images_expire_at) = signed_images(&pull.body, &pull.body_html);
    Ok(ChangeRequestDescription {
        body: pull.body,
        labels: pull
            .labels
            .nodes
            .iter()
            .map(|label| ChangeRequestLabel {
                name: label.name.clone(),
                color: (label.color.len() == 6
                    && label.color.bytes().all(|byte| byte.is_ascii_hexdigit()))
                .then(|| label.color.to_ascii_lowercase()),
            })
            .collect(),
        labels_truncated: pull.labels.total_count > pull.labels.nodes.len() as u64,
        images,
        images_expire_at,
        created_at: pull.created_at,
    })
}

#[derive(Clone, Debug, Deserialize)]
struct HeadPull {
    number: u64,
    #[serde(rename = "isCrossRepository")]
    is_cross_repository: bool,
}

#[derive(Clone, Debug, Deserialize)]
struct HeadPulls {
    nodes: Vec<HeadPull>,
}

#[derive(Clone, Debug, Deserialize)]
struct DefaultBranch {
    name: String,
}

#[derive(Clone, Debug, Deserialize)]
struct HeadRepository {
    #[serde(rename = "defaultBranchRef")]
    default_branch_ref: Option<DefaultBranch>,
    #[serde(rename = "pullRequests")]
    pull_requests: HeadPulls,
}

#[derive(Clone, Debug, Deserialize)]
struct HeadData {
    repository: Option<HeadRepository>,
}

#[derive(Clone, Debug, Deserialize)]
struct HeadPage {
    data: HeadData,
}

/// Find open non-fork pull requests whose head branch is `branch`.
pub(crate) async fn find_by_head_impl(
    provider: &GitHubProvider,
    repository: &ForgeRepository,
    branch: &str,
    cancellation: Cancellation,
) -> ForgeRead<Vec<ChangeRequestRef>> {
    let args = vec![
        "api".to_owned(),
        "graphql".to_owned(),
        "--hostname".to_owned(),
        repository.host.clone(),
        "-f".to_owned(),
        format!("query={HEAD_QUERY}"),
        "-f".to_owned(),
        format!("owner={}", repository.owner),
        "-f".to_owned(),
        format!("name={}", repository.name),
        "-f".to_owned(),
        format!("branch={branch}"),
    ];
    let output = provider.transport().read_text(&args, cancellation).await?;
    let body = parse_json(&output)
        .filter(has_graphql_fields)
        .ok_or_else(|| {
            failure(
                ForgeFailureCode::Unavailable,
                "forge-github: head branch lookup failed: unexpected GitHub response",
            )
        })?;
    let page: HeadPage = serde_json::from_value(body).map_err(|_| {
        failure(
            ForgeFailureCode::Unavailable,
            "forge-github: unexpected GitHub response to the head branch lookup",
        )
    })?;
    let Some(found) = page.data.repository else {
        return Err(failure(
            ForgeFailureCode::Unavailable,
            format!(
                "forge-github: repository {}/{} is not visible",
                repository.owner, repository.name
            ),
        ));
    };
    if found
        .default_branch_ref
        .as_ref()
        .is_some_and(|default| default.name == branch)
    {
        return Ok(Vec::new());
    }
    Ok(found
        .pull_requests
        .nodes
        .into_iter()
        .filter(|node| !node.is_cross_repository)
        .map(|node| ChangeRequestRef {
            repository: repository.clone(),
            number: node.number,
        })
        .collect())
}

/// Rerun every finished workflow run with a failed GitHub Actions job on the
/// confirmed head commit.
pub(crate) async fn rerun_checks_impl(
    provider: &GitHubProvider,
    reference: &ChangeRequestRef,
    repository: &ForgeRepository,
    request: ForgeRerunRequest,
    cancellation: Cancellation,
) -> Option<ForgeActionFailure> {
    let snapshot = match fetch_checks_impl(provider, reference, cancellation.clone()).await {
        Ok(snapshot) => snapshot,
        Err(error) => {
            return Some(ForgeActionFailure {
                code: if error.code == ForgeFailureCode::Unauthenticated {
                    ActionFailureCode::Unauthenticated
                } else {
                    ActionFailureCode::Failed
                },
                message: error.message,
            });
        }
    };
    if !snapshot.head_sha.eq_ignore_ascii_case(&request.head_sha) {
        return Some(ForgeActionFailure {
            code: ActionFailureCode::Stale,
            message: format!(
                "the pull request head moved from {} to {}",
                request.head_sha, snapshot.head_sha
            ),
        });
    }
    let endpoint = format!("repos/{}/{}/actions", repository.owner, repository.name);
    let mut failed_runs = Vec::<u64>::new();
    let mut running = HashSet::<u64>::new();
    for check in &snapshot.checks {
        let Some(id) = &check.rerun else {
            continue;
        };
        let Some(run) = actions_run_of(id) else {
            continue;
        };
        if check.state == CheckState::Failure {
            if !failed_runs.contains(&run) {
                failed_runs.push(run);
            }
        } else if check.state == CheckState::Pending {
            running.insert(run);
        }
    }
    let runs: Vec<_> = failed_runs
        .iter()
        .copied()
        .filter(|run| !running.contains(run))
        .collect();
    if runs.is_empty() {
        return Some(ForgeActionFailure {
            code: ActionFailureCode::Failed,
            message: if failed_runs.is_empty() {
                "No failed GitHub Actions job of the head commit can be rerun".to_owned()
            } else {
                "Every workflow run with a failed job is still running; rerun it once it finishes"
                    .to_owned()
            },
        });
    }
    let mut refusals = Vec::new();
    for run in &runs {
        let refused = provider
            .act(
                &[
                    "api".into(),
                    "--hostname".into(),
                    repository.host.clone(),
                    "--method".into(),
                    "POST".into(),
                    format!("{endpoint}/runs/{run}/rerun-failed-jobs"),
                ],
                cancellation.clone(),
            )
            .await;
        if let Some(refused) = refused {
            if refused.code == ActionFailureCode::Unauthenticated {
                return Some(refused);
            }
            refusals.push(format!("run {run}: {}", refused.message));
        }
    }
    if refusals.is_empty() {
        None
    } else {
        Some(ForgeActionFailure {
            code: ActionFailureCode::Failed,
            message: format!(
                "GitHub refused to rerun {} of {} workflow runs: {}",
                refusals.len(),
                runs.len(),
                refusals.join("; ")
            ),
        })
    }
}

pub(crate) const REQUEST_REVIEWS_MUTATION: &str = r#"mutation($input: RequestReviewsInput!) {
  requestReviews(input: $input) { clientMutationId }
}"#;

pub(crate) const REQUEST_BOT_REVIEWS_MUTATION: &str = r#"mutation($input: RequestReviewsByLoginInput!) {
  requestReviewsByLogin(input: $input) { clientMutationId }
}"#;

pub(crate) const UPDATE_BRANCH_MUTATION: &str = r#"mutation($input: UpdatePullRequestBranchInput!) {
  updatePullRequestBranch(input: $input) { clientMutationId }
}"#;

pub(crate) const CANDIDATES_QUERY: &str = r#"query($owner: String!, $name: String!, $number: Int!, $search: String!) {
  repository(owner: $owner, name: $name) {
    assignableUsers(first: 20, query: $search) { nodes { login name avatarUrl } }
    pullRequest(number: $number) { author { login } suggestedReviewers { reviewer { login name avatarUrl } } }
  }
}"#;

fn action_failure(code: ActionFailureCode, message: impl Into<String>) -> ForgeActionFailure {
    ForgeActionFailure {
        code,
        message: message.into(),
    }
}

fn team_of(login: &str) -> Option<(String, String)> {
    let parts: Vec<_> = login.split('/').collect();
    if parts.len() == 2 && !parts[0].is_empty() && !parts[1].is_empty() {
        Some((parts[0].to_owned(), parts[1].to_owned()))
    } else {
        None
    }
}

async fn reviewer_ids(
    read: &dyn GraphqlReader,
    host: &str,
    users: &[String],
    teams: &[(String, String)],
    cancellation: Cancellation,
) -> Result<(Vec<String>, Vec<String>), ForgeActionFailure> {
    let declarations =
        users
            .iter()
            .enumerate()
            .map(|(index, _)| format!("$u{index}: String!"))
            .chain(teams.iter().enumerate().flat_map(|(index, _)| {
                [format!("$o{index}: String!"), format!("$t{index}: String!")]
            }))
            .collect::<Vec<_>>()
            .join(", ");
    let fields = users
        .iter()
        .enumerate()
        .map(|(index, _)| format!("u{index}: user(login: $u{index}) {{ id }}"))
        .chain(teams.iter().enumerate().map(|(index, _)| {
            format!("t{index}: organization(login: $o{index}) {{ team(slug: $t{index}) {{ id }} }}")
        }))
        .collect::<Vec<_>>()
        .join(" ");
    let query = format!("query({declarations}) {{ {fields} }}");
    let mut args = vec![
        "api".to_owned(),
        "graphql".to_owned(),
        "--hostname".to_owned(),
        host.to_owned(),
        "-f".to_owned(),
        format!("query={query}"),
    ];
    for (index, login) in users.iter().enumerate() {
        args.extend(["-f".to_owned(), format!("u{index}={login}")]);
    }
    for (index, (organization, slug)) in teams.iter().enumerate() {
        args.extend([
            "-f".to_owned(),
            format!("o{index}={organization}"),
            "-f".to_owned(),
            format!("t{index}={slug}"),
        ]);
    }
    let body = read
        .read_graphql(&args, cancellation)
        .await
        .map_err(|error| {
            action_failure(
                if error.code == ForgeFailureCode::Unauthenticated {
                    ActionFailureCode::Unauthenticated
                } else {
                    ActionFailureCode::Failed
                },
                error.message,
            )
        })?;
    let Some(data) = body.get("data").and_then(Value::as_object) else {
        return Err(action_failure(
            ActionFailureCode::Failed,
            "unexpected GitHub response to the reviewer lookup",
        ));
    };
    let mut user_ids = Vec::new();
    for (index, login) in users.iter().enumerate() {
        let id = data
            .get(&format!("u{index}"))
            .and_then(|user| user.get("id"))
            .and_then(Value::as_str);
        let Some(id) = id else {
            return Err(action_failure(
                ActionFailureCode::Failed,
                format!("GitHub has no user {login}"),
            ));
        };
        user_ids.push(id.to_owned());
    }
    let mut team_ids = Vec::new();
    for (index, (organization, slug)) in teams.iter().enumerate() {
        let id = data
            .get(&format!("t{index}"))
            .and_then(|organization_node| organization_node.get("team"))
            .and_then(|team| team.get("id"))
            .and_then(Value::as_str);
        let Some(id) = id else {
            return Err(action_failure(
                ActionFailureCode::Failed,
                format!("GitHub shows the signed-in user no team {organization}/{slug}"),
            ));
        };
        team_ids.push(id.to_owned());
    }
    Ok((user_ids, team_ids))
}

/// Request reviews, adding users and teams by node id and bots by login.
pub(crate) async fn request_reviews_impl(
    read: &dyn GraphqlReader,
    write: &dyn GraphqlWriter,
    reference: &ChangeRequestRef,
    request: ForgeReviewersRequest,
    cancellation: Cancellation,
) -> Option<ForgeActionFailure> {
    if request.reviewers.is_empty() {
        return Some(action_failure(
            ActionFailureCode::Failed,
            "No reviewer was named",
        ));
    }
    let users: Vec<String> = request
        .reviewers
        .iter()
        .filter(|reviewer| reviewer.kind == ReviewerKind::User)
        .map(|reviewer| reviewer.login.clone())
        .collect();
    let mut teams = Vec::new();
    for login in request
        .reviewers
        .iter()
        .filter(|reviewer| reviewer.kind == ReviewerKind::Team)
        .map(|reviewer| reviewer.login.clone())
    {
        let Some(team) = team_of(&login) else {
            return Some(action_failure(
                ActionFailureCode::Failed,
                format!("Team {login:?} is not named organization/slug"),
            ));
        };
        teams.push(team);
    }
    let bots: Vec<String> = request
        .reviewers
        .iter()
        .filter(|reviewer| reviewer.kind == ReviewerKind::Bot)
        .map(|reviewer| {
            if reviewer.login.ends_with("[bot]") {
                reviewer.login.clone()
            } else {
                format!("{}[bot]", reviewer.login)
            }
        })
        .collect();
    let id = match pull_request_node(read, reference, None, cancellation.clone()).await {
        Ok(id) => id,
        Err(failure) => return Some(failure),
    };
    let host = &reference.repository.host;
    if !users.is_empty() || !teams.is_empty() {
        let (user_ids, team_ids) =
            match reviewer_ids(read, host, &users, &teams, cancellation.clone()).await {
                Ok(ids) => ids,
                Err(failure) => return Some(failure),
            };
        let mut input = json!({
            "pullRequestId": id,
            "union": true,
        });
        if !user_ids.is_empty() {
            input["userIds"] = json!(user_ids);
        }
        if !team_ids.is_empty() {
            input["teamIds"] = json!(team_ids);
        }
        let mut variables = BTreeMap::new();
        variables.insert("input".to_owned(), input);
        if let Some(failure) = write
            .write_graphql(
                host,
                GraphqlMutation::new(REQUEST_REVIEWS_MUTATION, "requestReviews", variables),
                cancellation.clone(),
            )
            .await
        {
            return Some(failure);
        }
    }
    if bots.is_empty() {
        return None;
    }
    let mut variables = BTreeMap::new();
    variables.insert(
        "input".to_owned(),
        json!({
            "pullRequestId": id,
            "union": true,
            "botLogins": bots,
        }),
    );
    write
        .write_graphql(
            host,
            GraphqlMutation::new(
                REQUEST_BOT_REVIEWS_MUTATION,
                "requestReviewsByLogin",
                variables,
            ),
            cancellation,
        )
        .await
}

/// Update the pull request branch after confirming the head.
pub(crate) async fn update_branch_impl(
    read: &dyn GraphqlReader,
    write: &dyn GraphqlWriter,
    reference: &ChangeRequestRef,
    request: BranchUpdateRequest,
    cancellation: Cancellation,
) -> Option<ForgeActionFailure> {
    if !is_commit(&request.head_sha) {
        return Some(action_failure(
            ActionFailureCode::Failed,
            format!("forge-github: invalid head commit {:?}", request.head_sha),
        ));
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
        Err(failure) => return Some(failure),
    };
    let mut variables = BTreeMap::new();
    variables.insert(
        "input".to_owned(),
        json!({
            "pullRequestId": id,
            "expectedHeadOid": request.head_sha,
            "updateMethod": if request.method == BranchUpdateMethod::Rebase { "REBASE" } else { "MERGE" },
        }),
    );
    write
        .write_graphql(
            &reference.repository.host,
            GraphqlMutation::new(UPDATE_BRANCH_MUTATION, "updatePullRequestBranch", variables),
            cancellation,
        )
        .await
}

#[derive(Clone, Debug, Deserialize)]
struct Account {
    login: String,
    name: Option<String>,
    #[serde(rename = "avatarUrl")]
    avatar_url: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct AssignableUsers {
    nodes: Vec<Account>,
}

#[derive(Clone, Debug, Deserialize)]
struct CandidateAuthor {
    login: String,
}

#[derive(Clone, Debug, Deserialize)]
struct SuggestedReviewer {
    reviewer: Account,
}

#[derive(Clone, Debug, Deserialize)]
struct CandidatePull {
    author: Option<CandidateAuthor>,
    #[serde(rename = "suggestedReviewers")]
    suggested_reviewers: Vec<SuggestedReviewer>,
}

#[derive(Clone, Debug, Deserialize)]
struct CandidateRepository {
    #[serde(rename = "assignableUsers")]
    assignable_users: AssignableUsers,
    #[serde(rename = "pullRequest")]
    pull_request: Option<CandidatePull>,
}

#[derive(Clone, Debug, Deserialize)]
struct CandidateData {
    repository: Option<CandidateRepository>,
}

#[derive(Clone, Debug, Deserialize)]
struct CandidatePage {
    data: CandidateData,
}

/// List accounts a review can be requested from, suggestions first when the
/// query is empty, each once and without the pull request author.
pub(crate) async fn reviewer_candidates_impl(
    read: &dyn GraphqlReader,
    reference: &ChangeRequestRef,
    query: &str,
    cancellation: Cancellation,
) -> ForgeRead<Vec<ForgeReviewerCandidate>> {
    let repository = checked_repository(reference)?;
    let search = query.trim();
    let args = vec![
        "api".to_owned(),
        "graphql".to_owned(),
        "--hostname".to_owned(),
        repository.host.clone(),
        "-f".to_owned(),
        format!("query={CANDIDATES_QUERY}"),
        "-f".to_owned(),
        format!("owner={}", repository.owner),
        "-f".to_owned(),
        format!("name={}", repository.name),
        "-F".to_owned(),
        format!("number={}", reference.number),
        "-f".to_owned(),
        format!("search={search}"),
    ];
    let body = read.read_graphql(&args, cancellation).await?;
    let page: CandidatePage = serde_json::from_value(body).map_err(|_| {
        failure(
            ForgeFailureCode::Unavailable,
            "unexpected GitHub response to the reviewer listing",
        )
    })?;
    let Some(found) = page.data.repository else {
        return Err(failure(
            ForgeFailureCode::NotFound,
            format!(
                "repository {}/{} is not visible",
                repository.owner, repository.name
            ),
        ));
    };
    let author = found
        .pull_request
        .as_ref()
        .and_then(|pull| pull.author.as_ref())
        .map(|author| author.login.to_lowercase());
    let mut listed: Vec<(String, ForgeReviewerCandidate)> = Vec::new();
    let mut add = |account: &Account, suggested: bool| {
        let key = account.login.to_lowercase();
        if Some(&key) != author.as_ref() && !listed.iter().any(|(existing, _)| existing == &key) {
            listed.push((
                key,
                ForgeReviewerCandidate {
                    login: account.login.clone(),
                    name: account.name.clone(),
                    avatar_url: account.avatar_url.clone(),
                    suggested,
                },
            ));
        }
    };
    if search.is_empty() {
        if let Some(pull) = &found.pull_request {
            for suggestion in &pull.suggested_reviewers {
                add(&suggestion.reviewer, true);
            }
        }
    }
    for user in &found.assignable_users.nodes {
        add(user, false);
    }
    Ok(listed
        .into_iter()
        .take(20)
        .map(|(_, candidate)| candidate)
        .collect())
}
