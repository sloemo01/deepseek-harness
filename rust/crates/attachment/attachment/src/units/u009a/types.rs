//! Durable attachment vocabulary with wire-compatible serde representations.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::{bytes::Bytes, futures::stream::BoxStream};

macro_rules! branded_string {
    ($name:ident) => {
        #[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Result<Self, AttachmentTypeError> {
                let value = value.into();
                if value.is_empty() {
                    return Err(AttachmentTypeError::EmptyIdentifier(stringify!($name)));
                }
                Ok(Self(value))
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                self.as_str()
            }
        }
    };
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AttachmentTypeError {
    #[error("{0} must be a non-empty string")]
    EmptyIdentifier(&'static str),
}

branded_string!(AttachmentId);
branded_string!(ImageVariantId);

/// Raster image formats accepted by the version-one attachment path.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ImageMediaType {
    #[serde(rename = "image/png")]
    Png,
    #[serde(rename = "image/jpeg")]
    Jpeg,
    #[serde(rename = "image/webp")]
    WebP,
    #[serde(rename = "image/gif")]
    Gif,
}

impl ImageMediaType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::WebP => "image/webp",
            Self::Gif => "image/gif",
        }
    }
}

impl std::fmt::Display for ImageMediaType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Durable, serializable reference to one immutable normalized image.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageAttachmentRef {
    pub attachment_id: AttachmentId,
    pub media_type: ImageMediaType,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_dimensions: Option<ImageDimensions>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageDimensions {
    pub width: u32,
    pub height: u32,
}

/// Durable, serializable reference to one verbatim stored file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileAttachmentRef {
    pub attachment_id: AttachmentId,
    pub name: String,
    pub bytes: u64,
}

/// Base64-encoded file upload accompanying one wire request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncodedFileAttachment {
    pub data: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Request to durably commit one file verbatim.
#[derive(Debug, Clone)]
pub struct SaveFileAttachment {
    pub data: Bytes,
    pub name: Option<String>,
}

/// Request to durably commit one file from bounded byte chunks.
pub struct SaveFileStreamAttachment {
    pub data: BoxStream<'static, Result<Bytes, std::io::Error>>,
    pub name: Option<String>,
}

/// Deployment-resolved limits used by upload admission and request buffering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageAttachmentLimits {
    pub max_image_bytes: u64,
    pub max_images_per_message: u32,
    pub max_message_image_bytes: u64,
    pub max_image_pixels: u64,
    pub max_image_dimension: u32,
    pub media_types: Vec<ImageMediaType>,
}

/// Base64-encoded image upload accompanying one wire request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EncodedImageAttachment {
    pub media_type: ImageMediaType,
    pub data: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

/// Browser-submitted prompt content accepted by Host prompt endpoints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum PromptContentPart {
    #[serde(rename = "text")]
    Text { text: String },
    #[serde(rename = "image")]
    Image {
        #[serde(rename = "mediaType")]
        media_type: ImageMediaType,
        data: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
}

/// Host prompt content whose upload receipts are resolved.
///
/// The wire union has two structurally distinct `type: "image"` members, so
/// serde cannot use an internally tagged enum; untagged struct variants retain
/// the exact fields and discriminate by shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum AttachmentAdmissionPart {
    Text {
        #[serde(rename = "type")]
        kind: AttachmentPartType<TextTag>,
        text: String,
    },
    EncodedImage {
        #[serde(rename = "type")]
        kind: AttachmentPartType<ImageTag>,
        #[serde(rename = "mediaType")]
        media_type: ImageMediaType,
        data: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    StoredImage {
        #[serde(rename = "type")]
        kind: AttachmentPartType<ImageTag>,
        attachment: ImageAttachmentRef,
        #[serde(rename = "encodedBytes")]
        encoded_bytes: u64,
    },
    File {
        #[serde(rename = "type")]
        kind: AttachmentPartType<FileTag>,
        attachment: FileAttachmentRef,
    },
}

/// Type-tag witness used to keep untagged admission variants exact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AttachmentPartType<T>(pub T);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextTag {
    #[serde(rename = "text")]
    Text,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImageTag {
    #[serde(rename = "image")]
    Image,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileTag {
    #[serde(rename = "file")]
    File,
}

/// Host-admitted prompt content with durable references only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum AdmittedPromptContentPart {
    #[serde(rename = "text")]
    Text { text: String },
    #[serde(rename = "image")]
    Image { attachment: ImageAttachmentRef },
    #[serde(rename = "file")]
    File { attachment: FileAttachmentRef },
}

/// Request to validate and durably commit one image.
#[derive(Debug, Clone)]
pub struct SaveImageAttachment {
    pub data: Bytes,
    pub media_type: ImageMediaType,
    pub name: Option<String>,
}

/// Stored image bytes returned after reference and digest verification.
#[derive(Debug, Clone)]
pub struct StoredImageAttachment {
    pub reference: ImageAttachmentRef,
    pub data: Bytes,
}

/// Deterministic request-image target selected by one exact model route.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageRequestTarget {
    pub width: u32,
    pub height: u32,
    pub max_image_bytes: u64,
    pub image_target_bytes: u64,
}

/// Cached request version derived from one normalized attachment.
#[derive(Debug, Clone)]
pub struct RequestImageAttachment {
    pub variant_id: ImageVariantId,
    pub attachment: ImageAttachmentRef,
    pub data: Bytes,
    pub media_type: ImageMediaType,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    pub depth: RequestImageDepth,
    pub space: RequestImageSpace,
    pub has_alpha: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RequestImageDepth {
    #[serde(rename = "uchar")]
    Uchar,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RequestImageSpace {
    #[serde(rename = "srgb")]
    Srgb,
}
