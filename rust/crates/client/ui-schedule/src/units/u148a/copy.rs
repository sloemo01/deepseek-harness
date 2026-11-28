//! Bound schedule translators over the generated dictionary tables.
//!
//! Mirrors the Web client's `ctx.locale.bind(...)`: the active language, then
//! English, then the bare key, with `{name}` interpolation applied in one pass.

use super::locales_data::*;
use super::text::{Translate, interpolate};

fn lookup(table: &[(&'static str, &'static str)], key: &str) -> Option<&'static str> {
    table.iter().find(|(k, _)| *k == key).map(|(_, v)| *v)
}

fn chain(
    table: &[(&'static str, &'static str)],
    fallback: &[(&'static str, &'static str)],
    key: &str,
) -> Option<&'static str> {
    lookup(table, key).or_else(|| lookup(fallback, key))
}

/// `schedule.catalog` namespace tables by language code.
pub fn catalog_table(language: &str) -> &'static [(&'static str, &'static str)] {
    match language {
        "zh" => CATALOG_ZH,
        "ja" => CATALOG_JA,
        "es" => CATALOG_ES,
        "fr" => CATALOG_FR,
        "de" => CATALOG_DE,
        "ru" => CATALOG_RU,
        "pt" => CATALOG_PT,
        _ => CATALOG_EN,
    }
}

/// `schedule.manager` namespace tables by language code.
pub fn manager_table(language: &str) -> &'static [(&'static str, &'static str)] {
    match language {
        "zh" => MANAGER_ZH,
        "ja" => MANAGER_JA,
        "es" => MANAGER_ES,
        "fr" => MANAGER_FR,
        "de" => MANAGER_DE,
        "ru" => MANAGER_RU,
        "pt" => MANAGER_PT,
        _ => MANAGER_EN,
    }
}

/// Shared frequency tables by language code.
pub fn frequency_table(language: &str) -> &'static [(&'static str, &'static str)] {
    match language {
        "zh" => FREQUENCY_ZH,
        "ja" => FREQUENCY_JA,
        "es" => FREQUENCY_ES,
        "fr" => FREQUENCY_FR,
        "de" => FREQUENCY_DE,
        "ru" => FREQUENCY_RU,
        "pt" => FREQUENCY_PT,
        _ => FREQUENCY_EN,
    }
}

/// A bound translator over one namespace table with English fallback.
#[derive(Clone, Copy)]
pub struct ScheduleCopy {
    table: &'static [(&'static str, &'static str)],
    fallback: &'static [(&'static str, &'static str)],
}

impl ScheduleCopy {
    /// Bind one language's table; English is the fallback for every built-in language.
    pub fn new(
        table: &'static [(&'static str, &'static str)],
        fallback: &'static [(&'static str, &'static str)],
    ) -> Self {
        Self { table, fallback }
    }

    /// Bind the catalog namespace for one language code (`zh`, `en`, ...).
    pub fn catalog(language: &str) -> Self {
        Self::new(catalog_table(language), CATALOG_EN)
    }

    /// Bind the manager namespace for one language code.
    pub fn manager(language: &str) -> Self {
        Self::new(manager_table(language), MANAGER_EN)
    }

    /// The raw template the fallback chain resolves for `key`, or the key itself.
    pub fn template<'a>(&'a self, key: &'a str) -> &'a str {
        chain(self.table, self.fallback, key).unwrap_or(key)
    }
}

impl Translate for ScheduleCopy {
    fn t(&self, key: &str, params: &[(&str, String)]) -> String {
        interpolate(self.template(key), params)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_are_complete() {
        // zh is the key-set source of truth; every language is key-identical.
        let zh_keys: std::collections::BTreeSet<_> = CATALOG_ZH.iter().map(|(k, _)| *k).collect();
        for table in [
            CATALOG_EN, CATALOG_JA, CATALOG_ES, CATALOG_FR, CATALOG_DE, CATALOG_RU, CATALOG_PT,
        ] {
            let keys: std::collections::BTreeSet<_> = table.iter().map(|(k, _)| *k).collect();
            assert_eq!(keys, zh_keys, "catalog tables must be key-identical");
        }
        let zh_keys: std::collections::BTreeSet<_> = MANAGER_ZH.iter().map(|(k, _)| *k).collect();
        for table in [
            MANAGER_EN, MANAGER_JA, MANAGER_ES, MANAGER_FR, MANAGER_DE, MANAGER_RU, MANAGER_PT,
        ] {
            let keys: std::collections::BTreeSet<_> = table.iter().map(|(k, _)| *k).collect();
            assert_eq!(keys, zh_keys, "manager tables must be key-identical");
        }
    }

    #[test]
    fn interpolation_uses_templates() {
        let copy = ScheduleCopy::catalog("en");
        assert_eq!(
            copy.t("delete.label", &[("title", "Digest".to_owned())]),
            "Delete automation task: Digest"
        );
    }
}
