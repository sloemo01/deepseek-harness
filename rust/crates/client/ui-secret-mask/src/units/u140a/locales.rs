//! `secretMask` dictionaries for the per-credential reveal control.
//!
//! Ported from `packages/client/ui-secret-mask/src/client/locales.ts`. The zh
//! dictionary is the key-set source of truth; every other dictionary is
//! checked complete against it.

use dsh_ui_prelude::Locale;

/// Dictionary namespace owned by this plugin.
pub const NS: &str = "secretMask";

/// Accessible name of the control that reveals one masked credential.
pub const SECRET_REVEAL: &str = "secret.reveal";
/// Accessible name of the control that hides it again.
pub const SECRET_HIDE: &str = "secret.hide";

/// Simplified Chinese dictionary (the key-set source of truth).
pub const ZH: &[(&str, &str)] = &[(SECRET_REVEAL, "显示密钥"), (SECRET_HIDE, "隐藏密钥")];

/// English dictionary, checked complete against the zh key set.
pub const EN: &[(&str, &str)] = &[(SECRET_REVEAL, "Show secret"), (SECRET_HIDE, "Hide secret")];

/// Japanese copy.
pub const JA: &[(&str, &str)] = &[
    (SECRET_REVEAL, "シークレットを表示"),
    (SECRET_HIDE, "シークレットを隠す"),
];

/// Spanish dictionary.
pub const ES: &[(&str, &str)] = &[
    (SECRET_REVEAL, "Mostrar secreto"),
    (SECRET_HIDE, "Ocultar secreto"),
];

/// French dictionary.
pub const FR: &[(&str, &str)] = &[
    (SECRET_REVEAL, "Afficher le secret"),
    (SECRET_HIDE, "Cacher le secret"),
];

/// German dictionary.
pub const DE: &[(&str, &str)] = &[
    (SECRET_REVEAL, "Geheimnis zeigen"),
    (SECRET_HIDE, "Geheimnis verbergen"),
];

/// Russian dictionary.
pub const RU: &[(&str, &str)] = &[
    (SECRET_REVEAL, "Показать секрет"),
    (SECRET_HIDE, "Скрыть секрет"),
];

/// Portuguese dictionary.
pub const PT: &[(&str, &str)] = &[
    (SECRET_REVEAL, "Mostrar segredo"),
    (SECRET_HIDE, "Ocultar segredo"),
];

/// The dictionary registered for each locale, keyed by locale code.
pub fn dictionary(locale: Locale) -> &'static [(&'static str, &'static str)] {
    match locale {
        Locale::Zh => ZH,
        Locale::En => EN,
        Locale::Ja => JA,
        Locale::Es => ES,
        Locale::Fr => FR,
        Locale::De => DE,
        Locale::Ru => RU,
        Locale::Pt => PT,
    }
}

/// Translate `key` in `locale`. The TypeScript locale runtime falls back
/// through the registered chain; here every dictionary is complete, so a
/// missing key falls back to English and then zh, mirroring the catalog's
/// fallback order. A key outside the zh key set renders empty; the runtime
/// catalog's `namespace:key` missing-key display belongs to the locale
/// integration layer.
pub fn t(locale: Locale, key: &str) -> &'static str {
    for fallback in [dictionary(locale), EN, ZH] {
        if let Some((_, message)) = fallback.iter().find(|(k, _)| *k == key) {
            return message;
        }
    }
    ""
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_dictionary_covers_the_zh_key_set() {
        for locale in Locale::ALL {
            for &(key, _) in ZH {
                assert!(
                    dictionary(locale).iter().any(|(k, _)| *k == key),
                    "{:?} misses {key}",
                    locale
                );
            }
        }
    }

    #[test]
    fn copies_match_the_typescript_dictionaries() {
        assert_eq!(t(Locale::Zh, SECRET_REVEAL), "显示密钥");
        assert_eq!(t(Locale::Zh, SECRET_HIDE), "隐藏密钥");
        assert_eq!(t(Locale::En, SECRET_REVEAL), "Show secret");
        assert_eq!(t(Locale::En, SECRET_HIDE), "Hide secret");
        assert_eq!(t(Locale::Ja, SECRET_REVEAL), "シークレットを表示");
        assert_eq!(t(Locale::Es, SECRET_HIDE), "Ocultar secreto");
        assert_eq!(t(Locale::Fr, SECRET_REVEAL), "Afficher le secret");
        assert_eq!(t(Locale::De, SECRET_HIDE), "Geheimnis verbergen");
        assert_eq!(t(Locale::Ru, SECRET_REVEAL), "Показать секрет");
        assert_eq!(t(Locale::Pt, SECRET_HIDE), "Ocultar segredo");
    }
}
