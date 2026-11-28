//! Small shell runtime decisions embedded in `main.ts`'s startup orchestration.

use std::path::PathBuf;

use super::windowing::DesktopPlatform;

/// Packaged application resources use `process.resourcesPath`; development
/// resources are kept in the application checkout. The exact filenames are
/// externally visible through native icon loading and about-panel metadata.
pub fn application_icon_path(development: bool, app_path: &str, resources_path: &str) -> PathBuf {
    if development {
        PathBuf::from(app_path)
            .join("resources")
            .join("icon-windows.png")
    } else {
        PathBuf::from(resources_path).join("icon.png")
    }
}

pub fn tray_icon_path(development: bool, app_path: &str, resources_path: &str) -> PathBuf {
    if development {
        PathBuf::from(app_path)
            .join("resources")
            .join("tray-windows.ico")
    } else {
        PathBuf::from(resources_path).join("tray.ico")
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AboutPanelOptions {
    pub application_name: &'static str,
    pub application_version: String,
    /// Electron's bundle version field is intentionally empty for this release.
    pub version: &'static str,
    pub copyright: &'static str,
    pub icon_path: PathBuf,
}

pub fn about_panel_options(
    application_version: impl Into<String>,
    development: bool,
    app_path: &str,
    resources_path: &str,
) -> AboutPanelOptions {
    AboutPanelOptions {
        application_name: "DeepSeek Harness",
        application_version: application_version.into(),
        version: "",
        copyright: "",
        icon_path: application_icon_path(development, app_path, resources_path),
    }
}

/// Packaged builds and the explicit development opt-in register `dsh:` deep links.
pub fn register_default_protocol_client(packaged: bool, dev_app_environment: Option<&str>) -> bool {
    packaged || dev_app_environment == Some("1")
}

/// If no owner window exists, Electron's shell-message-box equivalent resolves
/// immediately to the configured cancel index and an unchecked checkbox.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MessageBoxFallback {
    pub response: usize,
    pub checkbox_checked: bool,
}

pub fn ordinary_message_box_fallback(cancel_id: Option<usize>) -> MessageBoxFallback {
    MessageBoxFallback {
        response: cancel_id.unwrap_or(0),
        checkbox_checked: false,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AutomaticCheckActions {
    pub mandatory_policy: bool,
    pub update_schedule: bool,
}

/// Foreground/resume checks are suppressed as soon as final quit begins.
pub fn automatic_check_actions(quitting: bool) -> AutomaticCheckActions {
    AutomaticCheckActions {
        mandatory_policy: !quitting,
        update_schedule: !quitting,
    }
}

/// Both development devtools openings obey the same explicit opt-out.
pub fn open_development_devtools(development: bool, environment_value: Option<&str>) -> bool {
    development && environment_value != Some("0")
}

/// `window-all-closed` retains the macOS application but quits elsewhere.
pub fn window_all_closed_action(platform: DesktopPlatform) -> bool {
    !platform.is_macos()
}

/// The CLI command manager is only exposed on platforms with an installation surface.
pub fn cli_command_menu_visible(platform: DesktopPlatform) -> bool {
    platform.is_macos() || platform.is_windows()
}

/// Mandatory policy is implemented only for the installer-supported desktop targets.
pub fn mandatory_policy_platform_supported(platform: DesktopPlatform, arch: &str) -> bool {
    matches!(platform, DesktopPlatform::Macos | DesktopPlatform::Windows)
        && matches!(arch, "x64" | "arm64")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PolicyInputSource {
    ManifestKey,
    DevelopmentEnvironment,
    None,
}

/// Packaged policy comes from `package.json`; development policy comes only
/// from the explicit environment JSON. A missing value is not a parse failure.
pub fn policy_input_source(
    packaged: bool,
    manifest_has_policy_key: bool,
    development_environment: Option<&str>,
) -> PolicyInputSource {
    if packaged {
        if manifest_has_policy_key {
            PolicyInputSource::ManifestKey
        } else {
            PolicyInputSource::None
        }
    } else if development_environment.is_some() {
        PolicyInputSource::DevelopmentEnvironment
    } else {
        PolicyInputSource::None
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RendererEventAction {
    Ignore,
    RecordConsole,
    ReportFatalLoad,
    ReportFatalPreload,
    ReportFatalRendererGone,
}

/// Error-level console messages are retained for crash diagnostics.
pub fn renderer_console_action(level: &str) -> RendererEventAction {
    if level == "error" {
        RendererEventAction::RecordConsole
    } else {
        RendererEventAction::Ignore
    }
}

/// `ERR_ABORTED` is Chromium code -3 and is expected during navigation replacement.
pub fn renderer_load_action(
    error_code: i32,
    main_frame: bool,
    quitting: bool,
    window_destroyed: bool,
) -> RendererEventAction {
    if main_frame && error_code != -3 && !quitting && !window_destroyed {
        RendererEventAction::ReportFatalLoad
    } else {
        RendererEventAction::Ignore
    }
}

pub fn renderer_preload_action(quitting: bool, window_destroyed: bool) -> RendererEventAction {
    if !quitting && !window_destroyed {
        RendererEventAction::ReportFatalPreload
    } else {
        RendererEventAction::Ignore
    }
}

pub fn renderer_gone_action(
    reason: &str,
    quitting: bool,
    window_destroyed: bool,
) -> RendererEventAction {
    if !quitting && !window_destroyed && reason != "clean-exit" {
        RendererEventAction::ReportFatalRendererGone
    } else {
        RendererEventAction::Ignore
    }
}

/// The main window records operations in the journal only when its Host start
/// is ready; this constant preserves the bounded segment sizing used there.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OperationJournalSizing {
    pub segment_bytes: usize,
    pub record_bytes: usize,
    pub queued_bytes: usize,
}

pub const OPERATION_JOURNAL_SIZING: OperationJournalSizing = OperationJournalSizing {
    segment_bytes: 256 * 1024,
    record_bytes: 4096,
    queued_bytes: 64 * 1024,
};

pub const OPERATION_JOURNAL_DRAIN_MS: u64 = 500;

/// Crash-report operation-history job limits and cancellation deadlines.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OperationReportJobLimits {
    pub bytes: usize,
    pub record_bytes: usize,
    pub records: usize,
    pub output_bytes: usize,
    pub timeout_ms: u64,
    pub cancellation_grace_ms: u64,
}

pub const OPERATION_REPORT_JOB_LIMITS: OperationReportJobLimits = OperationReportJobLimits {
    bytes: 64 * 1024,
    record_bytes: 4096,
    records: 100,
    output_bytes: 64 * 1024,
    timeout_ms: 500,
    cancellation_grace_ms: 100,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_resource_paths_and_about_metadata_match_packaging() {
        assert_eq!(
            application_icon_path(true, "/app", "/resources"),
            PathBuf::from("/app/resources/icon-windows.png")
        );
        assert_eq!(
            tray_icon_path(false, "/app", "/resources"),
            PathBuf::from("/resources/tray.ico")
        );
        let options = about_panel_options("1.2.3", false, "/app", "/resources");
        assert_eq!(options.application_name, "DeepSeek Harness");
        assert_eq!(options.application_version, "1.2.3");
        assert_eq!(options.version, "");
        assert_eq!(options.copyright, "");
        assert_eq!(options.icon_path, PathBuf::from("/resources/icon.png"));
    }

    #[test]
    fn shell_startup_decisions_match_platform_and_environment() {
        assert!(register_default_protocol_client(true, None));
        assert!(register_default_protocol_client(false, Some("1")));
        assert!(!register_default_protocol_client(false, Some("true")));
        assert_eq!(ordinary_message_box_fallback(None).response, 0);
        assert_eq!(ordinary_message_box_fallback(Some(2)).response, 2);
        assert!(!ordinary_message_box_fallback(Some(2)).checkbox_checked);
        assert!(automatic_check_actions(false).mandatory_policy);
        assert!(!automatic_check_actions(true).update_schedule);
        assert!(open_development_devtools(true, None));
        assert!(open_development_devtools(true, Some("1")));
        assert!(!open_development_devtools(true, Some("0")));
        assert!(window_all_closed_action(DesktopPlatform::Windows));
        assert!(!window_all_closed_action(DesktopPlatform::Macos));
        assert!(cli_command_menu_visible(DesktopPlatform::Macos));
        assert!(!cli_command_menu_visible(DesktopPlatform::Linux));
    }

    #[test]
    fn policy_input_and_platform_validation_are_explicit() {
        assert_eq!(
            policy_input_source(true, true, Some("{}")),
            PolicyInputSource::ManifestKey
        );
        assert_eq!(
            policy_input_source(true, false, Some("{}")),
            PolicyInputSource::None
        );
        assert_eq!(
            policy_input_source(false, true, Some("{}")),
            PolicyInputSource::DevelopmentEnvironment
        );
        assert_eq!(
            policy_input_source(false, true, None),
            PolicyInputSource::None
        );
        assert!(mandatory_policy_platform_supported(
            DesktopPlatform::Windows,
            "x64"
        ));
        assert!(mandatory_policy_platform_supported(
            DesktopPlatform::Macos,
            "arm64"
        ));
        assert!(!mandatory_policy_platform_supported(
            DesktopPlatform::Linux,
            "x64"
        ));
        assert!(!mandatory_policy_platform_supported(
            DesktopPlatform::Windows,
            "ia32"
        ));
    }

    #[test]
    fn renderer_failure_filters_preserve_expected_navigation_noise() {
        assert_eq!(
            renderer_console_action("error"),
            RendererEventAction::RecordConsole
        );
        assert_eq!(
            renderer_console_action("warning"),
            RendererEventAction::Ignore
        );
        assert_eq!(
            renderer_load_action(-3, true, false, false),
            RendererEventAction::Ignore
        );
        assert_eq!(
            renderer_load_action(-6, true, false, false),
            RendererEventAction::ReportFatalLoad
        );
        assert_eq!(
            renderer_load_action(-6, false, false, false),
            RendererEventAction::Ignore
        );
        assert_eq!(
            renderer_preload_action(false, false),
            RendererEventAction::ReportFatalPreload
        );
        assert_eq!(
            renderer_gone_action("clean-exit", false, false),
            RendererEventAction::Ignore
        );
        assert_eq!(
            renderer_gone_action("crashed", false, false),
            RendererEventAction::ReportFatalRendererGone
        );
        assert_eq!(OPERATION_JOURNAL_SIZING.segment_bytes, 256 * 1024);
        assert_eq!(OPERATION_JOURNAL_DRAIN_MS, 500);
    }
}
