//! Native geometry contract transcribed from `TaskMenu.module.css`.
//!
//! The stylesheet does not exist at runtime in the native rewrite; these
//! values are its executable representation. The schedule-local copy diverges
//! from the shared ui-primitives `Menu.module.css` only where the comments
//! say so — the separator's 2px horizontal margin is the visible difference.

/// Dropdown card vertical/horizontal padding (`padding: 4px`).
pub const CARD_PADDING: f32 = 4.0;
/// Non-portal z-index (`z-index: 100`).
pub const CARD_Z_INDEX: u32 = 100;
/// Portal z-index (`z-index: 1100`).
pub const PORTAL_Z_INDEX: u32 = 1100;
/// Gap between the anchor's bottom and the card's top (`top: calc(100% + 4px)`).
pub const ANCHOR_GAP: f32 = 4.0;
/// Viewport margin every portal placement reserves (`12px` insets).
pub const VIEWPORT_MARGIN: f32 = 12.0;
/// Card minimum width (`min-width: min(144px, 100vw - 24px)`).
pub const MIN_WIDTH: f32 = 144.0;
/// Card maximum width (`max-width: min(360px, 100vw - 24px)`).
pub const MAX_WIDTH: f32 = 360.0;
/// Total viewport horizontal margin behind the width bounds (`100vw - 24px`).
pub const WIDTH_VIEWPORT_MARGIN: f32 = 24.0;
/// Menu cell minimum height (`min-height: 34px`).
pub const ROW_MIN_HEIGHT: f32 = 34.0;
/// Row horizontal padding (`padding: 6px 8px`).
pub const ITEM_PADDING_X: f32 = 8.0;
/// Row vertical padding.
pub const ITEM_PADDING_Y: f32 = 6.0;
/// Row content gap (`gap: 6px`).
pub const ITEM_GAP: f32 = 6.0;
/// Leading icon and trailing check box (`width/height: 14px`).
pub const ICON_SIZE: f32 = 14.0;
/// Row font size (`font-size: 13px`).
pub const FONT_SIZE: f32 = 13.0;
/// Row line height (`line-height: 20px`).
pub const LINE_HEIGHT: f32 = 20.0;
/// Heading row font size (`font-size: 11px`).
pub const LABEL_FONT_SIZE: f32 = 11.0;
/// Heading row line height (`line-height: 15px`).
pub const LABEL_LINE_HEIGHT: f32 = 15.0;
/// Disabled row opacity (`opacity: 0.4`).
pub const DISABLED_OPACITY: f32 = 0.4;
/// Header padding (`padding: 5px`).
pub const HEADER_PADDING: f32 = 5.0;
/// Header bottom hairline (`border-bottom: 0.5px solid`).
pub const HEADER_BORDER_WIDTH: f32 = 0.5;
/// Separator hairline height (`height: 0.5px`).
pub const SEPARATOR_HEIGHT: f32 = 0.5;
/// Separator vertical margin (`margin: 3px 2px`).
pub const SEPARATOR_MARGIN_Y: f32 = 3.0;
/// Separator horizontal margin — the schedule copy's 2px, not the shared 8px.
pub const SEPARATOR_MARGIN_X: f32 = 2.0;

/// Card width lower/upper bounds after the viewport's 24px total margin
/// (`min(144px, calc(100vw - 24px))` / `min(360px, …)`).
pub fn width_bounds(viewport_width: f32) -> (f32, f32) {
    (
        MIN_WIDTH
            .min(viewport_width - WIDTH_VIEWPORT_MARGIN)
            .max(0.0),
        MAX_WIDTH
            .min(viewport_width - WIDTH_VIEWPORT_MARGIN)
            .max(0.0),
    )
}

/// Scrollable card maximum height
/// (`max-height: calc(100dvh - 12px - max(12px, var(--dsh-frame-overlay-top, 12px)))`).
pub fn scrollable_max_height(viewport_height: f32, frame_overlay_top: f32) -> f32 {
    viewport_height - VIEWPORT_MARGIN - VIEWPORT_MARGIN.max(frame_overlay_top)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_bounds_follow_viewport() {
        assert_eq!(width_bounds(1920.0), (144.0, 360.0));
        // Narrow viewports squeeze the card to the window minus its margin.
        assert_eq!(width_bounds(100.0), (76.0, 76.0));
    }

    #[test]
    fn scrollable_height_reserves_frame_overlay() {
        assert_eq!(scrollable_max_height(800.0, 12.0), 776.0);
        assert_eq!(scrollable_max_height(800.0, 40.0), 748.0);
        assert_eq!(scrollable_max_height(800.0, 0.0), 776.0);
    }
}
