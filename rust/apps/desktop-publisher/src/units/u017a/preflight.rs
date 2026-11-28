use std::path::Path;

use dsh_prelude::anyhow::{Result, anyhow};
use dsh_prelude::serde_json::Value;

use crate::units::u017a::publish_route::desktop_publish_qualification_error;
use crate::units::u017a::types::{Environment, positive_id, repository_name};

async fn read_json(path: &Path, subject: &str) -> Result<Value> {
    let contents = dsh_prelude::tokio::fs::read_to_string(path).await.map_err(|_| {
        anyhow!(
            "desktop publish: {subject} is missing, unreadable or invalid JSON: {}. Restore this file on the original runner, then retry publication; repackaging is not required.",
            path.display()
        )
    })?;
    dsh_prelude::serde_json::from_str(&contents).map_err(|_| {
        anyhow!(
            "desktop publish: {subject} is missing, unreadable or invalid JSON: {}. Restore this file on the original runner, then retry publication; repackaging is not required.",
            path.display()
        )
    })
}

/// Check the selected machine configuration without authorizing publication or reading secrets.
pub async fn preflight_desktop_publish_local(env: &Environment) -> Result<()> {
    let root = env
        .get("DSH_PACKAGING_CONFIG_DIR")
        .filter(|value| !value.is_empty())
        .cloned();
    let Some(root) = root.filter(|root| Path::new(root).is_absolute()) else {
        return Err(anyhow!(
            "desktop publish: set DSH_PACKAGING_CONFIG_DIR to the absolute machine packaging configuration directory"
        ));
    };
    let preset = if let Some(route) = env.get("DESKTOP_PUBLISH_ROUTE") {
        let route: Value = dsh_prelude::serde_json::from_str(route)?;
        route
            .get("preset")
            .and_then(Value::as_str)
            .map(str::to_string)
    } else {
        let selection: Value = dsh_prelude::serde_json::from_str(
            env.get("DESKTOP_PACKAGE_SELECTION")
                .map(String::as_str)
                .unwrap_or("{}"),
        )?;
        let run = selection.get("run");
        let valid = run
            .and_then(|run| run.get("id"))
            .and_then(Value::as_u64)
            .is_some_and(|id| id > 0)
            && run
                .and_then(|run| run.get("run_attempt"))
                .and_then(Value::as_u64)
                .is_some_and(|attempt| attempt > 0);
        if !valid {
            return Err(anyhow!(
                "desktop publish: selected package must identify a positive run ID and attempt"
            ));
        }
        let releases = env
            .get("DSH_DESKTOP_RELEASES_DIR")
            .filter(|value| !value.is_empty())
            .cloned()
            .unwrap_or_else(|| {
                Path::new(&root)
                    .parent()
                    .unwrap_or(Path::new("/"))
                    .join("releases")
                    .to_string_lossy()
                    .to_string()
            });
        if !Path::new(&releases).is_absolute() {
            return Err(anyhow!(
                "desktop publish: DSH_DESKTOP_RELEASES_DIR must be absolute"
            ));
        }
        let run = selection.get("run").expect("validated");
        let manifest_path = Path::new(&releases)
            .join(
                run.get("id")
                    .and_then(Value::as_u64)
                    .unwrap_or_default()
                    .to_string(),
            )
            .join(
                run.get("run_attempt")
                    .and_then(Value::as_u64)
                    .unwrap_or_default()
                    .to_string(),
            )
            .join("manifest.json");
        let manifest = read_json(&manifest_path, "retained package manifest").await?;
        manifest
            .get("source")
            .and_then(|source| source.get("preset"))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    if preset.as_deref() != Some("test") && preset.as_deref() != Some("production") {
        return Err(anyhow!(
            "desktop publish: selected package preset must be test or production"
        ));
    }
    let path = Path::new(&root)
        .join("publishing")
        .join(format!("{}.json", preset.unwrap_or_default()));
    let config = read_json(&path, "publication configuration").await?;
    if !config.is_object() {
        return Err(anyhow!(
            "desktop publish: publication configuration must be a JSON object: {}",
            path.display()
        ));
    }
    Ok(())
}

/// Pin the requested attempt and reject explicitly named debugging artifacts.
pub fn preflight_desktop_publish(
    repository: &str,
    inputs: &Value,
    api: &dyn Fn(&str, bool) -> Result<Value>,
) -> Result<String> {
    let package_run_id = inputs
        .get("package_run_id")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let package_run_attempt = inputs.get("package_run_attempt").and_then(Value::as_str);
    if !repository_name(repository)
        || !positive_id(package_run_id)
        || package_run_attempt.is_some_and(|attempt| !attempt.is_empty() && !positive_id(attempt))
    {
        return Err(anyhow!(
            "desktop publish: repository, package_run_id and package_run_attempt must identify a valid packaging attempt"
        ));
    }
    let base = format!("repos/{repository}/actions/runs/{package_run_id}");
    let attempt = if let Some(attempt) = package_run_attempt.filter(|attempt| !attempt.is_empty()) {
        attempt.to_string()
    } else {
        let latest = api(&base, false)?;
        latest
            .get("run_attempt")
            .and_then(Value::as_u64)
            .map(|attempt| attempt.to_string())
            .unwrap_or_default()
    };
    if !positive_id(&attempt) {
        return Err(anyhow!(
            "desktop publish: GitHub returned an invalid attempt"
        ));
    }
    let pages = api(&format!("{base}/artifacts?per_page=100"), true)?;
    let Some(page_array) = pages.as_array() else {
        return Err(anyhow!(
            "desktop publish: GitHub returned invalid artifact metadata"
        ));
    };
    let mut names = Vec::new();
    for page in page_array {
        let Some(artifacts) = page.get("artifacts").and_then(Value::as_array) else {
            return Err(anyhow!(
                "desktop publish: GitHub returned invalid artifact metadata"
            ));
        };
        for artifact in artifacts {
            let Some(name) = artifact.get("name").and_then(Value::as_str) else {
                return Err(anyhow!(
                    "desktop publish: GitHub returned invalid artifact metadata"
                ));
            };
            names.push(name.to_string());
        }
    }
    for name in names {
        let without_extension = name
            .strip_suffix(".zip")
            .or_else(|| name.strip_suffix(".dmg"))
            .unwrap_or(&name);
        let stripped = without_extension
            .strip_suffix("-metadata")
            .or_else(|| without_extension.strip_suffix("-update"))
            .unwrap_or(without_extension);
        if !stripped.ends_with(&format!("-{package_run_id}-{attempt}")) {
            continue;
        }
        let qualification = if name.starts_with("windows-x64-unsigned-") {
            "unsigned"
        } else if name.starts_with("macos-arm64-unnotarized-debug-")
            || name.starts_with("macos-x64-unnotarized-debug-")
        {
            "unnotarized"
        } else {
            ""
        };
        if let Some(diagnostic) = desktop_publish_qualification_error(qualification) {
            return Err(anyhow!(diagnostic));
        }
    }
    Ok(attempt)
}
