use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use dsh_prelude::futures::channel::oneshot;

/// Decisions this interactive client presentation supports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApprovalDecision {
    AllowedOnce,
    Rejected,
}

/// Requester-owned localized presentation text with an English fallback.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalizedReason {
    pub fallback: String,
    pub localized: HashMap<String, String>,
}

/// Host approval request projected through the remote event boundary.
#[derive(Clone, Default)]
pub struct ApprovalPresentationRequest {
    pub tool_name: String,
    pub call_id: Option<String>,
    pub reason: Option<String>,
    pub display_reason: Option<LocalizedReason>,
    /// Adapter-owned cancellation notification. It is a callback rather than a
    /// process-global AbortSignal so native hosts can bridge any cancellation primitive.
    pub on_abort: Option<Rc<dyn Fn()>>,
}

/// Terminal non-decision outcomes of a pending approval.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PendingApprovalError {
    Delegated,
    Aborted(String),
    AlreadySettled(String),
}

impl std::fmt::Display for PendingApprovalError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Delegated => write!(f, "pending approval delegated"),
            Self::Aborted(reason) => write!(f, "approval request was aborted: {reason}"),
            Self::AlreadySettled(key) => write!(f, "pending approval {key} is already settled"),
        }
    }
}

impl std::error::Error for PendingApprovalError {}

pub type PendingApprovalResult = Result<ApprovalDecision, PendingApprovalError>;

static NEXT_APPROVAL_KEY: AtomicU64 = AtomicU64::new(0);

enum Settlement {
    Pending(oneshot::Sender<PendingApprovalResult>),
    Settled,
}

/// One answerable client presentation of a pending host waterfall. Instances
/// are single-threaded UI objects and intentionally use `Rc`/`RefCell`.
pub struct PendingApproval {
    pub kind: &'static str,
    /// Opaque render identity and one-shot remount axis.
    pub key: String,
    pub tool_name: String,
    pub session_id: String,
    pub call_id: Option<String>,
    pub reason: Option<String>,
    pub display_reason: Option<LocalizedReason>,
    settlement: Rc<RefCell<Settlement>>,
}

impl PendingApproval {
    /// Construct a pending presentation and its host-waterfall result receiver.
    pub fn new(
        session_id: impl Into<String>,
        request: ApprovalPresentationRequest,
    ) -> (Self, oneshot::Receiver<PendingApprovalResult>) {
        let sequence = NEXT_APPROVAL_KEY.fetch_add(1, Ordering::Relaxed) + 1;
        let (sender, receiver) = oneshot::channel();
        (
            Self {
                kind: "approval",
                key: format!("approval:{sequence}"),
                tool_name: request.tool_name,
                session_id: session_id.into(),
                call_id: request.call_id,
                reason: request.reason,
                display_reason: request.display_reason,
                settlement: Rc::new(RefCell::new(Settlement::Pending(sender))),
            },
            receiver,
        )
    }

    /// Availability after answer or withdrawal.
    pub fn answerable(&self) -> bool {
        matches!(&*self.settlement.borrow(), Settlement::Pending(_))
    }

    /// Resolve the host waterfall with the user's decision.
    pub fn answer(&self, outcome: ApprovalDecision) -> Result<(), PendingApprovalError> {
        self.finish(Ok(outcome))
    }

    /// Delegate an unanswered request to the next waterfall listener.
    pub fn delegate(&self) {
        if !self.answerable() {
            return;
        }
        let _ = self.finish(Err(PendingApprovalError::Delegated));
    }

    /// End an unanswered presentation when transport, scope, or plugin lifetime ends.
    pub fn abort(&self, reason: impl Into<String>) {
        if !self.answerable() {
            return;
        }
        let _ = self.finish(Err(PendingApprovalError::Aborted(reason.into())));
    }

    pub fn is_delegation(error: &PendingApprovalError) -> bool {
        matches!(error, PendingApprovalError::Delegated)
    }

    fn finish(&self, result: PendingApprovalResult) -> Result<(), PendingApprovalError> {
        let sender = {
            let mut settlement = self.settlement.borrow_mut();
            match std::mem::replace(&mut *settlement, Settlement::Settled) {
                Settlement::Pending(sender) => sender,
                Settlement::Settled => {
                    return Err(PendingApprovalError::AlreadySettled(self.key.clone()));
                }
            }
        };
        // If the waterfall owner disappeared, the user-visible settlement still
        // remains final; send failure is intentionally not a second settlement.
        let _ = sender.send(result);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approval_settles_once() {
        let (pending, result) = PendingApproval::new(
            "s",
            ApprovalPresentationRequest {
                tool_name: "shell".into(),
                ..Default::default()
            },
        );
        assert!(pending.answerable());
        pending
            .answer(ApprovalDecision::AllowedOnce)
            .expect("first answer");
        assert!(!pending.answerable());
        assert!(matches!(
            pending.answer(ApprovalDecision::Rejected),
            Err(PendingApprovalError::AlreadySettled(_))
        ));
        let outcome = result.now_or_never().expect("settled").expect("sent");
        assert_eq!(outcome, Ok(ApprovalDecision::AllowedOnce));
    }

    #[test]
    fn delegation_is_distinct() {
        let (pending, result) = PendingApproval::new("s", ApprovalPresentationRequest::default());
        pending.delegate();
        let outcome = result.now_or_never().expect("settled").expect("sent");
        assert_eq!(outcome, Err(PendingApprovalError::Delegated));
        assert!(PendingApproval::is_delegation(
            &PendingApprovalError::Delegated
        ));
    }

    use dsh_prelude::futures::FutureExt;
}
