//! Geometry and motion constants transcribed from the client stylesheets.

/// `--dsw-radius-*` (`base.css`).
pub mod radius {
    pub const XS: f32 = 4.0;
    pub const SM: f32 = 8.0;
    pub const MD: f32 = 12.0;
    pub const LG: f32 = 16.0;
    pub const XL: f32 = 20.0;
    pub const PANEL: f32 = 28.0;
    pub const PILL: f32 = 999.0;
}

/// `--ds-transition-duration*` and `--ds-ease-in-out` (`base.css`).
pub mod motion {
    use std::time::Duration;

    pub const FAST: Duration = Duration::from_millis(100);
    pub const STANDARD: Duration = Duration::from_millis(200);
    pub const SLOW: Duration = Duration::from_millis(300);
    /// `cubic-bezier(0.4, 0, 0.2, 1)`.
    pub const EASE_IN_OUT: (f32, f32, f32, f32) = (0.4, 0.0, 0.2, 1.0);

    /// Evaluate [`EASE_IN_OUT`] at linear progress `t` (Newton iteration on x).
    pub fn ease_in_out(t: f32) -> f32 {
        cubic_bezier(EASE_IN_OUT, t)
    }

    pub fn cubic_bezier((x1, y1, x2, y2): (f32, f32, f32, f32), t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        let bez = |a: f32, b: f32, s: f32| {
            let u = 1.0 - s;
            3.0 * u * u * s * a + 3.0 * u * s * s * b + s * s * s
        };
        let dbez = |a: f32, b: f32, s: f32| {
            let u = 1.0 - s;
            3.0 * u * u * a + 6.0 * u * s * (b - a) + 3.0 * s * s * (1.0 - b)
        };
        let mut s = t;
        for _ in 0..8 {
            let dx = dbez(x1, x2, s);
            if dx.abs() < 1e-6 {
                break;
            }
            s = (s - (bez(x1, x2, s) - t) / dx).clamp(0.0, 1.0);
        }
        bez(y1, y2, s)
    }
}

/// `focus.css`.
pub mod focus {
    pub const RING_WIDTH: f32 = 2.0;
}

/// `scrollbar.css`.
pub mod scrollbar {
    pub const WIDTH: f32 = 5.0;
}

/// `SidebarRoot.module.css`.
pub mod sidebar {
    pub const FONT_SIZE: f32 = 14.0;
    pub const INLINE_PADDING: f32 = 8.0;
    pub const BLOCK_PADDING: f32 = 6.0;
    pub const ROW_PADDING: f32 = 12.0;
    pub const LABEL_GAP: f32 = 6.0;
    pub const PAINT_INSET: f32 = 3.0;
    /// macOS traffic-light strip holding the panel toggle.
    pub const TOP_STRIP_HEIGHT: f32 = 52.0;
    /// `.topStrip + .logoRow` overlap.
    pub const TOP_STRIP_LOGO_OVERLAP: f32 = 12.0;
    pub const LOGO_ROW_HEIGHT: f32 = 60.0;
    pub const LOGO_ROW_GAP: f32 = 8.0;
    pub const BRAND_MARK: f32 = 24.0;
    pub const BRAND_NAME_SIZE: f32 = 18.0;
    pub const BRAND_NAME_LINE_HEIGHT: f32 = 24.0;
    pub const BRAND_NAME_LETTER_SPACING_EM: f32 = 0.04;
    pub const ICON_BUTTON: f32 = 28.0;
    pub const NEW_SESSION_HEIGHT: f32 = 38.0;
    pub const NEW_SESSION_PADDING_Y: f32 = 8.0;
    pub const NEW_SESSION_PADDING_X: f32 = 12.0;
    pub const NEW_SESSION_LINE_HEIGHT: f32 = 22.0;
    pub const NEW_SESSION_BORDER: f32 = 0.5;
    pub const RAIL_PADDING_TOP: f32 = 18.0;
    pub const RAIL_PADDING_X: f32 = 10.0;
    pub const RAIL_PADDING_BOTTOM: f32 = 6.0;
    pub const RAIL_BUTTON: f32 = 36.0;
    pub const RAIL_GAP: f32 = 12.0;
}

/// `ConversationRoot.module.css` and `HeroShell.module.css`.
pub mod conversation {
    pub const HEADER_MIN_HEIGHT: f32 = 76.0;
    pub const HEADER_BLANK_HEIGHT: f32 = 52.0;
    pub const HEADER_PADDING_TOP: f32 = 10.0;
    pub const HEADER_PADDING_LEFT: f32 = 20.0;
    pub const HEADER_PADDING_RIGHT: f32 = 28.0;
    pub const TITLE_ROW_MIN_HEIGHT: f32 = 30.0;
    pub const TAB_MARGIN_TOP: f32 = 10.0;
    pub const TAB_HIT_BOX: f32 = 35.0;
    pub const TAB_INDICATOR: f32 = 2.0;
    pub const CHAT_CONTENT_MIN: f32 = 680.0;
    pub const CHAT_CONTENT_MAX: f32 = 880.0;
    pub const CHAT_CONTENT_RATIO: f32 = 0.64;
    pub const HERO_PADDING_X: f32 = 24.0;
    pub const HERO_STACK_GAP: f32 = 12.0;
    pub const HERO_HEADLINE_SIZE: f32 = 26.0;
    pub const HERO_HEADLINE_LINE_HEIGHT: f32 = 32.0;
    pub const HERO_HEADLINE_WEIGHT: f32 = 500.0;
    pub const HERO_HEADLINE_GAP: f32 = 10.0;
    pub const HERO_TITLE_GAP: f32 = 7.0;

    /// `--dsh-chat-content-width-resolved`:
    /// `clamp(680px, column * 0.64, 880px)`, never wider than the column minus gutters.
    pub fn chat_content_width(column: f32) -> f32 {
        (column * CHAT_CONTENT_RATIO)
            .clamp(CHAT_CONTENT_MIN, CHAT_CONTENT_MAX)
            .min((column - 2.0 * super::composer::SIDE_CLEARANCE).max(0.0))
    }
}

/// `InputBar.module.css`.
pub mod composer {
    pub const CARD_RADIUS: f32 = super::radius::PANEL;
    pub const CARD_PADDING_TOP: f32 = 8.0;
    pub const CARD_GAP: f32 = 12.0;
    pub const SIDE_CLEARANCE: f32 = 16.0;
    pub const DOCK_BOTTOM: f32 = 4.0;
    pub const INPUT_MIN_DOCKED: f32 = 36.0;
    pub const INPUT_MIN_HERO: f32 = 52.0;
    pub const INPUT_PADDING: (f32, f32, f32, f32) = (4.0, 8.0, 0.0, 14.0);
    pub const SCROLL_MARGIN_RIGHT: f32 = 4.0;
    pub const TEXT_MAX_HEIGHT: f32 = 336.0;
    pub const ROW_PADDING: (f32, f32, f32) = (4.0, 8.0, 8.0);
    pub const ROW_GAP: f32 = 12.0;
    pub const ROUND_BUTTON: f32 = 32.0;
    pub const PENDING_DOT: f32 = 8.0;

    /// `--dsh-composer-card-max-width`: chat content width + 32px.
    pub fn card_max_width(column: f32) -> f32 {
        super::conversation::chat_content_width(column) + 32.0
    }
}

/// `apps/desktop/src/main.ts` and `windows-layout.ts`.
pub mod window {
    pub const DEFAULT_SIZE: (f32, f32) = (1280.0, 820.0);
    pub const MIN_SIZE: (f32, f32) = (520.0, 600.0);
    pub const TRAFFIC_LIGHT_POSITION: (f32, f32) = (16.0, 18.0);
    /// `AppFrame.module.css` leading chrome clearance past the traffic lights.
    pub const MAC_LEADING_CLEARANCE: f32 = 160.0;
    pub const MAC_LEADING_CLEARANCE_FULLSCREEN: f32 = 84.0;
    pub const WINDOWS_TITLEBAR_HEIGHT: f32 = 40.0;
    /// Native Windows caption buttons are 46px wide.
    pub const WINDOWS_CAPTION_BUTTON_WIDTH: f32 = 46.0;
}

#[cfg(test)]
mod tests {
    #[test]
    fn ease_in_out_hits_endpoints() {
        assert!(super::motion::ease_in_out(0.0).abs() < 1e-4);
        assert!((super::motion::ease_in_out(1.0) - 1.0).abs() < 1e-4);
        assert!(super::motion::ease_in_out(0.5) > 0.5);
    }

    #[test]
    fn chat_width_clamps() {
        assert_eq!(super::conversation::chat_content_width(1000.0), 680.0);
        assert_eq!(super::conversation::chat_content_width(2000.0), 880.0);
        assert_eq!(super::conversation::chat_content_width(500.0), 468.0);
    }
}
