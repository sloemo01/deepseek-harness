//! Migration unit `u015b`: Windows signature cache.
//!
//! Port of `apps/desktop/scripts/windows-signature-cache.mjs`: cache complete signed
//! files; corrupt entries stop the caller before hardware access.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use crate::units::u015a::hash::sha256_hex;
use dsh_prelude::{serde_json, tokio};

fn digest(bytes: &[u8]) -> String {
    sha256_hex(bytes)
}

/// Oracle key material serialization: `JSON.stringify({version: 1, inputDigest, identity})`
/// preserves insertion order, so the digest input is built byte-exactly rather than through
/// a map with sorted keys.
fn oracle_key_material(input_digest: &str, identity: &str) -> String {
    format!(
        r#"{{"version":1,"inputDigest":{},"identity":{}}}"#,
        serde_json::to_string(input_digest).unwrap_or_default(),
        serde_json::to_string(identity).unwrap_or_default()
    )
}

/// Oracle record serialization: `JSON.stringify({version: 1, key, inputDigest, identity, signedDigest})`.
fn oracle_record_json(
    key: &str,
    input_digest: &str,
    identity: &str,
    signed_digest: &str,
) -> String {
    format!(
        r#"{{"version":1,"key":{},"inputDigest":{},"identity":{},"signedDigest":{}}}"#,
        serde_json::to_string(key).unwrap_or_default(),
        serde_json::to_string(input_digest).unwrap_or_default(),
        serde_json::to_string(identity).unwrap_or_default(),
        serde_json::to_string(signed_digest).unwrap_or_default()
    )
}

fn is_hex64(value: &str) -> bool {
    value.len() == 64
        && value
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

async fn regular_file(path: &Path) -> Result<Vec<u8>, String> {
    let stat = tokio::fs::symlink_metadata(path)
        .await
        .map_err(|error| error.to_string())?;
    if !stat.is_file() || stat.file_type().is_symlink() {
        return Err(format!(
            "signature cache: expected regular file: {}",
            path.display()
        ));
    }
    tokio::fs::read(path)
        .await
        .map_err(|error| error.to_string())
}

fn normalize(path: &Path) -> String {
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let text = resolved.to_string_lossy().to_string();
    if cfg!(windows) {
        text.to_lowercase()
    } else {
        text
    }
}

async fn directory(path: &Path) -> Result<(), String> {
    let stat = tokio::fs::symlink_metadata(path)
        .await
        .map_err(|error| error.to_string())?;
    let real = tokio::fs::canonicalize(path)
        .await
        .map_err(|error| error.to_string())?;
    if !stat.is_dir() || stat.file_type().is_symlink() || normalize(&real) != normalize(path) {
        return Err(format!(
            "signature cache: expected unlinked directory: {}",
            path.display()
        ));
    }
    Ok(())
}

/// Authenticode facts consulted by the cache verifier, mirroring the oracle's
/// `inspectWindowsRuntimeSignature` result shape.
pub struct CacheSignature {
    pub status: String,
    pub timestamped: bool,
    pub thumbprint: Option<String>,
}

fn valid_signature(signature: &CacheSignature, thumbprint: &str) -> bool {
    signature.status == "Valid"
        && signature.timestamped
        && signature
            .thumbprint
            .as_deref()
            .is_some_and(|actual| actual.eq_ignore_ascii_case(thumbprint))
}

/// Include the public certificate and every file that controls signing output in the
/// policy identity. Content identity is independent of installation paths and PIN values.
pub async fn signature_cache_identity(files: &[&Path]) -> Result<String, String> {
    let mut hashes = Vec::new();
    for path in files {
        hashes.push(digest(&regular_file(path).await?));
    }
    Ok(digest(
        serde_json::to_string(&hashes)
            .unwrap_or_default()
            .as_bytes(),
    ))
}

struct CacheRecord {
    key: String,
    input_digest: String,
    identity: String,
    signed_digest: String,
}

async fn read_cache_entry(entry: &Path, key: &str) -> Result<CacheRecord, String> {
    directory(entry).await?;
    let text = String::from_utf8(
        regular_file(&entry.join("record.json"))
            .await
            .map_err(|_| "signature cache: invalid input record".to_string())?,
    )
    .map_err(|_| "signature cache: invalid input record".to_string())?;
    let record: serde_json::Value = serde_json::from_str(&text)
        .map_err(|_| "signature cache: invalid input record".to_string())?;
    let object = record
        .as_object()
        .ok_or("signature cache: invalid input record")?;
    let input_digest = object
        .get("inputDigest")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let identity = object.get("identity").and_then(|v| v.as_str());
    let signed_digest = object
        .get("signedDigest")
        .and_then(|v| v.as_str())
        .unwrap_or("");
    let key_matches =
        digest(oracle_key_material(input_digest, identity.unwrap_or("")).as_bytes()) == key;
    if object.get("version").and_then(|v| v.as_u64()) != Some(1)
        || object.get("key").and_then(|v| v.as_str()) != Some(key)
        || !is_hex64(input_digest)
        || identity.is_none()
        || !is_hex64(signed_digest)
        || !key_matches
    {
        return Err("signature cache: invalid input record".to_string());
    }
    if digest(&regular_file(&entry.join("payload")).await?) != signed_digest {
        return Err("signature cache: corrupt signed payload".to_string());
    }
    Ok(CacheRecord {
        key: key.to_string(),
        input_digest: input_digest.to_string(),
        identity: identity.unwrap_or_default().to_string(),
        signed_digest: signed_digest.to_string(),
    })
}

pub struct SignatureCacheMigrationOptions {
    /// Validated source cache directory.
    pub source: PathBuf,
    /// Private destination cache directory.
    pub root: PathBuf,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MigrationCounts {
    pub published: u64,
    pub retained: u64,
    pub skipped: u64,
}

/// Import complete integrity-checked entries while the caller holds the signing-stage lock.
/// Existing valid entries win even when timestamp bytes differ. `record` receives the audit
/// events emitted by the oracle.
pub async fn migrate_signature_cache(
    options: &SignatureCacheMigrationOptions,
    mut record: impl FnMut(serde_json::Value),
) -> Result<MigrationCounts, String> {
    if normalize(&options.source).to_lowercase() == normalize(&options.root).to_lowercase() {
        return Err("signature cache: migration source equals destination".to_string());
    }
    directory(&options.source).await?;
    tokio::fs::create_dir_all(&options.root)
        .await
        .map_err(|error| error.to_string())?;
    directory(&options.root).await?;
    let mut counts = MigrationCounts::default();
    let mut entries = tokio::fs::read_dir(&options.source)
        .await
        .map_err(|error| error.to_string())?;
    while let Some(item) = entries
        .next_entry()
        .await
        .map_err(|error| error.to_string())?
    {
        let key = item.file_name().to_string_lossy().to_string();
        if !is_hex64(&key) {
            counts.skipped += 1;
            record(serde_json::json!({
                "type": "signature-cache-migration-skipped",
                "reason": "not-complete-entry-name",
            }));
            continue;
        }
        let source = options.source.join(&key);
        read_cache_entry(&source, &key).await?;
        let target = options.root.join(&key);
        let exists = tokio::fs::symlink_metadata(&target).await.is_ok();
        if exists {
            read_cache_entry(&target, &key).await?;
            counts.retained += 1;
            continue;
        }
        let staging = create_staging(&options.root, ".publish-").await?;
        let result: Result<(), String> = async {
            tokio::fs::copy(source.join("record.json"), staging.join("record.json"))
                .await
                .map_err(|error| error.to_string())?;
            tokio::fs::copy(source.join("payload"), staging.join("payload"))
                .await
                .map_err(|error| error.to_string())?;
            read_cache_entry(&staging, &key).await?;
            tokio::fs::rename(&staging, &target)
                .await
                .map_err(|error| error.to_string())?;
            Ok(())
        }
        .await;
        let _ = tokio::fs::remove_dir_all(&staging).await;
        result?;
        counts.published += 1;
    }
    Ok(counts)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MaintenanceCounts {
    pub entries: u64,
    pub bytes: u64,
    pub incomplete: u64,
}

/// Count or explicitly clear complete entries while the caller holds the signing-stage lock.
/// Incomplete entries are left untouched.
pub async fn maintain_signature_cache(
    root: &Path,
    clear: bool,
) -> Result<MaintenanceCounts, String> {
    directory(root).await?;
    let mut counts = MaintenanceCounts::default();
    let mut entries = tokio::fs::read_dir(root)
        .await
        .map_err(|error| error.to_string())?;
    while let Some(item) = entries
        .next_entry()
        .await
        .map_err(|error| error.to_string())?
    {
        let name = item.file_name().to_string_lossy().to_string();
        if !is_hex64(&name) {
            counts.incomplete += 1;
            continue;
        }
        let entry = root.join(&name);
        directory(&entry).await?;
        let mut files = Vec::new();
        let mut listing = tokio::fs::read_dir(&entry)
            .await
            .map_err(|error| error.to_string())?;
        while let Some(file) = listing
            .next_entry()
            .await
            .map_err(|error| error.to_string())?
        {
            files.push(file.file_name().to_string_lossy().to_string());
        }
        files.sort();
        if files.len() != 2
            || !files.iter().any(|f| f == "record.json")
            || !files.iter().any(|f| f == "payload")
        {
            return Err("signature cache: unexpected files prevent cache maintenance".to_string());
        }
        for file in &files {
            let stat = tokio::fs::symlink_metadata(entry.join(file))
                .await
                .map_err(|error| error.to_string())?;
            if !stat.is_file() || stat.file_type().is_symlink() {
                return Err("signature cache: expected a regular entry file".to_string());
            }
            counts.bytes += stat.len();
        }
        if clear {
            let retired = root.join(format!(".clear-{}", dsh_prelude::uuid::Uuid::new_v4()));
            tokio::fs::rename(&entry, &retired)
                .await
                .map_err(|error| error.to_string())?;
            for file in &files {
                tokio::fs::remove_file(retired.join(file))
                    .await
                    .map_err(|error| error.to_string())?;
            }
            tokio::fs::remove_dir(&retired)
                .await
                .map_err(|error| error.to_string())?;
        }
        counts.entries += 1;
    }
    Ok(counts)
}

async fn create_staging(root: &Path, prefix: &str) -> Result<PathBuf, String> {
    for _ in 0..32 {
        let candidate = root.join(format!("{prefix}{}", dsh_prelude::uuid::Uuid::new_v4()));
        match tokio::fs::create_dir(&candidate).await {
            Ok(()) => return Ok(candidate),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error.to_string()),
        }
    }
    Err("signature cache: cannot allocate staging directory".to_string())
}

/// One signing configuration, mirroring the oracle signer call shape.
pub struct SignConfiguration {
    pub path: PathBuf,
    pub hash: String,
    pub is_nest: bool,
}

#[derive(Clone, Debug, Default)]
pub struct CacheStatistics {
    pub hits: u64,
    pub misses: u64,
    pub published: u64,
    pub retained: u64,
    pub signing_calls: u64,
    pub validation_failures: u64,
    pub verification_ms: f64,
    pub restore_ms: f64,
    pub signing_ms: f64,
}

/// Supervised hardware signing operation supplied by integration.
#[dsh_prelude::async_trait]
pub trait SupervisedSign: Send + Sync {
    async fn sign(&self, configuration: &SignConfiguration) -> Result<(), String>;
}

/// Public-key signature inspection supplied by integration.
#[dsh_prelude::async_trait]
pub trait SignatureInspect: Send + Sync {
    async fn inspect(&self, path: &Path) -> Result<CacheSignature, String>;
}

/// Audit sink for cache events; events are credential-free whitelisted fields.
pub trait CacheAuditSink: Send + Sync {
    fn record(&self, event: serde_json::Value);
}

impl<F: Fn(serde_json::Value) + Send + Sync> CacheAuditSink for F {
    fn record(&self, event: serde_json::Value) {
        self(event)
    }
}

/// Serial, fail-stop signer plus hardware-free restores wrapped around a supervised signer.
/// Cache hits still verify trust and timestamp before replacing the target bytes.
pub struct CachedSigner {
    root: PathBuf,
    identity: String,
    thumbprint: String,
    sign: Arc<dyn SupervisedSign>,
    inspect: Arc<dyn SignatureInspect>,
    record: Arc<dyn CacheAuditSink>,
    statistics: Arc<std::sync::Mutex<CacheStatistics>>,
    serialization: tokio::sync::Mutex<()>,
}

impl CachedSigner {
    pub fn new(
        root: PathBuf,
        identity: String,
        thumbprint: String,
        sign: Arc<dyn SupervisedSign>,
        inspect: Arc<dyn SignatureInspect>,
        record: Arc<dyn CacheAuditSink>,
    ) -> Self {
        Self {
            root,
            identity,
            thumbprint,
            sign,
            inspect,
            record,
            statistics: Arc::new(std::sync::Mutex::new(CacheStatistics::default())),
            serialization: tokio::sync::Mutex::new(()),
        }
    }

    fn stat(&self, update: impl FnOnce(&mut CacheStatistics)) {
        if let Ok(mut guard) = self.statistics.lock() {
            update(&mut guard);
        }
    }

    fn event(&self, event: serde_json::Value) {
        self.record.record(event);
    }

    async fn verify(&self, path: &Path) -> Result<(), String> {
        let start = Instant::now();
        let result = async {
            let signature = self.inspect.inspect(path).await?;
            if !valid_signature(&signature, &self.thumbprint) {
                return Err("signature cache: invalid signature".to_string());
            }
            Ok(())
        }
        .await;
        let elapsed = start.elapsed().as_secs_f64() * 1000.0;
        self.stat(|stats| stats.verification_ms += elapsed);
        result
    }

    async fn read_entry(
        &self,
        entry: &Path,
        key: &str,
        input_digest: &str,
    ) -> Result<CacheRecord, String> {
        let record = read_cache_entry(entry, key).await?;
        if record.input_digest != input_digest || record.identity != self.identity {
            return Err("signature cache: invalid input record".to_string());
        }
        Ok(record)
    }

    async fn sign_internal(
        &self,
        configuration: &SignConfiguration,
        restore_only: bool,
    ) -> Result<bool, String> {
        if configuration.hash != "sha256" || configuration.is_nest {
            return Err(
                "signature cache: only unsigned SHA-256 runtime files are supported".to_string(),
            );
        }
        let input_digest = digest(&regular_file(&configuration.path).await?);
        let key = digest(oracle_key_material(&input_digest, &self.identity).as_bytes());
        tokio::fs::create_dir_all(&self.root)
            .await
            .map_err(|error| error.to_string())?;
        directory(&self.root).await?;
        let entry = self.root.join(&key);
        let hit = tokio::fs::symlink_metadata(&entry).await.is_ok();
        if hit {
            let start = Instant::now();
            let outcome = self
                .restore(&configuration.path, &entry, &key, &input_digest)
                .await;
            let elapsed = start.elapsed().as_secs_f64() * 1000.0;
            self.stat(|stats| stats.restore_ms += elapsed);
            match outcome {
                Ok(()) => {
                    self.stat(|stats| stats.hits += 1);
                    self.event(serde_json::json!({
                        "type": "signature-cache-hit",
                        "key": key,
                        "path": configuration.path.to_string_lossy(),
                    }));
                    return Ok(true);
                }
                Err(error) => {
                    self.stat(|stats| stats.validation_failures += 1);
                    self.event(serde_json::json!({
                        "type": "signature-cache-validation-failed",
                        "key": key,
                        "path": configuration.path.to_string_lossy(),
                    }));
                    return Err(error);
                }
            }
        }
        if restore_only {
            return Ok(false);
        }
        self.stat(|stats| {
            stats.misses += 1;
            stats.signing_calls += 1;
        });
        self.event(serde_json::json!({
            "type": "signature-cache-miss",
            "key": key,
            "path": configuration.path.to_string_lossy(),
        }));
        let start = Instant::now();
        let sign_result = self.sign.sign(configuration).await;
        let elapsed = start.elapsed().as_secs_f64() * 1000.0;
        self.stat(|stats| stats.signing_ms += elapsed);
        sign_result?;
        if let Err(error) = self.verify(&configuration.path).await {
            self.stat(|stats| stats.validation_failures += 1);
            self.event(serde_json::json!({
                "type": "signature-cache-validation-failed",
                "key": key,
                "path": configuration.path.to_string_lossy(),
            }));
            return Err(format!(
                "signature cache: new signature verification failed: {error}"
            ));
        }
        let staging = create_staging(&self.root, ".publish-").await?;
        let publish = self
            .publish(&configuration.path, &entry, &staging, &key, &input_digest)
            .await;
        let _ = tokio::fs::remove_dir_all(&staging).await;
        publish?;
        Ok(false)
    }

    async fn restore(
        &self,
        target: &Path,
        entry: &Path,
        key: &str,
        input_digest: &str,
    ) -> Result<(), String> {
        let record = self.read_entry(entry, key, input_digest).await?;
        let parent = target.parent().unwrap_or_else(|| Path::new("."));
        let staging = create_staging(parent, ".signature-restore-").await?;
        let outcome: Result<(), String> = async {
            let candidate = staging.join(
                target
                    .file_name()
                    .ok_or_else(|| "signature cache: invalid input record".to_string())?,
            );
            tokio::fs::copy(entry.join("payload"), &candidate)
                .await
                .map_err(|error| error.to_string())?;
            if digest(&regular_file(&candidate).await?) != record.signed_digest {
                return Err("signature cache: restore changed signed bytes".to_string());
            }
            self.verify(&candidate)
                .await
                .map_err(|error| format!("signature cache: invalid cached signature: {error}"))?;
            if digest(&regular_file(target).await?) != input_digest {
                return Err("signature cache: target changed before restore".to_string());
            }
            tokio::fs::rename(&candidate, target)
                .await
                .map_err(|error| error.to_string())?;
            Ok(())
        }
        .await;
        let _ = tokio::fs::remove_dir_all(&staging).await;
        outcome
    }

    async fn publish(
        &self,
        signed_path: &Path,
        entry: &Path,
        staging: &Path,
        key: &str,
        input_digest: &str,
    ) -> Result<(), String> {
        tokio::fs::copy(signed_path, staging.join("payload"))
            .await
            .map_err(|error| error.to_string())?;
        let signed_digest = digest(&regular_file(&staging.join("payload")).await?);
        if signed_digest != digest(&regular_file(signed_path).await?) {
            return Err("signature cache: signed file changed during publication".to_string());
        }
        write_exclusive(
            &staging.join("record.json"),
            oracle_record_json(key, input_digest, &self.identity, &signed_digest).as_bytes(),
        )
        .await?;
        let mut published = false;
        match tokio::fs::rename(staging, entry).await {
            Ok(()) => published = true,
            Err(error) => {
                let kind = error.kind();
                let retriable = matches!(
                    kind,
                    std::io::ErrorKind::AlreadyExists
                        | std::io::ErrorKind::DirectoryNotEmpty
                        | std::io::ErrorKind::PermissionDenied
                );
                if !retriable {
                    return Err(error.to_string());
                }
                if let Err(validation_error) = self.read_entry(entry, key, input_digest).await {
                    self.stat(|stats| stats.validation_failures += 1);
                    self.event(serde_json::json!({
                        "type": "signature-cache-validation-failed",
                        "key": key,
                        "path": signed_path.to_string_lossy(),
                    }));
                    return Err(validation_error);
                }
            }
        }
        if published {
            self.stat(|stats| stats.published += 1);
        } else {
            self.stat(|stats| stats.retained += 1);
        }
        self.event(serde_json::json!({
            "type": if published { "signature-cache-published" } else { "signature-cache-retained" },
            "key": key,
            "path": signed_path.to_string_lossy(),
        }));
        Ok(())
    }

    /// Sign through the serialized cache path; concurrent callers queue behind the active
    /// operation exactly like the oracle's promise chain.
    pub async fn sign(&self, configuration: &SignConfiguration) -> Result<(), String> {
        let _permit = self.serialization.lock().await;
        self.sign_internal(configuration, false).await.map(|_| ())
    }

    /// Restore without hardware access; `Ok(false)` when no complete entry exists.
    pub async fn restore_only(&self, configuration: &SignConfiguration) -> Result<bool, String> {
        self.sign_internal(configuration, true).await
    }

    /// Cache summary in the oracle's shape: statistics plus derived avoided signing calls.
    pub fn summary(&self) -> serde_json::Value {
        let stats = self
            .statistics
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default();
        serde_json::json!({
            "root": self.root.to_string_lossy(),
            "identity": self.identity,
            "hits": stats.hits,
            "misses": stats.misses,
            "published": stats.published,
            "retained": stats.retained,
            "signingCalls": stats.signing_calls,
            "validationFailures": stats.validation_failures,
            "verificationMs": stats.verification_ms,
            "restoreMs": stats.restore_ms,
            "signingMs": stats.signing_ms,
            "avoidedSigningCalls": stats.hits,
        })
    }
}

async fn write_exclusive(path: &Path, contents: &[u8]) -> Result<(), String> {
    use tokio::io::AsyncWriteExt;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    let mut file = tokio::fs::OpenOptions::from(options)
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
    fn hex64_requires_lowercase() {
        assert!(is_hex64(&"a".repeat(64)));
        assert!(!is_hex64(&"A".repeat(64)));
        assert!(!is_hex64(&"a".repeat(63)));
    }

    #[tokio::test]
    async fn maintain_counts_and_clears_entries() {
        let root = std::env::temp_dir().join(format!(
            "dsh-sigcache-test-{}",
            dsh_prelude::uuid::Uuid::new_v4()
        ));
        tokio::fs::create_dir_all(&root).await.unwrap();
        let root = tokio::fs::canonicalize(&root).await.unwrap();
        let key = "a".repeat(64);
        let entry = root.join(&key);
        tokio::fs::create_dir(&entry).await.unwrap();
        tokio::fs::write(entry.join("record.json"), b"{}")
            .await
            .unwrap();
        tokio::fs::write(entry.join("payload"), b"payload-bytes")
            .await
            .unwrap();
        tokio::fs::write(root.join("stray-file"), b"x")
            .await
            .unwrap();

        let counts = maintain_signature_cache(&root, false).await.unwrap();
        assert_eq!(counts.entries, 1);
        assert_eq!(counts.bytes, 2 + "payload-bytes".len() as u64);
        assert_eq!(counts.incomplete, 1);

        let cleared = maintain_signature_cache(&root, true).await.unwrap();
        assert_eq!(cleared.entries, 1);
        assert!(!entry.exists());
        tokio::fs::remove_dir_all(&root).await.unwrap();
    }

    #[tokio::test]
    async fn identity_depends_on_contents_not_paths() {
        let root = std::env::temp_dir().join(format!(
            "dsh-sigcache-id-{}",
            dsh_prelude::uuid::Uuid::new_v4()
        ));
        tokio::fs::create_dir_all(&root).await.unwrap();
        let root = tokio::fs::canonicalize(&root).await.unwrap();
        let a = root.join("a.bin");
        let b = root.join("b.bin");
        tokio::fs::write(&a, b"same").await.unwrap();
        tokio::fs::write(&b, b"same").await.unwrap();
        let first = signature_cache_identity(&[a.as_path()]).await.unwrap();
        let second = signature_cache_identity(&[b.as_path()]).await.unwrap();
        assert_eq!(first, second);
        tokio::fs::remove_dir_all(&root).await.unwrap();
    }
}
