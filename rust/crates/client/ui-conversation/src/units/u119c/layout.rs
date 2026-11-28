//! Platform-neutral geometry and state semantics of `ConversationRoot.module.css`.
//!
//! GPUI has no CSS custom-property cascade, so the custom-property calculation is
//! represented explicitly here. Render adapters consume these resolved values;
//! independent width handles, hero/docked/embedded presentation, and sticky
//! composer geometry remain testable without a window.

/// Body presentation selected by the conversation owner.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConversationPresentation {
    /// Sticky bottom composer in a scrollable transcript.
    #[default]
    Docked,
    /// Centered new-session hero composer.
    Hero,
    /// Nested/embedded conversation surface.
    Embedded,
}

/// Whether the whole conversation is visually settling after submission.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ConversationSettling {
    #[default]
    Stable,
    Settling,
}

/// Exact pixel constants of `ConversationRoot.module.css` that are not already
/// shared through `dsh-ui-prelude::metrics`.
pub mod conversation_root_css {
    pub const WIDTH_HANDLE_WIDTH: f32 = 10.0;
    pub const WIDTH_HANDLE_GLOW_WIDTH: f32 = 72.0;
    pub const WIDTH_HANDLE_GLOW_INSET: f32 = 31.0;
    pub const COMPOSER_DOCK_INSET: f32 = 8.0;
    pub const COMPOSER_STICKY_FADE: f32 = 36.0;
    pub const COMPOSER_Z_INDEX: i32 = 9;
    pub const EMBEDDED_SIDE_CLEARANCE: f32 = 8.0;
    pub const HERO_COMPOSER_BOTTOM_FOOT: f32 = 32.0;
    pub const HERO_STACK_GAP: f32 = 8.0;
    pub const HERO_WIDTH_HANDLE_INSET: f32 = 8.0;
}

/// Resolved width axis for one transcript column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ConversationWidthAxis {
    /// `--dsh-chat-content-width-resolved`.
    pub content_width: f32,
    /// `--dsh-composer-card-max-width` (content width + 32px).
    pub composer_card_max_width: f32,
    /// `--dsh-composer-side-clearance`.
    pub side_clearance: f32,
    /// Inset of the dock content beneath the composer.
    pub dock_inset: f32,
}

/// Resolve the width axis. `user_width` is the explicit interactive width owned
/// by the drag handles; absent it follows `clamp(680px, column * 0.64, 880px)`.
pub fn conversation_width_axis(
    column_width: f32,
    user_width: Option<f32>,
    embedded: bool,
) -> ConversationWidthAxis {
    if embedded {
        let content_width = (column_width - 32.0)
            .min(dsh_ui_prelude::metrics::conversation::CHAT_CONTENT_MAX)
            .max(0.0);
        return ConversationWidthAxis {
            content_width,
            composer_card_max_width: (column_width - 16.0).min(912.0).max(0.0),
            side_clearance: conversation_root_css::EMBEDDED_SIDE_CLEARANCE,
            dock_inset: conversation_root_css::COMPOSER_DOCK_INSET,
        };
    }
    let side_clearance = dsh_ui_prelude::metrics::composer::SIDE_CLEARANCE;
    let fallback = (column_width * dsh_ui_prelude::metrics::conversation::CHAT_CONTENT_RATIO)
        .clamp(
            dsh_ui_prelude::metrics::conversation::CHAT_CONTENT_MIN,
            dsh_ui_prelude::metrics::conversation::CHAT_CONTENT_MAX,
        )
        .min((column_width - 2.0 * side_clearance).max(0.0));
    let content_width = user_width.unwrap_or(fallback).max(0.0);
    ConversationWidthAxis {
        content_width,
        composer_card_max_width: content_width + 32.0,
        side_clearance,
        dock_inset: conversation_root_css::COMPOSER_DOCK_INSET,
    }
}

/// Horizontal placement of one width handle, resolved from the same CSS calc
/// expressions. `center_offset` is the distance from the body's inline center
/// to the strip's near edge; the width is gutter-capped at 10px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WidthHandleGeometry {
    pub left_center_offset: f32,
    pub right_center_offset: f32,
    pub left_width: f32,
    pub right_width: f32,
    pub glow_width: f32,
    pub glow_center_inset: f32,
}

/// Ten-pixel maximum col-resize strips plus their 72px hover glow. `end_inset`
/// is the reserve shifting the transcript column toward the start edge.
pub fn width_handle_geometry(
    column_width: f32,
    content_width: f32,
    end_inset: f32,
) -> WidthHandleGeometry {
    WidthHandleGeometry {
        left_center_offset: end_inset / 2.0 + content_width / 2.0 + 24.0,
        right_center_offset: -end_inset / 2.0 + content_width / 2.0 + 24.0,
        left_width: ((column_width - end_inset - content_width) / 2.0 - 48.0)
            .min(10.0)
            .max(0.0),
        right_width: ((column_width + end_inset - content_width) / 2.0 - 48.0)
            .min(10.0)
            .max(0.0),
        glow_width: conversation_root_css::WIDTH_HANDLE_GLOW_WIDTH,
        glow_center_inset: conversation_root_css::WIDTH_HANDLE_GLOW_INSET,
    }
}

/// Composer placement in the docked conversation body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ComposerSeatGeometry {
    pub sticky_bottom: f32,
    pub fade_height: f32,
    pub z_index: i32,
    pub hidden: bool,
}

/// Sticky bottom seat. Settling hides it and disables interaction just like the CSS state.
pub fn composer_seat_geometry(settling: ConversationSettling) -> ComposerSeatGeometry {
    ComposerSeatGeometry {
        sticky_bottom: 0.0,
        fade_height: conversation_root_css::COMPOSER_STICKY_FADE,
        z_index: conversation_root_css::COMPOSER_Z_INDEX,
        hidden: settling == ConversationSettling::Settling,
    }
}

/// Hero composer width and vertical placement.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeroComposerGeometry {
    pub width: f32,
    pub bottom_foot: f32,
    pub stack_gap: f32,
}

pub fn hero_composer_geometry(axis: ConversationWidthAxis) -> HeroComposerGeometry {
    HeroComposerGeometry {
        width: (axis.composer_card_max_width + 2.0 * axis.side_clearance).max(0.0),
        bottom_foot: conversation_root_css::HERO_COMPOSER_BOTTOM_FOOT,
        stack_gap: conversation_root_css::HERO_STACK_GAP,
    }
}

/// Drag one side handle to a pointer x inside the transcript column and return
/// the user width to publish. The width is centered, so moving either edge by
/// `dx` changes total width by `2dx`.
pub fn dragged_chat_width(column_width: f32, pointer_x: f32, right_edge: bool) -> f32 {
    let center = column_width / 2.0;
    let half = if right_edge {
        pointer_x - center
    } else {
        center - pointer_x
    };
    (half * 2.0)
        .max(0.0)
        .min((column_width - 2.0 * dsh_ui_prelude::metrics::composer::SIDE_CLEARANCE).max(0.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_axis_matches_clamped_css_fallback() {
        let axis = conversation_width_axis(1_000.0, None, false);
        assert_eq!(axis.content_width, 640.0_f32.clamp(680.0, 880.0));
        assert_eq!(axis.composer_card_max_width, axis.content_width + 32.0);
        let wide = conversation_width_axis(2_000.0, None, false);
        assert_eq!(wide.content_width, 880.0);
    }

    #[test]
    fn explicit_user_width_wins_like_css_var_fallback() {
        assert_eq!(
            conversation_width_axis(1_000.0, Some(720.0), false).content_width,
            720.0
        );
    }

    #[test]
    fn embedded_axis_uses_twelve_px_clearance() {
        assert_eq!(
            conversation_width_axis(1_000.0, None, true).side_clearance,
            12.0
        );
    }

    #[test]
    fn drag_width_is_centered_and_bounded() {
        assert_eq!(dragged_chat_width(1_000.0, 600.0, true), 200.0);
        assert_eq!(dragged_chat_width(1_000.0, -100.0, true), 968.0);
    }

    #[test]
    fn settling_hides_sticky_composer_seat() {
        assert!(composer_seat_geometry(ConversationSettling::Settling).hidden);
        assert!(!composer_seat_geometry(ConversationSettling::Stable).hidden);
    }
}
