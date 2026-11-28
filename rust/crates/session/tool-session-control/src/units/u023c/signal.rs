//! Narrow AbortSignal facade used until the core tool executor owns a shared Rust signal type.

use super::errors::{AbortReason, SessionControlError};
use tokio::sync::watch;

/// Read-only cancellation signal with ECMAScript AbortSignal race semantics.
#[derive(Clone, Debug)]
pub struct AbortSignal {
    receiver: watch::Receiver<Option<AbortReason>>,
}

impl AbortSignal {
    pub fn is_aborted(&self) -> bool {
        self.receiver.borrow().is_some()
    }

    pub fn reason(&self) -> Option<AbortReason> {
        self.receiver.borrow().clone()
    }

    /// Equivalent to `signal.throwIfAborted()` before pipeline normalization.
    pub fn throw_if_aborted(&self) -> Result<(), SessionControlError> {
        match self.reason() {
            Some(reason) => Err(SessionControlError::abort(&reason)),
            None => Ok(()),
        }
    }

    /// Wait for the first abort reason. If the controller is dropped without
    /// aborting, the signal remains pending forever rather than inventing a cancellation.
    pub async fn wait(&self) -> AbortReason {
        let mut receiver = self.receiver.clone();
        loop {
            if let Some(reason) = receiver.borrow_and_update().clone() {
                return reason;
            }
            if receiver.changed().await.is_err() {
                std::future::pending::<()>().await;
                unreachable!("pending cancellation never completes");
            }
        }
    }
}

/// Owner side of one execution cancellation signal. First abort wins.
#[derive(Debug)]
pub struct AbortController {
    sender: watch::Sender<Option<AbortReason>>,
}

impl AbortController {
    pub fn new() -> (Self, AbortSignal) {
        let (sender, receiver) = watch::channel(None);
        (Self { sender }, AbortSignal { receiver })
    }

    /// Subscribe another read-only signal view for this controller.
    pub fn signal(&self) -> AbortSignal {
        AbortSignal {
            receiver: self.sender.subscribe(),
        }
    }

    pub fn abort(&self, reason: AbortReason) -> bool {
        self.sender.send_if_modified(|current| {
            if current.is_some() {
                return false;
            }
            *current = Some(reason);
            true
        })
    }
}

impl Default for AbortController {
    fn default() -> Self {
        Self::new().0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn first_abort_reason_wins_and_is_observable() {
        let (controller, signal) = AbortController::new();
        assert!(!signal.is_aborted());
        assert!(controller.abort(AbortReason::cancelled("Cancelled")));
        assert!(!controller.abort(AbortReason::cancelled("Later")));
        assert_eq!(signal.wait().await, AbortReason::cancelled("Cancelled"));
        assert!(signal.throw_if_aborted().is_err());
    }
}
