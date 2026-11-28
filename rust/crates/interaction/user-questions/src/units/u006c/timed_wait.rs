//! Foreground question lifetime and Client claims.
//!
//! Durable question state stays in the projection; this type owns only the
//! live foreground wait. It is a direct native port of `timed-wait.ts`: an
//! unclaimed wait expires at the Host deadline, a Client claim suspends that
//! Host timer, and releasing the last claim resumes the original remaining
//! duration rather than restarting the window.

use crate::units::u006c::error::ErrorFacts;
use crate::units::u006c::signal::{AbortController, AbortSignal};
use futures::stream::Stream;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::task::JoinHandle;

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(i64::MAX as u128) as i64)
        .unwrap_or(0)
}

/// One Host-computed remaining-duration frame yielded to a claiming answer UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitFrame {
    /// Milliseconds remaining at the moment the claim attached.
    pub remaining_ms: i64,
}

struct WaitState {
    generation: u64,
    claims: usize,
    timer: Option<JoinHandle<()>>,
}

struct WaitInner {
    deadline_ms: i64,
    timeout: ErrorFacts,
    controller: AbortController,
    state: Mutex<WaitState>,
}

impl WaitInner {
    fn invalidate_timer_locked(state: &mut WaitState) {
        state.generation = state.generation.wrapping_add(1);
        if let Some(timer) = state.timer.take() {
            timer.abort();
        }
    }
}

/// One live foreground wait, counted by the Host only while no answer UI holds it.
#[derive(Clone)]
pub struct TimedQuestionWait {
    inner: Arc<WaitInner>,
}

impl TimedQuestionWait {
    /// Construct a wait with a Host-clock deadline in Unix epoch milliseconds.
    ///
    /// The native implementation uses the Tokio runtime for timer tasks. It is
    /// constructed by async service methods in the same runtime; outside a
    /// runtime the state machine still works, but no wall-clock timer can be
    /// scheduled until execution enters one.
    pub fn new(deadline_ms: i64, parent: Option<AbortSignal>, timeout: ErrorFacts) -> Self {
        let controller = AbortController::new();
        let inner = Arc::new(WaitInner {
            deadline_ms,
            timeout,
            controller: controller.clone(),
            state: Mutex::new(WaitState {
                generation: 0,
                claims: 0,
                timer: None,
            }),
        });
        let wait = Self { inner };

        if let Some(parent) = parent {
            if parent.aborted() {
                wait.close(parent.reason());
            } else if let Ok(handle) = tokio::runtime::Handle::try_current() {
                let signal = wait.signal();
                let this = wait.clone();
                handle.spawn(async move {
                    tokio::select! {
                        _ = parent.wait() => {
                            let reason = parent.reason();
                            this.close(reason);
                        }
                        _ = signal.wait() => {}
                    }
                });
            }
        }
        wait.schedule();
        wait
    }

    /// Host-clock deadline in Unix epoch milliseconds.
    pub fn deadline_ms(&self) -> i64 {
        self.inner.deadline_ms
    }

    /// Cancellation shared with the foreground waterfall, not with the calling Turn.
    pub fn signal(&self) -> AbortSignal {
        self.inner.controller.signal()
    }

    /// Settles when the wait is cancelled, expires, or is disposed.
    pub async fn done(&self) {
        self.signal().wait().await
    }

    /// Milliseconds remaining on the Host clock, clamped at zero.
    pub fn remaining_ms(&self) -> i64 {
        self.inner.deadline_ms.saturating_sub(now_ms()).max(0)
    }

    fn claim_count(&self) -> usize {
        self.inner
            .state
            .lock()
            .map(|state| state.claims)
            .unwrap_or(0)
    }

    fn schedule(&self) {
        let Ok(mut state) = self.inner.state.lock() else {
            return;
        };
        WaitInner::invalidate_timer_locked(&mut state);
        if self.signal().aborted() || state.claims > 0 {
            return;
        }
        let generation = state.generation;
        let delay = self.remaining_ms().max(0) as u64;
        let weak = Arc::downgrade(&self.inner);
        let timeout = self.inner.timeout.clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            state.timer = Some(handle.spawn(async move {
                tokio::time::sleep(Duration::from_millis(delay)).await;
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                let should_close = {
                    let Ok(state) = inner.state.lock() else {
                        return;
                    };
                    state.generation == generation
                        && state.claims == 0
                        && !inner.controller.signal().aborted()
                };
                if should_close {
                    TimedQuestionWait { inner }.close(Some(timeout));
                }
            }));
        }
    }

    fn claim(&self) -> Option<ClaimGuard> {
        let Ok(mut state) = self.inner.state.lock() else {
            return None;
        };
        if self.signal().aborted() {
            return None;
        }
        WaitInner::invalidate_timer_locked(&mut state);
        state.claims += 1;
        Some(ClaimGuard {
            inner: Arc::clone(&self.inner),
        })
    }

    /// Hold the wait for one answer UI until its stream closes or the question settles.
    ///
    /// The returned stream yields exactly one remaining-duration frame. Completion
    /// or consumer drop releases the claim. A claimed wait does not expire at the
    /// Host deadline; once the final claim leaves, the original remaining duration resumes.
    pub fn attach(&self, signal: AbortSignal) -> impl Stream<Item = WaitFrame> + Send + 'static {
        let wait = self.clone();
        async_stream::stream! {
            if signal.aborted() || wait.signal().aborted() {
                return;
            }
            if wait.claim_count() == 0 && now_ms() >= wait.inner.deadline_ms {
                let timeout = wait.inner.timeout.clone();
                wait.close(Some(timeout));
                return;
            }
            let Some(claim) = wait.claim() else {
                return;
            };
            yield WaitFrame {
                remaining_ms: wait.remaining_ms(),
            };
            let wait_signal = wait.signal();
            tokio::select! {
                _ = signal.wait() => {}
                _ = wait_signal.wait() => {}
            }
            drop(claim);
        }
    }

    /// Release timers, parent cancellation observation, and all Client claims.
    /// The first close wins; the reason is delivered to the foreground waterfall.
    pub fn close(&self, reason: Option<ErrorFacts>) {
        if self.signal().aborted() {
            return;
        }
        if let Ok(mut state) = self.inner.state.lock() {
            WaitInner::invalidate_timer_locked(&mut state);
        }
        // Dropping the parent watcher is implicit: it selects on this signal and exits.
        if let Some(reason) = reason {
            self.inner.controller.abort(reason);
        } else {
            self.inner.controller.abort_without_reason();
        }
    }
}

struct ClaimGuard {
    inner: Arc<WaitInner>,
}

impl Drop for ClaimGuard {
    fn drop(&mut self) {
        let should_schedule = {
            let Ok(mut state) = self.inner.state.lock() else {
                return;
            };
            if state.claims > 0 {
                state.claims -= 1;
            }
            state.claims == 0 && !self.inner.controller.signal().aborted()
        };
        if should_schedule {
            TimedQuestionWait {
                inner: Arc::clone(&self.inner),
            }
            .schedule();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::StreamExt;

    #[tokio::test]
    async fn unclaimed_wait_expires_with_timeout_reason() {
        let timeout = ErrorFacts::coded("UserQuestionError", "timed out", "ASK_TIMED_OUT");
        let wait = TimedQuestionWait::new(now_ms() + 20, None, timeout);
        wait.done().await;
        assert_eq!(
            wait.signal().reason().and_then(|facts| facts.code),
            Some("ASK_TIMED_OUT".to_owned())
        );
    }

    #[tokio::test]
    async fn claims_suspend_and_release_the_host_timer() {
        let timeout = ErrorFacts::coded("UserQuestionError", "timed out", "ASK_TIMED_OUT");
        let wait = TimedQuestionWait::new(now_ms() + 35, None, timeout);
        let controller = AbortController::new();
        let mut stream = Box::pin(wait.attach(controller.signal()));
        let frame = stream.next().await.unwrap();
        assert!(frame.remaining_ms <= 35);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!wait.signal().aborted());
        controller.abort_without_reason();
        drop(stream);
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert!(wait.signal().aborted());
    }
}
