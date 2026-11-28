//! JSON-safe public plugin management records shared with clients.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub type PluginEntryId = String;
pub type PluginInstallRequestId = String;
pub type PluginOperationId = String;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReadOnlyReason {
    ManagementRequired,
    Unaddressable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncompatiblePlugin {
    pub name: String,
    pub version: String,
    pub runtime_version: String,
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManagementError {
    pub code: ManagementErrorCode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub incompatible: Option<Vec<IncompatiblePlugin>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RestartReason {
    NoHmr,
    PackageMoved,
    HostModule,
    UnmanagedPlugin,
    ModuleComparison,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInfo {
    pub entry_id: PluginEntryId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub patch_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only_reason: Option<ReadOnlyReason>,
    #[serde(flatten)]
    pub inventory: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BundleRowInfo {
    pub row_id: String,
    pub module_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meta: Option<Value>,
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
    pub meta: Option<Value>,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BundleUpdateKind {
    Registry,
    Git,
}

/// `None` means the registry pnpm's own configuration names.
pub type RegistryValue = Option<String>;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PackageUnmet {
    UnexpectedPackage,
    NotBundle,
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExpectedPackage {
    pub name: String,
    pub version: String,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InstallSpecKind {
    Registry,
    Path,
    Git,
    Tarball,
}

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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistryAttempt {
    pub registry: RegistryValue,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<RegistryAttemptProblem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RegistryAttemptProblem {
    NotFound,
    Network,
    Unknown,
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VersionListProblem {
    NotUpdatable,
    NotFound,
    Network,
    Unknown,
}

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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginInstallProgress {
    pub request_id: PluginInstallRequestId,
    pub phase: PluginInstallPhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<PluginInstallAttempt>,
}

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<Option<i32>>,
}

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
pub enum BundleDetailOrigin {
    Locale,
    Readme,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginChangeReason {
    Plugin,
    Bundle,
    Install,
    Remove,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PluginOperationPhase {
    Started,
    Unknown,
    Settled,
}
