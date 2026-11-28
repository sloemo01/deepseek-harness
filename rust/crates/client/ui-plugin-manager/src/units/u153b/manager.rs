//! Registration-owned controller for the native Plugins page.

use super::{
    effects::*,
    install::{Inspect, InstallRequest, RegistryRead},
    protocol::*,
    state::*,
};
use std::{
    cmp::Ordering,
    collections::{HashMap, VecDeque},
};

/// Persistent preference for the last explicitly used install registry.
pub const REGISTRY_MEMORY_KEY: &str = "dsh.plugin-manager.install-registry";
const REFRESH_MIN_MS: u64 = 400;

type Compare = dyn Fn(&str, &str) -> Ordering;

#[derive(Default)]
struct Reads {
    active: Option<(Ticket, ReadPhase)>,
    rerun: bool,
    has_cache: bool,
    update_versions: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ReadPhase {
    Inventory,
    Packages,
}

struct Refresh {
    started: u64,
    phase: RefreshPhase,
}

enum RefreshPhase {
    Inventory,
    Versions(VecDeque<String>, Option<Ticket>),
    Timer(Ticket),
}

enum Change {
    Toggle {
        package: String,
        enabled: bool,
    },
    Row {
        entry: EntryId,
        enabled: bool,
    },
    Remove(String),
    Catalog {
        package: String,
        target: InstallTarget,
        enabled: bool,
    },
    EnableInstalled(String),
}

/// A synchronous event reducer. The UI owns this instance, publishes its snapshot and
/// runs the returned effects; no async task holds a mutable borrow across a Host call.
pub struct Manager {
    pub(super) state: Snapshot,
    pub(super) effects: Vec<Effect>,
    next_ticket: u64,
    pub(super) new_request_id: Box<dyn FnMut() -> RequestId>,
    compare: Box<Compare>,
    disposed: bool,
    reads: Reads,
    refresh: Option<Refresh>,
    changes: HashMap<Ticket, Change>,
    versions: HashMap<Ticket, String>,
    notice_seq: u64,
    pub(super) registry_memory: Option<RegistryChoice>,
    pub(super) registry_read: Option<RegistryRead>,
    pub(super) inspect: Option<Inspect>,
    pub(super) request: Option<InstallRequest>,
    pub(super) transient_registry: bool,
    pub(super) analytics_enabled: bool,
    pub(super) analytics_attempt: Option<(String, u64)>,
}

impl Manager {
    /// Seed the restored registry choice. The shell supplies UUIDs and the platform-default
    /// locale collation used by the old page's string localeCompare.
    pub fn new(
        registry_memory: Option<RegistryChoice>,
        new_request_id: impl FnMut() -> RequestId + 'static,
        compare: impl Fn(&str, &str) -> Ordering + 'static,
    ) -> Self {
        Self {
            state: Snapshot::default(),
            effects: Vec::new(),
            next_ticket: 0,
            new_request_id: Box::new(new_request_id),
            compare: Box::new(compare),
            disposed: false,
            reads: Reads::default(),
            refresh: None,
            changes: HashMap::new(),
            versions: HashMap::new(),
            notice_seq: 0,
            registry_memory,
            registry_read: None,
            inspect: None,
            request: None,
            transient_registry: false,
            analytics_enabled: false,
            analytics_attempt: None,
        }
    }

    /// The controls read this after each user action or Host event.
    pub fn snapshot(&self) -> &Snapshot {
        &self.state
    }

    /// Whether this bundle or one of its rows is currently changing.
    pub fn observe_changes(&self, name: &str) -> bool {
        self.state.bundle_busy(name)
            || self
                .state
                .packages
                .iter()
                .find(|p| p.name == name)
                .is_some_and(|p| {
                    p.rows.iter().any(|row| {
                        row.declared
                            .entry_id
                            .as_ref()
                            .is_some_and(|id| self.state.busy.contains(&row_key(id)))
                    })
                })
    }

    /// The optional product analytics service exposes this live consent flag.
    pub fn set_analytics_enabled(&mut self, enabled: bool) {
        self.analytics_enabled = enabled;
    }

    /// Reduce a user gesture. Times are milliseconds on the same clock as reply timestamps.
    pub fn act(&mut self, action: Action, now: u64) -> Vec<Effect> {
        if self.disposed {
            return Vec::new();
        }
        match action {
            Action::Ensure => {
                if self.state.status == Status::Idle {
                    self.load();
                }
            }
            Action::Load => self.load(),
            Action::Refresh => self.refresh(now),
            Action::OpenInstall => {
                self.track(Analytics::AddClick);
                self.open_dialog();
            }
            Action::InstallFrom {
                spec,
                registry,
                confirmed,
            } => {
                if self.open_dialog() {
                    self.transient_registry = registry.is_some();
                    self.state.install.spec = spec;
                    self.state.install.confirmed = Some(confirmed);
                    if let Some(registry) = registry {
                        self.choose_transient_registry(registry);
                    }
                    self.run_install(now);
                }
            }
            Action::CloseInstall => self.close_install(now),
            Action::EditInstall(spec) => self.edit_spec(spec),
            Action::RunInstall => self.run_install(now),
            Action::ToggleRegistry => {
                self.state.install.registry_open = !self.state.install.registry_open
            }
            Action::ChooseRegistry(choice) => self.choose_registry(choice),
            Action::ChangeRegistry => {
                if self.state.install.phase == InstallPhase::Failed {
                    self.state.install = self.state.install.spec_again();
                    self.state.install.registry_open = true;
                }
            }
            Action::UseGithubMirror => self.use_github_mirror(),
            Action::ApproveBuildsAndRetry => self.approve_builds(now),
            Action::CancelInstall => self.cancel_install(now),
            Action::ReconcileInstall => self.reconcile_install(),
            Action::ToggleInstallDetails => {
                self.state.install.details_open = !self.state.install.details_open
            }
            Action::EnableInstalled => self.enable_installed(),
            Action::ClearHighlight => self.state.highlight = None,
            Action::SetEnabled { package, enabled } => self.set_enabled(package, enabled, now),
            Action::UpdateCatalog(package) => self.update_catalog(package, now),
            Action::Uninstall(package) => self.state.confirm = Some(package),
            Action::Confirm => {
                if let Some(package) = self.state.confirm.take() {
                    self.change(Change::Remove(package));
                }
            }
            Action::CancelConfirm => self.state.confirm = None,
            Action::SetRowEnabled { entry, enabled } => self.change(Change::Row { entry, enabled }),
            Action::DismissNotice => self.state.notice = None,
            Action::CheckVersions(package) => {
                self.check_versions(package);
            }
            Action::EnsureVersions(package) => {
                if !self.state.versions.contains_key(&package) {
                    self.check_versions(package);
                }
            }
            Action::OpenUpdate { package, version } => self.open_registry_update(package, version),
            Action::OpenGitUpdate {
                package,
                version,
                spec,
            } => self.open_git_update(package, version, spec),
            Action::RunUpdate => self.run_update(),
            Action::CloseUpdate => {
                if !self.update_running() {
                    self.state.update = None;
                }
            }
            Action::ToggleUpdateOutput => {
                if let Some(update) = &mut self.state.update {
                    update.output_open = !update.output_open;
                }
            }
            Action::Dispose => {
                self.disposed = true;
                self.registry_read = None;
                self.request = None;
                self.analytics_attempt = None;
                self.abort_inspect();
                self.effects.push(Effect::DisposeDetails);
            }
        }
        std::mem::take(&mut self.effects)
    }

    /// Reduce a completion on the owning UI task. Callbacks after disposal are ignored.
    pub fn receive(&mut self, event: Event, now: u64) -> Vec<Effect> {
        if self.disposed {
            return Vec::new();
        }
        match event {
            Event::Inventory(ticket, answer) => self.inventory(ticket, answer, now),
            Event::Packages(ticket, answer) => self.packages(ticket, answer, now),
            Event::RefreshTimer(ticket) => {
                if self.refresh.as_ref().is_some_and(|refresh| matches!(refresh.phase, RefreshPhase::Timer(active) if active == ticket)) {
                    self.settle_refresh();
                }
            }
            Event::Registries(ticket, answer) => self.registries(ticket, answer),
            Event::Fastest(ticket, answer) => self.fastest(ticket, answer),
            Event::Inspected(ticket, answer) => self.inspected(ticket, answer, now),
            Event::Installed(request, answer) => self.installed(request, answer, now),
            Event::Reconciled(request, answer) => self.reconciled(request, answer, now),
            Event::Cancelled(request, ticket, answer) => {
                self.cancelled(request, ticket, answer, now)
            }
            Event::Progress(progress) => self.progress(progress),
            Event::Log(chunk) => self.append_log(chunk),
            Event::Changed(ticket, answer) => self.changed(ticket, answer, now),
            Event::Versions(ticket, answer) => self.versions(ticket, answer, now),
            Event::UpdateProgress(request, step) => {
                if let Some(update) = &mut self.state.update
                    && update.phase == UpdatePhase::Running(request)
                    && !update.steps.contains(&step)
                {
                    update.steps.push(step);
                }
            }
            Event::Updated(request, answer) => self.updated(request, answer),
        }
        std::mem::take(&mut self.effects)
    }

    /// Loader composition invalidates detail documents and reloads inventory.
    pub fn host_changed(&mut self) -> Vec<Effect> {
        if !self.disposed {
            self.effects.push(Effect::InvalidateDetails);
            if self.state.status != Status::Idle {
                self.load();
            }
        }
        std::mem::take(&mut self.effects)
    }

    pub(super) fn ticket(&mut self) -> Ticket {
        self.next_ticket += 1;
        Ticket(self.next_ticket)
    }

    pub(super) fn notice(&mut self, kind: NoticeKind) {
        self.notice_seq += 1;
        self.state.notice = Some(Notice {
            kind,
            seq: self.notice_seq,
        });
    }

    pub(super) fn track(&mut self, event: Analytics) {
        if self.analytics_enabled {
            self.effects.push(Effect::Analytics(event));
        }
    }

    pub(super) fn load(&mut self) {
        self.reconcile_install();
        if self.reads.active.is_some() {
            self.reads.rerun = true;
        } else {
            self.read_inventory();
        }
    }

    fn read_inventory(&mut self) {
        self.reads.rerun = false;
        if self.state.status == Status::Idle {
            self.state.status = Status::Loading;
        }
        let ticket = self.ticket();
        self.reads.active = Some((ticket, ReadPhase::Inventory));
        self.effects.push(Effect::ReadInventory(ticket));
    }

    fn inventory(&mut self, ticket: Ticket, answer: Answer<bool>, now: u64) {
        if self.reads.active != Some((ticket, ReadPhase::Inventory)) {
            return;
        }
        match answer {
            Ok(true) => {
                self.reads.active = Some((ticket, ReadPhase::Packages));
                self.effects.push(Effect::ReadPackages(ticket));
            }
            Ok(false) => {
                self.reads.has_cache = false;
                self.state.status = Status::Unavailable;
                self.state.packages.clear();
                self.read_finished(now);
            }
            Err(_) => {
                self.state.status = Status::Error;
                self.read_finished(now);
            }
        }
    }

    fn packages(
        &mut self,
        ticket: Ticket,
        answer: Answer<(Vec<Bundle<BundleRow>>, Vec<PluginEntry>)>,
        now: u64,
    ) {
        if self.reads.active != Some((ticket, ReadPhase::Packages)) {
            return;
        }
        match answer {
            Ok((bundles, plugins)) => {
                self.reads.has_cache = true;
                self.state.status = Status::Ready;
                if self.state.refresh_status != RefreshStatus::Refreshing {
                    self.state.refresh_status = RefreshStatus::Idle;
                }
                self.state.packages = bundles
                    .into_iter()
                    .map(|bundle| package_view(bundle, &plugins))
                    .collect();
                sort_packages(&mut self.state.packages, &self.compare);
                self.state.versions.retain(|name, check| {
                    self.state
                        .packages
                        .iter()
                        .find(|p| p.name == *name)
                        .is_some_and(|pkg| {
                            pkg.update == Some(UpdateKind::Registry)
                                && match check {
                                    VersionCheck::Done {
                                        list: VersionList::Listed { installed, .. },
                                        ..
                                    } => pkg.version.as_ref() == Some(installed),
                                    _ => true,
                                }
                        })
                });
            }
            Err(_) => self.state.status = Status::Error,
        }
        self.read_finished(now);
    }

    fn read_finished(&mut self, now: u64) {
        if self.reads.rerun {
            self.read_inventory();
            return;
        }
        self.reads.active = None;
        if let Some(refresh) = &mut self.refresh
            && matches!(refresh.phase, RefreshPhase::Inventory)
        {
            let packages = if self.state.status == Status::Error {
                VecDeque::new()
            } else {
                self.state
                    .packages
                    .iter()
                    .filter(|p| p.update == Some(UpdateKind::Registry))
                    .map(|p| p.name.clone())
                    .collect()
            };
            refresh.phase = RefreshPhase::Versions(packages, None);
            self.next_refresh_version(now);
        }
        for name in std::mem::take(&mut self.reads.update_versions) {
            self.check_versions(name);
        }
    }

    fn refresh(&mut self, now: u64) {
        if self.refresh.is_some() {
            return;
        }
        self.state.refresh_status = RefreshStatus::Refreshing;
        if self
            .state
            .notice
            .as_ref()
            .is_some_and(|n| n.kind == NoticeKind::RefreshFailed)
        {
            self.state.notice = None;
        }
        self.refresh = Some(Refresh {
            started: now,
            phase: RefreshPhase::Inventory,
        });
        self.load();
    }

    fn next_refresh_version(&mut self, now: u64) {
        loop {
            let Some(Refresh {
                phase: RefreshPhase::Versions(queue, pending),
                started,
            }) = &mut self.refresh
            else {
                return;
            };
            if pending.is_some() {
                return;
            }
            let Some(package) = queue.pop_front() else {
                let delay = REFRESH_MIN_MS.saturating_sub(now.saturating_sub(*started));
                if delay == 0 {
                    self.settle_refresh();
                } else {
                    let ticket = self.ticket();
                    self.refresh.as_mut().expect("refresh in progress").phase =
                        RefreshPhase::Timer(ticket);
                    self.effects.push(Effect::WaitRefresh {
                        ticket,
                        delay_ms: delay,
                    });
                }
                return;
            };
            if let Some(ticket) = self.check_versions(package) {
                let Some(Refresh {
                    phase: RefreshPhase::Versions(_, pending),
                    ..
                }) = &mut self.refresh
                else {
                    return;
                };
                *pending = Some(ticket);
                return;
            }
        }
    }

    fn settle_refresh(&mut self) {
        self.refresh = None;
        if self.state.status == Status::Error && self.reads.has_cache {
            self.state.status = Status::Ready;
            self.state.refresh_status = RefreshStatus::Idle;
            self.notice(NoticeKind::RefreshFailed);
        } else {
            self.state.refresh_status = if self.state.status == Status::Error {
                RefreshStatus::Failed
            } else {
                RefreshStatus::Idle
            };
        }
    }

    fn set_enabled(&mut self, package: String, enabled: bool, now: u64) {
        if enabled
            && let Some(pkg) = self
                .state
                .packages
                .iter()
                .find(|p| p.name == package && p.availability == Availability::Missing)
            && let Some(target) = pkg.install_target.clone()
        {
            self.open_catalog_install(package, target, true, now);
            return;
        }
        self.change(Change::Toggle { package, enabled });
    }

    fn update_catalog(&mut self, package: String, now: u64) {
        let Some(pkg) = self
            .state
            .packages
            .iter()
            .find(|p| p.name == package && p.availability != Availability::Installation)
        else {
            return;
        };
        let Some(target) = pkg.install_target.clone() else {
            return;
        };
        if pkg.installed {
            self.change(Change::Catalog {
                package,
                target,
                enabled: pkg.enabled,
            });
        } else {
            self.open_catalog_install(package, target, pkg.enabled, now);
        }
    }

    fn change(&mut self, change: Change) {
        let busy = change.busy();
        if let Some(key) = busy {
            if self.state.busy.contains(&key) {
                return;
            }
            self.state.busy.push(key);
            self.state.notice = None;
        }
        let ticket = self.ticket();
        let effect = match &change {
            Change::Toggle { package, enabled } => Effect::SetEnabled {
                ticket,
                package: package.clone(),
                enabled: *enabled,
            },
            Change::EnableInstalled(package) => Effect::SetEnabled {
                ticket,
                package: package.clone(),
                enabled: true,
            },
            Change::Row { entry, enabled } => Effect::SetRowEnabled {
                ticket,
                entry: entry.clone(),
                enabled: *enabled,
            },
            Change::Remove(package) | Change::Catalog { package, .. } => {
                if matches!(change, Change::Remove(_)) {
                    self.track(Analytics::ConfirmUninstall {
                        package: package.clone(),
                    });
                }
                Effect::Remove {
                    ticket,
                    package: package.clone(),
                }
            }
        };
        self.changes.insert(ticket, change);
        self.effects.push(effect);
    }

    pub(super) fn enable_installed(&mut self) {
        if self.state.install.phase != InstallPhase::Done || self.state.install.enabling {
            return;
        }
        if let Some(name) = self.state.install.installed.clone() {
            self.state.install.enabling = true;
            self.change(Change::EnableInstalled(name));
        } else {
            self.state.install = InstallState::default();
            self.state.highlight = None;
            self.load();
        }
    }

    fn changed(&mut self, ticket: Ticket, answer: Answer<ChangeResult>, now: u64) {
        let Some(change) = self.changes.remove(&ticket) else {
            return;
        };
        let bypass = matches!(change, Change::Catalog { .. })
            && answer
                .as_ref()
                .ok()
                .and_then(|result| result.error.as_ref())
                .is_some_and(|error| error.code == ErrorCode::StopProfile);
        let package = change.name();
        let is_applied = answer.as_ref().is_ok_and(|answer| {
            matches!(
                answer.application,
                Application::Applied | Application::RestartRequired
            )
        });
        if matches!(change, Change::EnableInstalled(_)) {
            let (success, reason) = match &answer {
                Ok(result) => (
                    result.application != Application::Failed,
                    result.error.as_ref().map(|e| e.code.as_str()),
                ),
                Err(error) => (false, Some(error.code.as_str())),
            };
            self.finish_analytics(success, reason, Some(package), now);
        }
        let accepted = bypass || self.applied(answer.as_ref(), package, change.failed_action());
        if is_applied {
            match &change {
                Change::Toggle { enabled, .. } => self.track_toggle(package, *enabled, false),
                Change::Row { enabled, .. } => self.track_toggle(package, *enabled, true),
                Change::EnableInstalled(_) => self.track_toggle(package, true, false),
                _ => {}
            }
        }
        if let Some(key) = change.busy() {
            self.state.busy.retain(|candidate| candidate != &key);
        }
        match change {
            Change::Catalog {
                package,
                target,
                enabled,
            } if accepted => self.open_catalog_install(package, target, enabled, now),
            Change::EnableInstalled(package) => {
                self.state.install = InstallState::default();
                self.state.highlight = Some(package);
            }
            _ => {}
        }
        self.load();
    }

    pub(super) fn applied(
        &mut self,
        result: Result<&ChangeResult, &TransportError>,
        package: &str,
        action: FailedAction,
    ) -> bool {
        let mut failure = |reason, code, incompatible| {
            self.notice(NoticeKind::Failed {
                action,
                package: package.into(),
                reason,
                code,
                incompatible,
            });
            false
        };
        let result = match result {
            Ok(result) => result,
            Err(error) => return failure(error.message.clone(), None, Vec::new()),
        };
        match result.application {
            Application::Failed => {
                let error = result.error.as_ref();
                return failure(
                    error.and_then(|e| e.diagnostic.clone()).unwrap_or_default(),
                    error.map(|e| e.code),
                    error.map(|e| e.incompatible.clone()).unwrap_or_default(),
                );
            }
            Application::Cancelled => self.notice(NoticeKind::Cancelled),
            Application::RestartRequired => self.notice(NoticeKind::Restart {
                package: package.into(),
                reason: result.restart_reason,
            }),
            Application::Overridden => self.notice(NoticeKind::Overridden {
                package: package.into(),
            }),
            Application::Applied => {}
        }
        true
    }

    pub(super) fn track_toggle(&mut self, name: &str, enabled: bool, row: bool) {
        for package in &self.state.packages {
            let candidate = if row {
                package
                    .rows
                    .iter()
                    .find(|row| {
                        row.declared
                            .entry_id
                            .as_ref()
                            .is_some_and(|id| id.0 == name)
                    })
                    .map(|r| r.declared.module_name.as_str())
            } else {
                (package.name == name).then_some(name)
            };
            if let Some(candidate) = candidate {
                self.track(Analytics::Toggle {
                    name: candidate.into(),
                    row,
                    enabled,
                    builtin: package.availability == Availability::Installation,
                });
                return;
            }
        }
    }

    fn update_running(&self) -> bool {
        self.state
            .update
            .as_ref()
            .is_some_and(|u| matches!(u.phase, UpdatePhase::Running(_)))
    }

    fn check_versions(&mut self, package: String) -> Option<Ticket> {
        if self.state.versions.get(&package) == Some(&VersionCheck::Checking)
            || self
                .state
                .update
                .as_ref()
                .is_some_and(|u| u.package == package && matches!(u.phase, UpdatePhase::Running(_)))
        {
            return None;
        }
        self.state
            .versions
            .insert(package.clone(), VersionCheck::Checking);
        let ticket = self.ticket();
        self.versions.insert(ticket, package.clone());
        self.effects.push(Effect::ListVersions { ticket, package });
        Some(ticket)
    }

    fn versions(&mut self, ticket: Ticket, answer: Answer<VersionList>, now: u64) {
        let Some(package) = self.versions.remove(&ticket) else {
            return;
        };
        let list = answer.unwrap_or_else(|error| VersionList::Refused {
            problem: "unknown".into(),
            reason: error.message,
            attempts: Vec::new(),
        });
        self.state.versions.insert(
            package,
            VersionCheck::Done {
                list,
                checked_at: now,
            },
        );
        if let Some(Refresh {
            phase: RefreshPhase::Versions(_, pending),
            ..
        }) = &mut self.refresh
            && *pending == Some(ticket)
        {
            *pending = None;
            self.next_refresh_version(now);
        }
    }

    fn open_registry_update(&mut self, package: String, to: String) {
        if self.update_running() {
            return;
        }
        if let Some(VersionCheck::Done {
            list:
                VersionList::Listed {
                    installed,
                    registry,
                    ..
                },
            ..
        }) = self.state.versions.get(&package)
        {
            self.open_update(
                package,
                installed.clone(),
                to,
                UpdateSource::Registry(registry.clone()),
            );
        }
    }

    fn open_git_update(&mut self, package: String, to: String, spec: String) {
        if self.update_running() {
            return;
        }
        if let Some(from) = self
            .state
            .packages
            .iter()
            .find(|p| p.name == package && p.update == Some(UpdateKind::Git))
            .and_then(|p| p.version.clone())
        {
            self.open_update(package, from, to, UpdateSource::Git { spec });
        }
    }

    fn open_update(&mut self, package: String, from: String, to: String, source: UpdateSource) {
        self.state.update = Some(UpdateState {
            package,
            from,
            to,
            source,
            phase: UpdatePhase::Confirm,
            steps: Vec::new(),
            output_open: false,
        });
    }

    fn run_update(&mut self) {
        let Some(update) = &mut self.state.update else {
            return;
        };
        if update.phase != UpdatePhase::Confirm {
            return;
        }
        let request = (self.new_request_id)();
        update.phase = UpdatePhase::Running(request.clone());
        self.effects.push(Effect::Update {
            request,
            package: update.package.clone(),
            version: update.to.clone(),
            source: update.source.clone(),
        });
    }

    fn updated(&mut self, request: RequestId, answer: Answer<UpdateResult>) {
        let Some(update) = &mut self.state.update else {
            return;
        };
        if update.phase != UpdatePhase::Running(request) {
            return;
        }
        update.phase = UpdatePhase::Done(answer.map(Box::new));
        if matches!(update.source, UpdateSource::Registry(_)) {
            self.reads.update_versions.push(update.package.clone());
        }
        self.load();
    }
}

impl Change {
    fn name(&self) -> &str {
        match self {
            Self::Toggle { package, .. }
            | Self::Catalog { package, .. }
            | Self::Remove(package)
            | Self::EnableInstalled(package) => package,
            Self::Row { entry, .. } => &entry.0,
        }
    }

    fn busy(&self) -> Option<String> {
        match self {
            Self::EnableInstalled(_) => None,
            Self::Row { entry, .. } => Some(row_key(entry)),
            _ => Some(self.name().into()),
        }
    }

    fn failed_action(&self) -> FailedAction {
        match self {
            Self::EnableInstalled(_) | Self::Toggle { enabled: true, .. } => FailedAction::Enable,
            Self::Toggle { enabled: false, .. } => FailedAction::Disable,
            Self::Remove(_) | Self::Catalog { .. } => FailedAction::Uninstall,
            Self::Row { enabled: true, .. } => FailedAction::RowEnable,
            Self::Row { enabled: false, .. } => FailedAction::RowDisable,
        }
    }
}
