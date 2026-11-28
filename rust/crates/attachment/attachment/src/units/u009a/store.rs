//! Immutable binary attachment service seam and batch admission behavior.

use dsh_prelude::async_trait;
use dsh_prelude::bytes::Bytes;

use super::base64::decode_canonical;
use super::error::AttachmentError;
use super::types::{
    AdmittedPromptContentPart, AttachmentAdmissionPart, EncodedFileAttachment,
    EncodedImageAttachment, FileAttachmentRef, ImageAttachmentLimits, ImageAttachmentRef,
    ImageMediaType, SaveFileAttachment, SaveFileStreamAttachment, SaveImageAttachment,
    StoredImageAttachment,
};

fn assert_message_images(
    limits: &ImageAttachmentLimits,
    count: u32,
    bytes: u64,
) -> Result<(), AttachmentError> {
    if count > limits.max_images_per_message {
        return Err(AttachmentError::new(
            "Image batch exceeds the configured image-count limit.",
            "TOO_MANY_IMAGES",
        ));
    }
    if bytes > limits.max_message_image_bytes {
        return Err(AttachmentError::new(
            "Image batch exceeds the configured aggregate image-byte limit.",
            "IMAGES_TOO_LARGE",
        ));
    }
    Ok(())
}

fn supports_type(limits: &ImageAttachmentLimits, media_type: ImageMediaType) -> bool {
    limits.media_types.contains(&media_type)
}

/// Immutable binary attachment service. Implementations validate bytes before
/// publishing references and own all persistence/cancellation details.
#[async_trait]
pub trait AttachmentStore: Send + Sync {
    fn image_limits(&self) -> &ImageAttachmentLimits;

    /// Validate one image without persisting it.
    async fn validate_image(&self, input: &SaveImageAttachment) -> Result<(), AttachmentError>;

    /// Validate and durably commit one image.
    async fn save_image(
        &self,
        input: SaveImageAttachment,
    ) -> Result<ImageAttachmentRef, AttachmentError>;

    /// Read one image and verify id, format, byte length, and dimensions.
    async fn read_image(
        &self,
        reference: &ImageAttachmentRef,
    ) -> Result<StoredImageAttachment, AttachmentError>;

    /// Locate the normalized object in the host filesystem when file-backed.
    fn image_host_path(&self, _reference: &ImageAttachmentRef) -> Option<String> {
        None
    }

    /// Validate batch-wide invariants before any validation/write occurs.
    fn validate_image_batch(&self, inputs: &[SaveImageAttachment]) -> Result<(), AttachmentError> {
        let limits = self.image_limits();
        assert_message_images(
            limits,
            u32::try_from(inputs.len()).unwrap_or(u32::MAX),
            inputs
                .iter()
                .try_fold(0u64, |sum, input| sum.checked_add(input.data.len() as u64))
                .unwrap_or(u64::MAX),
        )?;
        for input in inputs {
            if !supports_type(limits, input.media_type) {
                return Err(AttachmentError::new(
                    format!(
                        "Image type {} is not accepted by this deployment.",
                        input.media_type
                    ),
                    "UNSUPPORTED_IMAGE_TYPE",
                ));
            }
        }
        Ok(())
    }

    /// Validate every member before committing ordered writes.
    async fn save_images(
        &self,
        inputs: Vec<SaveImageAttachment>,
    ) -> Result<Vec<ImageAttachmentRef>, AttachmentError> {
        self.validate_image_batch(&inputs)?;
        for input in &inputs {
            self.validate_image(input).await?;
        }
        let mut references = Vec::with_capacity(inputs.len());
        for input in inputs {
            references.push(self.save_image(input).await?);
        }
        Ok(references)
    }

    /// Store verbatim file bytes. Providers without file storage keep this refusal.
    async fn save_file(
        &self,
        _input: SaveFileAttachment,
    ) -> Result<FileAttachmentRef, AttachmentError> {
        Err(AttachmentError::new(
            "The mounted attachment provider cannot store verbatim files.",
            "ATTACHMENT_FILES_UNSUPPORTED",
        ))
    }

    /// Store a file from bounded chunks. Implementations must apply backpressure.
    async fn save_file_stream(
        &self,
        _input: SaveFileStreamAttachment,
    ) -> Result<FileAttachmentRef, AttachmentError> {
        Err(AttachmentError::new(
            "The mounted attachment provider cannot stream verbatim files.",
            "ATTACHMENT_FILES_UNSUPPORTED",
        ))
    }

    /// Read and verify one file as bounded chunks. The default backend has no file reads.
    async fn read_file_stream(
        &self,
        _reference: &FileAttachmentRef,
    ) -> Result<
        dsh_prelude::futures::stream::BoxStream<'static, Result<Bytes, std::io::Error>>,
        AttachmentError,
    > {
        Err(AttachmentError::new(
            "The mounted attachment provider cannot read verbatim files.",
            "ATTACHMENT_FILES_UNSUPPORTED",
        ))
    }

    /// Locate a verbatim file in the host filesystem when file-backed.
    fn file_host_path(&self, _reference: &FileAttachmentRef) -> Option<String> {
        None
    }

    /// Admit one Host prompt and replace each encoded image with its durable reference.
    async fn admit_prompt_content(
        &self,
        content: Vec<AttachmentAdmissionPart>,
    ) -> Result<Vec<AdmittedPromptContentPart>, AttachmentError> {
        let mut encoded_indexes = Vec::new();
        let mut encoded = Vec::new();
        let mut stored_count = 0u32;
        let mut stored_bytes = 0u64;
        let mut encoded_bytes = 0u64;

        for (index, part) in content.iter().enumerate() {
            match part {
                AttachmentAdmissionPart::EncodedImage {
                    media_type,
                    data,
                    name,
                    ..
                } => {
                    encoded_indexes.push(index);
                    encoded.push(EncodedImageAttachment {
                        media_type: *media_type,
                        data: data.clone(),
                        name: name.clone(),
                    });
                    encoded_bytes = encoded_bytes.saturating_add(data.len() as u64 * 3 / 4);
                }
                AttachmentAdmissionPart::StoredImage {
                    encoded_bytes: bytes,
                    ..
                } => {
                    stored_count = stored_count.saturating_add(1);
                    stored_bytes = stored_bytes.saturating_add(*bytes);
                }
                _ => {}
            }
        }

        if stored_count > 0 {
            assert_message_images(
                self.image_limits(),
                stored_count.saturating_add(u32::try_from(encoded.len()).unwrap_or(u32::MAX)),
                stored_bytes.saturating_add(encoded_bytes),
            )?;
        }

        let references = if encoded.is_empty() {
            Vec::new()
        } else {
            let mut decoded = Vec::with_capacity(encoded.len());
            for image in encoded {
                decoded.push(SaveImageAttachment {
                    data: Bytes::from(decode_canonical(
                        &image.data,
                        false,
                        "INVALID_IMAGE_BASE64",
                    )?),
                    media_type: image.media_type,
                    name: image.name,
                });
            }
            self.save_images(decoded).await?
        };

        let mut next = 0usize;
        let mut admitted = Vec::with_capacity(content.len());
        for part in content {
            admitted.push(match part {
                AttachmentAdmissionPart::Text { text, .. } => {
                    AdmittedPromptContentPart::Text { text }
                }
                AttachmentAdmissionPart::File { attachment, .. } => {
                    AdmittedPromptContentPart::File { attachment }
                }
                AttachmentAdmissionPart::StoredImage { attachment, .. } => {
                    AdmittedPromptContentPart::Image { attachment }
                }
                AttachmentAdmissionPart::EncodedImage { .. } => {
                    let attachment = references[next].clone();
                    next += 1;
                    AdmittedPromptContentPart::Image { attachment }
                }
            });
        }
        debug_assert_eq!(next, references.len());
        debug_assert_eq!(encoded_indexes.len(), references.len());
        Ok(admitted)
    }
}

/// Admit one wire image batch after canonical-base64 enforcement.
pub async fn admit_encoded_images(
    attachments: &dyn AttachmentStore,
    images: Vec<EncodedImageAttachment>,
) -> Result<Vec<ImageAttachmentRef>, AttachmentError> {
    let mut decoded = Vec::with_capacity(images.len());
    for image in images {
        decoded.push(SaveImageAttachment {
            data: Bytes::from(decode_canonical(
                &image.data,
                false,
                "INVALID_IMAGE_BASE64",
            )?),
            media_type: image.media_type,
            name: image.name,
        });
    }
    attachments.save_images(decoded).await
}

/// Admit one canonical base64 file upload; an empty file is valid.
pub async fn admit_encoded_file(
    attachments: &dyn AttachmentStore,
    file: EncodedFileAttachment,
) -> Result<FileAttachmentRef, AttachmentError> {
    attachments
        .save_file(SaveFileAttachment {
            data: Bytes::from(decode_canonical(&file.data, true, "INVALID_FILE_BASE64")?),
            name: file.name,
        })
        .await
}
