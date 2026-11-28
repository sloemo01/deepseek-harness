//! Chat-owned locale namespace and dictionaries.

use dsh_ui_prelude::Locale;

use crate::units::u115a::locale_data;

pub const NS: &str = "chat";

fn table(locale: Locale) -> &'static [(&'static str, &'static str)] {
    match locale {
        Locale::En => locale_data::EN,
        Locale::Zh => locale_data::ZH,
        Locale::Ja => locale_data::JA,
        Locale::Es => locale_data::ES,
        Locale::Fr => locale_data::FR,
        Locale::De => locale_data::DE,
        Locale::Ru => locale_data::RU,
        Locale::Pt => locale_data::PT,
    }
}

fn raw_lookup(locale: Locale, key: &str) -> Option<&'static str> {
    table(locale)
        .iter()
        .find_map(|(candidate, message)| (*candidate == key).then_some(*message))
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
        let expected = locale_data::EN.len();
        assert_eq!(expected, 210);
        for table in [
            locale_data::ZH,
            locale_data::JA,
            locale_data::ES,
            locale_data::FR,
            locale_data::DE,
            locale_data::RU,
            locale_data::PT,
        ] {
            assert_eq!(table.len(), expected);
            for (key, _) in locale_data::EN {
                assert!(table.iter().any(|(candidate, _)| candidate == key), "{key}");
            }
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
