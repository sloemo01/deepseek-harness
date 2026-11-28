//! Windows caption menu labels, focus preservation and native popup anchors.

use super::locale_facade::DesktopMessages;

/// Exact style geometry/color-token contract of the Windows caption menu. GPUI
/// renderers consume these values rather than a browser shadow DOM.
pub const WINDOWS_MENU_STYLE: &str = r#"
:host { position: fixed; top: 0; left: var(--dsh-windows-menu-start, 48px); z-index: 1100;
  height: var(--dsh-windows-titlebar-height); display: flex; align-items: center;
  font-family: var(--dsw-font-family); -webkit-app-region: no-drag; }
[role=menubar] { display: flex; gap: 2px; }
button { height: 28px; padding: 0 10px; border: 0; border-radius: 6px;
  background: transparent; color: var(--dsw-alias-label-secondary);
  font: inherit; font-size: 14px; cursor: default; }
button:hover, button[aria-expanded=true] { background: var(--dsw-alias-interactive-bg-hover);
  color: var(--dsw-alias-label-primary); }
button:focus-visible { outline: 2px solid var(--dsw-alias-state-business-primary); outline-offset: -2px; }
:host-context(html[data-input-modality='pointer']) button:focus-visible { outline-color: transparent; }
"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowsMenuName {
    Application,
    Edit,
}

impl WindowsMenuName {
    pub fn ipc_value(self) -> &'static str {
        match self {
            Self::Application => "application",
            Self::Edit => "edit",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowsMenuAnchor {
    pub name: WindowsMenuName,
    pub left: f64,
    pub bottom: f64,
}

/// Presentation state of the two-entry caption menubar.
#[derive(Clone, Debug, PartialEq)]
pub struct WindowsCaptionMenu {
    pub aria_label: String,
    pub application_label: String,
    pub edit_label: String,
    pub focused_index: usize,
    pub expanded: Option<WindowsMenuName>,
}

impl WindowsCaptionMenu {
    pub fn new(messages: &DesktopMessages) -> Self {
        Self {
            aria_label: messages.menu_bar.clone(),
            application_label: messages.application.clone(),
            edit_label: messages.edit.clone(),
            focused_index: 0,
            expanded: None,
        }
    }

    pub fn update_locale(&mut self, messages: &DesktopMessages) {
        self.aria_label = messages.menu_bar.clone();
        self.application_label = messages.application.clone();
        self.edit_label = messages.edit.clone();
    }

    /// Left/right arrows move the single tab stop without opening a menu.
    pub fn arrow_horizontal(&mut self) {
        self.focused_index = 1 - self.focused_index;
    }

    /// Click/down-arrow opens the focused menu anchor. Geometry is measured by
    /// the render adapter immediately before invoking the native popup.
    pub fn open(
        &mut self,
        name: WindowsMenuName,
        left: f64,
        bottom: f64,
    ) -> Option<WindowsMenuAnchor> {
        if self.expanded == Some(name) {
            return None;
        }
        self.expanded = Some(name);
        Some(WindowsMenuAnchor { name, left, bottom })
    }

    /// Native popup completion always collapses the button, including failures.
    pub fn popup_finished(&mut self, name: WindowsMenuName) {
        if self.expanded == Some(name) {
            self.expanded = None;
        }
    }

    pub fn tab_index(&self, index: usize) -> i32 {
        if index == self.focused_index { 0 } else { -1 }
    }
}

/// Create the native menubar model for the shell overlay seat. GPUI installation
/// code owns mounting, focus/selection capture, popup IPC and disposal; this
/// constructor preserves the oracle's initial labels and roving-tab state.
pub fn install_windows_menu(messages: &DesktopMessages) -> WindowsCaptionMenu {
    WindowsCaptionMenu::new(messages)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn models_roving_tab_index_and_popup_completion() {
        let messages = DesktopMessages {
            about_product: String::new(),
            quit: String::new(),
            cancel: String::new(),
            quit_title: String::new(),
            quit_active_tasks: String::new(),
            quit_scheduled_tasks: String::new(),
            quit_active_and_scheduled_tasks: String::new(),
            startup_failed: String::new(),
            fatal_summary: String::new(),
            startup_address_in_use: String::new(),
            diagnostic_truncated: String::new(),
            report_written_to: String::new(),
            get_diagnostic_report: String::new(),
            report_pending: String::new(),
            report_unavailable: String::new(),
            report_share_hint: String::new(),
            report_reveal_failed: String::new(),
            startup_reinstall_advice: String::new(),
            exit_application: String::new(),
            restart_application: String::new(),
            recovery_operation_failed: String::new(),
            disable_third_party_plugins: String::new(),
            welcome_title: String::new(),
            menu_bar: "Application menu".into(),
            application: "Application".into(),
            edit: "Edit".into(),
        };
        let mut menu = WindowsCaptionMenu::new(&messages);
        assert_eq!(menu.tab_index(0), 0);
        menu.arrow_horizontal();
        assert_eq!(menu.tab_index(0), -1);
        let anchor = menu.open(WindowsMenuName::Edit, 42.0, 28.0).unwrap();
        assert_eq!(
            anchor,
            WindowsMenuAnchor {
                name: WindowsMenuName::Edit,
                left: 42.0,
                bottom: 28.0
            }
        );
        assert!(menu.open(WindowsMenuName::Edit, 42.0, 28.0).is_none());
        menu.popup_finished(WindowsMenuName::Edit);
        assert_eq!(menu.expanded, None);
    }
}
