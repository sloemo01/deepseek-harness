//! Disposable timeout, interval, throttle, and debounce helpers.
//!
//! Upstream binds timer lifetimes to Cordis effects. Rust cannot overload methods
//! like JavaScript, so this port exposes explicit callback and stream forms while
//! preserving cancellation, trailing-call, and async-iterator completion semantics.

use dsh_prelude::tokio::{
    self,
    sync::mpsc,
    task::JoinHandle,
    time::{Duration, Instant, sleep},
};
use std::{
    future::Future,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

/// Cancellation handle. Disposal is idempotent and aborts pending timer work.
pub struct TimerHandle {
    join: Mutex<Option<JoinHandle<()>>>,
}

impl TimerHandle {
    pub fn new(join: JoinHandle<()>) -> Self {
        Self {
            join: Mutex::new(Some(join)),
        }
    }
    pub fn dispose(&self) {
        if let Some(join) = self.join.lock().expect("timer poisoned").take() {
            join.abort();
        }
    }
    pub fn is_disposed(&self) -> bool {
        self.join.lock().expect("timer poisoned").is_none()
    }
}

impl Drop for TimerHandle {
    fn drop(&mut self) {
        if let Some(join) = self.join.get_mut().expect("timer poisoned").take() {
            join.abort();
        }
    }
}

/// Callable scheduled wrapper with upstream `.dispose()` behavior.
pub struct ScheduledCallback {
    invoke: Box<dyn Fn() + Send + Sync>,
    dispose: Box<dyn Fn() + Send + Sync>,
}

impl ScheduledCallback {
    pub fn call(&self) {
        (self.invoke)()
    }
    pub fn dispose(&self) {
        (self.dispose)()
    }
}

impl std::fmt::Debug for ScheduledCallback {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScheduledCallback").finish_non_exhaustive()
    }
}

/// Timer service facade.
#[derive(Debug, Clone, Copy, Default)]
pub struct TimerService;

impl TimerService {
    /// Deprecated upstream alias retained for compatibility.
    pub fn set_timeout<F, Fut>(&self, callback: F, delay: Duration) -> TimerHandle
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.timeout(delay, callback)
    }

    /// Deprecated upstream alias retained for compatibility.
    pub fn set_interval<F, Fut>(&self, callback: F, delay: Duration) -> TimerHandle
    where
        F: FnMut() -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        self.interval(delay, callback)
    }

    /// Invoke callback after `duration` unless disposed. The callback self-disposes
    /// in upstream; Rust tasks naturally complete after this single invocation.
    pub fn timeout<F, Fut>(&self, duration: Duration, callback: F) -> TimerHandle
    where
        F: FnOnce() -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        TimerHandle::new(tokio::spawn(async move {
            sleep(duration).await;
            callback().await;
        }))
    }

    /// Promise-shaped timeout: completes after the duration or is cancelled by
    /// dropping/abortion of the returned join handle.
    pub fn timeout_future(&self, duration: Duration) -> JoinHandle<()> {
        tokio::spawn(async move { sleep(duration).await })
    }

    /// Invoke callback repeatedly, waiting for each invocation before the next delay.
    pub fn interval<F, Fut>(&self, duration: Duration, mut callback: F) -> TimerHandle
    where
        F: FnMut() -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        TimerHandle::new(tokio::spawn(async move {
            loop {
                sleep(duration).await;
                callback().await;
            }
        }))
    }

    /// Async-iterator-shaped interval stream. Dropping the receiver completes the
    /// iterator; disposing the handle stops future ticks.
    pub fn interval_stream(
        &self,
        duration: Duration,
    ) -> (TimerHandle, mpsc::UnboundedReceiver<Instant>) {
        let (sender, receiver) = mpsc::unbounded_channel();
        let handle = TimerHandle::new(tokio::spawn(async move {
            loop {
                sleep(duration).await;
                if sender.send(Instant::now()).is_err() {
                    break;
                }
            }
        }));
        (handle, receiver)
    }

    /// Return a throttled function. The first call executes immediately; calls in
    /// the cooldown schedule one trailing execution unless `no_trailing` is true.
    /// Re-invoking replaces the pending trailing timer, matching upstream `_schedule`.
    pub fn throttle<F, Fut>(
        &self,
        duration: Duration,
        callback: F,
        no_trailing: bool,
    ) -> ScheduledCallback
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let callback = Arc::new(callback);
        let last_call = Arc::new(Mutex::new(None::<Instant>));
        let pending = Arc::new(Mutex::new(None::<JoinHandle<()>>));
        let disposed = Arc::new(AtomicBool::new(false));
        let invoke = {
            let callback = callback.clone();
            let last_call = last_call.clone();
            let pending = pending.clone();
            let disposed = disposed.clone();
            move || {
                if disposed.load(Ordering::SeqCst) {
                    return;
                }
                if let Some(task) = pending.lock().expect("throttle poisoned").take() {
                    task.abort();
                }
                let now = Instant::now();
                let remaining = last_call
                    .lock()
                    .expect("throttle poisoned")
                    .map(|last| duration.saturating_sub(now.duration_since(last)))
                    .unwrap_or(Duration::ZERO);
                if remaining.is_zero() {
                    *last_call.lock().expect("throttle poisoned") = Some(now);
                    let callback = callback.clone();
                    tokio::spawn(async move { callback().await });
                } else if !no_trailing {
                    let callback = callback.clone();
                    let last_call = last_call.clone();
                    let task = tokio::spawn(async move {
                        sleep(remaining).await;
                        *last_call.lock().expect("throttle poisoned") = Some(Instant::now());
                        callback().await;
                    });
                    *pending.lock().expect("throttle poisoned") = Some(task);
                }
            }
        };
        let dispose = move || {
            disposed.store(true, Ordering::SeqCst);
            if let Some(task) = pending.lock().expect("throttle poisoned").take() {
                task.abort();
            }
        };
        ScheduledCallback {
            invoke: Box::new(invoke),
            dispose: Box::new(dispose),
        }
    }

    /// Delay invocation until calls have stopped for `duration`. Only the latest
    /// generation invokes the callback.
    pub fn debounce<F, Fut>(&self, duration: Duration, callback: F) -> ScheduledCallback
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let callback = Arc::new(callback);
        let generation = Arc::new(AtomicU64::new(0));
        let disposed = Arc::new(AtomicBool::new(false));
        let invoke = {
            let callback = callback.clone();
            let generation = generation.clone();
            let disposed = disposed.clone();
            move || {
                if disposed.load(Ordering::SeqCst) {
                    return;
                }
                let generation = generation.clone();
                let current = generation.fetch_add(1, Ordering::SeqCst) + 1;
                let callback = callback.clone();
                tokio::spawn(async move {
                    sleep(duration).await;
                    if generation.load(Ordering::SeqCst) == current {
                        callback().await;
                    }
                });
            }
        };
        let dispose = move || {
            disposed.store(true, Ordering::SeqCst);
            generation.fetch_add(1, Ordering::SeqCst);
        };
        ScheduledCallback {
            invoke: Box::new(invoke),
            dispose: Box::new(dispose),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[tokio::test]
    async fn timeout_runs_once() {
        let count = Arc::new(AtomicUsize::new(0));
        let count2 = count.clone();
        let _handle = TimerService.timeout(Duration::from_millis(1), move || {
            let count = count2.clone();
            async move {
                count.fetch_add(1, Ordering::SeqCst);
            }
        });
        sleep(Duration::from_millis(20)).await;
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn debounce_runs_latest_generation_once() {
        let count = Arc::new(AtomicUsize::new(0));
        let count2 = count.clone();
        let debounced = TimerService.debounce(Duration::from_millis(10), move || {
            let count = count2.clone();
            async move {
                count.fetch_add(1, Ordering::SeqCst);
            }
        });
        debounced.call();
        debounced.call();
        sleep(Duration::from_millis(30)).await;
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn throttle_executes_leading_and_one_trailing_call() {
        let count = Arc::new(AtomicUsize::new(0));
        let count2 = count.clone();
        let throttled = TimerService.throttle(
            Duration::from_millis(20),
            move || {
                let count = count2.clone();
                async move {
                    count.fetch_add(1, Ordering::SeqCst);
                }
            },
            false,
        );
        throttled.call();
        sleep(Duration::from_millis(2)).await;
        throttled.call();
        throttled.call();
        sleep(Duration::from_millis(45)).await;
        assert_eq!(count.load(Ordering::SeqCst), 2);
    }
}
