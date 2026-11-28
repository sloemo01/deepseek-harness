//! Fixed geometry and motion contracts transcribed from the unit's CSS oracle.

pub mod button {
    pub const HEIGHT_MD: f32 = 36.0;
    pub const HEIGHT_SM: f32 = 28.0;
    pub const PADDING_X_MD: f32 = 14.0;
    pub const PADDING_X_SM: f32 = 10.0;
    pub const GAP: f32 = 4.0;
    pub const FONT_MD: f32 = 14.0;
    pub const LINE_MD: f32 = 22.0;
    pub const FONT_SM: f32 = 12.0;
    pub const LINE_SM: f32 = 18.0;
    pub const ICON_BOX: f32 = 16.0;
    pub const OUTLINE_WIDTH: f32 = 0.5;
    pub const DISABLED_OPACITY: f32 = 0.4;
}

pub mod checkbox {
    pub const GAP: f32 = 8.0;
    pub const FONT_SIZE: f32 = 14.0;
    pub const LINE_HEIGHT: f32 = 20.0;
    pub const CONTROL_SIZE: f32 = 16.0;
    pub const MARK_SIZE: f32 = 12.0;
    pub const BORDER_WIDTH: f32 = 0.5;
    pub const DISABLED_OPACITY: f32 = 0.5;
    pub const FOCUS_OFFSET: f32 = 2.0;
}

pub mod code_card {
    pub const MARGIN_Y: f32 = 16.0;
    pub const HEADER_PADDING_TOP: f32 = 10.0;
    pub const HEADER_PADDING_RIGHT: f32 = 18.0;
    pub const HEADER_PADDING_BOTTOM: f32 = 8.0;
    pub const HEADER_PADDING_LEFT: f32 = 22.0;
    pub const HEADER_GAP: f32 = 12.0;
    pub const HEADER_FONT_SIZE: f32 = 11.0;
    pub const HEADER_LINE_HEIGHT: f32 = 18.0;
    pub const HEADING_GAP: f32 = 12.0;
    pub const ACTIONS_GAP: f32 = 4.0;
    pub const STATUS_MARGIN_RIGHT: f32 = 8.0;
    pub const ACTION_SIZE: f32 = 24.0;
    pub const BODY_PADDING_TOP: f32 = 6.0;
    pub const BODY_PADDING_X: f32 = 22.0;
    pub const BODY_PADDING_BOTTOM: f32 = 20.0;
}

pub mod detail_document {
    pub const SECTION_GAP: f32 = 12.0;
    pub const DOCUMENT_MAX_HEIGHT: f32 = 560.0;
    pub const DOCUMENT_VIEWPORT_FRACTION: f32 = 0.60;
    pub const DOCUMENT_BORDER_WIDTH: f32 = 0.5;
    pub const DOCUMENT_PADDING_Y: f32 = 12.0;
    pub const FAILURE_GAP: f32 = 10.0;
    pub const ERROR_GAP: f32 = 6.0;
    pub const ERROR_FONT_SIZE: f32 = 13.0;
    pub const ERROR_LINE_HEIGHT: f32 = 20.0;
    pub const SKELETON_GAP: f32 = 10.0;
    pub const SKELETON_BAR_HEIGHT: f32 = 12.0;
    pub const SKELETON_LONG_WIDTH: f32 = 480.0;
    pub const SKELETON_SHORT_WIDTH: f32 = 240.0;
    pub const SKELETON_PERIOD_MS: u64 = 2000;
    pub const SKELETON_MIN_OPACITY: f32 = 0.6;
}

pub mod diff_block {
    pub const BODY_PADDING_TOP: f32 = 6.0;
    pub const BODY_PADDING_BOTTOM: f32 = 20.0;
    pub const LINE_PADDING_X: f32 = 22.0;
    pub const INSET_BAR_WIDTH: f32 = 3.0;
    pub const EXPAND_PADDING_X: f32 = 22.0;
}

pub mod inline_editor {
    pub const MIN_HEIGHT: f32 = 28.0;
    /// Six 20px lines plus padding and border.
    pub const MAX_HEIGHT: f32 = 127.0;
    pub const PADDING_Y: f32 = 3.0;
    pub const PADDING_X: f32 = 8.0;
    pub const BORDER_WIDTH: f32 = 0.5;
    pub const FONT_SIZE: f32 = 13.0;
    pub const LINE_HEIGHT: f32 = 20.0;
}

pub mod image_lightbox {
    pub const Z_INDEX: u32 = 1000;
    pub const STAGE_PADDING: f32 = 40.0;
    pub const IMAGE_MAX_WIDTH: f32 = 1600.0;
    pub const CLOSE_TOP: f32 = 20.0;
    pub const CLOSE_RIGHT: f32 = 20.0;
    pub const CLOSE_SIZE: f32 = 36.0;
    pub const CLOSE_BORDER_WIDTH: f32 = 0.5;
    pub const CLOSE_FOCUS_OFFSET: f32 = 3.0;
}

pub mod marquee {
    pub const FADE_WIDTH: f32 = 12.0;
}

pub mod menu_surface {
    pub const ENTER_MS: u64 = 40;
    pub const DISMISS_MS: u64 = 80;
    pub const REPLACE_MS: u64 = 10;
    pub const PREPARE_MS: u64 = 20;
}

pub mod read_block {
    pub const GUTTER_MARGIN_RIGHT: f32 = 12.0;
    pub const EXPAND_EXTRA_PADDING_LEFT: f32 = 12.0;
}

pub mod risk_confirmation {
    pub const WIDTH: f32 = 440.0;
    pub const VIEWPORT_MARGIN_Y: f32 = 48.0;
    pub const DESCRIPTION_FONT_SIZE: f32 = 14.0;
    pub const DESCRIPTION_LINE_HEIGHT: f32 = 22.0;
    pub const ACK_GAP: f32 = 6.0;
    pub const ACK_MARGIN_TOP: f32 = 16.0;
    pub const ACK_CONTROL_MARGIN_TOP: f32 = 3.0;
    pub const ACK_CONTROL_SIZE: f32 = 14.0;
    pub const CANCEL_MIN_WIDTH: f32 = 72.0;
    pub const CONFIRM_MIN_WIDTH: f32 = 136.0;
}

pub mod search_field {
    pub const DEFAULT_HEIGHT: f32 = 32.0;
    pub const EXTRA_HEIGHT: f32 = 3.5;
    pub const MARGIN_BOTTOM: f32 = 3.0;
    pub const PADDING_X: f32 = 8.0;
    pub const PADDING_BOTTOM: f32 = 3.0;
    pub const BORDER_WIDTH: f32 = 0.5;
    pub const GAP: f32 = 6.0;
    pub const LEADING_WIDTH: f32 = 14.0;
    pub const CLEAR_SIZE: f32 = 24.0;
    pub const INPUT_FONT_SIZE: f32 = 13.0;
    pub const INPUT_COARSE_FONT_SIZE: f32 = 16.0;
    pub const INPUT_LINE_HEIGHT: f32 = 20.0;
}

pub mod segmented_control {
    pub const PADDING: f32 = 4.0;
    pub const GAP: f32 = 2.0;
    pub const TAB_HEIGHT: f32 = 28.0;
    pub const TAB_PADDING_X: f32 = 16.0;
    pub const TAB_FONT_SIZE: f32 = 13.0;
    pub const TAB_LINE_HEIGHT: f32 = 20.0;
    pub const INDICATOR_TRANSITION_MS: u64 = 160;
    pub const COLOR_TRANSITION_MS: u64 = 120;
    pub const DISABLED_OPACITY: f32 = 0.4;

    /// Segment width inside the padded track:
    /// `(100% - 8px - 2px * (count - 1)) / count`.
    pub fn segment_width(track_width: f32, count: usize) -> f32 {
        if count == 0 {
            return 0.0;
        }
        (track_width - PADDING * 2.0 - GAP * count.saturating_sub(1) as f32) / count as f32
    }

    /// Indicator x offset for a zero-based selected segment.
    pub fn indicator_offset(track_width: f32, count: usize, selected: usize) -> f32 {
        PADDING + selected as f32 * (segment_width(track_width, count) + GAP)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segmented_indicator_arithmetic_matches_the_css_formula() {
        // 100px track, two segments: (100 - 8 - 2) / 2 = 45; index 1 is 4 + 47.
        assert_eq!(segmented_control::segment_width(100.0, 2), 45.0);
        assert_eq!(segmented_control::indicator_offset(100.0, 2, 1), 51.0);
        assert_eq!(segmented_control::segment_width(100.0, 0), 0.0);
    }

    #[test]
    fn stylesheet_constants_are_pinned() {
        assert_eq!(button::HEIGHT_MD, 36.0);
        assert_eq!(checkbox::CONTROL_SIZE, 16.0);
        assert_eq!(code_card::ACTION_SIZE, 24.0);
        assert_eq!(image_lightbox::CLOSE_SIZE, 36.0);
        assert_eq!(risk_confirmation::WIDTH, 440.0);
    }
}
