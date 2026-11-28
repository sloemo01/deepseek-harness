//! Minimal native visual foundation used by this migration unit.
//!
//! It is a scoped copy of the asset-independent parts of `dsh-ui-prelude`.
//! The shared crate currently embeds TypeScript oracle assets through paths absent
//! from sparse Rust-only migration worktrees, so depending on it makes every UI
//! lane uncompilable before integration. API shape and token/artwork bytes are kept
//! identical; the integrator can replace this module with `dsh-ui-prelude` once the
//! shared asset pipeline is available.

pub mod generated {
    pub mod icons;
    pub mod locales;
    pub mod tokens;
}

pub mod assets;
pub mod components;
pub mod icons;
pub mod locale;
pub mod metrics;
pub mod scroll;
pub mod theme;

pub use gpui;
pub use gpui::{div, prelude::*, px, rgb, size};

pub use assets::DshAssets;
pub use components::{FocusRing, InputModality, WindowDragRegion};
pub use icons::{FishLogo, Icon, IconWeight, icon};
pub use locale::{Catalog, Locale, Localize};
pub use theme::{ActiveTheme, Appearance, Elevation, Palette, Platform, Theme, ThemePreference};

pub fn init(cx: &mut gpui::App, system: Appearance, locale: Locale) {
    Theme::init(cx, system);
    Catalog::init(cx, locale);
    InputModality::init(cx);
}
