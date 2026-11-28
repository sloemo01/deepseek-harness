//! Window holds and conservative idle reclamation for one terminal owner.

use super::signal::{CancelToken, Cancelled};
use super::types::{RemoteError, SubprocessTerminalActivity, SubprocessTerminalActivityState};
use dsh_prelude::tokio::sync::{Mutex as AsyncMutex, Notify};
use dsh_prelude::tokio::time::{Duration, Instant, sleep};
use std::collections::BTreeSet;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Validated Host timing policy for unattended terminal cleanup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalRetentionPolicy {
    pub unattended_timeout_ms: u64,
    pub activity_poll_interval_ms: u64,
    pub cleanup_retry_ms: u64,
}

pub type RetentionFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;
pub type InspectCallback =
    Arc<dyn Fn() -> RetentionFuture<Result<SubprocessTerminalActivity, String>> + Send + Sync>;
pub type TerminateCallback = Arc<dyn Fn() -> RetentionFuture<Result<(), String>> + Send + Sync>;
pub type FailureCallback = Arc<dyn Fn(String) + Send + Sync>;

#[derive(Debug, Default)]
struct RetentionState {
    holders: BTreeSet<u64>,
    epoch: u64,
    timer: u64,
    idle: Option<IdleObservation>,
    closing: bool,
    disposed: bool,
    observing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct IdleObservation {
    since: Instant,
    revision: u64,
    observed_at: Instant,
}

/// Exactly one owner orders holds, observation, and retryable process cleanup.
pub struct TerminalRetention {
    policy: TerminalRetentionPolicy,
    inspect: InspectCallback,
    terminate: TerminateCallback,
    failed: FailureCallback,
    state: Arc<Mutex<RetentionState>>,
    lifetime: CancelToken,
    cleanup: AsyncMutex<Option<Result<(), String>>>,
    state_changed: Arc<Notify>,
    next_holder: AtomicU64,
}

impl TerminalRetention {
    /// Create and start the retention owner. The constructor-time `schedule(0)` oracle behavior starts with an
    /// immediate observation when automatic reclamation is enabled.
    pub fn start(
        policy: TerminalRetentionPolicy,
        inspect: InspectCallback,
        terminate: TerminateCallback,
        failed: FailureCallback,
    ) -> Arc<Self> {
        let owner = Arc::new(Self {
            policy,
            inspect,
            terminate,
            failed,
            state: Arc::new(Mutex::new(RetentionState::default())),
            lifetime: CancelToken::new(),
            cleanup: AsyncMutex::new(None),
            state_changed: Arc::new(Notify::new()),
            next_holder: AtomicU64::new(1),
        });
        owner.schedule(Duration::ZERO);
        owner
    }

    /// Hold one terminal for one physical Remote stream, independently of screen subscriptions.
    pub fn retain(
        self: &Arc<Self>,
        cancellation: CancelToken,
    ) -> Result<TerminalRetentionHold, RetainError> {
        cancellation
            .throw_if_aborted()
            .map_err(RetainError::Cancelled)?;
        {
            let state = self
                .state
                .lock()
                .expect("terminal retention state poisoned");
            if state.closing || state.disposed {
                return Err(RetainError::Unavailable(RemoteError::terminal_unavailable(
                    "Terminal is closing or unavailable",
                )));
            }
        }
        let id = self.next_holder.fetch_add(1, Ordering::Relaxed);
        {
            let mut state = self
                .state
                .lock()
                .expect("terminal retention state poisoned");
            state.holders.insert(id);
            state.epoch += 1;
            state.idle = None;
            state.timer += 1;
        }
        let owner = Arc::clone(self);
        let lifetime = self.lifetime.clone();
        dsh_prelude::tokio::spawn(async move {
            dsh_prelude::tokio::select! {
                _ = cancellation.cancelled() => {}
                _ = lifetime.cancelled() => {}
            }
            owner.release_holder(id);
        });
        Ok(TerminalRetentionHold {
            id,
            owner: Arc::clone(self),
            active: true,
        })
    }

    fn release_holder(self: &Arc<Self>, id: u64) {
        let mut state = self
            .state
            .lock()
            .expect("terminal retention state poisoned");
        if state.holders.remove(&id) {
            state.epoch += 1;
            state.idle = None;
            drop(state);
            self.schedule(Duration::ZERO);
            self.state_changed.notify_waiters();
        }
    }

    /// Invalidate outstanding idle observations before accepting input.
    pub fn invalidate(&self) {
        let mut state = self
            .state
            .lock()
            .expect("terminal retention state poisoned");
        state.epoch += 1;
        state.idle = None;
    }

    /// Start or join cleanup; failure keeps the identity closed and schedules one retry.
    pub async fn close(self: &Arc<Self>) -> Result<(), String> {
        {
            let mut state = self
                .state
                .lock()
                .expect("terminal retention state poisoned");
            state.closing = true;
            state.epoch += 1;
            state.idle = None;
            state.timer += 1;
        }
        self.lifetime.abort("Terminal closed");
        self.state_changed.notify_waiters();

        let mut cleanup = self.cleanup.lock().await;
        if let Some(Ok(())) = cleanup.as_ref() {
            return Ok(());
        }
        let result = (self.terminate)().await;
        *cleanup = Some(result.clone());
        if result.is_err() {
            self.schedule(Duration::from_millis(self.policy.cleanup_retry_ms));
        }
        result
    }

    /// Stop timers and streams and await both observation and final cleanup.
    pub async fn dispose(self: &Arc<Self>) -> Result<(), String> {
        {
            let mut state = self
                .state
                .lock()
                .expect("terminal retention state poisoned");
            state.disposed = true;
            state.timer += 1;
        }
        let result = self.close().await;
        // Observation callbacks are transient tasks. Wait until no observation remains active; `close` owns the
        // terminal quiescence guarantee and failed observation does not mask its cleanup result.
        loop {
            if !self
                .state
                .lock()
                .expect("terminal retention state poisoned")
                .observing
            {
                break;
            }
            let notified = self.state_changed.notified();
            dsh_prelude::tokio::select! {
                _ = notified => {}
                _ = sleep(Duration::from_millis(1)) => {}
            }
        }
        result
    }

    fn schedule(self: &Arc<Self>, delay: Duration) {
        let mut ticket = {
            let mut state = self
                .state
                .lock()
                .expect("terminal retention state poisoned");
            if state.disposed {
                return;
            }
            if !state.closing
                && (!state.holders.is_empty() || self.policy.unattended_timeout_ms == 0)
            {
                return;
            }
            state.timer += 1;
            state.timer
        };
        let owner = Arc::clone(self);
        dsh_prelude::tokio::spawn(async move {
            // Clamp only at the sleep granularity accepted by tokio; unlike the browser oracle, Rust timers do
            // not overflow a signed 32-bit millisecond counter, preserving the full configured retry delay.
            sleep(delay).await;
            let should_run = {
                let state = owner
                    .state
                    .lock()
                    .expect("terminal retention state poisoned");
                !state.disposed && state.timer == ticket
            };
            if !should_run {
                return;
            }
            let closing = owner
                .state
                .lock()
                .expect("terminal retention state poisoned")
                .closing;
            if closing {
                let result = owner.close().await;
                if let Err(error) = result {
                    (owner.failed)(error);
                }
            } else {
                owner.observe();
            }
            ticket = 0;
            let _ = ticket;
        });
    }

    fn observe(self: &Arc<Self>) {
        {
            let mut state = self
                .state
                .lock()
                .expect("terminal retention state poisoned");
            if state.observing || state.disposed || state.closing {
                return;
            }
            state.observing = true;
        }
        let owner = Arc::clone(self);
        dsh_prelude::tokio::spawn(async move {
            let epoch = owner
                .state
                .lock()
                .expect("terminal retention state poisoned")
                .epoch;
            let activity = (owner.inspect)()
                .await
                .unwrap_or(SubprocessTerminalActivity {
                    state: SubprocessTerminalActivityState::Unknown,
                    revision: 0,
                });
            let mut terminate = false;
            {
                let mut state = owner
                    .state
                    .lock()
                    .expect("terminal retention state poisoned");
                if !state.disposed
                    && !state.closing
                    && state.holders.is_empty()
                    && epoch == state.epoch
                {
                    let now = Instant::now();
                    if activity.state == SubprocessTerminalActivityState::Idle {
                        match state.idle.as_mut() {
                            Some(idle)
                                if idle.revision == activity.revision
                                    && now.duration_since(idle.observed_at)
                                        <= Duration::from_millis(
                                            owner
                                                .policy
                                                .activity_poll_interval_ms
                                                .saturating_mul(2),
                                        ) =>
                            {
                                idle.observed_at = now;
                            }
                            _ => {
                                state.idle = Some(IdleObservation {
                                    since: now,
                                    revision: activity.revision,
                                    observed_at: now,
                                });
                            }
                        }
                        if let Some(idle) = state.idle {
                            terminate = now.duration_since(idle.since)
                                >= Duration::from_millis(owner.policy.unattended_timeout_ms);
                        }
                    } else {
                        state.idle = None;
                    }
                }
                state.observing = false;
            }
            owner.state_changed.notify_waiters();
            if terminate {
                if let Err(error) = owner.close().await {
                    (owner.failed)(error);
                }
            } else if !owner
                .state
                .lock()
                .expect("terminal retention state poisoned")
                .closing
            {
                owner.schedule(Duration::from_millis(
                    owner.policy.activity_poll_interval_ms,
                ));
            }
        });
    }
}

/// Acknowledged window hold. Dropping it releases the hold, as does terminal closure or transport cancellation.
pub struct TerminalRetentionHold {
    id: u64,
    owner: Arc<TerminalRetention>,
    active: bool,
}

impl TerminalRetentionHold {
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Release this hold explicitly and start a fresh unattended grace after the last disconnect.
    pub fn release(mut self) {
        self.release_now();
    }

    fn release_now(&mut self) {
        if self.active {
            self.active = false;
            self.owner.release_holder(self.id);
        }
    }
}

impl Drop for TerminalRetentionHold {
    fn drop(&mut self) {
        self.release_now();
    }
}

/// Errors thrown before a retention stream can acknowledge.
#[derive(Debug)]
pub enum RetainError {
    Cancelled(Cancelled),
    Unavailable(RemoteError),
}

impl std::fmt::Display for RetainError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Cancelled(error) => error.fmt(formatter),
            Self::Unavailable(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for RetainError {}
