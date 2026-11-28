use std::path::Path;

use dsh_prelude::anyhow::{Result, anyhow};
use dsh_prelude::async_trait;
use dsh_prelude::serde_json::Value;
use dsh_prelude::tokio::io::AsyncWriteExt;

use crate::units::u017a::config::{
    read_desktop_publish_config, read_desktop_upload_credentials, require_desktop_edge_one_zone_id,
};
use crate::units::u017a::cos::desktop_publish_cos;
use crate::units::u017a::env::desktop_website_installer_url;
use crate::units::u017a::failure::desktop_publication_failure;
use crate::units::u017a::hash::sha256_hex;
use crate::units::u017a::publish::DesktopPublishTransport;
use crate::units::u017a::publish_record::{
    DesktopPublicationIdentity, DesktopPublicationRecord, create_desktop_publication_record,
    find_desktop_publication, with_desktop_channel_lock,
};
use crate::units::u017a::release_store::{
    expected_qualification, read_retained_desktop_manifest, retained_desktop_path,
};
use crate::units::u017a::releases_root::desktop_releases_root;
use crate::units::u017a::rollout::{
    DesktopRolloutOperations, prepare_desktop_rollout, rollout_desktop_release,
};
use crate::units::u017a::types::{
    DesktopPublishEvent, DesktopPublishEventType, DesktopPublishPreset, DesktopPublishRoute,
    DesktopRetainedManifest, DesktopRolloutPlan, Environment, positive_id,
};
use crate::units::u017a::website_ci::{
    WebsitePublishMode, publish_website_ci, website_approval_manifest,
};

pub struct DesktopRolloutCiContext {
    pub route: DesktopPublishRoute,
    pub root: String,
    pub records_root: String,
    pub config: crate::units::u017a::types::DesktopPublishConfig,
    pub manifest: DesktopRetainedManifest,
    pub plan: DesktopRolloutPlan,
    pub target: Option<i64>,
    pub website: bool,
    pub destination: String,
    pub approval: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DesktopRolloutCiMode {
    Check,
    Apply,
    WebsiteUpload,
    WebsitePurge,
}

fn parse_route(value: &Value) -> Result<DesktopPublishRoute> {
    let object = value.as_object().ok_or_else(|| anyhow!("invalid route"))?;
    let string = |name: &str| {
        object
            .get(name)
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("invalid route"))
    };
    let run_id = string("runId")?;
    let attempt = string("attempt")?;
    let commit = string("commit")?;
    if !positive_id(run_id)
        || !positive_id(attempt)
        || commit.len() != 40
        || !commit
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, 'a'..='f'))
    {
        return Err(anyhow!("invalid route"));
    }
    let target = crate::units::u017a::types::DesktopAutoUpdateTarget::from_str(string("target")?)
        .ok_or_else(|| anyhow!("invalid route"))?;
    let channel = match string("channel")? {
        "nightly" => crate::units::u017a::types::DesktopUpdateChannel::Nightly,
        "stable" => crate::units::u017a::types::DesktopUpdateChannel::Stable,
        _ => return Err(anyhow!("invalid route")),
    };
    let preset = match string("preset")? {
        "test" => DesktopPublishPreset::Test,
        "production" => DesktopPublishPreset::Production,
        _ => return Err(anyhow!("invalid route")),
    };
    Ok(DesktopPublishRoute {
        run_id: run_id.to_string(),
        attempt: attempt.to_string(),
        commit: commit.to_string(),
        source_ref: string("sourceRef")?.to_string(),
        channel,
        runner_name: string("runnerName")?.to_string(),
        runner_label: string("runnerLabel")?.to_string(),
        target,
        preset,
    })
}

async fn append_contents(path: &str, contents: &str) -> Result<()> {
    let mut file = dsh_prelude::tokio::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .await?;
    file.write_all(contents.as_bytes()).await?;
    file.flush().await?;
    Ok(())
}

fn approval_json(
    manifest: &DesktopRetainedManifest,
    plan: &DesktopRolloutPlan,
    target: Option<i64>,
    website: bool,
    zone_id: Option<&str>,
) -> Result<String> {
    let mut output = String::from("{");
    output.push_str("\"manifest\":");
    output.push_str(&dsh_prelude::serde_json::to_string(manifest)?);
    output.push_str(",\"plan\":");
    output.push_str(&dsh_prelude::serde_json::to_string(plan)?);
    if let Some(target) = target {
        output.push_str(",\"target\":");
        output.push_str(&target.to_string());
    }
    output.push_str(",\"website\":");
    output.push_str(if website { "true" } else { "false" });
    if let Some(zone_id) = zone_id {
        output.push_str(",\"zoneId\":");
        output.push_str(&dsh_prelude::serde_json::to_string(zone_id)?);
    }
    output.push('}');
    Ok(output)
}

/// Prepare approval using only identity, initial publication evidence and retained update metadata.
pub async fn prepare_desktop_rollout_ci(env: &Environment) -> Result<DesktopRolloutCiContext> {
    let route_value: Value = dsh_prelude::serde_json::from_str(
        env.get("DESKTOP_PUBLISH_ROUTE")
            .map(String::as_str)
            .unwrap_or("{}"),
    )?;
    let route = parse_route(&route_value)?;
    if route.runner_name
        != env
            .get("RUNNER_NAME")
            .map(String::as_str)
            .unwrap_or_default()
    {
        return Err(anyhow!("desktop rollout: original machine required"));
    }
    let input = env
        .get("DESKTOP_ROLLOUT_PERCENTAGE")
        .map(|value| value.trim())
        .unwrap_or("");
    if !input.is_empty()
        && (!input.chars().all(|c| c.is_ascii_digit())
            || input
                .parse::<u64>()
                .map(|value| value > 100)
                .unwrap_or(true))
    {
        return Err(anyhow!(
            "desktop rollout: percentage must be an integer from 0 to 100"
        ));
    }
    let target = if input.is_empty() {
        None
    } else {
        Some(input.parse::<i64>()?)
    };
    let website = env.get("DESKTOP_UPLOAD_WEBSITE").map(String::as_str) == Some("true");
    if target.is_none() && !website {
        return Err(anyhow!(
            "desktop rollout: select a percentage or website publication"
        ));
    }
    if website && route.preset != DesktopPublishPreset::Production {
        return Err(anyhow!(
            "desktop rollout: website publication requires production"
        ));
    }
    let root = desktop_releases_root(env)?;
    let manifest = read_retained_desktop_manifest(&root, &route.run_id, &route.attempt).await?;
    let source = &manifest.source;
    if source.run_id != route.run_id
        || source.attempt != route.attempt
        || source.commit != route.commit
        || source.source_ref != route.source_ref
        || source.runner_name != route.runner_name
        || source.target != route.target
        || source.channel != route.channel
        || source.preset != route.preset
    {
        return Err(anyhow!(
            "desktop rollout: route differs from retained package"
        ));
    }
    if source.repository
        != env
            .get("GITHUB_REPOSITORY")
            .map(String::as_str)
            .unwrap_or_default()
        || source.qualification != expected_qualification(source.target)
    {
        return Err(anyhow!(
            "desktop rollout: repository or release qualification mismatch"
        ));
    }
    let config_root = env
        .get("DSH_PACKAGING_CONFIG_DIR")
        .ok_or_else(|| anyhow!("invalid config root"))?;
    let config = read_desktop_publish_config(config_root, source.preset).await?;
    let zone_id = if website {
        Some(require_desktop_edge_one_zone_id(&config)?)
    } else {
        None
    };
    let mut environment = Environment::new();
    if source.preset == DesktopPublishPreset::Test {
        environment.insert(
            "DSH_DESKTOP_AUTO_UPDATE_ENV".to_string(),
            "test".to_string(),
        );
        environment.insert("DOWNLOAD_TEST_ORIGIN".to_string(), config.origin.clone());
        environment.insert(
            "DOWNLOAD_TEST_RELEASE_ID".to_string(),
            source.test_release_id.clone().unwrap_or_default(),
        );
        environment.insert(
            "DOWNLOAD_TEST_COS_BUCKET".to_string(),
            config.bucket.clone(),
        );
    } else {
        environment.insert(
            "DSH_DESKTOP_AUTO_UPDATE_ENV".to_string(),
            "production".to_string(),
        );
        environment.insert(
            "DOWNLOAD_PROD_COS_BUCKET".to_string(),
            config.bucket.clone(),
        );
    }
    let plan = prepare_desktop_rollout(
        &retained_desktop_path(&root, &route.run_id, &route.attempt)?,
        &manifest,
        &environment,
    )
    .await?;
    let destination = format!(
        "{}/{}{}",
        config.bucket, plan.upload.public_url, source.channel
    );
    let records_root = Path::new(&root)
        .parent()
        .unwrap_or(Path::new("/"))
        .join("upload-records")
        .to_string_lossy()
        .to_string();
    if find_desktop_publication(
        &records_root,
        &source.repository,
        &route.run_id,
        &route.attempt,
        &destination,
    )
    .await?
    .is_none()
    {
        return Err(anyhow!(
            "desktop rollout: initial COS feed publication is not confirmed for this package"
        ));
    }
    let approval = sha256_hex(
        approval_json(&manifest, &plan, target, website, zone_id.as_deref())?.as_bytes(),
    );
    Ok(DesktopRolloutCiContext {
        route,
        root,
        records_root,
        config,
        manifest,
        plan,
        target,
        website,
        destination,
        approval,
    })
}

struct JournalRolloutOperations<'a> {
    transport: &'a dyn DesktopPublishTransport,
    journal: &'a DesktopPublicationRecord,
}

#[async_trait]
impl DesktopRolloutOperations for JournalRolloutOperations<'_> {
    fn transport(&self) -> &dyn DesktopPublishTransport {
        self.transport
    }

    async fn record(&mut self, event: DesktopPublishEvent) -> Result<()> {
        self.journal.record(event).await
    }
}

/// Dispatch a lightweight check, rollout, website upload or website cache recovery.
pub async fn publish_desktop_rollout_ci(
    mode: DesktopRolloutCiMode,
    env: &Environment,
) -> Result<()> {
    if mode == DesktopRolloutCiMode::WebsitePurge {
        if env.get("DESKTOP_UPLOAD_WEBSITE").map(String::as_str) != Some("true") {
            return Err(anyhow!(
                "desktop rollout: website publication was not selected"
            ));
        }
        publish_website_ci(WebsitePublishMode::Purge, env).await?;
        return Ok(());
    }
    let context = prepare_desktop_rollout_ci(env).await?;
    if mode == DesktopRolloutCiMode::Check {
        if let Some(output) = env.get("GITHUB_OUTPUT").filter(|value| !value.is_empty()) {
            let target_label = context
                .target
                .map(|target| format!("{target}%"))
                .unwrap_or_else(|| "website only".to_string());
            append_contents(
                output,
                &format!(
                    "rollout-requested={}\napproval={}\nwebsite-approval={}\nwebsite-destination={}\nlabel={} / {} / {} → {}\n",
                    context.target.is_some(),
                    context.approval,
                    website_approval_manifest(&context.manifest, &context.config.bucket)?,
                    sha256_hex(format!("{}/{}", context.config.bucket, context.route.target).as_bytes()),
                    context.manifest.source.version,
                    context.route.channel,
                    context.route.target,
                    target_label
                ),
            )
            .await?;
        }
        if env
            .get("GITHUB_STEP_SUMMARY")
            .is_some_and(|value| !value.is_empty())
            && env.get("DESKTOP_ROLLOUT_APPROVAL").is_none()
        {
            let target_text = context
                .target
                .map(|target| format!("{target}%"))
                .unwrap_or_else(|| "保持当前比例".to_string());
            let website_text = if context.website {
                format!(
                    "{}（上传安装包并刷新缓存）",
                    desktop_website_installer_url(context.route.target)
                )
            } else {
                "不变".to_string()
            };
            let website_warning = if context.website {
                "官网安装包面向所有下载用户，不受自动更新放量比例限制，也不要求放量达到 100%。固定下载地址无防降级保护，发布较早版本会替换较新安装包。"
            } else {
                ""
            };
            append_contents(
                env.get("GITHUB_STEP_SUMMARY").expect("checked"),
                &format!(
                    "## 桌面放量与官网发布确认\n\n打包运行：{} / 第 {} 次；版本：{}；平台：{}；环境 / 渠道：{} / {}。\n\n目标放量比例：{}。执行时从 COS 核对当前比例，不允许降低比例。\n\n官网：{}。{}\n\n已确认首次 COS 发布记录；不重新计算全部安装包哈希或校验签名。\n",
                    context.route.run_id,
                    context.route.attempt,
                    context.manifest.source.version,
                    context.route.target,
                    context.route.preset,
                    context.route.channel,
                    target_text,
                    website_text,
                    website_warning
                ),
            )
            .await?;
        }
        return Ok(());
    }
    if env.get("DESKTOP_ROLLOUT_APPROVAL") != Some(&context.approval) {
        return Err(anyhow!(
            "desktop rollout: approved inputs or retained metadata changed"
        ));
    }
    if matches!(mode, DesktopRolloutCiMode::WebsiteUpload) && !context.website {
        return Err(anyhow!(
            "desktop rollout: website publication was not selected"
        ));
    }
    let credentials = read_desktop_upload_credentials(&context.config).await?;
    let lock_root = Path::new(&context.root)
        .parent()
        .unwrap_or(Path::new("/"))
        .join("publish-locks")
        .to_string_lossy()
        .to_string();
    let destination = context.destination.clone();
    with_desktop_channel_lock(&lock_root, &destination, || async {
        let journal = create_desktop_publication_record(
            &context.records_root,
            DesktopPublicationIdentity {
                repository: context.manifest.source.repository.clone(),
                run_id: context.route.run_id.clone(),
                attempt: context.route.attempt.clone(),
                actor: env
                    .get("GITHUB_TRIGGERING_ACTOR")
                    .or_else(|| env.get("GITHUB_ACTOR"))
                    .cloned()
                    .unwrap_or_else(|| "unknown".to_string()),
                destination: context.destination.clone(),
                operation: "rollout".to_string(),
                reason: match mode {
                    DesktopRolloutCiMode::Apply => "apply".to_string(),
                    DesktopRolloutCiMode::WebsiteUpload => "website-upload".to_string(),
                    DesktopRolloutCiMode::Check => "check".to_string(),
                    DesktopRolloutCiMode::WebsitePurge => "website-purge".to_string(),
                },
                staging_percentage: if mode == DesktopRolloutCiMode::Apply {
                    context.target.map(|target| target as f64)
                } else {
                    None
                },
            },
        )
        .await?;
        if let Some(output) = env.get("GITHUB_OUTPUT").filter(|value| !value.is_empty()) {
            append_contents(
                output,
                &format!(
                    "{}={}\n",
                    if mode == DesktopRolloutCiMode::WebsiteUpload {
                        "rollout-record"
                    } else {
                        "record"
                    },
                    journal.directory
                ),
            )
            .await?;
        }
        let result = async {
            let transport =
                desktop_publish_cos(&context.plan.upload.as_upload_plan(), credentials.clone());
            let mut operations = JournalRolloutOperations {
                transport: &transport,
                journal: &journal,
            };
            let result = rollout_desktop_release(
                &context.plan,
                if mode == DesktopRolloutCiMode::Apply {
                    context.target
                } else {
                    None
                },
                &mut operations,
            )
            .await?;
            if mode == DesktopRolloutCiMode::WebsiteUpload {
                publish_website_ci(WebsitePublishMode::Upload, env).await?;
            }
            journal
                .record(DesktopPublishEvent::new(DesktopPublishEventType::Complete))
                .await?;
            journal.finish("complete").await?;
            Ok::<_, dsh_prelude::anyhow::Error>(result)
        }
        .await;
        match result {
            Ok(result) => {
                let summary = format!(
                    "Desktop rollout: {} / {} / {}: {}% → {}%\n",
                    context.manifest.source.version,
                    context.route.channel,
                    context.route.target,
                    result.before,
                    result.after
                );
                print!("{summary}");
                if let Some(summary_path) = env
                    .get("GITHUB_STEP_SUMMARY")
                    .filter(|value| !value.is_empty())
                {
                    append_contents(summary_path, &summary).await?;
                }
                Ok(())
            }
            Err(error) => {
                let mut event = DesktopPublishEvent::new(DesktopPublishEventType::Failed);
                event.failure = Some(desktop_publication_failure(&error, "desktop rollout"));
                let _ = journal.record(event).await;
                let _ = journal.finish("failed").await;
                Err(error)
            }
        }
    })
    .await
}
