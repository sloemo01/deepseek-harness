//! Geometry transcribed from the unit's CSS modules, plus the two alias tokens
//! the prelude palette does not carry yet.

use dsh_ui_prelude::Palette;
use dsh_ui_prelude::gpui::Rgba;

/// `--dsw-alias-settings-card-fill: var(--dsw-alias-bg-layer-2)`.
pub fn settings_card_fill(p: &Palette) -> Rgba {
    p.alias_bg_layer_2
}

/// `--dsw-alias-settings-card-stroke: var(--dsw-alias-border-l4)`.
pub fn settings_card_stroke(p: &Palette) -> Rgba {
    p.alias_border_l4
}

/// `AgentPresetLabel.module.css`.
pub mod label {
    pub const GAP: f32 = 4.0;
    pub const MAX_WIDTH: f32 = 180.0;
    pub const HEIGHT: f32 = 22.0;
    pub const FONT: f32 = 12.0;
    pub const ICON: f32 = 14.0;
    /// `@container (max-width: 540px)` hides the label first.
    pub const HIDE_BELOW_ROW: f32 = 540.0;
}

/// `AgentPresetSeat.module.css`.
pub mod seat {
    pub const ANCHOR_MIN: f32 = 54.0;
    pub const MAX_WIDTH: f32 = 240.0;
    pub const MIN_HEIGHT: f32 = 28.0;
    pub const PAD_X: f32 = 8.0;
    pub const GAP: f32 = 4.0;
    pub const FONT: f32 = 13.0;
    pub const LINE: f32 = 20.0;
    pub const ICON: f32 = 16.0;
    pub const CHEVRON: f32 = 14.0;
    pub const ITEM_MAX: f32 = 280.0;
    pub const ITEM_DESC_FONT: f32 = 12.0;
    pub const ITEM_DESC_LINE: f32 = 16.0;
}

/// `AgentPresetSection.module.css`.
pub mod section {
    pub const GAP: f32 = 24.0;
    pub const MAX_WIDTH: f32 = 720.0;
    pub const GROUP_GAP: f32 = 10.0;
    pub const GROUP_EXTRA: f32 = 8.0;
    pub const CARD_MIN: f32 = 268.0;
    pub const CARD_GAP: f32 = 12.0;
    pub const CARD_PAD: (f32, f32, f32) = (14.0, 16.0, 12.0);
    pub const DESC_LINES: usize = 4;
    pub const DESC_FONT: f32 = 13.0;
    pub const DESC_LINE: f32 = 13.0 * 1.55;
    pub const NAME_FONT: f32 = 15.0;
    pub const NAME_LINE: f32 = 15.0 * 1.4;
    pub const ID_FONT: f32 = 11.0;
    pub const ID_LINE: f32 = 21.0;
    pub const CREATOR_HEIGHT: f32 = 44.0;
    pub const VIEWER_WIDTH: f32 = 720.0;
    pub const VIEWER_MAX_HEIGHT: f32 = 560.0;
    pub const VIEWER_FONT: f32 = 12.5;

    /// `repeat(auto-fill, minmax(268px, 1fr))` column count for a content width.
    pub fn columns(width: f32) -> usize {
        (((width + CARD_GAP) / (CARD_MIN + CARD_GAP)).floor() as usize).max(1)
    }
}

/// `PresetGuideDialog.module.css`.
pub mod guide {
    pub const WIDTH: f32 = 640.0;
    pub const HEIGHT: f32 = 600.0;
    pub const HEADER_PAD: (f32, f32, f32, f32) = (24.0, 24.0, 20.0, 28.0);
    pub const TITLE_FONT: f32 = 20.0;
    pub const TITLE_LINE: f32 = 28.0;
    pub const CLOSE: f32 = 32.0;
    pub const TABS_MARGIN: (f32, f32) = (28.0, 22.0);
    pub const EXAMPLE_GAP: f32 = 28.0;
}

#[cfg(test)]
mod tests {
    #[test]
    fn auto_fill_columns() {
        assert_eq!(super::section::columns(720.0), 2);
        assert_eq!(super::section::columns(560.0), 2);
        assert_eq!(super::section::columns(500.0), 1);
    }
}
