use std::path::Path;

use dsh_prelude::anyhow::{Result, anyhow};
use dsh_prelude::async_trait;

use crate::units::u017a::env::{desktop_update_metadata_filename, resolve_desktop_upload_config};
use crate::units::u017a::hash::sha512_base64;
use crate::units::u017a::publish::{DesktopPublishTransport, desktop_artifact_digest};
use crate::units::u017a::types::{
    DesktopAutoUpdateTarget, DesktopPublishEvent, DesktopPublishEventType, DesktopRemoteObject,
    DesktopRetainedManifest, DesktopRolloutPlan, DesktopSingleUploadPlan, DesktopUploadArtifact,
    Environment,
};
use crate::units::u017a::yaml_meta::{
    dump_yaml, metadata_file_size, metadata_file_string, metadata_optional_string,
    metadata_percentage, metadata_version, parse_update_metadata, replace_file_url,
    set_staging_percentage, without_staging_percentage,
};

#[derive(Clone, Debug, PartialEq)]
pub struct DesktopVerifiedRolloutFeed {
    pub metadata: dsh_prelude::yaml_rust2::yaml::Yaml,
    pub percentage: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopRolloutResult {
    pub before: i64,
    pub after: i64,
}

/// COS transport and durable audit sink; no binary reads or writes are issued.
#[async_trait]
pub trait DesktopRolloutOperations: Send {
    fn transport(&self) -> &dyn DesktopPublishTransport;
    async fn record(&mut self, event: DesktopPublishEvent) -> Result<()>;
}

/// Read only the retained update YAML and bind it to its manifest and upload destination.
pub async fn prepare_desktop_rollout(
    directory: &str,
    manifest: &DesktopRetainedManifest,
    environment: &Environment,
) -> Result<DesktopRolloutPlan> {
    let source = &manifest.source;
    let windows = source.target == DesktopAutoUpdateTarget::WinX64;
    let platform = if windows { "win32" } else { "darwin" };
    let arch = if source.target == DesktopAutoUpdateTarget::MacArm64 {
        "arm64"
    } else {
        "x64"
    };
    let mut update_environment = environment.clone();
    update_environment.insert(
        "DSH_DESKTOP_UPDATE_CHANNEL".to_string(),
        source.channel.as_str().to_string(),
    );
    let update = resolve_desktop_upload_config(&update_environment, platform, arch)?;
    if update.environment != source.preset {
        return Err(anyhow!(
            "desktop rollout: environment differs from original package"
        ));
    }
    let filename = desktop_update_metadata_filename(&source.version, platform, source.channel)?;
    let Some(item) = manifest.files.iter().find(|file| file.name == filename) else {
        return Err(anyhow!(
            "desktop rollout: manifest has no update metadata {filename}"
        ));
    };
    let contents =
        dsh_prelude::tokio::fs::read_to_string(Path::new(directory).join(&filename)).await?;
    if item.size != contents.len() as u64 || item.sha512 != sha512_base64(contents.as_bytes()) {
        return Err(anyhow!(
            "desktop rollout: retained update metadata differs from manifest"
        ));
    }
    let parsed = parse_update_metadata(&contents)?;
    let payload = format!(
        "deepseek-harness-{}-{}.{}",
        source.version,
        source.target,
        if windows { "exe" } else { "zip" }
    );
    let file = manifest.files.iter().find(|entry| entry.name == payload);
    let entry_url = metadata_file_string(&parsed, "url");
    let entry_sha = metadata_file_string(&parsed, "sha512");
    let entry_size = metadata_file_size(&parsed);
    let matches = metadata_version(&parsed) == Some(source.version.as_str())
        && entry_url == Some(payload.as_str())
        && file.is_some()
        && file.is_some_and(|file| {
            entry_size == Some(file.size as i64) && entry_sha == Some(file.sha512.as_str())
        })
        && metadata_optional_string(&parsed, "path").is_none_or(|path| path == payload)
        && metadata_optional_string(&parsed, "sha512")
            .is_none_or(|sha| file.is_some_and(|file| sha == file.sha512));
    if !matches {
        return Err(anyhow!(
            "desktop rollout: update metadata does not identify the retained payload"
        ));
    }
    let url = format!("{}/{}/{}", update.origin, update.binary_key_prefix, payload);
    let has_path = metadata_optional_string(&parsed, "path").is_some();
    let expected_yaml = replace_file_url(&parsed, &url, has_path);
    let expected = dump_yaml(&expected_yaml);
    Ok(DesktopRolloutPlan {
        expected: expected.clone(),
        upload: DesktopSingleUploadPlan {
            environment: source.preset,
            target: source.target,
            version: source.version.clone(),
            commit: Some(source.commit.clone()),
            dirty: Some(false),
            public_url: update.public_url,
            bucket: update.bucket,
            secret_id_env_name: update.secret_id_env_name,
            secret_key_env_name: update.secret_key_env_name,
            artifacts: [DesktopUploadArtifact {
                path: Path::new(directory)
                    .join(&filename)
                    .to_string_lossy()
                    .to_string(),
                filename: filename.clone(),
                key: format!("{}/{}", update.key_prefix, filename),
                contents: Some(expected),
                content_type: "application/yaml".to_string(),
                channel_metadata: true,
                content_disposition: None,
            }],
        },
    })
}

/// Verify current remote metadata against the package, allowing only a different rollout percentage.
pub fn verify_desktop_rollout_feed(
    plan: &DesktopRolloutPlan,
    remote: Option<&DesktopRemoteObject>,
) -> Result<DesktopVerifiedRolloutFeed> {
    let Some(contents) = remote.and_then(|remote| remote.contents.as_deref()) else {
        return Err(anyhow!("desktop rollout: published update feed is missing"));
    };
    let actual = parse_update_metadata(contents)?;
    let expected = parse_update_metadata(&plan.expected)?;
    if without_staging_percentage(&actual) != without_staging_percentage(&expected) {
        return Err(anyhow!(
            "desktop rollout: current feed no longer identifies the selected published package"
        ));
    }
    Ok(DesktopVerifiedRolloutFeed {
        percentage: metadata_percentage(&actual),
        metadata: actual,
    })
}

/// Update a published feed under the existing channel lock, or verify it for website-only publication.
pub async fn rollout_desktop_release(
    plan: &DesktopRolloutPlan,
    target: Option<i64>,
    operations: &mut dyn DesktopRolloutOperations,
) -> Result<DesktopRolloutResult> {
    if let Some(target) = target {
        if !(0..=100).contains(&target) {
            return Err(anyhow!(
                "desktop rollout: percentage must be an integer from 0 to 100"
            ));
        }
    }
    let artifact = &plan.upload.artifacts[0];
    let Some(before) = operations.transport().read(&artifact.key, true).await? else {
        return Err(anyhow!("desktop rollout: published update feed is missing"));
    };
    if before.contents.is_none() {
        return Err(anyhow!("desktop rollout: published update feed is missing"));
    }
    let current = verify_desktop_rollout_feed(plan, Some(&before))?;
    let next = target.unwrap_or(current.percentage);
    if next < current.percentage {
        return Err(anyhow!(
            "desktop rollout: percentage cannot decrease; inspect the current rollout"
        ));
    }
    if next == current.percentage {
        let mut event = DesktopPublishEvent::new(DesktopPublishEventType::ObjectPresent);
        event.key = Some(artifact.key.clone());
        operations.record(event).await?;
        return Ok(DesktopRolloutResult {
            before: current.percentage,
            after: next,
        });
    }
    let mut updated = artifact.clone();
    updated.contents = Some(dump_yaml(&set_staging_percentage(&current.metadata, next)));
    let digest = desktop_artifact_digest(&updated).await?;
    let confirmed = operations.transport().read(&artifact.key, true).await?;
    if confirmed
        .as_ref()
        .and_then(|confirmed| confirmed.contents.as_deref())
        != before.contents.as_deref()
    {
        return Err(anyhow!(
            "desktop rollout: feed changed before write; inspect and retry"
        ));
    }
    let mut event = DesktopPublishEvent::new(DesktopPublishEventType::PutIntent);
    event.key = Some(artifact.key.clone());
    event.before = Some(before.contents.clone());
    event.after = updated.contents.clone();
    operations.record(event).await?;
    operations.transport().put(&updated, &digest, false).await?;
    let actual = operations.transport().read(&artifact.key, true).await?;
    if actual
        .as_ref()
        .map(|actual| (actual.size, actual.sha512.as_str()))
        != Some((digest.size, digest.sha512.as_str()))
    {
        return Err(anyhow!(
            "desktop rollout: written feed is unconfirmed; inspect before retrying"
        ));
    }
    let mut event = DesktopPublishEvent::new(DesktopPublishEventType::PutVerified);
    event.key = Some(artifact.key.clone());
    operations.record(event).await?;
    Ok(DesktopRolloutResult {
        before: current.percentage,
        after: next,
    })
}
