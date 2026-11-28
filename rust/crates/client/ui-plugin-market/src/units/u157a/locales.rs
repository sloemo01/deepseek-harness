//! Copy resolution for the Discover tab dictionaries (`locales.ts`).
//!
//! The dictionary tables live in the per-language `locale_*` modules. Lookup
//! falls back to English when a language misses a key, mirroring the renderer's
//! fallback chain; interpolation replaces `{name}` holes as the framework's
//! `t` does.

use super::{
    locale_de, locale_en, locale_es, locale_fr, locale_ja, locale_pt, locale_ru, locale_zh,
};

fn table(language: &str) -> &'static [(&'static str, &'static str)] {
    let primary = language.split(['-', '_']).next().unwrap_or(language);
    match primary.to_ascii_lowercase().as_str() {
        "de" => locale_de::MESSAGES,
        "es" => locale_es::MESSAGES,
        "fr" => locale_fr::MESSAGES,
        "ja" => locale_ja::MESSAGES,
        "pt" => locale_pt::MESSAGES,
        "ru" => locale_ru::MESSAGES,
        "zh" => locale_zh::MESSAGES,
        _ => locale_en::MESSAGES,
    }
}

fn scan(messages: &'static [(&'static str, &'static str)], key: &str) -> Option<&'static str> {
    messages
        .binary_search_by_key(&key, |(k, _)| *k)
        .map(|i| messages[i].1)
        .ok()
}

/// The raw template of a copy key in a language, or English when the language
/// table lacks it. `None` means no dictionary carries the key, which the
/// dictionaries' completeness makes a programming error.
pub fn template(language: &str, key: &str) -> Option<&'static str> {
    scan(table(language), key).or_else(|| scan(locale_en::MESSAGES, key))
}

/// Format a copy key with `{name}` interpolation. Holes without a value are
/// kept verbatim, as the framework's `t` leaves unknown keys untouched.
pub fn message(language: &str, key: &str, values: &[(&str, &str)]) -> String {
    let Some(template) = template(language, key) else {
        // Unknown keys render as the key itself, as the framework's `t` does.
        return key.to_owned();
    };
    let mut result = String::new();
    let mut rest = template;
    while let Some((before, braces)) = rest.split_once('{') {
        result.push_str(before);
        if let Some((name, after)) = braces.split_once('}')
            && !name.is_empty()
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        {
            if let Some((_, value)) = values.iter().find(|(key, _)| *key == name) {
                result.push_str(value);
            } else {
                result.push('{');
                result.push_str(name);
                result.push('}');
            }
            rest = after;
            continue;
        }
        result.push('{');
        rest = braces;
    }
    result.push_str(rest);
    result
}
