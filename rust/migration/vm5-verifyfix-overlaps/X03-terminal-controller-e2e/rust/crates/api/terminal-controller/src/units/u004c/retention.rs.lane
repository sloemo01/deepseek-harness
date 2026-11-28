//! One reconnecting window hold, shared by all occurrences of a terminal.

use super::remote::{TerminalRemote, is_carrier_failure};
use crate::units::u004b::signal::CancelToken;
use crate::units::u004b::types::{SessionId, WebTerminalId};
use dsh_prelude::tokio::sync::Notify;
use dsh_prelude::tokio::task::JoinHandle;
use std::sync::{Arc, Mutex};

#[derive(Debug, Default)]
struct HoldState {
    acknowledged_generation: u64,
    connected: bool,
    failure: Option<String>,
}

/// A stream acknowledgement gates output attachment for each physical connection.
pub struct TerminalWindowHold {
    cancellation: CancelToken,
    state: Arc<Mutex<HoldState>>,
    changed: Arc<Notify>,
    task: Mutex<Option<JoinHandle<()>>>,
}

impl TerminalWindowHold {
    pub fn start(
        runtime: dsh_prelude::tokio::runtime::Handle,
        remote: Arc<dyn TerminalRemote>,
        session: SessionId,
        id: WebTerminalId,
    ) -> Arc<Self> {
        let cancellation = CancelToken::new();
        let hold = Arc::new(Self {
            cancellation,
            state: Arc::new(Mutex::new(HoldState::default())),
            changed: Arc::new(Notify::new()),
            task: Mutex::new(None),
        });
        let consuming = Arc::clone(&hold);
        let task = runtime.spawn(async move { consuming.supervise(remote, session, id).await });
        *hold
            .task
            .lock()
            .expect("terminal window hold task poisoned") = Some(task);
        hold
    }

    /// Whether a terminal-domain failure ended this hold, allowing an explicit retry.
    pub fn failed(&self) -> bool {
        self.state
            .lock()
            .expect("terminal window hold poisoned")
            .failure
            .is_some()
    }

    /// Wait for an acknowledged current physical hold before following its screen.
    pub async fn ready(&self, cancellation: &CancelToken) -> Result<(), String> {
        cancellation.throw_if_aborted().map_err(|error| error.0)?;
        let observed = self
            .state
            .lock()
            .expect("terminal window hold poisoned")
            .acknowledged_generation;
        loop {
            let notified = self.changed.notified();
            dsh_prelude::tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let state = self.state.lock().expect("terminal window hold poisoned");
                if let Some(failure) = &state.failure {
                    return Err(failure.clone());
                }
                if state.connected && (observed == 0 || state.acknowledged_generation > observed) {
                    return Ok(());
                }
            }
            dsh_prelude::tokio::select! {
                _ = &mut notified => {}
                _ = cancellation.cancelled() => return Err(cancellation.reason().unwrap_or_else(|| "cancelled".into())),
            }
        }
    }

    /// Release this window's stream and all acknowledgement waiters.
    pub async fn dispose(&self) {
        self.reject("Terminal window hold released");
        self.cancellation.abort("Terminal window hold released");
        if let Some(task) = self
            .task
            .lock()
            .expect("terminal window hold task poisoned")
            .take()
        {
            task.abort();
        }
    }

    async fn supervise(
        &self,
        remote: Arc<dyn TerminalRemote>,
        session: SessionId,
        id: WebTerminalId,
    ) {
        while !self.cancellation.is_aborted() {
            let mut receiver = remote.retain(&session, &id, self.cancellation.clone());
            let mut carrier_lost = false;
            while let Some(item) = receiver.recv().await {
                match item {
                    Ok(_frame) => {
                        let mut state = self.state.lock().expect("terminal window hold poisoned");
                        state.acknowledged_generation += 1;
                        state.connected = true;
                        drop(state);
                        self.changed.notify_waiters();
                    }
                    Err(error) if is_carrier_failure(&error) => {
                        self.state
                            .lock()
                            .expect("terminal window hold poisoned")
                            .connected = false;
                        self.changed.notify_waiters();
                        carrier_lost = true;
                        break;
                    }
                    Err(error) => {
                        self.reject(&error);
                        return;
                    }
                }
            }
            if self.cancellation.is_aborted() {
                return;
            }
            if !carrier_lost {
                self.reject("Terminal hold ended");
                return;
            }
            dsh_prelude::tokio::select! {
                _ = dsh_prelude::tokio::time::sleep(std::time::Duration::from_millis(200)) => {}
                _ = self.cancellation.cancelled() => return,
            }
        }
    }

    fn reject(&self, error: &str) {
        {
            let mut state = self.state.lock().expect("terminal window hold poisoned");
            state.failure = Some(error.into());
            state.connected = false;
            state.acknowledged_generation = 0;
        }
        self.changed.notify_waiters();
    }
}
