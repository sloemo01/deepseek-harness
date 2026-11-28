//! The `settings.agentPreset` locale namespace.

use dsh_ui_prelude::Locale;

pub use super::locales_data::{GUIDE_KEYS, KEYS, MESSAGES};

/// Namespace these surfaces register (`LocaleNamespaceMap['settings.agentPreset']`).
pub const LOCALE_NAMESPACE: &str = "settings.agentPreset";

/// Look a key up in one language, falling back to English, then Chinese (the
/// same chain as the shared `Catalog`).
pub fn message(locale: Locale, key: &str) -> Option<&'static str> {
    [locale, Locale::En, Locale::Zh].iter().find_map(|l| {
        MESSAGES
            .iter()
            .find(|(language, k, _)| *language == l.code() && *k == key)
            .map(|(_, _, m)| *m)
    })
}

/// Every message of one language exactly as `ctx.locale.register` receives it.
pub fn dictionary(locale: Locale) -> impl Iterator<Item = (&'static str, &'static str)> {
    MESSAGES
        .iter()
        .filter(move |(language, _, _)| *language == locale.code())
        .map(|(_, k, m)| (*k, *m))
}

/// The bound translator the controllers use (`ctx.locale.bind('settings.agentPreset')`).
pub trait PresetCopy {
    /// Translate one key; a missing key renders as `settings.agentPreset:key`.
    fn t(&self, key: &str) -> String;

    /// Translate and substitute `{name}` placeholders (`switchRefused`).
    fn t_with(&self, key: &str, args: &[(&str, &str)]) -> String {
        let mut text = self.t(key);
        for (name, value) in args {
            text = text.replace(&format!("{{{name}}}"), value);
        }
        text
    }
}

/// [`PresetCopy`] over the embedded dictionaries for one language.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AgentPresetCopy {
    /// Active UI language.
    pub locale: Locale,
}

impl PresetCopy for AgentPresetCopy {
    fn t(&self, key: &str) -> String {
        message(self.locale, key).map_or_else(|| format!("{LOCALE_NAMESPACE}:{key}"), str::to_owned)
    }
}
