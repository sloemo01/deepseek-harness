//! Migration unit `u034a`: durable image-offload selections, pure replay
//! projection, immutable message projection, and recovery decision logic.
//!
//! Port of `packages/compaction/compaction-image-offload` (`image-offload.ts`,
//! `projection.ts`, `project-message.ts`, `index.ts`).

pub mod image_offload;
pub mod plugin;
pub mod project_message;
pub mod projection;

pub use image_offload::{ImageOffloadSession, offload_oldest_images};
pub use plugin::{
    PLUGIN_INJECT, PLUGIN_NAME, RequestErrorRecovery, SummaryRecovery, recover_request_error,
    recover_summary_error,
};
pub use project_message::offload_message_images;
pub use projection::{
    ImageOffloadError, ImageOffloadMessageProjection, ImageOffloadProjectionContext,
    ImageOffloadTarget, image_offload_event_data, project_image_offload,
};
