//! Native style values translated from `timeline.css`.
//!
//! GPUI does not interpret CSS custom properties or selectors. These constants preserve the
//! oracle's concrete geometry; semantic colors are resolved from `dsh_ui_prelude::Theme` at
//! render time so light/dark/platform palettes remain identical to the design system.

use dsh_ui_prelude::gpui::Rgba;
use dsh_ui_prelude::theme::Theme;

pub const CONTENT_FONT_SIZE: f32 = 13.0;
pub const CONTENT_LINE_HEIGHT: f32 = 1.5;
pub const PANEL_PADDING: f32 = 16.0;
pub const PANEL_HEADER_BOTTOM: f32 = 16.0;
pub const TAB_GAP: f32 = 20.0;
pub const TAB_BOTTOM_MARGIN: f32 = 20.0;
pub const TAB_VERTICAL_PADDING_TOP: f32 = 10.0;
pub const TAB_VERTICAL_PADDING_BOTTOM: f32 = 12.0;
pub const TAB_UNDERLINE_HEIGHT: f32 = 2.0;
pub const COUNT_RADIUS: f32 = 5.0;
pub const OVERVIEW_PADDING_Y: f32 = 14.0;
pub const OVERVIEW_PADDING_X: f32 = 16.0;
pub const OVERVIEW_RADIUS: f32 = 8.0;
pub const OVERVIEW_PROGRESS_HEIGHT: f32 = 8.0;
pub const PROGRESS_HEIGHT: f32 = 6.0;
pub const TASK_PROGRESS_WIDTH: f32 = 40.0;
pub const TASK_PROGRESS_HEIGHT: f32 = 4.0;
pub const TASK_ROW_MIN_HEIGHT: f32 = 52.0;
pub const TREE_NEST_BORDER: f32 = 1.5;
pub const TREE_NEST_OFFSET: f32 = 12.0;
pub const TREE_CONNECTOR_TOP: f32 = 26.0;
pub const TREE_CONNECTOR_WIDTH: f32 = 12.0;
pub const ICON_BUTTON: f32 = 30.0;
pub const ESTIMATE_HELP_BUTTON: f32 = 24.0;
pub const TASK_ACTION_MIN_HEIGHT: f32 = 40.0;
pub const PLAYBACK_HEIGHT: f32 = 30.0;
pub const CARD_MARGIN_TOP: f32 = 6.0;
pub const CARD_MARGIN_BOTTOM: f32 = 12.0;
pub const CARD_MARGIN_START: f32 = 22.0;
pub const CARD_HEADER_PADDING_X: f32 = 14.0;
pub const CARD_RADIUS: f32 = 8.0;
pub const CARD_PROGRESS_FONT: f32 = 26.0;
pub const CARD_PROGRESS_LINE: f32 = 30.0;
pub const CARD_META_FONT: f32 = 11.0;
pub const CARD_TASK_MIN_HEIGHT: f32 = 32.0;
pub const CARD_COMPACT_WIDTH: f32 = 600.0;
pub const CARD_NARROW_WIDTH: f32 = 360.0;
pub const ANNOTATION_PADDING: f32 = 12.0;
pub const ANNOTATION_GAP: f32 = 12.0;
pub const EDITOR_TEXTAREA_MIN_HEIGHT: f32 = 64.0;
pub const EDITOR_TEXTAREA_MAX_HEIGHT: f32 = 180.0;
pub const EMPTY_PADDING_Y: f32 = 24.0;
pub const EMPTY_PADDING_X: f32 = 16.0;
pub const FOCUS_RING_WIDTH: f32 = 2.0;
pub const FOCUS_RING_OFFSET: f32 = 3.0;
pub const ENTER_FADE_MS: u64 = 150;
pub const CONTROL_HOVER_MS: u64 = 500;
pub const PROGRESS_TRANSITION_MS: u64 = 320;
pub const CONTROL_FLOW_MS: u64 = 3000;

fn mix(alpha: f32, color: Rgba) -> Rgba {
    Rgba {
        a: color.a * alpha,
        ..color
    }
}

/// Status color selected by the same data-state mapping as the CSS variables.
pub fn status_color(theme: &Theme, status: &str) -> Rgba {
    let p = &theme.palette;
    match status {
        "done" => p.alias_state_success_primary,
        "active" => p.alias_state_business_primary,
        "blocked" => p.alias_state_warn_primary,
        _ => p.alias_label_secondary,
    }
}

/// Report-level colors (`--timeline-level`) for levels zero through four.
pub fn level_color(theme: &Theme, level: u32) -> Rgba {
    let p = &theme.palette;
    match level {
        1 => p.alias_state_success_primary,
        2 => p.alias_state_done_primary,
        3 => p.alias_state_warn_primary,
        4 => p.alias_state_error_primary,
        _ => p.alias_chart_messages,
    }
}

/// Priority badge foreground color (`--timeline-priority`).
pub fn priority_color(theme: &Theme, priority: Option<&str>) -> Rgba {
    let p = &theme.palette;
    match priority {
        Some("P0") => p.alias_state_error_primary,
        Some("P1") => p.alias_state_warn_primary,
        Some("P2") => p.alias_state_business_primary,
        _ => p.alias_label_secondary,
    }
}

/// CSS `color-mix(in srgb, currentColor 8%, transparent)` used by badges and actions.
pub fn color_mix_8(color: Rgba) -> Rgba {
    mix(0.08, color)
}

/// CSS `color-mix(in srgb, currentColor 25%, transparent)` used by quiet borders.
pub fn color_mix_25(color: Rgba) -> Rgba {
    mix(0.25, color)
}

/// Segmented blocked-work stripe base approximation. Native striped paint belongs to the
/// renderer integration; the base color and geometry are kept here.
pub fn blocked_stripe_color(theme: &Theme) -> Rgba {
    mix(0.22, theme.palette.alias_label_secondary)
}
