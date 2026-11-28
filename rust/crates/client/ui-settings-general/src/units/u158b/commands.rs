//! Native `settings.open` command contract.

use dsh_ui_prelude::Platform;

use super::super::u158a::SettingsShortcutPresentation;

/// Physical-key default mirroring the shortcuts-service profile matrix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsOpenDefault {
    pub profile: &'static str,
    pub code: &'static str,
    pub modifiers: &'static [&'static str],
}

/// Static command metadata. Activation behavior lives in the shell because GPUI
/// owns modal state, but the command identity, aliases, regions, modal
/// participation, and profile defaults are the same contract as the oracle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsOpenCommand {
    pub id: &'static str,
    pub label_key: &'static str,
    pub aliases: &'static [&'static str],
    pub regions: &'static [&'static str],
    pub modals: &'static [&'static str],
    pub defaults: &'static [SettingsOpenDefault],
}

pub const SETTINGS_OPEN_COMMAND: SettingsOpenCommand = SettingsOpenCommand {
    id: "settings.open",
    label_key: "shortcut.open",
    aliases: &["settings", "preferences"],
    regions: &["page", "editable", "terminal"],
    modals: &["settings"],
    defaults: &[
        SettingsOpenDefault {
            profile: "desktop:macos",
            code: "Comma",
            modifiers: &["primary"],
        },
        SettingsOpenDefault {
            profile: "desktop:windows",
            code: "Comma",
            modifiers: &["primary"],
        },
        SettingsOpenDefault {
            profile: "desktop:linux",
            code: "Comma",
            modifiers: &["primary"],
        },
        SettingsOpenDefault {
            profile: "web:macos",
            code: "Comma",
            modifiers: &["primary", "alt"],
        },
        SettingsOpenDefault {
            profile: "web:windows",
            code: "Comma",
            modifiers: &["primary", "alt"],
        },
    ],
};

/// Modal decision exactly matching the oracle resolver: any foreground modal
/// other than Settings blocks the command, while Settings itself is toggled shut.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsOpenResolution {
    Open,
    CloseSettings,
    BlockedModal,
}

pub fn resolve_settings_open(modal: Option<&str>) -> SettingsOpenResolution {
    match modal {
        None => SettingsOpenResolution::Open,
        Some("settings") => SettingsOpenResolution::CloseSettings,
        Some(_) => SettingsOpenResolution::BlockedModal,
    }
}

/// Default effective keycaps and ARIA text for this desktop platform. User
/// configuration can replace these values through the shortcuts-service catalog;
/// this function is the no-override fallback. The desktop default is the
/// contract's single primary-plus-comma binding, so platform expansion is exact.
pub fn settings_open_shortcut(platform: Platform) -> SettingsShortcutPresentation {
    let profile = match platform {
        Platform::MacOs => "desktop:macos",
        Platform::Windows => "desktop:windows",
        Platform::Linux => "desktop:linux",
    };
    let default = SETTINGS_OPEN_COMMAND
        .defaults
        .iter()
        .find(|row| row.profile == profile)
        .expect("settings.open desktop default");
    assert_eq!(default.code, "Comma");
    assert_eq!(default.modifiers, ["primary"]);
    let (keys, aria) = match platform {
        Platform::MacOs => (vec!["⌘".to_owned(), ",".to_owned()], "Meta+,"),
        Platform::Windows => (
            vec!["Ctrl".to_owned(), "+".to_owned(), ",".to_owned()],
            "Control+,",
        ),
        Platform::Linux => (vec!["Ctrl".to_owned(), ",".to_owned()], "Control+,"),
    };
    SettingsShortcutPresentation {
        aria: Some(aria.to_owned()),
        keys,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_contract_matches_oracle_shape() {
        assert_eq!(SETTINGS_OPEN_COMMAND.id, "settings.open");
        assert_eq!(SETTINGS_OPEN_COMMAND.aliases, ["settings", "preferences"]);
        assert_eq!(
            SETTINGS_OPEN_COMMAND.regions,
            ["page", "editable", "terminal"]
        );
        assert_eq!(SETTINGS_OPEN_COMMAND.modals, ["settings"]);
        assert_eq!(SETTINGS_OPEN_COMMAND.defaults.len(), 5);
        assert!(
            SETTINGS_OPEN_COMMAND
                .defaults
                .iter()
                .all(|row| row.code == "Comma")
        );
        assert_eq!(
            SETTINGS_OPEN_COMMAND
                .defaults
                .iter()
                .map(|row| row.profile)
                .collect::<Vec<_>>(),
            [
                "desktop:macos",
                "desktop:windows",
                "desktop:linux",
                "web:macos",
                "web:windows"
            ]
        );
    }

    #[test]
    fn oracle_modal_resolution_toggles_only_the_settings_modal() {
        assert_eq!(resolve_settings_open(None), SettingsOpenResolution::Open);
        assert_eq!(
            resolve_settings_open(Some("settings")),
            SettingsOpenResolution::CloseSettings
        );
        assert_eq!(
            resolve_settings_open(Some("platform")),
            SettingsOpenResolution::BlockedModal
        );
        assert_eq!(
            resolve_settings_open(Some("other")),
            SettingsOpenResolution::BlockedModal
        );
    }

    #[test]
    fn presentation_uses_the_shared_platform_keycap_and_aria_contract() {
        let mac = settings_open_shortcut(Platform::MacOs);
        assert_eq!(mac.keys, ["⌘", ","]);
        assert_eq!(mac.aria.as_deref(), Some("Meta+,"));

        let windows = settings_open_shortcut(Platform::Windows);
        assert_eq!(windows.keys, ["Ctrl", "+", ","]);
        assert_eq!(windows.aria.as_deref(), Some("Control+,"));

        let linux = settings_open_shortcut(Platform::Linux);
        assert_eq!(linux.keys, ["Ctrl", ","]);
        assert_eq!(linux.aria.as_deref(), Some("Control+,"));
    }
}
