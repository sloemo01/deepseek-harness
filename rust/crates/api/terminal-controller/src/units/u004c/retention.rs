//! One reconnecting window hold, shared by all occurrences of a terminal.

use super::reconnect::{is_carrier_failure, wait_for_replacement};
use super::remote::TerminalRemote;
use super::remote::{TerminalRemote, is_carrier_failure};
use crate::units::u004b::signal::CancelToken;
use crate::units::u004b::types::{SessionId, WebTerminalId};
use dsh_prelude::tokio::sync::Notify;
use dsh_prelude::tokio::task::JoinHandle;
use std::sync::{Arc, Mutex};

#[derive(Debug, Default)]
struct HoldState {
    acknowledged_frames: u64,
    connected: bool,
    failure: Option<String>,
}

enum HoldGenerationOutcome {
    Ended,
    Carrier,
    Failed(String),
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
        loop {
            let notified = self.changed.notified();
            dsh_prelude::tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let state = self.state.lock().expect("terminal window hold poisoned");
                if let Some(failure) = &state.failure {
                    return Err(failure.clone());
                }
                if state.connected {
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
            let receiver = remote.retain(&session, &id, self.cancellation.clone());
            match self.consume_generation(receiver).await {
                _ if self.cancellation.is_aborted() => return,
                HoldGenerationOutcome::Ended => {
                    self.reject("Terminal hold ended");
                    return;
                }
                HoldGenerationOutcome::Failed(error) => {
                    self.reject(&error);
                    return;
                }
                HoldGenerationOutcome::Carrier => {
                    self.mark_disconnected();
                    if !wait_for_replacement(&self.cancellation).await {
                        return;
                    }
                }
            }
        }
    }

    async fn consume_generation(
        &self,
        mut receiver: super::remote::RemoteOutput<
            crate::units::u004b::types::TerminalRetentionFrame,
        >,
    ) -> HoldGenerationOutcome {
        while let Some(item) = receiver.recv().await {
            match item {
                Ok(_frame) => {
                    let mut state = self.state.lock().expect("terminal window hold poisoned");
                    state.acknowledged_frames += 1;
                    state.connected = true;
                    drop(state);
                    self.changed.notify_waiters();
                }
                Err(error) if is_carrier_failure(&error) => {
                    return HoldGenerationOutcome::Carrier;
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
                Err(error) => return HoldGenerationOutcome::Failed(error),
            }
        }
        HoldGenerationOutcome::Ended
    }

    fn mark_disconnected(&self) {
        self.state
            .lock()
            .expect("terminal window hold poisoned")
            .connected = false;
        self.changed.notify_waiters();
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
        }
        self.changed.notify_waiters();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u004b::types::{
        TerminalCreateRequest, TerminalEnvironment, TerminalFrame, TerminalInput, TerminalShell,
        WebTerminalInfo,
    };
    use crate::units::u004c::remote::{RemoteOutput, TerminalAttachmentStream};
    use dsh_prelude::tokio::sync::mpsc;
    use dsh_prelude::tokio::time::{Duration, timeout};

    #[derive(Default)]
    struct RetainRemote {
        senders: Mutex<
            Vec<mpsc::Sender<Result<crate::units::u004b::types::TerminalRetentionFrame, String>>>,
        >,
    }

    #[dsh_prelude::async_trait]
    impl TerminalRemote for RetainRemote {
        async fn environment(
            &self,
            _session: &SessionId,
            _cancellation: &CancelToken,
        ) -> Result<TerminalEnvironment, String> {
            Err("not used".into())
        }

        async fn shells(
            &self,
            _session: &SessionId,
            _cancellation: &CancelToken,
        ) -> Result<Vec<TerminalShell>, String> {
            Err("not used".into())
        }

        async fn list(&self, _session: &SessionId) -> Result<Vec<WebTerminalInfo>, String> {
            Err("not used".into())
        }

        async fn create(
            &self,
            _session: &SessionId,
            _request: TerminalCreateRequest,
            _cancellation: &CancelToken,
        ) -> Result<WebTerminalInfo, String> {
            Err("not used".into())
        }

        fn attach(
            &self,
            _session: &SessionId,
            _id: &WebTerminalId,
            _cancellation: CancelToken,
        ) -> TerminalAttachmentStream {
            let (_output, receiver) = mpsc::channel::<Result<TerminalFrame, String>>(1);
            let (input, _uplink) = mpsc::unbounded_channel::<TerminalInput>();
            TerminalAttachmentStream::new(receiver, input)
        }

        fn retain(
            &self,
            _session: &SessionId,
            _id: &WebTerminalId,
            _cancellation: CancelToken,
        ) -> RemoteOutput<crate::units::u004b::types::TerminalRetentionFrame> {
            let (sender, receiver) = mpsc::channel(1);
            self.senders
                .lock()
                .expect("retain remote senders poisoned")
                .push(sender);
            receiver
        }

        fn watch(
            &self,
            _session: &SessionId,
            _cancellation: CancelToken,
        ) -> RemoteOutput<Vec<WebTerminalInfo>> {
            let (_sender, receiver) = mpsc::channel(1);
            receiver
        }

        async fn rename(
            &self,
            _session: &SessionId,
            _id: &WebTerminalId,
            _title: &str,
        ) -> Result<(), String> {
            Err("not used".into())
        }

        async fn close(&self, _session: &SessionId, _id: &WebTerminalId) -> Result<(), String> {
            Err("not used".into())
        }
    }

    async fn wait_for_generations(remote: &RetainRemote, count: usize) {
        timeout(Duration::from_secs(2), async {
            loop {
                if remote
                    .senders
                    .lock()
                    .expect("retain remote senders poisoned")
                    .len()
                    >= count
                {
                    return;
                }
                dsh_prelude::tokio::task::yield_now().await;
            }
        })
        .await
        .expect("retain generation was not opened");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn carrier_loss_reopens_window_hold() {
        let remote = Arc::new(RetainRemote::default());
        let hold = TerminalWindowHold::start(
            dsh_prelude::tokio::runtime::Handle::current(),
            remote.clone(),
            "session-1".into(),
            "terminal-1".into(),
        );
        wait_for_generations(&remote, 1).await;
        let first = remote
            .senders
            .lock()
            .expect("retain remote senders poisoned")[0]
            .clone();
        first
            .send(Ok(
                crate::units::u004b::types::TerminalRetentionFrame::Retained,
            ))
            .await
            .expect("first retain acknowledgement");
        let cancellation = CancelToken::new();
        timeout(Duration::from_secs(1), hold.ready(&cancellation))
            .await
            .expect("initial ready timed out")
            .expect("initial ready failed");

        first
            .send(Err("gateway/carrier-lost: socket closed".into()))
            .await
            .expect("carrier loss");
        wait_for_generations(&remote, 2).await;
        let second = remote
            .senders
            .lock()
            .expect("retain remote senders poisoned")[1]
            .clone();
        second
            .send(Ok(
                crate::units::u004b::types::TerminalRetentionFrame::Retained,
            ))
            .await
            .expect("replacement retain acknowledgement");
        timeout(Duration::from_secs(1), hold.ready(&cancellation))
            .await
            .expect("replacement ready timed out")
            .expect("replacement ready failed");
        hold.dispose().await;
    }
}
