//! Immutable retained releases, upload reconciliation, rollback, tags, and approval summaries.

use super::common::*;
use dsh_prelude::{
    anyhow::{anyhow, bail},
    async_trait,
    serde::{Deserialize, Serialize},
    serde_json::{self, Value},
};
use std::{
    cmp::Ordering,
    collections::HashSet,
    path::{Path, PathBuf},
};

fn positive_id(value: &str) -> bool {
    !value.is_empty() && !value.starts_with('0') && value.bytes().all(|byte| byte.is_ascii_digit())
}

fn inventory_filename(value: &str) -> bool {
    !value.is_empty()
        && value
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_alphanumeric())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn valid_repository(value: &str) -> bool {
    let valid_part = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'-'))
    };
    value
        .split_once('/')
        .is_some_and(|(owner, name)| valid_part(owner) && valid_part(name) && !name.contains('/'))
}

fn valid_commit(value: &str) -> bool {
    value.len() == 40
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DesktopRetainedSource {
    pub repository: String,
    #[serde(rename = "runId")]
    pub run_id: String,
    pub attempt: String,
    pub commit: String,
    #[serde(rename = "workflowCommit")]
    pub workflow_commit: String,
    #[serde(rename = "sourceRef")]
    pub source_ref: String,
    pub channel: String,
    #[serde(rename = "runnerName")]
    pub runner_name: String,
    pub target: String,
    pub preset: String,
    #[serde(rename = "productVersion")]
    pub product_version: String,
    pub version: String,
    #[serde(rename = "testReleaseId")]
    pub test_release_id: Option<String>,
    #[serde(rename = "publishRequested", skip_serializing_if = "Option::is_none")]
    pub publish_requested: Option<bool>,
    pub qualification: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DesktopRetainedFile {
    pub name: String,
    pub size: u64,
    pub sha512: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DesktopRetainedManifest {
    #[serde(rename = "schemaVersion")]
    pub schema_version: u32,
    pub source: DesktopRetainedSource,
    pub files: Vec<DesktopRetainedFile>,
}

pub fn validate_retained_source(source: &DesktopRetainedSource) -> Result<()> {
    if !valid_repository(&source.repository)
        || !positive_id(&source.run_id)
        || !positive_id(&source.attempt)
        || !valid_commit(&source.commit)
        || !valid_commit(&source.workflow_commit)
        || source.source_ref.is_empty()
        || !matches!(source.channel.as_str(), "nightly" | "stable")
        || source.runner_name.is_empty()
        || !matches!(source.target.as_str(), "mac-arm64" | "mac-x64" | "win-x64")
        || !matches!(source.preset.as_str(), "test" | "production")
        || source.product_version.is_empty()
        || source.version.is_empty()
        || !matches!(
            source.qualification.as_str(),
            "signed" | "notarized" | "unsigned" | "unnotarized"
        )
    {
        bail!("desktop release store: invalid source identity");
    }
    if source.preset == "test" {
        if source.test_release_id.as_deref().is_some_and(|id| {
            id.len() != 32
                || !id
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        }) {
            bail!("desktop release store: invalid source identity");
        }
    } else if !(source.source_ref == "master"
        || (source.source_ref.starts_with("dsh-v")
            && source.source_ref[5..]
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-'))))
    {
        bail!("desktop release store: invalid source identity");
    }
    Ok(())
}

pub fn validate_retained_manifest(manifest: &DesktopRetainedManifest) -> Result<()> {
    validate_retained_source(&manifest.source)?;
    if manifest.schema_version != 1 || manifest.files.is_empty() {
        bail!("desktop release store: invalid manifest");
    }
    for file in &manifest.files {
        if !inventory_filename(&file.name)
            || file.size == 0
            || file.sha512.len() != 88
            || !file.sha512.ends_with("==")
            || !file.sha512[..86]
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/'))
        {
            bail!("desktop release store: invalid manifest");
        }
    }
    Ok(())
}

pub fn retained_desktop_path(
    root: impl AsRef<Path>,
    run_id: &str,
    attempt: &str,
) -> Result<PathBuf> {
    let root = root.as_ref();
    if !root.is_absolute() {
        bail!("desktop release store: root must be absolute");
    }
    if !positive_id(run_id) || !positive_id(attempt) {
        bail!("desktop release store: invalid attempt identity");
    }
    Ok(root.join(run_id).join(attempt))
}

async fn fingerprint(path: &Path) -> Result<(u64, String)> {
    let metadata = dsh_prelude::tokio::fs::symlink_metadata(path).await?;
    if !metadata.is_file() || metadata.file_type().is_symlink() {
        bail!("desktop release store: expected a regular file");
    }
    let bytes = dsh_prelude::tokio::fs::read(path).await?;
    if bytes.is_empty() {
        bail!("desktop release store: empty artifact");
    }
    Ok((bytes.len() as u64, sha512_base64(&bytes)))
}

async fn real_directory(path: &Path) -> Result<PathBuf> {
    let metadata = dsh_prelude::tokio::fs::symlink_metadata(path).await?;
    if !metadata.is_dir() || metadata.file_type().is_symlink() {
        bail!("desktop release store: expected a real directory");
    }
    Ok(dsh_prelude::tokio::fs::canonicalize(path).await?)
}

pub async fn retain_desktop_release(
    root: impl AsRef<Path>,
    source: DesktopRetainedSource,
    paths: &[impl AsRef<Path>],
) -> Result<PathBuf> {
    validate_retained_source(&source)?;
    let root = root.as_ref();
    let destination = retained_desktop_path(root, &source.run_id, &source.attempt)?;
    let names: Vec<String> = paths
        .iter()
        .map(|path| {
            path.as_ref()
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        })
        .collect();
    if names.is_empty()
        || names.iter().any(|name| !inventory_filename(name))
        || names.iter().collect::<HashSet<_>>().len() != names.len()
    {
        bail!("desktop release store: empty or duplicate file inventory");
    }
    dsh_prelude::tokio::fs::create_dir_all(root).await?;
    real_directory(root).await?;
    let parent = root.join(&source.run_id);
    dsh_prelude::tokio::fs::create_dir_all(&parent).await?;
    real_directory(&parent).await?;
    let claim = parent.join(format!("{}.lock", source.attempt));
    dsh_prelude::tokio::fs::create_dir(&claim).await?;
    let mut staging =
        Some(parent.join(format!(".retaining-{}", dsh_prelude::uuid::Uuid::new_v4())));
    dsh_prelude::tokio::fs::create_dir(staging.as_ref().unwrap()).await?;
    let result = async {
        if dsh_prelude::tokio::fs::symlink_metadata(&destination)
            .await
            .is_ok()
        {
            bail!("desktop release store: attempt already exists");
        }
        let mut files = Vec::new();
        for (path, name) in paths.iter().zip(names) {
            if name == "manifest.json" {
                bail!("desktop release store: manifest filename is reserved");
            }
            let before = fingerprint(path.as_ref()).await?;
            let copied = staging.as_ref().unwrap().join(&name);
            dsh_prelude::tokio::fs::copy(path.as_ref(), &copied).await?;
            let after = fingerprint(&copied).await?;
            if before != after {
                bail!("desktop release store: source changed during retention");
            }
            files.push(DesktopRetainedFile {
                name,
                size: after.0,
                sha512: after.1,
            });
        }
        let manifest = DesktopRetainedManifest {
            schema_version: 1,
            source: source.clone(),
            files,
        };
        validate_retained_manifest(&manifest)?;
        write_exclusive(
            staging.as_ref().unwrap().join("manifest.json"),
            &format!("{}\n", serde_json::to_string_pretty(&manifest)?),
        )
        .await?;
        dsh_prelude::tokio::fs::rename(staging.as_ref().unwrap(), &destination).await?;
        staging = None;
        Ok(destination.clone())
    }
    .await;
    if let Some(staging) = staging {
        let _ = dsh_prelude::tokio::fs::remove_dir_all(staging).await;
    }
    let _ = dsh_prelude::tokio::fs::remove_dir_all(claim).await;
    result
}

pub async fn read_retained_desktop_manifest(
    root: impl AsRef<Path>,
    run_id: &str,
    attempt: &str,
) -> Result<DesktopRetainedManifest> {
    let root = root.as_ref();
    let path = retained_desktop_path(root, run_id, attempt)?;
    real_directory(root).await?;
    real_directory(&root.join(run_id)).await?;
    real_directory(&path).await?;
    let manifest_path = path.join("manifest.json");
    if !is_regular_not_link(&manifest_path) {
        bail!("desktop release store: invalid manifest file");
    }
    let manifest: DesktopRetainedManifest =
        serde_json::from_str(&dsh_prelude::tokio::fs::read_to_string(manifest_path).await?)?;
    validate_retained_manifest(&manifest)?;
    if manifest.source.run_id != run_id || manifest.source.attempt != attempt {
        bail!("desktop release store: attempt identity mismatch");
    }
    if manifest
        .files
        .iter()
        .map(|file| &file.name)
        .collect::<HashSet<_>>()
        .len()
        != manifest.files.len()
    {
        bail!("desktop release store: duplicate file inventory");
    }
    Ok(manifest)
}

pub async fn verify_retained_desktop_release(
    root: impl AsRef<Path>,
    run_id: &str,
    attempt: &str,
) -> Result<DesktopRetainedManifest> {
    let root = root.as_ref();
    let manifest = read_retained_desktop_manifest(root, run_id, attempt).await?;
    let path = retained_desktop_path(root, run_id, attempt)?;
    for file in &manifest.files {
        let current = fingerprint(&path.join(&file.name)).await?;
        if current != (file.size, file.sha512.clone()) {
            bail!("desktop release store: changed file {}", file.name);
        }
    }
    Ok(manifest)
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DesktopUploadArtifact {
    pub path: String,
    pub filename: String,
    pub key: String,
    #[serde(rename = "contentType")]
    pub content_type: String,
    #[serde(rename = "contentDisposition", skip_serializing_if = "Option::is_none")]
    pub content_disposition: Option<String>,
    #[serde(rename = "channelMetadata")]
    pub channel_metadata: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contents: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DesktopUploadPlan {
    pub environment: String,
    pub target: String,
    pub version: String,
    #[serde(rename = "publicUrl")]
    pub public_url: String,
    pub bucket: String,
    #[serde(rename = "secretIdEnvName")]
    pub secret_id_env_name: String,
    #[serde(rename = "secretKeyEnvName")]
    pub secret_key_env_name: String,
    pub artifacts: Vec<DesktopUploadArtifact>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dirty: Option<bool>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopObjectDigest {
    pub size: u64,
    pub sha512: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopRemoteObject {
    pub size: u64,
    pub sha512: String,
    pub contents: Option<String>,
    pub content_disposition: Option<String>,
}

impl DesktopObjectDigest {
    pub fn matches_remote(&self, remote: &DesktopRemoteObject) -> bool {
        self.size == remote.size && self.sha512 == remote.sha512
    }
}

pub async fn desktop_artifact_digest(
    artifact: &DesktopUploadArtifact,
) -> Result<DesktopObjectDigest> {
    if let Some(contents) = &artifact.contents {
        return Ok(DesktopObjectDigest {
            size: contents.len() as u64,
            sha512: sha512_base64(contents.as_bytes()),
        });
    }
    let bytes = dsh_prelude::tokio::fs::read(&artifact.path).await?;
    Ok(DesktopObjectDigest {
        size: bytes.len() as u64,
        sha512: sha512_base64(&bytes),
    })
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(tag = "type")]
pub enum DesktopPublishEvent {
    #[serde(rename = "object-present")]
    ObjectPresent { key: String },
    #[serde(rename = "put-intent")]
    PutIntent {
        key: String,
        before: Option<String>,
        after: Option<String>,
    },
    #[serde(rename = "put-verified")]
    PutVerified { key: String },
    #[serde(rename = "feeds-complete")]
    FeedsComplete,
    #[serde(rename = "tag-pending")]
    TagPending,
    #[serde(rename = "complete")]
    Complete,
    #[serde(rename = "failed")]
    Failed { failure: Value },
}

#[async_trait]
pub trait DesktopPublishTransport: Send + Sync {
    async fn read(&self, key: &str, channel: bool) -> Result<Option<DesktopRemoteObject>>;
    async fn put(
        &self,
        artifact: &DesktopUploadArtifact,
        digest: &DesktopObjectDigest,
        forbid_overwrite: bool,
    ) -> Result<()>;
}

#[async_trait]
pub trait DesktopPublishEventSink: Send + Sync {
    async fn record(&mut self, event: DesktopPublishEvent) -> Result<()>;
}

#[derive(Debug)]
pub struct DesktopPublishError {
    pub code: &'static str,
    pub message: String,
}

impl std::fmt::Display for DesktopPublishError {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output.write_str(&self.message)
    }
}

impl std::error::Error for DesktopPublishError {}

fn publish_error(code: &'static str, message: impl Into<String>) -> dsh_prelude::anyhow::Error {
    anyhow!(DesktopPublishError {
        code,
        message: message.into()
    })
}

fn feed_version(contents: &str, remote: bool) -> Result<String> {
    let version = yaml_scalar(contents, "version").filter(|version| valid_semver(version));
    version.ok_or_else(|| {
        publish_error(
            if remote {
                "verification-failed"
            } else {
                "invalid-plan"
            },
            format!(
                "desktop publish: invalid {} channel version",
                if remote { "remote" } else { "planned" }
            ),
        )
    })
}

fn same_digest(left: Option<&DesktopRemoteObject>, right: &DesktopObjectDigest) -> bool {
    left.is_some_and(|remote| remote.size == right.size && remote.sha512 == right.sha512)
}

pub async fn publish_desktop_release(
    plan: &DesktopUploadPlan,
    transport: &dyn DesktopPublishTransport,
    sink: &mut dyn DesktopPublishEventSink,
    tag: Option<
        &(dyn Fn() -> dsh_prelude::futures::future::BoxFuture<'static, Result<()>> + Send + Sync),
    >,
) -> Result<String> {
    let files: Vec<_> = plan
        .artifacts
        .iter()
        .filter(|file| !file.channel_metadata)
        .collect();
    let feeds: Vec<_> = plan
        .artifacts
        .iter()
        .filter(|file| file.channel_metadata)
        .collect();
    if files.is_empty()
        || feeds.is_empty()
        || plan
            .artifacts
            .iter()
            .map(|file| &file.key)
            .collect::<HashSet<_>>()
            .len()
            != plan.artifacts.len()
    {
        return Err(publish_error(
            "invalid-plan",
            "desktop publish: complete files and update feeds are required",
        ));
    }
    if plan.environment == "production"
        && (plan
            .commit
            .as_deref()
            .is_none_or(|commit| !valid_commit(commit))
            || plan.dirty != Some(false))
    {
        return Err(publish_error(
            "invalid-plan",
            "desktop publish: production requires a clean packaged commit",
        ));
    }
    let mut snapshots = std::collections::HashMap::new();
    for feed in &feeds {
        let Some(contents) = &feed.contents else {
            return Err(publish_error(
                "invalid-plan",
                "desktop publish: channel version differs from package",
            ));
        };
        if feed_version(contents, false)? != plan.version {
            return Err(publish_error(
                "invalid-plan",
                "desktop publish: channel version differs from package",
            ));
        }
        let remote = transport.read(&feed.key, true).await?;
        if let Some(remote) = &remote {
            let Some(remote_contents) = &remote.contents else {
                return Err(publish_error(
                    "verification-failed",
                    "desktop publish: channel bytes were not returned",
                ));
            };
            let remote_version = feed_version(remote_contents, true)?;
            if compare_semver(&remote_version, &plan.version) == Some(Ordering::Greater) {
                return Err(publish_error(
                    "superseded",
                    "desktop publish: a newer version already owns this channel",
                ));
            }
            if remote_version == plan.version
                && !same_digest(Some(remote), &desktop_artifact_digest(feed).await?)
            {
                return Err(publish_error(
                    "conflict",
                    "desktop publish: same version has different channel metadata",
                ));
            }
        }
        snapshots.insert(feed.key.clone(), remote);
    }
    for artifact in files.into_iter().chain(feeds) {
        let digest = desktop_artifact_digest(artifact).await?;
        let remote = transport
            .read(&artifact.key, artifact.channel_metadata)
            .await?;
        if same_digest(remote.as_ref(), &digest) {
            sink.record(DesktopPublishEvent::ObjectPresent {
                key: artifact.key.clone(),
            })
            .await?;
            continue;
        }
        if !artifact.channel_metadata && remote.is_some() {
            return Err(publish_error(
                "conflict",
                format!("desktop publish: object differs: {}", artifact.key),
            ));
        }
        if artifact.channel_metadata {
            let snapshot = snapshots
                .get(&artifact.key)
                .and_then(|value| value.as_ref());
            let changed = match (&remote, snapshot) {
                (None, None) => false,
                (Some(a), Some(b)) => a != b,
                _ => true,
            };
            if changed {
                return Err(publish_error(
                    "remote-changed",
                    "desktop publish: channel changed after preflight; inspect before retrying",
                ));
            }
        }
        sink.record(DesktopPublishEvent::PutIntent {
            key: artifact.key.clone(),
            before: if artifact.channel_metadata {
                remote
                    .as_ref()
                    .and_then(|remote| remote.contents.clone())
                    .or(Some(String::new()))
            } else {
                None
            },
            after: if artifact.channel_metadata {
                artifact.contents.clone()
            } else {
                None
            },
        })
        .await?;
        transport
            .put(artifact, &digest, !artifact.channel_metadata)
            .await?;
        let actual = transport
            .read(&artifact.key, artifact.channel_metadata)
            .await?;
        if !same_digest(actual.as_ref(), &digest) {
            return Err(publish_error(
                "verification-failed",
                format!("desktop publish: remote bytes differ: {}", artifact.key),
            ));
        }
        sink.record(DesktopPublishEvent::PutVerified {
            key: artifact.key.clone(),
        })
        .await?;
    }
    sink.record(DesktopPublishEvent::FeedsComplete).await?;
    if plan.environment == "production" {
        if let Some(tag) = tag {
            if tag().await.is_err() {
                sink.record(DesktopPublishEvent::TagPending).await?;
                return Ok("published-tag-pending".to_owned());
            }
        }
    }
    sink.record(DesktopPublishEvent::Complete).await?;
    Ok("complete".to_owned())
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DesktopRollbackFeed {
    pub key: String,
    pub before: String,
    pub after: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DesktopRollbackResult {
    pub status: String,
    pub feeds: Vec<DesktopRollbackFeed>,
}

pub async fn rollback_desktop_channel(
    plan: &DesktopUploadPlan,
    expected_version: &str,
    execute: bool,
    transport: &dyn DesktopPublishTransport,
    sink: &mut dyn DesktopPublishEventSink,
) -> Result<DesktopRollbackResult> {
    let files: Vec<_> = plan
        .artifacts
        .iter()
        .filter(|file| !file.channel_metadata)
        .collect();
    let feeds: Vec<_> = plan
        .artifacts
        .iter()
        .filter(|file| file.channel_metadata)
        .collect();
    if files.is_empty() || feeds.is_empty() {
        bail!("desktop rollback: a complete historical release is required");
    }
    for file in files {
        let digest = desktop_artifact_digest(file).await?;
        if !same_digest(transport.read(&file.key, false).await?.as_ref(), &digest) {
            bail!(
                "desktop rollback: historical object is missing or different: {}",
                file.key
            );
        }
    }
    struct Change {
        key: String,
        before: String,
        after: String,
        observed: DesktopRemoteObject,
        artifact: DesktopUploadArtifact,
    }
    let mut changes = Vec::new();
    for feed in feeds {
        let before = transport.read(&feed.key, true).await?;
        let (Some(before), Some(contents)) = (before, feed.contents.clone()) else {
            bail!("desktop rollback: channel YAML is unavailable");
        };
        if same_digest(Some(&before), &desktop_artifact_digest(feed).await?) {
            sink.record(DesktopPublishEvent::ObjectPresent {
                key: feed.key.clone(),
            })
            .await?;
            continue;
        }
        let current = yaml_scalar(&before.contents.clone().unwrap_or_default(), "version")
            .ok_or_else(|| anyhow!("desktop rollback: channel YAML is unavailable"))?;
        if current != expected_version {
            bail!("desktop rollback: current version differs from the expected version");
        }
        changes.push(Change {
            key: feed.key.clone(),
            before: before.contents.clone().unwrap_or_default(),
            after: contents,
            observed: before,
            artifact: feed.clone(),
        });
    }
    if execute {
        for change in &changes {
            let now = transport.read(&change.key, true).await?;
            if now.as_ref() != Some(&change.observed) {
                bail!("desktop rollback: channel changed after preview");
            }
            sink.record(DesktopPublishEvent::PutIntent {
                key: change.key.clone(),
                before: Some(change.before.clone()),
                after: Some(change.after.clone()),
            })
            .await?;
            let digest = desktop_artifact_digest(&change.artifact).await?;
            transport.put(&change.artifact, &digest, false).await?;
            if !same_digest(transport.read(&change.key, true).await?.as_ref(), &digest) {
                bail!("desktop rollback: restored channel could not be verified");
            }
            sink.record(DesktopPublishEvent::PutVerified {
                key: change.key.clone(),
            })
            .await?;
        }
        sink.record(DesktopPublishEvent::Complete).await?;
    }
    Ok(DesktopRollbackResult {
        status: if execute { "complete" } else { "preview" }.to_owned(),
        feeds: changes
            .into_iter()
            .map(|change| DesktopRollbackFeed {
                key: change.key,
                before: change.before,
                after: change.after,
            })
            .collect(),
    })
}

pub fn desktop_release_tag(version: &str) -> String {
    format!("desktop-v{version}")
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DesktopReleaseTagResult {
    pub tag: String,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub recovery: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

pub fn tag_desktop_release(
    version: &str,
    commit: &str,
    repository_root: impl AsRef<Path>,
    remote: Option<&str>,
) -> DesktopReleaseTagResult {
    let tag = desktop_release_tag(version);
    let remote = remote.unwrap_or("origin");
    let root = repository_root.as_ref();
    let create = format!("git tag {tag} {commit}");
    let push = format!("git push {remote} {tag}");
    let mut tagged = false;
    let run = |args: &[&str]| {
        command_stdout("git", args, Some(root)).map(|output| output.trim().to_owned())
    };
    let result = (|| -> Result<&'static str> {
        if !run(&["tag", "--list", &tag])?.is_empty() {
            let named = run(&["rev-list", "-n", "1", &tag])?;
            if named != commit {
                return Ok("mismatch");
            }
            tagged = true;
            run(&["push", remote, &tag])?;
            return Ok("present");
        }
        run(&["tag", &tag, commit])?;
        tagged = true;
        run(&["push", remote, &tag])?;
        Ok("created")
    })();
    match result {
        Ok("mismatch") => {
            let named = run(&["rev-list", "-n", "1", &tag]).unwrap_or_default();
            DesktopReleaseTagResult {
                tag: tag.clone(),
                status: "failed".to_owned(),
                recovery: None,
                detail: Some(format!(
                    "{tag} already names {named}, not the uploaded commit {commit}"
                )),
            }
        }
        Ok(status) => DesktopReleaseTagResult {
            tag,
            status: status.to_owned(),
            recovery: None,
            detail: None,
        },
        Err(error) => DesktopReleaseTagResult {
            tag,
            status: "failed".to_owned(),
            recovery: Some(if tagged {
                vec![push]
            } else {
                vec![create, push]
            }),
            detail: Some(error.to_string()),
        },
    }
}

#[derive(Clone, Debug)]
pub struct GitHubResponse {
    pub status: u16,
    pub body: String,
    pub request_id: Option<String>,
}

#[async_trait]
pub trait GitHubRequest: Send + Sync {
    async fn request(
        &self,
        method: &str,
        url: &str,
        authorization: &str,
        body: Option<String>,
    ) -> Result<GitHubResponse>;
}

fn validate_tag_ref_json(body: &str, commit: &str) -> Result<()> {
    let value: Value = serde_json::from_str(body)?;
    let object = value
        .get("object")
        .and_then(Value::as_object)
        .ok_or_else(|| anyhow!("desktop tag: cannot verify tag"))?;
    let kind = object.get("type").and_then(Value::as_str).unwrap_or("");
    let sha = object.get("sha").and_then(Value::as_str).unwrap_or("");
    if !valid_commit(sha) {
        bail!("desktop tag: cannot verify tag");
    }
    if kind != "commit" {
        bail!(
            "desktop tag: existing ref is not a lightweight commit tag; inspect it manually, refusing to replace it"
        );
    }
    if sha != commit {
        bail!("desktop tag: existing tag points to another commit; refusing to move it");
    }
    Ok(())
}

pub async fn publish_desktop_tag_with(
    repository: &str,
    version: &str,
    commit: &str,
    installation_token: &str,
    request: &dyn GitHubRequest,
) -> Result<&'static str> {
    if !valid_repository(repository) || !valid_semver(version) || !valid_commit(commit) {
        bail!("desktop tag: invalid repository, version or packaged commit");
    }
    if installation_token.trim().is_empty() {
        bail!("desktop tag: GitHub App installation token is required");
    }
    let tag = desktop_release_tag(version);
    let base = format!("https://api.github.com/repos/{repository}/git");
    let encoded_tag = tag.replace('/', "%2F");
    let get_url = format!("{base}/ref/tags/{encoded_tag}");
    let existing = request
        .request("GET", &get_url, installation_token, None)
        .await?;
    if existing.status != 404 {
        if !(200..300).contains(&existing.status) {
            bail!("desktop tag: cannot verify tag (HTTP {})", existing.status);
        }
        validate_tag_ref_json(&existing.body, commit)?;
        return Ok("present");
    }
    let response = request
        .request(
            "POST",
            &format!("{base}/refs"),
            installation_token,
            Some(serde_json::to_string(
                &serde_json::json!({"ref": format!("refs/tags/{tag}"), "sha": commit}),
            )?),
        )
        .await?;
    if response.status == 201 {
        validate_tag_ref_json(&response.body, commit)?;
        return Ok("created");
    }
    let identity = response
        .request_id
        .filter(|id| {
            !id.is_empty()
                && id.len() <= 128
                && id
                    .bytes()
                    .all(|byte| byte.is_ascii_hexdigit() || byte == b':')
        })
        .map(|id| format!("; GitHub request {id}"))
        .unwrap_or_default();
    let failure = format!(
        "desktop tag: creation failed (HTTP {}{identity})",
        response.status
    );
    if response.status == 422 {
        let detail: Value = serde_json::from_str(&response.body).unwrap_or(Value::Null);
        let rules_rejected = detail
            .get("message")
            .and_then(Value::as_str)
            .is_some_and(|message| message.starts_with("Repository rule violations found"));
        let guidance = if rules_rejected {
            "repository rules rejected tag creation; inspect the matching tag rulesets"
        } else {
            "inspect repository rule insights and App permissions before retrying"
        };
        let reconciled = request
            .request("GET", &get_url, installation_token, None)
            .await
            .map_err(|cause| {
                anyhow!("{failure}; follow-up tag lookup failed; {guidance}: {cause}")
            })?;
        if !(200..300).contains(&reconciled.status) {
            bail!(
                "{failure}; follow-up tag lookup returned HTTP {}; {guidance}",
                reconciled.status
            );
        }
        validate_tag_ref_json(&reconciled.body, commit)
            .map_err(|cause| anyhow!("{failure}; follow-up tag verification failed; inspect the existing tag before retrying: {cause}"))?;
        return Ok("present");
    }
    Err(anyhow!("{failure}; reconcile the tag before retrying"))
}

fn markdown_text(value: &str) -> String {
    html_markdown_escape(value)
}

fn markdown_code(value: &str) -> String {
    format!("<code>{}</code>", markdown_text(value))
}

fn markdown_row(label: &str, value: &str) -> String {
    format!("| {label} | {value} |")
}

fn encode_uri_component(value: &str) -> String {
    let mut output = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            )
        {
            output.push(byte as char);
        } else {
            output.push_str(&format!("%{byte:02X}"));
        }
    }
    output
}

fn markdown_link(url: &str, label: Option<&str>) -> String {
    format!(
        "<a href=\"{}\">{}</a>",
        markdown_text(url),
        markdown_text(label.unwrap_or(url))
    )
}

pub async fn desktop_publication_summary(
    source: &DesktopRetainedSource,
    plan: &DesktopUploadPlan,
    approval: &str,
    upload_website: bool,
) -> Result<String> {
    let parsed = url::Url::parse(&plan.public_url)?;
    let origin = parsed.origin().ascii_serialization();
    let url_for = |key: &str| {
        format!(
            "{}/{}",
            origin,
            key.split('/')
                .map(encode_uri_component)
                .collect::<Vec<_>>()
                .join("/")
        )
    };
    let mut files = Vec::new();
    for file in &plan.artifacts {
        let digest = desktop_artifact_digest(file).await?;
        let bytes = if let Some(contents) = &file.contents {
            contents.as_bytes().to_vec()
        } else {
            dsh_prelude::tokio::fs::read(&file.path).await?
        };
        files.push(markdown_row(
            &markdown_link(&url_for(&file.key), Some(&file.filename)),
            &format!(
                "{} 字节 | {}",
                digest.size,
                markdown_code(&sha256_hex(&bytes))
            ),
        ));
    }
    let installer_extension = if plan.target == "win-x64" {
        ".exe"
    } else {
        ".dmg"
    };
    let installers: Vec<_> = plan
        .artifacts
        .iter()
        .filter(|file| !file.channel_metadata && file.filename.ends_with(installer_extension))
        .collect();
    let feeds: Vec<_> = plan
        .artifacts
        .iter()
        .filter(|file| file.channel_metadata)
        .collect();
    let run_url = format!(
        "https://github.com/{}/actions/runs/{}/attempts/{}",
        source.repository, source.run_id, source.attempt
    );
    let environment = if plan.environment == "test" {
        "desktop-test"
    } else {
        "desktop-production"
    };
    let tag = if plan.environment == "production" {
        markdown_code(&desktop_release_tag(&plan.version))
    } else {
        "不创建（test 环境）".to_owned()
    };
    let mut lines = vec![
        String::new(),
        "## 发布前确认".to_owned(),
        String::new(),
        format!(
            "核对以下信息后，点击 **Review deployments**，选择 {} 并点击 **Approve and deploy**；信息有误请点击 **Reject**。",
            markdown_code(environment)
        ),
        String::new(),
        "| 项目 | 发布信息 |".to_owned(),
        "| --- | --- |".to_owned(),
        markdown_row("发布环境", &markdown_code(&plan.environment)),
        markdown_row("版本号", &markdown_code(&plan.version)),
        markdown_row("升级通道", &markdown_code(&source.channel)),
    ];
    for feed in &feeds {
        let percentage = feed
            .contents
            .as_deref()
            .and_then(|contents| yaml_scalar(contents, "stagingPercentage"));
        lines.push(markdown_row(
            "更新灰度比例",
            &percentage.map_or_else(|| "全量（未设置）".to_owned(), |value| format!("{value}%")),
        ));
    }
    lines.push(markdown_row("平台", &markdown_code(&plan.target)));
    if plan.environment == "test" {
        lines.push(markdown_row(
            "测试 release ID",
            &format!("{}<br>测试下载路径的随机前缀，用于降低地址被猜到的可能性；连续升级测试需使用相同值。", markdown_code(source.test_release_id.as_deref().unwrap_or(""))),
        ));
    }
    lines.push(markdown_row(
        "下载地址预览",
        &format!(
            "{}<br>发布后的目标地址，审批前不保证可下载。",
            installers
                .iter()
                .map(|file| markdown_link(&url_for(&file.key), None))
                .collect::<Vec<_>>()
                .join("<br>")
        ),
    ));
    lines.push(markdown_row(
        "升级 YAML",
        &format!(
            "{}<br>本次发布将更新此文件；审批前可能不存在或仍指向旧版本。",
            feeds
                .iter()
                .map(|file| markdown_link(&url_for(&file.key), None))
                .collect::<Vec<_>>()
                .join("<br>")
        ),
    ));
    lines.push(markdown_row(
        "打包来源",
        &format!(
            "{}<br>源码：{}<br>打包机器：{}",
            markdown_link(
                &run_url,
                Some(&format!(
                    "查看打包运行 #{} · 第 {} 次尝试",
                    source.run_id, source.attempt
                ))
            ),
            markdown_code(&format!("{} @ {}", source.source_ref, source.commit)),
            markdown_code(&source.runner_name)
        ),
    ));
    lines.push(markdown_row(
        "签名与公证",
        if plan.target == "win-x64" {
            "EXE 签名校验通过"
        } else {
            "DMG 校验通过<br>ZIP 内应用校验通过"
        },
    ));
    if upload_website && plan.environment == "production" {
        lines.push(markdown_row(
            "官网固定安装包",
            &format!(
                "{}<br>替换为版本 {}；已有安装包会被替换，无防降级保护；官网上传与刷新在后续 job 中执行，可能需另行审批。",
                markdown_link(&desktop_website_installer_url(DesktopTargetName::parse(&plan.target)?)?, None),
                markdown_code(&plan.version)
            ),
        ));
    }
    lines.extend([
        markdown_row("Git tag", &tag),
        String::new(),
        "### 批准后将执行".to_owned(),
        String::new(),
        "1. 重新校验产物与发布目标；若与审批摘要不一致则停止。".to_owned(),
        "2. 上传缺少的文件，跳过内容一致的已有文件；发现内容冲突则停止。".to_owned(),
        "3. 更新上述升级 YAML，并保存发布记录。".to_owned(),
    ]);
    if plan.environment == "production" {
        lines.push(
            "4. 为实际打包提交创建上述 Git tag；若 tag 创建失败，记录“已发布，待补 tag”。"
                .to_owned(),
        );
    }
    lines.push(String::new());
    if plan.environment == "test" {
        lines.push("**本次只发布 test，不修改 production。**".to_owned());
        lines.push(String::new());
    }
    lines.extend([
        "<details>".to_owned(),
        "<summary>技术详情与文件清单</summary>".to_owned(),
        String::new(),
        format!("COS 存储桶：{}", markdown_code(&plan.bucket)),
        String::new(),
    ]);
    if plan.environment == "test" {
        lines.push("release ID 取自原打包产物清单。打包时优先使用表单 `test_release_id`；留空则使用机器 `presets/test.env` 中的 `DOWNLOAD_TEST_RELEASE_ID`。发布时不重新选择。".to_owned());
        lines.push(String::new());
    }
    lines.extend([
        format!("审批摘要 SHA-256：{}", markdown_code(approval)),
        String::new(),
        format!(
            "共 {} 个文件；大小及 SHA-256 对应实际上传字节，包括更新后的 YAML 内容。",
            plan.artifacts.len()
        ),
        String::new(),
        "| 文件 | 大小 | SHA-256 |".to_owned(),
        "| --- | --- | --- |".to_owned(),
    ]);
    lines.extend(files);
    lines.extend([
        String::new(),
        "</details>".to_owned(),
        String::new(),
        "若仓库为公开仓库，此摘要中的下载路径及 test 发布的 release ID 也会公开。随机前缀不能替代访问鉴权。".to_owned(),
        String::new(),
    ]);
    Ok(lines.join("\n"))
}
