//! Client Remote seam consumed by the terminal model.
//!
//! The TypeScript generated namespace is transport-typed by Typert. Native integration implements this narrow trait;
//! behavior, validation and retry ownership stay in the migrated terminal model rather than in the transport bridge.

use crate::units::u004b::signal::CancelToken;
use crate::units::u004b::types::{
    SessionId, TerminalCreateRequest, TerminalEnvironment, TerminalFrame, TerminalInput,
    TerminalRetentionFrame, TerminalShell, WebTerminalId, WebTerminalInfo,
};
use dsh_prelude::tokio::sync::mpsc;
use std::sync::Mutex;

/// Count-bound for output frames detached from their consumer. The host uses
/// the same roster queue bound; filling it applies TCP backpressure instead of
/// letting terminal output accumulate in the GUI process.
pub const TERMINAL_STREAM_QUEUE_CAPACITY: usize = 16;
/// Small frame-count backlog at the native transport boundary. Count bounding
/// prevents an active websocket reader from outpacing the emulator without
/// changing the Host follower or Client input byte budgets.
pub const TERMINAL_STREAM_CHANNEL_FRAMES: usize = 8;

pub(crate) fn is_carrier_failure(error: &str) -> bool {
    error.starts_with("gateway/carrier-lost")
}

/// Physical output stream plus uplink handle for one terminal attachment generation.
pub struct TerminalAttachmentStream {
    receiver: Mutex<Option<mpsc::Receiver<Result<TerminalFrame, String>>>>,
    sender: mpsc::UnboundedSender<TerminalInput>,
}

impl TerminalAttachmentStream {
    pub fn new(
        receiver: mpsc::Receiver<Result<TerminalFrame, String>>,
        sender: mpsc::UnboundedSender<TerminalInput>,
    ) -> Self {
        Self {
            receiver: Mutex::new(Some(receiver)),
            sender,
        }
    }

    pub fn take_receiver(&self) -> Option<mpsc::Receiver<Result<TerminalFrame, String>>> {
        self.receiver
            .lock()
            .expect("terminal attachment stream poisoned")
            .take()
    }

    /// Synchronously enqueue one command into the transport's ordered uplink.
    pub fn send(&self, input: TerminalInput) -> Result<(), String> {
        self.sender.send(input).map_err(|error| error.to_string())
    }
}

/// Simplex remote stream used by retain/watch operations.
pub type RemoteOutput<T> = mpsc::Receiver<Result<T, String>>;

/// Generated terminal namespace's native-facing operations.
#[dsh_prelude::async_trait]
pub trait TerminalRemote: Send + Sync {
    async fn environment(
        &self,
        session: &SessionId,
        cancellation: &CancelToken,
    ) -> Result<TerminalEnvironment, String>;
    async fn shells(
        &self,
        session: &SessionId,
        cancellation: &CancelToken,
    ) -> Result<Vec<TerminalShell>, String>;
    async fn list(&self, session: &SessionId) -> Result<Vec<WebTerminalInfo>, String>;
    async fn create(
        &self,
        session: &SessionId,
        request: TerminalCreateRequest,
        cancellation: &CancelToken,
    ) -> Result<WebTerminalInfo, String>;
    fn attach(
        &self,
        session: &SessionId,
        id: &WebTerminalId,
        cancellation: CancelToken,
    ) -> TerminalAttachmentStream;
    fn retain(
        &self,
        session: &SessionId,
        id: &WebTerminalId,
        cancellation: CancelToken,
    ) -> RemoteOutput<TerminalRetentionFrame>;
    fn watch(
        &self,
        session: &SessionId,
        cancellation: CancelToken,
    ) -> RemoteOutput<Vec<WebTerminalInfo>>;
    async fn rename(
        &self,
        session: &SessionId,
        id: &WebTerminalId,
        title: &str,
    ) -> Result<(), String>;
    async fn close(&self, session: &SessionId, id: &WebTerminalId) -> Result<(), String>;
}
