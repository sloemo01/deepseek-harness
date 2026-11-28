use std::path::Path;
use std::sync::Arc;

use dsh_prelude::anyhow::{Result, anyhow};
use dsh_prelude::async_trait;
use dsh_prelude::tokio::io::{AsyncReadExt, AsyncSeekExt, SeekFrom};

use crate::units::u017a::cos::DESKTOP_COS_REGION;
use crate::units::u017a::cos::{DesktopCos, create_desktop_cos};
use crate::units::u017a::env::{desktop_latest_installer_filename, desktop_website_installer_url};
use crate::units::u017a::failure::DesktopCosOperationError;
use crate::units::u017a::hash::base64_encode;
use crate::units::u017a::publish::{DesktopPublishTransport, cos_operation};
use crate::units::u017a::release_store::{expected_qualification, valid_production_source_ref};
use crate::units::u017a::types::{
    DesktopAutoUpdateTarget, DesktopCosCredentials, DesktopObjectDigest, DesktopPublishPreset,
    DesktopPublishRoute, DesktopRetainedManifest, DesktopSingleUploadPlan, DesktopUploadArtifact,
};

/// Verified file and destination; the caller owns and closes the handle after publication.
pub struct DesktopWebsiteInstaller {
    pub plan: DesktopSingleUploadPlan,
    pub digest: DesktopObjectDigest,
    pub md5: String,
    pub content_disposition: String,
    pub handle: dsh_prelude::tokio::fs::File,
}

/// Check production build identity and hash only the selected installer once.
pub async fn prepare_website_installer(
    directory: &str,
    manifest: &DesktopRetainedManifest,
    route: &DesktopPublishRoute,
    repository: &str,
    bucket: &str,
) -> Result<DesktopWebsiteInstaller> {
    let source = &manifest.source;
    if route.preset != DesktopPublishPreset::Production
        || source.preset != DesktopPublishPreset::Production
        || source.repository != repository
        || source.run_id != route.run_id
        || source.attempt != route.attempt
        || source.commit != route.commit
        || source.runner_name != route.runner_name
        || source.target != route.target
        || source.source_ref != route.source_ref
        || source.channel != route.channel
        || source.qualification != expected_qualification(route.target)
        || !valid_production_source_ref(&source.source_ref)
    {
        return Err(anyhow!(
            "website installer: build identity or production qualification mismatch"
        ));
    }
    let windows = route.target == DesktopAutoUpdateTarget::WinX64;
    let filename = format!(
        "deepseek-harness-{}-{}.{}",
        source.version,
        route.target,
        if windows { "exe" } else { "dmg" }
    );
    let Some(file) = manifest.files.iter().find(|item| item.name == filename) else {
        return Err(anyhow!(
            "website installer: selected installer is absent from build manifest"
        ));
    };
    let path = Path::new(directory).join(&file.name);
    let info = dsh_prelude::tokio::fs::symlink_metadata(&path).await?;
    if !info.is_file() || info.file_type().is_symlink() {
        return Err(anyhow!(
            "website installer: expected a regular installer file"
        ));
    }
    let mut handle = dsh_prelude::tokio::fs::File::open(&path).await?;
    let hash_result = async {
        let mut sha512 = sha2::Sha512::new();
        use sha2::Digest as _;
        let mut md5_hash = md5::Md5::new();
        let mut size = 0_u64;
        let mut buffer = vec![0_u8; 1024 * 1024];
        loop {
            let count = handle.read(&mut buffer).await?;
            if count == 0 {
                break;
            }
            sha512.update(&buffer[..count]);
            md5::Digest::update(&mut md5_hash, &buffer[..count]);
            size += count as u64;
        }
        Ok::<(DesktopObjectDigest, String), dsh_prelude::anyhow::Error>((
            DesktopObjectDigest {
                size,
                sha512: base64_encode(&sha512.finalize()),
            },
            base64_encode(&md5::Digest::finalize(md5_hash)),
        ))
    }
    .await;
    let (digest, md5) = match hash_result {
        Ok(value) => value,
        Err(error) => {
            drop(handle);
            return Err(error);
        }
    };
    if digest.size != file.size || digest.sha512 != file.sha512 {
        return Err(anyhow!(
            "website installer: SHA-512 or size differs from build manifest"
        ));
    }
    handle.seek(SeekFrom::Start(0)).await?;
    let key = format!(
        "desktop/{}",
        desktop_latest_installer_filename(route.target)
    );
    let content_disposition = format!("attachment; filename=\"{}\"", file.name);
    Ok(DesktopWebsiteInstaller {
        digest,
        md5,
        content_disposition: content_disposition.clone(),
        plan: DesktopSingleUploadPlan {
            environment: DesktopPublishPreset::Production,
            target: route.target,
            version: source.version.clone(),
            commit: Some(source.commit.clone()),
            dirty: Some(false),
            bucket: bucket.to_string(),
            public_url: desktop_website_installer_url(route.target),
            secret_id_env_name: "DOWNLOAD_PROD_COS_SECRET_ID".to_string(),
            secret_key_env_name: "DOWNLOAD_PROD_COS_SECRET_KEY".to_string(),
            artifacts: [DesktopUploadArtifact {
                path: path.to_string_lossy().to_string(),
                filename: file.name.clone(),
                key,
                channel_metadata: false,
                content_disposition: Some(content_disposition),
                content_type: if windows {
                    "application/vnd.microsoft.portable-executable".to_string()
                } else {
                    "application/x-apple-diskimage".to_string()
                },
                contents: None,
            }],
        },
        handle,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WebsiteUploadEvent {
    UploadIntent,
    Uploaded,
}

#[async_trait]
pub trait WebsiteUploadRecorder: Send {
    async fn record(&mut self, event: WebsiteUploadEvent) -> Result<()>;
}

pub type WebsiteCosClientFactory = Arc<dyn Fn(&DesktopCosCredentials) -> DesktopCos + Send + Sync>;

#[derive(Clone)]
pub struct WebsiteUploadOptions {
    pub create_client: Option<WebsiteCosClientFactory>,
    pub previously_uploaded: bool,
}

impl Default for WebsiteUploadOptions {
    fn default() -> Self {
        Self {
            create_client: None,
            previously_uploaded: false,
        }
    }
}

fn digest_matches(
    remote: Option<&crate::units::u017a::types::DesktopRemoteObject>,
    digest: &DesktopObjectDigest,
) -> bool {
    remote.is_some_and(|remote| remote.size == digest.size && remote.sha512 == digest.sha512)
}

/// Reconcile an earlier upload or replace the fixed object once using the verified handle.
pub async fn upload_website_installer(
    installer: &mut DesktopWebsiteInstaller,
    credentials: &DesktopCosCredentials,
    transport: &dyn DesktopPublishTransport,
    record: &mut dyn WebsiteUploadRecorder,
    options: WebsiteUploadOptions,
) -> Result<&'static str> {
    let artifact = installer.plan.artifacts[0].clone();
    let remote = transport.read(&artifact.key, false).await?;
    if options.previously_uploaded && !digest_matches(remote.as_ref(), &installer.digest) {
        return Err(anyhow!(
            "website installer: recorded upload no longer matches remote bytes ({}); select and approve a new publication",
            if remote.is_none() {
                "object missing"
            } else {
                "bytes changed"
            }
        ));
    }
    if digest_matches(remote.as_ref(), &installer.digest)
        && remote
            .as_ref()
            .and_then(|remote| remote.content_disposition.as_deref())
            == Some(installer.content_disposition.as_str())
    {
        record.record(WebsiteUploadEvent::Uploaded).await?;
        return Ok("present");
    }
    record.record(WebsiteUploadEvent::UploadIntent).await?;
    let factory = options.create_client.unwrap_or_else(|| {
        Arc::new(|credentials: &DesktopCosCredentials| {
            create_desktop_cos(credentials.clone(), 900_000)
        })
    });
    let cos = factory(credentials);
    installer.handle.seek(SeekFrom::Start(0)).await?;
    let body_file = installer.handle.try_clone().await?;
    let body = reqwest::Body::wrap_stream(tokio_util::io::ReaderStream::new(body_file));
    let bucket = installer.plan.bucket.clone();
    let artifact_for_body = artifact.clone();
    let content_length = installer.digest.size;
    let md5 = installer.md5.clone();
    let upload_result = cos_operation(900_000, async move {
        cos.put_object_body(
            &bucket,
            DESKTOP_COS_REGION,
            &artifact_for_body.key,
            &artifact_for_body,
            content_length,
            md5,
            false,
            body,
        )
        .await
    })
    .await;
    if let Err(error) = upload_result {
        return Err(DesktopCosOperationError::new("PutObject", &error).into());
    }
    let confirmed = transport.read(&artifact.key, false).await?;
    if !digest_matches(confirmed.as_ref(), &installer.digest) {
        return Err(anyhow!(
            "website installer: remote bytes unconfirmed; expected {}, observed {}; reconcile before retrying",
            dsh_prelude::serde_json::to_string(&installer.digest)?,
            dsh_prelude::serde_json::to_string(&confirmed)?
        ));
    }
    if confirmed
        .as_ref()
        .and_then(|confirmed| confirmed.content_disposition.as_deref())
        != Some(installer.content_disposition.as_str())
    {
        return Err(anyhow!(
            "website installer: remote download filename unconfirmed; expected {}, observed {}; inspect COS metadata before retrying",
            dsh_prelude::serde_json::to_string(&installer.content_disposition)?,
            dsh_prelude::serde_json::to_string(
                &confirmed
                    .as_ref()
                    .and_then(|confirmed| confirmed.content_disposition.clone())
            )?
        ));
    }
    record.record(WebsiteUploadEvent::Uploaded).await?;
    Ok("uploaded")
}
