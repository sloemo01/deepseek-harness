//! Durable DeepSeek attachment-to-file-id index.

use std::collections::HashSet;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

use dsh_util_atomic_write::{
    FileLockOptions, WriteFileAtomicOptions, with_file_lock_io, write_file_atomic,
};

use super::types::{AttachmentId, DeepSeekFileId, DeepSeekFileScope, Headers, ImageVariantId};

/// One durable remote upload mapping. Unix times are milliseconds.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DeepSeekUploadRecord {
    pub scope: DeepSeekFileScope,
    pub attachment_id: AttachmentId,
    pub variant_id: ImageVariantId,
    pub file_id: DeepSeekFileId,
    pub bytes: u64,
    pub created_at: u64,
    pub expires_at: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct StoredIndex {
    #[serde(rename = "formatVersion")]
    pub format_version: u8,
    pub records: Vec<DeepSeekUploadRecord>,
}

/// Candidate commit outcome when another process already published a reusable upload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UploadIndexCommit {
    pub record: DeepSeekUploadRecord,
    pub accepted: bool,
}

/// Serialize credential headers as hash input only; never persist or log the result.
pub fn serialize_auth_headers(headers: &Headers) -> String {
    serde_json::to_string(&headers.iter().collect::<Vec<_>>())
        .expect("string header serialization is infallible")
}

/// Derive a non-secret stable index namespace without persisting or logging authentication headers.
pub fn deep_seek_file_scope(base_url: &str, credentials: &str) -> DeepSeekFileScope {
    let mut hash = Sha256::new();
    hash.update(base_url.trim_end_matches('/').as_bytes());
    hash.update([0]);
    hash.update(credentials.as_bytes());
    DeepSeekFileScope::new(
        hash.finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>(),
    )
}

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_owned())
}

fn valid_hex64(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}
fn valid_sha_id(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(valid_hex64)
}
fn positive_integer(value: Option<&Value>) -> Option<u64> {
    const MAX_SAFE: u64 = 9_007_199_254_740_991;
    let value = value?;
    value
        .as_u64()
        .or_else(|| {
            value.as_f64().and_then(|number| {
                (number.is_finite()
                    && number.fract() == 0.0
                    && number >= 0.0
                    && number <= MAX_SAFE as f64)
                    .then_some(number as u64)
            })
        })
        .filter(|number| *number <= MAX_SAFE)
}

fn parse_record(value: &Value) -> io::Result<DeepSeekUploadRecord> {
    let Some(record) = value.as_object() else {
        return Err(invalid(
            "llm-deepseek: upload index contains a non-object record",
        ));
    };
    let scope = record.get("scope").and_then(Value::as_str).unwrap_or("");
    let attachment_id = record
        .get("attachmentId")
        .and_then(Value::as_str)
        .unwrap_or("");
    let variant_id = record
        .get("variantId")
        .and_then(Value::as_str)
        .unwrap_or("");
    let file_id = record.get("fileId").and_then(Value::as_str).unwrap_or("");
    let bytes = positive_integer(record.get("bytes"));
    let created_at = positive_integer(record.get("createdAt"));
    let expires_at = positive_integer(record.get("expiresAt"));
    if !valid_hex64(scope)
        || !valid_sha_id(attachment_id)
        || !valid_sha_id(variant_id)
        || file_id.is_empty()
        || bytes.is_none()
        || created_at.is_none()
        || expires_at.is_none()
    {
        return Err(invalid(
            "llm-deepseek: upload index contains an invalid record",
        ));
    }
    // Wire validation above guarantees the exact oracle grammars, so branding
    // here mirrors the oracle's `brandString` after the same checks.
    Ok(DeepSeekUploadRecord {
        scope: DeepSeekFileScope::new(scope),
        attachment_id: AttachmentId::new(attachment_id)
            .expect("wire-validated attachment ids are non-empty"),
        variant_id: ImageVariantId::new(variant_id)
            .expect("wire-validated variant ids are non-empty"),
        file_id: DeepSeekFileId::new(file_id),
        bytes: bytes.unwrap(),
        created_at: created_at.unwrap(),
        expires_at: expires_at.unwrap(),
    })
}

/// Parse the versioned durable index, rejecting malformed and duplicate mappings.
pub fn parse_index(text: &str) -> io::Result<StoredIndex> {
    let value: Value = serde_json::from_str(text)
        .map_err(|_| invalid("llm-deepseek: upload index is not valid JSON"))?;
    let Some(index) = value.as_object() else {
        return Err(invalid("llm-deepseek: upload index is not an object"));
    };
    if positive_integer(index.get("formatVersion")) != Some(3) {
        return Err(invalid("llm-deepseek: unsupported upload index format"));
    }
    let Some(records) = index.get("records").and_then(Value::as_array) else {
        return Err(invalid("llm-deepseek: unsupported upload index format"));
    };
    let records = records
        .iter()
        .map(parse_record)
        .collect::<io::Result<Vec<_>>>()?;
    let mut keys = HashSet::new();
    for record in &records {
        if !keys.insert(format!("{}\0{}", record.scope, record.variant_id)) {
            return Err(invalid(
                "llm-deepseek: upload index contains duplicate mappings",
            ));
        }
    }
    Ok(StoredIndex {
        format_version: 3,
        records,
    })
}

fn reusable(record: &DeepSeekUploadRecord, now: u64, refresh_margin_ms: u64) -> bool {
    record.expires_at.saturating_sub(now) > refresh_margin_ms
}

fn empty_index() -> StoredIndex {
    StoredIndex {
        format_version: 3,
        records: Vec::new(),
    }
}

/// Atomic local index shared by every DeepSeek session in this DSH home.
pub struct DeepSeekUploadIndex {
    /// Absolute owner-private JSON index path.
    pub path: PathBuf,
}

impl Default for DeepSeekUploadIndex {
    fn default() -> Self {
        Self {
            path: dsh_util_home_paths::units::u075b::dsh_home_path(&[
                "llm-deepseek",
                "files-v3.json",
            ]),
        }
    }
}

impl DeepSeekUploadIndex {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    async fn load(&self, signal: Option<&CancellationToken>) -> io::Result<StoredIndex> {
        if signal.is_some_and(CancellationToken::is_cancelled) {
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "operation cancelled",
            ));
        }
        let bytes = match tokio::fs::read(&self.path).await {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(empty_index()),
            Err(error) => return Err(error),
        };
        let text = String::from_utf8_lossy(&bytes);
        Ok(parse_index(&text).unwrap_or_else(|_| empty_index()))
    }

    async fn save(&self, index: &StoredIndex) -> io::Result<()> {
        let mut text = serde_json::to_string_pretty(index)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        text.push('\n');
        write_file_atomic(
            &self.path,
            text,
            WriteFileAtomicOptions {
                mode: 0o600,
                dir_mode: Some(0o700),
            },
        )
        .await
    }

    async fn lock<T, F, Fut>(&self, operation: F) -> io::Result<T>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = io::Result<T>>,
    {
        if let Some(parent) = self.path.parent() {
            tokio::fs::create_dir_all(parent).await?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                if parent.exists() {
                    let _ =
                        tokio::fs::set_permissions(parent, std::fs::Permissions::from_mode(0o700))
                            .await;
                }
            }
        }
        with_file_lock_io(&self.path, operation, FileLockOptions::default())
            .await
            .map_err(|error| match error {
                dsh_util_atomic_write::WithFileLockError::LockTimeout(error) => {
                    io::Error::new(io::ErrorKind::WouldBlock, error.to_string())
                }
                dsh_util_atomic_write::WithFileLockError::Io(error)
                | dsh_util_atomic_write::WithFileLockError::Operation(error) => error,
            })
    }

    /// Read one reusable mapping.
    pub async fn get(
        &self,
        scope: &DeepSeekFileScope,
        variant_id: &ImageVariantId,
        now: u64,
        refresh_margin_ms: u64,
        signal: Option<&CancellationToken>,
    ) -> io::Result<Option<DeepSeekUploadRecord>> {
        let index = self.load(signal).await?;
        Ok(index
            .records
            .into_iter()
            .find(|candidate| candidate.scope == *scope && candidate.variant_id == *variant_id)
            .filter(|record| reusable(record, now, refresh_margin_ms)))
    }

    /// Publish a completed upload unless another process already published a reusable mapping.
    pub async fn commit(
        &self,
        candidate: DeepSeekUploadRecord,
        now: u64,
        refresh_margin_ms: u64,
    ) -> io::Result<UploadIndexCommit> {
        self.lock(|| async {
            let index = self.load(None).await?;
            if let Some(existing) = index.records.iter().find(|record| {
                record.scope == candidate.scope
                    && record.variant_id == candidate.variant_id
                    && reusable(record, now, refresh_margin_ms)
            }) {
                return Ok(UploadIndexCommit {
                    record: existing.clone(),
                    accepted: false,
                });
            }
            let mut records: Vec<_> = index
                .records
                .into_iter()
                .filter(|record| {
                    reusable(record, now, refresh_margin_ms)
                        && !(record.scope == candidate.scope
                            && record.variant_id == candidate.variant_id)
                })
                .collect();
            records.push(candidate.clone());
            self.save(&StoredIndex {
                format_version: 3,
                records,
            })
            .await?;
            Ok(UploadIndexCommit {
                record: candidate,
                accepted: true,
            })
        })
        .await
    }

    /// Remove exact mappings in one locked rewrite without deleting concurrently installed successors.
    pub async fn remove(
        &self,
        scope: &DeepSeekFileScope,
        generations: &[(ImageVariantId, DeepSeekFileId)],
    ) -> io::Result<()> {
        let invalidated: HashSet<String> = generations
            .iter()
            .map(|(variant, file)| format!("{variant}\0{file}"))
            .collect();
        self.lock(|| async {
            let index = self.load(None).await?;
            let original = index.records.len();
            let records: Vec<_> = index
                .records
                .into_iter()
                .filter(|record| {
                    !(record.scope == *scope
                        && invalidated
                            .contains(&format!("{}\0{}", record.variant_id, record.file_id)))
                })
                .collect();
            if records.len() != original {
                self.save(&StoredIndex {
                    format_version: 3,
                    records,
                })
                .await?;
            }
            Ok(())
        })
        .await
    }

    /// Remove every local mapping for one remote namespace.
    pub async fn clear(&self, scope: &DeepSeekFileScope) -> io::Result<()> {
        self.lock(|| async {
            let index = self.load(None).await?;
            let original = index.records.len();
            let records: Vec<_> = index
                .records
                .into_iter()
                .filter(|record| record.scope != *scope)
                .collect();
            if records.len() != original {
                self.save(&StoredIndex {
                    format_version: 3,
                    records,
                })
                .await?;
            }
            Ok(())
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(file_id: &str, expires: u64) -> DeepSeekUploadRecord {
        DeepSeekUploadRecord {
            scope: DeepSeekFileScope::new("a".repeat(64)),
            attachment_id: AttachmentId::new(format!("sha256:{}", "b".repeat(64))).unwrap(),
            variant_id: ImageVariantId::new(format!("sha256:{}", "c".repeat(64))).unwrap(),
            file_id: DeepSeekFileId::new(file_id),
            bytes: 1,
            created_at: 1,
            expires_at: expires,
        }
    }

    #[test]
    fn parses_and_rejects_bad_indexes() {
        let index = StoredIndex {
            format_version: 3,
            records: vec![record("f", 100)],
        };
        let text = serde_json::to_string(&index).unwrap();
        assert_eq!(parse_index(&text).unwrap().records[0].file_id.as_str(), "f");
        assert!(parse_index("{}").is_err());
        assert!(parse_index("[]").is_err());
    }

    #[tokio::test]
    async fn commit_reuses_live_mapping_and_removes_exact_generation() {
        let path =
            std::env::temp_dir().join(format!("dsh-upload-index-test-{}.json", std::process::id()));
        let _ = tokio::fs::remove_file(&path).await;
        let index = DeepSeekUploadIndex::new(&path);
        let first = index.commit(record("f1", 1_000), 10, 5).await.unwrap();
        assert!(first.accepted);
        let second = index.commit(record("f2", 1_000), 10, 5).await.unwrap();
        assert!(!second.accepted);
        assert_eq!(second.record.file_id.as_str(), "f1");
        index
            .remove(
                &first.record.scope,
                &[(first.record.variant_id.clone(), DeepSeekFileId::new("f1"))],
            )
            .await
            .unwrap();
        assert!(
            index
                .get(&first.record.scope, &first.record.variant_id, 10, 5, None)
                .await
                .unwrap()
                .is_none()
        );
        let _ = tokio::fs::remove_file(&path).await;
    }
}
