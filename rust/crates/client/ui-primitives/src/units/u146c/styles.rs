//! Exact metrics of the owned CSS modules whose component owners live in
//! other migration units (`AnimatedRows`, `CommandText`, `ConfigField`,
//! `InlineEditor`, `MenuGroup`, `RowDragPreview`). Owners consume these
//! constants instead of re-transcribing the sheets; every value cites its
//! declaration.

/// `AnimatedRows.module.css` — the absolutely-positioned exit layer covering
/// its host, clipping strictly and ignoring pointers.
pub mod animated_rows {
    /// `contain: strict; overflow: clip` — exiting rows never paint outside.
    pub const EXITS_CLIP: bool = true;
    /// `pointer-events: none`.
    pub const EXITS_POINTER_EVENTS: bool = false;
}

/// `CommandText.module.css` — a block command line scrolling horizontally.
pub mod command_text {
    /// `white-space: var(--dsl-command-whitespace, pre)` — the default.
    pub const WHITESPACE_PRE: bool = true;
    /// `:focus-visible` ring offset in px (`outline-offset: -2px`).
    pub const FOCUS_RING_OFFSET: f32 = -2.0;
}

/// `ConfigField.module.css` — settings field column and control chrome.
pub mod config_field {
    pub const FIELD_GAP: f32 = 6.0;
    pub const FIELD_VERTICAL_PADDING: f32 = 12.0;
    /// `.field + .field` separator: 0.5px border-l2 top edge.
    pub const SEPARATOR_WIDTH: f32 = 0.5;
    pub const HEAD_GAP: f32 = 8.0;
    pub const LABEL_SIZE: f32 = 13.0;
    pub const CONTROL_VERTICAL_PADDING: f32 = 6.0;
    pub const CONTROL_HORIZONTAL_PADDING: f32 = 12.0;
    pub const CONTROL_BORDER_WIDTH: f32 = 0.5;
    pub const ERROR_SIZE: f32 = 12.0;
}

/// `InlineEditor.module.css` — the multi-line inline edit control.
pub mod inline_editor {
    pub const MIN_HEIGHT: f32 = 28.0;
    /// Six 20px text lines plus padding and border, then the editor scrolls.
    pub const MAX_HEIGHT: f32 = 127.0;
    pub const VERTICAL_PADDING: f32 = 3.0;
    pub const HORIZONTAL_PADDING: f32 = 8.0;
    pub const BORDER_WIDTH: f32 = 0.5;
    /// `--dsw-font-xs-13`: 13px text on a 20px line.
    pub const FONT_SIZE: f32 = 13.0;
    pub const LINE_HEIGHT: f32 = 20.0;
}

/// `MenuGroup.module.css` — sticky group headings inside menu popups.
pub mod menu_group {
    /// `.group + .group` vertical rhythm.
    pub const GROUP_GAP: f32 = 3.0;
    pub const HEADING_TOP_PADDING: f32 = 4.0;
    pub const HEADING_HORIZONTAL_PADDING: f32 = 7.0;
    pub const HEADING_BOTTOM_PADDING: f32 = 2.0;
    pub const HEADING_FONT_SIZE: f32 = 11.0;
    pub const HEADING_LINE_HEIGHT: f32 = 16.0;
    /// Non-darwin headings round at `--dsw-radius-md` (12px); darwin stays square.
    pub const HEADING_RADIUS_NON_DARWIN: f32 = 12.0;
}

/// `RowDragPreview.module.css` — the fixed drag-preview shell.
pub mod row_drag_preview {
    /// `pointer-events: none` while the preview floats.
    pub const POINTER_EVENTS: bool = false;
}

/// `Pill.module.css` metrics consumed by `atoms::pill` (re-exported for owners).
pub mod pill {
    pub const HEIGHT: f32 = 24.0;
    pub const HORIZONTAL_PADDING: f32 = 8.0;
    pub const GAP: f32 = 4.0;
    pub const FONT_SIZE: f32 = 12.0;
    pub const LINE_HEIGHT: f32 = 18.0;
    pub const DISABLED_OPACITY: f32 = 0.4;
}

/// `Button.module.css` metrics consumed by `atoms::button`.
pub mod button {
    pub const MD_HEIGHT: f32 = 36.0;
    pub const SM_HEIGHT: f32 = 28.0;
    pub const GAP: f32 = 4.0;
    pub const ICON_BOX: f32 = 16.0;
    pub const DISABLED_OPACITY: f32 = 0.4;
    /// `--dsh-hairline-width` fallback for the outline inset stroke.
    pub const OUTLINE_HAIRLINE: f32 = 0.5;
}

/// `Input.module.css` metrics consumed by `atoms::input`.
pub mod input {
    pub const HEIGHT: f32 = 32.0;
    pub const HORIZONTAL_PADDING: f32 = 8.0;
    pub const GAP: f32 = 6.0;
    pub const FONT_SIZE: f32 = 14.0;
    pub const LINE_HEIGHT: f32 = 22.0;
    /// `@media (pointer: coarse)` font size.
    pub const COARSE_FONT_SIZE: f32 = 16.0;
    pub const BORDER_WIDTH: f32 = 0.5;
}

/// `UserMessageBubble.module.css` metrics.
pub mod user_message_bubble {
    pub const VERTICAL_PADDING: f32 = 10.0;
    pub const HORIZONTAL_PADDING: f32 = 16.0;
    /// `calc(22px + var(--dsh-content-font-delta, 0px))` at the default size.
    pub const BASE_LINE_HEIGHT: f32 = 22.0;
    pub const BASE_FONT_SIZE: f32 = 14.0;
}
