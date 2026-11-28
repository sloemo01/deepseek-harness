//! Batched snapshot invalidation and subscriber publication.
//!
//! Structural updates publish in microtasks and stream updates publish at most
//! once per animation frame. Native GPUI owners inject their frame scheduler;
//! without one the notifier preserves the browser fallback to microtasks.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, Weak};

pub type NotifierListener = Arc<dyn Fn() + Send + Sync + 'static>;
pub type RebuildCallback = Arc<dyn Fn() + Send + Sync + 'static>;
pub type FrameScheduler =
    Arc<dyn Fn(Box<dyn FnOnce() + Send + Sync + 'static>) + Send + Sync + 'static>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scheduled {
    None,
    Microtask,
    Frame,
}

struct NotifierInner {
    listeners: Vec<NotifierListener>,
    dirty: bool,
    notify_pending: bool,
    scheduled: Scheduled,
    schedule_generation: u64,
}

impl Default for NotifierInner {
    fn default() -> Self {
        Self {
            listeners: Vec::new(),
            dirty: false,
            notify_pending: false,
            scheduled: Scheduled::None,
            schedule_generation: 0,
        }
    }
}

/// Snapshot invalidation coordinator owned by one observable source.
pub struct Notifier {
    inner: Arc<Mutex<NotifierInner>>,
    rebuild: RebuildCallback,
    frame_scheduler: Option<FrameScheduler>,
}

impl Notifier {
    /// Construct a notifier using microtask fallback for frame publication.
    pub fn new(rebuild: RebuildCallback) -> Self {
        Self {
            inner: Arc::new(Mutex::new(NotifierInner::default())),
            rebuild,
            frame_scheduler: None,
        }
    }

    /// Construct a notifier whose frame publications use the supplied scheduler.
    pub fn with_frame_scheduler(rebuild: RebuildCallback, frame_scheduler: FrameScheduler) -> Self {
        Self {
            inner: Arc::new(Mutex::new(NotifierInner::default())),
            rebuild,
            frame_scheduler: Some(frame_scheduler),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, NotifierInner> {
        self.inner.lock().expect("session notifier lock poisoned")
    }

    /// uSES-style subscription entry. The returned closure unsubscribes once.
    pub fn subscribe(&self, listener: NotifierListener) -> impl Fn() + Send + Sync + 'static {
        {
            let mut inner = self.lock();
            if !inner
                .listeners
                .iter()
                .any(|candidate| Arc::ptr_eq(candidate, &listener))
            {
                inner.listeners.push(listener.clone());
            }
        }
        let inner = Arc::downgrade(&self.inner);
        let listener = listener.clone();
        move || {
            if let Some(inner) = inner.upgrade() {
                inner
                    .lock()
                    .expect("session notifier lock poisoned")
                    .listeners
                    .retain(|candidate| !Arc::ptr_eq(candidate, &listener));
            }
        }
    }

    /// Mark the snapshot dirty and notify in a microtask.
    pub fn mark_dirty(&self) {
        {
            let mut inner = self.lock();
            inner.dirty = true;
            inner.notify_pending = true;
            if inner.scheduled == Scheduled::Microtask {
                return;
            }
        }
        self.schedule(Scheduled::Microtask);
    }

    /// Mark the snapshot dirty and publish cumulative state at most once per frame.
    pub fn mark_frame_dirty(&self) {
        {
            let mut inner = self.lock();
            inner.dirty = true;
            inner.notify_pending = true;
            if inner.scheduled != Scheduled::None {
                return;
            }
        }
        let kind = if self.frame_scheduler.is_some() {
            Scheduled::Frame
        } else {
            Scheduled::Microtask
        };
        self.schedule(kind);
    }

    /// Synchronous flush required by controlled-input writes.
    pub fn notify_now(&self) {
        {
            let mut inner = self.lock();
            inner.dirty = true;
            inner.notify_pending = true;
            inner.schedule_generation += 1;
            inner.scheduled = Scheduled::None;
        }
        Self::flush_static(&self.inner, &self.rebuild);
    }

    /// Pre-getSnapshot check: rebuild synchronously when dirty while keeping
    /// any pending subscriber notification unconsumed.
    pub fn ensure_fresh(&self) {
        let should_rebuild = {
            let mut inner = self.lock();
            if !inner.dirty {
                false
            } else {
                inner.dirty = false;
                true
            }
        };
        if should_rebuild {
            (self.rebuild)();
        }
    }

    fn schedule(&self, kind: Scheduled) {
        let generation = {
            let mut inner = self.lock();
            inner.schedule_generation += 1;
            inner.scheduled = kind;
            inner.schedule_generation
        };
        let weak: Weak<Mutex<NotifierInner>> = Arc::downgrade(&self.inner);
        let rebuild = self.rebuild.clone();
        let publish = move || {
            let Some(inner) = weak.upgrade() else { return };
            {
                let state = inner.lock().expect("session notifier lock poisoned");
                if generation != state.schedule_generation {
                    return;
                }
            }
            inner
                .lock()
                .expect("session notifier lock poisoned")
                .scheduled = Scheduled::None;
            Self::flush_static(&inner, &rebuild);
        };

        if kind == Scheduled::Frame {
            if let Some(scheduler) = &self.frame_scheduler {
                scheduler(Box::new(publish));
                return;
            }
        }
        tokio::spawn(async move {
            publish();
        });
    }

    fn flush_static(inner: &Arc<Mutex<NotifierInner>>, rebuild: &RebuildCallback) {
        let (should_rebuild, listeners) = {
            let mut state = inner.lock().expect("session notifier lock poisoned");
            if !state.notify_pending || state.listeners.is_empty() {
                return;
            }
            state.notify_pending = false;
            let should_rebuild = state.dirty;
            if should_rebuild {
                state.dirty = false;
            }
            (should_rebuild, state.listeners.clone())
        };
        if should_rebuild {
            rebuild();
        }
        // Match client-store notification containment: one failing subscriber
        // is logged and must not starve the rest.
        for listener in listeners {
            if let Err(error) = catch_unwind(AssertUnwindSafe(|| listener())) {
                eprintln!("[session-controller] subscriber failed: {:?}", error);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Notifier;
    use std::sync::{Arc, Mutex};

    #[tokio::test]
    async fn collapses_dirty_marks_into_one_rebuild_then_notify() {
        let order = Arc::new(Mutex::new(Vec::new()));
        let rebuild_order = Arc::clone(&order);
        let notifier = Notifier::new(Arc::new(move || {
            rebuild_order.lock().unwrap().push("rebuild")
        }));
        let notify_order = Arc::clone(&order);
        let _subscription = notifier.subscribe(Arc::new(move || {
            notify_order.lock().unwrap().push("notify")
        }));
        notifier.mark_dirty();
        notifier.mark_dirty();
        assert!(order.lock().unwrap().is_empty());
        tokio::task::yield_now().await;
        tokio::task::yield_now().await;
        assert_eq!(&*order.lock().unwrap(), &["rebuild", "notify"]);
    }

    #[tokio::test]
    async fn zero_listeners_stays_lazy_until_ensure_fresh() {
        let rebuilds = Arc::new(Mutex::new(0usize));
        let count = Arc::clone(&rebuilds);
        let notifier = Notifier::new(Arc::new(move || *count.lock().unwrap() += 1));
        notifier.mark_dirty();
        tokio::task::yield_now().await;
        tokio::task::yield_now().await;
        assert_eq!(*rebuilds.lock().unwrap(), 0);
        notifier.ensure_fresh();
        assert_eq!(*rebuilds.lock().unwrap(), 1);
        notifier.ensure_fresh();
        assert_eq!(*rebuilds.lock().unwrap(), 1);
    }

    #[test]
    fn notify_now_flushes_synchronously() {
        let order = Arc::new(Mutex::new(Vec::new()));
        let rebuild_order = Arc::clone(&order);
        let notifier = Notifier::new(Arc::new(move || {
            rebuild_order.lock().unwrap().push("rebuild")
        }));
        let notify_order = Arc::clone(&order);
        let _subscription = notifier.subscribe(Arc::new(move || {
            notify_order.lock().unwrap().push("notify")
        }));
        notifier.notify_now();
        assert_eq!(&*order.lock().unwrap(), &["rebuild", "notify"]);
    }
}
