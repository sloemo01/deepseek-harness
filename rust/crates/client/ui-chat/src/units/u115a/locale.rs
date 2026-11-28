//! Chat-owned locale namespace and lookup over the canonical dictionaries in
//! [`super::locales`], the unit's single generated data file.

use dsh_ui_prelude::Locale;

use crate::units::u115a::locales::MESSAGES;

pub const NS: &str = "chat";

fn raw_lookup(locale: Locale, key: &str) -> Option<&'static str> {
    let language = locale.code();
    MESSAGES.iter().find_map(|(lang, candidate, message)| {
        (*lang == language && *candidate == key).then_some(*message)
    })
}

/// Locale lookup with the web client's effective fallback chain: active locale,
/// English, then the zh key-set source of truth.
pub fn lookup(locale: Locale, key: &str) -> Option<&'static str> {
    raw_lookup(locale, key)
        .or_else(|| raw_lookup(Locale::En, key))
        .or_else(|| raw_lookup(Locale::Zh, key))
}

/// Look up a shared common key through the UI foundation catalog. Chat mirrors
/// the web client composition, where shared number/copy copy is namespace-owned
/// outside the feature dictionary.
pub fn common_lookup(locale: Locale, key: &str) -> Option<String> {
    dsh_ui_prelude::locale::Catalog::new(locale)
        .lookup("common", key)
        .map(str::to_owned)
}

pub fn common_t(locale: Locale, key: &str) -> String {
    common_lookup(locale, key).unwrap_or_else(|| format!("common:{key}"))
}

/// Translate; a missing key renders as `chat:key` so gaps stay visible in development.
pub fn t(locale: Locale, key: &str) -> String {
    lookup(locale, key)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("chat:{key}"))
}

/// Translate and substitute `{name}` placeholders in caller order.
pub fn t_with(locale: Locale, key: &str, args: &[(&str, String)]) -> String {
    let mut message = t(locale, key);
    for (name, value) in args {
        message = message.replace(&format!("{{{name}}}"), value);
    }
    message
}

/// English uses one/other plural keys; zh and the other shipped locales use the
/// same key shape because the source dictionaries retain the English key set.
pub fn plural_key(base: &str, count: u64) -> String {
    format!("{base}.{}", if count == 1 { "one" } else { "other" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_source_locales_expose_the_complete_key_set() {
        let expected = MESSAGES.iter().filter(|(lang, _, _)| *lang == "en").count();
        assert_eq!(expected, 210);
        for language in ["zh", "ja", "es", "fr", "de", "ru", "pt"] {
            let mut keys: Vec<&str> = MESSAGES
                .iter()
                .filter(|(lang, _, _)| *lang == language)
                .map(|(_, key, _)| *key)
                .collect();
            keys.sort_unstable();
            let mut en_keys: Vec<&str> = MESSAGES
                .iter()
                .filter(|(lang, _, _)| *lang == "en")
                .map(|(_, key, _)| *key)
                .collect();
            en_keys.sort_unstable();
            assert_eq!(keys, en_keys, "{language} key set");
        }
    }

    #[test]
    fn substitutions_use_braced_names() {
        assert_eq!(
            t_with(
                Locale::En,
                "chat.turnNavigation.turn",
                &[("turn", "7".into())]
            ),
            "Turn 7"
        );
    }
}
