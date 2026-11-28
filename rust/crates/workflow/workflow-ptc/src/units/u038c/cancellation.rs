//! Cancellation token with JavaScript `AbortSignal`-like first-reason semantics.

use dsh_prelude::tokio;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

struct CancellationInner {
    reason: Mutex<Option<String>>,
    notify: Notify,
}

/// Cloneable cancellation signal. The first cancellation reason wins, and
/// waiters observe cancellation even when they start waiting after it fired.
#[derive(Clone)]
pub struct CancellationToken {
    inner: Arc<CancellationInner>,
}

impl Default for CancellationToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancellationToken {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(CancellationInner {
                reason: Mutex::new(None),
                notify: Notify::new(),
            }),
        }
    }

    /// Cancel with `reason`. Returns whether this call won the race.
    pub fn cancel(&self, reason: impl Into<String>) -> bool {
        let reason = reason.into();
        let mut slot = self
            .inner
            .reason
            .lock()
            .expect("cancellation state poisoned");
        if slot.is_some() {
            return false;
        }
        *slot = Some(reason);
        drop(slot);
        self.inner.notify.notify_waiters();
        true
    }

    pub fn is_cancelled(&self) -> bool {
        self.inner
            .reason
            .lock()
            .expect("cancellation state poisoned")
            .is_some()
    }

    pub fn reason(&self) -> Option<String> {
        self.inner
            .reason
            .lock()
            .expect("cancellation state poisoned")
            .clone()
    }

    /// `AbortSignal.throwIfAborted` equivalent at a typed Rust boundary.
    pub fn throw_if_aborted(&self) -> Result<(), String> {
        match self.reason() {
            Some(reason) => Err(reason),
            None => Ok(()),
        }
    }

    /// Resolve once cancellation fires, returning its winning reason.
    pub async fn cancelled(&self) -> String {
        loop {
            let notified = self.inner.notify.notified();
            if let Some(reason) = self.reason() {
                return reason;
            }
            notified.await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::CancellationToken;
    use dsh_prelude::tokio;

    #[tokio::test]
    async fn first_reason_wins_and_late_waiters_observe_it() {
        let token = CancellationToken::new();
        assert!(token.cancel("first"));
        assert!(!token.cancel("second"));
        assert_eq!(token.cancelled().await, "first");
        assert_eq!(token.reason().as_deref(), Some("first"));
    }
}
