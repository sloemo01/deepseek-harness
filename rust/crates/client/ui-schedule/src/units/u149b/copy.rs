//! Localized copy lookup for the plugin's two namespaces, ported from
//! `locales.ts`, `task-manager-locales.ts` (which folds
//! `recommendation-locales.ts` into the manager dictionaries), and the
//! frequency tables they spread.
//!
//! The dictionaries themselves live in `crate::units::u148a::locales_data`,
//! generated verbatim from the oracle. This module owns the namespace
//! registration contract of the client entry: `schedule.catalog` for the
//! Session header catalog and Sidebar row mark, `schedule.manager` for the
//! task management page, task tab, and transcript cards. Lookups fall back
//! active language → English → zh (the key-set source of truth) and render a
//! missing key as `namespace:key`, matching the Web client locale service.

use crate::units::u148a::locales_data as data;
use crate::units::u148a::text::interpolate;

/// Dictionary namespace of the Session header catalog and row mark.
pub const NS_CATALOG: &str = "schedule.catalog";
/// Dictionary namespace of the task manager page, task tab, and cards.
pub const NS_MANAGER: &str = "schedule.manager";

fn table(namespace: &str, language: &str) -> Option<&'static [(&'static str, &'static str)]> {
    let index = match language {
        "zh" => 0,
        "en" => 1,
        "ja" => 2,
        "es" => 3,
        "fr" => 4,
        "de" => 5,
        "ru" => 6,
        "pt" => 7,
        _ => return None,
    };
    let catalog = [
        data::CATALOG_ZH,
        data::CATALOG_EN,
        data::CATALOG_JA,
        data::CATALOG_ES,
        data::CATALOG_FR,
        data::CATALOG_DE,
        data::CATALOG_RU,
        data::CATALOG_PT,
    ];
    let manager = [
        data::MANAGER_ZH,
        data::MANAGER_EN,
        data::MANAGER_JA,
        data::MANAGER_ES,
        data::MANAGER_FR,
        data::MANAGER_DE,
        data::MANAGER_RU,
        data::MANAGER_PT,
    ];
    match namespace {
        NS_CATALOG => Some(catalog[index]),
        NS_MANAGER => Some(manager[index]),
        _ => None,
    }
}

fn recommendations(language: &str) -> &'static [(&'static str, &'static str)] {
    match language {
        "zh" => data::RECOMMENDATION_ZH,
        "ja" => data::RECOMMENDATION_JA,
        "es" => data::RECOMMENDATION_ES,
        "fr" => data::RECOMMENDATION_FR,
        "de" => data::RECOMMENDATION_DE,
        "ru" => data::RECOMMENDATION_RU,
        "pt" => data::RECOMMENDATION_PT,
        _ => data::RECOMMENDATION_EN,
    }
}

fn direct(namespace: &str, language: &str, key: &str) -> Option<&'static str> {
    let table = table(namespace, language)?;
    if let Some(message) = table.iter().find(|(k, _)| *k == key).map(|(_, m)| *m) {
        return Some(message);
    }
    // The manager dictionaries spread the recommendation copy in the oracle;
    // the generated tables keep it in its own source-file section.
    if namespace == NS_MANAGER {
        return recommendations(language)
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, m)| *m);
    }
    None
}

/// Look up one key in one namespace with the oracle's fallback chain:
/// active language → English → zh → `namespace:key` so gaps stay visible.
///
/// `language` is the primary language subtag (`en`, `zh`, …); BCP 47 tags are
/// matched by their primary subtag like the client locale service.
pub fn lookup(namespace: &str, language: &str, key: &str) -> String {
    let primary = language
        .split(['-', '_', '.'])
        .next()
        .unwrap_or(language)
        .to_ascii_lowercase();
    for candidate in [primary.as_str(), "en", "zh"] {
        if let Some(message) = direct(namespace, candidate, key) {
            return message.to_owned();
        }
    }
    format!("{namespace}:{key}")
}

/// Look up and substitute `{name}` placeholders in one left-to-right pass.
pub fn lookup_with(
    namespace: &str,
    language: &str,
    key: &str,
    params: &[(&str, String)],
) -> String {
    interpolate(&lookup(namespace, language, key), params)
}

/// Namespace-bound translator, the port of `ctx.locale.bind(NS)`.
#[derive(Debug, Clone, Copy)]
pub struct ScheduleCopy<'a> {
    namespace: &'a str,
    language: &'a str,
}

impl<'a> ScheduleCopy<'a> {
    /// Bind one namespace in one language.
    pub fn bind(namespace: &'a str, language: &'a str) -> Self {
        Self {
            namespace,
            language,
        }
    }

    /// Translate one key.
    pub fn t(&self, key: &str) -> String {
        lookup(self.namespace, self.language, key)
    }

    /// Translate one key with `{name}` substitution.
    pub fn t_with(&self, key: &str, params: &[(&str, String)]) -> String {
        lookup_with(self.namespace, self.language, key, params)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_copy_matches_oracle_dictionaries() {
        assert_eq!(
            lookup(NS_CATALOG, "en", "trigger.label"),
            "Automation tasks"
        );
        assert_eq!(lookup(NS_CATALOG, "zh", "trigger.label"), "自动化任务");
        assert_eq!(lookup(NS_CATALOG, "ja", "list.retry"), "再試行");
        assert_eq!(lookup(NS_CATALOG, "fr", "frequency.once"), "Une fois");
        // Frequency keys spread into the catalog dictionaries.
        assert_eq!(
            lookup(NS_CATALOG, "en", "frequency.weekday.1"),
            data::CATALOG_EN
                .iter()
                .find(|(k, _)| *k == "frequency.weekday.1")
                .unwrap()
                .1
        );
    }

    #[test]
    fn manager_copy_includes_recommendations() {
        assert_eq!(lookup(NS_MANAGER, "en", "recommend.heading"), "Recommended");
        assert_eq!(
            lookup(NS_MANAGER, "zh", "recommend.heading"),
            data::RECOMMENDATION_ZH
                .iter()
                .find(|(k, _)| *k == "recommend.heading")
                .unwrap()
                .1
        );
        assert_eq!(
            lookup(NS_MANAGER, "de", "recommend.dailyBrief.title"),
            data::RECOMMENDATION_DE
                .iter()
                .find(|(k, _)| *k == "recommend.dailyBrief.title")
                .unwrap()
                .1
        );
    }

    #[test]
    fn falls_back_to_english_then_zh_then_key() {
        // An unknown language falls to English through the chain.
        assert_eq!(lookup(NS_CATALOG, "xx", "list.retry"), "Retry");
        // BCP 47 tags match by primary subtag.
        assert_eq!(
            lookup(NS_CATALOG, "pt-BR", "list.retry"),
            "Tentar novamente"
        );
        // A missing key renders as namespace:key.
        assert_eq!(
            lookup(NS_CATALOG, "en", "no.such.key"),
            "schedule.catalog:no.such.key"
        );
    }

    #[test]
    fn substitutes_named_parameters() {
        let copy = ScheduleCopy::bind(NS_CATALOG, "en");
        assert_eq!(
            copy.t_with("trigger.other", &[("count", "3".to_owned())]),
            "3 automation tasks"
        );
        assert_eq!(
            copy.t_with("delete.label", &[("title", "Deploy".to_owned())]),
            "Delete automation task: Deploy"
        );
    }
}
