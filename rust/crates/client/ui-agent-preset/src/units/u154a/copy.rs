//! `settings.agentPreset` copy (`locales.ts` + `guide-locales.ts`) with the client
//! catalog's fallback order: active language, English, then the `namespace:key` marker.

use dsh_ui_prelude::gpui::SharedString;
use dsh_ui_prelude::locale::{Catalog, Locale, PresentationCopy, PresentationLocalizer};

use super::locales_data::{KEYS, MESSAGES};

/// Locale namespace registered by the plugin (`ctx.locale.register('settings.agentPreset', …)`).
pub const NAMESPACE: &str = "settings.agentPreset";

/// Localized lookup for this namespace; `common` chrome (code-block toolbar) comes from the prelude catalog.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AgentPresetCopy {
    pub locale: Locale,
}

impl AgentPresetCopy {
    pub fn new(locale: Locale) -> Self {
        Self { locale }
    }

    /// Whether `key` belongs to the namespace's typed key set.
    pub fn has_key(key: &str) -> bool {
        KEYS.contains(&key)
    }

    fn lookup(&self, key: &str) -> Option<&'static str> {
        [self.locale, Locale::En].iter().find_map(|l| {
            MESSAGES
                .iter()
                .find(|(lang, k, _)| *lang == l.code() && *k == key)
                .map(|(_, _, m)| *m)
        })
    }

    /// `t(key)`; a key absent from every dictionary renders as `settings.agentPreset:key`.
    pub fn t(&self, key: &str) -> SharedString {
        match self.lookup(key) {
            Some(message) => message.into(),
            None => format!("{NAMESPACE}:{key}").into(),
        }
    }

    /// `t(key, { name: value })` with `{name}` placeholders.
    pub fn t_with(&self, key: &str, args: &[(&str, &str)]) -> SharedString {
        let mut message = self.t(key).to_string();
        for (name, value) in args {
            message = message.replace(&format!("{{{name}}}"), value);
        }
        message.into()
    }

    /// Code-block toolbar copy for the guide's Markdown (`codeBlock.title`, `.wrap`, `.unwrap`).
    pub fn code_block(&self, key: PresentationCopy) -> SharedString {
        Catalog::new(self.locale).presentation_copy(key)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_dictionary_covers_every_key() {
        for locale in Locale::ALL {
            for key in KEYS {
                assert!(
                    MESSAGES
                        .iter()
                        .any(|(l, k, _)| *l == locale.code() && k == key),
                    "{} {key}",
                    locale.code()
                );
            }
        }
    }

    #[test]
    fn oracle_copy_and_placeholders() {
        let en = AgentPresetCopy::new(Locale::En);
        assert_eq!(en.t("nav"), "Agent presets");
        assert_eq!(en.t("inUse"), "New task default");
        assert_eq!(
            en.t_with("switchRefused", &[("name", "PTC mode"), ("reason", "busy")]),
            "Could not switch to PTC mode: busy"
        );
        assert_eq!(AgentPresetCopy::new(Locale::Zh).t("nav"), "Agent 预设");
        assert_eq!(en.t("missing"), "settings.agentPreset:missing");
    }
}
