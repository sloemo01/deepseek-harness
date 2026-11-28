//! Semantic content for the Web-localized optional Desktop status indicator.

use regex::Regex;
use std::sync::OnceLock;

use super::types::{
    DesktopMessages, DesktopUpdateDownloadFailure, DesktopUpdateFailureKind,
    DesktopUpdateOperation, DesktopUpdatePhase, DesktopUpdatePreparationFailureKind,
    DesktopUpdatePresentation, DesktopUpdateState,
};

fn network_failure() -> &'static Regex {
    static NETWORK: OnceLock<Regex> = OnceLock::new();
    NETWORK.get_or_init(|| {
        Regex::new(r"\b(?:ERR_CONNECTION_CLOSED|ERR_CONNECTION_RESET|ERR_INTERNET_DISCONNECTED|ERR_NAME_NOT_RESOLVED|ETIMEDOUT)\b").unwrap()
    })
}

/// Classify one updater failure for both native and Web-localized summaries.
pub fn desktop_update_failure_kind(state: &DesktopUpdateState) -> DesktopUpdateFailureKind {
    if state.failed_operation == Some(DesktopUpdateOperation::Configuration) {
        return DesktopUpdateFailureKind::Configuration;
    }
    if state.failed_operation == Some(DesktopUpdateOperation::Install) {
        if let Some(preparation) = state.preparation_failure {
            return match preparation {
                DesktopUpdatePreparationFailureKind::StopFailed => {
                    DesktopUpdateFailureKind::StopFailed
                }
                DesktopUpdatePreparationFailureKind::TasksChanged => {
                    DesktopUpdateFailureKind::TasksChanged
                }
                DesktopUpdatePreparationFailureKind::TasksUnavailable => {
                    DesktopUpdateFailureKind::TasksUnavailable
                }
                DesktopUpdatePreparationFailureKind::FullscreenTimeout => {
                    DesktopUpdateFailureKind::FullscreenTimeout
                }
            };
        }
    }
    if state.failed_operation == Some(DesktopUpdateOperation::Download) {
        if let Some(download) = state.download_failure {
            return match download {
                DesktopUpdateDownloadFailure::Space => DesktopUpdateFailureKind::DownloadSpace,
                DesktopUpdateDownloadFailure::Permission => {
                    DesktopUpdateFailureKind::DownloadPermission
                }
                DesktopUpdateDownloadFailure::Busy => DesktopUpdateFailureKind::DownloadBusy,
            };
        }
    }
    let operation = state
        .failed_operation
        .unwrap_or(DesktopUpdateOperation::Install);
    let network = network_failure().is_match(state.message.as_deref().unwrap_or(""));
    match (operation, network) {
        (DesktopUpdateOperation::Check, true) => DesktopUpdateFailureKind::CheckNetwork,
        (DesktopUpdateOperation::Check, false) => DesktopUpdateFailureKind::Check,
        (DesktopUpdateOperation::Download, true) => DesktopUpdateFailureKind::DownloadNetwork,
        (DesktopUpdateOperation::Download, false) => DesktopUpdateFailureKind::Download,
        (DesktopUpdateOperation::Install, true) => DesktopUpdateFailureKind::InstallNetwork,
        (DesktopUpdateOperation::Install, false) => DesktopUpdateFailureKind::Install,
        // The operation guard above returns first; this arm is exhaustive for typed callers.
        (DesktopUpdateOperation::Configuration, _) => DesktopUpdateFailureKind::Configuration,
    }
}

/// Select user-facing error copy independently of raw updater diagnostics.
pub fn desktop_update_error_summary<'a>(
    state: &DesktopUpdateState,
    messages: &'a DesktopMessages,
) -> &'a str {
    match desktop_update_failure_kind(state) {
        DesktopUpdateFailureKind::Configuration => &messages.update_configuration_failed,
        DesktopUpdateFailureKind::Check => &messages.update_check_failed,
        DesktopUpdateFailureKind::CheckNetwork => &messages.update_check_network_failed,
        DesktopUpdateFailureKind::Download => &messages.update_download_failed,
        DesktopUpdateFailureKind::DownloadSpace => &messages.update_download_space_failed,
        DesktopUpdateFailureKind::DownloadPermission => &messages.update_download_permission_failed,
        DesktopUpdateFailureKind::DownloadBusy => &messages.update_download_busy_failed,
        DesktopUpdateFailureKind::DownloadNetwork => &messages.update_download_network_failed,
        DesktopUpdateFailureKind::Install => &messages.update_install_failed,
        DesktopUpdateFailureKind::InstallNetwork => &messages.update_install_network_failed,
        DesktopUpdateFailureKind::StopFailed => &messages.update_stop_failed,
        DesktopUpdateFailureKind::TasksChanged => &messages.update_tasks_changed,
        DesktopUpdateFailureKind::TasksUnavailable => &messages.update_tasks_unavailable,
        DesktopUpdateFailureKind::FullscreenTimeout => &messages.update_fullscreen_timeout,
    }
}

/// Project main-process updater state into semantic status without diagnostics.
pub fn present_desktop_update(state: &DesktopUpdateState) -> DesktopUpdatePresentation {
    DesktopUpdatePresentation {
        phase: state.phase,
        version: state.version.clone(),
        percent: state.percent.map(f64::floor).map(|value| value as i64),
        failure: (state.phase == DesktopUpdatePhase::Error)
            .then(|| desktop_update_failure_kind(state)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_network_and_typed_failures() {
        let mut state = DesktopUpdateState {
            phase: DesktopUpdatePhase::Error,
            failed_operation: Some(DesktopUpdateOperation::Check),
            message: Some("x ERR_NAME_NOT_RESOLVED y".into()),
            ..Default::default()
        };
        assert_eq!(
            desktop_update_failure_kind(&state),
            DesktopUpdateFailureKind::CheckNetwork
        );
        state.failed_operation = Some(DesktopUpdateOperation::Download);
        state.download_failure = Some(DesktopUpdateDownloadFailure::Permission);
        assert_eq!(
            desktop_update_failure_kind(&state),
            DesktopUpdateFailureKind::DownloadPermission
        );
        state.percent = Some(91.9);
        assert_eq!(present_desktop_update(&state).percent, Some(91));
    }
}
