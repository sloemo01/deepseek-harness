//! Native cancellation token used where the TypeScript oracle accepts an
//! `AbortSignal`.
//!
//! The token is one-way, cloneable, and task-safe. Waiters are woken through
//! `tokio::sync::Notify`; cancellation carries an optional diagnostic reason
//! so callers can preserve the AbortSignal-style cause in error text.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Debug, Default)]
struct CancellationState {
    cancelled: AtomicBool,
    reason: Mutex<Option<String>>,
    notify: tokio::sync::Notify,
}

/// Cloneable one-way cancellation token analogous to `AbortSignal`.
#[derive(Debug, Clone, Default)]
pub struct CancellationToken {
    state: Arc<CancellationState>,
}

impl CancellationToken {
    pub fn new() -> Self {
        Self::default()
    }

    /// Cancel with no additional reason.
    pub fn cancel(&self) {
        self.cancel_with_reason(None::<&str>);
    }

    /// Cancel with a diagnostic reason. The first cancellation wins.
    pub fn cancel_with_reason(&self, reason: Option<impl Into<String>>) {
        if self.state.cancelled.swap(true, Ordering::SeqCst) {
            return;
        }
        *self
            .state
            .reason
            .lock()
            .expect("cancellation reason poisoned") = reason.map(Into::into);
        self.state.notify.notify_waiters();
    }

    pub fn is_cancelled(&self) -> bool {
        self.state.cancelled.load(Ordering::SeqCst)
    }

    pub fn reason(&self) -> Option<String> {
        self.state
            .reason
            .lock()
            .expect("cancellation reason poisoned")
            .clone()
    }

    /// Resolve when cancellation is observed; returns immediately when the
    /// token was already cancelled.
    pub async fn cancelled(&self) {
        if self.is_cancelled() {
            return;
        }
        loop {
            let notified = self.state.notify.notified();
            if self.is_cancelled() {
                return;
            }
            notified.await;
            if self.is_cancelled() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cancellation_is_one_way_and_wakes_waiters() {
        let token = CancellationToken::new();
        let waiter = token.clone();
        let task = tokio::spawn(async move {
            waiter.cancelled().await;
            waiter.reason()
        });
        token.cancel_with_reason(Some("stop"));
        assert_eq!(task.await.unwrap(), Some("stop".into()));
        assert!(token.is_cancelled());
        token.cancel_with_reason(Some("later"));
        assert_eq!(token.reason(), Some("stop".into()));
    }
}
