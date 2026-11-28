//! Transient QR login controller; secrets remain in memory until the invitation settles.

use std::sync::{
    Arc, Mutex as StdMutex,
    atomic::{AtomicBool, AtomicU64, Ordering},
};
use std::time::{Duration, Instant};

use dsh_client_store::units::u139b::{FlushMode, ObservableSnapshot, SnapshotStore};
use dsh_prelude::tokio::{task::JoinHandle, time::sleep};

use super::super::u134a::{RemoteLoginState, RemoteLoginTicket};
use super::remote::RemoteConnectionRemote;
use super::types::{
    RemoteConnectionFailure, RemoteConnectionPhase, RemoteConnectionState, RemoteOutcome,
};

struct ControllerInner {
    generation: u64,
    deadline: Option<Instant>,
    poll_timer: Option<JoinHandle<()>>,
    expiry_timer: Option<JoinHandle<()>>,
}

impl ControllerInner {
    fn new() -> Self {
        Self {
            generation: 0,
            deadline: None,
            poll_timer: None,
            expiry_timer: None,
        }
    }
}

struct Inflight<'a> {
    controller: &'a RemoteConnectionController,
}

impl Drop for Inflight<'_> {
    fn drop(&mut self) {
        self.controller.inflight.fetch_sub(1, Ordering::SeqCst);
        self.controller.drain.notify_waiters();
    }
}

/// Owns current invitation polling and ignores superseded replies.
pub struct RemoteConnectionController {
    /// Snapshot consumed by the settings section; credentials are discarded when it settles or unloads.
    pub store: Arc<SnapshotStore<RemoteConnectionState>>,
    remote: Arc<dyn RemoteConnectionRemote>,
    inner: StdMutex<ControllerInner>,
    live: AtomicBool,
    inflight: AtomicU64,
    drain: dsh_prelude::tokio::sync::Notify,
}

impl RemoteConnectionController {
    /// @param remote - Generated owner-authenticated service methods.
    pub fn new(remote: Arc<dyn RemoteConnectionRemote>) -> Self {
        Self {
            store: Arc::new(SnapshotStore::new(
                RemoteConnectionState::default(),
                FlushMode::Sync,
                None,
            )),
            remote,
            inner: StdMutex::new(ControllerInner::new()),
            live: AtomicBool::new(true),
            inflight: AtomicU64::new(0),
            drain: dsh_prelude::tokio::sync::Notify::new(),
        }
    }

    /// Withdraw the old connection's login address until the Host confirms its deployment again.
    pub async fn reconnect(self: &Arc<Self>) {
        self.store.update(|state| state.deployment = None);
        while self.inflight.load(Ordering::SeqCst) != 0 {
            self.drain.notified().await;
        }
        self.load().await;
    }

    /// Refresh deployment availability and, when retained, the current invitation.
    pub async fn load(self: &Arc<Self>) {
        if !self.live.load(Ordering::SeqCst) || self.busy() {
            return;
        }
        let generation = self.begin();
        self.store.update(|state| {
            state.retain_details = state.phase == RemoteConnectionPhase::Pending;
            state.phase = RemoteConnectionPhase::Loading;
            state.error = None;
        });
        self.inflight.fetch_add(1, Ordering::SeqCst);
        let _inflight = Inflight { controller: self };
        self.read(generation).await;
    }

    /// Replace the previous code; an uncertain response never restores its QR.
    pub async fn create(self: &Arc<Self>) {
        let deployment = self.store.get_snapshot().deployment;
        if !self.live.load(Ordering::SeqCst)
            || self.busy()
            || deployment.as_ref().is_none_or(|status| !status.available())
        {
            return;
        }
        let poll_interval_ms = deployment
            .as_ref()
            .map(|status| status.poll_interval_ms)
            .unwrap_or(1_000);
        let generation = self.begin();
        self.store.update(|state| {
            state.retain_details = state.phase == RemoteConnectionPhase::Pending;
            state.phase = RemoteConnectionPhase::Creating;
            state.ticket = None;
            state.error = None;
        });
        self.inflight.fetch_add(1, Ordering::SeqCst);
        let _inflight = Inflight { controller: self };
        self.run_create(generation, poll_interval_ms).await;
    }

    /// Cancel the retained invitation without affecting an already-issued login.
    pub async fn cancel(self: &Arc<Self>) {
        let ticket = self.store.get_snapshot().ticket;
        if !self.live.load(Ordering::SeqCst) || self.busy() || ticket.is_none() {
            return;
        }
        let Some(ticket) = ticket else { return };
        let generation = self.begin();
        self.store.update(|state| {
            state.retain_details = state.phase == RemoteConnectionPhase::Pending;
            state.phase = RemoteConnectionPhase::Cancelling;
            state.error = None;
        });
        self.inflight.fetch_add(1, Ordering::SeqCst);
        let _inflight = Inflight { controller: self };
        self.run_cancel(generation, ticket).await;
    }

    /// Stop polling, discard the QR secret, and await owned requests.
    pub async fn dispose(&self) {
        self.live.store(false, Ordering::SeqCst);
        self.begin();
        self.store.update(|state| {
            state.ticket = None;
            state.retain_details = false;
        });
        while self.inflight.load(Ordering::SeqCst) != 0 {
            self.drain.notified().await;
        }
    }

    fn busy(&self) -> bool {
        matches!(
            self.store.get_snapshot().phase,
            RemoteConnectionPhase::Creating | RemoteConnectionPhase::Cancelling
        )
    }

    fn begin(&self) -> u64 {
        let mut inner = self.inner.lock().expect("remote connection state poisoned");
        inner.generation += 1;
        if let Some(timer) = inner.poll_timer.take() {
            timer.abort();
        }
        if let Some(timer) = inner.expiry_timer.take() {
            timer.abort();
        }
        inner.generation
    }

    fn current(&self, generation: u64) -> bool {
        self.live.load(Ordering::SeqCst)
            && self
                .inner
                .lock()
                .expect("remote connection state poisoned")
                .generation
                == generation
    }

    fn fail(&self, generation: u64, error: RemoteConnectionFailure) {
        if self.current(generation) {
            self.store.update(|state| {
                state.phase = RemoteConnectionPhase::Error;
                state.error = Some(error);
                state.retain_details = false;
            });
        }
    }

    async fn run_create(self: &Arc<Self>, generation: u64, poll_interval_ms: u64) {
        match self.remote.create().await {
            Ok(RemoteOutcome::Ok { value }) if self.current(generation) => {
                {
                    let mut inner = self.inner.lock().expect("remote connection state poisoned");
                    inner.deadline =
                        Some(Instant::now() + Duration::from_millis(value.lifetime_ms));
                }
                let remaining = self.remaining_seconds();
                self.store.update(|state| {
                    state.ticket = Some(value);
                    state.phase = RemoteConnectionPhase::Pending;
                    state.remaining_seconds = remaining;
                    state.retain_details = false;
                });
                self.schedule(generation, poll_interval_ms);
            }
            Ok(RemoteOutcome::Ok { .. }) => {}
            Ok(RemoteOutcome::Err { .. }) | Err(_) => {
                self.fail(generation, RemoteConnectionFailure::CreateFailed)
            }
        }
    }

    async fn run_cancel(&self, generation: u64, ticket: RemoteLoginTicket) {
        match self.remote.cancel(&ticket.id).await {
            Ok(RemoteOutcome::Ok { value }) if self.current(generation) => {
                self.store.update(|state| {
                    state.ticket = None;
                    state.phase = if value == RemoteLoginState::None {
                        RemoteConnectionPhase::Replaced
                    } else {
                        RemoteConnectionPhase::from_login_state(value)
                    };
                    state.retain_details = false;
                });
            }
            Ok(RemoteOutcome::Ok { .. }) => {}
            Ok(RemoteOutcome::Err { .. }) | Err(_) => {
                self.fail(generation, RemoteConnectionFailure::CancelFailed)
            }
        }
    }

    async fn read(self: &Arc<Self>, generation: u64) {
        let ticket = self.store.get_snapshot().ticket;
        let result = self
            .remote
            .status(ticket.as_ref().map(|ticket| ticket.id.as_str()))
            .await;
        match result {
            Ok(RemoteOutcome::Ok { value }) if self.current(generation) => {
                let remaining = self.remaining_seconds();
                self.store.update(|state| {
                    state.deployment = Some(value.clone());
                    state.remaining_seconds = remaining;
                    state.error = None;
                    state.retain_details = false;
                    state.phase = if ticket.is_none() {
                        RemoteConnectionPhase::Ready
                    } else {
                        RemoteConnectionPhase::from_login_state(value.ticket)
                    };
                    if state.phase != RemoteConnectionPhase::Pending || !value.available() {
                        state.ticket = None;
                    }
                });
                if self.store.get_snapshot().ticket.is_none() {
                    self.begin();
                } else {
                    self.schedule(generation, value.poll_interval_ms);
                }
            }
            Ok(RemoteOutcome::Ok { .. }) => {}
            Ok(RemoteOutcome::Err { .. }) | Err(_) => self.fail(
                generation,
                if ticket.is_none() {
                    RemoteConnectionFailure::LoadFailed
                } else {
                    RemoteConnectionFailure::StatusFailed
                },
            ),
        }
    }

    fn remaining_seconds(&self) -> u64 {
        let deadline = self
            .inner
            .lock()
            .expect("remote connection state poisoned")
            .deadline;
        deadline
            .map(|deadline| {
                let remaining = deadline.saturating_duration_since(Instant::now());
                remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0)
            })
            .unwrap_or(0)
    }

    fn schedule(self: &Arc<Self>, generation: u64, poll_interval_ms: u64) {
        let Some(deadline) = self
            .inner
            .lock()
            .expect("remote connection state poisoned")
            .deadline
        else {
            return;
        };
        let now = Instant::now();
        let remaining = deadline.saturating_duration_since(now);
        if remaining.is_zero() {
            self.store.update(|state| {
                state.ticket = None;
                state.phase = RemoteConnectionPhase::Expired;
                state.remaining_seconds = 0;
                state.retain_details = false;
            });
            return;
        }

        let spawn_expiry = {
            let inner = self.inner.lock().expect("remote connection state poisoned");
            inner.expiry_timer.is_none()
        };
        if spawn_expiry {
            let controller = Arc::clone(self);
            let expiry = dsh_prelude::tokio::spawn(async move {
                sleep(remaining).await;
                if !controller.current(generation) {
                    return;
                }
                controller.begin();
                controller.store.update(|state| {
                    state.ticket = None;
                    state.phase = RemoteConnectionPhase::Expired;
                    state.remaining_seconds = 0;
                    state.retain_details = false;
                });
            });
            self.inner
                .lock()
                .expect("remote connection state poisoned")
                .expiry_timer = Some(expiry);
        }

        let controller = Arc::clone(self);
        let delay = Duration::from_millis(poll_interval_ms).min(remaining);
        let poll = dsh_prelude::tokio::spawn(async move {
            sleep(delay).await;
            if !controller.current(generation) {
                return;
            }
            controller.inflight.fetch_add(1, Ordering::SeqCst);
            let _inflight = Inflight {
                controller: &controller,
            };
            controller.read(generation).await;
        });
        self.inner
            .lock()
            .expect("remote connection state poisoned")
            .poll_timer = Some(poll);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::async_trait;
    use std::sync::Mutex;

    use crate::units::u134a::{RemoteConnectionStatus, RemoteLoginState};

    #[derive(Default)]
    struct Remote {
        status: Mutex<Vec<Result<RemoteOutcome<RemoteConnectionStatus>, anyhow::Error>>>,
        created: Mutex<Vec<Result<RemoteOutcome<RemoteLoginTicket>, anyhow::Error>>>,
        cancelled: Mutex<Vec<String>>,
    }

    fn deployment() -> RemoteConnectionStatus {
        RemoteConnectionStatus {
            url: "https://host.example/".into(),
            availability: Ok(()),
            login_url_allowed: true,
            ticket: RemoteLoginState::None,
            poll_interval_ms: 60_000,
        }
    }

    #[async_trait]
    impl RemoteConnectionRemote for Remote {
        async fn status(
            &self,
            _ticket: Option<&str>,
        ) -> Result<RemoteOutcome<RemoteConnectionStatus>, anyhow::Error> {
            self.status
                .lock()
                .unwrap()
                .pop()
                .unwrap_or_else(|| Ok(RemoteOutcome::ok(deployment())))
        }

        async fn create(&self) -> Result<RemoteOutcome<RemoteLoginTicket>, anyhow::Error> {
            self.created.lock().unwrap().pop().unwrap_or_else(|| {
                Ok(RemoteOutcome::ok(RemoteLoginTicket {
                    id: "ticket".into(),
                    url: "https://host.example/?token=secret".into(),
                    lifetime_ms: 60_000,
                }))
            })
        }

        async fn cancel(&self, id: &str) -> Result<RemoteOutcome<RemoteLoginState>, anyhow::Error> {
            self.cancelled.lock().unwrap().push(id.to_owned());
            Ok(RemoteOutcome::ok(RemoteLoginState::Cancelled))
        }
    }

    #[dsh_prelude::tokio::test]
    async fn loads_deployment_and_creates_pending_ticket() {
        let controller = Arc::new(RemoteConnectionController::new(Arc::new(Remote::default())));
        controller.load().await;
        assert_eq!(
            controller.store.get_snapshot().phase,
            RemoteConnectionPhase::Ready
        );
        controller.create().await;
        let state = controller.store.get_snapshot();
        assert_eq!(state.phase, RemoteConnectionPhase::Pending);
        assert!(state.ticket.is_some());
        assert!(state.remaining_seconds > 0);
        controller.dispose().await;
        assert!(controller.store.get_snapshot().ticket.is_none());
    }

    #[dsh_prelude::tokio::test]
    async fn cancels_retained_ticket() {
        let controller = Arc::new(RemoteConnectionController::new(Arc::new(Remote::default())));
        controller.load().await;
        controller.create().await;
        controller.cancel().await;
        assert_eq!(
            controller.store.get_snapshot().phase,
            RemoteConnectionPhase::Cancelled
        );
        assert!(controller.store.get_snapshot().ticket.is_none());
        controller.dispose().await;
    }
}
