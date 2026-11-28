//! Cancellation and small asynchronous lifecycle primitives shared by controllers.

use dsh_prelude::tokio::sync::Notify;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Cloneable cancellation token analogous to the browser `AbortSignal` used by
/// the TypeScript oracle. Cancellation is one-way, synchronous to observe, and
/// wakes all asynchronous waiters.
#[derive(Clone, Default)]
pub struct CancellationToken {
    inner: Arc<CancellationState>,
}

#[derive(Default)]
struct CancellationState {
    cancelled: AtomicBool,
    notify: Notify,
}

impl CancellationToken {
    /// Create a live token.
    pub fn new() -> Self {
        Self::default()
    }

    /// Cancel every current and future waiter.
    pub fn cancel(&self) {
        if !self.inner.cancelled.swap(true, Ordering::SeqCst) {
            self.inner.notify.notify_waiters();
        }
    }

    /// Whether cancellation has been requested.
    pub fn is_cancelled(&self) -> bool {
        self.inner.cancelled.load(Ordering::SeqCst)
    }

    /// Return an error if cancellation has been requested.
    pub fn check(&self) -> Result<(), crate::units::u002::error::RemoteError> {
        if self.is_cancelled() {
            Err(crate::units::u002::error::RemoteError::cancelled(
                "operation was cancelled",
            ))
        } else {
            Ok(())
        }
    }

    /// Wait until cancellation.
    pub async fn cancelled(&self) {
        if self.is_cancelled() {
            return;
        }
        self.inner.notify.notified().await;
    }
}
