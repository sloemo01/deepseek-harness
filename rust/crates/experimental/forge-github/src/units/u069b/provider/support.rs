//! Provider operations composed from the GraphQL document ports: commits,
//! diffs, descriptions, review requests, branch updates, and check reruns.

use std::collections::{BTreeMap, HashMap, HashSet};

use dsh_experimental_forge::units::u075a::*;
use dsh_prelude::serde::Deserialize;
use dsh_prelude::serde_json::{self, Value, json};

use super::status::{HEAD_QUERY, PULL_REQUEST_COMMITS_QUERY, actions_run_of, fetch_checks_impl};
use super::{GitHubProvider, Transport, failure, has_graphql_fields, parse_json, response_failure};
use crate::units::u069b::common::{GraphqlMutation, GraphqlReader, GraphqlWriter};
use crate::units::u069b::pull_request_node::pull_request_node;
use crate::units::u069b::urls::{checked_repository, is_commit};

/// One page of a pull request's commits with its head.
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

const COMMIT_PAGE: u64 = 100;

#[derive(Clone, Debug, Deserialize)]
struct PageInfo {
    #[serde(rename = "hasNextPage")]
    has_next_page: bool,
    #[serde(rename = "endCursor")]
    end_cursor: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct CommitAuthor {
    name: Option<String>,
    user: Option<CommitUser>,
}

#[derive(Clone, Debug, Deserialize)]
struct CommitUser {
    login: String,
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
struct CommitNode {
    oid: String,
    #[serde(rename = "messageHeadline")]
    message_headline: String,
    #[serde(rename = "authoredDate")]
    authored_date: String,
    author: Option<CommitAuthor>,
    parents: Parents,
}

#[derive(Clone, Debug, Deserialize)]
struct CommitWrapper {
    commit: CommitNode,
}

#[derive(Clone, Debug, Deserialize)]
struct CommitsConnection {
    #[serde(rename = "totalCount")]
    total_count: u64,
    #[serde(rename = "pageInfo")]
    page_info: PageInfo,
    nodes: Vec<CommitWrapper>,
}

#[derive(Clone, Debug, Deserialize)]
struct CommitPull {
    #[serde(rename = "headRefOid")]
    head_ref_oid: String,
    commits: CommitsConnection,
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

/// List a pull request's commits oldest first, at most `limit`, pinned to the
/// head and total count of the first page.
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
            if first_head != &head || *first_total != total {
                return Err(failure(
                    ForgeFailureCode::Unavailable,
                    "The pull request head changed while its commits were read",
                ));
            }
        } else {
            first = Some((head.clone(), total));
        }
        let connection = pull.commits;
        for wrapper in connection.nodes {
            let commit = wrapper.commit;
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
                    .and_then(|author| author.user.map(|user| user.login).or(author.name)),
                authored_at: commit.authored_date,
            });
        }
        if !connection.page_info.has_next_page || commits.len() as u64 >= limit {
            return Ok(ForgeCommitList {
                head_sha: head,
                truncated: total > commits.len() as u64,
                commits,
            });
        }
        let Some(end_cursor) = connection.page_info.end_cursor else {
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

const ALLOW_ESCAPES: &str = "--allow-escape-sequences";
const UNKNOWN_ALLOW_ESCAPES: &str = "unknown flag: --allow-escape-sequences";

/// Read the unified patch from the merge base of `base` and `head` to `head`.
pub(crate) async fn read_comparison(
    read: &Transport,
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
    let request = vec![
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
        ALLOW_ESCAPES.to_owned(),
    ];
    args.extend(request.iter().cloned());
    let patch = read.read_text(&args, cancellation.clone()).await;
    match patch {
        Ok(patch) => Ok(patch),
        Err(error) if error.message.starts_with(UNKNOWN_ALLOW_ESCAPES) => {
            let mut retry = vec![
                "api".to_owned(),
                "--hostname".to_owned(),
                repository.host.clone(),
            ];
            retry.extend(request);
            read.read_text(&retry, cancellation).await
        }
        Err(error) => Err(error),
    }
}

/// Pull request description, rendered form, and labels.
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
struct LabelsConnection {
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
    labels: LabelsConnection,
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

fn hex_color(value: &str) -> bool {
    value.len() == 6 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn base64url_decode(value: &str) -> Option<Vec<u8>> {
    let mut bits = 0_u32;
    let mut count = 0_u32;
    let mut output = Vec::new();
    for byte in value.bytes() {
        let digit = match byte {
            b'A'..=b'Z' => u32::from(byte - b'A'),
            b'a'..=b'z' => u32::from(byte - b'a') + 26,
            b'0'..=b'9' => u32::from(byte - b'0') + 52,
            b'-' => 62,
            b'_' => 63,
            b'=' => break,
            _ => return None,
        };
        bits = (bits << 6) | digit;
        count += 6;
        if count >= 8 {
            count -= 8;
            output.push(((bits >> count) & 0xff) as u8);
            bits &= (1_u32 << count).saturating_sub(1);
        }
    }
    Some(output)
}

fn jwt_expiry(token: &str) -> Option<u64> {
    let payload = token.split('.').nth(1)?;
    let decoded = base64url_decode(payload)?;
    let value: Value = serde_json::from_slice(&decoded).ok()?;
    value
        .get("exp")
        .and_then(Value::as_f64)
        .filter(|expiry| expiry.is_finite() && *expiry >= 0.0)
        .map(|expiry| expiry as u64)
}

fn iso_time(seconds: u64) -> Option<String> {
    dsh_prelude::chrono::DateTime::from_timestamp(seconds as i64, 0)
        .map(|time| time.format("%Y-%m-%dT%H:%M:%S%.3fZ").to_string())
}

fn signed_images(body: &str, html: &str) -> (BTreeMap<String, String>, Option<String>) {
    const UUID: &str = r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}";
    let attachment_pattern =
        String::from(r#"(?i)https://[^\s"'()<>]+/user-attachments/assets/("#) + UUID + ")";
    let attachment = regex::Regex::new(&attachment_pattern).expect("attachment regex is valid");
    let signed_pattern = String::from(r#"(?i)<img\b[^>]*\bsrc="(https://[^"]+-("#)
        + UUID
        + r#")\.[a-z0-9]+\?[^"]*\bjwt=([^"&]+)[^"]*)""#;
    let signed_expression =
        regex::Regex::new(&signed_pattern).expect("signed image regex is valid");
    let mut signed: HashMap<String, (String, Option<u64>)> = HashMap::new();
    for captures in signed_expression.captures_iter(html) {
        let Some(source) = captures.get(1).map(|capture| capture.as_str()) else {
            continue;
        };
        let Some(uuid) = captures.get(2).map(|capture| capture.as_str()) else {
            continue;
        };
        let token = captures
            .get(3)
            .map(|capture| capture.as_str())
            .unwrap_or("");
        signed.insert(
            uuid.to_ascii_lowercase(),
            (source.replace("&amp;", "&"), jwt_expiry(token)),
        );
    }
    let mut images = BTreeMap::new();
    let mut earliest: Option<u64> = None;
    for captures in attachment.captures_iter(body) {
        let Some(address) = captures.get(0).map(|capture| capture.as_str()) else {
            continue;
        };
        let Some(uuid) = captures.get(1).map(|capture| capture.as_str()) else {
            continue;
        };
        if let Some((url, expires)) = signed.get(&uuid.to_ascii_lowercase()) {
            images.insert(address.to_owned(), url.clone());
            if let Some(expires) = expires {
                earliest = Some(earliest.map_or(*expires, |current| current.min(*expires)));
            }
        }
    }
    (images, earliest.and_then(iso_time))
}

/// Read a pull request's description. Markdown attachment addresses are
/// paired with their short-lived signed image addresses from the rendered body.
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
    let labels_truncated = pull.labels.total_count > pull.labels.nodes.len() as u64;
    Ok(ChangeRequestDescription {
        body: pull.body,
        labels: pull
            .labels
            .nodes
            .into_iter()
            .map(|label| ChangeRequestLabel {
                name: label.name,
                color: hex_color(&label.color).then(|| label.color.to_lowercase()),
            })
            .collect(),
        labels_truncated,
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
    let output = provider
        .gh
        .run(&args, cancellation, None)
        .await
        .map_err(super::process_failure)?;
    let body = parse_json(&output.stdout).unwrap_or(Value::Null);
    if output.exit_code != 0 || !has_graphql_fields(&body) {
        return Err(response_failure(&output, Some(&body)));
    }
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
        .is_some_and(|default| default.name == branch)
    {
        return Ok(Vec::new());
    }
    Ok(found
        .pull_requests
        .nodes
        .into_iter()
        .filter(|pull| !pull.is_cross_repository)
        .map(|pull| ChangeRequestRef {
            repository: repository.clone(),
            number: pull.number,
        })
        .collect())
}

struct SpeculativeComparison {
    base: String,
    cancellation: Cancellation,
    handle: dsh_prelude::tokio::task::JoinHandle<ForgeRead<String>>,
    stop: dsh_prelude::tokio::sync::oneshot::Sender<()>,
    watcher: dsh_prelude::tokio::task::JoinHandle<()>,
}

impl SpeculativeComparison {
    fn start(
        transport: Transport,
        repository: ForgeRepository,
        base: String,
        head: String,
        outer: Cancellation,
    ) -> Self {
        let cancellation = Cancellation::new();
        let task_cancellation = cancellation.clone();
        let task_base = base.clone();
        let handle = dsh_prelude::tokio::spawn(async move {
            read_comparison(
                &transport,
                &repository,
                &task_base,
                &head,
                task_cancellation,
            )
            .await
        });
        let linked = cancellation.clone();
        let (stop, stopped) = dsh_prelude::tokio::sync::oneshot::channel();
        let watcher = dsh_prelude::tokio::spawn(async move {
            dsh_prelude::tokio::select! {
                _ = stopped => {}
                _ = async move {
                    loop {
                        if outer.is_cancelled() {
                            linked.cancel();
                            break;
                        }
                        dsh_prelude::tokio::time::sleep(std::time::Duration::from_millis(1)).await;
                    }
                } => {}
            }
        });
        Self {
            base,
            cancellation,
            handle,
            stop,
            watcher,
        }
    }

    async fn discard(self) {
        self.cancellation.cancel();
        let _ = self.stop.send(());
        let _ = self.handle.await;
        let _ = self.watcher.await;
    }

    async fn finish(self) -> ForgeRead<String> {
        let _ = self.stop.send(());
        let _ = self.watcher.await;
        match self.handle.await {
            Ok(result) => result,
            Err(error) => Err(failure(
                ForgeFailureCode::Unavailable,
                format!("the speculative comparison did not finish: {error}"),
            )),
        }
    }
}

pub(crate) async fn diff_impl(
    provider: &GitHubProvider,
    reference: &ChangeRequestRef,
    head_sha: &str,
    cancellation: Cancellation,
    requested_base: Option<&str>,
) -> ForgeRead<String> {
    let repository = checked_repository(reference)?;
    let transport = provider.transport().clone();
    let compare = |base: String, cancellation: Cancellation| {
        let transport = transport.clone();
        let repository = repository.clone();
        let head = head_sha.to_owned();
        async move { read_comparison(&transport, &repository, &base, &head, cancellation).await }
    };
    let early = requested_base.map(|base| {
        SpeculativeComparison::start(
            transport.clone(),
            repository.clone(),
            base.to_owned(),
            head_sha.to_owned(),
            cancellation.clone(),
        )
    });
    let args = vec![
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
    let output = match transport.read_text(&args, cancellation.clone()).await {
        Ok(output) => output,
        Err(error) => {
            if let Some(early) = early {
                early.discard().await;
            }
            return Err(error);
        }
    };
    let body = parse_json(&output).unwrap_or(Value::Null);
    let commits = body
        .get("data")
        .and_then(|data| data.get("repository"))
        .and_then(|repository| repository.get("pullRequest"))
        .and_then(|pull| {
            let head = pull.get("headRefOid").and_then(Value::as_str)?;
            let base = pull.get("baseRefOid").and_then(Value::as_str)?;
            (is_commit(head) && is_commit(base)).then(|| (head.to_owned(), base.to_owned()))
        });
    let Some((head, base)) = commits else {
        if let Some(early) = early {
            early.discard().await;
        }
        return Err(failure(
            ForgeFailureCode::Unavailable,
            "unexpected GitHub response to the pull request commit read",
        ));
    };
    if !head.eq_ignore_ascii_case(head_sha) {
        if let Some(early) = early {
            early.discard().await;
        }
        return Err(failure(
            ForgeFailureCode::Stale,
            format!("the pull request head moved from {head_sha} to {head}"),
        ));
    }
    if let Some(early) = early {
        if early.base.eq_ignore_ascii_case(&base) {
            return early.finish().await;
        }
        early.discard().await;
    }
    compare(base, cancellation).await
}

/// Mutation for user and team review requests.
pub(crate) const REQUEST_REVIEWS_MUTATION: &str = r#"mutation($input: RequestReviewsInput!) {
  requestReviews(input: $input) { clientMutationId }
}"#;

/// Mutation for bot review requests, which use login names.
pub(crate) const REQUEST_BOT_REVIEWS_MUTATION: &str = r#"mutation($input: RequestReviewsByLoginInput!) {
  requestReviewsByLogin(input: $input) { clientMutationId }
}"#;

/// Merge or rebase the base branch into the head branch.
pub(crate) const UPDATE_BRANCH_MUTATION: &str = r#"mutation($input: UpdatePullRequestBranchInput!) {
  updatePullRequestBranch(input: $input) { clientMutationId }
}"#;

/// Accounts that can review and GitHub's suggestions.
pub(crate) const CANDIDATES_QUERY: &str = r#"query($owner: String!, $name: String!, $number: Int!, $search: String!) {
  repository(owner: $owner, name: $name) {
    assignableUsers(first: 20, query: $search) { nodes { login name avatarUrl } }
    pullRequest(number: $number) { author { login } suggestedReviewers { reviewer { login name avatarUrl } } }
  }
}"#;

fn team_of(login: &str) -> Option<(String, String)> {
    let mut parts = login.split('/');
    let organization = parts.next()?;
    let slug = parts.next()?;
    if organization.is_empty() || slug.is_empty() || parts.next().is_some() {
        None
    } else {
        Some((organization.to_owned(), slug.to_owned()))
    }
}

fn action_failure(code: ActionFailureCode, message: impl Into<String>) -> ForgeActionFailure {
    ForgeActionFailure {
        code,
        message: message.into(),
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
        .map_err(|failure_value| {
            action_failure(
                if failure_value.code == ForgeFailureCode::Unauthenticated {
                    ActionFailureCode::Unauthenticated
                } else {
                    ActionFailureCode::Failed
                },
                failure_value.message,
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
            .and_then(|organization_value| organization_value.get("team"))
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

fn mutation_input(mutation: &str, field: &str, input: Value) -> GraphqlMutation {
    GraphqlMutation::new(
        mutation,
        field,
        BTreeMap::from([("input".to_owned(), input)]),
    )
}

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
    for reviewer in request
        .reviewers
        .iter()
        .filter(|reviewer| reviewer.kind == ReviewerKind::Team)
    {
        let Some(team) = team_of(&reviewer.login) else {
            return Some(action_failure(
                ActionFailureCode::Failed,
                format!("Team {:?} is not named organization/slug", reviewer.login),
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
        Err(failure_value) => return Some(failure_value),
    };
    let host = &reference.repository.host;
    if !users.is_empty() || !teams.is_empty() {
        let (user_ids, team_ids) =
            match reviewer_ids(read, host, &users, &teams, cancellation.clone()).await {
                Ok(ids) => ids,
                Err(failure_value) => return Some(failure_value),
            };
        let mut input = json!({ "pullRequestId": id, "union": true });
        if !user_ids.is_empty() {
            input["userIds"] = json!(user_ids);
        }
        if !team_ids.is_empty() {
            input["teamIds"] = json!(team_ids);
        }
        if let Some(failure_value) = write
            .write_graphql(
                host,
                mutation_input(REQUEST_REVIEWS_MUTATION, "requestReviews", input),
                cancellation.clone(),
            )
            .await
        {
            return Some(failure_value);
        }
    }
    if bots.is_empty() {
        return None;
    }
    write
        .write_graphql(
            host,
            mutation_input(
                REQUEST_BOT_REVIEWS_MUTATION,
                "requestReviewsByLogin",
                json!({ "pullRequestId": id, "union": true, "botLogins": bots }),
            ),
            cancellation,
        )
        .await
}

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
        Err(failure_value) => return Some(failure_value),
    };
    write
        .write_graphql(
            &reference.repository.host,
            mutation_input(
                UPDATE_BRANCH_MUTATION,
                "updatePullRequestBranch",
                json!({
                    "pullRequestId": id,
                    "expectedHeadOid": request.head_sha,
                    "updateMethod": if request.method == BranchUpdateMethod::Rebase { "REBASE" } else { "MERGE" },
                }),
            ),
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
struct SuggestedReviewer {
    reviewer: Account,
}

#[derive(Clone, Debug, Deserialize)]
struct CandidatePull {
    author: Option<Account>,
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
    let Some(repository_node) = page.data.repository else {
        return Err(failure(
            ForgeFailureCode::NotFound,
            format!(
                "repository {}/{} is not visible",
                repository.owner, repository.name
            ),
        ));
    };
    let author = repository_node
        .pull_request
        .as_ref()
        .and_then(|pull| pull.author.as_ref())
        .map(|author| author.login.to_lowercase());
    let mut listed: Vec<(String, ForgeReviewerCandidate)> = Vec::new();
    let mut add = |account: Account, suggested: bool| {
        let key = account.login.to_lowercase();
        if Some(&key) != author.as_ref() && !listed.iter().any(|(existing, _)| existing == &key) {
            listed.push((
                key,
                ForgeReviewerCandidate {
                    login: account.login,
                    name: account.name,
                    avatar_url: account.avatar_url,
                    suggested,
                },
            ));
        }
    };
    if search.is_empty() {
        if let Some(pull) = &repository_node.pull_request {
            for suggestion in &pull.suggested_reviewers {
                add(suggestion.reviewer.clone(), true);
            }
        }
    }
    for user in repository_node.assignable_users.nodes {
        add(user, false);
    }
    Ok(listed
        .into_iter()
        .take(20)
        .map(|(_, candidate)| candidate)
        .collect())
}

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
            return Some(action_failure(
                if error.code == ForgeFailureCode::Unauthenticated {
                    ActionFailureCode::Unauthenticated
                } else {
                    ActionFailureCode::Failed
                },
                error.message,
            ));
        }
    };
    if !snapshot.head_sha.eq_ignore_ascii_case(&request.head_sha) {
        return Some(action_failure(
            ActionFailureCode::Stale,
            format!(
                "the pull request head moved from {} to {}",
                request.head_sha, snapshot.head_sha
            ),
        ));
    }
    let endpoint = format!("repos/{}/{}/actions", repository.owner, repository.name);
    let mut failed = HashSet::new();
    let mut running = HashSet::new();
    for check in &snapshot.checks {
        let Some(run) = check.rerun.as_ref().and_then(actions_run_of) else {
            continue;
        };
        if check.state == CheckState::Failure {
            failed.insert(run);
        } else if check.state == CheckState::Pending {
            running.insert(run);
        }
    }
    let runs: Vec<_> = failed
        .iter()
        .copied()
        .filter(|run| !running.contains(run))
        .collect();
    if runs.is_empty() {
        return Some(action_failure(
            ActionFailureCode::Failed,
            if failed.is_empty() {
                "No failed GitHub Actions job of the head commit can be rerun"
            } else {
                "Every workflow run with a failed job is still running; rerun it once it finishes"
            },
        ));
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
        Some(action_failure(
            ActionFailureCode::Failed,
            format!(
                "GitHub refused to rerun {} of {} workflow runs: {}",
                refusals.len(),
                runs.len(),
                refusals.join("; ")
            ),
        ))
    }
}
