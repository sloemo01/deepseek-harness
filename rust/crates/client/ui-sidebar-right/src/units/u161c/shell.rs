//! Native GPUI shell chrome for the right sidebar.

use std::rc::Rc;

use dsh_client_ui_dockkit::units::u128a::{
    DockMode, LayoutNode, NodeId, PaneHost, PaneNode, TabId, dock_pane_ids,
};
use dsh_ui_prelude::gpui::{
    self, AnyElement, Context, MouseButton, Render, SharedString, Window, div, prelude::*, px,
};
use dsh_ui_prelude::locale::Catalog;
use dsh_ui_prelude::{ActiveTheme, Locale, icon};

use super::flash::SharedSidebarFlash;
use super::guide_pins::{FIXED_GUIDE_KIND, GuidePins, guide_entry_id};
use crate::units::u161a::locales;
use crate::units::u161b::registry::SidebarRightGuideBox;
use crate::units::u161b::{
    GUIDE_KIND, OpenContentIntent, SidebarRightStore, SurfaceState, can_close_tab,
    create_sidebar_right_store, page_address,
};

fn ui_locale(cx: &dsh_ui_prelude::gpui::App) -> Locale {
    cx.try_global::<Catalog>()
        .map_or(Locale::En, |catalog| catalog.locale())
}

pub fn copy(cx: &dsh_ui_prelude::gpui::App, key: &str) -> SharedString {
    locales::copy(ui_locale(cx), key, &[]).into()
}

/// What the panel reports to the frame: drawn or not, and whether it wants a track.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SidebarRightPresentation {
    pub shown: bool,
    pub track: bool,
    pub fullscreen: bool,
}

/// Compact conversation-header expand affordance. Desktop integration unmounts
/// it while expanded; mobile keeps the box but makes it visually unavailable.
pub struct ExpandButtonView {
    pub expanded: bool,
    pub mobile: bool,
    pub on_expand: Rc<dyn Fn()>,
}

impl Render for ExpandButtonView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let hidden = self.expanded;
        let on_expand = self.on_expand.clone();
        div()
            .id("sidebar-right-expand")
            .flex_none()
            .w(px(28.0))
            .h(px(28.0))
            .p(px(6.0))
            .items_center()
            .justify_center()
            .rounded(px(6.0))
            .cursor_pointer()
            .text_color(p.alias_label_secondary)
            .when(hidden, |this| this.invisible())
            .hover(|style| style.bg(p.alias_interactive_bg_hover))
            .on_mouse_down(MouseButton::Left, move |_, _, _| {
                if !hidden {
                    on_expand();
                }
            })
            .child(icon("panel-left-outline").size(15.0))
    }
}

/// One session subtree retained by the root. In the native composition the
/// session host creates one entity per retained snapshot and toggles `visible`.
pub struct RightbarSessionView {
    pub session_id: String,
    pub selected: bool,
    pub sidebar: gpui::Entity<SidebarRightView>,
}

impl Render for RightbarSessionView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .when(!self.selected, |this| this.hidden())
            .child(self.sidebar.clone())
    }
}

/// Retained session subtrees. Every session stays mounted while its view is
/// retained; only the selected subtree is visible.
pub struct RightbarRootView {
    pub sessions: Vec<gpui::Entity<RightbarSessionView>>,
}

impl Render for RightbarRootView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().children(self.sessions.iter().cloned())
    }
}

/// Right sidebar presentation. Dockkit's pure layout tree is authoritative;
/// this view renders the same two-column strip/pane semantics natively.
pub struct SidebarRightView {
    pub store: SidebarRightStore,
    pub session_id: String,
    pub panel_width: f32,
    pub fullscreen: bool,
    pub narrow_viewport: bool,
    pub flash: SharedSidebarFlash,
    pub guide_entries: Vec<SidebarRightGuideBox>,
    pub guide_pins: GuidePins,
    pub on_report_presentation: Option<Rc<dyn Fn(&str, SidebarRightPresentation)>>,
    last_presentation: Option<SidebarRightPresentation>,
    weak: Option<gpui::WeakEntity<Self>>,
}

impl SidebarRightView {
    pub fn new(
        store: SidebarRightStore,
        session_id: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            store,
            session_id: session_id.into(),
            panel_width: 360.0,
            fullscreen: false,
            narrow_viewport: false,
            flash: std::rc::Rc::new(std::cell::RefCell::new(
                super::flash::SidebarFlashState::new(),
            )),
            guide_entries: Vec::new(),
            guide_pins: GuidePins::new(),
            on_report_presentation: None,
            last_presentation: None,
            weak: Some(cx.weak_entity()),
        }
    }

    pub fn with_seed(
        session_id: impl Into<String>,
        seed: Rc<dyn Fn() -> crate::units::u161b::SidebarRightSeed>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::new(create_sidebar_right_store(seed), session_id, cx)
    }

    fn surface(&self) -> SurfaceState {
        self.store
            .surface(&self.session_id)
            .cloned()
            .unwrap_or_else(crate::units::u161b::create_surface)
    }

    fn pane_body(
        &mut self,
        pane: &PaneNode,
        surface: &SurfaceState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let mut strip = div()
            .flex()
            .items_center()
            .h(px(36.0))
            .pl(px(10.0))
            .pr(px(4.0))
            .gap(px(2.0))
            .border_b_1()
            .border_color(p.alias_border_l1)
            .bg(p.alias_bg_layer_1);
        let session_for_tabs = self.session_id.clone();
        for tab_id in &pane.tabs {
            let Some(tab) = surface.layout.tabs.get(tab_id) else {
                continue;
            };
            let active = pane.active_tab_id.as_ref() == Some(tab_id);
            let closeable = can_close_tab(
                self.store.surface(&self.session_id).unwrap_or(surface),
                tab_id,
            );
            let id = tab_id.clone();
            let session_focus = session_for_tabs.clone();
            let title = if tab.kind == GUIDE_KIND {
                copy(cx, "tab.guide.title").to_string()
            } else {
                tab.title.clone()
            };
            strip = strip.child(
                div()
                    .id(SharedString::from(format!(
                        "sidebar-right-tab-{}",
                        tab_id.0
                    )))
                    .flex()
                    .items_center()
                    .h(px(28.0))
                    .max_w(px(180.0))
                    .px(px(8.0))
                    .gap(px(5.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .text_size(px(12.0))
                    .text_color(if active {
                        p.alias_label_primary
                    } else {
                        p.alias_label_secondary
                    })
                    .when(active, |this| this.bg(p.alias_bg_layer_2))
                    .hover(|style| style.bg(p.alias_interactive_bg_hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            let _ = this.store.focus_tab(&session_focus, id.clone());
                            cx.notify();
                        }),
                    )
                    .child(title)
                    .when(closeable, |this| {
                        let close_id = tab_id.clone();
                        let session_close = session_for_tabs.clone();
                        this.child(
                            div()
                                .id(SharedString::from(format!(
                                    "sidebar-right-close-{}",
                                    close_id.0
                                )))
                                .flex_none()
                                .w(px(18.0))
                                .h(px(18.0))
                                .items_center()
                                .justify_center()
                                .rounded(px(4.0))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _, _, cx| {
                                        let _ =
                                            this.store.close_tab(&session_close, close_id.clone());
                                        cx.notify();
                                    }),
                                )
                                .child(icon("close-outline").size(11.0)),
                        )
                    }),
            );
        }
        strip = strip.child(div().flex_1());
        if pane.host == PaneHost::Dock {
            let pane_id = pane.id.clone();
            let session_split = self.session_id.clone();
            strip = strip.child(
                div()
                    .id(SharedString::from(format!(
                        "sidebar-right-split-{}",
                        pane.id.0
                    )))
                    .w(px(28.0))
                    .h(px(28.0))
                    .items_center()
                    .justify_center()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .hover(|style| style.bg(p.alias_interactive_bg_hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            let _ = this.store.split_pane(
                                &session_split,
                                Some(pane_id.clone()),
                                |_| {},
                            );
                            cx.notify();
                        }),
                    )
                    .child(icon("compare-split-outline").size(15.0)),
            );
            let session_fullscreen = self.session_id.clone();
            let fullscreen_now = surface.layout.mode == DockMode::Fullscreen;
            strip = strip.child(
                div()
                    .id(SharedString::from(format!(
                        "sidebar-right-fullscreen-{}",
                        pane.id.0
                    )))
                    .w(px(28.0))
                    .h(px(28.0))
                    .items_center()
                    .justify_center()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .hover(|style| style.bg(p.alias_interactive_bg_hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            let _ = this.store.set_mode(
                                &session_fullscreen,
                                if fullscreen_now {
                                    DockMode::Push
                                } else {
                                    DockMode::Fullscreen
                                },
                            );
                            cx.notify();
                        }),
                    )
                    .child(icon("fullscreen-outline").size(15.0)),
            );
            let session_collapse = self.session_id.clone();
            strip = strip.child(
                div()
                    .id(SharedString::from(format!(
                        "sidebar-right-collapse-{}",
                        pane.id.0
                    )))
                    .w(px(28.0))
                    .h(px(28.0))
                    .items_center()
                    .justify_center()
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .hover(|style| style.bg(p.alias_interactive_bg_hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            let _ = this.store.set_expanded(&session_collapse, false);
                            cx.notify();
                        }),
                    )
                    .child(icon("panel-left-outline").size(15.0)),
            );
        }

        let active = pane.active_tab_id.clone();
        let body = if let Some(tab_id) = active.and_then(|id| surface.layout.tabs.get(&id).cloned())
        {
            if tab_id.kind == GUIDE_KIND {
                self.guide_element(&tab_id.id, cx).into_any_element()
            } else {
                div()
                    .flex_1()
                    .min_h_0()
                    .p(px(12.0))
                    .text_color(p.alias_label_tertiary)
                    .text_size(px(13.0))
                    .child(if tab_id.title.is_empty() {
                        copy(cx, "tab.unavailable")
                    } else {
                        tab_id.title.clone().into()
                    })
                    .into_any_element()
            }
        } else {
            div()
                .flex_1()
                .items_center()
                .justify_center()
                .text_color(p.alias_label_tertiary)
                .child(copy(cx, "dock.emptyPane"))
                .into_any_element()
        };

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .border_l_1()
            .border_color(p.alias_border_l1)
            .child(strip)
            .child(body)
            .into_any_element()
    }

    fn visible_guide_entries(&self) -> Vec<SidebarRightGuideBox> {
        let unpinned = self.guide_pins.unpinned();
        self.guide_entries
            .iter()
            .filter(|entry| {
                entry.kind == FIXED_GUIDE_KIND
                    || !unpinned.iter().any(|id| id == &guide_entry_id(entry))
            })
            .cloned()
            .collect()
    }

    /// Shipped guide with entry picking wired to the same replace-then-close
    /// occurrence behavior as the browser action chain.
    fn guide_element(&mut self, guide_tab: &TabId, cx: &mut Context<Self>) -> impl IntoElement {
        let entries = self.visible_guide_entries();
        let entries_for_open = entries.clone();
        let session = self.session_id.clone();
        let guide_tab = guide_tab.clone();
        let weak = self.weak.clone();
        let on_open = Rc::new(
            move |kind: &str, _window: &mut Window, app: &mut gpui::App| {
                let Some(entry) = entries_for_open
                    .iter()
                    .find(|entry| entry.kind == kind)
                    .cloned()
                else {
                    return;
                };
                let Some(weak) = &weak else { return };
                let session = session.clone();
                let guide_tab = guide_tab.clone();
                let _ = weak.update(app, |this, cx| {
                    let intent = OpenContentIntent {
                        kind: entry.kind.clone(),
                        content_id: page_address(&entry.kind),
                        title: (entry.title)(),
                        replace_tab: Some(guide_tab.clone()),
                        ..OpenContentIntent::default()
                    };
                    let _ = this.store.open_content(&session, intent, |_| {});
                    let _ = this.store.close_tab(&session, guide_tab.clone());
                    cx.notify();
                });
            },
        );
        super::guide_body::guide_body_element_with_open(
            entries,
            false,
            copy(cx, "tab.guide.more"),
            on_open,
            cx,
        )
    }

    fn node_element(
        &mut self,
        node: &NodeId,
        surface: &SurfaceState,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match surface.layout.nodes.get(node) {
            Some(LayoutNode::Pane(pane)) => self.pane_body(&pane.clone(), surface, cx),
            Some(LayoutNode::Split(split)) => {
                let children: Vec<_> = split
                    .children
                    .iter()
                    .map(|child| self.node_element(child, surface, cx))
                    .collect();
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .children(children)
                    .into_any_element()
            }
            None => div().into_any_element(),
        }
    }
}

impl Render for SidebarRightView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let surface = self.surface();
        let expanded = surface.layout.expanded;
        let viewport_width = f32::from(window.viewport_size().width);
        let fullscreen = surface.layout.mode == DockMode::Fullscreen || viewport_width < 768.0;
        let auto_fullscreen = viewport_width < 768.0;
        let presentation = SidebarRightPresentation {
            shown: expanded,
            track: expanded && !auto_fullscreen,
            fullscreen,
        };
        if self.last_presentation != Some(presentation) {
            self.fullscreen = fullscreen;
            self.last_presentation = Some(presentation);
            if let Some(report) = &self.on_report_presentation {
                report(&self.session_id, presentation);
            }
        }
        let p = cx.theme().palette;
        let width = if fullscreen {
            viewport_width + 1.0
        } else {
            self.panel_width
        };
        let root_id = surface.layout.root_id.clone();
        let content = if expanded {
            self.node_element(&root_id, &surface, cx)
        } else {
            div().into_any_element()
        };
        let pane_count = dock_pane_ids(&surface.layout).len();
        div()
            .id("sidebar-right-panel")
            .h_full()
            .w(px(if expanded { width } else { 0.0 }))
            .min_w_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(p.alias_bg_base)
            .border_l_1()
            .border_color(p.alias_border_l1)
            .text_color(p.alias_label_primary)
            .when(!expanded, |this| this.invisible())
            .child(
                div()
                    .flex()
                    .h(px(0.0))
                    .child(SharedString::from(format!("{pane_count}"))),
            )
            .child(content)
    }
}
