//! Cancellation token with JavaScript `AbortSignal`-like first-reason semantics.

use dsh_prelude::tokio;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

type CancellationCallback = Arc<dyn Fn() + Send + Sync>;

struct CancellationInner {
    reason: Mutex<Option<String>>,
    callbacks: Mutex<(u64, Vec<(u64, CancellationCallback)>)>,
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
                callbacks: Mutex::new((0, Vec::new())),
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
        let callbacks = self
            .inner
            .callbacks
            .lock()
            .expect("cancellation callbacks poisoned")
            .1
            .clone();
        self.inner.notify.notify_waiters();
        for (_id, callback) in callbacks {
            callback();
        }
        true
    }

    /// Register a synchronous cancellation listener. Listeners run in
    /// registration order after the winning reason is committed, mirroring
    /// `AbortSignal` event dispatch closely enough for cross-token propagation.
    /// The returned id can be removed when the owner settles.
    pub fn on_cancel(&self, callback: impl Fn() + Send + Sync + 'static) -> u64 {
        let mut callbacks = self
            .inner
            .callbacks
            .lock()
            .expect("cancellation callbacks poisoned");
        callbacks.0 += 1;
        let id = callbacks.0;
        callbacks.1.push((id, Arc::new(callback)));
        if self.is_cancelled() {
            drop(callbacks);
            if let Some((_, callback)) = self
                .inner
                .callbacks
                .lock()
                .expect("cancellation callbacks poisoned")
                .1
                .iter()
                .find(|(listener, _)| *listener == id)
                .cloned()
            {
                callback();
            }
        }
        id
    }

    /// Remove one listener registered with [`Self::on_cancel`].
    pub fn remove_cancel_listener(&self, id: u64) {
        self.inner
            .callbacks
            .lock()
            .expect("cancellation callbacks poisoned")
            .1
            .retain(|(listener, _)| *listener != id);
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

    #[test]
    fn synchronous_listeners_propagate_in_order_and_can_be_removed() {
        use std::sync::{Arc, Mutex};
        let token = CancellationToken::new();
        let calls = Arc::new(Mutex::new(Vec::new()));
        let first_calls = Arc::clone(&calls);
        token.on_cancel(move || first_calls.lock().expect("calls").push(1));
        let removed_calls = Arc::clone(&calls);
        let removed = token.on_cancel(move || removed_calls.lock().expect("calls").push(2));
        let third_calls = Arc::clone(&calls);
        token.on_cancel(move || third_calls.lock().expect("calls").push(3));
        token.remove_cancel_listener(removed);
        token.cancel("go");
        assert_eq!(*calls.lock().expect("calls"), vec![1, 3]);
    }
}
