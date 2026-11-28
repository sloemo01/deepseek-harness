//! Executable geometry/token contracts for the stylesheets owned by this unit.
//!
//! CSS Modules do not exist in the native product. These constants and small
//! calculations preserve the externally visible measurements, z-order, timing,
//! and token bindings of the oracle sheets so render adapters cannot invent
//! their own values.

/// `ConnectionIndicator.module.css`.
pub mod connection_indicator {
    pub const HEIGHT: f32 = 28.0;
    pub const ICON_BOX: f32 = 14.0;
    pub const GAP: f32 = 4.0;
    pub const PADDING_X: f32 = 8.0;
    pub const FONT_SIZE: f32 = 12.0;
    pub const FONT_WEIGHT: f32 = 500.0;
    pub const LINE_HEIGHT: f32 = 18.0;
    pub const BORDER_WIDTH: f32 = 1.0;
    pub const ENTER_MS: u64 = 150;
    pub const LEAVE_MS: u64 = 150;
    pub const COLOR_TRANSITION_MS: u64 = 160;
    pub const DOTS_CYCLE_MS: u64 = 1500;
    pub const SECOND_DOT_REVEAL_PERCENT: f32 = 33.33;
    pub const THIRD_DOT_REVEAL_PERCENT: f32 = 66.66;

    /// Visible ellipsis dots at fractional time in the 1.5s stepped cycle.
    pub fn dots(elapsed_ms: u64) -> &'static str {
        match elapsed_ms % DOTS_CYCLE_MS {
            0..=499 => ".",
            500..=999 => "..",
            _ => "...",
        }
    }
}

/// `DisclosureRow.module.css`.
pub mod disclosure_row {
    pub const BASE_ROW_HEIGHT: f32 = 24.0;
    pub const BASE_LEADING_BOX: f32 = 16.0;
    pub const BASE_GLYPH: f32 = 14.0;
    pub const LEADING_MARGIN_RIGHT: f32 = 6.0;
    pub const ACCESSORY_GAP: f32 = 8.0;
    pub const BASE_TITLE_SIZE: f32 = 13.0;
    pub const BASE_LINE_HEIGHT: f32 = 24.0;
    pub const HOVER_TRANSITION_MS: u64 = 100;

    pub const fn row_height(content_font_delta: f32) -> f32 {
        BASE_ROW_HEIGHT + content_font_delta
    }

    pub const fn leading_box(content_font_delta: f32) -> f32 {
        BASE_LEADING_BOX + content_font_delta
    }

    pub const fn glyph_size(content_font_delta: f32) -> f32 {
        BASE_GLYPH + content_font_delta
    }

    pub const fn line_height(content_font_delta: f32) -> f32 {
        BASE_LINE_HEIGHT + content_font_delta
    }
}

/// `HoverCard.module.css` measurements not already owned by the hover geometry.
pub mod hover_card {
    pub const Z_INDEX: u32 = 100;
    pub const COMPACT_WIDTH: f32 = 244.0;
    pub const COMPACT_PADDING_Y: f32 = 12.0;
    pub const COMPACT_PADDING_X: f32 = 16.0;
    pub const MEDIA_PADDING: f32 = 8.0;
    pub const COPY_FONT_SIZE: f32 = 14.0;
    pub const COPY_LINE_HEIGHT: f32 = 20.0;
    pub const VIEWPORT_EDGE: f32 = 8.0;
}

/// `Modal.module.css`.
pub mod modal {
    pub const Z_INDEX: u32 = 1000;
    pub const VIEWPORT_AIR: f32 = 24.0;
    pub const DIALOG_WIDTH: f32 = 380.0;
    pub const DIALOG_GAP: f32 = 20.0;
    pub const DIALOG_PADDING_BOTTOM: f32 = 24.0;
    pub const CONTENT_PADDING_X: f32 = 24.0;
    pub const HEADER_PADDING_TOP: f32 = 22.0;
    pub const HEADER_PADDING_BOTTOM: f32 = 12.0;
    pub const HEADER_GAP: f32 = 8.0;
    pub const TITLE_SIZE: f32 = 16.0;
    pub const TITLE_LINE_HEIGHT: f32 = 24.0;
    pub const DESCRIPTION_SIZE: f32 = 14.0;
    pub const DESCRIPTION_LINE_HEIGHT: f32 = 22.0;
    pub const BODY_MARGIN_TOP: f32 = 20.0;
    pub const HEADER_BODY_MARGIN_TOP: f32 = 8.0;
    pub const FOOTER_GAP: f32 = 8.0;
    pub const CLOSE_SIZE: f32 = 28.0;
    pub const WARNING_ICON_TOP: f32 = 3.0;
    pub const WARNING_TITLE_GAP: f32 = 8.0;

    /// Vertical root padding: `max(24px, frame overlay top)`.
    pub fn vertical_padding(frame_overlay_top: f32) -> f32 {
        VIEWPORT_AIR.max(frame_overlay_top)
    }
}

/// `QuotePreview.module.css`.
pub mod quote_preview {
    pub const MAX_WIDTH: f32 = 300.0;
    pub const MAX_WIDTH_PERCENT: f32 = 80.0;
    pub const GAP: f32 = 4.0;
    pub const MARK_BOX: f32 = 16.0;
    pub const POPOVER_PADDING_Y: f32 = 8.0;
    pub const POPOVER_PADDING_X: f32 = 10.0;
    pub const SUMMARY_GAP: f32 = 4.0;
    pub const FONT_SIZE: f32 = 14.0;
    pub const LINE_HEIGHT: f32 = 20.0;
    pub const CLOSE_SIZE: f32 = 12.0;
    pub const SWAP_MS: u64 = 120;
}

/// `SearchBlock.module.css` constants supplementing the implemented card.
pub mod search_block {
    pub const MARGIN_Y: f32 = 16.0;
    pub const LINE_HEIGHT: f32 = 22.0;
    pub const HEADER_GAP: f32 = 12.0;
    pub const HEADER_PADDING_X: f32 = 14.0;
    pub const HEADER_PADDING_Y: f32 = 9.0;
    pub const BODY_PADDING_TOP: f32 = 8.0;
    pub const BODY_PADDING_RIGHT: f32 = 14.0;
    pub const BODY_PADDING_BOTTOM: f32 = 12.0;
    pub const ROW_PADDING_LEFT: f32 = 14.0;
    pub const FILE_GAP: f32 = 8.0;
    pub const EMPTY_PADDING_X: f32 = 14.0;
    pub const EMPTY_PADDING_Y: f32 = 12.0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn css_arithmetic_matches_the_oracle() {
        assert_eq!(connection_indicator::dots(0), ".");
        assert_eq!(connection_indicator::dots(500), "..");
        assert_eq!(connection_indicator::dots(1000), "...");
        assert_eq!(disclosure_row::row_height(2.0), 26.0);
        assert_eq!(modal::vertical_padding(52.0), 52.0);
        assert_eq!(modal::vertical_padding(0.0), 24.0);
    }
}
