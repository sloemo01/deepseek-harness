//! Per-window sidebar and right panel layout preferences.

use crate::layout::{
    Columns, RIGHTBAR_DEFAULT_RATIO, RIGHTBAR_MAX_RATIO, RIGHTBAR_MIN, SIDEBAR_AUTO_COLLAPSE,
    SIDEBAR_COLLAPSED, SIDEBAR_DEFAULT, SIDEBAR_DRAWER_BREAKPOINT, SIDEBAR_MAX, SIDEBAR_MIN,
    clamp_width, compute_columns,
};
use crate::theme::Platform;

const DRAWER_CLEARANCE: f32 = 48.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SidebarMode {
    Hidden,
    Rail,
    Docked,
    Drawer { width: f32 },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_sidebar_override_resets_at_both_breakpoints() {
        let mut layout = WorkspaceLayout::new(Platform::Linux, 1200.0);
        layout.resize_sidebar(340.0);
        layout.set_viewport(1023.0);
        assert_eq!(layout.frame().sidebar, SidebarMode::Rail);
        layout.toggle_sidebar();
        assert_eq!(layout.frame().columns.sidebar, 340.0);

        layout.set_viewport(767.0);
        assert_eq!(layout.frame().sidebar, SidebarMode::Hidden);
        layout.toggle_sidebar();
        layout.set_viewport(350.0);
        assert_eq!(layout.frame().sidebar, SidebarMode::Drawer { width: 302.0 });
        assert_eq!(layout.frame().columns.center, 350.0);
        layout.dismiss_drawer();
        assert_eq!(layout.frame().sidebar, SidebarMode::Hidden);

        layout.set_viewport(1024.0);
        assert_eq!(layout.frame().columns.sidebar, 340.0);
    }

    #[test]
    fn native_caption_controls_replace_the_rail_and_windows_keeps_a_column() {
        let mut windows = WorkspaceLayout::new(Platform::Windows, 700.0);
        assert_eq!(windows.frame().sidebar, SidebarMode::Hidden);
        windows.toggle_sidebar();
        assert_eq!(windows.frame().sidebar, SidebarMode::Docked);

        let mac = WorkspaceLayout::new(Platform::MacOs, 900.0);
        assert_eq!(mac.frame().sidebar, SidebarMode::Hidden);
        assert_eq!(mac.frame().columns.sidebar, 0.0);
    }

    #[test]
    fn opening_a_right_panel_on_a_narrow_frame_makes_room_and_keeps_width() {
        let mut layout = WorkspaceLayout::new(Platform::MacOs, 900.0);
        layout.toggle_sidebar();
        assert!(layout.frame().can_dock_right_panel);
        layout.set_right_panel(RightPanelMode::Docked);
        assert_eq!(layout.frame().sidebar, SidebarMode::Hidden);
        assert_eq!(layout.frame().columns.rightbar, 405.0);
        layout.resize_right_panel(350.0);

        layout.set_viewport(700.0);
        assert_eq!(layout.frame().right_panel, RightPanelMode::Fullscreen);
        assert_eq!(layout.frame().columns.rightbar, 0.0);
        layout.set_viewport(1200.0);
        assert_eq!(layout.frame().right_panel, RightPanelMode::Docked);
        assert_eq!(layout.frame().columns.rightbar, 350.0);
    }

    #[test]
    fn docked_right_panel_closes_when_a_wide_sidebar_leaves_too_little_room() {
        let mut layout = WorkspaceLayout::new(Platform::MacOs, 1100.0);
        layout.set_right_panel(RightPanelMode::Docked);
        assert_eq!(layout.frame().columns.rightbar, 420.0);
        layout.resize_sidebar(420.0);
        assert_eq!(layout.frame().right_panel, RightPanelMode::Hidden);
        assert_eq!(layout.frame().columns.rightbar, 0.0);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RightPanelMode {
    #[default]
    Hidden,
    Docked,
    Fullscreen,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WorkspaceFrame {
    pub columns: Columns,
    pub sidebar: SidebarMode,
    /// Fullscreen uses the frame width. Its desktop column can stay reserved
    /// beneath the overlay, and vanishes in automatic narrow fullscreen.
    pub right_panel: RightPanelMode,
    pub can_dock_right_panel: bool,
}

/// The desktop sidebar width and the narrow override are independent, mirroring
/// the client layout store. The right panel retains its first-open width.
pub struct WorkspaceLayout {
    platform: Platform,
    viewport: f32,
    sidebar: f32,
    narrow_expanded: bool,
    right_panel: RightPanelMode,
    right_panel_width: Option<f32>,
}

impl WorkspaceLayout {
    pub fn new(platform: Platform, viewport: f32) -> Self {
        Self {
            platform,
            viewport: viewport.max(0.0),
            sidebar: SIDEBAR_DEFAULT,
            narrow_expanded: false,
            right_panel: RightPanelMode::Hidden,
            right_panel_width: None,
        }
    }

    pub fn set_viewport(&mut self, viewport: f32) {
        let viewport = viewport.max(0.0);
        if [SIDEBAR_AUTO_COLLAPSE, SIDEBAR_DRAWER_BREAKPOINT]
            .into_iter()
            .any(|breakpoint| (self.viewport < breakpoint) != (viewport < breakpoint))
        {
            self.narrow_expanded = false;
        }
        self.viewport = viewport;
        self.reconcile_right_panel();
    }

    pub fn toggle_sidebar(&mut self) {
        if self.narrow() {
            self.narrow_expanded = !self.narrow_expanded;
        } else if self.sidebar == 0.0 {
            self.sidebar = SIDEBAR_DEFAULT;
        } else {
            self.sidebar = 0.0;
        }
        self.reconcile_right_panel();
    }

    /// A drawer dismisses after its destination opens or the mask is pressed.
    pub fn dismiss_drawer(&mut self) {
        if self.drawer() {
            self.narrow_expanded = false;
        }
    }

    pub fn resize_sidebar(&mut self, width: f32) {
        self.sidebar = clamp_width(width, SIDEBAR_MIN, SIDEBAR_MAX);
        self.reconcile_right_panel();
    }

    pub fn set_right_panel(&mut self, mode: RightPanelMode) {
        if mode != RightPanelMode::Hidden {
            if self.right_panel == RightPanelMode::Hidden && self.narrow() {
                self.narrow_expanded = false;
            }
            let initial = (self.viewport * RIGHTBAR_DEFAULT_RATIO)
                .round()
                .max(RIGHTBAR_MIN);
            self.right_panel_width.get_or_insert(initial);
        }
        self.right_panel = mode;
        self.reconcile_right_panel();
    }

    pub fn resize_right_panel(&mut self, width: f32) {
        let max = (self.viewport * RIGHTBAR_MAX_RATIO).max(RIGHTBAR_MIN);
        self.right_panel_width = Some(clamp_width(width, RIGHTBAR_MIN, max));
    }

    pub fn frame(&self) -> WorkspaceFrame {
        let sidebar = self.sidebar_preference();
        let collapsed_width = self.collapsed_width();
        let drawer = self.drawer();
        let requested_right =
            if self.right_panel != RightPanelMode::Hidden && !self.narrow_fullscreen() {
                self.right_panel_preference()
            } else {
                0.0
            };
        let columns = compute_columns(
            self.viewport,
            if drawer { 0.0 } else { sidebar },
            requested_right,
            collapsed_width,
            false,
        );
        let sidebar = if drawer && sidebar > 0.0 {
            SidebarMode::Drawer {
                width: sidebar.min((self.viewport - DRAWER_CLEARANCE).max(0.0)),
            }
        } else if sidebar > 0.0 {
            SidebarMode::Docked
        } else if collapsed_width > 0.0 {
            SidebarMode::Rail
        } else {
            SidebarMode::Hidden
        };
        let right_panel = match self.right_panel {
            RightPanelMode::Hidden => RightPanelMode::Hidden,
            _ if self.narrow_fullscreen() => RightPanelMode::Fullscreen,
            mode => mode,
        };

        WorkspaceFrame {
            columns,
            sidebar,
            right_panel,
            can_dock_right_panel: self.can_dock_right_panel(),
        }
    }

    fn narrow(&self) -> bool {
        self.viewport < SIDEBAR_AUTO_COLLAPSE
    }

    fn narrow_fullscreen(&self) -> bool {
        self.viewport < SIDEBAR_DRAWER_BREAKPOINT
    }

    fn drawer(&self) -> bool {
        self.narrow_fullscreen() && !self.platform.has_custom_titlebar()
    }

    fn collapsed_width(&self) -> f32 {
        if self.drawer() || self.platform.has_vibrancy() || self.platform.has_custom_titlebar() {
            0.0
        } else {
            SIDEBAR_COLLAPSED
        }
    }

    fn sidebar_preference(&self) -> f32 {
        match (self.narrow(), self.narrow_expanded, self.sidebar == 0.0) {
            (true, false, _) => 0.0,
            (true, true, true) => SIDEBAR_DEFAULT,
            _ => self.sidebar,
        }
    }

    fn right_panel_preference(&self) -> f32 {
        self.right_panel_width
            .unwrap_or(self.viewport * RIGHTBAR_DEFAULT_RATIO)
    }

    fn can_dock_right_panel(&self) -> bool {
        let sidebar =
            if self.drawer() || (self.narrow() && self.right_panel == RightPanelMode::Hidden) {
                0.0
            } else {
                self.sidebar_preference()
            };
        compute_columns(
            self.viewport,
            sidebar,
            self.right_panel_preference(),
            self.collapsed_width(),
            false,
        )
        .rightbar
            > 0.0
    }

    fn reconcile_right_panel(&mut self) {
        if self.right_panel == RightPanelMode::Docked
            && !self.narrow_fullscreen()
            && !self.can_dock_right_panel()
        {
            self.right_panel = RightPanelMode::Hidden;
        }
    }
}
