//! Adapters between the manager's exact wire-shaped state and the completed
//! native Versions/Update presentation in sibling unit `u153c`.
//!
//! The sibling presentation deliberately uses view-local structs; this module is
//! the single lossless boundary where Host-shaped values become that view data.

use std::rc::Rc;

use dsh_prelude::chrono::{DateTime, Local};
use dsh_ui_prelude::Locale;

use crate::units::{
    u153b::{
        presentation::registry_text,
        protocol::{
            Application, ChangeResult, FailureKind, PluginVersion, RegistryAttempt,
            UpdateResultStep, UpdateStep as WireStep, VersionList,
        },
        state::{UpdateSource as ManagerSource, UpdateState, VersionCheck},
    },
    u153c::versions::{
        self, Attempt, Check, Incompatible, Listed, ManagementError, Phase, Problem, ResultStep,
        Source, Step, Update, UpdateResult, Version,
    },
    u159a::{NoCommon, PluginManagerCopy},
};

fn tr(locale: Locale, key: &str, params: &[(&str, &str)]) -> String {
    PluginManagerCopy::new(locale).t_key(key, Some(params), &NoCommon)
}

/// Locale facade expected by the completed version presentation.
#[derive(Clone, Copy)]
pub struct VersionCopy {
    pub locale: Locale,
}

impl versions::CopyContext for VersionCopy {
    fn text(&self, key: &str, args: &[(&str, &str)]) -> String {
        tr(self.locale, key, args)
    }

    fn registry_name(&self, registry: &versions::Registry) -> String {
        registry_text(registry.as_deref(), None, &|key, args| {
            tr(self.locale, key, args)
        })
        .0
    }

    fn management_error(&self, error: Option<&ManagementError>) -> String {
        let Some(error) = error else {
            return tr(self.locale, "reasonOperationError", &[]);
        };
        // The bridge writes the wire code in kebab case; map it back to the exact management copy.
        let key = match error.code.as_str() {
            "management-required" => "reasonManagementRequired",
            "unaddressable" => "reasonUnaddressable",
            "unknown-plugin" => "reasonUnknownPlugin",
            "invalid-spec" => "reasonInvalidSpec",
            "already-installed" => "reasonAlreadyInstalled",
            "ambiguous-install" => "reasonAmbiguousInstall",
            "not-bundle" => "reasonNotBundle",
            "not-removable" => "reasonNotRemovable",
            "stop-profile" => "reasonStopProfile",
            "bundle-in-use" => "reasonBundleInUse",
            "stale-approval" => "reasonStaleApproval",
            "incompatible-version" => "reasonIncompatibleVersionUnnamed",
            "unsupported-platform" => "reasonUnsupportedPlatform",
            "unexpected-package" => "reasonUnexpectedPackage",
            "operation-error" => {
                return error
                    .fields
                    .iter()
                    .find(|(name, _)| name == "diagnostic")
                    .map(|(_, value)| value.clone())
                    .filter(|value| !value.is_empty())
                    .unwrap_or_else(|| tr(self.locale, "reasonOperationError", &[]));
            }
            _ => "reasonOperationError",
        };
        tr(self.locale, key, &[])
    }

    fn restart_notice(&self, reason: Option<&str>) -> String {
        let reason_key = match reason {
            Some("no-hmr") => Some("restartReasonNoHmr"),
            Some("package-moved") => Some("restartReasonPackageMoved"),
            Some("host-module") => Some("restartReasonHostModule"),
            Some("unmanaged-plugin") => Some("restartReasonUnmanagedPlugin"),
            Some("module-comparison") => Some("restartReasonModuleComparison"),
            _ => None,
        };
        let name = reason_key.map_or("", |key| &*tr(self.locale, key, &[]).leak());
        tr(self.locale, "restartNotice", &[("reason", name)])
            .trim_end()
            .to_owned()
    }
}

fn day(iso: &str) -> Option<String> {
    DateTime::parse_from_rfc3339(iso)
        .ok()
        .map(|time| time.with_timezone(&Local).format("%Y-%m-%d").to_string())
}

fn time(ms: u64) -> String {
    DateTime::from_timestamp_millis(ms as i64)
        .map(|time| time.with_timezone(&Local).format("%H:%M").to_string())
        .unwrap_or_default()
}

fn problem(problem: Option<&str>) -> Problem {
    match problem {
        Some("network") => Problem::Network,
        Some("not-found") => Problem::NotFound,
        Some("not-updatable") => Problem::NotUpdatable,
        _ => Problem::Unknown,
    }
}

fn attempt(attempt: &RegistryAttempt) -> Attempt {
    Attempt {
        registry: attempt.registry.clone(),
        problem: attempt.problem.as_deref().map(|p| problem(Some(p))),
        reason: attempt.reason.clone(),
    }
}

fn incompatible(value: &crate::units::u153b::protocol::IncompatiblePlugin) -> Incompatible {
    Incompatible {
        version: value.version.clone(),
        runtime_version: value.runtime_version.clone(),
        requirements: value.requirements.clone(),
    }
}

fn version(version: &PluginVersion) -> Version {
    Version {
        version: version.version.clone(),
        published_day: version.published_at.as_deref().and_then(day),
        tags: version.tags.clone(),
        prerelease: version.prerelease,
        deprecated: version.deprecated.clone(),
        bundle: version.bundle,
        incompatible: version.incompatible.as_ref().map(incompatible),
    }
}

/// Convert a manager version check into the presentation's view value.
pub fn check(check: &VersionCheck) -> Check {
    match check {
        VersionCheck::Checking => Check::Checking,
        VersionCheck::Done { list, checked_at } => match list {
            VersionList::Listed {
                installed,
                registry,
                attempts,
                versions: list_versions,
                omitted,
            } => Check::Listed {
                list: Listed {
                    installed: installed.clone(),
                    registry: registry.clone(),
                    attempts: attempts.iter().map(attempt).collect(),
                    versions: list_versions.iter().map(version).collect(),
                    omitted: *omitted,
                },
                local_time: time(*checked_at),
            },
            VersionList::Refused {
                problem: wire_problem,
                reason,
                attempts,
            } => Check::Refused {
                problem: problem(Some(wire_problem)),
                reason: reason.clone(),
                attempts: attempts.iter().map(attempt).collect(),
            },
        },
    }
}

fn step(step: WireStep) -> Step {
    match step {
        WireStep::Checking => Step::Checking,
        WireStep::Removing => Step::Removing,
        WireStep::Installing => Step::Installing,
        WireStep::Restoring => Step::Restoring,
    }
}

fn result_step(step: UpdateResultStep) -> ResultStep {
    match step {
        UpdateResultStep::Check => ResultStep::Check,
        UpdateResultStep::Remove => ResultStep::Remove,
        UpdateResultStep::Install => ResultStep::Install,
    }
}

fn restart_reason(reason: Option<crate::units::u153b::protocol::RestartReason>) -> Option<String> {
    reason.map(|reason| {
        match reason {
            crate::units::u153b::protocol::RestartReason::NoHmr => "no-hmr",
            crate::units::u153b::protocol::RestartReason::PackageMoved => "package-moved",
            crate::units::u153b::protocol::RestartReason::HostModule => "host-module",
            crate::units::u153b::protocol::RestartReason::UnmanagedPlugin => "unmanaged-plugin",
            crate::units::u153b::protocol::RestartReason::ModuleComparison => "module-comparison",
        }
        .to_owned()
    })
}

fn change(change: &ChangeResult) -> versions::Change {
    versions::Change {
        application: match change.application {
            Application::Applied => versions::Application::Applied,
            Application::RestartRequired => versions::Application::RestartRequired,
            Application::Overridden => versions::Application::Overridden,
            Application::Failed => versions::Application::Failed,
            Application::Cancelled => versions::Application::Cancelled,
        },
        error: change.error.as_ref().map(|error| ManagementError {
            code: error.code.as_str().to_owned(),
            fields: error
                .diagnostic
                .as_ref()
                .map(|diagnostic| vec![("diagnostic".to_owned(), diagnostic.clone())])
                .unwrap_or_default(),
        }),
        output: change
            .package_result
            .as_ref()
            .map(|result| result.output.clone()),
        restart_reason: restart_reason(change.restart_reason),
    }
}

/// Convert the manager update dialog state into the presentation value.
pub fn update(update: &UpdateState) -> Update {
    Update {
        from: update.from.clone(),
        to: update.to.clone(),
        source: match &update.source {
            ManagerSource::Registry(registry) => Source::Registry(registry.clone()),
            ManagerSource::Git { spec } => Source::Git(spec.clone()),
        },
        phase: match &update.phase {
            crate::units::u153b::state::UpdatePhase::Confirm => Phase::Confirm,
            crate::units::u153b::state::UpdatePhase::Running(_) => Phase::Running,
            crate::units::u153b::state::UpdatePhase::Done(answer) => Phase::Done(match answer {
                Ok(result) => Ok(UpdateResult {
                    step: result_step(result.step),
                    result: change(&result.result),
                    restore: result.restore.as_ref().map(change),
                }),
                Err(error) => Err(error.message.clone()),
            }),
        },
        announced: update.steps.iter().copied().map(step).collect(),
        output_open: update.output_open,
    }
}

/// Bridge presentation actions back to page gestures for one package.
pub fn dispatch(package: String, page: super::page_view::Dispatch) -> versions::Dispatch {
    Rc::new(move |action, window, cx| {
        use super::page_view::PageGesture;
        use crate::units::u153b::effects::Action as Manager;
        let gesture = match action {
            versions::Action::Toggle => PageGesture::VersionDisclosure {
                package: package.clone(),
                prereleases: false,
            },
            versions::Action::TogglePrereleases => PageGesture::VersionDisclosure {
                package: package.clone(),
                prereleases: true,
            },
            versions::Action::Recheck => {
                PageGesture::Manager(Manager::CheckVersions(package.clone()))
            }
            versions::Action::Update(version) => PageGesture::Manager(Manager::OpenUpdate {
                package: package.clone(),
                version,
            }),
            versions::Action::Run => PageGesture::Manager(Manager::RunUpdate),
            versions::Action::Close => PageGesture::Manager(Manager::CloseUpdate),
            versions::Action::ToggleOutput => PageGesture::Manager(Manager::ToggleUpdateOutput),
        };
        page(gesture, window, cx);
    })
}

/// Compatibility helper used by tests and integration smoke checks.
pub fn registry_problem_kind(kind: FailureKind) -> Problem {
    match kind {
        FailureKind::Network | FailureKind::Timeout => Problem::Network,
        FailureKind::NotFound => Problem::NotFound,
        _ => Problem::Unknown,
    }
}
