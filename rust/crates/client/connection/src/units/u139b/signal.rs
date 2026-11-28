//! Small AbortSignal facade owned by this migration unit.
//!
//! The cross-crate cancellation API is still being integrated; this type keeps
//! the browser contract explicit: a synchronous cancellation bit, a winning
//! reason, and synchronous propagation to listeners.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};

use tokio::sync::Notify;

#[derive(Debug, Default)]
struct Inner {
    aborted: AtomicBool,
    reason: Mutex<Option<String>>,
    notify: Notify,
    dependents: Mutex<Vec<Weak<Inner>>>,
}

impl Inner {
    fn abort(&self, reason: Option<String>) {
        if self.aborted.load(Ordering::Acquire) {
            return;
        }
        *self.reason.lock().expect("abort reason poisoned") = reason.clone();
        self.aborted.store(true, Ordering::Release);
        self.notify.notify_waiters();
        let dependents = std::mem::take(&mut *self.dependents.lock().expect("dependents poisoned"));
        for dependent in dependents.iter().filter_map(Weak::upgrade) {
            dependent.abort(reason.clone());
        }
    }
}

/// Clonable cancellation token equivalent to the browser `AbortSignal` used by
/// the TypeScript client. One value acts as both controller and signal.
#[derive(Clone, Debug, Default)]
pub struct ClientAbortSignal(Arc<Inner>);

impl ClientAbortSignal {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn abort(&self, reason: impl Into<Option<String>>) {
        self.0.abort(reason.into());
    }

    pub fn is_aborted(&self) -> bool {
        self.0.aborted.load(Ordering::Acquire)
    }

    pub fn reason(&self) -> Option<String> {
        self.0.reason.lock().expect("abort reason poisoned").clone()
    }

    pub async fn aborted(&self) {
        loop {
            let notified = self.0.notify.notified();
            if self.is_aborted() {
                return;
            }
            notified.await;
        }
    }

    pub fn any(signals: &[ClientAbortSignal]) -> Self {
        let joined = Self::new();
        for signal in signals {
            if signal.is_aborted() {
                joined.abort(signal.reason());
                return joined;
            }
            signal
                .0
                .dependents
                .lock()
                .expect("dependents poisoned")
                .push(Arc::downgrade(&joined.0));
        }
        joined
    }

    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn first_reason_wins_and_any_propagates() {
        let a = ClientAbortSignal::new();
        let b = ClientAbortSignal::new();
        let joined = ClientAbortSignal::any(&[a.clone(), b.clone()]);
        b.abort(Some("first".into()));
        a.abort(Some("second".into()));
        joined.aborted().await;
        assert_eq!(joined.reason().as_deref(), Some("first"));
    }
}
