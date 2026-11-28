//! Native GPUI subagent catalog tree.

use std::collections::{BTreeSet, HashMap};
use std::f32::consts::{FRAC_PI_2, TAU};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{
    self, AnyElement, AnyView, App, Context, FocusHandle, KeyDownEvent, Render, SharedString,
    Timer, Transformation, Window, div, px, radians, svg,
};
use dsh_ui_prelude::icons::{IconWeight, icon_asset_path};
use dsh_ui_prelude::metrics::radius;
use dsh_ui_prelude::{ActiveTheme, FocusRing, icon};

use super::copy::SubagentCopy;
use super::model::*;

/// Callback with no argument (`onOpened`).
pub type UiAction = Rc<dyn Fn(&mut Window, &mut App)>;
/// Navigation callback over one catalog address.
pub type AddressAction = Rc<dyn Fn(SubagentAddress, &mut Window, &mut App)>;
/// Catalog-read callback over one parent Session.
pub type SessionAction = Rc<dyn Fn(SessionId, &mut Window, &mut App)>;

/// Business actions supplied by the composition layer (`SubagentCatalogInjected`).
///
/// `prepare_level` is the fire-and-forget form of the async `prepareCatalog`
/// facade: the owner performs the parent read, then direct-child reads while
/// their formats allow it. The tree deliberately uses the same callback for
/// expansion and retry, matching `CatalogTree`'s `refreshProjection={prepareLevel}`.
#[derive(Clone)]
pub struct CatalogActions {
    pub open_child: AddressAction,
    pub open_child_aside: AddressAction,
    pub prepare_level: SessionAction,
    pub on_opened: UiAction,
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DotState {
    Ongoing,
    Done,
    Idle,
}

fn solid_dot(color: gpui::Hsla) -> AnyElement {
    div()
        .size(px(10.0))
        .flex()
        .items_center()
        .justify_center()
        .child(div().size(px(6.0)).rounded_full().bg(color))
        .into_any_element()
}

fn css_ease(progress: f32, a: (f32, f32), b: (f32, f32)) -> f32 {
    let bezier = |t: f32, a, b| {
        let inverse = 1.0 - t;
        3.0 * inverse * inverse * t * a + 3.0 * inverse * t * t * b + t * t * t
    };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..12 {
        let t = (low + high) / 2.0;
        if bezier(t, a.0, b.0) < progress {
            low = t;
        } else {
            high = t;
        }
    }
    bezier((low + high) / 2.0, a.1, b.1)
}

fn ongoing_dot(color: gpui::Hsla, reduced_motion: bool) -> AnyElement {
    gpui::canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            // CSS animations pinned to document time zero keep every loader in
            // phase; epoch time gives the same shared phase in native windows.
            let elapsed = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_secs_f32())
                .unwrap_or(0.0);
            let phase = if reduced_motion {
                0.0
            } else {
                (elapsed / 1.5).fract()
            };
            let breath = css_ease(1.0 - (2.0 * phase - 1.0).abs(), (0.42, 0.0), (0.58, 1.0));
            let center = bounds.center();
            let radius = 9.5 * 14.0 / 24.0;
            let at = |theta: f32| {
                center + gpui::point(px(theta.cos() * radius), px(theta.sin() * radius))
            };
            let circle = gpui::point(px(radius), px(radius));
            let stroke = px(2.0 * 14.0 / 24.0);
            let mut track = gpui::PathBuilder::stroke(stroke);
            track.move_to(at(0.0));
            track.arc_to(circle, px(0.0), false, true, at(TAU / 2.0));
            track.arc_to(circle, px(0.0), false, true, at(0.0));
            track.close();
            if let Ok(track) = track.build() {
                window.paint_path(track, color.opacity(0.25));
            }
            let (angle, arc) = if reduced_motion {
                (-3.0 / 9.5, 18.0 / 9.5)
            } else {
                (
                    phase * TAU + 6.0 * breath / 9.5,
                    (12.0 + 12.0 * breath) / 9.5,
                )
            };
            let mut arc_path = gpui::PathBuilder::stroke(stroke);
            arc_path.move_to(at(angle));
            arc_path.arc_to(circle, px(0.0), false, true, at(angle + arc));
            if let Ok(arc_path) = arc_path.build() {
                window.paint_path(arc_path, color);
            }
            // SVG round line caps for both ends of the breathing dash.
            for cap in [at(angle), at(angle + arc)] {
                let mut round = gpui::PathBuilder::fill();
                let r = stroke / 2.0;
                let a = cap + gpui::point(r, px(0.0));
                let b = cap - gpui::point(r, px(0.0));
                let radii = gpui::point(r, r);
                round.move_to(a);
                round.arc_to(radii, px(0.0), false, true, b);
                round.arc_to(radii, px(0.0), false, true, a);
                round.close();
                if let Ok(round) = round.build() {
                    window.paint_path(round, color);
                }
            }
            if !reduced_motion {
                window.request_animation_frame();
            }
        },
    )
    .size(px(14.0))
    .flex_none()
    .into_any_element()
}

fn state_dot(state: DotState, reduced_motion: bool, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    match state {
        DotState::Ongoing => ongoing_dot(p.alias_label_tertiary.into(), reduced_motion),
        DotState::Done => solid_dot(p.alias_state_success_primary.into()),
        DotState::Idle => solid_dot(p.alias_state_idle_primary.into()),
    }
}

fn chevron(size: f32, open: bool, color: impl Into<gpui::Hsla>) -> AnyElement {
    let glyph = svg()
        .path(icon_asset_path(
            "chevron-right-outline",
            IconWeight::Regular,
        ))
        .size(px(size))
        .text_color(color);
    if open {
        glyph
            .with_transformation(Transformation::rotate(radians(FRAC_PI_2)))
            .into_any_element()
    } else {
        glyph.into_any_element()
    }
}

/// Details shown by a dense panel row's hover card.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PanelDetails {
    pub title: String,
    pub lines: Vec<String>,
    pub status: Option<(DotStatePublic, String)>,
    pub facts: Vec<(PanelFactKind, String)>,
}

/// Public state semantics of the details card status dot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DotStatePublic {
    Ongoing,
    Done,
    Idle,
}

/// Fact kinds of `conversation.session.panel.details`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelFactKind {
    Tokens,
    Duration,
}

struct DetailsTooltip {
    details: PanelDetails,
    reduced_motion: bool,
}

impl Render for DetailsTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let details = &self.details;
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .max_w(px(320.0))
            .px(px(10.0))
            .py(px(8.0))
            .rounded(px(radius::MD))
            .bg(p.alias_bg_layer_3)
            .text_color(p.alias_label_primary)
            .shadow(cx.theme().elevation_panel(p.alias_border_l1))
            .child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(details.title.clone()),
            )
            .children(details.lines.iter().map(|line| {
                div()
                    .text_size(px(11.0))
                    .line_height(px(16.0))
                    .text_color(p.alias_label_secondary)
                    .child(line.clone())
            }))
            .children(details.status.as_ref().map(|(state, label)| {
                let dot = match state {
                    DotStatePublic::Ongoing => DotState::Ongoing,
                    DotStatePublic::Done => DotState::Done,
                    DotStatePublic::Idle => DotState::Idle,
                };
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(11.0))
                    .line_height(px(16.0))
                    .text_color(p.alias_label_secondary)
                    .child(state_dot(dot, self.reduced_motion, cx))
                    .child(label.clone())
            }))
            .children((!details.facts.is_empty()).then(|| {
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.0))
                    .text_size(px(11.0))
                    .line_height(px(16.0))
                    .text_color(p.alias_label_tertiary)
                    .children(details.facts.iter().map(|(_, label)| label.clone()))
            }))
    }
}

fn details_tooltip(
    details: PanelDetails,
    reduced_motion: bool,
) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |_, cx| {
        cx.new(|_| DetailsTooltip {
            details: details.clone(),
            reduced_motion,
        })
        .into()
    }
}

/// Native catalog tree with expansion state, keyboard navigation, and live clocks.
pub struct CatalogTreeView {
    root_session_id: SessionId,
    current_session_id: Option<SessionId>,
    pub(crate) catalogs: Catalogs,
    summaries: Summaries,
    expanded: BTreeSet<SessionId>,
    root_order: Option<Vec<SessionId>>,
    dense: bool,
    copy: SubagentCopy,
    actions: CatalogActions,
    handles: HashMap<SessionId, FocusHandle>,
    now: i64,
    clock_active: bool,
    reduced_motion: bool,
}

impl CatalogTreeView {
    pub fn new(
        root_session_id: SessionId,
        current_session_id: Option<SessionId>,
        dense: bool,
        copy: SubagentCopy,
        actions: CatalogActions,
    ) -> Self {
        Self {
            root_session_id,
            current_session_id,
            catalogs: Catalogs::new(),
            summaries: Summaries::new(),
            expanded: BTreeSet::new(),
            root_order: None,
            dense,
            copy,
            actions,
            handles: HashMap::new(),
            now: now_ms(),
            clock_active: false,
            reduced_motion: false,
        }
    }

    /// Republish projection-derived data. Expansion and fold state are interaction state
    /// and intentionally survive these snapshots.
    pub fn set_data(
        &mut self,
        catalogs: Catalogs,
        summaries: Summaries,
        current_session_id: Option<SessionId>,
        root_order: Option<Vec<SessionId>>,
        cx: &mut Context<Self>,
    ) {
        self.catalogs = catalogs;
        self.summaries = summaries;
        self.current_session_id = current_session_id;
        self.root_order = root_order;
        cx.notify();
    }

    /// Match the platform reduced-motion preference supplied by the shell.
    pub fn set_reduced_motion(&mut self, reduced_motion: bool, cx: &mut Context<Self>) {
        self.reduced_motion = reduced_motion;
        cx.notify();
    }

    pub fn expanded(&self) -> &BTreeSet<SessionId> {
        &self.expanded
    }

    fn root_catalog(&self) -> SubagentCatalogSnapshot {
        self.catalogs
            .get(&self.root_session_id)
            .cloned()
            .unwrap_or_default()
    }

    fn ordered_entries(&self, parent: &str, catalog: &SubagentCatalogSnapshot) -> Vec<CatalogRow> {
        if parent != self.root_session_id {
            return catalog.entries.clone();
        }
        let Some(order) = &self.root_order else {
            return catalog.entries.clone();
        };
        let mut rows = Vec::with_capacity(catalog.entries.len());
        for id in order {
            if let Some(row) = catalog.entries.iter().find(|entry| entry.id == *id) {
                rows.push(row.clone());
            }
        }
        rows
    }

    fn append_visible(
        &self,
        parent: &str,
        catalog: &SubagentCatalogSnapshot,
        out: &mut Vec<SessionId>,
    ) {
        for entry in self.ordered_entries(parent, catalog) {
            if !entry.mode.is_external() {
                out.push(entry.id.clone());
            }
            if can_expand_catalog(&entry, &self.catalogs, &self.summaries)
                && self.expanded.contains(&entry.id)
                && let Some(child) = self.catalogs.get(&entry.id).cloned()
            {
                self.append_visible(&entry.id, &child, out);
            }
        }
    }

    /// Focusable rows in display order (`treeItems`).
    pub fn visible_row_ids(&self) -> Vec<SessionId> {
        let root = self.root_catalog();
        let mut rows = Vec::new();
        self.append_visible(&self.root_session_id, &root, &mut rows);
        rows
    }

    fn focus_for(&mut self, id: &str, cx: &mut Context<Self>) -> FocusHandle {
        self.handles
            .entry(id.to_owned())
            .or_insert_with(|| cx.focus_handle())
            .clone()
    }

    /// Row focus handle for the menu boundary; ordinary row navigation stays
    /// inside the tree through `focus_for`.
    pub(crate) fn focus_handle_for_row(&mut self, id: &str, cx: &mut Context<Self>) -> FocusHandle {
        self.focus_for(id, cx)
    }

    /// Focus the first focusable row, as a keyboard-opened popover does.
    pub fn focus_first(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(first) = self.visible_row_ids().first().cloned() {
            self.focus_for(&first, cx).focus(window);
            true
        } else {
            false
        }
    }

    fn move_focus(
        &mut self,
        current: Option<&str>,
        delta: MoveFocus,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.visible_row_ids();
        if rows.is_empty() {
            return;
        }
        let index = current.and_then(|id| rows.iter().position(|row| row == id));
        let next = match delta {
            MoveFocus::Home => 0,
            MoveFocus::End => rows.len() - 1,
            MoveFocus::Down => index.map_or(0, |index| (index + 1) % rows.len()),
            MoveFocus::Up => index.map_or(rows.len() - 1, |index| {
                (index + rows.len() - 1) % rows.len()
            }),
        };
        let id = rows[next].clone();
        self.focus_for(&id, cx).focus(window);
    }

    fn open_row(
        &mut self,
        parent_session_id: &str,
        entry: &CatalogRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if entry.mode.is_external() {
            return;
        }
        (self.actions.open_child)(
            SubagentAddress {
                parent_session_id: parent_session_id.to_owned(),
                child_session_id: entry.id.clone(),
                mode: entry.mode,
            },
            window,
            cx,
        );
        (self.actions.on_opened)(window, cx);
    }

    fn open_aside(
        &mut self,
        parent_session_id: &str,
        entry: &CatalogRow,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        (self.actions.open_child_aside)(
            SubagentAddress {
                parent_session_id: parent_session_id.to_owned(),
                child_session_id: entry.id.clone(),
                mode: entry.mode,
            },
            window,
            cx,
        );
        (self.actions.on_opened)(window, cx);
    }

    /// Toggle one branch; closing a branch also closes every expanded descendant.
    pub fn toggle_branch(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.expanded.contains(id) {
            let closing = closing_branch(id, &self.expanded, &self.catalogs);
            self.expanded = self
                .expanded
                .iter()
                .filter(|item| !closing.contains(*item))
                .cloned()
                .collect();
        } else {
            self.expanded.insert(id.to_owned());
            (self.actions.prepare_level)(id.to_owned(), window, cx);
        }
        cx.notify();
    }

    fn any_running(&self) -> bool {
        self.catalogs.values().any(|catalog| {
            catalog
                .entries
                .iter()
                .any(|entry| entry.activity == Activity::Running)
        })
    }

    fn ensure_clock(&mut self, cx: &mut Context<Self>) {
        if self.clock_active || !self.any_running() {
            return;
        }
        self.clock_active = true;
        cx.spawn(async move |view, cx| {
            loop {
                Timer::after(Duration::from_secs(1)).await;
                let alive = view.update(cx, |tree, cx| {
                    tree.now = now_ms();
                    if !tree.any_running() {
                        tree.clock_active = false;
                    }
                    cx.notify();
                    tree.clock_active
                });
                match alive {
                    Ok(true) => {}
                    _ => break,
                }
            }
        })
        .detach();
    }

    fn row_model(&self, parent_session_id: &str, entry: &CatalogRow, _level: usize) -> RowModel {
        let child_catalog = self.catalogs.get(&entry.id);
        let summary = self.summaries.get(&entry.id);
        let external = entry.mode.is_external();
        let description = entry
            .label
            .clone()
            .filter(|label| !label.is_empty())
            .or_else(|| summary.and_then(|summary| summary.title.clone()));
        let name = entry_name(entry);
        // JavaScript's `description || name` treats an empty creation label or
        // title as absent, but whenever a truthy description wins the owner name
        // remains the secondary line even if the two strings happen to match.
        let has_description = description.as_ref().is_some_and(|value| !value.is_empty());
        let primary_label = if has_description {
            description.clone().unwrap_or_default()
        } else {
            name.clone()
        };
        let secondary_label = has_description.then(|| name.clone());
        let mode = match entry.mode {
            SubagentMode::External => self.copy.t("mode.external").to_string(),
            SubagentMode::Unknown => self.copy.t("mode.unknown").to_string(),
            SubagentMode::OneShot => self.copy.t("mode.oneShot").to_string(),
            SubagentMode::Continuable => self.copy.t("mode.continuable").to_string(),
        };
        let completed = completed_entry(entry, summary);
        let activity = if external {
            None
        } else if entry.activity == Activity::Running {
            Some(self.copy.t("activity.running").to_string())
        } else if completed {
            Some(self.copy.t("activity.completed").to_string())
        } else {
            Some(self.copy.t("activity.inactive").to_string())
        };
        let total_tokens =
            token_total(summary.and_then(|summary| summary.projection_values.token_usage));
        let token_metric = total_tokens.map(|total| {
            self.copy.text(
                "tokens.total",
                &[("value", format_tokens(total, self.copy))],
            )
        });
        let duration_ms = activity_duration(summary, entry.activity, self.now);
        let duration_metric = duration_ms.map(|duration| DurationMetric {
            compact: format_duration(duration, self.copy),
            exact: format_exact_duration(duration, self.copy),
        });
        let metrics = [
            token_metric.clone(),
            duration_metric.as_ref().map(|metric| metric.exact.clone()),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
        let dot = if entry.activity == Activity::Running {
            DotState::Ongoing
        } else if completed {
            DotState::Done
        } else {
            DotState::Idle
        };
        let is_current = self.current_session_id.as_ref() == Some(&entry.id);
        let requires_opening = summary.and_then(|summary| summary.format_status)
            == Some(FormatStatus::MigrationRequired)
            || child_catalog
                .is_some_and(|catalog| catalog.state == ProjectionState::MigrationRequired);
        RowModel {
            parent_session_id: parent_session_id.to_owned(),
            entry: entry.clone(),
            external,
            can_expand: can_expand_catalog(entry, &self.catalogs, &self.summaries),
            is_expanded: false,
            is_current,
            requires_opening,
            primary_label,
            secondary_label,
            mode,
            activity,
            token_metric,
            duration_metric,
            metrics,
            dot,
        }
    }

    fn error_box(
        &mut self,
        session_id: &str,
        message: String,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let retry_id = session_id.to_owned();
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.0))
            .px(px(10.0))
            .py(px(8.0))
            .text_size(px(11.0))
            .line_height(px(16.0))
            .text_color(p.alias_state_error_primary)
            .child(div().min_w_0().child(message))
            .child(
                div()
                    .id(SharedString::from(format!("subagent-retry-{session_id}")))
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(3.0))
                    .px(px(5.0))
                    .py(px(3.0))
                    .rounded(px(radius::SM))
                    .cursor_pointer()
                    .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                    .child(icon("refresh-outline").size(12.0))
                    .child(self.copy.t("retry"))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        (this.actions.prepare_level)(retry_id.clone(), window, cx);
                    })),
            )
            .into_any_element()
    }

    fn render_row(
        &mut self,
        model: RowModel,
        reserve_disclosure: bool,
        dense: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let id = model.entry.id.clone();
        let handle = self.focus_for(&id, cx);
        let row_id = SharedString::from(format!("subagent-row-{id}"));
        let disclosure_id = SharedString::from(format!("subagent-disclosure-{id}"));
        let aside_id = SharedString::from(format!("subagent-aside-{id}"));
        let entry_for_click = model.entry.clone();
        let entry_for_key = model.entry.clone();
        let entry_for_toggle = model.entry.clone();
        let entry_for_aside = model.entry.clone();
        let parent_for_click = model.parent_session_id.clone();
        let parent_for_key = model.parent_session_id.clone();
        let parent_for_aside = model.parent_session_id.clone();
        let key_id = id.clone();
        let focus_id = id.clone();
        let can_expand = model.can_expand;
        let is_expanded = model.is_expanded;
        let dot = model.dot;
        let current_color = p.alias_label_primary;
        let tertiary = p.alias_label_tertiary;
        let hover = p.alias_interactive_bg_hover;

        let mut content = div().flex().flex_1().min_w_0().flex_col().child(
            div()
                .text_color(gpui::Hsla::from(p.alias_label_primary))
                .text_size(px(if dense { 12.0 } else { 13.0 }))
                .line_height(px(if dense { 20.0 } else { 17.0 }))
                .when(model.is_current, |style| {
                    style.font_weight(gpui::FontWeight::MEDIUM)
                })
                .when(dense, |style| {
                    style.overflow_hidden().whitespace_nowrap().text_ellipsis()
                })
                .when(!dense, |style| style.whitespace_normal())
                .child(model.primary_label.clone()),
        );
        if !dense && model.secondary_label.is_some() {
            content = content.child(
                div()
                    .text_color(tertiary)
                    .text_size(px(12.0))
                    .line_height(px(17.0))
                    .whitespace_normal()
                    .child(model.secondary_label.clone().unwrap_or_default()),
            );
        }

        let mut clickarea = div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_start()
            .gap(px(if dense { 8.0 } else { 7.0 }))
            .mx(px(-6.0))
            .my(px(-4.0))
            .px(px(6.0))
            .py(px(4.0))
            .rounded(px(if dense { radius::SM } else { radius::MD }))
            .hover(move |style| style.bg(hover))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(px(if dense { 16.0 } else { 14.0 }))
                    .h(px(if dense { 20.0 } else { 17.0 }))
                    .child(state_dot(dot, self.reduced_motion, cx)),
            )
            .child(content);

        if dense {
            if let Some(duration) = &model.duration_metric {
                clickarea = clickarea.child(
                    div()
                        .flex_none()
                        .text_size(px(12.0))
                        .line_height(px(20.0))
                        .text_color(tertiary)
                        .whitespace_nowrap()
                        .child(duration.compact.clone()),
                );
            }
        } else if !model.metrics.is_empty() {
            clickarea = clickarea.child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .items_end()
                    .text_size(px(10.0))
                    .line_height(px(15.0))
                    .text_color(tertiary)
                    .whitespace_nowrap()
                    .when_some(model.token_metric.clone(), |style, token| {
                        style.child(div().h(px(17.0)).child(token))
                    })
                    .when_some(model.duration_metric.clone(), |style, duration| {
                        style.child(div().h(px(15.0)).child(duration.compact))
                    }),
            );
        }

        clickarea = clickarea.child(if model.is_current {
            div()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .w(px(if dense { 24.0 } else { 28.0 }))
                .h(px(if dense { 24.0 } else { 28.0 }))
                .text_color(current_color)
                .child(icon("check-outline").size(16.0).color(current_color))
                .into_any_element()
        } else if model.external {
            div()
                .flex_none()
                .w(px(if dense { 24.0 } else { 28.0 }))
                .h(px(if dense { 24.0 } else { 28.0 }))
                .into_any_element()
        } else {
            let tooltip_copy = self.copy.t("open.sidebar");
            div()
                .id(aside_id)
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .size(px(24.0))
                .my(px(if dense { -2.0 } else { 2.0 }))
                .rounded(px(radius::XS))
                .cursor_pointer()
                .text_color(tertiary)
                .hover(move |style| style.text_color(current_color))
                .tooltip(move |_, cx| cx.new(|_| TextTip(tooltip_copy.clone())).into())
                .child(icon("chevron-right-outline").size(14.0))
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.open_aside(&parent_for_aside, &entry_for_aside, window, cx);
                }))
                .on_key_down(cx.listener(|_, _, _, cx| cx.stop_propagation()))
                .into_any_element()
        });

        let mut row = div()
            .id(row_id)
            .relative()
            .flex()
            .items_start()
            .gap(px(if dense { 8.0 } else { 7.0 }))
            .w_full()
            .min_h(px(if dense { 28.0 } else { 40.0 }))
            .pt(px(4.0))
            .pb(px(4.0))
            .pl(px(if dense { 6.0 } else { 9.0 }))
            .pr(px(6.0))
            .rounded(px(if dense { radius::SM } else { radius::MD }))
            .text_color(p.alias_label_primary)
            .text_size(px(12.0))
            .line_height(px(if dense { 20.0 } else { 17.0 }));

        if can_expand {
            row = row.child(
                div()
                    .id(disclosure_id)
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(px(if dense { 16.0 } else { 14.0 }))
                    .h(px(if dense { 20.0 } else { 17.0 }))
                    .cursor_pointer()
                    .text_color(tertiary)
                    .hover(move |style| style.text_color(current_color))
                    .child(chevron(12.0, is_expanded, tertiary))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.toggle_branch(&entry_for_toggle.id, window, cx);
                    })),
            );
        } else if reserve_disclosure {
            row = row.child(
                div()
                    .flex_none()
                    .w(px(if dense { 16.0 } else { 14.0 }))
                    .h(px(if dense { 20.0 } else { 17.0 })),
            );
        }

        row = row.child(clickarea);

        if !model.external {
            row = row
                .focusable()
                .tab_index(0)
                .track_focus(&handle)
                .focus_ring(cx)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.focus_for(&focus_id, cx).focus(window);
                    this.open_row(&parent_for_click, &entry_for_click, window, cx);
                }))
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                    if event.is_held {
                        return;
                    }
                    match event.keystroke.key.as_str() {
                        "enter" | "space" => {
                            cx.stop_propagation();
                            this.open_row(&parent_for_key, &entry_for_key, window, cx);
                        }
                        "arrowright"
                            if can_expand && !this.expanded.contains(&entry_for_key.id) =>
                        {
                            cx.stop_propagation();
                            this.toggle_branch(&entry_for_key.id, window, cx);
                        }
                        "arrowleft" if this.expanded.contains(&entry_for_key.id) => {
                            cx.stop_propagation();
                            this.toggle_branch(&entry_for_key.id, window, cx);
                        }
                        "home" => {
                            cx.stop_propagation();
                            this.move_focus(Some(&key_id), MoveFocus::Home, window, cx);
                        }
                        "end" => {
                            cx.stop_propagation();
                            this.move_focus(Some(&key_id), MoveFocus::End, window, cx);
                        }
                        "arrowdown" => {
                            cx.stop_propagation();
                            this.move_focus(Some(&key_id), MoveFocus::Down, window, cx);
                        }
                        "arrowup" => {
                            cx.stop_propagation();
                            this.move_focus(Some(&key_id), MoveFocus::Up, window, cx);
                        }
                        _ => {}
                    }
                }));
        }

        let element: AnyElement = if dense {
            let details = PanelDetails {
                title: model.primary_label.clone(),
                lines: model
                    .secondary_label
                    .as_ref()
                    .map(|name| vec![self.copy.text("hover.owner", &[("name", name.clone())])])
                    .unwrap_or_default(),
                status: Some((
                    match model.dot {
                        DotState::Ongoing => DotStatePublic::Ongoing,
                        DotState::Done => DotStatePublic::Done,
                        DotState::Idle => DotStatePublic::Idle,
                    },
                    [model.activity.clone(), Some(model.mode.clone())]
                        .into_iter()
                        .flatten()
                        .collect::<Vec<_>>()
                        .join(" · "),
                )),
                facts: [
                    model
                        .token_metric
                        .clone()
                        .map(|label| (PanelFactKind::Tokens, label)),
                    model
                        .duration_metric
                        .clone()
                        .map(|duration| (PanelFactKind::Duration, duration.exact)),
                ]
                .into_iter()
                .flatten()
                .collect(),
            };
            row.tooltip(details_tooltip(details, self.reduced_motion))
                .into_any_element()
        } else {
            row.into_any_element()
        };
        element
    }

    fn render_level(
        &mut self,
        parent_session_id: &str,
        catalog: SubagentCatalogSnapshot,
        level: usize,
        dense: bool,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let mut out = Vec::new();
        if catalog.state == ProjectionState::Idle && catalog.entries.is_empty() {
            out.push(self.notice(self.copy.t("load.idle").to_string(), cx));
        }
        if catalog.state == ProjectionState::Loading && catalog.entries.is_empty() {
            out.push(self.notice(self.copy.t("loading.label").to_string(), cx));
        }
        if catalog.state == ProjectionState::Error {
            out.push(
                self.error_box(
                    parent_session_id,
                    catalog
                        .error
                        .clone()
                        .unwrap_or_else(|| self.copy.t("load.error").to_string()),
                    cx,
                ),
            );
        }
        let entries = self.ordered_entries(parent_session_id, &catalog);
        let reserve_disclosure = entries
            .iter()
            .any(|entry| can_expand_catalog(entry, &self.catalogs, &self.summaries));
        let count = entries.len();
        for (index, entry) in entries.into_iter().enumerate() {
            let mut model = self.row_model(parent_session_id, &entry, level);
            model.is_expanded = model.can_expand && self.expanded.contains(&entry.id);
            let row = self.render_row(model.clone(), reserve_disclosure, dense, cx);
            let child_catalog = self.catalogs.get(&entry.id).cloned();
            let mut node = div().relative().min_w_0();
            let anchor = if dense { 14.0 } else { 12.5 };
            let horizontal_width = if reserve_disclosure && !model.can_expand {
                33.0
            } else if dense {
                9.0
            } else {
                12.0
            };
            if level > 1 {
                node = node.child(
                    div()
                        .absolute()
                        .left(px(-3.0))
                        .top(px(anchor - 0.25))
                        .h(px(0.5))
                        .w(px(horizontal_width))
                        .bg(cx.theme().palette.alias_border_l3),
                );
                let line = div()
                    .absolute()
                    .left(px(-3.0))
                    .top_0()
                    .w(px(0.5))
                    .bg(cx.theme().palette.alias_border_l3);
                node = node.child(if index + 1 == count {
                    line.h(px(anchor))
                } else {
                    line.bottom_0()
                });
            }
            node = node.child(row);
            if !model.is_expanded
                && !model.external
                && !model.requires_opening
                && child_catalog
                    .as_ref()
                    .is_some_and(|catalog| catalog.state == ProjectionState::Error)
            {
                node = node.child(self.error_box(
                    &entry.id,
                    self.copy.t("load.error").to_string(),
                    cx,
                ));
            }
            if let Some(child) = child_catalog
                && model.is_expanded
            {
                let children = self.render_level(&entry.id, child, level + 1, dense, cx);
                node = node.child(branch_container(children, dense, cx));
            }
            out.push(node.into_any_element());
        }
        out
    }

    fn notice(&self, text: String, cx: &App) -> AnyElement {
        div()
            .px(px(10.0))
            .py(px(8.0))
            .text_size(px(11.0))
            .line_height(px(16.0))
            .text_color(cx.theme().palette.alias_label_tertiary)
            .child(text)
            .into_any_element()
    }
}

impl Render for CatalogTreeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.now = now_ms();
        self.ensure_clock(cx);
        let dense = self.dense;
        let root = self.root_catalog();
        let root_id = self.root_session_id.clone();
        let rows = self.render_level(&root_id, root, 1, dense, cx);
        div()
            .id("subagent-catalog-tree")
            .flex()
            .flex_col()
            .min_w_0()
            .w_full()
            .children(rows)
    }
}

#[derive(Clone, Copy)]
enum MoveFocus {
    Home,
    End,
    Down,
    Up,
}

#[derive(Clone)]
struct DurationMetric {
    compact: String,
    exact: String,
}

#[derive(Clone)]
struct RowModel {
    parent_session_id: SessionId,
    entry: CatalogRow,
    external: bool,
    can_expand: bool,
    is_expanded: bool,
    is_current: bool,
    requires_opening: bool,
    primary_label: String,
    secondary_label: Option<String>,
    mode: String,
    activity: Option<String>,
    token_metric: Option<String>,
    duration_metric: Option<DurationMetric>,
    metrics: String,
    dot: DotState,
}

struct TextTip(SharedString);

impl Render for TextTip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(radius::SM))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .text_size(px(12.0))
            .line_height(px(18.0))
            .child(self.0.clone())
    }
}

fn branch_container(children: Vec<AnyElement>, dense: bool, cx: &App) -> AnyElement {
    let border = cx.theme().palette.alias_border_l3;
    div()
        .relative()
        .ml(px(if dense { 14.0 } else { 16.0 }))
        .pl(px(3.0))
        .child(
            div()
                .absolute()
                .left_0()
                .top(px(if dense { -10.0 } else { -23.0 }))
                .w(px(0.5))
                .h(px(if dense { 10.0 } else { 23.0 }))
                .bg(border),
        )
        .children(children)
        .into_any_element()
}
