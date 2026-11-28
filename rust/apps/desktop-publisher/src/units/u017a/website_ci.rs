use std::path::{Path, PathBuf};
use std::sync::Arc;

use dsh_prelude::anyhow::{Result, anyhow};
use dsh_prelude::async_trait;
use dsh_prelude::chrono::DateTime;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;
use dsh_prelude::tokio::io::AsyncWriteExt;
use dsh_prelude::tokio::sync::Mutex;

use crate::units::u017a::config::{
    read_desktop_publish_config, read_desktop_upload_credentials, require_desktop_edge_one_zone_id,
};
use crate::units::u017a::cos::desktop_publish_cos_single;
use crate::units::u017a::env::desktop_website_installer_url;
use crate::units::u017a::hash::sha256_hex;
use crate::units::u017a::publish_record::with_desktop_channel_lock;
use crate::units::u017a::purge::{DesktopPurgeRecoveryHooks, recover_desktop_purge};
use crate::units::u017a::release_store::{read_retained_desktop_manifest, retained_desktop_path};
use crate::units::u017a::releases_root::desktop_releases_root;
use crate::units::u017a::teo::TencentTeoClient;
use crate::units::u017a::types::{
    DesktopPublishPreset, DesktopPublishRoute, DesktopPurgeConfig, DesktopPurgeRecord,
    DesktopPurgeRecoveryPolicy, DesktopPurgeStatus, DesktopRetainedManifest, Environment,
    positive_id,
};
use crate::units::u017a::website_installer::{
    DesktopWebsiteInstaller, WebsiteUploadEvent, WebsiteUploadOptions, WebsiteUploadRecorder,
    prepare_website_installer, upload_website_installer,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebsitePublishMode {
    Upload,
    Purge,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
struct WebsitePurgeState {
    #[serde(rename = "zoneId")]
    zone_id: String,
    #[serde(rename = "publicUrl")]
    public_url: String,
    #[serde(rename = "submittedAt")]
    submitted_at: String,
    #[serde(rename = "jobId", skip_serializing_if = "Option::is_none")]
    job_id: Option<String>,
    status: DesktopPurgeStatus,
    #[serde(rename = "observedAt", skip_serializing_if = "Option::is_none")]
    observed_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    diagnostic: Option<String>,
}

impl From<DesktopPurgeRecord> for WebsitePurgeState {
    fn from(record: DesktopPurgeRecord) -> Self {
        Self {
            zone_id: record.zone_id,
            public_url: record.public_url,
            submitted_at: record.submitted_at,
            job_id: record.job_id,
            status: record.status,
            observed_at: record.observed_at,
            diagnostic: record.diagnostic,
        }
    }
}

impl From<WebsitePurgeState> for DesktopPurgeRecord {
    fn from(record: WebsitePurgeState) -> Self {
        Self {
            zone_id: record.zone_id,
            public_url: record.public_url,
            submitted_at: record.submitted_at,
            job_id: record.job_id,
            status: record.status,
            observed_at: record.observed_at,
            diagnostic: record.diagnostic,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
struct WebsiteJournalState {
    approval: String,
    upload: String,
    #[serde(rename = "uploadConfirmed", skip_serializing_if = "Option::is_none")]
    upload_confirmed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    purge: Option<WebsitePurgeState>,
    #[serde(rename = "purgeAttempt", skip_serializing_if = "Option::is_none")]
    purge_attempt: Option<String>,
}

fn valid_datetime(value: &str) -> bool {
    DateTime::parse_from_rfc3339(value).is_ok()
}

fn parse_purge_state(value: &Value) -> Result<Option<WebsitePurgeState>> {
    let Some(value) = value.get("purge") else {
        return Ok(None);
    };
    let object = value
        .as_object()
        .ok_or_else(|| anyhow!("invalid purge state"))?;
    let status = match object.get("status").and_then(Value::as_str) {
        Some("pending") => DesktopPurgeStatus::Pending,
        Some("processing") => DesktopPurgeStatus::Processing,
        Some("success") => DesktopPurgeStatus::Success,
        Some("failed") => DesktopPurgeStatus::Failed,
        Some("timeout") => DesktopPurgeStatus::Timeout,
        Some("canceled") => DesktopPurgeStatus::Canceled,
        Some("unknown") => DesktopPurgeStatus::Unknown,
        _ => return Err(anyhow!("invalid purge state")),
    };
    let zone_id = object
        .get("zoneId")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("invalid purge state"))?;
    let public_url = object
        .get("publicUrl")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("invalid purge state"))?;
    if url::Url::parse(public_url).is_err() {
        return Err(anyhow!("invalid purge state"));
    }
    let submitted_at = object
        .get("submittedAt")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("invalid purge state"))?;
    if !valid_datetime(submitted_at) {
        return Err(anyhow!("invalid purge state"));
    }
    let job_id = match object.get("jobId") {
        None => None,
        Some(Value::String(job))
            if !job.is_empty()
                && job.len() <= 128
                && job
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')) =>
        {
            Some(job.clone())
        }
        _ => return Err(anyhow!("invalid purge state")),
    };
    let observed_at = match object.get("observedAt") {
        None => None,
        Some(Value::String(value)) if valid_datetime(value) => Some(value.clone()),
        _ => return Err(anyhow!("invalid purge state")),
    };
    let diagnostic = match object.get("diagnostic") {
        None => None,
        Some(Value::String(value)) => Some(value.clone()),
        _ => return Err(anyhow!("invalid purge state")),
    };
    Ok(Some(WebsitePurgeState {
        zone_id: zone_id.to_string(),
        public_url: public_url.to_string(),
        submitted_at: submitted_at.to_string(),
        job_id,
        status,
        observed_at,
        diagnostic,
    }))
}

fn parse_state(value: &Value) -> Result<WebsiteJournalState> {
    let object = value
        .as_object()
        .ok_or_else(|| anyhow!("invalid website journal"))?;
    let approval = object
        .get("approval")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("invalid website journal"))?;
    let upload = object
        .get("upload")
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("invalid website journal"))?;
    if !["pending", "upload-intent", "uploaded"].contains(&upload) {
        return Err(anyhow!("invalid website journal"));
    }
    let upload_confirmed = match object.get("uploadConfirmed") {
        None => None,
        Some(Value::Bool(value)) => Some(*value),
        _ => return Err(anyhow!("invalid website journal")),
    };
    let purge_attempt = match object.get("purgeAttempt") {
        None => None,
        Some(Value::String(value)) => Some(value.clone()),
        _ => return Err(anyhow!("invalid website journal")),
    };
    let mut state_value = value.clone();
    if let Some(object) = state_value.as_object_mut() {
        object.insert(
            "purge".to_string(),
            object.get("purge").cloned().unwrap_or(Value::Null),
        );
    }
    let purge = if value.get("purge").is_some() {
        parse_purge_state(value)?
    } else {
        None
    };
    Ok(WebsiteJournalState {
        approval: approval.to_string(),
        upload: upload.to_string(),
        upload_confirmed,
        purge,
        purge_attempt,
    })
}

/// Bind website approval to the retained manifest and exact production bucket.
pub fn website_approval(manifest: &Value, bucket: &str) -> String {
    let manifest_json = dsh_prelude::serde_json::to_string(manifest).unwrap_or_default();
    let bucket_json = dsh_prelude::serde_json::to_string(bucket).unwrap_or_default();
    sha256_hex(format!("{{\"manifest\":{manifest_json},\"bucket\":{bucket_json}}}").as_bytes())
}

pub fn website_approval_manifest(
    manifest: &DesktopRetainedManifest,
    bucket: &str,
) -> Result<String> {
    Ok(website_approval(
        &dsh_prelude::serde_json::to_value(manifest)?,
        bucket,
    ))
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
    if string("preset")? != "production" {
        return Err(anyhow!("invalid route"));
    }
    Ok(DesktopPublishRoute {
        run_id: run_id.to_string(),
        attempt: attempt.to_string(),
        commit: commit.to_string(),
        source_ref: string("sourceRef")?.to_string(),
        channel,
        runner_name: string("runnerName")?.to_string(),
        runner_label: string("runnerLabel")?.to_string(),
        target,
        preset: DesktopPublishPreset::Production,
    })
}

async fn append_line(path: &str, contents: &str) -> Result<()> {
    let mut file = dsh_prelude::tokio::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .await?;
    file.write_all(contents.as_bytes()).await?;
    file.flush().await?;
    Ok(())
}

async fn write_new_private(path: &Path, contents: &str) -> Result<()> {
    let mut options = dsh_prelude::tokio::fs::OpenOptions::new();
    options.write(true).create_new(true);
    let mut file = options.open(path).await?;
    file.write_all(contents.as_bytes()).await?;
    file.flush().await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        dsh_prelude::tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
            .await?;
    }
    Ok(())
}

async fn save_state(state_file: &Path, state: &WebsiteJournalState) -> Result<()> {
    let temporary =
        state_file.with_file_name(format!(".state-{}.json", dsh_prelude::uuid::Uuid::new_v4()));
    write_new_private(
        &temporary,
        &format!("{}\n", dsh_prelude::serde_json::to_string(state)?),
    )
    .await?;
    dsh_prelude::tokio::fs::rename(temporary, state_file).await?;
    Ok(())
}

struct UploadRecorder {
    state: Arc<Mutex<WebsiteJournalState>>,
    state_file: PathBuf,
    previously_uploaded: bool,
}

#[async_trait]
impl WebsiteUploadRecorder for UploadRecorder {
    async fn record(&mut self, event: WebsiteUploadEvent) -> Result<()> {
        let mut state = self.state.lock().await;
        match event {
            WebsiteUploadEvent::UploadIntent => {
                state.upload = "upload-intent".to_string();
                state.upload_confirmed = Some(self.previously_uploaded);
                state.purge = None;
                state.purge_attempt = None;
            }
            WebsiteUploadEvent::Uploaded => {
                state.upload = "uploaded".to_string();
                state.upload_confirmed = Some(true);
            }
        }
        save_state(&self.state_file, &state).await
    }
}

struct PurgeHooks {
    state: Arc<Mutex<WebsiteJournalState>>,
    state_file: PathBuf,
    attempt: String,
    public_url: String,
}

#[async_trait]
impl DesktopPurgeRecoveryHooks for PurgeHooks {
    fn now(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64
    }

    async fn sleep(&mut self, milliseconds: u64) -> Result<()> {
        dsh_prelude::tokio::time::sleep(std::time::Duration::from_millis(milliseconds)).await;
        Ok(())
    }

    async fn save(&mut self, record: &DesktopPurgeRecord) -> Result<()> {
        let mut state = self.state.lock().await;
        let accepted = record.job_id.is_some()
            && record.job_id != state.purge.as_ref().and_then(|purge| purge.job_id.clone());
        state.purge = Some(record.clone().into());
        state.purge_attempt = Some(self.attempt.clone());
        save_state(&self.state_file, &state).await?;
        if accepted {
            if let Some(job_id) = &record.job_id {
                println!(
                    "Website cache purge accepted: {}; task {}",
                    self.public_url, job_id
                );
            }
        }
        Ok(())
    }
}

/// Upload a fixed installer or recover its cache purge, using a publication-run-owned journal.
pub async fn publish_website_ci(mode: WebsitePublishMode, env: &Environment) -> Result<()> {
    let route_value: Value = dsh_prelude::serde_json::from_str(
        env.get("DESKTOP_PUBLISH_ROUTE")
            .map(String::as_str)
            .unwrap_or("{}"),
    )?;
    let route = parse_route(&route_value)?;
    if env.get("RUNNER_NAME") != Some(&route.runner_name)
        || !env
            .get("GITHUB_RUN_ID")
            .is_some_and(|value| positive_id(value))
        || !env
            .get("GITHUB_RUN_ATTEMPT")
            .is_some_and(|value| positive_id(value))
    {
        return Err(anyhow!(
            "website publication: invalid Actions identity or original machine"
        ));
    }
    let root = desktop_releases_root(env)?;
    let manifest = read_retained_desktop_manifest(&root, &route.run_id, &route.attempt).await?;
    let config_root = env
        .get("DSH_PACKAGING_CONFIG_DIR")
        .ok_or_else(|| anyhow!("invalid config root"))?;
    let config = read_desktop_publish_config(config_root, DesktopPublishPreset::Production).await?;
    let approval = website_approval_manifest(&manifest, &config.bucket)?;
    if env.get("DESKTOP_WEBSITE_APPROVAL") != Some(&approval) {
        return Err(anyhow!(
            "website publication: approved build or destination changed"
        ));
    }
    let zone_id = require_desktop_edge_one_zone_id(&config)?;
    let directory = Path::new(&root)
        .parent()
        .unwrap_or(Path::new("/"))
        .join("upload-records")
        .join(format!(
            "website-{}-{}",
            env.get("GITHUB_RUN_ID").unwrap_or(&String::new()),
            route.target
        ));
    dsh_prelude::tokio::fs::create_dir_all(&directory).await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        dsh_prelude::tokio::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700))
            .await?;
    }
    let state_file = directory.join("state.json");
    let mut state = WebsiteJournalState {
        approval: approval.clone(),
        upload: "pending".to_string(),
        upload_confirmed: None,
        purge: None,
        purge_attempt: None,
    };
    match dsh_prelude::tokio::fs::read_to_string(&state_file).await {
        Ok(contents) => state = parse_state(&dsh_prelude::serde_json::from_str(&contents)?)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    if state.approval != approval {
        return Err(anyhow!(
            "website publication: journal belongs to another approved build"
        ));
    }
    if let Some(output) = env.get("GITHUB_OUTPUT").filter(|value| !value.is_empty()) {
        append_line(output, &format!("record={}\n", directory.display())).await?;
    }
    let credentials = read_desktop_upload_credentials(&config).await?;
    let shared_state = Arc::new(Mutex::new(state));
    if mode == WebsitePublishMode::Upload {
        let mut installer: DesktopWebsiteInstaller = prepare_website_installer(
            &retained_desktop_path(&root, &route.run_id, &route.attempt)?,
            &manifest,
            &route,
            env.get("GITHUB_REPOSITORY")
                .map(String::as_str)
                .unwrap_or_default(),
            &config.bucket,
        )
        .await?;
        let artifact_key = installer.plan.artifacts[0].key.clone();
        let installer_public_url = installer.plan.public_url.clone();
        let installer_version = installer.plan.version.clone();
        let lock_root = Path::new(&root)
            .parent()
            .unwrap_or(Path::new("/"))
            .join("publish-locks")
            .to_string_lossy()
            .to_string();
        let outcome = {
            let shared_state = shared_state.clone();
            let state_file = state_file.clone();
            with_desktop_channel_lock(
                &lock_root,
                &format!("{}/{artifact_key}", config.bucket),
                || async move {
                    let state = shared_state.lock().await;
                    let previously_uploaded =
                        state.upload_confirmed == Some(true) || state.upload == "uploaded";
                    drop(state);
                    let transport =
                        desktop_publish_cos_single(&installer.plan, credentials.clone());
                    let mut recorder = UploadRecorder {
                        state: shared_state.clone(),
                        state_file,
                        previously_uploaded,
                    };
                    upload_website_installer(
                        &mut installer,
                        &credentials,
                        &transport,
                        &mut recorder,
                        WebsiteUploadOptions {
                            create_client: None,
                            previously_uploaded,
                        },
                    )
                    .await
                },
            )
            .await?
        };
        let disposition = if outcome == "present" {
            "identical remote bytes and download filename confirmed; skipped"
        } else {
            "uploaded"
        };
        let text = format!(
            "Website installer {disposition}: {}; version {}\n",
            installer_public_url, installer_version
        );
        print!("{text}");
        if let Some(summary) = env
            .get("GITHUB_STEP_SUMMARY")
            .filter(|value| !value.is_empty())
        {
            append_line(summary, &text).await?;
        }
        return Ok(());
    }
    if shared_state.lock().await.upload != "uploaded" {
        return Err(anyhow!(
            "website publication: upload completion is not confirmed; recover the upload job first"
        ));
    }
    let public_url = desktop_website_installer_url(route.target);
    let client = TencentTeoClient::new(credentials.clone());
    let purge_state = shared_state
        .lock()
        .await
        .purge
        .clone()
        .map(DesktopPurgeRecord::from);
    let previous_attempt = shared_state.lock().await.purge_attempt.clone();
    let mut hooks = PurgeHooks {
        state: shared_state.clone(),
        state_file: state_file.clone(),
        attempt: env.get("GITHUB_RUN_ATTEMPT").cloned().unwrap_or_default(),
        public_url: public_url.clone(),
    };
    let result = recover_desktop_purge(
        &DesktopPurgeConfig {
            zone_id,
            public_url: public_url.clone(),
            secret_id: credentials.secret_id,
            secret_key: credentials.secret_key,
        },
        purge_state,
        &client,
        DesktopPurgeRecoveryPolicy {
            interval_ms: 10_000,
            wait_ms: 300_000,
            allow_resubmit: previous_attempt.is_some()
                && previous_attempt.as_deref() != env.get("GITHUB_RUN_ATTEMPT").map(String::as_str),
        },
        &mut hooks,
    )
    .await?;
    let details = format!(
        "{}\nTask: {}\nObserved: {}\n{}\n",
        public_url,
        result.job_id.as_deref().unwrap_or("unknown"),
        result.observed_at.as_deref().unwrap_or("undefined"),
        result.diagnostic.as_deref().unwrap_or("")
    );
    if result.status == DesktopPurgeStatus::Unknown {
        let acceptance = if result.job_id.is_some() {
            "刷新已提交，执行结果未确认"
        } else {
            "刷新提交未确认，可能尚未提交"
        };
        print!(
            "::warning title=官网缓存刷新结果未确认::官网资源已上传；{acceptance}。请核对 EdgeOne 任务记录后人工恢复。\n{details}"
        );
        if let Some(summary) = env
            .get("GITHUB_STEP_SUMMARY")
            .filter(|value| !value.is_empty())
        {
            let existing = match dsh_prelude::tokio::fs::read_to_string(summary).await {
                Ok(existing) => existing,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(error) => return Err(error.into()),
            };
            dsh_prelude::tokio::fs::write(
                summary,
                format!(
                    "# ⚠ 官网资源已上传，缓存刷新结果未确认\n\n{acceptance}\n\n{details}{}",
                    if existing.is_empty() {
                        String::new()
                    } else {
                        format!("\n{existing}")
                    }
                ),
            )
            .await?;
        }
    } else {
        print!("Website cache purge completed\n{details}");
        if let Some(summary) = env
            .get("GITHUB_STEP_SUMMARY")
            .filter(|value| !value.is_empty())
        {
            append_line(
                summary,
                &format!("Website cache purge completed\n\n{details}"),
            )
            .await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_digest_matches_node_json_property_order() {
        let manifest: Value = dsh_prelude::serde_json::from_str(
            r#"{"schemaVersion":1,"source":{"b":2,"a":1},"files":[{"name":"x"}]}"#,
        )
        .unwrap();
        assert_eq!(
            website_approval(&manifest, "bucket-123"),
            "8af5d39eae1210a9338bcebeec169503ffc80463ae655d9f4cf06d37777d7d37"
        );
    }
}
