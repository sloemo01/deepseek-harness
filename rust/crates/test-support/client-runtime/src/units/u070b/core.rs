//! Small runtime primitives shared by the client test doubles.
//!
//! These mirror the observable-store, abort-signal, and disposal semantics of
//! the TypeScript client support packages without depending on a browser or a
//! JavaScript event loop.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};

use tokio::sync::Notify;

/// Listener registered on a snapshot or event source.
pub type Listener = Arc<dyn Fn() + Send + Sync + 'static>;

/// Owning subscription returned by [`SnapshotStore::subscribe`].
///
/// Dropping the subscription unsubscribes, matching the disposer returned by
/// the TypeScript observable contract.
pub struct Subscription {
    dispose: Option<Box<dyn FnOnce() + Send + 'static>>,
}

impl Subscription {
    pub fn new(dispose: impl FnOnce() + Send + 'static) -> Self {
        Self {
            dispose: Some(Box::new(dispose)),
        }
    }

    /// Remove the subscription early. Repeated calls are no-ops.
    pub fn dispose(&mut self) {
        if let Some(dispose) = self.dispose.take() {
            dispose();
        }
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        self.dispose();
    }
}

struct StoreInner<T> {
    value: T,
    listeners: HashMap<usize, Listener>,
    next_listener: usize,
}

/// Cloneable, thread-safe observable snapshot cell.
///
/// Publication is synchronous and listener order is registration order, the
/// externally relevant behavior of `createSnapshotStore` used by the oracle.
pub struct SnapshotStore<T> {
    inner: Arc<Mutex<StoreInner<T>>>,
}

impl<T> Clone for SnapshotStore<T> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<T> SnapshotStore<T>
where
    T: Clone + Send + Sync + 'static,
{
    /// Create a store holding `initial`.
    pub fn new(initial: T) -> Self {
        Self {
            inner: Arc::new(Mutex::new(StoreInner {
                value: initial,
                listeners: HashMap::new(),
                next_listener: 0,
            })),
        }
    }

    /// Read the current immutable snapshot.
    pub fn get_snapshot(&self) -> T {
        self.inner
            .lock()
            .expect("snapshot store lock poisoned")
            .value
            .clone()
    }

    /// Alias used by integration code following Rust naming.
    pub fn snapshot(&self) -> T {
        self.get_snapshot()
    }

    /// Subscribe to future publications.
    pub fn subscribe(&self, listener: Listener) -> Subscription {
        let id = {
            let mut inner = self.inner.lock().expect("snapshot store lock poisoned");
            let id = inner.next_listener;
            inner.next_listener += 1;
            inner.listeners.insert(id, listener);
            id
        };
        let inner = Arc::downgrade(&self.inner);
        Subscription::new(move || {
            if let Some(inner) = inner.upgrade()
                && let Ok(mut inner) = inner.lock()
            {
                inner.listeners.remove(&id);
            }
        })
    }

    /// Replace the snapshot and synchronously notify subscribers.
    pub fn set(&self, value: T) {
        let listeners = {
            let mut inner = self.inner.lock().expect("snapshot store lock poisoned");
            inner.value = value;
            inner.listeners.values().cloned().collect::<Vec<_>>()
        };
        for listener in listeners {
            listener();
        }
    }

    /// Mutate a cloned draft and publish it only when it changed.
    pub fn update(&self, mutate: impl FnOnce(&mut T))
    where
        T: PartialEq,
    {
        let mut draft = self.get_snapshot();
        mutate(&mut draft);
        if draft != self.get_snapshot() {
            self.set(draft);
        }
    }

    /// Mutate a cloned draft and publish it unconditionally.
    ///
    /// The TypeScript stores publish after the mutator even when the mutator
    /// only replaced nested object identity. This method is for test doubles
    /// whose values do not implement useful equality.
    pub fn update_always(&self, mutate: impl FnOnce(&mut T)) {
        let mut draft = self.get_snapshot();
        mutate(&mut draft);
        self.set(draft);
    }

    /// Number of currently subscribed listeners.
    pub fn listener_count(&self) -> usize {
        self.inner
            .lock()
            .expect("snapshot store lock poisoned")
            .listeners
            .len()
    }
}

impl<T> SnapshotStore<T>
where
    T: Clone + PartialEq + Send + Sync + 'static,
{
    /// TypeScript-compatible constructor name.
    pub fn create(initial: T) -> Self {
        Self::new(initial)
    }
}

/// Abort-controller half of a JavaScript-style cancellation pair.
#[derive(Clone, Default)]
pub struct AbortController {
    signal: AbortSignal,
}

impl AbortController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn signal(&self) -> AbortSignal {
        self.signal.clone()
    }

    /// Cancel the signal. The first reason wins.
    pub fn abort(&self, reason: impl Into<String>) {
        self.signal.abort(reason);
    }
}

/// Cloneable cancellation signal with a synchronous bit and an awaitable edge.
#[derive(Clone, Default)]
pub struct AbortSignal {
    inner: Arc<AbortInner>,
}

#[derive(Default)]
struct AbortInner {
    aborted: AtomicBool,
    reason: Mutex<Option<String>>,
    notify: Notify,
}

impl AbortSignal {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancelled(reason: impl Into<String>) -> Self {
        let signal = Self::new();
        signal.abort(reason);
        signal
    }

    pub fn abort(&self, reason: impl Into<String>) {
        if self.inner.aborted.load(Ordering::SeqCst) {
            return;
        }
        if let Ok(mut slot) = self.inner.reason.lock()
            && slot.is_none()
        {
            *slot = Some(reason.into());
        }
        self.inner.aborted.store(true, Ordering::SeqCst);
        self.inner.notify.notify_waiters();
    }

    pub fn aborted(&self) -> bool {
        self.inner.aborted.load(Ordering::SeqCst)
    }

    pub fn reason(&self) -> Option<String> {
        self.inner
            .reason
            .lock()
            .ok()
            .and_then(|reason| reason.clone())
    }

    pub fn throw_if_aborted(&self) -> Result<(), String> {
        if self.aborted() {
            Err(self
                .reason()
                .unwrap_or_else(|| "operation was aborted".to_string()))
        } else {
            Ok(())
        }
    }

    /// Wait until cancellation. The notification future is created before
    /// re-reading the bit so a concurrent abort cannot be missed.
    pub async fn wait(&self) {
        loop {
            let notified = self.inner.notify.notified();
            if self.aborted() {
                return;
            }
            notified.await;
            if self.aborted() {
                return;
            }
        }
    }
}

impl std::fmt::Debug for AbortSignal {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output
            .debug_struct("AbortSignal")
            .field("aborted", &self.aborted())
            .finish_non_exhaustive()
    }
}

/// A fixed boolean observable used by static access Hooks.
#[derive(Clone)]
pub struct StaticObservable<T> {
    value: T,
}

impl<T> StaticObservable<T>
where
    T: Clone + Send + Sync + 'static,
{
    pub fn new(value: T) -> Self {
        Self { value }
    }

    pub fn get_snapshot(&self) -> T {
        self.value.clone()
    }

    pub fn subscribe(&self, _listener: Listener) -> Subscription {
        Subscription::new(|| {})
    }
}

/// Owned callback disposer; dropping it also runs the callback.
pub struct DisposeFn {
    dispose: Option<Box<dyn FnOnce() + Send + 'static>>,
}

impl DisposeFn {
    pub fn new(dispose: impl FnOnce() + Send + 'static) -> Self {
        Self {
            dispose: Some(Box::new(dispose)),
        }
    }

    pub fn noop() -> Self {
        Self::new(|| {})
    }

    pub fn dispose(mut self) {
        if let Some(dispose) = self.dispose.take() {
            dispose();
        }
    }
}

impl Drop for DisposeFn {
    fn drop(&mut self) {
        if let Some(dispose) = self.dispose.take() {
            dispose();
        }
    }
}

/// Create a downgradeable weak cell in one place; async generation code uses
/// this to avoid reference cycles while preserving deterministic cleanup.
pub fn weak<T>(value: &Arc<T>) -> Weak<T> {
    Arc::downgrade(value)
}
