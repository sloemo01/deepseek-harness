//! One PTY, a bounded terminal emulator, and its detachable followers.
//!
//! Process lifetime is independent of follower and component lifetimes. Operations that write, resize, publish
//! baselines or apply output share one asynchronous mutex exactly as the TypeScript promise chain ordered them.

use super::retention::{RetentionFuture, TerminalRetention, TerminalRetentionPolicy};
use super::screen::{TerminalEmulator, TerminalScreenMark as EmulatorMark};
use super::signal::{CancelToken, Cancelled};
use super::stream::{TerminalFollower, TerminalFollowerError};
use super::types::{
    RemoteError, RemoteUplinkWindow, SubprocessOutcome, SubprocessTerminalActivity,
    SubprocessTerminalActivityState, SubprocessTerminalForeground, SubprocessTerminalSignal,
    TerminalControlRefusal, TerminalFrame, TerminalInput, TerminalParty, TerminalProcessState,
    TerminalScreenMarkLines, TerminalScreenPage, TerminalScreenRequest, WebTerminalInfo,
};
use dsh_prelude::tokio::sync::{Mutex as AsyncMutex, Notify, mpsc, watch};
use dsh_prelude::tokio::task::JoinHandle;
use std::collections::HashMap;
use std::error::Error;
use std::fmt::{Display, Formatter};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Process primitive supplied by the subprocess execution environment.
///
/// `read_output` is the single-consumer ordered byte stream. It ends after queued output when the terminal exits.
#[dsh_prelude::async_trait]
pub trait BrowserTerminalProcess: Send + Sync {
    fn pid(&self) -> u32;
    async fn read_output(&self) -> Result<Option<Vec<u8>>, String>;
    async fn wait_done(&self) -> Result<SubprocessOutcome, String>;
    async fn write(&self, data: &str) -> Result<(), String>;
    async fn resize(&self, cols: usize, rows: usize) -> Result<(), String>;
    async fn inspect_activity(&self) -> Result<SubprocessTerminalActivity, String>;
    async fn inspect_foreground(&self) -> Result<Option<SubprocessTerminalForeground>, String>;
    async fn signal_foreground(&self, signal: SubprocessTerminalSignal) -> Result<u32, String>;
    async fn terminate(&self) -> Result<(), String>;
}

pub type ReleaseCallback = Arc<dyn Fn() -> RetentionFuture<()> + Send + Sync>;

/// Input byte and dimension limits applied at the Remote boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TerminalInputLimits {
    pub max_input_bytes: usize,
    pub max_cols: usize,
    pub max_rows: usize,
}

/// Refused agent terminal operation; the terminal and its other attachments are unchanged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentTerminalError {
    pub code: AgentTerminalErrorCode,
    pub message: String,
}

impl AgentTerminalError {
    pub fn new(code: AgentTerminalErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

/// Why an agent operation on a terminal was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AgentTerminalErrorCode {
    UserControl,
    NotRunning,
    Unavailable,
}

impl Display for AgentTerminalError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for AgentTerminalError {}

struct TerminalMutableState {
    info: WebTerminalInfo,
    screen: TerminalEmulator,
    screen_disposed: bool,
    exited: bool,
    closing: bool,
    closed: bool,
    followers: HashMap<u64, TerminalFollower>,
    controller: Option<u64>,
}

/// Process, emulator, output followers and retention owner for one browser terminal.
pub struct BrowserTerminal {
    handle: Arc<dyn BrowserTerminalProcess>,
    state: Arc<Mutex<TerminalMutableState>>,
    operations: AsyncMutex<()>,
    sequence: AtomicU64,
    next_follower: AtomicU64,
    revision: AtomicU64,
    revision_notify: Notify,
    max_buffered_bytes: usize,
    release: ReleaseCallback,
    retention: Mutex<Option<Arc<TerminalRetention>>>,
    outcome: watch::Receiver<Option<Result<SubprocessOutcome, String>>>,
    consume_task: Mutex<Option<JoinHandle<()>>>,
    state_listener: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    closing_lock: AsyncMutex<()>,
}

impl BrowserTerminal {
    /// Start output drainage immediately, as the TypeScript constructor does. Allocation commit is still explicit:
    /// `monitor` may only be called after the owner has committed this terminal identity.
    pub fn start(
        handle: Arc<dyn BrowserTerminalProcess>,
        info: WebTerminalInfo,
        scrollback: usize,
        max_buffered_bytes: usize,
        release: Option<ReleaseCallback>,
    ) -> Arc<Self> {
        let screen = TerminalEmulator::new(info.cols, info.rows, scrollback);
        let (outcome_sender, outcome) = watch::channel(None);
        let terminal = Arc::new(Self {
            handle: Arc::clone(&handle),
            state: Arc::new(Mutex::new(TerminalMutableState {
                info,
                screen,
                screen_disposed: false,
                exited: false,
                closing: false,
                closed: false,
                followers: HashMap::new(),
                controller: None,
            })),
            operations: AsyncMutex::new(()),
            sequence: AtomicU64::new(0),
            next_follower: AtomicU64::new(1),
            revision: AtomicU64::new(0),
            revision_notify: Notify::new(),
            max_buffered_bytes,
            release: release.unwrap_or_else(|| Arc::new(|| Box::pin(async {}))),
            retention: Mutex::new(None),
            outcome,
            consume_task: Mutex::new(None),
            state_listener: Mutex::new(None),
            closing_lock: AsyncMutex::new(()),
        });

        let done_handle = Arc::clone(&handle);
        let done_state = Arc::clone(&terminal.state);
        dsh_prelude::tokio::spawn(async move {
            let result = done_handle.wait_done().await;
            done_state
                .lock()
                .expect("browser terminal state poisoned")
                .exited = true;
            let _ = outcome_sender.send(Some(result));
        });

        let consumer = Arc::clone(&terminal);
        let task = dsh_prelude::tokio::spawn(async move { consumer.consume_output().await });
        *terminal
            .consume_task
            .lock()
            .expect("browser terminal consume task poisoned") = Some(task);
        terminal
    }

    /// Start retention monitoring after this allocation is committed to its Session owner.
    pub fn monitor(
        self: &Arc<Self>,
        policy: TerminalRetentionPolicy,
        closing: Arc<dyn Fn() + Send + Sync>,
        closed: Arc<dyn Fn() + Send + Sync>,
        failed: Arc<dyn Fn(String) + Send + Sync>,
    ) {
        let handle = Arc::clone(&self.handle);
        let inspect: super::retention::InspectCallback = Arc::new(move || {
            let handle = Arc::clone(&handle);
            Box::pin(async move { handle.inspect_activity().await })
        });
        let terminal = Arc::clone(self);
        let terminate: super::retention::TerminateCallback = Arc::new(move || {
            let terminal = Arc::clone(&terminal);
            let closing = Arc::clone(&closing);
            let closed = Arc::clone(&closed);
            Box::pin(async move {
                closing();
                let result = terminal.close_process().await;
                if result.is_ok() {
                    closed();
                }
                result
            })
        });
        let retention = TerminalRetention::start(policy, inspect, terminate, failed);
        *self
            .retention
            .lock()
            .expect("browser terminal retention poisoned") = Some(retention);
    }

    /// Retain this committed process independently of output attachment.
    pub fn retain(
        self: &Arc<Self>,
        cancellation: CancelToken,
    ) -> Result<super::retention::TerminalRetentionHold, super::retention::RetainError> {
        let retention = self
            .retention
            .lock()
            .expect("browser terminal retention poisoned")
            .clone();
        let Some(retention) = retention else {
            return Err(super::retention::RetainError::Unavailable(
                RemoteError::terminal_unavailable("Terminal has not been committed"),
            ));
        };
        retention.retain(cancellation)
    }

    /// Attach with exclusive input control; older attachments keep receiving output.
    ///
    /// Rust integration supplies the decoded uplink as an ordered channel. Returning the receiver or aborting the
    /// token interrupts pending reads exactly like returning the TypeScript async iterator.
    pub async fn attach(
        self: &Arc<Self>,
        input: mpsc::Receiver<TerminalInput>,
        limits: TerminalInputLimits,
        cancellation: CancelToken,
        input_window: Option<RemoteUplinkWindow>,
    ) -> Result<TerminalAttachment, Cancelled> {
        cancellation.throw_if_aborted()?;
        let follower = TerminalFollower::new(self.max_buffered_bytes);
        let id = self.next_follower.fetch_add(1, Ordering::Relaxed);
        let baseline = {
            let _operation = self.operations.lock().await;
            cancellation.throw_if_aborted()?;
            let mut state = self.state.lock().expect("browser terminal state poisoned");
            state.controller = Some(id);
            let writable = writable_locked(&state, id);
            let snapshot = TerminalFrame::Snapshot {
                sequence: self.sequence.load(Ordering::SeqCst),
                screen: state.screen.serialize(),
                info: state.info.clone(),
                writable,
                encoded_screen: None,
                styled_screen: None,
                input_window,
            };
            state.followers.insert(id, follower.clone());
            drop(state);
            self.broadcast_state();
            snapshot
        };
        let input_task =
            self.spawn_input(input, id, follower.clone(), limits, cancellation.clone());
        Ok(TerminalAttachment {
            terminal: Arc::clone(self),
            id,
            follower,
            baseline: Mutex::new(Some(baseline)),
            cancellation,
            input_task: Mutex::new(Some(input_task)),
            detached: Mutex::new(false),
        })
    }

    fn spawn_input(
        self: &Arc<Self>,
        mut input: mpsc::Receiver<TerminalInput>,
        follower_id: u64,
        follower: TerminalFollower,
        limits: TerminalInputLimits,
        cancellation: CancelToken,
    ) -> JoinHandle<()> {
        let terminal = Arc::clone(self);
        dsh_prelude::tokio::spawn(async move {
            let mut expected = 1u64;
            loop {
                let command = dsh_prelude::tokio::select! {
                    command = input.recv() => command,
                    _ = cancellation.cancelled() => None,
                };
                let Some(command) = command else { break };
                if cancellation.is_aborted() || !follower.active() {
                    break;
                }
                if command.sequence() != expected {
                    follower.fail(TerminalFollowerError(
                        "Terminal input sequence has a gap".into(),
                    ));
                    break;
                }
                let sequence = expected;
                expected += 1;
                match terminal
                    .apply_input(command, follower_id, limits, &cancellation)
                    .await
                {
                    Ok(()) => follower.push(TerminalFrame::Ack {
                        sequence,
                        refusal: None,
                    }),
                    Err(InputFailure::Refusal(refusal)) => {
                        follower.push(TerminalFrame::Ack {
                            sequence,
                            refusal: Some(refusal),
                        });
                    }
                    Err(InputFailure::Failed(message)) => {
                        follower.fail(TerminalFollowerError(message));
                        break;
                    }
                    Err(InputFailure::Cancelled(_)) => break,
                }
            }
        })
    }

    async fn apply_input(
        &self,
        command: TerminalInput,
        follower_id: u64,
        limits: TerminalInputLimits,
        cancellation: &CancelToken,
    ) -> Result<(), InputFailure> {
        let _operation = self.operations.lock().await;
        cancellation
            .throw_if_aborted()
            .map_err(InputFailure::Cancelled)?;
        self.require_controller(follower_id)?;
        match command {
            TerminalInput::Write { data, typed, .. } => {
                if data.len() > limits.max_input_bytes {
                    return Err(InputFailure::Failed(
                        "Terminal input exceeds the configured limit".into(),
                    ));
                }
                if typed == Some(true) {
                    let mut state = self.state.lock().expect("browser terminal state poisoned");
                    if state.info.control == TerminalParty::Agent {
                        state.info.control = TerminalParty::User;
                        drop(state);
                        self.broadcast_state();
                    }
                }
                if let Some(retention) = self
                    .retention
                    .lock()
                    .expect("browser terminal retention poisoned")
                    .as_ref()
                {
                    retention.invalidate();
                }
                self.handle
                    .write(&data)
                    .await
                    .map_err(InputFailure::Failed)?;
            }
            TerminalInput::Resize { cols, rows, .. } => {
                if cols < 2 || cols > limits.max_cols || rows < 1 || rows > limits.max_rows {
                    return Err(InputFailure::Failed(
                        "Terminal dimensions exceed the configured limits".into(),
                    ));
                }
                self.handle
                    .resize(cols, rows)
                    .await
                    .map_err(InputFailure::Failed)?;
                {
                    let mut state = self.state.lock().expect("browser terminal state poisoned");
                    state.screen.resize(cols, rows);
                    state.info.cols = cols;
                    state.info.rows = rows;
                }
                self.broadcast_state();
            }
        }
        Ok(())
    }

    fn require_controller(&self, follower_id: u64) -> Result<(), InputFailure> {
        let state = self.state.lock().expect("browser terminal state poisoned");
        if state.exited || state.closing || state.info.state != TerminalProcessState::Running {
            return Err(InputFailure::Refusal(TerminalControlRefusal::NotRunning));
        }
        if state.controller != Some(follower_id)
            || !state
                .followers
                .get(&follower_id)
                .is_some_and(TerminalFollower::active)
        {
            return Err(InputFailure::Refusal(TerminalControlRefusal::ReadOnly));
        }
        Ok(())
    }

    fn writable(&self, follower_id: u64) -> bool {
        let state = self.state.lock().expect("browser terminal state poisoned");
        writable_locked(&state, follower_id)
    }

    fn broadcast_state(&self) {
        let state = self.state.lock().expect("browser terminal state poisoned");
        for (id, follower) in &state.followers {
            follower.push(TerminalFrame::State {
                info: state.info.clone(),
                writable: writable_locked(&state, *id),
            });
        }
        drop(state);
        self.advance();
        if let Some(listener) = self
            .state_listener
            .lock()
            .expect("browser terminal listener poisoned")
            .as_ref()
        {
            listener();
        }
    }

    fn broadcast(&self, frame: TerminalFrame) {
        let state = self.state.lock().expect("browser terminal state poisoned");
        for follower in state.followers.values() {
            follower.push(frame.clone());
        }
    }

    /// Set the one listener that reports published state changes to the owner's roster; a later call replaces it.
    pub fn set_state_listener(&self, listener: Arc<dyn Fn() + Send + Sync>) {
        *self
            .state_listener
            .lock()
            .expect("browser terminal listener poisoned") = Some(listener);
    }

    /// Observe shell lifecycle without interpreting output.
    pub async fn inspect_activity(&self) -> SubprocessTerminalActivityState {
        self.handle
            .inspect_activity()
            .await
            .map(|activity| activity.state)
            .unwrap_or(SubprocessTerminalActivityState::Unknown)
    }

    pub fn pid(&self) -> u32 {
        self.handle.pid()
    }

    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::SeqCst)
    }

    /// Wait until output or state changes after a known revision.
    pub async fn changed(&self, after: u64, cancellation: &CancelToken) -> Result<u64, Cancelled> {
        loop {
            let revision = self.revision();
            if revision > after {
                return Ok(revision);
            }
            cancellation.throw_if_aborted()?;
            let notified = self.revision_notify.notified();
            dsh_prelude::tokio::select! {
                _ = notified => {}
                _ = cancellation.cancelled() => cancellation.throw_if_aborted()?,
            }
        }
    }

    fn advance(&self) {
        self.revision.fetch_add(1, Ordering::SeqCst);
        self.revision_notify.notify_waiters();
    }

    /// Write agent input in order with browser input and output.
    pub async fn agent_write(&self, data: &str) -> Result<(), AgentTerminalError> {
        let _operation = self.operations.lock().await;
        self.require_agent_control()?;
        if let Some(retention) = self
            .retention
            .lock()
            .expect("browser terminal retention poisoned")
            .as_ref()
        {
            retention.invalidate();
        }
        self.handle.write(data).await.map_err(|message| {
            AgentTerminalError::new(AgentTerminalErrorCode::Unavailable, message)
        })
    }

    /// Deliver a signal to the foreground process group on the agent's behalf.
    pub async fn agent_signal(
        &self,
        signal: SubprocessTerminalSignal,
    ) -> Result<u32, AgentTerminalError> {
        let _operation = self.operations.lock().await;
        self.require_agent_control()?;
        if let Some(retention) = self
            .retention
            .lock()
            .expect("browser terminal retention poisoned")
            .as_ref()
        {
            retention.invalidate();
        }
        self.handle
            .signal_foreground(signal)
            .await
            .map_err(|message| {
                AgentTerminalError::new(AgentTerminalErrorCode::Unavailable, message)
            })
    }

    /// Inspect the foreground process group without changing input control.
    pub async fn inspect_foreground(&self) -> Result<Option<SubprocessTerminalForeground>, String> {
        self.handle.inspect_foreground().await
    }

    /// Wait until output received before the call, and input queued before it, are applied.
    pub async fn drain(&self) {
        let _operation = self.operations.lock().await;
    }

    /// Render a newest-relative page of the screen as applied so far.
    pub fn read_screen(
        &self,
        request: TerminalScreenRequest,
    ) -> Result<TerminalScreenPage, AgentTerminalError> {
        let state = self.state.lock().expect("browser terminal state poisoned");
        self.require_screen_locked(&state)?;
        Ok(state.screen.read_page(request))
    }

    /// Mark the start of the cursor's logical line on the screen as applied so far.
    pub fn mark_screen(&self) -> Result<TerminalScreenMark, AgentTerminalError> {
        let state = self.state.lock().expect("browser terminal state poisoned");
        self.require_screen_locked(&state)?;
        Ok(TerminalScreenMark {
            terminal_state: Arc::clone(&self.state),
            mark: state.screen.mark(),
        })
    }

    fn require_agent_control(&self) -> Result<(), AgentTerminalError> {
        let state = self.state.lock().expect("browser terminal state poisoned");
        if state.exited || state.closing || state.info.state != TerminalProcessState::Running {
            return Err(AgentTerminalError::new(
                AgentTerminalErrorCode::NotRunning,
                "The terminal is not running",
            ));
        }
        if state.info.control != TerminalParty::Agent {
            return Err(AgentTerminalError::new(
                AgentTerminalErrorCode::UserControl,
                "The user has taken over this terminal",
            ));
        }
        Ok(())
    }

    pub fn screen_released(&self) -> bool {
        self.state
            .lock()
            .expect("browser terminal state poisoned")
            .screen_disposed
    }

    fn require_screen_locked(
        &self,
        state: &TerminalMutableState,
    ) -> Result<(), AgentTerminalError> {
        if state.screen_disposed {
            return Err(AgentTerminalError::new(
                AgentTerminalErrorCode::Unavailable,
                "The terminal was closed",
            ));
        }
        Ok(())
    }

    /// Publish a display name to every attached view.
    pub fn rename(&self, title: impl Into<String>) {
        {
            let mut state = self.state.lock().expect("browser terminal state poisoned");
            state.info.title = title.into();
        }
        self.broadcast_state();
    }

    pub fn info(&self) -> WebTerminalInfo {
        self.state
            .lock()
            .expect("browser terminal state poisoned")
            .info
            .clone()
    }

    /// Terminate the complete provider-owned process range before releasing its screen.
    pub async fn close(self: &Arc<Self>) -> Result<(), String> {
        let retention = self
            .retention
            .lock()
            .expect("browser terminal retention poisoned")
            .clone();
        if let Some(retention) = retention {
            retention.close().await
        } else {
            self.close_process().await
        }
    }

    /// Stop unattended cleanup scheduling and await final process cleanup.
    pub async fn dispose(self: &Arc<Self>) -> Result<(), String> {
        let retention = self
            .retention
            .lock()
            .expect("browser terminal retention poisoned")
            .clone();
        if let Some(retention) = retention {
            retention.dispose().await
        } else {
            self.close_process().await
        }
    }

    /// Provider cleanup without delegating through retention; retention's terminate callback uses this private path.
    pub async fn close_process(self: &Arc<Self>) -> Result<(), String> {
        let _closing = self.closing_lock.lock().await;
        {
            let mut state = self.state.lock().expect("browser terminal state poisoned");
            if state.closed {
                return Ok(());
            }
            state.closing = true;
        }
        if let Err(error) = self.handle.terminate().await {
            // Failure remains retryable: the terminal is no longer closing in the oracle until a later close call
            // re-enters provider termination, while the published process and screen remain unchanged.
            self.state
                .lock()
                .expect("browser terminal state poisoned")
                .closing = false;
            return Err(error);
        }
        let consume_task = self
            .consume_task
            .lock()
            .expect("browser terminal consume task poisoned")
            .take();
        if let Some(task) = consume_task {
            let _ = task.await;
        }
        (self.release)().await;
        let followers = {
            let mut state = self.state.lock().expect("browser terminal state poisoned");
            state.closed = true;
            state.screen_disposed = true;
            state
                .followers
                .drain()
                .map(|(_, follower)| follower)
                .collect::<Vec<_>>()
        };
        for follower in followers {
            follower.finish();
        }
        Ok(())
    }

    async fn consume_output(self: Arc<Self>) {
        let mut decoder = Utf8StreamDecoder::default();
        loop {
            match self.handle.read_output().await {
                Ok(Some(bytes)) => {
                    let data = decoder.push(&bytes, false);
                    self.output(data).await;
                }
                Ok(None) => {
                    let tail = decoder.push(&[], true);
                    self.output(tail).await;
                    break;
                }
                Err(error) => {
                    self.publish_terminal_failure(error);
                    return;
                }
            }
        }
        let result = loop {
            if let Some(result) = self.outcome.borrow().clone() {
                break result;
            }
            let mut outcome = self.outcome.clone();
            if outcome.changed().await.is_err() {
                break Err("Terminal outcome publisher ended".into());
            }
        };
        match result {
            Ok(outcome) => {
                let mut state = self.state.lock().expect("browser terminal state poisoned");
                state.info.state = TerminalProcessState::Exited;
                state.info.exit_code = outcome.exit_code;
            }
            Err(error) => {
                let mut state = self.state.lock().expect("browser terminal state poisoned");
                state.info.state = TerminalProcessState::Failed;
                state.info.error = Some(error);
            }
        }
        self.broadcast_state();
    }

    fn publish_terminal_failure(&self, error: String) {
        {
            let mut state = self.state.lock().expect("browser terminal state poisoned");
            state.info.state = TerminalProcessState::Failed;
            state.info.error = Some(error);
        }
        self.broadcast_state();
    }

    async fn output(&self, data: String) {
        if data.is_empty() {
            return;
        }
        let _operation = self.operations.lock().await;
        {
            let mut state = self.state.lock().expect("browser terminal state poisoned");
            if !state.screen_disposed {
                state.screen.write(&data);
            }
        }
        let sequence = self.sequence.fetch_add(1, Ordering::SeqCst) + 1;
        self.broadcast(TerminalFrame::Output { sequence, data });
        self.advance();
    }
}

fn writable_locked(state: &TerminalMutableState, follower_id: u64) -> bool {
    !state.exited
        && !state.closing
        && state.info.state == TerminalProcessState::Running
        && state.controller == Some(follower_id)
}

enum InputFailure {
    Refusal(TerminalControlRefusal),
    Failed(String),
    Cancelled(Cancelled),
}

/// One output/input attachment. Its process remains alive when this value detaches or is dropped.
pub struct TerminalAttachment {
    terminal: Arc<BrowserTerminal>,
    id: u64,
    follower: TerminalFollower,
    baseline: Mutex<Option<TerminalFrame>>,
    cancellation: CancelToken,
    input_task: Mutex<Option<JoinHandle<()>>>,
    detached: Mutex<bool>,
}

impl TerminalAttachment {
    /// Receive the baseline first, then ordered follower frames.
    pub async fn next(&self) -> Result<Option<TerminalFrame>, TerminalFollowerError> {
        if let Some(frame) = self
            .baseline
            .lock()
            .expect("terminal attachment baseline poisoned")
            .take()
        {
            return Ok(Some(frame));
        }
        self.follower.next(&self.cancellation).await
    }

    /// Detach output and input without terminating the process, joining the in-flight input operation first.
    pub async fn detach(&self) {
        {
            let mut detached = self
                .detached
                .lock()
                .expect("terminal attachment state poisoned");
            if *detached {
                return;
            }
            *detached = true;
        }
        self.cancellation.abort("Terminal attachment detached");
        self.follower.close();
        {
            let mut state = self
                .terminal
                .state
                .lock()
                .expect("browser terminal state poisoned");
            state.followers.remove(&self.id);
            if state.controller == Some(self.id) {
                state.controller = None;
                drop(state);
                self.terminal.broadcast_state();
            }
        }
        if let Some(task) = self
            .input_task
            .lock()
            .expect("terminal attachment input task poisoned")
            .take()
        {
            let _ = task.await;
        }
    }

    pub fn writable(&self) -> bool {
        self.terminal.writable(self.id)
    }

    pub fn follower(&self) -> TerminalFollower {
        self.follower.clone()
    }
}

impl Drop for TerminalAttachment {
    fn drop(&mut self) {
        self.cancellation.abort("Terminal attachment dropped");
        self.follower.close();
        let mut state = self
            .terminal
            .state
            .lock()
            .expect("browser terminal state poisoned");
        state.followers.remove(&self.id);
        if state.controller == Some(self.id) {
            state.controller = None;
        }
    }
}

/// A live emulator marker tied to terminal screen-release validation.
pub struct TerminalScreenMark {
    terminal_state: Arc<Mutex<TerminalMutableState>>,
    mark: EmulatorMark,
}

impl TerminalScreenMark {
    pub fn lines(&mut self) -> Result<TerminalScreenMarkLines, AgentTerminalError> {
        let mut state = self
            .terminal_state
            .lock()
            .expect("browser terminal state poisoned");
        if state.screen_disposed {
            return Err(AgentTerminalError::new(
                AgentTerminalErrorCode::Unavailable,
                "The terminal was closed",
            ));
        }
        Ok(state.screen.mark_lines(&mut self.mark))
    }

    pub fn dispose(&mut self) {
        self.mark.dispose();
    }
}

/// Incremental UTF-8 decoder preserving a leading BOM and replacing malformed/incomplete tails with U+FFFD.
#[derive(Default)]
struct Utf8StreamDecoder {
    pending: Vec<u8>,
}

impl Utf8StreamDecoder {
    fn push(&mut self, bytes: &[u8], eof: bool) -> String {
        self.pending.extend_from_slice(bytes);
        let mut output = String::new();
        loop {
            match std::str::from_utf8(&self.pending) {
                Ok(valid) => {
                    output.push_str(valid);
                    self.pending.clear();
                    break;
                }
                Err(error) if error.error_len().is_none() && !eof => {
                    let valid_up_to = error.valid_up_to();
                    output.push_str(
                        std::str::from_utf8(&self.pending[..valid_up_to]).expect("valid prefix"),
                    );
                    self.pending.drain(..valid_up_to);
                    break;
                }
                Err(error) => {
                    let valid_up_to = error.valid_up_to();
                    output.push_str(
                        std::str::from_utf8(&self.pending[..valid_up_to]).expect("valid prefix"),
                    );
                    output.push('\u{fffd}');
                    let invalid = valid_up_to
                        + error
                            .error_len()
                            .unwrap_or(self.pending.len() - valid_up_to);
                    self.pending.drain(..invalid.min(self.pending.len()));
                }
            }
            if self.pending.is_empty() {
                break;
            }
        }
        output
    }
}
