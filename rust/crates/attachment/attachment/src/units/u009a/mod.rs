//! Migration unit `u009a` for `packages/attachment/attachment`.
//!
//! Implements the durable attachment vocabulary, exact canonical-base64 wire
//! admission, batch-limit atomicity, error taxonomy, provider service seam, and
//! request-image geometry. Persistence backends belong to `attachment-local`;
//! this unit deliberately defines the narrow service contract they implement.

pub mod base64;
pub mod error;
pub mod request_projection;
pub mod store;
pub mod types;

pub use error::{
    ATTACHMENT_ERROR_CODES, AttachmentError, IMAGE_ADMISSION_ERROR_CODES, is_attachment_error_code,
    is_image_admission_error_code,
};
pub use request_projection::{ProjectedDimensions, long_edge_dimensions, request_image_dimensions};
pub use store::{AttachmentStore, admit_encoded_file, admit_encoded_images};
pub use types::*;
