//! Native GPUI left sidebar shell (`sidebar`).
//!
//! Mirrors `packages/client/ui-sidebar/src/client`:
//! - Expanded sidebar column (`padding: 6px 8px`, brand row + toggle, New Session row,
//!   pinned global panel list with unpin affordance, More launcher menu, workspaces slot,
//!   bottom-pinned settings + footer action slots).
//! - Collapsed 56px rail (`padding: 18px 10px 6px`, 36×36 control boxes, whale mark ->
//!   panel-left hover swap, icon-only launchers).
//! - macOS desktop leading header controls (`HeaderLeadingControls`) when the collapsed
//!   column is hidden behind traffic lights.
//! - In-memory `PanelPins` store where `FIXED_PANEL_ID` (`"plugins"`) is always pinned.

pub mod locales;

use std::collections::BTreeSet;
use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    AnyElement, App, Div, ElementId, FontWeight, MouseButton, ScrollHandle, SharedString, Stateful,
    Window, div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale, icon, metrics::radius};

pub const LOCALE_NAMESPACE: &str = "sidebar";
pub const FIXED_PANEL_ID: &str = "plugins";
pub const COLLAPSE_SETTLE_MS: u64 = 150;
pub const RAIL_WIDTH_PX: f32 = 56.0;
pub const RAIL_CONTROL_PX: f32 = 36.0;
pub const DEFAULT_WIDTH_PX: f32 = 260.0;

pub fn t(locale: Locale, key: &str) -> &'static str {
    locales::lookup(locale, key)
        .or_else(|| locales::lookup(Locale::En, key))
        .unwrap_or("")
}

pub fn t_fmt(locale: Locale, key: &str, vars: &[(&str, &str)]) -> String {
    let mut s = t(locale, key).to_string();
    for (k, v) in vars {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarPanelMetadata {
    pub id: String,
    pub order: i32,
    pub label: String,
    pub icon_glyph: &'static str,
    pub trailing_badge: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PanelPins {
    unpinned: BTreeSet<String>,
}

impl PanelPins {
    pub fn is_pinned(&self, id: &str) -> bool {
        id == FIXED_PANEL_ID || !self.unpinned.contains(id)
    }

    pub fn set_pinned(&mut self, id: &str, pinned: bool) -> bool {
        if id == FIXED_PANEL_ID {
            return false;
        }
        if pinned {
            self.unpinned.remove(id)
        } else {
            self.unpinned.insert(id.to_string())
        }
    }

    pub fn unpinned_ids(&self) -> Vec<String> {
        self.unpinned.iter().cloned().collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct SidebarState {
    pub collapsed: bool,
    pub drawer: bool,
    pub width: f32,
    pub active_panel_id: Option<String>,
    pub can_start_session: bool,
    pub more_open: bool,
    pub pointer_inside: bool,
    pub has_entry_actions: bool,
    pub pins: PanelPins,
    pub build_version: Option<String>,
    pub new_session_shortcut: Option<String>,
    pub toggle_shortcut: Option<String>,
}

impl Default for SidebarState {
    fn default() -> Self {
        Self {
            collapsed: false,
            drawer: false,
            width: DEFAULT_WIDTH_PX,
            active_panel_id: None,
            can_start_session: true,
            more_open: false,
            pointer_inside: false,
            has_entry_actions: false,
            pins: PanelPins::default(),
            build_version: None,
            new_session_shortcut: None,
            toggle_shortcut: None,
        }
    }
}

impl SidebarState {
    pub fn is_wide(&self) -> bool {
        self.drawer || !self.collapsed
    }

    pub fn toggle_collapsed(&mut self) {
        self.collapsed = !self.collapsed;
        if self.collapsed {
            self.more_open = false;
        }
    }

    pub fn select_panel(&mut self, id: impl Into<String>) {
        self.active_panel_id = Some(id.into());
        self.more_open = false;
    }

    pub fn visible_pinned_panels<'a>(
        &self,
        panels: &'a [SidebarPanelMetadata],
    ) -> Vec<&'a SidebarPanelMetadata> {
        let mut out: Vec<&SidebarPanelMetadata> = panels
            .iter()
            .filter(|panel| self.pins.is_pinned(&panel.id))
            .collect();
        out.sort_by_key(|panel| panel.order);
        out
    }

    pub fn unpinned_panels<'a>(
        &self,
        panels: &'a [SidebarPanelMetadata],
    ) -> Vec<&'a SidebarPanelMetadata> {
        let mut out: Vec<&SidebarPanelMetadata> = panels
            .iter()
            .filter(|panel| !self.pins.is_pinned(&panel.id))
            .collect();
        out.sort_by_key(|panel| panel.order);
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SidebarAction {
    ToggleSidebar,
    StartSession(Option<String>),
    SelectPanel(String),
    SelectPanelMore(String),
    SetPinned { id: String, pinned: bool },
    ToggleMoreMenu,
    DismissMoreMenu,
    BrowsePlugins,
    CreatePlugin,
    CopyBuildVersion(String),
}

pub type Dispatch = Rc<dyn Fn(SidebarAction, &mut Window, &mut App)>;

#[derive(Default)]
pub struct SidebarSlots {
    pub brand_mark: Option<AnyElement>,
    pub brand_name: Option<AnyElement>,
    pub workspaces: Option<AnyElement>,
    pub settings: Option<AnyElement>,
    pub footer_actions: Vec<AnyElement>,
}

/// Render the macOS desktop leading header controls shown beside traffic lights
/// when the left sidebar is collapsed.
pub fn render_header_leading_controls(
    can_start_session: bool,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let d_toggle = Rc::clone(dispatch);
    let d_new = Rc::clone(dispatch);

    let mut row = div().flex().items_center().gap(px(4.0)).child(
        div()
            .id("sidebar-leading-toggle")
            .flex()
            .items_center()
            .justify_center()
            .w(px(28.0))
            .h(px(28.0))
            .rounded(px(radius::SM))
            .cursor_pointer()
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                d_toggle(SidebarAction::ToggleSidebar, w, cx);
            })
            .child(
                icon("panel-left-outline")
                    .size(18.0)
                    .color(p.alias_label_secondary),
            ),
    );

    if can_start_session {
        let _new_label = t(locale, "newSession");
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
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    d_new(SidebarAction::StartSession(None), w, cx);
                })
                .child(
                    icon("new-chat-outline")
                        .size(18.0)
                        .color(p.alias_label_secondary),
                ),
        );
    }

    row
}

/// Render the left sidebar column (expanded wide layout or 56px rail).
pub fn render_sidebar_root(
    state: &SidebarState,
    panels: &[SidebarPanelMetadata],
    slots: SidebarSlots,
    _nav_scroll: &ScrollHandle,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let wide = state.is_wide();
    let pinned = state.visible_pinned_panels(panels);

    let mut root = div()
        .id("sidebar-root")
        .flex()
        .flex_col()
        .h_full()
        .w(px(if wide { state.width } else { RAIL_WIDTH_PX }))
        .bg(p.specific_sidebar_fill)
        .text_color(p.alias_label_primary)
        .text_size(px(14.0));

    if wide {
        root = root.px(px(8.0)).py(px(6.0));
    } else {
        root = root.pt(px(18.0)).pb(px(6.0)).px(px(10.0)).items_center();
    }

    // Header / logo row + toggle
    let d_toggle = Rc::clone(dispatch);
    if wide {
        let mut logo_row = div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(40.0))
            .px(px(6.0))
            .mb(px(4.0));

        let mut brand = div().flex().items_center().gap(px(8.0)).min_w_0();
        if let Some(mark) = slots.brand_mark {
            brand = brand.child(mark);
        } else {
            brand = brand.child(
                icon("plugin-pinwheel-outline")
                    .size(20.0)
                    .color(p.alias_brand_primary),
            );
        }
        if let Some(name) = slots.brand_name {
            brand = brand.child(name);
        }
        if let Some(ver) = &state.build_version {
            let v_clone = ver.clone();
            let d_copy = Rc::clone(dispatch);
            brand = brand.child(
                div()
                    .id("sidebar-build-version")
                    .px(px(5.0))
                    .py(px(1.0))
                    .rounded(px(radius::XS))
                    .bg(p.alias_interactive_bg_hover)
                    .text_size(px(10.0))
                    .text_color(p.alias_label_tertiary)
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                        d_copy(SidebarAction::CopyBuildVersion(v_clone.clone()), w, cx);
                    })
                    .child(SharedString::from(ver.clone())),
            );
        }

        logo_row = logo_row.child(brand).child(
            div()
                .id("sidebar-toggle-btn")
                .flex()
                .items_center()
                .justify_center()
                .w(px(28.0))
                .h(px(28.0))
                .rounded(px(radius::SM))
                .cursor_pointer()
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    d_toggle(SidebarAction::ToggleSidebar, w, cx);
                })
                .child(
                    icon("panel-left-outline")
                        .size(18.0)
                        .color(p.alias_label_secondary),
                ),
        );
        root = root.child(logo_row);
    } else {
        root = root.child(
            div()
                .id("sidebar-rail-toggle")
                .flex()
                .items_center()
                .justify_center()
                .w(px(RAIL_CONTROL_PX))
                .h(px(RAIL_CONTROL_PX))
                .mb(px(12.0))
                .rounded(px(radius::SM))
                .cursor_pointer()
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    d_toggle(SidebarAction::ToggleSidebar, w, cx);
                })
                .child(
                    icon("panel-left-outline")
                        .size(20.0)
                        .color(p.alias_label_secondary),
                ),
        );
    }

    // New Session action
    if state.can_start_session {
        let d_new = Rc::clone(dispatch);
        if wide {
            let mut row = div()
                .id("sidebar-new-session")
                .flex()
                .items_center()
                .justify_between()
                .h(px(36.0))
                .px(px(10.0))
                .mb(px(6.0))
                .rounded(px(radius::MD))
                .cursor_pointer()
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    d_new(SidebarAction::StartSession(None), w, cx);
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            icon("new-chat-outline")
                                .size(16.0)
                                .color(p.alias_label_primary),
                        )
                        .child(
                            div()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::MEDIUM)
                                .child(t(locale, "newSession")),
                        ),
                );
            if let Some(sc) = &state.new_session_shortcut {
                row = row.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(p.alias_label_tertiary)
                        .child(SharedString::from(sc.clone())),
                );
            }
            root = root.child(row);
        } else {
            root = root.child(
                div()
                    .id("sidebar-rail-new-session")
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(RAIL_CONTROL_PX))
                    .h(px(RAIL_CONTROL_PX))
                    .mb(px(8.0))
                    .rounded(px(radius::SM))
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                        d_new(SidebarAction::StartSession(None), w, cx);
                    })
                    .child(
                        icon("new-chat-outline")
                            .size(18.0)
                            .color(p.alias_label_primary),
                    ),
            );
        }
    }

    // Global panel list + More launcher
    let mut panel_list = div().flex().flex_col().gap(px(2.0)).mb(px(8.0));
    if wide {
        panel_list = panel_list.w_full();
    } else {
        panel_list = panel_list.items_center();
    }

    for panel in &pinned {
        let active = state.active_panel_id.as_deref() == Some(panel.id.as_str());
        let id_select = panel.id.clone();
        let d_select = Rc::clone(dispatch);
        let can_unpin = wide && state.has_entry_actions && panel.id != FIXED_PANEL_ID;

        if wide {
            let mut row = div()
                .id(ElementId::Name(SharedString::from(format!(
                    "sidebar-panel-{}",
                    panel.id
                ))))
                .flex()
                .items_center()
                .justify_between()
                .h(px(34.0))
                .px(px(10.0))
                .rounded(px(radius::MD))
                .when(active, |s| s.bg(p.alias_interactive_bg_hover))
                .cursor_pointer()
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    d_select(SidebarAction::SelectPanel(id_select.clone()), w, cx);
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .min_w_0()
                        .child(icon(panel.icon_glyph).size(16.0).color(if active {
                            p.alias_label_primary
                        } else {
                            p.alias_label_secondary
                        }))
                        .child(
                            div()
                                .text_size(px(14.0))
                                .text_color(if active {
                                    p.alias_label_primary
                                } else {
                                    p.alias_label_secondary
                                })
                                .truncate()
                                .child(SharedString::from(panel.label.clone())),
                        ),
                );

            let mut trailing = div().flex().items_center().gap(px(4.0));
            if let Some(badge) = &panel.trailing_badge {
                trailing = trailing.child(
                    div()
                        .px(px(5.0))
                        .py(px(1.0))
                        .rounded(px(radius::PILL))
                        .bg(p.alias_interactive_bg_active)
                        .text_size(px(11.0))
                        .text_color(p.alias_label_secondary)
                        .child(SharedString::from(badge.clone())),
                );
            }
            if can_unpin {
                let id_unpin = panel.id.clone();
                let d_unpin = Rc::clone(dispatch);
                trailing = trailing.child(
                    div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "sidebar-unpin-{}",
                            panel.id
                        ))))
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(22.0))
                        .h(px(22.0))
                        .rounded(px(radius::XS))
                        .hover(move |s| s.bg(p.alias_interactive_bg_active))
                        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                            cx.stop_propagation();
                            d_unpin(
                                SidebarAction::SetPinned {
                                    id: id_unpin.clone(),
                                    pinned: false,
                                },
                                w,
                                cx,
                            );
                        })
                        .child(icon("pin-fill").size(12.0).color(p.alias_label_tertiary)),
                );
            }
            row = row.child(trailing);
            panel_list = panel_list.child(row);
        } else {
            panel_list = panel_list.child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "sidebar-rail-panel-{}",
                        panel.id
                    ))))
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(RAIL_CONTROL_PX))
                    .h(px(RAIL_CONTROL_PX))
                    .rounded(px(radius::SM))
                    .when(active, |s| s.bg(p.alias_interactive_bg_hover))
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                        d_select(SidebarAction::SelectPanel(id_select.clone()), w, cx);
                    })
                    .child(icon(panel.icon_glyph).size(18.0).color(if active {
                        p.alias_label_primary
                    } else {
                        p.alias_label_secondary
                    })),
            );
        }
    }

    // More launcher + inline popover menu when open
    if state.has_entry_actions {
        let d_more = Rc::clone(dispatch);
        let more_label = t(locale, "more");
        let more_btn = if wide {
            div()
                .id("sidebar-more-btn")
                .flex()
                .items_center()
                .gap(px(8.0))
                .h(px(34.0))
                .px(px(10.0))
                .rounded(px(radius::MD))
                .when(state.more_open, |s| s.bg(p.alias_interactive_bg_hover))
                .cursor_pointer()
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    d_more(SidebarAction::ToggleMoreMenu, w, cx);
                })
                .child(
                    icon("apps-add-outline")
                        .size(16.0)
                        .color(p.alias_label_secondary),
                )
                .child(
                    div()
                        .text_size(px(14.0))
                        .text_color(p.alias_label_secondary)
                        .child(more_label),
                )
        } else {
            div()
                .id("sidebar-rail-more-btn")
                .flex()
                .items_center()
                .justify_center()
                .w(px(RAIL_CONTROL_PX))
                .h(px(RAIL_CONTROL_PX))
                .rounded(px(radius::SM))
                .cursor_pointer()
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    d_more(SidebarAction::ToggleMoreMenu, w, cx);
                })
                .child(
                    icon("apps-add-outline")
                        .size(18.0)
                        .color(p.alias_label_secondary),
                )
        };
        panel_list = panel_list.child(more_btn);

        if state.more_open {
            let mut menu = div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .p(px(4.0))
                .mt(px(4.0))
                .rounded(px(radius::MD))
                .bg(p.alias_bg_layer_2)
                .border_1()
                .border_color(p.alias_border_l2);

            for panel in panels {
                let is_pinned = state.pins.is_pinned(&panel.id);
                let id_open = panel.id.clone();
                let d_open = Rc::clone(dispatch);
                let id_pin = panel.id.clone();
                let d_pin = Rc::clone(dispatch);

                let mut item = div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "sidebar-more-item-{}",
                        panel.id
                    ))))
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(32.0))
                    .px(px(8.0))
                    .rounded(px(radius::SM))
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                        d_open(SidebarAction::SelectPanel(id_open.clone()), w, cx);
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                icon(panel.icon_glyph)
                                    .size(15.0)
                                    .color(p.alias_label_secondary),
                            )
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .text_color(p.alias_label_primary)
                                    .child(SharedString::from(panel.label.clone())),
                            ),
                    );

                if panel.id != FIXED_PANEL_ID {
                    item = item.child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "sidebar-more-pin-{}",
                                panel.id
                            ))))
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(22.0))
                            .h(px(22.0))
                            .rounded(px(radius::XS))
                            .hover(move |s| s.bg(p.alias_interactive_bg_active))
                            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                cx.stop_propagation();
                                d_pin(
                                    SidebarAction::SetPinned {
                                        id: id_pin.clone(),
                                        pinned: !is_pinned,
                                    },
                                    w,
                                    cx,
                                );
                            })
                            .child(
                                icon(if is_pinned { "pin-fill" } else { "pin-outline" })
                                    .size(12.0)
                                    .color(if is_pinned {
                                        p.alias_brand_primary
                                    } else {
                                        p.alias_label_tertiary
                                    }),
                            ),
                    );
                }
                menu = menu.child(item);
            }
            panel_list = panel_list.child(menu);
        }
    }

    root = root.child(panel_list);

    // Workspaces / sessions scrollable middle region
    let mut region = div().flex_1().min_h_0().w_full().overflow_hidden();
    if let Some(ws) = slots.workspaces {
        region = region.child(ws);
    }
    root = root.child(region);

    // Foot area: settings + footer actions
    let mut foot = div().flex().flex_col().gap(px(4.0)).pt(px(6.0));
    if wide {
        foot = foot.w_full();
    } else {
        foot = foot.items_center();
    }
    if let Some(settings) = slots.settings {
        foot = foot.child(settings);
    }
    for action_el in slots.footer_actions {
        foot = foot.child(action_el);
    }
    root = root.child(foot);

    root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_eight_locales_cover_all_keys() {
        let langs = [
            Locale::En,
            Locale::Zh,
            Locale::Ja,
            Locale::Es,
            Locale::Fr,
            Locale::De,
            Locale::Ru,
            Locale::Pt,
        ];
        for lang in langs {
            for key in locales::KEYS {
                assert!(
                    locales::lookup(lang, key).is_some(),
                    "missing {key} in {lang:?}"
                );
            }
        }
    }

    #[test]
    fn panel_pins_protect_fixed_panel_and_toggle_others() {
        let mut pins = PanelPins::default();
        assert!(pins.is_pinned(FIXED_PANEL_ID));
        assert!(!pins.set_pinned(FIXED_PANEL_ID, false));
        assert!(pins.is_pinned(FIXED_PANEL_ID));

        assert!(pins.set_pinned("schedules", false));
        assert!(!pins.is_pinned("schedules"));
        assert!(!pins.set_pinned("schedules", false));
        assert!(pins.set_pinned("schedules", true));
        assert!(pins.is_pinned("schedules"));
    }

    #[test]
    fn visible_panels_sort_by_order_and_respect_pins() {
        let mut state = SidebarState::default();
        state.pins.set_pinned("schedules", false);
        let panels = vec![
            SidebarPanelMetadata {
                id: "schedules".into(),
                order: 20,
                label: "Schedules".into(),
                icon_glyph: "alarm-clock-outline",
                trailing_badge: None,
            },
            SidebarPanelMetadata {
                id: "plugins".into(),
                order: 10,
                label: "Plugins".into(),
                icon_glyph: "plugin-pinwheel-outline",
                trailing_badge: None,
            },
            SidebarPanelMetadata {
                id: "agents".into(),
                order: 15,
                label: "Agents".into(),
                icon_glyph: "agent-preset-outline",
                trailing_badge: Some("2".into()),
            },
        ];
        let pinned_ids: Vec<&str> = state
            .visible_pinned_panels(&panels)
            .into_iter()
            .map(|p| p.id.as_str())
            .collect();
        assert_eq!(pinned_ids, vec!["plugins", "agents"]);
    }
}
