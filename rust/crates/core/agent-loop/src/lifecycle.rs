use crate::{
    CancelCause, ModelAdapter, ToolResolver, TurnEndReason, TurnError, TurnInput, TurnSession,
};
use dsh_core::{SessionId, ids::MAX_SAFE_INTEGER};
use dsh_core_agent::{CancelSource, Cancellation};
use dsh_prelude::tokio::{runtime::Handle, sync::watch};
use std::sync::{Arc, Mutex};

pub(crate) struct Services {
    pub session_id: SessionId,
    pub session: Arc<dyn TurnSession>,
    pub model: Arc<dyn ModelAdapter>,
    pub tools: Arc<dyn ToolResolver>,
}

#[derive(Clone, Copy)]
pub(crate) struct Progress {
    pub last_turn: u64,
    pub attempts: u64,
    pub revision: u64,
    pub header_logged: bool,
}

struct Active {
    cancel: CancelSource,
    done: watch::Receiver<bool>,
}

struct State {
    active: Option<Active>,
    progress: Progress,
    closed: bool,
}

/// One driver per attached Session. The caller owns registry attachment and
/// must join disposal before releasing the backing Session.
pub struct AgentLoop {
    services: Arc<Services>,
    state: Arc<Mutex<State>>,
}

impl AgentLoop {
    /// `last_turn` is the last committed turn number from the Session, or zero for a new one.
    pub fn new(
        session_id: SessionId,
        last_turn: u64,
        session: Arc<dyn TurnSession>,
        model: Arc<dyn ModelAdapter>,
        tools: Arc<dyn ToolResolver>,
    ) -> Self {
        Self {
            services: Arc::new(Services {
                session_id,
                session,
                model,
                tools,
            }),
            state: Arc::new(Mutex::new(State {
                active: None,
                progress: Progress {
                    last_turn,
                    attempts: 0,
                    revision: 0,
                    header_logged: false,
                },
                closed: false,
            })),
        }
    }

    /// Admits one turn, then awaits its result. Dropping this future after
    /// admission leaves settlement with the driver; use `cancel` to stop work.
    pub async fn run_turn(&self, input: TurnInput) -> Result<TurnEndReason, TurnError> {
        self.run_turn_with_cancellation(input, None).await
    }

    /// Admits one turn linked to an external owner cancellation, normally the
    /// live Agent phase signal. Cancellation already present on either owner is
    /// visible before admission; no forwarding task can miss it.
    pub async fn run_turn_with_cancellation(
        &self,
        input: TurnInput,
        external: Option<Cancellation>,
    ) -> Result<TurnEndReason, TurnError> {
        let runtime = Handle::try_current().map_err(|_| TurnError::NoRuntime)?;
        let (cancel, signal) = CancelSource::new();
        let signal = match external {
            Some(external) => signal.linked_with(external),
            None => signal,
        };
        let (done, completion) = watch::channel(false);
        let (turn, mut progress) = {
            let mut state = self.state.lock().expect("agent state lock poisoned");
            if state.closed {
                return Err(TurnError::Closed);
            }
            if state.active.is_some() {
                return Err(TurnError::Busy);
            }
            let turn = state
                .progress
                .last_turn
                .checked_add(1)
                .filter(|turn| *turn <= MAX_SAFE_INTEGER)
                .ok_or(TurnError::TurnLimit)?;
            state.active = Some(Active {
                cancel,
                done: completion,
            });
            (turn, state.progress)
        };

        let services = self.services.clone();
        let reservation = Reservation {
            state: self.state.clone(),
            done,
            settled: false,
        };
        runtime
            .spawn(async move {
                let result =
                    crate::driver::run_turn(&services, &mut progress, turn, input, &signal).await;
                if let Err(error) = &result {
                    services.session.report_turn_error(turn, error);
                }
                let closed = result.as_ref().is_err_and(|error| error.session_failed());
                reservation.finish(progress, closed);
                result
            })
            .await
            .map_err(TurnError::WorkerStopped)?
    }

    /// Requests cancellation of the current turn, if any. First cause wins.
    pub fn cancel(&self, cause: CancelCause) -> bool {
        let state = self.state.lock().expect("agent state lock poisoned");
        state
            .active
            .as_ref()
            .is_some_and(|active| active.cancel.cancel(cause))
    }

    /// Waits for the currently admitted turn to release its resources.
    pub async fn when_idle(&self) {
        let done = self
            .state
            .lock()
            .expect("agent state lock poisoned")
            .active
            .as_ref()
            .map(|active| active.done.clone());
        wait_for_turn(done).await;
    }

    /// Closes admission and drains the active turn. Concurrent disposers wait
    /// for the same work. Turn execution errors retain their normal owner.
    pub async fn dispose(&self) {
        let done = {
            let mut state = self.state.lock().expect("agent state lock poisoned");
            state.closed = true;
            state.active.as_ref().map(|active| {
                active.cancel.cancel(CancelCause::Disposed);
                active.done.clone()
            })
        };
        wait_for_turn(done).await;
    }
}

impl Drop for AgentLoop {
    fn drop(&mut self) {
        self.cancel(CancelCause::Disposed);
    }
}

async fn wait_for_turn(done: Option<watch::Receiver<bool>>) {
    if let Some(mut done) = done {
        let _ = done.wait_for(|settled| *settled).await;
    }
}

struct Reservation {
    state: Arc<Mutex<State>>,
    done: watch::Sender<bool>,
    settled: bool,
}

impl Reservation {
    fn finish(mut self, progress: Progress, closed: bool) {
        let mut state = self.state.lock().expect("agent state lock poisoned");
        state.closed |= closed;
        state.progress = progress;
        state.active = None;
        self.settled = true;
        self.done.send_replace(true);
    }
}

impl Drop for Reservation {
    fn drop(&mut self) {
        if !self.settled {
            let mut state = self.state.lock().expect("agent state lock poisoned");
            state.closed = true;
            state.active = None;
            self.done.send_replace(true);
        }
    }
}
