//! Plugin Manager copy is owned by the sibling locale catalog.

use dsh_ui_prelude::Locale;

use super::super::u159a::PluginManagerLocaleKey;

/// Resolve keys from the complete Plugins namespace for each supported language.
pub fn lookup(locale: Locale, key: &str) -> Option<&'static str> {
    PluginManagerLocaleKey::from_key(key).map(|key| key.template(locale))
}
