//! Conversions from the manager's wire-shaped state (`u153b`) into the
//! Versions/Update presentation types (`u153c`), so the page composes the
//! shared `render_section`/`render_dialog` exactly as the oracle composes
//! `<VersionSection>` and `<UpdateDialog>`.

use super::super::u153b::{
    protocol::{self, VersionList},
    state::{UpdatePhase, UpdateSource, UpdateState, VersionCheck},
};
use super::super::u153c::versions::{
    self, Application, Attempt, Change, Check, Incompatible, Listed, Phase, Problem, ResultStep,
    Source, Step, Update, UpdateResult, Version,
};

fn convert_problem(problem: &str) -> Problem {
    match problem {
        "network" => Problem::Network,
        "not-found" => Problem::NotFound,
        "not-updatable" => Problem::NotUpdatable,
        _ => Problem::Unknown,
    }
}

fn convert_incompatible(incompatible: &protocol::IncompatiblePlugin) -> Incompatible {
    Incompatible {
        version: incompatible.version.clone(),
        runtime_version: incompatible.runtime_version.clone(),
        requirements: incompatible.requirements.clone(),
    }
}

fn convert_version(version: &protocol::PluginVersion) -> Version {
    Version {
        version: version.version.clone(),
        published_day: version.published_at.clone(),
        tags: version.tags.clone(),
        prerelease: version.prerelease,
        deprecated: version.deprecated.clone(),
        bundle: version.bundle,
        incompatible: version.incompatible.as_ref().map(convert_incompatible),
    }
}

/// The package's version check as the shared Versions section reads it.
pub fn convert_check(check: &VersionCheck) -> Check {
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
                    attempts: attempts
                        .iter()
                        .map(|attempt| Attempt {
                            registry: attempt.registry.clone(),
                            problem: attempt.problem.as_deref().map(convert_problem),
                            reason: attempt.reason.clone(),
                        })
                        .collect(),
                    versions: list_versions.iter().map(convert_version).collect(),
                    omitted: *omitted,
                },
                // `checked_at` is milliseconds; the shared section formats
                // the local time itself at integration.
                local_time: checked_at.to_string(),
            },
            VersionList::Refused {
                problem,
                reason,
                attempts,
            } => Check::Refused {
                problem: convert_problem(problem),
                reason: reason.clone(),
                attempts: attempts
                    .iter()
                    .map(|attempt| Attempt {
                        registry: attempt.registry.clone(),
                        problem: attempt.problem.as_deref().map(convert_problem),
                        reason: attempt.reason.clone(),
                    })
                    .collect(),
            },
        },
    }
}

fn convert_application(application: protocol::Application) -> Application {
    match application {
        protocol::Application::Applied => Application::Applied,
        protocol::Application::RestartRequired => Application::RestartRequired,
        protocol::Application::Overridden => Application::Overridden,
        protocol::Application::Failed => Application::Failed,
        protocol::Application::Cancelled => Application::Cancelled,
    }
}

fn convert_restart_reason(reason: Option<protocol::RestartReason>) -> Option<String> {
    reason.map(|reason| {
        match reason {
            protocol::RestartReason::NoHmr => "no-hmr",
            protocol::RestartReason::PackageMoved => "package-moved",
            protocol::RestartReason::HostModule => "host-module",
            protocol::RestartReason::UnmanagedPlugin => "unmanaged-plugin",
            protocol::RestartReason::ModuleComparison => "module-comparison",
        }
        .to_owned()
    })
}

fn convert_change(change: &protocol::ChangeResult) -> Change {
    Change {
        application: convert_application(change.application),
        error: change
            .error
            .as_ref()
            .map(|error| versions::ManagementError {
                code: error.code.as_str().to_owned(),
                fields: error
                    .diagnostic
                    .iter()
                    .map(|diagnostic| ("diagnostic".to_owned(), diagnostic.clone()))
                    .collect(),
            }),
        output: change
            .package_result
            .as_ref()
            .map(|result| result.output.clone()),
        restart_reason: convert_restart_reason(change.restart_reason),
    }
}

fn convert_step(step: protocol::UpdateStep) -> Step {
    match step {
        protocol::UpdateStep::Checking => Step::Checking,
        protocol::UpdateStep::Removing => Step::Removing,
        protocol::UpdateStep::Installing => Step::Installing,
        protocol::UpdateStep::Restoring => Step::Restoring,
    }
}

fn convert_result_step(step: protocol::UpdateResultStep) -> ResultStep {
    match step {
        protocol::UpdateResultStep::Check => ResultStep::Check,
        protocol::UpdateResultStep::Remove => ResultStep::Remove,
        protocol::UpdateResultStep::Install => ResultStep::Install,
    }
}

/// The update dialog's state as the shared update presentation reads it.
pub fn convert_update(update: &UpdateState) -> Update {
    Update {
        from: update.from.clone(),
        to: update.to.clone(),
        source: match &update.source {
            UpdateSource::Registry(registry) => Source::Registry(registry.clone()),
            UpdateSource::Git { spec } => Source::Git(spec.clone()),
        },
        phase: match &update.phase {
            UpdatePhase::Confirm => Phase::Confirm,
            UpdatePhase::Running(_) => Phase::Running,
            UpdatePhase::Done(answer) => Phase::Done(match answer {
                Ok(result) => Ok(UpdateResult {
                    step: convert_result_step(result.step),
                    result: convert_change(&result.result),
                    restore: result.restore.as_ref().map(convert_change),
                }),
                Err(transport) => Err(transport.message.clone()),
            }),
        },
        announced: update.steps.iter().copied().map(convert_step).collect(),
        output_open: update.output_open,
    }
}
