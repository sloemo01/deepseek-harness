//! Pixel and color contract transcribed from `TaskManagerPage.module.css`.
//!
//! Every length is a CSS pixel. The module deliberately keeps layout data and
//! palette routing separate from GPUI paint code: a renderer asks these
//! helpers for the values a selector would have produced, including media
//! queries and state-dependent color, then applies them in native elements.

use dsh_ui_prelude::Palette;
use dsh_ui_prelude::gpui::Rgba;
use dsh_ui_prelude::metrics::radius;

/// Match CSS `color-mix(in srgb, color amount%, transparent)` for an opaque
/// token: hue and chroma stay unchanged and the alpha channel is scaled.
fn color_mix_transparent(color: Rgba, amount: f32) -> Rgba {
    Rgba {
        r: color.r,
        g: color.g,
        b: color.b,
        a: color.a * amount,
    }
}

/// Palette routing for every color custom property the CSS module reads.
pub mod colors {
    use super::{Palette, Rgba, color_mix_transparent};

    pub fn page_text(p: &Palette) -> Rgba {
        p.alias_label_primary
    }
    pub fn page_background(p: &Palette) -> Rgba {
        p.alias_bg_base
    }
    pub fn secondary_text(p: &Palette) -> Rgba {
        p.alias_label_secondary
    }
    pub fn tertiary_text(p: &Palette) -> Rgba {
        p.alias_label_tertiary
    }
    pub fn caption_text(p: &Palette) -> Rgba {
        p.alias_label_caption
    }
    pub fn primary_text(p: &Palette) -> Rgba {
        p.alias_label_primary
    }
    pub fn hover_fill(p: &Palette) -> Rgba {
        p.alias_interactive_bg_hover
    }
    pub fn business_primary(p: &Palette) -> Rgba {
        p.alias_state_business_primary
    }
    pub fn error_primary(p: &Palette) -> Rgba {
        p.alias_state_error_primary
    }
    pub fn border_l2(p: &Palette) -> Rgba {
        p.alias_border_l2
    }
    pub fn border_l3(p: &Palette) -> Rgba {
        p.alias_border_l3
    }
    pub fn border_l4(p: &Palette) -> Rgba {
        p.alias_border_l4
    }
    pub fn notice_fill(p: &Palette) -> Rgba {
        p.specific_sidebar_fill
    }
    pub fn layer_1(p: &Palette) -> Rgba {
        p.alias_bg_layer_1
    }
    pub fn module_platform(p: &Palette) -> Rgba {
        p.alias_bg_module_platform
    }
    pub fn illustration_background(p: &Palette) -> Rgba {
        p.alias_illustration_background
    }
    pub fn scrollbar_thumb_l2(p: &Palette) -> Rgba {
        p.alias_scrollbar_bg_l2
    }
    pub fn scrollbar_thumb_hover_l2(p: &Palette) -> Rgba {
        p.alias_scrollbar_hover_l2
    }

    /// `.createMore` separator: `label-primary-foreground` at 30% over transparent.
    pub fn create_more_separator(p: &Palette) -> Rgba {
        color_mix_transparent(p.alias_label_primary_foreground, 0.30)
    }

    /// `.ruleIntervalArrow`: layer-1 at 75% over transparent.
    pub fn interval_arrow_fill(p: &Palette) -> Rgba {
        color_mix_transparent(p.alias_bg_layer_1, 0.75)
    }

    /// `.tile [data-fill]`: the business accent at 16%.
    pub fn recommendation_tile_glyph_fill(p: &Palette) -> Rgba {
        color_mix_transparent(p.alias_state_business_primary, 0.16)
    }

    /// The destructive confirmation action uses error ink for both text and outline.
    pub fn delete_button(p: &Palette) -> Rgba {
        p.alias_state_error_primary
    }
}

/// `.page`, `.listPane`, `.pageScroll`, and `.pageContent`.
pub mod page {
    /// Body type inherited by the page.
    pub const FONT_SIZE: f32 = 14.0;
    pub const LINE_HEIGHT_RATIO: f32 = 1.6;
    pub const LINE_HEIGHT: f32 = FONT_SIZE * LINE_HEIGHT_RATIO;

    /// The widened custom rail: 9px rail with a 5px thumb inset 2px.
    pub const SCROLLBAR_WIDTH: f32 = 9.0;
    pub const SCROLLBAR_THUMB_BORDER: f32 = 2.0;

    /// Centered content measure before responsive inline padding is added.
    pub const CONTENT_WIDTH: f32 = 960.0;
    pub const CONTENT_MIN_INLINE_PADDING: f32 = 24.0;
    pub const CONTENT_INLINE_PADDING_RATIO: f32 = 0.04;
    pub const CONTENT_MAX_INLINE_PADDING: f32 = 48.0;
    pub const CONTENT_BOTTOM_PADDING: f32 = 48.0;
    pub const COMPACT_INLINE_PADDING: f32 = 20.0;
    pub const COMPACT_CONTENT_BREAKPOINT: f32 = 767.0;

    /// `clamp(24px, 4vw, 48px)`, with the `max-width: 767px` override.
    pub fn content_inline_padding(viewport_width: f32) -> f32 {
        if viewport_width <= COMPACT_CONTENT_BREAKPOINT {
            COMPACT_INLINE_PADDING
        } else {
            (viewport_width * CONTENT_INLINE_PADDING_RATIO)
                .clamp(CONTENT_MIN_INLINE_PADDING, CONTENT_MAX_INLINE_PADDING)
        }
    }

    /// `calc(960px + 2 * clamp(...))`.
    pub fn content_max_width(viewport_width: f32) -> f32 {
        CONTENT_WIDTH + 2.0 * content_inline_padding(viewport_width)
    }
}

/// Heading and creation controls.
pub mod heading {
    pub const GAP: f32 = 16.0;
    pub const TOP_PADDING: f32 = 28.0;
    pub const MARGIN_BOTTOM: f32 = 24.0;
    pub const TITLE_FONT: f32 = 20.0;
    pub const TITLE_LINE: f32 = 28.0;
    pub const TITLE_WEIGHT: u16 = 500;
    pub const ACTION_HEIGHT: f32 = 32.0;
    pub const ACTION_RADIUS: f32 = super::radius::MD;
    pub const ACTION_FONT: f32 = 13.0;
    pub const ACTION_LINE: f32 = 20.0;
    pub const ACTION_PADDING_X: f32 = 12.0;
    pub const CREATE_MORE_WIDTH: f32 = 32.0;
    pub const CREATE_RADIUS: f32 = super::radius::MD;
    /// The two joined halves square their touching corners and keep `CREATE_RADIUS` outside.
    pub const CREATE_TOUCHING_RADIUS: f32 = 0.0;
    pub const CREATE_SEPARATOR_WIDTH: f32 = 0.5;
    pub const MENU_ITEM_GAP: f32 = 10.0;
    pub const MENU_ITEM_PAD_Y: f32 = 6.0;
    pub const MENU_ITEM_PAD_X: f32 = 12.0;
    pub const TARGET_MENU_WIDTH: f32 = 320.0;
    pub const MENU_VIEWPORT_AIR: f32 = 48.0;
    pub const TARGET_MENU_ITEM_HEIGHT: f32 = 72.0;
    pub const TARGET_MENU_ITEM_GAP: f32 = 2.0;
    pub const TARGET_DESCRIPTION_MAX_HEIGHT: f32 = 36.0;
    pub const TARGET_DESCRIPTION_FONT: f32 = 12.0;
    pub const TARGET_DESCRIPTION_LINE: f32 = 18.0;
    pub const TARGET_DESCRIPTION_LINES: usize = 2;
    pub const WORKSPACE_PATH_LINE: f32 = 18.0;

    pub fn menu_max_width(viewport_width: f32) -> f32 {
        TARGET_MENU_WIDTH.min(viewport_width - MENU_VIEWPORT_AIR)
    }

    /// `.pageHeading` top padding on macOS hiddenInset.
    pub fn top_padding(frame_top_clearance: f32, darwin_hidden_inset: bool) -> f32 {
        TOP_PADDING
            + if darwin_hidden_inset {
                frame_top_clearance
            } else {
                0.0
            }
    }
}

/// Creation/editor form field grid and linked-Host-session footer.
pub mod editor {
    pub const GRID_GAP: f32 = 20.0;
    pub const FIELD_GAP: f32 = 8.0;
    pub const FIELD_FONT: f32 = 14.0;
    pub const HOST_SESSION_GAP: f32 = 16.0;
    pub const HOST_SESSION_PADDING_Y: f32 = 16.0;
    pub const HOST_SESSION_FONT: f32 = 13.0;
    pub const HOST_SESSION_BUTTON_MAX_WIDTH_RATIO: f32 = 0.75;
}

/// Filter tabs.
pub mod filters {
    pub const ROW_GAP: f32 = 8.0;
    pub const COLUMN_GAP: f32 = 12.0;
    pub const MARGIN_BOTTOM: f32 = 14.0;
    pub const TAB_HEIGHT: f32 = 28.0;
    pub const TAB_PADDING_X: f32 = 10.0;
    pub const TAB_FONT: f32 = 14.0;
    pub const TAB_LINE: f32 = 22.0;
    pub const RADIUS: f32 = super::radius::SM;
}

/// Search row and search field.
pub mod search {
    pub const HEIGHT: f32 = 36.0;
    pub const ROW_GAP: f32 = 8.0;
    pub const ROW_MARGIN_BOTTOM: f32 = 16.0;
    pub const FIELD_PADDING_X: f32 = 10.0;
    pub const FIELD_BORDER: f32 = 0.5;
    pub const RADIUS: f32 = super::radius::MD;
    pub const ICON: f32 = 14.0;
    pub const CLEAR_TARGET: f32 = 28.0;
    pub const CLEAR_MARGIN_RIGHT: f32 = -6.0;
    pub const TRANSITION_MS: u64 = 150;
}

/// Catalog list and task rows.
pub mod list {
    pub const ROW_GAP: f32 = 2.0;
    pub const ROW_PADDING: f32 = 8.0;
    pub const ROW_CONTENT_GAP: f32 = 12.0;
    pub const ROW_RADIUS: f32 = super::radius::LG;
    pub const GLYPH_WIDTH: f32 = 16.0;
    pub const GLYPH_HEIGHT: f32 = 20.0;
    pub const GLYPH_MARGIN_TOP: f32 = 2.0;
    pub const TITLE_WEIGHT: u16 = 500;
    pub const TITLE_LINE: f32 = 23.0;
    pub const SUMMARY_MARGIN_TOP: f32 = 2.0;
    pub const SUMMARY_FONT: f32 = 13.0;
    pub const SUMMARY_LINE: f32 = 21.0;
    pub const METADATA_SEPARATOR: &'static str = " · ";
    pub const METADATA_SEPARATOR_PADDING_X: f32 = 2.0;
    pub const EMPTY_ONLY_MIN_HEIGHT: f32 = 280.0;
}

/// Row visual state (`.row`, `.selectedRow`, `.endedRow`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RowState {
    pub hovered: bool,
    pub selected: bool,
    pub ended: bool,
}

impl RowState {
    pub fn filled(self) -> bool {
        self.hovered || self.selected
    }

    pub fn title_is_dimmed(self) -> bool {
        self.ended && !self.filled()
    }

    pub fn summary_is_caption(self) -> bool {
        self.ended && !self.filled()
    }
}

/// Catalog notices.
pub mod notice {
    pub const GAP: f32 = 9.0;
    pub const MARGIN_BOTTOM: f32 = 20.0;
    pub const PADDING_Y: f32 = 12.0;
    pub const PADDING_X: f32 = 14.0;
    pub const RADIUS: f32 = super::radius::LG;
    pub const FONT: f32 = 12.0;
    pub const LINE: f32 = 20.0;
    pub const CONFLICT_TEXT_FLEX_BASIS_EM: f32 = 20.0;
}

/// Centered empty/loading/failure/deleted state.
pub mod empty {
    pub const PADDING_Y: f32 = 48.0;
    pub const PADDING_X: f32 = 20.0;
    pub const FONT: f32 = 14.0;
    pub const LINE_HEIGHT_RATIO: f32 = 1.6;
    pub const TITLE_MARGIN_BOTTOM: f32 = 8.0;
    pub const TITLE_WEIGHT: u16 = 400;
    pub const GLYPH_MARGIN_BOTTOM: f32 = 12.0;
    pub const ILLUSTRATION_WIDTH: f32 = 110.0;
    pub const ILLUSTRATION_MARGIN_BOTTOM: f32 = 12.0;
    pub const ACTION_MARGIN_TOP: f32 = 16.0;
}

/// Detail pane shell, including task-tab embedding.
pub mod detail {
    pub const GUTTER_DEFAULT: f32 = 24.0;
    pub const GUTTER_MEDIUM: f32 = 20.0;
    pub const GUTTER_NARROW: f32 = 16.0;
    pub const MEDIUM_BREAKPOINT: f32 = 1100.0;
    pub const LIST_HIDDEN_BREAKPOINT: f32 = 760.0;
    pub const NARROW_BREAKPOINT: f32 = 400.0;
    pub const WIDTH_PERCENT: f32 = 47.0;
    pub const WIDTH_PERCENT_NARROW: f32 = 100.0;
    pub const BORDER_LEFT: f32 = 0.5;

    /// The standalone page strip; the embedded tab overrides it to 37px.
    pub const TABS_BAR_HEIGHT: f32 = 44.0;
    pub const TABS_BAR_EMBEDDED_HEIGHT: f32 = 37.0;
    pub const TABS_BAR_GAP: f32 = 20.0;
    pub const TABS_BAR_GAP_NARROW: f32 = 16.0;
    pub const TABS_GAP: f32 = 36.0;
    pub const TABS_UNDERLINE_RESERVE: f32 = 1.0;
    pub const ACTIONS_MARGIN_RIGHT: f32 = -8.0;
    pub const ICON_BUTTON: f32 = 28.0;
    pub const TAB_FONT: f32 = 13.0;
    pub const TAB_LINE: f32 = 16.0;
    pub const TAB_WEIGHT: u16 = 500;
    pub const TAB_PADDING_BOTTOM: f32 = 13.0;
    pub const TAB_PADDING_BOTTOM_EMBEDDED: f32 = 9.0;
    pub const TAB_UNDERLINE_HEIGHT: f32 = 2.0;
    pub const TAB_UNDERLINE_RADIUS: f32 = 2.0;
    pub const TAB_UNDERLINE_BOTTOM: f32 = -1.0;

    pub const SCROLL_PADDING_TOP: f32 = 24.0;
    pub const SCROLL_PADDING_TOP_NARROW: f32 = 20.0;
    pub const SCROLL_PADDING_BOTTOM: f32 = 28.0;
    pub const SCROLLBAR_WIDTH: f32 = 9.0;
    pub const SCROLLBAR_THUMB_BORDER: f32 = 2.0;
    pub const RECORDS_NOTICE_TOP: f32 = 24.0;

    /// `--detail-gutter` at one viewport width.
    pub fn gutter(viewport_width: f32) -> f32 {
        if viewport_width <= NARROW_BREAKPOINT {
            GUTTER_NARROW
        } else if viewport_width <= MEDIUM_BREAKPOINT {
            GUTTER_MEDIUM
        } else {
            GUTTER_DEFAULT
        }
    }

    pub fn list_pane_visible(viewport_width: f32, has_details: bool) -> bool {
        !(has_details && viewport_width <= LIST_HIDDEN_BREAKPOINT)
    }

    pub fn width_percent(viewport_width: f32) -> f32 {
        if viewport_width <= LIST_HIDDEN_BREAKPOINT {
            WIDTH_PERCENT_NARROW
        } else {
            WIDTH_PERCENT
        }
    }

    pub fn scroll_padding_top(viewport_width: f32) -> f32 {
        if viewport_width <= LIST_HIDDEN_BREAKPOINT {
            SCROLL_PADDING_TOP_NARROW
        } else {
            SCROLL_PADDING_TOP
        }
    }

    pub fn tabs_bar_gap(viewport_width: f32) -> f32 {
        if viewport_width <= NARROW_BREAKPOINT {
            TABS_BAR_GAP_NARROW
        } else {
            TABS_BAR_GAP
        }
    }

    /// `.detailActions` gap: 8px normally and closed to zero at 400px.
    pub fn actions_gap(viewport_width: f32) -> f32 {
        if viewport_width <= NARROW_BREAKPOINT {
            0.0
        } else {
            8.0
        }
    }

    /// `margin-right: calc(6px - var(--detail-gutter))` in the embedded tab.
    pub fn embedded_actions_margin_right(viewport_width: f32) -> f32 {
        6.0 - gutter(viewport_width)
    }

    /// `padding-right: max(0px, gutter - detail-scrollbar-space)`.
    pub fn scroll_padding_right(viewport_width: f32, scrollbar_space: f32) -> f32 {
        (gutter(viewport_width) - scrollbar_space).max(0.0)
    }
}

/// Detail title and next-run line.
pub mod detail_header {
    pub const GAP: f32 = 10.0;
    pub const MARGIN_BOTTOM: f32 = 4.0;
    pub const NAME_PADDING_Y: f32 = 2.0;
    pub const NAME_FONT: f32 = 20.0;
    pub const NAME_LINE: f32 = 28.0;
    pub const NAME_WEIGHT: u16 = 500;
    pub const NEXT_RUN_GAP: f32 = 6.0;
    pub const NEXT_RUN_MIN_HEIGHT: f32 = 20.0;
    pub const NEXT_RUN_MARGIN_BOTTOM: f32 = 20.0;
    pub const NEXT_RUN_FONT: f32 = 13.0;
    pub const NEXT_RUN_LINE: f32 = 20.0;
}

/// Delivery-retention copy and disclosure.
pub mod retention {
    pub const END_PADDING_BOTTOM: f32 = 16.0;
    pub const FONT: f32 = 12.0;
    pub const LINE: f32 = 20.0;
    pub const LINE_GAP: f32 = 6.0;
    pub const INFO_TARGET: f32 = 24.0;
    pub const INFO_PADDING: f32 = 5.0;
    pub const INFO_RADIUS: f32 = 4.0;
    pub const RULE_MARGIN_TOP: f32 = 12.0;
    pub const RULE_PADDING_Y: f32 = 12.0;
    pub const RULE_PADDING_X: f32 = 14.0;
    pub const RULE_RADIUS: f32 = super::radius::LG;
    pub const RULE_PARAGRAPH_GAP: f32 = 6.0;
}

/// Rule rows and all value-control geometry.
pub mod rules {
    pub const ROWS_PADDING_X: f32 = 12.0;
    pub const BORDER: f32 = 0.5;
    pub const RADIUS: f32 = super::radius::LG;
    pub const ROW_MIN_HEIGHT: f32 = 48.0;
    pub const ROW_GAP: f32 = 12.0;
    pub const LABEL_FONT: f32 = 14.0;
    pub const LABEL_LINE_RATIO: f32 = 1.6;
    pub const VALUE_GAP: f32 = 12.0;
    pub const VALUE_FONT: f32 = 14.0;
    pub const VALUE_FACE_GAP: f32 = 6.0;
    pub const VALUE_FACE_MIN_HEIGHT: f32 = 32.0;
    pub const VALUE_FACE_PADDING_X: f32 = 8.0;
    pub const VALUE_FACE_RADIUS: f32 = super::radius::MD;
    pub const TRANSITION_MS: u64 = 150;

    pub const ZONE_MENU_HEIGHT: f32 = 420.0;
    pub const ZONE_MENU_VIEWPORT_AIR: f32 = 48.0;
    pub const ZONE_SEPARATOR_HEIGHT: f32 = 0.5;
    pub const ZONE_SEPARATOR_MARGIN_Y: f32 = 6.0;
    pub const ZONE_SEPARATOR_MARGIN_X: f32 = 4.0;
    pub const ZONE_SEARCH_PAD_Y: f32 = 6.0;
    pub const ZONE_SEARCH_PAD_X: f32 = 8.0;
    pub const ZONE_SEARCH_BORDER: f32 = 0.5;
    pub const ZONE_SEARCH_RADIUS: f32 = super::radius::MD;
    pub const ZONE_SEARCH_FONT: f32 = 13.0;
    pub const ZONE_SEARCH_LINE: f32 = 20.0;

    pub const WEEKDAY_GAP: f32 = 4.0;
    pub const WEEKDAY_PADDING_Y: f32 = 6.0;
    pub const INPUT_FLEX_BASIS_PERCENT: f32 = 58.0;
    pub const INPUT_PAD_Y: f32 = 5.0;
    pub const INPUT_PAD_X: f32 = 8.0;
    pub const INPUT_FONT: f32 = 14.0;
    pub const INPUT_RADIUS: f32 = super::radius::MD;

    pub const STEPPER_MIN_WIDTH: f32 = 72.0;
    pub const STEPPER_HEIGHT: f32 = 36.0;
    pub const STEPPER_RADIUS: f32 = super::radius::MD;
    pub const INTERVAL_INPUT_EXTRA_WIDTH: f32 = 52.0;
    pub const INTERVAL_INPUT_PADDING_X: f32 = 26.0;
    pub const ARROWS_RIGHT: f32 = 8.0;
    pub const ARROWS_GAP: f32 = 2.0;
    pub const ARROW_WIDTH: f32 = 17.0;
    pub const ARROW_HEIGHT: f32 = 12.0;
    pub const ARROW_RADIUS: f32 = 3.0;

    pub const PICKER_GAP: f32 = 6.0;

    pub fn zone_menu_height(viewport_height: f32) -> f32 {
        ZONE_MENU_HEIGHT.min(viewport_height - ZONE_MENU_VIEWPORT_AIR)
    }

    /// `calc(var(--interval-digits) * 1ch + 52px)`, floored by the 72px pill.
    /// `digit_width` is the renderer's measured width of one `0` in the input font.
    pub fn interval_input_width(digits: usize, digit_width: f32) -> f32 {
        (digits as f32 * digit_width + INTERVAL_INPUT_EXTRA_WIDTH).max(STEPPER_MIN_WIDTH)
    }
}

/// Instruction editor.
pub mod instruction {
    pub const RESTING_HEIGHT: f32 = 112.0;
    pub const MAX_HEIGHT: f32 = 160.0;
    pub const PADDING: f32 = 12.0;
    pub const BORDER: f32 = 0.5;
    pub const RADIUS: f32 = super::radius::LG;
    pub const FONT: f32 = 14.0;
    pub const LINE: f32 = 24.0;
    pub const TRANSITION_MS: u64 = 150;
    pub const SCROLLBAR_WIDTH: f32 = 9.0;
    pub const SCROLLBAR_THUMB_BORDER: f32 = 2.0;
    pub const SCROLLBAR_TRACK_MARGIN: f32 = 12.0;
}

/// Delivery-history timeline rows.
pub mod delivery {
    pub const ROW_GAP: f32 = 12.0;
    pub const ROW_MARGIN_X: f32 = -8.0;
    pub const ROW_PADDING_Y: f32 = 14.0;
    pub const ROW_PADDING_X: f32 = 8.0;
    pub const RADIUS: f32 = super::radius::LG;
    pub const FONT: f32 = 14.0;
    pub const LINE: f32 = 22.0;
    pub const FIRST_ROW_PADDING_TOP: f32 = 0.0;

    /// Center of the timeline is 8px row padding plus half of a 16px glyph,
    /// minus half of the 0.5px hairline: exactly 15.75px.
    pub const TIMELINE_X: f32 = 15.75;
    pub const TIMELINE_WIDTH: f32 = 0.5;
    pub const TIMELINE_ABOVE_HEIGHT: f32 = 14.0;
    pub const TIMELINE_BELOW_TOP: f32 = 42.0;
    pub const TIMELINE_FIRST_BELOW_TOP: f32 = 28.0;

    pub const GLYPH_MARGIN_TOP: f32 = 6.0;
    pub const BODY_PADDING_Y: f32 = 2.0;
    pub const HEAD_GAP: f32 = 10.0;
    pub const TIME_WEIGHT: u16 = 500;
    pub const PROMPT_MARGIN_TOP: f32 = 6.0;
    pub const PROMPT_FONT: f32 = 13.0;
    pub const PROMPT_LINE: f32 = 22.0;
    pub const PROMPT_COLLAPSED_LINES: usize = 2;
    pub const TOGGLE_GAP: f32 = 2.0;
    pub const TOGGLE_MARGIN_TOP: f32 = 2.0;
    pub const TOGGLE_MARGIN_LEFT: f32 = -6.0;
    pub const TOGGLE_PAD_Y: f32 = 1.0;
    pub const TOGGLE_PAD_X: f32 = 6.0;
    pub const TOGGLE_RADIUS: f32 = super::radius::SM;
    pub const TOGGLE_FONT: f32 = 12.0;
    pub const TOGGLE_LINE: f32 = 20.0;

    /// `.savedPrompt` clamps to two lines; `[data-expanded]` removes the clamp
    /// and returns the element to ordinary block layout.
    pub fn prompt_line_clamp(expanded: bool) -> Option<usize> {
        if expanded {
            None
        } else {
            Some(PROMPT_COLLAPSED_LINES)
        }
    }
}

/// Footer and inline detail notices.
pub mod footer {
    pub const ACTION_GAP: f32 = 8.0;
    pub const SAVE_PADDING_Y: f32 = 20.0;
    pub const SAVE_BORDER_TOP: f32 = 0.5;
    pub const SAVE_BUTTON_HEIGHT: f32 = 32.0;
    pub const SAVE_BUTTON_FONT: f32 = 13.0;
    pub const NOTICE_FONT: f32 = 12.0;
    pub const FAILURE_PADDING_TOP: f32 = 12.0;
    pub const FAILURE_LINE_RATIO: f32 = 1.6;
    pub const DETAIL_NOTICE_PADDING_BOTTOM: f32 = 6.0;
}

/// Confirmation dialog.
pub mod confirm {
    pub const VIEWPORT_AIR: f32 = 48.0;
    pub const PROMPT_LINES: usize = 3;
    pub const PROMPT_FONT: f32 = 13.0;
    pub const PROMPT_LINE: f32 = 22.0;
    pub const ACTIONS_GAP: f32 = 8.0;

    pub fn max_height(viewport_height: f32) -> f32 {
        viewport_height - VIEWPORT_AIR
    }
}

/// State-dependent selector rules that are part of the visual contract rather
/// than static geometry. Boolean parameters name the CSS state/medium directly.
pub mod states {
    use super::HairlineBorder;

    /// `.filterTab:hover` applies only under `@media (hover: hover)`;
    /// `.filterTabActive` carries the same fill in either medium.
    pub fn filter_tab_filled(hover_capable: bool, hovered: bool, active: bool) -> bool {
        active || (hover_capable && hovered)
    }

    /// `.catalogMore[aria-expanded='true']` uses the interactive fill.
    pub fn expanded_fill(expanded: bool) -> bool {
        expanded
    }

    /// Border tokens for `.searchField` and `.instruction`: L3 at rest,
    /// L2 on hover-capable hover, and the business stroke while focused.
    pub fn hairline_border_state(
        hover_capable: bool,
        hovered: bool,
        focused: bool,
    ) -> HairlineBorder {
        if focused {
            HairlineBorder::Business
        } else if hover_capable && hovered {
            HairlineBorder::L2
        } else {
            HairlineBorder::L3
        }
    }

    /// `.detailTab[aria-selected='true']` selects both business ink and the
    /// 2px underline; an unselected underline stays transparent.
    pub fn detail_tab_selected(selected: bool) -> bool {
        selected
    }

    /// `.ruleValue:not(:disabled):hover .ruleValueFace`, again media-gated.
    pub fn rule_value_face_filled(hover_capable: bool, hovered: bool, disabled: bool) -> bool {
        hover_capable && hovered && !disabled
    }

    /// The brief held-editor request keeps enabled tone through
    /// `:disabled:not(.editorHeld *)`; all other disabled controls use tertiary ink.
    pub fn disabled_control_uses_tertiary(disabled: bool, editor_held: bool) -> bool {
        disabled && !editor_held
    }

    /// `.ruleIntervalArrows` is always visible on hover-less devices; otherwise
    /// stepper hover or focus-within reveals it.
    pub fn interval_arrows_visible(hover_capable: bool, hovered: bool, focus_within: bool) -> bool {
        !hover_capable || hovered || focus_within
    }

    /// `.ruleIntervalArrow:hover:not(:disabled)` exchanges the 75% layer fill
    /// for the opaque layer-1 fill.
    pub fn interval_arrow_opaque_fill(hover_capable: bool, hovered: bool, disabled: bool) -> bool {
        hover_capable && hovered && !disabled
    }

    /// A disabled interval arrow's ink steps from primary to caption unless
    /// the editor is briefly held.
    pub fn interval_arrow_uses_caption(disabled: bool, editor_held: bool) -> bool {
        disabled_control_uses_tertiary(disabled, editor_held)
    }
}

/// Hairline states shared by the search field and instruction editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HairlineBorder {
    L3,
    L2,
    Business,
}

/// Focus rings.
pub mod focus {
    pub const WIDTH: f32 = 2.0;
    pub const OFFSET: f32 = 2.0;
    /// Rule controls use a tighter 1px offset.
    pub const RULE_OFFSET: f32 = 1.0;
}

/// Coarse-pointer text-field sizing.
pub mod input_mode {
    pub const COARSE_FONT: f32 = 16.0;

    /// Font size for inputs covered by the `@media (pointer: coarse)` rule.
    pub fn field_font(coarse_pointer: bool, fine_font: f32) -> f32 {
        if coarse_pointer {
            COARSE_FONT
        } else {
            fine_font
        }
    }
}

/// Recommended-task grid and tiles.
pub mod recommendations {
    pub const MARGIN_TOP: f32 = 8.0;
    pub const HEADING_MARGIN_BOTTOM: f32 = 6.0;
    pub const HEADING_PADDING_X: f32 = 12.0;
    pub const HEADING_FONT: f32 = 13.0;
    pub const HEADING_LINE: f32 = 20.0;
    pub const HEADING_WEIGHT: u16 = 500;
    pub const GRID_ROW_GAP: f32 = 4.0;
    pub const GRID_COLUMN_GAP: f32 = 16.0;
    pub const ONE_COLUMN_BREAKPOINT: f32 = 600.0;
    pub const ITEM_GAP: f32 = 14.0;
    pub const ITEM_PADDING: f32 = 12.0;
    pub const ITEM_RADIUS: f32 = super::radius::LG;
    pub const TILE: f32 = 40.0;
    pub const TILE_RADIUS: f32 = super::radius::MD;
    pub const TILE_GLYPH: f32 = 20.0;
    pub const TILE_FILL_ALPHA: f32 = 0.16;
    pub const TITLE_WEIGHT: u16 = 500;
    pub const TITLE_LINE: f32 = 22.0;
    pub const DESCRIPTION_MARGIN_TOP: f32 = 2.0;
    pub const DESCRIPTION_FONT: f32 = 13.0;
    pub const DESCRIPTION_LINE: f32 = 20.0;
    pub const WHEN_MARGIN_TOP: f32 = 6.0;
    pub const WHEN_GAP: f32 = 6.0;
    pub const WHEN_FONT: f32 = 13.0;
    pub const WHEN_LINE: f32 = 20.0;
    pub const WHEN_GLYPH: f32 = 14.0;

    /// `@container (max-width: 600px)` selects one column; otherwise two.
    pub fn columns(container_width: f32) -> usize {
        if container_width <= ONE_COLUMN_BREAKPOINT {
            1
        } else {
            2
        }
    }

    /// Whether the ordinary glyph or the plus affordance is visible.
    pub fn plus_visible(hovered: bool, focus_visible: bool) -> bool {
        hovered || focus_visible
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn responsive_content_padding_matches_clamp_and_override() {
        assert_eq!(page::content_inline_padding(400.0), 20.0);
        assert_eq!(page::content_inline_padding(600.0), 20.0);
        assert_eq!(page::content_inline_padding(767.0), 20.0);
        assert_eq!(page::content_inline_padding(768.0), 30.72);
        assert_eq!(page::content_inline_padding(1_000.0), 40.0);
        assert_eq!(page::content_inline_padding(2_000.0), 48.0);
        assert_eq!(page::content_max_width(1_000.0), 1_040.0);
    }

    #[test]
    fn detail_breakpoints_match_css_order() {
        assert_eq!(detail::gutter(1_200.0), 24.0);
        assert_eq!(detail::gutter(1_100.0), 20.0);
        assert_eq!(detail::gutter(400.0), 16.0);
        assert!(!detail::list_pane_visible(760.0, true));
        assert!(detail::list_pane_visible(761.0, true));
        assert!(detail::list_pane_visible(700.0, false));
    }

    #[test]
    fn row_state_matches_ended_hover_and_selected_rules() {
        let ended = RowState {
            ended: true,
            ..RowState::default()
        };
        assert!(ended.title_is_dimmed());
        assert!(ended.summary_is_caption());
        assert!(
            !RowState {
                ended: true,
                hovered: true,
                ..RowState::default()
            }
            .title_is_dimmed()
        );
        assert!(
            !RowState {
                ended: true,
                selected: true,
                ..RowState::default()
            }
            .summary_is_caption()
        );
    }

    #[test]
    fn derived_layout_helpers() {
        assert_eq!(rules::zone_menu_height(468.0), 420.0);
        assert_eq!(rules::zone_menu_height(300.0), 252.0);
        assert_eq!(rules::interval_input_width(1, 8.0), 72.0);
        assert_eq!(rules::interval_input_width(3, 8.0), 76.0);
        assert_eq!(recommendations::columns(600.0), 1);
        assert_eq!(recommendations::columns(601.0), 2);
        assert_eq!(input_mode::field_font(true, 14.0), 16.0);
    }

    #[test]
    fn interaction_states_match_media_and_disabled_rules() {
        assert!(states::filter_tab_filled(false, false, true));
        assert!(!states::filter_tab_filled(false, true, false));
        assert!(states::filter_tab_filled(true, true, false));
        assert_eq!(
            states::hairline_border_state(true, true, false),
            HairlineBorder::L2
        );
        assert_eq!(
            states::hairline_border_state(true, true, true),
            HairlineBorder::Business
        );
        assert!(states::interval_arrows_visible(false, false, false));
        assert!(!states::interval_arrows_visible(true, false, false));
        assert!(states::interval_arrows_visible(true, false, true));
        assert!(!states::rule_value_face_filled(true, true, true));
        assert!(states::disabled_control_uses_tertiary(true, false));
        assert!(!states::disabled_control_uses_tertiary(true, true));
        assert_eq!(delivery::prompt_line_clamp(false), Some(2));
        assert_eq!(delivery::prompt_line_clamp(true), None);
    }
}
