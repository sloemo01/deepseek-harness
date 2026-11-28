//! Exact style sheet semantics of `Rows.module.css` and
//! `WorkspaceBrowser.module.css`.
//!
//! The TypeScript sheet resolves `--dsw-*` custom properties against the
//! design-platform token sheet; the native rewrite resolves them through
//! `dsh_ui_prelude::theme::Palette` at render time. This module owns the
//! measurements, typography steps, motion timings, and stateful color-role
//! choices exactly as the stylesheet declares them, so every row/dialog
//! surface in this crate renders pixel-identical geometry.

/// `--dsw-radius-*` steps the sheet references, in px. The token sheet owns
/// the canonical values; these mirror them for use in layout math.
pub mod radius {
    /// `--dsw-radius-xs` — compact icon-button rounding.
    pub const XS: f32 = 4.0;
    /// `--dsw-radius-sm` — small control rounding.
    pub const SM: f32 = 6.0;
    /// `--dsw-radius-md` — row/search rounding.
    pub const MD: f32 = 8.0;
    /// `--dsw-radius-lg` — dialog input and search-result-row rounding.
    pub const LG: f32 = 12.0;
}

/// Shared motion: `var(--ds-ease-in-out)` cubic-bezier(0.45, 0, 0.2, 1)
/// equivalent durations the sheet uses.
pub mod motion {
    /// Header/search expansion width and padding transition.
    pub const EXPAND_MS: u64 = 180;
    /// Opacity-only fade inside the expansion choreography.
    pub const FADE_MS: u64 = 120;
    /// Wide-content re-entry fade (`wide-in` keyframes).
    pub const WIDE_IN_MS: u64 = 200;
    /// Expand-arrow rotation.
    pub const ARROW_MS: u64 = 150;
    /// Search skeleton opacity pulse.
    pub const SKELETON_MS: u64 = 2000;
}

/// `.iconButton` of `Rows.module.css`: the 24px compensated row action.
pub mod row_icon_button {
    /// Width and height; negative margins keep the target on the glyph's center.
    pub const SIZE: f32 = 24.0;
    /// `margin: -4px` — compensated margins keep the 24px target on the
    /// compact icon's center.
    pub const MARGIN: f32 = -4.0;
    /// Glyph size (`svg` child).
    pub const GLYPH: f32 = 14.0;
    /// Focus-ring offset stays on the compact outline.
    pub const FOCUS_OUTLINE_OFFSET: f32 = -2.0;
    // Colors: resting `alias_label_tertiary`, hover `alias_label_primary`.
    // Rounding: `radius::XS`.
}

/// `.pinnedAction` of `Rows.module.css`: under `hover: none` (touch) the
/// pinned row's unpin action orders before More (`order: -1`) so More keeps
/// its alignment across rows; tab order remains More, then Unpin.
pub mod pinned_action {
    pub const ORDER: i32 = -1;
}

/// Row geometry of `Rows.module.css`.
pub mod rows {
    /// `.projectRow` / `.sessionRow` height.
    pub const ROW_HEIGHT: f32 = 32.0;
    /// Horizontal padding inside a row (`padding: 0 8px` before inset math).
    pub const ROW_PADDING_X: f32 = 8.0;
    /// `.sessionRow .title` end margin (`margin: 0 12px 0 <label-gap>`).
    pub const SESSION_TITLE_MARGIN_END: f32 = 12.0;
    /// `.title` font/line.
    pub const TITLE_FONT: f32 = 14.0;
    pub const TITLE_LINE: f32 = 20.0;
    /// `.meta` font/line.
    pub const META_FONT: f32 = 12.0;
    pub const META_LINE: f32 = 20.0;
    /// `.time` font/line and the -1px optical end correction.
    pub const TIME_FONT: f32 = 10.0;
    pub const TIME_LINE: f32 = 16.0;
    pub const TIME_MARGIN_END: f32 = -1.0;
    /// `.slot` leading glyph box.
    pub const SLOT_WIDTH: f32 = 16.0;
    pub const SLOT_HEIGHT: f32 = 20.0;
    /// `.pinIndicator` box and spacing.
    pub const PIN_WIDTH: f32 = 16.0;
    pub const PIN_HEIGHT: f32 = 20.0;
    pub const PIN_MARGIN_LEFT: f32 = 6.0;
    /// `.rowActions` shared gap between fixed-size control boxes.
    pub const ROW_ACTIONS_GAP: f32 = 12.0;
    /// `.sessionRow .rowActions` — 14px total between the Session title and
    /// the first glyph including its slot inset.
    pub const SESSION_ACTIONS_MARGIN_LEFT: f32 = 1.0;
    /// `.rowResting` gap.
    pub const ROW_RESTING_GAP: f32 = 6.0;
    /// `.projectRow .rowActions` height.
    pub const PROJECT_ACTIONS_HEIGHT: f32 = 20.0;
    /// `.projectText` column gap.
    pub const PROJECT_TEXT_GAP: f32 = 2.0;

    /// Search-result rows (`.searchResultRow`).
    pub mod search_result {
        pub const MIN_HEIGHT: f32 = 48.0;
        pub const PADDING_Y: f32 = 4.0;
        pub const TITLE_FONT: f32 = 14.0;
        pub const TITLE_LINE: f32 = 20.0;
        /// `.searchResultMeta` gap and left offset (16px glyph + label gap).
        pub const META_GAP: f32 = 6.0;
        pub const META_MARGIN_LEFT_BASE: f32 = 16.0;
        pub const META_FONT: f32 = 12.0;
        pub const META_LINE: f32 = 17.0;
        /// `.searchResultWorkspace` max width share; 100% when it is the
        /// only meta child.
        pub const WORKSPACE_MAX_WIDTH_PERCENT: f32 = 40.0;
    }

    /// Insertion marker geometry: the drop-before/after rule between rows.
    pub mod drop_marker {
        pub const HEIGHT: f32 = 12.0;
        pub const RULE_THICKNESS: f32 = 2.0;
        pub const RULE_INSET_LEFT: f32 = 4.0;
        pub const CHEVRON_WIDTH: f32 = 5.0;
        pub const CHEVRON_SEGMENT_HEIGHT: f32 = 7.0;
        /// `.sessionRow.dropBefore::before` top / `dropAfter::after` bottom.
        pub const SESSION_OFFSET: f32 = -7.0;
        /// Workspace boundary markers sit one px higher.
        pub const WORKSPACE_OFFSET: f32 = -8.0;
        pub const Z_INDEX: i32 = 1;
    }

    /// Hover card (`figma 169:16903`): dark surface in both themes.
    pub mod hover_card {
        pub const GAP: f32 = 8.0;
        pub const TITLE_FONT: f32 = 14.0;
        pub const TITLE_LINE: f32 = 20.0;
        pub const PATH_FONT: f32 = 12.0;
        pub const PATH_LINE: f32 = 16.0;
        pub const TIME_FONT: f32 = 12.0;
        pub const TIME_LINE: f32 = 16.0;
        pub const STATUS_FONT: f32 = 12.0;
        pub const STATUS_LINE: f32 = 20.0;
        pub const STATUS_GAP: f32 = 8.0;
        /// Archive glyph inset aligning it with the 6px status dots.
        pub const ARCHIVE_GLYPH_MARGIN_X: f32 = -4.0;
    }
}

/// Browser chrome of `WorkspaceBrowser.module.css`.
pub mod browser {
    /// `--workspace-toolbar-height`.
    pub const TOOLBAR_HEIGHT: f32 = 36.0;
    /// `--workspace-toolbar-gap`.
    pub const TOOLBAR_GAP: f32 = 0.0;
    /// `.sectionHeader` gap and hidden-state compensation.
    pub const HEADER_GAP: f32 = 4.0;
    pub const HEADER_MARGIN_RIGHT_COLLAPSED: f32 = -4.0;
    pub const HEADER_PADDING_RIGHT_COLLAPSED: f32 = 1.0;
    /// `.sectionLabel` optical offset and width ceiling.
    pub const SECTION_LABEL_LEFT: f32 = -1.0;
    pub const SECTION_LABEL_MAX_WIDTH_PERCENT: f32 = 45.0;
    pub const SECTION_LABEL_LINE: f32 = 20.0;
    /// Hidden label: `translateX(-4px)` exit.
    pub const SECTION_LABEL_HIDDEN_SHIFT: f32 = -4.0;
    /// `.searchSlot` collapsed width.
    pub const SEARCH_SLOT_COLLAPSED: f32 = 28.0;
    /// `.headerActions` width ceiling while visible.
    pub const HEADER_ACTIONS_MAX_WIDTH: f32 = 60.0;
    /// Wide toolbar icon button.
    pub const ICON_BUTTON_SIZE: f32 = 28.0;
    /// Rail variant icon buttons: 36x36 circles at the shell rail rhythm.
    pub const RAIL_ICON_BUTTON_SIZE: f32 = 36.0;
    /// `.search` pill height collapsed/expanded.
    pub const SEARCH_HEIGHT: f32 = 28.0;
    pub const SEARCH_EXPANDED_HEIGHT: f32 = 32.0;
    pub const SEARCH_EXPANDED_BORDER: f32 = 0.5;
    pub const SEARCH_EXPANDED_PADDING_RIGHT: f32 = 4.0;
    /// `.searchInput` font; 16px under coarse pointers (mobile zoom guard).
    pub const SEARCH_INPUT_FONT: f32 = 13.0;
    pub const SEARCH_INPUT_FONT_COARSE: f32 = 16.0;
    pub const SEARCH_INPUT_LINE: f32 = 18.0;
    pub const SEARCH_INPUT_MARGIN_LEFT_EXPANDED: f32 = -2.0;
    /// `.clearButton` box.
    pub const CLEAR_BUTTON_SIZE: f32 = 24.0;
    /// `.viewOptionsMenu` stable width floor.
    pub const VIEW_OPTIONS_MIN_WIDTH: f32 = 200.0;
    /// `.rail .sectionHeader` bottom spacing.
    pub const RAIL_HEADER_MARGIN_BOTTOM: f32 = 12.0;
    /// `.rail .search` bottom spacing.
    pub const RAIL_SEARCH_MARGIN_BOTTOM: f32 = 12.0;

    /// `.listArea` expanded-region scroller metrics.
    pub mod list_area {
        /// Left margin/padding keep 4px of unclipped room for insertion markers.
        pub const MARKER_ROOM: f32 = 4.0;
        /// Right edge sits 2px from the sidebar edge where the scrollbar sits.
        pub const SCROLLBAR_INSET: f32 = 2.0;
        /// `.list` bottom padding clears the shell's bottom fade.
        pub const LIST_PADDING_BOTTOM: f32 = 16.0;
        /// Row spacing inside flat lists, search trees, and group sections.
        pub const ROW_GAP: f32 = 2.0;
        /// `.groupSection` separation.
        pub const GROUP_GAP: f32 = 4.0;
    }

    /// `.searchStatus` empty/pending line.
    pub mod search_status {
        pub const PADDING_Y: f32 = 10.0;
        pub const PADDING_X: f32 = 12.0;
        pub const FONT: f32 = 12.0;
        pub const LINE: f32 = 18.0;
    }

    /// Pending content-search skeleton rows on `.searchResultRow` metrics.
    pub mod skeleton {
        pub const ROW_MIN_HEIGHT: f32 = 48.0;
        pub const ROW_PADDING_TOP: f32 = 6.0;
        pub const ROW_PADDING_BOTTOM: f32 = 7.0;
        pub const DOT: f32 = 16.0;
        pub const BARS_GAP: f32 = 6.0;
        pub const BAR_WIDTH_PERCENT: f32 = 65.0;
        pub const BAR_HEIGHT: f32 = 16.0;
        pub const BAR_WIDE_WIDTH_PERCENT: f32 = 90.0;
        pub const BAR_WIDE_HEIGHT: f32 = 13.0;
        /// `search-skeleton` pulse trough opacity.
        pub const PULSE_MIN_OPACITY: f32 = 0.6;
    }

    /// `.sessionOverflowButton` expand/collapse row.
    pub mod overflow_button {
        pub const HEIGHT: f32 = 28.0;
        pub const FONT: f32 = 12.0;
    }

    /// Empty states.
    pub mod empty {
        pub const PADDING_Y: f32 = 16.0;
        pub const PADDING_X: f32 = 12.0;
        pub const FONT: f32 = 13.0;
        pub const STATE_GAP: f32 = 8.0;
        pub const STATE_MARGIN_TOP: f32 = 80.0;
        pub const STATE_LINE: f32 = 20.0;
        pub const GLYPH_MARGIN_BOTTOM: f32 = 4.0;
    }
}

/// Dialog form styles shared by the rename/delete/archive confirmations
/// (`WorkspaceBrowser.module.css` tail).
pub mod dialog {
    /// `.renameInput` — full-width 44px dialog field.
    pub const INPUT_HEIGHT: f32 = 44.0;
    pub const INPUT_PADDING_Y: f32 = 7.0;
    pub const INPUT_PADDING_X: f32 = 14.0;
    pub const INPUT_BORDER: f32 = 0.5;
    pub const INPUT_FONT: f32 = 14.0;
    /// Coarse-pointer zoom guard raises the field font to 16px.
    pub const INPUT_FONT_COARSE: f32 = 16.0;
    pub const INPUT_LINE: f32 = 22.0;
    // Border color: `alias_border_l4`; text `alias_label_primary`, disabled
    // `alias_label_dimmed`; rounding `radius::LG`.

    /// `.renameError` — error/alert line under the field.
    pub const ERROR_MARGIN_TOP: f32 = 8.0;
    pub const ERROR_FONT: f32 = 12.0;
    pub const ERROR_LINE: f32 = 18.0;
    // Color: `alias_state_error_primary`.

    /// `.deleteStatus` — pending status line.
    pub const STATUS_FONT: f32 = 12.0;
    pub const STATUS_LINE: f32 = 18.0;
    // Color: `alias_label_secondary`.

    /// `.archiveActivity` — the stop-and-archive dialog's work list.
    pub const ACTIVITY_MARGIN_BOTTOM: f32 = 8.0;
    pub const ACTIVITY_PADDING_LEFT: f32 = 18.0;
    pub const ACTIVITY_FONT: f32 = 13.0;
    pub const ACTIVITY_LINE: f32 = 20.0;
    // Color: `alias_label_primary`; items break with `overflow-wrap: anywhere`.

    /// `.deleteAction` — destructive confirm button text color when enabled:
    /// `alias_state_error_primary`.
    pub const INLINE_RENAME_FONT: f32 = 14.0;
    pub const INLINE_RENAME_LINE: f32 = 20.0;
    /// `.renameInput` of `Rows.module.css` (the inline row editor) padding.
    pub const INLINE_RENAME_PADDING_X: f32 = 2.0;
    pub const INLINE_RENAME_BORDER: f32 = 0.5;
    // Inline editor fill: `alias_button_elevated_fill`; rounding `radius::SM`.
}

/// Toast banner (`ui-primitives/Toast.module.css` + `Toast.tsx` timing). The
/// workspace notices render through this shared presentation; the constants
/// live here because this crate's notices are its primary consumer and the
/// primitives crate migration unit is still pending.
pub mod toast {
    /// Full-opacity hold before the fade starts, when the owner names none.
    pub const HOLD_MS_DEFAULT: u64 = 3000;
    /// Fade duration. Must agree with the `dsh-toast-fade` duration.
    pub const FADE_MS: u64 = 1000;
    /// Slide-in duration (`dsh-toast-in`).
    pub const SLIDE_IN_MS: u64 = 160;
    /// Slide-in travel: `translate(-50%, -6px)` start.
    pub const SLIDE_IN_OFFSET_Y: f32 = -6.0;
    /// Fixed placement: `top: 40px`, horizontally centered on the viewport or
    /// the owner's anchor element.
    pub const TOP: f32 = 40.0;
    /// Above the 1000 the image lightbox backdrop uses.
    pub const Z_INDEX: i32 = 1100;
    pub const GAP: f32 = 10.0;
    pub const PADDING_Y: f32 = 12.0;
    pub const PADDING_X: f32 = 16.0;
    pub const MAX_WIDTH: f32 = 640.0;
    /// `calc(100vw - 48px)` viewport cap.
    pub const VIEWPORT_MARGIN: f32 = 48.0;
    pub const FONT: f32 = 14.0;
    pub const LINE: f32 = 22.0;
    /// `.action` breathing room where the action text meets surrounding copy.
    pub const ACTION_MARGIN_X: f32 = 3.0;
    /// `.action:hover` opacity.
    pub const ACTION_HOVER_OPACITY: f32 = 0.8;
    // Surface: `alias_toast_bg` (dark in both themes); text
    // `alias_toast_label`; action `alias_toast_action`; success glyph
    // `alias_state_success_primary`; warning icon `alias_state_warn_label`;
    // shadow `shadow_lv3`; rounding `radius::LG`.
}
