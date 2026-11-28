//! Exact layout measurements translated from the assigned CSS modules.
//!
//! Colors come from the native theme palette at render time; this module owns
//! the dimensions and breakpoints that CSS custom properties cannot express in
//! type-safe GPUI code.

pub mod base_menu {
    pub const TRIGGER_HEIGHT: f32 = 26.0;
    pub const TRIGGER_PADDING_INLINE_START: f32 = 8.0;
    pub const TRIGGER_PADDING_INLINE_END: f32 = 6.0;
    pub const TRIGGER_GAP: f32 = 4.0;
    pub const TRIGGER_MAX_WIDTH: f32 = 320.0;
    pub const MENU_WIDTH: f32 = 380.0;
    pub const ROWS_MAX_HEIGHT: f32 = 320.0;
    pub const FONT_SIZE: f32 = 12.0;
    pub const LABEL_SIZE: f32 = 11.0;
    pub const LABEL_LINE_HEIGHT: f32 = 15.0;
    pub const TAG_LINE_HEIGHT: f32 = 16.0;
    pub const NOTE_LINE_HEIGHT: f32 = 16.0;
}

pub mod commit_menu {
    pub const TRIGGER_HEIGHT: f32 = 28.0;
    pub const MENU_WIDTH: f32 = 400.0;
    pub const ROWS_MAX_HEIGHT: f32 = 360.0;
    pub const FONT_SIZE: f32 = 12.0;
    pub const META_SIZE: f32 = 11.0;
    pub const SHORT_SHA: usize = 7;
}

pub mod changed_files {
    pub const SEARCH_PADDING: f32 = 8.0;
    pub const ROW_MIN_HEIGHT: f32 = 30.0;
    pub const ROW_MIN_HEIGHT_COARSE: f32 = 44.0;
    pub const ROW_PADDING_BLOCK: f32 = 4.0;
    pub const ROW_PADDING_INLINE: f32 = 6.0;
    pub const ROW_GAP: f32 = 6.0;
    pub const INDENT_BASE: f32 = 8.0;
    pub const INDENT_DEPTH: f32 = 14.0;
    pub const MENU_WIDTH: f32 = 360.0;
    pub const TRIGGER_HEIGHT: f32 = 28.0;
    pub const FONT_SIZE: f32 = 12.0;
    pub const THREAD_COUNT_SIZE: f32 = 11.0;
    pub const THREAD_COUNT_LINE_HEIGHT: f32 = 16.0;
}

pub mod thread_list {
    pub const DOCKED_WIDTH: f32 = 320.0;
    pub const COVERING_WIDTH: f32 = 340.0;
    pub const COVERING_MARGIN: f32 = 40.0;
    pub const DOCK_BREAKPOINT: f32 = 1040.0;
    pub const FULL_BREAKPOINT: f32 = 480.0;
    pub const HEADER_MIN_HEIGHT: f32 = 40.0;
    pub const FONT_SIZE: f32 = 13.0;
    pub const META_SIZE: f32 = 12.0;
    pub const ITEM_RADIUS: f32 = 7.0;
    pub const AVATAR_SIZE: f32 = 22.0;
}

pub mod review_composer {
    pub const WIDTH_INSET: f32 = 20.0;
    pub const MAX_WIDTH: f32 = 680.0;
    pub const MARGIN: f32 = 10.0;
    pub const PADDING: f32 = 12.0;
    pub const INPUT_HEIGHT: f32 = 88.0;
    pub const INPUT_PADDING_BLOCK: f32 = 10.0;
    pub const INPUT_PADDING_INLINE: f32 = 12.0;
    pub const ACTIONS_GAP: f32 = 8.0;
    pub const SPLIT_ARROW_WIDTH: f32 = 30.0;
    pub const COARSE_INPUT_FONT_SIZE: f32 = 16.0;
}

pub mod review_thread {
    pub const WIDTH_INSET: f32 = 20.0;
    pub const MAX_WIDTH: f32 = 720.0;
    pub const MARGIN: f32 = 10.0;
    pub const PADDING_BLOCK: f32 = 10.0;
    pub const PADDING_INLINE: f32 = 12.0;
    pub const HEADER_GAP: f32 = 6.0;
    pub const ACTIONS_GAP: f32 = 4.0;
}

pub mod review_controls {
    pub const HEIGHT: f32 = 28.0;
    pub const SEGMENT_HEIGHT: f32 = 24.0;
    pub const PADDING: f32 = 2.0;
    pub const GAP: f32 = 2.0;
    pub const COUNT_SIZE: f32 = 11.0;
    pub const RING_BOX: f32 = 14.0;
    pub const RING_RADIUS: f32 = 5.5;
    pub const RING_STROKE: f32 = 2.0;
}

pub mod change_request_overview {
    pub const MENU_WIDTH: f32 = 300.0;
    pub const MENU_MAX_HEIGHT: f32 = 420.0;
    pub const MENU_ROWS_MAX_HEIGHT: f32 = 280.0;
    pub const AVATAR_OVERLAP: f32 = -5.0;
    pub const AVATAR_FONT_SIZE: f32 = 10.0;
    pub const META_SIZE: f32 = 11.0;
    pub const ROW_MIN_HEIGHT: f32 = 32.0;
}
