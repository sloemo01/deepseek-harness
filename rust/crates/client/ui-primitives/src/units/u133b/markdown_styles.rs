//! Executable representation of `markdown/MarkdownText.module.css`.
//!
//! CSS custom properties and selector state do not exist in GPUI. This module
//! keeps every rhythm, hit-area inset, table measurement, compact-mode delta,
//! and token binding in typed constants so the render owner (`u133c`) can apply
//! the same visual contract without a browser stylesheet.

use dsh_ui_prelude::{gpui::Rgba, theme::Palette};

/// Base document rhythm.
pub mod markdown {
    pub const H1_MARGIN_TOP: f32 = 32.0;
    pub const H1_MARGIN_BOTTOM: f32 = 16.0;
    pub const H2_MARGIN_TOP: f32 = 32.0;
    pub const H2_MARGIN_BOTTOM: f32 = 16.0;
    pub const H3_MARGIN_TOP: f32 = 32.0;
    pub const H3_MARGIN_BOTTOM: f32 = 16.0;
    pub const H4_MARGIN_Y: f32 = 16.0;
    pub const H5_H6_MARGIN_Y: f32 = 16.0;
    pub const HEADING_LIST_GAP: f32 = 8.0;
    pub const PARAGRAPH_MARGIN_Y: f32 = 16.0;
    pub const LIST_MARGIN_Y: f32 = 16.0;
    pub const LIST_PADDING_LEFT: f32 = 18.0;
    pub const LIST_ITEM_GAP: f32 = 6.0;
    pub const NESTED_LIST_MARGIN_TOP: f32 = 4.0;
    pub const LIST_ITEM_PARAGRAPH_MARGIN_Y: f32 = 8.0;
    pub const RULE_HEIGHT: f32 = 0.5;
    pub const RULE_MARGIN_Y: f32 = 32.0;
    pub const BLOCKQUOTE_BORDER_WIDTH: f32 = 2.0;
    pub const BLOCKQUOTE_MARGIN_TOP: f32 = 16.0;
    pub const BLOCKQUOTE_PADDING_LEFT: f32 = 14.0;
    pub const PRE_MARGIN_Y: f32 = 16.0;
    pub const INLINE_CODE_PADDING_X: f32 = 5.0;
    pub const INLINE_CODE_BORDER_WIDTH: f32 = 0.5;
    pub const INLINE_CODE_FONT_SCALE: f32 = 0.875;
    pub const CHECKBOX_MARGIN_RIGHT: f32 = 8.0;
    pub const LINK_HIT_PADDING_X: f32 = 3.0;
    pub const LINK_HIT_PADDING_Y: f32 = 2.0;
    pub const LINK_UNDERLINE_OFFSET: f32 = 3.0;
    pub const LINK_ICON_SIZE_EM: f32 = 1.1;
    pub const LINK_ICON_MARGIN_START_EM: f32 = 0.25;
    pub const LINK_ICON_MARGIN_END_EM: f32 = 0.125;
    pub const MARKER_LINE_HEIGHT: f32 = 24.0;
    pub const IMAGE_BORDER_RADIUS_TOKEN: &str = "md";
    pub const FENCE_SEAT_MARGIN_Y: f32 = 16.0;
    pub const FENCE_SEAT_FOLLOWING_MARGIN_BOTTOM: f32 = 11.0;
}

/// Wide/fill table geometry and scrollbar behavior.
pub mod table {
    pub const CELL_PADDING_Y: f32 = 10.0;
    pub const CELL_PADDING_X: f32 = 16.0;
    pub const COMPACT_CELL_PADDING_Y: f32 = 4.0;
    pub const COMPACT_CELL_PADDING_X: f32 = 8.0;
    pub const HEADER_BORDER_WIDTH: f32 = 0.5;
    pub const CELL_BORDER_WIDTH: f32 = 0.5;
    pub const CELL_MAX_WIDTH: f32 = 320.0;
    pub const CELL_MAX_WIDTH_VW: f32 = 30.0;
    pub const CELL_MIN_WIDTH: f32 = 100.0;
    pub const TABLE_CODE_FONT_SIZE: f32 = 11.0;
    pub const SCROLLBAR_RESTING_PADDING: f32 = 5.0;
    pub const FOCUS_RING_WIDTH: f32 = 2.0;

    /// `max-width: min(30vw, 320px)`.
    pub fn cell_max_width(viewport_width: f32) -> f32 {
        CELL_MAX_WIDTH.min(viewport_width * CELL_MAX_WIDTH_VW / 100.0)
    }

    /// The stylesheet switches tables below four columns (or inside blockquotes)
    /// to width:100%; four or more columns keep natural width and scroll.
    pub fn fills_container(column_count: usize, inside_blockquote: bool) -> bool {
        inside_blockquote || column_count < 4
    }
}

/// Compact markdown overrides.
pub mod compact {
    pub const FONT_SIZE: f32 = 13.0;
    pub const LINE_HEIGHT: f32 = 20.0;
    pub const HEADING_MARGIN_TOP: f32 = 8.0;
    pub const HEADING_MARGIN_BOTTOM: f32 = 4.0;
    pub const BLOCK_MARGIN_Y: f32 = 4.0;
    pub const LIST_ITEM_GAP: f32 = 2.0;
    pub const BLOCKQUOTE_PADDING_LEFT: f32 = 8.0;
    pub const RULE_MARGIN_Y: f32 = 8.0;
    pub const INLINE_CODE_PADDING_X: f32 = 3.0;
    pub const KATEX_DESCENDER_PADDING_BOTTOM: f32 = 1.0;
    pub const FENCE_SEAT_MARGIN_Y: f32 = 4.0;
}

/// Image preview and inline file-link geometry.
pub mod media {
    pub const IMAGE_BUTTON_MAX_WIDTH: f32 = 640.0;
    pub const IMAGE_BUTTON_MAX_HEIGHT: f32 = 360.0;
    pub const IMAGE_BUTTON_FOCUS_OUTLINE_OFFSET: f32 = 3.0;
    pub const PREVIEW_NAME_MARGIN_TOP: f32 = 8.0;
    pub const PREVIEW_NAME_FONT_SIZE: f32 = 12.0;
    pub const PREVIEW_NAME_LINE_HEIGHT: f32 = 18.0;
}

/// Colors bound by the markdown stylesheet to design-platform aliases.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MarkdownColors {
    pub text: Rgba,
    pub link: Rgba,
    pub secondary: Rgba,
    pub tertiary: Rgba,
    pub caption: Rgba,
    pub rule_border: Rgba,
    pub blockquote_border: Rgba,
    pub inline_code_background: Rgba,
    pub inline_code_border: Rgba,
    pub table_header_border: Rgba,
    pub table_cell_border: Rgba,
    pub image_background: Rgba,
    pub focus_ring: Rgba,
}

impl MarkdownColors {
    pub fn from_palette(p: &Palette) -> Self {
        Self {
            text: p.alias_label_primary,
            link: p.alias_link,
            secondary: p.alias_label_secondary,
            tertiary: p.alias_label_tertiary,
            caption: p.alias_label_caption,
            rule_border: p.alias_border_l2,
            blockquote_border: p.alias_label_caption,
            inline_code_background: p.alias_markdown_inline_code,
            inline_code_border: p.alias_border_l1,
            table_header_border: p.alias_border_l3,
            table_cell_border: p.alias_border_l2,
            image_background: p.alias_bg_base,
            focus_ring: p.alias_state_business_primary,
        }
    }
}

/// Syntax token RGBs behind the shiki CSS variables (`ui-theme/styles/shiki.css`).
/// The highlighter keeps CSS-variable strings in its style contract; renderers use
/// these values when painting native text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShikiPalette {
    pub constant: Rgba,
    pub string: Rgba,
    pub comment: Rgba,
    pub keyword: Rgba,
    pub parameter: Rgba,
    pub function: Rgba,
    pub string_expression: Rgba,
    pub punctuation: Rgba,
    pub link: Rgba,
}

const fn hex(r: u8, g: u8, b: u8) -> Rgba {
    Rgba {
        r: r as f32 / 255.0,
        g: g as f32 / 255.0,
        b: b as f32 / 255.0,
        a: 1.0,
    }
}

pub const SHIKI_LIGHT: ShikiPalette = ShikiPalette {
    constant: hex(0x1c, 0x7e, 0xd6),
    string: hex(0x2f, 0x9e, 0x44),
    comment: hex(0x86, 0x8e, 0x96),
    keyword: hex(0xd6, 0x33, 0x6c),
    parameter: hex(0xe8, 0x59, 0x0c),
    function: hex(0x67, 0x41, 0xd9),
    string_expression: hex(0x2b, 0x8a, 0x3e),
    punctuation: hex(0x49, 0x50, 0x57),
    link: hex(0x19, 0x71, 0xc2),
};

pub const SHIKI_DARK: ShikiPalette = ShikiPalette {
    constant: hex(0x4d, 0xab, 0xf7),
    string: hex(0x69, 0xdb, 0x7c),
    comment: hex(0xad, 0xb5, 0xbd),
    keyword: hex(0xfa, 0xa2, 0xc1),
    parameter: hex(0xff, 0xa9, 0x4d),
    function: hex(0xb1, 0x97, 0xfc),
    string_expression: hex(0x8c, 0xe9, 0x9a),
    punctuation: hex(0xce, 0xd4, 0xda),
    link: hex(0x74, 0xc0, 0xfc),
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_width_rule_matches_stylesheet() {
        assert_eq!(cell_max_width(1_000.0), 300.0);
        assert_eq!(cell_max_width(2_000.0), 320.0);
        assert!(fills_container(3, false));
        assert!(fills_container(8, true));
        assert!(!fills_container(4, false));
    }

    #[test]
    fn shiki_hexes_match_theme_sheet() {
        assert_eq!(SHIKI_LIGHT.keyword.r, 0xd6 as f32 / 255.0);
        assert_eq!(SHIKI_DARK.string_expression.g, 0xe9 as f32 / 255.0);
    }
}
