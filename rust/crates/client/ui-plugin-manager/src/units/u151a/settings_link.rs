//! The Settings entry that opens the Plugins manager, ported from
//! `plugins-settings-link.ts`: the More menu and the Settings navigation
//! share one labeled link whose activation navigates to the Plugins page.

use dsh_ui_prelude::gpui::SharedString;

use super::page::PageCopy;

/// Slot path the Plugins page registers into, mirroring the oracle's
/// settings navigation entry.
pub const PLUGINS_SETTINGS_SLOT: &str = "settings.plugins";

/// The settings navigation entry: localized label plus its target tab.
pub struct SettingsLink {
    pub label: SharedString,
    pub tab: String,
}

/// Compose the link the Settings navigation renders. `tab` is the oracle's
/// stable plugins tab id the shell navigates to on activation.
pub fn plugins_settings_link(copy: &PageCopy) -> SettingsLink {
    SettingsLink {
        label: copy.t("manager.settings.link"),
        tab: "plugins".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_targets_plugins_tab() {
        let copy = PageCopy {
            language: "en".to_owned(),
        };
        let link = plugins_settings_link(&copy);
        assert_eq!(link.tab, "plugins");
    }
}
