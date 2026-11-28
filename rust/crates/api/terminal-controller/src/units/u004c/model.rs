//! React-free terminal state and reconnecting Remote-stream ownership.

use super::inventory::TerminalInventory;
use super::reconnect::{is_carrier_failure, wait_for_replacement};
use super::remote::{TerminalAttachmentStream, TerminalRemote};
use super::remote::{TerminalAttachmentStream, TerminalRemote, is_carrier_failure};
use super::shell_preference::{preferred_shell, remember_shell};
use super::storage::KeyValueStorage;
use super::store::SnapshotStore;
use crate::units::u004b::signal::CancelToken;
use crate::units::u004b::types::{
    RemoteUplinkWindow, SessionId, TerminalCreateRequest, TerminalEnvironment, TerminalFrame,
    TerminalInput, TerminalProcessState, WebTerminalId, WebTerminalInfo,
};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::tokio::sync::Notify;
use dsh_prelude::tokio::task::JoinHandle;
use std::collections::{BTreeMap, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

/// Product error identifiers translated by the terminal UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub enum TerminalViewIssue {
    MissingTerminal,
    InputFull,
    AttachmentEnded,
    InvalidOutput,
    TerminalLimit,
}

/// Waits for the shared window hold to be acknowledged before output attachment.
pub type TerminalRetain = Arc<
    dyn Fn(CancelToken) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>> + Send + Sync,
>;

/// One screen write awaiting the emulator's callback.
#[derive(Clone, Debug, PartialEq)]
pub struct TerminalRenderFrame {
    pub revision: u64,
    pub frame: TerminalFrame,
}

/// Observable phase of one sidebar occurrence.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum TerminalViewPhase {
    #[default]
    Idle,
    Loading,
    Creating,
    Connecting,
    Connected,
    Disconnected,
    Closing,
    Closed,
    Failed,
}

/// Observable state of one sidebar occurrence.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TerminalViewState {
    pub phase: TerminalViewPhase,
    pub environment: Option<TerminalEnvironment>,
    pub title: Option<String>,
    pub info: Option<WebTerminalInfo>,
    pub writable: bool,
    pub render: Option<TerminalRenderFrame>,
    pub error: Option<String>,
    pub issue: Option<TerminalViewIssue>,
}

#[derive(Clone, Copy, Debug, Default)]
struct InputCost {
    input_bytes: usize,
    frame_bytes: usize,
}

#[derive(Default)]
struct InputAccounting {
    sequence: u64,
    acknowledged: u64,
    pending: BTreeMap<u64, InputCost>,
    queued: VecDeque<(TerminalInput, InputCost)>,
    window: Option<RemoteUplinkWindow>,
    bytes: usize,
    buffered_bytes: usize,
    in_flight_bytes: usize,
}

struct ActiveAttachment {
    stream: Arc<TerminalAttachmentStream>,
    cancellation: CancelToken,
    accounting: Mutex<InputAccounting>,
}

enum AttachmentOutcome {
    Ended,
    Carrier,
    Failed(String),
    Invalidated,
}

/// A view survives UI unmount; its process only ends on explicit close.
pub struct TerminalView {
    pub state: SnapshotStore<TerminalViewState>,
    session_id: SessionId,
    remote: Arc<dyn TerminalRemote>,
    inventory: Arc<TerminalInventory>,
    storage: Arc<dyn KeyValueStorage>,
    pub id: WebTerminalId,
    create_when_missing: Mutex<bool>,
    shell_path: Option<String>,
    retain: TerminalRetain,
    lifetime: CancelToken,
    mounted: Mutex<bool>,
    connection: Mutex<Option<CancelToken>>,
    connector: Mutex<Option<JoinHandle<()>>>,
    attachment: Mutex<Option<Arc<ActiveAttachment>>>,
    pending_render: Mutex<Option<u64>>,
    render_acknowledged: Notify,
    revision: Mutex<u64>,
    operation_lock: dsh_prelude::tokio::sync::Mutex<()>,
    close_lock: dsh_prelude::tokio::sync::Mutex<()>,
    runtime: dsh_prelude::tokio::runtime::Handle,
}

impl TerminalView {
    pub fn new(
        session_id: SessionId,
        remote: Arc<dyn TerminalRemote>,
        inventory: Arc<TerminalInventory>,
        storage: Arc<dyn KeyValueStorage>,
        id: WebTerminalId,
        create_when_missing: bool,
        shell_path: Option<String>,
        retain: TerminalRetain,
    ) -> Arc<Self> {
        Arc::new(Self {
            state: SnapshotStore::new(TerminalViewState::default()),
            session_id,
            remote,
            inventory,
            storage,
            id,
            create_when_missing: Mutex::new(create_when_missing),
            shell_path,
            retain,
            lifetime: CancelToken::new(),
            mounted: Mutex::new(false),
            connection: Mutex::new(None),
            connector: Mutex::new(None),
            attachment: Mutex::new(None),
            pending_render: Mutex::new(None),
            render_acknowledged: Notify::new(),
            revision: Mutex::new(0),
            operation_lock: dsh_prelude::tokio::sync::Mutex::new(()),
            close_lock: dsh_prelude::tokio::sync::Mutex::new(()),
            runtime: dsh_prelude::tokio::runtime::Handle::current(),
        })
    }

    /// Attach the UI lifetime, starting the chosen shell or reconnecting the saved process.
    pub fn mount(self: &Arc<Self>) -> Box<dyn FnOnce() + Send + 'static> {
        *self.mounted.lock().expect("terminal view mounted poisoned") = true;
        let state = self.state.get_snapshot();
        if state.phase == TerminalViewPhase::Idle {
            let view = Arc::clone(self);
            self.runtime.spawn(async move {
                let _ = view.refresh().await;
            });
        } else if state.info.is_some()
            && !matches!(
                state.phase,
                TerminalViewPhase::Failed | TerminalViewPhase::Closed
            )
        {
            self.connect();
        }
        let view = Arc::clone(self);
        Box::new(move || {
            *view.mounted.lock().expect("terminal view mounted poisoned") = false;
            view.detach();
        })
    }

    /// Start or explicitly retry this tab, sharing Session discovery with other views.
    pub async fn refresh(self: &Arc<Self>) -> Result<(), String> {
        let _operation = self.operation_lock.lock().await;
        if self.lifetime.is_aborted()
            || self.state.get_snapshot().phase == TerminalViewPhase::Closing
        {
            return Ok(());
        }
        self.patch(TerminalViewState {
            phase: TerminalViewPhase::Loading,
            error: None,
            issue: None,
            ..self.state.get_snapshot()
        });
        let environment = self
            .remote
            .environment(&self.session_id, &self.lifetime)
            .await;
        let environment = match environment {
            Ok(environment) => environment,
            Err(error) => {
                self.fail(&error);
                return Err(error);
            }
        };
        if self.stopped() {
            return Ok(());
        }
        self.patch(TerminalViewState {
            environment: Some(environment.clone()),
            ..self.state.get_snapshot()
        });

        let create = *self
            .create_when_missing
            .lock()
            .expect("terminal view creation poisoned");
        if !create {
            match self.inventory.read(false).await {
                Ok(available) => {
                    if let Some(info) = available.get(&self.id).cloned() {
                        self.adopt(info);
                        return Ok(());
                    }
                    self.fail_issue(TerminalViewIssue::MissingTerminal, "missingTerminal");
                    return Err("missingTerminal".into());
                }
                Err(error) => {
                    self.fail(&error);
                    return Err(error);
                }
            }
        }

        let mut path = self.shell_path.clone();
        if path.is_none() {
            let shells = match self.remote.shells(&self.session_id, &self.lifetime).await {
                Ok(shells) => shells,
                Err(error) => {
                    self.fail(&error);
                    return Err(error);
                }
            };
            let previous = preferred_shell(self.storage.as_ref());
            path = shells
                .iter()
                .find(|shell| Some(&shell.path) == previous.as_ref())
                .or_else(|| shells.first())
                .map(|shell| shell.path.clone());
        }
        if self.stopped() {
            return Ok(());
        }
        if let Some(path) = path.as_ref() {
            remember_shell(self.storage.as_ref(), path);
        }
        self.create(environment, path).await
    }

    async fn create(
        self: &Arc<Self>,
        environment: TerminalEnvironment,
        shell_path: Option<String>,
    ) -> Result<(), String> {
        self.patch(TerminalViewState {
            phase: TerminalViewPhase::Creating,
            error: None,
            issue: None,
            ..self.state.get_snapshot()
        });
        let request = TerminalCreateRequest {
            id: self.id.clone(),
            shell_path,
            cols: 80.min(environment.max_cols),
            rows: 24.min(environment.max_rows),
        };
        match self
            .remote
            .create(&self.session_id, request, &self.lifetime)
            .await
        {
            Ok(info) => {
                if !self.lifetime.is_aborted() {
                    self.inventory.update(info.clone());
                    self.adopt(info);
                }
                Ok(())
            }
            Err(error) => {
                self.fail(&error);
                Err(error)
            }
        }
    }

    fn adopt(self: &Arc<Self>, info: WebTerminalInfo) {
        *self
            .create_when_missing
            .lock()
            .expect("terminal view creation poisoned") = false;
        self.patch(TerminalViewState {
            title: Some(info.title.clone()),
            info: Some(info),
            ..self.state.get_snapshot()
        });
        if !*self.mounted.lock().expect("terminal view mounted poisoned") || self.stopped() {
            return;
        }
        let retain = Arc::clone(&self.retain);
        let cancellation = self.lifetime.clone();
        let view = Arc::clone(self);
        self.runtime.spawn(async move {
            match retain(cancellation).await {
                Ok(()) => {
                    if *view.mounted.lock().expect("terminal view mounted poisoned")
                        && !view.stopped()
                    {
                        view.connect();
                    }
                }
                Err(error) => {
                    if !view.stopped() {
                        view.fail(&error);
                    }
                }
            }
        });
    }

    /// Reattach with a fresh screen and regain input control.
    pub fn connect(self: &Arc<Self>) {
        let state = self.state.get_snapshot();
        let Some(info) = state.info.clone() else {
            return;
        };
        if !*self.mounted.lock().expect("terminal view mounted poisoned") || self.stopped() {
            return;
        }
        self.detach();
        let cancellation = CancelToken::new();
        *self
            .connection
            .lock()
            .expect("terminal view connection poisoned") = Some(cancellation.clone());
        self.patch(TerminalViewState {
            phase: TerminalViewPhase::Connecting,
            writable: false,
            error: None,
            issue: None,
            render: None,
            ..self.state.get_snapshot()
        });
        let view = Arc::clone(self);
        let attach_cancellation = cancellation.clone();
        let task = self.runtime.spawn(async move {
            view.supervise_attachment(info.id, attach_cancellation)
                .await;
        });
        *self
            .connector
            .lock()
            .expect("terminal view connector poisoned") = Some(task);
    }

    /// Own one logical attachment across physical carrier generations. Input is
    /// never replayed: every replacement receives a fresh accounting generation,
    /// and only output written after its snapshot can re-enter the emulator.
    async fn supervise_attachment(self: Arc<Self>, id: WebTerminalId, connection: CancelToken) {
        while !connection.is_aborted()
            && !self.stopped()
            && *self.mounted.lock().expect("terminal view mounted poisoned")
        {
            if let Err(error) = (self.retain)(connection.clone()).await {
                if connection.is_aborted() || self.stopped() {
                    return;
                }
                self.fail(&error);
                return;
            }
            if connection.is_aborted() || self.stopped() {
                return;
            }

            let physical = CancelToken::new();
            let bridge_physical = physical.clone();
            let bridge_connection = connection.clone();
            let bridge_lifetime = self.lifetime.clone();
            let bridge = self.runtime.spawn(async move {
                dsh_prelude::tokio::select! {
                    _ = bridge_connection.cancelled() => bridge_physical.abort("Terminal attachment detached"),
                    _ = bridge_lifetime.cancelled() => bridge_physical.abort("Terminal view disposed"),
                }
            });
            let stream = Arc::new(self.remote.attach(&self.session_id, &id, physical.clone()));
            let attachment = Arc::new(ActiveAttachment {
                stream,
                cancellation: physical,
                accounting: Mutex::new(InputAccounting::default()),
            });
            *self
                .attachment
                .lock()
                .expect("terminal view attachment poisoned") = Some(Arc::clone(&attachment));
            let outcome = if let Some(receiver) = attachment.stream.take_receiver() {
                self.clone()
                    .consume(receiver, Arc::clone(&attachment))
                    .await
            } else {
                AttachmentOutcome::Ended
            };
            attachment
                .cancellation
                .abort("Terminal attachment generation ended");
            bridge.abort();
            {
                let mut current = self
                    .attachment
                    .lock()
                    .expect("terminal view attachment poisoned");
                if current
                    .as_ref()
                    .is_some_and(|active| Arc::ptr_eq(active, &attachment))
                {
                    current.take();
                }
            }
            if connection.is_aborted()
                || self.stopped()
                || !*self.mounted.lock().expect("terminal view mounted poisoned")
            {
                return;
            }
            match outcome {
                AttachmentOutcome::Carrier => {
                    self.patch(TerminalViewState {
                        phase: TerminalViewPhase::Disconnected,
                        writable: false,
                        ..self.state.get_snapshot()
                    });
                    if !wait_for_replacement(&connection).await {
                        return;
                    }
                }
                AttachmentOutcome::Ended => {
                    if self
                        .state
                        .get_snapshot()
                        .info
                        .as_ref()
                        .is_some_and(|info| info.state == TerminalProcessState::Exited)
                    {
                        self.patch(TerminalViewState {
                            phase: TerminalViewPhase::Closed,
                            writable: false,
                            ..self.state.get_snapshot()
                        });
                    } else {
                        self.fail_issue(TerminalViewIssue::AttachmentEnded, "attachmentEnded");
                    }
                    return;
                }
                AttachmentOutcome::Failed(error) => {
                    self.fail(&error);
                    return;
                }
                AttachmentOutcome::Invalidated => return,
            }
        }
    }

    /// Release the next stream item after the emulator has parsed this frame.
    pub fn acknowledge(&self, revision: u64) {
        let mut pending = self
            .pending_render
            .lock()
            .expect("terminal view render poisoned");
        if *pending == Some(revision) {
            *pending = None;
            self.render_acknowledged.notify_one();
        }
    }

    /// Queue input within the raw UTF-8 and encoded-frame budgets, waiting for carrier capacity.
    pub fn write(&self, data: &str, typed: bool) {
        if data.is_empty() {
            return;
        }
        let Some(attachment) = self
            .attachment
            .lock()
            .expect("terminal view attachment poisoned")
            .clone()
        else {
            return;
        };
        if !self.state.get_snapshot().writable || attachment.cancellation.is_aborted() {
            return;
        }
        let bytes = data.len();
        let mut accounting = attachment
            .accounting
            .lock()
            .expect("terminal input accounting poisoned");
        if accounting.bytes + bytes
            > self
                .state
                .get_snapshot()
                .environment
                .as_ref()
                .map_or(0, |environment| environment.max_input_bytes)
        {
            drop(accounting);
            self.fail_input(TerminalViewIssue::InputFull, "inputFull");
            return;
        }
        let sequence = accounting.sequence + 1;
        let command = TerminalInput::Write {
            sequence,
            data: data.into(),
            typed: typed.then_some(true),
        };
        if !Self::send_or_queue(
            &mut accounting,
            command,
            bytes,
            self.state.get_snapshot().environment.as_ref(),
        ) {
            drop(accounting);
            self.fail_input(TerminalViewIssue::InputFull, "inputFull");
            return;
        }
        if let Err(error) = self.flush_input(&attachment, &mut accounting) {
            drop(accounting);
            self.fail(&error);
            self.detach();
        }
    }

    /// Resize only from the currently writable view, ordered with keyboard input.
    pub fn resize(&self, cols: usize, rows: usize) {
        let state = self.state.get_snapshot();
        let Some(info) = state.info.clone() else {
            return;
        };
        if info.cols == cols && info.rows == rows {
            return;
        }
        let Some(attachment) = self
            .attachment
            .lock()
            .expect("terminal view attachment poisoned")
            .clone()
        else {
            return;
        };
        if !state.writable || attachment.cancellation.is_aborted() {
            return;
        }
        let cols = cols.min(
            state
                .environment
                .as_ref()
                .map_or(cols, |environment| environment.max_cols),
        );
        let rows = rows.min(
            state
                .environment
                .as_ref()
                .map_or(rows, |environment| environment.max_rows),
        );
        let mut accounting = attachment
            .accounting
            .lock()
            .expect("terminal input accounting poisoned");
        let sequence = accounting.sequence + 1;
        let command = TerminalInput::Resize {
            sequence,
            cols,
            rows,
        };
        if !Self::send_or_queue(&mut accounting, command, 0, state.environment.as_ref()) {
            drop(accounting);
            self.fail_input(TerminalViewIssue::InputFull, "inputFull");
            return;
        }
        if let Err(error) = self.flush_input(&attachment, &mut accounting) {
            drop(accounting);
            self.fail(&error);
            self.detach();
        }
    }

    fn send_or_queue(
        accounting: &mut InputAccounting,
        command: TerminalInput,
        input_bytes: usize,
        environment: Option<&TerminalEnvironment>,
    ) -> bool {
        let frame_bytes = encoded_input_bytes(&command)
            + accounting
                .window
                .as_ref()
                .map_or(0, |window| window.frame_overhead_bytes);
        if accounting.buffered_bytes + frame_bytes
            > environment.map_or(0, |environment| environment.max_buffered_bytes)
            || accounting
                .window
                .is_some_and(|window| frame_bytes > window.max_bytes)
        {
            return false;
        }
        accounting.queued.push_back((
            command,
            InputCost {
                input_bytes,
                frame_bytes,
            },
        ));
        accounting.sequence += 1;
        accounting.bytes += input_bytes;
        accounting.buffered_bytes += frame_bytes;
        true
    }

    fn flush_input(
        &self,
        attachment: &Arc<ActiveAttachment>,
        accounting: &mut InputAccounting,
    ) -> Result<(), String> {
        while self.state.get_snapshot().writable && !attachment.cancellation.is_aborted() {
            let Some((command, cost)) = accounting.queued.pop_front() else {
                return Ok(());
            };
            if let Some(window) = accounting.window {
                if accounting.in_flight_bytes + cost.frame_bytes > window.max_bytes
                    || cost.frame_bytes > window.max_bytes
                {
                    accounting.queued.push_front((command, cost));
                    return Ok(());
                }
            }
            if let Err(error) = attachment.stream.send(command.clone()) {
                accounting.queued.push_front((command, cost));
                return Err(error);
            }
            accounting.pending.insert(command.sequence(), cost);
            accounting.in_flight_bytes += cost.frame_bytes;
        }
        Ok(())
    }

    fn fail_input(&self, issue: TerminalViewIssue, message: &str) {
        self.fail_issue(issue, message);
        self.detach();
    }

    /// Update the Host terminal's display name.
    pub async fn rename(&self, title: &str) -> Result<(), String> {
        if title.trim() == self.state.get_snapshot().title.as_deref().unwrap_or("")
            || self.lifetime.is_aborted()
        {
            return Ok(());
        }
        match self.remote.rename(&self.session_id, &self.id, title).await {
            Ok(()) => {
                if self.stopped() {
                    return Ok(());
                }
                let mut state = self.state.get_snapshot();
                if let Some(info) = state.info.as_mut() {
                    info.title = title.trim().into();
                    self.inventory.update(info.clone());
                }
                state.title = Some(title.trim().into());
                self.patch(state);
                Ok(())
            }
            Err(error) => {
                self.fail(&error);
                Err(error)
            }
        }
    }

    /// Explicitly terminate this view's process independently of its UI lifetime.
    pub async fn close(&self) -> Result<(), String> {
        let _close_operation = self.close_lock.lock().await;
        if self.state.get_snapshot().phase == TerminalViewPhase::Closed {
            return Ok(());
        }
        self.patch(TerminalViewState {
            phase: TerminalViewPhase::Closing,
            writable: false,
            error: None,
            issue: None,
            ..self.state.get_snapshot()
        });
        self.detach();
        match self.remote.close(&self.session_id, &self.id).await {
            Ok(()) => {
                self.inventory.remove(&self.id);
                self.patch(TerminalViewState {
                    phase: TerminalViewPhase::Closed,
                    writable: false,
                    ..self.state.get_snapshot()
                });
                Ok(())
            }
            Err(error) => {
                self.fail(&error);
                Err(error)
            }
        }
    }

    /// Stop Client work on plugin unload without closing Host terminals.
    pub async fn dispose(&self) {
        *self.mounted.lock().expect("terminal view mounted poisoned") = false;
        self.lifetime.abort("Terminal view disposed");
        self.detach();
    }

    fn detach(&self) {
        if let Some(connection) = self
            .connection
            .lock()
            .expect("terminal view connection poisoned")
            .take()
        {
            connection.abort("Terminal attachment detached");
        }
        if let Some(task) = self
            .connector
            .lock()
            .expect("terminal view connector poisoned")
            .take()
        {
            task.abort();
        }
        if let Some(attachment) = self
            .attachment
            .lock()
            .expect("terminal view attachment poisoned")
            .take()
        {
            attachment
                .cancellation
                .abort("Terminal attachment detached");
        }
        self.pending_render
            .lock()
            .expect("terminal view render poisoned")
            .take();
        self.render_acknowledged.notify_waiters();
    }

    async fn consume(
        self: Arc<Self>,
        mut receiver: dsh_prelude::tokio::sync::mpsc::Receiver<Result<TerminalFrame, String>>,
        attachment: Arc<ActiveAttachment>,
    ) -> AttachmentOutcome {
        let mut sequence = 0u64;
        let mut snapshot_seen = false;
        while let Some(item) = receiver.recv().await {
            if !self
                .attachment
                .lock()
                .expect("terminal view attachment poisoned")
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, &attachment))
            {
                return AttachmentOutcome::Invalidated;
            }
            let frame = match item {
                Ok(frame) => frame,
                Err(error) => {
                    if is_carrier_failure(&error) {
                        return AttachmentOutcome::Carrier;
                    }
                    if self
                        .state
                        .get_snapshot()
                        .info
                        .as_ref()
                        .is_some_and(|info| info.state == TerminalProcessState::Exited)
                    {
                        return AttachmentOutcome::Ended;
                        self.patch(TerminalViewState {
                            phase: TerminalViewPhase::Closed,
                            writable: false,
                            ..self.state.get_snapshot()
                        });
                    } else if is_carrier_failure(&error) {
                        self.patch(TerminalViewState {
                            phase: TerminalViewPhase::Disconnected,
                            writable: false,
                            error: None,
                            issue: None,
                            ..self.state.get_snapshot()
                        });
                        self.schedule_reconnect(&attachment);
                    } else {
                        self.fail(&error);
                    }
                    return AttachmentOutcome::Failed(error);
                }
            };
            match &frame {
                TerminalFrame::Snapshot {
                    sequence: snapshot_sequence,
                    input_window,
                    ..
                } => {
                    if snapshot_seen {
                        self.fail_issue(
                            TerminalViewIssue::InvalidOutput,
                            "Unexpected terminal screen snapshot",
                        );
                        return AttachmentOutcome::Invalidated;
                    }
                    snapshot_seen = true;
                    sequence = *snapshot_sequence;
                    attachment
                        .accounting
                        .lock()
                        .expect("terminal input accounting poisoned")
                        .window = *input_window;
                }
                TerminalFrame::Output {
                    sequence: output, ..
                } => {
                    if !snapshot_seen {
                        self.fail_issue(
                            TerminalViewIssue::InvalidOutput,
                            "Terminal output generation is missing its screen snapshot",
                        );
                        return AttachmentOutcome::Invalidated;
                    }
                    if *output != sequence + 1 {
                        self.fail_issue(
                            TerminalViewIssue::InvalidOutput,
                            "Terminal output sequence has a gap",
                        );
                        return AttachmentOutcome::Invalidated;
                    }
                    sequence = *output;
                }
                TerminalFrame::Ack {
                    sequence: acknowledged,
                    refusal,
                } => {
                    let mut accounting = attachment
                        .accounting
                        .lock()
                        .expect("terminal input accounting poisoned");
                    if *acknowledged != accounting.acknowledged + 1 {
                        self.fail_issue(
                            TerminalViewIssue::InvalidOutput,
                            "Terminal input acknowledgement is out of order",
                        );
                        return AttachmentOutcome::Invalidated;
                    };
                    if *acknowledged != accounting.acknowledged + 1 {
                        return;
                    }
                    let Some(cost) = accounting.pending.remove(acknowledged) else {
                        self.fail_issue(
                            TerminalViewIssue::InvalidOutput,
                            "Terminal input acknowledgement is out of order",
                        );
                        return AttachmentOutcome::Invalidated;
                    }
                        return;
                    };
                    accounting.acknowledged = *acknowledged;
                    accounting.bytes = accounting.bytes.saturating_sub(cost.input_bytes);
                    accounting.buffered_bytes =
                        accounting.buffered_bytes.saturating_sub(cost.frame_bytes);
                    accounting.in_flight_bytes =
                        accounting.in_flight_bytes.saturating_sub(cost.frame_bytes);
                    if refusal.is_some() {
                        drop(accounting);
                        self.patch(TerminalViewState {
                            writable: false,
                            ..self.state.get_snapshot()
                        });
                    } else if let Err(error) = self.flush_input(&attachment, &mut accounting) {
                        drop(accounting);
                        self.fail(&error);
                        self.detach();
                        return;
                    }
                    continue;
                }
                TerminalFrame::State { .. } => {}
            }
            if let TerminalFrame::Snapshot { info, writable, .. }
            | TerminalFrame::State { info, writable } = &frame
            {
                self.inventory.update(info.clone());
                self.patch(TerminalViewState {
                    info: Some(info.clone()),
                    title: Some(info.title.clone()),
                    phase: TerminalViewPhase::Connected,
                    writable: info.state == TerminalProcessState::Running && *writable,
                    ..self.state.get_snapshot()
                });
            }
            if !matches!(frame, TerminalFrame::State { .. }) {
                let revision = {
                    let mut revision = self
                        .revision
                        .lock()
                        .expect("terminal view revision poisoned");
                    *revision += 1;
                    *revision
                };
                *self
                    .pending_render
                    .lock()
                    .expect("terminal view render poisoned") = Some(revision);
                self.patch(TerminalViewState {
                    render: Some(TerminalRenderFrame { revision, frame }),
                    ..self.state.get_snapshot()
                });
                loop {
                    if *self
                        .pending_render
                        .lock()
                        .expect("terminal view render poisoned")
                        != Some(revision)
                    {
                        break;
                    }
                    if self.lifetime.is_aborted() || attachment.cancellation.is_aborted() {
                        self.acknowledge(revision);
                        break;
                    }
                    self.render_acknowledged.notified().await;
                }
            }
        }
        AttachmentOutcome::Ended
        if self
            .attachment
            .lock()
            .expect("terminal view attachment poisoned")
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, &attachment))
        {
            if self
                .state
                .get_snapshot()
                .info
                .as_ref()
                .is_some_and(|info| info.state == TerminalProcessState::Exited)
            {
                self.patch(TerminalViewState {
                    phase: TerminalViewPhase::Closed,
                    writable: false,
                    ..self.state.get_snapshot()
                });
            } else {
                self.fail_issue(TerminalViewIssue::AttachmentEnded, "attachmentEnded");
            }
        }
    }

    fn schedule_reconnect(self: &Arc<Self>, expected: &Arc<ActiveAttachment>) {
        let view = Arc::clone(self);
        let expected = Arc::clone(expected);
        self.runtime.spawn(async move {
            dsh_prelude::tokio::select! {
                _ = dsh_prelude::tokio::time::sleep(std::time::Duration::from_millis(200)) => {}
                _ = view.lifetime.cancelled() => return,
            }
            if !*view.mounted.lock().expect("terminal view mounted poisoned") || view.stopped() {
                return;
            }
            if view.state.get_snapshot().phase != TerminalViewPhase::Disconnected {
                return;
            }
            let current = view
                .attachment
                .lock()
                .expect("terminal view attachment poisoned")
                .as_ref()
                .is_some_and(|current| Arc::ptr_eq(current, &expected));
            if current {
                let retain = Arc::clone(&view.retain);
                match retain(view.lifetime.clone()).await {
                    Ok(()) => {
                        if *view.mounted.lock().expect("terminal view mounted poisoned")
                            && !view.stopped()
                            && view.state.get_snapshot().phase == TerminalViewPhase::Disconnected
                        {
                            view.connect();
                        }
                    }
                    Err(error) => {
                        if !view.stopped() {
                            view.fail(&error);
                        }
                    }
                }
            }
        });
    }

    fn stopped(&self) -> bool {
        self.lifetime.is_aborted() || self.state.get_snapshot().phase == TerminalViewPhase::Closing
    }

    fn patch(&self, patch: TerminalViewState) {
        if !self.lifetime.is_aborted() {
            self.state.set(patch);
        }
    }

    fn fail(&self, error: &str) {
        let issue = if error.contains("terminal/limit-reached") {
            Some(TerminalViewIssue::TerminalLimit)
        } else if error.contains("terminal/unavailable") || error == "missingTerminal" {
            Some(TerminalViewIssue::MissingTerminal)
        } else {
            None
        };
        if !self.stopped() && issue == Some(TerminalViewIssue::MissingTerminal) {
            self.inventory.remove(&self.id);
        }
        self.patch(TerminalViewState {
            phase: if is_carrier_failure(error) {
                TerminalViewPhase::Disconnected
            } else {
                TerminalViewPhase::Failed
            },
            writable: false,
            issue,
            error: Some(error.into()),
            ..self.state.get_snapshot()
        });
    }

    fn fail_issue(&self, issue: TerminalViewIssue, message: &str) {
        self.patch(TerminalViewState {
            phase: TerminalViewPhase::Failed,
            writable: false,
            issue: Some(issue),
            error: Some(message.into()),
            ..self.state.get_snapshot()
        });
    }
}

fn encoded_input_bytes(command: &TerminalInput) -> usize {
    dsh_prelude::serde_json::to_vec(command).map_or(usize::MAX, |bytes| bytes.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u004b::types::{
        RemoteUplinkWindow, TerminalParty, TerminalRetentionFrame, TerminalShell,
    };
    use crate::units::u004c::storage::MemoryKeyValueStorage;
    use dsh_prelude::futures::FutureExt;
    use dsh_prelude::tokio::sync::mpsc;
    use dsh_prelude::tokio::time::{Duration, timeout};

    struct ReconnectRemote {
        attachments: Mutex<
            Vec<(
                mpsc::Sender<Result<TerminalFrame, String>>,
                Option<mpsc::UnboundedReceiver<TerminalInput>>,
            )>,
        >,
        info: WebTerminalInfo,
    }

    impl ReconnectRemote {
        fn new(info: WebTerminalInfo) -> Self {
            Self {
                attachments: Mutex::new(Vec::new()),
                info,
            }
        }
    }

    fn terminal_info() -> WebTerminalInfo {
        WebTerminalInfo {
            id: "terminal-1".into(),
            title: "Agent terminal".into(),
            shell: TerminalShell {
                path: "/bin/zsh".into(),
                args: Vec::new(),
                name: "zsh".into(),
            },
            cwd: "/workspace".into(),
            cols: 80,
            rows: 24,
            state: TerminalProcessState::Running,
            exit_code: None,
            error: None,
            origin: TerminalParty::Agent,
            control: TerminalParty::Agent,
            sandbox_mode: Some(crate::units::u004b::types::TerminalSandboxMode::WorkspaceWrite),
        }
    }

    #[dsh_prelude::async_trait]
    impl TerminalRemote for ReconnectRemote {
        async fn environment(
            &self,
            _session: &SessionId,
            _cancellation: &CancelToken,
        ) -> Result<TerminalEnvironment, String> {
            Ok(TerminalEnvironment {
                cwd: "/workspace".into(),
                max_input_bytes: 4096,
                max_buffered_bytes: 4096,
                max_cols: 200,
                max_rows: 80,
                scrollback: 1000,
            })
        }

        async fn shells(
            &self,
            _session: &SessionId,
            _cancellation: &CancelToken,
        ) -> Result<Vec<TerminalShell>, String> {
            Ok(Vec::new())
        }

        async fn list(&self, _session: &SessionId) -> Result<Vec<WebTerminalInfo>, String> {
            Ok(vec![self.info.clone()])
        }

        async fn create(
            &self,
            _session: &SessionId,
            _request: TerminalCreateRequest,
            _cancellation: &CancelToken,
        ) -> Result<WebTerminalInfo, String> {
            Err("unexpected create".into())
        }

        fn attach(
            &self,
            _session: &SessionId,
            _id: &WebTerminalId,
            _cancellation: CancelToken,
        ) -> TerminalAttachmentStream {
            let (output, receiver) = mpsc::channel(16);
            let (input, input_receiver) = mpsc::unbounded_channel();
            self.attachments
                .lock()
                .expect("reconnect remote attachments poisoned")
                .push((output, Some(input_receiver)));
            TerminalAttachmentStream::new(receiver, input)
        }

        fn retain(
            &self,
            _session: &SessionId,
            _id: &WebTerminalId,
            _cancellation: CancelToken,
        ) -> crate::units::u004c::remote::RemoteOutput<TerminalRetentionFrame> {
            let (_sender, receiver) = mpsc::channel(1);
            receiver
        }

        fn watch(
            &self,
            _session: &SessionId,
            _cancellation: CancelToken,
        ) -> crate::units::u004c::remote::RemoteOutput<Vec<WebTerminalInfo>> {
            let (_sender, receiver) = mpsc::channel(1);
            receiver
        }

        async fn rename(
            &self,
            _session: &SessionId,
            _id: &WebTerminalId,
            _title: &str,
        ) -> Result<(), String> {
            Ok(())
        }

        async fn close(&self, _session: &SessionId, _id: &WebTerminalId) -> Result<(), String> {
            Ok(())
        }
    }

    fn snapshot(sequence: u64, info: &WebTerminalInfo) -> TerminalFrame {
        TerminalFrame::Snapshot {
            sequence,
            screen: String::new(),
            info: info.clone(),
            writable: true,
            encoded_screen: None,
            styled_screen: None,
            input_window: Some(RemoteUplinkWindow {
                max_bytes: 4096,
                frame_overhead_bytes: 0,
            }),
        }
    }

    async fn acknowledge_render(view: &Arc<TerminalView>) {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(render) = view.state.get_snapshot().render {
                view.acknowledge(render.revision);
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "render was not published"
            );
            dsh_prelude::tokio::task::yield_now().await;
        }
    }

    async fn wait_for_attachments(remote: &ReconnectRemote, count: usize) {
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            if remote
                .attachments
                .lock()
                .expect("reconnect remote attachments poisoned")
                .len()
                >= count
            {
                return;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "attachment generation {count} was not opened"
            );
            dsh_prelude::tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn carrier_loss_reconnects_without_replaying_input() {
        let remote = Arc::new(ReconnectRemote::new(terminal_info()));
        let inventory = TerminalInventory::start(Arc::new({
            let remote = Arc::clone(&remote);
            move || {
                let remote = Arc::clone(&remote);
                async move { remote.list(&"session-1".into()).await }.boxed()
            }
        }));
        let view = TerminalView::new(
            "session-1".into(),
            remote.clone(),
            inventory,
            Arc::new(MemoryKeyValueStorage::new()),
            "terminal-1".into(),
            false,
            None,
            Arc::new(|_| Box::pin(async { Ok(()) })),
        );
        view.refresh().await.expect("terminal refresh failed");
        let _unmount = view.mount();

        wait_for_attachments(&remote, 1).await;
        let (output0, mut input0) = {
            let mut attachments = remote
                .attachments
                .lock()
                .expect("reconnect remote attachments poisoned");
            let (output, input) = &mut attachments[0];
            (output.clone(), input.take().expect("first input receiver"))
        };
        output0
            .send(Ok(snapshot(0, &remote.info)))
            .await
            .expect("first snapshot");
        acknowledge_render(&view).await;
        assert!(view.state.get_snapshot().writable);

        view.write("abc", true);
        let first_input = timeout(Duration::from_secs(1), input0.recv())
            .await
            .expect("first input timed out")
            .expect("first input missing");
        assert_eq!(first_input.sequence(), 1);

        output0
            .send(Err("gateway/carrier-lost: websocket disconnected".into()))
            .await
            .expect("carrier loss");
        wait_for_attachments(&remote, 2).await;
        assert_eq!(
            view.state.get_snapshot().phase,
            TerminalViewPhase::Disconnected
        );

        let (output1, mut input1) = {
            let mut attachments = remote
                .attachments
                .lock()
                .expect("reconnect remote attachments poisoned");
            let (output, input) = &mut attachments[1];
            (output.clone(), input.take().expect("second input receiver"))
        };
        assert!(
            timeout(Duration::from_millis(100), input1.recv())
                .await
                .is_err(),
            "replacement attachment replayed input"
        );
        output1
            .send(Ok(snapshot(0, &remote.info)))
            .await
            .expect("replacement snapshot");
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(render) = view.state.get_snapshot().render.clone() {
                view.acknowledge(render.revision);
            }
            if view.state.get_snapshot().phase == TerminalViewPhase::Connected {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "replacement attachment did not reconnect"
            );
            dsh_prelude::tokio::task::yield_now().await;
        }
        view.dispose().await;
    }
}
