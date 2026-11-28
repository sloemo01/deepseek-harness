//! Update-installation admission and Host handoff behavior from `main.ts`.

use crate::units::u016b::DesktopMessages;
use dsh_host::{
    control::UpdateTaskAction,
    lifecycle::Generation,
    supervisor::{BackendController, HostFailure, ProcessBackend, StopError},
};
use dsh_prelude::{tokio, tracing};

/// Stable preparation causes shared by native and product update presentations.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpdatePreparationFailureKind {
    StopFailed,
    TasksChanged,
    TasksUnavailable,
    FullscreenTimeout,
}

impl UpdatePreparationFailureKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StopFailed => "stop-failed",
            Self::TasksChanged => "tasks-changed",
            Self::TasksUnavailable => "tasks-unavailable",
            Self::FullscreenTimeout => "fullscreen-timeout",
        }
    }
}

/// Localized preparation failure with separately displayed shell-owned diagnostics.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpdatePreparationError {
    pub kind: UpdatePreparationFailureKind,
    pub message: String,
    pub technical_details: Option<String>,
}

impl UpdatePreparationError {
    pub fn new(
        kind: UpdatePreparationFailureKind,
        message: impl Into<String>,
        technical_details: Option<String>,
    ) -> Self {
        Self {
            kind,
            message: message.into(),
            technical_details,
        }
    }
}

impl std::fmt::Display for UpdatePreparationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for UpdatePreparationError {}

/// A preparation failure that is not one of the four structured product causes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UpdateInstallFailure {
    Preparation(UpdatePreparationError),
    Host(String),
    BeforeStop(String),
    ControllerStop(String),
}

impl std::fmt::Display for UpdateInstallFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Preparation(error) => error.fmt(f),
            Self::Host(message) | Self::BeforeStop(message) | Self::ControllerStop(message) => {
                f.write_str(message)
            }
        }
    }
}

impl std::error::Error for UpdateInstallFailure {}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpdateInstallPreparation {
    Cancelled,
    ReadyForInstaller,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct HostInspection {
    generation: Generation,
    active: bool,
}

fn preparation(
    kind: UpdatePreparationFailureKind,
    messages: DesktopMessages,
    technical_details: Option<String>,
) -> UpdateInstallFailure {
    let message = match kind {
        UpdatePreparationFailureKind::StopFailed => messages.update_stop_failed,
        UpdatePreparationFailureKind::TasksChanged => messages.update_tasks_changed,
        UpdatePreparationFailureKind::TasksUnavailable => messages.update_tasks_unavailable,
        UpdatePreparationFailureKind::FullscreenTimeout => messages.update_fullscreen_timeout,
    };
    UpdateInstallFailure::Preparation(UpdatePreparationError::new(
        kind,
        message,
        technical_details,
    ))
}

fn host_error(error: HostFailure) -> UpdateInstallFailure {
    UpdateInstallFailure::Host(error.to_string())
}

async fn inspect_host(
    controller: &BackendController<ProcessBackend>,
    messages: DesktopMessages,
) -> Result<(HostInspection, std::sync::Arc<ProcessBackend>), UpdateInstallFailure> {
    let Some((generation, host)) = controller.host() else {
        return Err(preparation(
            UpdatePreparationFailureKind::TasksUnavailable,
            messages,
            None,
        ));
    };
    let active = host
        .process()
        .ok_or_else(|| {
            preparation(
                UpdatePreparationFailureKind::TasksUnavailable,
                messages,
                None,
            )
        })?
        .update_tasks(UpdateTaskAction::Inspect)
        .await
        .map_err(host_error)?;
    Ok((HostInspection { generation, active }, host))
}

async fn unlock(process: &dsh_host::supervisor::HostProcess) {
    if let Err(error) = process.update_tasks(UpdateTaskAction::Unlock).await {
        tracing::error!(%error, "desktop update: could not reopen Host admission");
    }
}

/// Confirm, lock admission, stop the Host cleanly, and hand off to the installer.
///
/// The callbacks are the integration seams for behavior owned outside this unit:
/// - `confirm` presents the ordinary or mandatory task confirmation;
/// - `before_stop` closes Platform storage and disposes file-drag leases;
/// - `stop_reports` bounds operation-report shutdown.
///
/// The Host-critical sequence itself is implemented here: inspect before user
/// confirmation, reject a generation change, lock before stopping, detect newly
/// started work, unlock after pre-stop failure, require acknowledged graceful
/// task teardown, and report an unclean confirmed exit as `stop-failed`.
pub async fn prepare_host_for_install<
    Confirm,
    ConfirmFuture,
    BeforeStop,
    BeforeStopFuture,
    StopReports,
    StopReportsFuture,
>(
    controller: &BackendController<ProcessBackend>,
    messages: DesktopMessages,
    confirm: Confirm,
    before_stop: BeforeStop,
    stop_reports: StopReports,
) -> Result<UpdateInstallPreparation, UpdateInstallFailure>
where
    Confirm: FnOnce(bool) -> ConfirmFuture,
    ConfirmFuture: std::future::Future<Output = bool>,
    BeforeStop: FnOnce(bool) -> BeforeStopFuture,
    BeforeStopFuture: std::future::Future<Output = Result<(), String>>,
    StopReports: FnOnce() -> StopReportsFuture,
    StopReportsFuture: std::future::Future<Output = ()>,
{
    let (inspection, host) = inspect_host(controller, messages).await?;
    let process = host.process().ok_or_else(|| {
        preparation(
            UpdatePreparationFailureKind::TasksUnavailable,
            messages,
            None,
        )
    })?;
    if !confirm(inspection.active).await {
        return Ok(UpdateInstallPreparation::Cancelled);
    }
    if controller
        .host()
        .is_none_or(|(generation, _)| generation != inspection.generation)
    {
        return Err(preparation(
            UpdatePreparationFailureKind::TasksUnavailable,
            messages,
            None,
        ));
    }

    let mut host_stopped = false;
    let outcome = async {
        let still_active = process
            .update_tasks(UpdateTaskAction::Lock)
            .await
            .map_err(host_error)?;
        if still_active && !inspection.active {
            return Err(preparation(
                UpdatePreparationFailureKind::TasksChanged,
                messages,
                None,
            ));
        }
        before_stop(still_active)
            .await
            .map_err(UpdateInstallFailure::BeforeStop)?;

        let (stop, reports) = tokio::join!(process.stop(true), stop_reports());
        reports;
        match stop {
            Ok(()) => {
                host_stopped = true;
            }
            Err(StopError::Unclean(details)) => {
                host_stopped = true;
                controller
                    .stop()
                    .await
                    .map_err(|error| UpdateInstallFailure::ControllerStop(error.to_string()))?;
                return Err(preparation(
                    UpdatePreparationFailureKind::StopFailed,
                    messages,
                    Some(details),
                ));
            }
            Err(StopError::Unconfirmed) => {
                return Err(UpdateInstallFailure::Host(
                    StopError::Unconfirmed.to_string(),
                ));
            }
        }
        controller
            .stop()
            .await
            .map_err(|error| UpdateInstallFailure::ControllerStop(error.to_string()))?;
        Ok(())
    }
    .await;

    if let Err(error) = outcome {
        if !host_stopped {
            unlock(process).await;
        }
        return Err(error);
    }
    Ok(UpdateInstallPreparation::ReadyForInstaller)
}

/// Whether an installer failure after a confirmed clean stop may start a
/// replacement Host. A non-graceful or unconfirmed exit never receives this
/// approval until the process state is explicit again.
pub fn replacement_host_allowed(update_stopped_host: bool, quitting: bool) -> bool {
    update_stopped_host && !quitting
}

/// Installer failure re-enables file drag and operation-report collection only
/// while the shell continues running.
pub fn restore_after_install_failure(quitting: bool) -> (bool, bool) {
    (!quitting, !quitting)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u016b::EN;

    #[test]
    fn preparation_kinds_use_stable_wire_names_and_localized_messages() {
        assert_eq!(
            UpdatePreparationFailureKind::StopFailed.as_str(),
            "stop-failed"
        );
        assert_eq!(
            UpdatePreparationFailureKind::TasksChanged.as_str(),
            "tasks-changed"
        );
        assert_eq!(
            UpdatePreparationFailureKind::TasksUnavailable.as_str(),
            "tasks-unavailable"
        );
        assert_eq!(
            UpdatePreparationFailureKind::FullscreenTimeout.as_str(),
            "fullscreen-timeout"
        );
        let error = preparation(
            UpdatePreparationFailureKind::TasksChanged,
            EN,
            Some("details".into()),
        );
        let UpdateInstallFailure::Preparation(error) = error else {
            panic!("expected preparation failure")
        };
        assert_eq!(error.message, EN.update_tasks_changed);
        assert_eq!(error.technical_details.as_deref(), Some("details"));
    }

    #[test]
    fn replacement_and_restore_decisions_require_a_running_shell() {
        assert!(replacement_host_allowed(true, false));
        assert!(!replacement_host_allowed(false, false));
        assert!(!replacement_host_allowed(true, true));
        assert_eq!(restore_after_install_failure(false), (true, true));
        assert_eq!(restore_after_install_failure(true), (false, false));
    }
}
