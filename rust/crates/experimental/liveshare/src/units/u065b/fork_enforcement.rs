//! Host enforcement wiring for shared source Sessions and forked children.
//!
//! The TypeScript implementation plugs these decisions into Cordis' scoped tool registry,
//! waterfall bus, agent registry, filesystem service, and sandbox-policy service. Those product
//! services are still being migrated by other units, so this module exposes narrow async facades
//! for exactly the operations this enforcement layer consumes. The policy itself is complete
//! here: registration order, fail-closed unwind, argument validation, canonical-path delegation,
//! write-intent ordering, verdict binding to one execution token, and exact denial text.

use std::{
    collections::{HashMap, HashSet},
    fmt,
    future::Future,
    pin::Pin,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use async_trait::async_trait;
use serde_json::{Value, json};

use crate::units::u049d::{
    ForkCeiling, ForkToolDecision, ForkToolRefusal, ForkToolRequest, RUN_CODE_NAME,
    SHARED_TOOL_PROFILES, SharedToolPaths, SharedToolProfile, SharedToolTier, fork_tool_decision,
    fork_tool_denial, outside_workspace_denial, read_only_fork_ceiling, rewrite_shared_tool_call,
    shared_edit_arguments, shared_tool_call, with_default_search_root, write_fork_ceiling,
};

/// Boxed future used by the local host-service facades.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Asynchronous authorization-refresh callback. Its error propagates out of the tool body exactly
/// like a rejected TypeScript refresh promise: a stale or unreachable grant must never be ignored.
pub type AsyncVoidCallback =
    Arc<dyn Fn() -> BoxFuture<'static, Result<(), HarnessError>> + Send + Sync>;

/// Build an asynchronous callback without every caller repeating the pinning glue.
pub fn async_void_callback<F, Fut>(callback: F) -> AsyncVoidCallback
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<(), HarnessError>> + Send + 'static,
{
    Arc::new(move || Box::pin(callback()))
}

/// Runtime identity of one execution. TypeScript uses a per-dispatch `symbol`; the native port
/// uses a unique opaque integer with the same one-execution semantics.
pub type ExecutionToken = u64;

/// Cancellation signal facade. Filesystem backends can observe it while resolving or writing.
#[derive(Clone, Debug, Default)]
pub struct CancelSignal {
    cancelled: Arc<AtomicBool>,
}

impl CancelSignal {
    pub fn cancelled() -> Self {
        let signal = Self::default();
        signal.cancel();
        signal
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

/// Structured failure thrown by a confined tool body.
#[derive(Clone, Debug, PartialEq)]
pub struct HarnessError {
    pub name: String,
    pub code: String,
    pub message: String,
}

impl HarnessError {
    pub fn new(
        name: impl Into<String>,
        code: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            name: name.into(),
            code: code.into(),
            message: message.into(),
        }
    }
}

impl fmt::Display for HarnessError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for HarnessError {}

fn invalid_args(message: impl Into<String>) -> HarnessError {
    HarnessError::new("ToolArgsError", "INVALID_ARGS", message)
}

fn fs_sandbox_denied(message: impl Into<String>) -> HarnessError {
    HarnessError::new("FsError", "FS_SANDBOX_DENIED", message)
}

fn fork_not_permitted(message: impl Into<String>) -> HarnessError {
    HarnessError::new(
        "LiveshareForkDeniedError",
        "FORK_TOOL_NOT_PERMITTED",
        message,
    )
}

/// Canonical resolved filesystem target.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FsTarget {
    /// Canonical path consumed by containment and by native filesystem calls.
    pub canonical_path: String,
    /// Presentation spelling used in operator-facing refusals.
    pub display_path: String,
}

impl FsTarget {
    pub fn new(path: impl Into<String>) -> Self {
        let path = path.into();
        Self {
            canonical_path: path.clone(),
            display_path: path,
        }
    }
}

impl From<String> for FsTarget {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl From<&str> for FsTarget {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl fmt::Display for FsTarget {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.display_path)
    }
}

/// Opaque filesystem version carried through observation and intent.
pub type FsVersion = Value;
/// Opaque write intent produced by the `fs/write-intent` or `fs/edit-intent` waterfall.
pub type FsWriteIntent = Value;
/// Opaque sandbox policy resolved after write-intent listeners settle.
pub type SandboxExecutionPolicy = Value;

#[derive(Clone, Debug, PartialEq)]
pub struct FsWriteOutcome {
    pub operation: String,
    pub before: Option<String>,
    pub after: String,
    pub version: FsVersion,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FsEditOutcome {
    pub before: String,
    pub after: String,
    pub version: FsVersion,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FsEditRequest {
    pub old_string: String,
    pub new_string: String,
    pub replace_all: bool,
}

/// Path resolution and text writes as the host filesystem capability exposes them.
#[async_trait]
pub trait ForkEnforcementFs: Send + Sync {
    async fn resolve(
        &self,
        path: &str,
        cwd: Option<&str>,
        signal: CancelSignal,
    ) -> Result<FsTarget, HarnessError>;
    fn contains(&self, parent: &FsTarget, child: &FsTarget) -> bool;
    /// Canonical spelling a subprocess in this filesystem's world opens for `target`.
    fn process_path(&self, target: &FsTarget) -> String;
    async fn write_text(
        &self,
        target: &FsTarget,
        content: &str,
        expected: Option<FsWriteIntent>,
        signal: CancelSignal,
        sandbox_policy: SandboxExecutionPolicy,
    ) -> Result<FsWriteOutcome, HarnessError>;
    async fn edit_text(
        &self,
        target: &FsTarget,
        edit: FsEditRequest,
        expected: Option<FsWriteIntent>,
        signal: CancelSignal,
        sandbox_policy: SandboxExecutionPolicy,
    ) -> Result<FsEditOutcome, HarnessError>;
}

/// One execution as the tool runtime presents it to guards and tool bodies.
#[derive(Clone, Debug)]
pub struct ToolExecution {
    pub name: String,
    pub arguments: Value,
    pub agent_id: Option<String>,
    pub token: Option<ExecutionToken>,
    pub turn: Option<u64>,
    pub signal: CancelSignal,
}

impl ToolExecution {
    pub fn named(name: impl Into<String>, arguments: Value) -> Self {
        Self {
            name: name.into(),
            arguments,
            agent_id: None,
            token: None,
            turn: None,
            signal: CancelSignal::default(),
        }
    }
}

/// Tool invocation result. Confined tools preserve the deployment tool's own result value.
pub type ToolResult = Result<Value, HarnessError>;

/// A tool definition visible to the host. `identity` is the native analogue of object identity:
/// no-effect passthrough tools are trusted only while exactly the vouched definition answers.
#[async_trait]
pub trait ToolDefinition: Send + Sync {
    fn name(&self) -> &str;
    fn identity(&self) -> usize;
    async fn execute(&self, args: Value, execution: &ToolExecution) -> ToolResult;
}

/// Disposer returned by registry and event registrations.
#[derive(Clone)]
pub struct RegistrationDisposer {
    dispose: Arc<dyn Fn() + Send + Sync>,
}

impl RegistrationDisposer {
    pub fn new(dispose: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            dispose: Arc::new(dispose),
        }
    }

    pub fn noop() -> Self {
        Self::new(|| {})
    }

    pub fn dispose(&self) {
        (self.dispose)()
    }
}

impl fmt::Debug for RegistrationDisposer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("RegistrationDisposer")
    }
}

/// Guard result: a monotonic structured refusal, or no objection.
pub type ToolGuard =
    Arc<dyn Fn(&ToolExecution) -> Option<crate::units::u049d::ForkToolDenial> + Send + Sync>;

fn limits_uninstalled_denial() -> crate::units::u049d::ForkToolDenial {
    fork_tool_denial(
        "read-only execution limits are not installed for this fork",
        crate::units::u049d::LiveshareForkDeniedCode::LimitsUninstalled,
    )
}

struct PersistentForkInstallation {
    generation: u64,
    guard: ToolGuard,
    teardown: Arc<dyn Fn() + Send + Sync>,
}

/// Owner of one child context's persistent guard.
///
/// The TypeScript implementation stores this owner directly on the child Cordis context. Rust host
/// integration supplies it through [`EnforcementContext::fork_guard_owner`] so replacement can
/// publish a new decision without unregistering the monotonic guard itself. While no installation
/// is current, the persistent guard fails closed with the exact limits-uninstalled refusal.
pub struct ForkGuardOwner {
    installation: Mutex<Option<PersistentForkInstallation>>,
    persistent_registration: Mutex<Option<RegistrationDisposer>>,
    next_generation: AtomicU64,
}

impl Default for ForkGuardOwner {
    fn default() -> Self {
        Self {
            installation: Mutex::new(None),
            persistent_registration: Mutex::new(None),
            next_generation: AtomicU64::new(1),
        }
    }
}

impl ForkGuardOwner {
    fn ensure_persistent_guard(self: &Arc<Self>, tools: &dyn ToolRegistry) -> bool {
        if self
            .persistent_registration
            .lock()
            .ok()
            .is_some_and(|registration| registration.is_some())
        {
            return true;
        }
        let owner = self.clone();
        let proxy: ToolGuard = Arc::new(move |execution| {
            let installation = owner.installation.lock().ok().and_then(|installation| {
                installation
                    .as_ref()
                    .map(|installation| installation.guard.clone())
            });
            match installation {
                Some(guard) => guard(execution),
                None => Some(limits_uninstalled_denial()),
            }
        });
        let Some(registration) = tools.register_guard(proxy) else {
            return false;
        };
        if let Ok(mut held) = self.persistent_registration.lock() {
            *held = Some(registration);
        }
        true
    }

    /// Dispose the currently published installation, if one exists. The teardown runs after the
    /// mutex is released so it may inspect or mutate enforcement state without re-entering the owner.
    fn dispose_current_installation(&self) {
        let installation = self
            .installation
            .lock()
            .ok()
            .and_then(|mut installation| installation.take());
        if let Some(installation) = installation {
            (installation.teardown)();
        }
    }

    fn publish(&self, guard: ToolGuard, teardown: Arc<dyn Fn() + Send + Sync>) -> u64 {
        let generation = self.next_generation.fetch_add(1, Ordering::SeqCst);
        if let Ok(mut installation) = self.installation.lock() {
            *installation = Some(PersistentForkInstallation {
                generation,
                guard,
                teardown,
            });
        }
        generation
    }

    /// Release only the installation published under `generation`; an obsolete disposer cannot
    /// release a successor, matching the identity check in the TypeScript owner object.
    fn release_installation(&self, generation: u64) {
        let installation = self.installation.lock().ok().and_then(|mut installation| {
            if installation
                .as_ref()
                .is_some_and(|current| current.generation == generation)
            {
                installation.take()
            } else {
                None
            }
        });
        if let Some(installation) = installation {
            (installation.teardown)();
        }
    }
}

/// Scoped tool registry operations consumed by the enforcement layer.
pub trait ToolRegistry: Send + Sync {
    fn get(&self, name: &str, scope: Option<&str>) -> Option<Arc<dyn ToolDefinition>>;
    fn register(
        &self,
        definition: Arc<dyn ToolDefinition>,
    ) -> Result<RegistrationDisposer, HarnessError>;
    fn register_guard(&self, guard: ToolGuard) -> Option<RegistrationDisposer>;
}

/// Listener whose future must settle before the pre-execute pipeline continues.
pub type ToolExecutionListener = Arc<dyn Fn(ToolExecution) -> BoxFuture<'static, ()> + Send + Sync>;
/// Synchronous listener observing a settled execution.
pub type ToolResultListener = Arc<dyn Fn(ToolExecution) + Send + Sync>;

/// Context facade consumed by enforcement. Implementations are required to preserve Cordis'
/// ordering contract: every registered pre-execute listener settles before the guard and tool
/// dispatch continue, and `tools/result` fires once that exact execution settles.
#[async_trait]
pub trait EnforcementContext: Send + Sync {
    fn tools(&self) -> Arc<dyn ToolRegistry>;
    /// Scope key this context was registered into. Absence is a fail-closed installation refusal.
    fn scope_key(&self) -> Option<String> {
        None
    }
    async fn waterfall(
        &self,
        event: &str,
        target: &FsTarget,
        execution: &ToolExecution,
    ) -> Option<FsWriteIntent>;
    fn emit_fs_observed(&self, target: &FsTarget, version: FsVersion, execution: &ToolExecution);
    fn on_tools_pre_execute(&self, listener: ToolExecutionListener)
    -> Option<RegistrationDisposer>;
    fn on_tools_result(&self, listener: ToolResultListener) -> Option<RegistrationDisposer>;
    /// Persistent guard owner stored by the host integration for one child context. Supplying this
    /// is required for exact reinstall semantics; without it this module uses a direct guard facade
    /// whose scope teardown must own removal.
    fn fork_guard_owner(&self) -> Option<Arc<ForkGuardOwner>> {
        None
    }
}

/// Fork-registry operations the enforcement installation depends on.
pub trait ForkRegistry: Send + Sync {
    fn enforcement_installed(&self, child_session_id: &str) -> bool;
    fn enforced_ceiling(&self, child_session_id: &str) -> Option<ForkCeiling>;
    fn install_enforcement(&self, child_session_id: &str, ceiling: ForkCeiling) -> bool;
    fn release_enforcement(&self, child_session_id: &str);
}

/// Read the paths one execution names.
pub type DescribeToolExecution = Arc<dyn Fn(&ToolExecution) -> SharedToolPaths + Send + Sync>;
/// Resolve the current complete sandbox policy.
pub type ResolvePolicy = Arc<dyn Fn() -> SandboxExecutionPolicy + Send + Sync>;
/// Whether the current shares still allow writing.
pub type MayWrite = Arc<dyn Fn() -> bool + Send + Sync>;
/// Whether one execution belongs to a viewer-started turn.
pub type ConfinedExecution = Arc<dyn Fn(&ToolExecution) -> bool + Send + Sync>;
/// Per-tool grant check.
pub type AuthorizedTool = Arc<dyn Fn(&str) -> bool + Send + Sync>;

pub type ForkToolPaths = SharedToolPaths;

/// Why a source Session carries no usable confined layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceSessionAccessRefusal {
    /// The deployment exposes no read tool definition to replace.
    ToolUnavailable,
    /// The replacement could not be registered in the Session's scope.
    RegisterRefused,
}

impl SourceSessionAccessRefusal {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ToolUnavailable => "tool-unavailable",
            Self::RegisterRefused => "register-refused",
        }
    }
}

/// A confined tool whose registration a scope refused, with the error that scope raised.
#[derive(Clone, Debug, PartialEq)]
pub struct ForkToolRegistrationFailure {
    pub tool: String,
    pub error: HarnessError,
}

/// What installing the source-session access layer achieved.
pub struct SourceSessionAccessInstallation {
    disposers: Mutex<Vec<RegistrationDisposer>>,
    pub read_confined: bool,
    pub write_confined: bool,
    pub refusal: Option<SourceSessionAccessRefusal>,
    pub registration_failure: Option<ForkToolRegistrationFailure>,
}

impl SourceSessionAccessInstallation {
    /// Release the guard and every replacement this installation registered.
    pub fn dispose(&self) {
        let disposers = self
            .disposers
            .lock()
            .map(|held| held.clone())
            .unwrap_or_default();
        for disposer in disposers.iter().rev() {
            disposer.dispose();
        }
    }
}

impl fmt::Debug for SourceSessionAccessInstallation {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SourceSessionAccessInstallation")
            .field("read_confined", &self.read_confined)
            .field("write_confined", &self.write_confined)
            .field("refusal", &self.refusal)
            .field("registration_failure", &self.registration_failure)
            .finish()
    }
}

/// Write gate of a Session some share may write.
#[derive(Clone)]
pub struct SourceWriteGate {
    pub may_write: MayWrite,
}

/// The Session whose access is confined, plus every authority needed to judge one execution.
#[derive(Clone)]
pub struct SourceSessionAccess {
    pub session_id: String,
    pub context: Arc<dyn EnforcementContext>,
    pub scope: String,
    pub granted_root: FsTarget,
    pub cwd: String,
    pub resolve_policy: ResolvePolicy,
    pub fs: Arc<dyn ForkEnforcementFs>,
    pub tools: Arc<dyn ToolRegistry>,
    pub describe: DescribeToolExecution,
    pub write: Option<SourceWriteGate>,
    pub refresh_authorization: Option<AsyncVoidCallback>,
    /// Absent means every execution is confined, matching the TypeScript fail-closed default.
    pub confined_execution: Option<ConfinedExecution>,
}

/// Everything one fork child's limit is installed from.
#[derive(Clone)]
pub struct ForkEnforcementTarget {
    pub child_session_id: String,
    pub child_context: Arc<dyn EnforcementContext>,
    pub child_scope: String,
    pub granted_root: FsTarget,
    pub cwd: String,
    pub resolve_policy: ResolvePolicy,
    pub fs: Arc<dyn ForkEnforcementFs>,
    pub tools: Arc<dyn ToolRegistry>,
    pub forks: Arc<dyn ForkRegistry>,
    pub describe: DescribeToolExecution,
    pub write: bool,
    pub authorized: Option<AuthorizedTool>,
    pub refresh_authorized: Option<AsyncVoidCallback>,
}

/// Host arguments forwarded to one child installation.
#[derive(Clone)]
pub struct ForkEnforcementHost {
    pub forks: Arc<dyn ForkRegistry>,
    pub describe: DescribeToolExecution,
    pub write: bool,
    pub authorized: Option<AuthorizedTool>,
    pub refresh_authorized: Option<AsyncVoidCallback>,
}

/// What one installation could not do, for the caller that states the refusal itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ForkEnforcementFailure {
    pub registration: Option<ForkToolRegistrationFailure>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EnforcementFlavor {
    Source,
    Fork,
}

struct EnforcementState {
    flavor: EnforcementFlavor,
    context: Arc<dyn EnforcementContext>,
    scope: String,
    granted_root: FsTarget,
    cwd: String,
    resolve_policy: ResolvePolicy,
    fs: Arc<dyn ForkEnforcementFs>,
    tools: Arc<dyn ToolRegistry>,
    describe: DescribeToolExecution,
    refresh_authorization: Option<AsyncVoidCallback>,
    confined_execution: Option<ConfinedExecution>,
    write_gate: Option<MayWrite>,
    child_session_id: Option<String>,
    forks: Option<Arc<dyn ForkRegistry>>,
    authorized: Option<AuthorizedTool>,
    installed: Mutex<HashSet<String>>,
    passthrough: Mutex<HashMap<String, Arc<dyn ToolDefinition>>>,
    verdicts: Mutex<HashMap<ExecutionToken, Vec<String>>>,
}

impl EnforcementState {
    fn confined(&self, execution: &ToolExecution) -> bool {
        self.confined_execution
            .as_ref()
            .is_none_or(|confined| confined(execution))
    }

    fn deployment_of(&self, name: &str) -> Option<Arc<dyn ToolDefinition>> {
        self.context
            .tools()
            .get(name, Some(&self.scope))
            .or_else(|| self.tools.get(name, None))
    }

    async fn refresh(&self) -> Result<(), HarnessError> {
        if let Some(refresh) = &self.refresh_authorization {
            refresh().await?;
        }
        Ok(())
    }

    fn require_authorized(&self, tool: &str) -> Result<(), HarnessError> {
        let Some(child_session_id) = &self.child_session_id else {
            return Ok(());
        };
        let Some(forks) = &self.forks else {
            return Ok(());
        };
        if !forks.enforcement_installed(child_session_id)
            || self
                .authorized
                .as_ref()
                .is_some_and(|authorized| !authorized(tool))
        {
            return Err(fork_not_permitted(
                "this fork no longer holds permission for this tool",
            ));
        }
        Ok(())
    }

    fn require_may_write(&self) -> Result<(), HarnessError> {
        if self
            .write_gate
            .as_ref()
            .is_some_and(|may_write| !may_write())
        {
            return Err(fork_not_permitted(
                "this share does not allow writing this Session",
            ));
        }
        Ok(())
    }
}

fn source_state(target: &SourceSessionAccess) -> Arc<EnforcementState> {
    Arc::new(EnforcementState {
        flavor: EnforcementFlavor::Source,
        context: target.context.clone(),
        scope: target.scope.clone(),
        granted_root: target.granted_root.clone(),
        cwd: target.cwd.clone(),
        resolve_policy: target.resolve_policy.clone(),
        fs: target.fs.clone(),
        tools: target.tools.clone(),
        describe: target.describe.clone(),
        refresh_authorization: target.refresh_authorization.clone(),
        confined_execution: target.confined_execution.clone(),
        write_gate: target.write.as_ref().map(|gate| gate.may_write.clone()),
        child_session_id: None,
        forks: None,
        authorized: None,
        installed: Mutex::new(HashSet::new()),
        passthrough: Mutex::new(HashMap::new()),
        verdicts: Mutex::new(HashMap::new()),
    })
}

fn fork_state(target: &ForkEnforcementTarget) -> Arc<EnforcementState> {
    Arc::new(EnforcementState {
        flavor: EnforcementFlavor::Fork,
        context: target.child_context.clone(),
        scope: target.child_scope.clone(),
        granted_root: target.granted_root.clone(),
        cwd: target.cwd.clone(),
        resolve_policy: target.resolve_policy.clone(),
        fs: target.fs.clone(),
        tools: target.tools.clone(),
        describe: target.describe.clone(),
        refresh_authorization: target.refresh_authorized.clone(),
        confined_execution: None,
        write_gate: None,
        child_session_id: Some(target.child_session_id.clone()),
        forks: Some(target.forks.clone()),
        authorized: target.authorized.clone(),
        installed: Mutex::new(HashSet::new()),
        passthrough: Mutex::new(HashMap::new()),
        verdicts: Mutex::new(HashMap::new()),
    })
}

/// Refuse a resolved target that the granted root does not contain.
pub fn assert_granted(
    fs: &Arc<dyn ForkEnforcementFs>,
    root: &FsTarget,
    candidate: &FsTarget,
    operation: &str,
) -> Result<(), HarnessError> {
    if fs.contains(root, candidate) {
        return Ok(());
    }
    Err(fs_sandbox_denied(format!(
        "cannot {} \"{}\": it is not inside the workspace this session was granted",
        operation, candidate.display_path
    )))
}

async fn resolve_granted(
    state: &EnforcementState,
    path: &str,
    operation: &str,
    signal: CancelSignal,
) -> Result<String, HarnessError> {
    let candidate = state.fs.resolve(path, Some(&state.cwd), signal).await?;
    assert_granted(&state.fs, &state.granted_root, &candidate, operation)?;
    Ok(state.fs.process_path(&candidate))
}

fn args_error_prefix(state: &EnforcementState) -> &'static str {
    match state.flavor {
        EnforcementFlavor::Source => "a shared session",
        EnforcementFlavor::Fork => "a fork",
    }
}

fn read_denial_message(state: &EnforcementState) -> HarnessError {
    match state.flavor {
        EnforcementFlavor::Source => fs_sandbox_denied(
            "a shared session may only read inside the workspace this session was granted",
        ),
        EnforcementFlavor::Fork => {
            fs_sandbox_denied("a fork may only read inside the workspace it was granted")
        }
    }
}

fn write_denial_message(state: &EnforcementState) -> HarnessError {
    match state.flavor {
        EnforcementFlavor::Source => fs_sandbox_denied(
            "a shared session may only write inside the workspace this session was granted",
        ),
        EnforcementFlavor::Fork => {
            fs_sandbox_denied("a fork may only write inside the workspace it was granted")
        }
    }
}

fn next_tool_identity() -> usize {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed) as usize
}

struct ConfinedSharedTool {
    identity: usize,
    profile: SharedToolProfile,
    deployment: Arc<dyn ToolDefinition>,
    state: Arc<EnforcementState>,
}

#[async_trait]
impl ToolDefinition for ConfinedSharedTool {
    fn name(&self) -> &str {
        self.profile.name
    }

    fn identity(&self) -> usize {
        self.identity
    }

    async fn execute(&self, args: Value, execution: &ToolExecution) -> ToolResult {
        if self.state.flavor == EnforcementFlavor::Source && !self.state.confined(execution) {
            return self.deployment.execute(args, execution).await;
        }
        self.state.refresh().await?;
        if self.state.flavor == EnforcementFlavor::Fork {
            self.state.require_authorized(self.profile.name)?;
        }
        let input = if args.is_object() { args } else { json!({}) };
        let Some(call) = shared_tool_call(self.profile.name, &input) else {
            return Err(invalid_args(format!(
                "{} may only use {} with the paths it declares",
                args_error_prefix(&self.state),
                self.profile.name
            )));
        };
        let named: Vec<String> = if call.paths.is_empty() && self.profile.defaults_to_workspace {
            vec![self.state.cwd.clone()]
        } else {
            call.paths.clone()
        };
        let mut canonical = Vec::with_capacity(named.len());
        for path in &named {
            if self.state.flavor == EnforcementFlavor::Source {
                canonical.push(
                    resolve_granted(&self.state, path, "read", execution.signal.clone()).await?,
                );
            } else {
                let candidate = self
                    .state
                    .fs
                    .resolve(path, Some(&self.state.cwd), execution.signal.clone())
                    .await?;
                if !self.state.fs.contains(&self.state.granted_root, &candidate) {
                    return Err(read_denial_message(&self.state));
                }
                canonical.push(self.state.fs.process_path(&candidate));
            }
        }
        if self.state.flavor == EnforcementFlavor::Fork {
            self.state.require_authorized(self.profile.name)?;
        }
        self.deployment
            .execute(rewrite_shared_tool_call(&call, &canonical), execution)
            .await
    }
}

struct ConfinedWriteTool {
    identity: usize,
    deployment: Arc<dyn ToolDefinition>,
    state: Arc<EnforcementState>,
}

#[async_trait]
impl ToolDefinition for ConfinedWriteTool {
    fn name(&self) -> &str {
        "write"
    }

    fn identity(&self) -> usize {
        self.identity
    }

    async fn execute(&self, args: Value, execution: &ToolExecution) -> ToolResult {
        if self.state.flavor == EnforcementFlavor::Source && !self.state.confined(execution) {
            return self.deployment.execute(args, execution).await;
        }
        let input = if args.is_object() {
            args.clone()
        } else {
            json!({})
        };
        let requested = input.get("file_path").and_then(Value::as_str);
        let content = input.get("content").and_then(Value::as_str);
        if self.state.flavor == EnforcementFlavor::Source {
            self.state.refresh().await?;
            self.state.require_may_write()?;
        }
        let (Some(requested), Some(content)) = (requested, content) else {
            return Err(invalid_args(format!(
                "{} may only write a named file with text content",
                args_error_prefix(&self.state)
            )));
        };
        if requested.is_empty() {
            return Err(invalid_args(format!(
                "{} may only write a named file with text content",
                args_error_prefix(&self.state)
            )));
        }
        if self.state.flavor == EnforcementFlavor::Fork {
            self.state.refresh().await?;
            self.state.require_authorized("write")?;
        }
        let candidate = self
            .state
            .fs
            .resolve(requested, Some(&self.state.cwd), execution.signal.clone())
            .await?;
        if self.state.flavor == EnforcementFlavor::Source {
            assert_granted(
                &self.state.fs,
                &self.state.granted_root,
                &candidate,
                "write",
            )?;
        } else if !self.state.fs.contains(&self.state.granted_root, &candidate) {
            return Err(write_denial_message(&self.state));
        }
        let intent = self
            .state
            .context
            .waterfall("fs/write-intent", &candidate, execution)
            .await;
        self.state.refresh().await?;
        let policy = (self.state.resolve_policy)();
        if self.state.flavor == EnforcementFlavor::Source {
            self.state.require_may_write()?;
        } else {
            self.state.require_authorized("write")?;
        }
        let outcome = self
            .state
            .fs
            .write_text(
                &candidate,
                content,
                intent,
                execution.signal.clone(),
                policy,
            )
            .await?;
        self.state
            .context
            .emit_fs_observed(&candidate, outcome.version.clone(), execution);
        Ok(json!({
            "path": requested,
            "operation": outcome.operation,
            "before": outcome.before,
            "after": outcome.after,
        }))
    }
}

struct ConfinedEditTool {
    identity: usize,
    deployment: Arc<dyn ToolDefinition>,
    state: Arc<EnforcementState>,
}

#[async_trait]
impl ToolDefinition for ConfinedEditTool {
    fn name(&self) -> &str {
        "edit"
    }

    fn identity(&self) -> usize {
        self.identity
    }

    async fn execute(&self, args: Value, execution: &ToolExecution) -> ToolResult {
        if self.state.flavor == EnforcementFlavor::Source && !self.state.confined(execution) {
            return self.deployment.execute(args, execution).await;
        }
        if self.state.flavor == EnforcementFlavor::Source {
            self.state.refresh().await?;
            self.state.require_may_write()?;
        }
        let Some(edit) = shared_edit_arguments(&args) else {
            return Err(invalid_args(format!(
                "{} may only edit a named file by replacing non-empty text",
                args_error_prefix(&self.state)
            )));
        };
        // The fork oracle validates the model-facing edit arguments before refreshing authority;
        // an unparsable call is an argument error even if the grant was narrowed meanwhile.
        if self.state.flavor == EnforcementFlavor::Fork {
            self.state.refresh().await?;
            self.state.require_authorized("edit")?;
        }
        let candidate = self
            .state
            .fs
            .resolve(
                &edit.file_path,
                Some(&self.state.cwd),
                execution.signal.clone(),
            )
            .await?;
        if self.state.flavor == EnforcementFlavor::Source {
            assert_granted(
                &self.state.fs,
                &self.state.granted_root,
                &candidate,
                "write",
            )?;
        } else if !self.state.fs.contains(&self.state.granted_root, &candidate) {
            return Err(write_denial_message(&self.state));
        }
        let intent = self
            .state
            .context
            .waterfall("fs/edit-intent", &candidate, execution)
            .await;
        self.state.refresh().await?;
        let policy = (self.state.resolve_policy)();
        if self.state.flavor == EnforcementFlavor::Source {
            self.state.require_may_write()?;
        } else {
            self.state.require_authorized("edit")?;
        }
        let outcome = self
            .state
            .fs
            .edit_text(
                &candidate,
                FsEditRequest {
                    old_string: edit.old_string,
                    new_string: edit.new_string,
                    replace_all: edit.replace_all,
                },
                intent,
                execution.signal.clone(),
                policy,
            )
            .await?;
        self.state
            .context
            .emit_fs_observed(&candidate, outcome.version.clone(), execution);
        Ok(json!({
            "path": self.state.fs.process_path(&candidate),
            "before": outcome.before,
            "after": outcome.after,
        }))
    }
}

fn register_confined(
    state: &Arc<EnforcementState>,
    name: &str,
    definition: Arc<dyn ToolDefinition>,
    disposers: &mut Vec<RegistrationDisposer>,
    failure: &mut Option<ForkToolRegistrationFailure>,
) -> bool {
    match state.context.tools().register(definition) {
        Ok(raw_release) => {
            if let Ok(mut installed) = state.installed.lock() {
                installed.insert(name.to_owned());
            }
            let release_state = state.clone();
            let release_name = name.to_owned();
            disposers.push(RegistrationDisposer::new(move || {
                if let Ok(mut installed) = release_state.installed.lock() {
                    installed.remove(&release_name);
                }
                raw_release.dispose();
            }));
            true
        }
        Err(error) => {
            if failure.is_none() {
                *failure = Some(ForkToolRegistrationFailure {
                    tool: name.to_owned(),
                    error,
                });
            }
            false
        }
    }
}

fn install_shared_tool(
    state: &Arc<EnforcementState>,
    profile: SharedToolProfile,
    disposers: &mut Vec<RegistrationDisposer>,
    failure: &mut Option<ForkToolRegistrationFailure>,
) -> Option<()> {
    let deployment = state.deployment_of(profile.name)?;
    if profile.no_file_effect {
        if let Ok(mut passthrough) = state.passthrough.lock() {
            passthrough.insert(profile.name.to_owned(), deployment);
        }
        return None;
    }
    let confined = Arc::new(ConfinedSharedTool {
        identity: next_tool_identity(),
        profile,
        deployment,
        state: state.clone(),
    });
    register_confined(state, profile.name, confined, disposers, failure).then_some(())
}

fn install_write_tool(
    state: &Arc<EnforcementState>,
    deployment: Arc<dyn ToolDefinition>,
    disposers: &mut Vec<RegistrationDisposer>,
    failure: &mut Option<ForkToolRegistrationFailure>,
) -> bool {
    register_confined(
        state,
        "write",
        Arc::new(ConfinedWriteTool {
            identity: next_tool_identity(),
            deployment,
            state: state.clone(),
        }),
        disposers,
        failure,
    )
}

fn install_edit_tool(
    state: &Arc<EnforcementState>,
    deployment: Arc<dyn ToolDefinition>,
    disposers: &mut Vec<RegistrationDisposer>,
    failure: &mut Option<ForkToolRegistrationFailure>,
) -> bool {
    register_confined(
        state,
        "edit",
        Arc::new(ConfinedEditTool {
            identity: next_tool_identity(),
            deployment,
            state: state.clone(),
        }),
        disposers,
        failure,
    )
}

fn unwind(disposers: &[RegistrationDisposer]) {
    for disposer in disposers.iter().rev() {
        disposer.dispose();
    }
}

fn source_guard(state: Arc<EnforcementState>) -> ToolGuard {
    Arc::new(move |execution| {
        if !state.confined(execution) {
            return None;
        }
        if execution.name == RUN_CODE_NAME {
            return None;
        }
        if state
            .installed
            .lock()
            .ok()
            .is_some_and(|installed| installed.contains(&execution.name))
        {
            return None;
        }
        let passthrough = state
            .passthrough
            .lock()
            .ok()
            .and_then(|passthrough| passthrough.get(&execution.name).cloned());
        if let Some(deployment) = passthrough {
            if state
                .deployment_of(&execution.name)
                .is_some_and(|visible| visible.identity() == deployment.identity())
            {
                return None;
            }
        }
        Some(fork_tool_denial(
            format!("a shared session may not use {}", execution.name),
            crate::units::u049d::LiveshareForkDeniedCode::ToolNotPermitted,
        ))
    })
}

/// Confine every viewer-started turn of one shared Session to its granted workspace.
pub fn install_source_session_access(
    target: SourceSessionAccess,
) -> SourceSessionAccessInstallation {
    let state = source_state(&target);
    let mut disposers = Vec::new();
    let mut registration_failure = None;
    let mut refusal = None;

    if state.deployment_of("read").is_none() {
        refusal = Some(SourceSessionAccessRefusal::ToolUnavailable);
    }

    for profile in SHARED_TOOL_PROFILES {
        if profile.tier != SharedToolTier::View {
            continue;
        }
        let before = registration_failure.clone();
        install_shared_tool(&state, profile, &mut disposers, &mut registration_failure);
        if profile.name == "read"
            && registration_failure
                .as_ref()
                .is_some_and(|failure| failure.tool == "read")
            && before.as_ref().is_none_or(|old| old.tool != "read")
        {
            refusal = Some(SourceSessionAccessRefusal::RegisterRefused);
        }
    }

    if target.write.is_some() {
        if let Some(deployment) = state.deployment_of("write") {
            install_write_tool(
                &state,
                deployment,
                &mut disposers,
                &mut registration_failure,
            );
        }
        if let Some(deployment) = state.deployment_of("edit") {
            install_edit_tool(
                &state,
                deployment,
                &mut disposers,
                &mut registration_failure,
            );
        }
    }

    if let Some(guard) = state
        .context
        .tools()
        .register_guard(source_guard(state.clone()))
    {
        disposers.push(guard);
    }
    let read_confined = state
        .installed
        .lock()
        .ok()
        .is_some_and(|installed| installed.contains("read"));
    let write_confined = state
        .installed
        .lock()
        .ok()
        .is_some_and(|installed| installed.contains("write"));
    SourceSessionAccessInstallation {
        disposers: Mutex::new(disposers),
        read_confined,
        write_confined,
        refusal: if read_confined { None } else { refusal },
        registration_failure,
    }
}

fn describe_with_default(state: &EnforcementState, execution: &ToolExecution) -> SharedToolPaths {
    with_default_search_root((state.describe)(execution), &execution.name, &state.cwd)
}

fn fork_guard(state: Arc<EnforcementState>) -> ToolGuard {
    Arc::new(move |execution| {
        let Some(child_session_id) = &state.child_session_id else {
            return Some(fork_tool_denial(
                "a fork may not act without a child session",
                crate::units::u049d::LiveshareForkDeniedCode::ChildUnknown,
            ));
        };
        if execution.agent_id.as_deref() != Some(child_session_id.as_str()) {
            return Some(fork_tool_denial(
                "a fork may not act without a child session",
                crate::units::u049d::LiveshareForkDeniedCode::ChildUnknown,
            ));
        }
        let Some(forks) = &state.forks else {
            return Some(fork_tool_denial(
                "read-only execution limits are not installed for this fork",
                crate::units::u049d::LiveshareForkDeniedCode::LimitsUninstalled,
            ));
        };
        if !forks.enforcement_installed(child_session_id) {
            return Some(fork_tool_denial(
                "read-only execution limits are not installed for this fork",
                crate::units::u049d::LiveshareForkDeniedCode::LimitsUninstalled,
            ));
        }
        let ceiling = forks.enforced_ceiling(child_session_id);
        let request = ForkToolRequest {
            child_session_id: child_session_id.clone(),
            session_id: child_session_id.clone(),
            tool: execution.name.clone(),
        };
        if let ForkToolDecision::Refused { code, message } =
            fork_tool_decision(ceiling.as_ref(), &request)
        {
            let denial_code = match code {
                ForkToolRefusal::CeilingUninstalled => {
                    crate::units::u049d::LiveshareForkDeniedCode::LimitsUninstalled
                }
                ForkToolRefusal::ToolNotPermitted => {
                    crate::units::u049d::LiveshareForkDeniedCode::ToolNotPermitted
                }
                ForkToolRefusal::ChildMismatch => {
                    crate::units::u049d::LiveshareForkDeniedCode::ChildMismatch
                }
                ForkToolRefusal::PathOutsideWorkspace => {
                    return Some(outside_workspace_denial(message));
                }
                ForkToolRefusal::PathsUnknown => {
                    crate::units::u049d::LiveshareForkDeniedCode::PathsUnknown
                }
            };
            return Some(fork_tool_denial(message, denial_code));
        }

        let trusted = if state
            .authorized
            .as_ref()
            .is_some_and(|authorized| !authorized(&execution.name))
        {
            false
        } else if execution.name == RUN_CODE_NAME {
            true
        } else if state
            .installed
            .lock()
            .ok()
            .is_some_and(|installed| installed.contains(&execution.name))
        {
            true
        } else {
            let passthrough = state
                .passthrough
                .lock()
                .ok()
                .and_then(|passthrough| passthrough.get(&execution.name).cloned());
            passthrough.is_some_and(|deployment| {
                state
                    .deployment_of(&execution.name)
                    .is_some_and(|visible| visible.identity() == deployment.identity())
            })
        };
        if !trusted {
            return Some(fork_tool_denial(
                format!(
                    "a fork may not use {}, which this host did not install",
                    execution.name
                ),
                crate::units::u049d::LiveshareForkDeniedCode::ToolNotPermitted,
            ));
        }

        let described = describe_with_default(&state, execution);
        let Some(paths) = described.paths else {
            return Some(fork_tool_denial(
                "a fork may not run a tool whose paths could not be established",
                crate::units::u049d::LiveshareForkDeniedCode::PathsUnknown,
            ));
        };
        if paths.is_empty() && !described.no_file_effect {
            return Some(fork_tool_denial(
                "a fork may not run a tool whose filesystem effect could not be established",
                crate::units::u049d::LiveshareForkDeniedCode::PathsUnknown,
            ));
        }
        for path in paths {
            let granted = execution.token.and_then(|token| {
                state
                    .verdicts
                    .lock()
                    .ok()
                    .and_then(|verdicts| verdicts.get(&token).cloned())
            });
            if !granted.is_some_and(|granted| granted.iter().any(|candidate| candidate == &path)) {
                return Some(outside_workspace_denial(
                    "a fork may only read inside the workspace it was granted",
                ));
            }
        }
        None
    })
}

async fn produce_verdict(state: Arc<EnforcementState>, execution: ToolExecution) {
    let Some(token) = execution.token else {
        return;
    };
    let described = describe_with_default(&state, &execution);
    let Some(paths) = described.paths else {
        return;
    };
    let mut granted = Vec::new();
    for path in paths {
        let candidate = match state
            .fs
            .resolve(&path, Some(&state.cwd), execution.signal.clone())
            .await
        {
            Ok(candidate) => candidate,
            // A resolution that throws or is cancelled confirms nothing for this execution.
            Err(_) => return,
        };
        if state.fs.contains(&state.granted_root, &candidate) {
            granted.push(path);
        }
    }
    if let Ok(mut verdicts) = state.verdicts.lock() {
        verdicts.insert(token, granted);
    }
}

/// Install one fork child's execution limit and return its disposer.
pub fn install_fork_enforcement(
    target: ForkEnforcementTarget,
    failure: &mut ForkEnforcementFailure,
) -> Option<RegistrationDisposer> {
    let state = fork_state(&target);
    let mut disposers = Vec::new();
    let mut registration_failure = failure.registration.clone();

    let mut read_replacement = false;
    for profile in SHARED_TOOL_PROFILES {
        if profile.tier != SharedToolTier::View {
            continue;
        }
        let installed =
            install_shared_tool(&state, profile, &mut disposers, &mut registration_failure);
        if profile.name == "read" {
            read_replacement = installed.is_some();
        }
    }
    failure.registration = registration_failure.clone();
    if state.deployment_of("read").is_some() && !read_replacement {
        unwind(&disposers);
        return None;
    }

    if target.write {
        let Some(deployment_write) = state.deployment_of("write") else {
            unwind(&disposers);
            return None;
        };
        if !install_write_tool(
            &state,
            deployment_write,
            &mut disposers,
            &mut registration_failure,
        ) {
            failure.registration = registration_failure;
            unwind(&disposers);
            return None;
        }
        if let Some(deployment_edit) = state.deployment_of("edit") {
            install_edit_tool(
                &state,
                deployment_edit,
                &mut disposers,
                &mut registration_failure,
            );
        }
    }
    failure.registration = registration_failure;

    // Replacing a live installation first revokes its decision and verdict producer. The persistent
    // proxy remains registered and fails closed during the replacement window.
    let persistent_owner = state.context.fork_guard_owner();
    if let Some(owner) = &persistent_owner {
        owner.dispose_current_installation();
    }

    let verdict_state = state.clone();
    let verdict_listener: ToolExecutionListener = Arc::new(move |execution| {
        let verdict_state = verdict_state.clone();
        Box::pin(async move {
            produce_verdict(verdict_state, execution).await;
        })
    });
    let Some(verdict_source) = state.context.on_tools_pre_execute(verdict_listener) else {
        unwind(&disposers);
        return None;
    };

    let guard_function = fork_guard(state.clone());
    let mut transient_guard = None;
    if let Some(owner) = &persistent_owner {
        // The persistent proxy intentionally stays registered after a failed installation: it is
        // the fail-closed guard the child scope owns. Only its replaceable installation is unwound.
        if !owner.ensure_persistent_guard(state.context.tools().as_ref()) {
            verdict_source.dispose();
            unwind(&disposers);
            return None;
        }
    } else {
        let Some(guard) = state.context.tools().register_guard(guard_function.clone()) else {
            verdict_source.dispose();
            unwind(&disposers);
            return None;
        };
        transient_guard = Some(guard);
    }

    let ceiling = if target.write {
        write_fork_ceiling()
    } else {
        read_only_fork_ceiling()
    };
    if !target
        .forks
        .install_enforcement(&target.child_session_id, ceiling)
    {
        if let Some(guard) = transient_guard {
            guard.dispose();
        }
        verdict_source.dispose();
        unwind(&disposers);
        return None;
    }

    enum GuardPublication {
        Persistent {
            owner: Arc<ForkGuardOwner>,
            generation: u64,
        },
        Transient(Arc<dyn Fn() + Send + Sync>),
    }

    let release_forks = target.forks.clone();
    let child_session_id = target.child_session_id.clone();
    let guard_publication = match persistent_owner {
        Some(owner) => {
            let verdict_release = verdict_source.clone();
            let forks_release = release_forks.clone();
            let child_release = child_session_id.clone();
            let teardown: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                verdict_release.dispose();
                forks_release.release_enforcement(&child_release);
            });
            GuardPublication::Persistent {
                generation: owner.publish(guard_function, teardown),
                owner,
            }
        }
        None => {
            let guard = transient_guard.expect("transient guard registration was installed");
            let verdict_release = verdict_source.clone();
            let forks_release = release_forks.clone();
            let child_release = child_session_id.clone();
            GuardPublication::Transient(Arc::new(move || {
                guard.dispose();
                verdict_release.dispose();
                forks_release.release_enforcement(&child_release);
            }))
        }
    };

    let result_state = state.clone();
    let result_disposer = state.context.on_tools_result(Arc::new(move |execution| {
        if let Some(token) = execution.token {
            if let Ok(mut verdicts) = result_state.verdicts.lock() {
                verdicts.remove(&token);
            }
        }
    }));

    let release_state = state.clone();
    Some(RegistrationDisposer::new(move || {
        if let Some(result_disposer) = &result_disposer {
            result_disposer.dispose();
        }
        if let Ok(mut verdicts) = release_state.verdicts.lock() {
            verdicts.clear();
        }
        unwind(&disposers);
        match &guard_publication {
            GuardPublication::Persistent { owner, generation } => {
                owner.release_installation(*generation);
            }
            GuardPublication::Transient(teardown) => teardown(),
        }
    }))
}

/// Session fields the host-side installer reads.
#[derive(Clone, Debug)]
pub struct SessionInfo {
    pub id: String,
    pub cwd: Option<String>,
}

/// A live child agent and the scope it was composed with.
#[derive(Clone)]
pub struct LiveAgent {
    pub context: Arc<dyn EnforcementContext>,
    pub session: SessionInfo,
}

/// Agent registry facade.
pub trait AgentLookup: Send + Sync {
    fn get(&self, id: &str) -> Option<LiveAgent>;
}

/// Sandbox policy service facade.
pub trait WorkspacePolicy: Send + Sync {
    fn resolve(&self, session: &SessionInfo) -> SandboxExecutionPolicy;
}

/// One observed Session header.
pub struct SessionObservation {
    pub cwd: Option<String>,
}

/// Optional Session observation facade used by preflight.
#[async_trait]
pub trait SessionObservationLookup: Send + Sync {
    async fn observe_session(&self, session_id: &str) -> Result<SessionObservation, HarnessError>;
}

/// Host services the installers resolve before touching a child.
pub trait ForkEnforcementHostServices: Send + Sync {
    fn agents(&self) -> Option<Arc<dyn AgentLookup>>;
    fn fs(&self) -> Option<Arc<dyn ForkEnforcementFs>>;
    fn tools(&self) -> Option<Arc<dyn ToolRegistry>>;
    fn workspace_policy(&self) -> Option<Arc<dyn WorkspacePolicy>>;
    fn session_query(&self) -> Option<Arc<dyn SessionObservationLookup>> {
        None
    }
}

fn message_of(error: &HarnessError) -> &str {
    &error.message
}

/// Prove one recorded child's limit can be installed before its agent is published.
pub async fn preflight_fork_child(
    services: &dyn ForkEnforcementHostServices,
    child_session_id: &str,
) -> Result<(), HarnessError> {
    let (Some(query), Some(fs)) = (services.session_query(), services.fs()) else {
        return Ok(());
    };
    let observed = query
        .observe_session(child_session_id)
        .await
        .map_err(|error| {
            HarnessError::new(
                "Error",
                "FORK_PREFLIGHT_FAILED",
                format!(
                    "fork {} preflight failed: {}",
                    child_session_id,
                    message_of(&error)
                ),
            )
        })?;
    let Some(cwd) = observed.cwd else {
        return Err(HarnessError::new(
            "Error",
            "FORK_PREFLIGHT_FAILED",
            format!("fork {} has no workspace to confine", child_session_id),
        ));
    };
    fs.resolve(&cwd, None, CancelSignal::default())
        .await
        .map_err(|_| {
            HarnessError::new(
                "Error",
                "FORK_PREFLIGHT_FAILED",
                format!(
                    "fork {} cannot be confined: its workspace does not resolve",
                    child_session_id
                ),
            )
        })?;
    Ok(())
}

fn policy_workspace_root(policy: &SandboxExecutionPolicy) -> Option<String> {
    policy
        .get("workspaceRoot")
        .or_else(|| policy.get("workspace_root"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// Install one child's limit from an already-resolved child scope.
pub async fn install_fork_enforcement_for_agent(
    services: &dyn ForkEnforcementHostServices,
    child_session_id: &str,
    child_context: Arc<dyn EnforcementContext>,
    session: SessionInfo,
    host: ForkEnforcementHost,
    failure: &mut ForkEnforcementFailure,
) -> Result<Option<RegistrationDisposer>, HarnessError> {
    let (Some(fs), Some(policy), Some(tools)) =
        (services.fs(), services.workspace_policy(), services.tools())
    else {
        return Ok(None);
    };
    let Some(child_scope) = child_context.scope_key() else {
        return Ok(None);
    };
    let Some(cwd) = session.cwd.clone() else {
        return Ok(None);
    };
    let resolved_policy = policy.resolve(&session);
    let Some(workspace_root) = policy_workspace_root(&resolved_policy) else {
        return Ok(None);
    };
    // A workspace that cannot resolve rejects this installation exactly as the oracle's awaited
    // `fs.resolve` does; it is not silently equivalent to a missing capability.
    let granted_root = fs
        .resolve(&workspace_root, None, CancelSignal::default())
        .await?;
    let policy_service = policy.clone();
    let policy_session = session.clone();
    Ok(install_fork_enforcement(
        ForkEnforcementTarget {
            child_session_id: child_session_id.to_owned(),
            child_context,
            child_scope,
            granted_root,
            cwd,
            resolve_policy: Arc::new(move || policy_service.resolve(&policy_session)),
            fs,
            tools,
            forks: host.forks,
            describe: host.describe,
            write: host.write,
            authorized: host.authorized,
            refresh_authorized: host.refresh_authorized,
        },
        failure,
    ))
}

/// Install one child's limit against the host's live-agent registry.
pub async fn install_host_fork_enforcement(
    services: &dyn ForkEnforcementHostServices,
    child_session_id: &str,
    host: ForkEnforcementHost,
    failure: &mut ForkEnforcementFailure,
) -> Result<Option<RegistrationDisposer>, HarnessError> {
    let Some(agents) = services.agents() else {
        return Ok(None);
    };
    let Some(live) = agents.get(child_session_id) else {
        return Ok(None);
    };
    install_fork_enforcement_for_agent(
        services,
        child_session_id,
        live.context,
        live.session,
        host,
        failure,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::AtomicUsize;

    struct ClosureTool {
        name: String,
        identity: usize,
        calls: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl ToolDefinition for ClosureTool {
        fn name(&self) -> &str {
            &self.name
        }
        fn identity(&self) -> usize {
            self.identity
        }
        async fn execute(&self, args: Value, _execution: &ToolExecution) -> ToolResult {
            self.calls.fetch_add(1, Ordering::SeqCst);
            Ok(json!({"ran": self.name, "args": args}))
        }
    }

    #[derive(Default)]
    struct MemoryTools {
        tools: Mutex<HashMap<String, Arc<dyn ToolDefinition>>>,
        guard: Mutex<Option<ToolGuard>>,
    }

    impl MemoryTools {
        fn add(&self, name: &str) -> Arc<AtomicUsize> {
            static NEXT: AtomicUsize = AtomicUsize::new(1);
            let calls = Arc::new(AtomicUsize::new(0));
            self.tools.lock().unwrap().insert(
                name.to_owned(),
                Arc::new(ClosureTool {
                    name: name.to_owned(),
                    identity: NEXT.fetch_add(1, Ordering::SeqCst),
                    calls: calls.clone(),
                }),
            );
            calls
        }
    }

    impl ToolRegistry for MemoryTools {
        fn get(&self, name: &str, _scope: Option<&str>) -> Option<Arc<dyn ToolDefinition>> {
            self.tools.lock().unwrap().get(name).cloned()
        }
        fn register(
            &self,
            definition: Arc<dyn ToolDefinition>,
        ) -> Result<RegistrationDisposer, HarnessError> {
            let name = definition.name().to_owned();
            self.tools.lock().unwrap().insert(name, definition);
            Ok(RegistrationDisposer::noop())
        }
        fn register_guard(&self, guard: ToolGuard) -> Option<RegistrationDisposer> {
            *self.guard.lock().unwrap() = Some(guard);
            Some(RegistrationDisposer::noop())
        }
    }

    struct MemoryContext {
        tools: Arc<MemoryTools>,
        observed: Mutex<Vec<(String, FsVersion)>>,
        guard_owner: Option<Arc<ForkGuardOwner>>,
    }

    #[async_trait]
    impl EnforcementContext for MemoryContext {
        fn tools(&self) -> Arc<dyn ToolRegistry> {
            self.tools.clone()
        }
        fn scope_key(&self) -> Option<String> {
            Some("scope".into())
        }
        async fn waterfall(
            &self,
            _event: &str,
            _target: &FsTarget,
            _execution: &ToolExecution,
        ) -> Option<FsWriteIntent> {
            None
        }
        fn emit_fs_observed(
            &self,
            target: &FsTarget,
            version: FsVersion,
            _execution: &ToolExecution,
        ) {
            self.observed
                .lock()
                .unwrap()
                .push((target.canonical_path.clone(), version));
        }
        fn on_tools_pre_execute(
            &self,
            _listener: ToolExecutionListener,
        ) -> Option<RegistrationDisposer> {
            Some(RegistrationDisposer::noop())
        }
        fn on_tools_result(&self, _listener: ToolResultListener) -> Option<RegistrationDisposer> {
            Some(RegistrationDisposer::noop())
        }
        fn fork_guard_owner(&self) -> Option<Arc<ForkGuardOwner>> {
            self.guard_owner.clone()
        }
    }

    struct MemoryFs;

    #[async_trait]
    impl ForkEnforcementFs for MemoryFs {
        async fn resolve(
            &self,
            path: &str,
            cwd: Option<&str>,
            _signal: CancelSignal,
        ) -> Result<FsTarget, HarnessError> {
            if path.contains("outside") {
                return Ok(FsTarget::new("/outside"));
            }
            if path.starts_with('/') {
                return Ok(FsTarget::new(path));
            }
            Ok(FsTarget::new(format!(
                "{}/{}",
                cwd.unwrap_or("/granted"),
                path
            )))
        }
        fn contains(&self, parent: &FsTarget, child: &FsTarget) -> bool {
            child.canonical_path == parent.canonical_path
                || child
                    .canonical_path
                    .starts_with(&format!("{}/", parent.canonical_path))
        }
        fn process_path(&self, target: &FsTarget) -> String {
            target.canonical_path.clone()
        }
        async fn write_text(
            &self,
            _target: &FsTarget,
            _content: &str,
            _expected: Option<FsWriteIntent>,
            _signal: CancelSignal,
            _sandbox_policy: SandboxExecutionPolicy,
        ) -> Result<FsWriteOutcome, HarnessError> {
            Ok(FsWriteOutcome {
                operation: "create".into(),
                before: None,
                after: "v1".into(),
                version: json!("v1"),
            })
        }
        async fn edit_text(
            &self,
            _target: &FsTarget,
            _edit: FsEditRequest,
            _expected: Option<FsWriteIntent>,
            _signal: CancelSignal,
            _sandbox_policy: SandboxExecutionPolicy,
        ) -> Result<FsEditOutcome, HarnessError> {
            Ok(FsEditOutcome {
                before: "old".into(),
                after: "new".into(),
                version: json!("v2"),
            })
        }
    }

    struct MemoryForks {
        installed: AtomicBool,
    }

    impl ForkRegistry for MemoryForks {
        fn enforcement_installed(&self, _child_session_id: &str) -> bool {
            self.installed.load(Ordering::SeqCst)
        }
        fn enforced_ceiling(&self, _child_session_id: &str) -> Option<ForkCeiling> {
            Some(read_only_fork_ceiling())
        }
        fn install_enforcement(&self, _child_session_id: &str, _ceiling: ForkCeiling) -> bool {
            self.installed.store(true, Ordering::SeqCst);
            true
        }
        fn release_enforcement(&self, _child_session_id: &str) {
            self.installed.store(false, Ordering::SeqCst);
        }
    }

    fn source_target(write: bool) -> (SourceSessionAccess, Arc<MemoryTools>) {
        let tools = Arc::new(MemoryTools::default());
        tools.add("read");
        if write {
            tools.add("write");
        }
        let context = Arc::new(MemoryContext {
            tools: tools.clone(),
            observed: Mutex::new(Vec::new()),
            guard_owner: None,
        });
        (
            SourceSessionAccess {
                session_id: "session".into(),
                context,
                scope: "scope".into(),
                granted_root: FsTarget::new("/granted"),
                cwd: "/granted".into(),
                resolve_policy: Arc::new(|| json!({"workspaceRoot":"/granted"})),
                fs: Arc::new(MemoryFs),
                tools: tools.clone(),
                describe: Arc::new(|execution| {
                    crate::units::u049d::describe_shared_tool(&execution.name, &execution.arguments)
                }),
                write: write.then(|| SourceWriteGate {
                    may_write: Arc::new(|| true),
                }),
                refresh_authorization: None,
                confined_execution: None,
            },
            tools,
        )
    }

    #[tokio::test]
    async fn source_read_is_confined_and_delegated_canonically() {
        let (target, tools) = source_target(false);
        let installation = install_source_session_access(target);
        assert!(installation.read_confined);
        let read = tools.get("read", None).unwrap();
        let result = read
            .execute(
                json!({"file_path":"inside.ts","offset":2}),
                &ToolExecution::named("read", json!({})),
            )
            .await
            .unwrap();
        assert_eq!(result["args"]["file_path"], "/granted/inside.ts");
    }

    #[tokio::test]
    async fn source_write_refuses_outside_before_backend_write() {
        let (target, tools) = source_target(true);
        let installation = install_source_session_access(target);
        assert!(installation.write_confined);
        let write = tools.get("write", None).unwrap();
        let error = write
            .execute(
                json!({"file_path":"outside","content":"x"}),
                &ToolExecution::named("write", json!({})),
            )
            .await
            .unwrap_err();
        assert_eq!(error.code, "FS_SANDBOX_DENIED");
    }

    #[test]
    fn source_guard_refuses_uninstalled_names() {
        let (target, tools) = source_target(false);
        install_source_session_access(target);
        let guard = tools.guard.lock().unwrap().clone().unwrap();
        assert!(
            guard(&ToolExecution::named("bash", json!({})))
                .unwrap()
                .reason
                .contains("a shared session may not use bash")
        );
    }

    #[test]
    fn persistent_guard_replacement_is_generation_scoped_and_fails_closed_after_release() {
        let tools = Arc::new(MemoryTools::default());
        tools.add("read");
        let owner = Arc::new(ForkGuardOwner::default());
        let context = Arc::new(MemoryContext {
            tools: tools.clone(),
            observed: Mutex::new(Vec::new()),
            guard_owner: Some(owner),
        });
        let forks = Arc::new(MemoryForks {
            installed: AtomicBool::new(false),
        });
        let make_target = || ForkEnforcementTarget {
            child_session_id: "child".into(),
            child_context: context.clone(),
            child_scope: "scope".into(),
            granted_root: FsTarget::new("/granted"),
            cwd: "/granted".into(),
            resolve_policy: Arc::new(|| json!({"workspaceRoot":"/granted"})),
            fs: Arc::new(MemoryFs),
            tools: tools.clone(),
            forks: forks.clone(),
            describe: Arc::new(|execution| {
                crate::units::u049d::describe_shared_tool(&execution.name, &execution.arguments)
            }),
            write: false,
            authorized: None,
            refresh_authorized: None,
        };
        let mut execution = ToolExecution::named("custom", json!({}));
        execution.agent_id = Some("child".into());
        let guard_tools = tools.clone();
        let guard = move || {
            guard_tools.guard.lock().unwrap().clone().unwrap()(&execution)
                .unwrap()
                .info
                .code
        };

        let first = install_fork_enforcement(make_target(), &mut ForkEnforcementFailure::default())
            .expect("first installation");
        assert_eq!(guard(), "FORK_TOOL_NOT_PERMITTED");
        let second =
            install_fork_enforcement(make_target(), &mut ForkEnforcementFailure::default())
                .expect("replacement installation");
        first.dispose();
        assert!(
            forks.installed.load(Ordering::SeqCst),
            "the obsolete disposer must not release the successor"
        );
        assert_eq!(guard(), "FORK_TOOL_NOT_PERMITTED");
        second.dispose();
        assert!(!forks.installed.load(Ordering::SeqCst));
        assert_eq!(guard(), "FORK_LIMITS_UNINSTALLED");
    }
}
