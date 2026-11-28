//! JSON-safe public plugin management records shared with clients.
//!
//! These types intentionally preserve the TypeScript wire field names and
//! optional/null distinction. `RegistryValue` is `None` for the registry
//! pnpm's own configuration names; an optional registry argument is therefore
//! `Option<RegistryValue>`.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub type PluginEntryId = String;
pub type PluginInstallRequestId = String;
pub type PluginOperationId = String;

/// Reasons a profile control cannot modify its target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReadOnlyReason {
    ManagementRequired,
    Unaddressable,
}

/// A package whose declared DSH requirements reject the running DSH version.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncompatiblePlugin {
    pub name: String,
    pub version: String,
    pub runtime_version: String,
    /// Only the requirements the running version does not satisfy.
    pub requirements: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ManagementErrorCode {
    ManagementRequired,
    Unaddressable,
    UnknownPlugin,
    InvalidSpec,
    AlreadyInstalled,
    AmbiguousInstall,
    NotBundle,
    NotRemovable,
    StopProfile,
    BundleInUse,
    StaleApproval,
    IncompatibleVersion,
    UnsupportedPlatform,
    UnexpectedPackage,
    OperationError,
}

/// Localizable management failure and optional external diagnostic.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagementError {
    pub code: ManagementErrorCode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incompatible: Option<Vec<IncompatiblePlugin>>,
}

impl ManagementError {
    pub fn new(code: ManagementErrorCode) -> Self {
        Self {
            code,
            diagnostic: None,
            incompatible: None,
        }
    }

    pub fn operation(error: impl std::fmt::Display) -> Self {
        Self {
            code: ManagementErrorCode::OperationError,
            diagnostic: Some(error.to_string()),
            incompatible: None,
        }
    }
}

/// Why a change waits for the next start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RestartReason {
    NoHmr,
    PackageMoved,
    HostModule,
    UnmanagedPlugin,
    ModuleComparison,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginFiberPhase {
    Pending,
    Loading,
    Active,
    Failed,
    Unloading,
}

/// Localized package metadata is owned by dsh-package-manifest; the manager
/// passes its JSON representation through unchanged.
pub type PluginLocalizedMeta = Value;

/// One running-profile entry and its persistent control availability.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInfo {
    pub entry_id: PluginEntryId,
    pub module_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<PluginLocalizedMeta>,
    pub enabled: bool,
    /// `None` is the wire's explicit null phase.
    pub fiber_phase: Option<PluginFiberPhase>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only_reason: Option<ReadOnlyReason>,
}

/// One row a bundle's patch declares, with its live entry while present.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BundleRowInfo {
    pub row_id: String,
    pub module_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<PluginLocalizedMeta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_id: Option<PluginEntryId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BundleAvailability {
    Installation,
    Profile,
    Missing,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallTarget {
    pub spec: String,
    pub version: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BundleUpdateKind {
    Registry,
    Git,
}

/// One shipped, profile-installed, or discoverable on-demand bundle.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BundleInfo {
    pub name: String,
    pub official: bool,
    pub availability: BundleAvailability,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_target: Option<InstallTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<PluginLocalizedMeta>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listed_by_default: Option<bool>,
    pub enabled: bool,
    pub installed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    pub optional: bool,
    pub removable: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<BundleUpdateKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only_reason: Option<ReadOnlyReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ManagementError>,
    pub rows: Vec<BundleRowInfo>,
    pub overrides: Vec<String>,
}

/// A registry to install from: an http(s) URL, or null for pnpm's own configuration.
pub type RegistryValue = Option<String>;

/// The registries the manager asks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginRegistries {
    pub registry: RegistryValue,
    pub fallback_registries: Vec<String>,
    /// The URL pnpm's own configuration names in the profile; null when unreadable.
    pub resolved: Option<String>,
}

/// How a package operation failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PluginInstallFailureKind {
    PnpmMissing,
    Timeout,
    NotFound,
    NoMatchingVersion,
    Network,
    DiskFull,
    Permission,
    BuildBlocked,
    Integrity,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PackageUnmet {
    UnexpectedPackage,
    NotBundle,
}

/// Package operation completion, including a retrieval path for unabridged diagnostics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PackageResult {
    pub exit_code: i32,
    pub output: String,
    pub truncated: bool,
    pub log_path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<PluginInstallFailureKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timed_out: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incompatible: Option<Vec<IncompatiblePlugin>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unmet: Option<PackageUnmet>,
}

impl PackageResult {
    pub fn new(exit_code: i32, output: String, truncated: bool, log_path: String) -> Self {
        Self {
            exit_code,
            output,
            truncated,
            log_path,
            kind: None,
            timed_out: None,
            incompatible: None,
            unmet: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChangeApplication {
    Applied,
    RestartRequired,
    Overridden,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChangeStage {
    Install,
    Enable,
    Remove,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FailureLocation {
    Registry,
    SpecHost,
}

/// Persisted change and independently observed application outcome.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeResult {
    pub changed: bool,
    pub application: ChangeApplication,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart_reason: Option<RestartReason>,
    pub stage: ChangeStage,
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ManagementError>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warnings: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_result: Option<PackageResult>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bundle: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_builds: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_builds: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registries: Option<Vec<RegistryValue>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_at: Option<FailureLocation>,
}

impl ChangeResult {
    pub fn initial(stage: ChangeStage, target: impl Into<String>, hmr: bool) -> Self {
        Self {
            changed: false,
            application: if hmr {
                ChangeApplication::Applied
            } else {
                ChangeApplication::RestartRequired
            },
            restart_reason: (!hmr).then_some(RestartReason::NoHmr),
            stage,
            target: target.into(),
            enabled: None,
            error: None,
            warnings: None,
            package_result: None,
            bundle: None,
            version: None,
            pending_builds: None,
            approved_builds: None,
            registries: None,
            failed_at: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExpectedPackage {
    pub name: String,
    pub version: String,
}

/// Bundle installation defaults to activation; callers that offer cancellation supply their id.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallBundleOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub save_exact: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<PluginInstallRequestId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approved_builds: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry: Option<RegistryValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<ExpectedPackage>,
}

/// Where an inspection asks.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InspectOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry: Option<RegistryValue>,
}

/// The form one install spec takes, in pnpm's vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InstallSpecKind {
    Registry,
    Path,
    Git,
    Tarball,
}

/// Why a spec was refused before anything installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PluginInspectProblem {
    InvalidSpec,
    AlreadyInstalled,
    NotFound,
    NotAPackage,
    NotABundle,
    Network,
    Unknown,
}

/// What a spec names, read before installing it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum PluginSpecInspection {
    Accepted {
        kind: InstallSpecKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        version: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        description: Option<String>,
        bundle: Option<bool>,
        registry: RegistryValue,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        host: Option<String>,
    },
    Refused {
        problem: PluginInspectProblem,
        reason: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        registries: Option<Vec<RegistryValue>>,
    },
}

impl PluginSpecInspection {
    pub fn refused(problem: PluginInspectProblem, reason: impl Into<String>) -> Self {
        Self::Refused {
            problem,
            reason: reason.into(),
            registries: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RegistryAttemptProblem {
    NotFound,
    Network,
    Unknown,
}

/// One registry a lookup asked, in order; the answering registry carries no problem.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistryAttempt {
    pub registry: RegistryValue,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<RegistryAttemptProblem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

/// One published version newer than the installed one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginVersion {
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<String>,
    pub tags: Vec<String>,
    pub prerelease: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deprecated: Option<String>,
    pub bundle: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incompatible: Option<IncompatiblePlugin>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VersionListProblem {
    NotUpdatable,
    NotFound,
    Network,
    Unknown,
}

/// The versions a registry offers for an installed registry package.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum PluginVersionList {
    Listed {
        installed: String,
        registry: RegistryValue,
        attempts: Vec<RegistryAttempt>,
        versions: Vec<PluginVersion>,
        omitted: usize,
    },
    Refused {
        problem: VersionListProblem,
        reason: String,
        attempts: Vec<RegistryAttempt>,
    },
}

/// Where a version listing asks.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListVersionsOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry: Option<RegistryValue>,
}

/// Where an update asks for its target, and the request id its progress names.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateBundleOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub registry: Option<RegistryValue>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<PluginInstallRequestId>,
}

/// The step of an update its Host progress names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginUpdateStep {
    Checking,
    Removing,
    Installing,
    Restoring,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginUpdateProgress {
    pub request_id: PluginInstallRequestId,
    pub step: PluginUpdateStep,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginUpdateResultStep {
    Check,
    Remove,
    Install,
}

/// How an update ended.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginUpdateResult {
    pub from: String,
    pub to: String,
    pub step: PluginUpdateResultStep,
    pub result: ChangeResult,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restore: Option<Box<ChangeResult>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginInstallPhase {
    Installing,
    Cancelling,
    Applying,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInstallAttempt {
    pub registry: RegistryValue,
    pub index: usize,
    pub total: usize,
}

/// The Host phase of one installation, before its install call settles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInstallProgress {
    pub request_id: PluginInstallRequestId,
    pub phase: PluginInstallPhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<PluginInstallAttempt>,
}

/// Cancellation is confirmed only after process exit and file restoration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
pub enum PluginInstallCancellation {
    Cancelled,
    TooLate,
    NotRunning,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InstallLogStream {
    Stdout,
    Stderr,
}

/// One chunk of an installation run's output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInstallLogChunk {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<PluginInstallRequestId>,
    pub job_id: String,
    pub argv: Vec<String>,
    pub cwd: String,
    pub stream: InstallLogStream,
    pub text: String,
    /// Outer `None` omits the field; inner `None` serializes an explicit null.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<Option<i32>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BundleDetailOrigin {
    Locale,
    Readme,
}

/// A bundle's long description, or `none` when neither source exists.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum BundleDetail {
    Found {
        origin: BundleDetailOrigin,
        path: String,
        markdown: String,
    },
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginChangeReason {
    Plugin,
    Bundle,
    Install,
    Remove,
}

/// What changed in the profile, for consumers that show it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginChange {
    pub reason: PluginChangeReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginOperationPhase {
    Started,
    Settled,
    Unknown,
}

/// Management facts for diagnostic consumers. Optional settled fields remain
/// absent for `started` and `unknown` phases.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginOperation {
    pub id: PluginOperationId,
    pub time: String,
    pub reason: PluginChangeReason,
    /// Null is serialized explicitly, matching unrecognized or private targets.
    pub target: Option<String>,
    pub stage: ChangeStage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    pub phase: PluginOperationPhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub application: Option<ChangeApplication>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<ManagementErrorCode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart_reason: Option<RestartReason>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn wire_names_and_nulls_match_typescript() {
        let error = ManagementError::new(ManagementErrorCode::InvalidSpec);
        assert_eq!(
            serde_json::to_value(&error).unwrap(),
            json!({"code":"invalid-spec"})
        );
        let chunk = PluginInstallLogChunk {
            request_id: None,
            job_id: "job".into(),
            argv: vec!["pnpm".into()],
            cwd: "/p".into(),
            stream: InstallLogStream::Stderr,
            text: "x".into(),
            exit_code: Some(None),
        };
        assert_eq!(
            serde_json::to_value(&chunk).unwrap()["exitCode"],
            Value::Null
        );
        let cancellation = PluginInstallCancellation::TooLate;
        assert_eq!(
            serde_json::to_value(cancellation).unwrap(),
            json!({"status":"too-late"})
        );
    }
}
