//! Geometry transcribed from the unit's CSS modules.
//!
//! Colors come from the prelude palette fields carrying the same
//! `--dsw-alias-*` token names; this module owns only dimensions whose CSS
//! custom properties do not exist as native metrics.

/// `TeamBoard.module.css`.
pub mod board {
    pub const ROW_MIN_HEIGHT: f32 = 28.0;
    pub const ROW_PAD_Y: f32 = 4.0;
    pub const ROW_PAD_X: f32 = 6.0;
    pub const ROW_GAP: f32 = 8.0;
    /// Glyph/chevron box: 16×20; centers land 14px from the row start/end.
    pub const FIXED_WIDTH: f32 = 16.0;
    pub const FIXED_HEIGHT: f32 = 20.0;
    pub const CHEVRON: f32 = 14.0;
    pub const SUBJECT_FONT: f32 = 13.0;
    pub const SUBJECT_LINE: f32 = 20.0;
    pub const DETAILS_PAD_LEFT: f32 = 30.0;
    pub const DETAILS_PAD_RIGHT: f32 = 6.0;
    pub const DETAILS_PAD_BOTTOM: f32 = 8.0;
    pub const DETAILS_FONT: f32 = 12.0;
    pub const DETAILS_LINE: f32 = 18.0;
    pub const OWNER_GAP: f32 = 4.0;
    pub const OWNER_MARGIN_TOP: f32 = 6.0;
    pub const ERROR_PAD_Y: f32 = 5.0;
    pub const ERROR_PAD_X: f32 = 6.0;
    pub const ERROR_GAP: f32 = 8.0;
    pub const ERROR_FONT: f32 = 12.0;
    pub const ERROR_LINE: f32 = 18.0;
    pub const PROGRESS_FONT: f32 = 12.0;
}

/// `TeamCommandRow.module.css` plus `DisclosureRow.module.css`.
pub mod command {
    pub const LEADING_WIDTH: f32 = 16.0;
    pub const LEADING_MARGIN_RIGHT: f32 = 6.0;
    pub const ICON: f32 = 14.0;
    pub const ROW_HEIGHT: f32 = 24.0;
    pub const SEPARATOR_SIZE: f32 = 2.0;
    pub const SEPARATOR_MARGIN_X: f32 = 8.0;
    pub const BODY_MAX_HEIGHT: f32 = 260.0;
    pub const BODY_MARGIN_Y: f32 = 4.0;
    pub const BODY_MARGIN_LEFT: f32 = 4.0;
    pub const BODY_PAD_Y: f32 = 12.0;
    pub const BODY_PAD_X: f32 = 16.0;
    pub const BODY_FONT: f32 = 11.0;
    pub const BODY_LINE: f32 = 16.0;
    pub const BORDER: f32 = 0.5;
}

/// `TeamModeToggle.module.css` and `Switch.module.css`.
pub mod mode {
    pub const SUMMARY_HEIGHT: f32 = 34.0;
    pub const SUMMARY_PAD_X: f32 = 8.0;
    pub const SUMMARY_GAP: f32 = 6.0;
    pub const FONT: f32 = 13.0;
    pub const LINE: f32 = 20.0;
    pub const CHEVRON: f32 = 12.0;
    pub const ROW_MIN_HEIGHT: f32 = 34.0;
    pub const ROW_PAD_X: f32 = 8.0;
    pub const ROW_GAP: f32 = 16.0;
    pub const DESCRIPTION_PAD_Y: f32 = 4.0;
    pub const DESCRIPTION_PAD_X: f32 = 8.0;
    pub const DESCRIPTION_FONT: f32 = 12.0;
    pub const DESCRIPTION_LINE: f32 = 18.0;
    pub const SWITCH_WIDTH: f32 = 36.0;
    pub const SWITCH_HEIGHT: f32 = 20.0;
    pub const SWITCH_PAD: f32 = 2.0;
    pub const THUMB: f32 = 16.0;
    pub const THUMB_TRAVEL: f32 = 16.0;
    pub const THUMB_MS: u64 = 120;
}

/// `TeamDisableConfirmation.module.css`, `Modal.module.css`, and `Button.module.css`.
pub mod dialog {
    pub const WIDTH: f32 = 440.0;
    pub const VIEWPORT_AIR: f32 = 24.0;
    pub const RADIUS_PANEL: f32 = 16.0;
    pub const HEADER_PAD_TOP: f32 = 22.0;
    pub const HEADER_PAD_X: f32 = 24.0;
    pub const HEADER_PAD_BOTTOM: f32 = 12.0;
    pub const TITLE_FONT: f32 = 16.0;
    pub const TITLE_LINE: f32 = 24.0;
    pub const WARNING_ICON: f32 = 18.0;
    pub const WARNING_GAP: f32 = 8.0;
    pub const WARNING_ICON_TOP: f32 = 3.0;
    pub const CLOSE_SIZE: f32 = 28.0;
    pub const CLOSE_ICON: f32 = 14.0;
    pub const BODY_PAD_X: f32 = 24.0;
    pub const BODY_MARGIN_TOP: f32 = 0.0;
    pub const COPY_FONT: f32 = 14.0;
    pub const COPY_LINE: f32 = 22.0;
    pub const COPY_PARAGRAPH_GAP: f32 = 12.0;
    pub const ERROR_MARGIN_TOP: f32 = 12.0;
    pub const FOOTER_GAP: f32 = 8.0;
    pub const FOOTER_PAD_X: f32 = 24.0;
    pub const DIALOG_BOTTOM_PAD: f32 = 24.0;
    pub const DIALOG_GAP: f32 = 20.0;
    pub const BUTTON_HEIGHT: f32 = 36.0;
    pub const BUTTON_PAD_X: f32 = 14.0;
    pub const BUTTON_FONT: f32 = 14.0;
    pub const BUTTON_LINE: f32 = 22.0;
}
