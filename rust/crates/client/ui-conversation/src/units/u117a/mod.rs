//! Native port of `@deepseek-ai/dsh-client-ui-conversation`; see README.md.

pub mod assembler;
pub mod l10n;
pub mod locales;
pub mod records;

pub mod draft;
pub mod draft_editor;
pub mod group_store;
pub mod groups;
pub mod historical_images;
pub mod input_machine;
pub mod request_inspection;
pub mod user_text_document;

pub use draft::{
    format_quote_text, parse_stored_draft, resolve_draft_input, snapshot_draft, utf16_len,
    utf16_slice, validate_draft_snapshot,
};
pub use draft_editor::{
    ArbitrateKey, ArbitrateOutcome, DraftCommand, DraftInput, DraftQuote, DraftReference,
    DraftSnapshot, EditSelection, Occurrence, QuoteSummary, ReferenceAppearance, ReferenceInsert,
    TokenSpan,
};
pub use group_store::{
    ConversationGroupStore, GroupStoreError, GroupSubscription, ObservableGroupSnapshot,
};
pub use groups::{
    ConversationGroupContext, ConversationGroupDefinition, ConversationGroupInput,
    ConversationTimelineSnapshot, ConversationViewNode, GroupKey, GroupNodePosition,
    GroupOperation, GroupReference, GroupSnapshot, GroupUpdate, LocationStatus, NodeChange,
    NodeKey, NodeReference, RenderEntry, TurnLocationSummary,
};
pub use historical_images::{
    AttachmentBytes, AttachmentReadFailure, HistoricalAttachmentReader, HistoricalImageCache,
    HistoricalImageError, ImageAttachmentRef,
};
pub use input_machine::{
    AbortController, AbortSignal, CommandClaim, DraftAttachmentId, InputEffect, InputEvent,
    InputPhase, InputSubmitMode, MessageSubmission, MessageSubmissionState, NoticeLevel,
    PickOutcome, RunMode, SubmissionModel, SubmissionSource, SubmitAttempt, SubmitMachine,
    SubmitOutcome, SubmitOutcomeKind, SubmitSnapshot,
};
pub use request_inspection::{
    AssistantProviderMetadataView, AssistantRequestConfig, AssistantRequestView,
    CompactionRequestView, ContentBlock, ConversationPromptSnapshot, RequestHeader,
    RequestHeaderEvent, RequestHeaderEventData, RequestInspectionSnapshot, RequestPromptChange,
    RequestPromptChangeKind, RequestPromptInspection, RequestPurpose, RequestStatus, RequestView,
    RequestViewBase, SystemPromptNode, ToolSchema, inspect_request_prompt,
};
pub use user_text_document::{
    UserTextDocument, UserTextDocumentInput, UserTextFacts, UserTextNode, UserTextRule,
    UserTextTransformContext, UserTextTransformError,
};
