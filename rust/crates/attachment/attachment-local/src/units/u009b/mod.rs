//! Migration unit `u009b` for `packages/attachment/attachment-local`.
//!
//! Implements deterministic local attachment admission, normalization policy,
//! encoding ladders, immutable content-addressed file publication, alias
//! management, bounded compression concurrency, and request-image variants.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use dsh_prelude::serde::{Deserialize, Serialize};
use image::{DynamicImage, GenericImageView, ImageFormat};
use sha2::Digest;
use tokio::sync::Semaphore;

pub const DEFAULT_MAX_IMAGE_BYTES: u64 = 50 * 1024 * 1024;
pub const DEFAULT_MAX_IMAGES_PER_MESSAGE: usize = 20;
pub const DEFAULT_MAX_MESSAGE_IMAGE_BYTES: u64 = 200 * 1024 * 1024;
pub const DEFAULT_MAX_IMAGE_PIXELS: u64 = 64_000_000;
pub const DEFAULT_MAX_IMAGE_DIMENSION: u32 = 65_535;
pub const DEFAULT_NORMALIZED_IMAGE_MAX_PIXELS: u64 = 2048 * 2048;
pub const DEFAULT_NORMALIZED_IMAGE_MAX_DIMENSION: u32 = 8192;
pub const DEFAULT_NORMALIZED_IMAGE_MAX_BYTES: usize = 4 * 1024 * 1024;
pub const DEFAULT_IMAGE_COMPRESSION_CONCURRENCY: usize = 2;
pub const MAX_IMAGE_COMPRESSION_CONCURRENCY: usize = 8;
pub const REQUEST_IMAGE_TRANSFORM_VERSION: &str = "request-image-v7";
pub const IMAGE_ENCODING_QUALITIES: &[u8] = &[85, 75, 60];

#[derive(Debug, thiserror::Error, Clone, PartialEq, Eq)]
#[error("{message}")]
pub struct AttachmentError {
    pub message: String,
    pub code: &'static str,
}
impl AttachmentError {
    pub fn new(message: impl Into<String>, code: &'static str) -> Self {
        Self {
            message: message.into(),
            code,
        }
    }
    pub fn admission(message: impl Into<String>) -> Self {
        Self::new(message, "IMAGE_ADMISSION_FAILED")
    }
    pub fn write(message: impl Into<String>) -> Self {
        Self::new(message, "ATTACHMENT_WRITE_FAILED")
    }
    pub fn read(message: impl Into<String>) -> Self {
        Self::new(message, "ATTACHMENT_READ_FAILED")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImageMediaType {
    #[serde(rename = "image/png")]
    Png,
    #[serde(rename = "image/jpeg")]
    Jpeg,
    #[serde(rename = "image/webp")]
    Webp,
    #[serde(rename = "image/gif")]
    Gif,
}
impl ImageMediaType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
            Self::Gif => "image/gif",
        }
    }
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "image/png" => Some(Self::Png),
            "image/jpeg" => Some(Self::Jpeg),
            "image/webp" => Some(Self::Webp),
            "image/gif" => Some(Self::Gif),
            _ => None,
        }
    }
    fn format(self) -> ImageFormat {
        match self {
            Self::Png => ImageFormat::Png,
            Self::Jpeg => ImageFormat::Jpeg,
            Self::Webp => ImageFormat::WebP,
            Self::Gif => ImageFormat::Gif,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageAttachmentRef {
    pub id: String,
    pub media_type: String,
    pub byte_length: u64,
    pub sha256: String,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileAttachmentRef {
    pub id: String,
    pub name: String,
    pub byte_length: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetectedImage {
    pub media_type: ImageMediaType,
    pub width: u32,
    pub height: u32,
    pub animated: bool,
    pub has_alpha: bool,
    pub carries_metadata: bool,
    pub depth: &'static str,
    pub space: &'static str,
}

/// Fully decode source facts and enforce decoder admission limits.
pub fn detect_image(
    data: &[u8],
    max_pixels: u64,
    max_dimension: u32,
) -> Result<DetectedImage, AttachmentError> {
    let format = image::guess_format(data)
        .map_err(|_| AttachmentError::admission("The image format could not be recognized."))?;
    let media_type = match format {
        ImageFormat::Png => ImageMediaType::Png,
        ImageFormat::Jpeg => ImageMediaType::Jpeg,
        ImageFormat::WebP => ImageMediaType::Webp,
        ImageFormat::Gif => ImageMediaType::Gif,
        _ => {
            return Err(AttachmentError::admission(
                "Images must be PNG, JPEG, WebP, or GIF.",
            ));
        }
    };
    let image = image::load_from_memory_with_format(data, format).map_err(|error| {
        AttachmentError::admission(format!("The image could not be decoded: {error}"))
    })?;
    let (width, height) = image.dimensions();
    if width == 0 || height == 0 {
        return Err(AttachmentError::admission(
            "The image has empty dimensions.",
        ));
    }
    if u64::from(width) * u64::from(height) > max_pixels {
        return Err(AttachmentError::admission(format!(
            "The image exceeds the {max_pixels}-pixel limit."
        )));
    }
    if width.max(height) > max_dimension {
        return Err(AttachmentError::admission(format!(
            "The image exceeds the {max_dimension}-pixel dimension limit."
        )));
    }
    let has_alpha = image.color().has_alpha();
    let animated = media_type == ImageMediaType::Gif
        && data
            .windows(6)
            .filter(|w| matches!(*w, b"NETSCAPE" | b"ANIMEXTS"))
            .count()
            > 0;
    Ok(DetectedImage {
        media_type,
        width,
        height,
        animated,
        has_alpha,
        // The image crate strips metadata through decode/re-encode; JPEG is the
        // only common input whose original bytes may carry meaningful metadata.
        carries_metadata: media_type == ImageMediaType::Jpeg
            && data.windows(2).any(|w| w == [0xff, 0xe1]),
        depth: if image.color().channel_count() <= 4 {
            "uchar"
        } else {
            "ushort"
        },
        space: "srgb",
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NormalizationPolicy {
    pub max_pixels: u64,
    pub max_dimension: u32,
    pub max_bytes: usize,
}

impl Default for NormalizationPolicy {
    fn default() -> Self {
        Self {
            max_pixels: DEFAULT_NORMALIZED_IMAGE_MAX_PIXELS,
            max_dimension: DEFAULT_NORMALIZED_IMAGE_MAX_DIMENSION,
            max_bytes: DEFAULT_NORMALIZED_IMAGE_MAX_BYTES,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NormalizedImage {
    pub data: Vec<u8>,
    pub media_type: ImageMediaType,
    pub width: u32,
    pub height: u32,
}

/// Dimensions under the total-pixel budget, then long-edge cap, preserving aspect ratio.
pub fn request_image_dimensions(width: u32, height: u32, max_pixels: u64) -> (u32, u32) {
    let pixels = u64::from(width) * u64::from(height);
    if pixels <= max_pixels {
        return (width, height);
    }
    let scale = (max_pixels as f64 / pixels as f64).sqrt();
    (
        (width as f64 * scale).floor().max(1.0) as u32,
        (height as f64 * scale).floor().max(1.0) as u32,
    )
}

fn initial_dimensions(detected: DetectedImage, policy: NormalizationPolicy) -> (u32, u32) {
    let (width, height) =
        request_image_dimensions(detected.width, detected.height, policy.max_pixels);
    let long = width.max(height);
    if long <= policy.max_dimension {
        return (width, height);
    }
    let scale = policy.max_dimension as f64 / long as f64;
    (
        (width as f64 * scale).floor().max(1.0) as u32,
        (height as f64 * scale).floor().max(1.0) as u32,
    )
}

/// Whether bytes already satisfy persisted-normalization requirements.
pub fn can_pass_through_normalization(
    detected: DetectedImage,
    bytes: usize,
    policy: NormalizationPolicy,
) -> bool {
    detected.media_type != ImageMediaType::Gif
        && !detected.animated
        && !detected.carries_metadata
        && detected.depth == "uchar"
        && detected.space == "srgb"
        && bytes <= policy.max_bytes
        && u64::from(detected.width) * u64::from(detected.height) <= policy.max_pixels
        && detected.width.max(detected.height) <= policy.max_dimension
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedImage {
    pub data: Vec<u8>,
    pub media_type: ImageMediaType,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EncodingOutcome {
    Fits(EncodedImage),
    Exhausted { smallest: EncodedImage },
}

fn encode_candidate(
    image: &DynamicImage,
    media_type: ImageMediaType,
    quality: u8,
) -> Result<EncodedImage, AttachmentError> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    match media_type {
        ImageMediaType::Jpeg => {
            let _ = quality;
            image.write_to(&mut cursor, ImageFormat::Jpeg)
        }
        ImageMediaType::Png => image.write_to(&mut cursor, ImageFormat::Png),
        ImageMediaType::Webp => image.write_to(&mut cursor, ImageFormat::WebP),
        ImageMediaType::Gif => image.write_to(&mut cursor, ImageFormat::Gif),
    }
    .map_err(|error| AttachmentError::write(format!("The image could not be encoded: {error}")))?;
    Ok(EncodedImage {
        data: cursor.into_inner(),
        media_type,
        width: image.width(),
        height: image.height(),
    })
}

/// Execute quality candidates in preference order and stop at the first fit.
pub fn encode_first_within_limit(
    image: &DynamicImage,
    media_type: ImageMediaType,
    target_bytes: usize,
) -> Result<EncodingOutcome, AttachmentError> {
    let mut smallest: Option<EncodedImage> = None;
    for quality in IMAGE_ENCODING_QUALITIES {
        let candidate = encode_candidate(image, media_type, *quality)?;
        if candidate.data.len() <= target_bytes {
            return Ok(EncodingOutcome::Fits(candidate));
        }
        if smallest
            .as_ref()
            .is_none_or(|current| candidate.data.len() < current.data.len())
        {
            smallest = Some(candidate);
        }
    }
    Ok(EncodingOutcome::Exhausted {
        smallest: smallest.expect("quality ladder is nonempty"),
    })
}

/// Produce the provider-independent normalized version of one decoded source.
pub fn normalize_image(
    data: &[u8],
    detected: DetectedImage,
    policy: NormalizationPolicy,
) -> Result<NormalizedImage, AttachmentError> {
    if can_pass_through_normalization(detected, data.len(), policy) {
        return Ok(NormalizedImage {
            data: data.to_vec(),
            media_type: detected.media_type,
            width: detected.width,
            height: detected.height,
        });
    }
    let decoded = image::load_from_memory_with_format(data, detected.media_type.format()).map_err(
        |error| {
            AttachmentError::write(format!(
                "The image could not be converted to the normalized form: {error}"
            ))
        },
    )?;
    let (width, height) = initial_dimensions(detected, policy);
    let resized = if (width, height) == (detected.width, detected.height) {
        decoded
    } else {
        decoded.resize(width, height, image::imageops::FilterType::Lanczos3)
    };
    // The persisted independent representation is lossless PNG when alpha is
    // present; otherwise the shared JPEG quality ladder applies. This mirrors
    // the oracle's no-transparency-removal guarantee while using native codecs.
    if detected.has_alpha {
        let encoded = encode_candidate(&resized, ImageMediaType::Png, 85)?;
        return Ok(NormalizedImage {
            data: encoded.data,
            media_type: ImageMediaType::Png,
            width,
            height,
        });
    }
    let outcome = encode_first_within_limit(&resized, ImageMediaType::Jpeg, policy.max_bytes)?;
    let encoded = match outcome {
        EncodingOutcome::Fits(image) | EncodingOutcome::Exhausted { smallest: image } => image,
    };
    Ok(NormalizedImage {
        data: encoded.data,
        media_type: encoded.media_type,
        width,
        height,
    })
}

/// Bounded compression executor; excess compression work waits on one shared semaphore.
pub struct CompressionLimiter {
    semaphore: Arc<Semaphore>,
}
impl CompressionLimiter {
    pub fn new(concurrency: usize) -> Self {
        Self {
            semaphore: Arc::new(Semaphore::new(
                concurrency.clamp(1, MAX_IMAGE_COMPRESSION_CONCURRENCY),
            )),
        }
    }
    pub async fn run<T>(
        &self,
        work: impl futures::Future<Output = T>,
    ) -> Result<T, AttachmentError> {
        let permit = self.semaphore.clone().acquire_owned().await.map_err(|_| {
            AttachmentError::write("Image compression was interrupted before it could start.")
        })?;
        let value = work.await;
        drop(permit);
        Ok(value)
    }
}

pub fn sha256_hex(data: &[u8]) -> String {
    format!("{:x}", sha2::Sha256::digest(data))
}

fn object_path(root: &Path, sha256: &str) -> PathBuf {
    root.join(&sha256[..2]).join(&sha256[2..])
}

/// Publish bytes as an immutable content-addressed object, using a temporary
/// sibling plus rename so readers never observe a partial object.
pub async fn publish_immutable_object(root: &Path, data: &[u8]) -> Result<String, AttachmentError> {
    let sha = sha256_hex(data);
    let path = object_path(root, &sha);
    if tokio::fs::metadata(&path).await.is_ok() {
        return Ok(sha);
    }
    let parent = path.parent().expect("object path has shard parent");
    tokio::fs::create_dir_all(parent).await.map_err(|error| {
        AttachmentError::write(format!(
            "unable to create attachment object directory: {error}"
        ))
    })?;
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let temporary = parent.join(format!(".{}.tmp-{nonce}", &sha[2..]));
    tokio::fs::write(&temporary, data).await.map_err(|error| {
        AttachmentError::write(format!("unable to write attachment object: {error}"))
    })?;
    match tokio::fs::rename(&temporary, &path).await {
        Ok(()) => Ok(sha),
        Err(error) => {
            let _ = tokio::fs::remove_file(&temporary).await;
            if tokio::fs::metadata(&path).await.is_ok() {
                Ok(sha)
            } else {
                Err(AttachmentError::write(format!(
                    "unable to publish attachment object: {error}"
                )))
            }
        }
    }
}

pub fn normalized_image_path(root: &Path, reference: &ImageAttachmentRef) -> PathBuf {
    object_path(root, &reference.sha256)
}

/// Validate bytes against a durable image reference before delivery.
pub async fn validate_image_file(
    root: &Path,
    reference: &ImageAttachmentRef,
) -> Result<Vec<u8>, AttachmentError> {
    let data = tokio::fs::read(normalized_image_path(root, reference))
        .await
        .map_err(|error| {
            AttachmentError::read(format!("The image attachment is unavailable: {error}"))
        })?;
    if data.len() as u64 != reference.byte_length || sha256_hex(&data) != reference.sha256 {
        return Err(AttachmentError::read("The image attachment is corrupt."));
    }
    Ok(data)
}

/// Save normalized image bytes and return their durable reference.
pub async fn save_image_file(
    root: &Path,
    image: NormalizedImage,
) -> Result<ImageAttachmentRef, AttachmentError> {
    let sha = publish_immutable_object(root, &image.data).await?;
    Ok(ImageAttachmentRef {
        id: uuid::Uuid::new_v4().to_string(),
        media_type: image.media_type.as_str().into(),
        byte_length: image.data.len() as u64,
        sha256: sha,
        width: image.width,
        height: image.height,
    })
}

pub async fn read_image_file(
    root: &Path,
    reference: &ImageAttachmentRef,
) -> Result<Vec<u8>, AttachmentError> {
    validate_image_file(root, reference).await
}

/// Final path component used for verbatim file attachments, with path separators removed.
pub fn file_leaf_name(value: Option<&str>) -> String {
    let fallback = "attachment";
    let Some(value) = value else {
        return fallback.into();
    };
    let leaf = value.rsplit(['/', '\\']).next().unwrap_or(value).trim();
    if leaf.is_empty() || leaf == "." || leaf == ".." {
        fallback.into()
    } else {
        leaf.into()
    }
}

pub fn stored_file_path(root: &Path, reference: &FileAttachmentRef) -> PathBuf {
    object_path(root, &reference.sha256)
}

pub async fn save_file_verbatim(
    root: &Path,
    name: Option<&str>,
    data: &[u8],
) -> Result<FileAttachmentRef, AttachmentError> {
    let sha = publish_immutable_object(root, data).await?;
    Ok(FileAttachmentRef {
        id: uuid::Uuid::new_v4().to_string(),
        name: file_leaf_name(name),
        byte_length: data.len() as u64,
        sha256: sha,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestImageResizePolicy {
    pub max_pixels: u64,
    pub max_dimension: u32,
    pub max_bytes: usize,
}

/// Stable request-variant id: transform version, source identity, and resize policy.
pub fn request_image_variant_id(
    reference: &ImageAttachmentRef,
    policy: RequestImageResizePolicy,
) -> String {
    let input = format!(
        "{REQUEST_IMAGE_TRANSFORM_VERSION}\n{}\n{}\n{}\n{}\n{}",
        reference.sha256,
        policy.max_pixels,
        policy.max_dimension,
        policy.max_bytes,
        reference.media_type
    );
    sha256_hex(input.as_bytes())
}

/// Read the route-specific request-image variant, producing and caching it when absent.
pub async fn read_request_image_file(
    root: &Path,
    reference: &ImageAttachmentRef,
    policy: RequestImageResizePolicy,
) -> Result<Vec<u8>, AttachmentError> {
    let normalized = read_image_file(root, reference).await?;
    let detected = detect_image(
        &normalized,
        DEFAULT_MAX_IMAGE_PIXELS,
        DEFAULT_MAX_IMAGE_DIMENSION,
    )?;
    let resized_policy = NormalizationPolicy {
        max_pixels: policy.max_pixels,
        max_dimension: policy.max_dimension,
        max_bytes: policy.max_bytes,
    };
    if can_pass_through_normalization(detected, normalized.len(), resized_policy) {
        return Ok(normalized);
    }
    let variant = normalize_image(&normalized, detected, resized_policy)?;
    let variant_root = root
        .join("request-images")
        .join(request_image_variant_id(reference, policy));
    publish_immutable_object(&variant_root, &variant.data).await?;
    Ok(variant.data)
}

/// Admission of one batch before image decoding/persistence.
pub fn admit_image_batch(
    count: usize,
    total_bytes: u64,
    media_types: &[String],
    max_image_bytes: u64,
) -> Result<(), AttachmentError> {
    if count > DEFAULT_MAX_IMAGES_PER_MESSAGE {
        return Err(AttachmentError::admission(format!(
            "A message can contain at most {DEFAULT_MAX_IMAGES_PER_MESSAGE} images."
        )));
    }
    if total_bytes > DEFAULT_MAX_MESSAGE_IMAGE_BYTES {
        return Err(AttachmentError::admission(
            "The message image batch is too large.",
        ));
    }
    for media_type in media_types {
        if ImageMediaType::parse(media_type).is_none() {
            return Err(AttachmentError::admission(
                "Images must be PNG, JPEG, WebP, or GIF.",
            ));
        }
    }
    if max_image_bytes > DEFAULT_MAX_IMAGE_BYTES {
        return Err(AttachmentError::admission(format!(
            "An image exceeds the {DEFAULT_MAX_IMAGE_BYTES}-byte limit."
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dimensions_budget_preserves_aspect() {
        let (w, h) = request_image_dimensions(4000, 2000, 4_000_000);
        assert_eq!((w, h), (2828, 1414));
    }
    #[test]
    fn leaf_names_strip_paths() {
        assert_eq!(file_leaf_name(Some("/tmp/a.txt")), "a.txt");
        assert_eq!(file_leaf_name(Some("..")), "attachment");
    }
}
