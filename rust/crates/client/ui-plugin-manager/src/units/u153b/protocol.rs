//! Local typed payloads at the plugin-manager Host boundary.

use std::collections::BTreeMap;

/// The caller's id is carried unchanged in install, cancellation, recovery and update events.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RequestId(pub String);

/// A Loader entry id, distinct from a patch row id.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EntryId(pub String);

/// Omitted URL means pnpm's own configuration, not an omitted options field.
pub type Registry = Option<String>;

/// A transport refusal; unlike a ChangeResult failure it says nothing about commits on the Host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransportError {
    pub code: String,
    pub message: String,
}

pub type Answer<T> = Result<T, TransportError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorCode {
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

impl ErrorCode {
    /// Stable Host discriminator, also used for analytics reason codes.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ManagementRequired => "management-required",
            Self::Unaddressable => "unaddressable",
            Self::UnknownPlugin => "unknown-plugin",
            Self::InvalidSpec => "invalid-spec",
            Self::AlreadyInstalled => "already-installed",
            Self::AmbiguousInstall => "ambiguous-install",
            Self::NotBundle => "not-bundle",
            Self::NotRemovable => "not-removable",
            Self::StopProfile => "stop-profile",
            Self::BundleInUse => "bundle-in-use",
            Self::StaleApproval => "stale-approval",
            Self::IncompatibleVersion => "incompatible-version",
            Self::UnsupportedPlatform => "unsupported-platform",
            Self::UnexpectedPackage => "unexpected-package",
            Self::OperationError => "operation-error",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IncompatiblePlugin {
    pub name: String,
    pub version: String,
    pub runtime_version: String,
    /// Preserve the Host's object entry order for the prose diagnostic.
    pub requirements: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagementError {
    pub code: ErrorCode,
    pub diagnostic: Option<String>,
    pub incompatible: Vec<IncompatiblePlugin>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadOnlyReason {
    ManagementRequired,
    Unaddressable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartReason {
    NoHmr,
    PackageMoved,
    HostModule,
    UnmanagedPlugin,
    ModuleComparison,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FiberPhase {
    Pending,
    Disabled,
    Loading,
    Unloading,
    Active,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability {
    Installation,
    Profile,
    Missing,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateKind {
    Registry,
    Git,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocalizedText {
    Literal(String),
    Translations {
        english: String,
        values: BTreeMap<String, String>,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Metadata {
    pub title: Option<LocalizedText>,
    pub description: Option<LocalizedText>,
    pub icon: Option<String>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallTarget {
    pub spec: String,
    pub version: String,
}

/// Bundle fields common to the Host declaration and the joined view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bundle<R> {
    pub name: String,
    pub official: bool,
    pub availability: Availability,
    pub install_target: Option<InstallTarget>,
    pub version: Option<String>,
    pub description: Option<String>,
    pub meta: Option<Metadata>,
    pub installed: bool,
    pub listed_by_default: Option<bool>,
    pub source: Option<String>,
    pub optional: bool,
    pub removable: bool,
    pub update: Option<UpdateKind>,
    pub enabled: bool,
    pub read_only_reason: Option<ReadOnlyReason>,
    pub error: Option<ManagementError>,
    pub rows: Vec<R>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BundleRow {
    pub entry_id: Option<EntryId>,
    pub row_id: String,
    pub module_name: String,
    pub meta: Option<Metadata>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginEntry {
    pub entry_id: EntryId,
    pub enabled: bool,
    pub phase: Option<FiberPhase>,
    pub diagnostic: Option<String>,
    pub read_only_reason: Option<ReadOnlyReason>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Registries {
    pub registry: Registry,
    pub fallback_registries: Vec<String>,
    pub resolved: Registry,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureKind {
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailureSite {
    Registry,
    SpecHost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Application {
    Applied,
    Failed,
    Cancelled,
    RestartRequired,
    Overridden,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Install,
    Enable,
    Remove,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageResult {
    pub exit_code: i32,
    pub output: String,
    pub truncated: bool,
    pub log_path: String,
    pub kind: Option<FailureKind>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeResult {
    pub application: Application,
    pub restart_reason: Option<RestartReason>,
    pub stage: Stage,
    pub enabled: Option<bool>,
    pub error: Option<ManagementError>,
    pub package_result: Option<PackageResult>,
    pub bundle: Option<String>,
    pub version: Option<String>,
    pub pending_builds: Vec<String>,
    pub approved_builds: Vec<String>,
    pub registries: Option<Vec<Registry>>,
    pub failed_at: Option<FailureSite>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpecKind {
    Registry,
    Path,
    Git,
    Tarball,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AcceptedSpec {
    pub kind: SpecKind,
    pub name: Option<String>,
    pub version: Option<String>,
    pub description: Option<String>,
    pub bundle: Option<bool>,
    pub registry: Registry,
    pub host: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputError {
    /// Host inspection discriminator, or client-only `shipped`.
    pub problem: String,
    pub reason: String,
    pub registries: Option<Vec<Registry>>,
}

pub type Inspection = Result<AcceptedSpec, InputError>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegistryAttempt {
    pub registry: Registry,
    pub problem: Option<String>,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginVersion {
    pub version: String,
    pub published_at: Option<String>,
    pub tags: Vec<String>,
    pub prerelease: bool,
    pub deprecated: Option<String>,
    pub bundle: bool,
    pub incompatible: Option<IncompatiblePlugin>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VersionList {
    Listed {
        installed: String,
        registry: Registry,
        attempts: Vec<RegistryAttempt>,
        versions: Vec<PluginVersion>,
        omitted: usize,
    },
    Refused {
        problem: String,
        reason: String,
        attempts: Vec<RegistryAttempt>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateStep {
    Checking,
    Removing,
    Installing,
    Restoring,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateResultStep {
    Check,
    Remove,
    Install,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateResult {
    pub from: String,
    pub to: String,
    pub step: UpdateResultStep,
    pub result: ChangeResult,
    pub restore: Option<ChangeResult>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgressPhase {
    Installing,
    Cancelling,
    Applying,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallProgress {
    pub request_id: RequestId,
    pub phase: ProgressPhase,
    pub attempt: Option<InstallAttempt>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallAttempt {
    pub registry: Registry,
    pub index: usize,
    pub total: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cancellation {
    Cancelled,
    TooLate,
    NotRunning,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LogChunk {
    pub request_id: Option<RequestId>,
    pub job_id: String,
    pub argv: Vec<String>,
    pub cwd: String,
    pub text: String,
    /// Outer absence means running; inner absence means exited without a code.
    pub exit_code: Option<Option<i32>>,
}
