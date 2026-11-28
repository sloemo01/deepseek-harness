//! Native GPUI rendering of `JobsSection` and `JobsRunningIndicator`.
//!
//! The view is a pure presentation entity: the integrator pushes roster and
//! observation snapshots through [`JobsSectionView::update`] and supplies the
//! [`JobsSectionActions`] facade (the `jobs` client service: `watchRows`,
//! `observe`, `kill`), which has no Rust lane yet.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{
    self, Animation, AnimationExt, AnyElement, App, Context, Hsla, Rgba, ScrollHandle,
    SharedString, Transformation, Window, div, px, radians,
};
use dsh_ui_prelude::metrics::radius;
use dsh_ui_prelude::{ActiveTheme, icon};

use super::copy::JobsCopy;
use super::model::{
    self, JobGroup, JobStatus, JobView, JobsSectionState, JobsSnapshot, KillPhase, KillState,
    ObservedJob, StateDotState,
};
use super::style::{list as row_style, panel as panel_style, stop as stop_style};
use super::terminal::{self, TerminalPanel};

/// Stop function of one roster/observation stream (`watchRows`/`observe`
/// return values; reference-counted by the client service in the oracle).
pub type StreamStop = Box<dyn FnOnce()>;

/// `JobsSectionInjected`/`JobsRunningIndicatorInjected`: the injected face of
/// the registration, closing over the client `jobs` service. Cross-lane
/// facade: the job-controller client lane owns the real implementation; the
/// integrator adapts it to these plain callbacks.
#[derive(Clone, Default)]
pub struct JobsSectionActions {
    /// Keep one session's roster current while the list is mounted.
    pub watch_rows: Option<Rc<dyn Fn(&str) -> StreamStop>>,
    /// Start observing one job's live output.
    pub observe: Option<Rc<dyn Fn(Option<&str>, &str) -> StreamStop>>,
    /// Kill one background job on the human's behalf. The request is
    /// fire-and-forget at this seam: the integrator delivers the RPC's
    /// admission verdict back through [`JobsSectionView::kill_resolved`],
    /// where `true` means the registry admitted the request (`requested` or
    /// `already-finished`).
    pub kill_job: Option<Rc<dyn Fn(&str, &str)>>,
    /// `useAccess('job/kill')`: a reader that may list a job but not stop it
    /// sees the row only.
    pub may_kill: bool,
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Marquee travel speed (`PX_PER_MS`): slow enough to read the text as it passes.
const MARQUEE_PX_PER_MS: f32 = 0.03;
/// Overflow this small hides no meaningful tail (`MIN_REVEAL_PX`).
const MARQUEE_MIN_REVEAL: f32 = 8.0;
/// Copy feedback window (`useClipboardCopy`'s one second).
const COPIED_HOLD: Duration = Duration::from_millis(1_000);

/// Solid 6px core in the 10px slot (`StateDot .dot`), or the rotating arc for `ongoing`.
fn state_dot(state: StateDotState, id: SharedString, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    let color: Hsla = match state {
        StateDotState::Done => p.alias_state_success_primary.into(),
        StateDotState::Warning => p.alias_state_warn_primary.into(),
        StateDotState::Error => p.alias_state_error_primary.into(),
        StateDotState::Idle => p.alias_state_idle_primary.into(),
        StateDotState::Ongoing => p.alias_label_tertiary.into(),
    };
    if state == StateDotState::Ongoing {
        // `loading-outline` rotating continuously at the spinner's 1.5s period.
        return gpui::svg()
            .path(dsh_ui_prelude::icons::icon_asset_path(
                "loading-outline",
                dsh_ui_prelude::icons::IconWeight::Regular,
            ))
            .size(px(14.0))
            .text_color(color)
            .with_animation(
                id,
                Animation::new(Duration::from_millis(1500)).repeat(),
                |image, progress| {
                    image.with_transformation(Transformation::rotate(radians(
                        progress * std::f32::consts::TAU,
                    )))
                },
            )
            .into_any_element();
    }
    div()
        .flex_none()
        .size(px(10.0))
        .child(div().absolute().inset(px(2.0)).rounded_full().bg(color))
        .into_any_element()
}

/// The hover card's content (`conversation.session.panel.details`): the kind
/// line, the status with its dot, and the duration fact. Facade: the oracle
/// renders this through the session-panel details factory; until that lane
/// lands, the same data renders in one tooltip-styled card.
struct DetailsCard {
    kind: String,
    state: StateDotState,
    status: String,
    duration: String,
}

impl Render for DetailsCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .max_w(px(360.0))
            .px(px(8.0))
            .py(px(6.0))
            .rounded(px(radius::SM))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .text_size(px(12.0))
            .line_height(px(18.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(self.kind.clone())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(state_dot(self.state, "details-state".into(), cx))
                    .child(self.status.clone()),
            )
            .child(
                div().flex().gap(px(6.0)).child(
                    div()
                        .text_color(p.alias_label_tertiary)
                        .child(self.duration.clone()),
                ),
            )
    }
}

struct SimpleTooltip(SharedString);

impl Render for SimpleTooltip {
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

fn simple_tooltip(text: SharedString) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView {
    move |_, cx| cx.new(|_| SimpleTooltip(text.clone())).into()
}

/// Session panel section for this session's background jobs (`JobsSection`).
pub struct JobsSectionView {
    session_id: String,
    copy: JobsCopy,
    actions: JobsSectionActions,
    /// The session's roster rows as last published.
    rows: Vec<JobView>,
    observed: HashMap<String, ObservedJob>,
    store: JobsSectionState,
    expanded_key: Option<String>,
    now: u64,
    kill_phase: Option<KillPhase>,
    /// Rosters/observation stream stops (`useEffect` cleanup in the oracle).
    roster_stop: Option<StreamStop>,
    observation: Option<(String, StreamStop)>,
    /// Ticker generation: the 1s clock runs only while the list shows something that moves.
    ticker_generation: u64,
    ticker_running: bool,
    /// Copy feedback `(generation)` for the one expanded panel.
    copied_generation: u64,
    copy_confirmed: Option<u64>,
    terminal_scroll: ScrollHandle,
    marquee_scrolls: HashMap<String, ScrollHandle>,
    marquee_row: Option<String>,
}

impl JobsSectionView {
    pub fn new(
        session_id: impl Into<String>,
        copy: JobsCopy,
        actions: JobsSectionActions,
        cx: &mut Context<Self>,
    ) -> Self {
        let session_id = session_id.into();
        // The roster follows the mounted section: one stream while it lives.
        let roster_stop = actions.watch_rows.as_ref().map(|watch| watch(&session_id));
        let mut view = Self {
            session_id,
            copy,
            actions,
            rows: Vec::new(),
            observed: HashMap::new(),
            store: JobsSectionState::default(),
            expanded_key: None,
            now: now_millis(),
            kill_phase: None,
            roster_stop,
            observation: None,
            ticker_generation: 0,
            ticker_running: false,
            copied_generation: 0,
            copy_confirmed: None,
            terminal_scroll: ScrollHandle::new(),
            marquee_scrolls: HashMap::new(),
            marquee_row: None,
        };
        view.ensure_clock(cx);
        view
    }

    /// Publish a new snapshot (the renderer's `useJobs` re-render in the oracle).
    pub fn update(&mut self, snapshot: &JobsSnapshot, cx: &mut Context<Self>) {
        self.rows = snapshot
            .rows
            .get(&self.session_id)
            .cloned()
            .unwrap_or_default();
        self.observed = snapshot.observed.clone();
        self.now = now_millis();
        self.reconcile(cx);
        cx.notify();
    }

    pub fn set_store(&mut self, store: JobsSectionState, cx: &mut Context<Self>) {
        self.store = store;
        self.reconcile(cx);
        cx.notify();
    }

    /// The ordered live/settled partition and fold resolution of the oracle.
    fn layout_rows(&self) -> Layout {
        let rows = model::ordered(&self.rows);
        let live_rows: Vec<JobView> = rows.iter().filter(|j| model::is_live(j)).cloned().collect();
        let settled_rows: Vec<JobView> = rows
            .iter()
            .filter(|j| !model::is_live(j) && !self.store.cleared.contains(&j.id))
            .cloned()
            .collect();
        // The user's choice wins; before one, the tail folds only while live
        // work exists (a settled-only list opens expanded).
        let settled_expanded = self.store.settled_open.unwrap_or(live_rows.is_empty());
        let live_foldable = model::foldable(live_rows.len());
        let live_hidden = live_rows.len().saturating_sub(model::FOLD_LIMIT);
        let shown_live: Vec<JobView> = if live_foldable && !self.store.unfolded(JobGroup::Live) {
            live_rows.iter().take(model::FOLD_LIMIT).cloned().collect()
        } else {
            live_rows.clone()
        };
        let open_len = if settled_expanded {
            settled_rows.len()
        } else {
            0
        };
        let settled_foldable = model::foldable(open_len);
        let settled_hidden = open_len.saturating_sub(model::FOLD_LIMIT);
        let shown_settled: Vec<JobView> = if settled_expanded {
            if settled_foldable && !self.store.unfolded(JobGroup::Settled) {
                settled_rows
                    .iter()
                    .take(model::FOLD_LIMIT)
                    .cloned()
                    .collect()
            } else {
                settled_rows.clone()
            }
        } else {
            Vec::new()
        };
        Layout {
            live_rows,
            settled_rows,
            settled_expanded,
            live_foldable,
            live_hidden,
            shown_live,
            settled_foldable,
            settled_hidden,
            shown_settled,
        }
    }

    /// Effects reconciliation (`useEffect` bodies in the oracle): the clock,
    /// the observation stream, and kill-phase validity follow the rows.
    fn reconcile(&mut self, cx: &mut Context<Self>) {
        self.ensure_clock(cx);

        // A phase whose row stopped being killable (settled, stopping, removed)
        // has no button to describe any more.
        if let Some(phase) = &self.kill_phase {
            let killable = self
                .rows
                .iter()
                .any(|job| job.id == phase.key && job.status == JobStatus::Running);
            if !killable {
                self.kill_phase = None;
            }
        }

        // Observation follows visibility: the stream opens when an observable
        // panel expands and closes when it collapses or its row folds out.
        let layout = self.layout_rows();
        let expanded_row = self.expanded_key.as_ref().and_then(|key| {
            layout
                .shown_live
                .iter()
                .chain(layout.shown_settled.iter())
                .find(|job| &job.id == key)
        });
        let active_job = expanded_row
            .filter(|job| model::is_observable(job))
            .map(|job| job.id.clone());
        let current = self.observation.as_ref().map(|(id, _)| id.clone());
        if current != active_job {
            if let Some((_, stop)) = self.observation.take() {
                stop();
            }
            if let Some(id) = active_job {
                if let Some(observe) = self.actions.observe.as_ref() {
                    let stop = observe(Some(&self.session_id), &id);
                    self.observation = Some((id, stop));
                }
            }
        }
    }

    /// The clock only runs while the list shows something that moves.
    fn ensure_clock(&mut self, cx: &mut Context<Self>) {
        let has_live = self.rows.iter().any(model::is_live);
        if !has_live {
            self.ticker_running = false;
            return;
        }
        if self.ticker_running {
            return;
        }
        self.ticker_running = true;
        self.ticker_generation += 1;
        let generation = self.ticker_generation;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let alive = this
                    .update(cx, |this, cx| {
                        let still_live = this.ticker_running
                            && this.ticker_generation == generation
                            && this.rows.iter().any(model::is_live);
                        if still_live {
                            this.now = now_millis();
                            cx.notify();
                        } else {
                            this.ticker_running = false;
                        }
                        still_live
                    })
                    .unwrap_or(false);
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    fn press_kill(&mut self, job: &JobView, cx: &mut Context<Self>) {
        let key = job.id.clone();
        let armed = self
            .kill_phase
            .as_ref()
            .is_some_and(|p| p.key == key && p.state == KillState::Armed);
        if !armed {
            self.kill_phase = Some(KillPhase {
                key: key.clone(),
                state: KillState::Armed,
            });
            self.arm_kill_timer(key, KillState::Armed, model::KILL_ARM, cx);
            cx.notify();
            return;
        }
        self.kill_phase = Some(KillPhase {
            key: key.clone(),
            state: KillState::Pending,
        });
        if let Some(kill) = self.actions.kill_job.as_ref() {
            kill(&self.session_id, &key);
        }
        cx.notify();
    }

    /// The kill RPC's admission verdict (`killJob`'s resolved boolean in the
    /// oracle). An admitted kill stays pending: the unary response and the
    /// jobs frames have no cross-carrier ordering, so re-enabling here could
    /// offer a duplicate kill while the row still reads `running`; the
    /// authoritative frame flips the row to `stopping`, which removes the
    /// button. Only a rejected kill shows its brief hint.
    pub fn kill_resolved(&mut self, key: &str, ok: bool, cx: &mut Context<Self>) {
        if ok {
            return;
        }
        if self
            .kill_phase
            .as_ref()
            .is_some_and(|p| p.key == key && p.state == KillState::Pending)
        {
            self.kill_phase = Some(KillPhase {
                key: key.to_string(),
                state: KillState::Failed,
            });
            self.arm_kill_timer(key.to_string(), KillState::Failed, model::KILL_FAILED, cx);
            cx.notify();
        }
    }

    /// An armed kill disarms on a timer, and a failed one clears its hint.
    fn arm_kill_timer(
        &mut self,
        key: String,
        state: KillState,
        delay: Duration,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            this.update(cx, |this, cx| {
                if this
                    .kill_phase
                    .as_ref()
                    .is_some_and(|p| p.key == key && p.state == state)
                {
                    this.kill_phase = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// `clearSettled`: hide every settled row client-side and collapse the panel
    /// if it pointed at one.
    fn clear_settled(&mut self, cx: &mut Context<Self>) {
        let layout = self.layout_rows();
        let keys: Vec<String> = layout.settled_rows.iter().map(|j| j.id.clone()).collect();
        if let Some(key) = &self.expanded_key {
            if keys.iter().any(|k| k == key) {
                self.expanded_key = None;
            }
        }
        self.store.clear(&keys);
        self.reconcile(cx);
        cx.notify();
    }

    /// Row hover marquees the clipped command into view; leaving returns it in
    /// one step (`useHoverMarquee`). Travel speed and the 8px reveal threshold
    /// match the oracle; the edge-fade masks have no GPUI equivalent and are
    /// approximated by the clip itself.
    fn start_marquee(&mut self, key: &str, cx: &mut Context<Self>) {
        if self.marquee_row.as_deref() == Some(key) {
            return;
        }
        self.rest_marquee();
        self.marquee_row = Some(key.to_string());
        let scroll = self
            .marquee_scrolls
            .entry(key.to_string())
            .or_insert_with(ScrollHandle::new)
            .clone();
        let key = key.to_string();
        cx.spawn(async move |this, cx| {
            // Let the layout settle so `max_offset` reflects the current row width.
            cx.background_executor()
                .timer(Duration::from_millis(50))
                .await;
            let mut travelled = 0.0_f32;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(33))
                    .await;
                let alive = this
                    .update(cx, |this, cx| {
                        if this.marquee_row.as_deref() != Some(key.as_str()) {
                            return false;
                        }
                        let range: f32 = scroll.max_offset().width.into();
                        if range <= MARQUEE_MIN_REVEAL {
                            return true;
                        }
                        if travelled < range {
                            travelled = (travelled + MARQUEE_PX_PER_MS * 33.0).min(range);
                            let mut offset = scroll.offset();
                            offset.x = px(-travelled);
                            scroll.set_offset(offset);
                            cx.notify();
                        }
                        true
                    })
                    .unwrap_or(false);
                if !alive {
                    break;
                }
            }
        })
        .detach();
    }

    fn rest_marquee(&mut self) {
        if let Some(key) = self.marquee_row.take() {
            if let Some(scroll) = self.marquee_scrolls.get(&key) {
                let mut offset = scroll.offset();
                offset.x = px(0.0);
                scroll.set_offset(offset);
            }
        }
    }

    fn job_row(&mut self, job: &JobView, cx: &mut Context<Self>) -> AnyElement {
        let p = cx.theme().palette;
        let live = model::is_live(job);
        let detail = model::job_detail(job);
        let observable = model::is_observable(job);
        let status = self.copy.t(job.status.label_key()).to_string();
        let state_text = detail.unwrap_or(&status).to_string();
        let elapsed = if live {
            self.now.saturating_sub(job.started_at)
        } else {
            job.finished_at
                .unwrap_or(job.started_at)
                .saturating_sub(job.started_at)
        };
        let duration = model::format_duration(elapsed, &self.copy);
        let expanded = self.expanded_key.as_deref() == Some(&job.id);
        let key = job.id.clone();
        let dot = model::dot_state(job);

        // The row body: dot, marqueeing label, duration. At rest the command
        // clips with an ellipsis; while the row hovers, it travels inside a
        // horizontal scroller (`useHoverMarquee`).
        let marquee_scroll = self
            .marquee_scrolls
            .entry(key.clone())
            .or_insert_with(ScrollHandle::new)
            .clone();
        let marqueeing = self.marquee_row.as_deref() == Some(key.as_str());
        let label: AnyElement = if marqueeing {
            div()
                .id(SharedString::from(format!("label-{key}")))
                .flex_1()
                .min_w_0()
                .overflow_x_scroll()
                .track_scroll(&marquee_scroll)
                .child(
                    div()
                        .whitespace_nowrap()
                        .text_size(px(row_style::LABEL_SIZE))
                        .line_height(px(row_style::LABEL_LINE))
                        .child(job.label.clone()),
                )
                .into_any_element()
        } else {
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(row_style::LABEL_SIZE))
                .line_height(px(row_style::LABEL_LINE))
                .child(job.label.clone())
                .into_any_element()
        };

        let body = div()
            .flex()
            .flex_1()
            .items_center()
            .gap(px(row_style::ROW_GAP))
            .min_w_0()
            .child(
                div()
                    .flex_none()
                    .w(px(row_style::GLYPH_W))
                    .h(px(row_style::GLYPH_H))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(state_dot(dot, SharedString::from(format!("dot-{key}")), cx)),
            )
            .child(label)
            .child(
                div()
                    .flex_none()
                    .text_size(px(row_style::DURATION_SIZE))
                    .line_height(px(row_style::LABEL_LINE))
                    .text_color(p.alias_label_tertiary)
                    .child(duration.clone()),
            );

        // The tooltip names the action alone; the accessible name keeps the command.
        let kill_state = if job.status == JobStatus::Running && self.actions.may_kill {
            Some(
                self.kill_phase
                    .as_ref()
                    .filter(|phase| phase.key == key)
                    .map_or(KillState::Idle, |phase| phase.state),
            )
        } else {
            None
        };

        // Observable rows toggle their panel; the button's overlay covers the line.
        let row_line_id = SharedString::from(format!("job-row-{key}"));
        let interactive_class_bg = p.alias_interactive_bg_hover;
        let mut row_line = div()
            .id(row_line_id)
            .relative()
            .flex()
            .items_center()
            .gap(px(row_style::ROW_GAP))
            .min_h(px(row_style::ROW_HEIGHT))
            .py(px(row_style::ROW_PADDING_Y))
            .px(px(row_style::ROW_PADDING_X))
            .rounded(px(radius::SM))
            .text_color(p.alias_label_primary);

        if observable {
            row_line = row_line
                .cursor_pointer()
                .hover(move |s| s.bg(interactive_class_bg))
                .on_click(cx.listener(move |this, _, _, cx| {
                    // onToggle: collapse the open row, or open this one.
                    this.expanded_key = if this.expanded_key.as_deref() == Some(key.as_str()) {
                        None
                    } else {
                        Some(key.clone())
                    };
                    this.copy_confirmed = None;
                    this.reconcile(cx);
                    cx.notify();
                }));
        }
        row_line = row_line.on_hover(cx.listener({
            let key = job.id.clone();
            move |this, hovered: &bool, _, cx| {
                if *hovered {
                    this.start_marquee(&key, cx);
                } else if this.marquee_row.as_deref() == Some(key.as_str()) {
                    this.rest_marquee();
                    cx.notify();
                }
            }
        }));

        row_line = row_line.child(body);

        if let Some(state) = kill_state {
            let armed = state == KillState::Armed;
            let failed = state == KillState::Failed;
            let pending = state == KillState::Pending;
            let title = if armed {
                self.copy.t("kill.confirm")
            } else if failed {
                self.copy.t("kill.failed")
            } else {
                self.copy.t("kill.stop")
            };
            let job_key = job.id.clone();
            let stop_button = div()
                .id(SharedString::from(format!("stop-{job_key}")))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .when(!armed, |el| {
                    el.min_w(px(stop_style::TARGET))
                        .h(px(stop_style::TARGET))
                        .my(px(stop_style::MARGIN_Y))
                        .mx(px(stop_style::MARGIN_X))
                        .rounded(px(radius::XS))
                })
                .when(armed, |el| {
                    el.gap(px(stop_style::ARMED_GAP))
                        .h(px(stop_style::ARMED_HEIGHT))
                        .px(px(stop_style::ARMED_PADDING_X))
                        .rounded(px(radius::SM))
                        .bg(Rgba {
                            a: stop_style::ARMED_ALPHA,
                            ..p.alias_state_error_primary
                        })
                })
                .text_color(if armed || failed {
                    Hsla::from(p.alias_state_error_primary)
                } else {
                    Hsla::from(p.alias_label_tertiary)
                })
                .when(!pending, |el| {
                    el.cursor_pointer()
                        .hover(move |s| s.text_color(p.alias_state_error_primary))
                })
                .when(pending, |el| el.opacity(0.5).cursor_default())
                .tooltip(simple_tooltip(title))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if pending {
                        return;
                    }
                    let job = this.rows.iter().find(|j| j.id == job_key).cloned();
                    if let Some(job) = job {
                        this.press_kill(&job, cx);
                    }
                }))
                .child(
                    icon("stop-fill")
                        .size(stop_style::ICON)
                        .color(if armed || failed {
                            p.alias_state_error_primary
                        } else {
                            p.alias_label_tertiary
                        }),
                )
                .when(armed, |el| {
                    el.child(
                        div()
                            .text_size(px(stop_style::LABEL_SIZE))
                            .line_height(px(stop_style::LABEL_LINE))
                            .whitespace_nowrap()
                            .child(self.copy.t("kill.confirmAction")),
                    )
                });
            row_line = row_line.child(stop_button);
        }

        // The trailing column; a row without output keeps it empty so the
        // durations stay aligned.
        let chevron_rotation = if expanded {
            row_style::CHEVRON_OPEN_DEG
        } else {
            0.0
        };
        row_line = row_line.child(
            div()
                .flex_none()
                .w(px(row_style::CHEVRON_W))
                .h(px(row_style::GLYPH_H))
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.alias_label_tertiary)
                .when(observable, |el| {
                    // `css.chevronOpen`: the open chevron rotates 180deg. The
                    // 120ms transition has no GPUI transition primitive; the
                    // rotation applies in one step on the state flip.
                    el.child(
                        gpui::svg()
                            .path(dsh_ui_prelude::icons::icon_asset_path(
                                "chevron-down-outline",
                                dsh_ui_prelude::icons::IconWeight::Regular,
                            ))
                            .size(px(row_style::CHEVRON_SIZE))
                            .text_color(p.alias_label_tertiary)
                            .with_transformation(Transformation::rotate(radians(
                                chevron_rotation.to_radians(),
                            ))),
                    )
                }),
        );

        // The hover card leaves the command out; it can run to many lines.
        let card_kind = job.kind.clone();
        let card_state = state_text.clone();
        let card_duration = duration.clone();
        row_line = row_line.tooltip(move |_, cx| {
            cx.new(|_| DetailsCard {
                kind: card_kind.clone(),
                state: dot,
                status: card_state.clone(),
                duration: card_duration.clone(),
            })
            .into()
        });

        // The expanded output panel.
        let mut item = div().flex().flex_col().child(row_line);
        if expanded {
            if let Some(view) = self.observed.get(&job.id) {
                let mut panel = div().flex().flex_col();
                if view.gap_before {
                    panel = panel.child(
                        div()
                            .mx(px(panel_style::NOTICE_MARGIN_X))
                            .mb(px(panel_style::NOTICE_MARGIN_BOTTOM))
                            .text_size(px(panel_style::NOTICE_SIZE))
                            .line_height(px(panel_style::NOTICE_LINE))
                            .text_color(p.alias_label_tertiary)
                            .child(self.copy.t("output.gap")),
                    );
                }
                if let Some(error) = &view.error {
                    panel = panel.child(
                        div()
                            .mx(px(panel_style::NOTICE_MARGIN_X))
                            .mb(px(panel_style::NOTICE_MARGIN_BOTTOM))
                            .text_size(px(panel_style::NOTICE_SIZE))
                            .line_height(px(panel_style::NOTICE_LINE))
                            .text_color(p.alias_state_error_primary)
                            .child(self.copy.t_with("output.error", &[("error", error)])),
                    );
                }
                let copied = self.copy_confirmed.is_some();
                let panel_state = TerminalPanel {
                    command: job.label.clone(),
                    output: view.text.clone(),
                    running: live,
                    copied,
                    scroll: self.terminal_scroll.clone(),
                };
                let copy_text = job.label.clone();
                let weak = cx.weak_entity();
                panel = panel.child(terminal::render_panel(
                    &panel_state,
                    &self.copy,
                    move |_, cx| {
                        // `useClipboardCopy`: write the payload, then hold the
                        // `copied` feedback for one second; a repeat press
                        // while active is inert.
                        terminal::write_copy_payload(&copy_text, cx);
                        let _ = weak.update(cx, |this, cx| {
                            if this.copy_confirmed.is_some() {
                                return;
                            }
                            this.copied_generation += 1;
                            let generation = this.copied_generation;
                            this.copy_confirmed = Some(generation);
                            cx.spawn(async move |this, cx| {
                                cx.background_executor().timer(COPIED_HOLD).await;
                                this.update(cx, |this, cx| {
                                    if this.copy_confirmed == Some(generation) {
                                        this.copy_confirmed = None;
                                        cx.notify();
                                    }
                                })
                                .ok();
                            })
                            .detach();
                            cx.notify();
                        });
                    },
                    cx,
                ));
                item = item.child(panel);
            }
        }
        item.into_any_element()
    }

    /// The fold control of one group, as the group's last row. Facade: the
    /// oracle renders it through the session-panel fold factory; until that
    /// lane lands the same geometry renders natively.
    fn fold_row(&self, group: JobGroup, hidden: usize, cx: &mut Context<Self>) -> AnyElement {
        let p = cx.theme().palette;
        let unfolded = self.store.unfolded(group);
        let label = if unfolded {
            self.copy.t("fold.less")
        } else {
            self.copy.t_count(group.more_key(), "count", hidden)
        };
        div()
            .id(SharedString::from(format!(
                "fold-{}",
                if group == JobGroup::Live {
                    "live"
                } else {
                    "settled"
                }
            )))
            .flex()
            .items_center()
            .min_h(px(row_style::ROW_HEIGHT))
            .py(px(row_style::ROW_PADDING_Y))
            .px(px(row_style::ROW_PADDING_X))
            .rounded(px(radius::SM))
            .cursor_pointer()
            .text_size(px(row_style::SECTION_FONT))
            .line_height(px(row_style::SECTION_LINE))
            .text_color(p.alias_label_tertiary)
            .hover(move |s| {
                s.bg(p.alias_interactive_bg_hover)
                    .text_color(p.alias_label_secondary)
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.store.set_unfolded(group, !unfolded);
                this.reconcile(cx);
                cx.notify();
            }))
            .child(label)
            .into_any_element()
    }
}

/// The resolved row partition (`liveRows`/`settledRows` plus the fold math).
struct Layout {
    live_rows: Vec<JobView>,
    settled_rows: Vec<JobView>,
    settled_expanded: bool,
    live_foldable: bool,
    live_hidden: usize,
    shown_live: Vec<JobView>,
    settled_foldable: bool,
    settled_hidden: usize,
    shown_settled: Vec<JobView>,
}

impl Render for JobsSectionView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let layout = self.layout_rows();
        if layout.live_rows.is_empty() && layout.settled_rows.is_empty() {
            // The panel hides the section with its title.
            return div().into_any_element();
        }

        let mut list = div().flex().flex_col();
        for job in layout.shown_live.clone() {
            list = list.child(self.job_row(&job, cx));
        }
        if layout.live_foldable {
            list = list.child(self.fold_row(JobGroup::Live, layout.live_hidden, cx));
        }

        if !layout.settled_rows.is_empty() {
            let count = layout.settled_rows.len();
            let expanded = layout.settled_expanded;
            let toggle = div()
                .id("settled-toggle")
                .flex()
                .items_center()
                .gap(px(row_style::SECTION_GAP))
                .cursor_pointer()
                .text_color(p.alias_label_tertiary)
                .hover(move |s| s.text_color(p.alias_label_secondary))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.store.set_settled_open(!expanded);
                    this.reconcile(cx);
                    cx.notify();
                }))
                .child(self.copy.t_count("section.settledCount", "count", count))
                .child(
                    // `css.sectionChevron`: folded rests at -90deg, open at 0.
                    gpui::svg()
                        .path(dsh_ui_prelude::icons::icon_asset_path(
                            "chevron-down-outline",
                            dsh_ui_prelude::icons::IconWeight::Regular,
                        ))
                        .size(px(row_style::CHEVRON_SIZE))
                        .text_color(p.alias_label_tertiary)
                        .with_transformation(Transformation::rotate(radians(
                            if expanded {
                                0.0_f32
                            } else {
                                row_style::CHEVRON_FOLDED_DEG
                            }
                            .to_radians(),
                        ))),
                );
            let clear = div()
                .id("settled-clear")
                .cursor_pointer()
                .text_color(p.alias_label_tertiary)
                .hover(move |s| s.text_color(p.alias_label_secondary))
                .on_click(cx.listener(|this, _, _, cx| this.clear_settled(cx)))
                .child(self.copy.t("section.clear"));
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .min_h(px(row_style::SECTION_HEIGHT))
                    .mt(px(row_style::SECTION_MARGIN_TOP))
                    .px(px(row_style::ROW_PADDING_X))
                    .border_t(px(row_style::SECTION_BORDER))
                    .border_color(p.alias_border_l1)
                    .text_size(px(row_style::SECTION_FONT))
                    .line_height(px(row_style::SECTION_LINE))
                    .child(toggle)
                    .child(clear),
            );
        }

        for job in layout.shown_settled.clone() {
            list = list.child(self.job_row(&job, cx));
        }
        if layout.settled_expanded && layout.settled_foldable {
            list = list.child(self.fold_row(JobGroup::Settled, layout.settled_hidden, cx));
        }
        list.into_any_element()
    }
}

impl Drop for JobsSectionView {
    fn drop(&mut self) {
        // The streams release with the section (`useEffect` cleanups).
        if let Some(stop) = self.roster_stop.take() {
            stop();
        }
        if let Some((_, stop)) = self.observation.take() {
            stop();
        }
    }
}

/// `JobsRunningIndicator`: show on the panel toggle that the Session's
/// background jobs run while the panel does not show them. Pure function over
/// the snapshot: `panelShown` or zero running renders nothing.
pub fn jobs_running_indicator(
    snapshot: &JobsSnapshot,
    session_id: &str,
    panel_shown: bool,
    copy: &JobsCopy,
    cx: &App,
) -> Option<AnyElement> {
    let running = snapshot
        .rows
        .get(session_id)
        .map(|rows| rows.iter().filter(|j| model::is_live(j)).count())
        .unwrap_or(0);
    if panel_shown || running == 0 {
        return None;
    }
    let _name = copy.t_count("indicator.running", "count", running);
    let p = cx.theme().palette;
    // The panel toggle sizes and places this dot; it names the state for
    // assistive technology (`visuallyHidden` — GPUI reads no tree, so the name
    // travels with the integrator's accessibility label).
    Some(
        div()
            .rounded_full()
            .bg(p.alias_state_business_primary)
            .into_any_element(),
    )
}

/// Keep one session's roster stream open for the toggle indicator
/// (`useEffect(() => watchRows(sessionId), …)`).
pub fn watch_indicator_rows(actions: &JobsSectionActions, session_id: &str) -> Option<StreamStop> {
    actions.watch_rows.as_ref().map(|watch| watch(session_id))
}
