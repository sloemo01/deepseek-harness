//! Rust implementation of `packages/sandbox/sandbox` (unit `u110b`).
//!
//! This unit owns the same-world process-confinement vocabulary: modes,
//! per-call execution policies, writable-root derivation, runner diagnostics,
//! escalation copy/choreography, and the fail-closed provider contract. The
//! legacy migration-native [`Policy`], [`ConfinedArgv`], and synchronous
//! [`SandboxProvider`] shapes are preserved for already-implemented neighboring
//! units; the exact TypeScript-shaped wire/data contract is represented by
//! [`SandboxExecutionPolicy`], [`SandboxPolicy`], and [`ConfinedExecution`].

mod diagnostics;
mod error;
mod escalation;
mod locales;
mod roots;

pub use diagnostics::{
    RunnerFailureMatch, classify_runner_failure, is_runner_io_spawn_failure,
    is_runner_spawn_failure, matches_signature,
};
pub use error::HarnessError;
pub use escalation::{
    AbortController, AbortReason, AbortSignal, ESCALATION_TARGETS, EscalationApproval,
    EscalationApprovalRequest, EscalationApprover, EscalationFailure, EscalationOutcome,
    EscalationRequest, SANDBOX_ESCALATION_ERROR_CODES, SandboxEscalationError,
    SandboxEscalationErrorCode, WIDER_MODES, approve_escalation, escalation_hint_marker,
    sandbox_denial_marker, sandbox_permissions_description, validate_escalation_args, wider_modes,
};
pub use locales::{
    LocalizedText, SandboxLocale, SandboxLocaleMessages, de, de_escalation, en, en_escalation, es,
    es_escalation, escalation_display_reason, fr, fr_escalation, ja, ja_escalation, pt,
    pt_escalation, ru, ru_escalation, zh, zh_escalation,
};
pub use roots::{
    SandboxInvalidRootError, canonical_path, workspace_writable_roots, writable_roots,
};

use serde::{Deserialize, Serialize};
use std::error::Error;
use std::ffi::OsString;
use std::fmt;
use std::ops::Deref;
use std::path::PathBuf;
use std::str::FromStr;

/** ECMAScript `String.prototype.trim` whitespace, including line terminators but not Unicode NEL. */
pub(crate) fn is_javascript_trim_whitespace(value: char) -> bool {
    matches!(
        value,
        '\u{0009}'
            | '\u{000a}'
            | '\u{000b}'
            | '\u{000c}'
            | '\u{000d}'
            | '\u{0020}'
            | '\u{00a0}'
            | '\u{1680}'
            | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

pub(crate) fn javascript_trim(value: &str) -> &str {
    value.trim_matches(is_javascript_trim_whitespace)
}

/**
 * Lane-local opaque SessionId mirror. TypeScript brands the `dsh-session`
 * SessionId; the shared Rust identity integration is outside this unit, so
 * this transparently serialized newtype preserves the opaque cross-boundary
 * contract without widening it to a plain string.
 */
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionId(String);

impl SessionId {
    pub fn new(value: impl Into<String>) -> Self {
        Self(value.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for SessionId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl From<String> for SessionId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<&str> for SessionId {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

/**
 * File-effect policy for confined processes. `read-only` permits only required
 * sinks such as `/dev/null`; `workspace-write` also permits the workspace,
 * explicit extra roots where supported, and backend-defined temp areas;
 * `danger-full-access` bypasses confinement.
 */
#[derive(Debug, Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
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

impl fmt::Display for SandboxMode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for SandboxMode {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "read-only" => Ok(Self::ReadOnly),
            "workspace-write" => Ok(Self::WorkspaceWrite),
            "danger-full-access" => Ok(Self::DangerFullAccess),
            _ => Err(()),
        }
    }
}

/** A confining (non-`danger-full-access`) mode — the modes a [`SandboxPolicy`] can carry. */
#[derive(Debug, Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ConfinedSandboxMode {
    ReadOnly,
    WorkspaceWrite,
}

impl ConfinedSandboxMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::WorkspaceWrite => "workspace-write",
        }
    }

    pub fn into_sandbox_mode(self) -> SandboxMode {
        match self {
            Self::ReadOnly => SandboxMode::ReadOnly,
            Self::WorkspaceWrite => SandboxMode::WorkspaceWrite,
        }
    }
}

impl fmt::Display for ConfinedSandboxMode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl FromStr for ConfinedSandboxMode {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "read-only" => Ok(Self::ReadOnly),
            "workspace-write" => Ok(Self::WorkspaceWrite),
            _ => Err(()),
        }
    }
}

impl TryFrom<SandboxMode> for ConfinedSandboxMode {
    type Error = ();

    fn try_from(value: SandboxMode) -> Result<Self, Self::Error> {
        match value {
            SandboxMode::ReadOnly => Ok(Self::ReadOnly),
            SandboxMode::WorkspaceWrite => Ok(Self::WorkspaceWrite),
            SandboxMode::DangerFullAccess => Err(()),
        }
    }
}

/**
 * The complete file-effect policy resolved for one capability call, in the
 * exact optional-field wire shape of the TypeScript seam.
 */
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxExecutionPolicy {
    /** The file-effect mode this execution runs under. */
    pub mode: SandboxMode,
    /** Absolute root directory `workspace-write` may write under. */
    pub workspace_root: String,
    /** Extra physical absolute directories `workspace-write` may also write under. */
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub additional_writable_roots: Option<Vec<String>>,
    /** Opaque identity of the calling session, absent for agentless calls. */
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<SessionId>,
}

/**
 * What one confined execution is allowed to touch — carried per call, not
 * fixed on the provider. Unlike [`SandboxExecutionPolicy`], its mode is closed
 * to the two confining modes.
 */
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SandboxPolicy {
    pub mode: ConfinedSandboxMode,
    pub workspace_root: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub additional_writable_roots: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session_id: Option<SessionId>,
}

impl SandboxPolicy {
    /** Widen the confined mode into the execution-policy vocabulary. */
    pub fn as_execution_policy(&self) -> SandboxExecutionPolicy {
        SandboxExecutionPolicy {
            mode: self.mode.into_sandbox_mode(),
            workspace_root: self.workspace_root.clone(),
            additional_writable_roots: self.additional_writable_roots.clone(),
            session_id: self.session_id.clone(),
        }
    }

    pub fn workspace_writable_roots(&self) -> Result<Vec<PathBuf>, SandboxInvalidRootError> {
        workspace_writable_roots(&self.as_execution_policy())
    }

    pub fn writable_roots(&self) -> Result<Vec<PathBuf>, SandboxInvalidRootError> {
        writable_roots(&self.as_execution_policy())
    }
}

/**
 * Legacy migration-native execution policy used by the first neighboring
 * provider units. It is intentionally retained while integration converges on
 * the exact [`SandboxExecutionPolicy`] wire shape.
 */
#[derive(Debug, Clone)]
pub struct Policy {
    pub mode: SandboxMode,
    pub workspace_root: PathBuf,
    pub additional_writable_roots: Vec<PathBuf>,
}

impl Policy {
    pub fn as_execution_policy(&self) -> SandboxExecutionPolicy {
        SandboxExecutionPolicy {
            mode: self.mode,
            workspace_root: self.workspace_root.to_string_lossy().into_owned(),
            additional_writable_roots: Some(
                self.additional_writable_roots
                    .iter()
                    .map(|root| root.to_string_lossy().into_owned())
                    .collect(),
            ),
            session_id: None,
        }
    }

    pub fn workspace_writable_roots(&self) -> Result<Vec<PathBuf>, SandboxError> {
        roots::workspace_writable_roots_from_parts(
            self.mode,
            &self.workspace_root,
            self.additional_writable_roots.iter().map(PathBuf::as_path),
        )
        .map_err(SandboxError::from)
    }

    pub fn writable_roots(&self) -> Result<Vec<PathBuf>, SandboxError> {
        let mut roots = self.workspace_writable_roots()?;
        if self.mode == SandboxMode::WorkspaceWrite {
            for extra in [PathBuf::from("/tmp"), std::env::temp_dir()] {
                push_unique(&mut roots, canonical_path(extra));
            }
        }
        Ok(roots)
    }
}

fn push_unique(roots: &mut Vec<PathBuf>, root: PathBuf) {
    if !roots.contains(&root) {
        roots.push(root);
    }
}

/**
 * Evidence that identifies a sandbox runner failing before it executes the
 * wrapped command. Consumers apply the optional exit-code gate, remove exact
 * informational lines case-insensitively, then match fatal signatures
 * case-insensitively within each remaining stderr line.
 */
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunnerFailureRule {
    /** Nonzero process exit codes on which this rule may match; omitted permits any nonzero exit. */
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allowed_exit_codes: Option<Vec<i32>>,
    /** Non-empty substrings identifying a fatal runner diagnostic on one stderr line. */
    pub fatal_signatures: Vec<String>,
    /** Benign stderr lines excluded by exact full-line equality before fatal matching. */
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub informational_lines: Option<Vec<String>>,
}

/** Enforcement completeness for this host. */
#[derive(Debug, Copy, Clone, Eq, PartialEq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SandboxEnforcement {
    Full,
    Partial,
}

/// Legacy short name retained for already-implemented migration units.
pub type Enforcement = SandboxEnforcement;

/**
 * The exact TypeScript `ConfinedArgv` result shape: wrapped argv plus the
 * backend's enforcement completeness, denial dialect, and structured
 * runner-failure evidence rules.
 */
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfinedExecution {
    pub argv: Vec<String>,
    pub enforcement: SandboxEnforcement,
    pub denial_signatures: Vec<String>,
    pub runner_failure_rules: Vec<RunnerFailureRule>,
}

/**
 * Legacy migration-native confined argv retained for existing neighboring
 * units. It predates the runner-failure-rule part of the source contract;
 * new providers should use [`ConfinedExecution`] through [`AsyncSandboxProvider`].
 */
#[derive(Debug)]
pub struct ConfinedArgv {
    pub argv: Vec<OsString>,
    pub enforcement: Enforcement,
    pub denial_signatures: &'static [&'static str],
}

/** Error code for a requested confined mode when no backend is usable. */
pub const SANDBOX_UNAVAILABLE: &str = "SANDBOX_UNAVAILABLE";

fn unavailable_message(mode: &str, detail: Option<&str>) -> String {
    let mut message = format!(
        "sandbox mode \"{mode}\" is requested but no sandbox backend is usable on this host; refusing to run the command unconfined. Install bubblewrap or run a Landlock-enforcing kernel (Linux), ensure sandbox-exec is usable (macOS), or ensure the ACL restricted-token runner can start (Windows) — otherwise switch the consumer to danger-full-access."
    );
    if let Some(detail) = detail {
        message.push_str(" Runner failure: ");
        message.push_str(detail);
    }
    message
}

/** Thrown when confinement cannot enforce the requested mode. */
#[derive(Debug)]
pub struct SandboxUnavailableError {
    inner: HarnessError,
}

impl SandboxUnavailableError {
    pub fn new(mode: ConfinedSandboxMode, detail: Option<&str>) -> Self {
        Self {
            inner: HarnessError::named(
                "SandboxUnavailableError",
                unavailable_message(mode.as_str(), detail),
                SANDBOX_UNAVAILABLE,
            ),
        }
    }

    pub fn as_harness_error(&self) -> &HarnessError {
        &self.inner
    }

    pub fn into_harness_error(self) -> HarnessError {
        self.inner
    }
}

impl Deref for SandboxUnavailableError {
    type Target = HarnessError;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl fmt::Display for SandboxUnavailableError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.inner.fmt(formatter)
    }
}

impl Error for SandboxUnavailableError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.inner.source()
    }
}

/** Every [`SandboxPreparationError`] code, in declaration order. */
pub const SANDBOX_PREPARATION_ERROR_CODES: [SandboxPreparationErrorCode; 2] = [
    SandboxPreparationErrorCode::PreparationFailed,
    SandboxPreparationErrorCode::InvalidTempRoot,
];

/** One machine-routable preparation failure class. */
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SandboxPreparationErrorCode {
    #[serde(rename = "SANDBOX_PREPARATION_FAILED")]
    PreparationFailed,
    #[serde(rename = "SANDBOX_INVALID_TEMP_ROOT")]
    InvalidTempRoot,
}

impl SandboxPreparationErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PreparationFailed => "SANDBOX_PREPARATION_FAILED",
            Self::InvalidTempRoot => "SANDBOX_INVALID_TEMP_ROOT",
        }
    }
}

impl fmt::Display for SandboxPreparationErrorCode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/**
 * Thrown when host preparation for an enforceable mode fails. The provider
 * rolls back what it prepared before throwing, and the command never runs.
 */
#[derive(Debug)]
pub struct SandboxPreparationError {
    /// The failure class consumers route on.
    pub code: SandboxPreparationErrorCode,
    inner: HarnessError,
}

impl SandboxPreparationError {
    pub fn new(message: impl Into<String>, code: SandboxPreparationErrorCode) -> Self {
        Self {
            code,
            inner: HarnessError::named("SandboxPreparationError", message, code.as_str()),
        }
    }

    /** Attach the platform failure, or an aggregate cleanup failure, as cause. */
    pub fn with_cause(mut self, cause: impl Error + Send + Sync + 'static) -> Self {
        let inner = std::mem::replace(
            &mut self.inner,
            HarnessError::named("SandboxPreparationError", "", self.code.as_str()),
        );
        self.inner = inner.with_cause(cause);
        self
    }

    pub fn as_harness_error(&self) -> &HarnessError {
        &self.inner
    }

    pub fn into_harness_error(self) -> HarnessError {
        self.inner
    }
}

impl Deref for SandboxPreparationError {
    type Target = HarnessError;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

impl fmt::Display for SandboxPreparationError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.inner.fmt(formatter)
    }
}

impl Error for SandboxPreparationError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        self.inner.source()
    }
}

/**
 * Legacy migration error union retained for existing providers. New code that
 * needs exact subclass identity should use [`SandboxUnavailableError`],
 * [`SandboxPreparationError`], or [`SandboxInvalidRootError`].
 */
#[derive(Debug)]
pub enum SandboxError {
    InvalidRoot { path: PathBuf, detail: String },
    InvalidRootError(SandboxInvalidRootError),
    Unavailable { mode: &'static str },
    UnavailableError(SandboxUnavailableError),
    Preparation(String),
    PreparationError(SandboxPreparationError),
}

impl SandboxError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidRoot { .. } | Self::InvalidRootError(_) => "SANDBOX_INVALID_ROOT",
            Self::Unavailable { .. } | Self::UnavailableError(_) => SANDBOX_UNAVAILABLE,
            Self::Preparation(_) => "SANDBOX_PREPARATION_FAILED",
            Self::PreparationError(error) => error.code.as_str(),
        }
    }
}

impl From<SandboxInvalidRootError> for SandboxError {
    fn from(error: SandboxInvalidRootError) -> Self {
        Self::InvalidRootError(error)
    }
}

impl From<SandboxUnavailableError> for SandboxError {
    fn from(error: SandboxUnavailableError) -> Self {
        Self::UnavailableError(error)
    }
}

impl From<SandboxPreparationError> for SandboxError {
    fn from(error: SandboxPreparationError) -> Self {
        Self::PreparationError(error)
    }
}

impl fmt::Display for SandboxError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRoot { path, detail } => {
                SandboxInvalidRootError::additional(path, detail).fmt(formatter)
            }
            Self::InvalidRootError(error) => error.fmt(formatter),
            Self::Unavailable { mode } => formatter.write_str(&unavailable_message(mode, None)),
            Self::UnavailableError(error) => error.fmt(formatter),
            Self::Preparation(message) => formatter.write_str(message),
            Self::PreparationError(error) => error.fmt(formatter),
        }
    }
}

impl Error for SandboxError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::InvalidRootError(error) => error.source(),
            Self::UnavailableError(error) => error.source(),
            Self::PreparationError(error) => error.source(),
            _ => None,
        }
    }
}

/**
 * Legacy synchronous confinement seam retained for already-migrated local
 * consumers. Implementations must return enforcing argv or fail closed;
 * silent unconfined passthrough is forbidden.
 */
pub trait SandboxProvider: Send + Sync {
    fn confine(&self, argv: Vec<OsString>, policy: &Policy) -> Result<ConfinedArgv, SandboxError>;
}

/**
 * Exact asynchronous confinement seam corresponding to the TypeScript
 * `SandboxProvider.confine` contract. The policy is fully specified per call;
 * cancellation while resolving policy or runner is represented by
 * [`AbortSignal`]. Implementations return the complete runner diagnostics
 * contract rather than the legacy reduced [`ConfinedArgv`] shape.
 */
#[dsh_prelude::async_trait]
pub trait AsyncSandboxProvider: Send + Sync {
    async fn confine(
        &self,
        argv: Vec<String>,
        policy: &SandboxPolicy,
        signal: Option<AbortSignal>,
    ) -> Result<ConfinedExecution, SandboxError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unavailable_error_carries_exact_identity_message_and_optional_detail() {
        let error = SandboxUnavailableError::new(ConfinedSandboxMode::WorkspaceWrite, None);
        assert_eq!(error.name, "SandboxUnavailableError");
        assert_eq!(error.code, SANDBOX_UNAVAILABLE);
        assert!(error.to_string().contains("\"workspace-write\""));
        assert!(error.to_string().contains("danger-full-access"));
        assert!(!error.to_string().contains("Runner failure"));

        let error = SandboxUnavailableError::new(
            ConfinedSandboxMode::ReadOnly,
            Some("landlock-run: landlock is not enforced by this kernel"),
        );
        assert!(
            error
                .to_string()
                .contains("Runner failure: landlock-run: landlock is not enforced by this kernel")
        );
    }

    #[test]
    fn preparation_error_carries_literal_name_closed_code_and_cause() {
        #[derive(Debug)]
        struct Platform;
        impl fmt::Display for Platform {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("SetNamedSecurityInfoW failed (Win32 5)")
            }
        }
        impl Error for Platform {}

        let error = SandboxPreparationError::new(
            "cannot grant the workspace",
            SandboxPreparationErrorCode::PreparationFailed,
        )
        .with_cause(Platform);
        assert_eq!(error.name, "SandboxPreparationError");
        assert_eq!(error.code, SandboxPreparationErrorCode::PreparationFailed);
        assert_eq!(
            error.source().map(ToString::to_string).as_deref(),
            Some("SetNamedSecurityInfoW failed (Win32 5)")
        );
        assert_eq!(
            SANDBOX_PREPARATION_ERROR_CODES.map(|code| code.as_str()),
            ["SANDBOX_PREPARATION_FAILED", "SANDBOX_INVALID_TEMP_ROOT"]
        );
    }

    #[test]
    fn legacy_policy_matches_shared_writable_root_derivation() {
        let cwd = std::env::current_dir().unwrap().canonicalize().unwrap();
        let mut policy = Policy {
            mode: SandboxMode::ReadOnly,
            workspace_root: cwd.clone(),
            additional_writable_roots: vec![cwd.clone()],
        };
        assert!(policy.writable_roots().unwrap().is_empty());
        policy.mode = SandboxMode::WorkspaceWrite;
        assert_eq!(policy.workspace_writable_roots().unwrap(), [cwd]);
        policy.mode = SandboxMode::DangerFullAccess;
        assert!(policy.writable_roots().unwrap().is_empty());
    }

    #[test]
    fn exact_policy_serde_uses_camel_case_and_omits_absent_optional_fields() {
        let policy = SandboxPolicy {
            mode: ConfinedSandboxMode::WorkspaceWrite,
            workspace_root: "/workspace".into(),
            additional_writable_roots: None,
            session_id: None,
        };
        let value = dsh_prelude::serde_json::to_value(&policy).unwrap();
        assert_eq!(value["mode"], "workspace-write");
        assert_eq!(value["workspaceRoot"], "/workspace");
        assert!(value.get("additionalWritableRoots").is_none());
        assert!(value.get("sessionId").is_none());
    }

    #[test]
    fn confined_execution_serializes_complete_runner_diagnostics_contract() {
        let execution = ConfinedExecution {
            argv: vec!["runner".into(), "--".into(), "command".into()],
            enforcement: SandboxEnforcement::Partial,
            denial_signatures: vec!["permission denied".into()],
            runner_failure_rules: vec![RunnerFailureRule {
                allowed_exit_codes: Some(vec![125]),
                fatal_signatures: vec!["runner failed".into()],
                informational_lines: Some(vec!["runner notice".into()]),
            }],
        };
        let value = dsh_prelude::serde_json::to_value(&execution).unwrap();
        assert_eq!(value["enforcement"], "partial");
        assert_eq!(
            value["denialSignatures"],
            dsh_prelude::serde_json::json!(["permission denied"])
        );
        assert_eq!(
            value["runnerFailureRules"][0]["allowedExitCodes"],
            dsh_prelude::serde_json::json!([125])
        );
        assert_eq!(
            value["runnerFailureRules"][0]["fatalSignatures"],
            dsh_prelude::serde_json::json!(["runner failed"])
        );
        assert_eq!(
            value["runnerFailureRules"][0]["informationalLines"],
            dsh_prelude::serde_json::json!(["runner notice"])
        );
    }

    #[test]
    fn confined_policy_rejects_full_access_and_session_id_is_transparent_on_wire() {
        assert!(
            dsh_prelude::serde_json::from_str::<ConfinedSandboxMode>("\"danger-full-access\"")
                .is_err()
        );
        let policy = SandboxPolicy {
            mode: ConfinedSandboxMode::ReadOnly,
            workspace_root: "/workspace".into(),
            additional_writable_roots: Some(Vec::new()),
            session_id: Some(SessionId::new("session-1")),
        };
        let value = dsh_prelude::serde_json::to_value(&policy).unwrap();
        assert_eq!(value["sessionId"], "session-1");
        assert_eq!(
            value["additionalWritableRoots"],
            dsh_prelude::serde_json::json!([])
        );
    }
}
