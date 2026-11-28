//! Platform-neutral window, navigation, context-menu, and caption behavior.
//!
//! The GPUI/native adapter consumes these specifications; the decisions are
//! kept here because `main.ts` owns their externally visible semantics.

use super::runtime::chrome_fallback_fill;
use crate::units::u016b::DesktopMessages;
use url::Url;

pub const SCHEME: &str = "dsh-app";
pub const APPLICATION_URL: &str = "dsh-app://app/";
pub const WINDOWS_TITLEBAR_HEIGHT: f32 = 40.0;

/// Privileges registered before application startup. `supportFetchAPI` keeps
/// Electron's exact camel-case spelling in the stable wire-facing name while
/// the Rust field uses idiomatic snake case.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SchemePrivileges {
    pub standard: bool,
    pub secure: bool,
    pub support_fetch_api: bool,
    pub cors_enabled: bool,
    pub stream: bool,
    pub code_cache: bool,
}

pub const APPLICATION_SCHEME_PRIVILEGES: SchemePrivileges = SchemePrivileges {
    standard: true,
    secure: true,
    support_fetch_api: true,
    cors_enabled: true,
    stream: true,
    code_cache: true,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DesktopPlatform {
    Macos,
    Windows,
    Linux,
    Other,
}

impl DesktopPlatform {
    pub const fn is_macos(self) -> bool {
        matches!(self, Self::Macos)
    }

    pub const fn is_windows(self) -> bool {
        matches!(self, Self::Windows)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TitleBarStyle {
    Hidden,
    HiddenInset,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TitleBarOverlay {
    pub height: f32,
    pub color: &'static str,
    pub symbol_color: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowSpec {
    pub width: u32,
    pub height: u32,
    pub min_width: u32,
    pub min_height: u32,
    pub show: bool,
    pub title_bar_style: Option<TitleBarStyle>,
    pub traffic_light_position: Option<(f32, f32)>,
    pub vibrancy_sidebar: bool,
    pub visual_effect_active: bool,
    pub background_color: Option<&'static str>,
    pub title_bar_overlay: Option<TitleBarOverlay>,
    pub preload: &'static str,
    pub node_integration: bool,
    pub context_isolation: bool,
    pub sandbox: bool,
    pub web_security: bool,
    pub browser_guests: bool,
    pub dev_tools: bool,
}

/// Window construction facts from `createWindow` in `main.ts`.
pub fn create_window_spec(
    preload: &'static str,
    show: bool,
    primary: bool,
    platform: DesktopPlatform,
    dark: bool,
) -> WindowSpec {
    let mut spec = WindowSpec {
        width: 1280,
        height: 820,
        min_width: 520,
        min_height: 600,
        show,
        title_bar_style: None,
        traffic_light_position: None,
        vibrancy_sidebar: false,
        visual_effect_active: false,
        background_color: None,
        title_bar_overlay: None,
        preload,
        node_integration: false,
        context_isolation: true,
        sandbox: true,
        web_security: true,
        browser_guests: primary,
        dev_tools: true,
    };
    if platform.is_windows() && primary {
        spec.background_color = Some(chrome_fallback_fill(dark));
        spec.title_bar_style = Some(TitleBarStyle::Hidden);
        spec.title_bar_overlay = Some(TitleBarOverlay {
            height: WINDOWS_TITLEBAR_HEIGHT,
            color: chrome_fallback_fill(dark),
            symbol_color: if dark { "#f9fafb" } else { "#0f1115" },
        });
    }
    if platform.is_macos() {
        spec.title_bar_style = Some(TitleBarStyle::HiddenInset);
        spec.traffic_light_position = Some((16.0, 18.0));
        spec.vibrancy_sidebar = true;
        spec.visual_effect_active = true;
        spec.background_color = Some("#00000000");
    }
    spec
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowOpenAction {
    OpenExternal,
    RejectExternalScheme,
}

/// Electron always denies creation of another native window; HTTP(S) is handed
/// to the operating system and every other scheme is silently refused.
pub fn window_open_action(url: &str) -> Result<WindowOpenAction, url::ParseError> {
    let url = Url::parse(url)?;
    Ok(match url.scheme() {
        "http" | "https" => WindowOpenAction::OpenExternal,
        _ => WindowOpenAction::RejectExternalScheme,
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NavigationAction {
    Allow,
    Prevent,
    PreventAndOpenExternal,
}

/// Apply the shell navigation allowlist: the application scheme and same-origin
/// HTTP remain in the window, external HTTP(S) opens in the browser, and all
/// other navigation is cancelled.
pub fn navigation_action(
    destination: &str,
    current: &str,
) -> Result<NavigationAction, url::ParseError> {
    let destination = Url::parse(destination)?;
    let current = Url::parse(current)?;
    let same_origin_http =
        destination.scheme() == "http" && destination.origin() == current.origin();
    if destination.scheme() == SCHEME || same_origin_http {
        return Ok(NavigationAction::Allow);
    }
    Ok(match destination.scheme() {
        "http" | "https" => NavigationAction::PreventAndOpenExternal,
        _ => NavigationAction::Prevent,
    })
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct EditFlags {
    pub can_undo: bool,
    pub can_redo: bool,
    pub can_cut: bool,
    pub can_copy: bool,
    pub can_paste: bool,
    pub can_select_all: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContextMenuRole {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    Separator,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ContextMenuItem {
    pub role: ContextMenuRole,
    pub enabled: bool,
    pub label: Option<&'static str>,
    /// Empty accelerators suppress native shortcut labels in the oracle.
    pub accelerator: &'static str,
}

fn contextual(
    role: ContextMenuRole,
    enabled: bool,
    messages: DesktopMessages,
    windows: bool,
) -> ContextMenuItem {
    let label = if windows {
        match role {
            ContextMenuRole::Undo => Some(messages.undo),
            ContextMenuRole::Redo => Some(messages.redo),
            ContextMenuRole::Cut => Some(messages.cut),
            ContextMenuRole::Copy => Some(messages.copy),
            ContextMenuRole::Paste => Some(messages.paste),
            ContextMenuRole::SelectAll => Some(messages.select_all),
            ContextMenuRole::Separator => None,
        }
    } else {
        None
    };
    ContextMenuItem {
        role,
        enabled,
        label,
        accelerator: "",
    }
}

/// Build the right-click menu. Editable content receives the complete editing
/// cluster; read-only content receives Copy only when text is selected.
pub fn context_menu_items(
    editable: bool,
    selection_text: &str,
    flags: EditFlags,
    messages: DesktopMessages,
    platform: DesktopPlatform,
) -> Vec<ContextMenuItem> {
    let windows = platform.is_windows();
    let separator = |enabled| ContextMenuItem {
        role: ContextMenuRole::Separator,
        enabled,
        label: None,
        accelerator: "",
    };
    if editable {
        vec![
            contextual(ContextMenuRole::Undo, flags.can_undo, messages, windows),
            contextual(ContextMenuRole::Redo, flags.can_redo, messages, windows),
            separator(false),
            contextual(ContextMenuRole::Cut, flags.can_cut, messages, windows),
            contextual(ContextMenuRole::Copy, flags.can_copy, messages, windows),
            contextual(ContextMenuRole::Paste, flags.can_paste, messages, windows),
            separator(false),
            contextual(
                ContextMenuRole::SelectAll,
                flags.can_select_all,
                messages,
                windows,
            ),
        ]
    } else if !selection_text.is_empty() {
        vec![contextual(
            ContextMenuRole::Copy,
            flags.can_copy,
            messages,
            windows,
        )]
    } else {
        Vec::new()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BackdropPresentation {
    pub vibrancy_sidebar: bool,
    pub transparent: bool,
    pub fallback_fill: &'static str,
}

/// macOS deminiaturization reattaches the visual-effect material late. The
/// shell paints an opaque base while minimized or hidden, then restores the
/// transparent sidebar material when visible.
pub fn macos_backdrop(minimized: bool, visible: bool, dark: bool) -> BackdropPresentation {
    if minimized || !visible {
        BackdropPresentation {
            vibrancy_sidebar: false,
            transparent: false,
            fallback_fill: chrome_fallback_fill(dark),
        }
    } else {
        BackdropPresentation {
            vibrancy_sidebar: true,
            transparent: true,
            fallback_fill: "#00000000",
        }
    }
}

/// Validate the CSS color subset accepted by the Windows caption IPC.
pub fn valid_windows_caption_color(value: &str) -> bool {
    fn hex(value: &str) -> bool {
        let digits = value.strip_prefix('#').unwrap_or(value);
        (3..=8).contains(&digits.len())
            && digits
                .chars()
                .all(|character| character.is_ascii_hexdigit())
    }
    if value.starts_with('#') {
        return hex(value);
    }
    let lower = value.to_ascii_lowercase();
    let body = if let Some(body) = lower
        .strip_prefix("rgb(")
        .and_then(|body| body.strip_suffix(')'))
    {
        body
    } else if let Some(body) = lower
        .strip_prefix("rgba(")
        .and_then(|body| body.strip_suffix(')'))
    {
        body
    } else {
        return false;
    };
    !body.is_empty()
        && body.chars().all(|character| {
            character.is_ascii_digit()
                || matches!(character, '.' | ',' | '%')
                || character.is_whitespace()
        })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowsMenuName {
    Application,
    Edit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowsMenuPopup {
    pub name: WindowsMenuName,
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WindowsMenuRejection {
    InvalidPopupRequest,
}

/// Validate and scale a Windows caption-menu popup request exactly as the IPC
/// handler does before multiplying by the current Chromium zoom factor.
pub fn windows_menu_popup(
    name: &str,
    x: f64,
    y: f64,
    zoom: f64,
) -> Result<WindowsMenuPopup, WindowsMenuRejection> {
    let name = match name {
        "application" => WindowsMenuName::Application,
        "edit" => WindowsMenuName::Edit,
        _ => return Err(WindowsMenuRejection::InvalidPopupRequest),
    };
    if !x.is_finite() || !y.is_finite() || x < 0.0 || y < 0.0 || x > 100_000.0 || y > 100_000.0 {
        return Err(WindowsMenuRejection::InvalidPopupRequest);
    }
    Ok(WindowsMenuPopup {
        name,
        x: (x * zoom).round() as i32,
        y: (y * zoom).round() as i32,
    })
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ThemeSource {
    Light,
    Dark,
    System,
}

impl ThemeSource {
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            "system" => Some(Self::System),
            _ => None,
        }
    }
}

/// Startup onboarding controls only the primary window's minimum width. The
/// width grows to 960 while onboarding is active and never shrinks afterward.
pub fn onboarding_window_size(active: bool, width: u32, height: u32) -> (u32, u32, u32) {
    let minimum_width = if active { 960 } else { 520 };
    let width = if active && width < 960 { 960 } else { width };
    (minimum_width, width, height)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u016b::EN;

    #[test]
    fn window_spec_matches_platform_chrome() {
        let spec = create_window_spec("preload-app", false, true, DesktopPlatform::Windows, true);
        assert_eq!(
            (spec.width, spec.height, spec.min_width, spec.min_height),
            (1280, 820, 520, 600)
        );
        assert_eq!(spec.title_bar_style, Some(TitleBarStyle::Hidden));
        assert_eq!(spec.background_color, Some("#1b1b1c"));
        assert_eq!(
            spec.title_bar_overlay,
            Some(TitleBarOverlay {
                height: 40.0,
                color: "#1b1b1c",
                symbol_color: "#f9fafb",
            })
        );
        assert!(spec.browser_guests);
        assert!(spec.sandbox);
        assert!(!spec.node_integration);

        let mac = create_window_spec("preload-app", false, false, DesktopPlatform::Macos, false);
        assert_eq!(mac.title_bar_style, Some(TitleBarStyle::HiddenInset));
        assert_eq!(mac.traffic_light_position, Some((16.0, 18.0)));
        assert!(mac.vibrancy_sidebar);
        assert_eq!(mac.background_color, Some("#00000000"));
        assert!(!mac.browser_guests);
    }

    #[test]
    fn window_opening_and_navigation_are_shell_scoped() {
        assert_eq!(
            window_open_action("https://example.test/").unwrap(),
            WindowOpenAction::OpenExternal
        );
        assert_eq!(
            window_open_action("dsh-app://app/").unwrap(),
            WindowOpenAction::RejectExternalScheme
        );
        assert_eq!(
            navigation_action("dsh-app://app/assets/index.js", "dsh-app://app/").unwrap(),
            NavigationAction::Allow
        );
        assert_eq!(
            navigation_action("http://127.0.0.1:1/a", "http://127.0.0.1:1/b").unwrap(),
            NavigationAction::Allow
        );
        assert_eq!(
            navigation_action("https://example.test/", "dsh-app://app/").unwrap(),
            NavigationAction::PreventAndOpenExternal
        );
        assert_eq!(
            navigation_action("file:///etc/passwd", "dsh-app://app/").unwrap(),
            NavigationAction::Prevent
        );
    }

    #[test]
    fn context_menu_preserves_roles_enabled_state_and_windows_copy() {
        let flags = EditFlags {
            can_undo: true,
            can_redo: false,
            can_cut: true,
            can_copy: true,
            can_paste: false,
            can_select_all: true,
        };
        let items = context_menu_items(true, "", flags, EN, DesktopPlatform::Windows);
        assert_eq!(items.len(), 8);
        assert_eq!(items[0].label, Some(EN.undo));
        assert!(items[0].enabled);
        assert!(!items[1].enabled);
        assert_eq!(items[2].role, ContextMenuRole::Separator);
        assert_eq!(items[7].label, Some(EN.select_all));
        assert!(items.iter().all(|item| item.accelerator.is_empty()));
        assert_eq!(
            context_menu_items(false, "selection", flags, EN, DesktopPlatform::Macos).len(),
            1
        );
        assert!(context_menu_items(false, "", flags, EN, DesktopPlatform::Macos).is_empty());
    }

    #[test]
    fn caption_input_validation_and_onboarding_geometry_match_ipc_rules() {
        for valid in [
            "#abc",
            "#aabbccdd",
            "rgb(1, 2, 3)",
            "RGBA(10%, 20%, 30%, .5)",
        ] {
            assert!(valid_windows_caption_color(valid), "{valid}");
        }
        for invalid in ["#ab", "rgb()", "url(x)", "rgb(1;2;3)"] {
            assert!(!valid_windows_caption_color(invalid), "{invalid}");
        }
        assert_eq!(ThemeSource::parse("system"), Some(ThemeSource::System));
        assert_eq!(ThemeSource::parse("blue"), None);
        let popup = windows_menu_popup("edit", 10.4, 20.5, 2.0).unwrap();
        assert_eq!(
            (popup.name, popup.x, popup.y),
            (WindowsMenuName::Edit, 21, 41)
        );
        assert!(windows_menu_popup("foreign", 1.0, 1.0, 1.0).is_err());
        assert!(windows_menu_popup("edit", -1.0, 1.0, 1.0).is_err());
        assert_eq!(onboarding_window_size(true, 800, 700), (960, 960, 700));
        assert_eq!(onboarding_window_size(false, 960, 700), (520, 960, 700));
    }

    #[test]
    fn macos_backdrop_covers_minimize_and_restore_material_gap() {
        assert_eq!(
            macos_backdrop(true, true, true),
            BackdropPresentation {
                vibrancy_sidebar: false,
                transparent: false,
                fallback_fill: "#1b1b1c",
            }
        );
        assert_eq!(
            macos_backdrop(false, true, false),
            BackdropPresentation {
                vibrancy_sidebar: true,
                transparent: true,
                fallback_fill: "#00000000",
            }
        );
    }
}
