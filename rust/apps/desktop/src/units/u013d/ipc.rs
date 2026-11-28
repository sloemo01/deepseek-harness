//! Typed shell operations and private Desktop IPC contracts.

use dsh_prelude::{
    anyhow::{Result, bail},
    serde::{Deserialize, Serialize},
};

/// IPC channel names kept private to the desktop application bundle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DesktopIpc {
    pub file_save: &'static str,
    pub clipboard_image_read: &'static str,
    pub shortcuts_input: &'static str,
    pub shortcuts_close_window: &'static str,
    pub shortcuts_get: &'static str,
    pub shortcuts_edit: &'static str,
    pub shortcuts_changed: &'static str,
    pub shortcuts_recording: &'static str,
    pub boot: &'static str,
    pub enter_workspace: &'static str,
    pub onboarding_active: &'static str,
    pub onboarding_api_key: &'static str,
    pub boot_failed: &'static str,
    pub browser_acquire: &'static str,
    pub browser_release: &'static str,
    pub browser_open_requested: &'static str,
    pub directory_pick: &'static str,
    pub file_drag_prepare: &'static str,
    pub file_drag_cancel: &'static str,
    pub file_drag_start: &'static str,
    pub file_drag_release: &'static str,
    pub device_info: &'static str,
    pub locale_bootstrap: &'static str,
    pub locale_changed: &'static str,
    pub updates_channel_get: &'static str,
    pub updates_channel_set: &'static str,
    pub updates_channel_changed: &'static str,
    pub updates_status: &'static str,
    pub updates_open: &'static str,
    pub updates_presentation: &'static str,
    pub native_theme_set: &'static str,
    pub window_fullscreen: &'static str,
    pub windows_appearance: &'static str,
    pub windows_menu: &'static str,
}

pub const DESKTOP_IPC: DesktopIpc = DesktopIpc {
    file_save: "dsh-desktop:file-save",
    clipboard_image_read: "dsh-desktop:clipboard-image-read",
    shortcuts_input: "dsh-desktop:shortcuts-input",
    shortcuts_close_window: "dsh-desktop:shortcuts-close-window",
    shortcuts_get: "dsh-desktop:shortcuts-get",
    shortcuts_edit: "dsh-desktop:shortcuts-edit",
    shortcuts_changed: "dsh-desktop:shortcuts-changed",
    shortcuts_recording: "dsh-desktop:shortcuts-recording",
    boot: "dsh-desktop:boot",
    enter_workspace: "dsh-desktop:enter-workspace",
    onboarding_active: "dsh-desktop:onboarding-active",
    onboarding_api_key: "dsh-desktop:onboarding-api-key",
    boot_failed: "dsh-desktop:boot-failed",
    browser_acquire: "dsh-desktop:browser-acquire",
    browser_release: "dsh-desktop:browser-release",
    browser_open_requested: "dsh-desktop:browser-open-requested",
    directory_pick: "dsh-desktop:directory-pick",
    file_drag_prepare: "dsh-desktop:file-drag-prepare",
    file_drag_cancel: "dsh-desktop:file-drag-cancel",
    file_drag_start: "dsh-desktop:file-drag-start",
    file_drag_release: "dsh-desktop:file-drag-release",
    device_info: "dsh-desktop:device-info",
    locale_bootstrap: "dsh-desktop:locale-bootstrap",
    locale_changed: "dsh-desktop:locale-changed",
    updates_channel_get: "dsh-desktop:updates-channel-get",
    updates_channel_set: "dsh-desktop:updates-channel-set",
    updates_channel_changed: "dsh-desktop:updates-channel-changed",
    updates_status: "dsh-desktop:updates-status",
    updates_open: "dsh-desktop:updates-open",
    updates_presentation: "dsh-desktop:updates-presentation",
    native_theme_set: "dsh-desktop:native-theme-set",
    window_fullscreen: "dsh-desktop:window-fullscreen",
    windows_appearance: "dsh-desktop:windows-appearance",
    windows_menu: "dsh-desktop:windows-menu",
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DesktopUpdatePreparationFailureKind {
    StopFailed,
    TasksChanged,
    TasksUnavailable,
    FullscreenTimeout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DesktopUpdatePhase {
    Idle,
    Checking,
    Available,
    Downloading,
    Verifying,
    Installing,
    Ready,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DesktopUpdateFailedOperation {
    Check,
    Download,
    Install,
    Configuration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DesktopUpdateDownloadFailure {
    Space,
    Permission,
    Busy,
}

/// Desktop release update state rendered by desktop-owned UI.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopUpdateState {
    pub phase: DesktopUpdatePhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub technical_details: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failed_operation: Option<DesktopUpdateFailedOperation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preparation_failure: Option<DesktopUpdatePreparationFailureKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub download_failure: Option<DesktopUpdateDownloadFailure>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DesktopUpdateFailureKind {
    Configuration,
    Check,
    CheckNetwork,
    Download,
    DownloadNetwork,
    DownloadSpace,
    DownloadPermission,
    DownloadBusy,
    Install,
    InstallNetwork,
    StopFailed,
    TasksChanged,
    TasksUnavailable,
    FullscreenTimeout,
}

/// Semantic status content; actions open main-process confirmation dialogs only.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopUpdatePresentation {
    pub phase: DesktopUpdatePhase,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub percent: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<DesktopUpdateFailureKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configuration_error: Option<String>,
}

/// Scheme of Desktop-owned application documents.
pub const SCHEME: &str = "dsh-app";

/// Reject IPC outside the allowed Desktop document origins. `sender_frame_url`
/// is `None` when the native host cannot attribute the call to a top-level frame.
pub fn assert_desktop_sender(sender_frame_url: Option<&str>, hostnames: &[&str]) -> Result<()> {
    let Some(frame_url) = sender_frame_url else {
        bail!("dsh desktop: rejected IPC without a sender frame");
    };
    let url = url::Url::parse(frame_url).map_err(|_| {
        dsh_prelude::anyhow::anyhow!("dsh desktop: rejected IPC from an unowned renderer")
    })?;
    if url.scheme() != SCHEME
        || !hostnames
            .iter()
            .any(|hostname| Some(*hostname) == url.host_str())
    {
        bail!("dsh desktop: rejected IPC from an unowned renderer");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_owned_document_sender() {
        assert!(assert_desktop_sender(Some("dsh-app://app/index.html"), &["app"]).is_ok());
        assert!(
            assert_desktop_sender(None, &["app"])
                .unwrap_err()
                .to_string()
                .contains("without a sender frame")
        );
        assert!(assert_desktop_sender(Some("https://app/"), &["app"]).is_err());
        assert!(assert_desktop_sender(Some("dsh-app://evil/"), &["app"]).is_err());
    }
}
