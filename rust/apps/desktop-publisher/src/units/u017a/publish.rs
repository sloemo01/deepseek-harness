use std::collections::HashMap;

use dsh_prelude::anyhow::Result;
use dsh_prelude::async_trait;
use dsh_prelude::yaml_rust2::YamlLoader;

use crate::units::u017a::env::valid_semver;
use crate::units::u017a::failure::CosOperationTimeoutError;
use crate::units::u017a::hash::{fingerprint_file, sha512_base64};
use crate::units::u017a::types::{
    DesktopObjectDigest, DesktopPublishError, DesktopPublishErrorCode, DesktopPublishEvent,
    DesktopPublishEventType, DesktopPublishResult, DesktopRemoteObject, DesktopUploadArtifact,
    DesktopUploadPlan,
};

/// Transport owned by the caller holding the destination channel lock.
#[async_trait]
pub trait DesktopPublishTransport: Send + Sync {
    /// Read and hash remote bytes; only a confirmed missing object returns `None`.
    async fn read(&self, key: &str, channel: bool) -> Result<Option<DesktopRemoteObject>>;
    /// Write once. Immutable binaries must use overwrite prevention.
    async fn put(
        &self,
        artifact: &DesktopUploadArtifact,
        digest: &DesktopObjectDigest,
        forbid_overwrite: bool,
    ) -> Result<()>;
}

/// Caller owns audit persistence and the separately authorized GitHub App identity.
#[async_trait]
pub trait DesktopPublishOperations: Send {
    fn transport(&self) -> &dyn DesktopPublishTransport;
    async fn record(&mut self, event: DesktopPublishEvent) -> Result<()>;
    /// Ensure the production tag names the packaged commit; never move an existing tag.
    async fn tag(&mut self) -> Result<()>;
}

/// Hash exactly the file or generated metadata selected by a validated upload plan.
pub async fn desktop_artifact_digest(
    artifact: &DesktopUploadArtifact,
) -> Result<DesktopObjectDigest> {
    if let Some(contents) = &artifact.contents {
        return Ok(DesktopObjectDigest {
            size: contents.len() as u64,
            sha512: sha512_base64(contents.as_bytes()),
        });
    }
    fingerprint_file(&artifact.path).await
}

pub(crate) fn same_digest(
    left: Option<&DesktopObjectDigest>,
    right: Option<&DesktopObjectDigest>,
) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => left.size == right.size && left.sha512 == right.sha512,
        _ => false,
    }
}

fn publish_error(
    code: DesktopPublishErrorCode,
    message: impl Into<String>,
) -> dsh_prelude::anyhow::Error {
    DesktopPublishError::new(code, message).into()
}

fn channel_version(contents: &str, remote: bool) -> Result<String> {
    let parsed = YamlLoader::load_from_str(contents)
        .ok()
        .and_then(|documents| documents.first().cloned())
        .and_then(|document| {
            let hash = document.as_hash()?;
            let version = hash.get(&dsh_prelude::yaml_rust2::yaml::Yaml::String(
                "version".to_string(),
            ))?;
            version.as_str().map(str::to_string)
        });
    if let Some(version) = parsed.filter(|version| valid_semver(version)) {
        return Ok(version);
    }
    Err(publish_error(
        if remote {
            DesktopPublishErrorCode::VerificationFailed
        } else {
            DesktopPublishErrorCode::InvalidPlan
        },
        format!(
            "desktop publish: invalid {} channel version",
            if remote { "remote" } else { "planned" }
        ),
    ))
}

fn digest_of_remote(remote: &DesktopRemoteObject) -> DesktopObjectDigest {
    DesktopObjectDigest {
        size: remote.size,
        sha512: remote.sha512.clone(),
    }
}

/// Reconcile every binary, then publish feeds, then create the production tag.
/// No writes are retried here; a later invocation hashes remote bytes to recover
/// confirmed and ambiguous earlier writes.
pub async fn publish_desktop_release(
    plan: &DesktopUploadPlan,
    operations: &mut dyn DesktopPublishOperations,
) -> Result<DesktopPublishResult> {
    let files = plan
        .artifacts
        .iter()
        .filter(|artifact| !artifact.channel_metadata)
        .collect::<Vec<_>>();
    let feeds = plan
        .artifacts
        .iter()
        .filter(|artifact| artifact.channel_metadata)
        .collect::<Vec<_>>();
    if files.is_empty()
        || feeds.is_empty()
        || plan
            .artifacts
            .iter()
            .map(|artifact| &artifact.key)
            .collect::<std::collections::HashSet<_>>()
            .len()
            != plan.artifacts.len()
    {
        return Err(publish_error(
            DesktopPublishErrorCode::InvalidPlan,
            "desktop publish: complete files and update feeds are required",
        ));
    }
    if plan.environment == crate::units::u017a::types::DesktopPublishPreset::Production {
        let clean_commit = plan.commit.as_deref().is_some_and(|commit| {
            commit.len() == 40
                && commit
                    .chars()
                    .all(|c| c.is_ascii_digit() || matches!(c, 'a'..='f'))
        });
        if !clean_commit || plan.dirty != Some(false) {
            return Err(publish_error(
                DesktopPublishErrorCode::InvalidPlan,
                "desktop publish: production requires a clean packaged commit",
            ));
        }
    }

    let mut snapshots: HashMap<String, Option<DesktopRemoteObject>> = HashMap::new();
    for feed in &feeds {
        let Some(contents) = &feed.contents else {
            return Err(publish_error(
                DesktopPublishErrorCode::InvalidPlan,
                "desktop publish: invalid planned channel version",
            ));
        };
        if channel_version(contents, false)? != plan.version {
            return Err(publish_error(
                DesktopPublishErrorCode::InvalidPlan,
                "desktop publish: channel version differs from package",
            ));
        }
        let remote = operations.transport().read(&feed.key, true).await?;
        if let Some(remote_object) = &remote {
            let Some(remote_contents) = &remote_object.contents else {
                return Err(publish_error(
                    DesktopPublishErrorCode::VerificationFailed,
                    "desktop publish: channel bytes were not returned",
                ));
            };
            let remote_version = channel_version(remote_contents, true)?;
            let parsed_remote = semver::Version::parse(&remote_version).map_err(|_| {
                publish_error(
                    DesktopPublishErrorCode::VerificationFailed,
                    "desktop publish: invalid remote channel version",
                )
            })?;
            let parsed_plan = semver::Version::parse(&plan.version).map_err(|_| {
                publish_error(
                    DesktopPublishErrorCode::InvalidPlan,
                    "desktop publish: invalid planned channel version",
                )
            })?;
            if parsed_remote > parsed_plan {
                return Err(publish_error(
                    DesktopPublishErrorCode::Superseded,
                    "desktop publish: a newer version already owns this channel",
                ));
            }
            if remote_version == plan.version
                && !same_digest(
                    Some(&digest_of_remote(remote_object)),
                    Some(&desktop_artifact_digest(feed).await?),
                )
            {
                return Err(publish_error(
                    DesktopPublishErrorCode::Conflict,
                    "desktop publish: same version has different channel metadata",
                ));
            }
        }
        snapshots.insert(feed.key.clone(), remote);
    }

    let ordered = files
        .iter()
        .chain(feeds.iter())
        .copied()
        .collect::<Vec<_>>();
    for artifact in ordered {
        let digest = desktop_artifact_digest(artifact).await?;
        let remote = operations
            .transport()
            .read(&artifact.key, artifact.channel_metadata)
            .await?;
        if same_digest(
            remote.as_ref().map(digest_of_remote).as_ref(),
            Some(&digest),
        ) {
            let mut event = DesktopPublishEvent::new(DesktopPublishEventType::ObjectPresent);
            event.key = Some(artifact.key.clone());
            operations.record(event).await?;
            continue;
        }
        if !artifact.channel_metadata && remote.is_some() {
            return Err(publish_error(
                DesktopPublishErrorCode::Conflict,
                format!("desktop publish: object differs: {}", artifact.key),
            ));
        }
        if artifact.channel_metadata {
            let before = snapshots.get(&artifact.key).cloned().flatten();
            if !same_digest(
                remote.as_ref().map(digest_of_remote).as_ref(),
                before.as_ref().map(digest_of_remote).as_ref(),
            ) {
                return Err(publish_error(
                    DesktopPublishErrorCode::RemoteChanged,
                    "desktop publish: channel changed after preflight; inspect before retrying",
                ));
            }
        }
        let mut event = DesktopPublishEvent::new(DesktopPublishEventType::PutIntent);
        event.key = Some(artifact.key.clone());
        if artifact.channel_metadata {
            event.before = Some(remote.as_ref().and_then(|remote| remote.contents.clone()));
            event.after = artifact.contents.clone();
        }
        operations.record(event).await?;
        operations
            .transport()
            .put(artifact, &digest, !artifact.channel_metadata)
            .await?;
        let actual = operations
            .transport()
            .read(&artifact.key, artifact.channel_metadata)
            .await?;
        if !same_digest(
            actual.as_ref().map(digest_of_remote).as_ref(),
            Some(&digest),
        ) {
            return Err(publish_error(
                DesktopPublishErrorCode::VerificationFailed,
                format!("desktop publish: remote bytes differ: {}", artifact.key),
            ));
        }
        let mut verified = DesktopPublishEvent::new(DesktopPublishEventType::PutVerified);
        verified.key = Some(artifact.key.clone());
        operations.record(verified).await?;
    }
    operations
        .record(DesktopPublishEvent::new(
            DesktopPublishEventType::FeedsComplete,
        ))
        .await?;
    if plan.environment == crate::units::u017a::types::DesktopPublishPreset::Production {
        if let Err(cause) = operations.tag().await {
            operations
                .record(DesktopPublishEvent::new(
                    DesktopPublishEventType::TagPending,
                ))
                .await?;
            return Ok(DesktopPublishResult::PublishedTagPending {
                cause: dsh_prelude::serde_json::Value::String(cause.to_string()),
            });
        }
    }
    operations
        .record(DesktopPublishEvent::new(DesktopPublishEventType::Complete))
        .await?;
    Ok(DesktopPublishResult::Complete)
}

/// Bounded generic helper corresponding to `cosOperation`; native callers attach this
/// deadline around one logical object operation.
pub async fn cos_operation<T, F>(timeout_ms: u64, operation: F) -> Result<T>
where
    F: std::future::Future<Output = Result<T>>,
{
    match dsh_prelude::tokio::time::timeout(std::time::Duration::from_millis(timeout_ms), operation)
        .await
    {
        Ok(result) => result,
        Err(_) => Err(CosOperationTimeoutError.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u017a::types::{
        DesktopAutoUpdateTarget, DesktopPublishPreset, DesktopUploadArtifact,
    };
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex};

    fn artifact(key: &str, contents: &str, channel: bool) -> DesktopUploadArtifact {
        DesktopUploadArtifact {
            path: format!("/unused/{key}"),
            filename: key.rsplit('/').next().unwrap().to_string(),
            key: key.to_string(),
            content_type: if channel {
                "application/yaml"
            } else {
                "application/octet-stream"
            }
            .to_string(),
            content_disposition: None,
            channel_metadata: channel,
            contents: Some(contents.to_string()),
        }
    }

    fn feed(version: &str) -> String {
        format!("version: {version}\nfiles:\n  - url: payload.zip\n    size: 7\n    sha512: abc\n")
    }

    fn plan(version: &str, preset: DesktopPublishPreset) -> DesktopUploadPlan {
        DesktopUploadPlan {
            environment: preset,
            target: DesktopAutoUpdateTarget::MacArm64,
            version: version.to_string(),
            public_url: "https://example.com".to_string(),
            bucket: "bucket-123".to_string(),
            secret_id_env_name: "A".to_string(),
            secret_key_env_name: "B".to_string(),
            artifacts: vec![
                artifact("bin/payload.zip", "payload", false),
                artifact("feed/latest.yml", &feed(version), true),
            ],
            commit: Some("a".repeat(40)),
            dirty: Some(false),
        }
    }

    #[derive(Default)]
    struct MemoryTransport {
        objects: Mutex<HashMap<String, Vec<u8>>>,
        reads: Mutex<Vec<String>>,
    }

    #[async_trait]
    impl DesktopPublishTransport for MemoryTransport {
        async fn read(&self, key: &str, channel: bool) -> Result<Option<DesktopRemoteObject>> {
            self.reads.lock().unwrap().push(key.to_string());
            let bytes = self.objects.lock().unwrap().get(key).cloned();
            Ok(bytes.map(|bytes| DesktopRemoteObject {
                size: bytes.len() as u64,
                sha512: sha512_base64(&bytes),
                content_disposition: None,
                contents: channel.then(|| String::from_utf8_lossy(&bytes).into_owned()),
            }))
        }

        async fn put(
            &self,
            artifact: &DesktopUploadArtifact,
            _digest: &DesktopObjectDigest,
            forbid: bool,
        ) -> Result<()> {
            let bytes = artifact.contents.clone().unwrap().into_bytes();
            let mut objects = self.objects.lock().unwrap();
            if forbid && objects.contains_key(&artifact.key) {
                return Err(anyhow::anyhow!("overwrite"));
            }
            objects.insert(artifact.key.clone(), bytes);
            Ok(())
        }
    }

    struct Operations {
        transport: Arc<MemoryTransport>,
        events: Vec<DesktopPublishEventType>,
        fail_tag: bool,
    }

    #[async_trait]
    impl DesktopPublishOperations for Operations {
        fn transport(&self) -> &dyn DesktopPublishTransport {
            self.transport.as_ref()
        }
        async fn record(&mut self, event: DesktopPublishEvent) -> Result<()> {
            self.events.push(event.event_type);
            Ok(())
        }
        async fn tag(&mut self) -> Result<()> {
            if self.fail_tag {
                Err(anyhow::anyhow!("tag failed"))
            } else {
                Ok(())
            }
        }
    }

    #[dsh_prelude::tokio::test]
    async fn publish_writes_binaries_before_feeds_and_records_order() {
        let transport = Arc::new(MemoryTransport::default());
        let mut operations = Operations {
            transport,
            events: Vec::new(),
            fail_tag: false,
        };
        let result =
            publish_desktop_release(&plan("1.0.0", DesktopPublishPreset::Test), &mut operations)
                .await
                .unwrap();
        assert_eq!(result, DesktopPublishResult::Complete);
        assert_eq!(
            operations.events,
            vec![
                DesktopPublishEventType::PutIntent,
                DesktopPublishEventType::PutVerified,
                DesktopPublishEventType::PutIntent,
                DesktopPublishEventType::PutVerified,
                DesktopPublishEventType::FeedsComplete,
                DesktopPublishEventType::Complete,
            ]
        );
        assert_eq!(
            operations.transport.objects.lock().unwrap()["bin/payload.zip"],
            b"payload"
        );
    }

    #[dsh_prelude::tokio::test]
    async fn publish_rejects_newer_remote_feed_before_binary_upload() {
        let transport = Arc::new(MemoryTransport::default());
        transport
            .objects
            .lock()
            .unwrap()
            .insert("feed/latest.yml".to_string(), feed("1.0.1").into_bytes());
        let mut operations = Operations {
            transport: transport.clone(),
            events: Vec::new(),
            fail_tag: false,
        };
        let error =
            publish_desktop_release(&plan("1.0.0", DesktopPublishPreset::Test), &mut operations)
                .await
                .unwrap_err();
        let publish = error.downcast_ref::<DesktopPublishError>().unwrap();
        assert_eq!(publish.code, DesktopPublishErrorCode::Superseded);
        assert!(
            !transport
                .objects
                .lock()
                .unwrap()
                .contains_key("bin/payload.zip")
        );
        assert!(operations.events.is_empty());
    }

    #[dsh_prelude::tokio::test]
    async fn production_tag_failure_is_reported_after_feeds_complete() {
        let transport = Arc::new(MemoryTransport::default());
        let mut operations = Operations {
            transport,
            events: Vec::new(),
            fail_tag: true,
        };
        let result = publish_desktop_release(
            &plan("1.0.0", DesktopPublishPreset::Production),
            &mut operations,
        )
        .await
        .unwrap();
        assert!(matches!(
            result,
            DesktopPublishResult::PublishedTagPending { .. }
        ));
        assert_eq!(
            operations.events.last(),
            Some(&DesktopPublishEventType::TagPending)
        );
    }

    #[dsh_prelude::tokio::test]
    async fn confirmed_remote_bytes_are_not_rewritten() {
        let transport = Arc::new(MemoryTransport::default());
        transport
            .objects
            .lock()
            .unwrap()
            .insert("bin/payload.zip".to_string(), b"payload".to_vec());
        transport
            .objects
            .lock()
            .unwrap()
            .insert("feed/latest.yml".to_string(), feed("1.0.0").into_bytes());
        let mut operations = Operations {
            transport,
            events: Vec::new(),
            fail_tag: false,
        };
        publish_desktop_release(&plan("1.0.0", DesktopPublishPreset::Test), &mut operations)
            .await
            .unwrap();
        assert_eq!(
            operations.events,
            vec![
                DesktopPublishEventType::ObjectPresent,
                DesktopPublishEventType::ObjectPresent,
                DesktopPublishEventType::FeedsComplete,
                DesktopPublishEventType::Complete,
            ]
        );
    }
}
