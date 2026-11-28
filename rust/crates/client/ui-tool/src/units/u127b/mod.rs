//! Platform-neutral tool-card models for ask/user receipts, compact detail
//! cards, entity/control output, inspections, and read/search/diff/image cards.
//!
//! These modules port the TypeScript model layer exactly as pure data logic.
//! They intentionally do not depend on GPUI; render adapters consume these
//! models from the UI units above them.

pub mod cards;
pub mod control;
pub mod detail;
pub mod details;
pub mod inspection;
pub mod misc;
pub mod types;

pub use cards::{
    CHAT_DIFF_MAX_LINES, CHAT_READ_MAX_LINES, CHAT_SEARCH_MAX_LINES, DiffCardModel, DiffCardProps,
    DiffHunk, ImageAttachmentRef, ImageCardImage, ImageCardModel, ImageDimensions, ReadBlockLine,
    ReadCardModel, SearchCardModel, SearchCardPayload, SearchFileGroup, SearchMatch,
    diff_card_model, image_card_model, read_call_line, read_card_model, recorded_absolute_path,
    search_card_model,
};
pub use control::{control_details, subagent_details};
pub use detail::{
    detail_badge, detail_json, detail_label, detail_list, detail_record, inspection_items, nonempty,
};
pub use details::{details_card_model, todos_detail};
pub use inspection::{date_text, inspection_details};
pub use misc::{
    AnsweredQuestionCardItem, AskQuestionCardModel, AutoReviewDenialPresentation,
    CodeToolbarLabels, DiffBlockLabels, MarkdownCodeLabels, MarkdownLabels, OfficeRowModel,
    ReadBlockLabels, SearchBlockLabels, UnansweredQuestionCardItem, WebBlockLabels,
    code_toolbar_labels, diff_block_labels, localize_auto_review_denial, markdown_labels,
    normalize_auto_review_reason, office_row_model, parsed_tool_call, read_block_labels,
    search_block_labels, single_result_text, web_block_labels,
};
pub use types::{
    DetailBadge, DetailNumber, DetailTone, ToolDetailChange, ToolDetailCode, ToolDetailField,
    ToolDetailGroup, ToolDetailItem, ToolDetailLocation, ToolDetailStatus, ToolDetailUnchanged,
    ToolDetailsModel, Translate, abbreviate_home_path, display_path, has_spill_notice,
    is_absolute_workspace_path, is_windows_style_path, relativize_to_cwd, resolve_workspace_path,
    tr, tr_args,
};
