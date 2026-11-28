//! Ordered effects and events for the GPUI entity and Host adapter.

use super::{
    protocol::*,
    state::{ConfirmedSpec, RegistryChoice, UpdateSource},
};

/// Correlates local work such as a read, timer, or abortable inspection. Not sent to the Host.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Ticket(pub(super) u64);

/// User gestures and notifications that need no transport payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    Ensure,
    Load,
    Refresh,
    OpenInstall,
    InstallFrom {
        spec: String,
        registry: Option<String>,
        confirmed: ConfirmedSpec,
    },
    CloseInstall,
    EditInstall(String),
    RunInstall,
    ToggleRegistry,
    ChooseRegistry(RegistryChoice),
    ChangeRegistry,
    UseGithubMirror,
    ApproveBuildsAndRetry,
    CancelInstall,
    ReconcileInstall,
    ToggleInstallDetails,
    EnableInstalled,
    ClearHighlight,
    SetEnabled {
        package: String,
        enabled: bool,
    },
    UpdateCatalog(String),
    Uninstall(String),
    Confirm,
    CancelConfirm,
    SetRowEnabled {
        entry: EntryId,
        enabled: bool,
    },
    DismissNotice,
    CheckVersions(String),
    EnsureVersions(String),
    OpenUpdate {
        package: String,
        version: String,
    },
    OpenGitUpdate {
        package: String,
        version: String,
        spec: String,
    },
    RunUpdate,
    CloseUpdate,
    ToggleUpdateOutput,
    Dispose,
}

/// Host replies and notifications, plus the caller-owned refresh timer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    Inventory(Ticket, Answer<bool>),
    Packages(Ticket, Answer<(Vec<Bundle<BundleRow>>, Vec<PluginEntry>)>),
    RefreshTimer(Ticket),
    Registries(Ticket, Answer<Registries>),
    Fastest(Ticket, Answer<Registry>),
    Inspected(Ticket, Answer<Inspection>),
    Installed(RequestId, Answer<ChangeResult>),
    Reconciled(RequestId, Answer<Option<ChangeResult>>),
    Cancelled(RequestId, Ticket, Answer<Cancellation>),
    Progress(InstallProgress),
    Log(LogChunk),
    Changed(Ticket, Answer<ChangeResult>),
    Versions(Ticket, Answer<VersionList>),
    UpdateProgress(RequestId, UpdateStep),
    Updated(RequestId, Answer<UpdateResult>),
}

/// Commands consumed by the Host adapter; lost replies are returned as transport errors.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    ReadInventory(Ticket),
    /// Read listBundles and listPlugins concurrently; return both in one reply.
    ReadPackages(Ticket),
    WaitRefresh {
        ticket: Ticket,
        delay_ms: u64,
    },
    ReadRegistries(Ticket),
    ProbeFastest(Ticket),
    Inspect {
        ticket: Ticket,
        spec: String,
        registry: Registry,
    },
    AbortInspect(Ticket),
    Install {
        request: RequestId,
        spec: String,
        enabled: bool,
        registry: Registry,
        save_exact: Option<bool>,
        approved_builds: Option<Vec<String>>,
    },
    WaitForInstall(RequestId),
    CancelInstall(RequestId, Ticket),
    SetEnabled {
        ticket: Ticket,
        package: String,
        enabled: bool,
    },
    SetRowEnabled {
        ticket: Ticket,
        entry: EntryId,
        enabled: bool,
    },
    Remove {
        ticket: Ticket,
        package: String,
    },
    ListVersions {
        ticket: Ticket,
        package: String,
    },
    Update {
        request: RequestId,
        package: String,
        version: String,
        source: UpdateSource,
    },
    RememberRegistry(RegistryChoice),
    Analytics(Analytics),
    /// Invalidate the sibling bundle detail controller on a Host change.
    InvalidateDetails,
    DisposeDetails,
}

/// Local structured analytics; only the sanitized spec enters these events.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Analytics {
    AddClick,
    InstallClick {
        input: String,
    },
    InstallResult {
        input: String,
        success: bool,
        duration_ms: u64,
        error_reason: Option<String>,
        package: Option<String>,
    },
    ConfirmUninstall {
        package: String,
    },
    Toggle {
        name: String,
        row: bool,
        enabled: bool,
        builtin: bool,
    },
}
