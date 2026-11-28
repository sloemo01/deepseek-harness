//! Native window frame layout and main panel selection.

use dsh_ui_prelude::{
    ActiveTheme, Platform,
    gpui::{self, AnyElement, App, ClickEvent, Div, Window, prelude::*},
    px,
};

mod shell;
pub use shell::{LayoutChange, Shell, ShellChrome, ShellSlots, ToggleSidebar};

pub use dsh_ui_prelude::layout::*;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PanelId(String);

impl PanelId {
    pub fn new(id: impl Into<String>) -> Self {
        Self(id.into())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Rightbar {
    #[default]
    Closed,
    Body {
        track: bool,
    },
    Fullscreen {
        track: bool,
    },
}

impl Rightbar {
    fn shown(self) -> bool {
        self != Self::Closed
    }
    fn track(self) -> bool {
        matches!(
            self,
            Self::Body { track: true } | Self::Fullscreen { track: true }
        )
    }
    fn fullscreen(self) -> bool {
        matches!(self, Self::Fullscreen { .. })
    }
}

pub struct Layout {
    viewport: f32,
    sidebar: f32,
    narrow_expanded: bool,
    folded_landscape: bool,
    platform: Platform,
    right_width: Option<f32>,
    rightbar: Rightbar,
    rightbar_instant: bool,
    panel: Option<PanelId>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub columns: Columns,
    pub drawer: bool,
    pub drawer_open: bool,
    pub sidebar_width: f32,
    pub leading: bool,
    pub available_rightbar: f32,
    pub rightbar: Rightbar,
    pub rightbar_instant: bool,
    pub sidebar_handle: Option<f32>,
    pub rightbar_handle: Option<f32>,
}

impl Layout {
    pub fn new(platform: Platform, viewport: f32) -> Self {
        Self {
            viewport,
            sidebar: SIDEBAR_DEFAULT,
            narrow_expanded: false,
            folded_landscape: false,
            platform,
            right_width: None,
            rightbar: Rightbar::Closed,
            rightbar_instant: false,
            panel: None,
        }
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
        if !viewport.is_finite() || viewport <= 0. || self.viewport == viewport {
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
        } else if self.sidebar == 0. {
            self.sidebar = SIDEBAR_DEFAULT;
        } else {
            self.sidebar = 0.;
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

    pub fn report_rightbar(&mut self, next: Rightbar) {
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

    pub fn frame(&self) -> Frame {
        let viewport = self.viewport;
        let narrow = viewport < SIDEBAR_AUTO_COLLAPSE;
        let drawer = viewport < SIDEBAR_DRAWER_BREAKPOINT && !self.platform.has_custom_titlebar();
        let centered = self.folded_landscape && viewport >= SIDEBAR_DRAWER_BREAKPOINT;
        let collapsed = if narrow {
            !self.narrow_expanded
        } else {
            self.sidebar == 0.
        };
        let sidebar = if self.sidebar == 0. {
            SIDEBAR_DEFAULT
        } else {
            self.sidebar
        };
        let preference = if collapsed { 0. } else { sidebar };
        let collapsed_width = if drawer || self.platform != Platform::Linux {
            0.
        } else {
            SIDEBAR_COLLAPSED
        };
        let rightbar = self
            .right_width
            .unwrap_or_else(|| viewport * RIGHTBAR_DEFAULT_RATIO);
        let normal = compute_columns(
            viewport,
            if !self.rightbar.shown() && narrow {
                0.
            } else {
                preference
            },
            rightbar,
            collapsed_width,
            centered,
        );
        let columns = compute_columns(
            viewport,
            if drawer { 0. } else { preference },
            if self.rightbar.track() { rightbar } else { 0. },
            collapsed_width,
            centered,
        );
        Frame {
            columns,
            drawer,
            drawer_open: drawer && !collapsed,
            sidebar_width: if drawer {
                sidebar.min((viewport - 48.).max(0.))
            } else {
                columns.sidebar
            },
            leading: drawer || self.platform == Platform::MacOs && collapsed,
            available_rightbar: normal.rightbar,
            rightbar: self.rightbar,
            rightbar_instant: self.rightbar_instant,
            sidebar_handle: (!drawer && !centered && !collapsed).then_some(columns.sidebar),
            rightbar_handle: (self.rightbar.shown()
                && !self.rightbar.fullscreen()
                && normal.rightbar > 0.)
                .then_some(viewport - normal.rightbar),
        }
    }
}

pub struct FrameSlots {
    pub sidebar: AnyElement,
    pub main: AnyElement,
    pub rightbar: Option<AnyElement>,
    pub bottom: Option<AnyElement>,
    pub leading: Option<AnyElement>,
    pub overlay: Option<AnyElement>,
}

pub fn app_frame(
    frame: Frame,
    slots: FrameSlots,
    close_drawer: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    assemble(frame, slots, None, close_drawer, cx)
}

struct ShellPaint {
    platform: Platform,
    leading: f32,
    caption: f32,
    panel_top: f32,
    reduce_transparency: bool,
    drawer: f32,
}

fn assemble(
    frame: Frame,
    slots: FrameSlots,
    chrome: Option<ShellPaint>,
    close_drawer: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let mac = chrome
        .as_ref()
        .is_some_and(|chrome| chrome.platform == Platform::MacOs);
    let caption = chrome.as_ref().map_or(0., |chrome| chrome.caption);
    let drawer = chrome
        .as_ref()
        .map_or(if frame.drawer_open { 1. } else { 0. }, |chrome| {
            chrome.drawer
        });
    let mut sidebar = Some(slots.sidebar);
    let mut body = gpui::div()
        .relative()
        .flex()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .overflow_hidden();
    if !frame.drawer && frame.columns.sidebar > 0. {
        body = body.child(
            gpui::div()
                .relative()
                .w(px(frame.columns.sidebar))
                .h_full()
                .flex_none()
                .when_some(chrome.as_ref(), |sidebar, chrome| {
                    if mac && !chrome.reduce_transparency {
                        sidebar
                            .bg(p.specific_sidebar_tint)
                            .child(gpui::div().absolute().inset_0().bg(gpui::linear_gradient(
                                180.,
                                gpui::linear_color_stop(p.specific_sidebar_wash_top, 0.),
                                gpui::linear_color_stop(p.specific_sidebar_wash_top_clear, 0.35),
                            )))
                            .child(gpui::div().absolute().inset_0().bg(gpui::linear_gradient(
                                180.,
                                gpui::linear_color_stop(p.specific_sidebar_wash_bottom_clear, 0.68),
                                gpui::linear_color_stop(p.specific_sidebar_wash_bottom, 1.),
                            )))
                    } else if mac {
                        sidebar.bg(gpui::Hsla::from(p.specific_sidebar_fill).opacity(0.9))
                    } else {
                        sidebar
                            .bg(p.specific_sidebar_fill)
                            .when(chrome.platform != Platform::Windows, |sidebar| {
                                sidebar.border_r(px(0.5)).border_color(p.alias_border_l3)
                            })
                    }
                })
                .overflow_hidden()
                .children(sidebar.take()),
        );
    }
    body = body.child(
        gpui::div()
            .flex_1()
            .h_full()
            .min_w_0()
            .overflow_hidden()
            .when(chrome.is_some(), |center| center.bg(p.alias_bg_base))
            .when(mac && frame.columns.sidebar > 0., |center| {
                center.border_l(px(0.5)).border_color(p.alias_border_l3)
            })
            .when(caption > 0., |center| center.rounded_tl(px(16.)))
            .when_some(chrome.as_ref(), |center, chrome| {
                center.pt(px(chrome.panel_top))
            })
            .child(slots.main),
    );
    if frame.columns.rightbar > 0. {
        body = body.child(
            gpui::div()
                .w(px(frame.columns.rightbar))
                .h_full()
                .flex_none()
                .when(mac, |track| track.bg(p.alias_bg_base)),
        );
    }
    if let Some(content) = slots.rightbar.filter(|_| frame.rightbar.shown()) {
        let surface = gpui::div()
            .absolute()
            .top_0()
            .bottom_0()
            .right_0()
            .child(content);
        body = body.child(if frame.rightbar.fullscreen() {
            surface.left_0()
        } else {
            surface.w(px(frame.available_rightbar))
        });
    }
    if frame.leading && !frame.drawer_open && !frame.rightbar.fullscreen() {
        body = body.child(
            gpui::div()
                .absolute()
                .top(px(if chrome.is_some() { 11. } else { 0. }))
                .left(px(chrome.as_ref().map_or(0., |chrome| chrome.leading)))
                .children(slots.leading),
        );
    }
    let mut root = gpui::div()
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .bg(cx.theme().window_background())
        .when(caption > 0., |root| {
            root.bg(p.specific_sidebar_fill).pt(px(caption))
        })
        .text_color(p.alias_label_primary)
        .child(body)
        .children(slots.bottom);
    if frame.drawer && (frame.drawer_open || drawer > 0.) {
        root = root
            .child(
                gpui::div()
                    .id("sidebar-drawer-mask")
                    .absolute()
                    .inset_0()
                    .top(px(caption))
                    .bg(gpui::Hsla::from(p.alias_bg_mask_1).opacity(drawer))
                    .when(frame.drawer_open, |mask| {
                        mask.occlude().on_click(close_drawer)
                    }),
            )
            .child(
                gpui::div()
                    .absolute()
                    .top(px(caption))
                    .bottom_0()
                    .left(px((drawer - 1.) * frame.sidebar_width))
                    .w(px(frame.sidebar_width))
                    .bg(p.specific_sidebar_fill)
                    .occlude()
                    .children(sidebar),
            );
    }
    root.children(slots.overlay)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drawer_switches_without_discarding_sidebar_preference() {
        let mut layout = Layout::new(Platform::MacOs, 1280.);
        layout.set_sidebar_width(340.);
        layout.resize_viewport(700.);
        assert!(layout.frame().drawer && !layout.frame().drawer_open);
        layout.toggle_sidebar();
        assert_eq!(layout.frame().sidebar_width, 340.);
        assert!(layout.frame().drawer_open);
        layout.select_panel(Some(PanelId::new("settings")));
        assert!(!layout.frame().drawer_open);
        layout.resize_viewport(1280.);
        assert_eq!(layout.frame().columns.sidebar, 340.);
    }

    #[test]
    fn normal_rightbar_track_and_fullscreen_presentation_are_independent() {
        let mut layout = Layout::new(Platform::Windows, 1280.);
        layout.report_rightbar(Rightbar::Fullscreen { track: true });
        assert_eq!(layout.frame().columns.rightbar, 576.);
        assert_eq!(layout.frame().rightbar_handle, None);
        layout.report_rightbar(Rightbar::Body { track: false });
        assert_eq!(layout.frame().columns.rightbar, 0.);
        assert_eq!(layout.frame().rightbar_handle, Some(704.));
        assert!(layout.frame().rightbar_instant);
    }
}
