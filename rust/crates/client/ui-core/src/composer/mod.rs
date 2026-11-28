//! Composer draft semantics, caret-safe document transforms, submit policy,
//! and browser attachment/submission state machines.

pub mod browser;
pub mod draft;
pub mod draft_editor;
pub mod draft_state;
pub mod input_machine;
pub mod user_text_document;

pub use browser::{
    AttachmentUploadState, BrowserSubmitMachine, BrowserSubmitOutcome, ComposerAttachment,
    ComposerDraft, SubmitPhase, enter_submits, parse_command_line, reference_tokens, splice_utf16,
    utf16_offset_to_byte,
};
pub use draft::*;
pub use draft_editor::*;
pub use draft_state::*;
pub use input_machine::*;
pub use user_text_document::*;
