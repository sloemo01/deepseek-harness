//! Native application-menu templates owned by the Desktop shell.

use crate::units::u016b::DesktopMessages;

use super::windowing::DesktopPlatform;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuAction {
    ShowAbout,
    OpenSettings,
    CheckUpdates,
    ManageCliCommand,
    RestartAppHost,
    ClosePage,
    EditUndo,
    EditRedo,
    EditCut,
    EditCopy,
    EditPaste,
    EditDelete,
    EditSelectAll,
}

/// Serializable description of one native menu item. Roles retain Electron's
/// exact names so platform adapters can map them to native GPUI/menu behavior.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MenuItem {
    pub id: Option<&'static str>,
    pub label: Option<String>,
    pub role: Option<&'static str>,
    pub action: Option<MenuAction>,
    pub item_type: MenuItemType,
    pub accelerator: Option<&'static str>,
    pub enabled: bool,
    pub visible: bool,
    pub accelerator_works_when_hidden: bool,
    pub submenu: Vec<MenuItem>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MenuItemType {
    Normal,
    Separator,
}

impl MenuItem {
    pub fn normal() -> Self {
        Self {
            id: None,
            label: None,
            role: None,
            action: None,
            item_type: MenuItemType::Normal,
            accelerator: None,
            enabled: true,
            visible: true,
            accelerator_works_when_hidden: false,
            submenu: Vec::new(),
        }
    }

    pub fn separator() -> Self {
        Self {
            item_type: MenuItemType::Separator,
            ..Self::normal()
        }
    }

    pub fn role(role: &'static str) -> Self {
        Self {
            role: Some(role),
            ..Self::normal()
        }
    }

    pub fn labeled(label: impl Into<String>) -> Self {
        Self {
            label: Some(label.into()),
            ..Self::normal()
        }
    }

    pub fn action(label: impl Into<String>, action: MenuAction) -> Self {
        Self {
            label: Some(label.into()),
            action: Some(action),
            ..Self::normal()
        }
    }

    pub fn submenu(label: impl Into<String>, submenu: Vec<MenuItem>) -> Self {
        Self {
            label: Some(label.into()),
            submenu,
            ..Self::normal()
        }
    }
}

fn role_with_label(role: &'static str, label: &str) -> MenuItem {
    MenuItem {
        label: Some(label.into()),
        ..MenuItem::role(role)
    }
}

/// Copy of Electron 44's macOS Edit menu, including the visible and hidden
/// Paste and Match Style accelerators.
pub fn mac_edit_menu(messages: DesktopMessages) -> MenuItem {
    let mut paste_visible = MenuItem::role("pasteAndMatchStyle");
    paste_visible.accelerator = Some("Shift+Command+V");
    let mut paste_hidden = MenuItem::role("pasteAndMatchStyle");
    paste_hidden.accelerator = Some("Option+Shift+Command+V");
    paste_hidden.visible = false;
    paste_hidden.accelerator_works_when_hidden = true;
    MenuItem {
        role: Some("editMenu"),
        submenu: vec![
            MenuItem::role("undo"),
            MenuItem::role("redo"),
            MenuItem::separator(),
            MenuItem::role("cut"),
            MenuItem::role("copy"),
            MenuItem::role("paste"),
            paste_visible,
            paste_hidden,
            MenuItem::role("delete"),
            MenuItem::role("selectAll"),
            MenuItem::separator(),
            MenuItem::submenu(
                messages.substitutions_menu,
                vec![
                    MenuItem::role("showSubstitutions"),
                    MenuItem::separator(),
                    MenuItem::role("toggleSmartQuotes"),
                    MenuItem::role("toggleSmartDashes"),
                    MenuItem::role("toggleTextReplacement"),
                ],
            ),
            MenuItem::submenu(
                messages.speech_menu,
                vec![
                    MenuItem::role("startSpeaking"),
                    MenuItem::role("stopSpeaking"),
                ],
            ),
        ],
        ..MenuItem::normal()
    }
}

pub struct ShortcutMenuState {
    pub close_enabled: bool,
    pub close_accelerator: Option<&'static str>,
    pub settings_enabled: bool,
    pub settings_accelerator: Option<&'static str>,
}

/// File menu supplied by the keyboard-shortcut owner.
pub fn file_menu(messages: DesktopMessages, shortcuts: &ShortcutMenuState) -> MenuItem {
    let mut close = MenuItem::action(messages.close_page, MenuAction::ClosePage);
    close.id = Some("dsh-page-close");
    close.enabled = shortcuts.close_enabled;
    close.accelerator = shortcuts.close_accelerator;
    MenuItem::submenu(messages.file_menu, vec![close])
}

/// Settings item supplied by the keyboard-shortcut owner. `workspace_available`
/// is the shell-side `enteredWorkspace && !isMandatory()` gate.
pub fn settings_menu_item(
    messages: DesktopMessages,
    shortcuts: &ShortcutMenuState,
    workspace_available: bool,
) -> MenuItem {
    let mut settings = MenuItem::action(messages.settings_menu, MenuAction::OpenSettings);
    settings.id = Some("dsh-settings-open");
    settings.enabled = workspace_available && shortcuts.settings_enabled;
    settings.accelerator = shortcuts.settings_accelerator;
    settings
}

pub struct ApplicationMenuInput<'a> {
    pub platform: DesktopPlatform,
    pub app_name: &'a str,
    pub messages: DesktopMessages,
    pub entered_workspace: bool,
    pub mandatory_blocking: bool,
    pub development: bool,
    pub shortcuts: &'a ShortcutMenuState,
}

/// Application-menu items in the oracle's exact order. Actions are semantic;
/// native adapters dispatch them through the shell controller.
pub fn application_items(input: &ApplicationMenuInput<'_>) -> Vec<MenuItem> {
    let messages = input.messages;
    let mut items = Vec::new();
    let mut about = if input.platform.is_windows() {
        MenuItem::action(messages.about_menu, MenuAction::ShowAbout)
    } else {
        role_with_label("about", messages.about_menu)
    };
    if input.platform.is_windows() {
        about.role = None;
    }
    items.push(about);
    items.push(MenuItem::separator());
    items.push(settings_menu_item(
        messages,
        input.shortcuts,
        input.entered_workspace && !input.mandatory_blocking,
    ));
    items.push(MenuItem::separator());
    items.push(MenuItem::action(
        messages.check_updates_menu,
        MenuAction::CheckUpdates,
    ));
    if input.platform.is_macos() || input.platform.is_windows() {
        items.push(MenuItem::action(
            messages.cli_command_menu,
            MenuAction::ManageCliCommand,
        ));
    }
    items.push(MenuItem::separator());
    if input.development {
        items.push(role_with_label("reload", messages.reload_page_menu));
        items.push(MenuItem::action(
            messages.restart_app_host_menu,
            MenuAction::RestartAppHost,
        ));
    }
    items.push(role_with_label(
        "toggleDevTools",
        messages.toggle_dev_tools_menu,
    ));
    items.push(MenuItem::separator());
    if input.platform.is_macos() {
        items.push(role_with_label("hide", messages.hide_application));
        items.push(role_with_label(
            "hideOthers",
            messages.hide_other_applications,
        ));
        items.push(role_with_label("unhide", messages.show_all_applications));
        items.push(MenuItem::separator());
    }
    let mut quit = MenuItem::role("quit");
    if input.platform.is_macos() {
        quit.label = Some(messages.quit_application.into());
    } else if input.platform.is_windows() {
        quit.label = Some(messages.exit_application.into());
    }
    items.push(quit);
    items
}

fn hidden_devtools_f12() -> MenuItem {
    let mut item = MenuItem::role("toggleDevTools");
    item.visible = false;
    item.accelerator = Some("F12");
    item
}

fn hidden_devtools_default() -> MenuItem {
    let mut item = MenuItem::role("toggleDevTools");
    item.visible = false;
    item
}

/// Construct the complete application menu. Windows receives only hidden
/// developer-tool accelerators; other platforms receive the application menu
/// followed by the platform File/Edit/Window menus.
pub fn application_menu(input: &ApplicationMenuInput<'_>) -> Vec<MenuItem> {
    if input.platform.is_windows() {
        return vec![hidden_devtools_default(), hidden_devtools_f12()];
    }
    let mut application_submenu = application_items(input);
    application_submenu.push(hidden_devtools_f12());
    let application_label = if input.platform.is_macos() {
        input.app_name.to_string()
    } else {
        input.messages.application.into()
    };
    let mut menu = vec![MenuItem::submenu(application_label, application_submenu)];
    if input.platform.is_macos() {
        menu.push(file_menu(input.messages, input.shortcuts));
        menu.push(mac_edit_menu(input.messages));
        menu.push(MenuItem::role("windowMenu"));
    } else {
        menu.push(MenuItem::role("editMenu"));
    }
    menu
}

/// Items for the Windows caption Edit popup. They send editor key events
/// instead of relying on Chromium's native undo stack.
pub fn windows_edit_popup_items(messages: DesktopMessages) -> Vec<MenuItem> {
    let edit = |label: &str, action: MenuAction, accelerator: Option<&'static str>| {
        let mut item = MenuItem::action(label, action);
        item.accelerator = accelerator;
        item
    };
    vec![
        edit(messages.undo, MenuAction::EditUndo, Some("Ctrl+Z")),
        edit(messages.redo, MenuAction::EditRedo, Some("Ctrl+Y")),
        MenuItem::separator(),
        edit(messages.cut, MenuAction::EditCut, Some("Ctrl+X")),
        edit(messages.copy, MenuAction::EditCopy, Some("Ctrl+C")),
        edit(messages.paste, MenuAction::EditPaste, Some("Ctrl+V")),
        edit(messages.delete, MenuAction::EditDelete, None),
        MenuItem::separator(),
        edit(
            messages.select_all,
            MenuAction::EditSelectAll,
            Some("Ctrl+A"),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u016b::{EN, ZH};

    fn shortcuts() -> ShortcutMenuState {
        ShortcutMenuState {
            close_enabled: true,
            close_accelerator: Some("Command+W"),
            settings_enabled: true,
            settings_accelerator: Some("Command+,"),
        }
    }

    #[test]
    fn macos_menu_contains_exact_platform_sections_and_copy() {
        let input = ApplicationMenuInput {
            platform: DesktopPlatform::Macos,
            app_name: "DeepSeek Harness",
            messages: EN,
            entered_workspace: true,
            mandatory_blocking: false,
            development: true,
            shortcuts: &shortcuts(),
        };
        let menu = application_menu(&input);
        assert_eq!(menu.len(), 4);
        assert_eq!(menu[0].label.as_deref(), Some("DeepSeek Harness"));
        assert_eq!(menu[1].label.as_deref(), Some(EN.file_menu));
        assert_eq!(menu[2].role, Some("editMenu"));
        assert_eq!(menu[3].role, Some("windowMenu"));
        let app = &menu[0].submenu;
        assert_eq!(app[0].label.as_deref(), Some(EN.about_menu));
        assert_eq!(app[2].id, Some("dsh-settings-open"));
        assert!(app[2].enabled);
        assert_eq!(app[4].label.as_deref(), Some(EN.check_updates_menu));
        assert_eq!(app[5].label.as_deref(), Some(EN.cli_command_menu));
        assert_eq!(app[7].role, Some("reload"));
        assert_eq!(app[8].label.as_deref(), Some(EN.restart_app_host_menu));
        assert_eq!(app[9].role, Some("toggleDevTools"));
        assert_eq!(app[11].role, Some("hide"));
        assert_eq!(app[15].role, Some("quit"));
        assert_eq!(app[15].label.as_deref(), Some(EN.quit_application));
        assert!(!app[16].visible);
        assert_eq!(app[16].accelerator, Some("F12"));

        let edit = &menu[2].submenu;
        assert_eq!(edit[6].accelerator, Some("Shift+Command+V"));
        assert_eq!(edit[7].accelerator, Some("Option+Shift+Command+V"));
        assert!(!edit[7].visible);
        assert!(edit[7].accelerator_works_when_hidden);
        assert_eq!(edit[11].label.as_deref(), Some(EN.substitutions_menu));
        assert_eq!(edit[12].label.as_deref(), Some(EN.speech_menu));
    }

    #[test]
    fn windows_menu_is_hidden_devtools_only_and_edit_popup_is_localized() {
        let input = ApplicationMenuInput {
            platform: DesktopPlatform::Windows,
            app_name: "DeepSeek Harness",
            messages: ZH,
            entered_workspace: true,
            mandatory_blocking: false,
            development: false,
            shortcuts: &shortcuts(),
        };
        let menu = application_menu(&input);
        assert_eq!(menu.len(), 2);
        assert!(
            menu.iter()
                .all(|item| !item.visible && item.role == Some("toggleDevTools"))
        );
        assert_eq!(menu[1].accelerator, Some("F12"));

        let items = application_items(&input);
        assert_eq!(items[0].action, Some(MenuAction::ShowAbout));
        assert_eq!(items[4].label.as_deref(), Some(ZH.cli_command_menu));
        assert_eq!(
            items.last().unwrap().label.as_deref(),
            Some(ZH.exit_application)
        );

        let edit = windows_edit_popup_items(ZH);
        assert_eq!(edit[0].label.as_deref(), Some(ZH.undo));
        assert_eq!(edit[0].accelerator, Some("Ctrl+Z"));
        assert_eq!(edit[3].label.as_deref(), Some(ZH.cut));
        assert_eq!(edit[7].label.as_deref(), Some(ZH.select_all));
        assert_eq!(edit[7].accelerator, Some("Ctrl+A"));
    }

    #[test]
    fn mandatory_blocks_settings_without_changing_menu_order() {
        let input = ApplicationMenuInput {
            platform: DesktopPlatform::Linux,
            app_name: "DeepSeek Harness",
            messages: EN,
            entered_workspace: true,
            mandatory_blocking: true,
            development: false,
            shortcuts: &shortcuts(),
        };
        let items = application_items(&input);
        assert!(!items[2].enabled);
        assert_eq!(items.last().unwrap().role, Some("quit"));
        assert_eq!(items.last().unwrap().label.as_deref(), None);
    }
}
