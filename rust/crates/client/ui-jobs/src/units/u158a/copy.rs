//! `job` namespace copy (`locales.ts`) with the client catalog's fallback
//! order: active language, English, then the `job:key` marker.

use dsh_ui_prelude::gpui::SharedString;
use dsh_ui_prelude::locale::Locale;

use super::locales_data::{KEYS, MESSAGES};

/// Locale namespace registered by the plugin (`ctx.locale.register('job', …)`).
pub const NAMESPACE: &str = "job";

/// Localized lookup for the background-jobs namespace.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JobsCopy {
    pub locale: Locale,
}

impl JobsCopy {
    pub fn new(locale: Locale) -> Self {
        Self { locale }
    }

    /// Whether `key` belongs to the namespace's typed key set.
    pub fn has_key(key: &str) -> bool {
        KEYS.contains(&key)
    }

    fn lookup(&self, key: &str) -> Option<&'static str> {
        // The TypeScript catalog falls back active language → English → zh (the
        // key-set source); every shipped dictionary is key-complete, so the zh
        // step is unreachable in practice but kept for parity.
        [self.locale, Locale::En, Locale::Zh].iter().find_map(|l| {
            MESSAGES
                .iter()
                .find(|(lang, k, _)| *lang == l.code() && *k == key)
                .map(|(_, _, m)| *m)
        })
    }

    /// `t(key)`; a key absent from every dictionary renders as `job:key`.
    pub fn t(&self, key: &str) -> SharedString {
        match self.lookup(key) {
            Some(message) => message.into(),
            None => format!("{NAMESPACE}:{key}").into(),
        }
    }

    /// `t(key, { name: value })` with `{name}` placeholders.
    pub fn t_with(&self, key: &str, args: &[(&str, &str)]) -> SharedString {
        let mut message = self.t(key).to_string();
        for (name, value) in args {
            message = message.replace(&format!("{{{name}}}"), value);
        }
        message.into()
    }

    /// `t` with one integer placeholder formatted in ASCII digits.
    pub fn t_count(&self, key: &str, name: &str, count: usize) -> SharedString {
        self.t_with(key, &[(name, &count.to_string())])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_dictionary_covers_every_key() {
        for locale in Locale::ALL {
            for key in KEYS {
                assert!(
                    MESSAGES
                        .iter()
                        .any(|(l, k, _)| *l == locale.code() && k == key),
                    "{} {key}",
                    locale.code()
                );
            }
        }
    }

    #[test]
    fn english_oracle_copy() {
        let copy = JobsCopy::new(Locale::En);
        assert_eq!(copy.t("list.aria"), "Background jobs");
        assert_eq!(copy.t("kill.confirm"), "Click again to confirm");
        assert_eq!(
            copy.t_count("section.settledCount", "count", 3),
            "Finished 3"
        );
        assert_eq!(
            copy.t_with("row.expandAria", &[("label", "cargo test")]),
            "Show live output of cargo test"
        );
        assert_eq!(
            copy.t_with("duration.minutes", &[("minutes", "2"), ("seconds", "5")]),
            "2m 5s"
        );
        assert_eq!(copy.t("missing.key"), "job:missing.key");
    }

    #[test]
    fn zh_oracle_copy() {
        let copy = JobsCopy::new(Locale::Zh);
        assert_eq!(copy.t("section.clear"), "清空");
        assert_eq!(
            copy.t_with("duration.hours", &[("hours", "1"), ("minutes", "2")]),
            "1小时2分"
        );
    }
}
