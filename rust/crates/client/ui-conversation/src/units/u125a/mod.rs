//! Conversation session stores, file-intake routing, and native queue dock.

pub mod file_intake;
pub mod queue_model;
pub mod queue_view;
pub mod stores;

pub use file_intake::{
    ClipboardFile, ComposerFileIntake, ComposerFileIntakeTarget, PasteEvent, clipboard_files,
};
pub use queue_model::{
    PendingAttachment, PendingImageAttachment, PendingSubmission, QueueAction, QueueAttachment,
    QueueDockState, QueueEditing, QueueNoticeLevel, QueueOperations, QueuedMessage,
    SubmissionPlacement, apply_queue_action, authoritative_queue, file_size_text, pending_queue,
    queue_attachments, save_queue_edit, text_of,
};
pub use queue_view::{
    QueueActionHandler, QueueDockPresentation, QueueDockView, QueueInlineEditorRenderer,
    QueueUserTextRenderer,
};
pub use stores::{
    CONVERSATION_STORE_KEY, DEFAULT_VIEW_ID, FIXED_VIEW_ID, TRAJECTORY_VIEW_ID, ViewPins,
    create_conversation_store, create_view_pins, read_conversation_draft,
    read_conversation_view_preference, resolve_active_view,
};
