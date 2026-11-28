//! GPUI-facing prelude for migrated client crates.
//!
//! Besides re-exporting GPUI, this crate owns the native visual foundation that
//! replaces `ui-theme`, `ui-primitives` icons, and the `ui-layout` column
//! solver, and adapts the platform-neutral client locale tables owned by
//! `dsh-client-ui-core`: tokens and typography ([`theme`]), geometry
//! ([`metrics`], [`layout`]), icon artwork and embedded assets ([`icons`],
//! [`assets`]), localized copy ([`locale`]), focus/scroll helpers
//! ([`components`]), and platform window behavior ([`window`]).

pub mod generated {
    pub mod icons;
    pub mod locales;
    pub mod tokens;
}

pub mod assets;
pub mod components;
pub mod composer;
pub mod icons;
pub mod layout;
pub mod locale;
pub mod markdown;
pub mod metrics;
pub mod navigation;
pub mod panel;
pub mod scroll;
pub mod theme;
pub mod window;
pub mod workspace_layout;

pub use dsh_prelude::*;
pub use gpui;
pub use gpui::{div, prelude::*, px, rgb, size};

pub use assets::DshAssets;
pub use components::{FocusRing, InputModality, WindowDragRegion};
pub use icons::{FishLogo, Icon, IconWeight, icon};
pub use locale::{Catalog, Locale, Localize, plural_suffix};
pub use theme::{ActiveTheme, Appearance, Elevation, Palette, Platform, Theme, ThemePreference};

/// Install every foundation global (theme, locale catalog, input modality) and
/// the embedded brand fonts. Call once inside `Application::run`.
pub fn init(cx: &mut gpui::App, system: Appearance, locale: Locale) {
    // The initial typography resolution performs installed-family matching, so
    // the embedded Montserrat faces must enter the text system first.
    if let Err(error) = assets::register_brand_fonts(cx) {
        // Brand text falls back to the system UI stack; nothing else depends on Montserrat.
        eprintln!("dsh-ui-prelude: brand fonts unavailable: {error:#}");
    }
    Theme::init(cx, system);
    Catalog::init(cx, locale);
    InputModality::init(cx);
}

#[cfg(test)]
mod tests {
    #[test]
    fn generated_locale_catalog_reexports_canonical_ui_core() {
        let source = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/generated/locales.rs"),
        )
        .expect("generated locale compatibility module");
        assert!(source.contains("pub use dsh_client_ui_core::locale::{MESSAGES, NAMESPACES};"));
        assert!(!source.contains("pub static MESSAGES"));
    }
}
