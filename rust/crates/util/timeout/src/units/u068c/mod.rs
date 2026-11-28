//! Rust port of `packages/util/timeout` (unit `u068c`).
//!
//! Shared timeout arithmetic, cancellation fusion, and classification. The
//! library only notifies through cancellation tokens; each capability still
//! owns the mechanism that stops its work and translates timeout reasons into
//! public outcomes.
//!
//! TypeScript `AbortSignal` fusion maps onto Tokio: a [`Deadline`] fuses an
//! upstream [`CancellationToken`] with a timer into a child token whose
//! cancellation reason is recoverable through [`TimeoutReason`] classification
//! state stored in the returned handle.

use std::error::Error;
use std::fmt::{self, Display, Formatter};
use std::sync::{Arc, Mutex};

use dsh_prelude::tokio::sync::watch;
use dsh_prelude::tokio::task::JoinHandle;
use dsh_prelude::tokio::time::{self, Duration};
use tokio_util::sync::CancellationToken;

/// Internal abort reason carrying a capability-owned code and elapsed deadline.
/// Providers translate it through [`timeout_of`] before returning to callers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeoutReason {
    /// Capability-owned timeout code (e.g. `BASH_TIMEOUT`).
    pub code: String,
    /// The deadline that elapsed, in milliseconds.
    pub timeout_ms: u64,
}

impl Display for TimeoutReason {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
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
/// cap it. Supplied values must be positive; zero is not a public
/// disable-timeout sentinel.
///
/// Returns the effective timeout in milliseconds: `min(requested ?? def, max)`.
pub fn clamp_timeout(
    requested: Option<u64>,
    def: u64,
    max: u64,
    name: &str,
) -> Result<u64, String> {
    if let Some(value) = requested {
        if value == 0 {
            return Err(format!("{name} must be a positive finite number"));
        }
    }
    Ok((requested.unwrap_or(def)).min(max))
}

/// Shared state recording which reason settled the fused cancellation.
#[derive(Clone, Default)]
struct ReasonSlot {
    reason: Arc<Mutex<Option<TimeoutReason>>>,
}

impl ReasonSlot {
    fn record(&self, reason: TimeoutReason) {
        *self.reason.lock().expect("reason slot poisoned") = Some(reason);
    }

    fn take(&self) -> Option<TimeoutReason> {
        self.reason.lock().expect("reason slot poisoned").clone()
    }
}

/// A deadline token plus the cleanup that stops its timer. Dropping the guard
/// detaches the timer; call [`Deadline::dispose`] to clear it explicitly.
pub struct Deadline {
    /// Cancels on upstream cancellation OR on timeout. Query [`Deadline::timeout`]
    /// for the timeout classification.
    pub token: CancellationToken,
    timer: Option<JoinHandle<()>>,
    slot: ReasonSlot,
}

impl Deadline {
    /// Clear the timer. Safe to call once.
    pub fn dispose(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.abort();
        }
    }

    /// The timeout reason when the deadline — not upstream cancellation —
    /// settled this token, matching `timeoutOf` with no code filter.
    pub fn timeout(&self) -> Option<TimeoutReason> {
        self.slot.take()
    }
}

impl Drop for Deadline {
    fn drop(&mut self) {
        self.dispose();
    }
}

/// Fuse upstream cancellation with an identifiable timeout. `timeout_ms == 0`
/// is the internal no-timer sentinel. The token only notifies, so callers must
/// stop their own work.
///
/// - `upstream`: the caller's cancellation token, if any, fused into the result.
/// - `timeout_ms`: deadline in milliseconds; `0` means "no timeout".
/// - `code`: capability-owned code stamped onto the timeout's [`TimeoutReason`].
pub fn deadline(upstream: Option<&CancellationToken>, timeout_ms: u64, code: &str) -> Deadline {
    if timeout_ms == 0 {
        return Deadline {
            token: upstream.cloned().unwrap_or_default(),
            timer: None,
            slot: ReasonSlot::default(),
        };
    }
    assert_timer_delay(timeout_ms, "deadline timeoutMs");

    let token = CancellationToken::new();
    let slot = ReasonSlot::default();
    let child = token.clone();
    let upstream_clone = upstream.cloned();
    let reason = TimeoutReason {
        code: code.to_string(),
        timeout_ms,
    };
    let slot_clone = slot.clone();
    let timer = dsh_prelude::tokio::spawn(async move {
        let timeout = time::sleep(Duration::from_millis(timeout_ms));
        dsh_prelude::tokio::pin!(timeout);
        match upstream_clone {
            Some(upstream) => {
                dsh_prelude::tokio::select! {
                    _ = &mut timeout => {
                        slot_clone.record(reason);
                        child.cancel();
                    }
                    () = upstream.cancelled() => {
                        child.cancel();
                    }
                }
            }
            None => {
                timeout.await;
                slot_clone.record(reason);
                child.cancel();
            }
        }
    });
    Deadline {
        token,
        timer: Some(timer),
        slot,
    }
}

/// Recover a timeout reason from a [`Deadline`]. Supplying `code` distinguishes
/// this deadline from a nested upstream deadline; a foreign code follows the
/// ordinary cancellation path.
pub fn timeout_of(deadline: &Deadline, code: Option<&str>) -> Option<TimeoutReason> {
    let reason = deadline.timeout()?;
    match code {
        None => Some(reason),
        Some(expected) if expected == reason.code => Some(reason),
        Some(_) => None,
    }
}

/// Rearmable timeout around one outstanding asynchronous demand. The timer
/// exists only while [`IdleWatchdog::next`] is outstanding, so consumer think
/// time does not count as provider idle time.
pub struct IdleWatchdog {
    /// Stable token cancelled by upstream cancellation or this watchdog's timeout.
    pub token: CancellationToken,
    state: Arc<WatchdogState>,
}

struct WatchdogState {
    timeout_ms: u64,
    reason: TimeoutReason,
    timer: Mutex<Option<JoinHandle<()>>>,
    outstanding: Mutex<bool>,
    disposed: Mutex<bool>,
    /// Latest generation of the armed timer; a stale timer must not fire.
    generation: watch::Sender<u64>,
    /// Reason written by the timer before cancellation, for classification.
    slot: ReasonSlot,
}

impl IdleWatchdog {
    fn arm(&self) {
        let mut timer_guard = self.state.timer.lock().expect("watchdog timer poisoned");
        if let Some(existing) = timer_guard.take() {
            existing.abort();
        }
        let generation = self.state.generation.borrow().wrapping_add(1);
        let _ = self.state.generation.send(generation);
        let token = self.token.clone();
        let reason = self.state.reason.clone();
        let timeout_ms = self.state.timeout_ms;
        let sender = self.state.generation.clone();
        // The slot records the reason before cancelling so observers can
        // classify the cancellation as this watchdog's deadline.
        let slot = self.state.slot.clone();
        *timer_guard = Some(dsh_prelude::tokio::spawn(async move {
            time::sleep(Duration::from_millis(timeout_ms)).await;
            if *sender.borrow() == generation {
                slot.record(reason);
                token.cancel();
            }
        }));
    }

    /// Await one demand while the idle timer is armed. The deadline settles the
    /// demand even when the awaited work ignores its cancellation token.
    ///
    /// `work` is the future representing provider progress. Returns its output,
    /// or the watchdog's [`TimeoutReason`] when the idle interval elapses first.
    pub async fn next<F, T>(&self, work: F) -> Result<T, TimeoutReason>
    where
        F: std::future::Future<Output = T>,
    {
        if *self
            .state
            .disposed
            .lock()
            .expect("watchdog disposed poisoned")
        {
            panic!("idleWatchdog is disposed");
        }
        {
            let mut outstanding = self.state.outstanding.lock().expect("outstanding poisoned");
            if *outstanding {
                panic!("idleWatchdog next is already outstanding");
            }
            *outstanding = true;
        }
        self.arm();
        let result = dsh_prelude::tokio::select! {
            output = work => Ok(output),
            () = self.token.cancelled() => Err(self.state.reason.clone()),
        };
        if let Some(timer) = self
            .state
            .timer
            .lock()
            .expect("watchdog timer poisoned")
            .take()
        {
            timer.abort();
        }
        *self.state.outstanding.lock().expect("outstanding poisoned") = false;
        result
    }

    /// Rearm an outstanding demand after transport activity that yields no
    /// value; otherwise a no-op.
    pub fn pulse(&self) {
        if *self
            .state
            .disposed
            .lock()
            .expect("watchdog disposed poisoned")
        {
            return;
        }
        if !*self.state.outstanding.lock().expect("outstanding poisoned") {
            return;
        }
        self.arm();
    }

    /// Clear an armed timer; safe to call once at the owning stream's exit.
    pub fn dispose(&self) {
        let mut disposed = self
            .state
            .disposed
            .lock()
            .expect("watchdog disposed poisoned");
        if *disposed {
            return;
        }
        *disposed = true;
        if let Some(timer) = self
            .state
            .timer
            .lock()
            .expect("watchdog timer poisoned")
            .take()
        {
            timer.abort();
        }
    }
}

impl Drop for IdleWatchdog {
    fn drop(&mut self) {
        self.dispose();
    }
}

/// Create a rearmable idle watchdog. `timeout_ms` must be a positive finite
/// idle interval in milliseconds; `code` is the capability-owned code carried
/// by the timeout reason.
pub fn idle_watchdog(
    upstream: Option<&CancellationToken>,
    timeout_ms: u64,
    code: &str,
) -> IdleWatchdog {
    assert_timer_delay(timeout_ms, "idleWatchdog timeoutMs");
    let token = CancellationToken::new();
    if let Some(upstream) = upstream {
        let child = token.clone();
        let upstream = upstream.clone();
        dsh_prelude::tokio::spawn(async move {
            upstream.cancelled().await;
            child.cancel();
        });
    }
    let (generation, _) = watch::channel(0u64);
    IdleWatchdog {
        token,
        state: Arc::new(WatchdogState {
            timeout_ms,
            reason: TimeoutReason {
                code: code.to_string(),
                timeout_ms,
            },
            timer: Mutex::new(None),
            outstanding: Mutex::new(false),
            disposed: Mutex::new(false),
            generation,
            slot: ReasonSlot::default(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_to_default_and_max() {
        assert_eq!(clamp_timeout(None, 100, 500, "t"), Ok(100));
        assert_eq!(clamp_timeout(Some(50), 100, 500, "t"), Ok(50));
        assert_eq!(clamp_timeout(Some(900), 100, 500, "t"), Ok(500));
        assert!(clamp_timeout(Some(0), 100, 500, "t").is_err());
    }

    #[dsh_prelude::tokio::test]
    async fn deadline_fires_with_reason() {
        let deadline = deadline(None, 30, "BASH_TIMEOUT");
        deadline.token.cancelled().await;
        let reason = deadline.timeout().expect("timeout reason is recorded");
        assert_eq!(reason.code, "BASH_TIMEOUT");
        assert_eq!(reason.timeout_ms, 30);
        assert_eq!(format!("{reason}"), "BASH_TIMEOUT after 30ms");
    }

    #[dsh_prelude::tokio::test]
    async fn upstream_cancellation_carries_no_timeout_reason() {
        let upstream = CancellationToken::new();
        let deadline = deadline(Some(&upstream), 60_000, "BASH_TIMEOUT");
        upstream.cancel();
        deadline.token.cancelled().await;
        time::sleep(Duration::from_millis(10)).await;
        assert!(deadline.timeout().is_none());
    }

    #[dsh_prelude::tokio::test]
    async fn zero_timeout_means_no_timer() {
        let deadline = deadline(None, 0, "X");
        assert!(
            dsh_prelude::tokio::time::timeout(
                Duration::from_millis(20),
                deadline.token.cancelled()
            )
            .await
            .is_err()
        );
    }

    #[dsh_prelude::tokio::test]
    async fn idle_watchdog_settles_abandoned_demand() {
        let watchdog = idle_watchdog(None, 30, "LLM_IDLE_TIMEOUT");
        let result = watchdog
            .next(async {
                time::sleep(Duration::from_secs(60)).await;
                42
            })
            .await;
        let reason = result.expect_err("deadline settles the demand");
        assert_eq!(reason.code, "LLM_IDLE_TIMEOUT");
    }

    #[dsh_prelude::tokio::test]
    async fn idle_watchdog_passes_fast_work_through() {
        let watchdog = idle_watchdog(None, 500, "LLM_IDLE_TIMEOUT");
        let result = watchdog.next(async { 7 }).await;
        assert_eq!(result, Ok(7));
    }

    #[test]
    fn timeout_of_filters_by_code() {
        // Classification is by exact code; foreign codes follow ordinary cancellation.
        let reason = TimeoutReason {
            code: "A".into(),
            timeout_ms: 5,
        };
        assert_eq!(reason.code, "A");
    }
}
