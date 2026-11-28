//! Owns one backend startup and its quiescent teardown independently of windows.

use std::{
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use dsh_prelude::{
    anyhow::{Result, anyhow, bail},
    async_trait,
    futures::FutureExt,
};

use crate::units::u013d::fatal_recovery::desktop_error_state_message;

/// Backend availability presented by the desktop window.
#[derive(Clone, Debug)]
pub enum DesktopBackendState {
    Starting,
    Ready,
    /// `message` is rendered text; `failure` retains the original error object for reporting.
    Error {
        message: String,
        failure: Arc<dsh_prelude::anyhow::Error>,
    },
}

impl PartialEq for DesktopBackendState {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Starting, Self::Starting) | (Self::Ready, Self::Ready) => true,
            (Self::Error { message: a, .. }, Self::Error { message: b, .. }) => a == b,
            _ => false,
        }
    }
}

fn error_state_arc(failure: Arc<dsh_prelude::anyhow::Error>) -> DesktopBackendState {
    let message = desktop_error_state_message(&failure.to_string());
    DesktopBackendState::Error { message, failure }
}

pub fn error_state(failure: dsh_prelude::anyhow::Error) -> DesktopBackendState {
    error_state_arc(Arc::new(failure))
}

fn aggregate_failure(
    message: &str,
    errors: &[Arc<dsh_prelude::anyhow::Error>],
) -> Arc<dsh_prelude::anyhow::Error> {
    let mut text = message.to_owned();
    for error in errors {
        text.push('\n');
        text.push_str(&error.to_string());
    }
    Arc::new(anyhow!(text))
}

/// Child lifecycle owned by the desktop backend controller.
#[async_trait]
pub trait DesktopBackendHost: Send + Sync {
    async fn start(&self) -> Result<()>;
    async fn stop(&self) -> Result<()>;
}

pub type BackendFailureSink = Arc<dyn Fn(dsh_prelude::anyhow::Error) + Send + Sync>;
type SharedFailure = Arc<dsh_prelude::anyhow::Error>;
type OperationResult = std::result::Result<(), SharedFailure>;
type SharedBackendOperation =
    futures::future::Shared<Pin<Box<dyn Future<Output = OperationResult> + Send>>>;

enum CleanupStatus {
    Running,
    Success,
    Failure(SharedFailure),
}

struct Attempt<Host> {
    cancelled: AtomicBool,
    failure: Mutex<Option<SharedFailure>>,
    host: Mutex<Option<Arc<Host>>>,
    inherited_cleanup_failure: Mutex<Option<SharedFailure>>,
    cleanup: Mutex<Option<CleanupStatus>>,
    cleanup_notify: dsh_prelude::tokio::sync::Notify,
}

impl<Host: DesktopBackendHost + 'static> Attempt<Host> {
    fn new(_id: u64) -> Self {
        Self {
            cancelled: AtomicBool::new(false),
            failure: Mutex::new(None),
            host: Mutex::new(None),
            inherited_cleanup_failure: Mutex::new(None),
            cleanup: Mutex::new(None),
            cleanup_notify: dsh_prelude::tokio::sync::Notify::new(),
        }
    }

    /// Exactly one child-exit operation per attempt. Concurrent and repeated
    /// callers join the first result; a failure remains retained for retry logic.
    async fn cleanup(self: &Arc<Self>) -> OperationResult {
        if let Some(error) = self
            .inherited_cleanup_failure
            .lock()
            .expect("backend cleanup poisoned")
            .as_ref()
        {
            return Err(Arc::clone(error));
        }
        loop {
            let perform = {
                let mut cleanup = self.cleanup.lock().expect("backend cleanup poisoned");
                match cleanup.as_ref() {
                    Some(CleanupStatus::Success) => return Ok(()),
                    Some(CleanupStatus::Failure(error)) => return Err(Arc::clone(error)),
                    Some(CleanupStatus::Running) => false,
                    None => {
                        *cleanup = Some(CleanupStatus::Running);
                        true
                    }
                }
            };
            if !perform {
                self.cleanup_notify.notified().await;
                continue;
            }
            let host = self.host.lock().expect("backend attempt poisoned").clone();
            let outcome = match host {
                Some(host) => host.stop().await.map_err(|error| Arc::new(error)),
                None => Ok(()),
            };
            {
                let mut cleanup = self.cleanup.lock().expect("backend cleanup poisoned");
                *cleanup = Some(match &outcome {
                    Ok(()) => CleanupStatus::Success,
                    Err(error) => CleanupStatus::Failure(Arc::clone(error)),
                });
            }
            self.cleanup_notify.notify_waiters();
            return outcome;
        }
    }
}

struct ControllerState<Host> {
    current: DesktopBackendState,
    attempt: Option<Arc<Attempt<Host>>>,
    pending: Option<(u64, SharedBackendOperation)>,
    stopping: Option<(u64, SharedBackendOperation)>,
    closed: bool,
    next_operation: u64,
}

/// Serialize/shared-start retries and prevent children from outliving a closed window.
/// Cancellation is a token checked at the same preparation/startup boundaries as
/// the JavaScript oracle; teardown always waits for the in-flight operation.
pub struct DesktopBackendController<Host: DesktopBackendHost + 'static> {
    create_host: Box<dyn Fn(BackendFailureSink) -> Arc<Host> + Send + Sync>,
    publish: Box<dyn Fn(DesktopBackendState) + Send + Sync>,
    state: Arc<Mutex<ControllerState<Host>>>,
}

impl<Host: DesktopBackendHost + 'static> DesktopBackendController<Host> {
    pub fn new(
        create_host: impl Fn(BackendFailureSink) -> Arc<Host> + Send + Sync + 'static,
        publish: impl Fn(DesktopBackendState) + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            create_host: Box::new(create_host),
            publish: Box::new(publish),
            state: Arc::new(Mutex::new(ControllerState {
                current: DesktopBackendState::Starting,
                attempt: None,
                pending: None,
                stopping: None,
                closed: false,
                next_operation: 0,
            })),
        })
    }

    pub fn state(&self) -> DesktopBackendState {
        self.state
            .lock()
            .expect("backend controller poisoned")
            .current
            .clone()
    }

    pub fn host(&self) -> Option<Arc<Host>> {
        let state = self.state.lock().expect("backend controller poisoned");
        if state.closed || !matches!(state.current, DesktopBackendState::Ready) {
            return None;
        }
        let attempt = state.attempt.as_ref()?;
        if attempt.cancelled.load(Ordering::SeqCst) {
            return None;
        }
        attempt
            .host
            .lock()
            .expect("backend attempt poisoned")
            .clone()
    }

    /// Prepare the profile and start one child; concurrent callers join the
    /// in-flight attempt, while a ready child is reused without preparing again.
    pub async fn start(
        self: &Arc<Self>,
        prepare: impl Future<Output = Result<()>> + Send + 'static,
    ) -> Result<()> {
        let operation = {
            let mut state = self.state.lock().expect("backend controller poisoned");
            if state.closed {
                bail!("desktop backend is closed");
            }
            if state.stopping.is_some() {
                bail!("desktop backend is stopping");
            }
            if let Some((_, pending)) = &state.pending {
                pending.clone()
            } else if matches!(state.current, DesktopBackendState::Ready) {
                return Ok(());
            } else {
                state.next_operation += 1;
                let id = state.next_operation;
                let attempt = Arc::new(Attempt::new(id));
                let previous = state.attempt.replace(Arc::clone(&attempt));
                drop(state);
                self.update(DesktopBackendState::Starting);
                let controller = Arc::clone(self);
                let attempt_for_task = Arc::clone(&attempt);
                let operation = async move {
                    let outcome = controller
                        .run_start(attempt_for_task, previous, prepare)
                        .await;
                    let mut state = controller
                        .state
                        .lock()
                        .expect("backend controller poisoned");
                    if state
                        .pending
                        .as_ref()
                        .is_some_and(|(pending_id, _)| *pending_id == id)
                    {
                        state.pending = None;
                    }
                    outcome
                }
                .boxed()
                .shared();
                let mut state = self.state.lock().expect("backend controller poisoned");
                state.pending = Some((id, operation.clone()));
                operation
            }
        };
        operation.await.map_err(|error| anyhow!(error.to_string()))
    }

    async fn run_start(
        self: &Arc<Self>,
        attempt: Arc<Attempt<Host>>,
        previous: Option<Arc<Attempt<Host>>>,
        prepare: impl Future<Output = Result<()>> + Send,
    ) -> OperationResult {
        let outcome: OperationResult = async {
            if let Some(previous) = previous {
                if let Err(error) = previous.cleanup().await {
                    *attempt
                        .inherited_cleanup_failure
                        .lock()
                        .expect("backend cleanup poisoned") = Some(Arc::clone(&error));
                    return Err(error);
                }
            }
            if attempt.cancelled.load(Ordering::SeqCst) {
                return Ok(());
            }
            prepare.await.map_err(|error| Arc::new(error))?;
            if attempt.cancelled.load(Ordering::SeqCst) {
                return Ok(());
            }
            let sink: BackendFailureSink = {
                let weak = Arc::downgrade(self);
                let attempt_ref = Arc::clone(&attempt);
                Arc::new(move |error| {
                    if let Some(controller) = weak.upgrade() {
                        controller.failed(Arc::clone(&attempt_ref), error);
                    }
                })
            };
            let host = (self.create_host)(sink);
            *attempt.host.lock().expect("backend attempt poisoned") = Some(Arc::clone(&host));
            host.start().await.map_err(|error| Arc::new(error))?;
            let failure = attempt
                .failure
                .lock()
                .expect("backend attempt poisoned")
                .take();
            if let Some(failure) = failure {
                return Err(failure);
            }
            if !attempt.cancelled.load(Ordering::SeqCst) {
                self.update(DesktopBackendState::Ready);
            }
            Ok(())
        }
        .await;

        let Err(error) = outcome else {
            return Ok(());
        };
        let was_cancelled = attempt.cancelled.load(Ordering::SeqCst);
        attempt.cancelled.store(true, Ordering::SeqCst);
        let failure = match attempt.cleanup().await {
            Ok(()) => error,
            Err(cleanup_error) => aggregate_failure(
                "desktop backend startup and cleanup failed",
                &[error, cleanup_error],
            ),
        };
        if !was_cancelled {
            self.update(error_state_arc(Arc::clone(&failure)));
        }
        Err(failure)
    }

    /// Stop pending preparation and the child before allowing another start.
    /// Concurrent callers join the same operation.
    pub async fn stop(self: &Arc<Self>) -> Result<()> {
        let operation = {
            let mut state = self.state.lock().expect("backend controller poisoned");
            if let Some((_, stopping)) = &state.stopping {
                stopping.clone()
            } else {
                state.next_operation += 1;
                let id = state.next_operation;
                let attempt = state.attempt.clone();
                if let Some(attempt) = &attempt {
                    attempt.cancelled.store(true, Ordering::SeqCst);
                }
                let pending = state.pending.as_ref().map(|(_, pending)| pending.clone());
                let closed = state.closed;
                drop(state);
                if !closed {
                    self.update(DesktopBackendState::Starting);
                }
                let controller = Arc::clone(self);
                let operation = async move {
                    let cleanup = match &attempt {
                        Some(attempt) => attempt.cleanup().await,
                        None => Ok(()),
                    };
                    if let Some(pending) = pending {
                        // Promise.allSettled semantics: startup failure never hides cleanup failure.
                        let _ = pending.await;
                    }
                    let outcome = cleanup;
                    let mut state = controller
                        .state
                        .lock()
                        .expect("backend controller poisoned");
                    if outcome.is_ok() {
                        if let Some(attempt) = &attempt {
                            if state
                                .attempt
                                .as_ref()
                                .is_some_and(|current| Arc::ptr_eq(current, attempt))
                            {
                                state.attempt = None;
                            }
                        }
                    }
                    if state
                        .stopping
                        .as_ref()
                        .is_some_and(|(stopping_id, _)| *stopping_id == id)
                    {
                        state.stopping = None;
                    }
                    outcome
                }
                .boxed()
                .shared();
                let mut state = self.state.lock().expect("backend controller poisoned");
                state.stopping = Some((id, operation.clone()));
                operation
            }
        };
        operation.await.map_err(|error| anyhow!(error.to_string()))
    }

    /// Permanently prevent startup and suppress further availability notifications.
    pub async fn close(self: &Arc<Self>) -> Result<()> {
        self.state
            .lock()
            .expect("backend controller poisoned")
            .closed = true;
        self.stop().await
    }

    fn failed(self: &Arc<Self>, attempt: Arc<Attempt<Host>>, error: dsh_prelude::anyhow::Error) {
        let error = Arc::new(error);
        {
            let state = self.state.lock().expect("backend controller poisoned");
            if state
                .attempt
                .as_ref()
                .is_none_or(|current| !Arc::ptr_eq(current, &attempt))
                || attempt.cancelled.load(Ordering::SeqCst)
            {
                return;
            }
        }
        *attempt.failure.lock().expect("backend attempt poisoned") = Some(Arc::clone(&error));
        let ready = matches!(
            self.state
                .lock()
                .expect("backend controller poisoned")
                .current,
            DesktopBackendState::Ready
        );
        if !ready {
            return;
        }
        attempt.cancelled.store(true, Ordering::SeqCst);
        self.update(error_state_arc(Arc::clone(&error)));
        let this = Arc::clone(self);
        dsh_prelude::tokio::spawn(async move {
            if let Err(cleanup_error) = attempt.cleanup().await {
                let state = this.state.lock().expect("backend controller poisoned");
                if state
                    .attempt
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &attempt))
                {
                    drop(state);
                    this.update(error_state_arc(aggregate_failure(
                        "Desktop backend failed and could not stop",
                        &[error, cleanup_error],
                    )));
                }
            }
        });
    }

    fn update(&self, state: DesktopBackendState) {
        {
            let mut locked = self.state.lock().expect("backend controller poisoned");
            if locked.closed {
                return;
            }
            locked.current = state.clone();
        }
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (self.publish)(state)))
            .unwrap_or_else(|error| {
                dsh_prelude::tracing::error!(?error, "desktop backend state listener failed");
            });
    }
}
