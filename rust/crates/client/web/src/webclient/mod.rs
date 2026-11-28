//! Idiomatic browser-shell presentation seam used by the migration units.
//!
//! The module keeps localization, semantic accessibility, theme class tokens,
//! and stylesheet security platform-neutral. Toolkit-specific adapters consume
//! these projections rather than embedding copy, inline style, or hardcoded
//! color values in renderers.

pub mod accessibility;
pub mod app;
pub mod boot;
pub mod composition;
pub mod locale;
pub mod memory;
pub mod settings;
#[cfg(target_arch = "wasm32")]
pub mod settings_leptos;
pub mod styling;
pub mod theme;

pub use accessibility::{AccessibilityAdapter, AccessibilityNode, LiveRegion, SemanticRole};
pub use app::*;
pub use boot::*;
pub use locale::{BrowserCopyKey, BrowserLocalizer};
pub use memory::{BrowserShellMemoryProfile, MemoryBudgetViolation, validate_memory_budget};
pub use styling::{
    BASE_STYLESHEET, BRAND_FONT_STYLESHEET, InlineStyleViolation, REQUIRED_STYLESHEETS,
    StylesheetAsset, native_stylesheet_inputs, validate_no_inline_styles,
    validate_stylesheet_inputs,
};
pub use theme::{BrowserThemeClasses, ThemeClass};

pub use composition::*;
