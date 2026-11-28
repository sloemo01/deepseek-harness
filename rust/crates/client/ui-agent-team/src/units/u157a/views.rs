//! Native GPUI renderings of the Agent teamwork browser components.
//!
//! The views receive snapshots and narrow injected callbacks. They contain no
//! Electron, WebView, React, or HTML compatibility layer; all geometry,
//! painting, scrolling, motion, and interaction is native GPUI.

use std::collections::HashMap;
use std::f32::consts::TAU;
use std::rc::Rc;
use std::time::{Duration, Instant};

use dsh_ui_prelude::components::scroll_area;
use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{
    self, AnyElement, App, ClickEvent, Context, FocusHandle, Hsla, KeyDownEvent, PathBuilder,
    ScrollHandle, SharedString, Task, Window, canvas, div, point, px, relative,
};
use dsh_ui_prelude::metrics::{motion, radius};
use dsh_ui_prelude::{ActiveTheme, Elevation, FocusRing, icon};

use super::copy::{TeamCopy, TeamKey};
use super::model::{self, BoardPlan, DisableFormState, ModeSelection, TaskDotState};
use super::store::TeamBoardStore;
use super::style;
use super::types::{
    ModelSelectionProjection, TeamCommandNode, TeamDisableRequest, TeamProjection,
    TeamSessionEligibility, TeamTaskView,
};

/// Callback with no value (`dismiss`, `requestDisableConfirmation`).
pub type Action = Rc<dyn Fn(&mut Window, &mut App)>;
/// Callback carrying a Session id.
pub type SessionAction = Rc<dyn Fn(&str, &mut Window, &mut App)>;
/// Callback reporting one localized failure message.
pub type FailureAction = Rc<dyn Fn(String, &mut Window, &mut App)>;

/// Application-relative animation clock and reduced-motion preference.
#[derive(Clone, Copy)]
pub struct MotionClock {
    pub origin: Instant,
    pub reduced: bool,
}

impl Default for MotionClock {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
            reduced: false,
        }
    }
}

fn mix(from: gpui::Rgba, to: gpui::Rgba, t: f32) -> gpui::Rgba {
    let channel = |a: f32, b: f32| a + (b - a) * t;
    gpui::Rgba {
        r: channel(from.r, to.r),
        g: channel(from.g, to.g),
        b: channel(from.b, to.b),
        a: channel(from.a, to.a),
    }
}

fn spinner(color: Hsla, motion_clock: MotionClock, window: &mut Window) -> impl IntoElement {
    if !motion_clock.reduced {
        window.request_animation_frame();
    }
    let phase = (motion_clock.origin.elapsed().as_secs_f32() / 1.5).fract();
    let breath = motion::cubic_bezier((0.42, 0.0, 0.58, 1.0), 1.0 - (2.0 * phase - 1.0).abs());
    let (angle, arc) = if motion_clock.reduced {
        (3.0 / 9.5, 18.0 / 9.5)
    } else {
        (
            phase * TAU + 6.0 * breath / 9.5,
            (12.0 + 12.0 * breath) / 9.5,
        )
    };
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let center = bounds.center();
            let radius = 9.5 * 14.0 / 24.0;
            let at =
                |theta: f32| center + point(px(theta.cos() * radius), px(theta.sin() * radius));
            let circle = point(px(radius), px(radius));
            let stroke = px(2.0 * 14.0 / 24.0);
            let mut track = PathBuilder::stroke(stroke);
            track.move_to(at(0.0));
            track.arc_to(circle, px(0.0), false, true, at(TAU / 2.0));
            track.arc_to(circle, px(0.0), false, true, at(0.0));
            track.close();
            if let Ok(track) = track.build() {
                window.paint_path(track, color.opacity(0.25));
            }
            let mut arc_path = PathBuilder::stroke(stroke);
            arc_path.move_to(at(angle));
            arc_path.arc_to(circle, px(0.0), false, true, at(angle + arc));
            if let Ok(arc_path) = arc_path.build() {
                window.paint_path(arc_path, color);
            }
            for cap in [at(angle), at(angle + arc)] {
                let mut round = PathBuilder::fill();
                let r = stroke / 2.0;
                let a = cap + point(r, px(0.0));
                let b = cap - point(r, px(0.0));
                let radii = point(r, r);
                round.move_to(a);
                round.arc_to(radii, px(0.0), false, true, b);
                round.arc_to(radii, px(0.0), false, true, a);
                round.close();
                if let Ok(round) = round.build() {
                    window.paint_path(round, color);
                }
            }
        },
    )
    .flex_none()
    .size(px(14.0))
}

/// Native `StateDot` in the default compact appearance.
pub fn state_dot(
    state: TaskDotState,
    motion_clock: MotionClock,
    window: &mut Window,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    if state == TaskDotState::Ongoing {
        return spinner(p.alias_label_tertiary.into(), motion_clock, window).into_any_element();
    }
    let color = match state {
        TaskDotState::Done => p.alias_state_success_primary,
        TaskDotState::Warning => p.alias_state_warn_primary,
        TaskDotState::Error => p.alias_state_error_primary,
        TaskDotState::Idle | TaskDotState::Ongoing => p.alias_state_idle_primary,
    };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(10.0))
        .child(div().size(px(6.0)).rounded_full().bg(color))
        .into_any_element()
}

#[derive(Clone)]
struct TextTooltip(SharedString);

impl Render for TextTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .max_w(px(360.0))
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

fn tooltip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView {
    let text = text.into();
    move |_, cx| cx.new(|_| TextTooltip(text.clone())).into()
}

/// Progress phrase beside the section title (`TeamProgress`).
pub fn team_progress(
    team: Option<&TeamProjection>,
    copy: TeamCopy,
    cx: &App,
) -> Option<AnyElement> {
    let team = team.filter(|team| team.enabled)?;
    let progress = model::progress_label(&model::visible_tasks(team), copy);
    if progress.is_empty() {
        return None;
    }
    Some(
        div()
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap()
            .text_ellipsis()
            .text_size(px(style::board::PROGRESS_FONT))
            .text_color(cx.theme().palette.alias_label_tertiary)
            .child(progress)
            .into_any_element(),
    )
}

/// Board writes supplied by the slot owner (`actions.unfoldedSet`).
#[derive(Clone)]
pub struct TeamBoardActions {
    pub unfolded_set: Rc<dyn Fn(bool, &mut Window, &mut App)>,
}

impl TeamBoardActions {
    /// Connect directly to the unit's per-Session fold store.
    pub fn store(store: TeamBoardStore) -> Self {
        Self {
            unfolded_set: Rc::new(move |unfolded, _, _| store.unfolded_set(unfolded)),
        }
    }
}

/// Session-panel shared tasks list (`TeamBoard`).
pub struct TeamBoardView {
    team: Option<TeamProjection>,
    unfolded: bool,
    actions: TeamBoardActions,
    expanded_task_id: Option<String>,
    row_focus: HashMap<String, FocusHandle>,
    fold_focus: FocusHandle,
    hover_open: Option<String>,
    pending_hover: Option<(String, u64)>,
    close_serial: u64,
    hover_serial: u64,
    card_hovered: bool,
    motion: MotionClock,
}

impl TeamBoardView {
    pub fn new(actions: TeamBoardActions, cx: &mut Context<Self>) -> Self {
        Self {
            team: None,
            unfolded: false,
            actions,
            expanded_task_id: None,
            row_focus: HashMap::new(),
            fold_focus: cx.focus_handle().tab_stop(true),
            hover_open: None,
            pending_hover: None,
            close_serial: 0,
            hover_serial: 0,
            card_hovered: false,
            motion: MotionClock::default(),
        }
    }

    /// Publish the projection and store fold bit.
    pub fn update(&mut self, team: Option<TeamProjection>, unfolded: bool, cx: &mut Context<Self>) {
        self.team = team;
        self.unfolded = unfolded;
        if let Some(team) = &self.team {
            let ids: Vec<&str> = team.tasks.iter().map(|task| task.id.as_str()).collect();
            self.row_focus
                .retain(|id, _| ids.iter().any(|candidate| *candidate == id.as_str()));
            // `expandedTaskId` is component-local React state. Returning null or
            // hiding a row does not reset it, so keep the id even when this
            // projection no longer contains the task.
        }
        cx.notify();
    }

    pub fn set_motion(&mut self, motion: MotionClock, cx: &mut Context<Self>) {
        self.motion = motion;
        cx.notify();
    }

    pub fn expanded_task_id(&self) -> Option<&str> {
        self.expanded_task_id.as_deref()
    }

    fn toggle_task(&mut self, id: &str, cx: &mut Context<Self>) {
        self.expanded_task_id = if self.expanded_task_id.as_deref() == Some(id) {
            None
        } else {
            // An expanded row already shows the details, so its hover card closes.
            self.hover_open = None;
            self.pending_hover = None;
            Some(id.to_owned())
        };
        cx.notify();
    }

    fn hover_enter(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.expanded_task_id.as_deref() == Some(id) {
            return;
        }
        self.close_serial += 1;
        self.card_hovered = false;
        if self.hover_open.is_some() {
            // Grouped cards replace each other without another dwell.
            self.pending_hover = None;
            self.hover_open = Some(id.to_owned());
            cx.notify();
            return;
        }
        self.hover_serial += 1;
        let serial = self.hover_serial;
        self.pending_hover = Some((id.to_owned(), serial));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(500))
                .await;
            this.update(cx, |this, cx| {
                if this
                    .pending_hover
                    .as_ref()
                    .is_some_and(|(_, s)| *s == serial)
                {
                    let id = this.pending_hover.take().map(|(id, _)| id);
                    this.hover_open = id;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn hover_leave(&mut self, id: &str, cx: &mut Context<Self>) {
        if self
            .pending_hover
            .as_ref()
            .is_some_and(|(pending, _)| pending == id)
        {
            self.pending_hover = None;
        }
        if self.hover_open.as_deref() != Some(id) {
            cx.notify();
            return;
        }
        self.close_serial += 1;
        let serial = self.close_serial;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(120))
                .await;
            this.update(cx, |this, cx| {
                if this.close_serial == serial && !this.card_hovered {
                    this.hover_open = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn card_hover(&mut self, hovered: bool, cx: &mut Context<Self>) {
        self.card_hovered = hovered;
        if hovered {
            self.close_serial += 1;
        } else {
            self.close_serial += 1;
            let serial = self.close_serial;
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                this.update(cx, |this, cx| {
                    if this.close_serial == serial && !this.card_hovered {
                        this.hover_open = None;
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
    }

    fn task_dot(&self, task: &TeamTaskView, window: &mut Window, cx: &App) -> AnyElement {
        state_dot(model::task_dot_state(task), self.motion, window, cx)
    }

    // Cross-lane note: browser `HoverCard` uses anchor-position geometry with
    // viewport fallback. Until the native hover-card lane exists, this keeps
    // the required content/timing/grouping and pins the compact card beside
    // its row; the integrator must replace only this positioning shell.
    fn hover_card(
        &mut self,
        task: &TeamTaskView,
        copy: TeamCopy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let owner = model::owner_label(task, copy);
        let status = model::task_status_label(task, copy);
        let dot = self.task_dot(task, window, cx);
        let mut card = div()
            .id(SharedString::from(format!("team-task-hover-{}", task.id)))
            .absolute()
            .top_0()
            .left(relative(1.0))
            .ml(px(8.0))
            .w(px(244.0))
            .px(px(16.0))
            .py(px(12.0))
            .rounded(px(radius::LG))
            .bg(p.alias_hovercard_bg)
            .shadow(cx.theme().elevation_prominent(p.alias_border_l2))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                this.card_hover(*hovered, cx);
            }))
            .child(
                div()
                    .text_size(px(14.0))
                    .line_height(px(20.0))
                    .text_color(p.alias_hovercard_label_primary)
                    .whitespace_normal()
                    .child(task.subject.clone()),
            )
            .child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(p.alias_hovercard_label_secondary)
                    .line_clamp(6)
                    .overflow_hidden()
                    .child(copy.t_with(TeamKey::HoverOwner, &[("name", owner.as_str())])),
            );
        if !task.description.is_empty() {
            card = card.child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(p.alias_hovercard_label_secondary)
                    .line_clamp(6)
                    .overflow_hidden()
                    .child(task.description.clone()),
            );
        }
        card.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .text_size(px(12.0))
                .line_height(px(20.0))
                .text_color(p.alias_hovercard_label_tertiary)
                .child(dot)
                .child(status),
        )
        .into_any_element()
    }

    fn task_row(
        &mut self,
        task: &TeamTaskView,
        copy: TeamCopy,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let id = task.id.clone();
        let expanded = self.expanded_task_id.as_deref() == Some(task.id.as_str());
        let focus = self
            .row_focus
            .entry(task.id.clone())
            .or_insert_with(|| cx.focus_handle().tab_stop(true))
            .clone();
        let dot = self.task_dot(task, window, cx);
        let owner = model::owner_label(task, copy);
        let chevron = if expanded {
            "chevron-up-outline"
        } else {
            "chevron-down-outline"
        };
        let click_id = id.clone();
        let key_id = id.clone();
        let hover_id = id.clone();
        let mut row = div()
            .id(SharedString::from(format!("team-task-{id}")))
            .track_focus(&focus)
            .tab_index(0)
            .focus_ring(cx)
            .flex()
            .gap(px(style::board::ROW_GAP))
            .w_full()
            .min_w_0()
            .min_h(px(style::board::ROW_MIN_HEIGHT))
            .py(px(style::board::ROW_PAD_Y))
            .px(px(style::board::ROW_PAD_X))
            .rounded(px(radius::SM))
            .text_color(p.alias_label_primary)
            .text_size(px(style::board::SUBJECT_FONT))
            .line_height(px(style::board::SUBJECT_LINE))
            .cursor_pointer()
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                if !event.is_keyboard() {
                    this.toggle_task(&click_id, cx);
                }
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.toggle_task(&key_id, cx);
                }
            }))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.hover_enter(&hover_id, cx);
                } else {
                    this.hover_leave(&hover_id, cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .w(px(style::board::FIXED_WIDTH))
                    .h(px(style::board::FIXED_HEIGHT))
                    .text_color(p.alias_label_tertiary)
                    .child(dot),
            );
        let subject = div().flex_1().min_w_0();
        row = row.child(
            if expanded {
                subject.whitespace_normal()
            } else {
                subject
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
            }
            .child(task.subject.clone()),
        );
        row = row.child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .w(px(style::board::FIXED_WIDTH))
                .h(px(style::board::FIXED_HEIGHT))
                .text_color(p.alias_label_tertiary)
                .child(
                    icon(chevron)
                        .size(style::board::CHEVRON)
                        .color(p.alias_label_tertiary),
                ),
        );
        if expanded {
            row = row.items_start();
        } else {
            row = row.items_center();
        }

        let mut item = div().relative().min_w_0().flex().flex_col().child(row);
        if expanded {
            let mut details = div()
                .pl(px(style::board::DETAILS_PAD_LEFT))
                .pr(px(style::board::DETAILS_PAD_RIGHT))
                .pb(px(style::board::DETAILS_PAD_BOTTOM))
                .text_color(p.alias_label_secondary)
                .text_size(px(style::board::DETAILS_FONT))
                .line_height(px(style::board::DETAILS_LINE))
                .whitespace_normal();
            if !task.description.is_empty() {
                details = details.child(div().whitespace_normal().child(task.description.clone()));
            }
            details = details.child(
                div()
                    .flex()
                    .gap(px(style::board::OWNER_GAP))
                    .min_w_0()
                    .mt(if task.description.is_empty() {
                        px(0.0)
                    } else {
                        px(style::board::OWNER_MARGIN_TOP)
                    })
                    .whitespace_nowrap()
                    .child(
                        div()
                            .flex_none()
                            .child(format!("{}: ", copy.t(TeamKey::Owner))),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("team-task-owner-{}", task.id)))
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            // `onlyWhenClipped` needs text measurement from the
                            // native tooltip lane; the label and 500ms dwell are preserved.
                            .tooltip(tooltip(owner.clone()))
                            .child(owner),
                    ),
            );
            item = item.child(details);
        } else if self.hover_open.as_deref() == Some(task.id.as_str()) {
            item = item.child(self.hover_card(task, copy, window, cx));
        }
        item.into_any_element()
    }

    fn fold_control(
        &mut self,
        plan: &BoardPlan,
        copy: TeamCopy,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let label = model::fold_label(plan, self.unfolded, copy);
        let name = copy.t_with(TeamKey::ListFoldName, &[("label", &label)]);
        let expanded = self.unfolded;
        let chevron = if expanded {
            "chevron-up-outline"
        } else {
            "chevron-down-outline"
        };
        div()
            .id("team-board-fold")
            .track_focus(&self.fold_focus)
            .tab_index(0)
            .focus_ring(cx)
            .flex()
            .items_center()
            .gap(px(style::board::ROW_GAP))
            .min_h(px(28.0))
            .px(px(6.0))
            .rounded(px(radius::SM))
            .text_color(p.alias_label_tertiary)
            .text_size(px(12.0))
            .cursor_pointer()
            .hover(move |s| {
                s.bg(p.alias_interactive_bg_hover)
                    .text_color(p.alias_label_secondary)
            })
            .tooltip(tooltip(name))
            .on_click(cx.listener(|this, _, window, cx| {
                let next = !this.unfolded;
                (this.actions.unfolded_set)(next, window, cx);
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    window.prevent_default();
                    cx.stop_propagation();
                    let next = !this.unfolded;
                    (this.actions.unfolded_set)(next, window, cx);
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(16.0))
                    .child(icon(chevron).size(14.0).color(p.alias_label_tertiary)),
            )
            .child(div().min_w_0().truncate().child(label))
            .into_any_element()
    }
}

impl Render for TeamBoardView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let copy = TeamCopy::from_app(cx);
        let Some(plan) = model::board_plan(self.team.as_ref(), self.unfolded) else {
            return div().hidden();
        };
        let p = cx.theme().palette;
        let mut board = div().min_w_0().flex().flex_col();
        if let Some(failure) = self.team.as_ref().and_then(|team| team.failure.clone()) {
            board = board.child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(style::board::ERROR_GAP))
                    .py(px(style::board::ERROR_PAD_Y))
                    .px(px(style::board::ERROR_PAD_X))
                    .text_color(p.alias_state_error_primary)
                    .text_size(px(style::board::ERROR_FONT))
                    .line_height(px(style::board::ERROR_LINE))
                    .whitespace_normal()
                    .child(state_dot(TaskDotState::Error, self.motion, window, cx))
                    .child(copy.t_with(TeamKey::Failure, &[("message", &failure)])),
            );
        }
        if !plan.shown.is_empty() {
            let mut tasks = div().flex().flex_col().min_w_0();
            for task in &plan.shown {
                tasks = tasks.child(self.task_row(task, copy, window, cx));
            }
            board = board.child(tasks);
        }
        if plan.foldable {
            board = board.child(self.fold_control(&plan, copy, cx));
        }
        board
    }
}

struct RowHover {
    start: Instant,
    from: f32,
    over: bool,
}

impl RowHover {
    fn new() -> Self {
        Self {
            start: Instant::now(),
            from: 0.0,
            over: false,
        }
    }

    fn value(&self, now: Instant, reduced: bool) -> f32 {
        let to = f32::from(u8::from(self.over));
        if reduced {
            return to;
        }
        let t = now.duration_since(self.start).as_secs_f32() / motion::FAST.as_secs_f32();
        self.from + (to - self.from) * motion::cubic_bezier((0.25, 0.1, 0.25, 1.0), t)
    }

    fn set(&mut self, over: bool, reduced: bool) {
        let now = Instant::now();
        self.from = self.value(now, reduced);
        self.start = now;
        self.over = over;
    }
}

/// Read-only historical `/team` failure or fallback output (`TeamCommandRow`).
pub struct TeamCommandRowView {
    node: TeamCommandNode,
    expanded: bool,
    disclosure_focus: FocusHandle,
    scroll: ScrollHandle,
    hover: RowHover,
    shimmer_since: Option<Instant>,
    reduced_motion: bool,
    hover_available: bool,
}

impl TeamCommandRowView {
    pub fn new(node: TeamCommandNode, cx: &mut Context<Self>) -> Self {
        Self {
            shimmer_since: node.outcome.is_none().then(Instant::now),
            node,
            expanded: false,
            disclosure_focus: cx.focus_handle().tab_stop(true),
            scroll: ScrollHandle::new(),
            hover: RowHover::new(),
            reduced_motion: false,
            hover_available: true,
        }
    }

    /// Update the durable node without resetting expansion.
    pub fn update(&mut self, node: TeamCommandNode, cx: &mut Context<Self>) {
        if node.outcome.is_none() != self.node.outcome.is_none() {
            self.shimmer_since = node.outcome.is_none().then(Instant::now);
        }
        if self.node.outcome.is_some() && (!self.expanded || node.outcome.is_none()) {
            self.scroll = ScrollHandle::new();
        }
        self.node = node;
        cx.notify();
    }

    pub fn set_environment(
        &mut self,
        reduced_motion: bool,
        hover_available: bool,
        cx: &mut Context<Self>,
    ) {
        self.reduced_motion = reduced_motion;
        self.hover_available = hover_available;
        cx.notify();
    }

    pub fn is_open(&self) -> bool {
        self.expanded && model::command_expandable(&self.node)
    }

    fn toggle(&mut self, cx: &mut Context<Self>) {
        if model::command_expandable(&self.node) {
            self.expanded = !self.expanded;
            if !self.expanded {
                self.scroll = ScrollHandle::new();
            }
            cx.notify();
        }
    }
}

impl Render for TeamCommandRowView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        let copy = TeamCopy::from_app(cx);
        let theme = cx.theme();
        let p = theme.palette;
        let typography = &theme.typography;
        let failed = self
            .node
            .outcome
            .as_ref()
            .is_some_and(|outcome| outcome.failed());
        let expandable = model::command_expandable(&self.node);
        let open = self.is_open();
        let hover = if self.hover_available {
            self.hover.value(now, self.reduced_motion)
        } else {
            0.0
        };
        if !self.reduced_motion
            && self.hover_available
            && now.duration_since(self.hover.start) < motion::FAST
        {
            window.request_animation_frame();
        }
        let ink = mix(p.alias_label_tertiary, p.alias_label_secondary, hover);
        let sweep = self
            .shimmer_since
            .filter(|_| !self.reduced_motion)
            .and_then(|start| {
                let elapsed = now.duration_since(start).as_secs_f32();
                window.request_animation_frame();
                (elapsed >= 0.3).then(|| {
                    let step = (((elapsed - 0.3) % 1.5) * 32.0).floor();
                    step / 16.0 - 1.0
                })
            });
        let shimmer = |color, position: f32| {
            let strength = sweep.map_or(0.0, |x| {
                ((0.5 - (x + 0.5 - position).abs()) / 0.4).clamp(0.0, 1.0)
            });
            mix(color, p.alias_label_shimmer, strength)
        };
        let row_height = style::command::ROW_HEIGHT + typography.delta();
        let leading = style::command::LEADING_WIDTH + typography.delta();
        let icon_size = style::command::ICON + typography.delta();
        let leading_glyph = if open {
            icon("chevron-up-outline").size(icon_size).color(ink)
        } else {
            icon("users-outline").size(icon_size).color(ink)
        };
        let mut row = div()
            .id("team-command-row")
            .flex()
            .items_center()
            .min_w_0()
            .h(px(row_height))
            .overflow_hidden()
            .font_family(typography.text_family.clone())
            .text_size(px(typography.secondary_size()))
            .line_height(px(row_height))
            .text_color(ink)
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                this.hover.set(*over, this.reduced_motion);
                cx.notify();
            }))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(leading))
                    .mr(px(style::command::LEADING_MARGIN_RIGHT))
                    .child(
                        div()
                            .opacity(if open || !expandable {
                                1.0
                            } else {
                                1.0 - hover
                            })
                            .child(leading_glyph),
                    )
                    .when(expandable && !open, |slot| {
                        slot.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .opacity(hover)
                                .child(icon("chevron-down-outline").size(icon_size).color(ink)),
                        )
                    }),
            )
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .font_weight(gpui::FontWeight::NORMAL)
                    .text_color(shimmer(ink, 0.2))
                    .child(copy.t(TeamKey::CommandTitle)),
            )
            .child(
                div()
                    .flex_none()
                    .size(px(style::command::SEPARATOR_SIZE))
                    .rounded(px(1.0))
                    .mx(px(style::command::SEPARATOR_MARGIN_X))
                    .bg(shimmer(p.alias_label_caption, 0.45)),
            )
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .truncate()
                    .text_color(if failed {
                        p.alias_state_error_primary
                    } else {
                        shimmer(ink, 0.72)
                    })
                    .child(model::command_summary(&self.node, copy)),
            );
        if expandable {
            row = row
                .track_focus(&self.disclosure_focus)
                .tab_index(0)
                .cursor_pointer()
                .focus_ring(cx)
                .on_click(cx.listener(|this, event: &ClickEvent, _, cx| {
                    if !event.is_keyboard() {
                        this.toggle(cx);
                    }
                }))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.toggle(cx);
                    }
                }));
        }
        let mut root = div().flex().flex_col().min_w_0().child(row);
        if open {
            if let Some(body) = self
                .node
                .outcome
                .as_ref()
                .and_then(|outcome| outcome.text())
            {
                let body_text = body.to_owned();
                let body = div()
                    .px(px(style::command::BODY_PAD_X))
                    .py(px(style::command::BODY_PAD_Y))
                    .font_family(typography.code_family.clone())
                    .text_size(px(typography.code_font_size))
                    .line_height(px(style::command::BODY_LINE
                        + (typography.code_font_size - style::command::BODY_FONT)))
                    .text_color(if failed {
                        p.alias_state_error_primary
                    } else {
                        p.alias_label_primary
                    })
                    .whitespace_normal()
                    .child(body_text);
                root = root.child(
                    div()
                        .max_h(px(style::command::BODY_MAX_HEIGHT))
                        .overflow_hidden()
                        .ml(px(style::command::BODY_MARGIN_LEFT))
                        .my(px(style::command::BODY_MARGIN_Y))
                        .border(px(style::command::BORDER))
                        .border_color(p.alias_border_l1)
                        .rounded(px(radius::LG))
                        .bg(p.alias_markdown_code_block)
                        .child(
                            scroll_area(
                                "team-command-output",
                                &self.scroll,
                                Elevation::L1,
                                body,
                                cx,
                            )
                            .on_scroll_wheel(|_, window, _| window.refresh()),
                        ),
                );
            }
        }
        root
    }
}

/// Open the Team pane in the model menu (`openPane({ key, title })`).
pub type OpenPane = Rc<dyn Fn(&'static str, String, &mut Window, &mut App)>;

/// `TeamModeToggle`: the summary row in the model menu, when available.
pub fn team_mode_summary(
    team: Option<&TeamProjection>,
    eligibility: TeamSessionEligibility,
    locked: bool,
    copy: TeamCopy,
    open_pane: OpenPane,
    cx: &App,
) -> Option<AnyElement> {
    if !eligibility.root() {
        return None;
    }
    let team = team?;
    let p = cx.theme().palette;
    let title = copy.t(TeamKey::CommandTitle).to_string();
    let state = copy.t(if team.enabled {
        TeamKey::ModeOn
    } else {
        TeamKey::ModeOff
    });
    let mut row = div()
        .id("team-mode-summary")
        .flex()
        .items_center()
        .gap(px(style::mode::SUMMARY_GAP))
        .w_full()
        .h(px(style::mode::SUMMARY_HEIGHT))
        .px(px(style::mode::SUMMARY_PAD_X))
        .rounded(px(radius::MD))
        .text_color(p.alias_label_primary)
        .text_size(px(style::mode::FONT))
        .line_height(px(style::mode::LINE))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .child(copy.t(TeamKey::CommandTitle)),
        )
        .child(
            div()
                .flex_none()
                .text_color(p.alias_label_tertiary)
                .child(state),
        )
        .child(
            icon("chevron-right-outline")
                .size(style::mode::CHEVRON)
                .color(p.alias_label_tertiary),
        );
    if locked {
        row = row.opacity(0.5).cursor_default();
    } else {
        row = row
            .cursor_pointer()
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .on_click(move |_, window, cx| {
                open_pane("agent-team", title.clone(), window, cx);
            });
    }
    Some(row.into_any_element())
}

/// Focusable native entity for the model-menu summary (`TeamModeToggle`).
///
/// The stateless [`team_mode_summary`] helper is useful for layout adapters,
/// but this view is the behavioral surface: it carries the row's focus handle
/// and keyboard activation just like the HTML menu item button.
pub struct TeamModeSummaryView {
    team: Option<TeamProjection>,
    eligibility: TeamSessionEligibility,
    locked: bool,
    open_pane: OpenPane,
    focus: FocusHandle,
}

impl TeamModeSummaryView {
    pub fn new(open_pane: OpenPane, cx: &mut Context<Self>) -> Self {
        Self {
            team: None,
            eligibility: TeamSessionEligibility::default(),
            locked: false,
            open_pane,
            focus: cx.focus_handle().tab_stop(true),
        }
    }

    pub fn update(
        &mut self,
        team: Option<TeamProjection>,
        eligibility: TeamSessionEligibility,
        locked: bool,
        cx: &mut Context<Self>,
    ) {
        self.team = team;
        self.eligibility = eligibility;
        self.locked = locked;
        cx.notify();
    }
}

impl Render for TeamModeSummaryView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.eligibility.root() || self.team.is_none() {
            return div().hidden().into_any_element();
        }
        let copy = TeamCopy::from_app(cx);
        let team = self.team.as_ref().expect("checked above");
        let p = cx.theme().palette;
        let title = copy.t(TeamKey::CommandTitle).to_string();
        let state = copy.t(if team.enabled {
            TeamKey::ModeOn
        } else {
            TeamKey::ModeOff
        });
        let mut row = div()
            .id("team-mode-summary")
            .track_focus(&self.focus)
            .tab_index(if self.locked { -1 } else { 0 })
            .focus_ring(cx)
            .flex()
            .items_center()
            .gap(px(style::mode::SUMMARY_GAP))
            .w_full()
            .h(px(style::mode::SUMMARY_HEIGHT))
            .px(px(style::mode::SUMMARY_PAD_X))
            .rounded(px(radius::MD))
            .text_color(p.alias_label_primary)
            .text_size(px(style::mode::FONT))
            .line_height(px(style::mode::LINE))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(copy.t(TeamKey::CommandTitle)),
            )
            .child(
                div()
                    .flex_none()
                    .text_color(p.alias_label_tertiary)
                    .child(state),
            )
            .child(
                icon("chevron-right-outline")
                    .size(style::mode::CHEVRON)
                    .color(p.alias_label_tertiary),
            );
        if self.locked {
            row = row.opacity(0.5).cursor_default();
        } else {
            row = row
                .cursor_pointer()
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if !event.is_keyboard() {
                        (this.open_pane)("agent-team", title.clone(), window, cx);
                    }
                }))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        window.prevent_default();
                        cx.stop_propagation();
                        let title = TeamCopy::from_app(cx).t(TeamKey::CommandTitle).to_string();
                        (this.open_pane)("agent-team", title, window, cx);
                    }
                }));
        }
        row.into_any_element()
    }
}

/// Host operations supplied to the Team settings pane.
#[derive(Clone)]
pub struct TeamModePaneActions {
    /// Save the selection; `Ok(None)` is success, `Ok(Some(message))` is a refusal,
    /// and `Err(message)` is the rejection reason (`Error.message` in TypeScript).
    pub select_team_mode: Rc<dyn Fn(bool) -> Task<Result<Option<String>, String>>>,
    pub request_disable_confirmation: Action,
    pub dismiss: Action,
    pub report_failure: FailureAction,
}

/// Model-menu Team settings pane (`TeamModePane`).
pub struct TeamModePaneView {
    team: Option<TeamProjection>,
    model_selection: Option<ModelSelectionProjection>,
    eligibility: TeamSessionEligibility,
    locked: bool,
    actions: TeamModePaneActions,
    pending: bool,
    focus: FocusHandle,
    thumb_transition: Option<(Instant, f32)>,
    autofocus_switch: bool,
}

impl TeamModePaneView {
    pub fn new(actions: TeamModePaneActions, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            team: None,
            model_selection: None,
            eligibility: TeamSessionEligibility::default(),
            locked: false,
            actions,
            pending: false,
            focus: cx.focus_handle().tab_stop(true),
            thumb_transition: None,
            autofocus_switch: false,
        }
    }

    pub fn update(
        &mut self,
        team: Option<TeamProjection>,
        model_selection: Option<ModelSelectionProjection>,
        eligibility: TeamSessionEligibility,
        locked: bool,
        cx: &mut Context<Self>,
    ) {
        if self.team.as_ref().map(|team| team.enabled) != team.as_ref().map(|team| team.enabled) {
            self.thumb_transition = Some((Instant::now(), self.thumb_offset()));
        }
        let first_mount = self.team.is_none() && team.is_some();
        self.team = team;
        self.model_selection = model_selection;
        self.eligibility = eligibility;
        self.locked = locked;
        if first_mount && self.interactive() {
            self.autofocus_switch = true;
        }
        cx.notify();
    }

    fn checked(&self) -> bool {
        self.team.as_ref().is_some_and(|team| team.enabled)
    }

    fn interactive(&self) -> bool {
        !model::mode_switch_disabled(self.locked, self.pending, self.model_selection.is_some())
    }

    fn thumb_offset(&self) -> f32 {
        let target = if self.checked() {
            style::mode::THUMB_TRAVEL
        } else {
            0.0
        };
        match self.thumb_transition {
            Some((start, prior)) => {
                let progress =
                    start.elapsed().as_secs_f32() / (style::mode::THUMB_MS as f32 / 1000.0);
                prior + (target - prior) * motion::cubic_bezier((0.25, 0.1, 0.25, 1.0), progress)
            }
            None => target,
        }
    }

    pub fn select(&mut self, enabled: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.interactive() {
            return;
        }
        match model::mode_selection(enabled, self.model_selection.as_ref()) {
            ModeSelection::ConfirmDisable => {
                (self.actions.dismiss)(window, cx);
                (self.actions.request_disable_confirmation)(window, cx);
            }
            ModeSelection::Write(enabled) => {
                self.pending = true;
                cx.notify();
                let task = (self.actions.select_team_mode)(enabled);
                cx.spawn_in(window, async move |this, cx| {
                    let result = task.await;
                    this.update_in(cx, |this, window, cx| {
                        this.pending = false;
                        let failure = match result {
                            Ok(failure) => failure,
                            Err(error) => Some(error),
                        };
                        if let Some(message) = failure {
                            let copy = TeamCopy::from_app(cx);
                            let text = copy
                                .t_with(TeamKey::ModeFailed, &[("message", &message)])
                                .to_string();
                            (this.actions.report_failure)(text, window, cx);
                        }
                        cx.notify();
                    })
                    .ok();
                })
                .detach();
            }
        }
    }
}

impl Render for TeamModePaneView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.eligibility.root() || self.team.is_none() {
            return div().hidden();
        }
        if self.thumb_transition.is_some_and(|(start, _)| {
            start.elapsed() < Duration::from_millis(style::mode::THUMB_MS)
        }) {
            window.request_animation_frame();
        }
        if self.autofocus_switch {
            self.autofocus_switch = false;
            self.focus.focus(window);
        }
        let copy = TeamCopy::from_app(cx);
        let p = cx.theme().palette;
        let checked = self.checked();
        let interactive = self.interactive();
        let offset = self.thumb_offset();
        let mut switch = div()
            .id("team-mode-switch")
            .track_focus(&self.focus)
            .tab_index(if interactive { 0 } else { -1 })
            .focus_ring(cx)
            .flex_none()
            .w(px(style::mode::SWITCH_WIDTH))
            .h(px(style::mode::SWITCH_HEIGHT))
            .p(px(style::mode::SWITCH_PAD))
            .rounded_full()
            .bg(if checked {
                p.alias_brand_primary
            } else {
                p.alias_border_l3
            })
            .child(
                div()
                    .size(px(style::mode::THUMB))
                    .rounded_full()
                    .ml(px(offset))
                    .bg(if checked {
                        p.alias_label_primary_foreground
                    } else {
                        p.alias_switch_thumb
                    }),
            );
        if !interactive {
            switch = switch.opacity(0.5);
        }
        let mut row = div()
            .id("team-mode-switch-row")
            .relative()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(style::mode::ROW_GAP))
            .min_h(px(style::mode::ROW_MIN_HEIGHT))
            .px(px(style::mode::ROW_PAD_X))
            .rounded(px(radius::MD))
            .text_color(p.alias_label_primary)
            .text_size(px(style::mode::FONT))
            .line_height(px(style::mode::LINE))
            .child(
                div()
                    .min_w_0()
                    .whitespace_normal()
                    .child(copy.t(TeamKey::ModeLabel)),
            )
            .child(switch);
        if interactive {
            row = row
                .cursor_pointer()
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                    if !event.is_keyboard() {
                        this.select(!checked, window, cx);
                    }
                }))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        window.prevent_default();
                        cx.stop_propagation();
                        let checked = this.checked();
                        this.select(!checked, window, cx);
                    }
                }));
        } else {
            row = row.cursor_default();
        }
        div().flex().flex_col().min_w_0().child(row).child(
            div()
                .py(px(style::mode::DESCRIPTION_PAD_Y))
                .px(px(style::mode::DESCRIPTION_PAD_X))
                .text_color(p.alias_label_secondary)
                .text_size(px(style::mode::DESCRIPTION_FONT))
                .line_height(px(style::mode::DESCRIPTION_LINE))
                .whitespace_normal()
                .child(copy.t(TeamKey::ModeDescription)),
        )
    }
}

/// Host callbacks of the shell-level disable confirmation.
#[derive(Clone)]
pub struct TeamDisableActions {
    /// Clear the pending request only when its Session still matches.
    pub cancel_disable: SessionAction,
    /// Same result contract as `disableTeam` / `selectTeamMode(sessionId, false)`.
    pub disable_team: Rc<dyn Fn(String) -> Task<Result<Option<String>, String>>>,
}

/// Session-targeted confirmation that outlives the model menu (`TeamDisableConfirmation`).
pub struct TeamDisableConfirmationView {
    request: Option<TeamDisableRequest>,
    state: DisableFormState,
    actions: TeamDisableActions,
    cancel_focus: FocusHandle,
    confirm_focus: FocusHandle,
    close_focus: FocusHandle,
    body_scroll: ScrollHandle,
    autofocus_cancel: bool,
    enter_since: Option<Instant>,
    reduced_motion: bool,
}

impl TeamDisableConfirmationView {
    pub fn new(actions: TeamDisableActions, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            request: None,
            state: DisableFormState::Ready,
            actions,
            cancel_focus: cx.focus_handle().tab_stop(true),
            confirm_focus: cx.focus_handle().tab_stop(true),
            close_focus: cx.focus_handle().tab_stop(true),
            body_scroll: ScrollHandle::new(),
            autofocus_cancel: false,
            enter_since: None,
            reduced_motion: false,
        }
    }

    /// Reduced-motion environment (`prefers-reduced-motion`).
    pub fn set_reduced_motion(&mut self, reduced_motion: bool, cx: &mut Context<Self>) {
        self.reduced_motion = reduced_motion;
        cx.notify();
    }

    /// Publish the shell request. A new Session key resets the form, matching
    /// React's `<DisableConfirmationForm key={request.sessionId}>`.
    pub fn update_request(&mut self, request: Option<TeamDisableRequest>, cx: &mut Context<Self>) {
        let remounted = match (&self.request, &request) {
            (None, Some(_)) => true,
            (Some(previous), Some(next)) => previous.session_id != next.session_id,
            _ => false,
        };
        if remounted {
            self.state = DisableFormState::Ready;
            self.body_scroll = ScrollHandle::new();
            self.autofocus_cancel = true;
            self.enter_since = Some(Instant::now());
        }
        self.request = request;
        cx.notify();
    }

    fn saving(&self) -> bool {
        matches!(self.state, DisableFormState::Saving)
    }

    pub fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving() {
            return;
        }
        if let Some(request) = &self.request {
            (self.actions.cancel_disable)(&request.session_id, window, cx);
        }
    }

    pub fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving() {
            return;
        }
        let Some(request) = self.request.clone() else {
            return;
        };
        self.state = DisableFormState::Saving;
        cx.notify();
        let task = (self.actions.disable_team)(request.session_id.clone());
        cx.spawn_in(window, async move |this, cx| {
            let result = task.await;
            this.update_in(cx, |this, window, cx| {
                let failure = match result {
                    Ok(failure) => failure,
                    Err(error) => Some(error),
                };
                match failure {
                    // Even after the keyed React form is replaced, its settled
                    // success closure still calls `cancelDisable(original)`; the
                    // store then decides whether that Session is current.
                    None => (this.actions.cancel_disable)(&request.session_id, window, cx),
                    // A failure only mutates the still-mounted keyed form.
                    Some(message) => {
                        if this
                            .request
                            .as_ref()
                            .is_some_and(|current| current.session_id == request.session_id)
                        {
                            this.state = DisableFormState::Failed(message);
                        }
                    }
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn button(
        id: &'static str,
        focus: &FocusHandle,
        label: SharedString,
        primary: bool,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let p = cx.theme().palette;
        let mut button = div()
            .id(id)
            .track_focus(focus)
            .tab_index(if disabled { -1 } else { 0 })
            .focus_ring(cx)
            .flex()
            .items_center()
            .justify_center()
            .h(px(style::dialog::BUTTON_HEIGHT))
            .px(px(style::dialog::BUTTON_PAD_X))
            .rounded(px(radius::MD))
            .text_size(px(style::dialog::BUTTON_FONT))
            .line_height(px(style::dialog::BUTTON_LINE))
            .child(label);
        if primary {
            button = button
                .bg(p.alias_button_primary_fill)
                .text_color(p.alias_label_primary_foreground);
            if !disabled {
                button = button.hover(move |s| s.bg(p.alias_button_primary_hover));
            }
        } else {
            button = button
                .border(px(0.5))
                .border_color(p.alias_border_l3)
                .text_color(p.alias_label_primary);
            if !disabled {
                button = button.hover(move |s| s.bg(p.alias_interactive_bg_hover));
            }
        }
        if disabled {
            button.opacity(0.4).cursor_default()
        } else {
            button.cursor_pointer()
        }
    }
}

impl Render for TeamDisableConfirmationView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.request.is_none() {
            return div().hidden();
        }
        if self.autofocus_cancel {
            self.autofocus_cancel = false;
            self.cancel_focus.focus(window);
        }
        let enter = if self.reduced_motion {
            1.0
        } else if let Some(start) = self.enter_since {
            let progress =
                (start.elapsed().as_secs_f32() / motion::STANDARD.as_secs_f32()).clamp(0.0, 1.0);
            if progress < 1.0 {
                window.request_animation_frame();
            }
            motion::ease_in_out(progress)
        } else {
            1.0
        };
        let copy = TeamCopy::from_app(cx);
        let p = cx.theme().palette;
        let saving = self.saving();
        let cancel_label = copy.t(TeamKey::DisableCancel);
        let confirm_label = copy.t(TeamKey::DisableConfirm);
        let mut cancel = Self::button(
            "team-disable-cancel",
            &self.cancel_focus,
            cancel_label,
            false,
            saving,
            cx,
        );
        if !saving {
            cancel = cancel
                .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx)))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.cancel(window, cx);
                    }
                }));
        }
        let mut confirm = Self::button(
            "team-disable-confirm",
            &self.confirm_focus,
            confirm_label,
            true,
            saving,
            cx,
        );
        if !saving {
            confirm = confirm
                .on_click(cx.listener(|this, _, window, cx| this.confirm(window, cx)))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                    if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                        window.prevent_default();
                        cx.stop_propagation();
                        this.confirm(window, cx);
                    }
                }));
        }
        let close = div()
            .id("team-disable-close")
            .track_focus(&self.close_focus)
            .tab_index(0)
            .focus_ring(cx)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(style::dialog::CLOSE_SIZE))
            .rounded(px(radius::SM))
            .text_color(p.alias_label_secondary)
            .cursor_pointer()
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .tooltip(tooltip(copy.t(TeamKey::DisableClose)))
            .child(
                icon("close-outline")
                    .size(style::dialog::CLOSE_ICON)
                    .color(p.alias_label_secondary),
            )
            .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx)))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.cancel(window, cx);
                }
            }));

        let mut copy_block = div()
            .min_w_0()
            .whitespace_normal()
            .text_color(p.alias_label_secondary)
            .text_size(px(style::dialog::COPY_FONT))
            .line_height(px(style::dialog::COPY_LINE))
            .child(copy.t(TeamKey::DisableDescription))
            .child(
                div()
                    .mt(px(style::dialog::COPY_PARAGRAPH_GAP))
                    .child(copy.t(TeamKey::DisableWarning)),
            );
        if let DisableFormState::Failed(message) = &self.state {
            copy_block = copy_block.child(
                div()
                    .mt(px(style::dialog::ERROR_MARGIN_TOP))
                    .text_color(p.alias_state_error_primary)
                    .whitespace_normal()
                    .child(copy.t_with(TeamKey::ModeFailed, &[("message", message)])),
            );
        }

        let dialog = div()
            .w(px(style::dialog::WIDTH))
            .max_w_full()
            .max_h_full()
            .pb(px(style::dialog::DIALOG_BOTTOM_PAD))
            .overflow_hidden()
            .rounded(px(radius::PANEL))
            .bg(p.alias_bg_layer_2)
            .shadow(cx.theme().elevation_prominent(p.alias_border_l2))
            .opacity(enter)
            .flex()
            .flex_col()
            .gap(px(style::dialog::DIALOG_GAP))
            .child(scroll_area(
                "team-disable-content",
                &self.body_scroll,
                Elevation::L2,
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .pt(px(style::dialog::HEADER_PAD_TOP))
                            .px(px(style::dialog::HEADER_PAD_X))
                            .pb(px(style::dialog::HEADER_PAD_BOTTOM))
                            .child(
                                div()
                                    .flex()
                                    .items_start()
                                    .gap(px(style::dialog::WARNING_GAP))
                                    .min_w_0()
                                    .text_color(p.alias_label_primary)
                                    .text_size(px(style::dialog::TITLE_FONT))
                                    .line_height(px(style::dialog::TITLE_LINE))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .child(
                                        div().pt(px(style::dialog::WARNING_ICON_TOP)).child(
                                            icon("warning-outline")
                                                .size(style::dialog::WARNING_ICON)
                                                .color(p.alias_state_warn_primary),
                                        ),
                                    )
                                    .child(copy.t(TeamKey::DisableTitle)),
                            )
                            .child(close),
                    )
                    .child(div().px(px(style::dialog::BODY_PAD_X)).child(copy_block)),
                cx,
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(style::dialog::FOOTER_GAP))
                    .px(px(style::dialog::FOOTER_PAD_X))
                    .child(cancel)
                    .child(confirm),
            );

        // Cross-lane note: the browser Modal primitive also owns focus
        // containment/restoration, frame-dependent insets, shortcut scoping,
        // and backdrop-filter blur. Those belong in the native modal host;
        // this view owns the complete dialog content, mask dismissal, Escape,
        // enter fade, scroll region, autofocus, and action state machine.
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .p(px(style::dialog::VIEWPORT_AIR))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    window.prevent_default();
                    cx.stop_propagation();
                    this.cancel(window, cx);
                }
            }))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .bg(p.alias_bg_mask_1)
                    .opacity(enter)
                    .on_mouse_down(
                        gpui::MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            this.cancel(window, cx);
                        }),
                    ),
            )
            .child(dialog)
    }
}
