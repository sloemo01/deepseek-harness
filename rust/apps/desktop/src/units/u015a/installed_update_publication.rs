//! Rust port of `apps/desktop/scripts/installed-update-publication.ts`: separate immutable
//! qualification uploads from explicitly authorized fixed-feed publication.
//!
//! Run manifests, distribution planning, journal inspection, and object hashing live in
//! oracle modules owned by other migration units; they enter through the
//! [`PublicationEvidence`] trait so this state machine stays behavior-complete and
//! self-contained.

use std::path::{Path, PathBuf};

use dsh_prelude::serde_json;

use super::packaging_run::record_packaging_event;

/// One fully read object; digest and byte count describe actual received bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledUpdateRemoteObject {
    pub sha512: String,
    pub size: u64,
}

fn matches(
    actual: Option<&InstalledUpdateRemoteObject>,
    expected: &InstalledUpdateRemoteObject,
) -> bool {
    actual.is_some_and(|actual| actual.sha512 == expected.sha512 && actual.size == expected.size)
}

/// Write input for one immutable or fixed-feed object.
pub enum PublicationObjectSource {
    Path(PathBuf),
    Contents(String),
}

pub struct PublicationPut {
    pub source: PublicationObjectSource,
    pub size: u64,
    pub sha512: String,
    pub forbid_overwrite: bool,
}

pub struct PublicationPutResponse {
    pub request_id: Option<String>,
}

/// Transport-owned authentication is never included in publication records.
#[dsh_prelude::async_trait]
pub trait InstalledUpdatePublicationStore: Send + Sync {
    /// True only after authoritative bucket configuration confirms versioning is disabled.
    async fn versioning_disabled(&self) -> Result<bool, String>;
    /// Actual object digest, or `None` only for a confirmed missing object.
    async fn read(&self, key: &str) -> Result<Option<InstalledUpdateRemoteObject>, String>;
    /// Actual public bytes, or confirmed absence.
    async fn public_read(&self, url: &str) -> Result<Option<InstalledUpdateRemoteObject>, String>;
    /// Write once without automatic retries.
    async fn put(
        &self,
        key: &str,
        object: PublicationPut,
    ) -> Result<PublicationPutResponse, String>;
}

/// Selected operator action; upload never advertises either version to clients.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum InstalledUpdatePublicationAction {
    #[serde(rename = "upload-binaries")]
    UploadBinaries,
    #[serde(rename = "publish-feed")]
    PublishFeed,
}

/// Distribution plan facts this operation consumes, mirroring
/// `planInstalledUpdateDistribution`'s output shape.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PublicationBinary {
    pub key: String,
    pub path: PathBuf,
    pub size: u64,
    pub sha512: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PublicationFeed {
    pub key: String,
    pub url: String,
    pub contents: String,
    pub sha512: String,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PublicationDistribution {
    pub version: String,
    pub binaries: Vec<PublicationBinary>,
    pub feed: PublicationFeed,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PublicationRun {
    pub id: String,
    pub root: PathBuf,
    #[serde(rename = "appId")]
    pub app_id: String,
    pub origin: String,
    pub versions: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PreparedPublication {
    pub run: PublicationRun,
    pub distribution: PublicationDistribution,
    #[serde(rename = "receiptSha512")]
    pub receipt_sha512: String,
}

/// Startup milestone evidence required before successor feed publication.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct StartupEvidence {
    pub time: String,
    #[serde(flatten)]
    pub rest: serde_json::Value,
}

/// Oracle behavior owned by sibling units, supplied at integration time.
#[dsh_prelude::async_trait]
pub trait PublicationEvidence: Send + Sync {
    /// Revalidate a successful local package check against current bytes, returning the
    /// prepared plan bound to the retained verification evidence.
    async fn verified_distribution(
        &self,
        manifest: &Path,
        version: &str,
        receipt: &Path,
    ) -> Result<PreparedPublication, String>;
    /// Hash one local file with the installed-update digest algorithm (SHA-512 hex).
    async fn file_hash(&self, path: &Path) -> Result<String, String>;
    /// Plan the distribution for one version (used for the expected previous feed).
    async fn plan_distribution(
        &self,
        manifest: &Path,
        version: &str,
    ) -> Result<PublicationDistribution, String>;
    /// Original installed application startup milestone.
    async fn startup_evidence(
        &self,
        manifest: &Path,
        journal_directory: Option<&Path>,
    ) -> Result<StartupEvidence, String>;
}

fn now_iso() -> String {
    dsh_prelude::chrono::Utc::now()
        .to_rfc3339_opts(dsh_prelude::chrono::SecondsFormat::Millis, true)
}

/// Verify one retained successful binary-upload receipt against the current prepared plan.
pub async fn verified_upload_receipt(
    prepared: &PreparedPublication,
    evidence: &dyn PublicationEvidence,
) -> Result<serde_json::Value, String> {
    let parent = prepared.run.root.join("publication-records");
    let mut entries = dsh_prelude::tokio::fs::read_dir(&parent)
        .await
        .map_err(|error| error.to_string())?;
    while let Some(entry) = entries
        .next_entry()
        .await
        .map_err(|error| error.to_string())?
    {
        let file_type = entry.file_type().await.map_err(|error| error.to_string())?;
        if !file_type.is_dir()
            || !entry
                .file_name()
                .to_string_lossy()
                .starts_with("operation-")
        {
            continue;
        }
        let directory = entry.path();
        let mut listing = dsh_prelude::tokio::fs::read_dir(&directory)
            .await
            .map_err(|error| error.to_string())?;
        let mut has_result = false;
        while let Some(item) = listing
            .next_entry()
            .await
            .map_err(|error| error.to_string())?
        {
            if item.file_name() == "result.json" {
                has_result = true;
            }
        }
        if !has_result {
            continue;
        }
        let path = directory.join("result.json");
        let text = dsh_prelude::tokio::fs::read_to_string(&path)
            .await
            .map_err(|error| error.to_string())?;
        let Ok(result) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let fields = match result.as_object() {
            Some(fields) => fields,
            None => continue,
        };
        if fields.get("schemaVersion").and_then(|v| v.as_u64()) != Some(1)
            || fields.get("success").and_then(|v| v.as_bool()) != Some(true)
            || fields.get("stage").and_then(|v| v.as_str()) != Some("complete")
            || fields.get("action").and_then(|v| v.as_str()) != Some("upload-binaries")
            || fields.get("runId").and_then(|v| v.as_str()) != Some(prepared.run.id.as_str())
            || fields.get("version").and_then(|v| v.as_str())
                != Some(prepared.distribution.version.as_str())
        {
            continue;
        }
        let plan_path = directory.join("plan.json");
        let plan_text = dsh_prelude::tokio::fs::read_to_string(&plan_path)
            .await
            .map_err(|error| error.to_string())?;
        let plan: serde_json::Value =
            serde_json::from_str(&plan_text).map_err(|error| error.to_string())?;
        let current = serde_json::to_value(prepared).map_err(|error| error.to_string())?;
        if plan != current {
            continue;
        }
        let result_sha512 = evidence.file_hash(&path).await?;
        let plan_sha512 = evidence.file_hash(&plan_path).await?;
        return Ok(serde_json::json!({
            "path": path.to_string_lossy(),
            "sha512": result_sha512,
            "planSha512": plan_sha512,
        }));
    }
    Err("matching successful binary upload receipt is required".to_string())
}

fn byte_len(contents: &str) -> u64 {
    contents.len() as u64
}

struct StageRecorder {
    record: Option<PathBuf>,
    stage: String,
}

impl StageRecorder {
    fn stage(&mut self, name: &str, data: serde_json::Value) {
        self.stage = name.to_string();
        if let Some(record) = &self.record {
            let mut event = serde_json::Map::new();
            event.insert(
                "type".to_string(),
                serde_json::Value::String("publication-stage".to_string()),
            );
            event.insert(
                "stage".to_string(),
                serde_json::Value::String(name.to_string()),
            );
            if let serde_json::Value::Object(extra) = data {
                for (key, value) in extra {
                    event.insert(key, value);
                }
            }
            let _ = record_packaging_event(record, &serde_json::Value::Object(event));
        }
        println!("INSTALLED_UPDATE_PUBLICATION_STAGE {name}");
    }
}

/// Execute one separately authorized upload or feed publication with local exclusion and
/// retained evidence. Any error stops subsequent writes and preserves partial evidence.
pub async fn execute_installed_update_publication(
    manifest: &Path,
    version: &str,
    receipt: &Path,
    action: InstalledUpdatePublicationAction,
    store: &dyn InstalledUpdatePublicationStore,
    evidence: &dyn PublicationEvidence,
    journal_directory: Option<&Path>,
) -> Result<PathBuf, String> {
    let prepared = evidence
        .verified_distribution(manifest, version, receipt)
        .await?;
    let run = prepared.run.clone();
    let distribution = prepared.distribution.clone();
    let successor = action == InstalledUpdatePublicationAction::PublishFeed
        && run.versions.get(1).map(String::as_str) == Some(version);
    let startup = if successor {
        Some(
            evidence
                .startup_evidence(manifest, journal_directory)
                .await?,
        )
    } else {
        None
    };
    let lock = run.root.join("publication.lock");
    // mkdir without recursive success means exclusion: an existing lock rejects the operation.
    if dsh_prelude::tokio::fs::create_dir(&lock).await.is_err() {
        return Err("installed update: another publication operation is active".to_string());
    }
    let result = execute_publication_locked(
        manifest,
        version,
        receipt,
        action,
        store,
        evidence,
        &prepared,
        successor,
        startup,
        journal_directory,
    )
    .await;
    let _ = dsh_prelude::tokio::fs::remove_dir(&lock).await;
    result
}

async fn execute_publication_locked(
    manifest: &Path,
    version: &str,
    receipt: &Path,
    action: InstalledUpdatePublicationAction,
    store: &dyn InstalledUpdatePublicationStore,
    evidence: &dyn PublicationEvidence,
    prepared: &PreparedPublication,
    successor: bool,
    startup: Option<StartupEvidence>,
    journal_directory: Option<&Path>,
) -> Result<PathBuf, String> {
    let run = &prepared.run;
    let distribution = &prepared.distribution;
    let mut result = serde_json::json!({
        "schemaVersion": 1,
        "runId": run.id.clone(),
        "version": version,
        "action": match action {
            InstalledUpdatePublicationAction::UploadBinaries => "upload-binaries",
            InstalledUpdatePublicationAction::PublishFeed => "publish-feed",
        },
        "success": false,
        "startup": &startup,
        "startedAt": now_iso(),
        "singlePublisherRequired": true,
    });
    let mut recorder = StageRecorder {
        record: None,
        stage: String::new(),
    };
    let mut record: Option<PathBuf> = None;
    let outcome = run_publication(
        manifest,
        version,
        receipt,
        action,
        store,
        evidence,
        prepared,
        successor,
        startup.as_ref(),
        &mut result,
        &mut recorder,
        &mut record,
        journal_directory,
    )
    .await;
    if let Some(record_dir) = &record {
        if let serde_json::Value::Object(ref mut object) = result {
            object.insert(
                "stage".to_string(),
                serde_json::Value::String(recorder.stage.clone()),
            );
            if outcome.is_err() {
                object.insert(
                    "failure".to_string(),
                    serde_json::Value::String(
                        "operation stopped; inspect the retained stage and remote state before any further publication".to_string(),
                    ),
                );
            }
            object.insert(
                "finishedAt".to_string(),
                serde_json::Value::String(now_iso()),
            );
        }
        let text = format!(
            "{}\n",
            serde_json::to_string_pretty(&result).unwrap_or_default()
        );
        let _ = dsh_prelude::tokio::fs::write(record_dir.join("result.json"), text).await;
    }
    outcome
}

#[allow(clippy::too_many_arguments)]
async fn run_publication(
    manifest: &Path,
    version: &str,
    receipt: &Path,
    action: InstalledUpdatePublicationAction,
    store: &dyn InstalledUpdatePublicationStore,
    evidence: &dyn PublicationEvidence,
    prepared: &PreparedPublication,
    successor: bool,
    startup: Option<&StartupEvidence>,
    result: &mut serde_json::Value,
    recorder: &mut StageRecorder,
    record_out: &mut Option<PathBuf>,
    journal_directory: Option<&Path>,
) -> Result<PathBuf, String> {
    let run = &prepared.run;
    let distribution = &prepared.distribution;
    let parent = run.root.join("publication-records");
    dsh_prelude::tokio::fs::create_dir_all(&parent)
        .await
        .map_err(|error| error.to_string())?;
    let stamp = format!(
        "operation-{}-{}",
        now_iso().replace(':', "-"),
        std::process::id()
    );
    let mut record = parent.join(&stamp);
    let mut attempt = 0u32;
    while record.exists() {
        attempt += 1;
        record = parent.join(format!("{stamp}-{attempt}"));
    }
    dsh_prelude::tokio::fs::create_dir_all(&record)
        .await
        .map_err(|error| error.to_string())?;
    println!("INSTALLED_UPDATE_PUBLICATION_RECORD {}", record.display());
    recorder.record = Some(record.clone());
    *record_out = Some(record.clone());
    let plan_text = format!(
        "{}\n",
        serde_json::to_string_pretty(&serde_json::to_value(prepared).map_err(|e| e.to_string())?)
            .unwrap_or_default()
    );
    write_exclusive(&record.join("plan.json"), plan_text.as_bytes()).await?;

    if action == InstalledUpdatePublicationAction::PublishFeed {
        recorder.stage("binary-upload-receipt", serde_json::json!({}));
        let receipt_evidence = verified_upload_receipt(prepared, evidence).await?;
        if let serde_json::Value::Object(object) = result {
            object.insert("binaryUploadReceipt".to_string(), receipt_evidence.clone());
        }
        recorder.stage("binary-upload-receipt-verified", receipt_evidence);
    } else {
        recorder.stage("bucket-versioning", serde_json::json!({}));
        if !store.versioning_disabled().await? {
            return Err("bucket versioning is not confirmed disabled".to_string());
        }
    }

    let binaries: &[PublicationBinary] = match action {
        InstalledUpdatePublicationAction::UploadBinaries => &distribution.binaries,
        InstalledUpdatePublicationAction::PublishFeed => &[],
    };
    for binary in binaries {
        recorder.stage(
            "binary-origin-read",
            serde_json::json!({ "key": binary.key.clone() }),
        );
        let existing = store.read(&binary.key).await?;
        let expected = InstalledUpdateRemoteObject {
            sha512: binary.sha512.clone(),
            size: binary.size,
        };
        if existing.is_some() && !matches(existing.as_ref(), &expected) {
            return Err("existing binary differs".to_string());
        }
        if existing.is_none() {
            if action != InstalledUpdatePublicationAction::UploadBinaries {
                return Err("binary upload must precede feed publication".to_string());
            }
            let recheck = evidence
                .verified_distribution(manifest, version, receipt)
                .await?;
            if recheck != *prepared {
                return Err("local inputs changed".to_string());
            }
            recorder.stage(
                "binary-put",
                serde_json::json!({ "key": binary.key.clone() }),
            );
            let response = store
                .put(
                    &binary.key,
                    PublicationPut {
                        source: PublicationObjectSource::Path(binary.path.clone()),
                        size: binary.size,
                        sha512: binary.sha512.clone(),
                        forbid_overwrite: true,
                    },
                )
                .await?;
            recorder.stage(
                "binary-put-response",
                serde_json::json!({ "key": binary.key.clone(), "requestId": response.request_id }),
            );
        }
        recorder.stage(
            "binary-public-read",
            serde_json::json!({ "key": binary.key.clone() }),
        );
        let public = store
            .public_read(&format!("{}/{}", run.origin, binary.key))
            .await?;
        if !matches(public.as_ref(), &expected) {
            return Err("public binary differs".to_string());
        }
    }

    if action == InstalledUpdatePublicationAction::PublishFeed {
        recorder.stage("feed-origin-read", serde_json::json!({}));
        let previous = store.read(&distribution.feed.key).await?;
        let first_version = run.versions.first().cloned();
        let previous_plan = if successor {
            match first_version {
                Some(first) => Some(evidence.plan_distribution(manifest, &first).await?),
                None => None,
            }
        } else {
            None
        };
        let expected_previous = previous_plan
            .as_ref()
            .map(|plan| InstalledUpdateRemoteObject {
                sha512: plan.feed.sha512.clone(),
                size: byte_len(&plan.feed.contents),
            });
        let feed_expected = InstalledUpdateRemoteObject {
            sha512: distribution.feed.sha512.clone(),
            size: byte_len(&distribution.feed.contents),
        };
        let already_published = matches(previous.as_ref(), &feed_expected);
        let previous_ok = match &expected_previous {
            None => previous.is_none(),
            Some(expected) => matches(previous.as_ref(), expected),
        };
        if !already_published && !previous_ok {
            return Err("unexpected previous feed".to_string());
        }
        if successor {
            // Successor publication requires the original journal evidence to be unchanged.
            if let Some(original) = startup {
                match evidence.startup_evidence(manifest, journal_directory).await {
                    Ok(current) if current == *original => {}
                    _ => return Err("startup evidence changed".to_string()),
                }
            }
        }
        let recheck = evidence
            .verified_distribution(manifest, version, receipt)
            .await?;
        if recheck != *prepared {
            return Err("local inputs changed".to_string());
        }
        write_exclusive(
            &record.join("feed.yml"),
            distribution.feed.contents.as_bytes(),
        )
        .await?;
        if let serde_json::Value::Object(object) = result {
            object.insert(
                "alreadyPublished".to_string(),
                serde_json::Value::Bool(already_published),
            );
        }
        if !already_published {
            recorder.stage(
                "feed-put",
                serde_json::json!({
                    "key": distribution.feed.key.clone(),
                    "previous": previous.map(|object| serde_json::json!({ "sha512": object.sha512, "size": object.size })),
                    "startedAfterOriginal": successor,
                }),
            );
            let response = store
                .put(
                    &distribution.feed.key,
                    PublicationPut {
                        source: PublicationObjectSource::Contents(
                            distribution.feed.contents.clone(),
                        ),
                        size: byte_len(&distribution.feed.contents),
                        sha512: distribution.feed.sha512.clone(),
                        forbid_overwrite: !successor,
                    },
                )
                .await?;
            if let serde_json::Value::Object(object) = result {
                object.insert(
                    "putResponse".to_string(),
                    serde_json::json!({ "requestId": response.request_id }),
                );
            }
        }
        recorder.stage("feed-public-read", serde_json::json!({}));
        let public = store.public_read(&distribution.feed.url).await?;
        if !matches(public.as_ref(), &feed_expected) {
            return Err("public feed differs".to_string());
        }
    }
    recorder.stage("complete", serde_json::json!({}));
    if let serde_json::Value::Object(object) = result {
        object.insert("success".to_string(), serde_json::Value::Bool(true));
    }
    Ok(record.join("result.json"))
}

async fn write_exclusive(path: &Path, contents: &[u8]) -> Result<(), String> {
    use dsh_prelude::tokio::io::AsyncWriteExt;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = dsh_prelude::tokio::fs::OpenOptions::from(options)
        .open(path)
        .await
        .map_err(|error| error.to_string())?;
    file.write_all(contents)
        .await
        .map_err(|error| error.to_string())?;
    file.flush().await.map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_object_matching_requires_digest_and_size() {
        let expected = InstalledUpdateRemoteObject {
            sha512: "abc".to_string(),
            size: 10,
        };
        assert!(matches(Some(&expected.clone()), &expected));
        let wrong_size = InstalledUpdateRemoteObject {
            sha512: "abc".to_string(),
            size: 11,
        };
        assert!(!matches(Some(&wrong_size), &expected));
        assert!(!matches(None, &expected));
    }
}
