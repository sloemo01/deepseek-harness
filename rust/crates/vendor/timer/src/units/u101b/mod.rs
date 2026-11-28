//! Disposable timeout, interval, throttle, and debounce helpers.
//!
//! The TypeScript service binds every timer to the owning Cordis context. Rust
//! exposes the same primitive as explicit `TimerHandle` values plus optional
//! registration closures so host integration can attach handles to effects.

use dsh_prelude::tokio::{
    self,
    sync::mpsc,
    task::JoinHandle,
    time::{Duration, Instant, sleep},
};
use std::{
    future::Future,
    sync::{Arc, Mutex},
};

/// Cancellation handle. Dropping it does not implicitly stop the timer because
/// upstream timers are effect-owned; call `dispose` or register it as an effect.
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

/// Timer service facade.
#[derive(Debug, Clone, Copy, Default)]
pub struct TimerService;

impl TimerService {
    /// Invoke callback after `duration` unless disposed.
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

    /// Async-iterator-like interval stream. Each item is one elapsed interval;
    /// disposing the handle closes the receiver when the task observes abortion.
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

    /// Run at most once per duration while calls continue. The first call runs
    /// immediately, matching upstream throttle semantics.
    pub fn throttle<F, Fut>(&self, duration: Duration, callback: F) -> impl Fn() + Send + Sync
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let callback = Arc::new(callback);
        let running = Arc::new(Mutex::new(false));
        move || {
            let mut guard = running.lock().expect("throttle poisoned");
            if *guard {
                return;
            }
            *guard = true;
            drop(guard);
            let running = running.clone();
            let callback = callback.clone();
            tokio::spawn(async move {
                callback().await;
                sleep(duration).await;
                *running.lock().expect("throttle poisoned") = false;
            });
        }
    }

    /// Delay invocation until calls have stopped for `duration`.
    pub fn debounce<F, Fut>(&self, duration: Duration, callback: F) -> impl Fn() + Send + Sync
    where
        F: Fn() -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let callback = Arc::new(callback);
        let generation = Arc::new(std::sync::atomic::AtomicU64::new(0));
        move || {
            let generation = generation.clone();
            let current = generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            let callback = callback.clone();
            tokio::spawn(async move {
                sleep(duration).await;
                if generation.load(std::sync::atomic::Ordering::SeqCst) == current {
                    callback().await;
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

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
        debounced();
        debounced();
        sleep(Duration::from_millis(30)).await;
        assert_eq!(count.load(Ordering::SeqCst), 1);
    }
}
