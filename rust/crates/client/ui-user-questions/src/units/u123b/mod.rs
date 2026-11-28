//! Migration unit `u123b` for `packages/client/ui-user-questions`.
//!
//! Presentation/session-store layer: per-session draft persistence, exact generic
//! composer flow behavior, and native GPUI render adapters for the generic card,
//! plan-review takeover, and settled reply bubble.

pub mod composer_entity;
pub mod draft_store;
pub mod flow;
pub mod view;

pub use composer_entity::{
    QuestionComposerEntity, create_question_composer_entity, render_question_composer_entity,
};
pub use draft_store::{
    KeyValueStorage, MemoryKeyValueStorage, QUESTION_DRAFT_PERSIST_KEY, QuestionDraftAnswer,
    QuestionDraftProgress, QuestionDraftState, QuestionDraftStore, QuestionDraftStoreFactory,
    QuestionDraftWait, create_persistent_question_draft_store, create_question_draft_store,
    is_question_draft_progress,
};
pub use flow::{
    BusyKind, ExpandedCopy, ExpandedCopyId, QuestionFeedback, QuestionFlowState,
    extract_markdown_plain_text, flow_state_for_pending, initial_drafts, parse_recommended_label,
    recommended_options, restored_wait, wait_status_text,
};
pub use view::{
    CopyToggleAction, LabelAction, QuestionFlowActions, UiAction, plan_review_panel,
    question_composer_view, question_reply_bubble, question_reply_clipboard,
};
