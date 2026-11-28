//! Neutral three-column shell geometry and panel presentation state.

/// Center width protected while the normal right column is open.
pub const CENTER_MIN: f32 = 400.0;
/// Sidebar drag clamp floor.
pub const SIDEBAR_MIN: f32 = 264.0;
/// Sidebar drag clamp ceiling.
pub const SIDEBAR_MAX: f32 = 420.0;
/// Sidebar width before any user drag.
pub const SIDEBAR_DEFAULT: f32 = 280.0;
/// Closed-sidebar rail width.
pub const SIDEBAR_COLLAPSED: f32 = 56.0;
/// Frame width below which the sidebar overlays main content.
pub const SIDEBAR_DRAWER_BREAKPOINT: f32 = 768.0;
/// Viewport width below which the sidebar auto-collapses.
pub const SIDEBAR_AUTO_COLLAPSE: f32 = 1024.0;
/// Right column drag clamp floor.
pub const RIGHTBAR_MIN: f32 = 300.0;
/// Maximum normal right panel width as a fraction of the frame.
pub const RIGHTBAR_MAX_RATIO: f32 = 0.7;
/// First-open right panel preference as a fraction of the frame.
pub const RIGHTBAR_DEFAULT_RATIO: f32 = 0.45;

/// Resolved widths for one frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Columns {
    pub sidebar: f32,
    pub center: f32,
    pub rightbar: f32,
}

/// Largest pixel position/width represented by generated external CSS class tokens.
/// The token sheet is finite and cacheable; larger viewports clamp rather than
/// allocating runtime stylesheet text.
pub const LAYOUT_CLASS_MAX_PX: u32 = 8192;

/// Resolve a pixel geometry value to external stylesheet binary-bit class tokens.
/// Zero resolves to no bit classes; the shell base rule defines every bit as `0px`.
pub fn layout_pixel_class(px: f32) -> String {
    let px = if px.is_finite() {
        px.round().clamp(0.0, LAYOUT_CLASS_MAX_PX as f32) as u32
    } else {
        0
    };
    (0..=13)
        .filter(|bit| px & (1 << bit) != 0)
        .map(|bit| format!("dsh-px-bit-{bit}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Width class tokens generated into the browser stylesheet artifact.
pub fn layout_width_class(px: f32) -> String {
    layout_pixel_class(px)
}

/// Horizontal-position class tokens generated into the browser stylesheet artifact.
pub fn layout_x_class(px: f32) -> String {
    layout_pixel_class(px)
}

/// Clamp a panel width into its contract range.
pub fn clamp_width(px: f32, min: f32, max: f32) -> f32 {
    px.round().clamp(min, max)
}

/// Solve the three column widths for one viewport frame.
///
/// The right column shrinks, then loses its track, before the center drops
/// below its minimum. Only without that track may the center fall below its
/// minimum, down to zero.
pub fn compute_columns(
    viewport: f32,
    sidebar: f32,
    rightbar: f32,
    collapsed_width: f32,
    centered_sidebar: bool,
) -> Columns {
    let sidebar = if sidebar == 0.0 {
        collapsed_width
    } else if centered_sidebar {
        viewport / 2.0
    } else {
        clamp_width(sidebar, SIDEBAR_MIN, SIDEBAR_MAX)
    };
    let available = viewport - sidebar - CENTER_MIN;
    let rightbar = if rightbar == 0.0 || available < RIGHTBAR_MIN {
        0.0
    } else {
        available.min(clamp_width(
            rightbar,
            RIGHTBAR_MIN,
            viewport * RIGHTBAR_MAX_RATIO,
        ))
    };
    Columns {
        sidebar,
        center: (viewport - sidebar - rightbar).max(0.0),
        rightbar,
    }
}

/// Browser/desktop shell platform facts that affect layout.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ShellPlatform {
    MacOs,
    Windows,
    Linux,
    #[default]
    Browser,
}

impl ShellPlatform {
    /// Whether the shell has a platform custom-caption row.
    pub fn has_custom_titlebar(self) -> bool {
        matches!(self, Self::Windows)
    }
}

/// Right-column occupant presentation reported to the shell.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum RightbarPresentation {
    #[default]
    Closed,
    Body {
        track: bool,
    },
    Fullscreen {
        track: bool,
    },
}

impl RightbarPresentation {
    pub fn shown(self) -> bool {
        self != Self::Closed
    }

    pub fn track(self) -> bool {
        matches!(
            self,
            Self::Body { track: true } | Self::Fullscreen { track: true }
        )
    }

    pub fn fullscreen(self) -> bool {
        matches!(self, Self::Fullscreen { .. })
    }
}

/// Root-level main panel selection.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct PanelId(String);

impl PanelId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Discrete frame facts consumed by a render adapter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutFrame {
    pub columns: Columns,
    pub drawer: bool,
    pub drawer_open: bool,
    pub sidebar_collapsed: bool,
    pub sidebar_width: f32,
    pub leading: bool,
    pub available_rightbar: f32,
    pub rightbar: RightbarPresentation,
    pub rightbar_instant: bool,
    pub sidebar_handle: Option<f32>,
    pub rightbar_handle: Option<f32>,
}

/// Deterministic shell layout state shared by browser and native adapters.
#[derive(Clone, Debug)]
pub struct ShellLayout {
    viewport: f32,
    sidebar: f32,
    narrow_expanded: bool,
    folded_landscape: bool,
    platform: ShellPlatform,
    right_width: Option<f32>,
    rightbar: RightbarPresentation,
    rightbar_instant: bool,
    panel: Option<PanelId>,
}

impl ShellLayout {
    pub fn new(platform: ShellPlatform, viewport: f32) -> Self {
        Self {
            viewport,
            sidebar: SIDEBAR_DEFAULT,
            narrow_expanded: false,
            folded_landscape: false,
            platform,
            right_width: None,
            rightbar: RightbarPresentation::Closed,
            rightbar_instant: false,
            panel: None,
        }
    }

    pub fn viewport(&self) -> f32 {
        self.viewport
    }

    pub fn sidebar_width_preference(&self) -> f32 {
        self.sidebar
    }

    pub fn right_width_preference(&self) -> Option<f32> {
        self.right_width
    }

    pub fn active_panel(&self) -> Option<&PanelId> {
        self.panel.as_ref()
    }

    pub fn select_panel(&mut self, panel: Option<PanelId>) {
        self.panel = panel;
        if self.viewport < SIDEBAR_DRAWER_BREAKPOINT {
            self.narrow_expanded = false;
        }
    }

    pub fn retain_panels(&mut self, panels: &[PanelId]) {
        if self
            .panel
            .as_ref()
            .is_some_and(|panel| !panels.contains(panel))
        {
            self.panel = None;
        }
    }

    pub fn resize_viewport(&mut self, viewport: f32) {
        if !viewport.is_finite() || viewport <= 0.0 || self.viewport == viewport {
            return;
        }
        for limit in [SIDEBAR_DRAWER_BREAKPOINT, SIDEBAR_AUTO_COLLAPSE] {
            if (self.viewport < limit) != (viewport < limit) {
                self.narrow_expanded = false;
            }
        }
        self.viewport = viewport;
        self.rightbar_instant = false;
    }

    pub fn set_folded_landscape(&mut self, folded: bool) {
        self.folded_landscape = folded;
    }

    pub fn set_sidebar_width(&mut self, width: f32) {
        self.sidebar = clamp_width(width, SIDEBAR_MIN, SIDEBAR_MAX);
        self.rightbar_instant = false;
    }

    pub fn toggle_sidebar(&mut self) {
        if self.viewport < SIDEBAR_AUTO_COLLAPSE {
            self.narrow_expanded = !self.narrow_expanded;
        } else if self.sidebar == 0.0 {
            self.sidebar = SIDEBAR_DEFAULT;
        } else {
            self.sidebar = 0.0;
        }
        self.rightbar_instant = false;
    }

    pub fn set_right_width(&mut self, width: f32) {
        self.right_width = Some(clamp_width(
            width,
            RIGHTBAR_MIN,
            RIGHTBAR_MIN.max(self.viewport * RIGHTBAR_MAX_RATIO),
        ));
        self.rightbar_instant = false;
    }

    pub fn report_rightbar(&mut self, next: RightbarPresentation) {
        if self.rightbar == next {
            return;
        }
        self.rightbar_instant = self.rightbar.fullscreen() && !next.fullscreen();
        if next.shown() {
            if !self.rightbar.shown() && self.viewport < SIDEBAR_AUTO_COLLAPSE {
                self.narrow_expanded = false;
            }
            self.right_width.get_or_insert_with(|| {
                RIGHTBAR_MIN.max((self.viewport * RIGHTBAR_DEFAULT_RATIO).round())
            });
        }
        self.rightbar = next;
    }

    pub fn frame(&self) -> LayoutFrame {
        let viewport = self.viewport;
        let narrow = viewport < SIDEBAR_AUTO_COLLAPSE;
        let drawer = viewport < SIDEBAR_DRAWER_BREAKPOINT && !self.platform.has_custom_titlebar();
        let centered = self.folded_landscape && viewport >= SIDEBAR_DRAWER_BREAKPOINT;
        let collapsed = if narrow {
            !self.narrow_expanded
        } else {
            self.sidebar == 0.0
        };
        let sidebar = if self.sidebar == 0.0 {
            SIDEBAR_DEFAULT
        } else {
            self.sidebar
        };
        let preference = if collapsed { 0.0 } else { sidebar };
        let collapsed_width = if drawer || self.platform != ShellPlatform::Linux {
            0.0
        } else {
            SIDEBAR_COLLAPSED
        };
        let rightbar = self
            .right_width
            .unwrap_or_else(|| viewport * RIGHTBAR_DEFAULT_RATIO);
        let normal = compute_columns(
            viewport,
            if !self.rightbar.shown() && narrow {
                0.0
            } else {
                preference
            },
            rightbar,
            collapsed_width,
            centered,
        );
        let columns = compute_columns(
            viewport,
            if drawer { 0.0 } else { preference },
            if self.rightbar.track() { rightbar } else { 0.0 },
            collapsed_width,
            centered,
        );
        LayoutFrame {
            columns,
            drawer,
            drawer_open: drawer && !collapsed,
            sidebar_collapsed: collapsed,
            sidebar_width: if drawer {
                sidebar.min((viewport - 48.0).max(0.0))
            } else {
                columns.sidebar
            },
            leading: drawer || self.platform == ShellPlatform::MacOs && collapsed,
            available_rightbar: normal.rightbar,
            rightbar: self.rightbar,
            rightbar_instant: self.rightbar_instant,
            sidebar_handle: (!drawer && !centered && !collapsed).then_some(columns.sidebar),
            rightbar_handle: (self.rightbar.shown()
                && !self.rightbar.fullscreen()
                && normal.rightbar > 0.0)
                .then_some(viewport - normal.rightbar),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rightbar_concedes_before_center() {
        let columns = compute_columns(900.0, SIDEBAR_DEFAULT, 400.0, SIDEBAR_COLLAPSED, false);
        assert_eq!(columns.sidebar, 280.0);
        assert_eq!(columns.rightbar, 0.0);
        assert_eq!(columns.center, 620.0);
    }

    #[test]
    fn widths_are_clamped() {
        assert_eq!(clamp_width(100.0, SIDEBAR_MIN, SIDEBAR_MAX), SIDEBAR_MIN);
        assert_eq!(clamp_width(999.0, SIDEBAR_MIN, SIDEBAR_MAX), SIDEBAR_MAX);
    }

    #[test]
    fn layout_pixel_classes_are_bounded_and_deterministic() {
        assert_eq!(
            layout_width_class(280.4),
            "dsh-px-bit-3 dsh-px-bit-4 dsh-px-bit-8"
        );
        assert_eq!(layout_x_class(f32::INFINITY), "");
        assert_eq!(layout_x_class(99999.0), "dsh-px-bit-13");
    }
}
