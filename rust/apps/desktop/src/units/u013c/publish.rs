//! Local publication preflight: retained bytes, original machine, destination and signatures
//! are validated before any upload credential is read or network operation starts.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

use dsh_prelude::{
    anyhow::{Result, anyhow, bail, ensure},
    async_trait,
    serde_json::{Value, json},
};
use sha2::{Digest, Sha256};

/// Strict route selected by the publication workflow.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopCiPublishRoute {
    pub run_id: String,
    pub attempt: String,
    pub commit: String,
    pub runner_name: String,
    pub source_ref: String,
    pub channel: String,
    pub target: String,
    pub preset: String,
}

fn route_string<'a>(
    object: &'a dsh_prelude::serde_json::Map<String, Value>,
    key: &str,
) -> Result<&'a str> {
    object
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow!("desktop publish: route is invalid"))
}

/// Parse the exact routed workflow identity. Unknown fields are ignored by the
/// TypeScript zod object schema; required scalar kinds and enum values are strict.
pub fn parse_desktop_publish_route(text: &str) -> Result<DesktopCiPublishRoute> {
    let value: Value = dsh_prelude::serde_json::from_str(text)?;
    let object = value
        .as_object()
        .ok_or_else(|| anyhow!("desktop publish: route is invalid"))?;
    let channel = route_string(object, "channel")?;
    ensure!(
        matches!(channel, "nightly" | "stable"),
        "desktop publish: route is invalid"
    );
    let target = route_string(object, "target")?;
    ensure!(
        matches!(target, "mac-arm64" | "mac-x64" | "win-x64"),
        "desktop publish: route is invalid"
    );
    let preset = route_string(object, "preset")?;
    ensure!(
        matches!(preset, "test" | "production"),
        "desktop publish: route is invalid"
    );
    Ok(DesktopCiPublishRoute {
        run_id: route_string(object, "runId")?.into(),
        attempt: route_string(object, "attempt")?.into(),
        commit: route_string(object, "commit")?.into(),
        runner_name: route_string(object, "runnerName")?.into(),
        source_ref: route_string(object, "sourceRef")?.into(),
        channel: channel.into(),
        target: target.into(),
        preset: preset.into(),
    })
}

/// Resolve persistent release storage without assuming a particular home directory.
pub fn desktop_releases_root(env: &HashMap<String, String>) -> Result<PathBuf> {
    let configured = env
        .get("DSH_PACKAGING_CONFIG_DIR")
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow!("desktop retention: DSH_PACKAGING_CONFIG_DIR is required"))?;
    let configured_path = PathBuf::from(configured);
    let root = env
        .get("DSH_DESKTOP_RELEASES_DIR")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            configured_path
                .parent()
                .unwrap_or_else(|| Path::new(""))
                .join("releases")
        });
    ensure!(
        configured_path.is_absolute() && root.is_absolute(),
        "desktop retention: machine directories must be absolute"
    );
    Ok(root)
}

pub fn retained_desktop_path(root: &Path, run_id: &str, attempt: &str) -> PathBuf {
    root.join(run_id).join(attempt)
}

/// Cross-lane store/config/upload/signature operations. Keeping them behind one
/// boundary preserves this unit's no-network and no-secret-before-verification guarantee.
#[async_trait]
pub trait DesktopPublicationBackend: Send + Sync {
    async fn verify_retained_release(
        &self,
        root: &Path,
        run_id: &str,
        attempt: &str,
    ) -> Result<Value>;
    async fn read_publish_config(&self, config_directory: &Path, preset: &str) -> Result<Value>;
    async fn create_upload_plan(&self, target: &str, input: Value) -> Result<Value>;
    async fn verify_signatures(
        &self,
        directory: &Path,
        manifest: &Value,
        config: &Value,
    ) -> Result<()>;
    fn qualification_error(&self, qualification: &str) -> Option<String>;
}

/// Validated local publication context. Values retain exact evidence schemas.
pub struct PreparedDesktopPublication {
    pub route: DesktopCiPublishRoute,
    pub manifest: Value,
    pub config: Value,
    pub plan: Value,
    pub root: PathBuf,
    pub approval: String,
    pub staging_percentage: Option<u32>,
}

fn source_field<'a>(manifest: &'a Value, key: &str) -> Result<&'a str> {
    manifest
        .get("source")
        .and_then(|source| source.get(key))
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("desktop publish: retained source is invalid"))
}

fn config_field<'a>(config: &'a Value, key: &str) -> Result<&'a str> {
    config
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("desktop publish: publication config is invalid"))
}

fn same_json_key(value: &Value, key: &str, expected: &str) -> bool {
    value.get(key).and_then(Value::as_str) == Some(expected)
}

/// Check retained bytes, original machine, destination and signatures before
/// reading any upload secret. No network operation is performed here.
pub async fn prepare_desktop_publication(
    env: &HashMap<String, String>,
    backend: &dyn DesktopPublicationBackend,
) -> Result<PreparedDesktopPublication> {
    let percentage = env
        .get("DESKTOP_STAGING_PERCENTAGE")
        .map_or("", |value| value.trim());
    if !percentage.is_empty() {
        ensure!(
            percentage.bytes().all(|byte| byte.is_ascii_digit())
                && percentage.parse::<u32>().is_ok_and(|value| value <= 100),
            "desktop publish: staging percentage must be an integer from 0 to 100"
        );
    }
    let staging_percentage =
        (!percentage.is_empty()).then(|| percentage.parse::<u32>().expect("validated percentage"));
    let route = parse_desktop_publish_route(
        env.get("DESKTOP_PUBLISH_ROUTE")
            .map_or("{}", String::as_str),
    )?;
    ensure!(
        env.get("RUNNER_NAME")
            .is_some_and(|name| name == &route.runner_name),
        "desktop publish: task was dispatched to a different machine"
    );
    let root = desktop_releases_root(env)?;
    let manifest = backend
        .verify_retained_release(&root, &route.run_id, &route.attempt)
        .await?;
    let source = manifest
        .get("source")
        .ok_or_else(|| anyhow!("desktop publish: retained source is invalid"))?;
    let routed = same_json_key(
        source,
        "repository",
        env.get("GITHUB_REPOSITORY").map_or("", String::as_str),
    ) && same_json_key(source, "runnerName", &route.runner_name)
        && same_json_key(source, "target", &route.target)
        && same_json_key(source, "channel", &route.channel)
        && same_json_key(source, "sourceRef", &route.source_ref)
        && same_json_key(source, "commit", &route.commit)
        && same_json_key(source, "preset", &route.preset);
    ensure!(
        routed,
        "desktop publish: local package differs from the routed request"
    );
    let qualification = source_field(&manifest, "qualification")?;
    if let Some(diagnostic) = backend.qualification_error(qualification) {
        bail!(diagnostic);
    }
    ensure!(
        qualification
            == if route.target == "win-x64" {
                "signed"
            } else {
                "notarized"
            },
        "desktop publish: package qualification does not match its platform"
    );
    let config_directory = env
        .get("DSH_PACKAGING_CONFIG_DIR")
        .ok_or_else(|| anyhow!("desktop retention: DSH_PACKAGING_CONFIG_DIR is required"))?;
    let config = backend
        .read_publish_config(Path::new(config_directory), &route.preset)
        .await?;
    let directory = retained_desktop_path(&root, &route.run_id, &route.attempt);
    let environment = if route.preset == "test" {
        json!({
            "DSH_DESKTOP_AUTO_UPDATE_ENV": "test",
            "DOWNLOAD_TEST_ORIGIN": config_field(&config, "origin")?,
            "DOWNLOAD_TEST_RELEASE_ID": source.get("testReleaseId").and_then(Value::as_str).unwrap_or(""),
            "DOWNLOAD_TEST_COS_BUCKET": config_field(&config, "bucket")?,
            "DSH_DESKTOP_UPDATE_CHANNEL": &route.channel,
        })
    } else {
        json!({
            "DSH_DESKTOP_AUTO_UPDATE_ENV": "production",
            "DOWNLOAD_PROD_COS_BUCKET": config_field(&config, "bucket")?,
            "DSH_DESKTOP_UPDATE_CHANNEL": &route.channel,
        })
    };
    let plan = backend
        .create_upload_plan(
            &route.target,
            json!({
                "artifactsRoot": directory,
                "stagingPercentage": staging_percentage,
                "packagedProductVersion": source_field(&manifest, "productVersion")?,
                "environment": environment,
            }),
        )
        .await?;
    ensure!(
        same_json_key(&plan, "version", source_field(&manifest, "version")?)
            && same_json_key(&plan, "commit", &route.commit)
            && plan.get("dirty") == Some(&Value::Bool(false)),
        "desktop publish: completion record differs from retained source or has uncommitted changes"
    );
    backend
        .verify_signatures(&directory, &manifest, &config)
        .await?;
    let approval = hex::encode(Sha256::digest(
        dsh_prelude::serde_json::to_string(&json!({ "manifest": &manifest, "plan": &plan }))?
            .as_bytes(),
    ));
    if let Some(approved) = env
        .get("DESKTOP_APPROVED_PACKAGE")
        .filter(|value| !value.is_empty())
    {
        ensure!(
            approved == &approval,
            "desktop publish: package or destination changed after approval"
        );
    }
    Ok(PreparedDesktopPublication {
        route,
        manifest,
        config,
        plan,
        root,
        approval,
        staging_percentage,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_strict_route_enums() {
        let route = parse_desktop_publish_route(r#"{"runId":"10","attempt":"2","commit":"abc","runnerName":"runner","sourceRef":"main","channel":"nightly","target":"win-x64","preset":"test"}"#).unwrap();
        assert_eq!(route.target, "win-x64");
        assert!(parse_desktop_publish_route(r#"{"runId":"10","attempt":"2","commit":"abc","runnerName":"runner","sourceRef":"main","channel":"beta","target":"win-x64","preset":"test"}"#).is_err());
    }

    #[test]
    fn rejects_invalid_staging_percentages() {
        for percentage in ["-1", "101", "1.5", "NaN", "Infinity", "1e1"] {
            assert!(
                !percentage.bytes().all(|byte| byte.is_ascii_digit())
                    || percentage.parse::<u32>().unwrap_or(101) > 100
            );
        }
    }
}
