//! Agent access to Session terminals: control checks, typed failures and the agent's terminal handle.

use super::retention::RetentionFuture;
use super::signal::CancelToken;
use super::terminal::BrowserTerminal;
pub use super::terminal::{AgentTerminalError, AgentTerminalErrorCode};
use super::types::{
    SandboxExecutionPolicy, SubprocessTerminalForeground, SubprocessTerminalSignal,
    TerminalScreenPage, TerminalScreenRequest, WebTerminalId, WebTerminalInfo,
};
use std::sync::Arc;

/// Launch parameters for an agent terminal; the caller resolves policy and directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentTerminalRequest {
    /// Tab title of 1–120 characters; surrounding whitespace is removed.
    pub title: String,
    /// Absolute initial directory; absent uses the Session working directory.
    pub cwd: Option<String>,
    pub cols: usize,
    pub rows: usize,
    /// Policy resolved from the Session sandbox policy; confined modes wrap the shell.
    pub policy: SandboxExecutionPolicy,
    /// Executable names tried in order among discovered shells before the environment default.
    pub preferred_shells: Vec<String>,
    /// Variables added to the shell environment; controller variables take precedence.
    pub env: Option<std::collections::BTreeMap<String, String>>,
}

/// The agent's capability over one terminal it opened. Reads continue after the person takes over.
#[dsh_prelude::async_trait]
pub trait AgentTerminal: Send + Sync {
    fn id(&self) -> WebTerminalId;
    fn pid(&self) -> u32;
    fn info(&self) -> WebTerminalInfo;
    fn revision(&self) -> u64;
    async fn changed(
        &self,
        after: u64,
        cancellation: &CancelToken,
    ) -> Result<u64, super::signal::Cancelled>;
    async fn write(&self, data: &str) -> Result<(), AgentTerminalError>;
    async fn drain(&self);
    fn read(
        &self,
        request: TerminalScreenRequest,
    ) -> Result<TerminalScreenPage, AgentTerminalError>;
    fn mark(&self) -> Result<super::terminal::TerminalScreenMark, AgentTerminalError>;
    async fn inspect_foreground(&self) -> Result<Option<SubprocessTerminalForeground>, String>;
    async fn signal(&self, signal: SubprocessTerminalSignal) -> Result<u32, AgentTerminalError>;
    async fn close(&self) -> Result<(), AgentTerminalError>;
}

/// Close callback owned by the Session terminal owner.
pub type CloseTerminalCallback = Arc<dyn Fn() -> RetentionFuture<Result<(), String>> + Send + Sync>;

/// The controller's agent handle over one committed Session terminal.
pub struct AgentTerminalHandle {
    terminal: Arc<BrowserTerminal>,
    close_terminal: CloseTerminalCallback,
}

impl AgentTerminalHandle {
    pub fn new(terminal: Arc<BrowserTerminal>, close_terminal: CloseTerminalCallback) -> Self {
        Self {
            terminal,
            close_terminal,
        }
    }

    pub fn browser_terminal(&self) -> Arc<BrowserTerminal> {
        Arc::clone(&self.terminal)
    }
}

#[dsh_prelude::async_trait]
impl AgentTerminal for AgentTerminalHandle {
    fn id(&self) -> WebTerminalId {
        self.terminal.info().id
    }

    fn pid(&self) -> u32 {
        self.terminal.pid()
    }

    fn info(&self) -> WebTerminalInfo {
        self.terminal.info()
    }

    fn revision(&self) -> u64 {
        self.terminal.revision()
    }

    async fn changed(
        &self,
        after: u64,
        cancellation: &CancelToken,
    ) -> Result<u64, super::signal::Cancelled> {
        self.terminal.changed(after, cancellation).await
    }

    async fn write(&self, data: &str) -> Result<(), AgentTerminalError> {
        self.terminal.agent_write(data).await
    }

    async fn drain(&self) {
        self.terminal.drain().await;
    }

    fn read(
        &self,
        request: TerminalScreenRequest,
    ) -> Result<TerminalScreenPage, AgentTerminalError> {
        self.terminal.read_screen(request)
    }

    fn mark(&self) -> Result<super::terminal::TerminalScreenMark, AgentTerminalError> {
        self.terminal.mark_screen()
    }

    async fn inspect_foreground(&self) -> Result<Option<SubprocessTerminalForeground>, String> {
        self.terminal.inspect_foreground().await
    }

    async fn signal(&self, signal: SubprocessTerminalSignal) -> Result<u32, AgentTerminalError> {
        self.terminal.agent_signal(signal).await
    }

    async fn close(&self) -> Result<(), AgentTerminalError> {
        if self.terminal.info().control != super::types::TerminalParty::Agent {
            return Err(AgentTerminalError::new(
                AgentTerminalErrorCode::UserControl,
                "The user has taken over this terminal",
            ));
        }
        (self.close_terminal)().await.map_err(|message| {
            AgentTerminalError::new(AgentTerminalErrorCode::Unavailable, message)
        })
    }
}
