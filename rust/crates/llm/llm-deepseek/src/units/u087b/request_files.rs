//! Shared Files resolution, bounded stale-id recovery, and normalized-image diagnostics.

use std::collections::{HashMap, HashSet};
use std::fmt::{Display, Formatter};
use std::sync::Arc;

use futures::StreamExt;
use regex::Regex;
use tokio_util::sync::CancellationToken;

use super::types::{
    AttachmentId, DeepSeekFileConnection, DeepSeekFileId, DeepSeekFilePolicy,
    DeepSeekFileStoreFacade, FileRequestBackoff, RequestImageVersion,
};

/// Position of an image occurrence in the request's conversation messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageWireLocation {
    pub message: usize,
    pub image: usize,
}

/// A file upload failure eligible for request-wide inline fallback.
#[derive(Clone, Debug)]
pub struct FileResolutionFailure {
    cause: String,
}

impl FileResolutionFailure {
    pub fn new(cause: impl Display) -> Self {
        Self {
            cause: cause.to_string(),
        }
    }
}

impl Display for FileResolutionFailure {
    fn fmt(&self, f: &mut Formatter<'_>) -> std::fmt::Result {
        // The provider-facing message intentionally excludes the cause, exactly
        // like the JavaScript `Error` message/cause pair.
        f.write_str("DeepSeek Files API could not resolve a request image.")
    }
}
impl std::error::Error for FileResolutionFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        None
    }
}

impl FileResolutionFailure {
    /// Original failure text retained as diagnostic cause metadata.
    pub fn cause_text(&self) -> &str {
        &self.cause
    }
}

pub fn provider_rejected_normalized_image(detail: &str) -> bool {
    let reason_before_image = Regex::new(
        r"(?i)(?:unsupported|invalid|cannot read|failed to (?:decode|process)).{0,40}image",
    )
    .expect("static normalized image regex");
    let image_before_reason =
        Regex::new(r"(?i)image.{0,40}(?:unsupported|invalid|cannot be decoded)")
            .expect("static normalized image regex");
    reason_before_image.is_match(detail) || image_before_reason.is_match(detail)
}

#[derive(Clone, Debug, PartialEq)]
pub struct UsedRequestFile {
    pub version: RequestImageVersion,
    pub file_id: DeepSeekFileId,
    pub location: ImageWireLocation,
}

pub fn provider_rejected_file_id(detail: &str) -> bool {
    let file = Regex::new(r"(?i)\bfile(?:[_ -]?(?:id|api|not[_ -]?found|deleted|expired))?")
        .expect("static file regex")
        .is_match(detail);
    let missing = Regex::new(r"(?i)(?:expired|not[_ -]?found|deleted|do(?:es)? not exist|not created under (?:this|your) account)")
        .expect("static missing regex")
        .is_match(detail);
    let invalid_id = Regex::new(
        r"(?i)(?:invalid.{0,20}file[_ -]?(?:id|api)|file[_ -]?(?:id|api).{0,20}invalid)",
    )
    .expect("static invalid regex")
    .is_match(detail);
    file && (missing || invalid_id)
}

fn boundary_char(c: Option<char>) -> bool {
    c.is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '-'))
}

pub fn detail_names_file_id(detail: &str, file_id: &str) -> bool {
    let mut start = 0;
    while let Some(relative) = detail[start..].find(file_id) {
        let index = start + relative;
        let before = detail[..index].chars().next_back();
        let after = detail[index + file_id.len()..].chars().next();
        if boundary_char(before) && boundary_char(after) {
            return true;
        }
        start = index + 1;
    }
    false
}

pub fn stale_mappings(files: &[UsedRequestFile], detail: &str) -> Vec<UsedRequestFile> {
    let mut unique = Vec::new();
    let mut seen = HashSet::new();
    for file in files {
        if seen.insert(format!("{}\0{}", file.version.variant_id, file.file_id)) {
            unique.push(file.clone());
        }
    }
    let exact: Vec<_> = unique
        .iter()
        .filter(|file| detail_names_file_id(detail, file.file_id.as_str()))
        .cloned()
        .collect();
    if exact.is_empty() { unique } else { exact }
}

pub fn normalized_image_facts(file: &UsedRequestFile) -> String {
    let version = &file.version;
    let name = version
        .attachment
        .name
        .as_deref()
        .unwrap_or(version.attachment.attachment_id.as_str());
    let colour = if version.has_alpha { "sRGBA" } else { "sRGB" };
    format!(
        "\"{name}\" at message {}, image {} ({}, 8-bit {colour}, {}x{})",
        file.location.message,
        file.location.image,
        version.media_type,
        version.width,
        version.height
    )
}

pub fn normalized_image_diagnostic(
    files: &[UsedRequestFile],
    provider_message: &str,
    provider_detail: &str,
) -> String {
    let exact = files
        .iter()
        .find(|file| detail_names_file_id(provider_detail, file.file_id.as_str()));
    let target = exact.or(if files.len() == 1 {
        files.first()
    } else {
        None
    });
    if let Some(target) = target {
        return format!(
            "DeepSeek rejected normalized image {}: {provider_message}. The provider rejected bytes already normalized by the harness; PNG, JPEG, WebP, and GIF remain supported input formats.",
            normalized_image_facts(target)
        );
    }
    let mut candidates = Vec::new();
    let mut seen = HashSet::new();
    for file in files {
        if seen.insert(format!(
            "{}\0{}\0{}",
            file.version.variant_id, file.location.message, file.location.image
        )) {
            candidates.push(normalized_image_facts(file));
        }
    }
    format!(
        "DeepSeek rejected a normalized request image: {provider_message}. Candidate images: {}. The provider rejected bytes already normalized by the harness; PNG, JPEG, WebP, and GIF remain supported input formats.",
        candidates.join("; ")
    )
}

type StoreError = Box<dyn std::error::Error + Send + Sync>;

/// Files state owned by one model request, including at most one stale-id retry.
pub struct RequestFiles {
    used: Vec<UsedRequestFile>,
    retried: bool,
    backoff: Arc<tokio::sync::Mutex<FileRequestBackoff>>,
    files: Arc<dyn DeepSeekFileStoreFacade>,
    connection: DeepSeekFileConnection,
    policy: DeepSeekFilePolicy,
    signal: CancellationToken,
    activity: Arc<dyn Fn() + Send + Sync>,
}

impl RequestFiles {
    pub fn new(
        files: Arc<dyn DeepSeekFileStoreFacade>,
        connection: DeepSeekFileConnection,
        policy: DeepSeekFilePolicy,
        signal: CancellationToken,
        activity: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self {
            used: Vec::new(),
            retried: false,
            backoff: Arc::new(tokio::sync::Mutex::new(FileRequestBackoff::default())),
            files,
            connection,
            policy,
            signal,
            activity,
        }
    }

    /// Reset occurrence tracking before serializing the next HTTP attempt.
    pub fn begin_attempt(&mut self) {
        self.used.clear();
    }

    /// Resolve each distinct attachment once with bounded concurrency. A failed
    /// resolution cancels its sibling waits through the batch child token.
    pub async fn resolve_all(
        &mut self,
        versions: &HashMap<AttachmentId, RequestImageVersion>,
    ) -> Result<HashMap<AttachmentId, DeepSeekFileId>, FileResolutionFailure> {
        if versions.is_empty() {
            return if self.signal.is_cancelled() {
                Err(FileResolutionFailure::new("cancelled"))
            } else {
                Ok(HashMap::new())
            };
        }
        let batch = self.signal.child_token();
        let entries: Vec<_> = versions
            .iter()
            .map(|(id, version)| (id.clone(), version.clone()))
            .collect();
        let concurrency = self.policy.upload_concurrency.max(1).min(entries.len());
        let mut stream = futures::stream::iter(entries)
            .map(|(id, version)| {
                let files = self.files.clone();
                let connection = self.connection.clone();
                let policy = self.policy.clone();
                let signal = batch.clone();
                let backoff = self.backoff.clone();
                let activity = self.activity.clone();
                async move {
                    if signal.is_cancelled() {
                        return Err::<(AttachmentId, DeepSeekFileId), StoreError>(Box::new(FileResolutionFailure::new("cancelled")));
                    }
                    let limit = signal.child_token();
                    let timeout_signal = limit.clone();
                    let timeout_ms = policy.upload_timeout_ms;
                    tokio::spawn(async move {
                        tokio::select! {
                            _ = timeout_signal.cancelled() => {}
                            _ = tokio::time::sleep(std::time::Duration::from_millis(timeout_ms)) => timeout_signal.cancel(),
                        }
                    });
                    let result = files
                        .ensure_uploaded(version, connection, policy.clone(), limit.clone(), backoff)
                        .await
                        .map_err(|error| -> StoreError { error });
                    limit.cancel();
                    let result = result?;
                    activity();
                    Ok((id, result.record.file_id))
                }
            })
            .buffer_unordered(concurrency);
        let mut ids = HashMap::new();
        while let Some(result) = stream.next().await {
            match result {
                Ok((id, file_id)) => {
                    ids.insert(id, file_id);
                }
                Err(error) => {
                    batch.cancel();
                    return Err(FileResolutionFailure::new(error));
                }
            }
        }
        if self.signal.is_cancelled() || batch.is_cancelled() && ids.len() < versions.len() {
            return Err(FileResolutionFailure::new("cancelled"));
        }
        Ok(ids)
    }

    /// Record one image occurrence in wire order for provider diagnostics.
    pub fn record(
        &mut self,
        version: RequestImageVersion,
        file_id: DeepSeekFileId,
        location: ImageWireLocation,
    ) {
        self.used.push(UsedRequestFile {
            version,
            file_id,
            location,
        });
    }

    /// Invalidate every rejected mapping in one index update; only the first
    /// stale-id response permits another request.
    pub async fn retry(&mut self, detail: &str) -> Result<bool, StoreError> {
        if self.used.is_empty() || !provider_rejected_file_id(detail) {
            return Ok(false);
        }
        self.files
            .invalidate(
                stale_mappings(&self.used, detail)
                    .into_iter()
                    .map(|file| (file.version.variant_id, file.file_id))
                    .collect(),
                self.connection.clone(),
            )
            .await?;
        if self.retried {
            return Ok(false);
        }
        self.retried = true;
        Ok(true)
    }

    /// Attribute a normalized-image rejection to actual uploaded image occurrences.
    pub fn error_message(&self, status: u16, message: &str, detail: &str) -> String {
        if status == 400 && !self.used.is_empty() && provider_rejected_normalized_image(detail) {
            normalized_image_diagnostic(&self.used, message, detail)
        } else {
            message.into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u087b::types::ImageVariantId;
    use dsh_llm_llm::units::u085a::{AttachmentId, ImageAttachmentRef, ImageMediaType};

    fn version(variant: &str) -> RequestImageVersion {
        RequestImageVersion {
            variant_id: ImageVariantId::new(variant).unwrap(),
            attachment: ImageAttachmentRef {
                attachment_id: AttachmentId::new("sha256:abc").unwrap(),
                width: 10,
                height: 20,
                bytes: 30,
                media_type: ImageMediaType::Png,
                name: Some("cat.png".into()),
                original_dimensions: None,
            },
            data_base64: String::new(),
            media_type: "image/png".into(),
            bytes: 30,
            width: 100,
            height: 200,
            has_alpha: true,
        }
    }

    #[test]
    fn failure_message_excludes_cause_like_error_options() {
        assert_eq!(
            FileResolutionFailure::new("upload failed").to_string(),
            "DeepSeek Files API could not resolve a request image."
        );
    }

    #[test]
    fn classifies_stale_file_ids_and_names_boundaries() {
        assert!(provider_rejected_file_id("file_id expired"));
        assert!(provider_rejected_file_id("invalid file id"));
        assert!(!provider_rejected_file_id("invalid image"));
        assert!(detail_names_file_id("missing file-123 now", "file-123"));
        assert!(!detail_names_file_id("xfile-123", "file-123"));
    }

    #[test]
    fn diagnostics_name_exact_image() {
        let file = UsedRequestFile {
            version: version("sha256:v"),
            file_id: DeepSeekFileId::new("file-1"),
            location: ImageWireLocation {
                message: 2,
                image: 1,
            },
        };
        let text = normalized_image_diagnostic(&[file], "bad", "file-1");
        assert!(
            text.contains("\"cat.png\" at message 2, image 1 (image/png, 8-bit sRGBA, 100x200)")
        );
        assert!(text.ends_with("input formats."));
    }
}
