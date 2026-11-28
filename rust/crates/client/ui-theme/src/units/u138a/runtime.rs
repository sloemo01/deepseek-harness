//! Native theme registry, durable preference owner, token layers, and font settings.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};

use super::settings::{
    FontFamilies, FontRole, FontSizes, ThemePreference, ThemeSettings, is_font_size,
    normalize_font_family,
};

pub const SETTINGS_NS: &str = "settings.theme";

pub type ThemeTokens = BTreeMap<String, String>;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeTokenModes {
    pub light: String,
    pub dark: String,
}

pub type ThemeTokenOverrides = BTreeMap<String, ThemeTokenModes>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ColorScheme {
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThemeDefinition {
    pub id: String,
    pub color_scheme: ColorScheme,
    pub tokens: ThemeTokens,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub icons: BTreeMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ThemeSnapshot {
    pub preference: ThemePreference,
    pub font_sizes: FontSizes,
    pub font_families: FontFamilies,
    pub active: ThemeDefinition,
    pub themes: Vec<ThemeDefinition>,
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeTokenInspection {
    pub name: String,
    pub description: String,
    pub value_type: String,
    pub requires_light_and_dark: bool,
    pub css_variable: Option<String>,
}

pub trait ThemeSettingsStore: Send + Sync {
    fn snapshot(&self) -> Option<ThemeSettings>;
    fn set_field(&self, field: &str, value: serde_json::Value) -> Result<(), String>;
    fn subscribe(&self, listener: Box<dyn Fn() + Send + Sync>) -> Box<dyn Fn() + Send + Sync>;
}

struct ThemeInner {
    themes: Vec<ThemeDefinition>,
    preference: ThemePreference,
    font_sizes: FontSizes,
    font_families: FontFamilies,
    revision: u64,
    snapshot: ThemeSnapshot,
    system_dark: bool,
    overrides: HashMap<String, (u64, ThemeTokenOverrides)>,
    override_seq: u64,
}

/// Theme registry and preference owner. `light`/`dark` are built in; third-party
/// themes register alias-token overrides. Token layers compose in sequence order.
pub struct ThemeRuntime {
    inner: Mutex<ThemeInner>,
    listeners: Arc<Mutex<Vec<Arc<dyn Fn(ThemeSnapshot) + Send + Sync>>>>,
    host: Option<Arc<dyn ThemeSettingsStore>>,
}

impl ThemeRuntime {
    pub fn new(
        host: Option<Arc<dyn ThemeSettingsStore>>,
        system_dark: bool,
        bootstrap: Option<ThemeSettings>,
    ) -> Arc<Self> {
        let bootstrap = bootstrap.unwrap_or_default();
        let themes = vec![
            ThemeDefinition {
                id: "light".into(),
                color_scheme: ColorScheme::Light,
                tokens: ThemeTokens::new(),
                icons: BTreeMap::new(),
            },
            ThemeDefinition {
                id: "dark".into(),
                color_scheme: ColorScheme::Dark,
                tokens: ThemeTokens::new(),
                icons: BTreeMap::new(),
            },
        ];
        let mut inner = ThemeInner {
            themes,
            preference: bootstrap.preference,
            font_sizes: bootstrap.font_sizes(),
            font_families: bootstrap.font_families(),
            revision: 0,
            snapshot: ThemeSnapshot {
                preference: ThemePreference::System,
                font_sizes: FontSizes::default(),
                font_families: FontFamilies::default(),
                active: ThemeDefinition {
                    id: "light".into(),
                    color_scheme: ColorScheme::Light,
                    tokens: ThemeTokens::new(),
                    icons: BTreeMap::new(),
                },
                themes: Vec::new(),
                revision: 0,
            },
            system_dark,
            overrides: HashMap::new(),
            override_seq: 0,
        };
        inner.snapshot = build_snapshot(&inner);
        let runtime = Arc::new(Self {
            inner: Mutex::new(inner),
            listeners: Arc::new(Mutex::new(Vec::new())),
            host,
        });
        if let Some(host) = &runtime.host {
            if let Some(section) = host.snapshot() {
                runtime.adopt(section);
            }
        }
        runtime
    }

    pub fn snapshot(&self) -> ThemeSnapshot {
        self.inner
            .lock()
            .expect("theme runtime poisoned")
            .snapshot
            .clone()
    }

    pub fn subscribe(
        &self,
        listener: impl Fn(ThemeSnapshot) + Send + Sync + 'static,
    ) -> Box<dyn FnOnce() + Send> {
        let listener: Arc<dyn Fn(ThemeSnapshot) + Send + Sync> = Arc::new(listener);
        self.listeners
            .lock()
            .expect("theme listeners poisoned")
            .push(Arc::clone(&listener));
        let listeners = Arc::clone(&self.listeners);
        Box::new(move || {
            listeners
                .lock()
                .expect("theme listeners poisoned")
                .retain(|candidate| !Arc::ptr_eq(candidate, &listener))
        })
    }

    pub fn set_system_dark(&self, dark: bool) {
        let changed = {
            let mut inner = self.inner.lock().expect("theme runtime poisoned");
            inner.system_dark = dark;
            if inner.preference == ThemePreference::System {
                Some(publish_locked(&mut inner))
            } else {
                None
            }
        };
        if let Some(snapshot) = changed {
            self.notify(snapshot);
        }
    }

    pub fn set_theme(&self, id: &str) -> Result<(), String> {
        let (snapshot, field) = {
            let mut inner = self.inner.lock().expect("theme runtime poisoned");
            if id != "system" && !inner.themes.iter().any(|theme| theme.id == id) {
                return Err(format!("theme \"{id}\" is not registered"));
            }
            let Some(preference) = ThemePreference::parse(id) else {
                // Custom themes resolve as their color scheme but the durable product
                // preference schema accepts only light/dark/system. Keep the live id
                // out of the durable field, matching the TypeScript registry boundary.
                return Err(format!(
                    "theme \"{id}\" is not a built-in persistable preference"
                ));
            };
            if inner.preference == preference {
                return Ok(());
            }
            inner.preference = preference;
            (publish_locked(&mut inner), preference.as_str())
        };
        if let Some(host) = &self.host {
            let _ = host.set_field("preference", serde_json::Value::String(field.to_owned()));
        }
        self.notify(snapshot);
        Ok(())
    }

    pub fn set_font_size(&self, role: FontRole, px: u32) -> Result<(), String> {
        let spec = role.spec();
        if !is_font_size(role, px) {
            return Err(format!(
                "{} font size {px} is outside {}..{}",
                role.as_str(),
                spec.min,
                spec.max
            ));
        }
        let snapshot = {
            let mut inner = self.inner.lock().expect("theme runtime poisoned");
            if inner.font_sizes.get(role) == px {
                return Ok(());
            }
            inner.font_sizes = inner.font_sizes.with(role, px);
            publish_locked(&mut inner)
        };
        if let Some(host) = &self.host {
            let _ = host.set_field(spec.field, serde_json::json!(px));
        }
        self.notify(snapshot);
        Ok(())
    }

    pub fn adjust_font_sizes(&self, delta: i32) {
        let mut writes = Vec::new();
        let snapshot = {
            let mut inner = self.inner.lock().expect("theme runtime poisoned");
            let mut sizes = inner.font_sizes;
            let mut changed = false;
            for role in FontRole::ALL {
                let spec = role.spec();
                let current = sizes.get(role) as i32;
                let next = (current + delta).clamp(spec.min as i32, spec.max as i32) as u32;
                if next as i32 != current {
                    sizes = sizes.with(role, next);
                    writes.push((spec.field, next));
                    changed = true;
                }
            }
            if !changed {
                return;
            }
            inner.font_sizes = sizes;
            publish_locked(&mut inner)
        };
        if let Some(host) = &self.host {
            for (field, value) in writes {
                let _ = host.set_field(field, serde_json::json!(value));
            }
        }
        self.notify(snapshot);
    }

    pub fn set_font_family(&self, role: FontRole, value: &str) {
        let normalized = normalize_font_family(value);
        let snapshot = {
            let mut inner = self.inner.lock().expect("theme runtime poisoned");
            if inner.font_families.get(role) == normalized {
                return;
            }
            inner.font_families = inner.font_families.with(role, normalized.clone());
            publish_locked(&mut inner)
        };
        if let Some(host) = &self.host {
            let _ = host.set_field(role.family_field(), serde_json::Value::String(normalized));
        }
        self.notify(snapshot);
    }

    pub fn adopt(&self, section: ThemeSettings) {
        let snapshot = {
            let mut inner = self.inner.lock().expect("theme runtime poisoned");
            let sizes = section.font_sizes();
            let families = section.font_families();
            if inner.preference == section.preference
                && inner.font_sizes == sizes
                && inner.font_families == families
            {
                return;
            }
            inner.preference = section.preference;
            inner.font_sizes = sizes;
            inner.font_families = families;
            publish_locked(&mut inner)
        };
        self.notify(snapshot);
    }

    pub fn register(
        self: &Arc<Self>,
        mut definition: ThemeDefinition,
    ) -> Result<impl FnOnce(), String> {
        if definition.id == "system" {
            return Err("\"system\" is a preference, not a registrable theme id".into());
        }
        validate_icons(&definition.id, &definition.icons)?;
        let snapshot = {
            let mut inner = self.inner.lock().expect("theme runtime poisoned");
            if inner.themes.iter().any(|theme| theme.id == definition.id) {
                return Err(format!("theme \"{}\" is already registered", definition.id));
            }
            definition.tokens = definition.tokens.clone();
            inner.themes.push(definition.clone());
            publish_locked(&mut inner)
        };
        self.notify(snapshot);
        let this = Arc::downgrade(self);
        let id = definition.id;
        Ok(move || {
            if let Some(this) = this.upgrade() {
                let snapshot = {
                    let mut inner = this.inner.lock().expect("theme runtime poisoned");
                    if !inner.themes.iter().any(|theme| theme.id == id) {
                        return;
                    }
                    inner.themes.retain(|theme| theme.id != id);
                    publish_locked(&mut inner)
                };
                this.notify(snapshot);
            }
        })
    }

    pub fn override_tokens(
        self: &Arc<Self>,
        source: &str,
        tokens: ThemeTokenOverrides,
    ) -> Result<impl FnOnce(), String> {
        validate_overrides(source, &tokens)?;
        let seq = {
            let mut inner = self.inner.lock().expect("theme runtime poisoned");
            inner.override_seq += 1;
            let seq = inner.override_seq;
            inner.overrides.insert(source.to_owned(), (seq, tokens));
            let snapshot = publish_locked(&mut inner);
            drop(inner);
            self.notify(snapshot);
            seq
        };
        let this = Arc::downgrade(self);
        let source = source.to_owned();
        Ok(move || {
            if let Some(this) = this.upgrade() {
                let snapshot = {
                    let mut inner = this.inner.lock().expect("theme runtime poisoned");
                    if inner
                        .overrides
                        .get(&source)
                        .is_none_or(|(existing, _)| *existing != seq)
                    {
                        return;
                    }
                    inner.overrides.remove(&source);
                    publish_locked(&mut inner)
                };
                this.notify(snapshot);
            }
        })
    }

    pub fn export_inspect_tokens(&self) -> Vec<ThemeTokenInspection> {
        const BUILTIN: &[&str] = &[
            "--dsw-alias-bg-base",
            "--dsw-alias-bg-layer-1",
            "--dsw-alias-bg-layer-2",
            "--dsw-alias-bg-overlay",
            "--dsw-alias-border-l1",
            "--dsw-alias-label-primary",
            "--dsw-alias-label-secondary",
            "--dsw-alias-label-tertiary",
            "--dsw-alias-state-business-primary",
            "--dsw-alias-state-business-danger",
            "--dsw-specific-sidebar-fill",
        ];
        let inner = self.inner.lock().expect("theme runtime poisoned");
        let mut names: Vec<String> = BUILTIN.iter().map(|s| (*s).to_owned()).collect();
        for theme in &inner.themes {
            names.extend(theme.tokens.keys().cloned());
        }
        for (_, tokens) in inner.overrides.values() {
            names.extend(tokens.keys().cloned());
        }
        names.sort();
        names.dedup();
        names
            .into_iter()
            .map(|name| ThemeTokenInspection {
                css_variable: name.starts_with("--").then(|| name.clone()),
                name,
                description: "Theme token registered by the current Client composition.".into(),
                value_type: "CSS value".into(),
                requires_light_and_dark: true,
            })
            .collect()
    }

    fn notify(&self, snapshot: ThemeSnapshot) {
        for listener in self
            .listeners
            .lock()
            .expect("theme listeners poisoned")
            .clone()
        {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                listener(snapshot.clone())
            }));
        }
    }
}

fn publish_locked(inner: &mut ThemeInner) -> ThemeSnapshot {
    inner.revision += 1;
    inner.snapshot = build_snapshot(inner);
    inner.snapshot.clone()
}

fn build_snapshot(inner: &ThemeInner) -> ThemeSnapshot {
    let resolved = match inner.preference {
        ThemePreference::System => {
            if inner.system_dark {
                "dark"
            } else {
                "light"
            }
        }
        ThemePreference::Light => "light",
        ThemePreference::Dark => "dark",
    };
    let active = inner
        .themes
        .iter()
        .find(|theme| theme.id == resolved)
        .cloned()
        .unwrap_or_else(|| inner.themes[0].clone());
    let mut tokens = active.tokens.clone();
    let mut layers: Vec<_> = inner.overrides.values().collect();
    layers.sort_by_key(|(seq, _)| *seq);
    for (_, layer) in layers {
        for (name, modes) in layer {
            tokens.insert(
                name.clone(),
                match active.color_scheme {
                    ColorScheme::Light => modes.light.clone(),
                    ColorScheme::Dark => modes.dark.clone(),
                },
            );
        }
    }
    let active = ThemeDefinition { tokens, ..active };
    ThemeSnapshot {
        preference: inner.preference,
        font_sizes: inner.font_sizes,
        font_families: inner.font_families.clone(),
        active,
        themes: inner.themes.clone(),
        revision: inner.revision,
    }
}

fn validate_overrides(source: &str, tokens: &ThemeTokenOverrides) -> Result<(), String> {
    for (name, modes) in tokens {
        if modes.light.is_empty() || modes.dark.is_empty() {
            return Err(format!(
                "theme override \"{name}\" from \"{source}\" must map to a {{ light, dark }} pair of strings — one value per color scheme"
            ));
        }
    }
    Ok(())
}

fn validate_icons(theme: &str, icons: &BTreeMap<String, String>) -> Result<(), String> {
    for (name, markup) in icons {
        let fail = |problem: &str| format!("theme \"{theme}\" icon \"{name}\" {problem}");
        if !markup.trim_start().starts_with("<svg") {
            return Err(fail("is not a well-formed SVG-namespace <svg> document"));
        }
        if !markup.contains("viewBox") {
            return Err(fail("needs a viewBox"));
        }
        if markup.contains("<style") || markup.contains("<script") {
            return Err(fail("must not contain <style> or <script>"));
        }
        for part in markup.split("id=\"").skip(1) {
            if let Some(id) = part.split('\"').next() {
                if !id.starts_with(&format!("{name}-")) {
                    return Err(fail(&format!(
                        "element id \"{id}\" must start with \"{name}-\""
                    )));
                }
            }
        }
    }
    Ok(())
}
