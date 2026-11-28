//! Executable stylesheet contracts for the Conversation skeleton, context meter,
//! queue dock, and todo panel.
//!
//! The web oracle expresses these values in CSS custom properties and rules. In
//! the native rewrite they are typed constants/functions so GPUI renderers and
//! integration tests share one source of truth.

/// `--dsh-composer-*` fallback geometry used by the docked composer.
pub mod composer {
    /// Main composer card width is content width + 32px.
    pub const CARD_EXTRA_WIDTH: f32 = 32.0;
    pub const EMBEDDED_CARD_MAX_WIDTH: f32 = 912.0;
    pub const MAIN_SIDE_CLEARANCE: f32 = 16.0;
    pub const EMBEDDED_SIDE_CLEARANCE: f32 = 8.0;
    /// Compatibility alias for the main occurrence.
    pub const SIDE_CLEARANCE: f32 = MAIN_SIDE_CLEARANCE;
    pub const DOCK_INSET: f32 = 8.0;
    pub const STACK_GAP: f32 = 6.0;

    pub const fn card_max_width(content_width: f32) -> f32 {
        content_width + CARD_EXTRA_WIDTH
    }

    pub fn embedded_card_max_width(container_width: f32) -> f32 {
        (container_width - 16.0)
            .min(EMBEDDED_CARD_MAX_WIDTH)
            .max(0.0)
    }
}

/// `ContextMeter.module.css`.
pub mod context_meter {
    pub const TRIGGER_GAP: f32 = 6.0;
    pub const TRIGGER_PADDING_X: f32 = 8.0;
    pub const TRIGGER_PADDING_Y: f32 = 1.0;
    pub const TRIGGER_FONT_SIZE: f32 = 12.0;
    pub const TRIGGER_LINE_HEIGHT: f32 = 20.0;
    pub const RING_EDGE: f32 = 14.0;
    pub const RING_RADIUS: f32 = 5.5;
    pub const RING_STROKE: f32 = 2.0;
    pub const PANEL_WIDTH: f32 = 264.0;
    pub const PANEL_VIEWPORT_MARGIN: f32 = 12.0;
    pub const PANEL_PADDING: f32 = 12.0;
    pub const PANEL_RADIUS: f32 = 16.0;
    pub const PANEL_FONT_SIZE: f32 = 12.0;
    pub const PANEL_LINE_HEIGHT: f32 = 20.0;
    pub const HEADER_GAP: f32 = 6.0;
    pub const BAR_MARGIN_TOP: f32 = 10.0;
    pub const BAR_MARGIN_BOTTOM: f32 = 12.0;
    pub const BAR_HEIGHT: f32 = 4.0;
    pub const BAR_GAP: f32 = 1.0;
    pub const SEGMENT_MIN_WIDTH: f32 = 2.0;
    pub const SWATCH_EDGE: f32 = 8.0;
    pub const SWATCH_RADIUS: f32 = 2.0;
    pub const ROW_GAP: f32 = 12.0;
    pub const ROW_PADDING_Y: f32 = 2.0;
}

/// `HeroShell.module.css` and the hero-owned rules in `ConversationRoot.module.css`.
pub mod hero {
    pub const PAGE_PADDING_X: f32 = 24.0;
    pub const STACK_GAP: f32 = 12.0;
    pub const HEADLINE_GAP: f32 = 10.0;
    pub const FISH_WIDTH: f32 = 34.0;
    pub const TITLE_FONT_SIZE: f32 = 26.0;
    pub const TITLE_LINE_HEIGHT: f32 = 32.0;
    pub const TITLE_WEIGHT: f32 = 500.0;
    pub const BADGE_FONT_SIZE: f32 = 12.0;
    pub const BADGE_LINE_HEIGHT: f32 = 18.0;
    pub const BADGE_PADDING_X: f32 = 7.0;
    pub const BADGE_RADIUS: f32 = 999.0;
    pub const WORKSPACE_ROW_GAP: f32 = 0.0;
    pub const WORKSPACE_ROW_MARGIN_TOP: f32 = 0.0;
    pub const WORKSPACE_ROW_PADDING_LEFT: f32 = 8.0;
    pub const WORKSPACE_ROW_PADDING_RIGHT: f32 = 0.0;
    pub const COMPOSER_HERO_GAP: f32 = 8.0;
    pub const COMPOSER_HERO_PADDING_BOTTOM: f32 = 32.0;
    pub const CHIP_HEIGHT: f32 = 28.0;
    pub const CHIP_GAP: f32 = 4.0;
    pub const CHIP_PADDING_X: f32 = 8.0;
}

/// Conversation root geometry relevant to this unit.
pub mod conversation_root {
    pub const HEADER_HEIGHT: f32 = 44.0;
    pub const TITLE_ROW_HEIGHT: f32 = 40.0;
    pub const TABS_HEIGHT: f32 = 36.0;
    pub const TAB_LABEL_MAX_WIDTH: f32 = 88.0;
    pub const WIDTH_HANDLE_EDGE: f32 = 88.0;
    pub const WIDTH_HANDLE_WIDTH: f32 = 12.0;
    pub const WIDTH_HANDLE_HIT_WIDTH: f32 = 20.0;
    pub const SCROLLBAR_WIDTH: f32 = 8.0;
    pub const COMPOSER_FADE_BAND: f32 = 36.0;
}

/// `QueueDock.module.css`.
pub mod queue_dock {
    pub const PANEL_PADDING_Y: f32 = 2.0;
    pub const PANEL_TOP_RADIUS: f32 = 16.0;
    pub const CONTROL_RADIUS_MD: f32 = 12.0;
    pub const CONTROL_RADIUS_SM: f32 = 8.0;
    pub const CONTROL_RADIUS_XS: f32 = 4.0;
    pub const CONTROL_RADIUS_MD: f32 = 12.0;
    pub const CONTROL_RADIUS_SM: f32 = 8.0;
    pub const CONTROL_RADIUS_XS: f32 = 4.0;
    pub const HEADER_HEIGHT: f32 = 36.0;
    pub const HEADER_GAP: f32 = 10.0;
    pub const HEADER_PADDING_X: f32 = 12.0;
    pub const HEADER_PADDING_Y: f32 = 4.0;
    pub const COUNT_FONT_SIZE: f32 = 13.0;
    pub const COUNT_LINE_HEIGHT: f32 = 24.0;
    pub const CHEVRON_EDGE: f32 = 14.0;
    pub const LIST_MAX_HEIGHT: f32 = 180.0;
    pub const ROW_MIN_HEIGHT: f32 = 36.0;
    pub const ROW_GAP: f32 = 10.0;
    pub const ROW_PADDING_LEFT: f32 = 12.0;
    pub const ROW_PADDING_RIGHT: f32 = 5.0;
    pub const ROW_PADDING_Y: f32 = 4.0;
    pub const ATTACHMENTS_GAP: f32 = 4.0;
    pub const ATTACHMENTS_MAX_WIDTH_RATIO: f32 = 0.55;
    pub const FILE_HEIGHT: f32 = 24.0;
    pub const FILE_MIN_WIDTH: f32 = 74.0;
    pub const FILE_MAX_WIDTH: f32 = 180.0;
    pub const FILE_ICON_EDGE: f32 = 16.0;
    pub const FILE_SIZE_FONT_SIZE: f32 = 10.0;
    pub const THUMB_EDGE: f32 = 24.0;
    pub const ACTIONS_GAP: f32 = 8.0;
    pub const ACTION_EDGE: f32 = 28.0;

    /// The dock width subtracts two side clearances and two dock insets, then
    /// clamps to the composer card minus the same two insets.
    pub fn width_with_card(container_width: f32, card_max_width: f32, side_clearance: f32) -> f32 {
        let available = container_width - 2.0 * side_clearance - 2.0 * super::composer::DOCK_INSET;
        let card = card_max_width - 2.0 * super::composer::DOCK_INSET;
        available.min(card).max(0.0)
    }

    /// Main-occurrence dock width.
    pub fn width(container_width: f32, card_max_width: f32) -> f32 {
        width_with_card(
            container_width,
            card_max_width,
            super::composer::MAIN_SIDE_CLEARANCE,
        )
    }

    /// Negative bottom margin tucks the square-bottom panel 3px under the input card.
    pub const fn bottom_margin() -> f32 {
        -super::composer::STACK_GAP - 3.0
    }
}

/// `TodoPanel.module.css`.
pub mod todo_panel {
    pub const BODY_GAP: f32 = 8.0;
    pub const BODY_PADDING_X: f32 = 12.0;
    pub const BODY_PADDING_Y: f32 = 6.0;
    pub const HEADER_GAP: f32 = 10.0;
    pub const LEAD_EDGE: f32 = 16.0;
    pub const TITLE_FONT_SIZE: f32 = 13.0;
    pub const TITLE_LINE_HEIGHT: f32 = 24.0;
    pub const PROGRESS_FONT_SIZE: f32 = 13.0;
    pub const PROGRESS_LINE_HEIGHT: f32 = 20.0;
    pub const LIST_GAP: f32 = 8.0;
    pub const LIST_MAX_HEIGHT: f32 = 180.0;
    pub const ITEM_GAP: f32 = 10.0;
    pub const ITEM_FONT_SIZE: f32 = 13.0;
    pub const ITEM_LINE_HEIGHT: f32 = 20.0;
    pub const GLYPH_EDGE: f32 = 16.0;
    pub const ROOT_RADIUS: f32 = 16.0;
    pub const ROOT_RADIUS: f32 = 16.0;

    /// TodoPanel subtracts two side clearances and four dock insets, then
    /// clamps to the composer card minus four insets.
    pub fn width_with_card(container_width: f32, card_max_width: f32, side_clearance: f32) -> f32 {
        let available = container_width - 2.0 * side_clearance - 4.0 * super::composer::DOCK_INSET;
        let card = card_max_width - 4.0 * super::composer::DOCK_INSET;
        available.min(card).max(0.0)
    }

    /// Main-occurrence TodoPanel width.
    pub fn width(container_width: f32, card_max_width: f32) -> f32 {
        width_with_card(
            container_width,
            card_max_width,
            super::composer::MAIN_SIDE_CLEARANCE,
        )
    }
}
