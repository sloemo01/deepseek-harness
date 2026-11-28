//! Confined access layers for source Sessions and the turn control around them.
//!
//! This ports the state machine of `host/source-access.ts`. Services that belong to the future
//! native host composition (agents, scoped tool registration, filesystem grants, sandbox policy)
//! are narrow ports rather than stubbed implementations; refusal behavior remains fail-closed.

use std::{
    collections::{HashMap, HashSet},
    fmt,
    future::Future,
    pin::Pin,
    sync::{Arc, Mutex, RwLock},
    time::{SystemTime, UNIX_EPOCH},
};

use async_trait::async_trait;
use dsh_experimental_liveshare_protocol::units::u083a::{
    IdentityTriple, ShareRpcActor, identity_key_of,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::units::u049d::{
    ForkRegistry, OwnerShare, SharedToolPaths, SharedToolTier, ViewerSessionMode,
    describe_shared_tool, is_expired, shared_tool_profile,
};

/// Where one source-access attempt came from; named in its diagnostic line.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WriteAccessTrigger {
    Publish,
    Restore,
    Mode,
    Reader,
    Prompt,
}

impl WriteAccessTrigger {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Publish => "publish",
            Self::Restore => "restore",
            Self::Mode => "mode",
            Self::Reader => "reader",
            Self::Prompt => "prompt",
        }
    }
}

/// Why one source-access installation did not happen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WriteAccessRefusal {
    NoLiveSession,
    NoLiveContext,
    NoSessionScope,
    NoFilesystem,
    NoToolRegistry,
    NoSandboxPolicy,
    NoWorkspaceRoot,
    NoSessionCwd,
    WorkspaceUnresolved,
    ShareGone,
    ShareReassigned,
    ShareModeChanged,
    ShareInactive,
}

impl WriteAccessRefusal {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NoLiveSession => "no-live-session",
            Self::NoLiveContext => "no-live-context",
            Self::NoSessionScope => "no-session-scope",
            Self::NoFilesystem => "no-filesystem",
            Self::NoToolRegistry => "no-tool-registry",
            Self::NoSandboxPolicy => "no-sandbox-policy",
            Self::NoWorkspaceRoot => "no-workspace-root",
            Self::NoSessionCwd => "no-session-cwd",
            Self::WorkspaceUnresolved => "workspace-unresolved",
            Self::ShareGone => "share-gone",
            Self::ShareReassigned => "share-reassigned",
            Self::ShareModeChanged => "share-mode-changed",
            Self::ShareInactive => "share-inactive",
        }
    }
}

/// Idempotent disposer shared by clones of one installation record.
#[derive(Clone)]
pub struct InstallationDisposer {
    callback: Arc<Mutex<Option<Box<dyn FnOnce() + Send>>>>,
}

impl fmt::Debug for InstallationDisposer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("InstallationDisposer")
    }
}

impl InstallationDisposer {
    pub fn new(callback: impl FnOnce() + Send + 'static) -> Self {
        Self {
            callback: Arc::new(Mutex::new(Some(Box::new(callback)))),
        }
    }

    pub fn noop() -> Self {
        Self::new(|| {})
    }

    pub fn dispose(&self) {
        let callback = match self.callback.lock() {
            Ok(mut callback) => callback.take(),
            Err(poisoned) => poisoned.into_inner().take(),
        };
        if let Some(callback) = callback {
            callback();
        }
    }
}

/// One replacement registration that failed after the guard itself was installed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolRegistrationFailure {
    pub tool: String,
    pub error: String,
}

/// One confined source-session access layer. Execution behavior is owned by the scoped tool
/// registry behind [`SourceAccessInstaller`]; this record carries exactly the usability facts the
/// source-access state machine reads.
#[derive(Clone, Debug)]
pub struct SourceSessionAccessInstallation {
    /// Stable identity of this installation, used when lifetime disposal compares records.
    pub id: String,
    pub read_confined: bool,
    pub write_confined: bool,
    pub refusal: Option<String>,
    pub registration_failure: Option<ToolRegistrationFailure>,
    disposer: InstallationDisposer,
}

impl SourceSessionAccessInstallation {
    pub fn new(
        read_confined: bool,
        write_confined: bool,
        refusal: Option<String>,
        registration_failure: Option<ToolRegistrationFailure>,
        disposer: InstallationDisposer,
    ) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            read_confined,
            write_confined,
            refusal,
            registration_failure,
            disposer,
        }
    }

    pub fn dispose(&self) {
        self.disposer.dispose();
    }
}

/// What one source-access attempt did.
#[derive(Clone, Debug)]
pub enum WriteAccessOutcome {
    Installed {
        installation: SourceSessionAccessInstallation,
    },
    Kept {
        installation: SourceSessionAccessInstallation,
    },
    Refused {
        reason: WriteAccessRefusal,
    },
}

/// One admitted tool execution, reduced to the fields the confinement decision needs.
#[derive(Clone, Debug, PartialEq)]
pub struct ForkToolExecution {
    pub name: String,
    pub arguments: Value,
    pub agent_id: Option<String>,
}

/// The paths one tool call names, as every enforcement installation reads them.
pub type ForkToolPaths = SharedToolPaths;

/// The Session facts source access reads. A live agent can exist without this object; that is the
/// exact `no-live-session`/`no-live-context` distinction of the TypeScript host.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LiveSessionView {
    pub cwd: Option<String>,
}

/// One live Agent and its scoped context as the host composition exposes them.
#[derive(Clone)]
pub struct LiveAgentView {
    pub status: Option<String>,
    pub session: Option<LiveSessionView>,
    /// Scope key of the live agent context. `None` means either no live context or a context whose
    /// Cordis scope cannot be read; `apply` reports those as distinct refusal steps.
    pub scope_key: Option<String>,
    pub has_context: bool,
    /// Owner cancellation callback. The boolean is `keepInbox`, matching `cancel(..., {keepInbox})`.
    pub cancel: Option<Arc<dyn Fn(bool) + Send + Sync>>,
}

impl fmt::Debug for LiveAgentView {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LiveAgentView")
            .field("status", &self.status)
            .field("session", &self.session)
            .field("scope_key", &self.scope_key)
            .field("has_context", &self.has_context)
            .finish_non_exhaustive()
    }
}

/// Agent facts supplied by an `agent/created` listener. Passing these pins installation to the exact
/// agent whose announcement is running, rather than a later lookup result.
#[derive(Clone, Debug, Default)]
pub struct SourceAccessReady {
    pub session: Option<LiveSessionView>,
    pub scope_key: Option<String>,
    pub has_context: bool,
}

/// Filesystem resolution seam needed before installing a layer.
#[async_trait]
pub trait SourceAccessFs: Send + Sync {
    /// Resolve the granted workspace root. The returned value is the canonical granted root.
    async fn resolve(&self, root: &str) -> Result<String, String>;
}

/// Scoped tool surface seam. A deployment definition is only evidence when it is visible in the
/// Session's own scope; registering a replacement returns whether the scope accepted it.
pub trait SourceToolSurface: Send + Sync {
    fn has_deployment_tool(&self, name: &str, scope_key: &str) -> bool;
    fn register_replacement(&self, name: &str, scope_key: &str) -> Result<(), String>;
}

/// Per-execution attribution callback. An unattributable execution is confined by the host adapter.
pub type ConfinedExecutionCallback = Arc<dyn Fn(&ForkToolExecution) -> bool + Send + Sync>;
/// Dynamic write-tier check read for every write operation, never a captured publish-time answer.
pub type MayWriteCallback = Arc<dyn Fn() -> bool + Send + Sync>;
/// Re-reads Relay authorization for every active share over the source before an operation acts.
pub type RefreshAuthorizationCallback =
    Arc<dyn Fn() -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;
/// Re-resolves the source Session's sandbox workspace root for each confined operation.
pub type ResolveWorkspaceRootCallback = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// Input one source-access installer receives. Write execution callbacks are intentionally host
/// callbacks, not captured policy snapshots, so a narrowing share is re-read per operation.
pub struct SourceAccessInstallRequest {
    pub session_id: String,
    pub scope_key: String,
    pub granted_root: String,
    pub cwd: String,
    pub write: bool,
    pub write_may_write: Option<MayWriteCallback>,
    pub refresh_authorization: RefreshAuthorizationCallback,
    pub confined_execution: ConfinedExecutionCallback,
    pub resolve_workspace_root: ResolveWorkspaceRootCallback,
}

/// Installer seam for the real scoped replacements owned by the tool-runtime migration.
pub trait SourceAccessInstaller: Send + Sync {
    fn install(&self, request: &SourceAccessInstallRequest) -> SourceSessionAccessInstallation;
}

/// Installer implementing the same confinement registration facts over the narrow tool surface.
pub struct SharedSurfaceInstaller {
    pub tools: Arc<dyn SourceToolSurface>,
}

impl SourceAccessInstaller for SharedSurfaceInstaller {
    fn install(&self, request: &SourceAccessInstallRequest) -> SourceSessionAccessInstallation {
        let mut refusal = None;
        let mut registration_failure = None;
        let mut read_confined = false;
        let mut write_confined = false;
        if !self.tools.has_deployment_tool("read", &request.scope_key) {
            refusal = Some("tool-unavailable".to_owned());
        } else {
            match self.tools.register_replacement("read", &request.scope_key) {
                Ok(()) => read_confined = true,
                Err(error) => {
                    registration_failure = Some(ToolRegistrationFailure {
                        tool: "read".to_owned(),
                        error,
                    });
                    refusal = Some("register-refused".to_owned());
                }
            }
        }
        if request.write && self.tools.has_deployment_tool("write", &request.scope_key) {
            match self.tools.register_replacement("write", &request.scope_key) {
                Ok(()) => write_confined = true,
                Err(error) => {
                    if registration_failure.is_none() {
                        registration_failure = Some(ToolRegistrationFailure {
                            tool: "write".to_owned(),
                            error,
                        });
                    }
                }
            }
        }
        if request.write && self.tools.has_deployment_tool("edit", &request.scope_key) {
            if let Err(error) = self.tools.register_replacement("edit", &request.scope_key) {
                if registration_failure.is_none() {
                    registration_failure = Some(ToolRegistrationFailure {
                        tool: "edit".to_owned(),
                        error,
                    });
                }
            }
        }
        SourceSessionAccessInstallation::new(
            read_confined,
            write_confined,
            if read_confined { None } else { refusal },
            registration_failure,
            InstallationDisposer::noop(),
        )
    }
}

/// Relay authority in the exact shape `source-access.ts` consumes.
#[async_trait]
pub trait SourceRelayAuthorityPort: Send + Sync {
    fn drivable_mode_of(&self, share_id: &str) -> Option<ViewerSessionMode>;
    fn viewer_admitted(&self, share_id: &str, viewer: &IdentityTriple) -> bool;
    async fn refresh_relay_access(&self, share_id: &str);
}

/// Host composition seam consumed by source access.
#[async_trait]
pub trait SourceAccessHostPort: Send + Sync {
    fn live_agent(&self, session_id: &str) -> Option<LiveAgentView>;
    async fn activate_session(&self, session_id: &str) -> Result<(), String>;
    fn filesystem(&self) -> Option<Arc<dyn SourceAccessFs>>;
    fn tool_surface(&self) -> Option<Arc<dyn SourceToolSurface>>;
    fn has_sandbox_policy(&self) -> bool;
    fn workspace_root(&self, session_id: &str) -> Option<String>;
    /// Whether one tool execution belongs to a turn a share viewer started.
    fn confined_execution(&self, execution: &ForkToolExecution) -> bool;
    fn installer(&self, tools: Arc<dyn SourceToolSurface>) -> Arc<dyn SourceAccessInstaller> {
        Arc::new(SharedSurfaceInstaller { tools })
    }
    fn register_lifetime(&self, scope_key: &str, callback: Box<dyn FnOnce() + Send>);
    fn disposed(&self) -> bool;
    fn access_changed(&self);
    fn turn_is_viewer_driven(&self, session_id: &str) -> bool;
}

/// Bring one Session's Agent up through the composition's activation path and wait for it.
pub async fn activate_session(
    host: &Arc<dyn SourceAccessHostPort>,
    session_id: &str,
) -> Result<(), String> {
    host.activate_session(session_id).await.map_err(|error| {
        if error.is_empty() {
            format!(
                "activating session {session_id} failed: the agent lookup answered with nothing"
            )
        } else {
            error
        }
    })
}

/// The paths one tool call names, as every enforcement installation in this host reads them.
pub fn fork_tool_paths(execution: &ForkToolExecution) -> ForkToolPaths {
    describe_shared_tool(&execution.name, &execution.arguments)
}

/// Dependency bundle for the confined source-access state machine.
#[derive(Clone)]
pub struct SourceAccessDeps {
    pub host: Arc<dyn SourceAccessHostPort>,
    pub owner_shares: Arc<RwLock<HashMap<String, OwnerShare>>>,
    pub forks: Arc<ForkRegistry>,
    pub relay: Arc<dyn SourceRelayAuthorityPort>,
}

/// Confined access layer and turn control one host's source Sessions carry.
#[derive(Clone)]
pub struct SourceAccess {
    deps: SourceAccessDeps,
    installations: Arc<RwLock<HashMap<String, SourceSessionAccessInstallation>>>,
    preparing_sources: Arc<Mutex<HashSet<String>>>,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| time.as_millis() as i64)
        .unwrap_or(0)
}

fn primary_session_id_of(share: &OwnerShare) -> &str {
    share.session_ids.first().map(String::as_str).unwrap_or("")
}

impl SourceAccess {
    pub fn new(deps: SourceAccessDeps) -> Self {
        Self {
            deps,
            installations: Arc::new(RwLock::new(HashMap::new())),
            preparing_sources: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    fn active_shares_of(&self, session_id: &str) -> Vec<OwnerShare> {
        self.deps
            .owner_shares
            .read()
            .map(|shares| {
                shares
                    .values()
                    .filter(|share| {
                        share.session_ids.iter().any(|id| id == session_id)
                            && !is_expired(share.expires_at.as_deref(), now_ms())
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    fn session_needs_write(&self, session_id: &str) -> bool {
        self.active_shares_of(session_id)
            .iter()
            .any(|share| share.session_mode == ViewerSessionMode::Write)
    }

    fn session_writable(&self, session_id: &str) -> bool {
        self.session_needs_write(session_id)
            && self.active_shares_of(session_id).iter().any(|share| {
                self.deps.relay.drivable_mode_of(&share.share_id) == Some(ViewerSessionMode::Write)
            })
    }

    fn installation_of(&self, session_id: &str) -> Option<SourceSessionAccessInstallation> {
        self.installations.read().ok()?.get(session_id).cloned()
    }

    fn source_access_usable(&self, session_id: &str, mode: ViewerSessionMode) -> bool {
        let Some(installed) = self.installation_of(session_id) else {
            return false;
        };
        if !installed.read_confined {
            return false;
        }
        if mode == ViewerSessionMode::Write {
            installed.write_confined
        } else {
            !installed.write_confined
        }
    }

    fn refused_source_access(
        &self,
        share: &OwnerShare,
        trigger: WriteAccessTrigger,
        reason: WriteAccessRefusal,
    ) -> WriteAccessOutcome {
        if std::env::var("LIVESHARE_VIEWER_DEBUG").ok().as_deref() == Some("1") {
            tracing::warn!(
                "[liveshare] source access not installed trigger={} share={} session={} reason={}",
                trigger.as_str(),
                share.share_id,
                primary_session_id_of(share),
                reason.as_str()
            );
        }
        WriteAccessOutcome::Refused { reason }
    }

    /// Install the access layer one share's source Session needs.
    pub async fn apply(
        &self,
        share: &OwnerShare,
        session_id: &str,
        ready: Option<&SourceAccessReady>,
        trigger: WriteAccessTrigger,
    ) -> WriteAccessOutcome {
        let wanted = if self.session_needs_write(session_id) {
            ViewerSessionMode::Write
        } else {
            ViewerSessionMode::View
        };
        let active = self.active_shares_of(session_id);
        let recorded = self.installation_of(session_id);
        if !active.is_empty() && self.source_access_usable(session_id, wanted) {
            if let Some(installation) = recorded {
                return WriteAccessOutcome::Kept { installation };
            }
        }
        if let Some(recorded) = recorded {
            recorded.dispose();
        }
        if let Ok(mut installations) = self.installations.write() {
            installations.remove(session_id);
        }

        // A caller handling `agent/created` supplies the arriving agent; otherwise the composition's
        // lazy agent lookup is read exactly once here.
        let live = if ready.is_none() {
            self.deps.host.live_agent(session_id)
        } else {
            None
        };
        let session = ready
            .and_then(|ready| ready.session.clone())
            .or_else(|| live.as_ref().and_then(|live| live.session.clone()));
        let has_context = ready
            .map(|ready| ready.has_context)
            .unwrap_or_else(|| live.as_ref().is_some_and(|live| live.has_context));
        let scope_key = ready
            .and_then(|ready| ready.scope_key.clone())
            .or_else(|| live.as_ref().and_then(|live| live.scope_key.clone()));
        let fs = self.deps.host.filesystem();
        let tools = self.deps.host.tool_surface();
        let has_sandbox_policy = self.deps.host.has_sandbox_policy();
        let root = self.deps.host.workspace_root(session_id);
        let cwd = session.as_ref().and_then(|session| session.cwd.clone());
        if session.is_none() {
            return self.refused_source_access(share, trigger, WriteAccessRefusal::NoLiveSession);
        }
        if !has_context {
            return self.refused_source_access(share, trigger, WriteAccessRefusal::NoLiveContext);
        }
        let Some(scope_key) = scope_key else {
            return self.refused_source_access(share, trigger, WriteAccessRefusal::NoSessionScope);
        };
        let Some(fs) = fs else {
            return self.refused_source_access(share, trigger, WriteAccessRefusal::NoFilesystem);
        };
        let Some(tools) = tools else {
            return self.refused_source_access(share, trigger, WriteAccessRefusal::NoToolRegistry);
        };
        if !has_sandbox_policy {
            return self.refused_source_access(share, trigger, WriteAccessRefusal::NoSandboxPolicy);
        }
        let Some(root) = root else {
            return self.refused_source_access(share, trigger, WriteAccessRefusal::NoWorkspaceRoot);
        };
        let Some(cwd) = cwd else {
            return self.refused_source_access(share, trigger, WriteAccessRefusal::NoSessionCwd);
        };
        let granted = match fs.resolve(&root).await {
            Ok(granted) => granted,
            Err(_) => {
                return self.refused_source_access(
                    share,
                    trigger,
                    WriteAccessRefusal::WorkspaceUnresolved,
                );
            }
        };

        let current = self
            .deps
            .owner_shares
            .read()
            .ok()
            .and_then(|shares| shares.get(&share.share_id).cloned());
        let Some(current) = current else {
            return self.refused_source_access(share, trigger, WriteAccessRefusal::ShareGone);
        };
        if !current.session_ids.iter().any(|id| id == session_id) {
            return self.refused_source_access(share, trigger, WriteAccessRefusal::ShareReassigned);
        }
        let needs_write = self.session_needs_write(session_id);
        if needs_write != (wanted == ViewerSessionMode::Write) {
            return self.refused_source_access(
                share,
                trigger,
                WriteAccessRefusal::ShareModeChanged,
            );
        }
        if self.active_shares_of(session_id).is_empty() {
            return self.refused_source_access(share, trigger, WriteAccessRefusal::ShareInactive);
        }
        let concurrent = self.installation_of(session_id);
        if self.source_access_usable(session_id, wanted) {
            if let Some(installation) = concurrent {
                return WriteAccessOutcome::Kept { installation };
            }
        }
        if let Some(concurrent) = concurrent {
            concurrent.dispose();
        }
        if let Ok(mut installations) = self.installations.write() {
            installations.remove(session_id);
        }

        let installer = self.deps.host.installer(tools);
        let session_for_write = session_id.to_owned();
        let access_for_write = self.clone();
        let write_may_write: MayWriteCallback =
            Arc::new(move || access_for_write.session_writable(&session_for_write));
        let session_for_refresh = session_id.to_owned();
        let access_for_refresh = self.clone();
        let refresh_authorization: RefreshAuthorizationCallback = Arc::new(move || {
            let access = access_for_refresh.clone();
            let session = session_for_refresh.clone();
            Box::pin(async move {
                for current in access.active_shares_of(&session) {
                    access
                        .deps
                        .relay
                        .refresh_relay_access(&current.share_id)
                        .await;
                }
            })
        });
        let host_for_execution = self.deps.host.clone();
        let confined_execution: ConfinedExecutionCallback =
            Arc::new(move |execution| host_for_execution.confined_execution(execution));
        let host_for_policy = self.deps.host.clone();
        let session_for_policy = session_id.to_owned();
        let resolve_workspace_root: ResolveWorkspaceRootCallback =
            Arc::new(move || host_for_policy.workspace_root(&session_for_policy));
        let installation = installer.install(&SourceAccessInstallRequest {
            session_id: session_id.to_owned(),
            scope_key: scope_key.clone(),
            granted_root: granted,
            cwd,
            write: needs_write,
            write_may_write: needs_write.then_some(write_may_write),
            refresh_authorization,
            confined_execution,
            resolve_workspace_root,
        });
        if let Ok(mut installations) = self.installations.write() {
            installations.insert(session_id.to_owned(), installation.clone());
        }
        self.deps.host.access_changed();
        let lifetime_installation = installation.clone();
        let installations = self.installations.clone();
        let host = self.deps.host.clone();
        let session = session_id.to_owned();
        self.deps.host.register_lifetime(
            &scope_key,
            Box::new(move || {
                lifetime_installation.dispose();
                if let Ok(mut installed) = installations.write() {
                    if installed
                        .get(&session)
                        .is_some_and(|current| current.id == lifetime_installation.id)
                    {
                        installed.remove(&session);
                    }
                }
                host.access_changed();
            }),
        );
        if !installation.read_confined {
            let refusal = installation
                .refusal
                .as_deref()
                .unwrap_or("tool-unavailable");
            let error = installation
                .registration_failure
                .as_ref()
                .map(|failure| format!(" error={}", failure.error))
                .unwrap_or_default();
            tracing::warn!(
                "[liveshare] source session not confined share={} refusal={}{}",
                share.share_id,
                refusal,
                error
            );
        } else if let Some(failure) = &installation.registration_failure {
            tracing::warn!(
                "[liveshare] source session {} not confined share={} error={}",
                failure.tool,
                share.share_id,
                failure.error
            );
        } else if std::env::var("LIVESHARE_VIEWER_DEBUG").ok().as_deref() == Some("1") {
            tracing::warn!(
                "[liveshare] source access installed trigger={} share={} session={} tier={}",
                trigger.as_str(),
                share.share_id,
                session_id,
                if needs_write { "write" } else { "view" }
            );
        }
        WriteAccessOutcome::Installed { installation }
    }

    /// Why one source Session of a share is not confined for driving, or None while it is.
    pub fn confinement_refusal(&self, share_id: &str, session_id: &str) -> Option<String> {
        let share_exists = self
            .deps
            .owner_shares
            .read()
            .map(|shares| shares.contains_key(share_id))
            .unwrap_or(false);
        if !share_exists {
            return Some("share-unknown".to_owned());
        }
        let Some(mode) = self.deps.relay.drivable_mode_of(share_id) else {
            return Some("share-mode-unknown".to_owned());
        };
        let Some(access) = self.installation_of(session_id) else {
            return Some("layer-absent".to_owned());
        };
        if !access.read_confined {
            return Some("layer-read-unconfined".to_owned());
        }
        if mode == ViewerSessionMode::Write && !access.write_confined {
            return Some("layer-write-unconfined".to_owned());
        }
        None
    }

    /// Whether one source Session of a share carries a usable confined access layer right now.
    pub fn confined(&self, share_id: &str, session_id: &str) -> bool {
        self.confinement_refusal(share_id, session_id).is_none()
    }

    /// The recorded installation's own refusal code for one source Session.
    pub fn refusal_of(&self, share_id: &str, session_id: &str) -> Option<String> {
        let share_exists = self
            .deps
            .owner_shares
            .read()
            .map(|shares| shares.contains_key(share_id))
            .unwrap_or(false);
        if !share_exists {
            return None;
        }
        self.installation_of(session_id)
            .and_then(|installation| installation.refusal)
    }

    /// Stop child work whose grant is being narrowed or removed.
    pub fn cancel_child_turns(&self, share_id: &str, viewer: Option<&ShareRpcActor>) {
        for child in self.deps.forks.list_for_share(share_id) {
            if let Some(viewer) = viewer {
                let viewer_key = identity_key_of(&IdentityTriple {
                    provider_id: viewer.provider_id.clone(),
                    tenant_id: viewer.tenant_id.clone(),
                    subject_id: viewer.subject_id.clone(),
                });
                let creator_key = identity_key_of(&IdentityTriple {
                    provider_id: child.creator.provider_id.clone(),
                    tenant_id: child.creator.tenant_id.clone(),
                    subject_id: child.creator.subject_id.clone(),
                });
                if creator_key != viewer_key {
                    continue;
                }
            }
            if let Some(live) = self.deps.host.live_agent(&child.child_session_id) {
                if let Some(cancel) = live.cancel {
                    cancel(false);
                }
            }
        }
    }

    /// The recorded child may use only tools its share currently permits.
    pub fn child_tool_authorized(&self, child_session_id: &str, tool: &str) -> bool {
        let Some(child) = self.deps.forks.find(child_session_id) else {
            return false;
        };
        if self.deps.host.disposed() || child.revoked_at.is_some() {
            return false;
        }
        let share = self
            .deps
            .owner_shares
            .read()
            .ok()
            .and_then(|shares| shares.get(&child.share_id).cloned());
        let Some(share) = share else {
            return false;
        };
        let Some(mode) = self.deps.relay.drivable_mode_of(&child.share_id) else {
            return false;
        };
        if is_expired(share.expires_at.as_deref(), now_ms())
            || !self.deps.relay.viewer_admitted(
                &child.share_id,
                &IdentityTriple {
                    provider_id: child.creator.provider_id.clone(),
                    tenant_id: child.creator.tenant_id.clone(),
                    subject_id: child.creator.subject_id.clone(),
                },
            )
        {
            return false;
        }
        let Some(profile) = shared_tool_profile(tool) else {
            return false;
        };
        profile.tier == SharedToolTier::View || mode == ViewerSessionMode::Write
    }

    /// Stop whatever turns one share's source Sessions are running when those turns belong to it.
    pub fn cancel_share_turn(&self, share_id: &str) {
        let share = self
            .deps
            .owner_shares
            .read()
            .ok()
            .and_then(|shares| shares.get(share_id).cloned());
        let Some(share) = share else {
            return;
        };
        for session_id in &share.session_ids {
            let Some(live) = self.deps.host.live_agent(session_id) else {
                continue;
            };
            if live.status.as_deref() != Some("running") {
                continue;
            }
            if !self.deps.host.turn_is_viewer_driven(session_id) {
                continue;
            }
            tracing::warn!(
                "[liveshare] cancelling source turn share={} session={}",
                share_id,
                session_id
            );
            if let Some(cancel) = live.cancel {
                cancel(true);
            }
        }
    }

    /// Make one Session's layer match the shares it still has.
    pub fn reconcile_session_access(&self, session_id: &str) {
        let shares = self.active_shares_of(session_id);
        let Some(target) = shares.first().cloned() else {
            if let Some(installed) = self.installation_of(session_id) {
                installed.dispose();
                if let Ok(mut installations) = self.installations.write() {
                    installations.remove(session_id);
                }
                self.deps.host.access_changed();
            }
            return;
        };
        let wanted = if shares
            .iter()
            .any(|share| share.session_mode == ViewerSessionMode::Write)
        {
            ViewerSessionMode::Write
        } else {
            ViewerSessionMode::View
        };
        if self.source_access_usable(session_id, wanted) {
            return;
        }
        let access = self.clone();
        let session_id = session_id.to_owned();
        tokio::spawn(async move {
            let _ = access
                .apply(&target, &session_id, None, WriteAccessTrigger::Mode)
                .await;
        });
    }

    /// Prepare one share's source Session for driving, waiting only for activation it needs.
    pub async fn prepare_source_session(
        &self,
        session_id: &str,
        trigger: WriteAccessTrigger,
    ) -> Result<(), String> {
        activate_session(&self.deps.host, session_id).await?;
        let share = self
            .deps
            .owner_shares
            .read()
            .map(|shares| {
                shares
                    .values()
                    .find(|candidate| candidate.session_ids.iter().any(|id| id == session_id))
                    .cloned()
            })
            .ok()
            .flatten();
        let Some(share) = share else {
            return Ok(());
        };
        if self.source_access_usable(session_id, share.session_mode) {
            return Ok(());
        }
        let _ = self.apply(&share, session_id, None, trigger).await;
        Ok(())
    }

    /// Start preparing one share's source Session, at most once at a time, without waiting.
    pub fn prepare_source_for_reader(&self, share_id: &str) {
        if self.deps.host.disposed() {
            return;
        }
        let share = self
            .deps
            .owner_shares
            .read()
            .ok()
            .and_then(|shares| shares.get(share_id).cloned());
        let Some(share) = share else {
            return;
        };
        let primary = primary_session_id_of(&share).to_owned();
        let confinement = self.confinement_refusal(share_id, &primary);
        if confinement.is_none() {
            return;
        }
        let confinement = confinement.unwrap_or_default();
        if !matches!(
            confinement.as_str(),
            "layer-absent"
                | "layer-read-unconfined"
                | "layer-write-unconfined"
                | "share-mode-unknown"
        ) {
            if std::env::var("LIVESHARE_VIEWER_DEBUG").ok().as_deref() == Some("1") {
                tracing::warn!(
                    "[liveshare] source not prepared trigger=reader share={} session={} reason={}",
                    share_id,
                    primary,
                    confinement
                );
            }
            return;
        }
        {
            let mut preparing = match self.preparing_sources.lock() {
                Ok(preparing) => preparing,
                Err(poisoned) => poisoned.into_inner(),
            };
            if preparing.contains(&primary) {
                return;
            }
            preparing.insert(primary.clone());
        }
        let access = self.clone();
        let share_id = share_id.to_owned();
        let primary_for_task = primary.clone();
        tokio::spawn(async move {
            if let Err(error) = access
                .prepare_source_session(&primary_for_task, WriteAccessTrigger::Reader)
                .await
            {
                tracing::warn!(
                    "[liveshare] preparing the source failed share={}: {}",
                    share_id,
                    error
                );
            }
            if let Ok(mut preparing) = access.preparing_sources.lock() {
                preparing.remove(&primary_for_task);
            }
        });
    }

    /// The paths one tool call names, as every enforcement installation reads them.
    pub fn fork_tool_paths(&self, execution: &ForkToolExecution) -> ForkToolPaths {
        fork_tool_paths(execution)
    }
}

/// Build source access. This free function mirrors the TypeScript factory name.
pub fn create_source_access(deps: SourceAccessDeps) -> SourceAccess {
    SourceAccess::new(deps)
}

/// Read one error value's message for a diagnostic this host logs.
pub fn error_message(error: &(dyn std::error::Error + 'static)) -> String {
    error.to_string()
}

/// Read an arbitrary diagnostic value as JavaScript `String(error)` would.
pub fn error_message_value(error: &Value) -> String {
    match error {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// Bridge the concrete source-access state machine into the owner-operation port. Keeping this
/// adaptation beside `SourceAccess` prevents `owner-share-operations` from depending on the
/// internal write-trigger enum while preserving the exact trigger names crossing the host boundary.
#[async_trait]
impl crate::units::u059a::owner_operations::SourceAccessOperationsPort for SourceAccess {
    async fn apply_source_access(
        &self,
        share: &OwnerShare,
        session_id: &str,
        trigger: &'static str,
    ) {
        let trigger = match trigger {
            "publish" => WriteAccessTrigger::Publish,
            "restore" => WriteAccessTrigger::Restore,
            "mode" => WriteAccessTrigger::Mode,
            "reader" => WriteAccessTrigger::Reader,
            _ => WriteAccessTrigger::Prompt,
        };
        let _ = self.apply(share, session_id, None, trigger).await;
    }

    fn source_confined(&self, share_id: &str, session_id: &str) -> bool {
        self.confined(share_id, session_id)
    }

    fn cancel_share_turn(&self, share_id: &str) {
        SourceAccess::cancel_share_turn(self, share_id)
    }

    fn cancel_child_turns(&self, share_id: &str, viewer: Option<&ShareRpcActor>) {
        SourceAccess::cancel_child_turns(self, share_id, viewer)
    }

    fn reconcile_source_access(&self, session_id: &str) {
        self.reconcile_session_access(session_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn share(session_id: &str) -> OwnerShare {
        OwnerShare {
            share_id: "share".into(),
            session_ids: vec![session_id.into()],
            session_title: session_id.into(),
            access_mode: crate::units::u049d::AccessMode::Open,
            link: String::new(),
            relay: "https://relay.example".into(),
            gateway_token: "token".into(),
            allowed_subject_ids: Vec::new(),
            access: None,
            revision: 1,
            created_at: "2026-01-01T00:00:00.000Z".into(),
            expires_at: None,
            allows_fork: false,
            session_mode: ViewerSessionMode::View,
            viewer_plugins: None,
            viewer_plugin_access: None,
            online: true,
        }
    }

    struct RefusalHost {
        live: Option<LiveAgentView>,
    }

    #[async_trait]
    impl SourceAccessHostPort for RefusalHost {
        fn live_agent(&self, _session_id: &str) -> Option<LiveAgentView> {
            self.live.clone()
        }
        async fn activate_session(&self, _session_id: &str) -> Result<(), String> {
            Ok(())
        }
        fn filesystem(&self) -> Option<Arc<dyn SourceAccessFs>> {
            None
        }
        fn tool_surface(&self) -> Option<Arc<dyn SourceToolSurface>> {
            None
        }
        fn has_sandbox_policy(&self) -> bool {
            false
        }
        fn workspace_root(&self, _session_id: &str) -> Option<String> {
            None
        }
        fn confined_execution(&self, _execution: &ForkToolExecution) -> bool {
            true
        }
        fn register_lifetime(&self, _scope_key: &str, _callback: Box<dyn FnOnce() + Send>) {}
        fn disposed(&self) -> bool {
            false
        }
        fn access_changed(&self) {}
        fn turn_is_viewer_driven(&self, _session_id: &str) -> bool {
            true
        }
    }

    struct RefusalRelay;

    #[async_trait]
    impl SourceRelayAuthorityPort for RefusalRelay {
        fn drivable_mode_of(&self, _share_id: &str) -> Option<ViewerSessionMode> {
            Some(ViewerSessionMode::View)
        }
        fn viewer_admitted(&self, _share_id: &str, _viewer: &IdentityTriple) -> bool {
            true
        }
        async fn refresh_relay_access(&self, _share_id: &str) {}
    }

    fn access_with(host: RefusalHost) -> SourceAccess {
        SourceAccess::new(SourceAccessDeps {
            host: Arc::new(host),
            owner_shares: Arc::new(RwLock::new(HashMap::new())),
            forks: Arc::new(ForkRegistry::new(
                std::env::temp_dir().join(format!("forks-{}.json", uuid::Uuid::new_v4())),
            )),
            relay: Arc::new(RefusalRelay),
        })
    }

    #[tokio::test]
    async fn source_access_reports_the_first_guard_in_order() {
        let share = share("session");
        let no_agent = access_with(RefusalHost { live: None })
            .apply(&share, "session", None, WriteAccessTrigger::Publish)
            .await;
        assert!(matches!(
            no_agent,
            WriteAccessOutcome::Refused {
                reason: WriteAccessRefusal::NoLiveSession
            }
        ));

        let no_context = access_with(RefusalHost {
            live: Some(LiveAgentView {
                status: Some("running".into()),
                session: Some(LiveSessionView::default()),
                scope_key: None,
                has_context: false,
                cancel: None,
            }),
        })
        .apply(&share, "session", None, WriteAccessTrigger::Publish)
        .await;
        assert!(matches!(
            no_context,
            WriteAccessOutcome::Refused {
                reason: WriteAccessRefusal::NoLiveContext
            }
        ));

        let no_scope = access_with(RefusalHost {
            live: Some(LiveAgentView {
                status: Some("running".into()),
                session: Some(LiveSessionView::default()),
                scope_key: None,
                has_context: true,
                cancel: None,
            }),
        })
        .apply(&share, "session", None, WriteAccessTrigger::Publish)
        .await;
        assert!(matches!(
            no_scope,
            WriteAccessOutcome::Refused {
                reason: WriteAccessRefusal::NoSessionScope
            }
        ));
    }

    #[test]
    fn paths_come_from_shared_tool_surface() {
        let execution = ForkToolExecution {
            name: "read".into(),
            arguments: json!({"file_path":"src/lib.rs"}),
            agent_id: None,
        };
        let paths = fork_tool_paths(&execution);
        assert_eq!(paths.paths, Some(vec!["src/lib.rs".to_owned()]));
        assert!(!paths.no_file_effect);
        let unknown = ForkToolExecution {
            name: "unknown".into(),
            arguments: json!({}),
            agent_id: None,
        };
        assert_eq!(fork_tool_paths(&unknown).paths, None);
    }
}
