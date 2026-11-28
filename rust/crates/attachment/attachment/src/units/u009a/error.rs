//! Stable attachment failure taxonomy shared with wire error mapping.

/// Caller-correctable image admission codes.
pub const IMAGE_ADMISSION_ERROR_CODES: &[&str] = &[
    "TOO_MANY_IMAGES",
    "IMAGES_TOO_LARGE",
    "UNSUPPORTED_IMAGE_TYPE",
    "INVALID_IMAGE_BASE64",
    "INVALID_IMAGE",
    "IMAGE_TYPE_MISMATCH",
    "IMAGE_TOO_LARGE",
    "IMAGE_TOO_MANY_PIXELS",
    "IMAGE_DIMENSION_TOO_LARGE",
];

/// All stable attachment failure codes.
pub const ATTACHMENT_ERROR_CODES: &[&str] = &[
    "TOO_MANY_IMAGES",
    "IMAGES_TOO_LARGE",
    "UNSUPPORTED_IMAGE_TYPE",
    "INVALID_IMAGE_BASE64",
    "INVALID_IMAGE",
    "IMAGE_TYPE_MISMATCH",
    "IMAGE_TOO_LARGE",
    "IMAGE_TOO_MANY_PIXELS",
    "IMAGE_DIMENSION_TOO_LARGE",
    "INVALID_FILE_BASE64",
    "INVALID_ATTACHMENT_REF",
    "ATTACHMENT_CORRUPT",
    "ATTACHMENT_WRITE_FAILED",
    "ATTACHMENT_NOT_FOUND",
    "ATTACHMENT_READ_FAILED",
    "ATTACHMENT_PROJECTION_UNSUPPORTED",
    "IMAGE_REQUEST_TOO_LARGE",
    "ATTACHMENT_FILES_UNSUPPORTED",
];

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct AttachmentError {
    pub message: String,
    pub code: &'static str,
}

impl AttachmentError {
    pub fn new(message: impl Into<String>, code: &'static str) -> Self {
        debug_assert!(
            ATTACHMENT_ERROR_CODES.contains(&code),
            "unknown attachment error code {code}"
        );
        Self {
            message: message.into(),
            code,
        }
    }

    pub fn image_too_large() -> Self {
        Self::new(
            "Image exceeds the configured byte limit.",
            "IMAGE_TOO_LARGE",
        )
    }
}

pub fn is_attachment_error_code(code: &str) -> bool {
    ATTACHMENT_ERROR_CODES.contains(&code)
}

pub fn is_image_admission_error_code(code: &str) -> bool {
    IMAGE_ADMISSION_ERROR_CODES.contains(&code)
}
