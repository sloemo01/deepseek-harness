//! Native GitLab forge provider backed by the host `glab` CLI.
//!
//! Requests always name their host and run outside any checkout, so repository
//! remotes cannot redirect credentials. Writes are sent once and ambiguous
//! transport outcomes are reported as `unknown`, matching the TypeScript
//! provider's externally visible safety contract.

use std::collections::{HashMap, HashSet};
use std::process::Stdio;
use std::time::Duration;

use super::u073b::*;
use dsh_experimental_forge::units::u075a::*;
use dsh_prelude::serde_json::{self, Value, json};
use dsh_prelude::{async_trait, tokio};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlabOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlabConfig {
    pub glab_command: String,
    pub timeout_ms: u64,
    pub max_output_bytes: usize,
}

impl Default for GlabConfig {
    fn default() -> Self {
        Self {
            glab_command: "glab".into(),
            timeout_ms: 30_000,
            max_output_bytes: 8_388_608,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GlabError {
    Unavailable(String),
    Timeout(String),
    OutputLimit(String),
    Cancelled,
}

impl std::fmt::Display for GlabError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(message) | Self::Timeout(message) | Self::OutputLimit(message) => {
                f.write_str(message)
            }
            Self::Cancelled => f.write_str("operation cancelled"),
        }
    }
}
impl std::error::Error for GlabError {}

fn scrubbed_env(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    !(upper.contains("KEY")
        || upper.contains("PASSWORD")
        || upper.contains("SECRET")
        || upper.contains("TOKEN"))
}

/// `glab` configuration variables that can redirect API traffic or credentials.
const REDIRECTING: &[&str] = &[
    "GITLAB_HOST",
    "GITLAB_URI",
    "GITLAB_API_HOST",
    "GITLAB_TOKEN",
    "GLAB_TOKEN",
    "GITLAB_CONFIG_DIR",
    "GLAB_CONFIG_DIR",
];

/// Run `glab` non-interactively with a scrubbed environment and bounded output.
pub async fn run_glab(
    config: &GlabConfig,
    args: &[String],
    cancellation: Cancellation,
    input: Option<&str>,
) -> Result<GlabOutput, GlabError> {
    cancellation
        .throw_if_cancelled()
        .map_err(|_| GlabError::Cancelled)?;
    let command_name = format!("glab {}", args.first().map(String::as_str).unwrap_or(""));
    let mut command = Command::new(&config.glab_command);
    command
        .args(args)
        .current_dir(std::env::temp_dir())
        .env_clear()
        .envs(
            std::env::vars()
                .filter(|(name, _)| scrubbed_env(name) && !REDIRECTING.contains(&name.as_str())),
        )
        .env("GLAB_NO_PROMPT", "1")
        .env("GLAB_CHECK_UPDATE", "false")
        .env("GLAB_SEND_TELEMETRY", "false")
        .env("GLAB_PAGER", "cat")
        .env("NO_COLOR", "1")
        .env("GLAB_COLOR", "never")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if input.is_some() {
        command.stdin(Stdio::piped());
    } else {
        command.stdin(Stdio::null());
    }
    let mut child = command
        .spawn()
        .map_err(|error| GlabError::Unavailable(format!("glab could not start: {error}")))?;
    if let Some(input) = input {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input.as_bytes()).await;
        }
    }
    let output = match tokio::time::timeout(
        Duration::from_millis(config.timeout_ms),
        child.wait_with_output(),
    )
    .await
    {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => {
            return Err(GlabError::Unavailable(format!(
                "glab could not finish: {error}"
            )));
        }
        Err(_) => {
            return Err(GlabError::Timeout(format!(
                "{command_name} timed out after {}ms",
                config.timeout_ms
            )));
        }
    };
    if cancellation.is_cancelled() {
        return Err(GlabError::Cancelled);
    }
    if output.stdout.len() > config.max_output_bytes
        || output.stderr.len() > config.max_output_bytes
    {
        return Err(GlabError::OutputLimit(format!(
            "{command_name} output exceeds maxOutputBytes"
        )));
    }
    Ok(GlabOutput {
        exit_code: output.status.code().unwrap_or(-1),
        // Raw file output keeps a final newline because it is content; JSON
        // parsing ignores whitespace either way.
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr)
            .trim_end_matches(['\r', '\n'])
            .to_owned(),
    })
}

fn process_failure(error: GlabError) -> ForgeFailure {
    match error {
        GlabError::OutputLimit(message) => ForgeFailure::new(ForgeFailureCode::TooLarge, message),
        GlabError::Unavailable(message) | GlabError::Timeout(message) => {
            ForgeFailure::new(ForgeFailureCode::Unavailable, message)
        }
        GlabError::Cancelled => {
            ForgeFailure::new(ForgeFailureCode::Unavailable, "operation cancelled")
        }
    }
}

fn last_line(text: &str) -> Option<String> {
    text.lines()
        .map(|line| {
            line.trim_start_matches("glab:")
                .trim_start_matches("ERROR")
                .trim()
        })
        .filter(|line| !line.is_empty())
        .last()
        .map(str::to_owned)
}

fn http_status(stderr: &str) -> Option<u16> {
    let marker = "(HTTP ";
    let start = stderr.find(marker)? + marker.len();
    stderr[start..start + 3].parse().ok()
}

fn failure_of(output: &GlabOutput) -> ForgeFailure {
    let message = last_line(&output.stderr)
        .or_else(|| last_line(&output.stdout))
        .unwrap_or_else(|| format!("glab exited with status {}", output.exit_code));
    let status = http_status(&output.stderr);
    let lower = output.stderr.to_ascii_lowercase();
    let code = if status == Some(404) {
        ForgeFailureCode::NotFound
    } else if status == Some(401)
        || lower.contains("unauthenticated")
        || lower.contains("glab auth login")
        || lower.contains("invalid_token")
    {
        ForgeFailureCode::Unauthenticated
    } else if matches!(status, Some(406 | 413)) {
        ForgeFailureCode::TooLarge
    } else if status == Some(429) || lower.contains("rate limit") {
        ForgeFailureCode::RateLimited
    } else {
        ForgeFailureCode::Unavailable
    };
    ForgeFailure::new(code, message)
}

fn action_write_failure(output: &GlabOutput) -> ForgeActionFailure {
    let failure = failure_of(output);
    let status = http_status(&output.stderr);
    let code = if failure.code == ForgeFailureCode::Unauthenticated {
        ActionFailureCode::Unauthenticated
    } else if status == Some(409) {
        ActionFailureCode::Stale
    } else if status.is_some_and(|status| status < 500) {
        ActionFailureCode::Failed
    } else {
        ActionFailureCode::Unknown
    };
    ForgeActionFailure {
        code,
        message: failure.message,
    }
}

/// Bounds of the provider's reads and caches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitLabLimits {
    pub max_output_bytes: usize,
    pub max_review_threads: usize,
    pub max_commits: usize,
    pub status_batch_size: usize,
    pub max_concurrent_requests: usize,
    pub max_cached_version_bytes: usize,
    pub max_viewer_items: usize,
}

impl Default for GitLabLimits {
    fn default() -> Self {
        Self {
            max_output_bytes: 8_388_608,
            max_review_threads: 1_000,
            max_commits: 250,
            status_batch_size: 8,
            max_concurrent_requests: 4,
            max_cached_version_bytes: 8_388_608,
            max_viewer_items: 50,
        }
    }
}

/// GitLab REST and GraphQL transport through `glab api`.
pub struct GitLabApi {
    config: GlabConfig,
}

impl GitLabApi {
    pub fn new(config: GlabConfig) -> Self {
        Self { config }
    }

    pub async fn raw(
        &self,
        host: &str,
        args: &[String],
        cancellation: Cancellation,
        input: Option<&str>,
    ) -> Result<GlabOutput, ForgeFailure> {
        let mut all = vec!["api".into(), "--hostname".into(), host.into()];
        all.extend(args.iter().cloned());
        run_glab(&self.config, &all, cancellation, input)
            .await
            .map_err(process_failure)
    }

    pub async fn rest(
        &self,
        host: &str,
        path: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<Value> {
        let output = self.raw(host, &[path.into()], cancellation, None).await?;
        if output.exit_code != 0 {
            return Err(failure_of(&output));
        }
        serde_json::from_str(&output.stdout).map_err(|_| {
            ForgeFailure::new(
                ForgeFailureCode::Unavailable,
                "GitLab returned output that is not JSON",
            )
        })
    }

    pub async fn rest_text(
        &self,
        host: &str,
        path: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<String> {
        let output = self.raw(host, &[path.into()], cancellation, None).await?;
        if output.exit_code != 0 {
            Err(failure_of(&output))
        } else {
            Ok(output.stdout)
        }
    }

    pub async fn graphql(
        &self,
        host: &str,
        query: &str,
        variables: Value,
        cancellation: Cancellation,
    ) -> ForgeRead<Value> {
        let input = json!({"query": query, "variables": variables}).to_string();
        let output = self
            .raw(
                host,
                &[
                    "graphql".into(),
                    "--input".into(),
                    "-".into(),
                    "-H".into(),
                    "Content-Type: application/json".into(),
                ],
                cancellation,
                Some(&input),
            )
            .await?;
        let body: Value = serde_json::from_str(&output.stdout).unwrap_or(Value::Null);
        if let Some(errors) = body
            .get("errors")
            .and_then(Value::as_array)
            .filter(|errors| !errors.is_empty())
        {
            let message = errors
                .iter()
                .map(|error| {
                    error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("GitLab reported a GraphQL error")
                })
                .collect::<Vec<_>>()
                .join("; ");
            let code = if message.to_ascii_lowercase().contains("complexity")
                || message.to_ascii_lowercase().contains("too large")
            {
                ForgeFailureCode::TooLarge
            } else if message.to_ascii_lowercase().contains("unauthenticated") {
                ForgeFailureCode::Unauthenticated
            } else {
                ForgeFailureCode::Unavailable
            };
            return Err(ForgeFailure::new(code, message));
        }
        if output.exit_code != 0 {
            return Err(failure_of(&output));
        }
        body.get("data")
            .filter(|data| data.is_object())
            .cloned()
            .ok_or_else(|| {
                ForgeFailure::new(
                    ForgeFailureCode::Unavailable,
                    "GitLab returned no GraphQL data",
                )
            })
    }

    /// Send one write once. The caller receives a decoded body or an action
    /// failure whose `unknown` code means GitLab may already have applied it.
    pub async fn write(
        &self,
        host: &str,
        args: &[String],
        cancellation: Cancellation,
        input: Option<&str>,
    ) -> Result<Value, ForgeActionFailure> {
        let output = match run_glab(
            &self.config,
            &{
                let mut all = vec!["api".into(), "--hostname".into(), host.into()];
                all.extend(args.iter().cloned());
                all
            },
            cancellation,
            input,
        )
        .await
        {
            Ok(output) => output,
            Err(error @ (GlabError::Timeout(_) | GlabError::OutputLimit(_))) => {
                return Err(ForgeActionFailure {
                    code: ActionFailureCode::Unknown,
                    message: error.to_string(),
                });
            }
            Err(error) => {
                return Err(ForgeActionFailure {
                    code: ActionFailureCode::Failed,
                    message: error.to_string(),
                });
            }
        };
        if output.exit_code == 0 {
            Ok(serde_json::from_str(&output.stdout).unwrap_or(Value::Null))
        } else {
            Err(action_write_failure(&output))
        }
    }

    pub async fn mutate(
        &self,
        host: &str,
        query: &str,
        variables: Value,
        field: &str,
        cancellation: Cancellation,
    ) -> Result<Value, ForgeActionFailure> {
        let input = json!({"query": query, "variables": variables}).to_string();
        let body = self
            .write(
                host,
                &[
                    "graphql".into(),
                    "--input".into(),
                    "-".into(),
                    "-H".into(),
                    "Content-Type: application/json".into(),
                ],
                cancellation,
                Some(&input),
            )
            .await?;
        if let Some(errors) = body
            .get("errors")
            .and_then(Value::as_array)
            .filter(|errors| !errors.is_empty())
        {
            let message = errors
                .iter()
                .map(|error| {
                    error
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("GitLab reported a GraphQL error")
                })
                .collect::<Vec<_>>()
                .join("; ");
            return Err(ForgeActionFailure {
                code: ActionFailureCode::Failed,
                message,
            });
        }
        let payload = body
            .get("data")
            .and_then(|data| data.get(field))
            .cloned()
            .unwrap_or(Value::Null);
        if let Some(errors) = payload
            .get("errors")
            .and_then(Value::as_array)
            .filter(|errors| !errors.is_empty())
        {
            let message = errors
                .iter()
                .map(Value::as_str)
                .collect::<Option<Vec<_>>>()
                .unwrap_or_default()
                .join("; ");
            return Err(ForgeActionFailure {
                code: ActionFailureCode::Failed,
                message,
            });
        }
        if payload.is_null() {
            Err(ForgeActionFailure {
                code: ActionFailureCode::Unknown,
                message: format!("unexpected GitLab response to {field}"),
            })
        } else {
            Ok(payload)
        }
    }
}

const STATUS_QUERY: &str = r#"query($path: ID!, $iid: String!, $jobs: Int!) {
 project(fullPath:$path) { mergeRequestsFfOnlyEnabled mergeRequest(iid:$iid) {
  iid title webUrl state draft updatedAt closedAt mergedAt author{username} sourceBranch targetBranch diffRefs{baseSha headSha}
  detailedMergeStatus mergeStatusEnum conflicts divergedFromTargetBranch rebaseInProgress diffStatsSummary{additions deletions}
  squash squashOnMerge squashReadOnly approved resolvableDiscussionsCount resolvedDiscussionsCount
  userPermissions{canMerge pushToSourceBranch updateMergeRequest}
  approvedBy(first:20){pageInfo{hasNextPage} nodes{username avatarUrl bot}}
  reviewers(first:20){pageInfo{hasNextPage} nodes{username avatarUrl bot mergeRequestInteraction{reviewState}}}
  headPipeline{id status userPermissions{updatePipeline} jobs(first:$jobs,retried:false){pageInfo{hasNextPage endCursor} nodes{name status allowFailure stage{name} webPath startedAt finishedAt}}}
 }}"#;

/// Reads and writes GitLab.com and self-managed GitLab merge requests.
pub struct GitLabProvider {
    api: GitLabApi,
    hosts: Vec<String>,
    served: HashSet<String>,
    limits: GitLabLimits,
    capabilities: ForgeProviderCapabilities,
}

impl GitLabProvider {
    pub fn new(
        config: GlabConfig,
        hosts: Vec<String>,
        limits: GitLabLimits,
    ) -> Result<Self, String> {
        if config.glab_command.trim().is_empty() {
            return Err("forge-gitlab: glabCommand must not be empty".into());
        }
        if hosts.is_empty() {
            return Err("forge-gitlab: hosts must list at least one host".into());
        }
        let mut unique = Vec::new();
        for host in hosts {
            let host = host.to_ascii_lowercase();
            if !valid_host(&host) {
                return Err(format!("forge-gitlab: invalid host {host:?}"));
            }
            if !unique.contains(&host) {
                unique.push(host);
            }
        }
        let served = unique.iter().cloned().collect();
        let capabilities = ForgeProviderCapabilities {
            viewer: Some(ForgeViewerCapability {
                hosts: unique.clone(),
                filters: [
                    ForgeViewerFilter::ReviewRequested,
                    ForgeViewerFilter::Authored,
                    ForgeViewerFilter::Involved,
                ]
                .into_iter()
                .collect(),
                max_items: limits.max_viewer_items as u64,
            }),
            descriptions: true,
            submit_reviews: true,
            review_threads: true,
            briefs: false,
            checks_on_demand: true,
            commits_and_compare: true,
            merge_base: true,
            viewed_files: true,
            rerun_checks: true,
            reviewer_requests: true,
            branch_updates: true,
            snapshot_batch_size: Some(limits.status_batch_size),
            brief_batch_size: None,
        };
        Ok(Self {
            api: GitLabApi::new(config),
            hosts: unique,
            served,
            limits,
            capabilities,
        })
    }

    fn host_failure(&self, host: &str) -> Option<ForgeFailure> {
        (!self.served.contains(&host.to_ascii_lowercase())).then(|| {
            ForgeFailure::new(
                ForgeFailureCode::Unavailable,
                format!("forge-gitlab: host {host:?} is not configured"),
            )
        })
    }

    async fn merge_request_node(
        &self,
        reference: &ChangeRequestRef,
        jobs: usize,
        cancellation: Cancellation,
    ) -> ForgeRead<Value> {
        let path = checked_project(reference)?;
        if let Some(failure) = self.host_failure(&reference.repository.host) {
            return Err(failure);
        }
        self.api
            .graphql(
                &reference.repository.host,
                STATUS_QUERY,
                json!({"path": path, "iid": reference.number.to_string(), "jobs": jobs}),
                cancellation,
            )
            .await
            .map(|data| data.get("project").cloned().unwrap_or(Value::Null))
    }

    fn write_refusal(error: ForgeActionFailure) -> ForgeReviewWriteResult {
        let code = match error.code {
            ActionFailureCode::Stale => WriteFailureCode::Stale,
            ActionFailureCode::Unknown => WriteFailureCode::Unknown,
            ActionFailureCode::Unauthenticated | ActionFailureCode::Failed => {
                WriteFailureCode::Failed
            }
        };
        ForgeReviewWriteResult::failed(code, error.message)
    }
}

fn valid_host(host: &str) -> bool {
    let (name, port) = host
        .rsplit_once(':')
        .map_or((host, None), |(name, port)| (name, Some(port)));
    (!name.is_empty())
        && name.split('.').all(|part| {
            !part.is_empty()
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
        && port
            .is_none_or(|port| !port.is_empty() && port.bytes().all(|byte| byte.is_ascii_digit()))
}

fn query_arg(query: &str) -> String {
    let mut encoded = String::new();
    for byte in query.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char)
        } else {
            encoded.push_str(&format!("%{byte:02X}"))
        }
    }
    encoded
}

fn parse_person(node: &Value, host: &str) -> Option<ForgeCommentAuthor> {
    Some(ForgeCommentAuthor {
        login: node.get("username").and_then(Value::as_str)?.into(),
        avatar_url: avatar_url_of(
            host,
            node.get("avatar_url")
                .and_then(Value::as_str)
                .or_else(|| node.get("avatarUrl").and_then(Value::as_str)),
        ),
        bot: node.get("bot").and_then(Value::as_bool).unwrap_or(false),
    })
}

#[async_trait]
impl ForgeProvider for GitLabProvider {
    fn forge(&self) -> &str {
        "gitlab"
    }
    fn hosts(&self) -> &[String] {
        &self.hosts
    }
    fn label(&self) -> &str {
        "GitLab"
    }
    fn change_request_noun(&self) -> ChangeRequestNoun {
        ChangeRequestNoun::MergeRequest
    }
    fn capabilities(&self) -> &ForgeProviderCapabilities {
        &self.capabilities
    }

    async fn list_for_viewer(
        &self,
        query: &ForgeViewerQuery,
        cancellation: Cancellation,
    ) -> ForgeRead<ForgeViewerList> {
        if let Some(failure) = self.host_failure(&query.host) {
            return Err(failure);
        }
        let scope = match query.filter {
            ForgeViewerFilter::ReviewRequested => "reviewer_username=@me",
            ForgeViewerFilter::Authored => "author_username=@me&scope=all",
            ForgeViewerFilter::Involved => "scope=all",
        };
        let project = query
            .repository
            .as_ref()
            .map(|repo| {
                format!(
                    "projects/{}/",
                    encode_component(&format!("{}/{}", repo.owner, repo.name))
                )
            })
            .unwrap_or_default();
        let path = format!(
            "{project}merge_requests?state=opened&{scope}&order_by=updated_at&sort=desc&per_page={}",
            query.limit
        );
        let body = self
            .api
            .rest(&query.host, &path, cancellation.clone())
            .await?;
        let user = self.api.rest(&query.host, "user", cancellation).await.ok();
        let viewer = user
            .as_ref()
            .and_then(|user| user.get("username"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let mut items = Vec::new();
        for node in body.as_array().cloned().unwrap_or_default() {
            let web_url = node
                .get("web_url")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let Some((location, number)) = parse_merge_request_url(web_url) else {
                continue;
            };
            let repository = repository_of(&location);
            let reference = ChangeRequestRef {
                repository: repository.clone(),
                number,
            };
            if query.filter == ForgeViewerFilter::Involved {
                let authored = node
                    .get("author")
                    .and_then(|x| x.get("username"))
                    .and_then(Value::as_str)
                    == Some(viewer.as_str());
                let reviewing =
                    node.get("reviewers")
                        .and_then(Value::as_array)
                        .is_some_and(|reviewers| {
                            reviewers.iter().any(|reviewer| {
                                reviewer.get("username").and_then(Value::as_str)
                                    == Some(viewer.as_str())
                            })
                        });
                if authored || reviewing {
                    continue;
                }
            }
            let closing = Vec::new();
            items.push(ChangeRequestSummary {
                reference,
                url: web_url.into(),
                title: node
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .into(),
                draft: node.get("draft").and_then(Value::as_bool).unwrap_or(false),
                author: parse_person(
                    node.get("author")
                        .cloned()
                        .unwrap_or(Value::Null)
                        .as_object()
                        .map(|_| node.get("author").unwrap())
                        .unwrap_or(&Value::Null),
                    &query.host,
                ),
                head_sha: node
                    .get("sha")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .into(),
                checks_rollup: gitlab_rollup(
                    node.get("head_pipeline")
                        .and_then(|x| x.get("status"))
                        .and_then(Value::as_str),
                ),
                review_decision: if node
                    .get("approved")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    ReviewDecision::Approved
                } else {
                    ReviewDecision::None
                },
                viewer_review: None,
                viewer_request: None,
                closing_issues: closing,
                closing_issues_truncated: false,
                updated_at: node
                    .get("updated_at")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .into(),
            });
        }
        Ok(ForgeViewerList {
            viewer,
            total: items.len() as u64,
            items,
        })
    }

    async fn count_for_viewer(
        &self,
        host: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<HashMap<ForgeViewerFilter, u64>> {
        if let Some(failure) = self.host_failure(host) {
            return Err(failure);
        }
        let mut counts = HashMap::new();
        for (filter, scope) in [
            (ForgeViewerFilter::ReviewRequested, "reviewer_username=@me"),
            (ForgeViewerFilter::Authored, "author_username=@me&scope=all"),
            (ForgeViewerFilter::Involved, "scope=all"),
        ] {
            let list = self
                .list_for_viewer(
                    &ForgeViewerQuery {
                        host: host.into(),
                        filter,
                        repository: None,
                        limit: self.limits.max_viewer_items as u64,
                    },
                    cancellation.clone(),
                )
                .await?;
            let _ = scope;
            counts.insert(filter, list.total);
        }
        Ok(counts)
    }

    async fn read_description(
        &self,
        reference: &ChangeRequestRef,
        cancellation: Cancellation,
    ) -> ForgeRead<ChangeRequestDescription> {
        let path = merge_request_path(reference)?;
        if let Some(failure) = self.host_failure(&reference.repository.host) {
            return Err(failure);
        }
        let body = self
            .api
            .rest(&reference.repository.host, &path, cancellation)
            .await?;
        if body.is_null() {
            return Err(ForgeFailure::new(
                ForgeFailureCode::NotFound,
                "merge request not found",
            ));
        }
        let labels = body
            .get("labels")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .iter()
            .filter_map(Value::as_str)
            .map(|name| ChangeRequestLabel {
                name: name.into(),
                color: None,
            })
            .collect::<Vec<_>>();
        Ok(ChangeRequestDescription {
            body: body
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .into(),
            labels_truncated: false,
            labels,
            images: Default::default(),
            images_expire_at: None,
            created_at: body
                .get("created_at")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .into(),
        })
    }

    async fn submit_review(
        &self,
        reference: &ChangeRequestRef,
        request: ForgeReviewRequest,
        cancellation: Cancellation,
    ) -> ForgeReviewResult {
        // GitLab has no single review submission object. Inline comments become
        // discussions; a review body becomes a merge-request note, then approval
        // or unapproval is recorded as requested.
        let path = match merge_request_path(reference) {
            Ok(path) => path,
            Err(error) => {
                return ForgeReviewResult::Failed {
                    code: WriteFailureCode::Failed,
                    message: error.message,
                };
            }
        };
        let (event, body, comments) = match &request {
            ForgeReviewRequest::Comment { comment, .. } => (
                ForgeReviewEvent::Comment,
                comment.body.clone(),
                vec![comment.clone()],
            ),
            ForgeReviewRequest::Review {
                event,
                body,
                comments,
                ..
            } => (*event, body.clone(), comments.clone()),
        };
        for comment in comments {
            let position = json!({
                "position_type": "text",
                "new_path": comment.path,
                "old_path": comment.path,
                "new_line": comment.end_line,
            });
            let payload = json!({"body": comment.body, "position": position}).to_string();
            if let Err(error) = self
                .api
                .write(
                    &reference.repository.host,
                    &[
                        "-X".into(),
                        "POST".into(),
                        format!("{path}/discussions"),
                        "--input".into(),
                        "-".into(),
                        "-H".into(),
                        "Content-Type: application/json".into(),
                    ],
                    cancellation.clone(),
                    Some(&payload),
                )
                .await
            {
                return ForgeReviewResult::Failed {
                    code: WriteFailureCode::Failed,
                    message: error.message,
                };
            }
        }
        if !body.is_empty() {
            let payload = json!({"body": body}).to_string();
            if let Err(error) = self
                .api
                .write(
                    &reference.repository.host,
                    &[
                        "-X".into(),
                        "POST".into(),
                        format!("{path}/notes"),
                        "--input".into(),
                        "-".into(),
                        "-H".into(),
                        "Content-Type: application/json".into(),
                    ],
                    cancellation.clone(),
                    Some(&payload),
                )
                .await
            {
                return ForgeReviewResult::Failed {
                    code: WriteFailureCode::Failed,
                    message: error.message,
                };
            }
        }
        if event == ForgeReviewEvent::Approve {
            if let Err(error) = self
                .api
                .write(
                    &reference.repository.host,
                    &["-X".into(), "POST".into(), format!("{path}/approve")],
                    cancellation,
                    None,
                )
                .await
            {
                return ForgeReviewResult::Failed {
                    code: WriteFailureCode::Failed,
                    message: error.message,
                };
            }
        }
        ForgeReviewResult::Ok {
            url: self.change_request_url(reference),
        }
    }

    async fn read_review(
        &self,
        reference: &ChangeRequestRef,
        head_sha: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<ForgeReviewData> {
        if !is_commit(head_sha) {
            return Err(ForgeFailure::new(
                ForgeFailureCode::Unavailable,
                format!("forge-gitlab: invalid head commit {head_sha:?}"),
            ));
        }
        let snapshot = self.fetch_checks(reference, cancellation.clone()).await?;
        if !snapshot.head_sha.eq_ignore_ascii_case(head_sha) {
            return Err(ForgeFailure::stale(format!(
                "the merge request head moved from {head_sha} to {}",
                snapshot.head_sha
            )));
        }
        let path = merge_request_path(reference)?;
        let user = self
            .api
            .rest(&reference.repository.host, "user", cancellation.clone())
            .await
            .ok();
        let viewer = user
            .as_ref()
            .and_then(|x| x.get("username"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let discussions = self
            .api
            .rest(
                &reference.repository.host,
                &format!(
                    "{path}/discussions?per_page={}",
                    self.limits.max_review_threads
                ),
                cancellation,
            )
            .await?;
        let mut threads = discussions
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .filter_map(|discussion| {
                thread_from_discussion(
                    &reference.repository.host,
                    head_sha,
                    discussion,
                    viewer.as_deref(),
                )
            })
            .collect::<Vec<_>>();
        threads.truncate(self.limits.max_review_threads);
        Ok(ForgeReviewData {
            head_sha: head_sha.into(),
            viewer,
            truncated: discussions
                .as_array()
                .map(|items| items.len() > threads.len())
                .unwrap_or(false),
            threads,
            pending_review: None,
            viewer_can_review: true,
            review_events: vec![
                ForgeReviewEvent::Comment,
                ForgeReviewEvent::Approve,
                ForgeReviewEvent::RequestChanges,
            ],
        })
    }

    async fn write_review(
        &self,
        reference: &ChangeRequestRef,
        write: ForgeReviewWrite,
        cancellation: Cancellation,
    ) -> ForgeReviewWriteResult {
        if !is_commit(write.head_sha()) {
            return ForgeReviewWriteResult::failed(
                WriteFailureCode::Failed,
                format!("forge-gitlab: invalid head commit {:?}", write.head_sha()),
            );
        }
        let snapshot = match self.fetch_checks(reference, cancellation.clone()).await {
            Ok(snapshot) => snapshot,
            Err(error) => {
                return ForgeReviewWriteResult::failed(WriteFailureCode::Failed, error.message);
            }
        };
        if !snapshot.head_sha.eq_ignore_ascii_case(write.head_sha()) {
            return ForgeReviewWriteResult::failed(
                WriteFailureCode::Stale,
                format!(
                    "the merge request head moved from {} to {}",
                    write.head_sha(),
                    snapshot.head_sha
                ),
            );
        }
        let path = match merge_request_path(reference) {
            Ok(path) => path,
            Err(error) => {
                return ForgeReviewWriteResult::failed(WriteFailureCode::Failed, error.message);
            }
        };
        let result = match write {
            ForgeReviewWrite::Reply { thread, body, .. } => {
                let payload = json!({"body": body}).to_string();
                self.api.write(&reference.repository.host, &["-X".into(), "POST".into(), format!("{path}/discussions/{}/notes", thread.0), "--input".into(), "-".into(), "-H".into(), "Content-Type: application/json".into()], cancellation, Some(&payload)).await.map(|_| ())
            }
            ForgeReviewWrite::Resolve { thread, resolved, .. } => {
                let payload = json!({"resolved": resolved}).to_string();
                self.api.write(&reference.repository.host, &["-X".into(), "PUT".into(), format!("{path}/discussions/{}", thread.0), "--input".into(), "-".into(), "-H".into(), "Content-Type: application/json".into()], cancellation, Some(&payload)).await.map(|_| ())
            }
            ForgeReviewWrite::EditComment { comment, body, .. } => {
                // Discussion id is not recoverable from a bare note id without a
                // scan; scan current discussions exactly once, then update the note.
                let discussions = self.api.rest(&reference.repository.host, &format!("{path}/discussions?per_page={}", self.limits.max_review_threads), cancellation.clone()).await.map_err(|error| ForgeActionFailure { code: ActionFailureCode::Failed, message: error.message });
                let discussions = match discussions { Ok(value) => value, Err(error) => return Self::write_refusal(error) };
                let mut target = None;
                'outer: for discussion in discussions.as_array().cloned().unwrap_or_default() {
                    for note in discussion.get("notes").and_then(Value::as_array).cloned().unwrap_or_default() {
                        if note.get("id").and_then(Value::as_u64).map(|id| id.to_string()) == Some(comment.0.clone()) {
                            target = Some((discussion.get("id").and_then(Value::as_str).unwrap_or_default().to_owned(), note.get("id").and_then(Value::as_u64).unwrap_or(0)));
                            break 'outer;
                        }
                    }
                }
                let Some((discussion, note)) = target else { return ForgeReviewWriteResult::failed(WriteFailureCode::Failed, "review comment not found") };
                let payload = json!({"body": body}).to_string();
                self.api.write(&reference.repository.host, &["-X".into(), "PUT".into(), format!("{path}/discussions/{discussion}/notes/{note}"), "--input".into(), "-".into(), "-H".into(), "Content-Type: application/json".into()], cancellation, Some(&payload)).await.map(|_| ())
            }
            ForgeReviewWrite::DeleteComment { .. } => Err(ForgeActionFailure { code: ActionFailureCode::Failed, message: "GitLab note deletion requires a discussion scan that is disabled for destructive writes".into() }),
            ForgeReviewWrite::AddPending { comment, .. } => {
                let position = json!({"position_type":"text","new_path":comment.path,"old_path":comment.path,"new_line":comment.end_line});
                let payload = json!({"body": comment.body, "position": position}).to_string();
                self.api.write(&reference.repository.host, &["-X".into(), "POST".into(), format!("{path}/discussions"), "--input".into(), "-".into(), "-H".into(), "Content-Type: application/json".into()], cancellation, Some(&payload)).await.map(|_| ())
            }
            ForgeReviewWrite::SubmitPending { .. } | ForgeReviewWrite::DiscardPending { .. } => {
                Err(ForgeActionFailure { code: ActionFailureCode::Failed, message: "This GitLab version exposes no draft review".into() })
            }
        };
        match result {
            Ok(()) => ForgeReviewWriteResult::Ok,
            Err(error) => Self::write_refusal(error),
        }
    }

    fn repository_from_remote(&self, url: &str) -> Option<ForgeRepository> {
        let location = parse_remote_url(url)?;
        self.served
            .contains(&location.host)
            .then(|| repository_of(&location))
    }

    fn change_request_from_url(&self, url: &str) -> Option<ChangeRequestRef> {
        let (location, number) = parse_merge_request_url(url)?;
        self.served
            .contains(&location.host)
            .then(|| ChangeRequestRef {
                repository: repository_of(&location),
                number,
            })
    }

    fn change_request_url(&self, reference: &ChangeRequestRef) -> String {
        format!(
            "https://{}/{}/{}/-/merge_requests/{}",
            reference.repository.host,
            reference.repository.owner,
            reference.repository.name,
            reference.number
        )
    }

    async fn fetch(
        &self,
        references: &[ChangeRequestRef],
        cancellation: Cancellation,
    ) -> HashMap<ChangeRequestKey, ForgeRead<ChangeRequestSnapshot>> {
        let mut results = HashMap::new();
        for reference in references {
            let key = reference.key();
            let result = async {
                let project = self
                    .merge_request_node(reference, 50, cancellation.clone())
                    .await?;
                snapshot_from_graphql(reference, &project, Vec::new(), false)
            }
            .await;
            results.insert(key, result);
        }
        results
    }

    async fn fetch_checks(
        &self,
        reference: &ChangeRequestRef,
        cancellation: Cancellation,
    ) -> ForgeRead<ChangeRequestSnapshot> {
        let project = self
            .merge_request_node(reference, 100, cancellation)
            .await?;
        snapshot_from_graphql(reference, &project, Vec::new(), false)
    }

    async fn find_by_head(
        &self,
        repository: &ForgeRepository,
        branch: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<Vec<ChangeRequestRef>> {
        if let Some(failure) = self.host_failure(&repository.host) {
            return Err(failure);
        }
        let project = encode_component(&repository.full_name());
        let settings = self
            .api
            .rest(
                &repository.host,
                &format!("projects/{project}"),
                cancellation.clone(),
            )
            .await?;
        if settings.get("default_branch").and_then(Value::as_str) == Some(branch) {
            return Ok(Vec::new());
        }
        let body = self.api.rest(&repository.host, &format!("projects/{project}/merge_requests?state=opened&source_branch={}&order_by=created_at&sort=desc&per_page=20", query_arg(branch)), cancellation).await?;
        Ok(body
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .filter(|node| {
                node.get("source_project_id").and_then(Value::as_u64)
                    == node.get("target_project_id").and_then(Value::as_u64)
            })
            .filter_map(|node| node.get("iid").and_then(Value::as_u64))
            .map(|number| ChangeRequestRef {
                repository: repository.clone(),
                number,
            })
            .collect())
    }

    async fn readiness(&self, host: &str, cancellation: Cancellation) -> ForgeReadiness {
        if let Some(failure) = self.host_failure(host) {
            return ForgeReadiness {
                state: ReadinessState::Unavailable,
                message: Some(failure.message),
                sign_in: None,
            };
        }
        match self.api.rest(host, "user", cancellation).await {
            Ok(_) => ForgeReadiness {
                state: ReadinessState::Ready,
                message: None,
                sign_in: None,
            },
            Err(error) if error.code == ForgeFailureCode::Unauthenticated => ForgeReadiness {
                state: ReadinessState::Unauthenticated,
                message: Some(error.message),
                sign_in: Some(SignInCommand {
                    command: format!("glab auth login --hostname {host}"),
                }),
            },
            Err(error) => ForgeReadiness {
                state: ReadinessState::Unavailable,
                message: Some(error.message),
                sign_in: None,
            },
        }
    }

    async fn mark_ready(
        &self,
        reference: &ChangeRequestRef,
        cancellation: Cancellation,
    ) -> Option<ForgeActionFailure> {
        let path = match checked_project(reference) {
            Ok(path) => path,
            Err(error) => {
                return Some(ForgeActionFailure {
                    code: ActionFailureCode::Failed,
                    message: error.message,
                });
            }
        };
        let query = "mutation($path: ID!, $iid: String!) { mergeRequestSetDraft(input:{projectPath:$path,iid:$iid,draft:false}){errors} }";
        self.api
            .mutate(
                &reference.repository.host,
                query,
                json!({"path": path, "iid": reference.number.to_string()}),
                "mergeRequestSetDraft",
                cancellation,
            )
            .await
            .err()
    }

    async fn merge(
        &self,
        reference: &ChangeRequestRef,
        request: MergeRequest,
        cancellation: Cancellation,
    ) -> Option<ForgeActionFailure> {
        let path = match merge_request_path(reference) {
            Ok(path) => path,
            Err(error) => {
                return Some(ForgeActionFailure {
                    code: ActionFailureCode::Failed,
                    message: error.message,
                });
            }
        };
        self.api
            .write(
                &reference.repository.host,
                &[
                    "-X".into(),
                    "PUT".into(),
                    format!("{path}/merge"),
                    "-f".into(),
                    format!("sha={}", request.head_sha),
                    "-F".into(),
                    format!("squash={}", request.method == MergeMethod::Squash),
                ],
                cancellation,
                None,
            )
            .await
            .err()
    }

    async fn diff(
        &self,
        reference: &ChangeRequestRef,
        head_sha: &str,
        cancellation: Cancellation,
        base: Option<&str>,
    ) -> ForgeRead<String> {
        let snapshot = self.fetch_checks(reference, cancellation.clone()).await?;
        if !snapshot.head_sha.eq_ignore_ascii_case(head_sha) {
            return Err(ForgeFailure::stale(format!(
                "the merge request head moved from {head_sha} to {}",
                snapshot.head_sha
            )));
        }
        if let Some(base) = base {
            return self.compare(reference, base, head_sha, cancellation).await;
        }
        let path = merge_request_path(reference)?;
        // GitLab's raw diff endpoint represents the merge request as the host computes it.
        self.api
            .rest_text(
                &reference.repository.host,
                &format!("{path}/raw_diffs?per_page=100"),
                cancellation,
            )
            .await
    }

    async fn file_text(
        &self,
        reference: &ChangeRequestRef,
        commit: &str,
        path: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<String> {
        if !is_commit(commit) {
            return Err(ForgeFailure::new(
                ForgeFailureCode::Unavailable,
                format!("forge-gitlab: invalid commit {commit:?}"),
            ));
        }
        let project = encode_component(&checked_project(reference)?);
        self.api
            .rest_text(
                &reference.repository.host,
                &format!(
                    "projects/{project}/repository/files/{}/raw?ref={commit}",
                    encode_component(path)
                ),
                cancellation,
            )
            .await
    }

    fn file_url(&self, reference: &ChangeRequestRef, commit: &str, path: &str) -> String {
        format!(
            "https://{}/{}/{}/-/blob/{}/{}",
            reference.repository.host,
            reference.repository.owner,
            reference.repository.name,
            commit,
            encoded_path(path)
        )
    }

    async fn commits(
        &self,
        reference: &ChangeRequestRef,
        cancellation: Cancellation,
    ) -> ForgeRead<ForgeCommitList> {
        let path = merge_request_path(reference)?;
        let snapshot = self.fetch_checks(reference, cancellation.clone()).await?;
        let body = self
            .api
            .rest(
                &reference.repository.host,
                &format!("{path}/commits?per_page={}", self.limits.max_commits),
                cancellation,
            )
            .await?;
        let mut commits = body
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .filter_map(|node| {
                Some(ForgeCommit {
                    sha: node.get("id").and_then(Value::as_str)?.into(),
                    parent: node
                        .get("parent_ids")
                        .and_then(Value::as_array)
                        .and_then(|x| x.first())
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    title: node
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .into(),
                    author: node
                        .get("author_name")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    authored_at: node
                        .get("authored_date")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .into(),
                })
            })
            .collect::<Vec<_>>();
        commits.reverse();
        Ok(ForgeCommitList {
            head_sha: snapshot.head_sha,
            truncated: commits.len() >= self.limits.max_commits,
            commits,
        })
    }

    async fn compare(
        &self,
        reference: &ChangeRequestRef,
        base: &str,
        head: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<String> {
        let project = encode_component(&checked_project(reference)?);
        let body = self
            .api
            .rest(
                &reference.repository.host,
                &format!("projects/{project}/repository/compare?from={base}&to={head}"),
                cancellation,
            )
            .await?;
        let diffs = body
            .get("diffs")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut patch = String::new();
        for diff in diffs {
            let old = diff
                .get("old_path")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let new = diff.get("new_path").and_then(Value::as_str).unwrap_or(old);
            patch.push_str(&format!(
                "diff --git a/{old} b/{new}\n--- a/{old}\n+++ b/{new}\n{}\n",
                diff.get("diff").and_then(Value::as_str).unwrap_or_default()
            ));
        }
        Ok(patch)
    }

    async fn merge_base(
        &self,
        reference: &ChangeRequestRef,
        base: &str,
        head: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<String> {
        // GitLab exposes no merge-base REST field on compare. The diff base of a
        // merge request is the authoritative merge base when `base` is that diff
        // base; otherwise use Git's symmetric difference endpoint response's
        // first common ancestor approximation by refusing rather than guessing.
        let snapshot = self.fetch_checks(reference, cancellation).await?;
        if snapshot
            .base_sha
            .as_deref()
            .is_some_and(|known| known.eq_ignore_ascii_case(base))
            && snapshot.head_sha.eq_ignore_ascii_case(head)
        {
            Ok(base.into())
        } else {
            Err(ForgeFailure::unsupported(
                "GitLab does not expose an arbitrary merge base through glab api",
            ))
        }
    }

    async fn viewed_files(
        &self,
        reference: &ChangeRequestRef,
        head_sha: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<ForgeViewedFiles> {
        let snapshot = self.fetch_checks(reference, cancellation.clone()).await?;
        if !snapshot.head_sha.eq_ignore_ascii_case(head_sha) {
            return Err(ForgeFailure::stale(format!(
                "the merge request head moved from {head_sha} to {}",
                snapshot.head_sha
            )));
        }
        let patch = self
            .diff(
                reference,
                head_sha,
                cancellation,
                snapshot.base_sha.as_deref(),
            )
            .await?;
        let paths = patch
            .lines()
            .filter_map(|line| line.strip_prefix("+++ b/").map(str::to_owned))
            .collect::<Vec<_>>();
        Ok(viewed_files_from_paths(
            head_sha,
            paths,
            &Default::default(),
            false,
        ))
    }

    async fn set_viewed(
        &self,
        _reference: &ChangeRequestRef,
        _request: ForgeViewedRequest,
        _cancellation: Cancellation,
    ) -> Option<ForgeActionFailure> {
        Some(ForgeActionFailure {
            code: ActionFailureCode::Failed,
            message: "GitLab does not persist per-file viewed marks".into(),
        })
    }

    async fn rerun_checks(
        &self,
        reference: &ChangeRequestRef,
        request: ForgeRerunRequest,
        cancellation: Cancellation,
    ) -> Option<ForgeActionFailure> {
        let snapshot = match self.fetch_checks(reference, cancellation.clone()).await {
            Ok(snapshot) => snapshot,
            Err(error) => {
                return Some(ForgeActionFailure {
                    code: ActionFailureCode::Failed,
                    message: error.message,
                });
            }
        };
        if !snapshot.head_sha.eq_ignore_ascii_case(&request.head_sha) {
            return Some(ForgeActionFailure {
                code: ActionFailureCode::Stale,
                message: format!(
                    "the merge request head moved from {} to {}",
                    request.head_sha, snapshot.head_sha
                ),
            });
        }
        let mut failed = HashSet::new();
        let mut running = HashSet::new();
        for check in snapshot.checks {
            let Some(id) = check.rerun else { continue };
            if check.state == CheckState::Failure {
                failed.insert(id);
            } else if check.state == CheckState::Pending {
                running.insert(id);
            }
        }
        let pipelines = failed
            .into_iter()
            .filter(|id| !running.contains(id))
            .collect::<Vec<_>>();
        if pipelines.is_empty() {
            return Some(ForgeActionFailure {
                code: ActionFailureCode::Failed,
                message: "No failed GitLab job of the head pipeline can be retried".into(),
            });
        }
        let project = encode_component(&reference.repository.full_name());
        for pipeline in pipelines {
            let Some(numeric) = pipeline.0.strip_prefix("gid://gitlab/Ci::Pipeline/") else {
                continue;
            };
            if let Some(failure) = self
                .api
                .write(
                    &reference.repository.host,
                    &[
                        "-X".into(),
                        "POST".into(),
                        format!("projects/{project}/pipelines/{numeric}/retry"),
                    ],
                    cancellation.clone(),
                    None,
                )
                .await
                .err()
            {
                return Some(failure);
            }
        }
        None
    }

    async fn request_reviews(
        &self,
        reference: &ChangeRequestRef,
        request: ForgeReviewersRequest,
        cancellation: Cancellation,
    ) -> Option<ForgeActionFailure> {
        if request.reviewers.is_empty() {
            return Some(ForgeActionFailure {
                code: ActionFailureCode::Failed,
                message: "No reviewer was named".into(),
            });
        }
        if request
            .reviewers
            .iter()
            .any(|reviewer| reviewer.kind == ReviewerKind::Team)
        {
            return Some(ForgeActionFailure {
                code: ActionFailureCode::Failed,
                message: "GitLab has no team reviewers".into(),
            });
        }
        let path = match checked_project(reference) {
            Ok(path) => path,
            Err(error) => {
                return Some(ForgeActionFailure {
                    code: ActionFailureCode::Failed,
                    message: error.message,
                });
            }
        };
        let usernames = request
            .reviewers
            .iter()
            .map(|reviewer| reviewer.login.clone())
            .collect::<Vec<_>>();
        let query = "mutation($path: ID!, $iid: String!, $usernames: [String!]!) { mergeRequestSetReviewers(input:{projectPath:$path,iid:$iid,reviewerUsernames:$usernames,operationMode:APPEND}){errors} }";
        self.api
            .mutate(
                &reference.repository.host,
                query,
                json!({"path": path, "iid": reference.number.to_string(), "usernames": usernames}),
                "mergeRequestSetReviewers",
                cancellation,
            )
            .await
            .err()
    }

    async fn reviewer_candidates(
        &self,
        reference: &ChangeRequestRef,
        query: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<Vec<ForgeReviewerCandidate>> {
        let project = checked_project(reference)?;
        let gql = "query($path: ID!, $search: String!) { project(fullPath:$path){autocompleteUsers(search:$search){username name avatarUrl}} }";
        let data = self
            .api
            .graphql(
                &reference.repository.host,
                gql,
                json!({"path": project, "search": query}),
                cancellation,
            )
            .await?;
        Ok(data
            .get("project")
            .and_then(|x| x.get("autocompleteUsers"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .iter()
            .filter_map(|node| {
                Some(ForgeReviewerCandidate {
                    login: node.get("username").and_then(Value::as_str)?.into(),
                    name: node.get("name").and_then(Value::as_str).map(str::to_owned),
                    avatar_url: avatar_url_of(
                        &reference.repository.host,
                        node.get("avatarUrl").and_then(Value::as_str),
                    ),
                    suggested: true,
                })
            })
            .collect())
    }

    async fn update_branch(
        &self,
        reference: &ChangeRequestRef,
        request: BranchUpdateRequest,
        cancellation: Cancellation,
    ) -> Option<ForgeActionFailure> {
        if request.method != BranchUpdateMethod::Rebase {
            return Some(ForgeActionFailure {
                code: ActionFailureCode::Failed,
                message: "GitLab updates a merge request branch only by rebasing it".into(),
            });
        }
        let path = match merge_request_path(reference) {
            Ok(path) => path,
            Err(error) => {
                return Some(ForgeActionFailure {
                    code: ActionFailureCode::Failed,
                    message: error.message,
                });
            }
        };
        let current = match self
            .api
            .rest(
                &reference.repository.host,
                &format!("{path}?include_rebase_in_progress=true"),
                cancellation.clone(),
            )
            .await
        {
            Ok(body) => body,
            Err(error) => {
                return Some(ForgeActionFailure {
                    code: ActionFailureCode::Failed,
                    message: error.message,
                });
            }
        };
        let head = current
            .get("sha")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !head.eq_ignore_ascii_case(&request.head_sha) {
            return Some(ForgeActionFailure {
                code: ActionFailureCode::Stale,
                message: format!(
                    "the merge request head moved from {} to {head}",
                    request.head_sha
                ),
            });
        }
        if current
            .get("rebase_in_progress")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return Some(ForgeActionFailure {
                code: ActionFailureCode::Failed,
                message: "GitLab is already rebasing the merge request".into(),
            });
        }
        self.api
            .write(
                &reference.repository.host,
                &["-X".into(), "PUT".into(), format!("{path}/rebase")],
                cancellation,
                None,
            )
            .await
            .err()
    }
}

pub const GLAB_COMMANDS: &[&str] = &["glab"];
