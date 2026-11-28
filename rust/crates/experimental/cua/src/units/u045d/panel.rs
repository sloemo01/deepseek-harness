//! Platform-neutral view derivation of `client/PermissionPanel.tsx`.
//!
//! Every conditional in the TSX render tree is a pure function here; the GPUI
//! render adapter maps these view states one-to-one (pixel geometry and theme
//! tokens live in `styles`). Nothing in this module depends on a UI framework so
//! a future Leptos/WASM surface can reuse it.

use super::controller::{PermissionView, SystemPermissionState};

/// Whether the panel presents Windows guidance: a Windows observation, or no
/// observation with the provider probe confirming the Windows helper.
pub fn presents_windows(view: &PermissionView) -> bool {
    matches!(
        &view.system.value,
        Some(SystemPermissionState::Windows { .. })
    ) || (view.system.value.is_none() && view.windows_provider.value == Some(true))
}

/// System rows render their loading copy while no observation and no error exists.
pub fn system_loading(view: &PermissionView) -> bool {
    view.system.value.is_none() && view.system.error.is_none()
}

pub fn system_busy(view: &PermissionView) -> bool {
    view.changing || view.system.busy
}
pub fn applications_busy(view: &PermissionView) -> bool {
    view.changing || view.applications.busy
}

/// aria-busy for the whole settings grid.
pub fn panel_busy(view: &PermissionView) -> bool {
    view.changing || view.busy || system_loading(view)
}

/// Darwin launch application badge visibility: hidden while the system query failed.
pub fn launch_application<'a>(
    view: &'a PermissionView,
) -> Option<&'a super::controller::LaunchApplication> {
    if view.system.error.is_some() {
        return None;
    }
    match &view.system.value {
        Some(SystemPermissionState::Darwin {
            launch_application, ..
        }) => launch_application.as_ref(),
        _ => None,
    }
}

/// ConfigurationSetting status derivation for the default-preset row.
/// `preset_value` is `(default, selectedDefault)`; `preset_status` is the form status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigurationStatus {
    Loading,
    Ready,
    Unavailable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfigurationRow {
    pub status: ConfigurationStatus,
    pub loading: bool,
    pub writable: bool,
    pub configured: bool,
    pub busy: bool,
}

pub fn default_preset_row(
    preset_value: Option<(String, Option<String>)>,
    preset_status_loading: bool,
    preset_writable: bool,
    changing: bool,
) -> ConfigurationRow {
    let configured = preset_value.as_ref().is_some_and(|(default, selected)| {
        selected.clone().unwrap_or_else(|| default.clone()) == "ptc"
    });
    ConfigurationRow {
        status: if preset_value.is_some() && preset_status_loading {
            ConfigurationStatus::Ready
        } else if preset_status_loading {
            ConfigurationStatus::Loading
        } else {
            ConfigurationStatus::Ready
        },
        loading: preset_value.is_none() && preset_status_loading,
        writable: preset_writable,
        configured,
        busy: changing,
    }
}

/// ConfigurationSetting status derivation for the persistent-PTC row.
pub fn persistent_ptc_row(view: &PermissionView) -> ConfigurationRow {
    let runtime = &view.runtime;
    ConfigurationRow {
        status: if runtime.error.is_some() {
            ConfigurationStatus::Unavailable
        } else if runtime.value.is_some() {
            ConfigurationStatus::Ready
        } else {
            ConfigurationStatus::Loading
        },
        loading: runtime.value.is_none() && runtime.error.is_none(),
        writable: runtime.value.as_ref().is_some_and(|v| v.writable),
        configured: runtime.value.as_ref().is_some_and(|v| v.persistent),
        busy: view.changing || runtime.busy,
    }
}

/// Button enablement shared by both configuration rows.
pub fn configuration_button_enabled(row: &ConfigurationRow, saving: bool) -> bool {
    !(row.busy
        || saving
        || row.configured
        || !row.writable
        || row.status != ConfigurationStatus::Ready)
}

/// PermissionAction state: false requests, true/null open settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionActionKind {
    Request,
    OpenSettingsGranted,
    OpenSettingsUnknown,
}

pub fn permission_action(granted: Option<bool>) -> PermissionActionKind {
    match granted {
        Some(false) => PermissionActionKind::Request,
        Some(true) => PermissionActionKind::OpenSettingsGranted,
        None => PermissionActionKind::OpenSettingsUnknown,
    }
}

/// macOS rows report null grant state while the query failed.
pub fn mac_permission_granted(view: &PermissionView, accessibility: bool) -> Option<bool> {
    match &view.system.value {
        Some(SystemPermissionState::Darwin {
            accessibility: a,
            screen_recording,
            ..
        }) if view.system.error.is_none() => {
            Some(if accessibility { *a } else { *screen_recording })
        }
        _ => None,
    }
}

/// Windows desktop/capture status copy keys.
pub fn windows_desktop_status(session_locked: Option<bool>, uncertain: bool) -> &'static str {
    if uncertain || session_locked.is_none() {
        "unknown"
    } else if session_locked == Some(false) {
        "available"
    } else {
        "locked"
    }
}

pub fn windows_capture_status(
    session_locked: Option<bool>,
    capture_available: bool,
    uncertain: bool,
) -> &'static str {
    if uncertain || session_locked.is_none() {
        "unknown"
    } else if session_locked == Some(false) && capture_available {
        "available"
    } else {
        "unavailable"
    }
}

/// PermissionSetup modal visibility and copy key selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetupModal {
    pub open: bool,
    pub title_key: &'static str,
    pub body_key: &'static str,
}

pub fn setup_modal(view_system: &super::controller::Query<SystemPermissionState>) -> SetupModal {
    let ready = view_system.value.is_some()
        && view_system.error.is_none()
        && view_system
            .value
            .as_ref()
            .is_some_and(super::controller::system_ready);
    let open = !ready
        && (view_system.value.is_some() || (!view_system.busy && view_system.error.is_some()));
    let windows = matches!(
        &view_system.value,
        Some(SystemPermissionState::Windows { .. })
    );
    let body_key = if view_system.error.is_some() {
        "setupQueryFailed"
    } else if !windows {
        "setupBody"
    } else {
        match &view_system.value {
            Some(SystemPermissionState::Windows {
                session_locked: None,
                ..
            }) => "windowsSessionUnknown",
            Some(SystemPermissionState::Windows {
                session_locked: Some(true),
                ..
            }) => "windowsSetupBody",
            _ => "windowsCaptureUnavailable",
        }
    };
    SetupModal {
        open,
        title_key: if windows {
            "windowsSetupTitle"
        } else {
            "setupTitle"
        },
        body_key,
    }
}

/// The setup modal dismisses itself once the system reports ready and settled.
pub fn setup_auto_dismiss(view_system: &super::controller::Query<SystemPermissionState>) -> bool {
    view_system.value.is_some()
        && view_system.error.is_none()
        && !view_system.busy
        && view_system
            .value
            .as_ref()
            .is_some_and(super::controller::system_ready)
}

/// PermissionToast copy key and tone selection.
pub fn toast_copy_key(toast: &super::controller::PermissionToast) -> &'static str {
    use super::controller::PermissionToast::*;
    match toast {
        Requested { .. } => "requested",
        Opened { .. } => "opened",
        Revoked { .. } => "revoked",
        RetryAllowed { .. } => "retryAllowed",
        Failed { .. } => "failed",
    }
}

pub fn toast_is_success(toast: &super::controller::PermissionToast) -> bool {
    matches!(toast, super::controller::PermissionToast::Revoked { .. })
}

/// Theme/geometry tokens of `PermissionPanel.module.css`, preserved verbatim for the
/// GPUI render adapter. Values reference the design system aliases exactly as the CSS.
pub mod styles {
    pub const PANELS_GAP_PX: f32 = 32.0;
    pub const PANELS_FONT_SIZE_PX: f32 = 13.0;
    pub const PANEL_GAP_PX: f32 = 12.0;
    pub const CARD_BORDER_WIDTH_PX: f32 = 0.5;
    pub const CARD_BORDER_COLOR: &str = "var(--dsw-alias-border-l3)";
    pub const CARD_RADIUS: &str = "var(--dsw-radius-md)";
    pub const H3_FONT_SIZE_PX: f32 = 14.0;
    pub const H4_FONT_SIZE_PX: f32 = 13.0;
    pub const PERMISSION_MIN_HEIGHT_PX: f32 = 80.0;
    pub const PERMISSION_PADDING_PX: f32 = 16.0;
    pub const PERMISSION_GAP_PX: f32 = 12.0;
    pub const APP_ROW_PADDING_V_PX: f32 = 12.0;
    pub const APP_ICON_SIZE_PX: u32 = 32;
    pub const BADGE_ICON_SIZE_PX: u32 = 20;
    pub const BADGE_PADDING: &str = "2px 6px";
    pub const BADGE_GAP_PX: f32 = 6.0;
    pub const ERROR_COLOR: &str = "var(--dsw-alias-state-error-primary)";
    pub const SECONDARY_LABEL: &str = "var(--dsw-alias-label-secondary)";
    pub const SKELETON_BG: &str = "var(--dsw-alias-bg-skeleton)";
    pub const PERMISSION_ACTION_WIDTH_PX: f32 = 168.0;
    pub const BUTTON_PLACEHOLDER_HEIGHT_PX: f32 = 28.0;
    pub const APP_PLACEHOLDER_WIDTH_PX: f32 = 160.0;
    pub const LINE_HEIGHT: f32 = 1.6;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u045d::controller::{
        PermissionToast, PermissionView, Query, SystemPermissionState,
    };

    fn windows_view(session_locked: Option<bool>, capture: bool) -> PermissionView {
        let mut view = PermissionView::default();
        view.system.value = Some(SystemPermissionState::Windows {
            session_locked,
            capture_available: capture,
            elevated: false,
        });
        view
    }

    #[test]
    fn windows_presentation_rules() {
        assert!(presents_windows(&windows_view(Some(false), true)));
        let mut unknown = PermissionView::default();
        assert!(!presents_windows(&unknown));
        unknown.windows_provider.value = Some(true);
        assert!(presents_windows(&unknown));
    }

    #[test]
    fn persistent_row_statuses() {
        let mut view = PermissionView::default();
        let row = persistent_ptc_row(&view);
        assert_eq!(row.status, ConfigurationStatus::Loading);
        assert!(row.loading);
        view.runtime.error = Some("x".into());
        assert_eq!(
            persistent_ptc_row(&view).status,
            ConfigurationStatus::Unavailable
        );
    }

    #[test]
    fn setup_modal_copy_selection() {
        let mut query = Query::<SystemPermissionState>::default();
        assert!(!setup_modal(&query).open);
        query.error = Some("io".into());
        let modal = setup_modal(&query);
        assert!(modal.open);
        assert_eq!(modal.body_key, "setupQueryFailed");
        assert_eq!(modal.title_key, "setupTitle");
        query.error = None;
        query.value = Some(SystemPermissionState::Windows {
            session_locked: None,
            capture_available: false,
            elevated: false,
        });
        assert_eq!(setup_modal(&query).body_key, "windowsSessionUnknown");
        query.value = Some(SystemPermissionState::Windows {
            session_locked: Some(true),
            capture_available: true,
            elevated: false,
        });
        assert_eq!(setup_modal(&query).body_key, "windowsSetupBody");
        query.value = Some(SystemPermissionState::Windows {
            session_locked: Some(false),
            capture_available: false,
            elevated: false,
        });
        assert_eq!(setup_modal(&query).body_key, "windowsCaptureUnavailable");
    }

    #[test]
    fn toast_copy_and_tone() {
        assert_eq!(
            toast_copy_key(&PermissionToast::Revoked { id: 1 }),
            "revoked"
        );
        assert!(toast_is_success(&PermissionToast::Revoked { id: 1 }));
        assert!(!toast_is_success(&PermissionToast::Opened { id: 1 }));
        assert_eq!(
            toast_copy_key(&PermissionToast::Failed {
                id: 1,
                message: "m".into()
            }),
            "failed"
        );
    }

    #[test]
    fn windows_status_copy_keys() {
        assert_eq!(windows_desktop_status(None, false), "unknown");
        assert_eq!(windows_desktop_status(Some(false), false), "available");
        assert_eq!(windows_desktop_status(Some(true), false), "locked");
        assert_eq!(
            windows_capture_status(Some(false), true, false),
            "available"
        );
        assert_eq!(
            windows_capture_status(Some(false), false, false),
            "unavailable"
        );
        assert_eq!(windows_capture_status(Some(false), true, true), "unknown");
    }
}
