//! Small cancellation primitive shared by the native Git and lens ports.
//!
//! The harness-wide cancellation service is owned by another migration lane.
//! This token is deliberately narrow: it carries an exact reason string and
//! supports asynchronous waiting, which are the two behaviors `git.ts` and
//! `lenses.ts` consume from `AbortSignal`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tokio::sync::watch;

#[derive(Debug)]
struct CancellationState {
    aborted: AtomicBool,
    reason: Mutex<String>,
    watch: watch::Sender<bool>,
}

/// Cloneable cancellation token with `AbortSignal`-like semantics.
#[derive(Clone, Debug)]
pub struct Cancellation {
    state: Arc<CancellationState>,
}

impl Default for Cancellation {
    fn default() -> Self {
        Self::new()
    }
}

impl Cancellation {
    pub fn new() -> Self {
        let (watch, _) = watch::channel(false);
        Self {
            state: Arc::new(CancellationState {
                aborted: AtomicBool::new(false),
                reason: Mutex::new(String::new()),
                watch,
            }),
        }
    }

    pub fn cancelled_token() -> Self {
        let token = Self::new();
        token.cancel("cancelled");
        token
    }

    pub fn cancel(&self, reason: impl Into<String>) {
        if self
            .state
            .aborted
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }
        if let Ok(mut slot) = self.state.reason.lock() {
            *slot = reason.into();
        }
        let _ = self.state.watch.send(true);
    }

    pub fn is_cancelled(&self) -> bool {
        self.state.aborted.load(Ordering::SeqCst)
    }

    pub fn reason(&self) -> String {
        self.state
            .reason
            .lock()
            .map(|reason| reason.clone())
            .unwrap_or_else(|_| "cancelled".to_string())
    }

    /// Resolve once cancellation happens. A token already cancelled resolves immediately.
    pub async fn cancelled(&self) {
        let mut receiver = self.state.watch.subscribe();
        loop {
            if self.is_cancelled() {
                return;
            }
            if receiver.changed().await.is_err() {
                return;
            }
        }
    }

    /// Return the reason as an error-like value when cancelled.
    pub fn check(&self) -> Result<(), String> {
        if self.is_cancelled() {
            Err(self.reason())
        } else {
            Ok(())
        }
    }

    /// Token cancelled when any parent is cancelled. The first observed reason wins.
    pub fn any(tokens: impl IntoIterator<Item = Cancellation>) -> Cancellation {
        let combined = Cancellation::new();
        for token in tokens {
            if token.is_cancelled() {
                combined.cancel(token.reason());
                continue;
            }
            let child = combined.clone();
            let waited = token.clone();
            tokio::spawn(async move {
                waited.cancelled().await;
                child.cancel(token.reason());
            });
        }
        combined
    }
}
