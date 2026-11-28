//! Native geometry and stylesheet contract for `PluginManagerPage.module.css`.
//!
//! The complete CSS source remains embedded verbatim as the authoritative rule
//! contract. GPUI cannot consume CSS custom properties or container queries;
//! the constants and resolvers below make those decisions explicit in Rust.

use dsh_ui_prelude::{Palette, gpui::Rgba};

use super::stylesheet_data::{CssRule, RULES};

/// Exact source text of the assigned stylesheet, comments and ordering included.
pub const SOURCE_CSS: &str = include_str!("PluginManagerPage.module.css");

/// Every flattened rule in source order.
pub fn rules() -> &'static [CssRule] {
    RULES
}

fn selector_mentions_class(selector: &str, class: &str) -> bool {
    let needle = format!(".{class}");
    selector.match_indices(&needle).any(|(at, _)| {
        let after = selector.as_bytes().get(at + needle.len()).copied();
        after.is_none_or(|b| !(b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
    })
}

/// Rules whose selector mentions a class, in source order and including media/container variants.
pub fn rules_for_class(class: &str) -> impl Iterator<Item = &'static CssRule> {
    RULES
        .iter()
        .filter(move |rule| selector_mentions_class(rule.selector, class))
}

/// First exact selector/property declaration. Prefer [`rules_for_class`] when media variants matter.
pub fn declaration(selector: &str, property: &str) -> Option<&'static str> {
    RULES
        .iter()
        .find(|rule| rule.condition.is_empty() && rule.selector == selector)
        .and_then(|rule| {
            rule.declarations
                .iter()
                .find_map(|(name, value)| (*name == property).then_some(*value))
        })
}

/// Parse a plain `Npx` declaration. Expressions intentionally remain unevaluated here.
pub fn px_value(value: &str) -> Option<f32> {
    value.strip_suffix("px")?.parse().ok()
}

/// Plain px value of an exact top-level declaration.
pub fn declaration_px(selector: &str, property: &str) -> Option<f32> {
    declaration(selector, property).and_then(px_value)
}

/// `clamp(24px, 4vw, 48px)`, with the `max-width: 767px` override.
pub fn page_inline_inset(viewport_width: f32) -> f32 {
    if viewport_width <= 767.0 {
        20.0
    } else {
        (viewport_width * 0.04).clamp(24.0, 48.0)
    }
}

/// Full-bleed page-body width compensation for the page's inline padding.
pub fn full_bleed_width(content_width: f32, viewport_width: f32) -> f32 {
    content_width + 2.0 * page_inline_inset(viewport_width)
}

/// `--dsw-alias-settings-card-fill` aliases layer 2.
pub fn settings_card_fill(p: &Palette) -> Rgba {
    p.alias_bg_layer_2
}

/// `--dsw-alias-settings-card-stroke` aliases border l4.
pub fn settings_card_stroke(p: &Palette) -> Rgba {
    p.alias_border_l4
}

/// Root page and shared scrolling layout.
pub mod page {
    pub const TOP_INSET: f32 = 28.0;
    pub const COMPACT_TOP_INSET: f32 = 16.0;
    pub const COLLAPSED_SIDEBAR_TOP_INSET: f32 = 8.0;
    pub const CONTENT_MAX_WIDTH: f32 = 960.0;
    pub const BODY_GAP: f32 = 32.0;
    pub const BODY_INITIAL_TOP_PADDING: f32 = 32.0;
    pub const BODY_BOTTOM_PADDING: f32 = 48.0;
    pub const COMPACT_BOTTOM_PADDING: f32 = 16.0;
    pub const TITLE_FONT: f32 = 20.0;
    pub const TITLE_LINE: f32 = 28.0;
    pub const INTRO_FONT: f32 = 13.0;
    pub const INTRO_LINE: f32 = 20.0;
    pub const INFO_BUTTON: f32 = 20.0;
    pub const TOOLBAR_ROW_GAP: f32 = 8.0;
    pub const TOOLBAR_COLUMN_GAP: f32 = 16.0;
    pub const NARROW_CONTAINER: f32 = 600.0;
    pub const TAB_COLLAPSE_CONTAINER: f32 = 372.0;
    pub const TAB_MIN_WIDTH: f32 = 240.0;
    pub const INSTALLED_PANEL_GAP: f32 = 32.0;
    pub const TAB_PANEL_GAP: f32 = 24.0;
}

/// Add-plugin menu geometry.
pub mod add_menu {
    pub const WIDTH: f32 = 320.0;
    pub const VIEWPORT_MARGIN: f32 = 48.0;
    pub const ITEM_HEIGHT: f32 = 72.0;
    pub const ITEM_GAP: f32 = 10.0;
    pub const ITEM_PAD_Y: f32 = 6.0;
    pub const ITEM_PAD_X: f32 = 12.0;
    pub const TEXT_GAP: f32 = 2.0;
    pub const DESCRIPTION_MAX_HEIGHT: f32 = 36.0;
    pub const DESCRIPTION_FONT: f32 = 12.0;
    pub const DESCRIPTION_LINE: f32 = 18.0;
    pub const BUTTON_HEIGHT: f32 = 32.0;
    pub const BUTTON_FONT: f32 = 13.0;
    pub const BUTTON_LINE: f32 = 20.0;
    pub const BUTTON_PAD_X: f32 = 12.0;
    pub const MORE_WIDTH: f32 = 32.0;
}

/// Group and card geometry.
pub mod cards {
    pub const GROUP_GAP: f32 = 8.0;
    pub const GROUP_HEAD_GAP: f32 = 8.0;
    pub const GROUP_TITLE_FONT: f32 = 14.0;
    pub const GROUP_TITLE_LINE: f32 = 22.0;
    pub const MORE_OVERRUN: f32 = 8.0;
    pub const LIST_GAP: f32 = 2.0;
    pub const CARD_MARGIN_X: f32 = -8.0;
    pub const HEAD_INSET: f32 = 8.0;
    pub const ICON: f32 = 48.0;
    pub const CARD_HEAD_GAP: f32 = 14.0;
    pub const ICON_BORDER: f32 = 0.5;
    pub const MAIN_GAP: f32 = 4.0;
    pub const TITLE_ROW_GAP: f32 = 8.0;
    pub const TITLE_FONT: f32 = 14.0;
    pub const TITLE_LINE: f32 = 20.0;
    pub const DESCRIPTION_FONT: f32 = 13.0;
    pub const DESCRIPTION_LINE: f32 = 18.0;
    pub const END_GAP: f32 = 8.0;
    pub const PROGRESS: f32 = 14.0;
    pub const TOGGLE_GAP: f32 = 8.0;
    pub const STATUS_TAG_HEIGHT: f32 = 18.0;
    pub const STATUS_TAG_PAD_X: f32 = 7.0;
    pub const STATUS_TAG_FONT: f32 = 10.0;
    pub const HIGHLIGHT_MS: u64 = 2_400;
    pub const HIGHLIGHT_RING: f32 = 2.0;
    pub const REASON_LEFT: f32 = HEAD_INSET + ICON + CARD_HEAD_GAP;
    pub const SKELETON_BAR_HEIGHT: f32 = 12.0;
    pub const SKELETON_HEADING_WIDTH: f32 = 48.0;
    pub const SKELETON_TITLE_WIDTH: f32 = 144.0;
    pub const SKELETON_DESCRIPTION_WIDTH: f32 = 280.0;
    pub const SKELETON_ACTIONS_WIDTH: f32 = 36.0 + TOGGLE_GAP + PROGRESS;
    pub const SKELETON_ACTIONS_HEIGHT: f32 = 20.0;
}

/// Detail document chrome and row list.
pub mod detail {
    pub const TOP_INSET: f32 = super::page::TOP_INSET;
    pub const HEAD_GAP: f32 = 16.0;
    pub const ACTIONS_GAP: f32 = 16.0;
    pub const MAIN_GAP: f32 = 4.0;
    pub const TITLE_FONT: f32 = 20.0;
    pub const TITLE_LINE: f32 = 28.0;
    pub const DESCRIPTION_FONT: f32 = 13.0;
    pub const DESCRIPTION_LINE: f32 = 20.0;
    pub const NAME_FONT: f32 = 12.5;
    pub const NAME_LINE: f32 = 18.0;
    pub const SECTIONS_GAP: f32 = 32.0;
    pub const SECTION_GAP: f32 = 12.0;
    pub const SECTION_TITLE_FONT: f32 = 14.0;
    pub const SECTION_TITLE_LINE: f32 = 22.0;
    pub const SECTION_COUNT_FONT: f32 = 12.0;
    pub const SECTION_COUNT_LINE: f32 = 18.0;
    pub const ROW_BORDER: f32 = 0.5;
    pub const ROW_PAD_Y: f32 = 12.0;
    pub const ROW_ICON: f32 = 40.0;
    pub const ROW_LINE_GAP: f32 = 16.0;
    pub const ROW_MAIN_GAP: f32 = 2.0;
    pub const ROW_ID_FONT: f32 = 13.5;
    pub const ROW_ID_LINE: f32 = 20.0;
    pub const ROW_MODULE_FONT: f32 = 11.5;
    pub const ROW_MODULE_LINE: f32 = 16.0;
    pub const ROW_STATE_FONT: f32 = 12.5;
    pub const ROW_STATE_LINE: f32 = 18.0;
    pub const ROW_FAILURE_LEFT: f32 = 56.0;
    pub const FILTER_WIDTH: f32 = 200.0;
}

/// Install dialog, guide, registry options, terminal details and approval surface.
pub mod install {
    pub const DIALOG_WIDTH: f32 = 560.0;
    pub const DIALOG_MAX_HEIGHT: f32 = 800.0;
    pub const BODY_GAP: f32 = 12.0;
    pub const FOOTER_GAP: f32 = 20.0;
    pub const FIELD_GAP: f32 = 6.0;
    pub const INPUT_HEIGHT: f32 = 40.0;
    pub const INPUT_PAD_X: f32 = 14.0;
    pub const INPUT_FONT: f32 = 13.0;
    pub const COARSE_INPUT_FONT: f32 = 16.0;
    pub const HINT_FONT: f32 = 12.0;
    pub const HINT_LINE: f32 = 18.0;
    pub const GUIDE_FONT: f32 = 12.5;
    pub const SAFETY_GAP: f32 = 8.0;
    pub const SAFETY_PAD: f32 = 10.0;
    pub const OPTIONS_GAP: f32 = 8.0;
    pub const REGISTRY_WIDTH: f32 = 320.0;
    pub const REGISTRY_PAD: f32 = 12.0;
    pub const REGISTRY_OPTION_GAP: f32 = 8.0;
    pub const CUSTOM_FIELD_HEIGHT: f32 = 32.0;
    pub const WIZARD_HEAD_PAD: f32 = 8.0;
    pub const WIZARD_SCROLL_PAD_X: f32 = 20.0;
    pub const WIZARD_SCROLL_PAD_BOTTOM: f32 = 20.0;
    pub const HERO_GAP: f32 = 8.0;
    pub const HERO_ICON: f32 = 48.0;
    pub const HERO_TITLE_FONT: f32 = 20.0;
    pub const HERO_TITLE_LINE: f32 = 28.0;
    pub const SUBJECT_PAD: f32 = 12.0;
    pub const SUBJECT_GAP: f32 = 2.0;
    pub const DETAILS_GAP: f32 = 12.0;
    pub const TERMINAL_MAX_LINES: usize = 12;
    pub const APPROVAL_PAD: f32 = 12.0;
    pub const APPROVAL_GAP: f32 = 8.0;
}

/// Versions panel and update dialog geometry.
pub mod versions {
    pub const BORDER: f32 = 0.5;
    pub const SUMMARY_MIN_HEIGHT: f32 = 64.0;
    pub const SUMMARY_PAD_Y: f32 = 12.0;
    pub const SUMMARY_PAD_X: f32 = 16.0;
    pub const SUMMARY_GAP: f32 = 12.0;
    pub const GLYPH: f32 = 32.0;
    pub const TEXT_GAP: f32 = 2.0;
    pub const TITLE_FONT: f32 = 14.0;
    pub const TITLE_LINE: f32 = 20.0;
    pub const SUB_FONT: f32 = 12.5;
    pub const SUB_LINE: f32 = 18.0;
    pub const END_GAP: f32 = 8.0;
    pub const BODY_PAD_X: f32 = 16.0;
    pub const ROW_MIN_HEIGHT: f32 = 28.0;
    pub const ROW_PAD_Y: f32 = 12.0;
    pub const ROW_GAP: f32 = 16.0;
    pub const ACTION_WIDTH: f32 = 56.0;
    pub const NUMBER_FONT: f32 = 13.0;
    pub const NUMBER_LINE: f32 = 20.0;
    pub const NOTE_FONT: f32 = 12.0;
    pub const NOTE_LINE: f32 = 18.0;
    pub const DATE_FONT: f32 = 12.5;
    pub const DATE_LINE: f32 = 18.0;
    pub const LOG_FONT: f32 = 11.5;
    pub const LOG_LINE: f32 = 16.0;
    pub const META_PAD_Y: f32 = 12.0;
    pub const META_ROW_GAP: f32 = 8.0;
    pub const META_COLUMN_GAP: f32 = 24.0;
    pub const NARROW_CONTAINER: f32 = 460.0;
    pub const NARROW_ROW_GAP_Y: f32 = 4.0;
    pub const NARROW_ROW_GAP_X: f32 = 12.0;
    pub const UPDATE_DIALOG_WIDTH: f32 = 460.0;
    pub const UPDATE_BODY_GAP: f32 = 16.0;
    pub const UPDATE_VERSIONS_PAD_Y: f32 = 20.0;
    pub const UPDATE_VERSIONS_PAD_X: f32 = 16.0;
    pub const UPDATE_VERSIONS_GAP: f32 = 16.0;
    pub const UPDATE_VERSION_FONT: f32 = 16.0;
    pub const UPDATE_VERSION_LINE: f32 = 24.0;
    pub const UPDATE_OUTPUT_MAX_HEIGHT: f32 = 200.0;
    pub const UPDATE_OUTPUT_PAD_Y: f32 = 10.0;
    pub const UPDATE_OUTPUT_PAD_X: f32 = 12.0;
    pub const STEP_DOT: f32 = 20.0;
}

/// Version-row grid track behavior at rest and under the 460px container query.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VersionRowGrid {
    pub narrow: bool,
    pub main_column: u8,
    pub main_row: u8,
    pub date_column: u8,
    pub date_row: u8,
    pub action_column: u8,
    pub action_row_start: u8,
    pub action_row_span: u8,
    pub gap_x: f32,
    pub gap_y: f32,
}

pub fn version_row_grid(container_width: f32) -> VersionRowGrid {
    let narrow = container_width <= versions::NARROW_CONTAINER;
    VersionRowGrid {
        narrow,
        main_column: 1,
        main_row: 1,
        date_column: if narrow { 1 } else { 2 },
        date_row: if narrow { 2 } else { 1 },
        action_column: if narrow { 2 } else { 3 },
        action_row_start: 1,
        action_row_span: if narrow { 2 } else { 1 },
        gap_x: if narrow {
            versions::NARROW_ROW_GAP_X
        } else {
            versions::ROW_GAP
        },
        gap_y: if narrow {
            versions::NARROW_ROW_GAP_Y
        } else {
            versions::ROW_GAP
        },
    }
}

/// Header responsive facts encoded by the two page-bar container queries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeaderResponsive {
    pub narrow: bool,
    pub hide_toolbar_labels: bool,
    pub square_icon_actions: bool,
    pub shrink_tabs: bool,
}

pub fn header_responsive(width: f32) -> HeaderResponsive {
    HeaderResponsive {
        narrow: width < page::NARROW_CONTAINER,
        hide_toolbar_labels: width < page::NARROW_CONTAINER,
        square_icon_actions: width < page::NARROW_CONTAINER,
        shrink_tabs: width < page::TAB_COLLAPSE_CONTAINER,
    }
}

/// Whether coarse-pointer input receives the iOS anti-zoom 16px floor.
pub fn coarse_text_size(pointer_coarse: bool, normal: f32) -> f32 {
    if pointer_coarse {
        normal.max(16.0)
    } else {
        normal
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn complete_source_is_embedded() {
        assert!(SOURCE_CSS.contains(".page {"));
        assert!(SOURCE_CSS.contains("@position-try --dsh-registry-viewport"));
        assert_eq!(SOURCE_CSS.len(), 50_273);
    }

    #[test]
    fn flattened_rules_cover_media_and_top_level() {
        assert!(rules().len() >= 319);
        assert_eq!(declaration(".pageTitle", "font-size"), Some("20px"));
        assert_eq!(declaration_px(".cardIcon", "width"), None); // authored through a custom property
        assert!(rules_for_class("cardLink").any(|rule| rule.condition.contains("hover: hover")));
    }

    #[test]
    fn page_inset_matches_clamp_and_mobile_override() {
        assert_eq!(page_inline_inset(500.0), 20.0);
        assert_eq!(page_inline_inset(800.0), 32.0);
        assert_eq!(page_inline_inset(2000.0), 48.0);
        assert_eq!(page_inline_inset(4000.0), 48.0);
    }

    #[test]
    fn responsive_queries_match_breakpoints() {
        assert!(header_responsive(599.0).hide_toolbar_labels);
        assert!(!header_responsive(600.0).hide_toolbar_labels);
        assert!(header_responsive(371.0).shrink_tabs);
        assert!(version_row_grid(460.0).narrow);
        assert!(!version_row_grid(461.0).narrow);
    }
}
