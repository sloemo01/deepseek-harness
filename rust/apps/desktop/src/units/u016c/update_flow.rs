//! User-facing update confirmation and failure-publication reducers from `main.ts`.

use std::collections::HashMap;

use crate::units::u016b::{
    DesktopMessages, desktop_update_ready_confirmation, format_desktop_message,
};

use super::update_prompt::{FailedOperation, UpdatePhase, UpdatePromptState};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InstallConfirmationKind {
    ActiveTasksWarning,
    ReadyInfo,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct InstallConfirmation {
    pub kind: InstallConfirmationKind,
    pub title: &'static str,
    pub message: String,
    pub detail: String,
    pub buttons: Vec<&'static str>,
    pub default_id: usize,
    pub cancel_id: usize,
}

/// Construct the ordinary downloaded-update confirmation. Active tasks replace
/// the versioned message/detail with the interruption warning, while both forms
/// retain the same default and cancel button indexes.
pub fn install_confirmation(
    messages: DesktopMessages,
    version: &str,
    platform: &str,
    active_tasks: bool,
) -> InstallConfirmation {
    let ready = desktop_update_ready_confirmation(messages, version, platform);
    if active_tasks {
        InstallConfirmation {
            kind: InstallConfirmationKind::ActiveTasksWarning,
            title: messages.update_title,
            message: messages.update_active_tasks.into(),
            detail: messages.update_active_tasks_detail.into(),
            buttons: vec![messages.update_stop_tasks, messages.update_later],
            default_id: 1,
            cancel_id: 1,
        }
    } else {
        InstallConfirmation {
            kind: InstallConfirmationKind::ReadyInfo,
            title: messages.update_title,
            message: ready.message,
            detail: ready.detail.into(),
            buttons: vec![messages.install_and_restart],
            default_id: 1,
            cancel_id: 1,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DownloadedUpdateAction {
    NotReady,
    WaitForWindowShown,
    Install,
}

/// A user-driven completed download opens installation confirmation only after
/// the hidden window is shown; quitting suppresses the handoff entirely.
pub fn downloaded_update_action(
    ready: bool,
    quitting: bool,
    window_visible: bool,
) -> DownloadedUpdateAction {
    if !ready || quitting {
        return DownloadedUpdateAction::NotReady;
    }
    if !window_visible {
        DownloadedUpdateAction::WaitForWindowShown
    } else {
        DownloadedUpdateAction::Install
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpdatePublicationInput {
    pub phase: UpdatePhase,
    pub failed_operation: Option<FailedOperation>,
    pub file_drag_stopped: bool,
    pub update_stopped_host: bool,
    pub quitting: bool,
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct UpdatePublicationEffects {
    pub reinstall_file_drag: bool,
    pub reset_operation_reports: bool,
    pub clear_installer_ownership: bool,
    pub clear_update_stopped_host: bool,
    pub restore_host: bool,
    pub show_update_failure: bool,
}

/// Publication behavior after every update-state transition. Installer failure
/// must never leave the shell believing the installer owns process exit, and a
/// confirmed clean Host stop is restarted when installation cannot proceed.
pub fn publish_update_effects(input: &UpdatePublicationInput) -> UpdatePublicationEffects {
    let mut effects = UpdatePublicationEffects::default();
    let error = input.phase == UpdatePhase::Error;
    let operation = input.failed_operation;
    if !error
        || matches!(
            operation,
            Some(FailedOperation::Check) | Some(FailedOperation::Configuration)
        )
    {
        return effects;
    }
    if operation == Some(FailedOperation::Install) && input.file_drag_stopped && !input.quitting {
        effects.reinstall_file_drag = true;
    }
    if operation == Some(FailedOperation::Install) && !input.quitting {
        effects.reset_operation_reports = true;
    }
    effects.clear_installer_ownership = true;
    effects.clear_update_stopped_host = true;
    effects.restore_host =
        operation == Some(FailedOperation::Install) && input.update_stopped_host && !input.quitting;
    effects.show_update_failure = true;
    effects
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConfigurationErrorAction {
    ReloadSettings,
    ShowSettingsFile,
    Close,
}

/// Buttons and path detail for the persistent configuration-error prompt.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConfigurationErrorPrompt {
    pub title: &'static str,
    pub message: &'static str,
    pub detail: String,
    pub buttons: [&'static str; 3],
    pub default_id: usize,
    pub cancel_id: usize,
    pub keep_open_action_index: usize,
    pub action_index: usize,
}

/// Construct the settings recovery dialog. The exact failure-specific message
/// is selected by the caller because configuration parsing is owned outside
/// this unit.
pub fn configuration_error_prompt(
    messages: DesktopMessages,
    failure_message: &'static str,
    settings_path: impl Into<String>,
) -> ConfigurationErrorPrompt {
    ConfigurationErrorPrompt {
        title: messages.update_failed_title,
        message: failure_message,
        detail: settings_path.into(),
        buttons: [
            messages.update_reload_settings,
            messages.update_show_settings_file,
            messages.update_close,
        ],
        default_id: 0,
        cancel_id: 2,
        keep_open_action_index: 1,
        action_index: 0,
    }
}

/// About-panel fallback used on Windows, where the shell presents its own
/// dimmed dialog rather than Electron's plain native fallback.
pub fn about_dialog_copy(
    messages: DesktopMessages,
    version: &str,
) -> (&'static str, &'static str, String, [&'static str; 1]) {
    let mut values = HashMap::new();
    values.insert("version", version);
    (
        messages.about_menu,
        messages.about_product,
        format_desktop_message(messages.about_version, &values),
        [messages.update_acknowledge],
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u016b::EN;

    #[test]
    fn install_confirmation_switches_warning_copy_but_not_button_indexes() {
        let ready = install_confirmation(EN, "2.0.0-beta", "win32", false);
        assert_eq!(ready.kind, InstallConfirmationKind::ReadyInfo);
        assert_eq!(ready.message, "Version 2.0.0-beta is ready to install");
        assert_eq!(ready.detail, EN.update_downloaded_detail_windows);
        assert_eq!(ready.buttons, vec![EN.install_and_restart]);
        assert_eq!((ready.default_id, ready.cancel_id), (1, 1));

        let active = install_confirmation(EN, "2.0.0", "darwin", true);
        assert_eq!(active.kind, InstallConfirmationKind::ActiveTasksWarning);
        assert_eq!(active.message, EN.update_active_tasks);
        assert_eq!(active.detail, EN.update_active_tasks_detail);
        assert_eq!(active.buttons, vec![EN.update_stop_tasks, EN.update_later]);
        assert_eq!((active.default_id, active.cancel_id), (1, 1));
    }

    #[test]
    fn hidden_window_defers_only_ready_downloads() {
        assert_eq!(
            downloaded_update_action(true, false, false),
            DownloadedUpdateAction::WaitForWindowShown
        );
        assert_eq!(
            downloaded_update_action(true, false, true),
            DownloadedUpdateAction::Install
        );
        assert_eq!(
            downloaded_update_action(false, false, true),
            DownloadedUpdateAction::NotReady
        );
        assert_eq!(
            downloaded_update_action(true, true, true),
            DownloadedUpdateAction::NotReady
        );
    }

    #[test]
    fn install_failure_restores_host_and_shell_ownership_for_a_running_shell() {
        let effects = publish_update_effects(&UpdatePublicationInput {
            phase: UpdatePhase::Error,
            failed_operation: Some(FailedOperation::Install),
            file_drag_stopped: true,
            update_stopped_host: true,
            quitting: false,
        });
        assert!(effects.reinstall_file_drag);
        assert!(effects.reset_operation_reports);
        assert!(effects.clear_installer_ownership);
        assert!(effects.clear_update_stopped_host);
        assert!(effects.restore_host);
        assert!(effects.show_update_failure);

        let quitting = publish_update_effects(&UpdatePublicationInput {
            phase: UpdatePhase::Error,
            failed_operation: Some(FailedOperation::Install),
            file_drag_stopped: true,
            update_stopped_host: true,
            quitting: true,
        });
        assert!(!quitting.reinstall_file_drag);
        assert!(!quitting.reset_operation_reports);
        assert!(!quitting.restore_host);
        assert!(quitting.show_update_failure);

        assert!(
            publish_update_effects(&UpdatePublicationInput {
                phase: UpdatePhase::Error,
                failed_operation: Some(FailedOperation::Check),
                file_drag_stopped: true,
                update_stopped_host: true,
                quitting: false,
            })
            .show_update_failure
                == false
        );
    }

    #[test]
    fn configuration_and_about_dialog_copy_are_locale_owned() {
        let prompt = configuration_error_prompt(EN, EN.update_configuration_read, "/settings.json");
        assert_eq!(prompt.message, EN.update_configuration_read);
        assert_eq!(prompt.detail, "/settings.json");
        assert_eq!(prompt.buttons[0], EN.update_reload_settings);
        assert_eq!((prompt.default_id, prompt.cancel_id), (0, 2));
        let (title, product, detail, buttons) = about_dialog_copy(EN, "1.2.3");
        assert_eq!(title, EN.about_menu);
        assert_eq!(product, EN.about_product);
        assert_eq!(detail, "Version V1.2.3");
        assert_eq!(buttons, [EN.update_acknowledge]);
    }
}
