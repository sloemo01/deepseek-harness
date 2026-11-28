//! Native style contracts transcribed from the unit's stylesheet oracle.

/// `markdown/CodeBlock.module.css` geometry. Token bindings stay in the theme;
/// these values are the fixed layout and typography arithmetic.
pub mod code_block {
    pub const MARGIN_TOP: f32 = 16.0;
    pub const MARGIN_BOTTOM: f32 = 16.0;
    pub const NON_LAST_MARGIN_BOTTOM: f32 = 11.0;
    pub const BANNER_PADDING_Y: f32 = 9.0;
    pub const BANNER_PADDING_X: f32 = 14.0;
    pub const BANNER_GAP: f32 = 12.0;
    pub const BANNER_FONT_SIZE: f32 = 11.0;
    pub const BANNER_LINE_HEIGHT: f32 = 18.0;
    pub const CONTENT_PADDING: f32 = 16.0;
    pub const DIFF_PADDING_TOP: f32 = 8.0;
    pub const DIFF_PADDING_BOTTOM: f32 = 16.0;
    pub const DIFF_ROW_PADDING_X: f32 = 16.0;
    pub const DIFF_MARKER_MARGIN_CH: f32 = 1.0;
    pub const DIFF_INSET_BAR_WIDTH: f32 = 3.0;
    pub const CARD_BODY_PADDING_TOP: f32 = 6.0;
    pub const CARD_BODY_PADDING_X: f32 = 22.0;
    pub const CARD_BODY_PADDING_BOTTOM: f32 = 20.0;
    pub const LINE_NUMBER_GAP: f32 = 12.0;
}

/// `settings-form/fields.module.css` geometry.
pub mod settings_fields {
    pub const FIELD_GAP: f32 = 6.0;
    pub const FIELD_PADDING_Y: f32 = 12.0;
    pub const BORDER_WIDTH: f32 = 0.5;
    pub const HEAD_GAP: f32 = 8.0;
    pub const LABEL_FONT_SIZE: f32 = 13.0;
    pub const LABEL_LINE_HEIGHT: f32 = 19.5;
    pub const LABEL_GROUP_GAP: f32 = 4.0;
    pub const HELP_BUTTON_SIZE: f32 = 24.0;
    pub const HELP_FONT_SIZE: f32 = 12.0;
    pub const HELP_LINE_HEIGHT: f32 = 19.2;
    pub const HELP_PADDING_TOP: f32 = 10.0;
    pub const HELP_PARAGRAPH_GAP: f32 = 8.0;
    pub const BADGE_GAP: f32 = 8.0;
    pub const RESET_FONT_SIZE: f32 = 12.0;
    pub const RESET_LINE_HEIGHT: f32 = 18.0;
    pub const INPUT_HEIGHT: f32 = 34.0;
    pub const INPUT_PADDING_X: f32 = 12.0;
    pub const INPUT_BORDER_WIDTH: f32 = 0.5;
    pub const INPUT_FONT_SIZE: f32 = 13.0;
    pub const INPUT_LINE_HEIGHT: f32 = 19.5;
    pub const MESSAGE_FONT_SIZE: f32 = 12.0;
    pub const MESSAGE_LINE_HEIGHT: f32 = 18.0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stylesheet_metrics_remain_pinned() {
        assert_eq!(code_block::DIFF_INSET_BAR_WIDTH, 3.0);
        assert_eq!(code_block::CARD_BODY_PADDING_X, 22.0);
        assert_eq!(settings_fields::INPUT_HEIGHT, 34.0);
        assert_eq!(settings_fields::HELP_BUTTON_SIZE, 24.0);
    }
}
