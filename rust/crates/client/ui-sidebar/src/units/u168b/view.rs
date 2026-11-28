//! Native GPUI render adapter for the sidebar shell.
//!
//! Geometry, ordering, copy keys, analytics ordering, slot ownership, and the
//! wide/rail state split mirror `SidebarRoot.tsx` and `SidebarRoot.module.css`.
//! Browser-only imperative details (DOM focus restoration, React portals, CSS
//! custom-property scrollbar rebinding) are represented in state/model types;
//! GPUI owns their native equivalents in the integrating shell.

use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    AnyElement, App, Context, Div, ElementId, FontWeight, Render, ScrollHandle, SharedString,
    Stateful, Window, div, prelude::*, px,
};
use dsh_ui_prelude::metrics::{radius, sidebar as geometry};
use dsh_ui_prelude::{ActiveTheme, FishLogo, FocusRing, Locale, icon};

pub use crate::units::u168c::SidebarPanelMetadata;
use crate::units::u168c::{
    SidebarAnalyticsPosition, SidebarMenuClick, SidebarPanelActionEntry,
    SidebarPanelActionsOwnerProps,
};

use super::locales;
use super::{DEFAULT_WIDTH_PX, RAIL_WIDTH_PX, effective_wide, official_entry};

pub const LOCALE_NAMESPACE: &str = "sidebar";
pub const FIXED_PANEL_ID: &str = "plugins";
pub const RAIL_CONTROL_PX: f32 = 36.0;

/// Sidebar namespace lookup with English fallback. The shared common namespace
/// is consulted only for keys the source resolves there (`brand.localBuild`).
pub fn t(locale: Locale, key: &str) -> &'static str {
    locales::lookup(locale, key)
        .or_else(|| locales::lookup(Locale::En, key))
        .or_else(|| locales::common_lookup(locale, key))
        .or_else(|| locales::common_lookup(Locale::En, key))
        .unwrap_or("")
}

pub fn t_fmt(locale: Locale, key: &str, vars: &[(&str, &str)]) -> String {
    let mut s = t(locale, key).to_string();
    for (k, v) in vars {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

/// Render-time snapshot of unpinned launcher ids. The reactive owner is
/// `super::pins::PanelPins`; this value only projects it into one render.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PanelPinState {
    unpinned: Vec<String>,
}

impl PanelPinState {
    pub fn from_ids(ids: impl IntoIterator<Item = String>) -> Self {
        Self {
            unpinned: ids.into_iter().collect(),
        }
    }

    pub fn contains_unpinned(&self, id: &str) -> bool {
        self.unpinned.iter().any(|entry| entry == id)
    }

    pub fn is_pinned(&self, id: &str) -> bool {
        id == FIXED_PANEL_ID || !self.contains_unpinned(id)
    }

    pub fn unpinned_ids(&self) -> &[String] {
        &self.unpinned
    }
}

/// Complete shell input needed for one native render.
#[derive(Debug, Clone, PartialEq)]
pub struct SidebarState {
    pub collapsed: bool,
    pub drawer: bool,
    pub width: f32,
    /// Width frozen while a non-drawer collapse fades; prevents mid-slide reflow.
    pub last_wide_width: f32,
    /// Whether the 150ms collapse fade has settled. Cold collapsed renders start true.
    pub settled: bool,
    /// Whether a live collapse should animate the rail entrance.
    pub animate_rail: bool,
    pub windows_titlebar: bool,
    pub darwin_desktop: bool,
    pub fullscreen: bool,
    pub active_panel_id: Option<String>,
    pub can_start_session: bool,
    pub more_open: bool,
    pub pointer_inside: bool,
    pub has_entry_actions: bool,
    pub pins: PanelPinState,
    pub build_version: Option<String>,
    pub new_session_shortcut: Option<String>,
    pub new_session_shortcut_keys: Vec<String>,
    pub toggle_shortcut: Option<String>,
    pub toggle_shortcut_keys: Vec<String>,
    pub copied_toast: bool,
}

impl Default for SidebarState {
    fn default() -> Self {
        Self {
            collapsed: false,
            drawer: false,
            width: DEFAULT_WIDTH_PX,
            last_wide_width: DEFAULT_WIDTH_PX,
            settled: false,
            animate_rail: false,
            windows_titlebar: false,
            darwin_desktop: false,
            fullscreen: false,
            active_panel_id: None,
            can_start_session: true,
            more_open: false,
            pointer_inside: false,
            has_entry_actions: true,
            pins: PanelPinState::default(),
            build_version: None,
            new_session_shortcut: None,
            new_session_shortcut_keys: Vec::new(),
            toggle_shortcut: None,
            toggle_shortcut_keys: Vec::new(),
            copied_toast: false,
        }
    }
}

impl SidebarState {
    /// `wide = drawer || (windowsTitlebar ? !collapsed : !collapsed || !settled)`.
    pub fn is_wide(&self) -> bool {
        effective_wide(
            self.collapsed,
            self.drawer,
            self.settled,
            self.windows_titlebar,
        )
    }

    pub fn toggle_collapsed(&mut self) {
        if !self.collapsed {
            self.last_wide_width = self.width;
        }
        self.collapsed = !self.collapsed;
        self.settled = false;
        self.animate_rail = self.collapsed;
        if self.collapsed {
            self.more_open = false;
        }
    }

    pub fn settle_collapse(&mut self) {
        if self.collapsed {
            self.settled = true;
        }
    }

    pub fn select_panel(&mut self, id: impl Into<String>) {
        self.active_panel_id = Some(id.into());
        self.more_open = false;
    }

    /// Exact source filter: fixed panel, or every row while the actions list is absent,
    /// or rows not present in the unpinned id list.
    pub fn visible_pinned_panels<'a>(
        &self,
        panels: &'a [SidebarPanelMetadata],
    ) -> Vec<&'a SidebarPanelMetadata> {
        panels
            .iter()
            .filter(|panel| {
                panel.id == FIXED_PANEL_ID
                    || !self.has_entry_actions
                    || !self.pins.contains_unpinned(&panel.id)
            })
            .collect()
    }

    pub fn more_entries(&self, panels: &[SidebarPanelMetadata]) -> Vec<SidebarPanelActionEntry> {
        panels
            .iter()
            .filter(|panel| panel.id != FIXED_PANEL_ID)
            .map(|panel| SidebarPanelActionEntry {
                id: panel.id.clone(),
                label: panel.label.clone(),
                pinned: !self.pins.contains_unpinned(&panel.id),
                active: Some(state_active(self, &panel.id)),
            })
            .collect()
    }
}

fn state_active(state: &SidebarState, id: &str) -> bool {
    state.active_panel_id.as_deref() == Some(id)
}

/// User/shell intents. Analytics are distinct actions so reducers can preserve
/// the source ordering: track first, then navigate or start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarAction {
    ToggleSidebar,
    StartSession(Option<String>),
    SelectPanel(String),
    SetPinned { id: String, pinned: bool },
    ToggleMoreMenu,
    DismissMoreMenu,
    CopyBuildVersion(String),
    TrackEntryClick(SidebarMenuClick),
    ExpandSidebarRequest,
}

/// Native action sink. Unlike the copied React tree, callbacks do not need a
/// DOM event or element; the integrating shell owns focus and window chrome.
pub type Dispatch = Rc<dyn Fn(SidebarAction)>;

type PanelIconFactory = Rc<dyn Fn(&str, f32, bool) -> AnyElement>;
type PanelTrailingFactory = Rc<dyn Fn(&str, bool, bool) -> AnyElement>;
type PanelActionsFactory = Rc<dyn Fn(SidebarPanelActionsOwnerProps) -> AnyElement>;
type SessionActionLayer = Rc<dyn Fn(AnyElement) -> AnyElement>;

/// Elements and factory renderers supplied by the slot composition layer.
#[derive(Default)]
pub struct SidebarSlots {
    pub brand_mark: Option<AnyElement>,
    pub brand_name: Option<AnyElement>,
    pub workspaces: Option<AnyElement>,
    pub settings: Option<AnyElement>,
    /// Footer actions stack above Settings in both widths.
    pub footer_actions: Vec<AnyElement>,
    pub toggle_badge: Option<AnyElement>,
    pub panel_icon: Option<PanelIconFactory>,
    pub panel_trailing: Option<PanelTrailingFactory>,
    pub panel_actions: Option<PanelActionsFactory>,
    /// HOC occupants around the New-session row content, innermost-first.
    pub session_action_layers: Vec<SessionActionLayer>,
}

fn empty_slot_element() -> AnyElement {
    div().into_any_element()
}

fn render_panel_icon(
    factory: &Option<PanelIconFactory>,
    id: &str,
    size: f32,
    active: bool,
) -> AnyElement {
    factory
        .as_ref()
        .map_or_else(empty_slot_element, |render| render(id, size, active))
}

fn render_panel_trailing(
    factory: &Option<PanelTrailingFactory>,
    id: &str,
    wide: bool,
    active: bool,
) -> AnyElement {
    factory
        .as_ref()
        .map_or_else(empty_slot_element, |render| render(id, wide, active))
}

struct LabelTooltip(SharedString);

impl Render for LabelTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .rounded(px(radius::SM))
            .px(px(8.0))
            .py(px(4.0))
            .text_size(px(12.0))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .child(self.0.clone())
    }
}

fn track(
    dispatch: &Dispatch,
    menu_name: crate::units::u168c::SidebarAnalyticsEntry,
    position: SidebarAnalyticsPosition,
) {
    dispatch(SidebarAction::TrackEntryClick(SidebarMenuClick {
        menu_name,
        position: Some(position),
    }));
}

fn start_session(dispatch: &Dispatch, position: SidebarAnalyticsPosition) {
    track(
        dispatch,
        crate::units::u168c::SidebarAnalyticsEntry::NewSession,
        position,
    );
    dispatch(SidebarAction::StartSession(None));
}

/// Window-chrome controls for the fully hidden sidebar (`shell.leading`).
/// Web shows only the opener; Desktop also retains New Session while access allows it.
pub fn render_header_leading_controls(
    can_start_session: bool,
    desktop: bool,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let open_label: SharedString = t(locale, "toggle.open").into();
    let new_label: SharedString = t(locale, "session.new.label").into();
    let d_toggle = Rc::clone(dispatch);
    let d_new = Rc::clone(dispatch);

    let mut row = div().flex().items_center().gap(px(8.0)).child(
        div()
            .id("sidebar-leading-toggle")
            .flex()
            .items_center()
            .justify_center()
            .w(px(28.0))
            .h(px(28.0))
            .rounded(px(radius::SM))
            .cursor_pointer()
            .text_color(p.alias_label_secondary)
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .tooltip(move |_, cx| cx.new(|_| LabelTooltip(open_label.clone())).into())
            .on_click(move |_, _, _| d_toggle(SidebarAction::ToggleSidebar))
            .child(icon("panel-left-outline").size(16.0)),
    );

    if desktop && can_start_session {
        row = row.child(
            div()
                .id("sidebar-leading-new-session")
                .flex()
                .items_center()
                .justify_center()
                .w(px(28.0))
                .h(px(28.0))
                .rounded(px(radius::SM))
                .cursor_pointer()
                .text_color(p.alias_label_secondary)
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .tooltip(move |_, cx| cx.new(|_| LabelTooltip(new_label.clone())).into())
                .on_click(move |_, _, _| start_session(&d_new, SidebarAnalyticsPosition::Titlebar))
                .child(icon("new-chat-outline").size(16.0)),
        );
    }

    row
}

fn toggle_control(
    wide: bool,
    windows_titlebar: bool,
    label: SharedString,
    badge: Option<AnyElement>,
    dispatch: Dispatch,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let control = if wide || windows_titlebar { 28.0 } else { 36.0 };
    let icon_size = if wide || windows_titlebar { 16.0 } else { 18.0 };
    let group: SharedString = "sidebar-rail-toggle-hover".into();
    let mut button = div()
        .id(if wide {
            "sidebar-toggle-btn"
        } else {
            "sidebar-rail-toggle"
        })
        .group(group.clone())
        .relative()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .w(px(control))
        .h(px(control))
        .rounded(px(if wide || windows_titlebar {
            radius::SM
        } else {
            radius::MD
        }))
        .cursor_pointer()
        .text_color(if wide || windows_titlebar {
            p.alias_label_secondary
        } else {
            p.alias_label_primary
        })
        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
        .focusable()
        .tab_index(0)
        .focus_ring_inset(cx)
        .tooltip(move |_, cx| cx.new(|_| LabelTooltip(label.clone())).into())
        .on_click(move |_, _, _| dispatch(SidebarAction::ToggleSidebar));

    if !wide && !windows_titlebar {
        button = button.child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .group_hover(group.clone(), |s| s.opacity(0.0))
                .child(FishLogo::new(24.0).color(p.alias_label_primary)),
        );
        button = button.child(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .opacity(0.0)
                .group_hover(group.clone(), |s| s.opacity(1.0))
                .child(icon("panel-left-outline").size(icon_size)),
        );
    } else {
        button = button.child(icon("panel-left-outline").size(icon_size));
    }
    if !wide {
        if let Some(badge) = badge {
            button = button.child(div().absolute().top(px(0.0)).right(px(0.0)).child(badge));
        }
    }
    button
}

fn copy_version_element(version: &str, child: AnyElement, dispatch: &Dispatch) -> Stateful<Div> {
    let version_action = version.to_owned();
    let dispatch = Rc::clone(dispatch);
    div()
        .id("sidebar-copy-version")
        .flex()
        .cursor_pointer()
        .on_click(move |_, _, _| dispatch(SidebarAction::CopyBuildVersion(version_action.clone())))
        .child(child)
}

fn brand_identity(
    state: &SidebarState,
    brand_mark: Option<AnyElement>,
    brand_name: Option<AnyElement>,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let mut identity = div()
        .flex()
        .items_center()
        .gap(px(5.0))
        .h(px(24.0))
        .min_w_0();

    let mark = if let Some(mark) = brand_mark {
        mark
    } else {
        let fish = FishLogo::new(24.0).into_any_element();
        if let Some(version) = &state.build_version {
            copy_version_element(version, fish, dispatch).into_any_element()
        } else {
            fish
        }
    };
    identity = identity.child(div().flex_none().flex().items_center().child(mark));

    let name = if let Some(name) = brand_name {
        name
    } else if let Some(version) = &state.build_version {
        let title = t(locale, "brand.localBuild");
        let content = div()
            .flex()
            .flex_col()
            .items_start()
            .justify_center()
            .gap(px(1.0))
            .h(px(24.0))
            .child(div().text_size(px(12.0)).line_height(px(13.0)).child(title))
            .child(
                div()
                    .h(px(10.0))
                    .px(px(3.0))
                    .rounded(px(2.0))
                    .bg(p.alias_label_primary)
                    .text_color(p.alias_label_primary_inverted)
                    .text_size(px(6.0))
                    .line_height(px(10.0))
                    .font_weight(FontWeight::MEDIUM)
                    .child(version.clone()),
            )
            .into_any_element();
        copy_version_element(version, content, dispatch).into_any_element()
    } else {
        div()
            .text_size(px(17.0))
            .whitespace_nowrap()
            .child(t(locale, "brand.localBuild"))
            .into_any_element()
    };

    identity.child(
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .min_w_0()
            .h(px(24.0))
            .text_size(px(18.0))
            .font_weight(FontWeight::SEMIBOLD)
            .line_height(px(24.0))
            .child(name),
    )
}

fn new_session_button(
    wide: bool,
    windows_titlebar: bool,
    label: SharedString,
    row_label: SharedString,
    shortcut: Option<String>,
    dispatch: Dispatch,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let group: SharedString = "sidebar-new-session-hover".into();
    let mut button = div()
        .id(if wide {
            "sidebar-new-session"
        } else {
            "sidebar-rail-new-session"
        })
        .group(group.clone())
        .relative()
        .flex()
        .items_center()
        .justify_center()
        .min_w_0()
        .h(px(if wide {
            geometry::NEW_SESSION_HEIGHT
        } else if windows_titlebar {
            28.0
        } else {
            36.0
        }))
        .rounded(px(radius::MD))
        .cursor_pointer()
        .text_color(p.alias_label_primary)
        .text_size(px(14.0))
        .font_weight(FontWeight::MEDIUM)
        .line_height(px(geometry::NEW_SESSION_LINE_HEIGHT))
        .overflow_hidden()
        .focusable()
        .tab_index(0)
        .focus_ring_inset(cx)
        .tooltip(move |_, cx| cx.new(|_| LabelTooltip(label.clone())).into())
        .on_click(move |_, _, _| {
            let position = if windows_titlebar && !wide {
                SidebarAnalyticsPosition::Titlebar
            } else {
                SidebarAnalyticsPosition::Sidebar
            };
            start_session(&dispatch, position);
        });

    if wide {
        button = button
            .flex_1()
            .px(px(geometry::NEW_SESSION_PADDING_X))
            .py(px(geometry::NEW_SESSION_PADDING_Y))
            .border(px(geometry::NEW_SESSION_BORDER))
            .border_color(p.alias_border_l3)
            .bg(if cx.theme().platform.has_vibrancy() {
                p.specific_sidebar_glass_fill
            } else {
                p.alias_button_elevated_fill
            })
            .hover(move |s| {
                s.bg(if cx.theme().platform.has_vibrancy() {
                    p.specific_sidebar_glass_hover
                } else {
                    p.alias_button_floating_hover
                })
            });
    } else {
        button = button
            .flex_none()
            .w(px(if windows_titlebar { 28.0 } else { 36.0 }))
            .border_color(gpui_transparent())
            .bg(if cx.theme().platform.has_vibrancy() {
                p.specific_sidebar_glass_collapsed_fill
            } else {
                gpui_transparent()
            })
            .hover(move |s| {
                s.bg(if cx.theme().platform.has_vibrancy() {
                    p.specific_sidebar_glass_collapsed_hover
                } else {
                    p.alias_interactive_bg_hover
                })
            });
    }

    let mut content = div()
        .flex()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .min_w_0()
        .child(icon("new-chat-outline").size(if wide {
            14.0
        } else if windows_titlebar {
            16.0
        } else {
            18.0
        }));
    if wide {
        content = content.child(
            div()
                .max_w(px(200.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .child(row_label),
        );
    }
    button = button.child(content);

    if wide {
        if let Some(shortcut) = shortcut {
            button = button.child(
                div()
                    .flex_none()
                    .opacity(0.0)
                    .group_hover(group, |s| s.opacity(1.0))
                    .text_size(px(11.0))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(p.alias_label_tertiary)
                    .child(shortcut),
            );
        }
    }
    button
}

fn gpui_transparent() -> dsh_ui_prelude::gpui::Rgba {
    dsh_ui_prelude::gpui::Rgba {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    }
}

fn panel_row(
    state: &SidebarState,
    panel: &SidebarPanelMetadata,
    wide: bool,
    locale: Locale,
    icon_factory: &Option<PanelIconFactory>,
    trailing_factory: &Option<PanelTrailingFactory>,
    dispatch: &Dispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let active = state_active(state, &panel.id);
    let id = panel.id.clone();
    let label: SharedString = panel.label.clone().into();
    let group: SharedString = format!("sidebar-panel-row-{}", panel.id).into();
    let entry = official_entry(&panel.id);
    let d_open = Rc::clone(dispatch);

    let mut button = div()
        .id(ElementId::Name(SharedString::from(format!(
            "sidebar-panel-button-{}",
            panel.id
        ))))
        .flex()
        .items_center()
        .gap(px(geometry::LABEL_GAP))
        .min_h(px(32.0))
        .rounded(px(radius::MD))
        .text_color(p.alias_label_primary)
        .cursor_pointer()
        .focusable()
        .tab_index(0)
        .focus_ring_inset(cx)
        .tooltip(move |_, cx| cx.new(|_| LabelTooltip(label.clone())).into())
        .on_click(move |_, _, _| {
            if let Some(entry) = entry {
                track(&d_open, entry, SidebarAnalyticsPosition::Sidebar);
            }
            d_open(SidebarAction::SelectPanel(id.clone()));
        });

    if wide {
        button = button
            .w_full()
            .min_w_0()
            .py(px(5.0))
            .pl(px(geometry::ROW_PADDING - geometry::PAINT_INSET))
            .pr(px(7.0));
    } else {
        button = button.w(px(36.0)).h(px(36.0)).justify_center().p(px(0.0));
    }

    button = button.child(render_panel_icon(
        icon_factory,
        &panel.id,
        if wide { 16.0 } else { 18.0 },
        active,
    ));
    if wide {
        button = button.child(
            div()
                .min_w_0()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .truncate()
                .child(panel.label.clone()),
        );
    }
    button = button.child(
        div()
            .flex_none()
            .flex()
            .items_center()
            .text_size(px(12.0))
            .line_height(px(18.0))
            .text_color(p.alias_label_tertiary)
            .when(!wide, |s| s.absolute().top(px(5.0)).right(px(5.0)))
            .child(render_panel_trailing(
                trailing_factory,
                &panel.id,
                wide,
                active,
            )),
    );

    let mut wrapper = div()
        .id(ElementId::Name(SharedString::from(format!(
            "sidebar-panel-{}",
            panel.id
        ))))
        .group(group.clone())
        .relative()
        .flex()
        .rounded(px(radius::MD))
        .when(active, |s| s.bg(p.alias_interactive_bg_hover))
        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
        .child(button);

    let can_unpin = wide && state.has_entry_actions && panel.id != FIXED_PANEL_ID;
    if can_unpin {
        let id_unpin = panel.id.clone();
        let d_unpin = Rc::clone(dispatch);
        let unpin_label: SharedString =
            t_fmt(locale, "panels.unpin", &[("name", &panel.label)]).into();
        wrapper = wrapper.child(
            div()
                .id(ElementId::Name(SharedString::from(format!(
                    "sidebar-unpin-{}",
                    panel.id
                ))))
                .absolute()
                .top(px(2.0))
                .right(px(0.0))
                .flex()
                .items_center()
                .justify_center()
                .w(px(28.0))
                .h(px(28.0))
                .rounded(px(radius::SM))
                .opacity(0.0)
                .group_hover(group, |s| s.opacity(1.0))
                .focus(|s| s.opacity(1.0))
                .cursor_pointer()
                .text_color(p.alias_label_caption)
                .tooltip(move |_, cx| cx.new(|_| LabelTooltip(unpin_label.clone())).into())
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    d_unpin(SidebarAction::SetPinned {
                        id: id_unpin.clone(),
                        pinned: false,
                    })
                })
                .child(icon("pin-fill").size(14.0)),
        );
    }
    wrapper.into_any_element()
}

fn more_menu_contents(
    state: &SidebarState,
    panels: &[SidebarPanelMetadata],
    factory: &Option<PanelActionsFactory>,
    dispatch: &Dispatch,
    cx: &App,
) -> AnyElement {
    let entries = state.more_entries(panels);
    let registered_ids: Vec<String> = panels.iter().map(|panel| panel.id.clone()).collect();
    let d_open = Rc::clone(dispatch);
    let d_pin = Rc::clone(dispatch);
    let d_dismiss = Rc::clone(dispatch);
    let props = SidebarPanelActionsOwnerProps {
        entries,
        on_open: Rc::new(move |id| {
            if let Some(entry) = official_entry(&id) {
                track(&d_open, entry, SidebarAnalyticsPosition::SidebarMore);
            }
            if registered_ids.iter().any(|candidate| candidate == &id) {
                d_open(SidebarAction::SelectPanel(id));
            }
        }),
        on_pinned_change: Rc::new(move |id, pinned| {
            d_pin(SidebarAction::SetPinned { id, pinned });
        }),
        on_dismiss: Rc::new(move || {
            d_dismiss(SidebarAction::DismissMoreMenu);
        }),
    };
    if let Some(factory) = factory {
        return factory(props);
    }

    // Integration fallback: the real rows are owned by `sidebar.panellist.actions`
    // (ui-entry-customization). An absent factory means the composition layer has
    // not wired that occupant, so the shell intentionally renders an empty menu
    // rather than inventing foreign row behavior.
    let p = cx.theme().palette;
    div()
        .flex()
        .flex_col()
        .w(px(288.0))
        .max_w_full()
        .gap(px(2.0))
        .p(px(4.0))
        .rounded(px(radius::MD))
        .bg(p.alias_bg_layer_2)
        .border_1()
        .border_color(p.alias_border_l2)
        .into_any_element()
}

/// Render the left sidebar column (expanded wide layout or the settled 56px rail).
pub fn render_sidebar_root(
    state: &SidebarState,
    panels: &[SidebarPanelMetadata],
    slots: SidebarSlots,
    nav_scroll: &ScrollHandle,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Stateful<Div> {
    let SidebarSlots {
        brand_mark,
        brand_name,
        workspaces,
        settings,
        footer_actions,
        toggle_badge,
        panel_icon,
        panel_trailing,
        panel_actions,
        session_action_layers,
    } = slots;

    let p = cx.theme().palette;
    let wide = state.is_wide();
    let collapsed_layout = !wide;
    let windows_caption_collapsed = state.windows_titlebar && collapsed_layout;
    let darwin = state.darwin_desktop || cx.theme().platform.has_vibrancy();
    let toggle_label: SharedString = if state.collapsed {
        t(locale, "toggle.open")
    } else {
        t(locale, "toggle.collapse")
    }
    .into();

    let mut root = div()
        .id("sidebar-root")
        .relative()
        .flex()
        .flex_col()
        .h_full()
        .w(px(if wide {
            if !state.drawer && state.collapsed {
                state.last_wide_width
            } else {
                state.width
            }
        } else {
            RAIL_WIDTH_PX
        }))
        .bg(if darwin && !state.drawer {
            gpui_transparent()
        } else {
            p.specific_sidebar_fill
        })
        .text_color(p.alias_label_primary)
        .text_size(px(geometry::FONT_SIZE));

    if wide {
        root = root
            .px(px(geometry::INLINE_PADDING))
            .py(px(geometry::BLOCK_PADDING));
    } else if state.windows_titlebar {
        root = root.p(px(0.0));
    } else {
        root = root
            .pt(px(geometry::RAIL_PADDING_TOP))
            .pb(px(geometry::RAIL_PADDING_BOTTOM))
            .px(px(geometry::RAIL_PADDING_X))
            .items_center();
    }

    // macOS hiddenInset titlebar strip: it shares the traffic-light row and keeps
    // the toggle at the sidebar's top-right (or left in fullscreen).
    if darwin {
        let toggle = toggle_control(
            wide,
            state.windows_titlebar,
            toggle_label.clone(),
            None,
            Rc::clone(dispatch),
            cx,
        );
        let strip = div()
            .flex_none()
            .flex()
            .items_center()
            .when(state.fullscreen, |s| s.justify_start())
            .when(!state.fullscreen, |s| s.justify_end())
            .h(px(geometry::TOP_STRIP_HEIGHT))
            .mt(px(-geometry::BLOCK_PADDING))
            .mx(px(-geometry::INLINE_PADDING))
            .pl(px(12.0))
            .pr(px(12.0))
            .pb(px(2.0))
            .child(toggle);
        root = root.child(strip);
    }

    // Logo row.
    let mut logo_row = div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(geometry::LOGO_ROW_GAP))
        .overflow_hidden();
    if darwin {
        logo_row = logo_row.mt(px(-geometry::TOP_STRIP_LOGO_OVERLAP));
    }
    if wide {
        logo_row = logo_row.justify_end();
        if state.windows_titlebar {
            logo_row = logo_row.h(px(40.0));
        } else {
            logo_row = logo_row
                .h(px(geometry::LOGO_ROW_HEIGHT))
                .pl(px(8.0))
                .py(px(8.0));
        }
    } else if windows_caption_collapsed {
        logo_row = logo_row.h(px(0.0)).justify_start();
    } else {
        logo_row = logo_row
            .h(px(36.0))
            .mb(px(geometry::RAIL_GAP))
            .justify_start();
    }

    if wide {
        let identity = brand_identity(state, brand_mark, brand_name, locale, dispatch, cx);
        let brand_is_button = !darwin && state.can_start_session;
        let mut brand = div()
            .id("sidebar-brand")
            .when(state.windows_titlebar, |s| s.pl(px(8.0)))
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .overflow_hidden()
            .text_color(p.alias_label_primary)
            .child(identity);
        if brand_is_button {
            let d_brand = Rc::clone(dispatch);
            brand = brand.cursor_pointer().on_click(move |_, _, _| {
                start_session(&d_brand, SidebarAnalyticsPosition::Sidebar)
            });
        }
        logo_row = logo_row.child(brand);
    }

    if !darwin {
        logo_row = logo_row.child(toggle_control(
            wide,
            state.windows_titlebar,
            toggle_label,
            if wide { None } else { toggle_badge },
            Rc::clone(dispatch),
            cx,
        ));
    }
    root = root.child(logo_row);

    // New Session row; access snapshots that exclude session/create omit it entirely.
    if state.can_start_session {
        let shortcut = state.new_session_shortcut.clone();
        let label: SharedString = t(locale, "session.new.label").into();
        let row_label: SharedString = t(locale, "session.new").into();
        let button = new_session_button(
            wide,
            state.windows_titlebar,
            label,
            row_label,
            shortcut,
            Rc::clone(dispatch),
            cx,
        )
        .into_any_element();
        let content = session_action_layers
            .iter()
            .fold(button, |content, layer| layer(content));
        let mut row = div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(content);
        if wide {
            row = row
                .mx(px(geometry::PAINT_INSET + 1.0))
                .mb(px(6.0))
                .when(state.windows_titlebar, |s| s.mt(px(6.0)));
        } else {
            row = row
                .flex_col()
                .items_start()
                .gap(px(4.0))
                .mb(px(geometry::RAIL_GAP));
        }
        root = root.child(row);
    }

    // One viewport owns global navigation and the workspace region; primary controls
    // and the foot never scroll with it.
    let mut scroll_region = div()
        .mt(if wide { px(4.0) } else { px(0.0) })
        .relative()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col();
    let mut scroll_area = div()
        .id("sidebar-scroll-area")
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .overflow_y_scroll()
        .track_scroll(nav_scroll);
    if wide {
        scroll_area = scroll_area.child(div().flex_none().h(px(8.0)));
    }
    if !panels.is_empty() && !windows_caption_collapsed {
        let mut panel_list = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(if wide { 2.0 } else { 12.0 }))
            .mb(px(if wide { 8.0 } else { 12.0 }));
        if wide {
            panel_list = panel_list.w_full();
        } else {
            panel_list = panel_list.items_center();
        }

        for panel in state.visible_pinned_panels(panels) {
            panel_list = panel_list.child(panel_row(
                state,
                panel,
                wide,
                locale,
                &panel_icon,
                &panel_trailing,
                dispatch,
                cx,
            ));
        }

        if state.has_entry_actions {
            let d_more = Rc::clone(dispatch);
            let more_label: SharedString = t(locale, "panels.more").into();
            let mut more = div()
                .id(if wide {
                    "sidebar-more-btn"
                } else {
                    "sidebar-rail-more-btn"
                })
                .flex()
                .items_center()
                .gap(px(geometry::LABEL_GAP))
                .min_h(px(32.0))
                .rounded(px(radius::MD))
                .when(state.more_open, |s| s.bg(p.alias_interactive_bg_hover))
                .cursor_pointer()
                .text_color(p.alias_label_primary)
                .focusable()
                .tab_index(0)
                .focus_ring_inset(cx)
                .tooltip(move |_, cx| cx.new(|_| LabelTooltip(more_label.clone())).into())
                .on_click(move |_, _, _| {
                    track(
                        &d_more,
                        crate::units::u168c::SidebarAnalyticsEntry::More,
                        SidebarAnalyticsPosition::Sidebar,
                    );
                    d_more(SidebarAction::ToggleMoreMenu);
                })
                .child(icon("apps-add-outline").size(if wide { 16.0 } else { 18.0 }));
            if wide {
                more = more
                    .w_full()
                    .py(px(5.0))
                    .px(px(geometry::ROW_PADDING - geometry::PAINT_INSET))
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .child(t(locale, "panels.more")),
                    );
            } else {
                more = more.w(px(36.0)).h(px(36.0)).justify_center().p(px(0.0));
            }
            let mut more_anchor = div().relative().flex().flex_col().child(more);
            if state.more_open {
                let d_outside = Rc::clone(dispatch);
                let menu = div()
                    .id("sidebar-more-menu")
                    .absolute()
                    .top(dsh_ui_prelude::gpui::relative(1.0))
                    .left_0()
                    .mt(px(4.0))
                    .child(more_menu_contents(
                        state,
                        panels,
                        &panel_actions,
                        dispatch,
                        cx,
                    ))
                    .on_mouse_down_out(move |_, _, _| {
                        d_outside(SidebarAction::DismissMoreMenu);
                    });
                more_anchor = more_anchor.child(dsh_ui_prelude::gpui::deferred(menu));
            }
            panel_list = panel_list.child(more_anchor);
        }
        scroll_area = scroll_area.child(panel_list);
    }
    if wide {
        scroll_area = scroll_area.child(div().flex_none().h(px(2.0)));
    }

    let mut region = div()
        .min_h_0()
        .min_w_0()
        .w_full()
        .flex()
        .flex_col()
        .when(collapsed_layout, |s| s.flex_1());
    if !windows_caption_collapsed {
        if let Some(workspaces) = workspaces {
            region = region.child(workspaces);
        }
    }
    scroll_area = scroll_area.child(region);
    scroll_region = scroll_region.child(scroll_area);

    // Bottom fade is present only in the expanded non-vibrancy shell.
    if wide && !darwin {
        scroll_region = scroll_region.child(
            div()
                .absolute()
                .bottom_0()
                .left_0()
                .right_0()
                .h(px(24.0))
                .bg(dsh_ui_prelude::gpui::linear_gradient(
                    180.0,
                    dsh_ui_prelude::gpui::linear_color_stop(
                        dsh_ui_prelude::gpui::Hsla::from(p.specific_sidebar_fill).opacity(0.0),
                        0.0,
                    ),
                    dsh_ui_prelude::gpui::linear_color_stop(p.specific_sidebar_fill, 1.0),
                )),
        );
    }
    root = root.child(scroll_region);

    if state.copied_toast {
        root = root.child(
            div()
                .absolute()
                .bottom(px(12.0))
                .left(px(12.0))
                .right(px(12.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(radius::SM))
                .px(px(10.0))
                .py(px(6.0))
                .bg(p.alias_tooltip_bg)
                .text_color(p.alias_tooltip_label)
                .text_size(px(12.0))
                .child(t(locale, "version.copied")),
        );
    }

    // Footer actions stack above Settings in both widths; Windows caption collapse hides them.
    let mut foot = div().flex_none().flex().flex_col();
    if collapsed_layout {
        foot = foot.items_center();
    }
    let mut actions = div().flex_none().min_w_0().w_full().flex();
    if collapsed_layout {
        actions = actions.justify_center().w_auto();
    }
    for action in footer_actions {
        actions = actions.child(action);
    }
    foot = foot.child(actions);
    let mut settings_area = div().flex_none().min_w_0().w_full();
    if collapsed_layout {
        settings_area = settings_area.flex().justify_center().w_auto();
    }
    if let Some(settings) = settings {
        settings_area = settings_area.child(settings);
    }
    foot = foot.child(settings_area);
    if !windows_caption_collapsed {
        root = root.child(foot);
    }

    root
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel(id: &str) -> SidebarPanelMetadata {
        SidebarPanelMetadata {
            id: id.to_string(),
            order: 0,
            label: format!("Label {id}"),
        }
    }

    #[test]
    fn visible_rows_follow_fixed_actions_and_unpinned_rules() {
        let panels = vec![panel("plugins"), panel("schedules"), panel("notes")];
        let mut state = SidebarState {
            has_entry_actions: true,
            pins: PanelPinState::from_ids(["notes".to_string()]),
            ..SidebarState::default()
        };
        assert_eq!(
            state
                .visible_pinned_panels(&panels)
                .iter()
                .map(|row| row.id.as_str())
                .collect::<Vec<_>>(),
            ["plugins", "schedules"]
        );
        state.has_entry_actions = false;
        assert_eq!(state.visible_pinned_panels(&panels).len(), 3);
        state.has_entry_actions = true;
        state.pins = PanelPinState::from_ids(["plugins".to_string()]);
        assert!(
            state
                .visible_pinned_panels(&panels)
                .iter()
                .any(|row| row.id == "plugins")
        );
    }

    #[test]
    fn more_entries_exclude_plugins_and_project_pin_active_state() {
        let panels = vec![panel("plugins"), panel("schedules"), panel("notes")];
        let state = SidebarState {
            active_panel_id: Some("notes".to_string()),
            pins: PanelPinState::from_ids(["notes".to_string()]),
            ..SidebarState::default()
        };
        let rows = state.more_entries(&panels);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].id, "schedules");
        assert!(rows[0].pinned);
        assert_eq!(rows[0].active, Some(false));
        assert_eq!(rows[1].id, "notes");
        assert!(!rows[1].pinned);
        assert_eq!(rows[1].active, Some(true));
    }

    #[test]
    fn translation_uses_namespace_fallback_and_common_brand_key() {
        assert_eq!(t(Locale::En, "session.new"), "New Session");
        assert_eq!(t(Locale::Zh, "toggle.open"), "打开侧边栏");
        assert_eq!(t(Locale::Ja, "brand.localBuild"), "DSHローカルビルド");
        assert_eq!(t(Locale::En, "missing.key"), "");
        assert_eq!(
            t_fmt(Locale::En, "panels.unpin", &[("name", "Notes")]),
            "Unpin Notes from sidebar"
        );
    }
}
