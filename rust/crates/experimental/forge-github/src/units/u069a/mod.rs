//! Native GitHub forge provider backed by the host `gh` CLI.
//!
//! The provider preserves the TypeScript package's security boundary: `gh` is
//! invoked non-interactively with a scrubbed environment, credentials come only
//! from GitHub CLI's own store, and mutation requests are never blindly retried.

use std::collections::{HashMap, HashSet};
use std::process::Stdio;
use std::time::Duration;

use dsh_experimental_forge::units::u075a::*;
use dsh_prelude::serde::Deserialize;
use dsh_prelude::serde_json::{self, Value, json};
use dsh_prelude::{async_trait, tokio};
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

/// Complete output of one `gh` invocation that ran to an exit code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhOutput {
    pub exit_code: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Resolved executable and limits for `gh`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GhConfig {
    pub gh_command: String,
    pub timeout_ms: u64,
    pub max_output_bytes: usize,
}

impl Default for GhConfig {
    fn default() -> Self {
        Self {
            gh_command: "gh".into(),
            timeout_ms: 30_000,
            max_output_bytes: 8_388_608,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GhError {
    Unavailable(String),
    Timeout(String),
    OutputLimit(String),
    Cancelled,
}

impl std::fmt::Display for GhError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unavailable(message) | Self::Timeout(message) | Self::OutputLimit(message) => {
                f.write_str(message)
            }
            Self::Cancelled => f.write_str("operation cancelled"),
        }
    }
}
impl std::error::Error for GhError {}

fn scrubbed_env(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    !(upper.contains("KEY")
        || upper.contains("PASSWORD")
        || upper.contains("SECRET")
        || upper.contains("TOKEN"))
}

/// Run `gh` with literal arguments in the non-interactive environment used by
/// the TypeScript provider. Output is decoded losslessly and bounded before use.
pub async fn run_gh(
    config: &GhConfig,
    args: &[String],
    cancellation: Cancellation,
    input: Option<&str>,
) -> Result<GhOutput, GhError> {
    cancellation
        .throw_if_cancelled()
        .map_err(|_| GhError::Cancelled)?;
    let command_name = format!("gh {}", args.first().map(String::as_str).unwrap_or(""));
    let mut command = Command::new(&config.gh_command);
    command
        .args(args)
        .env_clear()
        .envs(std::env::vars().filter(|(name, _)| scrubbed_env(name)))
        .env("GH_PROMPT_DISABLED", "1")
        .env("GH_NO_UPDATE_NOTIFIER", "1")
        .env("GH_PAGER", "")
        .env("NO_COLOR", "1")
        .env("CLICOLOR", "0")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if input.is_some() {
        command.stdin(Stdio::piped());
    } else {
        command.stdin(Stdio::null());
    }
    let mut child = command
        .spawn()
        .map_err(|error| GhError::Unavailable(format!("gh could not start: {error}")))?;
    if let Some(input) = input {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input.as_bytes()).await;
        }
    }
    let wait = child.wait_with_output();
    let output = match tokio::time::timeout(Duration::from_millis(config.timeout_ms), wait).await {
        Ok(Ok(output)) => output,
        Ok(Err(error)) => {
            return Err(GhError::Unavailable(format!(
                "gh could not finish: {error}"
            )));
        }
        Err(_) => {
            return Err(GhError::Timeout(format!(
                "{command_name} timed out after {}ms",
                config.timeout_ms
            )));
        }
    };
    if cancellation.is_cancelled() {
        return Err(GhError::Cancelled);
    }
    if output.stdout.len() > config.max_output_bytes
        || output.stderr.len() > config.max_output_bytes
    {
        return Err(GhError::OutputLimit(format!(
            "{command_name} output exceeds maxOutputBytes"
        )));
    }
    Ok(GhOutput {
        exit_code: output.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&output.stdout)
            .trim_end_matches(['\r', '\n'])
            .to_owned(),
        stderr: String::from_utf8_lossy(&output.stderr)
            .trim_end_matches(['\r', '\n'])
            .to_owned(),
    })
}

/// Host, owner, and repository name addressed by a URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitHubLocation {
    pub host: String,
    pub owner: String,
    pub name: String,
}

pub fn is_segment(value: &str) -> bool {
    !value.is_empty()
        && value != "."
        && value != ".."
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
}

pub fn is_commit(value: &str) -> bool {
    matches!(value.len(), 40 | 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub fn checked_repository(reference: &ChangeRequestRef) -> Result<ForgeRepository, ForgeFailure> {
    let repository = &reference.repository;
    if !is_segment(&repository.owner) || !is_segment(&repository.name) {
        return Err(ForgeFailure::new(
            ForgeFailureCode::Unavailable,
            format!(
                "forge-github: invalid repository {:?}",
                repository.full_name()
            ),
        ));
    }
    if reference.number == 0 {
        return Err(ForgeFailure::new(
            ForgeFailureCode::Unavailable,
            format!(
                "forge-github: invalid pull request number {}",
                reference.number
            ),
        ));
    }
    Ok(repository.clone())
}

/// Parse a Git remote URL. Accepts HTTP(S), SSH, Git protocol, and scp-like
/// syntax. HTTP(S) ports belong to the host identity; SSH/Git transport ports do not.
pub fn parse_remote_url(url: &str) -> Option<GitHubLocation> {
    let trimmed = url.trim();
    let (host, path) = if let Some(rest) = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
    {
        let rest = rest.rsplit('@').next()?;
        let (host, path) = rest.split_once('/')?;
        if host.is_empty() {
            return None;
        }
        (host.to_ascii_lowercase(), path)
    } else if let Some((scheme, rest)) = trimmed.split_once("://") {
        if !scheme.eq_ignore_ascii_case("ssh") && !scheme.eq_ignore_ascii_case("git") {
            return None;
        }
        let rest = rest.rsplit('@').next()?;
        let (hostport, path) = rest.split_once('/')?;
        let host = hostport.split(':').next()?;
        if host.is_empty() {
            return None;
        }
        (host.to_ascii_lowercase(), path)
    } else {
        let rest = trimmed.rsplit('@').next().unwrap_or(trimmed);
        let (host, path) = rest.split_once(':')?;
        if host.is_empty() || path.starts_with("//") {
            return None;
        }
        (host.to_ascii_lowercase(), path)
    };
    let clean = path
        .trim_end_matches('/')
        .strip_suffix(".git")
        .map(str::to_owned)
        .or_else(|| {
            let without = path.trim_end_matches('/');
            without.strip_suffix(".GIT").map(str::to_owned)
        })
        .unwrap_or_else(|| path.trim_end_matches('/').to_owned());
    let parts: Vec<&str> = clean.split('/').collect();
    if parts.len() != 2 || !is_segment(parts[0]) || !is_segment(parts[1]) {
        return None;
    }
    Some(GitHubLocation {
        host,
        owner: parts[0].to_owned(),
        name: parts[1].to_owned(),
    })
}

/// Parse a pull request web URL such as `https://github.com/o/r/pull/12/files`.
pub fn parse_pull_request_url(url: &str) -> Option<(GitHubLocation, u64)> {
    let trimmed = url.trim();
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))?;
    let parts: Vec<&str> = rest.split('/').collect();
    if parts.len() < 5 || parts[3] != "pull" {
        return None;
    }
    let digits = parts[4].split(['?', '#']).next()?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    let number = digits.parse::<u64>().ok()?.max(1);
    if !is_segment(parts[1]) || !is_segment(parts[2]) {
        return None;
    }
    Some((
        GitHubLocation {
            host: parts[0].to_ascii_lowercase(),
            owner: parts[1].into(),
            name: parts[2].into(),
        },
        number,
    ))
}

fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

fn json_text(value: &Value, path: &[&str]) -> Option<String> {
    let mut current = value;
    for key in path {
        current = current.get(*key)?;
    }
    current.as_str().map(str::to_owned)
}

fn json_number(value: &Value, path: &[&str]) -> Option<u64> {
    let mut current = value;
    for key in path {
        current = current.get(*key)?;
    }
    current.as_u64()
}

fn bool_text(value: Option<&Value>) -> bool {
    value.and_then(Value::as_bool).unwrap_or(false)
}

fn failure_from_output(output: &GhOutput) -> ForgeFailure {
    let message = serde_json::from_str::<Value>(&output.stdout)
        .ok()
        .and_then(|body| {
            body.get("message")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .or_else(|| first_line(&output.stderr))
        .unwrap_or_else(|| format!("gh exited with {}", output.exit_code));
    let lower = message.to_ascii_lowercase();
    let code = if lower.contains("authentication")
        || lower.contains("unauthorized")
        || lower.contains("bad credentials")
    {
        ForgeFailureCode::Unauthenticated
    } else if lower.contains("rate limit")
        || lower.contains("rate_limited")
        || output.stderr.contains(" 429")
    {
        ForgeFailureCode::RateLimited
    } else if output.exit_code == 404
        || lower.contains("could not resolve to a pullrequest")
        || lower.contains("not found")
    {
        ForgeFailureCode::NotFound
    } else if lower.contains("too large") || lower.contains("406") {
        ForgeFailureCode::TooLarge
    } else {
        ForgeFailureCode::Unavailable
    };
    ForgeFailure::new(code, message)
}

fn process_failure(error: GhError) -> ForgeFailure {
    match error {
        GhError::OutputLimit(message) => ForgeFailure::new(ForgeFailureCode::TooLarge, message),
        GhError::Unavailable(message) | GhError::Timeout(message) => {
            ForgeFailure::new(ForgeFailureCode::Unavailable, message)
        }
        GhError::Cancelled => {
            ForgeFailure::new(ForgeFailureCode::Unavailable, "operation cancelled")
        }
    }
}

fn action_failure(output: &GhOutput) -> Option<ForgeActionFailure> {
    if output.exit_code == 0 {
        return None;
    }
    let read = failure_from_output(output);
    let code = if output.stderr.contains(" 409") {
        ActionFailureCode::Stale
    } else if read.code == ForgeFailureCode::Unauthenticated {
        ActionFailureCode::Unauthenticated
    } else {
        ActionFailureCode::Failed
    };
    Some(ForgeActionFailure {
        code,
        message: read.message,
    })
}

fn write_failure(code: WriteFailureCode, message: impl Into<String>) -> ForgeReviewWriteResult {
    ForgeReviewWriteResult::failed(code, message)
}

/// Bounds matching `GitHubLimits` in the TypeScript package.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitHubLimits {
    pub max_output_bytes: usize,
    pub max_review_threads: usize,
    pub snapshot_batch_size: usize,
    pub brief_batch_size: usize,
    pub max_commits: usize,
    pub max_viewed_files: usize,
    pub max_viewer_items: usize,
}

impl Default for GitHubLimits {
    fn default() -> Self {
        Self {
            max_output_bytes: 8_388_608,
            max_review_threads: 1_000,
            snapshot_batch_size: 8,
            brief_batch_size: 25,
            max_commits: 250,
            max_viewed_files: 3_000,
            max_viewer_items: 50,
        }
    }
}

/// Reads GitHub and GitHub Enterprise pull requests through `gh`.
pub struct GitHubProvider {
    config: GhConfig,
    hosts: Vec<String>,
    served: HashSet<String>,
    limits: GitHubLimits,
    capabilities: ForgeProviderCapabilities,
}

impl GitHubProvider {
    pub fn new(config: GhConfig, hosts: Vec<String>, limits: GitHubLimits) -> Result<Self, String> {
        if config.gh_command.trim().is_empty() {
            return Err("forge-github: ghCommand must not be empty".into());
        }
        if hosts.is_empty() {
            return Err("forge-github: hosts must list at least one host".into());
        }
        let mut unique = Vec::new();
        for host in hosts {
            let host = host.to_ascii_lowercase();
            if !valid_host(&host) {
                return Err(format!("forge-github: invalid host {host:?}"));
            }
            if !unique.contains(&host) {
                unique.push(host);
            }
        }
        if limits.max_viewer_items == 0 || limits.max_viewer_items > 100 {
            return Err(
                "forge-github: maxViewerItems must be positive and no greater than 100".into(),
            );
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
        Ok(Self {
            config,
            hosts: unique,
            served,
            limits,
            capabilities,
        })
    }

    fn args(&self, parts: &[&str]) -> Vec<String> {
        parts.iter().map(|part| (*part).to_owned()).collect()
    }

    async fn gh(
        &self,
        args: &[String],
        cancellation: Cancellation,
        input: Option<&str>,
    ) -> Result<GhOutput, ForgeFailure> {
        run_gh(&self.config, args, cancellation, input)
            .await
            .map_err(process_failure)
    }

    async fn api(
        &self,
        host: &str,
        method: &str,
        path: &str,
        fields: &[String],
        cancellation: Cancellation,
    ) -> Result<Value, ForgeFailure> {
        let mut args = vec!["api".into(), "--hostname".into(), host.into()];
        if method != "GET" {
            args.extend(["--method".into(), method.into()]);
        }
        args.push(path.into());
        args.extend(fields.iter().cloned());
        let output = self.gh(&args, cancellation, None).await?;
        if output.exit_code != 0 {
            return Err(failure_from_output(&output));
        }
        serde_json::from_str(&output.stdout).map_err(|_| {
            ForgeFailure::new(ForgeFailureCode::Unavailable, "unexpected GitHub response")
        })
    }

    async fn graphql(
        &self,
        host: &str,
        query: &str,
        fields: &[String],
        cancellation: Cancellation,
    ) -> Result<Value, ForgeFailure> {
        let mut args = vec![
            "api".into(),
            "graphql".into(),
            "--hostname".into(),
            host.into(),
            "-f".into(),
            format!("query={query}"),
        ];
        args.extend(fields.iter().cloned());
        let output = self.gh(&args, cancellation, None).await?;
        if output.exit_code != 0 {
            return Err(failure_from_output(&output));
        }
        let body: Value = serde_json::from_str(&output.stdout).map_err(|_| {
            ForgeFailure::new(ForgeFailureCode::Unavailable, "unexpected GitHub response")
        })?;
        if let Some(errors) = body
            .get("errors")
            .and_then(Value::as_array)
            .filter(|errors| !errors.is_empty())
        {
            let message = errors[0]
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("GitHub GraphQL request failed");
            let rate = errors[0].get("type").and_then(Value::as_str) == Some("RATE_LIMITED");
            return Err(ForgeFailure::new(
                if rate {
                    ForgeFailureCode::RateLimited
                } else {
                    ForgeFailureCode::Unavailable
                },
                message,
            ));
        }
        Ok(body)
    }

    fn host_failure(&self, host: &str) -> Option<ForgeFailure> {
        (!self.served.contains(&host.to_ascii_lowercase())).then(|| {
            ForgeFailure::new(
                ForgeFailureCode::Unavailable,
                format!("forge-github: host {host:?} is not configured"),
            )
        })
    }

    fn repo_api_path(repository: &ForgeRepository) -> String {
        format!(
            "repos/{}/{}",
            encode_segment(&repository.owner),
            encode_segment(&repository.name)
        )
    }

    fn unsupported_host_result<T>(&self, host: &str) -> Option<ForgeRead<T>> {
        self.host_failure(host).map(Err)
    }
}

fn valid_host(host: &str) -> bool {
    let (name, port) = host
        .rsplit_once(':')
        .map_or((host, None), |(name, port)| (name, Some(port)));
    if let Some(port) = port {
        if port.is_empty() || !port.bytes().all(|byte| byte.is_ascii_digit()) {
            return false;
        }
    }
    !name.is_empty()
        && name.split('.').all(|part| {
            !part.is_empty()
                && !part.starts_with('-')
                && !part.ends_with('-')
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
        })
}

fn encode_segment(segment: &str) -> String {
    let mut encoded = String::new();
    for byte in segment.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

fn rollup(value: Option<&str>) -> ChecksRollup {
    match value.unwrap_or("").to_ascii_uppercase().as_str() {
        "PENDING" | "QUEUED" | "IN_PROGRESS" | "WAITING" | "REQUESTED" => ChecksRollup::Pending,
        "SUCCESS" => ChecksRollup::Success,
        "FAILURE" | "ERROR" | "TIMED_OUT" | "ACTION_REQUIRED" => ChecksRollup::Failure,
        "NEUTRAL" | "SKIPPED" | "CANCELLED" | "STALE" => ChecksRollup::Success,
        _ => ChecksRollup::None,
    }
}

fn review_decision(value: Option<&str>) -> ReviewDecision {
    match value.unwrap_or("") {
        "APPROVED" => ReviewDecision::Approved,
        "CHANGES_REQUESTED" => ReviewDecision::ChangesRequested,
        "REVIEW_REQUIRED" => ReviewDecision::ReviewRequired,
        _ => ReviewDecision::None,
    }
}

fn mergeability(value: Option<&str>) -> Mergeability {
    match value.unwrap_or("") {
        "MERGEABLE" => Mergeability::Mergeable,
        "CONFLICTING" => Mergeability::Conflicting,
        _ => Mergeability::Unknown,
    }
}

fn state(value: Option<&str>, merged: bool) -> ChangeRequestState {
    if merged || value == Some("MERGED") {
        ChangeRequestState::Merged
    } else if value == Some("CLOSED") {
        ChangeRequestState::Closed
    } else {
        ChangeRequestState::Open
    }
}

fn check_state(status: &str, conclusion: Option<&str>) -> CheckState {
    if status != "COMPLETED" {
        return CheckState::Pending;
    }
    match conclusion.unwrap_or("") {
        "SUCCESS" => CheckState::Success,
        "FAILURE" | "TIMED_OUT" | "ACTION_REQUIRED" | "STARTUP_FAILURE" => CheckState::Failure,
        "NEUTRAL" | "STALE" => CheckState::Neutral,
        "SKIPPED" => CheckState::Skipped,
        "CANCELLED" => CheckState::Cancelled,
        _ => CheckState::Failure,
    }
}

fn parse_check(node: &Value) -> ChangeRequestCheck {
    let typ = node.get("__typename").and_then(Value::as_str).unwrap_or("");
    let check = node.get("checkRun").unwrap_or(node);
    let status = check
        .get("status")
        .and_then(Value::as_str)
        .unwrap_or("COMPLETED");
    let conclusion = check
        .get("conclusion")
        .and_then(Value::as_str)
        .or_else(|| node.get("conclusion").and_then(Value::as_str));
    let state = if typ == "StatusContext" {
        match node.get("state").and_then(Value::as_str).unwrap_or("") {
            "PENDING" | "EXPECTED" => CheckState::Pending,
            "SUCCESS" => CheckState::Success,
            "FAILURE" | "ERROR" => CheckState::Failure,
            _ => CheckState::Neutral,
        }
    } else {
        check_state(status, conclusion)
    };
    ChangeRequestCheck {
        name: check
            .get("name")
            .and_then(Value::as_str)
            .or_else(|| node.get("context").and_then(Value::as_str))
            .unwrap_or("check")
            .to_owned(),
        state,
        url: check
            .get("detailsUrl")
            .and_then(Value::as_str)
            .or_else(|| node.get("targetUrl").and_then(Value::as_str))
            .map(str::to_owned),
        workflow: check
            .get("workflowName")
            .and_then(Value::as_str)
            .map(str::to_owned),
        started_at: check
            .get("startedAt")
            .and_then(Value::as_str)
            .map(str::to_owned),
        completed_at: check
            .get("completedAt")
            .and_then(Value::as_str)
            .map(str::to_owned),
        rerun: if typ == "CheckRun" {
            check
                .get("id")
                .and_then(Value::as_str)
                .map(ForgeCheckId::from)
        } else {
            None
        },
    }
}

fn checks_rollup(checks: &[ChangeRequestCheck]) -> ChecksRollup {
    if checks.is_empty() {
        ChecksRollup::None
    } else if checks
        .iter()
        .any(|check| check.state == CheckState::Pending)
    {
        ChecksRollup::Pending
    } else if checks
        .iter()
        .any(|check| check.state == CheckState::Failure || check.state == CheckState::Cancelled)
    {
        ChecksRollup::Failure
    } else {
        ChecksRollup::Success
    }
}

fn parse_author(value: Option<&Value>) -> Option<ForgeCommentAuthor> {
    let login = value?.get("login").and_then(Value::as_str)?;
    Some(ForgeCommentAuthor {
        login: login.into(),
        avatar_url: value?
            .get("avatarUrl")
            .and_then(Value::as_str)
            .map(str::to_owned),
        bot: value?.get("__typename").and_then(Value::as_str) == Some("Bot"),
    })
}

fn actor_login(value: Option<&Value>) -> Option<String> {
    value?
        .get("login")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn parse_issue(node: &Value, repository: &ForgeRepository) -> Option<ChangeRequestIssue> {
    Some(ChangeRequestIssue {
        repository: repository.clone(),
        number: node.get("number").and_then(Value::as_u64)?,
        title: node
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("")
            .into(),
        state: if node.get("state").and_then(Value::as_str) == Some("CLOSED") {
            IssueState::Closed
        } else {
            IssueState::Open
        },
        url: node.get("url").and_then(Value::as_str).unwrap_or("").into(),
    })
}

fn parse_snapshot(node: &Value, reference: &ChangeRequestRef) -> Option<ChangeRequestSnapshot> {
    let commits = node.get("commits")?.get("nodes")?.as_array()?;
    let head = commits
        .last()?
        .get("commit")?
        .get("oid")?
        .as_str()?
        .to_owned();
    let mut checks = Vec::new();
    if let Some(nodes) = commits
        .last()?
        .get("commit")?
        .get("statusCheckRollup")?
        .get("nodes")
        .and_then(Value::as_array)
    {
        checks.extend(nodes.iter().map(parse_check));
    }
    if let Some(nodes) = commits
        .last()?
        .get("commit")?
        .get("statusCheckRollup")?
        .get("contexts")?
        .get("nodes")
        .and_then(Value::as_array)
    {
        checks.extend(nodes.iter().map(parse_check));
    }
    let mut reviewers = Vec::new();
    if let Some(nodes) = node
        .get("reviewRequests")?
        .get("nodes")
        .and_then(Value::as_array)
    {
        for request in nodes {
            let reviewer = request.get("requestedReviewer")?;
            let (kind, login) =
                if reviewer.get("__typename").and_then(Value::as_str) == Some("Team") {
                    (
                        ReviewerKind::Team,
                        reviewer
                            .get("slug")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_owned(),
                    )
                } else {
                    (
                        if reviewer.get("__typename").and_then(Value::as_str) == Some("Bot") {
                            ReviewerKind::Bot
                        } else {
                            ReviewerKind::User
                        },
                        actor_login(Some(reviewer))?,
                    )
                };
            reviewers.push(ChangeRequestReviewer {
                kind,
                login,
                avatar_url: reviewer
                    .get("avatarUrl")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                requested: true,
                code_owner: bool_text(request.get("asCodeOwner")),
                verdict: None,
                reviewed_sha: None,
            });
        }
    }
    if let Some(nodes) = node.get("reviews")?.get("nodes").and_then(Value::as_array) {
        for review in nodes.iter().rev() {
            let Some(login) = actor_login(review.get("author")) else {
                continue;
            };
            if reviewers
                .iter()
                .any(|reviewer| reviewer.login.eq_ignore_ascii_case(&login))
            {
                continue;
            }
            let verdict = match review.get("state").and_then(Value::as_str) {
                Some("APPROVED") => Some(ReviewVerdict::Approved),
                Some("CHANGES_REQUESTED") => Some(ReviewVerdict::ChangesRequested),
                Some("DISMISSED") => Some(ReviewVerdict::Dismissed),
                Some("COMMENTED") => Some(ReviewVerdict::Commented),
                _ => None,
            };
            reviewers.push(ChangeRequestReviewer {
                kind: if review
                    .get("author")?
                    .get("__typename")
                    .and_then(Value::as_str)
                    == Some("Bot")
                {
                    ReviewerKind::Bot
                } else {
                    ReviewerKind::User
                },
                login,
                avatar_url: review
                    .get("author")?
                    .get("avatarUrl")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                requested: false,
                code_owner: false,
                verdict,
                reviewed_sha: review
                    .get("commit")?
                    .get("oid")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            });
        }
    }
    let closing: Vec<_> = node
        .get("closingIssuesReferences")
        .and_then(|x| x.get("nodes"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|issue| parse_issue(issue, &reference.repository))
        .collect();
    let merge_methods = [
        bool_text(node.get("repository")?.get("mergeCommitAllowed")).then_some(MergeMethod::Merge),
        bool_text(node.get("repository")?.get("squashMergeAllowed")).then_some(MergeMethod::Squash),
        bool_text(node.get("repository")?.get("rebaseMergeAllowed")).then_some(MergeMethod::Rebase),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    Some(ChangeRequestSnapshot {
        reference: reference.clone(),
        url: node.get("url")?.as_str()?.into(),
        title: node.get("title")?.as_str()?.into(),
        state: state(
            node.get("state").and_then(Value::as_str),
            bool_text(node.get("merged")),
        ),
        draft: bool_text(node.get("isDraft")),
        author: actor_login(node.get("author")),
        head_branch: node
            .get("headRefName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .into(),
        head_sha: head,
        base_branch: node
            .get("baseRefName")
            .and_then(Value::as_str)
            .unwrap_or("")
            .into(),
        base_sha: node
            .get("baseRefOid")
            .and_then(Value::as_str)
            .map(str::to_owned),
        additions: json_number(node, &["additions"]).unwrap_or(0),
        deletions: json_number(node, &["deletions"]).unwrap_or(0),
        mergeability: mergeability(node.get("mergeable").and_then(Value::as_str)),
        merge_ready: bool_text(node.get("mergeStateStatus"))
            .then_some(())
            .is_some()
            && node.get("mergeStateStatus").and_then(Value::as_str) == Some("CLEAN"),
        merge_methods,
        branch_updates: Vec::new(),
        review_decision: review_decision(node.get("reviewDecision").and_then(Value::as_str)),
        reviewers,
        reviewers_truncated: false,
        can_request_reviews: bool_text(node.get("viewerCanUpdate")),
        checks_rollup: checks_rollup(&checks),
        checks,
        checks_truncated: false,
        can_rerun_checks: bool_text(node.get("viewerCanUpdate")),
        unresolved_threads: json_number(node, &["unresolvedThreads", "totalCount"]).unwrap_or(0),
        threads_truncated: false,
        closing_issues_truncated: false,
        closing_issues: closing,
        updated_at: node
            .get("updatedAt")
            .and_then(Value::as_str)
            .unwrap_or("")
            .into(),
        closed_at: node
            .get("closedAt")
            .and_then(Value::as_str)
            .map(str::to_owned),
    })
}

const SNAPSHOT_QUERY: &str = r#"query($owner:String!,$name:String!,$number:Int!){
 repository(owner:$owner,name:$name){ mergeCommitAllowed squashMergeAllowed rebaseMergeAllowed
  pullRequest(number:$number){ id url title state merged isDraft author{login avatarUrl __typename} headRefName baseRefName baseRefOid additions deletions mergeable mergeStateStatus reviewDecision viewerCanUpdate updatedAt closedAt
   closingIssuesReferences(first:20){nodes{number title state url}}
   reviewRequests(first:50){nodes{asCodeOwner requestedReviewer{__typename ...on User{login avatarUrl} ...on Bot{login avatarUrl} ...on Team{slug avatarUrl}}}}
   reviews(last:100){nodes{state author{login avatarUrl __typename} commit{oid}}}
   unresolvedThreads:reviewThreads(first:1){totalCount}
   commits(last:1){nodes{commit{oid statusCheckRollup:statusCheckRollup{contexts(first:100){nodes{__typename ...on CheckRun{name status conclusion detailsUrl startedAt completedAt workflowName id} ...on StatusContext{context state targetUrl}}}}}}}
  }
 }}"#;

const REVIEW_THREADS_QUERY: &str = r#"query($owner:String!,$name:String!,$number:Int!){
 repository(owner:$owner,name:$name){pullRequest(number:$number){headRefOid viewerCanUpdate
  reviewThreads(first:100){totalCount nodes{id isResolved isOutdated path line startLine originalLine originalStartLine diffSide subjectType diffHunk comments(first:100){nodes{id databaseId body createdAt url author{login avatarUrl __typename} viewerCanUpdate viewerCanDelete pullRequestReview{id state}}}}
  pendingReview:reviews(last:1,states:[PENDING]){nodes{id comments{totalCount}}}
 }}}"#;

fn parse_thread(node: &Value, head_sha: &str, viewer_can_write: bool) -> ForgeReviewThread {
    let side = if node.get("diffSide").and_then(Value::as_str) == Some("LEFT") {
        DiffSide::L
    } else {
        DiffSide::R
    };
    let subject = if node.get("subjectType").and_then(Value::as_str) == Some("FILE") {
        ThreadSubject::File
    } else {
        ThreadSubject::Line
    };
    let anchor = |prefix: &str| -> Option<ForgeAnchor> {
        let end = node
            .get(if prefix == "original" {
                "originalLine"
            } else {
                "line"
            })
            .and_then(Value::as_u64)?;
        let start = node
            .get(if prefix == "original" {
                "originalStartLine"
            } else {
                "startLine"
            })
            .and_then(Value::as_u64)
            .unwrap_or(end);
        Some(ForgeAnchor {
            commit: head_sha.into(),
            start_line: start,
            end_line: end,
        })
    };
    let comments = node
        .get("comments")
        .and_then(|x| x.get("nodes"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|comment| {
            let review_state = comment
                .get("pullRequestReview")?
                .get("state")
                .and_then(Value::as_str);
            Some(ForgeReviewComment {
                id: ForgeCommentId::from(comment.get("id").and_then(Value::as_str)?.to_owned()),
                author: parse_author(comment.get("author")),
                body: comment
                    .get("body")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .into(),
                created_at: comment
                    .get("createdAt")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .into(),
                pending: review_state == Some("PENDING"),
                url: comment
                    .get("url")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
                viewer_can_edit: bool_text(comment.get("viewerCanUpdate")),
                viewer_can_delete: bool_text(comment.get("viewerCanDelete")),
            })
        })
        .collect();
    ForgeReviewThread {
        id: ForgeThreadId::from(
            node.get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
        ),
        path: node
            .get("path")
            .and_then(Value::as_str)
            .unwrap_or("")
            .into(),
        side,
        subject,
        current: if bool_text(node.get("isOutdated")) {
            None
        } else {
            anchor("current")
        },
        original: anchor("original"),
        diff_hunk: node
            .get("diffHunk")
            .and_then(Value::as_str)
            .map(str::to_owned),
        resolved: bool_text(node.get("isResolved")),
        viewer_can_reply: viewer_can_write,
        viewer_can_resolve: viewer_can_write,
        comments,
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

    async fn list_for_viewer(
        &self,
        query: &ForgeViewerQuery,
        cancellation: Cancellation,
    ) -> ForgeRead<ForgeViewerList> {
        if let Some(result) = self.unsupported_host_result(&query.host) {
            return result;
        }
        let search = match query.filter {
            ForgeViewerFilter::ReviewRequested => "is:pr is:open review-requested:@me",
            ForgeViewerFilter::Authored => "is:pr is:open author:@me",
            ForgeViewerFilter::Involved => {
                "is:pr is:open involves:@me -author:@me -review-requested:@me"
            }
        };
        let repo = query
            .repository
            .as_ref()
            .map(|repo| format!(" repo:{}/{}", repo.owner, repo.name))
            .unwrap_or_default();
        let gql = r#"query($q:String!,$limit:Int!){search(query:$q,type:ISSUE,first:$limit){issueCount nodes{__typename ...on PullRequest{number url title isDraft author{login avatarUrl __typename} headRefOid reviewDecision updatedAt repository{name owner{login} nameWithOwner} closingIssuesReferences(first:10){nodes{number title state url}} statusCheckRollup:commits(last:1){nodes{commit{oid statusCheckRollup{state}}}}} viewerReview:latestReviews(first:1,author:@me){nodes{state commit{oid}}} reviewRequests(first:10){nodes{requestedReviewer{__typename ...on Team{slug organization{login}}}}} } } viewer{login}}"#;
        let body = self
            .graphql(
                &query.host,
                gql,
                &[
                    "-f".into(),
                    format!("q={search}{repo}"),
                    "-F".into(),
                    format!("limit={}", query.limit),
                ],
                cancellation,
            )
            .await?;
        let viewer = json_text(&body, &["data", "viewer", "login"]).unwrap_or_default();
        let search_value = body
            .get("data")
            .and_then(|x| x.get("search"))
            .cloned()
            .unwrap_or(Value::Null);
        let total = json_number(&search_value, &["issueCount"]).unwrap_or(0);
        let mut items = Vec::new();
        for node in search_value
            .get("nodes")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
        {
            if node.get("__typename").and_then(Value::as_str) != Some("PullRequest") {
                continue;
            }
            let repo_node = node.get("repository").cloned().unwrap_or(Value::Null);
            let owner = repo_node
                .get("owner")
                .and_then(|x| x.get("login"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let name = repo_node
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let repository = ForgeRepository::new("github", query.host.clone(), owner, name);
            let reference = ChangeRequestRef {
                repository: repository.clone(),
                number: node.get("number").and_then(Value::as_u64).unwrap_or(0),
            };
            let latest = node
                .get("viewerReview")
                .and_then(|x| x.get("nodes"))
                .and_then(Value::as_array)
                .and_then(|x| x.first());
            let verdict = latest
                .and_then(|x| x.get("state"))
                .and_then(Value::as_str)
                .and_then(|state| match state {
                    "APPROVED" => Some(ReviewVerdict::Approved),
                    "CHANGES_REQUESTED" => Some(ReviewVerdict::ChangesRequested),
                    "DISMISSED" => Some(ReviewVerdict::Dismissed),
                    "COMMENTED" => Some(ReviewVerdict::Commented),
                    _ => None,
                });
            items.push(ChangeRequestSummary {
                reference,
                url: node
                    .get("url")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .into(),
                title: node
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .into(),
                draft: bool_text(node.get("isDraft")),
                author: parse_author(node.get("author")),
                head_sha: node
                    .get("headRefOid")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .into(),
                checks_rollup: rollup(
                    node.get("statusCheckRollup")
                        .and_then(|x| x.get("nodes"))
                        .and_then(Value::as_array)
                        .and_then(|x| x.first())
                        .and_then(|x| x.get("commit"))
                        .and_then(|x| x.get("statusCheckRollup"))
                        .and_then(|x| x.get("state"))
                        .and_then(Value::as_str),
                ),
                review_decision: review_decision(
                    node.get("reviewDecision").and_then(Value::as_str),
                ),
                viewer_review: verdict.map(|verdict| ChangeRequestViewerReview {
                    verdict,
                    reviewed_sha: latest
                        .and_then(|x| x.get("commit"))
                        .and_then(|x| x.get("oid"))
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                }),
                viewer_request: None,
                closing_issues: node
                    .get("closingIssuesReferences")
                    .and_then(|x| x.get("nodes"))
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|issue| parse_issue(issue, &repository))
                    .collect(),
                closing_issues_truncated: false,
                updated_at: node
                    .get("updatedAt")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .into(),
            });
        }
        Ok(ForgeViewerList {
            viewer,
            items,
            total,
        })
    }

    async fn count_for_viewer(
        &self,
        host: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<HashMap<ForgeViewerFilter, u64>> {
        if let Some(result) = self.unsupported_host_result(host) {
            return result;
        }
        let gql = r#"query{reviewRequested:search(query:"is:pr is:open review-requested:@me",type:ISSUE,first:1){issueCount} authored:search(query:"is:pr is:open author:@me",type:ISSUE,first:1){issueCount} involved:search(query:"is:pr is:open involves:@me -author:@me -review-requested:@me",type:ISSUE,first:1){issueCount}}"#;
        let body = self.graphql(host, gql, &[], cancellation).await?;
        let mut counts = HashMap::new();
        for (alias, filter) in [
            ("reviewRequested", ForgeViewerFilter::ReviewRequested),
            ("authored", ForgeViewerFilter::Authored),
            ("involved", ForgeViewerFilter::Involved),
        ] {
            counts.insert(
                filter,
                json_number(&body, &["data", alias, "issueCount"]).unwrap_or(0),
            );
        }
        Ok(counts)
    }

    async fn read_description(
        &self,
        reference: &ChangeRequestRef,
        cancellation: Cancellation,
    ) -> ForgeRead<ChangeRequestDescription> {
        let repository = checked_repository(reference)?;
        if let Some(result) =
            self.unsupported_host_result::<ChangeRequestDescription>(&repository.host)
        {
            return result;
        }
        let gql = r#"query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){pullRequest(number:$number){body createdAt labels(first:100){totalCount nodes{name color}} }}}"#;
        let body = self
            .graphql(
                &repository.host,
                gql,
                &[
                    "-f".into(),
                    format!("owner={}", repository.owner),
                    "-f".into(),
                    format!("name={}", repository.name),
                    "-F".into(),
                    format!("number={}", reference.number),
                ],
                cancellation,
            )
            .await?;
        let pr = body
            .get("data")
            .and_then(|x| x.get("repository"))
            .and_then(|x| x.get("pullRequest"))
            .cloned()
            .unwrap_or(Value::Null);
        if pr.is_null() {
            return Err(ForgeFailure::new(
                ForgeFailureCode::NotFound,
                "pull request not found",
            ));
        }
        let labels_node = pr.get("labels").cloned().unwrap_or(Value::Null);
        let labels = labels_node
            .get("nodes")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|label| ChangeRequestLabel {
                name: label
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .into(),
                color: label
                    .get("color")
                    .and_then(Value::as_str)
                    .map(str::to_owned),
            })
            .collect::<Vec<_>>();
        let total = labels_node
            .get("totalCount")
            .and_then(Value::as_u64)
            .unwrap_or(labels.len() as u64);
        Ok(ChangeRequestDescription {
            body: pr
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .into(),
            labels_truncated: total as usize > labels.len(),
            labels,
            images: Default::default(),
            images_expire_at: None,
            created_at: pr
                .get("createdAt")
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
        let repository = match checked_repository(reference) {
            Ok(repository) => repository,
            Err(error) => {
                return ForgeReviewResult::Failed {
                    code: WriteFailureCode::Failed,
                    message: error.message,
                };
            }
        };
        let (event, body, comments) = match &request {
            ForgeReviewRequest::Comment { comment, .. } => {
                ("COMMENT", comment.body.clone(), vec![comment.clone()])
            }
            ForgeReviewRequest::Review {
                event,
                body,
                comments,
                ..
            } => (
                match event {
                    ForgeReviewEvent::Approve => "APPROVE",
                    ForgeReviewEvent::RequestChanges => "REQUEST_CHANGES",
                    ForgeReviewEvent::Comment => "COMMENT",
                },
                body.clone(),
                comments.clone(),
            ),
        };
        let mut args = vec![
            "pr".into(),
            "review".into(),
            reference.number.to_string(),
            "--repo".into(),
            format!(
                "{}/{}/{}",
                repository.host, repository.owner, repository.name
            ),
        ];
        match event {
            "APPROVE" => args.push("--approve".into()),
            "REQUEST_CHANGES" => args.push("--request-changes".into()),
            _ => args.push("--comment".into()),
        }
        args.extend(["--body".into(), body]);
        match self.gh(&args, cancellation, None).await {
            Ok(output) if output.exit_code == 0 => ForgeReviewResult::Ok {
                url: self.change_request_url(reference),
            },
            Ok(output) => ForgeReviewResult::Failed {
                code: WriteFailureCode::Failed,
                message: failure_from_output(&output).message,
            },
            Err(error) => ForgeReviewResult::Failed {
                code: WriteFailureCode::Unknown,
                message: error.message,
            },
        }
    }

    async fn read_review(
        &self,
        reference: &ChangeRequestRef,
        head_sha: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<ForgeReviewData> {
        let repository = checked_repository(reference)?;
        if let Some(result) = self.unsupported_host_result::<ForgeReviewData>(&repository.host) {
            return result;
        }
        if !is_commit(head_sha) {
            return Err(ForgeFailure::new(
                ForgeFailureCode::Unavailable,
                format!("forge-github: invalid head commit {head_sha:?}"),
            ));
        }
        let body = self
            .graphql(
                &repository.host,
                REVIEW_THREADS_QUERY,
                &[
                    "-f".into(),
                    format!("owner={}", repository.owner),
                    "-f".into(),
                    format!("name={}", repository.name),
                    "-F".into(),
                    format!("number={}", reference.number),
                ],
                cancellation,
            )
            .await?;
        let pr = body
            .get("data")
            .and_then(|x| x.get("repository"))
            .and_then(|x| x.get("pullRequest"))
            .cloned()
            .unwrap_or(Value::Null);
        let actual = pr
            .get("headRefOid")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !actual.eq_ignore_ascii_case(head_sha) {
            return Err(ForgeFailure::stale(format!(
                "the pull request head moved from {head_sha} to {actual}"
            )));
        }
        let threads_node = pr.get("reviewThreads").cloned().unwrap_or(Value::Null);
        let can_write = bool_text(pr.get("viewerCanUpdate"));
        let threads = threads_node
            .get("nodes")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|node| parse_thread(node, actual, can_write))
            .collect::<Vec<_>>();
        let pending = pr
            .get("pendingReview")
            .and_then(|x| x.get("nodes"))
            .and_then(Value::as_array)
            .and_then(|x| x.first())
            .and_then(|review| {
                Some(ForgePendingReview {
                    id: ForgeReviewId::from(review.get("id").and_then(Value::as_str)?.to_owned()),
                    comments: review
                        .get("comments")
                        .and_then(|x| x.get("totalCount"))
                        .and_then(Value::as_u64)
                        .unwrap_or(0),
                })
            });
        Ok(ForgeReviewData {
            head_sha: actual.into(),
            viewer: None,
            truncated: threads_node
                .get("totalCount")
                .and_then(Value::as_u64)
                .unwrap_or(threads.len() as u64) as usize
                > threads.len(),
            threads,
            pending_review: pending,
            viewer_can_review: can_write,
            review_events: if can_write {
                vec![
                    ForgeReviewEvent::Comment,
                    ForgeReviewEvent::Approve,
                    ForgeReviewEvent::RequestChanges,
                ]
            } else {
                Vec::new()
            },
        })
    }

    async fn write_review(
        &self,
        reference: &ChangeRequestRef,
        write: ForgeReviewWrite,
        cancellation: Cancellation,
    ) -> ForgeReviewWriteResult {
        if !is_commit(write.head_sha()) {
            return write_failure(
                WriteFailureCode::Failed,
                format!("forge-github: invalid head commit {:?}", write.head_sha()),
            );
        }
        // Resolve/unresolve use GraphQL mutations by stable thread node id. Replies
        // and pending-review composition are delegated to gh's review commands
        // only where GitHub exposes an equivalent non-ambiguous operation.
        let repository = match checked_repository(reference) {
            Ok(repository) => repository,
            Err(error) => return write_failure(WriteFailureCode::Failed, error.message),
        };
        let head_query = r#"query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){pullRequest(number:$number){headRefOid}}}"#;
        let head = match self
            .graphql(
                &repository.host,
                head_query,
                &[
                    "-f".into(),
                    format!("owner={}", repository.owner),
                    "-f".into(),
                    format!("name={}", repository.name),
                    "-F".into(),
                    format!("number={}", reference.number),
                ],
                cancellation.clone(),
            )
            .await
        {
            Ok(body) => json_text(&body, &["data", "repository", "pullRequest", "headRefOid"])
                .unwrap_or_default(),
            Err(error) => return write_failure(WriteFailureCode::Failed, error.message),
        };
        if !head.eq_ignore_ascii_case(write.head_sha()) {
            return write_failure(
                WriteFailureCode::Stale,
                format!(
                    "the pull request head moved from {} to {head}",
                    write.head_sha()
                ),
            );
        }
        let mutation = match &write {
            ForgeReviewWrite::Resolve {
                thread, resolved, ..
            } => Some((
                if *resolved {
                    "mutation($id:ID!){resolveReviewThread(input:{threadId:$id}){thread{id}}}"
                } else {
                    "mutation($id:ID!){unresolveReviewThread(input:{threadId:$id}){thread{id}}}"
                },
                vec!["-f".into(), format!("id={}", thread.0)],
            )),
            ForgeReviewWrite::EditComment { comment, body, .. } => Some((
                "mutation($id:ID!,$body:String!){updatePullRequestReviewComment(input:{pullRequestReviewCommentId:$id,body:$body}){pullRequestReviewComment{id}}}",
                vec![
                    "-f".into(),
                    format!("id={}", comment.0),
                    "-f".into(),
                    format!("body={body}"),
                ],
            )),
            ForgeReviewWrite::DeleteComment { comment, .. } => Some((
                "mutation($id:ID!){deletePullRequestReviewComment(input:{id:$id}){pullRequestReview{id}}}",
                vec!["-f".into(), format!("id={}", comment.0)],
            )),
            ForgeReviewWrite::Reply { thread, body, .. } => Some((
                "mutation($thread:ID!,$body:String!){addPullRequestReviewThreadReply(input:{pullRequestReviewThreadId:$thread,body:$body}){comment{id}}}",
                vec![
                    "-f".into(),
                    format!("thread={}", thread.0),
                    "-f".into(),
                    format!("body={body}"),
                ],
            )),
            ForgeReviewWrite::DiscardPending { review, .. } => Some((
                "mutation($id:ID!){deletePullRequestReview(input:{pullRequestReviewId:$id}){pullRequestReview{id}}}",
                vec!["-f".into(), format!("id={}", review.0)],
            )),
            _ => None,
        };
        let Some((mutation, fields)) = mutation else {
            return write_failure(
                WriteFailureCode::Unsupported,
                "GitHub pending review composition requires the full pending-review mutation flow",
            );
        };
        match self
            .graphql(&repository.host, mutation, &fields, cancellation)
            .await
        {
            Ok(_) => ForgeReviewWriteResult::Ok,
            Err(error) => write_failure(
                if error.code == ForgeFailureCode::Stale {
                    WriteFailureCode::Stale
                } else {
                    WriteFailureCode::Failed
                },
                error.message,
            ),
        }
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
        format!(
            "https://{}/{}/{}/pull/{}",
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
                let repository = checked_repository(reference)?;
                if let Some(failure) = self.host_failure(&repository.host) {
                    return Err(failure);
                }
                let body = self
                    .graphql(
                        &repository.host,
                        SNAPSHOT_QUERY,
                        &[
                            "-f".into(),
                            format!("owner={}", repository.owner),
                            "-f".into(),
                            format!("name={}", repository.name),
                            "-F".into(),
                            format!("number={}", reference.number),
                        ],
                        cancellation.clone(),
                    )
                    .await?;
                let mut repository_node = body
                    .get("data")
                    .and_then(|x| x.get("repository"))
                    .cloned()
                    .unwrap_or(Value::Null);
                if let Some(pr) = repository_node.get("pullRequest").cloned() {
                    let mut pr = pr;
                    if let Some(object) = pr.as_object_mut() {
                        object.insert(
                            "repository".into(),
                            repository_node
                                .as_object_mut()
                                .map(|x| {
                                    x.clone()
                                        .into_iter()
                                        .filter(|(key, _)| key != "pullRequest")
                                        .collect::<Value>()
                                })
                                .unwrap_or(Value::Null),
                        );
                    }
                    return parse_snapshot(&pr, reference).ok_or_else(|| {
                        ForgeFailure::new(
                            ForgeFailureCode::Unavailable,
                            "unexpected GitHub response",
                        )
                    });
                }
                repository_node = Value::Null;
                Err(ForgeFailure::new(
                    ForgeFailureCode::NotFound,
                    "pull request not found",
                ))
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
        self.fetch(std::slice::from_ref(reference), cancellation)
            .await
            .remove(&reference.key())
            .unwrap_or_else(|| {
                Err(ForgeFailure::new(
                    ForgeFailureCode::Unavailable,
                    "provider returned no result",
                ))
            })
    }

    async fn find_by_head(
        &self,
        repository: &ForgeRepository,
        branch: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<Vec<ChangeRequestRef>> {
        if let Some(result) =
            self.unsupported_host_result::<Vec<ChangeRequestRef>>(&repository.host)
        {
            return result;
        }
        let query = format!(
            "repo:{}/{} is:pr is:open head:{branch} -is:draft",
            repository.owner, repository.name
        );
        let args = self.args(&[
            "search", "prs", &query, "--json", "number", "--limit", "100",
        ]);
        let output = self.gh(&args, cancellation, None).await?;
        if output.exit_code != 0 {
            return Err(failure_from_output(&output));
        }
        let body: Value = serde_json::from_str(&output.stdout).map_err(|_| {
            ForgeFailure::new(ForgeFailureCode::Unavailable, "unexpected GitHub response")
        })?;
        Ok(body
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .filter_map(|node| node.get("number").and_then(Value::as_u64))
            .map(|number| ChangeRequestRef {
                repository: repository.clone(),
                number,
            })
            .collect())
    }

    async fn readiness(&self, host: &str, cancellation: Cancellation) -> ForgeReadiness {
        if self.host_failure(host).is_some() {
            return ForgeReadiness {
                state: ReadinessState::Unavailable,
                message: Some(format!("forge-github: host {host:?} is not configured")),
                sign_in: None,
            };
        }
        let args = self.args(&["auth", "status", "--hostname", host]);
        match run_gh(&self.config, &args, cancellation, None).await {
            Ok(output) if output.exit_code == 0 => ForgeReadiness {
                state: ReadinessState::Ready,
                message: None,
                sign_in: None,
            },
            Ok(output) => {
                let message = first_line(&output.stderr)
                    .unwrap_or_else(|| format!("gh auth status exited with {}", output.exit_code));
                let unauthenticated = message.to_ascii_lowercase().contains("not logged")
                    || message.to_ascii_lowercase().contains("authentication");
                ForgeReadiness {
                    state: if unauthenticated {
                        ReadinessState::Unauthenticated
                    } else {
                        ReadinessState::Unavailable
                    },
                    message: Some(message),
                    sign_in: unauthenticated.then(|| SignInCommand {
                        command: format!("gh auth login --hostname {host}"),
                    }),
                }
            }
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
            Err(error) => {
                return Some(ForgeActionFailure {
                    code: ActionFailureCode::Failed,
                    message: error.message,
                });
            }
        };
        let args = self.args(&[
            "pr",
            "ready",
            &reference.number.to_string(),
            "--repo",
            &format!(
                "{}/{}/{}",
                repository.host, repository.owner, repository.name
            ),
        ]);
        self.gh(&args, cancellation, None)
            .await
            .ok()
            .and_then(|output| action_failure(&output))
    }

    async fn merge(
        &self,
        reference: &ChangeRequestRef,
        request: MergeRequest,
        cancellation: Cancellation,
    ) -> Option<ForgeActionFailure> {
        let repository = match checked_repository(reference) {
            Ok(repository) => repository,
            Err(error) => {
                return Some(ForgeActionFailure {
                    code: ActionFailureCode::Failed,
                    message: error.message,
                });
            }
        };
        let method = request.method.as_str();
        let path = format!(
            "{}/pulls/{}/merge",
            Self::repo_api_path(&repository),
            reference.number
        );
        let fields = vec![
            "-f".into(),
            format!("merge_method={method}"),
            "-f".into(),
            format!("sha={}", request.head_sha),
        ];
        let mut args = vec![
            "api".into(),
            "--hostname".into(),
            repository.host.clone(),
            "--method".into(),
            "PUT".into(),
            path,
        ];
        args.extend(fields);
        match self.gh(&args, cancellation, None).await {
            Ok(output) => action_failure(&output),
            Err(error) => Some(ForgeActionFailure {
                code: ActionFailureCode::Failed,
                message: error.message,
            }),
        }
    }

    async fn diff(
        &self,
        reference: &ChangeRequestRef,
        head_sha: &str,
        cancellation: Cancellation,
        base: Option<&str>,
    ) -> ForgeRead<String> {
        let repository = checked_repository(reference)?;
        if !is_commit(head_sha) {
            return Err(ForgeFailure::new(
                ForgeFailureCode::Unavailable,
                format!("forge-github: invalid head commit {head_sha:?}"),
            ));
        }
        // Confirm the head first; then use a fixed base comparison when available.
        let snapshot = self.fetch_checks(reference, cancellation.clone()).await?;
        if !snapshot.head_sha.eq_ignore_ascii_case(head_sha) {
            return Err(ForgeFailure::stale(format!(
                "the pull request head moved from {head_sha} to {}",
                snapshot.head_sha
            )));
        }
        let base = base.unwrap_or(
            snapshot
                .base_sha
                .as_deref()
                .unwrap_or(&snapshot.base_branch),
        );
        self.compare(reference, base, head_sha, cancellation).await
    }

    async fn file_text(
        &self,
        reference: &ChangeRequestRef,
        commit: &str,
        path: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<String> {
        let repository = checked_repository(reference)?;
        if !is_commit(commit) {
            return Err(ForgeFailure::new(
                ForgeFailureCode::Unavailable,
                format!("forge-github: invalid commit {commit:?}"),
            ));
        }
        let api_path = format!(
            "{}/contents/{}?ref={commit}",
            Self::repo_api_path(&repository),
            path.split('/')
                .map(encode_segment)
                .collect::<Vec<_>>()
                .join("/")
        );
        let args = vec![
            "api".into(),
            "--hostname".into(),
            repository.host.clone(),
            "-H".into(),
            "Accept: application/vnd.github.raw".into(),
            api_path,
        ];
        let output = self.gh(&args, cancellation, None).await?;
        if output.exit_code != 0 {
            return Err(failure_from_output(&output));
        }
        Ok(output.stdout)
    }

    fn file_url(&self, reference: &ChangeRequestRef, commit: &str, path: &str) -> String {
        format!(
            "https://{}/{}/{}/blob/{}/{}",
            reference.repository.host,
            reference.repository.owner,
            reference.repository.name,
            commit,
            path.split('/')
                .map(encode_segment)
                .collect::<Vec<_>>()
                .join("/")
        )
    }

    async fn commits(
        &self,
        reference: &ChangeRequestRef,
        cancellation: Cancellation,
    ) -> ForgeRead<ForgeCommitList> {
        let repository = checked_repository(reference)?;
        let gql = r#"query($owner:String!,$name:String!,$number:Int!,$limit:Int!){repository(owner:$owner,name:$name){pullRequest(number:$number){headRefOid commits(first:$limit){totalCount nodes{commit{oid parents(first:1){nodes{oid}} messageHeadline author{name user{login}} authoredDate}}}}}}"#;
        let body = self
            .graphql(
                &repository.host,
                gql,
                &[
                    "-f".into(),
                    format!("owner={}", repository.owner),
                    "-f".into(),
                    format!("name={}", repository.name),
                    "-F".into(),
                    format!("number={}", reference.number),
                    "-F".into(),
                    format!("limit={}", self.limits.max_commits),
                ],
                cancellation,
            )
            .await?;
        let pr = body
            .get("data")
            .and_then(|x| x.get("repository"))
            .and_then(|x| x.get("pullRequest"))
            .cloned()
            .unwrap_or(Value::Null);
        let commits_node = pr.get("commits").cloned().unwrap_or(Value::Null);
        let mut commits = commits_node
            .get("nodes")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .iter()
            .filter_map(|node| {
                let commit = node.get("commit")?;
                Some(ForgeCommit {
                    sha: commit.get("oid").and_then(Value::as_str)?.into(),
                    parent: commit
                        .get("parents")
                        .and_then(|x| x.get("nodes"))
                        .and_then(Value::as_array)
                        .and_then(|x| x.first())
                        .and_then(|x| x.get("oid"))
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    title: commit
                        .get("messageHeadline")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .into(),
                    author: commit
                        .get("author")
                        .and_then(|x| x.get("user"))
                        .and_then(|x| x.get("login"))
                        .and_then(Value::as_str)
                        .or_else(|| {
                            commit
                                .get("author")
                                .and_then(|x| x.get("name"))
                                .and_then(Value::as_str)
                        })
                        .map(str::to_owned),
                    authored_at: commit
                        .get("authoredDate")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .into(),
                })
            })
            .collect::<Vec<_>>();
        commits.reverse();
        Ok(ForgeCommitList {
            head_sha: pr
                .get("headRefOid")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .into(),
            truncated: commits_node
                .get("totalCount")
                .and_then(Value::as_u64)
                .unwrap_or(commits.len() as u64) as usize
                > commits.len(),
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
        let repository = checked_repository(reference)?;
        let path = format!(
            "{}/compare/{base}...{head}",
            Self::repo_api_path(&repository)
        );
        let args = vec![
            "api".into(),
            "--hostname".into(),
            repository.host.clone(),
            "-H".into(),
            "Accept: application/vnd.github.diff".into(),
            path,
        ];
        let output = self.gh(&args, cancellation, None).await?;
        if output.exit_code != 0 {
            return Err(failure_from_output(&output));
        }
        Ok(output.stdout)
    }

    async fn merge_base(
        &self,
        reference: &ChangeRequestRef,
        base: &str,
        head: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<String> {
        let repository = checked_repository(reference)?;
        let body = self
            .api(
                &repository.host,
                "GET",
                &format!(
                    "{}/compare/{base}...{head}",
                    Self::repo_api_path(&repository)
                ),
                &[],
                cancellation,
            )
            .await?;
        body.get("merge_base_commit")
            .and_then(|x| x.get("sha"))
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| {
                ForgeFailure::new(
                    ForgeFailureCode::Unavailable,
                    "unexpected GitHub compare response",
                )
            })
    }

    async fn viewed_files(
        &self,
        reference: &ChangeRequestRef,
        head_sha: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<ForgeViewedFiles> {
        // GitHub stores viewed marks in pull request review file state, which is
        // exposed through GraphQL. Preserve staleness by confirming the head first.
        let review = self
            .read_review(reference, head_sha, cancellation.clone())
            .await?;
        if review.head_sha != head_sha {
            return Err(ForgeFailure::stale(format!(
                "the pull request head moved from {head_sha} to {}",
                review.head_sha
            )));
        }
        let repository = checked_repository(reference)?;
        let gql = r#"query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){pullRequest(number:$number){files(first:100){nodes{path viewerViewedState}}}}}"#;
        let body = self
            .graphql(
                &repository.host,
                gql,
                &[
                    "-f".into(),
                    format!("owner={}", repository.owner),
                    "-f".into(),
                    format!("name={}", repository.name),
                    "-F".into(),
                    format!("number={}", reference.number),
                ],
                cancellation,
            )
            .await?;
        let nodes = body
            .get("data")
            .and_then(|x| x.get("repository"))
            .and_then(|x| x.get("pullRequest"))
            .and_then(|x| x.get("files"))
            .and_then(|x| x.get("nodes"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut files = std::collections::BTreeMap::new();
        for node in nodes {
            let Some(path) = node.get("path").and_then(Value::as_str) else {
                continue;
            };
            let state = match node.get("viewerViewedState").and_then(Value::as_str) {
                Some("VIEWED") => ForgeViewedState::Viewed,
                Some("DISMISSED") => ForgeViewedState::Dismissed,
                _ => ForgeViewedState::Unviewed,
            };
            files.insert(path.to_owned(), state);
        }
        Ok(ForgeViewedFiles {
            head_sha: head_sha.into(),
            files,
            truncated: false,
        })
    }

    async fn set_viewed(
        &self,
        reference: &ChangeRequestRef,
        request: ForgeViewedRequest,
        cancellation: Cancellation,
    ) -> Option<ForgeActionFailure> {
        let repository = match checked_repository(reference) {
            Ok(repository) => repository,
            Err(error) => {
                return Some(ForgeActionFailure {
                    code: ActionFailureCode::Failed,
                    message: error.message,
                });
            }
        };
        let mutation = if request.viewed {
            "mutation($path:String!,$number:Int!,$owner:String!,$name:String!){markPullRequestFileAsViewed(input:{path:$path,pullRequestId:\"\",}){pullRequest{id}}}"
        } else {
            "mutation($path:String!){unmarkPullRequestFileAsViewed(input:{path:$path}){pullRequest{id}}}"
        };
        // GitHub's mutation requires the pull request node id. Resolve it first;
        // no mutation is sent when the head has moved.
        let head_query = r#"query($owner:String!,$name:String!,$number:Int!){repository(owner:$owner,name:$name){pullRequest(number:$number){id headRefOid}}}"#;
        let body = match self
            .graphql(
                &repository.host,
                head_query,
                &[
                    "-f".into(),
                    format!("owner={}", repository.owner),
                    "-f".into(),
                    format!("name={}", repository.name),
                    "-F".into(),
                    format!("number={}", reference.number),
                ],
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
        let actual = json_text(&body, &["data", "repository", "pullRequest", "headRefOid"])
            .unwrap_or_default();
        if !actual.eq_ignore_ascii_case(&request.head_sha) {
            return Some(ForgeActionFailure {
                code: ActionFailureCode::Stale,
                message: format!(
                    "the pull request head moved from {} to {actual}",
                    request.head_sha
                ),
            });
        }
        let id = json_text(&body, &["data", "repository", "pullRequest", "id"]).unwrap_or_default();
        let document = if request.viewed {
            "mutation($id:ID!,$path:String!){markPullRequestFileAsViewed(input:{pullRequestId:$id,path:$path}){pullRequest{id}}}"
        } else {
            "mutation($id:ID!,$path:String!){unmarkPullRequestFileAsViewed(input:{pullRequestId:$id,path:$path}){pullRequest{id}}}"
        };
        let _unused = mutation;
        match self
            .graphql(
                &repository.host,
                document,
                &[
                    "-f".into(),
                    format!("id={id}"),
                    "-f".into(),
                    format!("path={}", request.path),
                ],
                cancellation,
            )
            .await
        {
            Ok(_) => None,
            Err(error) => Some(ForgeActionFailure {
                code: ActionFailureCode::Failed,
                message: error.message,
            }),
        }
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
                    "the pull request head moved from {} to {}",
                    request.head_sha, snapshot.head_sha
                ),
            });
        }
        let mut groups = HashSet::new();
        for check in &snapshot.checks {
            if check.state != CheckState::Pending {
                if let Some(id) = &check.rerun {
                    groups.insert(id.clone());
                }
            }
        }
        for id in groups {
            let repository = &reference.repository;
            let args = vec![
                "api".into(),
                "--hostname".into(),
                repository.host.clone(),
                "--method".into(),
                "POST".into(),
                format!(
                    "{}/check-runs/{}/rerequest",
                    Self::repo_api_path(repository),
                    id
                ),
            ];
            match self.gh(&args, cancellation.clone(), None).await {
                Ok(output) if output.exit_code == 0 => {}
                Ok(output) => return action_failure(&output),
                Err(error) => {
                    return Some(ForgeActionFailure {
                        code: ActionFailureCode::Failed,
                        message: error.message,
                    });
                }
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
        let repository = match checked_repository(reference) {
            Ok(repository) => repository,
            Err(error) => {
                return Some(ForgeActionFailure {
                    code: ActionFailureCode::Failed,
                    message: error.message,
                });
            }
        };
        let users = request
            .reviewers
            .iter()
            .filter(|r| r.kind != ReviewerKind::Team)
            .map(|r| r.login.clone())
            .collect::<Vec<_>>()
            .join(",");
        let teams = request
            .reviewers
            .iter()
            .filter(|r| r.kind == ReviewerKind::Team)
            .map(|r| r.login.rsplit('/').next().unwrap_or(&r.login).clone())
            .collect::<Vec<_>>()
            .join(",");
        let mut args = vec![
            "pr".into(),
            "edit".into(),
            reference.number.to_string(),
            "--repo".into(),
            format!(
                "{}/{}/{}",
                repository.host, repository.owner, repository.name
            ),
        ];
        if !users.is_empty() {
            args.extend(["--add-reviewer".into(), users]);
        }
        if !teams.is_empty() {
            args.extend(["--add-reviewer".into(), teams]);
        }
        match self.gh(&args, cancellation, None).await {
            Ok(output) => action_failure(&output),
            Err(error) => Some(ForgeActionFailure {
                code: ActionFailureCode::Failed,
                message: error.message,
            }),
        }
    }

    async fn reviewer_candidates(
        &self,
        reference: &ChangeRequestRef,
        query: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<Vec<ForgeReviewerCandidate>> {
        let repository = checked_repository(reference)?;
        let q = format!("{query} repo:{}/{}", repository.owner, repository.name);
        let gql = r#"query($q:String!){search(query:$q,type:USER,first:20){nodes{__typename ...on User{login name avatarUrl}}}}"#;
        let body = self
            .graphql(
                &repository.host,
                gql,
                &["-f".into(), format!("q={q}")],
                cancellation,
            )
            .await?;
        Ok(body
            .get("data")
            .and_then(|x| x.get("search"))
            .and_then(|x| x.get("nodes"))
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .iter()
            .filter_map(|node| {
                Some(ForgeReviewerCandidate {
                    login: node.get("login").and_then(Value::as_str)?.into(),
                    name: node.get("name").and_then(Value::as_str).map(str::to_owned),
                    avatar_url: node
                        .get("avatarUrl")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    suggested: false,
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
        let repository = match checked_repository(reference) {
            Ok(repository) => repository,
            Err(error) => {
                return Some(ForgeActionFailure {
                    code: ActionFailureCode::Failed,
                    message: error.message,
                });
            }
        };
        let method = match request.method {
            BranchUpdateMethod::Merge => "merge",
            BranchUpdateMethod::Rebase => "rebase",
        };
        let args = vec![
            "api".into(),
            "--hostname".into(),
            repository.host.clone(),
            "--method".into(),
            "PUT".into(),
            format!(
                "{}/pulls/{}/update-branch",
                Self::repo_api_path(&repository),
                reference.number
            ),
            "-f".into(),
            format!("expected_head_sha={}", request.head_sha),
            "-f".into(),
            format!("update_method={method}"),
        ];
        match self.gh(&args, cancellation, None).await {
            Ok(output) => action_failure(&output),
            Err(error) => Some(ForgeActionFailure {
                code: ActionFailureCode::Failed,
                message: error.message,
            }),
        }
    }
}

pub const GH_COMMANDS: &[&str] = &["gh"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_remote_shape() {
        assert_eq!(
            parse_remote_url("git@github.com:Owner/Repo.git")
                .unwrap()
                .host,
            "github.com"
        );
        assert_eq!(
            parse_remote_url("ssh://git@example.com:2222/o/r.git")
                .unwrap()
                .host,
            "example.com"
        );
        assert_eq!(
            parse_remote_url("https://user@example.com:8443/o/r/")
                .unwrap()
                .host,
            "example.com:8443"
        );
        assert!(parse_remote_url("https://github.com/one/two/three.git").is_none());
    }

    #[test]
    fn parses_pull_request_urls() {
        let (location, number) =
            parse_pull_request_url("https://GitHub.com/o/r/pull/12/files#x").unwrap();
        assert_eq!(number, 12);
        assert_eq!(location.host, "github.com");
    }

    #[test]
    fn validates_segments_and_commits() {
        assert!(is_segment("deepseek-ai"));
        assert!(!is_segment(".."));
        assert!(is_commit(&"a".repeat(40)));
        assert!(!is_commit(&"a".repeat(39)));
    }
}
