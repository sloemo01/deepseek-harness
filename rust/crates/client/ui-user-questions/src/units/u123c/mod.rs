//! Migration unit `u123c` for `packages/client/ui-user-questions`.
//!
//! Platform-neutral question domain behavior: exact dictionaries, pending
//! card/waterfall lifecycle, card-registry reconciliation, and answer
//! projection/parsing rules. GPUI rendering for these models lives in `u123b`.

pub mod cards;
pub mod contract;
pub mod locales;
pub mod reply;

pub use cards::{
    ActiveQuestionRow, MemoryPendingInteractionPublisher, PendingInteractionPublisher,
    QuestionCards, UserQuestionRecord, answer_question_with_waterfall,
    reconcile_continued_questions, unwrap_remote_result,
};
pub use contract::{
    AbortSignal, ApprovalDisplay, ApprovalLocalizedText, ApprovalSubject, PendingQuestion,
    PendingQuestionKind, PlanReview, QuestionAnswer, QuestionAnswerChannel, QuestionAnswerItem,
    QuestionCardSnapshot, QuestionCountdown, QuestionDismissal, QuestionIntent,
    QuestionInteractionError, QuestionItem, QuestionOption, QuestionRejectionCode,
    QuestionRpcChannel, QuestionSeat, QuestionWaitState, QuestionWaterfallChannel,
    QuestionWaterfallRejection, QuestionWaterfallRequest, UserQuestionError, UserQuestionState,
    create_waterfall_request, plan_review_of,
};
pub use locales::{QUESTION_KEYS, lookup, translate, translate_common, translate_seconds};
pub use reply::{
    AnsweredQuestionState, ConversationGroupTree, ConversationLocation, ConversationMatch,
    ConversationMatchRole, ConversationVisibility, QuestionReplyAnswer, QuestionReplyData,
    QuestionReplyPairs, QuestionReplyQuestion, QuestionReplyState, QuestionReplyViewNode,
    answered_question_match, answered_question_start, answered_question_update,
    answered_question_view_node, call_questions, question_reply_match, question_reply_start,
    question_reply_view_node, reply_answer_values, reply_clipboard_text, reply_clipboard_text_with,
    reply_pairs_of, reply_source, result_reply,
};
