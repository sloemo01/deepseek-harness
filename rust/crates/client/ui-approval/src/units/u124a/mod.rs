//! Migration unit `u124a` for `packages/client/ui-approval`.
//!
//! Native approval interaction and GPUI presentation. The unit implements the
//! one-shot pending-decision lifecycle, delegation sentinel, answer locking,
//! Enter/Escape keyboard semantics, warning presentation, exact localized
//! dictionaries, and the visual structure/metrics of the browser approval card.

pub mod card;
pub mod locales;
pub mod pending;

pub use card::{
    ApprovalAction, ApprovalCardController, ApprovalCardInput, ApprovalDecisionRequest,
    ApprovalSubject, ApprovalWarningCopy, approval_card,
};
pub use locales::{ApprovalCopy, ApprovalKey, copy_for_locale};
pub use pending::{
    ApprovalDecision, ApprovalPresentationRequest, PendingApproval, PendingApprovalError,
    PendingApprovalResult,
};
