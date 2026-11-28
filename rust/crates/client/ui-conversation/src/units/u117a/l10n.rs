//! Lookup over this package's locale dictionaries with the client fallback chain.

use super::locales::MESSAGES;

/// Message for `key` in `language`, falling back to English, then the `zh` key-set source.
pub fn lookup(language: &str, key: &str) -> Option<&'static str> {
    [language, "en", "zh"].iter().find_map(|lang| {
        MESSAGES
            .iter()
            .find(|(l, k, _)| l == lang && *k == key)
            .map(|(_, _, m)| *m)
    })
}

/// Translate `key` and substitute `{name}` placeholders; a missing key renders as `namespace:key`.
pub fn t(language: &str, key: &str, args: &[(&str, &str)]) -> String {
    let Some(message) = lookup(language, key) else {
        return format!("{}:{key}", super::locales::NS);
    };
    args.iter().fold(message.to_string(), |acc, (name, value)| {
        acc.replace(&format!("{{{name}}}"), value)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_has_only_known_keys() {
        for (lang, key, _) in MESSAGES {
            assert!(
                MESSAGES.iter().any(|(l, k, _)| *l == "zh" && k == key) || *lang == "zh",
                "{lang}:{key} missing from zh key set"
            );
        }
    }

    #[test]
    fn missing_key_is_visible() {
        assert!(t("en", "__missing__", &[]).ends_with(":__missing__"));
    }
}
