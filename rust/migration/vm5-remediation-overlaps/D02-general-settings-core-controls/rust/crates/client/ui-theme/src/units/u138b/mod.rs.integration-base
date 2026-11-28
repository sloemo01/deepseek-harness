//! Native port of `packages/client/ui-theme/src/client/` — the browser theme
//! plugin's feature surface: settings-row stores, the document icon sprite,
//! the stylesheet installer's DPR logic, desktop font-size shortcuts, the
//! four settings rows and the plugin composition facade.

pub mod icon_sprite;
pub mod input;
pub mod plugin;
pub mod rows;
pub mod settings_store;
pub mod shortcuts;
pub mod styles;

pub use icon_sprite::{
    DROPPED_ATTRIBUTES, IconReplacements, IconSprite, validate_icon_markup, validate_icons,
};
pub use input::{FamilyFieldEvent, FamilyFieldInput, MAX_LENGTH};
pub use plugin::{FontSizeAdjustment, ThemePlugin, ThemePluginFacades};
pub use rows::{
    AppearanceRow, FontFamilyRow, FontSettingsGroup, FontSizeRowExpander, commit_family,
    stepped_size,
};
pub use settings_store::{AppearanceRowState, AppearanceRowStore, FontRowState, FontRowStore};
pub use shortcuts::{Binding, Gesture, fixed_bindings, match_font_size_gesture};
pub use styles::{HAIRLINE_WIDTH_PROPERTY, STYLESHEETS, hairline_width};
