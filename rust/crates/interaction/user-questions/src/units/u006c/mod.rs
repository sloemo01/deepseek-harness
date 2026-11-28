//! Migration unit `u006c` for `packages/interaction/user-questions`.
//!
//! This unit owns the user-questions wire vocabulary, coded error taxonomy,
//! pure Session projection fold, foreground timed-wait state machine, and the
//! service validation/composition/late-reply semantics. Cross-lane Cordis,
//! Agent, Session-projection, and remoting seams are narrow executable facades
//! documented in `facades.rs` and `README.md`.

pub mod error;
pub mod facades;
pub mod projection;
pub mod service;
pub mod signal;
pub mod timed_wait;
pub mod types;

pub use error::{
    ErrorFacts, HarnessErrorData, ProviderFailure, UserQuestionError, UserQuestionServiceError,
    aborted_question,
};
pub use facades::{
    AgentRuntime, AnswerFuture, AskUserQuestionRequest, AskUserQuestionRequestEvent,
    DirectAnswerer, InboxMessageEvent, LiveAgentRegistry, NextAnswerer, UserQuestionAnswerer,
    UserQuestionProjectionStore, error_facts_from_value,
};
pub use projection::{
    ASK_USER_QUESTION_TOOL, ProjectionValidationError, TIMED_WAIT_PARAMETER, TOOL_OUTCOME_UNKNOWN,
    USER_QUESTION_PROJECTION_DEFINITION, UserQuestionFold, UserQuestionProjectionDefinition,
    UserQuestionProjectionState, apply_user_question_event, fold_user_questions,
    is_timed_ask_user_question_schema, parse_projection_state, parse_projection_view, questions_of,
};
pub use service::{
    AnswererRegistration, USER_QUESTIONS_SERVICE_NAME, UserQuestionService,
    UserQuestionServiceConfig,
};
pub use signal::{AbortController, AbortSignal};
pub use timed_wait::{TimedQuestionWait, WaitFrame};
pub use types::*;
