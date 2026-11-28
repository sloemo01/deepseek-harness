//! Conversation slot contracts and scope-addressed service orchestration.

pub mod service;
pub mod slots;

pub use service::{
    ABSENT_UPLOAD_LIMIT, ConversationController, ConversationSessionFace,
    DraftAttachmentSerializationResult, FileUploadProvider, IConversation, InputSubmitMode,
    PromptContent, QueueAction, RemoteFailure, ScopedConversation, SnapshotStore,
    SnapshotSubscription, SubmitOutcome, UnsupportedImageMediaTypeError, UploadCancellation,
    UploadFailure, UploadOutcome, UploadProgress, UploadReceipt, base64_encode, base64_image_of,
    browser_draft_attachment, encode_image, image_media_type, is_image_media_type, next_paint,
    probe_dimensions, revoke_preview,
};
pub use slots::*;
