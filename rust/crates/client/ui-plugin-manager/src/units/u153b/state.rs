//! Snapshot and derived display state of the Plugins page.

use super::{presentation::short_name, protocol::*};
use std::{cmp::Ordering, collections::BTreeMap};

/// One patch row joined to its live Loader entry, if one exists.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageRow {
    pub declared: BundleRow,
    pub enabled: bool,
    pub phase: Option<FiberPhase>,
    pub diagnostic: Option<String>,
    pub read_only_reason: Option<ReadOnlyReason>,
}

pub type PackageView = Bundle<PackageRow>;

/// Maintain patch declaration order and use the first matching live entry.
pub fn package_view(bundle: Bundle<BundleRow>, plugins: &[PluginEntry]) -> PackageView {
    let Bundle {
        name,
        official,
        availability,
        install_target,
        version,
        description,
        meta,
        installed,
        listed_by_default,
        source,
        optional,
        removable,
        update,
        enabled,
        read_only_reason,
        error,
        rows,
    } = bundle;
    let rows = rows
        .into_iter()
        .map(|declared| {
            let live = declared
                .entry_id
                .as_ref()
                .and_then(|id| plugins.iter().find(|entry| &entry.entry_id == id));
            PackageRow {
                declared,
                enabled: live.is_some_and(|entry| entry.enabled),
                phase: live.and_then(|entry| entry.phase),
                diagnostic: live.and_then(|entry| entry.diagnostic.clone()),
                read_only_reason: live.and_then(|entry| entry.read_only_reason),
            }
        })
        .collect();
    Bundle {
        name,
        official,
        availability,
        install_target,
        version,
        description,
        meta,
        installed,
        listed_by_default,
        source,
        optional,
        removable,
        update,
        enabled,
        read_only_reason,
        error,
        rows,
    }
}

/// Sort by the human-facing short name with the application's default locale collation.
pub fn sort_packages(packages: &mut [PackageView], compare: impl Fn(&str, &str) -> Ordering) {
    packages.sort_by(|a, b| compare(short_name(&a.name), short_name(&b.name)));
}

/// The row's busy key is separate from its bundle's package name.
pub fn row_key(entry_id: &EntryId) -> String {
    format!("row:{}", entry_id.0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailedAction {
    Enable,
    Disable,
    Uninstall,
    RowEnable,
    RowDisable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackgroundOutcome {
    Done,
    Failed,
    Unconfirmed,
    Applying,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoticeKind {
    Restart {
        package: String,
        reason: Option<RestartReason>,
    },
    Overridden {
        package: String,
    },
    Cancelled,
    RefreshFailed,
    Install(BackgroundOutcome),
    Failed {
        action: FailedAction,
        package: String,
        reason: String,
        code: Option<ErrorCode>,
        incompatible: Vec<IncompatiblePlugin>,
    },
}

/// Sequence distinguishes identical consecutive outcomes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub kind: NoticeKind,
    pub seq: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegistryChoice {
    Offered(Registry),
    Custom(String),
}

impl Default for RegistryChoice {
    fn default() -> Self {
        Self::Offered(None)
    }
}

impl RegistryChoice {
    /// Convert to the explicit registry option; trim a typed address only on submission.
    pub fn selected(&self) -> Registry {
        match self {
            Self::Offered(registry) => registry.clone(),
            Self::Custom(url) => Some(super::presentation::js_trim(url).to_owned()),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum InstallPhase {
    #[default]
    Idle,
    Checking,
    Starting,
    Running,
    Cancelling,
    Applying,
    Unconfirmed,
    Unknown,
    Done,
    Failed,
}

impl InstallPhase {
    /// A Host result or a check for an active request is outstanding.
    pub fn pending(self) -> bool {
        matches!(
            self,
            Self::Starting | Self::Running | Self::Cancelling | Self::Applying | Self::Unconfirmed
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallSubject {
    pub spec: String,
    pub accepted: AcceptedSpec,
    pub bundled: bool,
    pub selection: Option<bool>,
    pub save_exact: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallRun {
    pub job_id: String,
    pub command: String,
    pub cwd: String,
    pub output: String,
    pub exit_code: Option<Option<i32>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attempts {
    pub registries: Vec<Registry>,
    pub total: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Uncertainty {
    Result,
    Cancellation,
    Acceptance,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstallFailure {
    pub reason: String,
    pub code: Option<ErrorCode>,
    pub incompatible: Vec<IncompatiblePlugin>,
    pub kind: Option<FailureKind>,
    pub stage: Option<Stage>,
    pub enabled: Option<bool>,
    pub failed_at: Option<FailureSite>,
    pub pending_builds: Vec<String>,
    pub uncertainty: Option<Uncertainty>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmedSpec {
    pub title: String,
    pub version: String,
}

/// Dialog state survives hiding while the Host owns a request.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstallState {
    pub open: bool,
    pub spec: String,
    pub mirror_recovery: bool,
    pub confirmed: Option<ConfirmedSpec>,
    pub registries: Option<Registries>,
    pub registry: RegistryChoice,
    pub registry_open: bool,
    pub registry_error: bool,
    pub attempts: Option<Attempts>,
    pub phase: InstallPhase,
    pub request_id: Option<RequestId>,
    pub input_error: Option<InputError>,
    pub subject: Option<InstallSubject>,
    pub runs: Vec<InstallRun>,
    pub details_open: bool,
    pub log_path: Option<String>,
    pub installed: Option<String>,
    pub installed_version: Option<String>,
    pub restart_required: bool,
    pub restart_reason: Option<RestartReason>,
    pub failure: Option<InstallFailure>,
    pub approved_builds: Vec<String>,
    pub enabling: bool,
}

impl InstallState {
    pub(super) fn spec_again(&self) -> Self {
        Self {
            open: self.open,
            spec: self.spec.clone(),
            registries: self.registries.clone(),
            registry: self.registry.clone(),
            subject: self
                .subject
                .clone()
                .filter(|subject| subject.selection.is_some()),
            confirmed: self.confirmed.clone(),
            mirror_recovery: self.mirror_recovery,
            ..Self::default()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VersionCheck {
    Checking,
    Done { list: VersionList, checked_at: u64 },
}

/// A version can be used only when it declares a bundle and accepts the running DSH.
pub fn installable(version: &PluginVersion) -> bool {
    version.bundle && version.incompatible.is_none()
}

/// First installable stable, non-deprecated version, keeping Host version order.
pub fn update_candidate(list: &VersionList) -> Option<&PluginVersion> {
    let VersionList::Listed { versions, .. } = list else {
        return None;
    };
    versions
        .iter()
        .find(|v| installable(v) && !v.prerelease && v.deprecated.is_none())
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateSource {
    Registry(Registry),
    Git { spec: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdatePhase {
    Confirm,
    Running(RequestId),
    Done(Answer<Box<UpdateResult>>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateState {
    pub package: String,
    pub from: String,
    pub to: String,
    pub source: UpdateSource,
    pub phase: UpdatePhase,
    pub steps: Vec<UpdateStep>,
    pub output_open: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Status {
    #[default]
    Idle,
    Loading,
    Ready,
    Error,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RefreshStatus {
    #[default]
    Idle,
    Refreshing,
    Failed,
}

/// Complete client state, independent of GPUI view lifetime.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub status: Status,
    pub refresh_status: RefreshStatus,
    pub packages: Vec<PackageView>,
    pub busy: Vec<String>,
    pub notice: Option<Notice>,
    pub install: InstallState,
    /// Package name awaiting uninstall confirmation.
    pub confirm: Option<String>,
    pub highlight: Option<String>,
    pub versions: BTreeMap<String, VersionCheck>,
    pub update: Option<UpdateState>,
}

impl Snapshot {
    /// True while a bundle operation, update dialog, or matching installation owns the bundle.
    pub fn bundle_busy(&self, name: &str) -> bool {
        self.busy.iter().any(|key| key == name)
            || self
                .update
                .as_ref()
                .is_some_and(|update| update.package == name)
            || ((self.install.phase.pending() || self.install.phase == InstallPhase::Checking)
                && self
                    .install
                    .subject
                    .as_ref()
                    .and_then(|subject| subject.accepted.name.as_deref())
                    == Some(name))
    }
}
