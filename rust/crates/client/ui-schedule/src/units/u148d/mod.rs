//! Migration unit `u148d`: task-manager copy
//! (`packages/client/ui-schedule/src/client/task-manager-locales.ts`).
//!
//! The oracle dictionaries merge the manager's own rows with the frequency and
//! recommendation namespaces at fixed object-spread positions. The canonical
//! expanded tables are shared with `u148a::locales_data` so the Rust rewrite
//! cannot drift into two copies; this unit owns the typed key domain and the
//! namespace-facing lookup/binding contract.

mod keys;
mod tables;

use dsh_ui_prelude::Locale;
use dsh_ui_prelude::gpui::{App, SharedString};

use super::u148a::copy::ScheduleCopy;
use super::u148a::text::{Translate, interpolate};

pub use keys::{KEY_COUNT, TaskManagerKey};

/// Namespace these dictionaries register (`schedule.manager`).
pub const NS: &str = "schedule.manager";

/// The expanded dictionary for one built-in language.
///
/// JavaScript object spread insertion order is preserved: manager rows before
/// the spread remain first, inherited frequency/recommendation keys occupy the
/// spread position, and later manager rows follow it.
pub fn dictionary(locale: Locale) -> &'static [(&'static str, &'static str)] {
    match locale {
        Locale::Zh => tables::MANAGER_ZH,
        Locale::En => tables::MANAGER_EN,
        Locale::Ja => tables::MANAGER_JA,
        Locale::Es => tables::MANAGER_ES,
        Locale::Fr => tables::MANAGER_FR,
        Locale::De => tables::MANAGER_DE,
        Locale::Ru => tables::MANAGER_RU,
        Locale::Pt => tables::MANAGER_PT,
    }
}

/// The language's fallback chain. Every non-English oracle dictionary is a
/// complete `Record<TaskManagerKey, string>`, so English is the declared final
/// fallback rather than a source of missing-key behavior.
pub fn fallback_chain(locale: Locale) -> &'static [Locale] {
    match locale {
        Locale::En => &[Locale::En],
        Locale::Zh => &[Locale::Zh, Locale::En],
        Locale::Ja => &[Locale::Ja, Locale::En],
        Locale::Es => &[Locale::Es, Locale::En],
        Locale::Fr => &[Locale::Fr, Locale::En],
        Locale::De => &[Locale::De, Locale::En],
        Locale::Ru => &[Locale::Ru, Locale::En],
        Locale::Pt => &[Locale::Pt, Locale::En],
    }
}

/// Every `(namespace, language, key, message)` row for catalog registration.
pub fn messages() -> impl Iterator<Item = (&'static str, &'static str, &'static str, &'static str)>
{
    Locale::ALL.into_iter().flat_map(|locale| {
        dictionary(locale)
            .iter()
            .map(move |(key, message)| (NS, locale.code(), *key, *message))
    })
}

impl TaskManagerKey {
    /// The template for this key in `locale`. The oracle dictionaries are
    /// complete, so absence is represented by the key text rather than a panic.
    pub fn template(self, locale: Locale) -> &'static str {
        dictionary(locale)
            .iter()
            .find_map(|(key, message)| (*key == self.as_str()).then_some(*message))
            .unwrap_or_else(|| self.as_str())
    }
}

/// Bound `schedule.manager` translate function, matching the Web client's
/// `ctx.locale.bind` result: active dictionary, English fallback, then key;
/// `{name}` placeholders substitute in one pass and unknown placeholders stay
/// verbatim.
#[derive(Clone, Copy)]
pub struct TaskManagerCopy {
    copy: ScheduleCopy,
    locale: Locale,
}

impl TaskManagerCopy {
    /// Bind one active language.
    pub fn new(locale: Locale) -> Self {
        Self {
            copy: ScheduleCopy::new(dictionary(locale), tables::MANAGER_EN),
            locale,
        }
    }

    /// Bind the active language installed in the UI prelude catalog.
    pub fn from_app(cx: &App) -> Self {
        Self::new(cx.global::<dsh_ui_prelude::locale::Catalog>().locale())
    }

    /// Active language of this binding.
    pub const fn locale(self) -> Locale {
        self.locale
    }

    /// Raw active-or-English template for a typed key.
    pub fn template(self, key: TaskManagerKey) -> &'static str {
        dictionary(self.locale)
            .iter()
            .find_map(|(candidate, message)| (*candidate == key.as_str()).then_some(*message))
            .or_else(|| {
                tables::MANAGER_EN.iter().find_map(|(candidate, message)| {
                    (*candidate == key.as_str()).then_some(*message)
                })
            })
            .unwrap_or_else(|| key.as_str())
    }

    /// `t(key)` without substitutions.
    pub fn t(self, key: TaskManagerKey) -> SharedString {
        self.template(key).into()
    }

    /// `t(key, params)` with `{name}` substitution.
    pub fn t_with(self, key: TaskManagerKey, params: &[(&str, &str)]) -> SharedString {
        let owned: Vec<(String, String)> = params
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        let refs: Vec<(&str, String)> = owned
            .iter()
            .map(|(name, value)| (name.as_str(), value.clone()))
            .collect();
        interpolate(self.template(key), &refs).into()
    }

    /// Dynamic-key form used while crossing narrow integration facades.
    pub fn t_key(self, key: &str, params: Option<&[(&str, &str)]>) -> String {
        let template = TaskManagerKey::from_key(key)
            .map(|typed| self.template(typed))
            .unwrap_or(key);
        match params {
            None => template.to_owned(),
            Some(params) => {
                let owned: Vec<(String, String)> = params
                    .iter()
                    .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                    .collect();
                let refs: Vec<(&str, String)> = owned
                    .iter()
                    .map(|(name, value)| (name.as_str(), value.clone()))
                    .collect();
                interpolate(template, &refs)
            }
        }
    }
}

impl Translate for TaskManagerCopy {
    fn t(&self, key: &str, params: &[(&str, String)]) -> String {
        let template = self.copy.template(key);
        interpolate(template, params)
    }
}

/// Translate `schedule.manager` keys from any GPUI app context.
pub trait TaskManagerLocalize {
    /// Translate a typed key in the active language.
    fn task_manager_t(&self, key: TaskManagerKey) -> SharedString;
    /// Translate a typed key and substitute `{name}` placeholders.
    fn task_manager_t_with(&self, key: TaskManagerKey, params: &[(&str, &str)]) -> SharedString;
}

impl TaskManagerLocalize for App {
    fn task_manager_t(&self, key: TaskManagerKey) -> SharedString {
        TaskManagerCopy::from_app(self).t(key)
    }

    fn task_manager_t_with(&self, key: TaskManagerKey, params: &[(&str, &str)]) -> SharedString {
        TaskManagerCopy::from_app(self).t_with(key, params)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dictionaries_are_complete_in_the_same_key_order() {
        let english: Vec<_> = dictionary(Locale::En).iter().map(|(key, _)| *key).collect();
        assert_eq!(english.len(), KEY_COUNT);
        assert_eq!(
            english,
            TaskManagerKey::ALL
                .iter()
                .map(|key| key.as_str())
                .collect::<Vec<_>>()
        );
        for locale in Locale::ALL {
            let keys: Vec<_> = dictionary(locale).iter().map(|(key, _)| *key).collect();
            assert_eq!(keys, english, "{locale:?} key order");
        }
    }

    #[test]
    fn exact_oracle_rows_and_interpolation_survive() {
        let en = TaskManagerCopy::new(Locale::En);
        assert_eq!(en.t(TaskManagerKey::TimingPrevMonth), "Previous month");
        assert_eq!(
            en.t_with(TaskManagerKey::ClearTitle, &[("count", "3")]),
            "Clear ended tasks (3)?"
        );
        assert_eq!(
            en.t_key(
                "delivery.retentionBounds",
                Some(&[("days", "30"), ("records", "20")])
            ),
            "Each task keeps up to 20 delivery records from the last 30 days."
        );
        let zh = TaskManagerCopy::new(Locale::Zh);
        assert_eq!(zh.t(TaskManagerKey::HostManualCreate), "手动创建");
        assert_eq!(zh.t_key("missing.key", None), "missing.key");
    }

    #[test]
    fn spread_keys_are_present_at_oracle_positions() {
        let keys: Vec<_> = dictionary(Locale::En).iter().map(|(key, _)| *key).collect();
        let frequency_once = keys
            .iter()
            .position(|key| *key == "frequency.once")
            .unwrap();
        let weekday = keys
            .iter()
            .position(|key| *key == "frequency.weekday.1")
            .unwrap();
        let timing_date = keys.iter().position(|key| *key == "timing.date").unwrap();
        assert!(frequency_once < weekday);
        assert!(weekday < timing_date);
        assert!(keys.contains(&"recommend.dailyBrief.title"));
    }
}
