//! Copy owned by the Quote interaction plugin.
//!
//! Port of `packages/session/message-quotes/src/client/locales.ts`. The
//! generated catalog in `dsh-ui-prelude` only carries the `common`, `sidebar`,
//! and `conversation` namespaces, so the `messageQuotes` dictionary lives here
//! with the same key set and fallback order (active locale → English → the
//! Simplified Chinese key-set source).

use dsh_ui_prelude::Locale;

/// Quote plugin dictionary namespace (`NS`).
pub const NS: &str = "messageQuotes";

/// The single copy key of the namespace (`MessageQuotesKey`).
pub const QUOTE_ADD_KEY: &str = "quote.add";

/// Exact locale-owned copy for `quote.add`, the floating selection action.
pub const fn quote_add_copy(locale: Locale) -> &'static str {
    match locale {
        Locale::Zh => "引用文本",
        Locale::En => "Quote text",
        Locale::Ja => "テキストを引用",
        Locale::Es => "Texto de cotización",
        Locale::Fr => "Texte de citation",
        Locale::De => "Zitattext",
        Locale::Ru => "Текст цитаты",
        Locale::Pt => "Citação de texto",
    }
}

/// Dictionary entries in registration order (`{ zh, en, ja, es, fr, de, ru, pt }`).
pub const DICTIONARIES: &[(Locale, &str, &str)] = &[
    (Locale::Zh, QUOTE_ADD_KEY, "引用文本"),
    (Locale::En, QUOTE_ADD_KEY, "Quote text"),
    (Locale::Ja, QUOTE_ADD_KEY, "テキストを引用"),
    (Locale::Es, QUOTE_ADD_KEY, "Texto de cotización"),
    (Locale::Fr, QUOTE_ADD_KEY, "Texte de citation"),
    (Locale::De, QUOTE_ADD_KEY, "Zitattext"),
    (Locale::Ru, QUOTE_ADD_KEY, "Текст цитаты"),
    (Locale::Pt, QUOTE_ADD_KEY, "Citação de texto"),
];

/// Look up one namespaced key with oracle fallback order; a missing key renders
/// as `namespace:key`, matching the shared catalog's visible-gap behavior.
pub fn t(locale: Locale, key: &str) -> String {
    for candidate in [locale, Locale::En, Locale::Zh] {
        if let Some((_, _, message)) = DICTIONARIES
            .iter()
            .find(|(l, k, _)| *l == candidate && *k == key)
        {
            return (*message).to_string();
        }
    }
    format!("{NS}:{key}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_locale_has_exact_oracle_copy() {
        assert_eq!(quote_add_copy(Locale::En), "Quote text");
        assert_eq!(quote_add_copy(Locale::Zh), "引用文本");
        assert_eq!(quote_add_copy(Locale::Ja), "テキストを引用");
        assert_eq!(quote_add_copy(Locale::Es), "Texto de cotización");
        assert_eq!(quote_add_copy(Locale::Fr), "Texte de citation");
        assert_eq!(quote_add_copy(Locale::De), "Zitattext");
        assert_eq!(quote_add_copy(Locale::Ru), "Текст цитаты");
        assert_eq!(quote_add_copy(Locale::Pt), "Citação de texto");
    }

    #[test]
    fn lookup_falls_back_and_marks_gaps() {
        assert_eq!(t(Locale::Fr, QUOTE_ADD_KEY), "Texte de citation");
        assert_eq!(t(Locale::En, "missing"), "messageQuotes:missing");
        assert_eq!(DICTIONARIES.len(), 8);
    }
}
