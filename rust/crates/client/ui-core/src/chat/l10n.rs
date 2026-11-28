//! String-language compatibility adapter over the typed chat locale tables.

use crate::chat::locale;
use crate::locale::Locale;

fn locale(language: &str) -> Locale {
    Locale::from_tag(language).unwrap_or_default()
}

/// Message for `key` in `language`, falling back to English, then the `zh` key-set source.
pub fn lookup(language: &str, key: &str) -> Option<&'static str> {
    locale::lookup(locale(language), key)
}

/// Translate `key` and substitute `{name}` placeholders; a missing key renders as `chat:key`.
pub fn t(language: &str, key: &str, args: &[(&str, &str)]) -> String {
    let args: Vec<(&str, String)> = args
        .iter()
        .map(|(name, value)| (*name, (*value).to_owned()))
        .collect();
    locale::t_with(locale(language), key, &args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_key_is_visible() {
        assert!(t("en", "__missing__", &[]).ends_with(":__missing__"));
    }
}
