use std::path::{Path, PathBuf};

use dsh_prelude::anyhow::{Result, anyhow};
use dsh_prelude::serde::Serialize;
use dsh_prelude::serde_json::Value;
use dsh_prelude::tokio::io::AsyncWriteExt;

use crate::units::u017a::hash::hex_encode;
use crate::units::u017a::types::DesktopPublishEvent;

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    let mut hash = sha2::Sha256::new();
    hash.update(bytes);
    hex_encode(&hash.finalize())
}

fn node_temp_suffix() -> String {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let bytes = dsh_prelude::uuid::Uuid::new_v4().into_bytes();
    bytes[..6]
        .iter()
        .map(|byte| CHARS[(*byte as usize) % CHARS.len()] as char)
        .collect()
}

async fn mkdir_private(path: &Path) -> Result<()> {
    dsh_prelude::tokio::fs::create_dir_all(path).await?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        dsh_prelude::tokio::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
            .await?;
    }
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

/// Execute one publication or rollback while excluding other writers of its exact destination.
pub async fn with_desktop_channel_lock<T, F, Fut>(
    root: &str,
    destination: &str,
    operation: F,
) -> Result<T>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = Result<T>>,
{
    let root_path = Path::new(root);
    mkdir_private(root_path).await?;
    let path = root_path.join(format!("{}.lock", sha256_hex(destination.as_bytes())));
    dsh_prelude::tokio::fs::create_dir(&path)
        .await
        .map_err(|cause| {
            anyhow!(
                "desktop publish: channel is locked or inaccessible; inspect {}",
                path.display()
            )
            .context(cause.to_string())
        })?;
    let result = async {
        #[derive(Serialize)]
        struct Owner<'a> {
            pid: u32,
            #[serde(rename = "startedAt")]
            started_at: String,
            destination: &'a str,
        }
        let owner = Owner {
            pid: std::process::id(),
            started_at: dsh_prelude::chrono::Utc::now()
                .to_rfc3339_opts(dsh_prelude::chrono::SecondsFormat::Millis, true),
            destination,
        };
        write_new_private(
            &path.join("owner.json"),
            &dsh_prelude::serde_json::to_string(&owner)?,
        )
        .await?;
        operation().await
    }
    .await;
    let _ = dsh_prelude::tokio::fs::remove_dir_all(&path).await;
    result
}

#[derive(Clone, Debug, Serialize)]
pub struct DesktopPublicationIdentity {
    pub repository: String,
    #[serde(rename = "runId")]
    pub run_id: String,
    pub attempt: String,
    pub actor: String,
    pub destination: String,
    pub operation: String,
    pub reason: String,
    #[serde(rename = "stagingPercentage", skip_serializing_if = "Option::is_none")]
    pub staging_percentage: Option<f64>,
}

/// An operation journal retained independently of disposable checkout and artifact files.
pub struct DesktopPublicationRecord {
    pub directory: String,
    started_at: String,
}

impl DesktopPublicationRecord {
    pub async fn record(&self, event: DesktopPublishEvent) -> Result<()> {
        let mut value = dsh_prelude::serde_json::to_value(event)?;
        value.as_object_mut().expect("event object").insert(
            "at".to_string(),
            Value::String(
                dsh_prelude::chrono::Utc::now()
                    .to_rfc3339_opts(dsh_prelude::chrono::SecondsFormat::Millis, true),
            ),
        );
        let mut file = dsh_prelude::tokio::fs::OpenOptions::new()
            .append(true)
            .open(Path::new(&self.directory).join("events.jsonl"))
            .await?;
        file.write_all(format!("{}\n", dsh_prelude::serde_json::to_string(&value)?).as_bytes())
            .await?;
        file.flush().await?;
        Ok(())
    }

    pub async fn finish(&self, status: &str) -> Result<()> {
        #[derive(Serialize)]
        struct ResultRecord<'a> {
            status: &'a str,
            #[serde(rename = "startedAt")]
            started_at: &'a str,
            #[serde(rename = "finishedAt")]
            finished_at: String,
        }
        let result = ResultRecord {
            status,
            started_at: &self.started_at,
            finished_at: dsh_prelude::chrono::Utc::now()
                .to_rfc3339_opts(dsh_prelude::chrono::SecondsFormat::Millis, true),
        };
        write_new_private(
            &Path::new(&self.directory).join("result.json"),
            &format!("{}\n", dsh_prelude::serde_json::to_string(&result)?),
        )
        .await
    }
}

/// Allocate a private journal before performing any remote writes.
pub async fn create_desktop_publication_record(
    root: &str,
    identity: DesktopPublicationIdentity,
) -> Result<DesktopPublicationRecord> {
    let root_path = Path::new(root);
    mkdir_private(root_path).await?;
    let suffix = node_temp_suffix();
    let staging = root_path.join(format!(".initializing-{suffix}"));
    dsh_prelude::tokio::fs::create_dir(&staging).await?;
    mkdir_private(&staging).await?;
    let directory = root_path.join(format!("{}-{suffix}", identity.operation));
    let started_at = dsh_prelude::chrono::Utc::now()
        .to_rfc3339_opts(dsh_prelude::chrono::SecondsFormat::Millis, true);
    let result = async {
        let mut operation = dsh_prelude::serde_json::to_value(&identity)?;
        operation
            .as_object_mut()
            .expect("identity object")
            .insert("startedAt".to_string(), Value::String(started_at.clone()));
        write_new_private(
            &staging.join("operation.json"),
            &format!(
                "{}\n",
                dsh_prelude::serde_json::to_string_pretty(&operation)?
            ),
        )
        .await?;
        write_new_private(&staging.join("events.jsonl"), "").await?;
        dsh_prelude::tokio::fs::rename(&staging, &directory).await?;
        Ok::<PathBuf, dsh_prelude::anyhow::Error>(directory.clone())
    }
    .await;
    match result {
        Ok(directory) => Ok(DesktopPublicationRecord {
            directory: directory.to_string_lossy().to_string(),
            started_at,
        }),
        Err(error) => {
            let _ = dsh_prelude::tokio::fs::remove_dir_all(&staging).await;
            Err(error)
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DesktopPublicationEvidence {
    pub staging_percentage: Option<f64>,
}

fn string_field<'a>(value: &'a Value, name: &str) -> Option<&'a str> {
    value.get(name).and_then(Value::as_str)
}

/// Find initial feed-publication evidence independently of later rollout percentages.
pub async fn find_desktop_publication(
    root: &str,
    expected_repository: &str,
    expected_run_id: &str,
    expected_attempt: &str,
    expected_destination: &str,
) -> Result<Option<DesktopPublicationEvidence>> {
    let mut entries = match dsh_prelude::tokio::fs::read_dir(root).await {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    while let Some(entry) = entries.next_entry().await? {
        let file_type = entry.file_type().await?;
        let name = entry.file_name().to_string_lossy().to_string();
        if !file_type.is_dir() || !name.starts_with("publish-") {
            continue;
        }
        let directory = entry.path();
        let operation_text =
            match dsh_prelude::tokio::fs::read_to_string(directory.join("operation.json")).await {
                Ok(text) => text,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.into()),
            };
        let operation: Value = dsh_prelude::serde_json::from_str(&operation_text)?;
        for field in ["operation", "repository", "runId", "attempt", "destination"] {
            if string_field(&operation, field).is_none() {
                return Err(crate::units::u017a::failure::InvalidDataError::new(
                    field,
                    "invalid_type",
                )
                .into());
            }
        }
        if operation
            .get("stagingPercentage")
            .is_some_and(|value| !value.is_number())
        {
            return Err(crate::units::u017a::failure::InvalidDataError::new(
                "stagingPercentage",
                "invalid_type",
            )
            .into());
        }
        if string_field(&operation, "operation") != Some("publish")
            || string_field(&operation, "repository") != Some(expected_repository)
            || string_field(&operation, "runId") != Some(expected_run_id)
            || string_field(&operation, "attempt") != Some(expected_attempt)
            || string_field(&operation, "destination") != Some(expected_destination)
        {
            continue;
        }
        let events =
            match dsh_prelude::tokio::fs::read_to_string(directory.join("events.jsonl")).await {
                Ok(events) => events,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(error.into()),
            };
        let mut lines = events.split('\n').collect::<Vec<_>>();
        lines.pop();
        for line in lines {
            let event: Value = dsh_prelude::serde_json::from_str(line)?;
            let Some(event_type) = string_field(&event, "type") else {
                return Err(crate::units::u017a::failure::InvalidDataError::new(
                    "type",
                    "invalid_type",
                )
                .into());
            };
            if event_type == "feeds-complete" {
                let staging_percentage = operation.get("stagingPercentage").and_then(Value::as_f64);
                return Ok(Some(DesktopPublicationEvidence { staging_percentage }));
            }
        }
    }
    Ok(None)
}

/// Find durable evidence that this immutable attempt finished updating its feeds.
pub async fn was_desktop_attempt_published(
    root: &str,
    repository: &str,
    run_id: &str,
    attempt: &str,
    destination: &str,
    staging_percentage: Option<f64>,
) -> Result<bool> {
    let Some(evidence) =
        find_desktop_publication(root, repository, run_id, attempt, destination).await?
    else {
        return Ok(false);
    };
    if evidence.staging_percentage != staging_percentage {
        return Err(anyhow!(
            "desktop publish: staging percentage differs from the completed publication"
        ));
    }
    Ok(true)
}
