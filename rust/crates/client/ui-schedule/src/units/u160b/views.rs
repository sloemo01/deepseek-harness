//! Native GPUI presentation for the schedule package's small cards, marks,
//! feedback states, recommendations, and shared rule controls.
//!
//! Business state stays in plain Rust structs; these functions are render
//! adapters over it. Composition roots provide callbacks and entity identity,
//! while the geometry and palette mapping stays local to the ported CSS.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use dsh_ui_prelude::gpui;
use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{AnyElement, App, ClickEvent, Window, div, px};
use dsh_ui_prelude::metrics::radius;
use dsh_ui_prelude::{ActiveTheme, icon};

use crate::units::u148a::catalog_source::{CatalogDeleteOutcome, CatalogSnapshot, CatalogStatus};
use crate::units::u148a::copy::ScheduleCopy;
use crate::units::u148a::model::{ScheduleCatalogEntry, ScheduleRecord};
use crate::units::u148a::schedule_format::{
    format_schedule_frequency, next_run_parts, order_schedule_records,
};
use crate::units::u148a::text::{Translate, num};
use crate::units::u160c::task_record::task_next_run_at;

use super::artwork::{RecommendationGlyphKind, empty_illustration, recommendation_glyph};
use super::clear_ended::ClearEndedOutcome;
use super::create_card_model::{ScheduleCreateCardModel, schedule_create_card_model};

/// UI callback with no payload.
pub type UiCallback = Rc<dyn Fn(&mut Window, &mut App)>;
/// UI callback carrying one task id.
pub type IdCallback = Rc<dyn Fn(String, &mut Window, &mut App)>;
/// UI callback carrying one text value.
pub type TextCallback = Rc<dyn Fn(String, &mut Window, &mut App)>;

fn stop_click(_: &ClickEvent, _: &mut Window, cx: &mut App) {
    cx.stop_propagation();
}

/// One reported deletion outcome; `seq` keys the banner so a re-show restarts it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeleteToastState {
    Deleted { seq: u64 },
    DeleteFailed { seq: u64 },
    Cleared { count: u64, seq: u64 },
    ClearFailed { seq: u64 },
}

impl DeleteToastState {
    pub const fn seq(&self) -> u64 {
        match *self {
            Self::Deleted { seq }
            | Self::DeleteFailed { seq }
            | Self::Cleared { seq, .. }
            | Self::ClearFailed { seq } => seq,
        }
    }
}

/// Store the deletion wiring reports into and the overlay entry reads.
pub struct DeleteToastSource {
    state: RefCell<Option<DeleteToastState>>,
    seq: RefCell<u64>,
    listeners: RefCell<Vec<Option<Box<dyn Fn()>>>>,
}

impl Default for DeleteToastSource {
    fn default() -> Self {
        Self {
            state: RefCell::new(None),
            seq: RefCell::new(0),
            listeners: RefCell::new(Vec::new()),
        }
    }
}

impl DeleteToastSource {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn snapshot(&self) -> Option<DeleteToastState> {
        self.state.borrow().clone()
    }

    pub fn subscribe(&self, listener: Box<dyn Fn()>) -> usize {
        let mut listeners = self.listeners.borrow_mut();
        listeners.push(Some(listener));
        listeners.len() - 1
    }

    /// Remove one subscription; stale indexes are ignored.
    pub fn unsubscribe(&self, index: usize) {
        if let Some(slot) = self.listeners.borrow_mut().get_mut(index) {
            *slot = None;
        }
    }

    fn publish(&self, next: Option<DeleteToastState>) {
        *self.state.borrow_mut() = next;
        for listener in self.listeners.borrow().iter().flatten() {
            listener();
        }
    }

    /// Show one settled deletion; `pending` raises nothing.
    pub fn report(&self, outcome: CatalogDeleteOutcome) {
        if outcome == CatalogDeleteOutcome::Pending {
            return;
        }
        let mut seq = self.seq.borrow_mut();
        *seq += 1;
        let state = if outcome == CatalogDeleteOutcome::Deleted {
            DeleteToastState::Deleted { seq: *seq }
        } else {
            DeleteToastState::DeleteFailed { seq: *seq }
        };
        drop(seq);
        self.publish(Some(state));
    }

    /// Show one settled bulk removal.
    pub fn report_clear(&self, outcome: ClearEndedOutcome) {
        let mut seq = self.seq.borrow_mut();
        *seq += 1;
        let state = match outcome {
            ClearEndedOutcome::Cleared { count } => DeleteToastState::Cleared { count, seq: *seq },
            ClearEndedOutcome::Failed => DeleteToastState::ClearFailed { seq: *seq },
        };
        drop(seq);
        self.publish(Some(state));
    }

    pub fn dismiss(&self) {
        self.publish(None);
    }
}

/// Copy and presentation tone of one toast state.
pub fn delete_toast_text(state: &DeleteToastState, t: &dyn Translate) -> (String, bool, bool) {
    match *state {
        DeleteToastState::Deleted { .. } => (t.t0("toast.deleted"), true, false),
        DeleteToastState::DeleteFailed { .. } => (t.t0("toast.deleteFailed"), false, true),
        DeleteToastState::Cleared { count, .. } if count == 0 => {
            (t.t0("toast.clearedNone"), false, false)
        }
        DeleteToastState::Cleared { count, .. } => (
            t.t(
                if count == 1 {
                    "toast.cleared.one"
                } else {
                    "toast.cleared.other"
                },
                &[("count", num(count))],
            ),
            true,
            false,
        ),
        DeleteToastState::ClearFailed { .. } => (t.t0("toast.clearFailed"), false, true),
    }
}

/// Full-opacity toast hold before the fade begins.
pub const TOAST_HOLD_MS: u64 = 3_000;
/// Fade duration; dismissal belongs at hold + fade, matching the primitive contract.
pub const TOAST_FADE_MS: u64 = 1_000;

/// Render the app-wide deletion outcome as the primitive's top-center banner.
/// The composition root schedules dismissal after `TOAST_HOLD_MS + TOAST_FADE_MS`.
pub fn render_delete_toast(
    state: &DeleteToastState,
    on_done: UiCallback,
    t: &dyn Translate,
    cx: &mut App,
) -> AnyElement {
    let p = cx.theme().palette;
    let (text, success, warning) = delete_toast_text(state, t);
    let glyph = if success {
        icon("check-circle-outline").size(16.0)
    } else if warning {
        icon("warning-outline").size(16.0)
    } else {
        icon("clock-outline").size(16.0)
    };
    div()
        .id("schedule-delete-toast")
        .absolute()
        .top(px(40.0))
        .left_1_2()
        .flex()
        .items_center()
        .gap(px(10.0))
        .max_w(px(640.0))
        .px(px(16.0))
        .py(px(12.0))
        .rounded(px(radius::LG))
        .bg(p.alias_toast_bg)
        .text_color(p.alias_toast_label)
        .text_size(px(14.0))
        .line_height(px(22.0))
        .shadow_lg()
        .child(
            div()
                .flex_none()
                .text_color(if success {
                    p.alias_state_success_primary
                } else {
                    p.alias_state_warn_label
                })
                .child(glyph),
        )
        .child(text)
        .child(
            div()
                .id("schedule-delete-toast-done")
                .on_click(move |_, window, cx| on_done(window, cx))
                .size(px(0.0)),
        )
        .into_any_element()
}

/// Query states shared by the task list, detail, and task tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CatalogFeedbackStatus {
    Loading,
    Ready,
    Error,
}

impl From<CatalogStatus> for CatalogFeedbackStatus {
    fn from(value: CatalogStatus) -> Self {
        match value {
            CatalogStatus::Loading => Self::Loading,
            CatalogStatus::Ready => Self::Ready,
            CatalogStatus::Error => Self::Error,
        }
    }
}

fn outline_button(
    id: &'static str,
    label: String,
    compact: bool,
    on_click: Option<UiCallback>,
    cx: &App,
) -> impl IntoElement {
    let p = cx.theme().palette;
    let mut button = div()
        .id(id)
        .flex_none()
        .px(px(if compact { 8.0 } else { 12.0 }))
        .py(px(if compact { 3.0 } else { 6.0 }))
        .rounded(px(radius::SM))
        .border(px(0.5))
        .border_color(p.alias_border_l2)
        .text_size(px(if compact { 12.0 } else { 13.0 }))
        .line_height(px(20.0))
        .text_color(p.alias_label_primary);
    if let Some(on_click) = on_click {
        button = button
            .cursor_pointer()
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
            .on_click(move |event, window, cx| {
                let _ = event;
                on_click(window, cx);
            });
    }
    button.child(label)
}

/// Render the catalog's loading and query-failure states with the oracle's
/// compact/populated split.
pub fn render_catalog_feedback(
    status: CatalogFeedbackStatus,
    populated: bool,
    on_retry: UiCallback,
    t: &dyn Translate,
    cx: &mut App,
) -> AnyElement {
    let p = cx.theme().palette;
    if status == CatalogFeedbackStatus::Loading && !populated {
        return div()
            .flex()
            .items_center()
            .justify_center()
            .py(px(48.0))
            .text_color(p.alias_label_tertiary)
            .child(icon("loading-outline").size(18.0))
            .into_any_element();
    }
    if status != CatalogFeedbackStatus::Error {
        return div().into_any_element();
    }
    if populated {
        return div()
            .flex()
            .flex_wrap()
            .items_start()
            .gap(px(9.0))
            .mb(px(20.0))
            .px(px(14.0))
            .py(px(12.0))
            .rounded(px(radius::LG))
            .bg(p.alias_bg_layer_1)
            .text_color(p.alias_label_secondary)
            .text_size(px(12.0))
            .line_height(px(20.0))
            .child(div().flex_1().child(t.t0("list.error")))
            .child(outline_button(
                "schedule-catalog-retry",
                t.t0("list.retry"),
                true,
                Some(on_retry),
                cx,
            ))
            .into_any_element();
    }
    div()
        .flex()
        .flex_col()
        .items_center()
        .py(px(48.0))
        .px(px(20.0))
        .text_center()
        .text_color(p.alias_label_tertiary)
        .text_size(px(14.0))
        .child(
            div()
                .mb(px(12.0))
                .text_color(p.alias_label_caption)
                .child(icon("warning-outline").size(24.0)),
        )
        .child(div().mb(px(8.0)).child(t.t0("list.error")))
        .child(outline_button(
            "schedule-catalog-retry-empty",
            t.t0("list.retry"),
            false,
            Some(on_retry),
            cx,
        ))
        .into_any_element()
}

/// Inputs of the created-task transcript card.
pub struct ScheduleCreateCardInput {
    pub model: ScheduleCreateCardModel,
    /// `Some(None)` means a reconciled catalog says the created task is gone;
    /// `None` means reconciliation has not answered yet.
    pub current_task: Option<Option<ScheduleRecord>>,
    pub open_task_detail: IdCallback,
}

fn create_card_projection(
    input: &ScheduleCreateCardInput,
) -> (Option<ScheduleRecord>, bool, String) {
    let model_task = input.model.task.clone();
    let (task, deleted) = match &input.current_task {
        None => (model_task, false),
        Some(Some(current)) => (Some(current.clone()), false),
        Some(None) => (input.model.task.clone(), true),
    };
    let title = match &input.current_task {
        Some(Some(current)) => current.title().to_owned(),
        Some(None) => input.model.title.clone(),
        None => input
            .model
            .task
            .as_ref()
            .map(|task| task.title().to_owned())
            .unwrap_or_else(|| input.model.title.clone()),
    };
    (task, deleted, title)
}

/// Render one `schedule_create` call as the created task's card.
pub fn render_schedule_create_card(
    input: ScheduleCreateCardInput,
    t: &dyn Translate,
    cx: &mut App,
) -> AnyElement {
    let p = cx.theme().palette;
    let (task, deleted, title) = create_card_projection(&input);
    let openable = task.is_some() && !deleted;
    let mut row = div()
        .relative()
        .flex()
        .items_center()
        .gap(px(10.0))
        .min_h(px(44.0))
        .child(
            div()
                .flex_none()
                .size(px(40.0))
                .rounded(px(10.0))
                .border(px(0.5))
                .border_color(p.alias_border_l1)
                .bg(p.alias_card_tile_fill)
                .text_color(p.alias_label_secondary)
                .flex()
                .items_center()
                .justify_center()
                .child(icon("clock-outline").size(18.0)),
        );
    let frequency = task.as_ref().map(|task| {
        if deleted {
            t.t0("card.deleted")
        } else {
            format_schedule_frequency(task, t, None)
        }
    });
    let mut body = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(13.0))
                .line_height(px(20.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(title.clone()),
        );
    if let Some(frequency) = frequency {
        body = body.child(
            div()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(10.0))
                .line_height(px(16.0))
                .text_color(p.alias_label_tertiary)
                .child(frequency),
        );
    }
    row = row.child(body);
    if openable {
        if let Some(task) = task.clone() {
            let open = input.open_task_detail.clone();
            row = row.child(outline_button(
                "schedule-card-open",
                t.t0("card.open"),
                true,
                Some(Rc::new(move |window, cx| {
                    open(task.id().to_owned(), window, cx)
                })),
                cx,
            ));
        }
    }
    let mut card = div()
        .id("schedule-create-card")
        .w_full()
        .flex()
        .flex_col()
        .gap(px(6.0))
        .px(px(10.0))
        .py(px(8.0))
        .overflow_hidden()
        .border(px(0.5))
        .border_color(p.alias_border_l1)
        .rounded(px(radius::LG))
        .bg(p.alias_card_fill)
        .text_color(p.alias_label_primary)
        .child(row);
    if openable {
        if let Some(task) = task.clone() {
            let open = input.open_task_detail.clone();
            card = card
                .cursor_pointer()
                .hover(move |style| style.bg(p.alias_card_fill_hover))
                .on_click(move |_, window, cx| open(task.id().to_owned(), window, cx));
        }
    }
    if task.is_none() {
        if let Some(output) = input.model.output.clone() {
            card = card.child(
                div()
                    .text_size(px(11.0))
                    .line_height(px(16.0))
                    .text_color(p.alias_label_tertiary)
                    .child(output),
            );
        }
    }
    card.into_any_element()
}

/// Render a created-task result using its pure card model.
pub fn create_card_from_block(
    block: &dsh_client_ui_tool::units::u127a::ToolCallBlock,
    current_task: Option<Option<ScheduleRecord>>,
    open_task_detail: IdCallback,
    t: &dyn Translate,
    cx: &mut App,
) -> AnyElement {
    render_schedule_create_card(
        ScheduleCreateCardInput {
            model: schedule_create_card_model(
                block,
                super::create_card_model::SCHEDULE_CREATE_TOOL,
            ),
            current_task,
            open_task_detail,
        },
        t,
        cx,
    )
}

/// The two states a catalog reconciliation can produce for created cards.
pub fn reconciled_current_task(
    task: Option<&ScheduleRecord>,
    records: Option<&[ScheduleCatalogEntry]>,
) -> Option<Option<ScheduleRecord>> {
    let task = task?;
    let records = records?;
    Some(
        records
            .iter()
            .find(|record| record.id() == task.id())
            .map(|record| record.record.clone()),
    )
}

/// Records usable by the Turn cards only after a read requested after the
/// mount baseline succeeds.
pub fn turn_records_after_baseline(
    catalog: &CatalogSnapshot<ScheduleCatalogEntry>,
    baseline_request: u64,
) -> Option<&[ScheduleCatalogEntry]> {
    (catalog.settled && catalog.read_settled > baseline_request)
        .then_some(catalog.records.as_slice())
}

/// Most task rows one hover card shows before it reports the omitted remainder.
pub const SESSION_HOVER_TASK_LIMIT: usize = 2;

/// Render the clock mark while this Session's active tasks are non-empty.
pub fn render_session_schedule_mark(
    has_active: bool,
    count: usize,
    t: &dyn Translate,
    cx: &mut App,
) -> AnyElement {
    if !has_active {
        return div().into_any_element();
    }
    let p = cx.theme().palette;
    let _accessible = t.t("mark.aria", &[("count", num(count))]);
    div()
        .id("session-schedule-mark")
        .flex_none()
        .w(px(16.0))
        .h(px(20.0))
        .flex()
        .items_center()
        .justify_center()
        .text_color(p.alias_label_tertiary)
        .on_click(stop_click)
        .child(icon("clock-outline").size(14.0))
        .into_any_element()
}

/// One overdue-first task row of the Session hover card.
pub fn render_session_schedule_hover(
    records: &[ScheduleCatalogEntry],
    now: i64,
    t: &dyn Translate,
    cx: &mut App,
) -> AnyElement {
    if records.is_empty() {
        return div().into_any_element();
    }
    let p = cx.theme().palette;
    let ordered = order_schedule_records(records, now, |record| {
        task_next_run_at(
            record.scheduled_at(),
            record.delivery_floor_ends_at.as_deref(),
        )
    });
    let mut list = div().flex().flex_col().gap(px(8.0));
    for record in ordered.iter().take(SESSION_HOVER_TASK_LIMIT) {
        let next_run_at = task_next_run_at(
            record.scheduled_at(),
            record.delivery_floor_ends_at.as_deref(),
        );
        let (absolute, relative) = next_run_parts(&next_run_at, &t.t0("time.locale"), now, t);
        let timing = format!(
            "{} · {} {}",
            format_schedule_frequency(&record.record, t, None),
            absolute,
            relative
        );
        list = list.child(
            div()
                .flex()
                .items_start()
                .gap(px(8.0))
                .min_w_0()
                .child(
                    div()
                        .flex_none()
                        .h(px(16.0))
                        .text_color(p.alias_hovercard_label_secondary)
                        .child(icon("clock-outline").size(12.0)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .min_w_0()
                        .child(
                            div()
                                .text_size(px(12.0))
                                .line_height(px(16.0))
                                .text_color(p.alias_hovercard_label_primary)
                                .child(record.title().to_owned()),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .line_height(px(16.0))
                                .text_color(p.alias_hovercard_label_secondary)
                                .child(timing),
                        ),
                ),
        );
    }
    let omitted = ordered.len().saturating_sub(SESSION_HOVER_TASK_LIMIT);
    if omitted > 0 {
        list = list.child(
            div()
                .text_size(px(12.0))
                .line_height(px(16.0))
                .text_color(p.alias_hovercard_label_tertiary)
                .child(t.t("hover.more", &[("count", num(omitted))])),
        );
    }
    list.into_any_element()
}

/// The clock glyph at the size the sidebar asks for.
pub fn task_manager_icon(size: f32, cx: &App) -> impl IntoElement {
    icon("clock-outline")
        .size(size)
        .color(cx.theme().palette.alias_label_secondary)
}

/// Render built-in recommendations as the oracle's two-column-capable tile list.
pub fn render_schedule_recommendations(
    on_use: TextCallback,
    t: &dyn Translate,
    cx: &mut App,
) -> AnyElement {
    render_schedule_recommendations_for_width(on_use, t, f32::INFINITY, cx)
}

/// Width-aware form of the recommendation grid. The stylesheet's container query
/// drops to one column at or below 600px.
pub fn render_schedule_recommendations_for_width(
    on_use: TextCallback,
    t: &dyn Translate,
    width: f32,
    cx: &mut App,
) -> AnyElement {
    let p = cx.theme().palette;
    let mut grid = div()
        .grid()
        .grid_cols(if width <= 600.0 { 1 } else { 2 })
        .gap_x(px(16.0))
        .gap_y(px(4.0));
    for kind in RecommendationGlyphKind::ALL {
        let id = kind.id();
        let title = t.t0(&format!("recommend.{id}.title"));
        let description = t.t0(&format!("recommend.{id}.description"));
        let schedule = t.t0(&format!("recommend.{id}.schedule"));
        let prompt = t.t0(&format!("recommend.{id}.prompt"));
        let use_prompt = on_use.clone();
        grid = grid.child(
            div()
                .id(gpui::SharedString::from(format!(
                    "schedule-recommendation-{id}"
                )))
                .group("schedule-recommendation")
                .w_full()
                .flex()
                .items_start()
                .gap(px(14.0))
                .p(px(12.0))
                .rounded(px(radius::LG))
                .cursor_pointer()
                .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                .on_click(move |_, window, cx| use_prompt(prompt.clone(), window, cx))
                .child(
                    div()
                        .relative()
                        .flex_none()
                        .size(px(40.0))
                        .rounded(px(radius::MD))
                        .bg(p.alias_illustration_background)
                        .text_color(p.alias_state_business_primary)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .group_hover("schedule-recommendation", |style| style.opacity(0.0))
                                .child(recommendation_glyph(
                                    kind,
                                    p.alias_state_business_primary.into(),
                                )),
                        )
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .opacity(0.0)
                                .group_hover("schedule-recommendation", |style| style.opacity(1.0))
                                .child(icon("plus-outline").size(18.0)),
                        ),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .line_height(px(22.0))
                                .child(title),
                        )
                        .child(
                            div()
                                .mt(px(2.0))
                                .text_size(px(13.0))
                                .line_height(px(20.0))
                                .text_color(p.alias_label_secondary)
                                .child(description),
                        )
                        .child(
                            div()
                                .mt(px(6.0))
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .text_size(px(13.0))
                                .line_height(px(20.0))
                                .text_color(p.alias_label_tertiary)
                                .child(icon("clock-outline").size(14.0))
                                .child(schedule),
                        ),
                ),
        );
    }
    div()
        .mt(px(8.0))
        .flex()
        .flex_col()
        .child(
            div()
                .px(px(12.0))
                .mb(px(6.0))
                .text_size(px(13.0))
                .line_height(px(20.0))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(p.alias_label_tertiary)
                .child(t.t0("recommend.heading")),
        )
        .child(grid)
        .into_any_element()
}

/// Empty-state illustration with theme-owned colors at its CSS 110px rendered width.
pub fn render_schedule_empty_illustration(cx: &App) -> impl IntoElement {
    let p = cx.theme().palette;
    empty_illustration(
        110.0,
        p.alias_illustration_background.into(),
        p.alias_illustration_backing.into(),
        p.alias_illustration_surface.into(),
        p.alias_illustration_detail.into(),
        p.alias_illustration_shadow.into(),
        p.alias_illustration_inset.into(),
    )
}

/// Clamp one whole-number stepper edit exactly as the shared control does.
pub fn clamp_stepper_value(min: i64, max: i64, value: i64) -> i64 {
    value.clamp(min, max)
}

/// Parse a numeric field edit. Empty and non-integer input stages nothing.
pub fn stepper_input_value(text: &str) -> Option<i64> {
    if text.is_empty() {
        return None;
    }
    text.parse::<i64>().ok()
}

/// Weekday labels keyed exactly like the oracle.
pub const WEEKDAY_LABEL_KEYS: [&str; 7] = [
    "frequency.weekday.1",
    "frequency.weekday.2",
    "frequency.weekday.3",
    "frequency.weekday.4",
    "frequency.weekday.5",
    "frequency.weekday.6",
    "frequency.weekday.7",
];

/// Render the weekly rule's Weekday row as seven toggle pills.
pub fn render_rule_weekday_row(
    weekdays: &[u32],
    disabled: bool,
    on_toggle: Rc<dyn Fn(u32, &mut Window, &mut App)>,
    t: &dyn Translate,
    cx: &mut App,
) -> AnyElement {
    let p = cx.theme().palette;
    let mut pills = div()
        .flex()
        .flex_wrap()
        .justify_end()
        .gap(px(4.0))
        .py(px(6.0));
    for weekday in 1_u32..=7 {
        let selected = weekdays.contains(&weekday);
        let label_key = WEEKDAY_LABEL_KEYS[(weekday - 1) as usize];
        let callback = on_toggle.clone();
        let mut pill = div()
            .id(("schedule-weekday", weekday as usize))
            .px(px(8.0))
            .py(px(3.0))
            .rounded_full()
            .text_size(px(12.0))
            .line_height(px(18.0))
            .text_color(if selected {
                p.alias_label_primary
            } else {
                p.alias_label_secondary
            })
            .bg(if selected {
                p.alias_button_ghost_active_fill
            } else {
                gpui::transparent_black().into()
            })
            .border(px(0.5))
            .border_color(if selected {
                p.alias_button_ghost_active_border
            } else {
                p.alias_border_l3
            });
        if !disabled {
            pill = pill.cursor_pointer().on_click(move |_, window, cx| {
                callback(weekday, window, cx);
            });
        }
        pills = pills.child(pill.child(t.t0(label_key)));
    }
    div()
        .w_full()
        .min_h(px(48.0))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .border_b(px(0.5))
        .border_color(p.alias_border_l3)
        .child(
            div()
                .text_size(px(14.0))
                .line_height(px(22.0))
                .text_color(p.alias_label_primary)
                .child(t.t0("rule.weekday")),
        )
        .child(pills)
        .into_any_element()
}

/// Render the stepper pill. Native text editing is owned by the input adapter;
/// this adapter exposes the same clamped increment/decrement behavior.
pub fn render_rule_stepper(
    id: &'static str,
    min: i64,
    max: i64,
    value: i64,
    disabled: bool,
    on_change: Rc<dyn Fn(i64, &mut Window, &mut App)>,
    cx: &mut App,
) -> AnyElement {
    let p = cx.theme().palette;
    let up = on_change.clone();
    let down = on_change.clone();
    div()
        .relative()
        .min_w(px(72.0))
        .h(px(36.0))
        .rounded(px(radius::MD))
        .bg(p.alias_bg_module_platform)
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .text_size(px(14.0))
                .text_color(if disabled {
                    p.alias_label_tertiary
                } else {
                    p.alias_label_primary
                })
                .child(value.to_string()),
        )
        .child(
            div()
                .absolute()
                .right(px(8.0))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .id(gpui::SharedString::from(format!("{id}-up")))
                        .size(px(17.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(3.0))
                        .when(!disabled && value < max, |element| {
                            element.cursor_pointer().on_click(move |_, window, cx| {
                                up(clamp_stepper_value(min, max, value + 1), window, cx)
                            })
                        })
                        .child(icon("chevron-up-outline").size(9.0)),
                )
                .child(
                    div()
                        .id(gpui::SharedString::from(format!("{id}-down")))
                        .size(px(17.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(3.0))
                        .when(!disabled && value > min, |element| {
                            element.cursor_pointer().on_click(move |_, window, cx| {
                                down(clamp_stepper_value(min, max, value - 1), window, cx)
                            })
                        })
                        .child(icon("chevron-down-outline").size(9.0)),
                ),
        )
        .into_any_element()
}

/// Format the effective admission interval with hour/minute/second unit choice.
pub fn new_session_interval_parts(seconds: u64) -> (u64, &'static str) {
    if seconds % 3_600 == 0 {
        (seconds / 3_600, "hour")
    } else if seconds % 60 == 0 {
        (seconds / 60, "minute")
    } else {
        (seconds, "second")
    }
}

/// Unit label used in the Host interval sentence.
pub fn new_session_interval_label(seconds: u64, t: &dyn Translate) -> String {
    let (value, unit) = new_session_interval_parts(seconds);
    let unit_key = format!("unit.{unit}.{}", if value == 1 { "one" } else { "other" });
    format!("{} {}", value, t.t0(&unit_key))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_toast_reports_only_settled_delete_outcomes() {
        let source = DeleteToastSource::new();
        source.report(CatalogDeleteOutcome::Pending);
        assert_eq!(source.snapshot(), None);
        source.report(CatalogDeleteOutcome::Deleted);
        assert!(matches!(
            source.snapshot(),
            Some(DeleteToastState::Deleted { seq: 1 })
        ));
        source.report(CatalogDeleteOutcome::Failed);
        assert!(matches!(
            source.snapshot(),
            Some(DeleteToastState::DeleteFailed { seq: 2 })
        ));
        source.dismiss();
        assert_eq!(source.snapshot(), None);
    }

    #[test]
    fn clear_outcomes_have_exact_zero_and_plural_split() {
        let source = DeleteToastSource::new();
        source.report_clear(ClearEndedOutcome::Cleared { count: 0 });
        assert!(matches!(
            source.snapshot(),
            Some(DeleteToastState::Cleared { count: 0, .. })
        ));
        source.report_clear(ClearEndedOutcome::Failed);
        assert!(matches!(
            source.snapshot(),
            Some(DeleteToastState::ClearFailed { .. })
        ));
    }

    #[test]
    fn stepper_input_and_clamping_match_oracle() {
        assert_eq!(stepper_input_value(""), None);
        assert_eq!(stepper_input_value("2"), Some(2));
        assert_eq!(clamp_stepper_value(1, 31, 0), 1);
        assert_eq!(clamp_stepper_value(1, 31, 32), 31);
    }

    #[test]
    fn interval_uses_largest_exact_unit() {
        assert_eq!(new_session_interval_parts(7_200), (2, "hour"));
        assert_eq!(new_session_interval_parts(120), (2, "minute"));
        assert_eq!(new_session_interval_parts(61), (61, "second"));
    }
}
