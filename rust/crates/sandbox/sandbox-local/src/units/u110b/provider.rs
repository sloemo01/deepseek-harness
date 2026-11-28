//! Local runner-chain provider mirroring `packages/sandbox/sandbox-local/src/index.ts`.

use super::profiles::{bwrap_profile_args, landlock_profile_args, seatbelt_profile_args};
use dsh_sandbox_sandbox::units::u110b::{
    ConfinedArgv, Enforcement, Policy, SandboxError, SandboxMode, SandboxProvider, canonical_path,
};
use dsh_sandbox_sandbox_windows_acl::units::u108a::{
    is_temp_root_inside_workspace, temp_write_sid, workspace_write_sid,
};
use rand::Rng;
use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

pub const LAUNCHER_BIN: &str = "landlock-run";
pub const LAUNCHER_FAILURE_EXIT: i32 = 125;
pub const WINDOWS_ACL_RUNNER_FAILURE_EXIT: i32 = 127;

const BWRAP_DENIAL_SIGNATURES: &[&str] = &["read-only file system"];
const LANDLOCK_DENIAL_SIGNATURES: &[&str] = &["permission denied"];
const SEATBELT_DENIAL_SIGNATURES: &[&str] = &["operation not permitted"];
const WINDOWS_ACL_DENIAL_SIGNATURES: &[&str] = &[
    "access is denied",
    "access to the path",
    "permission denied",
    "operation not permitted",
];
const RUNNER_COMMAND_DENIAL_SIGNATURES: &[&str] = &["read-only file system", "permission denied"];

/// Plugin configuration. Defaults match the TypeScript schema: no operator
/// runner, no operator failure dialect, and a five-second probe bound.
#[derive(Debug, Clone)]
pub struct Config {
    /// Override runner argv; bwrap-compatible profile arguments are appended.
    pub runner_command: Vec<OsString>,
    /// Case-insensitive stderr substrings identifying runner-owned failure.
    pub runner_failure_signatures: Vec<String>,
    /// Positive finite timeout for each functional probe, in milliseconds.
    pub probe_timeout_ms: f64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            runner_command: Vec::new(),
            runner_failure_signatures: Vec::new(),
            probe_timeout_ms: 5_000.0,
        }
    }
}

/// The chain's runner vocabulary. This is a closed union; adding a runner is a
/// compile-time change to every switch, matching the oracle's `assertNever` use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Runner {
    Bwrap,
    Landlock,
    Seatbelt,
    WindowsAcl,
}

impl Runner {
    fn static_enforcement(self) -> Enforcement {
        match self {
            Self::Bwrap | Self::Landlock | Self::Seatbelt => Enforcement::Full,
            Self::WindowsAcl => Enforcement::Partial,
        }
    }

    fn denial_signatures(self) -> &'static [&'static str] {
        match self {
            Self::Bwrap => BWRAP_DENIAL_SIGNATURES,
            Self::Landlock => LANDLOCK_DENIAL_SIGNATURES,
            Self::Seatbelt => SEATBELT_DENIAL_SIGNATURES,
            Self::WindowsAcl => WINDOWS_ACL_DENIAL_SIGNATURES,
        }
    }

    fn failure_rules(self) -> Vec<RunnerFailureRule> {
        match self {
            Self::Bwrap => vec![RunnerFailureRule {
                allowed_exit_codes: None,
                fatal_signatures: vec!["bwrap: ".into()],
                informational_lines: None,
            }],
            Self::Landlock => vec![RunnerFailureRule {
                allowed_exit_codes: Some(vec![LAUNCHER_FAILURE_EXIT]),
                fatal_signatures: vec![format!("{LAUNCHER_BIN}: ")],
                informational_lines: Some(vec![format!(
                    "{LAUNCHER_BIN}: partial enforcement (older Landlock ABI)"
                )]),
            }],
            Self::Seatbelt => vec![RunnerFailureRule {
                allowed_exit_codes: None,
                fatal_signatures: vec!["sandbox-exec: ".into()],
                informational_lines: None,
            }],
            Self::WindowsAcl => vec![RunnerFailureRule {
                allowed_exit_codes: Some(vec![WINDOWS_ACL_RUNNER_FAILURE_EXIT]),
                fatal_signatures: vec!["windows-acl-run: ".into()],
                informational_lines: None,
            }],
        }
    }
}

/// Landlock probe verdict, including the unavailable state distinct from the
/// enforceable `full`/`partial` results.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProbeEnforcement {
    Full,
    Partial,
    Unusable,
}

/// The narrow ACL capability seam consumed by this provider. The windows-acl
/// crate owns path/SID decisions in this migration; a Windows integration lane
/// must supply the Win32 implementation behind this trait. The provider never
/// treats a missing implementation as success.
pub trait AclWriteGrant: Send {
    /// Apply the grant to `path`. `standing` means the workspace ACE survives
    /// provider disposal as the cross-session reuse cache.
    fn add(&mut self, path: &Path, standing: bool) -> Result<(), String>;
    /// Free the SID allocation and revoke the grant's revocable ACEs.
    fn dispose(&mut self) -> Result<(), String>;
}

/// Factory for capability-SID grant objects.
pub trait AclGrantFactory: Send + Sync {
    fn create(&self, write_sid: &str) -> Result<Box<dyn AclWriteGrant>, String>;
}

/// Narrow registration seam for the Windows ACL diagnosis skill. The oracle
/// registers it through cordis when the real host is win32 and no operator
/// runner replaces the built-in ACL backend. The Rust cordis/skills capability
/// is owned by another lane; production boot wiring should provide an
/// implementation whose registration lifetime follows the injected skill
/// registry.
pub trait AclDiagnosisSkillRegistrar: Send + Sync {
    fn register(&self);
}

/// Host-platform integration hooks that construction owns before any confine call.
#[derive(Clone, Default)]
pub struct LocalSandboxPlatformIntegrations {
    pub acl_diagnosis_skill_registrar: Option<Arc<dyn AclDiagnosisSkillRegistrar>>,
}

impl std::fmt::Debug for LocalSandboxPlatformIntegrations {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalSandboxPlatformIntegrations")
            .field(
                "acl_diagnosis_skill_registrar",
                &self
                    .acl_diagnosis_skill_registrar
                    .as_ref()
                    .map(|_| "<registrar>"),
            )
            .finish()
    }
}

/// Narrow native-packaging seam for the windows-acl runner executable. The
/// TypeScript oracle resolves a Node entry inside its npm package; the native
/// rewrite must install an executable with the same argv contract and expose
/// its invocation here when the install layout differs from the default
/// executable-adjacent location.
pub trait WindowsAclRunnerLocator: Send + Sync {
    fn invocation(&self) -> Vec<OsString>;
}

/// Default native locator: `<host executable directory>/windows-acl-runner`.
/// Existence is deliberately not checked; probing is the availability signal.
#[derive(Debug, Clone, Copy, Default)]
pub struct InstallAdjacentWindowsAclRunnerLocator;

impl WindowsAclRunnerLocator for InstallAdjacentWindowsAclRunnerLocator {
    fn invocation(&self) -> Vec<OsString> {
        vec![default_windows_acl_runner()]
    }
}

struct UnavailableAclGrantFactory;

impl AclGrantFactory for UnavailableAclGrantFactory {
    fn create(&self, _write_sid: &str) -> Result<Box<dyn AclWriteGrant>, String> {
        Err("Error: the Win32 ACL grant backend is not linked into this process".into())
    }
}

/// Test hook and platform-integration seam mirroring the oracle's `internals`.
/// Function fields are process-wide integration points, not environment-driven
/// runtime configuration.
#[derive(Clone, Default)]
pub struct SandboxInternals {
    /// Replaces the host platform for chain selection (`linux`, `darwin`, `win32`, ...).
    pub platform: Option<String>,
    /// Replaces the platform chain wholesale.
    pub chain: Option<Vec<Runner>>,
    pub probe_bwrap: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    pub probe_landlock: Option<Arc<dyn Fn(&OsStr) -> ProbeEnforcement + Send + Sync>>,
    pub probe_seatbelt: Option<Arc<dyn Fn(&OsStr) -> bool + Send + Sync>>,
    pub landlock_launcher: Option<OsString>,
    pub seatbelt_exec: Option<OsString>,
    pub windows_acl_runner_args: Option<Vec<OsString>>,
    pub windows_acl_runner_entry: Option<PathBuf>,
    /// Native-runner package locator used when neither argv nor entry override
    /// is present. Production integration owns this seam.
    pub windows_acl_runner_locator: Option<Arc<dyn WindowsAclRunnerLocator>>,
    pub probe_windows_acl: Option<Arc<dyn Fn() -> bool + Send + Sync>>,
    pub rm_temp_dir: Option<Arc<dyn Fn(&Path) -> Result<(), String> + Send + Sync>>,
    /// Narrow logger seam for teardown warnings until the Rust cordis Context
    /// logger exists at this crate boundary. Each warning is delivered in the
    /// oracle's emission order: count line first, then every failure.
    pub logger_warn: Option<Arc<dyn Fn(&str) + Send + Sync>>,
    /// Rust migration seam standing in for the TypeScript module import of
    /// `AclWriteGrant`; production Windows integration must install the real backend.
    pub acl_grant_factory: Option<Arc<dyn AclGrantFactory>>,
}

impl std::fmt::Debug for SandboxInternals {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SandboxInternals")
            .field("platform", &self.platform)
            .field("chain", &self.chain)
            .field("probe_bwrap", &self.probe_bwrap.as_ref().map(|_| "<hook>"))
            .field(
                "probe_landlock",
                &self.probe_landlock.as_ref().map(|_| "<hook>"),
            )
            .field(
                "probe_seatbelt",
                &self.probe_seatbelt.as_ref().map(|_| "<hook>"),
            )
            .field("landlock_launcher", &self.landlock_launcher)
            .field("seatbelt_exec", &self.seatbelt_exec)
            .field("windows_acl_runner_args", &self.windows_acl_runner_args)
            .field("windows_acl_runner_entry", &self.windows_acl_runner_entry)
            .field(
                "windows_acl_runner_locator",
                &self
                    .windows_acl_runner_locator
                    .as_ref()
                    .map(|_| "<locator>"),
            )
            .field(
                "probe_windows_acl",
                &self.probe_windows_acl.as_ref().map(|_| "<hook>"),
            )
            .field("rm_temp_dir", &self.rm_temp_dir.as_ref().map(|_| "<hook>"))
            .field("logger_warn", &self.logger_warn.as_ref().map(|_| "<sink>"))
            .field(
                "acl_grant_factory",
                &self.acl_grant_factory.as_ref().map(|_| "<factory>"),
            )
            .finish()
    }
}

/// Structured runner-failure evidence rules, exactly shaped like the service contract.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerFailureRule {
    pub allowed_exit_codes: Option<Vec<i32>>,
    pub fatal_signatures: Vec<String>,
    pub informational_lines: Option<Vec<String>>,
}

/// The full local-provider result. Unlike the currently narrower cross-crate
/// `ConfinedArgv`, this retains structured runner-failure rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalConfinedArgv {
    pub argv: Vec<OsString>,
    pub enforcement: Enforcement,
    pub denial_signatures: Vec<String>,
    pub runner_failure_rules: Vec<RunnerFailureRule>,
    pub(crate) static_denial_signatures: &'static [&'static str],
}

/// Policy consumed by the oracle-accurate local API. It adds the optional
/// session identity missing from the current cross-crate `Policy` facade.
#[derive(Debug, Clone)]
pub struct LocalSandboxPolicy {
    pub mode: SandboxMode,
    pub workspace_root: PathBuf,
    pub additional_writable_roots: Vec<PathBuf>,
    pub session_id: Option<String>,
}

impl LocalSandboxPolicy {
    fn canonicalized(&self) -> Self {
        Self {
            workspace_root: canonical_path(&self.workspace_root),
            ..self.clone()
        }
    }

    fn core_policy(&self) -> Policy {
        Policy {
            mode: self.mode,
            workspace_root: self.workspace_root.clone(),
            additional_writable_roots: self.additional_writable_roots.clone(),
        }
    }
}

impl From<&Policy> for LocalSandboxPolicy {
    fn from(policy: &Policy) -> Self {
        Self {
            mode: policy.mode,
            workspace_root: policy.workspace_root.clone(),
            additional_writable_roots: policy.additional_writable_roots.clone(),
            session_id: None,
        }
    }
}

/// Preparation error codes carried by the oracle's `SandboxPreparationError`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreparationErrorCode {
    PreparationFailed,
    InvalidTempRoot,
}

impl PreparationErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PreparationFailed => "SANDBOX_PREPARATION_FAILED",
            Self::InvalidTempRoot => "SANDBOX_INVALID_TEMP_ROOT",
        }
    }
}

/// Cause shape for preparation failures. Rust cannot carry JS exception
/// objects across this boundary, so entries preserve exact display text and
/// aggregation order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreparationCause {
    Single(String),
    Aggregate {
        message: String,
        errors: Vec<String>,
    },
}

/// Oracle-accurate local error type. The compatibility conversion into the
/// current cross-crate `SandboxError` necessarily loses `InvalidTempRoot`'s
/// distinct code until that seam is deepened by its owner.
#[derive(Debug)]
pub enum LocalSandboxError {
    Aborted(String),
    Unavailable {
        mode: SandboxMode,
    },
    Sandbox(SandboxError),
    Preparation {
        message: String,
        code: PreparationErrorCode,
        cause: Option<PreparationCause>,
    },
}

impl LocalSandboxError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::Aborted(_) => "ABORT_ERR",
            Self::Unavailable { .. } => "SANDBOX_UNAVAILABLE",
            Self::Sandbox(error) => error.code(),
            Self::Preparation { code, .. } => code.as_str(),
        }
    }

    fn into_core(self) -> SandboxError {
        match self {
            Self::Unavailable { mode } => SandboxError::Unavailable {
                mode: mode.as_str(),
            },
            Self::Sandbox(error) => error,
            Self::Preparation { message, .. } => SandboxError::Preparation(message),
            Self::Aborted(reason) => {
                SandboxError::Preparation(format!("sandbox-local: confinement aborted: {reason}"))
            }
        }
    }
}

impl std::fmt::Display for LocalSandboxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Aborted(reason) => write!(f, "{reason}"),
            Self::Unavailable { mode } => write!(
                f,
                "sandbox mode \"{}\" is requested but no sandbox backend is usable on this host; refusing to run the command unconfined. Install bubblewrap or run a Landlock-enforcing kernel (Linux), ensure sandbox-exec is usable (macOS), or ensure the ACL restricted-token runner can start (Windows) — otherwise switch the consumer to danger-full-access.",
                mode.as_str()
            ),
            Self::Sandbox(error) => error.fmt(f),
            Self::Preparation { message, .. } => f.write_str(message),
        }
    }
}

impl std::error::Error for LocalSandboxError {}

impl From<SandboxError> for LocalSandboxError {
    fn from(error: SandboxError) -> Self {
        Self::Sandbox(error)
    }
}

fn preparation_error(
    step: &str,
    error: String,
    cleanup_failures: Vec<String>,
) -> LocalSandboxError {
    let failed = if cleanup_failures.is_empty() {
        format!("{step} failed")
    } else {
        format!("{step} failed and its cleanup also failed")
    };
    let message = format!(
        "sandbox-local: windows-acl {failed}: {error}. The command did not run; check that the current user can change permissions on the workspace and temp directories, or run with danger-full-access."
    );
    let cause = if cleanup_failures.is_empty() {
        Some(PreparationCause::Single(error))
    } else {
        let mut errors = vec![error];
        errors.extend(cleanup_failures);
        Some(PreparationCause::Aggregate {
            message: format!("sandbox-local windows-acl {failed}"),
            errors,
        })
    };
    LocalSandboxError::Preparation {
        message,
        code: PreparationErrorCode::PreparationFailed,
        cause,
    }
}

fn invalid_temp_root(workspace_root: &Path, temp_root: &Path) -> LocalSandboxError {
    LocalSandboxError::Preparation {
        message: format!(
            "sandbox-local: windows-acl temp root must be outside the workspace: workspace={}; temp={}. A private temp directory there would inherit the workspace grant, so the command did not run. Set TEMP and TMP to a directory outside the workspace, or open a workspace that does not contain the temp directory.",
            workspace_root.display(),
            temp_root.display()
        ),
        code: PreparationErrorCode::InvalidTempRoot,
        cause: None,
    }
}

/// Whether a probe result can be selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProbeVerdict {
    Enforcing(Enforcement),
    Unusable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SelectedRunner {
    runner: Runner,
    enforcement: Enforcement,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChainVerdict {
    Selected(SelectedRunner),
    Unavailable,
}

struct AclTempCapability {
    dir: PathBuf,
    write_sid: String,
    grant: Box<dyn AclWriteGrant>,
}

struct AclTempHandle {
    dir: PathBuf,
    write_sid: String,
}

#[derive(Default)]
struct ProviderState {
    selected_runner: Option<ChainVerdict>,
    workspace_grants: HashMap<String, Box<dyn AclWriteGrant>>,
    workspace_grant_order: Vec<String>,
    temp_capabilities: HashMap<String, AclTempCapability>,
    temp_capability_order: Vec<String>,
    cleanup_warnings: Vec<String>,
}

impl std::fmt::Debug for ProviderState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderState")
            .field("selected_runner", &self.selected_runner)
            .field("workspace_grants", &self.workspace_grants.len())
            .field("temp_capabilities", &self.temp_capabilities.len())
            .field("cleanup_warnings", &self.cleanup_warnings)
            .finish()
    }
}

/// Local process-sandbox provider. It caches the platform chain verdict and
/// owns windows-acl grant materialization/cleanup exactly as the TypeScript provider.
pub struct LocalSandboxProvider {
    runner_command: Option<Vec<OsString>>,
    configured_runner_failure_signatures: Vec<String>,
    probe_timeout: Duration,
    bwrap_command: OsString,
    pub internals: SandboxInternals,
    state: Mutex<ProviderState>,
    selection_lock: Mutex<()>,
    acl_lock: Mutex<()>,
}

/// Backwards-compatible name used by the initial shallow Rust unit.
pub type LocalSandbox = LocalSandboxProvider;

impl std::fmt::Debug for LocalSandboxProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalSandboxProvider")
            .field("runner_command", &self.runner_command)
            .field(
                "configured_runner_failure_signatures",
                &self.configured_runner_failure_signatures,
            )
            .field("probe_timeout", &self.probe_timeout)
            .field("bwrap_command", &self.bwrap_command)
            .field("internals", &self.internals)
            .field("state", &self.state)
            .field("selection_lock", &self.selection_lock)
            .field("acl_lock", &self.acl_lock)
            .finish()
    }
}

impl LocalSandboxProvider {
    pub fn new(config: Config) -> Result<Self, String> {
        let runner = config.runner_command;
        let signatures = config.runner_failure_signatures;
        if runner.is_empty() && !signatures.is_empty() {
            return Err("sandbox-local: runnerFailureSignatures requires runnerCommand".into());
        }
        if !runner.is_empty() && signatures.is_empty() {
            return Err(
                "sandbox-local: runnerCommand requires at least one runnerFailureSignatures entry"
                    .into(),
            );
        }
        if signatures
            .iter()
            .any(|signature| signature.trim().is_empty() || signature.contains(['\r', '\n']))
        {
            return Err(
                "sandbox-local: runnerFailureSignatures entries must be non-empty single-line strings"
                    .into(),
            );
        }
        assert_positive_finite("probeTimeoutMs", config.probe_timeout_ms)?;
        let probe_seconds = config.probe_timeout_ms / 1_000.0;
        let probe_timeout = if probe_seconds >= Duration::MAX.as_secs_f64() {
            Duration::MAX
        } else {
            Duration::from_secs_f64(probe_seconds)
        };
        Ok(Self {
            runner_command: (!runner.is_empty()).then_some(runner),
            configured_runner_failure_signatures: signatures,
            probe_timeout,
            bwrap_command: OsString::from("bwrap"),
            internals: SandboxInternals::default(),
            state: Mutex::new(ProviderState::default()),
            selection_lock: Mutex::new(()),
            acl_lock: Mutex::new(()),
        })
    }

    /// Construct with host integration seams. This is the native equivalent of
    /// the oracle constructor's win32-only ACL diagnosis skill registration;
    /// it intentionally keys on the real host platform, never the chain-test
    /// `internals.platform` override, and an operator runner suppresses it.
    pub fn new_with_platform_integrations(
        config: Config,
        integrations: LocalSandboxPlatformIntegrations,
    ) -> Result<Self, String> {
        let provider = Self::new(config)?;
        if host_platform() == "win32"
            && provider.runner_command.is_none()
            && let Some(registrar) = integrations.acl_diagnosis_skill_registrar
        {
            registrar.register();
        }
        Ok(provider)
    }

    /// Compatibility constructor from the initial shallow Rust API. A supplied
    /// bubblewrap binary overrides only the bwrap executable; chain selection,
    /// probing, fail-closed behavior, and all other dialects remain oracle-owned.
    pub fn for_host(bubblewrap: Option<PathBuf>) -> Self {
        let mut provider = Self::new(Config::default()).expect("default config is valid");
        if host_platform() == "linux"
            && let Some(path) = bubblewrap
            && path.is_absolute()
            && path.is_file()
        {
            provider.bwrap_command = path.into_os_string();
        }
        provider
    }

    fn state_lock(&self) -> MutexGuard<'_, ProviderState> {
        self.state.lock().unwrap_or_else(|poisoned| {
            // Provider state contains no invariant that panicking probe/grant
            // code may exploit; losing all cached verdicts is safer than
            // continuing through a poisoned mutex in a confinement boundary.
            poisoned.into_inner()
        })
    }

    /// Oracle-accurate confinement. `aborted` is the narrow cancellation seam
    /// available in this Rust migration: it returns the cancellation reason,
    /// mirroring `AbortSignal.throwIfAborted()`. When it yields a reason before
    /// policy or grant resolution, nothing is materialized.
    pub fn confine_detailed(
        &self,
        argv: &[OsString],
        policy: &LocalSandboxPolicy,
        aborted: Option<&dyn Fn() -> Option<String>>,
    ) -> Result<LocalConfinedArgv, LocalSandboxError> {
        if let Some(reason) = aborted.and_then(|aborted| aborted()) {
            return Err(LocalSandboxError::Aborted(reason));
        }
        let policy = policy.canonicalized();
        if policy.mode == SandboxMode::DangerFullAccess {
            return Ok(LocalConfinedArgv {
                argv: argv.to_vec(),
                enforcement: Enforcement::Full,
                denial_signatures: Vec::new(),
                runner_failure_rules: Vec::new(),
                static_denial_signatures: &[],
            });
        }
        let core_policy = policy.core_policy();
        if let Some(runner_command) = &self.runner_command {
            let mut wrapped = runner_command.clone();
            wrapped.extend(bwrap_profile_args(&core_policy)?);
            wrapped.push("--".into());
            wrapped.extend(argv.iter().cloned());
            return Ok(LocalConfinedArgv {
                argv: wrapped,
                enforcement: Enforcement::Full,
                denial_signatures: RUNNER_COMMAND_DENIAL_SIGNATURES
                    .iter()
                    .map(|signature| (*signature).to_owned())
                    .collect(),
                runner_failure_rules: vec![RunnerFailureRule {
                    allowed_exit_codes: None,
                    fatal_signatures: self.configured_runner_failure_signatures.clone(),
                    informational_lines: None,
                }],
                static_denial_signatures: RUNNER_COMMAND_DENIAL_SIGNATURES,
            });
        }
        let selected = self.select_runner(policy.mode)?;
        let mut wrapped = self.runner_argv(selected.runner, &policy)?;
        wrapped.push("--".into());
        wrapped.extend(argv.iter().cloned());
        Ok(LocalConfinedArgv {
            argv: wrapped,
            enforcement: selected.enforcement,
            denial_signatures: selected
                .runner
                .denial_signatures()
                .iter()
                .map(|signature| (*signature).to_owned())
                .collect(),
            runner_failure_rules: selected.runner.failure_rules(),
            static_denial_signatures: selected.runner.denial_signatures(),
        })
    }

    /// Warnings produced by provider teardown. The cordis logger seam is not
    /// present in this Rust support layer yet, so teardown stores exactly the
    /// messages the oracle logs instead of discarding or throwing them.
    pub fn cleanup_warnings(&self) -> Vec<String> {
        self.state_lock().cleanup_warnings.clone()
    }

    /// Dispose grants and private temp directories. Workspace ACEs stand by
    /// design; all revocable temp ACEs are revoked. Failures are accumulated,
    /// never thrown, mirroring teardown semantics.
    pub fn revoke_acl_grants(&self) -> Vec<String> {
        let failures = self.revoke_acl_grants_inner();
        self.record_cleanup_warnings(failures)
    }

    fn record_cleanup_warnings(&self, failures: Vec<String>) -> Vec<String> {
        if failures.is_empty() {
            return failures;
        }
        let mut warnings = vec![format!(
            "sandbox-local: windows-acl grant cleanup completed with {} failure(s)",
            failures.len()
        )];
        warnings.extend(failures.clone());
        if let Some(warn) = &self.internals.logger_warn {
            for warning in &warnings {
                warn(warning);
            }
        }
        self.state_lock().cleanup_warnings.extend(warnings);
        failures
    }

    fn select_runner(&self, mode: SandboxMode) -> Result<SelectedRunner, LocalSandboxError> {
        let _selection_guard = self
            .selection_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(verdict) = self.state_lock().selected_runner {
            match verdict {
                ChainVerdict::Selected(selected) => return Ok(selected),
                ChainVerdict::Unavailable => {
                    return Err(LocalSandboxError::Unavailable { mode });
                }
            }
        }
        let verdict = self.chain_verdict();
        self.state_lock().selected_runner = Some(verdict);
        match verdict {
            ChainVerdict::Selected(selected) => Ok(selected),
            ChainVerdict::Unavailable => Err(LocalSandboxError::Unavailable { mode }),
        }
    }

    fn chain_verdict(&self) -> ChainVerdict {
        let chain = self.internals.chain.clone().unwrap_or_else(|| {
            platform_chain(
                &self
                    .internals
                    .platform
                    .clone()
                    .unwrap_or_else(host_platform),
            )
            .to_vec()
        });
        let [first] = chain.as_slice() else {
            if chain.is_empty() {
                return ChainVerdict::Unavailable;
            }
            for runner in chain {
                if let ProbeVerdict::Enforcing(enforcement) = self.probe_runner(runner) {
                    return ChainVerdict::Selected(SelectedRunner {
                        runner,
                        enforcement,
                    });
                }
            }
            return ChainVerdict::Unavailable;
        };
        ChainVerdict::Selected(SelectedRunner {
            runner: *first,
            enforcement: first.static_enforcement(),
        })
    }

    fn probe_runner(&self, runner: Runner) -> ProbeVerdict {
        match runner {
            Runner::Bwrap => {
                let usable = if let Some(probe) = &self.internals.probe_bwrap {
                    probe()
                } else {
                    self.default_probe_bwrap()
                };
                if usable {
                    ProbeVerdict::Enforcing(Enforcement::Full)
                } else {
                    ProbeVerdict::Unusable
                }
            }
            Runner::Landlock => {
                let launcher = self.landlock_launcher();
                let verdict = if let Some(probe) = &self.internals.probe_landlock {
                    probe(&launcher)
                } else {
                    default_probe_landlock(&launcher, self.probe_timeout)
                };
                match verdict {
                    ProbeEnforcement::Full => ProbeVerdict::Enforcing(Enforcement::Full),
                    ProbeEnforcement::Partial => ProbeVerdict::Enforcing(Enforcement::Partial),
                    ProbeEnforcement::Unusable => ProbeVerdict::Unusable,
                }
            }
            Runner::Seatbelt => {
                let exec = self.seatbelt_exec();
                let usable = if let Some(probe) = &self.internals.probe_seatbelt {
                    probe(&exec)
                } else {
                    self.default_probe_seatbelt(&exec)
                };
                if usable {
                    ProbeVerdict::Enforcing(Enforcement::Full)
                } else {
                    ProbeVerdict::Unusable
                }
            }
            Runner::WindowsAcl => {
                let usable = if let Some(probe) = &self.internals.probe_windows_acl {
                    probe()
                } else {
                    self.default_probe_windows_acl()
                };
                if usable {
                    ProbeVerdict::Enforcing(Enforcement::Partial)
                } else {
                    ProbeVerdict::Unusable
                }
            }
        }
    }

    fn runner_argv(
        &self,
        runner: Runner,
        policy: &LocalSandboxPolicy,
    ) -> Result<Vec<OsString>, LocalSandboxError> {
        let core_policy = policy.core_policy();
        match runner {
            Runner::Bwrap => {
                let mut argv = vec![self.bwrap_command.clone()];
                argv.extend(bwrap_profile_args(&core_policy)?);
                Ok(argv)
            }
            Runner::Landlock => {
                let mut argv = vec![self.landlock_launcher()];
                argv.extend(landlock_profile_args(&core_policy)?);
                Ok(argv)
            }
            Runner::Seatbelt => {
                let mut argv = vec![self.seatbelt_exec()];
                argv.extend(seatbelt_profile_args(&core_policy)?);
                Ok(argv)
            }
            Runner::WindowsAcl => self.windows_acl_runner_argv(policy),
        }
    }

    fn windows_acl_runner_argv(
        &self,
        policy: &LocalSandboxPolicy,
    ) -> Result<Vec<OsString>, LocalSandboxError> {
        let mut argv = self.windows_acl_runner_invocation();
        argv.extend([
            OsString::from("--workspace"),
            policy.workspace_root.clone().into_os_string(),
        ]);
        if policy.session_id.is_none() || policy.mode == SandboxMode::ReadOnly {
            argv.extend([
                OsString::from("--temp"),
                std::env::temp_dir().into_os_string(),
                OsString::from("--mode"),
                OsString::from(policy.mode.as_str()),
            ]);
            return Ok(argv);
        }
        let session_id = policy.session_id.as_deref().unwrap_or_default();
        let temp = self.materialize_acl_grant(session_id, &policy.workspace_root)?;
        argv.extend([
            OsString::from("--temp"),
            temp.dir.into_os_string(),
            OsString::from("--mode"),
            OsString::from(policy.mode.as_str()),
            OsString::from("--write-sid"),
            OsString::from(workspace_write_sid(&path_string(&policy.workspace_root))),
            OsString::from("--temp-write-sid"),
            OsString::from(temp.write_sid),
        ]);
        Ok(argv)
    }

    fn materialize_acl_grant(
        &self,
        session_id: &str,
        workspace_root: &Path,
    ) -> Result<AclTempHandle, LocalSandboxError> {
        let _acl_guard = self
            .acl_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let temp_root = std::env::temp_dir();
        let inside =
            is_temp_root_inside_workspace(workspace_root, &temp_root).map_err(|error| {
                preparation_error(
                    "workspace and temp directory resolution",
                    io_error_string(error),
                    Vec::new(),
                )
            })?;
        if inside {
            return Err(invalid_temp_root(workspace_root, &temp_root));
        }
        let workspace_key = path_string(workspace_root);
        let write_sid = workspace_write_sid(&workspace_key);
        let factory = self
            .internals
            .acl_grant_factory
            .clone()
            .unwrap_or_else(|| Arc::new(UnavailableAclGrantFactory));
        {
            let mut state = self.state_lock();
            if !state.workspace_grants.contains_key(&workspace_key) {
                let mut grant = factory
                    .create(&write_sid)
                    .map_err(|error| preparation_error("workspace grant", error, Vec::new()))?;
                if let Err(error) = grant.add(workspace_root, true) {
                    let cleanup_failures = match grant.dispose() {
                        Ok(()) => Vec::new(),
                        Err(cleanup_error) => vec![cleanup_error],
                    };
                    return Err(preparation_error(
                        "workspace grant",
                        error,
                        cleanup_failures,
                    ));
                }
                state.workspace_grants.insert(workspace_key.clone(), grant);
                state.workspace_grant_order.push(workspace_key.clone());
            }
            let key = format!(
                "[{},{}]",
                json_string(session_id),
                json_string(&workspace_key)
            );
            if let Some(existing) = state.temp_capabilities.get(&key) {
                return Ok(AclTempHandle {
                    dir: existing.dir.clone(),
                    write_sid: existing.write_sid.clone(),
                });
            }
        }

        let temp_dir = create_private_temp_dir(&temp_root).map_err(|error| {
            preparation_error(
                "private temp directory creation",
                io_error_string(error),
                Vec::new(),
            )
        })?;
        let temp_sid = temp_write_sid(&path_string(&temp_dir));
        let mut grant = match factory.create(&temp_sid) {
            Ok(grant) => Some(grant),
            Err(error) => {
                let cleanup_failures = self.cleanup_failed_temp_grant(None, &temp_dir);
                return Err(preparation_error(
                    "temp grant materialization",
                    error,
                    cleanup_failures,
                ));
            }
        };
        if let Err(error) = grant
            .as_mut()
            .expect("grant just created")
            .add(&temp_dir, false)
        {
            let cleanup_failures = self.cleanup_failed_temp_grant(grant, &temp_dir);
            return Err(preparation_error(
                "temp grant materialization",
                error,
                cleanup_failures,
            ));
        }
        let grant = grant.expect("grant just created");
        let capability = AclTempCapability {
            dir: temp_dir.clone(),
            write_sid: temp_sid.clone(),
            grant,
        };
        let key = format!(
            "[{},{}]",
            json_string(session_id),
            json_string(&workspace_key)
        );
        let mut state = self.state_lock();
        state.temp_capabilities.insert(key.clone(), capability);
        state.temp_capability_order.push(key);
        Ok(AclTempHandle {
            dir: temp_dir,
            write_sid: temp_sid,
        })
    }

    fn cleanup_failed_temp_grant(
        &self,
        grant: Option<Box<dyn AclWriteGrant>>,
        temp_dir: &Path,
    ) -> Vec<String> {
        let mut failures = Vec::new();
        if let Some(mut grant) = grant
            && let Err(error) = grant.dispose()
        {
            failures.push(error);
        }
        if let Err(error) = self.remove_temp_dir(temp_dir) {
            failures.push(error);
        }
        failures
    }

    fn remove_temp_dir(&self, dir: &Path) -> Result<(), String> {
        if let Some(remove) = &self.internals.rm_temp_dir {
            return remove(dir);
        }
        match std::fs::remove_dir_all(dir) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(io_error_string(error)),
        }
    }

    fn default_probe_bwrap(&self) -> bool {
        let policy = Policy {
            mode: SandboxMode::ReadOnly,
            workspace_root: "/".into(),
            additional_writable_roots: Vec::new(),
        };
        let Ok(mut args) = bwrap_profile_args(&policy) else {
            return false;
        };
        args.push("--".into());
        args.push("true".into());
        probe_status_zero(&self.bwrap_command, &args, self.probe_timeout, false)
    }

    fn default_probe_seatbelt(&self, seatbelt_exec: &OsStr) -> bool {
        let policy = Policy {
            mode: SandboxMode::ReadOnly,
            workspace_root: "/".into(),
            additional_writable_roots: Vec::new(),
        };
        let Ok(mut args) = seatbelt_profile_args(&policy) else {
            return false;
        };
        args.push("--".into());
        args.push("true".into());
        probe_status_zero(seatbelt_exec, &args, self.probe_timeout, false)
    }

    fn default_probe_windows_acl(&self) -> bool {
        let invocation = self.windows_acl_runner_invocation();
        let Some(program) = invocation.first() else {
            return false;
        };
        let temp = std::env::temp_dir().into_os_string();
        let mut args = invocation[1..].to_vec();
        args.extend([
            OsString::from("--workspace"),
            temp.clone(),
            OsString::from("--temp"),
            temp,
            OsString::from("--mode"),
            OsString::from("read-only"),
            OsString::from("--"),
            OsString::from("cmd"),
            OsString::from("/c"),
            OsString::from("exit"),
            OsString::from("0"),
        ]);
        probe_status_zero(program, &args, self.probe_timeout, false)
    }

    fn landlock_launcher(&self) -> OsString {
        self.internals
            .landlock_launcher
            .clone()
            .unwrap_or_else(default_landlock_launcher)
    }

    fn seatbelt_exec(&self) -> OsString {
        self.internals
            .seatbelt_exec
            .clone()
            .unwrap_or_else(|| OsString::from("sandbox-exec"))
    }

    /// Resolve the windows-acl runner argv prefix. Explicit test/integration
    /// overrides are exact. In the native migration the default is an absolute
    /// install-adjacent runner name rather than the TypeScript package's Node
    /// resolution, which is a documented cross-lane integration seam.
    fn windows_acl_runner_invocation(&self) -> Vec<OsString> {
        if let Some(override_args) = &self.internals.windows_acl_runner_args {
            return override_args.clone();
        }
        if let Some(entry) = &self.internals.windows_acl_runner_entry {
            if entry.is_file() {
                return vec![OsString::from("node"), entry.clone().into_os_string()];
            }
            return windows_acl_source_invocation();
        }
        self.internals
            .windows_acl_runner_locator
            .as_ref()
            .map(|locator| locator.invocation())
            .unwrap_or_else(|| (InstallAdjacentWindowsAclRunnerLocator).invocation())
    }
}

impl Drop for LocalSandboxProvider {
    fn drop(&mut self) {
        let failures = self.revoke_acl_grants_inner();
        let _ = self.record_cleanup_warnings(failures);
    }
}

impl SandboxProvider for LocalSandboxProvider {
    fn confine(&self, argv: Vec<OsString>, policy: &Policy) -> Result<ConfinedArgv, SandboxError> {
        let local_policy = LocalSandboxPolicy::from(policy);
        let confined = self
            .confine_detailed(&argv, &local_policy, None)
            .map_err(LocalSandboxError::into_core)?;
        Ok(ConfinedArgv {
            argv: confined.argv,
            enforcement: confined.enforcement,
            denial_signatures: confined.static_denial_signatures,
        })
    }
}

impl LocalSandboxProvider {
    fn revoke_acl_grants_inner(&self) -> Vec<String> {
        let (mut workspace_grants, workspace_order, mut temp_capabilities, temp_order) = {
            let mut state = self.state_lock();
            if state.workspace_grants.is_empty() && state.temp_capabilities.is_empty() {
                return Vec::new();
            }
            (
                std::mem::take(&mut state.workspace_grants),
                std::mem::take(&mut state.workspace_grant_order),
                std::mem::take(&mut state.temp_capabilities),
                std::mem::take(&mut state.temp_capability_order),
            )
        };
        let workspace_grants = workspace_order
            .into_iter()
            .filter_map(|key| workspace_grants.remove(&key))
            .collect::<Vec<_>>();
        let mut temp_grants = Vec::new();
        let mut temp_dirs = Vec::new();
        for key in temp_order {
            if let Some(capability) = temp_capabilities.remove(&key) {
                temp_dirs.push(capability.dir);
                temp_grants.push(capability.grant);
            }
        }
        let mut failures = Vec::new();
        for mut grant in workspace_grants.into_iter().chain(temp_grants) {
            if let Err(error) = grant.dispose() {
                failures.push(error);
            }
        }
        for dir in temp_dirs {
            if let Err(error) = self.remove_temp_dir(&dir) {
                failures.push(error);
            }
        }
        failures
    }
}

fn assert_positive_finite(name: &str, value: f64) -> Result<(), String> {
    if !value.is_finite() || value <= 0.0 {
        return Err(format!(
            "sandbox-local: {name} must be a positive finite number"
        ));
    }
    Ok(())
}

fn host_platform() -> String {
    match std::env::consts::OS {
        "macos" => "darwin".into(),
        "windows" => "win32".into(),
        other => other.into(),
    }
}

fn platform_chain(platform: &str) -> &'static [Runner] {
    match platform {
        "linux" => &[Runner::Bwrap, Runner::Landlock],
        "darwin" => &[Runner::Seatbelt],
        "win32" => &[Runner::WindowsAcl],
        _ => &[],
    }
}

fn default_landlock_launcher() -> OsString {
    // Native-package integration seam: the npm oracle resolves an absolute path
    // inside @deepseek-ai/node-addon-system-<platform>-<arch>. Rust deploys the
    // same launcher beside the host executable; the path remains absolute even
    // when absent so probing is the single availability signal.
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("/"))
        .join(LAUNCHER_BIN)
        .into_os_string()
}

fn default_windows_acl_runner() -> OsString {
    std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| PathBuf::from("/"))
        .join("windows-acl-runner")
        .into_os_string()
}

fn path_string(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

fn json_string(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            ch if ch < ' ' => out.push_str(&format!("\\u{:04x}", ch as u32)),
            ch => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn io_error_string(error: io::Error) -> String {
    // Node's String(error) includes the Error class name; keep the same shape
    // for preparation and cleanup diagnostics originating in Rust io errors.
    format!("Error: {error}")
}

fn create_private_temp_dir(temp_root: &Path) -> io::Result<PathBuf> {
    const CHARSET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_-";
    let mut rng = rand::rng();
    for _ in 0..100 {
        let suffix = (0..6)
            .map(|_| CHARSET[rng.random_range(0..CHARSET.len())] as char)
            .collect::<String>();
        let path = temp_root.join(format!("dsh-{suffix}"));
        #[cfg(unix)]
        let create_result = {
            use std::os::unix::fs::DirBuilderExt;
            std::fs::DirBuilder::new().mode(0o700).create(&path)
        };
        #[cfg(not(unix))]
        let create_result = std::fs::create_dir(&path);
        match create_result {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate a unique private temp directory",
    ))
}

fn probe_status_zero(
    program: &OsStr,
    args: &[OsString],
    timeout: Duration,
    capture_stdout: bool,
) -> bool {
    probe_command(program, args, timeout, capture_stdout)
        .map(|(status, _stdout)| status.success())
        .unwrap_or(false)
}

fn default_probe_landlock(launcher: &OsStr, timeout: Duration) -> ProbeEnforcement {
    let args = vec![OsString::from("--probe")];
    let Some((status, stdout)) = probe_command(launcher, &args, timeout, true) else {
        return ProbeEnforcement::Unusable;
    };
    if !status.success() {
        return ProbeEnforcement::Unusable;
    }
    if stdout.contains("partially enforced") {
        ProbeEnforcement::Partial
    } else {
        ProbeEnforcement::Full
    }
}

fn probe_command(
    program: &OsStr,
    args: &[OsString],
    timeout: Duration,
    capture_stdout: bool,
) -> Option<(ExitStatus, String)> {
    let mut command = Command::new(program);
    command.args(args);
    command.stdin(Stdio::null());
    if capture_stdout {
        command.stdout(Stdio::piped());
    } else {
        command.stdout(Stdio::null());
    }
    command.stderr(Stdio::null());
    let mut child = command.spawn().ok()?;
    let started = Instant::now();
    loop {
        if let Some(status) = child.try_wait().ok()? {
            let stdout = if capture_stdout {
                let mut bytes = Vec::new();
                if let Some(mut pipe) = child.stdout.take() {
                    let _ = pipe.read_to_end(&mut bytes);
                }
                String::from_utf8_lossy(&bytes).into_owned()
            } else {
                String::new()
            };
            return Some((status, stdout));
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            return None;
        }
        thread::sleep(Duration::from_millis(2));
    }
}

fn encode_uri_component(value: &str) -> String {
    let mut out = String::new();
    for byte in value.as_bytes() {
        let ch = *byte as char;
        if ch.is_ascii_alphanumeric()
            || matches!(ch, '-' | '_' | '.' | '!' | '~' | '*' | '\'' | '(' | ')')
        {
            out.push(ch);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn windows_acl_source_invocation() -> Vec<OsString> {
    // The npm oracle resolves tsx and the monorepo tsconfig through Node's
    // package graph. Rust keeps this development fallback behind the same argv
    // shape; production uses the native executable resolution above.
    let registration = format!(
        "import {{ register }} from {}; register({{ tsconfig: {} }});",
        json_string("tsx/esm/api"),
        json_string("tsconfig.base.json")
    );
    vec![
        OsString::from("node"),
        OsString::from("--import"),
        OsString::from(format!(
            "data:text/javascript,{}",
            encode_uri_component(&registration)
        )),
        OsString::from("@deepseek-ai/dsh-sandbox-windows-acl/src/runner.ts"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn policy(mode: SandboxMode) -> LocalSandboxPolicy {
        LocalSandboxPolicy {
            mode,
            workspace_root: "/ws".into(),
            additional_writable_roots: Vec::new(),
            session_id: None,
        }
    }

    fn argv() -> Vec<OsString> {
        vec!["true".into()]
    }

    #[test]
    fn config_validation_matches_the_oracle() {
        assert_eq!(
            LocalSandboxProvider::new(Config {
                runner_failure_signatures: vec!["x".into()],
                ..Config::default()
            })
            .unwrap_err(),
            "sandbox-local: runnerFailureSignatures requires runnerCommand"
        );
        assert_eq!(
            LocalSandboxProvider::new(Config {
                runner_command: vec!["runner".into()],
                ..Config::default()
            })
            .unwrap_err(),
            "sandbox-local: runnerCommand requires at least one runnerFailureSignatures entry"
        );
        for signature in ["  ", "fatal\ncontinued", "fatal\rcontinued"] {
            assert_eq!(
                LocalSandboxProvider::new(Config {
                    runner_command: vec!["runner".into()],
                    runner_failure_signatures: vec![signature.into()],
                    ..Config::default()
                })
                .unwrap_err(),
                "sandbox-local: runnerFailureSignatures entries must be non-empty single-line strings"
            );
        }
        assert_eq!(
            LocalSandboxProvider::new(Config {
                probe_timeout_ms: 0.0,
                ..Config::default()
            })
            .unwrap_err(),
            "sandbox-local: probeTimeoutMs must be a positive finite number"
        );
    }

    #[test]
    fn custom_runner_skips_chain_and_uses_bwrap_dialect() {
        let probes = Arc::new(AtomicUsize::new(0));
        let probe_probes = probes.clone();
        let mut provider = LocalSandboxProvider::new(Config {
            runner_command: vec!["fake-runner".into(), "--flag".into()],
            runner_failure_signatures: vec!["fake-runner: profile rejected".into()],
            ..Config::default()
        })
        .unwrap();
        provider.internals.platform = Some("linux".into());
        provider.internals.probe_bwrap = Some(Arc::new(move || {
            probe_probes.fetch_add(1, Ordering::SeqCst);
            false
        }));
        let confined = provider
            .confine_detailed(&argv(), &policy(SandboxMode::WorkspaceWrite), None)
            .unwrap();
        assert_eq!(confined.argv[0], OsString::from("fake-runner"));
        assert_eq!(confined.argv[1], OsString::from("--flag"));
        assert_eq!(confined.enforcement, Enforcement::Full);
        assert_eq!(
            confined.denial_signatures,
            vec!["read-only file system", "permission denied"]
        );
        assert_eq!(
            confined.runner_failure_rules,
            vec![RunnerFailureRule {
                allowed_exit_codes: None,
                fatal_signatures: vec!["fake-runner: profile rejected".into()],
                informational_lines: None,
            }]
        );
        assert_eq!(probes.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn confine_wraps_even_an_empty_command_argv_for_the_runner_to_reject() {
        let mut provider = LocalSandboxProvider::new(Config::default()).unwrap();
        provider.internals.platform = Some("darwin".into());
        let confined = provider
            .confine_detailed(&[], &policy(SandboxMode::ReadOnly), None)
            .unwrap();
        assert_eq!(confined.argv.last(), Some(&OsString::from("--")));
    }

    #[test]
    fn linux_probes_bwrap_once_and_caches_the_verdict() {
        let probes = Arc::new(AtomicUsize::new(0));
        let probe_probes = probes.clone();
        let mut provider = LocalSandboxProvider::new(Config::default()).unwrap();
        provider.internals.platform = Some("linux".into());
        provider.internals.probe_bwrap = Some(Arc::new(move || {
            probe_probes.fetch_add(1, Ordering::SeqCst);
            true
        }));
        let first = provider
            .confine_detailed(&argv(), &policy(SandboxMode::ReadOnly), None)
            .unwrap();
        provider
            .confine_detailed(&argv(), &policy(SandboxMode::WorkspaceWrite), None)
            .unwrap();
        assert_eq!(first.argv[0], OsString::from("bwrap"));
        assert_eq!(first.enforcement, Enforcement::Full);
        assert_eq!(first.denial_signatures, vec!["read-only file system"]);
        assert_eq!(
            first.runner_failure_rules,
            vec![RunnerFailureRule {
                allowed_exit_codes: None,
                fatal_signatures: vec!["bwrap: ".into()],
                informational_lines: None,
            }]
        );
        assert_eq!(probes.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn linux_falls_back_to_landlock_and_preserves_partial_verdict() {
        let mut provider = LocalSandboxProvider::new(Config::default()).unwrap();
        provider.internals.platform = Some("linux".into());
        provider.internals.probe_bwrap = Some(Arc::new(|| false));
        provider.internals.landlock_launcher = Some("launcher".into());
        provider.internals.probe_landlock = Some(Arc::new(|launcher| {
            assert_eq!(launcher, OsStr::new("launcher"));
            ProbeEnforcement::Partial
        }));
        let confined = provider
            .confine_detailed(&argv(), &policy(SandboxMode::ReadOnly), None)
            .unwrap();
        assert_eq!(confined.argv[0], OsString::from("launcher"));
        assert_eq!(confined.enforcement, Enforcement::Partial);
        assert_eq!(confined.denial_signatures, vec!["permission denied"]);
        assert_eq!(
            confined.runner_failure_rules,
            vec![RunnerFailureRule {
                allowed_exit_codes: Some(vec![LAUNCHER_FAILURE_EXIT]),
                fatal_signatures: vec!["landlock-run: ".into()],
                informational_lines: Some(vec![
                    "landlock-run: partial enforcement (older Landlock ABI)".into()
                ]),
            }]
        );
    }

    #[test]
    fn darwin_selects_seatbelt_without_probing() {
        let probes = Arc::new(AtomicUsize::new(0));
        let probe_probes = probes.clone();
        let mut provider = LocalSandboxProvider::new(Config::default()).unwrap();
        provider.internals.platform = Some("darwin".into());
        provider.internals.probe_seatbelt = Some(Arc::new(move |_| {
            probe_probes.fetch_add(1, Ordering::SeqCst);
            false
        }));
        let confined = provider
            .confine_detailed(&argv(), &policy(SandboxMode::ReadOnly), None)
            .unwrap();
        assert_eq!(confined.argv[0], OsString::from("sandbox-exec"));
        assert_eq!(confined.enforcement, Enforcement::Full);
        assert_eq!(probes.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn unsupported_platform_fails_closed_and_caches_unavailable() {
        let probes = Arc::new(AtomicUsize::new(0));
        let probe_probes = probes.clone();
        let mut provider = LocalSandboxProvider::new(Config::default()).unwrap();
        provider.internals.platform = Some("freebsd".into());
        provider.internals.probe_bwrap = Some(Arc::new(move || {
            probe_probes.fetch_add(1, Ordering::SeqCst);
            true
        }));
        let error = provider
            .confine_detailed(&argv(), &policy(SandboxMode::ReadOnly), None)
            .unwrap_err();
        assert_eq!(error.code(), "SANDBOX_UNAVAILABLE");
        assert!(error.to_string().contains("Install bubblewrap"));
        assert!(
            provider
                .confine_detailed(&argv(), &policy(SandboxMode::ReadOnly), None)
                .is_err()
        );
        assert_eq!(probes.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn windows_acl_probe_selection_uses_partial_enforcement_and_exact_rules() {
        let mut provider = LocalSandboxProvider::new(Config::default()).unwrap();
        provider.internals.chain = Some(vec![Runner::WindowsAcl, Runner::Bwrap]);
        provider.internals.probe_windows_acl = Some(Arc::new(|| true));
        provider.internals.probe_bwrap = Some(Arc::new(|| false));
        provider.internals.windows_acl_runner_args =
            Some(vec!["node".into(), "windows-acl-runner.js".into()]);
        let confined = provider
            .confine_detailed(&argv(), &policy(SandboxMode::ReadOnly), None)
            .unwrap();
        assert_eq!(confined.argv[0], OsString::from("node"));
        assert_eq!(confined.argv[1], OsString::from("windows-acl-runner.js"));
        assert_eq!(confined.enforcement, Enforcement::Partial);
        assert_eq!(
            confined.denial_signatures,
            vec![
                "access is denied",
                "access to the path",
                "permission denied",
                "operation not permitted"
            ]
        );
        assert_eq!(
            confined.runner_failure_rules,
            vec![RunnerFailureRule {
                allowed_exit_codes: Some(vec![WINDOWS_ACL_RUNNER_FAILURE_EXIT]),
                fatal_signatures: vec!["windows-acl-run: ".into()],
                informational_lines: None,
            }]
        );
        assert_eq!(
            confined.argv[confined.argv.len() - 4..],
            [
                OsString::from("--mode"),
                OsString::from("read-only"),
                OsString::from("--"),
                OsString::from("true")
            ]
        );
    }

    #[cfg(unix)]
    fn executable_script(contents: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let dir = create_private_temp_dir(&std::env::temp_dir()).unwrap();
        let path = dir.join("fake-runner");
        std::fs::write(&path, contents).unwrap();
        let mut permissions = std::fs::metadata(&path).unwrap().permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).unwrap();
        path
    }

    #[cfg(unix)]
    #[test]
    fn default_landlock_probe_parses_full_and_partial_reports() {
        for (report, expected) in [
            ("landlock: fully enforced", Enforcement::Full),
            (
                "landlock: partially enforced (older ABI)",
                Enforcement::Partial,
            ),
        ] {
            let launcher = executable_script(&format!(
                "#!/bin/sh\nif [ \"$1\" = \"--probe\" ]; then echo \"{report}\"; exit 0; fi\nexit {LAUNCHER_FAILURE_EXIT}\n"
            ));
            let mut provider = LocalSandboxProvider::new(Config::default()).unwrap();
            provider.internals.platform = Some("linux".into());
            provider.internals.probe_bwrap = Some(Arc::new(|| false));
            provider.internals.landlock_launcher = Some(launcher.clone().into_os_string());
            let confined = provider
                .confine_detailed(&argv(), &policy(SandboxMode::ReadOnly), None)
                .unwrap();
            assert_eq!(confined.enforcement, expected);
            assert_eq!(confined.argv[0], launcher.clone().into_os_string());
            let _ = std::fs::remove_dir_all(launcher.parent().unwrap());
        }
    }

    #[cfg(unix)]
    #[test]
    fn default_landlock_probe_reads_failure_as_unusable() {
        let launcher = executable_script(&format!("#!/bin/sh\nexit {LAUNCHER_FAILURE_EXIT}\n"));
        let mut provider = LocalSandboxProvider::new(Config::default()).unwrap();
        provider.internals.platform = Some("linux".into());
        provider.internals.probe_bwrap = Some(Arc::new(|| false));
        provider.internals.landlock_launcher = Some(launcher.clone().into_os_string());
        let error = provider
            .confine_detailed(&argv(), &policy(SandboxMode::ReadOnly), None)
            .unwrap_err();
        assert_eq!(error.code(), "SANDBOX_UNAVAILABLE");
        let _ = std::fs::remove_dir_all(launcher.parent().unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn probe_timeout_bounds_the_default_landlock_probe() {
        let launcher =
            executable_script("#!/bin/sh\nsleep 1\necho \"landlock: fully enforced\"\nexit 0\n");
        for (timeout_ms, usable) in [(15_000.0, true), (250.0, false)] {
            let mut provider = LocalSandboxProvider::new(Config {
                probe_timeout_ms: timeout_ms,
                ..Config::default()
            })
            .unwrap();
            provider.internals.platform = Some("linux".into());
            provider.internals.probe_bwrap = Some(Arc::new(|| false));
            provider.internals.landlock_launcher = Some(launcher.clone().into_os_string());
            let result = provider.confine_detailed(&argv(), &policy(SandboxMode::ReadOnly), None);
            assert_eq!(result.is_ok(), usable, "timeout_ms={timeout_ms}");
        }
        let _ = std::fs::remove_dir_all(launcher.parent().unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn default_seatbelt_probe_selects_zero_exit_and_rejects_failure() {
        for (status, usable) in [(0, true), (1, false)] {
            let exec = executable_script(&format!("#!/bin/sh\nexit {status}\n"));
            let mut provider = LocalSandboxProvider::new(Config::default()).unwrap();
            provider.internals.chain = Some(vec![Runner::Bwrap, Runner::Seatbelt]);
            provider.internals.probe_bwrap = Some(Arc::new(|| false));
            provider.internals.seatbelt_exec = Some(exec.clone().into_os_string());
            let result = provider.confine_detailed(&argv(), &policy(SandboxMode::ReadOnly), None);
            if usable {
                let confined = result.unwrap();
                assert_eq!(confined.argv[0], exec.clone().into_os_string());
                assert_eq!(confined.enforcement, Enforcement::Full);
            } else {
                assert_eq!(result.unwrap_err().code(), "SANDBOX_UNAVAILABLE");
            }
            let _ = std::fs::remove_dir_all(exec.parent().unwrap());
        }
    }

    #[test]
    fn empty_windows_acl_runner_invocation_probes_unusable_and_walks_on() {
        let mut provider = LocalSandboxProvider::new(Config::default()).unwrap();
        provider.internals.chain = Some(vec![Runner::WindowsAcl, Runner::Bwrap]);
        provider.internals.windows_acl_runner_args = Some(Vec::new());
        provider.internals.probe_bwrap = Some(Arc::new(|| true));
        let confined = provider
            .confine_detailed(&argv(), &policy(SandboxMode::ReadOnly), None)
            .unwrap();
        assert_eq!(confined.argv[0], OsString::from("bwrap"));
    }

    #[test]
    fn windows_acl_runner_prefers_existing_built_entry() {
        let dir = create_private_temp_dir(&std::env::temp_dir()).unwrap();
        let entry = dir.join("runner.js");
        std::fs::write(&entry, "").unwrap();
        let mut provider = LocalSandboxProvider::new(Config::default()).unwrap();
        provider.internals.chain = Some(vec![Runner::WindowsAcl, Runner::Bwrap]);
        provider.internals.probe_windows_acl = Some(Arc::new(|| true));
        provider.internals.probe_bwrap = Some(Arc::new(|| false));
        provider.internals.windows_acl_runner_entry = Some(entry.clone());
        let confined = provider
            .confine_detailed(&argv(), &policy(SandboxMode::ReadOnly), None)
            .unwrap();
        assert_eq!(confined.argv[0], OsString::from("node"));
        assert_eq!(confined.argv[1], entry.clone().into_os_string());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn windows_acl_runner_absent_built_entry_uses_source_loader_shape() {
        let dir = create_private_temp_dir(&std::env::temp_dir()).unwrap();
        let absent = dir.join("runner.js");
        let mut provider = LocalSandboxProvider::new(Config::default()).unwrap();
        provider.internals.chain = Some(vec![Runner::WindowsAcl, Runner::Bwrap]);
        provider.internals.probe_windows_acl = Some(Arc::new(|| true));
        provider.internals.probe_bwrap = Some(Arc::new(|| false));
        provider.internals.windows_acl_runner_entry = Some(absent);
        let confined = provider
            .confine_detailed(&argv(), &policy(SandboxMode::ReadOnly), None)
            .unwrap();
        assert_eq!(confined.argv[0], OsString::from("node"));
        assert_eq!(confined.argv[1], OsString::from("--import"));
        assert!(
            confined.argv[2]
                .to_string_lossy()
                .starts_with("data:text/javascript,")
        );
        assert!(confined.argv[3].to_string_lossy().ends_with("runner.ts"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn cancellation_happens_before_any_policy_or_grant_work() {
        let provider = LocalSandboxProvider::new(Config::default()).unwrap();
        let error = provider
            .confine_detailed(
                &argv(),
                &policy(SandboxMode::WorkspaceWrite),
                Some(&|| Some("cancel before grant creation".into())),
            )
            .unwrap_err();
        assert!(matches!(
            error,
            LocalSandboxError::Aborted(reason) if reason == "cancel before grant creation"
        ));
    }

    #[derive(Default)]
    struct MemoryAclState {
        events: Vec<String>,
        add_failure: Option<String>,
        add_failure_standing: Option<bool>,
        dispose_failure: Option<String>,
        create_failure: Option<String>,
    }

    struct MemoryAclFactory {
        state: Arc<Mutex<MemoryAclState>>,
    }

    struct MemoryAclGrant {
        state: Arc<Mutex<MemoryAclState>>,
        write_sid: String,
    }

    impl AclGrantFactory for MemoryAclFactory {
        fn create(&self, write_sid: &str) -> Result<Box<dyn AclWriteGrant>, String> {
            let mut state = self.state.lock().unwrap();
            state.events.push(format!("create:{write_sid}"));
            if let Some(error) = state.create_failure.clone() {
                return Err(error);
            }
            drop(state);
            Ok(Box::new(MemoryAclGrant {
                state: self.state.clone(),
                write_sid: write_sid.to_owned(),
            }))
        }
    }

    impl AclWriteGrant for MemoryAclGrant {
        fn add(&mut self, path: &Path, standing: bool) -> Result<(), String> {
            let mut state = self.state.lock().unwrap();
            state.events.push(format!(
                "add:{}:{standing}:{}",
                self.write_sid,
                path.display()
            ));
            if let Some(error) = state.add_failure.clone()
                && state
                    .add_failure_standing
                    .is_none_or(|expected| expected == standing)
            {
                return Err(error);
            }
            Ok(())
        }

        fn dispose(&mut self) -> Result<(), String> {
            let mut state = self.state.lock().unwrap();
            state.events.push(format!("dispose:{}", self.write_sid));
            if let Some(error) = state.dispose_failure.clone() {
                return Err(error);
            }
            Ok(())
        }
    }

    fn memory_acl() -> (Arc<MemoryAclFactory>, Arc<Mutex<MemoryAclState>>) {
        let state = Arc::new(Mutex::new(MemoryAclState::default()));
        (
            Arc::new(MemoryAclFactory {
                state: state.clone(),
            }),
            state,
        )
    }

    fn windows_provider(factory: Arc<MemoryAclFactory>) -> LocalSandboxProvider {
        let mut provider = LocalSandboxProvider::new(Config::default()).unwrap();
        provider.internals.chain = Some(vec![Runner::WindowsAcl]);
        provider.internals.windows_acl_runner_args =
            Some(vec!["node".into(), "windows-acl-runner.js".into()]);
        provider.internals.acl_grant_factory = Some(factory);
        provider
    }

    fn workspace_fixture() -> PathBuf {
        create_private_temp_dir(&std::env::temp_dir())
            .unwrap()
            .canonicalize()
            .unwrap()
    }

    fn flag(argv: &[OsString], name: &str) -> Option<OsString> {
        argv.iter()
            .position(|arg| arg == OsStr::new(name))
            .and_then(|index| argv.get(index + 1))
            .cloned()
    }

    fn session_policy(workspace_root: &Path, session_id: &str) -> LocalSandboxPolicy {
        LocalSandboxPolicy {
            mode: SandboxMode::WorkspaceWrite,
            workspace_root: workspace_root.to_path_buf(),
            additional_writable_roots: Vec::new(),
            session_id: Some(session_id.into()),
        }
    }

    #[test]
    fn windows_workspace_write_materializes_and_reuses_exact_capability_argv() {
        let (factory, state) = memory_acl();
        let provider = windows_provider(factory);
        let workspace = workspace_fixture();
        let policy = session_policy(&workspace, "sess-1");
        let confined = provider
            .confine_detailed(
                &["pwsh".into(), "/Command".into(), "x".into()],
                &policy,
                None,
            )
            .unwrap();
        let temp = flag(&confined.argv, "--temp").expect("temp flag");
        let temp_path = PathBuf::from(&temp);
        assert!(temp_path.is_dir());
        let basename = temp_path.file_name().unwrap().to_str().unwrap();
        assert!(basename.starts_with("dsh-"));
        assert_eq!(basename.len(), "dsh-xxxxxx".len());
        let temp_sid = flag(&confined.argv, "--temp-write-sid").expect("temp sid");
        let workspace_sid = workspace_write_sid(&workspace.to_string_lossy());
        assert_eq!(
            confined.argv,
            vec![
                OsString::from("node"),
                OsString::from("windows-acl-runner.js"),
                OsString::from("--workspace"),
                workspace.clone().into_os_string(),
                OsString::from("--temp"),
                temp.clone(),
                OsString::from("--mode"),
                OsString::from("workspace-write"),
                OsString::from("--write-sid"),
                OsString::from(workspace_sid.clone()),
                OsString::from("--temp-write-sid"),
                temp_sid.clone(),
                OsString::from("--"),
                OsString::from("pwsh"),
                OsString::from("/Command"),
                OsString::from("x"),
            ]
        );
        let repeated = provider
            .confine_detailed(
                &["pwsh".into(), "/Command".into(), "x".into()],
                &policy,
                None,
            )
            .unwrap();
        assert_eq!(repeated.argv, confined.argv);
        let events = state.lock().unwrap().events.clone();
        assert_eq!(
            events.len(),
            4,
            "create/add happen once for workspace and temp"
        );
        assert!(events[0].starts_with(&format!("create:{workspace_sid}")));
        assert!(events[1].contains(":true:"));
        assert!(events[2].starts_with(&format!("create:{}", temp_sid.to_string_lossy())));
        assert!(events[3].contains(":false:"));

        assert!(provider.revoke_acl_grants().is_empty());
        assert!(!temp_path.exists());
        let _ = std::fs::remove_dir_all(&workspace);
    }

    #[test]
    fn windows_read_only_and_agentless_workspace_write_create_no_grants() {
        let (factory, state) = memory_acl();
        let provider = windows_provider(factory);
        let workspace = workspace_fixture();
        let mut read_only = session_policy(&workspace, "switch");
        read_only.mode = SandboxMode::ReadOnly;
        read_only
            .additional_writable_roots
            .push(workspace.join("missing-extra"));
        let confined = provider
            .confine_detailed(&argv(), &read_only, None)
            .unwrap();
        assert_eq!(
            flag(&confined.argv, "--temp"),
            Some(std::env::temp_dir().into_os_string())
        );
        assert!(flag(&confined.argv, "--write-sid").is_none());

        let mut agentless = LocalSandboxPolicy {
            session_id: None,
            ..session_policy(&workspace, "ignored")
        };
        agentless
            .additional_writable_roots
            .push(workspace.join("missing-extra"));
        let confined = provider
            .confine_detailed(&argv(), &agentless, None)
            .unwrap();
        assert_eq!(
            flag(&confined.argv, "--temp"),
            Some(std::env::temp_dir().into_os_string())
        );
        assert!(flag(&confined.argv, "--write-sid").is_none());
        assert!(state.lock().unwrap().events.is_empty());
        let _ = std::fs::remove_dir_all(&workspace);
    }

    #[test]
    fn windows_sessions_and_workspaces_receive_distinct_temp_capabilities() {
        let (factory, _state) = memory_acl();
        let provider = windows_provider(factory);
        let workspace_a = workspace_fixture();
        let workspace_b = workspace_fixture();
        let parent = provider
            .confine_detailed(&argv(), &session_policy(&workspace_a, "parent"), None)
            .unwrap();
        let child = provider
            .confine_detailed(&argv(), &session_policy(&workspace_a, "child"), None)
            .unwrap();
        let moved = provider
            .confine_detailed(&argv(), &session_policy(&workspace_b, "parent"), None)
            .unwrap();
        assert_ne!(flag(&parent.argv, "--temp"), flag(&child.argv, "--temp"));
        assert_ne!(flag(&parent.argv, "--temp"), flag(&moved.argv, "--temp"));
        assert_ne!(
            flag(&parent.argv, "--temp-write-sid"),
            flag(&child.argv, "--temp-write-sid")
        );
        assert!(provider.revoke_acl_grants().is_empty());
        let _ = std::fs::remove_dir_all(&workspace_a);
        let _ = std::fs::remove_dir_all(&workspace_b);
    }

    #[test]
    fn windows_unresolvable_workspace_fails_resolution_before_any_grant() {
        let (factory, state) = memory_acl();
        let provider = windows_provider(factory);
        let base = workspace_fixture();
        let workspace = base.join("missing");
        let error = provider
            .confine_detailed(&argv(), &session_policy(&workspace, "missing"), None)
            .unwrap_err();
        assert_eq!(error.code(), "SANDBOX_PREPARATION_FAILED");
        assert!(
            error
                .to_string()
                .contains("workspace and temp directory resolution failed")
        );
        assert!(state.lock().unwrap().events.is_empty());
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn windows_temp_root_inside_workspace_is_invalid_before_acl_mutation() {
        let (factory, state) = memory_acl();
        let provider = windows_provider(factory);
        let workspace = std::env::temp_dir().canonicalize().unwrap();
        let error = provider
            .confine_detailed(&argv(), &session_policy(&workspace, "overlap"), None)
            .unwrap_err();
        assert_eq!(error.code(), "SANDBOX_INVALID_TEMP_ROOT");
        assert!(
            error
                .to_string()
                .contains("temp root must be outside the workspace")
        );
        assert!(state.lock().unwrap().events.is_empty());
    }

    #[test]
    fn windows_workspace_sid_allocation_failure_is_coded_before_any_grant() {
        let (factory, state) = memory_acl();
        state.lock().unwrap().create_failure =
            Some("Error: ConvertStringSidToSidW failed (Win32 1337)".into());
        let provider = windows_provider(factory);
        let workspace = workspace_fixture();
        let error = provider
            .confine_detailed(&argv(), &session_policy(&workspace, "sid-fail"), None)
            .unwrap_err();
        assert_eq!(error.code(), "SANDBOX_PREPARATION_FAILED");
        assert!(
            error.to_string().contains(
                "workspace grant failed: Error: ConvertStringSidToSidW failed (Win32 1337)"
            )
        );
        match error {
            LocalSandboxError::Preparation {
                cause: Some(PreparationCause::Single(cause)),
                ..
            } => assert_eq!(cause, "Error: ConvertStringSidToSidW failed (Win32 1337)"),
            other => panic!("expected single preparation cause, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&workspace);
    }

    #[test]
    fn windows_workspace_add_failure_disposes_and_aggregates_cleanup_failure() {
        let (factory, state) = memory_acl();
        state.lock().unwrap().add_failure = Some("Error: workspace grant exploded".into());
        state.lock().unwrap().add_failure_standing = Some(true);
        let provider = windows_provider(factory.clone());
        let workspace = workspace_fixture();
        let error = provider
            .confine_detailed(&argv(), &session_policy(&workspace, "workspace-fail"), None)
            .unwrap_err();
        assert_eq!(error.code(), "SANDBOX_PREPARATION_FAILED");
        assert!(error.to_string().contains(
            "workspace grant failed: Error: workspace grant exploded. The command did not run"
        ));
        assert!(
            state
                .lock()
                .unwrap()
                .events
                .iter()
                .any(|event| event.starts_with("dispose:"))
        );

        state.lock().unwrap().dispose_failure = Some("Error: workspace cleanup exploded".into());
        let error = provider
            .confine_detailed(
                &argv(),
                &session_policy(&workspace, "workspace-cleanup-fail"),
                None,
            )
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("workspace grant failed and its cleanup also failed")
        );
        match error {
            LocalSandboxError::Preparation {
                cause: Some(PreparationCause::Aggregate { errors, .. }),
                ..
            } => assert_eq!(
                errors,
                vec![
                    "Error: workspace grant exploded".to_owned(),
                    "Error: workspace cleanup exploded".to_owned()
                ]
            ),
            other => panic!("expected aggregate preparation cause, got {other:?}"),
        }
        let _ = std::fs::remove_dir_all(&workspace);
    }

    #[test]
    fn windows_temp_add_failure_removes_the_private_directory_and_aggregates() {
        let (factory, state) = memory_acl();
        let provider = windows_provider(factory);
        let workspace = workspace_fixture();
        {
            let mut memory = state.lock().unwrap();
            memory.add_failure = Some("Error: temp add exploded".into());
            memory.add_failure_standing = Some(false);
        }
        let error = provider
            .confine_detailed(&argv(), &session_policy(&workspace, "add-fail"), None)
            .unwrap_err();
        assert_eq!(error.code(), "SANDBOX_PREPARATION_FAILED");
        let events = state.lock().unwrap().events.clone();
        let temp_add = events
            .iter()
            .find(|event| event.contains(":false:"))
            .expect("temp add event");
        let temp_path = temp_add.rsplit_once(':').unwrap().1;
        assert!(!Path::new(temp_path).exists());
        assert!(events.iter().any(|event| event.starts_with("dispose:")));
        let _ = std::fs::remove_dir_all(&workspace);
    }

    #[test]
    fn teardown_accumulates_grant_and_temp_removal_failures_as_warnings() {
        let (factory, state) = memory_acl();
        let mut provider = windows_provider(factory);
        let workspace = workspace_fixture();
        let confined = provider
            .confine_detailed(&argv(), &session_policy(&workspace, "dispose"), None)
            .unwrap();
        let temp = PathBuf::from(flag(&confined.argv, "--temp").unwrap());
        state.lock().unwrap().dispose_failure = Some("revoke exploded".into());
        provider.internals.rm_temp_dir = Some(Arc::new(|_| Err("rm exploded".into())));
        let logged = Arc::new(Mutex::new(Vec::<String>::new()));
        let logged_hook = logged.clone();
        provider.internals.logger_warn = Some(Arc::new(move |warning| {
            logged_hook.lock().unwrap().push(warning.to_owned());
        }));
        let failures = provider.revoke_acl_grants();
        assert_eq!(
            failures,
            vec![
                "revoke exploded".to_owned(),
                "revoke exploded".to_owned(),
                "rm exploded".to_owned()
            ]
        );
        let warnings = provider.cleanup_warnings();
        assert_eq!(
            warnings[0],
            "sandbox-local: windows-acl grant cleanup completed with 3 failure(s)"
        );
        assert_eq!(logged.lock().unwrap().as_slice(), warnings.as_slice());
        assert!(temp.exists());
        let _ = std::fs::remove_dir_all(&temp);
        let _ = std::fs::remove_dir_all(&workspace);
    }
}
