//! Pixel geometry owned by `TaskMenu.module.css` and the catalog-action card.
//!
//! GPUI has no CSS custom-property cascade, so integration and render adapters
//! use these constants rather than restating literals. Values are the resolved
//! pixel parts of the oracle stylesheet; color, radius, elevation and backdrop
//! remain theme tokens.

/// Shared compact menu card (`TaskMenu.module.css .list`).
pub mod task_menu {
    /// Outer minimum width before the viewport clamp (`min(144px, 100vw - 24px)`).
    pub const MIN_WIDTH: f32 = 144.;
    /// Outer maximum width before the viewport clamp (`min(360px, 100vw - 24px)`).
    pub const MAX_WIDTH: f32 = 360.;
    /// Card padding.
    pub const PADDING: f32 = 4.;
    /// Gap beneath the trigger.
    pub const TRIGGER_GAP: f32 = 4.;
    /// Window inset reserved by every placement fallback.
    pub const WINDOW_INSET: f32 = 12.;
    /// Optional header padding.
    pub const HEADER_PADDING: f32 = 5.;
    /// Item minimum height.
    pub const ITEM_MIN_HEIGHT: f32 = 34.;
    /// Item horizontal padding.
    pub const ITEM_X_PADDING: f32 = 8.;
    /// Item vertical padding.
    pub const ITEM_Y_PADDING: f32 = 6.;
    /// Icon-to-label gap.
    pub const ITEM_GAP: f32 = 6.;
    /// Menu item font size.
    pub const ITEM_FONT_SIZE: f32 = 13.;
    /// Menu item line height.
    pub const ITEM_LINE_HEIGHT: f32 = 20.;
    /// Item icon square.
    pub const ITEM_ICON: f32 = 14.;
    /// Section-label font size.
    pub const LABEL_FONT_SIZE: f32 = 11.;
    /// Section-label line height.
    pub const LABEL_LINE_HEIGHT: f32 = 15.;
    /// Section-label horizontal padding.
    pub const LABEL_X_PADDING: f32 = 8.;
    /// Section-label vertical padding.
    pub const LABEL_Y_PADDING: f32 = 6.;
    /// Hairline separator height.
    pub const SEPARATOR_HEIGHT: f32 = 0.5;
    /// Separator vertical margin.
    pub const SEPARATOR_Y_MARGIN: f32 = 3.;
    /// Separator horizontal margin.
    pub const SEPARATOR_X_MARGIN: f32 = 2.;
}

/// Session catalog card (`ScheduleCatalogAction.module.css`).
pub mod catalog_menu {
    /// Icon-only trigger square.
    pub const TRIGGER_SIZE: f32 = 28.;
    /// Horizontal separation from the preceding header utility.
    pub const TRIGGER_LEFT_MARGIN: f32 = 4.;
    /// Gap beneath the trigger.
    pub const TRIGGER_GAP: f32 = 5.;
    /// Card width and maximum width before the viewport clamp.
    pub const WIDTH: f32 = 336.;
    /// Card maximum height before the viewport calculation.
    pub const MAX_HEIGHT: f32 = 420.;
    /// Card padding.
    pub const PADDING: f32 = 3.;
    /// Gap between rows.
    pub const ROW_GAP: f32 = 1.;
    /// Card radius.
    pub const RADIUS: f32 = 16.;
    /// Minimum row height.
    pub const ROW_MIN_HEIGHT: f32 = 48.;
    /// Row horizontal padding.
    pub const ROW_X_PADDING: f32 = 12.;
    /// Row vertical padding.
    pub const ROW_Y_PADDING: f32 = 10.;
    /// Row radius.
    pub const ROW_RADIUS: f32 = 10.;
    /// Gap between row body and delete control.
    pub const ROW_GAP_X: f32 = 2.;
    /// Title font size.
    pub const TITLE_FONT_SIZE: f32 = 13.;
    /// Title line height.
    pub const TITLE_LINE_HEIGHT: f32 = 18.;
    /// Metadata font size.
    pub const METADATA_FONT_SIZE: f32 = 10.;
    /// Metadata line height.
    pub const METADATA_LINE_HEIGHT: f32 = 15.;
    /// Vertical gap inside the row body.
    pub const BODY_GAP: f32 = 3.;
    /// Delete hit target square.
    pub const DELETE_SIZE: f32 = 20.;
    /// Delete control radius.
    pub const DELETE_RADIUS: f32 = 6.;
    /// Window inset reserved by every position fallback.
    pub const WINDOW_INSET: f32 = 16.;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn css_literals_are_pinned() {
        assert_eq!(task_menu::ITEM_MIN_HEIGHT, 34.);
        assert_eq!(task_menu::SEPARATOR_HEIGHT, 0.5);
        assert_eq!(catalog_menu::WIDTH, 336.);
        assert_eq!(catalog_menu::ROW_MIN_HEIGHT, 48.);
        assert_eq!(catalog_menu::DELETE_SIZE, 20.);
    }
}
