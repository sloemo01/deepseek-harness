//! Cooperative cancellation used by queued conversion operations.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use dsh_prelude::tokio::sync::Notify;

use crate::units::u037a::errors::{OfficeKitError, OfficeKitErrorCode};

#[derive(Debug)]
struct CancellationState {
    cancelled: AtomicBool,
    notify: Notify,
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
        Self {
            state: Arc::new(CancellationState {
                cancelled: AtomicBool::new(false),
                notify: Notify::new(),
            }),
        }
    }

    /// Permanently cancel the token and wake every waiter.
    pub fn cancel(&self) {
        self.state.cancelled.store(true, Ordering::SeqCst);
        self.state.notify.notify_waiters();
    }

    /// Whether cancellation has already been requested.
    pub fn is_cancelled(&self) -> bool {
        self.state.cancelled.load(Ordering::SeqCst)
    }

    /// Wait until cancellation is requested; returns immediately for an already-cancelled token.
    pub async fn cancelled(&self) {
        while !self.is_cancelled() {
            self.state.notify.notified().await;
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
