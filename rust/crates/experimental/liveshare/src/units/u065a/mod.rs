//! Migration unit `u065a` — Rust port of
//! `packages/experimental/liveshare/src/client/locales.ts`.
//!
//! The source module owns the LiveShare locale namespace: the `zh` key-set dictionary and its
//! seven sibling translations, the namespace constant, the `LiveshareKey` key domain, the
//! `ViewerTranslate` seat type, and the two refusal-copy helpers the viewer surfaces state. The
//! viewer reads its copy through the same dictionary the owner's dialogs register, so a reader's
//! chosen language — not the owner — decides what the page states.

mod tables;

pub use tables::{
    LIVESHARE_DE, LIVESHARE_EN, LIVESHARE_ES, LIVESHARE_FR, LIVESHARE_JA, LIVESHARE_KEYS,
    LIVESHARE_PT, LIVESHARE_RU, LIVESHARE_ZH,
};

/// Locale namespace owned by the LiveShare owner-side plugin (`NS` in the source).
pub const NS: &str = "liveshare";

/// Whether `key` belongs to this namespace's canonical key set.
///
/// This is the `Object.hasOwn(zh, key)` check the source helpers run: membership is decided by
/// the `zh` dictionary alone, never by the active language, so a key absent from a translation
/// still counts as known.
pub fn liveshare_key(key: &str) -> bool {
    LIVESHARE_ZH.iter().any(|(k, _)| *k == key)
}

/// Look up one key in one language table.
pub fn liveshare_copy(table: &[(&'static str, &'static str)], key: &str) -> Option<&'static str> {
    table.iter().find_map(|(k, v)| (*k == key).then_some(*v))
}

/// The language table for one product locale.
pub fn liveshare_table(locale: dsh_ui_prelude::Locale) -> &'static [(&'static str, &'static str)] {
    match locale {
        dsh_ui_prelude::Locale::En => LIVESHARE_EN,
        dsh_ui_prelude::Locale::Zh => LIVESHARE_ZH,
        dsh_ui_prelude::Locale::Ja => LIVESHARE_JA,
        dsh_ui_prelude::Locale::Es => LIVESHARE_ES,
        dsh_ui_prelude::Locale::Fr => LIVESHARE_FR,
        dsh_ui_prelude::Locale::De => LIVESHARE_DE,
        dsh_ui_prelude::Locale::Ru => LIVESHARE_RU,
        dsh_ui_prelude::Locale::Pt => LIVESHARE_PT,
    }
}

/// Substitute `{name}` placeholders the way the client locale service does: a placeholder whose
/// name appears in `params` is replaced, and one the caller did not name stays verbatim in the
/// output (`{name}`), matching the `replace(/\{(\w+)\}/g, …)` semantics of the source seat.
pub fn substitute_params(template: &str, params: &[(&str, &str)]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let valid = after.find('}').filter(|close| {
            *close > 0
                && after[..*close]
                    .chars()
                    .all(|c| c == '_' || c.is_ascii_alphanumeric())
        });
        match valid {
            Some(close) => {
                let name = &after[..close];
                match params.iter().find(|(n, _)| *n == name) {
                    Some((_, value)) => out.push_str(value),
                    None => {
                        out.push('{');
                        out.push_str(name);
                        out.push('}');
                    }
                }
                rest = &after[close + 1..];
            }
            None => {
                out.push('{');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out
}

/// Translate one key in `locale`, falling back to English, then to the key itself — the chain
/// the client locale service walks for this namespace's dictionaries — and substitute the
/// `{name}` template params when given.
pub fn liveshare_translate(
    locale: dsh_ui_prelude::Locale,
    key: &str,
    params: &[(&str, &str)],
) -> String {
    let template = liveshare_copy(liveshare_table(locale), key)
        .or_else(|| liveshare_copy(LIVESHARE_EN, key))
        .unwrap_or(key);
    if params.is_empty() {
        template.to_owned()
    } else {
        substitute_params(template, params)
    }
}

/// Translate seat bound to this package's namespace (`ViewerTranslate` in the source).
///
/// The source type is `Translate<LiveshareKey>` — `(key, params?) => string`; the refusal
/// helpers below only ever call it with the key, so the seat is modeled as the key-to-copy
/// function those helpers consume. Passing the seat explicitly keeps every helper independent
/// of where it is rendered, exactly as the source documents.
pub type ViewerTranslate<'a> = &'a (dyn Fn(&str) -> String + 'a);

/// Bind the translate seat for one product locale over these dictionaries.
///
/// This is the dictionary side of the client locale seat: the same tables the owner's dialogs
/// register, consulted in the active language with the English fallback.
pub fn bind_viewer_translate(locale: dsh_ui_prelude::Locale) -> impl Fn(&str) -> String {
    move |key| liveshare_translate(locale, key, &[])
}

/// Copy for one stable reason code the owner host or the Relay closed an ability with.
///
/// The Relay's capability answer carries one of its own stable codes — `fork-not-permitted`,
/// `share-stopped`, `share-expired`, `viewer-not-authorized` — and a code this build does not
/// know is stated as the code itself: the page never invents copy for a reason it was not told,
/// and never hides one it was.
pub fn viewer_reason_text(t: ViewerTranslate<'_>, code: &str) -> String {
    let key = format!("viewer.reason.{code}");
    if liveshare_key(&key) {
        t(&key)
    } else {
        code.to_owned()
    }
}

/// What this page states for one refusal it knows, and nothing for one it does not.
///
/// The reason is this page's own words for the stable code, with that code beside it so a reader
/// can quote what was refused. A code this build does not know stays unstated here, and the
/// surface then keeps the Host's message with its code.
pub fn viewer_refusal_text(t: ViewerTranslate<'_>, code: &str) -> Option<String> {
    let key = format!("viewer.reason.{code}");
    if !liveshare_key(&key) {
        return None;
    }
    Some(format!("{} ({code})", viewer_reason_text(t, code)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zh_t(key: &str) -> String {
        liveshare_translate(dsh_ui_prelude::Locale::Zh, key, &[])
    }

    #[test]
    fn namespace_is_liveshare() {
        assert_eq!(NS, "liveshare");
    }

    #[test]
    fn all_tables_carry_the_same_keys_in_declaration_order() {
        let zh_keys: Vec<&str> = LIVESHARE_ZH.iter().map(|(k, _)| *k).collect();
        assert_eq!(zh_keys, LIVESHARE_KEYS);
        for table in [
            LIVESHARE_EN,
            LIVESHARE_JA,
            LIVESHARE_ES,
            LIVESHARE_FR,
            LIVESHARE_DE,
            LIVESHARE_RU,
            LIVESHARE_PT,
        ] {
            let keys: Vec<&str> = table.iter().map(|(k, _)| *k).collect();
            assert_eq!(keys, zh_keys);
        }
    }

    #[test]
    fn tables_have_no_empty_values() {
        for locale in dsh_ui_prelude::Locale::ALL {
            for (key, value) in liveshare_table(locale) {
                assert!(!value.is_empty(), "{locale:?} key {key} is empty");
            }
        }
    }

    #[test]
    fn key_membership_uses_the_zh_dictionary() {
        assert!(liveshare_key("viewer.reason.share-stopped"));
        assert!(liveshare_key("header.action"));
        assert!(!liveshare_key("viewer.reason.invented-code"));
        assert!(!liveshare_key(""));
    }

    #[test]
    fn translate_falls_back_to_english_then_the_key() {
        assert_eq!(
            liveshare_translate(dsh_ui_prelude::Locale::En, "header.action", &[]),
            "Share"
        );
        assert_eq!(
            liveshare_translate(dsh_ui_prelude::Locale::Zh, "missing.key", &[]),
            "missing.key"
        );
    }

    #[test]
    fn unicode_escape_copy_is_the_decoded_character() {
        // The source writes `This share\u2019s …` in the en dictionary; the decoded copy
        // carries the right single quotation mark, never the literal escape sequence.
        let text =
            liveshare_translate(dsh_ui_prelude::Locale::En, "viewer.reason.unconfirmed", &[]);
        assert!(text.contains('\u{2019}'), "{text}");
        assert!(!text.contains("\\u2019"), "{text}");
    }

    #[test]
    fn substitution_replaces_named_params_and_keeps_unnamed_verbatim() {
        let text = liveshare_translate(
            dsh_ui_prelude::Locale::En,
            "viewer.sharedBy",
            &[("owner", "Ada"), ("title", "Demo")],
        );
        assert_eq!(text, "Shared by Ada · Demo");
        let partial = liveshare_translate(
            dsh_ui_prelude::Locale::En,
            "viewer.sharedBy",
            &[("owner", "Ada")],
        );
        assert_eq!(partial, "Shared by Ada · {title}");
    }

    #[test]
    fn substitution_without_params_returns_the_template() {
        let template = liveshare_translate(dsh_ui_prelude::Locale::En, "viewer.sharedBy", &[]);
        assert_eq!(template, "Shared by {owner} · {title}");
    }

    #[test]
    fn viewer_reason_text_translates_known_codes() {
        let t = bind_viewer_translate(dsh_ui_prelude::Locale::En);
        assert_eq!(viewer_reason_text(&t, "share-stopped"), "Sharing stopped");
    }

    #[test]
    fn viewer_reason_text_states_unknown_codes_as_themselves() {
        let t = bind_viewer_translate(dsh_ui_prelude::Locale::En);
        assert_eq!(viewer_reason_text(&t, "brand-new-code"), "brand-new-code");
    }

    #[test]
    fn viewer_reason_text_uses_the_seat_language() {
        let t = bind_viewer_translate(dsh_ui_prelude::Locale::Zh);
        assert_eq!(
            viewer_reason_text(&t, "share-stopped"),
            zh_t("viewer.reason.share-stopped")
        );
    }

    #[test]
    fn viewer_refusal_text_pairs_the_reason_with_the_code() {
        let t = bind_viewer_translate(dsh_ui_prelude::Locale::En);
        assert_eq!(
            viewer_refusal_text(&t, "share-expired"),
            Some("The share expired (share-expired)".to_owned())
        );
    }

    #[test]
    fn viewer_refusal_text_is_none_for_unknown_codes() {
        let t = bind_viewer_translate(dsh_ui_prelude::Locale::En);
        assert_eq!(viewer_refusal_text(&t, "brand-new-code"), None);
    }
}
