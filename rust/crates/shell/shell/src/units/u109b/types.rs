use dsh_prelude::serde::{Deserialize, Deserializer, Serialize, Serializer};
use dsh_prelude::{anyhow, async_trait};
use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use dsh_subprocess_subprocess::{CancellationToken, OutputRead};

use super::DSH_ENV_PREFIX;

/// One environment key inside the harness-managed `DSH_` namespace.
///
/// TypeScript expresses this as the template type `` `DSH_${string}` ``. The
/// constructor and deserializer perform the same namespace check at Rust value
/// boundaries.
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct DshEnvironmentKey(String);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InvalidDshEnvironmentKey {
    key: String,
}

impl InvalidDshEnvironmentKey {
    pub fn key(&self) -> &str {
        &self.key
    }
}

impl fmt::Display for InvalidDshEnvironmentKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "managed environment key {:?} is outside the {DSH_ENV_PREFIX} namespace",
            self.key
        )
    }
}

impl std::error::Error for InvalidDshEnvironmentKey {}

impl DshEnvironmentKey {
    pub fn new(key: impl Into<String>) -> Result<Self, InvalidDshEnvironmentKey> {
        let key = key.into();
        if key.starts_with(DSH_ENV_PREFIX) {
            Ok(Self(key))
        } else {
            Err(InvalidDshEnvironmentKey { key })
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for DshEnvironmentKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl TryFrom<String> for DshEnvironmentKey {
    type Error = InvalidDshEnvironmentKey;

    fn try_from(key: String) -> Result<Self, Self::Error> {
        Self::new(key)
    }
}

impl TryFrom<&str> for DshEnvironmentKey {
    type Error = InvalidDshEnvironmentKey;

    fn try_from(key: &str) -> Result<Self, Self::Error> {
        Self::new(key)
    }
}

impl Serialize for DshEnvironmentKey {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for DshEnvironmentKey {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let key = String::deserialize(deserializer)?;
        Self::new(key).map_err(dsh_prelude::serde::de::Error::custom)
    }
}

/// Trusted DeepSeek Harness variables for one child-process execution.
pub type DshEnvironment = BTreeMap<DshEnvironmentKey, String>;

/// File-effect policy mode, member-identical to `SandboxMode` in the sandbox seam.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum SandboxMode {
    ReadOnly,
    WorkspaceWrite,
    DangerFullAccess,
}

impl SandboxMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::WorkspaceWrite => "workspace-write",
            Self::DangerFullAccess => "danger-full-access",
        }
    }
}

/// How completely a selected sandbox backend enforces the requested mode.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum SandboxEnforcement {
    Full,
    Partial,
}

/// The complete file-effect policy resolved for one shell execution.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SandboxExecutionPolicy {
    pub mode: SandboxMode,
    pub workspace_root: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub additional_writable_roots: Option<Vec<String>>,
    /// Opaque session identity used by backends with per-session state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
}

/// One captured stream: retained tail text plus recovery information.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct CollectedOutput {
    pub text: String,
    pub truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spill_path: Option<String>,
}

/// One non-consuming offset read over a captured output stream.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SubprocessOutputRead {
    pub text: String,
    pub next_offset: u64,
    pub lossy: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spill_path: Option<String>,
}

impl From<OutputRead> for SubprocessOutputRead {
    /// Project the subprocess migration scaffold's byte-tail read into the
    /// shell seam's text vocabulary. The scaffold has no spill-path fact, so
    /// the projection never invents one.
    fn from(read: OutputRead) -> Self {
        Self {
            text: read.text().into_owned(),
            next_offset: read.next_offset,
            lossy: read.lossy,
            spill_path: None,
        }
    }
}

impl From<OutputRead> for CollectedOutput {
    /// Project a whole-stream (`offset = 0`) scaffold read into final output.
    fn from(read: OutputRead) -> Self {
        Self {
            text: read.text().into_owned(),
            truncated: read.lossy,
            spill_path: None,
        }
    }
}

/// Cursor-free incremental access to one collected output stream.
pub trait SubprocessOutputReader: Send + Sync {
    fn read_from(&self, from_byte: u64) -> SubprocessOutputRead;
}

/// An empty collected stream. Its whole-stream length remains zero no matter
/// which offset a caller supplies.
#[derive(Clone, Copy, Debug, Default)]
pub struct EmptyOutputReader;

impl SubprocessOutputReader for EmptyOutputReader {
    fn read_from(&self, _from_byte: u64) -> SubprocessOutputRead {
        SubprocessOutputRead {
            text: String::new(),
            next_offset: 0,
            lossy: false,
            spill_path: None,
        }
    }
}

impl<F> SubprocessOutputReader for F
where
    F: Fn(u64) -> SubprocessOutputRead + Send + Sync,
{
    fn read_from(&self, from_byte: u64) -> SubprocessOutputRead {
        self(from_byte)
    }
}

/// Non-consuming offset readers over a background process's captured streams.
#[derive(Clone)]
pub struct ShellObservedStreams {
    pub stdout: Arc<dyn SubprocessOutputReader>,
    pub stderr: Arc<dyn SubprocessOutputReader>,
}

impl Default for ShellObservedStreams {
    fn default() -> Self {
        Self {
            stdout: Arc::new(EmptyOutputReader),
            stderr: Arc::new(EmptyOutputReader),
        }
    }
}

/// Sandbox facts for one run, present only when a sandboxing executor handled it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ShellSandboxInfo {
    pub mode: SandboxMode,
    pub denied: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enforcement: Option<SandboxEnforcement>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner_failed: Option<bool>,
}

/// What the executor does when its deadline expires.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum ShellExpiryPolicy {
    /// Stop the command at expiry and classify the result `timedOut`.
    #[default]
    Kill,
    /// Arm no executor deadline at all.
    None,
}

/// A caller's execution request before implementation-owned defaults and caps.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ShellExecRequest {
    pub command: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workdir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_expiry: Option<ShellExpiryPolicy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdout_max_bytes: Option<f64>,
    /// Runtime cancellation handle. Like TypeScript's `AbortSignal`, it is not
    /// part of the serializable request shape. Implementations kill the command
    /// when it fires and treat an already-cancelled token as fired.
    #[serde(skip)]
    pub signal: Option<CancellationToken>,
    /// Bytes to write to stdin before closing it; absent means no stdin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdin: Option<String>,
    /// Ordinary environment entries. Managed facts still merge after them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<BTreeMap<String, String>>,
    /// Harness-owned `DSH_*` variables for this execution; they merge after
    /// `env`, so ordinary entries cannot displace current managed facts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_env: Option<DshEnvironment>,
    /// Fully resolved per-call sandbox policy; sandboxing executors default it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_policy: Option<SandboxExecutionPolicy>,
}

impl ShellExecRequest {
    pub fn new(command: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            workdir: None,
            timeout_ms: None,
            on_expiry: None,
            stdout_max_bytes: None,
            signal: None,
            stdin: None,
            env: None,
            dsh_env: None,
            sandbox_policy: None,
        }
    }
}

/// A fully-resolved execution specification.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ShellExecSpec {
    pub command: String,
    pub workdir: String,
    pub timeout_ms: f64,
    pub on_expiry: ShellExpiryPolicy,
    pub stdout_max_bytes: f64,
    /// Cancellation handle carried from the request.
    #[serde(skip)]
    pub signal: Option<CancellationToken>,
    /// Bytes to write to stdin before closing it; absent means no stdin.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdin: Option<String>,
    /// Ordinary environment entries carried through from the request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<BTreeMap<String, String>>,
    /// Managed `DSH_*` snapshot; merges after `env`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dsh_env: Option<DshEnvironment>,
    /// The source interface carries this required property with an `undefined`
    /// value when unsandboxed; `None` is the Rust representation of that value.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_policy: Option<SandboxExecutionPolicy>,
}

/// The outcome of a foreground run, including timeout during preparation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ShellRunResult {
    pub exit_code: Option<i32>,
    /// Node-compatible signal name (for example `SIGTERM`).
    pub signal: Option<String>,
    pub timed_out: bool,
    pub aborted: bool,
    pub timeout_ms: f64,
    pub stdout: CollectedOutput,
    pub stderr: CollectedOutput,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<ShellSandboxInfo>,
}

/// Lifecycle of a background process.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "lowercase")]
pub enum ShellProcessStatus {
    Running,
    Completed,
    Killed,
}

/// One consuming incremental output read.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ShellProcessRead {
    pub delta: String,
    pub lossy: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stdout_spill_path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stderr_spill_path: Option<String>,
}

/// A live or settled background process handle.
///
/// Methods use interior mutability because the TypeScript handle exposes
/// mutable snapshot properties and consuming cursor behavior behind ordinary
/// method calls. `done` settles exactly once and never fails: provider failure
/// is represented as `Killed` plus its stderr note.
#[async_trait]
pub trait ShellProcess: Send + Sync {
    /// Process lifecycle state, settled exactly once.
    fn status(&self) -> ShellProcessStatus;
    /// Exit code once finished; `None` means signal-killed or still running.
    fn exit_code(&self) -> Option<i32>;
    /// Terminating signal name, when signal-killed.
    fn signal(&self) -> Option<String>;
    /// Complete when the underlying process settles. This never fails: provider
    /// rejection settles as `Killed` with its stage-neutral error on stderr.
    async fn done(&self);
    /// Sandbox facts, stamped once a confined process settles.
    fn sandbox(&self) -> Option<ShellSandboxInfo>;
    /// Consume output produced since the previous read. Consecutive reads never
    /// re-deliver output; lost bytes set `lossy` and expose spill paths when available.
    fn read_output(&self) -> ShellProcessRead;
    /// Non-consuming offset readers over the same captured streams drained by
    /// `read_output`, including the provider-failure note after a rejected spawn.
    fn observed(&self) -> ShellObservedStreams;
    /// Terminate the provider-managed range. Returns `false` after settlement.
    fn kill(&self) -> bool;
}

/// The execution handle returned by a shell executor: the live process plus
/// its memoized foreground result projection.
#[async_trait]
pub trait ShellExecution: ShellProcess {
    /// Resolve when the process closes. This fails only for infrastructure
    /// failures, never for a nonzero exit, timeout kill, or abort kill.
    async fn result(&self) -> anyhow::Result<ShellRunResult>;
}

/// Cordis service key under which every shell executor registers.
///
/// This is the string passed to the TypeScript `Service` base constructor;
/// keeping it explicit lets the Rust composition layer enforce the same
/// one-shell-service-per-context rule without depending on a concrete plugin.
pub const SHELL_SERVICE_KEY: &str = "shell";

/// Service contract corresponding to the abstract TypeScript `ShellExecutor`.
///
/// `sandbox_mode` has the same base default as the TypeScript getter: `None`
/// means the executor does not sandbox commands. Implementations override it
/// when they apply a default mode.
#[async_trait]
pub trait ShellExecutor: Send + Sync {
    fn sandbox_mode(&self) -> Option<SandboxMode> {
        None
    }

    /// Apply implementation-owned defaults and caps to a request before execution.
    fn resolve(&self, request: ShellExecRequest) -> anyhow::Result<ShellExecSpec>;

    /// Prepare and spawn the command under its resolved deadline. Expiry during
    /// preparation yields an already-settled timed-out handle with no output;
    /// preparation failure or caller cancellation before publication errors.
    async fn execute(&self, spec: ShellExecSpec) -> anyhow::Result<Arc<dyn ShellExecution>>;
}

/// Overlay trusted managed environment entries after ordinary entries.
///
/// This is the string-keyed form of the seam rule that `dshEnv` merges after
/// `env`: a caller ordinary entry can never displace a managed fact. Windows
/// environment keys are case-insensitive, so equivalent ordinary keys are
/// removed there before insertion.
pub fn overlay_dsh_environment(
    environment: &mut BTreeMap<String, String>,
    managed: &DshEnvironment,
) {
    for (key, value) in managed {
        #[cfg(windows)]
        environment.retain(|candidate, _| !candidate.eq_ignore_ascii_case(key.as_str()));
        environment.insert(key.as_str().to_owned(), value.clone());
    }
}

/// Merge ordinary environment entries followed by trusted managed entries.
pub fn merge_shell_environment(
    ordinary: Option<&BTreeMap<String, String>>,
    managed: Option<&DshEnvironment>,
) -> BTreeMap<String, String> {
    let mut merged = ordinary.cloned().unwrap_or_default();
    if let Some(managed) = managed {
        overlay_dsh_environment(&mut merged, managed);
    }
    merged
}
