//! Port of `ui-layout/src/client/columns.ts`: the three-column width solver.

pub mod metrics;
pub mod shell;
pub mod workspace;

pub use shell::{
    LAYOUT_CLASS_MAX_PX, LayoutFrame, PanelId, RightbarPresentation, ShellLayout, ShellPlatform,
    layout_pixel_class, layout_width_class, layout_x_class,
};

pub const CENTER_MIN: f32 = 400.0;
pub const SIDEBAR_MIN: f32 = 264.0;
pub const SIDEBAR_MAX: f32 = 420.0;
pub const SIDEBAR_DEFAULT: f32 = 280.0;
pub const SIDEBAR_COLLAPSED: f32 = 56.0;
pub const SIDEBAR_DRAWER_BREAKPOINT: f32 = 768.0;
pub const SIDEBAR_AUTO_COLLAPSE: f32 = 1024.0;
pub const RIGHTBAR_MIN: f32 = 300.0;
pub const RIGHTBAR_MAX_RATIO: f32 = 0.7;
pub const RIGHTBAR_DEFAULT_RATIO: f32 = 0.45;

/// Resolved column widths in px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Columns {
    pub sidebar: f32,
    pub center: f32,
    pub rightbar: f32,
}

/// Clamp and round a panel width.
pub fn clamp_width(px: f32, min: f32, max: f32) -> f32 {
    max.min(min.max(px.round()))
}

/// `computeColumns`: a `0` sidebar means collapsed (rail width), a `0` rightbar means closed.
pub fn compute_columns(
    viewport: f32,
    sidebar: f32,
    rightbar: f32,
    collapsed_width: f32,
    centered_sidebar: bool,
) -> Columns {
    let s = if sidebar == 0.0 {
        collapsed_width
    } else if centered_sidebar {
        viewport / 2.0
    } else {
        clamp_width(sidebar, SIDEBAR_MIN, SIDEBAR_MAX)
    };
    let available = viewport - s - CENTER_MIN;
    let r = if rightbar == 0.0 || available < RIGHTBAR_MIN {
        0.0
    } else {
        available.min(clamp_width(
            rightbar,
            RIGHTBAR_MIN,
            viewport * RIGHTBAR_MAX_RATIO,
        ))
    };
    Columns {
        sidebar: s,
        center: (viewport - s - r).max(0.0),
        rightbar: r,
    }
}

/// How the sidebar is presented at a viewport width.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarPresentation {
    /// Grid column beside the conversation.
    Docked,
    /// Below the drawer breakpoint the sidebar slides over a masked center.
    Drawer,
}

impl SidebarPresentation {
    pub fn for_viewport(viewport: f32) -> Self {
        if viewport < SIDEBAR_DRAWER_BREAKPOINT {
            Self::Drawer
        } else {
            Self::Docked
        }
    }
}

/// Whether crossing below the auto-collapse width should collapse an open sidebar.
pub fn should_auto_collapse(previous_viewport: f32, viewport: f32) -> bool {
    previous_viewport >= SIDEBAR_AUTO_COLLAPSE && viewport < SIDEBAR_AUTO_COLLAPSE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collapsed_sidebar_uses_rail_width() {
        let c = compute_columns(1280.0, 0.0, 0.0, SIDEBAR_COLLAPSED, false);
        assert_eq!(
            c,
            Columns {
                sidebar: 56.0,
                center: 1224.0,
                rightbar: 0.0
            }
        );
    }

    #[test]
    fn sidebar_and_rightbar_clamp() {
        let c = compute_columns(1280.0, 1000.0, 100.0, SIDEBAR_COLLAPSED, false);
        assert_eq!(c.sidebar, SIDEBAR_MAX);
        assert_eq!(c.rightbar, RIGHTBAR_MIN);
        assert_eq!(c.center, 1280.0 - 420.0 - 300.0);
    }

    #[test]
    fn rightbar_closes_when_center_would_starve() {
        let c = compute_columns(900.0, 280.0, 500.0, SIDEBAR_COLLAPSED, false);
        assert_eq!(c.rightbar, 0.0);
        assert_eq!(c.center, 620.0);
    }

    #[test]
    fn centered_sidebar_takes_half() {
        assert_eq!(
            compute_columns(800.0, 280.0, 0.0, 56.0, true).sidebar,
            400.0
        );
    }
}
