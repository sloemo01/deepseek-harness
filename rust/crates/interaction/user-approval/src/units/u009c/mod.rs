//! Migration unit `u009c` for `packages/interaction/user-approval`.
//!
//! Implements the approval capability seam: durable policy overrides, the
//! `approvalState` projection fold, turn-enclosed `approval/asked` +
//! `approval/decided` audit pairing, scoped answerer waterfall dispatch,
//! cancellation racing, fail-closed normalization, live policy-switch notices,
//! and cache-safe system-prompt policy text.
//!
//! Cross-lane integration note: Session, Agent, system-prompt registration,
//! and Cordis' dynamic scoped event bus are owned by other migration lanes.
//! This unit therefore defines narrow facades in `facades.rs` plus a native
//! approval-specific answerer registry in `registry.rs`. The facades expose
//! only oracle-consumed behavior and are the intended adaptation points for
//! the real lanes; no behavior is stubbed behind them.

pub mod facades;
pub mod projection;
pub mod registry;
pub mod request;
pub mod service;
pub mod types;

pub use facades::{
    ApprovalAgent, ApprovalAgentKey, ApprovalSession, ApprovalSessionEvent, MemoryApprovalSession,
};
pub use projection::{APPROVAL_STATE_VERSION, ApprovalState, approval_state_of};
pub use registry::{
    AnswererResponse, AnswererResult, ApprovalAnswerer, ApprovalAnswererNext,
    ApprovalAnswererRegistry, answerer_fn, immediate_answerer, invalid_answerer,
    normalize_answerer_result,
};
pub use request::{ApprovalRequest, ApprovalRequestEvent};
pub use service::{
    APPROVAL_SYSTEM_PROMPT_CONTEXT_NAME, APPROVAL_SYSTEM_PROMPT_ORDER, ApprovalConfig,
    ApprovalPlugin, ApprovalRequestError, ApprovalService, ApprovalSystemPromptContext,
    InvalidApprovalPolicy, approval_policy_options, parse_approval_policy, set_approval_policy,
    set_approval_policy_untrusted, set_approval_policy_with_source,
};
pub use types::{
    APPROVAL_POLICIES, ASK_SENTENCE, ApprovalAskedPayload, ApprovalContentBlock,
    ApprovalDecidedPayload, ApprovalMessageRole, ApprovalOutcome, ApprovalPolicy,
    ApprovalPolicyPayload, ApprovalPolicySource, ApprovalRequestId, DisplayReason, NEVER_SENTENCE,
    UserApprovalMessage, UserApprovalMessageSource, approval_request_id,
    create_policy_switch_message, policy_switch_notice,
};
