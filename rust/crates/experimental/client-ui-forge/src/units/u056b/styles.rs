//! Exact geometry constants translated from the assigned CSS modules.
//!
//! GPUI does not consume CSS custom properties or stylesheets. These constants keep the
//! browser measurements explicit at the native render boundary; colors continue to come
//! from the same theme tokens through `dsh-ui-prelude`.

pub mod worktree_progress {
    pub const CARD_GAP: f32 = 6.0;
    pub const CARD_PADDING_TOP: f32 = 10.0;
    pub const CARD_PADDING_RIGHT: f32 = 8.0;
    pub const CARD_PADDING_BOTTOM: f32 = 6.0;
    pub const CARD_PADDING_LEFT: f32 = 12.0;
    pub const HEADER_GAP: f32 = 8.0;
    pub const HEADER_PADDING_RIGHT: f32 = 4.0;
    pub const STEPS_GAP: f32 = 2.0;
    pub const STEPS_LEFT_PADDING: f32 = 22.0;
    pub const STEP_MIN_HEIGHT: f32 = 24.0;
    pub const STEP_GAP: f32 = 8.0;
    pub const STEP_ICON: f32 = 14.0;
    pub const WAITING_RING_BORDER: f32 = 1.5;
    pub const DETAILS_LEFT_MARGIN: f32 = 22.0;
    pub const DETAILS_ROW_GAP: f32 = 2.0;
    pub const DETAILS_COLUMN_GAP: f32 = 12.0;
    pub const MESSAGE_MAX_HEIGHT: f32 = 120.0;
    pub const FOOTER_MIN_HEIGHT: f32 = 28.0;
    pub const DISCLOSURE_HEIGHT: f32 = 28.0;
    pub const FONT_SIZE: f32 = 13.0;
    pub const LINE_HEIGHT: f32 = 20.0;
    pub const SMALL_FONT_SIZE: f32 = 12.0;
    pub const SMALL_LINE_HEIGHT: f32 = 18.0;
}

pub mod worktree_toggle {
    pub const ROOT_GAP: f32 = 2.0;
    pub const CONTROL_HEIGHT: f32 = 28.0;
    pub const CONTROL_PADDING_X: f32 = 8.0;
    pub const CONTROL_GAP: f32 = 6.0;
    pub const BASE_GAP: f32 = 4.0;
    pub const BASE_MAX_WIDTH: f32 = 200.0;
    pub const NAMED_MAX_WIDTH: f32 = 280.0;
    pub const CHECKBOX_SIZE: f32 = 14.0;
    pub const MENU_WIDTH: f32 = 360.0;
    pub const MENU_ROWS_MAX_HEIGHT: f32 = 300.0;
    pub const GROUP_PADDING_TOP: f32 = 6.0;
    pub const GROUP_PADDING_X: f32 = 8.0;
    pub const GROUP_PADDING_BOTTOM: f32 = 4.0;
    pub const GROUP_FONT_SIZE: f32 = 11.0;
    pub const GROUP_LINE_HEIGHT: f32 = 15.0;
    pub const OPTION_GAP: f32 = 8.0;
    pub const TAG_PADDING_X: f32 = 5.0;
    pub const TAG_LINE_HEIGHT: f32 = 16.0;
    pub const FONT_SIZE: f32 = 13.0;
    pub const LINE_HEIGHT: f32 = 20.0;
    pub const MENU_FONT_SIZE: f32 = 12.0;
    pub const NARROW_BREAKPOINT: f32 = 600.0;
}

pub mod review_controls {
    pub const CONTROL_HEIGHT: f32 = 28.0;
    pub const TRACK_PADDING: f32 = 2.0;
    pub const TRACK_GAP: f32 = 2.0;
    pub const SEGMENT_HEIGHT: f32 = 24.0;
    pub const SEGMENT_PADDING_X: f32 = 4.0;
    pub const SEGMENT_GAP: f32 = 4.0;
    pub const COUNT_FONT_SIZE: f32 = 11.0;
    pub const MENU_ROW_MIN_WIDTH: f32 = 120.0;
    pub const MENU_ROW_GAP: f32 = 16.0;
    pub const TRIGGER_PADDING_LEFT: f32 = 8.0;
    pub const TRIGGER_PADDING_RIGHT: f32 = 6.0;
    pub const SWITCH_GAP: f32 = 6.0;
    pub const PROGRESS_GAP: f32 = 6.0;
    pub const RING_BOX: f32 = 14.0;
    pub const RING_RADIUS: f32 = 5.5;
    pub const RING_STROKE: f32 = 2.0;
}

pub mod forge_rows {
    pub const CARDS_GAP: f32 = 4.0;
    pub const LIST_GAP: f32 = 4.0;
    pub const ROW_ICON: f32 = 16.0;
    pub const ENV_NOTE_MAX_WIDTH: f32 = 120.0;
    pub const DIFF_GAP: f32 = 8.0;
    pub const FONT_SIZE: f32 = 13.0;
    pub const LINE_HEIGHT: f32 = 20.0;
    pub const SMALL_FONT_SIZE: f32 = 12.0;
    pub const SMALL_LINE_HEIGHT: f32 = 18.0;
}
