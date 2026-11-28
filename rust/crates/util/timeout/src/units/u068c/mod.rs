//! Shared timeout arithmetic, signal fusion, and classification. Signals only
//! notify; each capability still owns the mechanism that stops its work.

use std::error::Error;
use std::fmt;
use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use dsh_prelude::tokio::sync::Notify;
use dsh_prelude::tokio::task::JoinHandle;

/// Internal abort reason carrying a capability-owned code and elapsed deadline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeoutReason {
    /// Capability-owned timeout code, for example `BASH_TIMEOUT`.
    pub code: String,
    /// The deadline that elapsed, in milliseconds.
    pub timeout_ms: u64,
}

impl TimeoutReason {
    pub fn new(code: impl Into<String>, timeout_ms: u64) -> Self {
        Self {
            code: code.into(),
            timeout_ms,
        }
    }
}

impl fmt::Display for TimeoutReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} after {}ms", self.code, self.timeout_ms)
    }
}

impl Error for TimeoutReason {}

/// Largest delay Node schedules without clamping it to one millisecond.
pub const MAX_TIMER_DELAY_MS: u64 = 2_147_483_647;

fn assert_timer_delay(timeout_ms: u64, name: &str) {
    assert!(
        timeout_ms > 0 && timeout_ms <= MAX_TIMER_DELAY_MS,
        "{name} must be a positive finite number no greater than {MAX_TIMER_DELAY_MS}"
    );
}

/// Validate a caller's optional timeout hint, use the backend default, then
/// cap it. Supplied values must be positive; zero is not a disable sentinel.
pub fn clamp_timeout(requested: Option<u64>, default: u64, max: u64, name: &str) -> u64 {
    if let Some(value) = requested {
        assert!(value > 0, "{name} must be a positive finite number");
    }
    (requested.unwrap_or(default)).min(max)
}

#[derive(Debug)]
struct SignalState {
    cancelled: AtomicBool,
    reason: Mutex<Option<TimeoutReason>>,
    notify: Notify,
}

/// Cloneable cancellation signal used by deadline adapters. It carries a
/// timeout reason only when this signal's own timeout won; upstream fusion does
/// not overwrite an earlier reason.
#[derive(Debug, Clone)]
pub struct DeadlineSignal {
    state: Arc<SignalState>,
}

impl Default for DeadlineSignal {
    fn default() -> Self {
        Self::new()
    }
}

impl DeadlineSignal {
    pub fn new() -> Self {
        Self {
            state: Arc::new(SignalState {
                cancelled: AtomicBool::new(false),
                reason: Mutex::new(None),
                notify: Notify::new(),
            }),
        }
    }

    /// Cancel without a timeout reason (upstream/ordinary cancellation).
    pub fn cancel(&self) {
        if !self.state.cancelled.swap(true, Ordering::SeqCst) {
            self.state.notify.notify_waiters();
        }
    }

    /// Cancel with an identifiable timeout reason. The first reason wins.
    pub fn cancel_timeout(&self, reason: TimeoutReason) {
        if let Ok(mut slot) = self.state.reason.lock() {
            if slot.is_none() {
                *slot = Some(reason);
            }
        }
        self.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.state.cancelled.load(Ordering::SeqCst)
    }

    /// Wait until cancellation. Returns immediately for an already cancelled signal.
    pub async fn cancelled(&self) {
        if self.is_cancelled() {
            return;
        }
        self.state.notify.notified().await;
    }

    /// Recover the timeout reason attached to this signal.
    pub fn timeout_reason(&self) -> Option<TimeoutReason> {
        self.state
            .reason
            .lock()
            .ok()
            .and_then(|reason| reason.clone())
    }

    /// Recover a timeout reason with an exact capability code.
    pub fn timeout_of(&self, code: Option<&str>) -> Option<TimeoutReason> {
        self.timeout_reason()
            .filter(|reason| code.is_none_or(|code| reason.code == code))
    }
}

/// A deadline signal plus timer cleanup. Dropping disarms the timer.
pub struct Deadline {
    signal: DeadlineSignal,
    timer: Option<JoinHandle<()>>,
    upstream_bridge: Option<JoinHandle<()>>,
}

impl Deadline {
    /// Aborts on upstream cancellation or timeout.
    pub fn signal(&self) -> DeadlineSignal {
        self.signal.clone()
    }

    /// Clear the timer. Safe to call more than once.
    pub fn dispose(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.abort();
        }
        if let Some(bridge) = self.upstream_bridge.take() {
            bridge.abort();
        }
    }
}

impl Drop for Deadline {
    fn drop(&mut self) {
        self.dispose();
    }
}

/// Fuse upstream cancellation with an identifiable timeout. `timeout_ms == 0`
/// is the internal no-timer sentinel. The signal only notifies; callers must
/// stop their own work.
pub fn deadline(
    upstream: Option<DeadlineSignal>,
    timeout_ms: u64,
    code: impl Into<String>,
) -> Deadline {
    let signal = DeadlineSignal::new();
    let mut timer = None;
    let mut upstream_bridge = None;
    if timeout_ms > 0 {
        assert_timer_delay(timeout_ms, "deadline timeoutMs");
        let timeout_signal = signal.clone();
        let reason = TimeoutReason::new(code, timeout_ms);
        timer = Some(dsh_prelude::tokio::spawn(async move {
            dsh_prelude::tokio::time::sleep(Duration::from_millis(timeout_ms)).await;
            timeout_signal.cancel_timeout(reason);
        }));
    }
    if let Some(upstream) = upstream {
        let fused = signal.clone();
        upstream_bridge = Some(dsh_prelude::tokio::spawn(async move {
            upstream.cancelled().await;
            fused.cancel();
        }));
    }
    Deadline {
        signal,
        timer,
        upstream_bridge,
    }
}

struct WatchdogState {
    generation: AtomicU64,
    outstanding: AtomicBool,
    disposed: AtomicBool,
    current_timer: Mutex<Option<JoinHandle<()>>>,
}

/// Rearmable timeout around one outstanding asynchronous demand.
pub struct IdleWatchdog {
    signal: DeadlineSignal,
    timeout_signal: DeadlineSignal,
    timeout_ms: u64,
    code: String,
    state: Arc<WatchdogState>,
}

impl IdleWatchdog {
    /// Stable signal aborted by upstream cancellation or this watchdog's timeout.
    pub fn signal(&self) -> DeadlineSignal {
        self.signal.clone()
    }

    fn arm(&self) {
        let generation = self.state.generation.fetch_add(1, Ordering::SeqCst) + 1;
        if let Ok(mut slot) = self.state.current_timer.lock() {
            if let Some(timer) = slot.take() {
                timer.abort();
            }
            let timeout_signal = self.timeout_signal.clone();
            let state = Arc::clone(&self.state);
            let reason = TimeoutReason::new(self.code.clone(), self.timeout_ms);
            let timeout_ms = self.timeout_ms;
            *slot = Some(dsh_prelude::tokio::spawn(async move {
                dsh_prelude::tokio::time::sleep(Duration::from_millis(timeout_ms)).await;
                if state.generation.load(Ordering::SeqCst) == generation
                    && state.outstanding.load(Ordering::SeqCst)
                    && !state.disposed.load(Ordering::SeqCst)
                {
                    timeout_signal.cancel_timeout(reason);
                }
            }));
        }
    }

    /// Await one demand while the idle timer is armed. A timeout settles the
    /// demand even when the awaited work ignores its cancellation signal.
    pub async fn next<F, T>(&self, work: F) -> Result<T, IdleWatchdogError>
    where
        F: Future<Output = T>,
    {
        if self.state.disposed.load(Ordering::SeqCst) {
            return Err(IdleWatchdogError::Disposed);
        }
        if self.state.outstanding.swap(true, Ordering::SeqCst) {
            return Err(IdleWatchdogError::AlreadyOutstanding);
        }
        self.arm();
        let result = dsh_prelude::tokio::select! {
            value = work => Ok(value),
            _ = self.timeout_signal.cancelled() => {
                Err(IdleWatchdogError::Timeout(TimeoutReason::new(self.code.clone(), self.timeout_ms)))
            }
        };
        self.state.outstanding.store(false, Ordering::SeqCst);
        self.state.generation.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut slot) = self.state.current_timer.lock() {
            if let Some(timer) = slot.take() {
                timer.abort();
            }
        }
        result
    }

    /// Rearm an outstanding demand after transport activity that yields no
    /// iterator value; otherwise a no-op.
    pub fn pulse(&self) {
        if self.state.disposed.load(Ordering::SeqCst)
            || !self.state.outstanding.load(Ordering::SeqCst)
        {
            return;
        }
        self.arm();
    }

    /// Clear an armed timer; safe to call more than once.
    pub fn dispose(&self) {
        if self.state.disposed.swap(true, Ordering::SeqCst) {
            return;
        }
        if let Ok(mut slot) = self.state.current_timer.lock() {
            if let Some(timer) = slot.take() {
                timer.abort();
            }
        }
    }
}

impl Drop for IdleWatchdog {
    fn drop(&mut self) {
        self.dispose();
    }
}

/// Failure produced directly by an [`IdleWatchdog`] demand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdleWatchdogError {
    Disposed,
    AlreadyOutstanding,
    Timeout(TimeoutReason),
}

impl fmt::Display for IdleWatchdogError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Disposed => f.write_str("idleWatchdog is disposed"),
            Self::AlreadyOutstanding => f.write_str("idleWatchdog next is already outstanding"),
            Self::Timeout(reason) => reason.fmt(f),
        }
    }
}

impl Error for IdleWatchdogError {}

/// Create a rearmable idle watchdog. The timer exists only while `next` is
/// outstanding, so consumer think time does not count as provider idle time.
pub fn idle_watchdog(
    upstream: Option<DeadlineSignal>,
    timeout_ms: u64,
    code: impl Into<String>,
) -> IdleWatchdog {
    assert_timer_delay(timeout_ms, "idleWatchdog timeoutMs");
    let timeout_signal = DeadlineSignal::new();
    let signal = timeout_signal.clone();
    if let Some(upstream) = upstream {
        let fused = signal.clone();
        dsh_prelude::tokio::spawn(async move {
            upstream.cancelled().await;
            fused.cancel();
        });
    }
    IdleWatchdog {
        signal,
        timeout_signal,
        timeout_ms,
        code: code.into(),
        state: Arc::new(WatchdogState {
            generation: AtomicU64::new(0),
            outstanding: AtomicBool::new(false),
            disposed: AtomicBool::new(false),
            current_timer: Mutex::new(None),
        }),
    }
}

/// Recover a timeout reason from an error chain, optionally requiring an exact
/// capability code.
pub fn timeout_of_error(
    error: &(dyn Error + 'static),
    code: Option<&str>,
) -> Option<TimeoutReason> {
    let mut current = Some(error);
    while let Some(error) = current {
        if let Some(reason) = error.downcast_ref::<TimeoutReason>() {
            if code.is_none_or(|code| reason.code == code) {
                return Some(reason.clone());
            }
        }
        if let Some(watchdog) = error.downcast_ref::<IdleWatchdogError>() {
            if let IdleWatchdogError::Timeout(reason) = watchdog {
                if code.is_none_or(|code| reason.code == code) {
                    return Some(reason.clone());
                }
            }
        }
        current = error.source();
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamping_validates_and_caps() {
        assert_eq!(clamp_timeout(None, 100, 80, "timeoutMs"), 80);
        assert_eq!(clamp_timeout(Some(50), 100, 80, "timeoutMs"), 50);
    }

    #[test]
    #[should_panic(expected = "timeoutMs must be a positive finite number")]
    fn zero_requested_timeout_is_invalid() {
        clamp_timeout(Some(0), 100, 80, "timeoutMs");
    }

    #[test]
    fn deadline_times_out_with_reason() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let deadline = deadline(None, 5, "TEST_TIMEOUT");
            let signal = deadline.signal();
            signal.cancelled().await;
            assert_eq!(
                signal.timeout_of(Some("TEST_TIMEOUT")).unwrap().timeout_ms,
                5
            );
        });
    }

    #[test]
    fn upstream_cancellation_is_not_classified_as_timeout() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let upstream = DeadlineSignal::new();
            let deadline = deadline(Some(upstream.clone()), 1_000, "TEST_TIMEOUT");
            let signal = deadline.signal();
            upstream.cancel();
            dsh_prelude::tokio::time::timeout(Duration::from_millis(100), signal.cancelled())
                .await
                .unwrap();
            assert!(signal.timeout_reason().is_none());
        });
    }

    #[test]
    fn idle_watchdog_settles_deadline_without_work_completion() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let watchdog = idle_watchdog(None, 5, "IDLE");
            let result = watchdog.next(std::future::pending::<()>()).await;
            assert!(matches!(result, Err(IdleWatchdogError::Timeout(_))));
        });
    }

    #[test]
    fn pulse_rearms_outstanding_demand() {
        let runtime = dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let watchdog = idle_watchdog(None, 30, "IDLE");
            let result = watchdog
                .next(async {
                    dsh_prelude::tokio::time::sleep(Duration::from_millis(10)).await;
                    42
                })
                .await;
            assert_eq!(result.unwrap(), 42);
        });
    }
}


/// Compatibility spelling for the initially integrated timeout helper.
pub use timeout_of_error as timeout_of;
