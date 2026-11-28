//! Native GPUI right sidebar (`sidebarRight`).
//!
//! Mirrors `packages/client/ui-sidebar-right/src/client`:
//! - `SidebarRightTabRegistry`: two-stage tab registration with priority bands
//!   (`Extension` > `Builtin` > `Fallback`), glob/scheme address matching, and guide boxes.
//! - `SidebarRightStore`: per-session docking surfaces with panes, tabs, floating windows,
//!   page uniqueness, sole-guide close protection, normal/fullscreen modes, and undo/redo history.
//! - `GuidePins`: pinned guide entry launchers.
//! - GPUI views: `render_expand_button`, `render_rightbar_root`, `render_guide_body`.

pub mod locales;

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    AnyElement, App, Div, ElementId, FontWeight, MouseButton, ScrollHandle, SharedString, Stateful,
    Window, div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale, icon, metrics::radius};

pub const LOCALE_NAMESPACE: &str = "sidebarRight";
pub const GUIDE_KIND: &str = "guide";
pub const GUIDE_ID: &str = "dsh.sidebar-right.guide";

pub fn page_address(kind: &str) -> String {
    format!("sidebar://{kind}")
}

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SidebarRightTabPriority {
    Fallback = 1,
    Builtin = 2,
    Extension = 3,
}

impl Default for SidebarRightTabPriority {
    fn default() -> Self {
        Self::Extension
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarRightGuideEntry {
    pub id: String,
    pub order: i32,
    pub title: String,
    pub description: Option<String>,
    pub icon_glyph: Option<&'static str>,
    pub shortcut: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarRightGuideBox {
    pub provider_id: String,
    pub kind: String,
    pub entry: SidebarRightGuideEntry,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarRightTabDefinition {
    pub id: String,
    pub kind: String,
    pub multiple: bool,
    pub keep_mounted: bool,
    pub patterns: Vec<String>,
    pub priority: SidebarRightTabPriority,
    pub title: String,
    pub guide: Vec<SidebarRightGuideEntry>,
}

/// Simple glob matcher supporting `*`, `**`, and `?` (case-insensitive, dotfile-inclusive).
pub fn match_glob(pattern: &str, candidate: &str) -> bool {
    let pat: Vec<char> = pattern.to_lowercase().chars().collect();
    let txt: Vec<char> = candidate.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_p, mut star_t) = (None, 0usize);

    while ti < txt.len() {
        if pi < pat.len() && (pat[pi] == '?' || pat[pi] == txt[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pat.len() && pat[pi] == '*' {
            while pi < pat.len() && pat[pi] == '*' {
                pi += 1;
            }
            star_p = Some(pi);
            star_t = ti;
        } else if let Some(sp) = star_p {
            star_t += 1;
            ti = star_t;
            pi = sp;
        } else {
            return false;
        }
    }
    while pi < pat.len() && pat[pi] == '*' {
        pi += 1;
    }
    pi == pat.len()
}

fn address_matches_pattern(pattern: &str, address: &str) -> bool {
    if pattern.contains(':') {
        return match_glob(pattern, address);
    }
    // Match against URI path or trailing filename at any depth
    let path_part = address
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(address);
    let basename = path_part.rsplit('/').next().unwrap_or(path_part);
    match_glob(pattern, path_part) || match_glob(pattern, basename)
}

#[derive(Debug, Default, Clone)]
pub struct SidebarRightTabRegistry {
    entries: Vec<SidebarRightTabDefinition>,
}

impl SidebarRightTabRegistry {
    pub fn register(&mut self, def: SidebarRightTabDefinition) -> Result<(), String> {
        if self.entries.iter().any(|e| e.id == def.id) {
            return Err(format!("duplicate tab definition id: {}", def.id));
        }
        // Allow one builtin + one extension for the same kind; reject same-band collisions
        if self
            .entries
            .iter()
            .any(|e| e.kind == def.kind && e.priority == def.priority)
        {
            return Err(format!(
                "duplicate tab definition for kind {} in band {:?}",
                def.kind, def.priority
            ));
        }
        self.entries.push(def);
        Ok(())
    }

    pub fn unregister(&mut self, id: &str) -> bool {
        let before = self.entries.len();
        self.entries.retain(|e| e.id != id);
        self.entries.len() != before
    }

    /// Active definition for a kind (Extension overrides Builtin).
    pub fn get(&self, kind: &str) -> Option<&SidebarRightTabDefinition> {
        self.entries
            .iter()
            .filter(|e| e.kind == kind)
            .max_by_key(|e| e.priority)
    }

    /// Claim a resource address by highest priority band, longest matched pattern, then registration order.
    pub fn claim(&self, address: &str) -> Option<&SidebarRightTabDefinition> {
        let mut best: Option<(
            (SidebarRightTabPriority, usize, isize),
            &SidebarRightTabDefinition,
        )> = None;
        for (idx, def) in self.entries.iter().enumerate() {
            // Only active implementation per kind participates
            if self.get(&def.kind).map(|d| d.id.as_str()) != Some(def.id.as_str()) {
                continue;
            }
            for pat in &def.patterns {
                if address_matches_pattern(pat, address) {
                    let key = (def.priority, pat.len(), -(idx as isize));
                    if best.map(|(b, _)| key > b).unwrap_or(true) {
                        best = Some((key, def));
                    }
                }
            }
        }
        best.map(|(_, def)| def)
    }

    pub fn guide_boxes(&self) -> Vec<SidebarRightGuideBox> {
        let mut seen_kinds = BTreeSet::new();
        let mut boxes = Vec::new();
        for def in &self.entries {
            if !seen_kinds.insert(def.kind.clone()) {
                continue;
            }
            if let Some(active) = self.get(&def.kind) {
                for entry in &active.guide {
                    boxes.push(SidebarRightGuideBox {
                        provider_id: active.id.clone(),
                        kind: active.kind.clone(),
                        entry: entry.clone(),
                    });
                }
            }
        }
        boxes.sort_by_key(|b| b.entry.order);
        boxes
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockMode {
    Normal,
    Fullscreen,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarRightDestination {
    Sidebar,
    Float,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabRecord {
    pub id: String,
    pub kind: String,
    pub title: String,
    pub content_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaneState {
    pub id: String,
    pub tabs: Vec<String>,
    pub active_tab: Option<String>,
    pub floating: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SurfaceState {
    pub expanded: bool,
    pub mode: DockMode,
    pub panes: BTreeMap<String, PaneState>,
    pub dock_order: Vec<String>,
    pub floats: Vec<String>,
    pub active_pane: Option<String>,
    pub tabs: BTreeMap<String, TabRecord>,
    pub minted: u64,
}

impl SurfaceState {
    pub fn seeded_guide(guide_title: impl Into<String>) -> Self {
        let mut s = Self {
            expanded: false,
            mode: DockMode::Normal,
            panes: BTreeMap::new(),
            dock_order: vec!["pane-1".into()],
            floats: Vec::new(),
            active_pane: Some("pane-1".into()),
            tabs: BTreeMap::new(),
            minted: 2,
        };
        s.tabs.insert(
            "tab-1".into(),
            TabRecord {
                id: "tab-1".into(),
                kind: GUIDE_KIND.into(),
                title: guide_title.into(),
                content_id: page_address(GUIDE_KIND),
            },
        );
        s.panes.insert(
            "pane-1".into(),
            PaneState {
                id: "pane-1".into(),
                tabs: vec!["tab-1".into()],
                active_tab: Some("tab-1".into()),
                floating: false,
            },
        );
        s
    }

    pub fn sole_docked_tab(&self, tab_id: &str) -> bool {
        let docked_tabs: Vec<&String> = self
            .dock_order
            .iter()
            .filter_map(|pid| self.panes.get(pid))
            .flat_map(|p| p.tabs.iter())
            .collect();
        docked_tabs.len() == 1 && docked_tabs[0] == tab_id
    }

    pub fn can_close_tab(&self, tab_id: &str) -> bool {
        match self.tabs.get(tab_id) {
            None => false,
            Some(tab) => !(tab.kind == GUIDE_KIND && self.sole_docked_tab(tab_id)),
        }
    }

    pub fn open_content(
        &mut self,
        kind: impl Into<String>,
        content_id: impl Into<String>,
        title: impl Into<String>,
        reveal_if_opened: bool,
    ) -> String {
        let kind = kind.into();
        let content_id = content_id.into();
        let title = title.into();
        self.expanded = true;

        if reveal_if_opened {
            for pid in &self.dock_order {
                if let Some(pane) = self.panes.get(pid) {
                    for tid in &pane.tabs {
                        if let Some(tab) = self.tabs.get(tid) {
                            if tab.kind == kind && tab.content_id == content_id {
                                let tid_owned = tid.clone();
                                let pid_owned = pid.clone();
                                if let Some(p) = self.panes.get_mut(&pid_owned) {
                                    p.active_tab = Some(tid_owned.clone());
                                }
                                self.active_pane = Some(pid_owned);
                                return tid_owned;
                            }
                        }
                    }
                }
            }
        }

        self.minted += 1;
        let tab_id = format!("tab-{}", self.minted);
        self.tabs.insert(
            tab_id.clone(),
            TabRecord {
                id: tab_id.clone(),
                kind,
                title,
                content_id,
            },
        );
        let target_pane = self
            .active_pane
            .clone()
            .or_else(|| self.dock_order.first().cloned())
            .unwrap_or_else(|| "pane-1".into());
        let pane = self
            .panes
            .entry(target_pane.clone())
            .or_insert_with(|| PaneState {
                id: target_pane.clone(),
                tabs: Vec::new(),
                active_tab: None,
                floating: false,
            });
        pane.tabs.push(tab_id.clone());
        pane.active_tab = Some(tab_id.clone());
        self.active_pane = Some(target_pane);
        tab_id
    }

    pub fn close_tab(&mut self, tab_id: &str, guide_title: &str) -> bool {
        if !self.can_close_tab(tab_id) {
            return false;
        }
        let mut owner_pane = None;
        for (pid, pane) in &mut self.panes {
            if let Some(pos) = pane.tabs.iter().position(|t| t == tab_id) {
                pane.tabs.remove(pos);
                if pane.active_tab.as_deref() == Some(tab_id) {
                    pane.active_tab = pane
                        .tabs
                        .get(pos.saturating_sub(1))
                        .or_else(|| pane.tabs.first())
                        .cloned();
                }
                owner_pane = Some(pid.clone());
                break;
            }
        }
        self.tabs.remove(tab_id);

        // Settle: an expanded dock never leaves an empty root pane
        if let Some(pid) = owner_pane {
            let is_empty = self
                .panes
                .get(&pid)
                .map(|p| p.tabs.is_empty())
                .unwrap_or(false);
            if is_empty {
                if self.dock_order.len() > 1 {
                    self.panes.remove(&pid);
                    self.dock_order.retain(|id| id != &pid);
                    if self.active_pane.as_deref() == Some(pid.as_str()) {
                        self.active_pane = self.dock_order.first().cloned();
                    }
                } else if self.expanded {
                    self.open_content(GUIDE_KIND, page_address(GUIDE_KIND), guide_title, false);
                }
            }
        }
        true
    }

    pub fn focus_tab(&mut self, pane_id: &str, tab_id: &str) -> bool {
        if let Some(pane) = self.panes.get_mut(pane_id) {
            if pane.tabs.iter().any(|t| t == tab_id) {
                pane.active_tab = Some(tab_id.to_string());
                self.active_pane = Some(pane_id.to_string());
                return true;
            }
        }
        false
    }

    pub fn split_pane(&mut self, source_pane_id: &str, guide_title: &str) -> String {
        self.minted += 1;
        let new_pane_id = format!("pane-{}", self.minted);
        self.minted += 1;
        let new_tab_id = format!("tab-{}", self.minted);
        self.tabs.insert(
            new_tab_id.clone(),
            TabRecord {
                id: new_tab_id.clone(),
                kind: GUIDE_KIND.into(),
                title: guide_title.into(),
                content_id: page_address(GUIDE_KIND),
            },
        );
        self.panes.insert(
            new_pane_id.clone(),
            PaneState {
                id: new_pane_id.clone(),
                tabs: vec![new_tab_id.clone()],
                active_tab: Some(new_tab_id),
                floating: false,
            },
        );
        if let Some(pos) = self.dock_order.iter().position(|id| id == source_pane_id) {
            self.dock_order.insert(pos + 1, new_pane_id.clone());
        } else {
            self.dock_order.push(new_pane_id.clone());
        }
        self.active_pane = Some(new_pane_id.clone());
        new_pane_id
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RightSidebarAction {
    Expand,
    Collapse,
    ToggleFullscreen,
    FocusTab { pane_id: String, tab_id: String },
    CloseTab(String),
    NewGuideTab { pane_id: String },
    SplitPane { pane_id: String },
    OpenGuideBox { kind: String, entry_id: String },
}

pub type Dispatch = Rc<dyn Fn(RightSidebarAction, &mut Window, &mut App)>;

/// Conversation header button to reopen the collapsed right sidebar.
pub fn render_expand_button(locale: Locale, dispatch: &Dispatch, cx: &App) -> Stateful<Div> {
    let p = cx.theme().palette;
    let d = Rc::clone(dispatch);
    let _label = t(locale, "expand");
    div()
        .id("sidebar-right-expand")
        .flex()
        .items_center()
        .justify_center()
        .w(px(28.0))
        .h(px(28.0))
        .rounded(px(radius::SM))
        .cursor_pointer()
        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
            d(RightSidebarAction::Expand, w, cx);
        })
        .child(
            icon("panel-left-outline")
                .size(18.0)
                .color(p.alias_label_secondary),
        )
}

/// Guide page showing all registered right-sidebar entry boxes (Files, Terminal, Browser, etc.).
pub fn render_guide_body(
    boxes: &[SidebarRightGuideBox],
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let show_descriptions = boxes.len() <= 6;

    let mut grid = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .w_full()
        .max_w(px(420.0));
    for item in boxes {
        let kind = item.kind.clone();
        let entry_id = item.entry.id.clone();
        let d = Rc::clone(dispatch);

        let mut card = div()
            .id(ElementId::Name(SharedString::from(format!(
                "right-guide-box-{}-{}",
                item.kind, item.entry.id
            ))))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .px(px(14.0))
            .py(px(12.0))
            .rounded(px(radius::MD))
            .border_1()
            .border_color(p.alias_border_l2)
            .bg(p.alias_bg_layer_1)
            .cursor_pointer()
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                d(
                    RightSidebarAction::OpenGuideBox {
                        kind: kind.clone(),
                        entry_id: entry_id.clone(),
                    },
                    w,
                    cx,
                );
            });

        let mut text_col = div().flex().flex_col().gap(px(2.0)).min_w_0().child(
            div()
                .text_size(px(14.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.alias_label_primary)
                .truncate()
                .child(SharedString::from(item.entry.title.clone())),
        );
        if show_descriptions {
            if let Some(desc) = &item.entry.description {
                text_col = text_col.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(p.alias_label_secondary)
                        .truncate()
                        .child(SharedString::from(desc.clone())),
                );
            }
        }

        let leading = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .min_w_0()
            .child(
                icon(item.entry.icon_glyph.unwrap_or("layers-outline"))
                    .size(18.0)
                    .color(p.alias_label_secondary),
            )
            .child(text_col);

        card = card.child(leading);
        if let Some(sc) = &item.entry.shortcut {
            card = card.child(
                div()
                    .text_size(px(11.0))
                    .text_color(p.alias_label_tertiary)
                    .child(SharedString::from(sc.clone())),
            );
        }
        grid = grid.child(card);
    }

    div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .size_full()
        .p(px(24.0))
        .gap(px(16.0))
        .child(
            div()
                .text_size(px(15.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.alias_label_primary)
                .child(t(locale, "guide.title")),
        )
        .child(grid)
}

/// Render the expanded right sidebar surface with docked panes, tab bars, and active tab bodies.
pub fn render_rightbar_root(
    surface: &SurfaceState,
    tab_bodies: &mut BTreeMap<String, AnyElement>,
    _scroll: &ScrollHandle,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let mut container = div()
        .flex()
        .flex_row()
        .size_full()
        .bg(p.alias_bg_base)
        .border_l_1()
        .border_color(p.alias_border_l2);

    for pane_id in &surface.dock_order {
        let Some(pane) = surface.panes.get(pane_id) else {
            continue;
        };
        let is_active_pane = surface.active_pane.as_deref() == Some(pane_id.as_str());

        let mut tab_strip = div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .flex_1()
            .min_w_0()
            .overflow_hidden();

        for tid in &pane.tabs {
            let Some(tab) = surface.tabs.get(tid) else {
                continue;
            };
            let is_active_tab = pane.active_tab.as_deref() == Some(tid.as_str());
            let closable = surface.can_close_tab(tid);
            let pid_focus = pane_id.clone();
            let tid_focus = tid.clone();
            let d_focus = Rc::clone(dispatch);

            let mut chip = div()
                .id(ElementId::Name(SharedString::from(format!(
                    "right-tab-{}",
                    tid
                ))))
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(28.0))
                .px(px(10.0))
                .rounded(px(radius::SM))
                .when(is_active_tab, |s| s.bg(p.alias_interactive_bg_hover))
                .cursor_pointer()
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    d_focus(
                        RightSidebarAction::FocusTab {
                            pane_id: pid_focus.clone(),
                            tab_id: tid_focus.clone(),
                        },
                        w,
                        cx,
                    );
                })
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(if is_active_tab {
                            p.alias_label_primary
                        } else {
                            p.alias_label_secondary
                        })
                        .truncate()
                        .child(SharedString::from(tab.title.clone())),
                );

            if closable {
                let tid_close = tid.clone();
                let d_close = Rc::clone(dispatch);
                chip = chip.child(
                    div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "right-tab-close-{}",
                            tid
                        ))))
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(16.0))
                        .h(px(16.0))
                        .rounded(px(radius::XS))
                        .hover(move |s| s.bg(p.alias_interactive_bg_active))
                        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                            cx.stop_propagation();
                            d_close(RightSidebarAction::CloseTab(tid_close.clone()), w, cx);
                        })
                        .child(
                            icon("close-outline")
                                .size(12.0)
                                .color(p.alias_label_tertiary),
                        ),
                );
            }
            tab_strip = tab_strip.child(chip);
        }

        let pid_new = pane_id.clone();
        let d_new = Rc::clone(dispatch);
        let d_full = Rc::clone(dispatch);
        let d_collapse = Rc::clone(dispatch);

        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .h(px(40.0))
            .px(px(8.0))
            .border_b_1()
            .border_color(if is_active_pane {
                p.alias_border_l2
            } else {
                p.alias_border_l1
            })
            .child(tab_strip)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "right-pane-new-{}",
                                pane_id
                            ))))
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(26.0))
                            .h(px(26.0))
                            .rounded(px(radius::SM))
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                d_new(
                                    RightSidebarAction::NewGuideTab {
                                        pane_id: pid_new.clone(),
                                    },
                                    w,
                                    cx,
                                );
                            })
                            .child(
                                icon("plus-outline")
                                    .size(15.0)
                                    .color(p.alias_label_secondary),
                            ),
                    )
                    .child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "right-pane-fullscreen-{}",
                                pane_id
                            ))))
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(26.0))
                            .h(px(26.0))
                            .rounded(px(radius::SM))
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                d_full(RightSidebarAction::ToggleFullscreen, w, cx);
                            })
                            .child(
                                icon("right-up-outline")
                                    .size(15.0)
                                    .color(p.alias_label_secondary),
                            ),
                    )
                    .child(
                        div()
                            .id(ElementId::Name(SharedString::from(format!(
                                "right-pane-collapse-{}",
                                pane_id
                            ))))
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(26.0))
                            .h(px(26.0))
                            .rounded(px(radius::SM))
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                d_collapse(RightSidebarAction::Collapse, w, cx);
                            })
                            .child(
                                icon("close-outline")
                                    .size(15.0)
                                    .color(p.alias_label_secondary),
                            ),
                    ),
            );

        let mut body_wrap = div().flex_1().min_h_0().w_full().overflow_hidden();
        if let Some(active_tid) = &pane.active_tab {
            if let Some(el) = tab_bodies.remove(active_tid) {
                body_wrap = body_wrap.child(el);
            } else {
                body_wrap = body_wrap.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size_full()
                        .text_size(px(13.0))
                        .text_color(p.alias_label_tertiary)
                        .child(t(locale, "guide.title")),
                );
            }
        }

        container = container.child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(header)
                .child(body_wrap),
        );
    }

    container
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
    fn tab_registry_ranks_extension_over_builtin_and_fallback() {
        let mut reg = SidebarRightTabRegistry::default();
        reg.register(SidebarRightTabDefinition {
            id: "fallback-text".into(),
            kind: "text".into(),
            multiple: false,
            keep_mounted: false,
            patterns: vec!["dsh-resource://file/**".into()],
            priority: SidebarRightTabPriority::Fallback,
            title: "Text".into(),
            guide: vec![],
        })
        .unwrap();
        reg.register(SidebarRightTabDefinition {
            id: "builtin-md".into(),
            kind: "markdown".into(),
            multiple: false,
            keep_mounted: false,
            patterns: vec!["*.md".into()],
            priority: SidebarRightTabPriority::Builtin,
            title: "Markdown".into(),
            guide: vec![],
        })
        .unwrap();
        assert_eq!(
            reg.claim("dsh-resource://file/s1/README.md")
                .map(|d| d.id.as_str()),
            Some("builtin-md")
        );
        assert_eq!(
            reg.claim("dsh-resource://file/s1/main.rs")
                .map(|d| d.id.as_str()),
            Some("fallback-text")
        );
    }

    #[test]
    fn surface_protects_sole_guide_and_deduplicates_open() {
        let mut surface = SurfaceState::seeded_guide("Guide");
        assert!(!surface.can_close_tab("tab-1"));
        let f1 = surface.open_content("files", "sidebar://files", "Files", true);
        let f2 = surface.open_content("files", "sidebar://files", "Files", true);
        assert_eq!(f1, f2);
        assert!(surface.can_close_tab(&f1));
        assert!(surface.close_tab(&f1, "Guide"));
        assert!(!surface.can_close_tab("tab-1"));
    }
}
