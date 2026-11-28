//! Pure Desktop update indicator and badge behavior (`DesktopUpdateIndicator.tsx`).

use dsh_ui_prelude::Locale;

use crate::units::u158a::types::{
    DesktopChannelError, DesktopUpdateFailureKind, DesktopUpdatePhase, DesktopUpdatePresentation,
    DesktopUpdateView,
};
use crate::units::u158c::{ShellConnectionState, copy, copy_with, number_text};

/// Localized label/detail pair carried by both sidebar presentations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateCopy {
    pub label: String,
    pub detail: String,
}

fn configuration_key(error: DesktopChannelError) -> &'static str {
    match error {
        DesktopChannelError::Read => "desktop.update.configuration.read",
        DesktopChannelError::Format => "desktop.update.configuration.format",
        DesktopChannelError::Channel => "desktop.update.configuration.channel",
        DesktopChannelError::Cleanup => "desktop.update.configuration.cleanup",
    }
}

fn failure_key(failure: DesktopUpdateFailureKind) -> &'static str {
    match failure {
        DesktopUpdateFailureKind::Configuration => "desktop.update.configurationFailed",
        DesktopUpdateFailureKind::Check => "desktop.update.checkFailed",
        DesktopUpdateFailureKind::CheckNetwork => "desktop.update.checkNetworkFailed",
        DesktopUpdateFailureKind::Download => "desktop.update.downloadFailed",
        DesktopUpdateFailureKind::DownloadSpace => "desktop.update.downloadSpaceFailed",
        DesktopUpdateFailureKind::DownloadPermission => "desktop.update.downloadPermissionFailed",
        DesktopUpdateFailureKind::DownloadBusy => "desktop.update.downloadBusyFailed",
        DesktopUpdateFailureKind::DownloadNetwork => "desktop.update.downloadNetworkFailed",
        DesktopUpdateFailureKind::Install => "desktop.update.installFailed",
        DesktopUpdateFailureKind::InstallNetwork => "desktop.update.installNetworkFailed",
        DesktopUpdateFailureKind::StopFailed => "desktop.update.stopFailed",
        DesktopUpdateFailureKind::TasksChanged => "desktop.update.tasksChanged",
        DesktopUpdateFailureKind::TasksUnavailable => "desktop.update.tasksUnavailable",
        DesktopUpdateFailureKind::FullscreenTimeout => "desktop.update.fullscreenTimeout",
    }
}

fn percent_text(percent: Option<f64>) -> String {
    number_text(percent.unwrap_or(0.0))
}

/// Exact `updateCopy` projection.
pub fn update_copy(state: &DesktopUpdatePresentation, locale: Locale) -> UpdateCopy {
    if let Some(configuration_error) = state.configuration_error {
        return UpdateCopy {
            label: copy(locale, "desktop.channel.unavailable"),
            detail: copy(locale, configuration_key(configuration_error)),
        };
    }
    let label = match state.phase {
        DesktopUpdatePhase::Idle => String::new(),
        DesktopUpdatePhase::Checking => copy(locale, "desktop.update.checking"),
        DesktopUpdatePhase::Available => copy(locale, "desktop.update.available"),
        DesktopUpdatePhase::Downloading => copy_with(
            locale,
            "desktop.update.progress",
            &[("percent", percent_text(state.percent))],
        ),
        DesktopUpdatePhase::Verifying => copy(locale, "desktop.update.verifying"),
        DesktopUpdatePhase::Installing => copy(locale, "desktop.update.installing"),
        DesktopUpdatePhase::Ready => copy(locale, "desktop.update.ready"),
        DesktopUpdatePhase::Error => copy(locale, "desktop.update.retry"),
    };
    if matches!(
        state.phase,
        DesktopUpdatePhase::Checking
            | DesktopUpdatePhase::Verifying
            | DesktopUpdatePhase::Installing
    ) {
        return UpdateCopy {
            detail: state.version.clone().unwrap_or_else(|| label.clone()),
            label,
        };
    }
    if state.phase == DesktopUpdatePhase::Error {
        let failure = state.failure.unwrap_or(DesktopUpdateFailureKind::Install);
        return UpdateCopy {
            label,
            detail: copy(locale, failure_key(failure)),
        };
    }
    if state.phase == DesktopUpdatePhase::Downloading {
        if let Some(version) = &state.version {
            return UpdateCopy {
                label,
                detail: copy_with(
                    locale,
                    "desktop.update.downloadDetail",
                    [
                        ("percent", percent_text(state.percent)),
                        ("version", version.clone()),
                    ]
                    .as_slice(),
                ),
            };
        }
    }
    UpdateCopy {
        detail: match &state.version {
            None => label.clone(),
            Some(version) => copy_with(
                locale,
                "desktop.update.versionDetail",
                [("label", label.clone()), ("version", version.clone())].as_slice(),
            ),
        },
        label,
    }
}

/// Render-neutral view model of the wide sidebar indicator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopUpdateIndicatorModel {
    pub label: String,
    pub tooltip: String,
    pub error: bool,
    pub busy: bool,
    pub disabled: bool,
    /// Whether the label uses tabular right-aligned progress geometry.
    pub progress: bool,
}

/// Exact visibility, disabled and copy priority behavior of `DesktopUpdateIndicator`.
pub fn desktop_update_indicator_model(
    wide: bool,
    hidden: bool,
    view: &DesktopUpdateView,
    locale: Locale,
) -> Option<DesktopUpdateIndicatorModel> {
    let state = view.presentation.as_ref();
    if !wide
        || hidden
        || (!view.failed
            && (state.is_none()
                || (state.is_some_and(|state| {
                    state.phase == DesktopUpdatePhase::Idle && state.configuration_error.is_none()
                }))))
    {
        return None;
    }
    let retry_label = copy(locale, "desktop.update.retry");
    let copy = state.map_or_else(
        || UpdateCopy {
            label: retry_label.clone(),
            detail: retry_label.clone(),
        },
        |state| update_copy(state, locale),
    );
    let label = if view.failed {
        retry_label.clone()
    } else {
        copy.label
    };
    let error = view.failed
        || state.is_some_and(|state| {
            state.phase == DesktopUpdatePhase::Error || state.configuration_error.is_some()
        });
    let busy = view.opening
        || state.is_some_and(|state| {
            state.configuration_error.is_none()
                && matches!(
                    state.phase,
                    DesktopUpdatePhase::Checking
                        | DesktopUpdatePhase::Downloading
                        | DesktopUpdatePhase::Verifying
                        | DesktopUpdatePhase::Installing
                )
        });
    let disabled = view.opening
        || (busy && state.map(|state| state.phase) != Some(DesktopUpdatePhase::Downloading));
    Some(DesktopUpdateIndicatorModel {
        tooltip: if view.failed {
            retry_label
        } else {
            copy.detail
        },
        progress: !error && state.map(|state| state.phase) == Some(DesktopUpdatePhase::Downloading),
        label,
        error,
        busy,
        disabled,
    })
}

/// Render-neutral view model of the collapsed-sidebar badge dot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopUpdateBadgeModel {
    pub label: String,
    pub tooltip: String,
}

/// Exact `DesktopUpdateBadge` visibility and copy behavior.
pub fn desktop_update_badge_model(
    connection: Option<ShellConnectionState>,
    view: &DesktopUpdateView,
    locale: Locale,
) -> Option<DesktopUpdateBadgeModel> {
    let state = view.presentation.as_ref();
    let suppressed_by_connection = matches!(
        connection,
        Some(ShellConnectionState::Disconnected | ShellConnectionState::Connecting)
    ) && state.map(|state| state.phase)
        != Some(DesktopUpdatePhase::Installing);
    if suppressed_by_connection
        || (!view.failed
            && (state.is_none()
                || (state.is_some_and(|state| {
                    state.phase == DesktopUpdatePhase::Idle && state.configuration_error.is_none()
                }))))
    {
        return None;
    }
    let retry_label = copy(locale, "desktop.update.retry");
    let copy = state.map_or_else(
        || UpdateCopy {
            label: retry_label.clone(),
            detail: retry_label.clone(),
        },
        |state| update_copy(state, locale),
    );
    let label = if view.failed {
        retry_label.clone()
    } else {
        copy.label
    };
    Some(DesktopUpdateBadgeModel {
        tooltip: if view.failed {
            label.clone()
        } else {
            copy.detail
        },
        label,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn presentation(phase: DesktopUpdatePhase) -> DesktopUpdatePresentation {
        DesktopUpdatePresentation {
            phase,
            version: None,
            percent: None,
            failure: None,
            configuration_error: None,
        }
    }

    #[test]
    fn update_copy_matches_error_and_download_rules() {
        let mut state = presentation(DesktopUpdatePhase::Downloading);
        state.percent = Some(42.0);
        state.version = Some("2026.1".into());
        let copy = update_copy(&state, Locale::En);
        assert_eq!(copy.label, "42%");
        assert_eq!(
            copy.detail,
            "Downloading update: 42%\nTarget version: 2026.1"
        );

        let mut error = presentation(DesktopUpdatePhase::Error);
        error.failure = Some(DesktopUpdateFailureKind::DownloadNetwork);
        let copy = update_copy(&error, Locale::En);
        assert_eq!(copy.label, "Retry update");
        assert_eq!(
            copy.detail,
            "Could not download the update. Check your connection and try again."
        );

        let mut checking = presentation(DesktopUpdatePhase::Checking);
        checking.version = Some("2026.2".into());
        assert_eq!(update_copy(&checking, Locale::En).detail, "2026.2");
    }

    #[test]
    fn indicator_and_badging_visibility_follow_connection_priority() {
        let mut view = DesktopUpdateView {
            presentation: Some(presentation(DesktopUpdatePhase::Downloading)),
            failed: false,
            opening: false,
        };
        view.presentation.as_mut().unwrap().percent = Some(7.0);
        let model = desktop_update_indicator_model(true, false, &view, Locale::En).unwrap();
        assert_eq!(model.label, "7%");
        assert!(model.progress);
        assert!(!model.disabled);

        assert!(
            desktop_update_badge_model(Some(ShellConnectionState::Connecting), &view, Locale::En)
                .is_none()
        );
        view.presentation = Some(presentation(DesktopUpdatePhase::Installing));
        assert!(
            desktop_update_badge_model(Some(ShellConnectionState::Connecting), &view, Locale::En)
                .is_some()
        );

        assert!(desktop_update_indicator_model(false, false, &view, Locale::En).is_none());
        assert!(desktop_update_indicator_model(true, true, &view, Locale::En).is_none());
    }

    #[test]
    fn configuration_error_overrides_phase_copy_and_disables_open() {
        let mut state = presentation(DesktopUpdatePhase::Checking);
        state.configuration_error = Some(DesktopChannelError::Format);
        let view = DesktopUpdateView {
            presentation: Some(state),
            failed: false,
            opening: false,
        };
        let model = desktop_update_indicator_model(true, false, &view, Locale::En).unwrap();
        assert_eq!(model.label, "Configuration unavailable");
        assert_eq!(model.tooltip, "Updates paused: invalid settings file");
        assert!(model.error);
        assert!(!model.busy);
        assert!(!model.disabled);
    }
}
