//! Session-owned user terminals with the execution environment's system-user permissions.
//!
//! Cordis service registration and Typert method decoration are integration concerns outside this unit. This is
//! the complete host behavior core: validation, idempotent allocation, capacity accounting, shell resolution,
//! launch metadata, retention wiring, roster publication, rename/close ownership and agent access.

use super::agent::{AgentTerminalHandle, AgentTerminalRequest};
use super::retention::RetentionFuture;
use super::shells::{TerminalShellRuntime, discover_shells, find_shell, resolve_shell};
use super::signal::CancelToken;
use super::terminal::{BrowserTerminal, BrowserTerminalProcess, TerminalInputLimits};
use super::types::{
    RemoteError, RemoteUplinkWindow, SandboxExecutionPolicy, SessionId,
    SubprocessTerminalActivityState, TerminalCreateRequest, TerminalEnvironment, TerminalFrame,
    TerminalInput, TerminalParty, TerminalProcessState, TerminalSandboxMode, TerminalScreenPage,
    TerminalScreenRequest, TerminalShell, WebTerminalId, WebTerminalInfo, valid_terminal_identity,
};
use dsh_prelude::tokio::sync::{Mutex as AsyncMutex, Notify, mpsc};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::error::Error;
use std::fmt::{Display, Formatter};
use std::sync::{Arc, Mutex};

/// Deployment limits and an optional shell profile.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalControllerConfig {
    pub shell: Option<TerminalShell>,
    pub shell_candidates: Vec<String>,
    pub max_terminals: usize,
    pub max_agent_terminals: usize,
    pub max_cols: usize,
    pub max_rows: usize,
    pub scrollback: usize,
    pub max_buffered_bytes: usize,
    pub max_input_bytes: usize,
    pub dispose_grace_ms: u64,
    pub unattended_timeout_ms: u64,
    pub activity_poll_interval_ms: u64,
    pub cleanup_retry_ms: u64,
}

impl Default for TerminalControllerConfig {
    fn default() -> Self {
        Self {
            shell: None,
            shell_candidates: ["zsh", "bash", "fish", "pwsh", "powershell", "cmd"]
                .iter()
                .map(ToString::to_string)
                .collect(),
            max_terminals: 8,
            max_agent_terminals: 4,
            max_cols: 500,
            max_rows: 200,
            scrollback: 1000,
            max_buffered_bytes: 2 * 1024 * 1024,
            max_input_bytes: 64 * 1024,
            dispose_grace_ms: 1000,
            unattended_timeout_ms: 7_200_000,
            activity_poll_interval_ms: 30_000,
            cleanup_retry_ms: 60_000,
        }
    }
}

/// Fully specified terminal process launch passed to the subprocess provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TerminalSpawnSpec {
    pub argv: Vec<String>,
    pub cwd: String,
    pub rows: usize,
    pub cols: usize,
    pub terminal_type: String,
    pub env: BTreeMap<String, String>,
    pub shell_activity: bool,
    pub grace_ms: u64,
}

/// Host execution-environment seam used by this controller. Implementations bridge subprocess, working-directory
/// and sandbox providers while keeping the controller's business rules in this package.
#[dsh_prelude::async_trait]
pub trait TerminalHostRuntime: TerminalShellRuntime {
    fn working_directory(&self, session: &SessionId) -> String;
    async fn ensure_working_directory(
        &self,
        session: &SessionId,
        cancellation: &CancelToken,
    ) -> Result<String, String>;
    async fn spawn_terminal(
        &self,
        spec: TerminalSpawnSpec,
        cancellation: &CancelToken,
    ) -> Result<Arc<dyn BrowserTerminalProcess>, String>;
    /// Confine argv for a non-danger policy. `Ok(None)` means no sandbox provider exists.
    async fn confine(
        &self,
        argv: Vec<String>,
        policy: SandboxExecutionPolicy,
        cancellation: &CancelToken,
    ) -> Result<Option<Vec<String>>, String>;
    async fn remove_file(&self, path: &str, grace_ms: u64) -> Result<(), String>;
}

/// Host-controller failures. Domain errors carry the exact typed-remote code; validation failures are ordinary errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerminalControllerError {
    Remote(RemoteError),
    Validation(String),
    Execution(String),
    Cancelled(String),
}

impl TerminalControllerError {
    fn validation(message: impl Into<String>) -> Self {
        Self::Validation(message.into())
    }

    fn execution(message: impl Into<String>) -> Self {
        Self::Execution(message.into())
    }
}

impl Display for TerminalControllerError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Remote(error) => error.fmt(formatter),
            Self::Validation(message) | Self::Execution(message) | Self::Cancelled(message) => {
                formatter.write_str(message)
            }
        }
    }
}

impl Error for TerminalControllerError {}

pub type ControllerResult<T> = Result<T, TerminalControllerError>;

struct OwnedSession {
    lifetime: CancelToken,
    closed_ids: Mutex<HashSet<WebTerminalId>>,
    terminals: Mutex<HashMap<WebTerminalId, Arc<BrowserTerminal>>>,
    allocations: Mutex<HashMap<WebTerminalId, WebTerminalInfo>>,
    agent_pending: Mutex<HashSet<WebTerminalId>>,
    allocation_lock: AsyncMutex<()>,
}

impl OwnedSession {
    fn new() -> Self {
        Self {
            lifetime: CancelToken::new(),
            closed_ids: Mutex::new(HashSet::new()),
            terminals: Mutex::new(HashMap::new()),
            allocations: Mutex::new(HashMap::new()),
            agent_pending: Mutex::new(HashSet::new()),
            allocation_lock: AsyncMutex::new(()),
        }
    }
}

struct TerminalLaunch {
    argv: Vec<String>,
    env: BTreeMap<String, String>,
    info: WebTerminalInfo,
    release: Option<super::terminal::ReleaseCallback>,
}

/// Validate a terminal display title.
pub fn terminal_title(title: &str) -> ControllerResult<String> {
    if title.trim().is_empty() || title.chars().count() > 120 {
        return Err(TerminalControllerError::validation(
            "Terminal title must contain 1–120 characters",
        ));
    }
    Ok(title.trim().to_owned())
}

/// Typed Remote control of transient Session-owned terminal processes.
pub struct TerminalController<R: TerminalHostRuntime> {
    runtime: Arc<R>,
    config: TerminalControllerConfig,
    owners: Mutex<HashMap<SessionId, Arc<OwnedSession>>>,
    rosters: Mutex<HashMap<SessionId, Vec<Arc<Notify>>>>,
    lifetime: CancelToken,
}

impl<R: TerminalHostRuntime + 'static> TerminalController<R> {
    pub fn new(runtime: Arc<R>, config: TerminalControllerConfig) -> Arc<Self> {
        Arc::new(Self {
            runtime,
            config,
            owners: Mutex::new(HashMap::new()),
            rosters: Mutex::new(HashMap::new()),
            lifetime: CancelToken::new(),
        })
    }

    /// Read the Session's current directory and terminal limits without filesystem validation or shell lookup.
    pub fn environment(
        &self,
        session: &SessionId,
        cancellation: &CancelToken,
    ) -> ControllerResult<TerminalEnvironment> {
        cancellation
            .throw_if_aborted()
            .map_err(|error| TerminalControllerError::Cancelled(error.0))?;
        Ok(TerminalEnvironment {
            cwd: self.runtime.working_directory(session),
            max_input_bytes: self.config.max_input_bytes,
            max_buffered_bytes: self.config.max_buffered_bytes,
            max_cols: self.config.max_cols,
            max_rows: self.config.max_rows,
            scrollback: self.config.scrollback,
        })
    }

    /// Discover installed shells in the Session's execution environment.
    pub async fn shells(&self, cancellation: &CancelToken) -> ControllerResult<Vec<TerminalShell>> {
        cancellation
            .throw_if_aborted()
            .map_err(|error| TerminalControllerError::Cancelled(error.0))?;
        discover_shells(
            self.runtime.as_ref(),
            self.config.shell.as_ref(),
            &self.config.shell_candidates,
            cancellation,
        )
        .await
        .map_err(|error| TerminalControllerError::execution(error.to_string()))
    }

    /// List retained terminals without resolving or activating an Agent.
    pub fn list(&self, session: &SessionId) -> Vec<WebTerminalInfo> {
        let Some(owner) = self
            .owners
            .lock()
            .expect("terminal controller owners poisoned")
            .get(session)
            .cloned()
        else {
            return Vec::new();
        };
        let mut terminals: Vec<_> = owner
            .terminals
            .lock()
            .expect("terminal session terminals poisoned")
            .values()
            .map(|terminal| terminal.info())
            .collect();
        terminals.extend(
            owner
                .allocations
                .lock()
                .expect("terminal allocations poisoned")
                .values()
                .cloned(),
        );
        terminals
    }

    /// Allocate a user shell once for a caller-generated identity.
    pub async fn create(
        self: &Arc<Self>,
        session: &SessionId,
        request: TerminalCreateRequest,
        cancellation: &CancelToken,
    ) -> ControllerResult<WebTerminalInfo> {
        self.lifetime
            .throw_if_aborted()
            .map_err(|error| TerminalControllerError::Cancelled(error.0))?;
        if !valid_terminal_identity(&request.id) {
            return Err(TerminalControllerError::validation(
                "Invalid terminal identity",
            ));
        }
        self.dimensions(request.cols, request.rows)?;
        let owner = self.owner(session);
        owner
            .lifetime
            .throw_if_aborted()
            .map_err(|error| TerminalControllerError::Cancelled(error.0))?;
        self.require_open(&owner, &request.id)?;
        let _allocation = owner.allocation_lock.lock().await;
        if let Some(existing) = owner
            .terminals
            .lock()
            .expect("terminal session terminals poisoned")
            .get(&request.id)
        {
            return Ok(existing.info());
        }
        self.require_capacity(&owner)?;
        let launch = self
            .user_launch(session, &request, request.id.clone(), cancellation)
            .await?;
        let terminal = self
            .allocate(
                session,
                Arc::clone(&owner),
                request.id.clone(),
                cancellation,
                launch,
            )
            .await?;
        Ok(terminal.info())
    }

    /// Open a terminal for the Session's Agent under a caller-resolved sandbox policy.
    pub async fn open_for_agent(
        self: &Arc<Self>,
        session: &SessionId,
        request: AgentTerminalRequest,
        cancellation: &CancelToken,
    ) -> ControllerResult<Arc<AgentTerminalHandle>> {
        self.lifetime
            .throw_if_aborted()
            .map_err(|error| TerminalControllerError::Cancelled(error.0))?;
        let title = terminal_title(&request.title)?;
        self.dimensions(request.cols, request.rows)?;
        let owner = self.owner(session);
        owner
            .lifetime
            .throw_if_aborted()
            .map_err(|error| TerminalControllerError::Cancelled(error.0))?;
        self.require_capacity(&owner)?;
        let mut controlled: HashSet<WebTerminalId> = owner
            .agent_pending
            .lock()
            .expect("agent pending poisoned")
            .iter()
            .cloned()
            .collect();
        for info in owner
            .terminals
            .lock()
            .expect("terminal session terminals poisoned")
            .values()
            .map(|terminal| terminal.info())
        {
            if info.origin == TerminalParty::Agent
                && info.control == TerminalParty::Agent
                && info.state == TerminalProcessState::Running
            {
                controlled.insert(info.id);
            }
        }
        if controlled.len() >= self.config.max_agent_terminals {
            return Err(TerminalControllerError::Remote(
                RemoteError::terminal_limit_reached(self.config.max_agent_terminals),
            ));
        }
        let id = dsh_prelude::uuid::Uuid::new_v4().to_string();
        owner
            .agent_pending
            .lock()
            .expect("agent pending poisoned")
            .insert(id.clone());
        let result = async {
            let launch_request = AgentTerminalRequest { title, ..request };
            let launch = self
                .agent_launch(session, &id, &launch_request, cancellation)
                .await?;
            let terminal = self
                .allocate(
                    session,
                    Arc::clone(&owner),
                    id.clone(),
                    cancellation,
                    launch,
                )
                .await?;
            let close_controller = Arc::clone(self);
            let close_session = session.clone();
            let close_id = id.clone();
            let close_terminal = Arc::new(move || {
                let close_controller = Arc::clone(&close_controller);
                let close_session = close_session.clone();
                let close_id = close_id.clone();
                Box::pin(async move {
                    close_controller
                        .close(&close_session, &close_id)
                        .await
                        .map_err(|error| error.to_string())
                }) as RetentionFuture<Result<(), String>>
            });
            Ok(Arc::new(AgentTerminalHandle::new(terminal, close_terminal)))
        }
        .await;
        owner
            .agent_pending
            .lock()
            .expect("agent pending poisoned")
            .remove(&id);
        result
    }

    /// Render a page of any terminal in the Agent's Session, including terminals the person opened.
    pub async fn read_screen(
        &self,
        session: &SessionId,
        id: &WebTerminalId,
        request: TerminalScreenRequest,
    ) -> ControllerResult<TerminalScreenPage> {
        let terminal = self.terminal(session, id)?;
        terminal.drain().await;
        if terminal.screen_released() {
            return Err(TerminalControllerError::Remote(
                RemoteError::terminal_unavailable("Terminal was closed in this Session"),
            ));
        }
        terminal.read_screen(request).map_err(|error| {
            TerminalControllerError::Remote(RemoteError::terminal_unavailable(error.message))
        })
    }

    /// Observe whether a Session terminal's shell is running a command.
    pub async fn inspect_activity(
        &self,
        session: &SessionId,
        id: &WebTerminalId,
    ) -> ControllerResult<SubprocessTerminalActivityState> {
        Ok(self.terminal(session, id)?.inspect_activity().await)
    }

    /// Attach terminal input and output to one physical Remote stream.
    pub async fn attach(
        &self,
        session: &SessionId,
        id: &WebTerminalId,
        input: mpsc::Receiver<TerminalInput>,
        cancellation: CancelToken,
        input_window: Option<RemoteUplinkWindow>,
    ) -> ControllerResult<super::terminal::TerminalAttachment> {
        let terminal = self.terminal(session, id)?;
        terminal
            .attach(
                input,
                TerminalInputLimits {
                    max_input_bytes: self.config.max_input_bytes,
                    max_cols: self.config.max_cols,
                    max_rows: self.config.max_rows,
                },
                cancellation,
                input_window,
            )
            .await
            .map_err(|error| TerminalControllerError::Cancelled(error.0))
    }

    /// Rename a terminal without changing its shell.
    pub fn rename(
        &self,
        session: &SessionId,
        id: &WebTerminalId,
        title: &str,
    ) -> ControllerResult<()> {
        let trimmed = terminal_title(title)?;
        self.terminal(session, id)?.rename(trimmed);
        Ok(())
    }

    /// Close an identity to future creation and kill its process range; repeated closes succeed.
    pub async fn close(
        self: &Arc<Self>,
        session: &SessionId,
        id: &WebTerminalId,
    ) -> ControllerResult<()> {
        let owner = self.owner(session);
        owner
            .closed_ids
            .lock()
            .expect("terminal closed ids poisoned")
            .insert(id.clone());
        let terminal = owner
            .terminals
            .lock()
            .expect("terminal session terminals poisoned")
            .get(id)
            .cloned();
        if let Some(terminal) = terminal {
            terminal
                .close()
                .await
                .map_err(TerminalControllerError::Execution)?;
            owner
                .terminals
                .lock()
                .expect("terminal session terminals poisoned")
                .remove(id);
        } else {
            let had_allocation = owner
                .allocations
                .lock()
                .expect("terminal allocations poisoned")
                .remove(id)
                .is_some();
            if !had_allocation {
                return Ok(());
            }
        }
        self.changed(session);
        Ok(())
    }

    /// Watch the Session's retained terminals as whole sets. The first item is the current set; later items follow
    /// creation, removal, or any published state change.
    pub fn watch(
        &self,
        session: &SessionId,
        cancellation: CancelToken,
    ) -> mpsc::Receiver<Vec<WebTerminalInfo>> {
        let (sender, receiver) = mpsc::channel(16);
        let listener = Arc::new(Notify::new());
        self.rosters
            .lock()
            .expect("terminal controller rosters poisoned")
            .entry(session.clone())
            .or_default()
            .push(Arc::clone(&listener));
        let controller = Arc::new(self.snapshotter());
        let session = session.clone();
        dsh_prelude::tokio::spawn(async move {
            let mut dirty = true;
            loop {
                if cancellation.is_aborted() {
                    break;
                }
                if dirty {
                    dirty = false;
                    if sender.send(controller.list(&session)).await.is_err() {
                        break;
                    }
                    continue;
                }
                dsh_prelude::tokio::select! {
                    _ = listener.notified() => dirty = true,
                    _ = cancellation.cancelled() => break,
                }
            }
        });
        receiver
    }

    /// Retain an existing terminal for a window without activating its Agent or taking input control.
    pub fn retain(
        &self,
        session: &SessionId,
        id: &WebTerminalId,
        cancellation: CancelToken,
    ) -> ControllerResult<super::retention::TerminalRetentionHold> {
        let owner = self
            .owners
            .lock()
            .expect("terminal controller owners poisoned")
            .get(session)
            .cloned();
        let Some(owner) = owner else {
            return Err(TerminalControllerError::Remote(
                RemoteError::terminal_unavailable("Terminal is closing or unavailable"),
            ));
        };
        if owner
            .closed_ids
            .lock()
            .expect("terminal closed ids poisoned")
            .contains(id)
            || owner.lifetime.is_aborted()
        {
            return Err(TerminalControllerError::Remote(
                RemoteError::terminal_unavailable("Terminal is closing or unavailable"),
            ));
        }
        let terminal = owner
            .terminals
            .lock()
            .expect("terminal session terminals poisoned")
            .get(id)
            .cloned();
        let Some(terminal) = terminal else {
            return Err(TerminalControllerError::Remote(
                RemoteError::terminal_unavailable("Terminal is closing or unavailable"),
            ));
        };
        terminal.retain(cancellation).map_err(|error| match error {
            super::retention::RetainError::Cancelled(error) => {
                TerminalControllerError::Cancelled(error.0)
            }
            super::retention::RetainError::Unavailable(error) => {
                TerminalControllerError::Remote(error)
            }
        })
    }

    /// Dispose one Session owner and every terminal it still owns.
    pub async fn dispose_owner(&self, session: &SessionId) -> ControllerResult<()> {
        let owner = self
            .owners
            .lock()
            .expect("terminal controller owners poisoned")
            .remove(session);
        let Some(owner) = owner else { return Ok(()) };
        owner.lifetime.abort("Terminal Session owner disposed");
        let terminals: Vec<_> = owner
            .terminals
            .lock()
            .expect("terminal session terminals poisoned")
            .drain()
            .map(|(_, terminal)| terminal)
            .collect();
        let mut errors = Vec::new();
        for terminal in terminals {
            if let Err(error) = terminal.dispose().await {
                errors.push(error);
            }
        }
        owner
            .allocations
            .lock()
            .expect("terminal allocations poisoned")
            .clear();
        self.changed(session);
        if errors.is_empty() {
            Ok(())
        } else {
            Err(TerminalControllerError::execution(format!(
                "Session terminal cleanup failed: {}",
                errors.join("; ")
            )))
        }
    }

    /// Dispose every owner when the host service unloads.
    pub async fn dispose(&self) -> ControllerResult<()> {
        self.lifetime.abort("Terminal controller disposed");
        let sessions: Vec<_> = self
            .owners
            .lock()
            .expect("terminal controller owners poisoned")
            .keys()
            .cloned()
            .collect();
        let mut errors = Vec::new();
        for session in sessions {
            if let Err(error) = self.dispose_owner(&session).await {
                errors.push(error.to_string());
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(TerminalControllerError::execution(format!(
                "Browser terminal cleanup failed: {}",
                errors.join("; ")
            )))
        }
    }

    fn snapshotter(&self) -> Snapshotter {
        Snapshotter {
            owners: self
                .owners
                .lock()
                .expect("terminal controller owners poisoned")
                .clone(),
        }
    }

    fn owner(&self, session: &SessionId) -> Arc<OwnedSession> {
        self.owners
            .lock()
            .expect("terminal controller owners poisoned")
            .entry(session.clone())
            .or_insert_with(|| Arc::new(OwnedSession::new()))
            .clone()
    }

    fn changed(&self, session: &SessionId) {
        if let Some(listeners) = self
            .rosters
            .lock()
            .expect("terminal controller rosters poisoned")
            .get(session)
        {
            for listener in listeners {
                listener.notify_waiters();
            }
        }
    }

    fn require_capacity(&self, owner: &OwnedSession) -> ControllerResult<()> {
        let count = owner
            .terminals
            .lock()
            .expect("terminal session terminals poisoned")
            .len()
            + owner
                .allocations
                .lock()
                .expect("terminal allocations poisoned")
                .len();
        if count >= self.config.max_terminals {
            return Err(TerminalControllerError::Remote(
                RemoteError::terminal_limit_reached(self.config.max_terminals),
            ));
        }
        Ok(())
    }

    async fn allocate(
        self: &Arc<Self>,
        session: &SessionId,
        owner: Arc<OwnedSession>,
        id: WebTerminalId,
        cancellation: &CancelToken,
        launch: TerminalLaunch,
    ) -> ControllerResult<Arc<BrowserTerminal>> {
        let spec = TerminalSpawnSpec {
            argv: launch.argv,
            cwd: launch.info.cwd.clone(),
            rows: launch.info.rows,
            cols: launch.info.cols,
            terminal_type: "xterm-256color".into(),
            env: launch.env,
            shell_activity: true,
            grace_ms: self.config.dispose_grace_ms,
        };
        let handle = self
            .runtime
            .spawn_terminal(spec, cancellation)
            .await
            .map_err(TerminalControllerError::Execution)?;
        cancellation
            .throw_if_aborted()
            .map_err(|error| TerminalControllerError::Cancelled(error.0))?;
        let terminal = BrowserTerminal::start(
            handle,
            launch.info,
            self.config.scrollback,
            self.config.max_buffered_bytes,
            launch.release,
        );
        owner
            .terminals
            .lock()
            .expect("terminal session terminals poisoned")
            .insert(id.clone(), Arc::clone(&terminal));
        owner
            .allocations
            .lock()
            .expect("terminal allocations poisoned")
            .remove(&id);

        let changed_controller = Arc::clone(self);
        let changed_session = session.clone();
        let closed_ids_id = id.clone();
        let closing_owner = Arc::clone(&owner);
        let closing = Arc::new(move || {
            closing_owner
                .closed_ids
                .lock()
                .expect("terminal closed ids poisoned")
                .insert(closed_ids_id.clone());
        });
        let closed_owner = Arc::clone(&owner);
        let closed_session = session.clone();
        let closed_id = id.clone();
        let closed_controller = Arc::clone(self);
        let closed = Arc::new(move || {
            closed_owner
                .terminals
                .lock()
                .expect("terminal session terminals poisoned")
                .remove(&closed_id);
            closed_controller.changed(&closed_session);
        });
        let failed = Arc::new(|error: String| {
            dsh_prelude::tracing::error!(error = %error, "Browser terminal cleanup failed");
        });
        terminal.monitor(
            super::retention::TerminalRetentionPolicy {
                unattended_timeout_ms: self.config.unattended_timeout_ms,
                activity_poll_interval_ms: self.config.activity_poll_interval_ms,
                cleanup_retry_ms: self.config.cleanup_retry_ms,
            },
            closing,
            closed,
            failed,
        );
        let listener_controller = Arc::clone(self);
        let listener_session = session.clone();
        terminal.set_state_listener(Arc::new(move || {
            listener_controller.changed(&listener_session)
        }));
        self.changed(session);
        self.require_open(&owner, &id)?;
        let _ = changed_controller;
        let _ = changed_session;
        Ok(terminal)
    }

    async fn user_launch(
        &self,
        session: &SessionId,
        request: &TerminalCreateRequest,
        id: WebTerminalId,
        cancellation: &CancelToken,
    ) -> ControllerResult<TerminalLaunch> {
        let cwd = self
            .runtime
            .ensure_working_directory(session, cancellation)
            .await
            .map_err(TerminalControllerError::Execution)?;
        let shell = match &request.shell_path {
            None => resolve_shell(
                self.runtime.as_ref(),
                self.config.shell.as_ref(),
                cancellation,
            )
            .await
            .map_err(|error| TerminalControllerError::execution(error.to_string()))?,
            Some(path) => self
                .shells(cancellation)
                .await?
                .into_iter()
                .find(|candidate| candidate.path == *path)
                .ok_or_else(|| {
                    TerminalControllerError::validation(
                        "Selected shell is not available in this execution environment",
                    )
                })?,
        };
        let env = BTreeMap::from([("DSH_SESSION_ID".to_owned(), session.clone())]);
        Ok(TerminalLaunch {
            argv: std::iter::once(shell.path.clone())
                .chain(shell.args.iter().cloned())
                .collect(),
            env,
            info: WebTerminalInfo {
                id,
                shell: shell.clone(),
                title: shell.name,
                cwd,
                cols: request.cols,
                rows: request.rows,
                state: TerminalProcessState::Running,
                exit_code: None,
                error: None,
                origin: TerminalParty::User,
                control: TerminalParty::User,
                sandbox_mode: None,
            },
            release: None,
        })
    }

    async fn agent_launch(
        &self,
        session: &SessionId,
        id: &WebTerminalId,
        request: &AgentTerminalRequest,
        cancellation: &CancelToken,
    ) -> ControllerResult<TerminalLaunch> {
        let cwd = match &request.cwd {
            Some(cwd) => cwd.clone(),
            None => self
                .runtime
                .ensure_working_directory(session, cancellation)
                .await
                .map_err(TerminalControllerError::Execution)?,
        };
        let shell = self
            .agent_shell(&request.preferred_shells, cancellation)
            .await?;
        let mut argv: Vec<String> = std::iter::once(shell.path.clone())
            .chain(shell.args.iter().cloned())
            .collect();
        if request.policy.mode != TerminalSandboxMode::DangerFullAccess {
            argv = self
                .runtime
                .confine(argv, request.policy.clone(), cancellation)
                .await
                .map_err(TerminalControllerError::Execution)?
                .ok_or_else(|| {
                    TerminalControllerError::validation(format!(
                        "Agent terminals in sandbox mode {:?} require a sandbox provider in the execution environment",
                        request.policy.mode
                    ))
                })?;
        }
        let environment = self
            .runtime
            .terminal_environment(cancellation)
            .await
            .map_err(|error| TerminalControllerError::execution(error.to_string()))?;
        let history_file = format!("/tmp/dsh-agent-history-{id}");
        let keeps_history = environment.platform == super::types::SubprocessPlatform::Posix
            && request.policy.mode == TerminalSandboxMode::WorkspaceWrite;
        let confined = environment.platform == super::types::SubprocessPlatform::Posix
            && request.policy.mode != TerminalSandboxMode::DangerFullAccess;
        let mut env = request.env.clone().unwrap_or_default();
        env.insert("DSH_SESSION_ID".into(), session.clone());
        if confined {
            env.insert(
                "HISTFILE".into(),
                if keeps_history {
                    history_file.clone()
                } else {
                    String::new()
                },
            );
        }
        let release = keeps_history.then(|| {
            let runtime = Arc::clone(&self.runtime);
            let grace_ms = self.config.dispose_grace_ms;
            Arc::new(move || {
                let runtime = Arc::clone(&runtime);
                let history_file = history_file.clone();
                Box::pin(async move {
                    if let Err(error) = runtime.remove_file(&history_file, grace_ms).await {
                        dsh_prelude::tracing::warn!(path = %history_file, error = %error, "Agent terminal history cleanup failed");
                    }
                }) as RetentionFuture<()>
            }) as super::terminal::ReleaseCallback
        });
        Ok(TerminalLaunch {
            argv,
            env,
            info: WebTerminalInfo {
                id: id.clone(),
                shell,
                title: request.title.clone(),
                cwd,
                cols: request.cols,
                rows: request.rows,
                state: TerminalProcessState::Running,
                exit_code: None,
                error: None,
                origin: TerminalParty::Agent,
                control: TerminalParty::Agent,
                sandbox_mode: Some(request.policy.mode),
            },
            release,
        })
    }

    async fn agent_shell(
        &self,
        preferred: &[String],
        cancellation: &CancelToken,
    ) -> ControllerResult<TerminalShell> {
        if !preferred.is_empty() {
            let shells = self.shells(cancellation).await?;
            for name in preferred {
                if let Some(shell) = find_shell(&shells, name) {
                    return Ok(shell);
                }
            }
        }
        resolve_shell(
            self.runtime.as_ref(),
            self.config.shell.as_ref(),
            cancellation,
        )
        .await
        .map_err(|error| TerminalControllerError::execution(error.to_string()))
    }

    fn terminal(
        &self,
        session: &SessionId,
        id: &WebTerminalId,
    ) -> ControllerResult<Arc<BrowserTerminal>> {
        let owner = self
            .owners
            .lock()
            .expect("terminal controller owners poisoned")
            .get(session)
            .cloned();
        let terminal = owner.as_ref().and_then(|owner| {
            owner
                .terminals
                .lock()
                .expect("terminal session terminals poisoned")
                .get(id)
                .cloned()
        });
        let Some(terminal) = terminal else {
            return Err(TerminalControllerError::Remote(
                RemoteError::terminal_unavailable("Terminal no longer exists in this Session"),
            ));
        };
        if let Some(owner) = owner {
            self.require_open(&owner, id)?;
        }
        Ok(terminal)
    }

    fn require_open(&self, owner: &OwnedSession, id: &WebTerminalId) -> ControllerResult<()> {
        if owner
            .closed_ids
            .lock()
            .expect("terminal closed ids poisoned")
            .contains(id)
        {
            return Err(TerminalControllerError::Remote(
                RemoteError::terminal_unavailable("Terminal was closed in this Session"),
            ));
        }
        Ok(())
    }

    fn dimensions(&self, cols: usize, rows: usize) -> ControllerResult<()> {
        if cols < 2 || cols > self.config.max_cols || rows < 1 || rows > self.config.max_rows {
            return Err(TerminalControllerError::validation(
                "Terminal dimensions exceed the configured limits",
            ));
        }
        Ok(())
    }
}

/// Cloneable immutable owner snapshot used by watch tasks without borrowing the controller across stream yields.
struct Snapshotter {
    owners: HashMap<SessionId, Arc<OwnedSession>>,
}

impl Snapshotter {
    fn list(&self, session: &SessionId) -> Vec<WebTerminalInfo> {
        let Some(owner) = self.owners.get(session) else {
            return Vec::new();
        };
        let mut terminals: Vec<_> = owner
            .terminals
            .lock()
            .expect("terminal session terminals poisoned")
            .values()
            .map(|terminal| terminal.info())
            .collect();
        terminals.extend(
            owner
                .allocations
                .lock()
                .expect("terminal allocations poisoned")
                .values()
                .cloned(),
        );
        terminals
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_validation_trims_and_bounds() {
        assert_eq!(terminal_title("  Build  ").unwrap(), "Build");
        assert!(terminal_title("   ").is_err());
        assert!(terminal_title(&"x".repeat(121)).is_err());
    }
}
