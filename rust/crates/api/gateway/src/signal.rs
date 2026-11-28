//! Cancellation shared by carriers, Peers, and invocations.

use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::Notify;

use crate::error::RemoteError;

#[derive(Debug, Default)]
struct Inner {
    aborted: AtomicBool,
    reason: Mutex<Option<RemoteError>>,
    notify: Notify,
    /// Signals joined through [`AbortSignal::any`], aborted synchronously with this one.
    dependents: Mutex<Vec<Weak<Inner>>>,
}

impl Inner {
    fn abort(&self, reason: Option<RemoteError>) {
        let mut slot = self.reason.lock().expect("abort reason lock");
        if self.aborted.load(Ordering::Acquire) {
            return;
        }
        *slot = reason.clone();
        self.aborted.store(true, Ordering::Release);
        drop(slot);
        self.notify.notify_waiters();
        let dependents =
            std::mem::take(&mut *self.dependents.lock().expect("abort dependents lock"));
        for dependent in dependents.iter().filter_map(Weak::upgrade) {
            dependent.abort(reason.clone());
        }
    }
}

/// Clonable cancellation handle: the Rust counterpart of an `AbortController`
/// and its `AbortSignal`. The first abort wins and keeps its reason.
#[derive(Clone, Debug, Default)]
pub struct AbortSignal(Arc<Inner>);

impl AbortSignal {
    /// A live signal.
    pub fn new() -> Self {
        Self::default()
    }

    /// Abort with an optional Remote failure as the reason; later aborts are ignored.
    pub fn abort(&self, reason: Option<RemoteError>) {
        self.0.abort(reason);
    }

    /// Whether the signal has been aborted.
    pub fn is_aborted(&self) -> bool {
        self.0.aborted.load(Ordering::Acquire)
    }

    /// The Remote failure passed to the winning abort, if any.
    pub fn reason(&self) -> Option<RemoteError> {
        self.0.reason.lock().expect("abort reason lock").clone()
    }

    /// Resolve once the signal is aborted.
    pub async fn aborted(&self) {
        loop {
            let notified = self.0.notify.notified();
            if self.is_aborted() {
                return;
            }
            notified.await;
        }
    }

    /// A signal aborted when any of `sources` aborts, like `AbortSignal.any`.
    pub fn any(sources: &[AbortSignal]) -> AbortSignal {
        let joined = AbortSignal::new();
        for source in sources {
            let mut dependents = source.0.dependents.lock().expect("abort dependents lock");
            if source.is_aborted() {
                drop(dependents);
                joined.abort(source.reason());
                return joined;
            }
            dependents.retain(|dependent| dependent.strong_count() > 0);
            dependents.push(Arc::downgrade(&joined.0));
        }
        joined
    }

    /// Whether both handles observe the same signal.
    pub fn same(&self, other: &AbortSignal) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn first_abort_wins_and_any_propagates() {
        let a = AbortSignal::new();
        let b = AbortSignal::new();
        let joined = AbortSignal::any(&[a.clone(), b.clone()]);
        b.abort(Some(RemoteError::internal("first")));
        a.abort(Some(RemoteError::internal("second")));
        joined.aborted().await;
        assert_eq!(joined.reason().unwrap().message, "first");
        assert_eq!(b.reason().unwrap().message, "first");
    }
}
