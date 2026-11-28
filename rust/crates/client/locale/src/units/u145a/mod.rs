//! Native locale selection, message lookup, and extension registrations.

use std::collections::{HashMap, HashSet};

use dsh_ui_prelude::gpui::Global;

mod dictionaries;

pub const COMMON_NS: &str = "common";
pub const SETTINGS_NS: &str = "settings.locale";
pub const FALLBACK_LOCALE: &str = "en";
pub const LOCALE_SETTINGS_NAMESPACE: &str = "locale";
pub const LOCALE_PREFERENCE_FIELD: &str = "preference";

const LANGUAGES: [(&str, &str); 8] = [
    ("zh", "中文"),
    ("en", "English"),
    ("ja", "日本語"),
    ("es", "Español"),
    ("fr", "Français"),
    ("de", "Deutsch"),
    ("ru", "Русский"),
    ("pt", "Português"),
];

pub type Dictionary = HashMap<String, String>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Language {
    pub id: String,
    pub label: String,
    pub fallback: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Registration(u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LocaleError {
    InvalidId(String),
    EmptyLabel,
    UnknownLocale(String),
    MissingFallback(String),
    DuplicateLanguage(String),
    DuplicateDictionary { namespace: String, locale: String },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Snapshot {
    pub active: String,
    pub languages: Vec<Language>,
    pub revision: u64,
}

pub struct LocaleRuntime {
    snapshot: Snapshot,
    preference: Option<String>,
    system_languages: Vec<String>,
    languages: Vec<(Option<Registration>, Language)>,
    dictionaries: HashMap<String, HashMap<String, (Option<Registration>, Dictionary)>>,
    next_registration: u64,
}

impl Global for LocaleRuntime {}

impl LocaleRuntime {
    pub fn new(system_languages: Vec<String>, preference: Option<String>) -> Self {
        let languages: Vec<_> = LANGUAGES
            .into_iter()
            .map(|(id, label)| {
                (
                    None,
                    Language {
                        id: id.into(),
                        label: label.into(),
                        fallback: (id != FALLBACK_LOCALE).then(|| FALLBACK_LOCALE.into()),
                    },
                )
            })
            .collect();
        let mut runtime = Self {
            snapshot: Snapshot {
                active: FALLBACK_LOCALE.into(),
                languages: Vec::new(),
                revision: 0,
            },
            preference,
            system_languages,
            languages,
            dictionaries: HashMap::new(),
            next_registration: 0,
        };
        for (locale, namespace, messages) in dictionaries::DICTIONARIES {
            runtime
                .dictionaries
                .entry((*namespace).into())
                .or_default()
                .insert((*locale).into(), (None, to_dictionary(messages)));
        }
        runtime.snapshot.active = runtime.resolve_active();
        runtime.snapshot.languages = runtime.languages.iter().map(|(_, l)| l.clone()).collect();
        runtime
    }

    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }

    /// Select a registered language and return the canonical preference for the Host settings write.
    pub fn select(&mut self, id: &str) -> Result<&str, LocaleError> {
        let id = self
            .find(id)
            .ok_or_else(|| LocaleError::UnknownLocale(id.into()))?
            .id
            .clone();
        self.adopt_preference(Some(id));
        Ok(self.preference.as_deref().unwrap_or(FALLBACK_LOCALE))
    }

    /// Adopt a Host settings update without writing it back. An unavailable preference is kept.
    pub fn adopt_preference(&mut self, preference: Option<String>) -> bool {
        self.preference = preference;
        let active = self.resolve_active();
        if self.snapshot.active == active {
            return false;
        }
        self.snapshot.active = active;
        self.snapshot.revision += 1;
        true
    }

    pub fn add_language(
        &mut self,
        id: &str,
        label: &str,
        fallback: &str,
    ) -> Result<Registration, LocaleError> {
        validate_id(id)?;
        validate_id(fallback)?;
        if label.trim().is_empty() {
            return Err(LocaleError::EmptyLabel);
        }
        if self.find(id).is_some() {
            return Err(LocaleError::DuplicateLanguage(id.into()));
        }
        let fallback = self
            .find(fallback)
            .ok_or_else(|| LocaleError::MissingFallback(fallback.into()))?
            .id
            .clone();
        let mut cursor = fallback.as_str();
        while !cursor.eq_ignore_ascii_case(FALLBACK_LOCALE) {
            if cursor.eq_ignore_ascii_case(id) {
                return Err(LocaleError::MissingFallback(fallback));
            }
            let language = self
                .find(cursor)
                .ok_or_else(|| LocaleError::MissingFallback(cursor.into()))?;
            cursor = language
                .fallback
                .as_deref()
                .ok_or_else(|| LocaleError::MissingFallback(cursor.into()))?;
        }
        let registration = self.token();
        self.languages.push((
            Some(registration),
            Language {
                id: id.into(),
                label: label.into(),
                fallback: Some(fallback),
            },
        ));
        self.publish_languages();
        Ok(registration)
    }

    /// Install a batch atomically. Dictionaries can arrive before their language definition.
    pub fn register(
        &mut self,
        namespace: &str,
        entries: impl IntoIterator<Item = (String, Dictionary)>,
    ) -> Result<Registration, LocaleError> {
        let mut pending = HashMap::new();
        for (locale, dictionary) in entries {
            validate_id(&locale)?;
            let key = locale.to_ascii_lowercase();
            if self
                .dictionaries
                .get(namespace)
                .is_some_and(|dicts| dicts.contains_key(&key))
                || pending.insert(key, dictionary).is_some()
            {
                return Err(LocaleError::DuplicateDictionary {
                    namespace: namespace.into(),
                    locale,
                });
            }
        }
        let registration = self.token();
        self.dictionaries
            .entry(namespace.into())
            .or_default()
            .extend(
                pending
                    .into_iter()
                    .map(|(key, dictionary)| (key, (Some(registration), dictionary))),
            );
        self.snapshot.revision += 1;
        Ok(registration)
    }

    pub fn unregister(&mut self, registration: Registration) -> bool {
        let previous = self.languages.len();
        self.languages
            .retain(|(owner, _)| *owner != Some(registration));
        if previous != self.languages.len() {
            self.publish_languages();
            return true;
        }
        let mut removed = false;
        for locales in self.dictionaries.values_mut() {
            let previous = locales.len();
            locales.retain(|_, (owner, _)| *owner != Some(registration));
            removed |= previous != locales.len();
        }
        if removed {
            self.snapshot.revision += 1;
        }
        removed
    }

    pub fn translate(&self, namespace: &str, key: &str, params: &[(&str, &str)]) -> String {
        let chain = self.fallback_chain();
        let lookup = |namespace| {
            let locales = self.dictionaries.get(namespace)?;
            chain
                .iter()
                .find_map(|locale| locales.get(locale)?.1.get(key).map(String::as_str))
        };
        interpolate(
            lookup(namespace)
                .or_else(|| lookup(COMMON_NS))
                .unwrap_or(key),
            params,
        )
    }

    fn fallback_chain(&self) -> Vec<String> {
        let mut chain = Vec::new();
        let mut current = self.find(&self.snapshot.active);
        let mut seen = HashSet::new();
        while let Some(language) = current {
            let key = language.id.to_ascii_lowercase();
            if !seen.insert(key.clone()) {
                break;
            }
            chain.push(key);
            current = language.fallback.as_deref().and_then(|id| self.find(id));
        }
        if !seen.contains(FALLBACK_LOCALE) {
            chain.push(FALLBACK_LOCALE.into());
        }
        chain
    }

    fn find(&self, id: &str) -> Option<&Language> {
        self.languages
            .iter()
            .map(|(_, l)| l)
            .find(|l| l.id.eq_ignore_ascii_case(id))
    }

    fn resolve_active(&self) -> String {
        let primary = |value: &str| value.split('-').next().unwrap_or_default().to_owned();
        self.preference
            .as_deref()
            .and_then(|id| self.find(id))
            .or_else(|| {
                self.system_languages.iter().find_map(|tag| {
                    self.find(tag).or_else(|| {
                        let prefix = primary(tag);
                        self.languages
                            .iter()
                            .map(|(_, l)| l)
                            .find(|l| primary(&l.id).eq_ignore_ascii_case(&prefix))
                    })
                })
            })
            .map_or_else(|| FALLBACK_LOCALE.into(), |l| l.id.clone())
    }

    fn token(&mut self) -> Registration {
        self.next_registration += 1;
        Registration(self.next_registration)
    }

    fn publish_languages(&mut self) {
        self.snapshot.active = self.resolve_active();
        self.snapshot.languages = self.languages.iter().map(|(_, l)| l.clone()).collect();
        self.snapshot.revision += 1;
    }
}

pub fn to_dictionary(messages: &[(&str, &str)]) -> Dictionary {
    messages
        .iter()
        .map(|&(key, text)| (key.into(), text.into()))
        .collect()
}

fn validate_id(id: &str) -> Result<(), LocaleError> {
    let mut parts = id.split('-');
    let first = parts.next().unwrap_or_default();
    if (2..=8).contains(&first.len())
        && first.bytes().all(|b| b.is_ascii_alphabetic())
        && parts.all(|part| {
            (1..=8).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_alphanumeric())
        })
    {
        return Ok(());
    }
    Err(LocaleError::InvalidId(id.into()))
}

fn interpolate(template: &str, params: &[(&str, &str)]) -> String {
    let mut output = String::new();
    let mut rest = template;
    while let Some((head, tail)) = rest.split_once('{') {
        output.push_str(head);
        if let Some((name, next)) = tail.split_once('}')
            && !name.is_empty()
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            && let Some((_, value)) = params.iter().find(|(key, _)| *key == name)
        {
            output.push_str(value);
            rest = next;
        } else {
            output.push('{');
            rest = tail;
        }
    }
    output.push_str(rest);
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_dictionaries_share_keys_and_translate_all_eight_languages() {
        let mut runtime = LocaleRuntime::new(Vec::new(), None);
        let base = &runtime.dictionaries[COMMON_NS]["en"].1;
        for (id, _) in LANGUAGES {
            assert_eq!(runtime.dictionaries[COMMON_NS][id].1.len(), base.len());
            assert!(
                base.keys()
                    .all(|key| runtime.dictionaries[COMMON_NS][id].1.contains_key(key))
            );
        }
        for (id, title) in LANGUAGES.into_iter().map(|(id, _)| id).zip([
            "语言", "Language", "言語", "Idioma", "Langue", "Sprache", "Язык", "Idioma",
        ]) {
            runtime.select(id).unwrap();
            assert_eq!(runtime.translate(SETTINGS_NS, "language.title", &[]), title);
        }
    }

    #[test]
    fn missing_preference_is_recovered_when_pack_loads_and_survives_unload() {
        let mut runtime =
            LocaleRuntime::new(vec!["ja-JP".into(), "en".into()], Some("es-MX".into()));
        assert_eq!(runtime.snapshot().active, "ja");
        let pack = runtime
            .add_language("es-MX", "Español (México)", "es")
            .unwrap();
        assert_eq!(runtime.snapshot().active, "es-MX");
        assert_eq!(
            runtime.translate(SETTINGS_NS, "language.title", &[]),
            "Idioma"
        );
        runtime.unregister(pack);
        assert_eq!(runtime.snapshot().active, "ja");
        runtime
            .add_language("es-MX", "Español (México)", "es")
            .unwrap();
        assert_eq!(runtime.snapshot().active, "es-MX");
    }

    #[test]
    fn dictionary_installation_is_atomic_and_interpolation_is_single_pass() {
        let mut runtime = LocaleRuntime::new(vec!["fr-FR".into()], None);
        let fixture = to_dictionary(&[("fixture", "{{value}} {unknown}")]);
        let result = runtime.register(
            "x",
            [
                ("en".into(), fixture.clone()),
                ("EN".into(), fixture.clone()),
            ],
        );
        assert!(matches!(
            result,
            Err(LocaleError::DuplicateDictionary { .. })
        ));
        let registration = runtime.register("x", [("en".into(), fixture)]).unwrap();
        assert_eq!(
            runtime.translate(
                "x",
                "fixture",
                &[("value", "{unknown}"), ("unknown", "done")]
            ),
            "{{unknown}} done"
        );
        assert!(runtime.unregister(registration));
        assert!(!runtime.unregister(registration));
        assert_eq!(runtime.translate("x", "fixture", &[]), "fixture");
    }
}
