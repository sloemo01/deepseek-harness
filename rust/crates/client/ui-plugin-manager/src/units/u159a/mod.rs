//! Migration unit `u159a`: plugin management interface copy
//! (`packages/client/ui-plugin-manager/src/client/locales.ts`).
//!
//! The eight dictionaries are preserved verbatim as static tables indexed by
//! [`PluginManagerLocaleKey`]. [`PluginManagerCopy`] reproduces the Web client's
//! `ctx.locale.bind('pluginManager')` translate function: the active language,
//! then its declared fallback (`en`), then the `common` namespace through the
//! caller's [`CommonLookup`], then the bare key; `{name}` placeholders are
//! replaced in one pass and unknown placeholders stay verbatim.

mod dictionaries;
mod keys;

use dsh_ui_prelude::Locale;
use dsh_ui_prelude::gpui::{App, SharedString};
use dsh_ui_prelude::locale::Catalog;

pub use dictionaries::{INSTALL_GIT_EXAMPLE, INSTALL_PATH_EXAMPLE};
pub use keys::{KEY_COUNT, PluginManagerLocaleKey};

/// Dictionary namespace owned by the plugin manager (`NS`).
pub const NS: &str = "pluginManager";

/// Namespace consulted after this namespace misses a key (`COMMON_NS`).
pub const COMMON_NS: &str = "common";

/// The complete dictionary registered for `locale`.
pub fn dictionary(locale: Locale) -> &'static [&'static str; KEY_COUNT] {
    match locale {
        Locale::Zh => &dictionaries::ZH,
        Locale::En => &dictionaries::EN,
        Locale::Ja => &dictionaries::JA,
        Locale::Es => &dictionaries::ES,
        Locale::Fr => &dictionaries::FR,
        Locale::De => &dictionaries::DE,
        Locale::Ru => &dictionaries::RU,
        Locale::Pt => &dictionaries::PT,
    }
}

/// The language's per-key fallback chain; every built-in language falls back to English.
pub fn fallback_chain(locale: Locale) -> &'static [Locale] {
    match locale {
        Locale::En => &[Locale::En],
        Locale::Zh => &[Locale::Zh, Locale::En],
        Locale::Ja => &[Locale::Ja, Locale::En],
        Locale::Es => &[Locale::Es, Locale::En],
        Locale::Fr => &[Locale::Fr, Locale::En],
        Locale::De => &[Locale::De, Locale::En],
        Locale::Ru => &[Locale::Ru, Locale::En],
        Locale::Pt => &[Locale::Pt, Locale::En],
    }
}

/// Every `(namespace, language, key, message)` row, the shape of
/// `dsh_ui_prelude::generated::locales::MESSAGES`, so an integrated catalog can
/// register this namespace (`ctx.locale.register(NS, { zh, en, ... })`).
pub fn messages() -> impl Iterator<Item = (&'static str, &'static str, &'static str, &'static str)>
{
    Locale::ALL.into_iter().flat_map(|locale| {
        let table = dictionary(locale);
        PluginManagerLocaleKey::ALL
            .into_iter()
            .map(move |key| (NS, locale.code(), key.as_str(), table[key as usize]))
    })
}

impl PluginManagerLocaleKey {
    /// Parse a dictionary key spelled as in TypeScript.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|k| k.as_str() == key)
    }

    /// The template for this key in `locale` (always present: dictionaries are complete).
    pub fn template(self, locale: Locale) -> &'static str {
        dictionary(locale)[self as usize]
    }
}

/// Lookup in the shared `common` namespace, used only for keys this
/// namespace does not own.
pub trait CommonLookup {
    /// The `common` message for `key`, walking `chain` (active language first).
    fn common(&self, chain: &[Locale], key: &str) -> Option<&str>;
}

/// No shared namespace: unknown keys render as themselves.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoCommon;

impl CommonLookup for NoCommon {
    fn common(&self, _chain: &[Locale], _key: &str) -> Option<&str> {
        None
    }
}

/// The foundation catalog resolves `common` through its own active language
/// and fallbacks; `chain` is expected to start with that active language.
impl CommonLookup for Catalog {
    fn common(&self, _chain: &[Locale], key: &str) -> Option<&str> {
        self.lookup(COMMON_NS, key)
    }
}

/// Replace `{name}` placeholders (`\w+` names) in one left-to-right pass.
/// A placeholder without a matching parameter, and text produced by a
/// substitution, stay verbatim.
pub fn interpolate(template: &str, params: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let name_len = after
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(after.len());
        if name_len > 0 && after[name_len..].starts_with('}') {
            let name = &after[..name_len];
            match params.iter().find(|(n, _)| *n == name) {
                Some((_, value)) => out.push_str(value),
                None => {
                    out.push('{');
                    out.push_str(name);
                    out.push('}');
                }
            }
            rest = &after[name_len + 1..];
        } else {
            out.push('{');
            rest = after;
        }
    }
    out.push_str(rest);
    out
}

/// The plugin manager's bound translate function for one active language.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginManagerCopy {
    locale: Locale,
}

impl PluginManagerCopy {
    /// Bind to an active language.
    pub const fn new(locale: Locale) -> Self {
        Self { locale }
    }

    /// Bind to the language of the installed foundation [`Catalog`].
    pub fn from_app(cx: &App) -> Self {
        Self::new(cx.global::<Catalog>().locale())
    }

    /// The bound active language.
    pub const fn locale(self) -> Locale {
        self.locale
    }

    /// `t(key)`: the active language's message, or the first fallback that has one.
    pub fn t(self, key: PluginManagerLocaleKey) -> SharedString {
        self.template(key).into()
    }

    /// `t(key, params)` with `{name}` substitution.
    pub fn t_with(self, key: PluginManagerLocaleKey, params: &[(&str, &str)]) -> SharedString {
        interpolate(self.template(key), params).into()
    }

    /// The raw template the fallback chain resolves for `key`.
    pub fn template(self, key: PluginManagerLocaleKey) -> &'static str {
        // Every chain member carries the full key set, so the first entry answers.
        key.template(fallback_chain(self.locale)[0])
    }

    /// Untyped `t(key, params)`: this namespace, then `common`, then the key itself.
    pub fn t_key(
        self,
        key: &str,
        params: Option<&[(&str, &str)]>,
        common: &impl CommonLookup,
    ) -> String {
        let template = match PluginManagerLocaleKey::from_key(key) {
            Some(typed) => self.template(typed),
            None => common
                .common(fallback_chain(self.locale), key)
                .unwrap_or(key),
        };
        match params {
            None => template.to_owned(),
            Some(params) => interpolate(template, params),
        }
    }
}

/// `t(key)` for the plugin manager namespace from any GPUI context.
pub trait PluginManagerLocalize {
    /// Translate a typed key in the active language.
    fn plugin_manager_t(&self, key: PluginManagerLocaleKey) -> SharedString;
    /// Translate a typed key and substitute `{name}` placeholders.
    fn plugin_manager_t_with(
        &self,
        key: PluginManagerLocaleKey,
        params: &[(&str, &str)],
    ) -> SharedString;
}

impl PluginManagerLocalize for App {
    fn plugin_manager_t(&self, key: PluginManagerLocaleKey) -> SharedString {
        PluginManagerCopy::from_app(self).t(key)
    }

    fn plugin_manager_t_with(
        &self,
        key: PluginManagerLocaleKey,
        params: &[(&str, &str)],
    ) -> SharedString {
        PluginManagerCopy::from_app(self).t_with(key, params)
    }
}

#[cfg(test)]
mod tests;
