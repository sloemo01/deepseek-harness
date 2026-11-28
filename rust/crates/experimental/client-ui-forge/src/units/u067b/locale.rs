//! Locale-owned forge copy facade.

pub use crate::units::u048a::locales::{KEY_COUNT, NS, copy, metadata};

/// Translate one key with named substitutions. Missing keys remain visible as the key itself,
/// matching the development fallback used by the native composite views.
pub fn translate(locale: &str, key: &str, params: &[(&str, &str)]) -> String {
    let mut text = copy(locale, key).unwrap_or(key).to_string();
    for (name, value) in params {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

/// Copy translator closure for component state machines.
pub fn translator(
    locale: impl Into<String>,
) -> impl FnMut(&str, &[(&str, &str)]) -> String + Clone {
    let locale = locale.into();
    move |key, params| translate(&locale, key, params)
}
