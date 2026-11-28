//! Retention of completed CI packages for later manual publication.

use crate::units::u012b::{common::*, prepare::*, publication::*};
use dsh_prelude::{anyhow::bail, serde_json::Value};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

fn required<'a>(env: &'a Environment, name: &str) -> Result<&'a str> {
    let value = env.get(name).map(String::as_str).unwrap_or("");
    if value.is_empty() {
        bail!("desktop retention: {name} is required");
    }
    Ok(value)
}

pub fn resolve_desktop_retention_runner(env: &Environment) -> Result<String> {
    let target = resolve_desktop_build_target(env, std::env::consts::OS, std::env::consts::ARCH)?;
    let routes: Value =
        dsh_prelude::serde_json::from_str(required(env, "DESKTOP_PUBLISH_RUNNERS")?)?;
    let object = routes.as_object().ok_or_else(|| {
        dsh_prelude::anyhow::anyhow!(
            "desktop retention: original machine requires a unique artifact routing label"
        )
    })?;
    let runner = required(env, "RUNNER_NAME")?;
    let mut labels = HashSet::new();
    let mut selected = None;
    for (_, route) in object {
        let label = route.get("label").and_then(Value::as_str).unwrap_or("");
        if label.is_empty()
            || !label.starts_with("dsh-")
            || !label
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        {
            bail!("desktop retention: original machine requires a unique artifact routing label");
        }
        labels.insert(label.to_owned());
        let targets: Vec<String> = match route.get("target") {
            Some(Value::String(target)) => vec![target.clone()],
            Some(Value::Array(targets)) => targets
                .iter()
                .filter_map(|target| target.as_str().map(str::to_owned))
                .collect(),
            _ => Vec::new(),
        };
        if targets.iter().any(|candidate| candidate == target.as_str()) {
            selected = Some(label.to_owned());
        }
    }
    if labels.len() != object.len() {
        bail!("desktop retention: original machine requires a unique artifact routing label");
    }
    let Some(route) = object.get(runner) else {
        bail!("desktop retention: original machine requires a unique artifact routing label");
    };
    let label = route.get("label").and_then(Value::as_str).unwrap_or("");
    if selected.as_deref() != Some(label) {
        bail!("desktop retention: original machine requires a unique artifact routing label");
    }
    Ok(label.to_owned())
}

fn desktop_publish_qualification_error(qualification: &str) -> Option<String> {
    let remedy = match qualification {
        "unsigned" => "该包未签名（unsigned）。请重新运行 Windows 打包并选择 signing=signed。",
        "unnotarized" => {
            "该包跳过了公证（unnotarized）。请重新运行 macOS 打包，取消勾选“跳过公证”，完成公证和 stapling。"
        }
        _ => return None,
    };
    Some(format!(
        "desktop publish: {remedy}当前产物仅限内部调试，不能发布到 test 或 production，也不能用于自动更新。打包成功后使用新的 run ID / attempt 发布；重跑当前发布任务无效。"
    ))
}

pub async fn retain_desktop_ci(env: &Environment, app_root: impl AsRef<Path>) -> Result<PathBuf> {
    let app_root = app_root.as_ref();
    let target = resolve_desktop_build_target(env, std::env::consts::OS, std::env::consts::ARCH)?;
    let runner_label = resolve_desktop_retention_runner(env)?;
    let windows = target == DesktopTargetName::WinX64;
    let platform = if windows { "win32" } else { "darwin" };
    let preset = env
        .get("DSH_PACKAGING_PRESET")
        .map(String::as_str)
        .unwrap_or("");
    if !matches!(preset, "test" | "production") {
        bail!("desktop retention: a machine preset is required");
    }
    if windows
        && !matches!(
            env.get("PACKAGE_SIGNING").map(String::as_str).unwrap_or(""),
            "signed" | "unsigned"
        )
    {
        bail!("desktop retention: invalid signing selection");
    }
    if !windows
        && !matches!(
            env.get("PACKAGE_SKIP_NOTARIZATION")
                .map(String::as_str)
                .unwrap_or(""),
            "true" | "false"
        )
    {
        bail!("desktop retention: invalid notarization selection");
    }
    let qualification = if windows {
        if env
            .get("PACKAGE_SIGNING")
            .is_some_and(|value| value == "signed")
        {
            "signed"
        } else {
            "unsigned"
        }
    } else if env
        .get("PACKAGE_SKIP_NOTARIZATION")
        .is_some_and(|value| value == "true")
    {
        "unnotarized"
    } else {
        "notarized"
    };
    let product_text =
        dsh_prelude::tokio::fs::read_to_string(app_root.join("package.json")).await?;
    let product: Value = dsh_prelude::serde_json::from_str(&product_text)?;
    let product_version = product
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let version =
        validate_desktop_build_version(required(env, "PACKAGE_VERSION")?, &product_version)?;
    let channel = resolve_desktop_update_channel(env)?.as_str().to_owned();
    let source = DesktopRetainedSource {
        repository: required(env, "GITHUB_REPOSITORY")?.to_owned(),
        run_id: required(env, "GITHUB_RUN_ID")?.to_owned(),
        attempt: required(env, "GITHUB_RUN_ATTEMPT")?.to_owned(),
        commit: required(env, "PACKAGE_SOURCE_SHA")?.to_owned(),
        workflow_commit: required(env, "GITHUB_SHA")?.to_owned(),
        source_ref: required(env, "PACKAGE_SOURCE_REF")?.to_owned(),
        channel: channel.clone(),
        runner_name: required(env, "RUNNER_NAME")?.to_owned(),
        target: target.as_str().to_owned(),
        preset: preset.to_owned(),
        product_version: product_version.clone(),
        version: version.clone(),
        test_release_id: if preset == "test" {
            env.get("DOWNLOAD_TEST_RELEASE_ID").cloned()
        } else {
            None
        },
        publish_requested: None,
        qualification: qualification.to_owned(),
    };
    let mode = match qualification {
        "unsigned" => "unsigned-artifacts",
        "unnotarized" => "unnotarized-artifacts",
        _ => "artifacts",
    };
    let artifacts = app_root
        .join(".desktop-build/targets")
        .join(target.as_str())
        .join(mode);
    let base = format!(
        "deepseek-harness-{version}-{}",
        if windows { "win-x64" } else { target.as_str() }
    );
    let debug_suffix = match qualification {
        "unnotarized" => "-unnotarized",
        "unsigned" => "-unsigned",
        _ => "",
    };
    let mut names = if windows {
        vec![format!("{base}{debug_suffix}.exe")]
    } else {
        vec![
            format!("{base}{debug_suffix}.dmg"),
            format!("{base}{debug_suffix}.zip"),
        ]
    };
    if qualification == "signed" || qualification == "notarized" {
        names.push(format!(
            "{base}.{}.blockmap",
            if windows { "exe" } else { "zip" }
        ));
        names.push(desktop_build_record_filename(target));
        names.push(desktop_update_metadata_filename(
            &version,
            platform,
            if channel == "stable" {
                UpdateChannel::Stable
            } else {
                UpdateChannel::Nightly
            },
        )?);
    }
    let paths: Vec<_> = names.iter().map(|name| artifacts.join(name)).collect();
    let retained =
        retain_desktop_release(desktop_releases_root(env)?, source.clone(), &paths).await?;
    if let Some(output) = env.get("GITHUB_OUTPUT") {
        use dsh_prelude::tokio::io::AsyncWriteExt;
        let mut file = dsh_prelude::tokio::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(output)
            .await?;
        file.write_all(
            format!(
                "directory={}\nrunner={runner_label}\nrunner-name={}\nattempt={}\n",
                retained.display(),
                source.runner_name,
                source.attempt
            )
            .as_bytes(),
        )
        .await?;
    }
    let next_step = desktop_publish_qualification_error(qualification).unwrap_or_else(|| {
        format!(
            "Publish separately with package_run_id={} and package_run_attempt={}",
            env.get("GITHUB_RUN_ID").map(String::as_str).unwrap_or(""),
            env.get("GITHUB_RUN_ATTEMPT")
                .map(String::as_str)
                .unwrap_or("")
        )
    });
    if let Some(summary) = env.get("GITHUB_STEP_SUMMARY") {
        use dsh_prelude::tokio::io::AsyncWriteExt;
        let mut file = dsh_prelude::tokio::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(summary)
            .await?;
        file.write_all(
            format!(
                "\nRetained package: {}/{}\n\n{next_step}\n",
                env.get("GITHUB_RUN_ID").map(String::as_str).unwrap_or(""),
                env.get("GITHUB_RUN_ATTEMPT")
                    .map(String::as_str)
                    .unwrap_or("")
            )
            .as_bytes(),
        )
        .await?;
    }
    let _ = fs::metadata(&artifacts);
    Ok(retained)
}
