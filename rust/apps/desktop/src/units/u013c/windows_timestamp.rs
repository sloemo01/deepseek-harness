//! Finish Windows timestamp signatures on isolated copies without repeating private-key operations.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use dsh_prelude::{
    anyhow::{Context, Result, anyhow, bail, ensure},
    async_trait,
    serde_json::{Value, json},
    tokio::{process::Command, time::timeout},
};
use sha2::{Digest, Sha256};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_path(prefix: &str, parent: &Path) -> PathBuf {
    let serial = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    parent.join(format!(
        "{prefix}{}-{}",
        std::process::id(),
        nanos + u128::from(serial)
    ))
}

fn make_temp_dir(prefix: &str, parent: &Path) -> Result<PathBuf> {
    for _ in 0..100 {
        let path = temp_path(prefix, parent);
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.into()),
        }
    }
    bail!("Windows timestamp: could not allocate a temporary directory")
}

fn copy_recursive(source: &Path, destination: &Path) -> Result<()> {
    let metadata = fs::symlink_metadata(source)?;
    if metadata.is_dir() {
        fs::create_dir(destination)?;
        for entry in fs::read_dir(source)? {
            let entry = entry?;
            copy_recursive(&entry.path(), &destination.join(entry.file_name()))?;
        }
    } else if metadata.is_file() {
        fs::copy(source, destination)?;
    } else {
        bail!("Windows timestamp: evidence copy only accepts files and directories")
    }
    Ok(())
}

fn remove_recursive(path: &Path) {
    let _ = fs::remove_dir_all(path);
}

/// SHA-256 hexadecimal digest of a regular non-symlink file.
pub async fn digest(path: &Path) -> Result<String> {
    let metadata = tokio::fs::symlink_metadata(path).await?;
    ensure!(
        metadata.is_file() && metadata.file_type().is_symlink() == false,
        "Windows timestamp: expected a regular file"
    );
    let bytes = tokio::fs::read(path).await?;
    Ok(hex::encode(Sha256::digest(&bytes)))
}

/// Remove unsigned signature attributes on a private copy using configured SignTool.
pub async fn normalize_windows_signature(
    path: &Path,
    sign_tool: &Path,
    environment: &HashMap<String, String>,
) -> Result<()> {
    let before = digest(path).await?;
    let command = Command::new(sign_tool)
        .arg("remove")
        .arg("/u")
        .arg(path)
        .env_clear()
        .envs(environment)
        .output();
    let output = timeout(Duration::from_secs(60), command).await??;
    if output.status.success() {
        return Ok(());
    }
    // SignTool warning status 2 means a verified signature had no unsigned attributes.
    if output.status.code() == Some(2) && digest(path).await? == before {
        return Ok(());
    }
    Err(anyhow!(
        "SignTool remove failed for {} with status {}",
        path.display(),
        output.status
    ))
}

/// Signature-inspection facts needed by timestamp completion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowsRuntimeSignature {
    pub status: String,
    pub timestamped: bool,
    pub thumbprint: Option<String>,
}

/// Public operations on isolated files. Implementations are owned by the
/// Windows signing units; this state machine supplies their exact retry and
/// byte-identity discipline.
#[async_trait]
pub trait WindowsTimestampOperations: Send + Sync {
    async fn sign(&self, path: &Path) -> Result<()>;
    async fn timestamp(&self, path: &Path) -> Result<()>;
    async fn normalize(&self, path: &Path) -> Result<()>;
    async fn inspect(&self, path: &Path) -> Result<WindowsRuntimeSignature>;
    fn thumbprint(&self) -> &str;
    fn evidence_directory(&self) -> &Path;
    fn record(&self, event: Value);
    async fn wait(&self, milliseconds: u64) {
        tokio::time::sleep(Duration::from_millis(milliseconds)).await;
    }
    /// Numeric SignTool/process failure code; retries apply only to codes 1 and 2.
    fn failure_code(&self, error: &dsh_prelude::anyhow::Error) -> Option<i32>;
}

fn extension(path: &Path) -> String {
    path.extension()
        .map(|extension| format!(".{}", extension.to_string_lossy()))
        .unwrap_or_default()
}

/// Sign once, timestamp fresh copies at most three times, then atomically replace
/// the unchanged input. Any mismatch or verification failure retains evidence.
pub async fn complete_windows_signature(
    path: &Path,
    operations: &dyn WindowsTimestampOperations,
) -> Result<()> {
    let original = digest(path).await?;
    let staging = make_temp_dir("dsh-sign-", &std::env::temp_dir())?;
    let ext = extension(path);
    let mut publication: Option<PathBuf> = None;
    let mut completed = false;
    let mut retained = false;
    let outcome: Result<()> = async {
        let raw = staging.join(format!("raw{ext}"));
        let normalized = staging.join(format!("normalized{ext}"));
        ensure!(
            normalized.as_os_str().len() < 260,
            "Windows timestamp: temporary SignTool path exceeds MAX_PATH"
        );
        tokio::fs::copy(path, &raw).await?;
        ensure!(
            digest(&raw).await? == original,
            "Windows timestamp: input changed during staging"
        );
        operations.record(json!({ "type": "signature-staging", "path": path, "stagedPath": raw }));
        operations.sign(&raw).await?;
        let frozen = digest(&raw).await?;
        tokio::fs::copy(&raw, &normalized).await?;
        operations.normalize(&normalized).await?;
        let baseline = digest(&normalized).await?;
        for attempt in 1..=3_u32 {
            ensure!(
                digest(&raw).await? == frozen,
                "Windows timestamp: signed input changed"
            );
            let candidate = staging.join(format!("attempt-{attempt}{ext}"));
            tokio::fs::copy(&raw, &candidate).await?;
            ensure!(
                digest(&candidate).await? == frozen,
                "Windows timestamp: copy changed"
            );
            operations.record(json!({ "type": "timestamp-start", "path": path, "attempt": attempt }));
            let timestamped = operations.timestamp(&candidate).await;
            if let Err(error) = timestamped {
                let code = operations.failure_code(&error);
                operations.record(json!({ "type": "timestamp-failure", "path": path, "attempt": attempt, "code": code }));
                ensure!(
                    digest(&raw).await? == frozen,
                    "Windows timestamp: signed input changed after failure"
                );
                if attempt == 3 || !matches!(code, Some(1 | 2)) {
                    return Err(error);
                }
                operations.wait(u64::from(attempt) * 1000).await;
                continue;
            }
            let signature = operations.inspect(&candidate).await?;
            ensure!(
                signature.status == "Valid"
                    && signature.timestamped
                    && signature
                        .thumbprint
                        .as_deref()
                        .is_some_and(|thumbprint| thumbprint.eq_ignore_ascii_case(operations.thumbprint())),
                "Windows timestamp: completed signature verification failed"
            );
            tokio::fs::copy(&candidate, &normalized).await?;
            operations.normalize(&normalized).await?;
            ensure!(
                digest(&normalized).await? == baseline,
                "Windows timestamp: signing content changed"
            );
            ensure!(
                digest(&raw).await? == frozen && digest(path).await? == original,
                "Windows timestamp: input changed before publication"
            );
            let expected = digest(&candidate).await?;
            let publication_directory = make_temp_dir(
                ".complete-signature-",
                path.parent().ok_or_else(|| anyhow!("Windows timestamp: input has no parent"))?,
            )?;
            publication = Some(publication_directory.clone());
            let ready = publication_directory.join(format!("ready{ext}"));
            tokio::fs::copy(&candidate, &ready).await?;
            ensure!(
                digest(&ready).await? == expected && digest(path).await? == original,
                "Windows timestamp: input changed before publication"
            );
            tokio::fs::rename(&ready, path).await?;
            ensure!(
                digest(path).await? == expected,
                "Windows timestamp: committed bytes changed"
            );
            operations.record(json!({ "type": "timestamp-success", "path": path, "attempt": attempt }));
            completed = true;
            return Ok(());
        }
        unreachable!("the three-attempt loop either returns or errors")
    }
    .await;

    if let Err(error) = outcome {
        let evidence_result: Result<PathBuf> = (|| {
            let evidence = make_temp_dir("signature-failure-", operations.evidence_directory())?;
            copy_recursive(&staging, &evidence.join("files"))
                .context("Windows timestamp evidence copy failed")?;
            Ok(evidence)
        })();
        match evidence_result {
            Ok(evidence) => {
                operations.record(json!({ "type": "signature-failure-evidence", "path": path, "directory": evidence }));
                retained = true;
            }
            Err(evidence_error) => {
                if let Some(publication) = &publication {
                    remove_recursive(publication);
                }
                if completed || retained {
                    remove_recursive(&staging);
                }
                return Err(anyhow!(
                    "Windows signature failed and its evidence could not be retained: {error}; evidence: {evidence_error}"
                ));
            }
        }
        if let Some(publication) = &publication {
            remove_recursive(publication);
        }
        if completed || retained {
            remove_recursive(&staging);
        }
        return Err(error);
    }

    if let Some(publication) = &publication {
        remove_recursive(publication);
    }
    if completed || retained {
        remove_recursive(&staging);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn digest_rejects_directories_and_hashes_files() {
        let directory =
            std::env::temp_dir().join(format!("dsh-digest-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir(&directory).unwrap();
        assert!(digest(&directory).await.is_err());
        let file = directory.join("file.bin");
        fs::write(&file, b"abc").unwrap();
        assert_eq!(
            digest(&file).await.unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let _ = fs::remove_dir_all(&directory);
    }
}
