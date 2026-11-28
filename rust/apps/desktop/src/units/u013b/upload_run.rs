//! Durable, credential-free evidence and input fingerprints for Desktop uploads.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use base64::Engine;
use dsh_prelude::async_trait;
use dsh_prelude::chrono::Utc;
use dsh_prelude::serde_json::Value;
use sha2::{Digest, Sha256, Sha512};

/// Upload input bytes either owned inline or streamed from a file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DesktopUploadSource {
    Path(PathBuf),
    Contents(Vec<u8>),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopUploadArtifact {
    pub key: String,
    pub source: DesktopUploadSource,
    pub content_type: String,
    pub channel_metadata: Option<String>,
    pub content_disposition: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopUploadFingerprint {
    pub size: u64,
    pub sha512: String,
    pub md5: String,
}

/// Fingerprint input bytes exactly once in stream order.
pub fn fingerprint_upload_artifact(
    artifact: &DesktopUploadArtifact,
) -> io::Result<DesktopUploadFingerprint> {
    let mut sha512 = Sha512::new();
    let mut md5_context = md5::Context::new();
    let mut size = 0_u64;
    let mut consume = |bytes: &[u8]| {
        size += bytes.len() as u64;
        sha512.update(bytes);
        md5_context.consume(bytes);
    };
    match &artifact.source {
        DesktopUploadSource::Contents(bytes) => consume(bytes),
        DesktopUploadSource::Path(path) => {
            let mut file = fs::File::open(path)?;
            let mut buffer = [0_u8; 64 * 1024];
            loop {
                let read = file.read(&mut buffer)?;
                if read == 0 {
                    break;
                }
                consume(&buffer[..read]);
            }
        }
    }
    Ok(DesktopUploadFingerprint {
        size,
        sha512: base64::engine::general_purpose::STANDARD.encode(sha512.finalize()),
        md5: base64::engine::general_purpose::STANDARD.encode(md5_context.compute().0),
    })
}

const FAILURE_CODES: [&str; 16] = [
    "AccessDenied",
    "InternalError",
    "NoSuchBucket",
    "BadDigest",
    "SignatureDoesNotMatch",
    "RequestTimeout",
    "TimeoutError",
    "AbortError",
    "ECONNRESET",
    "ETIMEDOUT",
    "ENOTFOUND",
    "ENOSPC",
    "EACCES",
    "EPERM",
    "ENOENT",
    "UNCLASSIFIED",
];

/// Extract only allowlisted receipt facts.
pub fn upload_receipt(status_code: Option<u16>, request_id: Option<&str>) -> Value {
    let mut object = dsh_prelude::serde_json::Map::new();
    if let Some(status) = status_code {
        object.insert("httpStatus".into(), status.into());
    }
    if let Some(id) = request_id.filter(|id| {
        !id.is_empty()
            && id.len() <= 256
            && id.bytes().all(|byte| {
                byte.is_ascii_alphanumeric()
                    || matches!(byte, b'_' | b'+' | b'/' | b'=' | b'.' | b'-')
            })
    }) {
        object.insert("requestId".into(), id.into());
    }
    Value::Object(object)
}

/// Failure facts with fixed classifications and no message text.
pub fn upload_failure_receipt(
    code: Option<&str>,
    name: Option<&str>,
    status_code: Option<u16>,
    request_id: Option<&str>,
) -> Value {
    let error_code = [code, name]
        .into_iter()
        .flatten()
        .find(|code| FAILURE_CODES.contains(code))
        .unwrap_or("UNCLASSIFIED");
    let mut object = dsh_prelude::serde_json::Map::new();
    object.insert("errorCode".into(), error_code.into());
    if let Value::Object(receipt) = upload_receipt(status_code, request_id) {
        object.extend(receipt);
    }
    Value::Object(object)
}

/// Append one flushed JSONL packaging event. Keys and values must already be credential-free.
pub fn record_packaging_event(directory: &Path, event: Value) -> io::Result<()> {
    use std::io::Write;
    let mut record = dsh_prelude::serde_json::Map::new();
    record.insert("time".into(), Utc::now().to_rfc3339().into());
    if let Value::Object(fields) = event {
        record.extend(fields);
    }
    let mut file = fs::OpenOptions::new()
        .append(true)
        .open(directory.join("events.jsonl"))?;
    writeln!(file, "{}", Value::Object(record))?;
    file.sync_data()
}

/// Upload evidence filenames written around every attempt.
pub fn upload_record_files(directory: &Path) -> [PathBuf; 3] {
    [
        directory.join("events.jsonl"),
        directory.join("plan.json"),
        directory.join("result.json"),
    ]
}

/// Validated release upload metadata. Credential values are deliberately absent.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopUploadPlan {
    pub environment: String,
    pub target: String,
    pub version: String,
    pub bucket: String,
    pub public_url: String,
    pub artifacts: Vec<DesktopUploadArtifact>,
}

/// One streamed object write request. `body` is a borrowed immutable source, so a
/// conforming adapter cannot replay or mutate it internally.
pub struct DesktopCosPutRequest<'a> {
    pub bucket: &'a str,
    pub region: &'a str,
    pub key: &'a str,
    pub body: &'a DesktopUploadSource,
    pub content_length: u64,
    pub content_type: &'a str,
    pub content_md5: &'a str,
    pub content_disposition: Option<&'a str>,
}

/// Allowlisted response facts returned by the caller-owned COS adapter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopCosResponse {
    pub status_code: Option<u16>,
    pub request_id: Option<String>,
}

/// Structured COS failure without free-text secrets or diagnostics.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DesktopCosError {
    pub code: Option<String>,
    pub name: Option<String>,
    pub status_code: Option<u16>,
    pub request_id: Option<String>,
}

/// Narrow local facade for the missing cross-lane COS client owner. The native
/// uploader owns evidence and one-attempt ordering; the integrator injects the
/// authenticated client implementation.
#[async_trait]
pub trait DesktopCosClient {
    async fn put_object<'a>(
        &'a self,
        request: DesktopCosPutRequest<'a>,
    ) -> Result<DesktopCosResponse, DesktopCosError>;
}

fn write_private_new(path: &Path, contents: &[u8]) -> io::Result<()> {
    use std::io::Write;
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(contents)?;
    file.sync_data()
}

fn artifact_evidence(
    artifact: &DesktopUploadArtifact,
    fingerprint: &DesktopUploadFingerprint,
) -> Value {
    let mut object = dsh_prelude::serde_json::Map::new();
    object.insert("key".into(), artifact.key.clone().into());
    match &artifact.source {
        DesktopUploadSource::Path(path) => {
            object.insert("path".into(), path.display().to_string().into());
        }
        DesktopUploadSource::Contents(bytes) => {
            object.insert("contents".into(), bytes.clone().into());
        }
    }
    object.insert("contentType".into(), artifact.content_type.clone().into());
    if let Some(metadata) = &artifact.channel_metadata {
        object.insert("channelMetadata".into(), metadata.clone().into());
    }
    if let Some(disposition) = &artifact.content_disposition {
        object.insert("contentDisposition".into(), disposition.clone().into());
    }
    object.insert("size".into(), fingerprint.size.into());
    object.insert("sha512".into(), fingerprint.sha512.clone().into());
    object.insert("md5".into(), fingerprint.md5.clone().into());
    Value::Object(object)
}

fn source_sha256() -> Value {
    let mut object = dsh_prelude::serde_json::Map::new();
    object.insert(
        "rust/apps/desktop/src/units/u013b/upload_run.rs".into(),
        hex::encode(Sha256::digest(include_bytes!("upload_run.rs"))).into(),
    );
    Value::Object(object)
}

/// Upload an already validated plan with one streamed PUT per object and durable
/// evidence before and after every write. This function intentionally performs
/// no retry: a confirmed PUT is the only write for its key.
pub async fn upload_desktop_release(
    plan: &DesktopUploadPlan,
    cos: &impl DesktopCosClient,
    records_root: &Path,
) -> Result<PathBuf, String> {
    fs::create_dir_all(records_root).map_err(|error| error.to_string())?;
    let nonce = format!(
        "{}-{}",
        std::process::id(),
        Utc::now().timestamp_nanos_opt().unwrap_or_default()
    );
    let directory = records_root.join(format!("{}-{}-{nonce}", plan.environment, plan.target));
    fs::create_dir(&directory).map_err(|error| error.to_string())?;
    println!("desktop upload: record {}", directory.display());
    let started_at = Utc::now().to_rfc3339();
    let mut stage = "prepare".to_string();
    let mut key = None::<String>;
    let mut confirmed_puts = 0_u64;
    let mut success = false;
    let mut failure = Value::Null;
    let result: Result<PathBuf, String> = async {
        write_private_new(&directory.join("events.jsonl"), b"").map_err(|error| error.to_string())?;
        record_packaging_event(
            &directory,
            dsh_prelude::serde_json::json!({
                "type":"upload-start",
                "environment":plan.environment.clone(),
                "target":plan.target.clone(),
                "version":plan.version.clone(),
            }),
        )
        .map_err(|error| error.to_string())?;
        let mut artifacts = Vec::new();
        for artifact in &plan.artifacts {
            stage = "hash-input".into();
            key = Some(artifact.key.clone());
            let fingerprint = fingerprint_upload_artifact(artifact).map_err(|error| error.to_string())?;
            artifacts.push((artifact, fingerprint));
        }
        let plan_document = dsh_prelude::serde_json::json!({
            "schemaVersion":1,
            "environment":plan.environment.clone(),
            "target":plan.target.clone(),
            "version":plan.version.clone(),
            "bucket":plan.bucket.clone(),
            "publicUrl":plan.public_url.clone(),
            "maxAttempts":1,
            "sourceSha256":source_sha256(),
            "artifacts":artifacts.iter().map(|(artifact,fingerprint)| artifact_evidence(artifact,fingerprint)).collect::<Vec<_>>(),
        });
        write_private_new(
            &directory.join("plan.json"),
            format!("{}
", dsh_prelude::serde_json::to_string_pretty(&plan_document).unwrap_or_default()).as_bytes(),
        )
        .map_err(|error| error.to_string())?;
        for (artifact, expected) in &artifacts {
            key = Some(artifact.key.clone());
            stage = "verify-input".into();
            let current = fingerprint_upload_artifact(artifact).map_err(|error| error.to_string())?;
            if current.sha512 != expected.sha512 || current.size != expected.size {
                return Err("desktop upload: input changed".to_string());
            }
            stage = "put".into();
            record_packaging_event(
                &directory,
                dsh_prelude::serde_json::json!({
                    "type":"put-intent",
                    "key":artifact.key.clone(),
                    "size":expected.size,
                    "sha512":expected.sha512.clone(),
                    "channelMetadata":artifact.channel_metadata.clone(),
                }),
            )
            .map_err(|error| error.to_string())?;
            let request = DesktopCosPutRequest {
                bucket: &plan.bucket,
                region: "ap-beijing",
                key: &artifact.key,
                body: &artifact.source,
                content_length: expected.size,
                content_type: &artifact.content_type,
                content_md5: &expected.md5,
                content_disposition: artifact.content_disposition.as_deref(),
            };
            let response = cos.put_object(request).await.map_err(|error| {
                failure = upload_failure_receipt(
                    error.code.as_deref(),
                    error.name.as_deref(),
                    error.status_code,
                    error.request_id.as_deref(),
                );
                "cos put failed".to_string()
            })?;
            confirmed_puts += 1;
            stage = "record-response".into();
            let mut event = dsh_prelude::serde_json::Map::new();
            event.insert("type".into(), "put-confirmed".into());
            event.insert("key".into(), artifact.key.clone().into());
            event.insert("attempts".into(), 1.into());
            if let Value::Object(receipt) = upload_receipt(response.status_code, response.request_id.as_deref()) {
                event.extend(receipt);
            }
            record_packaging_event(&directory, Value::Object(event)).map_err(|error| error.to_string())?;
            println!("desktop upload: uploaded {}", artifact.key);
        }
        stage = "complete".into();
        record_packaging_event(
            &directory,
            dsh_prelude::serde_json::json!({"type":"upload-complete","confirmedPuts":confirmed_puts}),
        )
        .map_err(|error| error.to_string())?;
        success = true;
        Ok(directory.clone())
    }
    .await;
    if failure.is_null() && result.is_err() {
        failure = upload_failure_receipt(None, None, None, None);
    }
    let result_document = dsh_prelude::serde_json::json!({
        "schemaVersion":1,
        "startedAt":started_at,
        "finishedAt":Utc::now().to_rfc3339(),
        "environment":plan.environment.clone(),
        "target":plan.target.clone(),
        "version":plan.version.clone(),
        "success":success,
        "stage":stage.clone(),
        "key":key.clone(),
        "confirmedPuts":confirmed_puts,
        "failure":if failure.is_null() { Value::Null } else { failure },
        "publicReadback":"not-performed",
    });
    let _ = write_private_new(
        &directory.join("result.json"),
        format!(
            "{}
",
            dsh_prelude::serde_json::to_string_pretty(&result_document).unwrap_or_default()
        )
        .as_bytes(),
    );
    match result {
        Ok(directory) => Ok(directory),
        Err(_) => Err(format!(
            "desktop upload: stopped at {}; inspect {} before another upload",
            stage,
            directory.display()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn fingerprints_and_receipts_are_exactly_scoped() {
        let artifact = DesktopUploadArtifact {
            key: "k".into(),
            source: DesktopUploadSource::Contents(b"abc".to_vec()),
            content_type: "application/octet-stream".into(),
            channel_metadata: None,
            content_disposition: None,
        };
        let fingerprint = fingerprint_upload_artifact(&artifact).unwrap();
        assert_eq!(fingerprint.size, 3);
        assert_eq!(fingerprint.md5, "kAFQmDzST7DWlj99KOF/cg==");
        assert_eq!(
            upload_failure_receipt(Some("ENOTFOUND"), None, None, Some("request")),
            json!({"errorCode":"ENOTFOUND","requestId":"request"})
        );
        assert_eq!(
            upload_failure_receipt(Some("secret-detail"), None, None, None),
            json!({"errorCode":"UNCLASSIFIED"})
        );
    }
}
