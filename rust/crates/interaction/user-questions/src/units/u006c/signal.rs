//! Process-local cancellation signals with JavaScript `AbortSignal` semantics.
//!
//! This is a narrow unit-local facade until the migration's shared runtime
//! cancellation primitive lands. It preserves the behavior user-questions
//! relies on: monotonic cancellation, first-reason-wins publication, synchronous
//! state reads, and asynchronous wakeups.

use crate::units::u006c::error::ErrorFacts;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

#[derive(Debug)]
struct SignalState {
    aborted: AtomicBool,
    reason: Mutex<Option<ErrorFacts>>,
    notify: Notify,
}

/// Cloneable cancellation signal. Clones are the same signal identity.
#[derive(Clone, Debug)]
pub struct AbortSignal {
    state: Arc<SignalState>,
}

impl AbortSignal {
    fn new() -> Self {
        Self {
            state: Arc::new(SignalState {
                aborted: AtomicBool::new(false),
                reason: Mutex::new(None),
                notify: Notify::new(),
            }),
        }
    }

    /// Whether cancellation has been requested.
    pub fn aborted(&self) -> bool {
        self.state.aborted.load(Ordering::SeqCst)
    }

    /// First cancellation reason, when the abort carried one.
    pub fn reason(&self) -> Option<ErrorFacts> {
        self.state
            .reason
            .lock()
            .ok()
            .and_then(|reason| reason.clone())
    }

    /// Resolve once cancellation occurs. The notified future is created before
    /// the state check so a concurrent `notify_waiters` cannot be missed.
    pub async fn wait(&self) {
        loop {
            let notified = self.state.notify.notified();
            tokio::pin!(notified);
            if self.aborted() {
                return;
            }
            notified.await;
            if self.aborted() {
                return;
            }
        }
    }

    fn abort(&self, reason: Option<ErrorFacts>) {
        if self.aborted() {
            return;
        }
        if let Ok(mut slot) = self.state.reason.lock() {
            if self.aborted() {
                return;
            }
            *slot = reason;
            self.state.aborted.store(true, Ordering::SeqCst);
        } else {
            self.state.aborted.store(true, Ordering::SeqCst);
        }
        self.state.notify.notify_waiters();
    }

    /// Whether two clones name the same signal identity.
    pub fn same(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.state, &other.state)
    }
}

/// Owner half of an [`AbortSignal`].
#[derive(Clone, Debug)]
pub struct AbortController {
    signal: AbortSignal,
}

impl Default for AbortController {
    fn default() -> Self {
        Self::new()
    }
}

impl AbortController {
    /// Create a live controller/signal pair.
    pub fn new() -> Self {
        Self {
            signal: AbortSignal::new(),
        }
    }

    /// The signal shared with consumers.
    pub fn signal(&self) -> AbortSignal {
        self.signal.clone()
    }

    /// Abort with structured error facts. The first abort wins.
    pub fn abort(&self, reason: ErrorFacts) {
        self.signal.abort(Some(reason));
    }

    /// Abort without a reason, matching JavaScript `controller.abort()`.
    pub fn abort_without_reason(&self) {
        self.signal.abort(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn first_reason_wins_and_waiters_wake() {
        let controller = AbortController::new();
        let signal = controller.signal();
        let waiting = tokio::spawn({
            let signal = signal.clone();
            async move {
                signal.wait().await;
                signal.reason()
            }
        });
        controller.abort(ErrorFacts::message("first"));
        controller.abort(ErrorFacts::message("second"));
        assert_eq!(
            waiting.await.unwrap().map(|facts| facts.message),
            Some("first".to_owned())
        );
        assert!(signal.aborted());
    }
}
