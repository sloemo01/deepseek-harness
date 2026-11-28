use super::{
    effects::*,
    manager::Manager,
    presentation::{js_trim, js_whitespace},
    protocol::*,
    sanitize_install_input,
    state::*,
};
use dsh_ui_prelude::gpui::http_client::Url;

const OFFICIAL_NPM: &str = "https://registry.npmjs.org/";
const NPMMIRROR: &str = "https://registry.npmmirror.com/";

/// Maximum retained pnpm output per process. The terminal folds display output,
/// but the wire is potentially unbounded; retaining only head and tail keeps this
/// native copy memory-bounded while preserving the exact evidence users inspect.
const INSTALL_RUN_OUTPUT_BYTES: usize = 256 * 1024;
/// Registry fallback can create several process runs. Their count is still bounded
/// so retained install diagnostics have a fixed worst-case size.
const INSTALL_RUN_COUNT: usize = 16;

fn floor_char_boundary(text: &str, mut index: usize) -> usize {
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn ceil_char_boundary(text: &str, mut index: usize) -> usize {
    while index < text.len() && !text.is_char_boundary(index) {
        index += 1;
    }
    index
}

fn bound_output(output: &mut String) {
    if output.len() <= INSTALL_RUN_OUTPUT_BYTES {
        return;
    }
    const MARKER: &str = "\n…\n";
    let half = (INSTALL_RUN_OUTPUT_BYTES - MARKER.len()) / 2;
    let head_end = floor_char_boundary(output, half);
    let tail_start = ceil_char_boundary(output, output.len() - half);
    let tail = output[tail_start..].to_owned();
    output.truncate(head_end);
    output.push_str(MARKER);
    output.push_str(&tail);
}

fn bound_runs(runs: &mut Vec<InstallRun>) {
    for run in runs.iter_mut() {
        bound_output(&mut run.output);
    }
    if runs.len() > INSTALL_RUN_COUNT {
        let excess = runs.len() - INSTALL_RUN_COUNT;
        runs.drain(..excess);
    }
}

/// Registry equality follows the Host's normalized http(s) URL, or the original on a parse failure.
pub fn registry_key(registry: Option<&str>, resolved: Option<&str>) -> String {
    let Some(raw) = registry.or(resolved) else {
        return String::new();
    };
    let Ok(mut url) = Url::parse(raw) else {
        return raw.to_owned();
    };
    if !matches!(url.scheme(), "http" | "https") {
        return raw.to_owned();
    }
    if !url.path().ends_with('/') {
        let path = format!("{}/", url.path());
        url.set_path(&path);
    }
    url.into()
}

/// Host-first, then fallbacks, then pnpm's own entry, with resolved duplicates removed.
pub fn offered_registries(registries: Option<&Registries>) -> Vec<Registry> {
    let mut keys = Vec::new();
    let mut entries = Vec::new();
    let resolved = registries.and_then(|r| r.resolved.as_deref());
    for registry in registries
        .into_iter()
        .flat_map(|r| {
            std::iter::once(r.registry.clone())
                .chain(r.fallback_registries.iter().cloned().map(Some))
        })
        .chain(std::iter::once(None))
    {
        let key = registry_key(registry.as_deref(), resolved);
        if keys.contains(&key) {
            continue;
        }
        keys.push(key);
        entries.push(registry);
    }
    entries
}

fn reconciled_choice(
    remembered: Option<&RegistryChoice>,
    registries: &Registries,
) -> RegistryChoice {
    match remembered {
        None => RegistryChoice::Offered(registries.registry.clone()),
        Some(RegistryChoice::Offered(Some(url))) => {
            let resolved = registries.resolved.as_deref();
            let key = registry_key(Some(url), resolved);
            offered_registries(Some(registries))
                .into_iter()
                .find(|entry| registry_key(entry.as_deref(), resolved) == key)
                .map_or_else(
                    || RegistryChoice::Custom(url.clone()),
                    RegistryChoice::Offered,
                )
        }
        Some(choice) => choice.clone(),
    }
}

/// Offer the public mirror only for an attributed GitHub network failure or timeout.
/// `Some(None)` denotes pnpm's own entry naming the mirror.
pub fn github_recovery_registry(install: &InstallState) -> Option<Registry> {
    let failure = install.failure.as_ref()?;
    if install.confirmed.is_some()
        || install.phase != InstallPhase::Failed
        || failure.failed_at != Some(FailureSite::SpecHost)
        || !matches!(
            failure.kind,
            Some(FailureKind::Network | FailureKind::Timeout)
        )
    {
        return None;
    }
    let host = install
        .subject
        .as_ref()?
        .accepted
        .host
        .as_deref()?
        .split(':')
        .next()?;
    let host = host.to_ascii_lowercase();
    if host != "github.com" && !host.ends_with(".github.com") {
        return None;
    }
    let resolved = install
        .registries
        .as_ref()
        .and_then(|r| r.resolved.as_deref());
    offered_registries(install.registries.as_ref())
        .into_iter()
        .find(|r| registry_key(r.as_deref(), resolved) == NPMMIRROR)
}

/// The selected registry already names npmmirror, whether offered, resolved or typed.
pub fn asks_mirror(install: &InstallState) -> bool {
    registry_key(
        install.registry.selected().as_deref(),
        install
            .registries
            .as_ref()
            .and_then(|r| r.resolved.as_deref()),
    ) == NPMMIRROR
}

pub(super) struct RegistryRead {
    ticket: Ticket,
    automatic: bool,
    probing: bool,
}

pub(super) struct Inspect {
    ticket: Ticket,
    spec: String,
    waiting_for_registry: bool,
}

pub(super) struct InstallRequest {
    id: RequestId,
    acknowledged: bool,
    reply_lost: bool,
    recovering: bool,
    cancellation: Option<CancelState>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CancelState {
    WaitingForStart,
    InFlight { ticket: Ticket, acknowledged: bool },
}

impl Manager {
    pub(super) fn open_dialog(&mut self) -> bool {
        let new = self.state.install.request_id.is_none();
        if new {
            self.transient_registry = false;
            self.state.install = InstallState {
                open: true,
                registry: self.registry_memory.clone().unwrap_or_default(),
                ..InstallState::default()
            };
            self.read_registries();
        } else {
            self.state.install.open = true;
        }
        self.reconcile_install();
        new
    }

    fn read_registries(&mut self) {
        let ticket = self.ticket();
        self.registry_read = Some(RegistryRead {
            ticket,
            automatic: true,
            probing: false,
        });
        self.effects.push(Effect::ReadRegistries(ticket));
    }

    pub(super) fn registries(&mut self, ticket: Ticket, answer: Answer<Registries>) {
        let Some(read) = &mut self.registry_read else {
            return;
        };
        if read.ticket != ticket || read.probing || !self.state.install.open {
            return;
        }
        if let Ok(registries) = answer {
            let untouched = read.automatic
                && matches!(
                    self.state.install.phase,
                    InstallPhase::Idle | InstallPhase::Checking
                );
            if untouched {
                self.state.install.registry =
                    reconciled_choice(self.registry_memory.as_ref(), &registries);
            }
            let mirror_eligible = untouched
                && self.registry_memory.is_none()
                && registries.registry.is_none()
                && registry_key(registries.resolved.as_deref(), None) == OFFICIAL_NPM
                && registries
                    .fallback_registries
                    .iter()
                    .any(|url| url == NPMMIRROR);
            self.state.install.registries = Some(registries);
            if mirror_eligible {
                read.probing = true;
                self.effects.push(Effect::ProbeFastest(ticket));
                return;
            }
        }
        self.registry_finished();
    }

    pub(super) fn fastest(&mut self, ticket: Ticket, answer: Answer<Registry>) {
        let Some(read) = &self.registry_read else {
            return;
        };
        if read.ticket != ticket || !read.probing {
            return;
        }
        if read.automatic
            && self.state.install.open
            && matches!(
                self.state.install.phase,
                InstallPhase::Idle | InstallPhase::Checking
            )
            && answer
                .as_ref()
                .is_ok_and(|registry| registry.as_deref() == Some(NPMMIRROR))
        {
            self.state.install.registry = RegistryChoice::Offered(Some(NPMMIRROR.into()));
        }
        self.registry_finished();
    }

    fn registry_finished(&mut self) {
        self.registry_read = None;
        if self
            .inspect
            .as_ref()
            .is_some_and(|inspect| inspect.waiting_for_registry)
        {
            self.inspect_or_start();
        }
    }

    pub(super) fn choose_registry(&mut self, choice: RegistryChoice) {
        if self.state.install.phase != InstallPhase::Idle {
            return;
        }
        self.transient_registry = false;
        self.state.install.registry = choice;
        self.state.install.registry_error = false;
        if let Some(read) = &mut self.registry_read {
            read.automatic = false;
        }
    }

    pub(super) fn choose_transient_registry(&mut self, url: String) {
        self.state.install.registry = RegistryChoice::Custom(url);
        if let Some(read) = &mut self.registry_read {
            read.automatic = false;
        }
    }

    pub(super) fn use_github_mirror(&mut self) {
        let Some(mirror) = github_recovery_registry(&self.state.install) else {
            return;
        };
        let already_asks_mirror = asks_mirror(&self.state.install);
        self.state.install = self.state.install.spec_again();
        self.state.install.spec.clear();
        self.state.install.mirror_recovery = true;
        if !already_asks_mirror {
            let chosen = RegistryChoice::Offered(mirror);
            self.remember(chosen.clone());
            self.state.install.registry = chosen;
        }
    }

    fn remember(&mut self, choice: RegistryChoice) {
        self.registry_memory = Some(choice.clone());
        self.effects.push(Effect::RememberRegistry(choice));
    }

    pub(super) fn edit_spec(&mut self, spec: String) {
        let install = &mut self.state.install;
        if install.phase == InstallPhase::Checking || install.phase.pending() {
            return;
        }
        if install.phase != InstallPhase::Idle {
            *install = install.spec_again();
        }
        install.spec = spec;
        install.input_error = None;
        install.subject = None;
    }

    pub(super) fn close_install(&mut self, now: u64) {
        if self.state.install.phase.pending() {
            self.state.install.open = false;
            self.cancel_install(now);
            return;
        }
        if self.state.install.phase == InstallPhase::Checking
            || self
                .state
                .install
                .subject
                .as_ref()
                .is_some_and(|subject| subject.bundled)
        {
            self.finish_analytics(false, Some("user_cancelled"), None, now);
        }
        self.abort_inspect();
        self.registry_read = None;
        self.state.install = InstallState::default();
    }

    pub(super) fn abort_inspect(&mut self) {
        if let Some(inspect) = self.inspect.take()
            && !inspect.waiting_for_registry
        {
            self.effects.push(Effect::AbortInspect(inspect.ticket));
        }
    }

    pub(super) fn open_catalog_install(
        &mut self,
        package: String,
        target: InstallTarget,
        enabled: bool,
        now: u64,
    ) {
        if self.state.install.phase == InstallPhase::Checking || self.state.install.phase.pending()
        {
            self.state.install.open = true;
            return;
        }
        self.abort_inspect();
        let registry = self.registry_memory.clone().unwrap_or_default();
        let mut subject = catalog_subject(package, target, Some(enabled));
        subject.accepted.registry = registry.selected();
        self.state.install = InstallState {
            open: true,
            spec: subject.spec.clone(),
            registry,
            subject: Some(subject),
            ..InstallState::default()
        };
        self.read_registries();
        self.run_install(now);
    }

    pub(super) fn run_install(&mut self, now: u64) {
        let install = &self.state.install;
        let spec = js_trim(&install.spec).to_owned();
        if install.phase == InstallPhase::Checking || install.phase.pending() || spec.is_empty() {
            return;
        }
        let listed = self
            .state
            .packages
            .iter()
            .find(|pkg| pkg.name == spec)
            .cloned();
        let mut catalog = install
            .subject
            .clone()
            .filter(|sub| sub.selection.is_some() && sub.spec == spec);
        if let Some(pkg) = &listed
            && pkg.availability == Availability::Missing
            && pkg.error.is_none()
            && catalog.is_none()
            && let Some(target) = pkg.install_target.clone()
        {
            catalog = Some(catalog_subject(pkg.name.clone(), target, None));
        }
        self.begin_analytics(&spec, now, true);
        let install = &self.state.install;
        if let Some(pkg) = &listed
            && pkg.availability == Availability::Installation
            && pkg.optional
            && pkg.listed_by_default == Some(false)
            && !pkg.enabled
            && pkg.error.is_none()
            && pkg.read_only_reason.is_none()
        {
            let subject = InstallSubject {
                spec: spec.clone(),
                bundled: true,
                selection: None,
                save_exact: None,
                accepted: AcceptedSpec {
                    kind: SpecKind::Registry,
                    name: Some(pkg.name.clone()),
                    version: pkg.version.clone(),
                    description: pkg.description.clone(),
                    bundle: Some(true),
                    registry: None,
                    host: None,
                },
            };
            let registries = install.registries.clone();
            let registry = install.registry.clone();
            self.abort_inspect();
            self.state.install = InstallState {
                open: true,
                spec,
                registries,
                registry,
                phase: InstallPhase::Done,
                installed: Some(pkg.name.clone()),
                installed_version: pkg.version.clone(),
                subject: Some(subject),
                ..InstallState::default()
            };
            return;
        }
        if let Some(pkg) = &listed
            && pkg.availability != Availability::Missing
            && catalog.is_none()
        {
            self.finish_analytics(false, Some("already-installed"), None, now);
            self.input_error(InputError {
                problem: if pkg.availability == Availability::Installation {
                    "shipped"
                } else {
                    "already-installed"
                }
                .into(),
                reason: spec,
                registries: None,
            });
            return;
        }
        if let RegistryChoice::Custom(url) = &install.registry
            && !valid_typed_registry(js_trim(url))
        {
            self.finish_analytics(false, Some("invalid-registry"), None, now);
            let install = &mut self.state.install;
            install.phase = InstallPhase::Idle;
            install.registry_error = true;
            install.registry_open = true;
            return;
        }
        self.abort_inspect();
        let ticket = self.ticket();
        let waiting_for_registry = self
            .registry_read
            .as_ref()
            .is_some_and(|read| read.automatic);
        self.inspect = Some(Inspect {
            ticket,
            spec,
            waiting_for_registry,
        });
        let install = &mut self.state.install;
        install.phase = InstallPhase::Checking;
        install.input_error = None;
        install.subject = catalog;
        install.runs.clear();
        install.details_open = false;
        install.attempts = None;
        install.registry_open = false;
        install.installed = None;
        install.installed_version = None;
        install.restart_required = false;
        install.failure = None;
        install.approved_builds.clear();
        install.log_path = None;
        if !waiting_for_registry {
            self.inspect_or_start();
        }
    }

    fn inspect_or_start(&mut self) {
        let Some(inspect) = &mut self.inspect else {
            return;
        };
        inspect.waiting_for_registry = false;
        let ticket = inspect.ticket;
        let spec = inspect.spec.clone();
        let choice = match &self.state.install.registry {
            RegistryChoice::Custom(url) => RegistryChoice::Custom(js_trim(url).into()),
            offered => offered.clone(),
        };
        let registry = choice.selected();
        if !self.transient_registry {
            self.remember(choice);
        }
        if let Some(mut subject) = self.state.install.subject.clone() {
            self.inspect = None;
            subject.accepted.registry = registry;
            self.start_install(subject, None);
        } else {
            self.effects.push(Effect::Inspect {
                ticket,
                spec,
                registry,
            });
        }
    }

    pub(super) fn inspected(&mut self, ticket: Ticket, answer: Answer<Inspection>, now: u64) {
        if !self
            .inspect
            .as_ref()
            .is_some_and(|current| current.ticket == ticket && !current.waiting_for_registry)
        {
            return;
        }
        let spec = self.inspect.take().expect("checked inspection ticket").spec;
        match answer {
            Ok(Ok(accepted)) => self.start_install(
                InstallSubject {
                    spec,
                    accepted,
                    bundled: false,
                    selection: None,
                    save_exact: None,
                },
                None,
            ),
            Ok(Err(error)) => {
                self.finish_analytics(false, Some(&error.problem), None, now);
                self.input_error(error);
            }
            Err(error) => {
                self.finish_analytics(false, Some(&error.code), None, now);
                self.input_error(InputError {
                    problem: "unknown".into(),
                    reason: error.message,
                    registries: None,
                });
            }
        }
    }

    fn input_error(&mut self, error: InputError) {
        self.state.install.phase = InstallPhase::Idle;
        self.state.install.input_error = Some(error);
    }

    pub(super) fn approve_builds(&mut self, now: u64) {
        let install = &self.state.install;
        if install.phase != InstallPhase::Failed {
            return;
        }
        let Some(subject) = install.subject.clone() else {
            return;
        };
        let Some(builds) = install
            .failure
            .as_ref()
            .map(|failure| failure.pending_builds.clone())
            .filter(|builds| !builds.is_empty())
        else {
            return;
        };
        self.begin_analytics(&subject.spec, now, false);
        self.start_install(subject, Some(builds));
    }

    fn start_install(&mut self, subject: InstallSubject, approved_builds: Option<Vec<String>>) {
        let id = (self.new_request_id)();
        self.request = Some(InstallRequest {
            id: id.clone(),
            acknowledged: false,
            reply_lost: false,
            recovering: false,
            cancellation: None,
        });
        let install = &mut self.state.install;
        install.phase = InstallPhase::Starting;
        install.request_id = Some(id.clone());
        install.runs.clear();
        install.attempts = None;
        install.failure = None;
        install.installed = None;
        install.installed_version = None;
        install.approved_builds.clear();
        install.log_path = None;
        self.effects.push(Effect::Install {
            request: id,
            spec: subject.spec.clone(),
            enabled: subject.selection.unwrap_or(false),
            registry: subject.accepted.registry.clone(),
            save_exact: subject.save_exact,
            approved_builds,
        });
        install.subject = Some(subject);
    }

    pub(super) fn progress(&mut self, progress: InstallProgress) {
        let install = &mut self.state.install;
        if install.request_id.as_ref() != Some(&progress.request_id) || !install.phase.pending() {
            return;
        }
        let Some(request) = &mut self.request else {
            return;
        };
        request.acknowledged = true;
        if install.phase == InstallPhase::Applying {
            return;
        }
        if progress.phase == ProgressPhase::Installing && request.cancellation.is_some() {
            if request.cancellation == Some(CancelState::WaitingForStart) {
                self.send_cancel();
            }
            return;
        }
        install.phase = match progress.phase {
            ProgressPhase::Installing => InstallPhase::Running,
            ProgressPhase::Cancelling => InstallPhase::Cancelling,
            ProgressPhase::Applying => InstallPhase::Applying,
        };
        if let Some(attempt) = progress.attempt {
            let attempts = install.attempts.get_or_insert(Attempts {
                registries: Vec::new(),
                total: attempt.total,
            });
            attempts.total = attempt.total;
            attempts.registries.push(attempt.registry);
        }
    }

    pub(super) fn append_log(&mut self, chunk: LogChunk) {
        let install = &self.state.install;
        if chunk.request_id != install.request_id {
            return;
        }
        let phase = install.phase;
        if matches!(
            phase,
            InstallPhase::Starting | InstallPhase::Cancelling | InstallPhase::Unconfirmed
        ) && let Some(request_id) = chunk.request_id.clone()
        {
            self.progress(InstallProgress {
                request_id,
                phase: ProgressPhase::Installing,
                attempt: None,
            });
        }
        let runs = &mut self.state.install.runs;
        if let Some(run) = runs.iter_mut().find(|run| run.job_id == chunk.job_id) {
            run.output.push_str(&chunk.text);
            bound_output(&mut run.output);
            if chunk.exit_code.is_some() {
                run.exit_code = chunk.exit_code;
            }
        } else {
            let settled = matches!(phase, InstallPhase::Failed | InstallPhase::Done);
            if !phase.pending() && !settled {
                return;
            }
            runs.push(InstallRun {
                job_id: chunk.job_id,
                command: chunk.argv.join(" "),
                cwd: chunk.cwd,
                output: chunk.text,
                exit_code: chunk.exit_code.or_else(|| settled.then_some(None)),
            });
            bound_runs(runs);
        }
    }

    pub(super) fn installed(&mut self, id: RequestId, answer: Answer<ChangeResult>, now: u64) {
        let Some(request) = &mut self.request else {
            return;
        };
        if request.id != id {
            return;
        }
        match answer {
            Ok(result) => self.settle_install(result, now),
            Err(error) => {
                request.reply_lost = true;
                self.uncertain(Uncertainty::Result, error.message);
                self.reconcile_install();
            }
        }
    }

    pub(super) fn reconcile_install(&mut self) {
        let Some(request) = &mut self.request else {
            return;
        };
        if !request.reply_lost || request.recovering {
            return;
        }
        request.recovering = true;
        self.effects
            .push(Effect::WaitForInstall(request.id.clone()));
    }

    pub(super) fn reconciled(
        &mut self,
        id: RequestId,
        answer: Answer<Option<ChangeResult>>,
        now: u64,
    ) {
        let Some(request) = &mut self.request else {
            return;
        };
        if request.id != id || !request.recovering {
            return;
        }
        request.recovering = false;
        match answer {
            Err(error) => self.uncertain(Uncertainty::Result, error.message),
            Ok(Some(result)) => self.settle_install(result, now),
            Ok(None) => {
                self.request = None;
                self.finish_analytics(false, Some("unknown_result"), None, now);
                self.state.install.phase = InstallPhase::Unknown;
                self.state.install.failure = None;
                self.settle_runs(None);
                self.hidden_notice(BackgroundOutcome::Unknown);
                self.load();
            }
        }
    }

    fn settle_install(&mut self, result: ChangeResult, now: u64) {
        let error = result.error.as_ref();
        let reason = match result.application {
            Application::Failed => error.map(|e| e.code.as_str()),
            Application::Cancelled => Some("user_cancelled"),
            _ => None,
        };
        self.finish_analytics(
            !matches!(
                result.application,
                Application::Cancelled | Application::Failed
            ),
            reason,
            result.bundle.as_deref(),
            now,
        );
        self.request = None;
        if result.application == Application::Cancelled {
            self.offer_spec_again();
            self.notice(NoticeKind::Cancelled);
            self.load();
            return;
        }
        if let Some(registries) = &result.registries {
            let total = self
                .state
                .install
                .attempts
                .as_ref()
                .map_or(0, |a| a.total)
                .max(registries.len());
            self.state.install.attempts = Some(Attempts {
                registries: registries.clone(),
                total,
            });
        }
        let package_result = result.package_result.as_ref();
        self.state.install.log_path = package_result.map(|packages| packages.log_path.clone());
        if result.application == Application::Failed {
            self.settle_runs(package_result.map(|packages| packages.exit_code));
            self.state.install.phase = InstallPhase::Failed;
            self.state.install.failure = Some(InstallFailure {
                reason: error.and_then(|e| e.diagnostic.clone()).unwrap_or_default(),
                code: error.map(|e| e.code),
                incompatible: error.map(|e| e.incompatible.clone()).unwrap_or_default(),
                kind: package_result.and_then(|packages| packages.kind),
                stage: Some(result.stage),
                enabled: result.enabled,
                failed_at: result.failed_at,
                pending_builds: result.pending_builds,
                uncertainty: None,
            });
            self.hidden_notice(BackgroundOutcome::Failed);
        } else {
            self.settle_runs(Some(0));
            let install = &mut self.state.install;
            install.phase = InstallPhase::Done;
            install.failure = None;
            install.installed = result.bundle.clone();
            install.installed_version = result.version.clone();
            install.restart_required = result.application == Application::RestartRequired;
            if result.restart_reason.is_some() {
                install.restart_reason = result.restart_reason;
            }
            install.approved_builds = result.approved_builds.clone();
            if let Some(selection) = install.subject.as_ref().and_then(|s| s.selection)
                && let Some(package) = &result.bundle
            {
                self.applied(Ok(&result), package, FailedAction::Enable);
                self.state.highlight = Some(package.clone());
                if selection {
                    self.track_toggle(package, true, false);
                }
            }
            self.hidden_notice(BackgroundOutcome::Done);
        }
        self.load();
    }

    fn settle_runs(&mut self, code: Option<i32>) {
        for run in &mut self.state.install.runs {
            if run.exit_code.is_none() {
                run.exit_code = Some(code);
            }
        }
    }

    pub(super) fn cancel_install(&mut self, now: u64) {
        let phase = self.state.install.phase;
        if matches!(
            phase,
            InstallPhase::Checking | InstallPhase::Failed | InstallPhase::Unknown
        ) {
            if phase == InstallPhase::Checking {
                self.finish_analytics(false, Some("user_cancelled"), None, now);
            }
            self.abort_inspect();
            self.offer_spec_again();
            return;
        }
        if !matches!(
            phase,
            InstallPhase::Starting | InstallPhase::Running | InstallPhase::Unconfirmed
        ) || self.request.as_ref().is_none_or(|request| {
            matches!(request.cancellation, Some(CancelState::InFlight { .. }))
        }) {
            return;
        }
        self.send_cancel();
    }

    fn send_cancel(&mut self) {
        let ticket = self.ticket();
        let Some(request) = &mut self.request else {
            return;
        };
        request.cancellation = Some(CancelState::InFlight {
            ticket,
            acknowledged: request.acknowledged,
        });
        self.state.install.phase = InstallPhase::Cancelling;
        self.state.install.failure = None;
        self.effects
            .push(Effect::CancelInstall(request.id.clone(), ticket));
    }

    pub(super) fn cancelled(
        &mut self,
        id: RequestId,
        ticket: Ticket,
        answer: Answer<Cancellation>,
        now: u64,
    ) {
        let Some(request) = &mut self.request else {
            return;
        };
        let Some(CancelState::InFlight {
            ticket: active,
            acknowledged,
        }) = request.cancellation
        else {
            return;
        };
        if request.id != id || active != ticket {
            return;
        }
        match answer {
            Err(error) => {
                request.cancellation =
                    (!request.acknowledged).then_some(CancelState::WaitingForStart);
                let uncertainty = if request.reply_lost {
                    Uncertainty::Result
                } else {
                    Uncertainty::Cancellation
                };
                self.uncertain(uncertainty, error.message);
            }
            Ok(Cancellation::Cancelled) => {
                self.finish_analytics(false, Some("user_cancelled"), None, now);
                self.offer_spec_again();
                self.notice(NoticeKind::Cancelled);
                self.load();
            }
            Ok(Cancellation::TooLate) => {
                request.acknowledged = true;
                request.cancellation = None;
                self.state.install.phase = InstallPhase::Applying;
                self.hidden_notice(BackgroundOutcome::Applying);
                self.reconcile_install();
            }
            Ok(Cancellation::NotRunning) if request.reply_lost => {
                request.cancellation = None;
                self.uncertain(Uncertainty::Result, String::new());
                self.reconcile_install();
            }
            Ok(Cancellation::NotRunning)
                if !acknowledged && self.state.install.phase != InstallPhase::Applying =>
            {
                if request.acknowledged {
                    self.send_cancel();
                } else {
                    request.cancellation = Some(CancelState::WaitingForStart);
                    self.uncertain(Uncertainty::Acceptance, String::new());
                }
            }
            Ok(Cancellation::NotRunning) => {
                request.cancellation = None;
                self.uncertain(Uncertainty::Cancellation, String::new());
            }
        }
    }

    fn uncertain(&mut self, uncertainty: Uncertainty, reason: String) {
        if self.state.install.phase != InstallPhase::Applying {
            self.state.install.phase = InstallPhase::Unconfirmed;
        }
        self.state.install.failure = Some(InstallFailure {
            reason,
            uncertainty: Some(uncertainty),
            ..InstallFailure::default()
        });
        self.hidden_notice(BackgroundOutcome::Unconfirmed);
    }

    fn offer_spec_again(&mut self) {
        self.request = None;
        self.state.install = self.state.install.spec_again();
    }

    fn hidden_notice(&mut self, outcome: BackgroundOutcome) {
        if !self.state.install.open {
            self.notice(NoticeKind::Install(outcome));
        }
    }

    fn begin_analytics(&mut self, spec: &str, now: u64, track_click: bool) {
        if !self.analytics_enabled {
            return;
        }
        let input = sanitize_install_input(spec).to_owned();
        if track_click {
            self.track(Analytics::InstallClick {
                input: input.clone(),
            });
        }
        self.analytics_attempt = Some((input, now));
    }

    pub(super) fn finish_analytics(
        &mut self,
        success: bool,
        reason: Option<&str>,
        name: Option<&str>,
        now: u64,
    ) {
        if let Some((input, started)) = self.analytics_attempt.take() {
            self.track(Analytics::InstallResult {
                input,
                success,
                duration_ms: now.saturating_sub(started),
                error_reason: reason.map(str::to_owned),
                package: name.map(str::to_owned),
            });
        }
    }
}

fn valid_typed_registry(url: &str) -> bool {
    url.strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .is_some_and(|rest| !rest.is_empty() && !rest.chars().any(js_whitespace))
}

fn catalog_subject(
    package: String,
    target: InstallTarget,
    selection: Option<bool>,
) -> InstallSubject {
    let local = target.spec.starts_with("link:");
    InstallSubject {
        spec: target.spec,
        bundled: false,
        selection,
        save_exact: (!local).then_some(true),
        accepted: AcceptedSpec {
            kind: if local {
                SpecKind::Path
            } else {
                SpecKind::Registry
            },
            name: Some(package),
            version: Some(target.version),
            description: None,
            bundle: Some(true),
            registry: None,
            host: None,
        },
    }
}

#[cfg(test)]
mod memory_tests {
    use super::*;

    #[test]
    fn install_output_stays_within_byte_budget_on_utf8_boundaries() {
        let mut output = "é".repeat(INSTALL_RUN_OUTPUT_BYTES);
        bound_output(&mut output);
        assert!(output.len() <= INSTALL_RUN_OUTPUT_BYTES);
        assert!(output.contains("\n…\n"));
    }

    #[test]
    fn install_run_count_is_bounded() {
        let mut runs = (0..INSTALL_RUN_COUNT + 2)
            .map(|index| InstallRun {
                job_id: index.to_string(),
                command: String::new(),
                cwd: String::new(),
                output: String::new(),
                exit_code: None,
            })
            .collect::<Vec<_>>();
        bound_runs(&mut runs);
        assert_eq!(runs.len(), INSTALL_RUN_COUNT);
    }
}
