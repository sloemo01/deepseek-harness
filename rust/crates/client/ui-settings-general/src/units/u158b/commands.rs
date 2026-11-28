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

pub fn settings_open_shortcut(platform: Platform) -> SettingsShortcutPresentation {
    let keys = if platform == Platform::MacOs {
        vec!["⌘".to_owned(), ",".to_owned()]
    } else {
        vec!["Ctrl".to_owned(), ",".to_owned()]
    };
    SettingsShortcutPresentation {
        aria: Some(keys.join("+")),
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
    }
}
