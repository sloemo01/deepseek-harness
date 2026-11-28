//! GitHub implementation of the forge provider contract.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use dsh_experimental_forge::units::u075a::*;
use dsh_prelude::async_trait;
use dsh_prelude::serde_json::{self, Value};

use super::common::{
    GhError, GhOutput, GhRunner, GraphqlMutation, GraphqlReader, GraphqlWriter, NativeGhRunner,
    encoded_path, first_line, send_mutation,
};
use super::pull_request_node::pull_request_node;
use super::review::submit_github_review;
use super::review_writes::write_github_review;
use super::threads::{ReviewLimits, read_review_threads};
use super::urls::{checked_repository, is_commit, parse_pull_request_url, parse_remote_url};
use super::viewed::{read_viewed, write_viewed};
use super::viewer::{VIEWER_FILTERS, count_viewer_lists, read_viewer_list};

mod status;
mod support;

use status::{fetch_briefs_impl, fetch_impl};
use support::{
    list_commits, read_comparison, read_description, request_reviews_impl,
    reviewer_candidates_impl, update_branch_impl,
};

/// Bounds on what one read retains or counts, and on the pull requests one
/// status query reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GitHubLimits {
    pub max_output_bytes: usize,
    pub max_review_threads: u64,
    pub snapshot_batch_size: usize,
    pub brief_batch_size: usize,
    pub max_commits: u64,
    pub max_viewed_files: u64,
    pub max_viewer_items: u64,
}

impl Default for GitHubLimits {
    fn default() -> Self {
        Self {
            max_output_bytes: 8 * 1024 * 1024,
            max_review_threads: 1_000,
            snapshot_batch_size: 8,
            brief_batch_size: 25,
            max_commits: 250,
            max_viewed_files: 3_000,
            max_viewer_items: 50,
        }
    }
}

pub(crate) fn failure(code: ForgeFailureCode, message: impl Into<String>) -> ForgeFailure {
    ForgeFailure::new(code, message)
}

fn authentication(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("gh auth login")
        || lower.contains("authentication")
        || lower.contains("bad credentials")
        || lower.contains("http 401")
}

fn rate_limit(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower
        .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .collect::<Vec<_>>()
        .windows(2)
        .any(|pair| pair == ["rate", "limit"])
}

fn http_status(stderr: &str) -> Option<String> {
    let mut rest = stderr;
    while let Some(index) = rest.find("(HTTP ") {
        let tail = &rest[index + 6..];
        if tail.len() >= 4 && tail.as_bytes().get(3) == Some(&b')') {
            let code = &tail[..3];
            if code.bytes().all(|byte| byte.is_ascii_digit()) {
                return Some(code.to_owned());
            }
        }
        rest = &tail.get(1..).unwrap_or("");
    }
    None
}

pub(crate) fn parse_json(text: &str) -> Option<Value> {
    serde_json::from_str(text).ok()
}

pub(crate) fn host_message(stdout: &str) -> Option<String> {
    parse_json(stdout)
        .and_then(|body| {
            body.get("message")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .filter(|message| !message.trim().is_empty())
}

pub(crate) struct Refusal {
    pub message: String,
    pub status: Option<String>,
}

/// Why `gh` refused: GitHub's message, else its first diagnostic line, with
/// the HTTP status it names.
pub(crate) fn refusal(output: &GhOutput) -> Refusal {
    Refusal {
        message: host_message(&output.stdout)
            .or_else(|| first_line(&output.stderr))
            .unwrap_or_else(|| format!("gh exited with {}", output.exit_code)),
        status: http_status(&output.stderr),
    }
}

pub(crate) fn response_failure(output: &GhOutput, body: Option<&Value>) -> ForgeFailure {
    let detail = body
        .and_then(|body| body.get("message"))
        .and_then(Value::as_str)
        .and_then(first_line);
    let message = first_line(&output.stderr).or(detail).unwrap_or_else(|| {
        if output.exit_code == 0 {
            "unexpected GitHub response".to_owned()
        } else {
            format!("gh exited with {}", output.exit_code)
        }
    });
    let limited = body
        .and_then(|body| body.get("type"))
        .and_then(Value::as_str)
        == Some("RATE_LIMITED");
    failure(
        if authentication(&message) {
            ForgeFailureCode::Unauthenticated
        } else if limited || rate_limit(&message) {
            ForgeFailureCode::RateLimited
        } else {
            ForgeFailureCode::Unavailable
        },
        message,
    )
}

pub(crate) fn process_failure(error: GhError) -> ForgeFailure {
    match error {
        GhError::OutputLimit(message) => failure(ForgeFailureCode::TooLarge, message),
        GhError::Unavailable(message) | GhError::Timeout(message) => {
            failure(ForgeFailureCode::Unavailable, message)
        }
        GhError::Cancelled => failure(ForgeFailureCode::Unavailable, "operation cancelled"),
    }
}

/// Shared transport adapter used by the provider and by the function-shaped
/// TypeScript module ports.
#[derive(Clone)]
pub(crate) struct Transport {
    pub gh: Arc<dyn GhRunner>,
}

impl Transport {
    pub(crate) async fn read_text(
        &self,
        args: &[String],
        cancellation: Cancellation,
    ) -> ForgeRead<String> {
        let output = match self.gh.run(args, cancellation.clone(), None).await {
            Ok(output) => output,
            Err(error) => return Err(process_failure(error)),
        };
        if output.exit_code == 0 {
            return Ok(output.stdout);
        }
        let refused = refusal(&output);
        if authentication(&output.stderr) {
            return Err(failure(ForgeFailureCode::Unauthenticated, refused.message));
        }
        if refused.status.as_deref() == Some("406")
            || output.stderr.contains("too_large")
            || output.stdout.contains("too_large")
        {
            return Err(failure(ForgeFailureCode::TooLarge, refused.message));
        }
        if refused.status.as_deref() == Some("429") || rate_limit(&refused.message) {
            return Err(failure(ForgeFailureCode::RateLimited, refused.message));
        }
        let not_found = refused.status.as_deref() == Some("404")
            || output
                .stderr
                .to_ascii_lowercase()
                .contains("could not resolve to a pullrequest");
        Err(failure(
            if not_found {
                ForgeFailureCode::NotFound
            } else {
                ForgeFailureCode::Unavailable
            },
            refused.message,
        ))
    }

    pub(crate) async fn graphql_body(
        &self,
        args: &[String],
        cancellation: Cancellation,
    ) -> ForgeRead<Value> {
        let output = self.read_text(args, cancellation).await?;
        let Some(body) = parse_json(&output) else {
            return Err(failure(
                ForgeFailureCode::Unavailable,
                "unexpected GitHub response",
            ));
        };
        if !has_graphql_fields(&body) {
            return Err(failure(
                ForgeFailureCode::Unavailable,
                "unexpected GitHub response",
            ));
        }
        if let Some(errors) = body
            .get("errors")
            .and_then(Value::as_array)
            .filter(|errors| !errors.is_empty())
        {
            let pseudo = GhOutput {
                exit_code: 0,
                stdout: output,
                stderr: String::new(),
            };
            return Err(response_failure(&pseudo, errors.first()));
        }
        Ok(body)
    }
}

#[async_trait]
impl GraphqlReader for Transport {
    async fn read_graphql(&self, args: &[String], cancellation: Cancellation) -> ForgeRead<Value> {
        self.graphql_body(args, cancellation).await
    }
}

/// Mutation writer tied to the provider's `gh` runner.
#[derive(Clone)]
pub(crate) struct MutationTransport {
    pub gh: Arc<dyn GhRunner>,
}

#[async_trait]
impl GraphqlWriter for MutationTransport {
    async fn write_graphql(
        &self,
        host: &str,
        mutation: GraphqlMutation,
        cancellation: Cancellation,
    ) -> Option<ForgeActionFailure> {
        send_mutation(&self.gh, host, &mutation, cancellation)
            .await
            .as_action_failure()
    }
}

pub(crate) fn has_graphql_fields(body: &Value) -> bool {
    body.as_object()
        .is_some_and(|object| object.contains_key("data") || object.contains_key("errors"))
}

/// Reads GitHub and GitHub Enterprise pull requests through a `gh` runner.
pub struct GitHubProvider {
    gh: Arc<dyn GhRunner>,
    transport: Transport,
    mutations: MutationTransport,
    hosts: Vec<String>,
    served: HashSet<String>,
    limits: GitHubLimits,
    capabilities: ForgeProviderCapabilities,
}

impl GitHubProvider {
    /// Construct a provider around an injected runner, matching the TypeScript
    /// constructor's dependency-injection shape.
    pub fn new(gh: Arc<dyn GhRunner>, hosts: Vec<String>, limits: GitHubLimits) -> Self {
        let mut unique = Vec::new();
        for host in hosts {
            let host = host.to_ascii_lowercase();
            if !unique.contains(&host) {
                unique.push(host);
            }
        }
        let served = unique.iter().cloned().collect();
        let capabilities = ForgeProviderCapabilities {
            viewer: Some(ForgeViewerCapability {
                hosts: unique.clone(),
                filters: VIEWER_FILTERS.iter().copied().collect(),
                max_items: limits.max_viewer_items,
            }),
            descriptions: true,
            submit_reviews: true,
            review_threads: true,
            briefs: true,
            checks_on_demand: true,
            commits_and_compare: true,
            merge_base: true,
            viewed_files: true,
            rerun_checks: true,
            reviewer_requests: true,
            branch_updates: true,
            snapshot_batch_size: Some(limits.snapshot_batch_size),
            brief_batch_size: Some(limits.brief_batch_size),
        };
        Self {
            transport: Transport {
                gh: Arc::clone(&gh),
            },
            mutations: MutationTransport {
                gh: Arc::clone(&gh),
            },
            gh,
            hosts: unique,
            served,
            limits,
            capabilities,
        }
    }

    /// Construct a provider around the native process runner.
    pub fn native(
        config: super::common::GhConfig,
        hosts: Vec<String>,
        limits: GitHubLimits,
    ) -> Self {
        Self::new(Arc::new(NativeGhRunner::new(config)), hosts, limits)
    }

    fn host_failure(&self, host: &str) -> Option<ForgeFailure> {
        (!self.served.contains(&host.to_ascii_lowercase())).then(|| {
            failure(
                ForgeFailureCode::Unavailable,
                format!("forge-github: host {host:?} is not configured"),
            )
        })
    }

    fn invalid_commit(kind: &str, commit: &str) -> ForgeFailure {
        failure(
            ForgeFailureCode::Unavailable,
            format!("forge-github: invalid {kind} commit {commit:?}"),
        )
    }

    fn review_failure(message: impl Into<String>) -> ForgeReviewResult {
        ForgeReviewResult::Failed {
            code: WriteFailureCode::Failed,
            message: message.into(),
        }
    }

    fn write_failure(message: impl Into<String>) -> ForgeReviewWriteResult {
        ForgeReviewWriteResult::failed(WriteFailureCode::Failed, message)
    }

    fn action_failure(message: impl Into<String>) -> ForgeActionFailure {
        ForgeActionFailure {
            code: ActionFailureCode::Failed,
            message: message.into(),
        }
    }

    pub(crate) async fn act(
        &self,
        args: &[String],
        cancellation: Cancellation,
    ) -> Option<ForgeActionFailure> {
        let output = match self.gh.run(args, cancellation, None).await {
            Ok(output) => output,
            Err(error) => {
                return Some(ForgeActionFailure {
                    code: if matches!(error, GhError::Unavailable(_)) {
                        ActionFailureCode::Failed
                    } else {
                        ActionFailureCode::Unknown
                    },
                    message: error.to_string(),
                });
            }
        };
        if output.exit_code == 0 {
            return None;
        }
        let refused = refusal(&output);
        if refused.status.as_deref() == Some("409") {
            return Some(ForgeActionFailure {
                code: ActionFailureCode::Stale,
                message: refused.message,
            });
        }
        if authentication(&output.stderr) {
            return Some(ForgeActionFailure {
                code: ActionFailureCode::Unauthenticated,
                message: refused.message,
            });
        }
        Some(ForgeActionFailure {
            code: ActionFailureCode::Failed,
            message: refused.message,
        })
    }

    pub(crate) async fn status_output(
        &self,
        host: &str,
        variables: &[String],
        cancellation: Cancellation,
    ) -> Result<GhOutput, ForgeFailure> {
        cancellation.throw_if_cancelled()?;
        let mut args = vec![
            "api".to_owned(),
            "graphql".to_owned(),
            "--hostname".to_owned(),
            host.to_owned(),
        ];
        args.extend(variables.iter().cloned());
        self.gh
            .run(&args, cancellation, None)
            .await
            .map_err(process_failure)
    }

    pub(crate) fn transport(&self) -> &Transport {
        &self.transport
    }

    pub(crate) fn limits(&self) -> GitHubLimits {
        self.limits
    }
}

#[async_trait]
impl ForgeProvider for GitHubProvider {
    fn forge(&self) -> &str {
        "github"
    }

    fn hosts(&self) -> &[String] {
        &self.hosts
    }

    fn label(&self) -> &str {
        "GitHub"
    }

    fn change_request_noun(&self) -> ChangeRequestNoun {
        ChangeRequestNoun::PullRequest
    }

    fn capabilities(&self) -> &ForgeProviderCapabilities {
        &self.capabilities
    }

    async fn submit_review(
        &self,
        reference: &ChangeRequestRef,
        request: ForgeReviewRequest,
        cancellation: Cancellation,
    ) -> ForgeReviewResult {
        if let Some(failure) = self.host_failure(&reference.repository.host) {
            return Self::review_failure(failure.message);
        }
        match submit_github_review(self.gh.as_ref(), reference, &request, cancellation).await {
            Ok(result) => result,
            Err(error) => Self::review_failure(error.message),
        }
    }

    async fn read_review(
        &self,
        reference: &ChangeRequestRef,
        head_sha: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<ForgeReviewData> {
        if let Some(failure) = self.host_failure(&reference.repository.host) {
            return Err(failure);
        }
        if !is_commit(head_sha) {
            return Err(Self::invalid_commit("head", head_sha));
        }
        read_review_threads(
            &self.transport,
            reference,
            head_sha,
            ReviewLimits {
                max_review_threads: self.limits.max_review_threads,
                max_output_bytes: self.limits.max_output_bytes,
            },
            cancellation,
        )
        .await
    }

    async fn write_review(
        &self,
        reference: &ChangeRequestRef,
        write: ForgeReviewWrite,
        cancellation: Cancellation,
    ) -> ForgeReviewWriteResult {
        if let Some(failure) = self.host_failure(&reference.repository.host) {
            return Self::write_failure(failure.message);
        }
        if !is_commit(write.head_sha()) {
            return Self::write_failure(format!(
                "forge-github: invalid head commit {:?}",
                write.head_sha()
            ));
        }
        match write_github_review(&self.transport, &self.gh, reference, &write, cancellation).await
        {
            Ok(result) => result,
            Err(error) => Self::write_failure(error.message),
        }
    }

    async fn list_for_viewer(
        &self,
        query: &ForgeViewerQuery,
        cancellation: Cancellation,
    ) -> ForgeRead<ForgeViewerList> {
        if let Some(failure) = self.host_failure(&query.host) {
            return Err(failure);
        }
        if query.limit == 0 || query.limit > self.limits.max_viewer_items {
            return Err(failure(
                ForgeFailureCode::Unavailable,
                format!(
                    "forge-github: viewer list limit must be a positive integer no greater than {}",
                    self.limits.max_viewer_items
                ),
            ));
        }
        read_viewer_list(&self.transport, query, cancellation).await
    }

    async fn count_for_viewer(
        &self,
        host: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<HashMap<ForgeViewerFilter, u64>> {
        if let Some(failure) = self.host_failure(host) {
            return Err(failure);
        }
        count_viewer_lists(&self.transport, host, cancellation).await
    }

    async fn read_description(
        &self,
        reference: &ChangeRequestRef,
        cancellation: Cancellation,
    ) -> ForgeRead<ChangeRequestDescription> {
        if let Some(failure) = self.host_failure(&reference.repository.host) {
            return Err(failure);
        }
        read_description(&self.transport, reference, cancellation).await
    }

    fn repository_from_remote(&self, url: &str) -> Option<ForgeRepository> {
        let location = parse_remote_url(url)?;
        if !self.served.contains(&location.host) {
            return None;
        }
        Some(ForgeRepository::new(
            "github",
            location.host,
            location.owner,
            location.name,
        ))
    }

    fn change_request_from_url(&self, url: &str) -> Option<ChangeRequestRef> {
        let (location, number) = parse_pull_request_url(url)?;
        if !self.served.contains(&location.host) {
            return None;
        }
        Some(ChangeRequestRef {
            repository: ForgeRepository::new(
                "github",
                location.host,
                location.owner,
                location.name,
            ),
            number,
        })
    }

    fn change_request_url(&self, reference: &ChangeRequestRef) -> String {
        let repository = &reference.repository;
        format!(
            "https://{}/{}/{}/pull/{}",
            repository.host, repository.owner, repository.name, reference.number
        )
    }

    async fn fetch(
        &self,
        references: &[ChangeRequestRef],
        cancellation: Cancellation,
    ) -> HashMap<ChangeRequestKey, ForgeRead<ChangeRequestSnapshot>> {
        fetch_impl(self, references, cancellation).await
    }

    async fn fetch_briefs(
        &self,
        references: &[ChangeRequestRef],
        cancellation: Cancellation,
    ) -> HashMap<ChangeRequestKey, ForgeRead<ChangeRequestBrief>> {
        fetch_briefs_impl(self, references, cancellation).await
    }

    async fn fetch_checks(
        &self,
        reference: &ChangeRequestRef,
        cancellation: Cancellation,
    ) -> ForgeRead<ChangeRequestSnapshot> {
        if let Some(failure) = self.host_failure(&reference.repository.host) {
            return Err(failure);
        }
        let mut results = fetch_impl(self, std::slice::from_ref(reference), cancellation).await;
        results.remove(&reference.key()).unwrap_or_else(|| {
            Err(failure(
                ForgeFailureCode::Unavailable,
                "unexpected GitHub response",
            ))
        })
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
        support::find_by_head_impl(self, repository, branch, cancellation).await
    }

    async fn readiness(&self, host: &str, cancellation: Cancellation) -> ForgeReadiness {
        if let Some(failure) = self.host_failure(host) {
            return ForgeReadiness {
                state: ReadinessState::Unavailable,
                message: Some(failure.message),
                sign_in: None,
            };
        }
        let args = vec![
            "auth".to_owned(),
            "status".to_owned(),
            "--hostname".to_owned(),
            host.to_owned(),
        ];
        match self.gh.run(&args, cancellation, None).await {
            Ok(output) if output.exit_code == 0 => ForgeReadiness {
                state: ReadinessState::Ready,
                message: None,
                sign_in: None,
            },
            Ok(output) => ForgeReadiness {
                state: ReadinessState::Unauthenticated,
                message: first_line(&output.stderr)
                    .or_else(|| first_line(&output.stdout))
                    .or_else(|| Some(format!("gh is not signed in to {host}"))),
                sign_in: Some(SignInCommand {
                    command: format!("gh auth login --hostname {host}"),
                }),
            },
            Err(error @ GhError::Unavailable(_)) => ForgeReadiness {
                state: ReadinessState::Unavailable,
                message: Some(error.to_string()),
                sign_in: None,
            },
            Err(error) => ForgeReadiness {
                state: ReadinessState::Unavailable,
                message: Some(error.to_string()),
                sign_in: None,
            },
        }
    }

    async fn mark_ready(
        &self,
        reference: &ChangeRequestRef,
        cancellation: Cancellation,
    ) -> Option<ForgeActionFailure> {
        let repository = match checked_repository(reference) {
            Ok(repository) => repository,
            Err(error) => return Some(Self::action_failure(error.message)),
        };
        if let Some(failure) = self.host_failure(&repository.host) {
            return Some(Self::action_failure(failure.message));
        }
        self.act(
            &[
                "pr".into(),
                "ready".into(),
                reference.number.to_string(),
                "--repo".into(),
                format!(
                    "{}/{}/{}",
                    repository.host, repository.owner, repository.name
                ),
            ],
            cancellation,
        )
        .await
    }

    async fn merge(
        &self,
        reference: &ChangeRequestRef,
        request: MergeRequest,
        cancellation: Cancellation,
    ) -> Option<ForgeActionFailure> {
        let repository = match checked_repository(reference) {
            Ok(repository) => repository,
            Err(error) => return Some(Self::action_failure(error.message)),
        };
        if let Some(failure) = self.host_failure(&repository.host) {
            return Some(Self::action_failure(failure.message));
        }
        if !is_commit(&request.head_sha) {
            return Some(Self::action_failure(format!(
                "forge-github: invalid head commit {:?}",
                request.head_sha
            )));
        }
        self.act(
            &[
                "api".into(),
                "--hostname".into(),
                repository.host.clone(),
                "--method".into(),
                "PUT".into(),
                format!(
                    "repos/{}/{}/pulls/{}/merge",
                    repository.owner, repository.name, reference.number
                ),
                "-f".into(),
                format!("merge_method={}", request.method.as_str()),
                "-f".into(),
                format!("sha={}", request.head_sha),
            ],
            cancellation,
        )
        .await
    }

    async fn diff(
        &self,
        reference: &ChangeRequestRef,
        head_sha: &str,
        cancellation: Cancellation,
        base: Option<&str>,
    ) -> ForgeRead<String> {
        let repository = checked_repository(reference)?;
        if let Some(failure) = self.host_failure(&repository.host) {
            return Err(failure);
        }
        if !is_commit(head_sha) {
            return Err(Self::invalid_commit("head", head_sha));
        }
        if let Some(base) = base {
            if !is_commit(base) {
                return Err(Self::invalid_commit("base", base));
            }
        }
        support::diff_impl(self, reference, head_sha, cancellation, base).await
    }

    async fn file_text(
        &self,
        reference: &ChangeRequestRef,
        commit: &str,
        path: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<String> {
        let repository = checked_repository(reference)?;
        if let Some(failure) = self.host_failure(&repository.host) {
            return Err(failure);
        }
        if !is_commit(commit) {
            return Err(Self::invalid_commit("", commit));
        }
        self.transport
            .read_text(
                &[
                    "api".into(),
                    "--hostname".into(),
                    repository.host,
                    "-H".into(),
                    "Accept: application/vnd.github.raw+json".into(),
                    format!(
                        "repos/{}/{}/contents/{}?ref={commit}",
                        repository.owner,
                        repository.name,
                        encoded_path(path)
                    ),
                ],
                cancellation,
            )
            .await
    }

    fn file_url(&self, reference: &ChangeRequestRef, commit: &str, path: &str) -> String {
        let repository = &reference.repository;
        format!(
            "https://{}/{}/{}/blob/{commit}/{}",
            repository.host,
            repository.owner,
            repository.name,
            encoded_path(path)
        )
    }

    async fn commits(
        &self,
        reference: &ChangeRequestRef,
        cancellation: Cancellation,
    ) -> ForgeRead<ForgeCommitList> {
        let repository = checked_repository(reference)?;
        if let Some(failure) = self.host_failure(&repository.host) {
            return Err(failure);
        }
        list_commits(
            &self.transport,
            reference,
            self.limits.max_commits,
            cancellation,
        )
        .await
    }

    async fn compare(
        &self,
        reference: &ChangeRequestRef,
        base: &str,
        head: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<String> {
        let repository = checked_repository(reference)?;
        if let Some(failure) = self.host_failure(&repository.host) {
            return Err(failure);
        }
        read_comparison(&self.transport, &repository, base, head, cancellation).await
    }

    async fn merge_base(
        &self,
        reference: &ChangeRequestRef,
        base: &str,
        head: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<String> {
        let repository = checked_repository(reference)?;
        if let Some(failure) = self.host_failure(&repository.host) {
            return Err(failure);
        }
        for commit in [base, head] {
            if !is_commit(commit) {
                return Err(Self::invalid_commit("", commit));
            }
        }
        let output = self
            .transport
            .read_text(
                &[
                    "api".into(),
                    "--hostname".into(),
                    repository.host.clone(),
                    "--jq".into(),
                    ".merge_base_commit.sha".into(),
                    format!(
                        "repos/{}/{}/compare/{base}...{head}?page=2&per_page=1",
                        repository.owner, repository.name
                    ),
                ],
                cancellation,
            )
            .await?;
        let commit = output.trim();
        if is_commit(commit) {
            Ok(commit.to_ascii_lowercase())
        } else {
            Err(failure(
                ForgeFailureCode::Unavailable,
                "unexpected GitHub response to the merge base read",
            ))
        }
    }

    async fn viewed_files(
        &self,
        reference: &ChangeRequestRef,
        head_sha: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<ForgeViewedFiles> {
        checked_repository(reference)?;
        if let Some(failure) = self.host_failure(&reference.repository.host) {
            return Err(failure);
        }
        read_viewed(
            &self.transport,
            reference,
            head_sha,
            self.limits.max_viewed_files,
            cancellation,
        )
        .await
    }

    async fn set_viewed(
        &self,
        reference: &ChangeRequestRef,
        request: ForgeViewedRequest,
        cancellation: Cancellation,
    ) -> Option<ForgeActionFailure> {
        if let Err(failure) = checked_repository(reference) {
            return Some(Self::action_failure(failure.message));
        }
        if let Some(failure) = self.host_failure(&reference.repository.host) {
            return Some(Self::action_failure(failure.message));
        }
        match write_viewed(
            &self.transport,
            &self.mutations,
            reference,
            &request,
            cancellation,
        )
        .await
        {
            Ok(result) => result,
            Err(error) => Some(Self::action_failure(error.message)),
        }
    }

    async fn rerun_checks(
        &self,
        reference: &ChangeRequestRef,
        request: ForgeRerunRequest,
        cancellation: Cancellation,
    ) -> Option<ForgeActionFailure> {
        let repository = match checked_repository(reference) {
            Ok(repository) => repository,
            Err(error) => return Some(Self::action_failure(error.message)),
        };
        if let Some(failure) = self.host_failure(&repository.host) {
            return Some(Self::action_failure(failure.message));
        }
        if !is_commit(&request.head_sha) {
            return Some(Self::action_failure(format!(
                "forge-github: invalid head commit {:?}",
                request.head_sha
            )));
        }
        support::rerun_checks_impl(self, reference, &repository, request, cancellation).await
    }

    async fn request_reviews(
        &self,
        reference: &ChangeRequestRef,
        request: ForgeReviewersRequest,
        cancellation: Cancellation,
    ) -> Option<ForgeActionFailure> {
        if let Err(failure) = checked_repository(reference) {
            return Some(Self::action_failure(failure.message));
        }
        if let Some(failure) = self.host_failure(&reference.repository.host) {
            return Some(Self::action_failure(failure.message));
        }
        request_reviews_impl(
            &self.transport,
            &self.mutations,
            reference,
            request,
            cancellation,
        )
        .await
    }

    async fn reviewer_candidates(
        &self,
        reference: &ChangeRequestRef,
        query: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<Vec<ForgeReviewerCandidate>> {
        if let Some(failure) = self.host_failure(&reference.repository.host) {
            return Err(failure);
        }
        reviewer_candidates_impl(&self.transport, reference, query, cancellation).await
    }

    async fn update_branch(
        &self,
        reference: &ChangeRequestRef,
        request: BranchUpdateRequest,
        cancellation: Cancellation,
    ) -> Option<ForgeActionFailure> {
        if let Err(failure) = checked_repository(reference) {
            return Some(Self::action_failure(failure.message));
        }
        if let Some(failure) = self.host_failure(&reference.repository.host) {
            return Some(Self::action_failure(failure.message));
        }
        update_branch_impl(
            &self.transport,
            &self.mutations,
            reference,
            request,
            cancellation,
        )
        .await
    }
}
