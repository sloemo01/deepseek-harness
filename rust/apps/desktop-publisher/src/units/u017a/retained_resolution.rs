use dsh_prelude::anyhow::{Result, anyhow};
use dsh_prelude::async_trait;
use dsh_prelude::serde_json::Value;

use crate::units::u017a::failure::InvalidDataError;
use crate::units::u017a::publish_route::resolve_desktop_publish_route;
use crate::units::u017a::release_store::verify_retained_desktop_release;
use crate::units::u017a::releases_root::desktop_releases_root;
use crate::units::u017a::types::{DesktopPublishRoute, DesktopRetainedManifest, Environment};

fn invalid(path: &str, code: &str) -> dsh_prelude::anyhow::Error {
    InvalidDataError::new(path, code).into()
}

#[async_trait]
pub trait DesktopPublishApi: Send + Sync {
    async fn get(&self, path: &str) -> Result<Value>;
}

#[async_trait]
pub trait RetainedManifestReader: Send + Sync {
    async fn read(
        &self,
        root: &str,
        run_id: &str,
        attempt: &str,
    ) -> Result<DesktopRetainedManifest>;
}

pub struct VerifyRetainedManifestReader;

#[async_trait]
impl RetainedManifestReader for VerifyRetainedManifestReader {
    async fn read(
        &self,
        root: &str,
        run_id: &str,
        attempt: &str,
    ) -> Result<DesktopRetainedManifest> {
        verify_retained_desktop_release(root, run_id, attempt).await
    }
}

fn encode_uri_component(value: &str) -> String {
    let mut output = String::new();
    for byte in value.as_bytes() {
        let c = *byte as char;
        if c.is_ascii_alphanumeric()
            || matches!(c, '-' | '_' | '.' | '!' | '~' | '*' | '\'' | '(' | ')')
        {
            output.push(c);
        } else {
            output.push_str(&format!("%{byte:02X}"));
        }
    }
    output
}

/// Verify a retained package against GitHub selection evidence, source history and required reviewers.
pub async fn resolve_retained_desktop_publication(
    env: &Environment,
    api: &dyn DesktopPublishApi,
    read_manifest: &dyn RetainedManifestReader,
) -> Result<DesktopPublishRoute> {
    let selection_value: Value = dsh_prelude::serde_json::from_str(
        env.get("DESKTOP_PACKAGE_SELECTION")
            .map(String::as_str)
            .unwrap_or("{}"),
    )?;
    let selection = selection_value
        .as_object()
        .ok_or_else(|| invalid("DESKTOP_PACKAGE_SELECTION", "invalid_type"))?;
    let run = selection
        .get("run")
        .and_then(Value::as_object)
        .ok_or_else(|| invalid("run", "invalid_type"))?;
    let run_id = run
        .get("id")
        .and_then(Value::as_u64)
        .filter(|id| *id > 0)
        .ok_or_else(|| invalid("run.id", "too_small"))?;
    let run_attempt = run
        .get("run_attempt")
        .and_then(Value::as_u64)
        .filter(|attempt| *attempt > 0)
        .ok_or_else(|| invalid("run.run_attempt", "too_small"))?;
    let jobs = selection
        .get("jobs")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid("jobs", "invalid_type"))?;
    let routes = selection
        .get("routes")
        .ok_or_else(|| invalid("routes", "invalid_type"))?;
    let runner_name = selection
        .get("runnerName")
        .and_then(Value::as_str)
        .ok_or_else(|| invalid("runnerName", "invalid_type"))?;
    let repository = env
        .get("GITHUB_REPOSITORY")
        .filter(|value| !value.is_empty());
    if repository.is_none() || env.get("RUNNER_NAME").map(String::as_str) != Some(runner_name) {
        return Err(anyhow!(
            "desktop publish: task was dispatched to a different machine"
        ));
    }
    let repository = repository.expect("checked").clone();
    let root = desktop_releases_root(env)?;
    let manifest = read_manifest
        .read(&root, &run_id.to_string(), &run_attempt.to_string())
        .await?;
    let route = resolve_desktop_publish_route(
        &repository,
        &selection["run"],
        &dsh_prelude::serde_json::to_value(&manifest)?,
        &Value::Array(jobs.clone()),
        routes,
    )?;
    if route.runner_name
        != env
            .get("RUNNER_NAME")
            .map(String::as_str)
            .unwrap_or_default()
    {
        return Err(anyhow!(
            "desktop publish: retained package belongs to another machine"
        ));
    }
    let source = api
        .get(&format!("repos/{repository}/commits/{}", route.commit))
        .await?;
    if source.get("sha").and_then(Value::as_str) != Some(route.commit.as_str()) {
        return Err(anyhow!("desktop publish: source commit not found"));
    }
    if !route.source_ref.starts_with("dsh-v")
        || route.source_ref.len() <= 5
        || !route.source_ref[5..]
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_digit())
    {
        let encoded = encode_uri_component(&format!("refs/heads/{}", route.source_ref));
        let comparison = api
            .get(&format!(
                "repos/{repository}/compare/{}...{}",
                route.commit, encoded
            ))
            .await?;
        let status = comparison
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !["ahead", "identical"].contains(&status) {
            return Err(anyhow!(
                "desktop publish: source is not on the selected repository branch"
            ));
        }
    } else {
        let encoded = encode_uri_component(&format!("refs/tags/{}", route.source_ref));
        let tagged = api
            .get(&format!("repos/{repository}/commits/{encoded}"))
            .await?;
        if tagged.get("sha").and_then(Value::as_str) != Some(route.commit.as_str()) {
            return Err(anyhow!("desktop publish: source tag changed"));
        }
    }
    let environment = api
        .get(&format!(
            "repos/{repository}/environments/desktop-{}",
            route.preset
        ))
        .await?;
    let reviewers_configured = environment
        .get("protection_rules")
        .and_then(Value::as_array)
        .is_some_and(|rules| {
            rules.iter().any(|rule| {
                rule.get("type").and_then(Value::as_str) == Some("required_reviewers")
                    && rule
                        .get("reviewers")
                        .and_then(Value::as_array)
                        .is_some_and(|reviewers| !reviewers.is_empty())
            })
        });
    if !reviewers_configured {
        return Err(anyhow!(
            "desktop publish: desktop-{} requires configured reviewers",
            route.preset
        ));
    }
    Ok(route)
}

pub struct NativeDesktopPublishApi {
    base: String,
    token: String,
    client: reqwest::Client,
}

#[async_trait]
impl DesktopPublishApi for NativeDesktopPublishApi {
    async fn get(&self, path: &str) -> Result<Value> {
        let response = self
            .client
            .get(format!("{}/{path}", self.base.trim_end_matches('/')))
            .header(
                reqwest::header::AUTHORIZATION,
                format!("Bearer {}", self.token),
            )
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .timeout(std::time::Duration::from_secs(60))
            .send()
            .await?;
        let status = response.status();
        if !status.is_success() {
            return Err(anyhow!(
                "desktop publish: GitHub verification request failed (HTTP {})",
                status.as_u16()
            ));
        }
        Ok(response.json::<Value>().await?)
    }
}

/// Create the read-only GitHub verifier used on self-hosted publication machines.
pub fn retained_desktop_publish_api(env: &Environment) -> Result<NativeDesktopPublishApi> {
    let token = env
        .get("GH_TOKEN")
        .filter(|token| !token.is_empty())
        .cloned()
        .ok_or_else(|| anyhow!("desktop publish: API token required"))?;
    Ok(NativeDesktopPublishApi {
        base: env
            .get("GITHUB_API_URL")
            .filter(|value| !value.is_empty())
            .cloned()
            .unwrap_or_else(|| "https://api.github.com".to_string()),
        token,
        client: reqwest::Client::new(),
    })
}
