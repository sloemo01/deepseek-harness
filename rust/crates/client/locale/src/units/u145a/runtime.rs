//! Dictionary registry plus locale preference, ported from the browser locale service.

use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
};

use serde::{Deserialize, Serialize};

use super::dictionaries;

/// Settings namespace owned by the locale plugin.
pub const LOCALE_SETTINGS_NAMESPACE: &str = "locale";
/// Field carrying an explicit locale selection; absence delegates to the operating system.
pub const LOCALE_PREFERENCE_FIELD: &str = "preference";
/// English is both the no-match opening locale and terminal dictionary fallback.
pub const FALLBACK_LOCALE: &str = "en";
/// Shared namespace for shell-level texts.
pub const COMMON_NS: &str = "common";
/// Namespace owning this feature's settings-row copy.
pub const SETTINGS_NS: &str = "settings.locale";

/// Accepted BCP 47-style language ids.
pub fn valid_locale_id(id: &str) -> bool {
    let mut segments = id.split('-');
    let Some(first) = segments.next() else {
        return false;
    };
    if !(2..=8).contains(&first.len()) || !first.bytes().all(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    segments.all(|segment| {
        (1..=8).contains(&segment.len()) && segment.bytes().all(|b| b.is_ascii_alphanumeric())
    })
}

/// Durable locale section shared by the Host schema and the native scope.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocaleSettings {
    /// Explicit locale selection; absence delegates to the operating system.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub preference: Option<String>,
}

/// System languages and the existing Host preference for one application launch.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocaleBootstrap {
    /// Operating-system language tags in preference order.
    pub languages: Vec<String>,
    /// Stored locale.preference; null preserves automatic language selection.
    pub preference: Option<String>,
}

/// Validate initialization data returned over a shell IPC boundary.
pub fn parse_locale_bootstrap(value: serde_json::Value) -> Result<LocaleBootstrap, String> {
    serde_json::from_value(value)
        .map_err(|_| "locale: invalid native initialization data".to_owned())
}

/// Locale dictionary: flat key to template string (`{name}` placeholders).
pub type LocaleDict = HashMap<String, String>;

/// Input accepted when a language-pack plugin adds a selectable language.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguageRegistration {
    /// Stable BCP 47-style id stored as the locale preference.
    pub id: String,
    /// Display name written in the represented language.
    pub label: String,
    /// Registered language consulted when this language lacks a dictionary key.
    pub fallback: String,
}

/// One normalized selectable locale published in snapshots.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocaleDefinition {
    pub id: String,
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fallback: Option<String>,
}

/// Immutable locale state published on every change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocaleSnapshot {
    pub active: String,
    pub locales: Vec<LocaleDefinition>,
    pub revision: u64,
}

/// Durable preference write face owned by settings transport integration.
pub trait LocalePreferenceStore: Send + Sync {
    fn preference(&self) -> Option<String>;
    fn set_preference(&self, preference: String) -> Result<(), String>;
    fn subscribe(&self, listener: Box<dyn Fn() + Send + Sync>) -> Box<dyn Fn() + Send + Sync>;
}

/// Process-local preference store used by standalone compositions and tests.
#[derive(Default)]
pub struct MemoryLocalePreferenceStore {
    value: Mutex<Option<String>>,
    listeners: Arc<Mutex<Vec<Arc<dyn Fn() + Send + Sync>>>>,
}

impl LocalePreferenceStore for MemoryLocalePreferenceStore {
    fn preference(&self) -> Option<String> {
        self.value
            .lock()
            .expect("locale preference poisoned")
            .clone()
    }

    fn set_preference(&self, preference: String) -> Result<(), String> {
        *self.value.lock().expect("locale preference poisoned") = Some(preference);
        let listeners = self
            .listeners
            .lock()
            .expect("locale preference listeners poisoned")
            .clone();
        for listener in listeners {
            listener();
        }
        Ok(())
    }

    fn subscribe(&self, listener: Box<dyn Fn() + Send + Sync>) -> Box<dyn Fn() + Send + Sync> {
        let listener: Arc<dyn Fn() + Send + Sync> = Arc::from(listener);
        self.listeners
            .lock()
            .expect("locale preference listeners poisoned")
            .push(Arc::clone(&listener));
        let listeners = Arc::clone(&self.listeners);
        Box::new(move || {
            listeners
                .lock()
                .expect("locale preference unsubscribe poisoned")
                .retain(|candidate| !Arc::ptr_eq(candidate, &listener));
        })
    }
}

fn locale_key(value: &str) -> String {
    value.to_ascii_lowercase()
}

struct LocaleInner {
    dicts: HashMap<String, HashMap<String, LocaleDict>>,
    catalog: HashMap<String, LocaleDefinition>,
    catalog_order: Vec<String>,
    fallback_chains: HashMap<String, Vec<String>>,
    snapshot: LocaleSnapshot,
    provisional: String,
    preference: Option<String>,
}

/// Dictionary registry plus locale preference. Lookup walks the active language's
/// declared fallback chain in the entry namespace, then repeats it in `common`.
pub struct LocaleRuntime {
    inner: Mutex<LocaleInner>,
    listeners: Arc<Mutex<Vec<Arc<dyn Fn() + Send + Sync>>>>,
    change_listeners: Arc<Mutex<Vec<Arc<dyn Fn(LocaleSnapshot) + Send + Sync>>>>,
    host: Option<Arc<dyn LocalePreferenceStore>>,
}

impl LocaleRuntime {
    /// Construct the runtime. Built-in zh/en definitions are present before any
    /// language-pack contribution. `bootstrap` supplies system language order in native shells.
    pub fn new(
        host: Option<Arc<dyn LocalePreferenceStore>>,
        bootstrap: Option<LocaleBootstrap>,
    ) -> Arc<Self> {
        let mut catalog = HashMap::new();
        catalog.insert(
            "zh".to_owned(),
            LocaleDefinition {
                id: "zh".into(),
                label: "中文".into(),
                fallback: Some("en".into()),
            },
        );
        catalog.insert(
            "en".to_owned(),
            LocaleDefinition {
                id: "en".into(),
                label: "English".into(),
                fallback: None,
            },
        );
        let catalog_order = vec!["zh".to_owned(), "en".to_owned()];
        let locales = catalog_order
            .iter()
            .map(|key| catalog[key].clone())
            .collect::<Vec<_>>();
        let provisional =
            resolve_initial_locale(&locales, bootstrap.as_ref().map(|b| b.languages.as_slice()));
        let preference = bootstrap
            .as_ref()
            .and_then(|bootstrap| bootstrap.preference.clone());
        let active = preference
            .as_ref()
            .and_then(|id| catalog.get(&locale_key(id)).map(|locale| locale.id.clone()))
            .unwrap_or_else(|| provisional.clone());
        let runtime = Arc::new(Self {
            inner: Mutex::new(LocaleInner {
                dicts: HashMap::new(),
                catalog,
                catalog_order,
                fallback_chains: HashMap::new(),
                snapshot: LocaleSnapshot {
                    active,
                    locales,
                    revision: 0,
                },
                provisional,
                preference,
            }),
            listeners: Arc::new(Mutex::new(Vec::new())),
            change_listeners: Arc::new(Mutex::new(Vec::new())),
            host,
        });
        runtime.register_builtin_dictionaries();
        if let Some(host) = &runtime.host {
            if let Some(preference) = host.preference() {
                runtime.adopt_preference(Some(preference));
            }
        }
        runtime
    }

    fn register_builtin_dictionaries(&self) {
        for (locale, entries) in [
            ("zh", dictionaries::COMMON_ZH),
            ("en", dictionaries::COMMON_EN),
            ("ja", dictionaries::COMMON_JA),
            ("es", dictionaries::COMMON_ES),
            ("fr", dictionaries::COMMON_FR),
            ("de", dictionaries::COMMON_DE),
            ("ru", dictionaries::COMMON_RU),
            ("pt", dictionaries::COMMON_PT),
        ] {
            let dict = entries
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect();
            self.register_dictionary_unchecked(COMMON_NS, locale, dict);
        }
        for (locale, entries) in [
            ("zh", dictionaries::SETTINGS_ZH),
            ("en", dictionaries::SETTINGS_EN),
            ("ja", dictionaries::SETTINGS_JA),
            ("es", dictionaries::SETTINGS_ES),
            ("fr", dictionaries::SETTINGS_FR),
            ("de", dictionaries::SETTINGS_DE),
            ("ru", dictionaries::SETTINGS_RU),
            ("pt", dictionaries::SETTINGS_PT),
        ] {
            let dict = entries
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect();
            self.register_dictionary_unchecked(SETTINGS_NS, locale, dict);
        }
        // Register the remaining selectable languages exactly as the browser plugin does.
        for (id, label) in [
            ("ja", "日本語"),
            ("es", "Español"),
            ("fr", "Français"),
            ("de", "Deutsch"),
            ("ru", "Русский"),
            ("pt", "Português"),
        ] {
            let _ = self.add_language_detached(LanguageRegistration {
                id: id.into(),
                label: label.into(),
                fallback: "en".into(),
            });
        }
    }

    /// Read the current immutable locale snapshot.
    pub fn snapshot(&self) -> LocaleSnapshot {
        self.inner
            .lock()
            .expect("locale runtime poisoned")
            .snapshot
            .clone()
    }

    /// LocaleFace subscribe: notified on every snapshot change.
    pub fn subscribe(
        &self,
        listener: impl Fn() + Send + Sync + 'static,
    ) -> Box<dyn FnOnce() + Send> {
        let listener: Arc<dyn Fn() + Send + Sync> = Arc::new(listener);
        self.listeners
            .lock()
            .expect("locale listeners poisoned")
            .push(Arc::clone(&listener));
        let listeners = Arc::clone(&self.listeners);
        Box::new(move || {
            listeners
                .lock()
                .expect("locale listeners poisoned")
                .retain(|candidate| !Arc::ptr_eq(candidate, &listener));
        })
    }

    /// Subscribe only to active-locale switches (`locale/change` semantics).
    pub fn subscribe_locale_change(
        self: &Arc<Self>,
        listener: impl Fn(LocaleSnapshot) + Send + Sync + 'static,
    ) -> impl FnOnce() {
        let listener: Arc<dyn Fn(LocaleSnapshot) + Send + Sync> = Arc::new(listener);
        self.change_listeners
            .lock()
            .expect("locale change listeners poisoned")
            .push(Arc::clone(&listener));
        let this = Arc::downgrade(self);
        move || {
            if let Some(this) = this.upgrade() {
                this.change_listeners
                    .lock()
                    .expect("locale change listeners poisoned")
                    .retain(|candidate| !Arc::ptr_eq(candidate, &listener));
            }
        }
    }

    /// Resolve package text through the active language's declared fallback chain.
    /// Plain strings stay verbatim; maps do not consult registered dictionaries.
    pub fn resolve_text(&self, text: &HashMap<String, String>) -> String {
        let chain = self.fallback_chain(&self.snapshot().active);
        let mut resolved = text.get("en").cloned().unwrap_or_default();
        for locale in chain.iter().rev() {
            if let Some(value) = text.get(&locale_key(locale)) {
                resolved = value.clone();
            }
        }
        resolved
    }

    /// Switch the active locale. The durable write happens even when the visible
    /// locale is unchanged because it may have been browser-derived.
    pub fn set_locale(&self, id: &str) -> Result<(), String> {
        let (snapshot, changed) = {
            let mut inner = self.inner.lock().expect("locale runtime poisoned");
            let Some(found) = inner.catalog.get(&locale_key(id)).cloned() else {
                return Err(format!("locale \"{id}\" is not registered"));
            };
            inner.preference = Some(found.id.clone());
            let changed = inner.snapshot.active != found.id;
            let snapshot = if changed {
                Self::publish_locked(&mut inner, found.id.clone(), true, None)
            } else {
                inner.snapshot.clone()
            };
            (snapshot, changed)
        };
        if let Some(host) = &self.host {
            if let Err(error) = host.set_preference(id.to_owned()) {
                dsh_ui_prelude::tracing::error!(%error, "locale preference write failed");
            }
        }
        self.notify(snapshot, changed);
        Ok(())
    }

    /// Add one selectable language. The fallback must already be registered and
    /// the complete chain must terminate at English.
    pub fn add_language(
        self: &Arc<Self>,
        input: LanguageRegistration,
    ) -> Result<impl FnOnce(), String> {
        let key = self.add_language_detached(input)?;
        let this = Arc::downgrade(self);
        Ok(move || {
            if let Some(this) = this.upgrade() {
                this.remove_language(&key);
            }
        })
    }

    fn add_language_detached(&self, input: LanguageRegistration) -> Result<String, String> {
        if !valid_locale_id(&input.id) {
            return Err(format!(
                "locale id \"{}\" is not a BCP 47-style tag",
                input.id
            ));
        }
        if input.label.trim().is_empty() {
            return Err("locale label must not be empty".to_owned());
        }
        if !valid_locale_id(&input.fallback) {
            return Err(format!(
                "locale fallback \"{}\" is not a BCP 47-style tag",
                input.fallback
            ));
        }
        let key = locale_key(&input.id);
        let mut inner = self.inner.lock().expect("locale runtime poisoned");
        if inner.catalog.contains_key(&key) {
            return Err(format!("locale \"{}\" is already registered", input.id));
        }
        let Some(fallback) = inner.catalog.get(&locale_key(&input.fallback)).cloned() else {
            return Err(format!(
                "locale fallback \"{}\" is not registered",
                input.fallback
            ));
        };
        let language = LocaleDefinition {
            id: input.id,
            label: input.label,
            fallback: Some(fallback.id),
        };
        inner.catalog.insert(key.clone(), language.clone());
        inner.catalog_order.push(key.clone());
        if let Err(error) = assert_fallback_chain(&inner, &language.id) {
            inner.catalog.remove(&key);
            inner.catalog_order.retain(|candidate| candidate != &key);
            return Err(error);
        }
        let previous_active = inner.snapshot.active.clone();
        let snapshot = publish_catalog_locked(&mut inner);
        drop(inner);
        self.notify(snapshot.clone(), snapshot.active != previous_active);
        Ok(key)
    }

    fn remove_language(&self, key: &str) {
        let mut inner = self.inner.lock().expect("locale runtime poisoned");
        if inner.catalog.remove(key).is_some() {
            inner.catalog_order.retain(|candidate| candidate != key);
            let previous_active = inner.snapshot.active.clone();
            let snapshot = publish_catalog_locked(&mut inner);
            drop(inner);
            self.notify(snapshot.clone(), snapshot.active != previous_active);
        }
    }

    /// Register a single-locale dictionary. Duplicate `(namespace, locale)` occupants throw.
    pub fn register(
        self: &Arc<Self>,
        ns: &str,
        locale: &str,
        dict: LocaleDict,
    ) -> Result<impl FnOnce(), String> {
        if !valid_locale_id(locale) {
            return Err(format!("locale id \"{locale}\" is not a BCP 47-style tag"));
        }
        let key = locale_key(locale);
        {
            let mut inner = self.inner.lock().expect("locale runtime poisoned");
            let locales = inner.dicts.entry(ns.to_owned()).or_default();
            if locales.contains_key(&key) {
                return Err(format!(
                    "locale namespace \"{ns}\" already has locale \"{locale}\""
                ));
            }
            locales.insert(key.clone(), dict);
            let active = inner.snapshot.active.clone();
            let snapshot = Self::publish_locked(&mut inner, active, false, None);
            drop(inner);
            self.notify(snapshot, false);
        }
        let this = Arc::downgrade(self);
        let ns = ns.to_owned();
        Ok(move || {
            if let Some(this) = this.upgrade() {
                let mut inner = this.inner.lock().expect("locale runtime poisoned");
                if let Some(locales) = inner.dicts.get_mut(&ns) {
                    if locales.remove(&key).is_some() {
                        let active = inner.snapshot.active.clone();
                        let snapshot = Self::publish_locked(&mut inner, active, false, None);
                        drop(inner);
                        this.notify(snapshot, false);
                    }
                }
            }
        })
    }

    fn register_dictionary_unchecked(&self, ns: &str, locale: &str, dict: LocaleDict) {
        self.inner
            .lock()
            .expect("locale runtime poisoned")
            .dicts
            .entry(ns.to_owned())
            .or_default()
            .insert(locale_key(locale), dict);
    }

    /// Bind a namespace to a stable callable translate face.
    pub fn bind(
        self: &Arc<Self>,
        ns: &str,
    ) -> impl Fn(&str, Option<&[(&str, &str)]>) -> String + Send + Sync {
        let this = Arc::downgrade(self);
        let ns = ns.to_owned();
        move |key, params| {
            this.upgrade().map_or_else(
                || key.to_owned(),
                |runtime| runtime.translate(&ns, key, params),
            )
        }
    }

    /// Translate a key through namespace fallback, then common fallback, then the key itself.
    pub fn translate(&self, ns: &str, key: &str, params: Option<&[(&str, &str)]>) -> String {
        let chain = self.fallback_chain(&self.snapshot().active);
        let inner = self.inner.lock().expect("locale runtime poisoned");
        let mut template = lookup_locked(&inner, ns, key, &chain);
        if template.is_none() && ns != COMMON_NS {
            template = lookup_locked(&inner, COMMON_NS, key, &chain);
        }
        let mut template = template.unwrap_or_else(|| key.to_owned());
        if let Some(params) = params {
            for (name, value) in params {
                template = template.replace(&format!("{{{name}}}"), value);
            }
        }
        template
    }

    /// Resolve a lookup chain, falling directly to English across an unload gap.
    pub fn fallback_chain(&self, start: &str) -> Vec<String> {
        let inner = self.inner.lock().expect("locale runtime poisoned");
        fallback_chain_locked(&inner, start)
    }

    /// Adopt the accepted durable selection without writing it back.
    pub fn adopt_preference(&self, preference: Option<String>) {
        let (snapshot, changed) = {
            let mut inner = self.inner.lock().expect("locale runtime poisoned");
            inner.preference = preference;
            let target = resolve_active_locked(&inner);
            let changed = inner.snapshot.active != target;
            let snapshot = if changed {
                Self::publish_locked(&mut inner, target, true, None)
            } else {
                inner.snapshot.clone()
            };
            (snapshot, changed)
        };
        self.notify(snapshot, changed);
    }

    fn publish_locked(
        inner: &mut LocaleInner,
        active: String,
        _locale_changed: bool,
        locales: Option<Vec<LocaleDefinition>>,
    ) -> LocaleSnapshot {
        inner.snapshot = LocaleSnapshot {
            active,
            locales: locales.unwrap_or_else(|| inner.snapshot.locales.clone()),
            revision: inner.snapshot.revision.saturating_add(1),
        };
        inner.snapshot.clone()
    }

    fn notify(&self, snapshot: LocaleSnapshot, locale_changed: bool) {
        if locale_changed {
            for listener in self
                .change_listeners
                .lock()
                .expect("locale change listeners poisoned")
                .clone()
            {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    listener(snapshot.clone())
                }));
                if result.is_err() {
                    dsh_ui_prelude::tracing::error!("locale change subscriber crashed");
                }
            }
        }
        for listener in self
            .listeners
            .lock()
            .expect("locale listeners poisoned")
            .clone()
        {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener()));
            if result.is_err() {
                dsh_ui_prelude::tracing::error!("locale subscriber crashed");
            }
        }
    }
}

fn lookup_locked(inner: &LocaleInner, ns: &str, key: &str, chain: &[String]) -> Option<String> {
    let locales = inner.dicts.get(ns)?;
    for locale in chain {
        if let Some(value) = locales
            .get(&locale_key(locale))
            .and_then(|dict| dict.get(key))
        {
            return Some(value.clone());
        }
    }
    None
}

fn locale_list_locked(inner: &LocaleInner) -> Vec<LocaleDefinition> {
    inner
        .catalog_order
        .iter()
        .filter_map(|key| inner.catalog.get(key).cloned())
        .collect()
}

fn resolve_active_locked(inner: &LocaleInner) -> String {
    inner
        .preference
        .as_ref()
        .and_then(|preference| {
            inner
                .catalog
                .get(&locale_key(preference))
                .map(|locale| locale.id.clone())
        })
        .unwrap_or_else(|| inner.provisional.clone())
}

fn publish_catalog_locked(inner: &mut LocaleInner) -> LocaleSnapshot {
    inner.fallback_chains.clear();
    let locales = locale_list_locked(inner);
    inner.provisional = resolve_initial_locale(&locales, None);
    let active = resolve_active_locked(inner);
    let changed = active != inner.snapshot.active;
    LocaleRuntime::publish_locked(inner, active, changed, Some(locales))
}

fn assert_fallback_chain(inner: &LocaleInner, start: &str) -> Result<(), String> {
    let mut seen = HashSet::new();
    let mut current = inner.catalog.get(&locale_key(start));
    while let Some(language) = current {
        let key = locale_key(&language.id);
        if seen.contains(&key) {
            return Err(format!(
                "locale fallback cycle includes \"{}\"",
                language.id
            ));
        }
        seen.insert(key.clone());
        if key == FALLBACK_LOCALE {
            return Ok(());
        }
        let Some(fallback) = &language.fallback else {
            return Err(format!(
                "locale \"{}\" fallback chain does not reach \"{FALLBACK_LOCALE}\"",
                language.id
            ));
        };
        current = inner.catalog.get(&locale_key(fallback));
        if current.is_none() {
            return Err(format!("locale fallback \"{fallback}\" is not registered"));
        }
    }
    Ok(())
}

fn fallback_chain_locked(inner: &LocaleInner, start: &str) -> Vec<String> {
    let start_key = locale_key(start);
    if let Some(cached) = inner.fallback_chains.get(&start_key) {
        return cached.clone();
    }
    let mut chain = Vec::new();
    let mut seen = HashSet::new();
    let mut current = inner.catalog.get(&start_key);
    while let Some(language) = current {
        let key = locale_key(&language.id);
        if seen.contains(&key) {
            break;
        }
        seen.insert(key);
        chain.push(language.id.clone());
        current = language
            .fallback
            .as_ref()
            .and_then(|fallback| inner.catalog.get(&locale_key(fallback)));
    }
    if !seen.contains(FALLBACK_LOCALE) {
        chain.push(FALLBACK_LOCALE.to_owned());
    }
    chain
}

/// The first registered locale the system asks for. Exact regional registrations
/// win before a language-wide fallback.
pub fn detect_system_locale(locales: &[LocaleDefinition], languages: &[String]) -> Option<String> {
    for tag in languages {
        let requested = locale_key(tag);
        if let Some(exact) = locales
            .iter()
            .find(|locale| locale_key(&locale.id) == requested)
        {
            return Some(exact.id.clone());
        }
        let primary = requested.split('-').next().unwrap_or_default();
        if let Some(found) = locales
            .iter()
            .find(|locale| locale_key(&locale.id).split('-').next().unwrap_or_default() == primary)
        {
            return Some(found.id.clone());
        }
    }
    None
}

fn resolve_initial_locale(locales: &[LocaleDefinition], languages: Option<&[String]>) -> String {
    languages
        .and_then(|languages| detect_system_locale(locales, languages))
        .unwrap_or_else(|| FALLBACK_LOCALE.to_owned())
}

/// Point the native document-language equivalent at the active locale.
/// `zh` is reported as `zh-CN`, matching the browser document contract.
pub fn document_language(active: &str) -> &str {
    if active == "zh" { "zh-CN" } else { active }
}
