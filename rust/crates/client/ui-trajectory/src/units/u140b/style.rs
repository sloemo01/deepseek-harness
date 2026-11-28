//! Geometry and colour resolution transcribed from the trajectory CSS modules.
//!
//! GPUI has no CSS custom-property indirection or `color-mix`; every token is
//! resolved against the active prelude palette at render time, and the CSS
//! `color-mix(in srgb, …)` expressions are evaluated with the same direct
//! channel interpolation.

use dsh_ui_prelude::Palette;
use dsh_ui_prelude::gpui::Rgba;

use crate::units::u132a::TrajectoryCellKind;

/// Evaluate `color-mix(in srgb, a weight, b)` for the two-color forms used by
/// the source stylesheets. `weight` is the fraction of `a` in the output.
pub fn srgb_mix(a: Rgba, b: Rgba, weight: f32) -> Rgba {
    let inverse = 1.0 - weight;
    Rgba {
        r: a.r * weight + b.r * inverse,
        g: a.g * weight + b.g * inverse,
        b: a.b * weight + b.b * inverse,
        a: a.a * weight + b.a * inverse,
    }
}

/// `TrajectoryCell.module.css`.
pub mod cell {
    pub const HEIGHT: f32 = 38.0;
    pub const PADDING_LEFT: f32 = 20.0;
    pub const PADDING_RIGHT: f32 = 8.0;
    pub const SUBTOOL_PADDING_LEFT: f32 = 28.0;
    pub const GAP: f32 = 24.0;
    pub const BORDER: f32 = 0.5;
    pub const SELECTED_BORDER: f32 = 2.0;
    pub const INDEX_WIDTH: f32 = 24.0;
    pub const TAG_SLOT_WIDTH: f32 = 80.0;
    pub const TAG_HEIGHT: f32 = 22.0;
    pub const TAG_PADDING_X: f32 = 4.0;
    pub const TRAILING_WIDTH: f32 = 320.0;
    pub const COLUMN_WIDTH: f32 = 71.0;
    pub const COLUMN_GAP: f32 = 12.0;
    pub const FONT_SIZE: f32 = 13.0;
    pub const LINE_HEIGHT: f32 = 20.0;
}

/// `TrajectoryGroupHeader.module.css`.
pub mod group {
    pub const HEIGHT: f32 = 36.0;
    pub const PADDING_X: f32 = 20.0;
    pub const GAP: f32 = 24.0;
    pub const FONT_SIZE: f32 = 13.0;
    pub const LINE_HEIGHT: f32 = 20.0;
}

/// `TrajectoryTurnHeader.module.css` and `TrajectoryTurn.module.css`.
pub mod turn {
    pub const HEADER_HEIGHT: f32 = 44.0;
    pub const CONTENT_WIDTH: f32 = 880.0;
    pub const INNER_PADDING_X: f32 = 16.0;
    pub const BODY_GAP: f32 = 10.0;
    pub const BODY_PADDING_TOP: f32 = 8.0;
    pub const BODY_PADDING_X: f32 = 16.0;
    pub const BODY_PADDING_BOTTOM: f32 = 22.0;
    pub const COLUMNS_WIDTH: f32 = 320.0;
    pub const COLUMN_WIDTH: f32 = 71.0;
    pub const COLUMN_GAP: f32 = 12.0;
    pub const COLUMNS_MARGIN_RIGHT: f32 = 8.0;
    pub const FONT_SIZE: f32 = 13.0;
    pub const LINE_HEIGHT: f32 = 20.0;
}

/// `TrajectoryToolbar.module.css`.
pub mod toolbar {
    pub const HEIGHT: f32 = 32.0;
    pub const BORDER: f32 = 0.5;
    pub const INNER_PADDING_Y: f32 = 4.0;
    pub const INNER_PADDING_X: f32 = 6.0;
    pub const INNER_ROW_GAP: f32 = 4.0;
    pub const INNER_COLUMN_GAP: f32 = 8.0;
    pub const ACTIONS_GAP: f32 = 2.0;
    pub const BUTTON_HEIGHT: f32 = 20.0;
    pub const TOGGLE_PADDING_X: f32 = 7.0;
    pub const ACTION_PADDING_X: f32 = 5.0;
    pub const BUTTON_GAP: f32 = 4.0;
    pub const FONT_SIZE: f32 = 12.0;
    pub const LINE_HEIGHT: f32 = 16.0;
    pub const CLOCK_SIZE: f32 = 12.0;
    pub const ACTION_ICON_SIZE: f32 = 14.0;
    pub const SEARCH_WIDTH: f32 = 164.0;
    pub const SEARCH_MIN_WIDTH: f32 = 84.0;
    pub const SEARCH_HEIGHT: f32 = 22.0;
    pub const SEARCH_PADDING_X: f32 = 6.0;
    pub const SEARCH_GAP: f32 = 4.0;
    pub const SEARCH_ICON_SIZE: f32 = 11.0;
    pub const SEARCH_BORDER: f32 = 0.5;
}

/// `views.module.css`.
pub mod view {
    pub const TOOLBAR_HEIGHT: f32 = 32.0;
    pub const DEFAULT_COMPOSER_HEIGHT: f32 = 152.0;
    pub const BOTTOM_CLEARANCE_EXTRA: f32 = 16.0;
}

/// The foreground/background pair for one `.tag*` rule.
pub fn tag_colors(kind: TrajectoryCellKind, p: &Palette) -> (Rgba, Rgba) {
    match kind {
        TrajectoryCellKind::System | TrajectoryCellKind::Compacted => {
            (p.alias_label_secondary, p.alias_bg_module_platform)
        }
        TrajectoryCellKind::User => (
            p.alias_state_success_primary,
            p.alias_state_success_tertiary,
        ),
        TrajectoryCellKind::Context => (
            srgb_mix(p.alias_state_success_primary, p.alias_label_secondary, 0.68),
            p.alias_state_success_tertiary,
        ),
        TrajectoryCellKind::Message => {
            let foreground = srgb_mix(
                p.alias_brand_primary_new_colorprimary_new_color,
                p.alias_state_error_secondary,
                0.60,
            );
            let mixed = srgb_mix(
                p.alias_brand_primary_new_colorprimary_new_color,
                p.alias_state_error_secondary,
                0.55,
            );
            (foreground, srgb_mix(mixed, p.alias_bg_layer_1, 0.15))
        }
        TrajectoryCellKind::Tool => (p.alias_state_warn_label, p.alias_state_warn_tertiary),
        TrajectoryCellKind::Subtool => (
            srgb_mix(p.alias_state_warn_label, p.alias_label_tertiary, 0.62),
            srgb_mix(p.alias_state_warn_tertiary, p.alias_bg_layer_1, 0.58),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn srgb_mix_weights_the_first_color() {
        let black = Rgba {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
        };
        let white = Rgba {
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 1.0,
        };
        let mixed = srgb_mix(white, black, 0.68);
        assert!((mixed.r - 0.68).abs() < f32::EPSILON);
        assert_eq!(mixed.a, 1.0);
    }
}
