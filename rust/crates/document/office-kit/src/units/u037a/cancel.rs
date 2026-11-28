//! Cooperative cancellation used by queued conversion operations.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use dsh_prelude::tokio::sync::watch;

use crate::units::u037a::errors::{OfficeKitError, OfficeKitErrorCode};

#[derive(Debug)]
struct CancellationState {
    cancelled: AtomicBool,
    sender: watch::Sender<bool>,
    // Keeping one receiver alive makes cancellation delivery independent of waiter timing.
    _receiver: watch::Receiver<bool>,
}

/// Cloneable cancellation token with abort-signal-like semantics.
///
/// Cancellation is permanent, shared by every clone, and wakes all waiters.
#[derive(Clone, Debug)]
pub struct CancellationToken {
    state: Arc<CancellationState>,
}

impl Default for CancellationToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancellationToken {
    /// Create a live token.
    pub fn new() -> Self {
        let (sender, receiver) = watch::channel(false);
        Self {
            state: Arc::new(CancellationState {
                cancelled: AtomicBool::new(false),
                sender,
                _receiver: receiver,
            }),
        }
    }

    /// Permanently cancel the token and wake every waiter.
    pub fn cancel(&self) {
        self.state.cancelled.store(true, Ordering::SeqCst);
        self.state.sender.send_replace(true);
    }

    /// Whether cancellation has already been requested.
    pub fn is_cancelled(&self) -> bool {
        self.state.cancelled.load(Ordering::SeqCst)
    }

    /// Wait until cancellation is requested; returns immediately for an already-cancelled token.
    pub async fn cancelled(&self) {
        let mut receiver = self.state.sender.subscribe();
        while !self.is_cancelled() {
            if receiver.changed().await.is_err() {
                return;
            }
        }
    }

    /// Abort-signal style synchronous check.
    pub fn throw_if_cancelled(&self) -> Result<(), OfficeKitError> {
        if self.is_cancelled() {
            Err(cancelled_error())
        } else {
            Ok(())
        }
    }
}

/// Error used when an operation observes its shared conversion lifetime ending.
pub fn cancelled_error() -> OfficeKitError {
    OfficeKitError::new(OfficeKitErrorCode::Failed, "Office conversion cancelled")
}

#[cfg(test)]
mod tests {
    use super::CancellationToken;

    #[test]
    fn cancellation_is_shared_and_permanent() {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(async {
                let token = CancellationToken::new();
                let clone = token.clone();
                assert!(!token.is_cancelled());
                clone.cancel();
                assert!(token.is_cancelled());
                token.cancelled().await;
                assert!(token.throw_if_cancelled().is_err());
            });
    }
}
