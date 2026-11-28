//! Cloneable cancellation with a payload reason, analogous to the browser
//! `AbortSignal` used throughout the TypeScript oracle.
//!
//! `AbortSignal.any([a, b])` composition is reproduced by flattening sources:
//! a combined token shares no state of its own beyond the source list, and
//! `check` reports the first aborted source's reason — matching the oracle's
//! ordering, where the lifecycle abort and the caller abort race but each
//! carries its own reason.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use dsh_prelude::tokio::sync::Notify;

use super::error::HarnessError;

struct Source {
    aborted: AtomicBool,
    reason: Mutex<Option<HarnessError>>,
    notify: Notify,
}

/// Cloneable cancellation token analogous to `AbortSignal`.
///
/// Unlike the DOM original, the abort reason is typed as [`HarnessError`] so
/// `throwIfAborted` can reproduce exact oracle error identity (name, message,
/// code), including the `working-directory service disposed` disposal reason.
#[derive(Clone)]
pub struct CancellationToken {
    own: Arc<Source>,
    /// All abort sources consulted by `check`/`is_aborted`, own state first.
    sources: Vec<Arc<Source>>,
}

impl Default for CancellationToken {
    fn default() -> Self {
        Self::new()
    }
}

impl CancellationToken {
    /// A fresh, unaborted root token.
    pub fn new() -> Self {
        let own = Arc::new(Source {
            aborted: AtomicBool::new(false),
            reason: Mutex::new(None),
            notify: Notify::new(),
        });
        Self {
            sources: vec![own.clone()],
            own,
        }
    }

    /// `AbortSignal.any([...])`: aborted when any input is aborted, with the
    /// first aborted input's reason. Inputs that are themselves combined
    /// flatten their sources, preserving reason priority order.
    pub fn any(tokens: &[CancellationToken]) -> Self {
        let own = Arc::new(Source {
            aborted: AtomicBool::new(false),
            reason: Mutex::new(None),
            notify: Notify::new(),
        });
        let mut sources = Vec::new();
        for token in tokens {
            sources.extend(token.sources.iter().cloned());
        }
        Self { own, sources }
    }

    /// Abort with the given reason, exactly as `controller.abort(reason)`.
    /// Later aborts are ignored, matching `AbortSignal` first-abort wins.
    pub fn abort(&self, reason: HarnessError) {
        if self.own.aborted.swap(true, Ordering::SeqCst) {
            return;
        }
        *self.own.reason.lock().expect("abort reason poisoned") = Some(reason);
        self.own.notify.notify_waiters();
    }

    /// Whether any source has aborted.
    pub fn is_aborted(&self) -> bool {
        self.sources
            .iter()
            .any(|s| s.aborted.load(Ordering::SeqCst))
    }

    /// The first aborted source's reason, in source priority order.
    pub fn abort_reason(&self) -> Option<HarnessError> {
        for source in &self.sources {
            if source.aborted.load(Ordering::SeqCst) {
                return source.reason.lock().expect("abort reason poisoned").clone();
            }
        }
        None
    }

    /// `signal.throwIfAborted()`: the rejection carries the exact abort reason,
    /// so a caller-aborted operation rejects with the caller's own error.
    pub fn check(&self) -> Result<(), HarnessError> {
        match self.abort_reason() {
            Some(reason) => Err(reason),
            None => Ok(()),
        }
    }

    /// Resolves once any source aborts. Wakes every waiter, including waiters
    /// that registered before the abort raced in.
    pub async fn wait_aborted(&self) {
        loop {
            if self.is_aborted() {
                return;
            }
            let notifications: Vec<_> = self
                .sources
                .iter()
                .map(|source| Box::pin(source.notify.notified()))
                .collect();
            // Re-check after registering interest: an abort that lands between
            // the first check and future creation already flipped the flag.
            if self.is_aborted() {
                return;
            }
            dsh_prelude::futures::future::select_all(notifications).await;
        }
    }
}
