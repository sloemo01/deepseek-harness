//! Plugin composition ported from the oracle's `apply` in `client/index.ts`:
//! provide the theme service, register the feature-owned Appearance and font
//! settings rows into the General section's item slot, mirror snapshots into
//! the row stores, and wire the desktop font-size shortcuts.
//!
//! Cross-lane facades: the cordis slots/locale/shortcuts services have no
//! native counterpart yet, so this module defines narrow traits
//! ([`ThemePluginFacades`]) the integrator binds to the real client shell.
//! Slot registration order and ids are the oracle's: `appearance` order 10,
//! `font-size` order 11, both under `settings.general.item` with locale
//! namespace `settings.theme`.

use std::sync::{Arc, Mutex};

use crate::units::u138a::{ThemeRuntime, ThemeSnapshot, ThemeTokenOverrides};

use super::icon_sprite::IconSprite;
use super::settings_store::{AppearanceRowStore, FontRowStore};
use super::shortcuts::{DECREASE_COMMAND, INCREASE_COMMAND};

/// Namespace owning this feature's settings-row copy.
pub const SETTINGS_NS: &str = "settings.theme";

/// Slot registrations, in declaration order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SlotRegistration {
    /// Slot name — always `settings.general.item` for this feature.
    pub name: &'static str,
    /// Registration id within the slot.
    pub id: &'static str,
    /// Ordering key within the slot.
    pub order: u32,
}

/// The two row registrations the oracle declares.
pub const SLOT_REGISTRATIONS: &[SlotRegistration] = &[
    SlotRegistration {
        name: "settings.general.item",
        id: "appearance",
        order: 10,
    },
    SlotRegistration {
        name: "settings.general.item",
        id: "font-size",
        order: 11,
    },
];

/// Narrow bindings the native client shell provides at composition time.
/// Documented cross-lane obligations:
/// - locale registration ships the eight `settings.theme` dictionaries
///   (already ported verbatim in `u138a::locales`);
/// - shortcut registration reserves the fixed bindings of
///   [`super::shortcuts`] on desktop runtimes and routes input through
///   [`super::shortcuts::match_font_size_gesture`].
pub trait ThemePluginFacades: Send + Sync {
    /// Register the feature's locale dictionaries (`settings.theme`).
    fn register_locales(&self) {}
    /// Reserve the fixed desktop font-size shortcuts; non-desktop runtimes
    /// skip this entirely (the oracle gates on `shortcuts.runtime`).
    fn register_font_size_shortcuts(&self) {}
    /// Apply a resolved snapshot to the native presenter (palette swap).
    fn present(&self, _snapshot: &ThemeSnapshot) {}
}

/// A font-size adjustment commanded by the desktop chords: all three roles
/// move together, clamped per role (`adjustFontSizes` in the oracle).
pub type FontSizeAdjustment = i32;

/// The composed feature: theme runtime plus the row stores and icon sprite
/// the apply world owns. Row components read the stores; this owner is the
/// only writer, mirroring every published snapshot in revision order.
pub struct ThemePlugin {
    pub runtime: Arc<ThemeRuntime>,
    pub appearance_store: Arc<Mutex<AppearanceRowStore>>,
    pub font_store: Arc<Mutex<FontRowStore>>,
    pub icon_sprite: Arc<Mutex<IconSprite>>,
}

impl ThemePlugin {
    /// Compose the feature over a runtime and facades. Equivalent to the
    /// oracle's `apply` up to service provision: locale registration, row
    /// store creation, sprite installation with the active theme's icons,
    /// and the snapshot mirror subscription (returned as a disposer).
    pub fn compose(
        runtime: Arc<ThemeRuntime>,
        facades: &dyn ThemePluginFacades,
        fallbacks: &std::collections::BTreeMap<String, String>,
    ) -> (Self, Box<dyn FnOnce() + Send>) {
        facades.register_locales();
        facades.register_font_size_shortcuts();
        let plugin = Self {
            appearance_store: Arc::new(Mutex::new(AppearanceRowStore::new())),
            font_store: Arc::new(Mutex::new(FontRowStore::new())),
            icon_sprite: Arc::new(Mutex::new(IconSprite::new())),
            runtime: Arc::clone(&runtime),
        };
        // Install the sprite with the active theme's replacements.
        {
            let snapshot = runtime.snapshot();
            if let Ok(mut sprite) = plugin.icon_sprite.lock() {
                sprite.apply(fallbacks, Some(&snapshot.active.icons));
            }
        }
        let appearance = Arc::clone(&plugin.appearance_store);
        let font = Arc::clone(&plugin.font_store);
        let sprite = Arc::clone(&plugin.icon_sprite);
        let facades_present = {
            // The presenter hook is borrowed per event; the facade object is
            // owned by the shell, so presentation is re-implemented as a
            // snapshot mirror here and the shell binds its own listener.
            ()
        };
        let _ = facades_present;
        let fallbacks = fallbacks.clone();
        let dispose = runtime.subscribe(move |snapshot| {
            if let Ok(mut store) = appearance.lock() {
                store.sync_snapshot(&snapshot);
            }
            if let Ok(mut store) = font.lock() {
                store.sync_snapshot(&snapshot);
            }
            if let Ok(mut sprite) = sprite.lock() {
                sprite.apply(&fallbacks, Some(&snapshot.active.icons));
            }
        });
        (plugin, dispose)
    }

    /// Shared font-size adjustment (`adjust(delta)`): all three roles move
    /// together, each clamped to its own range.
    pub fn adjust_font_sizes(&self, delta: FontSizeAdjustment) {
        self.runtime.adjust_font_sizes(delta);
    }

    /// Command ids of the fixed shortcuts this feature owns.
    pub fn shortcut_commands() -> [&'static str; 2] {
        [INCREASE_COMMAND, DECREASE_COMMAND]
    }
}

/// Validate untyped override input from model-authored dynamic packages with
/// the oracle's exact teaching errors (`validateOverrides` in
/// `client/index.ts`). Typed Rust callers cannot express the failure; this
/// boundary exists for the dynamic-package facade.
pub fn validate_overrides_json(
    source: &str,
    tokens: &serde_json::Map<String, serde_json::Value>,
) -> Result<ThemeTokenOverrides, String> {
    let mut validated = ThemeTokenOverrides::new();
    for (name, value) in tokens {
        if let Some(string) = value.as_str() {
            return Err(format!(
                "theme override \"{name}\" from \"{source}\" is a bare string — pass {{ light: {}, dark: {} }} (repeat the value when it is the same in both palettes); a single value goes illegible when the user switches color scheme",
                serde_json::to_string(string).unwrap_or_default(),
                serde_json::to_string(string).unwrap_or_default(),
            ));
        }
        let light = value.get("light").and_then(|v| v.as_str());
        let dark = value.get("dark").and_then(|v| v.as_str());
        match (light, dark) {
            (Some(light), Some(dark)) => {
                validated.insert(
                    name.clone(),
                    crate::units::u138a::ThemeTokenModes {
                        light: light.to_owned(),
                        dark: dark.to_owned(),
                    },
                );
            }
            _ => {
                return Err(format!(
                    "theme override \"{name}\" from \"{source}\" must map to a {{ light, dark }} pair of strings — one value per color scheme"
                ));
            }
        }
    }
    Ok(validated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_registrations_match_the_oracle() {
        assert_eq!(SLOT_REGISTRATIONS[0].id, "appearance");
        assert_eq!(SLOT_REGISTRATIONS[0].order, 10);
        assert_eq!(SLOT_REGISTRATIONS[1].id, "font-size");
        assert_eq!(SLOT_REGISTRATIONS[1].order, 11);
        assert!(
            SLOT_REGISTRATIONS
                .iter()
                .all(|r| r.name == "settings.general.item")
        );
    }

    struct NoopFacades;
    impl ThemePluginFacades for NoopFacades {}

    #[test]
    fn compose_mirrors_snapshots_into_stores() {
        let runtime = ThemeRuntime::new(None, false, None);
        let fallbacks = std::collections::BTreeMap::new();
        let (plugin, _dispose) =
            ThemePlugin::compose(Arc::clone(&runtime), &NoopFacades, &fallbacks);
        runtime.set_theme("dark").unwrap();
        let store = plugin.appearance_store.lock().unwrap();
        assert_eq!(
            store.state().preference,
            crate::units::u138a::ThemePreference::Dark
        );
        assert!(store.state().revision >= 1);
    }

    #[test]
    fn bare_string_overrides_fail_with_the_teaching_error() {
        let mut tokens = serde_json::Map::new();
        tokens.insert("--dsw-alias-bg-base".into(), serde_json::json!("red"));
        let error = validate_overrides_json("pkg", &tokens).unwrap_err();
        assert_eq!(
            error,
            "theme override \"--dsw-alias-bg-base\" from \"pkg\" is a bare string — pass { light: \"red\", dark: \"red\" } (repeat the value when it is the same in both palettes); a single value goes illegible when the user switches color scheme"
        );
    }

    #[test]
    fn malformed_pairs_fail_with_the_pair_error() {
        let mut tokens = serde_json::Map::new();
        tokens.insert("--x".into(), serde_json::json!({ "light": "a" }));
        let error = validate_overrides_json("pkg", &tokens).unwrap_err();
        assert_eq!(
            error,
            "theme override \"--x\" from \"pkg\" must map to a { light, dark } pair of strings — one value per color scheme"
        );
    }

    #[test]
    fn valid_pairs_validate() {
        let mut tokens = serde_json::Map::new();
        tokens.insert(
            "--x".into(),
            serde_json::json!({ "light": "a", "dark": "b" }),
        );
        let validated = validate_overrides_json("pkg", &tokens).unwrap();
        assert_eq!(validated["--x"].light, "a");
        assert_eq!(validated["--x"].dark, "b");
    }
}
