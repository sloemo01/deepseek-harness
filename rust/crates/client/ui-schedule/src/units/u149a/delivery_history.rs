//! Lazy saved-delivery pages: the exact request/dedup/failure state machine of
//! `DeliveryHistory.tsx`, plus the native records-list render adapter.

use std::collections::BTreeSet;
use std::rc::Rc;

use dsh_ui_prelude::{
    ActiveTheme, FocusRing,
    gpui::{App, ClickEvent, Div, ElementId, Window, prelude::*},
    icon,
    metrics::radius,
    px,
};

use crate::units::u148a::model::{
    ScheduleDeliveryHistoryPage, ScheduleDeliveryRecord, ScheduleId, SessionId,
};
use crate::units::u148a::schedule_format::format_schedule_next_run;
use crate::units::u148a::text::Translate;

use super::wire::{RemoteResult, ScheduleDeliveryHistoryMiss, ScheduleDeliveryHistoryMissCode};

/// Saved-history result union (`ScheduleDeliveryHistoryResult`).
#[derive(Clone, Debug, PartialEq)]
pub enum DeliveryHistoryResult {
    Page(ScheduleDeliveryHistoryPage),
    Miss(ScheduleDeliveryHistoryMiss),
}

/// A compact or centered load failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeliveryFailure {
    pub key: &'static str,
    /// Cursor of the page whose load failed; `None` is the first-page refresh.
    pub before: Option<String>,
}

/// Immutable view state exposed by the reducer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeliveryHistorySnapshot {
    pub page: Option<ScheduleDeliveryHistoryPage>,
    pub loading: bool,
    pub failure: Option<DeliveryFailure>,
}

/// Events supplied by asynchronous wiring.
#[derive(Clone, Debug, PartialEq)]
pub enum DeliveryHistoryEvent {
    /// Mount, or a latest-receipt invalidation. Starts a first-page refresh.
    Refresh,
    /// A visible pagination or retry action. Starts that page unless another
    /// request is pending.
    Load { before: Option<String> },
    /// The remote call resolved. Transport exceptions and Remote failure are
    /// both represented as `RemoteResult::Err`; stale epochs are ignored.
    Resolved {
        epoch: u64,
        before: Option<String>,
        result: RemoteResult<DeliveryHistoryResult>,
    },
    /// Unmount: invalidate every late outcome.
    Invalidate,
}

/// Effects performed by wiring.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeliveryHistoryEffect {
    Load { epoch: u64, before: Option<String> },
}

/// The reducer. `request.pending` and the monotonically increasing epoch are
/// verbatim ports of the oracle's `request.current` object.
pub struct DeliveryHistoryReducer {
    id: ScheduleId,
    snapshot: DeliveryHistorySnapshot,
    epoch: u64,
    pending: bool,
}

impl DeliveryHistoryReducer {
    pub fn new(id: ScheduleId) -> Self {
        Self {
            id,
            snapshot: DeliveryHistorySnapshot {
                loading: true,
                ..DeliveryHistorySnapshot::default()
            },
            epoch: 0,
            pending: false,
        }
    }

    pub fn snapshot(&self) -> &DeliveryHistorySnapshot {
        &self.snapshot
    }

    fn begin(&mut self, before: Option<String>) -> Option<DeliveryHistoryEffect> {
        if self.pending {
            return None;
        }
        self.pending = true;
        self.epoch += 1;
        self.snapshot.loading = true;
        self.snapshot.failure = None;
        Some(DeliveryHistoryEffect::Load {
            epoch: self.epoch,
            before,
        })
    }

    /// Reduce one event; returned effects are the only asynchronous work.
    pub fn reduce(&mut self, event: DeliveryHistoryEvent) -> Vec<DeliveryHistoryEffect> {
        match event {
            DeliveryHistoryEvent::Refresh => self.begin(None).into_iter().collect(),
            DeliveryHistoryEvent::Load { before } => self.begin(before).into_iter().collect(),
            DeliveryHistoryEvent::Invalidate => {
                self.epoch += 1;
                self.pending = false;
                Vec::new()
            }
            DeliveryHistoryEvent::Resolved {
                epoch,
                before,
                result,
            } => {
                if epoch != self.epoch {
                    return Vec::new();
                }
                self.pending = false;
                self.snapshot.loading = false;
                match result {
                    RemoteResult::Err => {
                        self.snapshot.failure = Some(DeliveryFailure {
                            key: "delivery.error",
                            before,
                        });
                    }
                    RemoteResult::Ok(DeliveryHistoryResult::Miss(miss)) => {
                        self.snapshot.failure = Some(DeliveryFailure {
                            key: match miss.code {
                                ScheduleDeliveryHistoryMissCode::ScheduleNotFound => {
                                    "delivery.notFound"
                                }
                                ScheduleDeliveryHistoryMissCode::DeliveryCursorNotFound => {
                                    "delivery.cursorError"
                                }
                            },
                            // Lookup misses refresh from the first page rather than
                            // retrying a cursor the Host has already rejected.
                            before: None,
                        });
                    }
                    RemoteResult::Ok(DeliveryHistoryResult::Page(next)) => {
                        self.snapshot.page = Some(match (before, self.snapshot.page.take()) {
                            (Some(_), Some(previous)) => {
                                let mut seen: BTreeSet<String> = previous
                                    .records
                                    .iter()
                                    .map(|record| record.message_id.clone())
                                    .collect();
                                let mut records = previous.records;
                                for record in next.records {
                                    if seen.insert(record.message_id.clone()) {
                                        records.push(record);
                                    }
                                }
                                ScheduleDeliveryHistoryPage { records, ..next }
                            }
                            _ => next,
                        });
                    }
                }
                Vec::new()
            }
        }
    }

    /// Construct the exact remote request for one effect.
    pub fn request(
        &self,
        effect: &DeliveryHistoryEffect,
    ) -> super::wire::ScheduleDeliveryHistoryRequest {
        match effect {
            DeliveryHistoryEffect::Load { before, .. } => {
                super::wire::ScheduleDeliveryHistoryRequest {
                    id: self.id.clone(),
                    limit: 20,
                    before: before.clone(),
                }
            }
        }
    }
}

/// UI gestures emitted by the records view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DeliveryHistoryGesture {
    Retry { before: Option<String> },
    LoadMore { before: String },
    OpenSession(SessionId),
    TogglePrompt(String),
    ToggleRetention,
}

pub type DeliveryHistoryDispatch = Rc<dyn Fn(DeliveryHistoryGesture, &mut Window, &mut App)>;

fn outline_button(
    id: impl Into<ElementId>,
    label: String,
    enabled: bool,
    small: bool,
    gesture: DeliveryHistoryGesture,
    dispatch: &DeliveryHistoryDispatch,
    cx: &App,
) -> impl IntoElement {
    let p = cx.theme().palette;
    let click = dispatch.clone();
    let mut control = dsh_ui_prelude::div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(if small { 28. } else { 36. }))
        .px(px(if small { 10. } else { 14. }))
        .rounded(px(radius::MD))
        .border(px(0.5))
        .border_color(p.alias_border_l3)
        .text_size(px(if small { 12. } else { 14. }))
        .line_height(px(if small { 18. } else { 22. }))
        .text_color(p.alias_label_primary)
        .child(label);
    if enabled {
        control = control
            .cursor_pointer()
            .tab_index(0)
            .focus_ring(cx)
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
            .on_click(move |_: &ClickEvent, window, cx| click(gesture.clone(), window, cx));
    } else {
        control = control.opacity(0.4);
    }
    control
}

fn empty_state(
    glyph: &'static str,
    title: String,
    action: Option<(String, DeliveryHistoryGesture)>,
    dispatch: &DeliveryHistoryDispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let mut body = dsh_ui_prelude::div()
        .flex()
        .flex_col()
        .items_center()
        .px(px(20.))
        .py(px(48.))
        .text_center()
        .text_size(px(14.))
        .text_color(p.alias_label_tertiary)
        .child(icon(glyph).size(24.).color(p.alias_label_caption))
        .child(dsh_ui_prelude::div().mt(px(12.)).mb(px(8.)).child(title));
    if let Some((label, gesture)) = action {
        body = body.child(dsh_ui_prelude::div().mt(px(8.)).child(outline_button(
            "delivery-empty-action",
            label,
            true,
            false,
            gesture,
            dispatch,
            cx,
        )));
    }
    body
}

fn saved_prompt(
    id: &str,
    prompt: &str,
    expanded: bool,
    clamped: bool,
    dispatch: &DeliveryHistoryDispatch,
    t: &dyn Translate,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let prompt_text = if expanded || !clamped {
        prompt.to_owned()
    } else {
        // Native text measurement is owned by the integration. The adapter
        // receives `clamped`; when collapsed it keeps the two-line 44px box and
        // clips overflow, exactly as CSS line-clamp does.
        prompt.to_owned()
    };
    let mut body = dsh_ui_prelude::div().flex().flex_col().items_start().child(
        dsh_ui_prelude::div()
            .mt(px(6.))
            .max_h(px(if expanded { 100_000. } else { 44. }))
            .overflow_hidden()
            .text_size(px(13.))
            .line_height(px(22.))
            .text_color(p.alias_label_tertiary)
            .child(prompt_text),
    );
    if clamped {
        let click = dispatch.clone();
        let gesture = DeliveryHistoryGesture::TogglePrompt(id.to_owned());
        body = body.child(
            dsh_ui_prelude::div()
                .id(ElementId::Name(format!("prompt-toggle-{id}").into()))
                .flex()
                .items_center()
                .gap(px(2.))
                .ml(px(-6.))
                .mt(px(2.))
                .px(px(6.))
                .py(px(1.))
                .rounded(px(radius::SM))
                .cursor_pointer()
                .text_size(px(12.))
                .line_height(px(20.))
                .text_color(p.alias_label_secondary)
                .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                .child(t.t0(if expanded {
                    "delivery.collapse"
                } else {
                    "delivery.expand"
                }))
                .child(
                    icon(if expanded {
                        "chevron-up-outline"
                    } else {
                        "chevron-down-outline"
                    })
                    .size(14.),
                )
                .on_click(move |_: &ClickEvent, window, cx| click(gesture.clone(), window, cx)),
        );
    }
    body
}

/// Inputs the native adapter cannot derive: expansion and clamp state are
/// view-local in React, so integration preserves them per message id.
#[derive(Clone, Copy)]
pub struct DeliveryHistoryViewInput<'a> {
    pub snapshot: &'a DeliveryHistorySnapshot,
    pub session_titles: &'a std::collections::BTreeMap<String, String>,
    pub available_session_ids: &'a BTreeSet<String>,
    pub expanded_prompts: &'a BTreeSet<String>,
    pub clamped_prompts: &'a BTreeSet<String>,
    pub retention_open: bool,
    pub locale: &'a str,
    pub time_zone: Option<&'a str>,
}

/// Render immutable saved deliveries with explicit loading, failure, pagination
/// and retention states. Geometry follows `.deliveryHistory`/`.delivery*`,
/// `.empty`, `.notice`, and `.retention*` in `TaskManagerPage.module.css`.
pub fn render_delivery_history(
    input: DeliveryHistoryViewInput<'_>,
    dispatch: &DeliveryHistoryDispatch,
    t: &dyn Translate,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let snapshot = input.snapshot;
    let has_records = snapshot
        .page
        .as_ref()
        .is_some_and(|page| !page.records.is_empty());
    let mut scroll = dsh_ui_prelude::div()
        .id("delivery-history-scroll")
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(px(24.))
        .py(px(24.));

    if snapshot.loading && !has_records {
        scroll = scroll.child(empty_state(
            "clock-outline",
            t.t0("delivery.loading"),
            None,
            dispatch,
            cx,
        ));
    }

    if let Some(failure) = &snapshot.failure {
        let action_label = t.t0(if failure.key == "delivery.cursorError" {
            "delivery.refresh"
        } else {
            "delivery.retry"
        });
        let retry_before = failure.before.clone();
        let action = outline_button(
            "delivery-retry",
            action_label.clone(),
            true,
            has_records,
            DeliveryHistoryGesture::Retry {
                before: retry_before.clone(),
            },
            dispatch,
            cx,
        );
        if has_records {
            scroll = scroll.child(
                dsh_ui_prelude::div()
                    .flex()
                    .items_start()
                    .flex_wrap()
                    .gap(px(9.))
                    .mb(px(20.))
                    .px(px(14.))
                    .py(px(12.))
                    .rounded(px(radius::LG))
                    .bg(p.specific_sidebar_fill)
                    .text_size(px(12.))
                    .line_height(px(20.))
                    .text_color(p.alias_label_secondary)
                    .child(dsh_ui_prelude::div().flex_1().child(t.t0(failure.key)))
                    .child(action),
            );
        } else {
            scroll = scroll.child(empty_state(
                "warning-outline",
                t.t0(failure.key),
                Some((
                    action_label.clone(),
                    DeliveryHistoryGesture::Retry {
                        before: retry_before.clone(),
                    },
                )),
                dispatch,
                cx,
            ));
        }
    }

    if !snapshot.loading
        && snapshot.failure.is_none()
        && snapshot
            .page
            .as_ref()
            .is_some_and(|page| page.records.is_empty())
    {
        scroll = scroll.child(empty_state(
            "clock-outline",
            t.t0("delivery.empty"),
            None,
            dispatch,
            cx,
        ));
    }

    if let Some(page) = &snapshot.page {
        for record in &page.records {
            scroll = scroll.child(render_delivery_record(record, input, dispatch, t, cx));
        }
        if snapshot.failure.is_none() {
            if let Some(next) = &page.next_before {
                scroll = scroll.child(outline_button(
                    "delivery-load-more",
                    t.t0("delivery.loadMore"),
                    !snapshot.loading,
                    false,
                    DeliveryHistoryGesture::LoadMore {
                        before: next.clone(),
                    },
                    dispatch,
                    cx,
                ));
            }
        }
    }

    let mut root = dsh_ui_prelude::div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(scroll);
    if has_records
        && snapshot.page.as_ref().is_some_and(|page| {
            page.earlier_records_pruned
                && page.next_before.is_none()
                && !snapshot.loading
                && snapshot.failure.is_none()
        })
    {
        let page = snapshot.page.as_ref().expect("checked has_records");
        let click = dispatch.clone();
        root = root.child(
            dsh_ui_prelude::div()
                .flex_none()
                .px(px(24.))
                .pb(px(16.))
                .text_size(px(12.))
                .line_height(px(20.))
                .text_color(p.alias_label_tertiary)
                .child(
                    dsh_ui_prelude::div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(6.))
                        .child(t.t0("delivery.pruned"))
                        .child(
                            dsh_ui_prelude::div()
                                .id("delivery-retention-info")
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(24.))
                                .rounded(px(4.))
                                .cursor_pointer()
                                .child(icon("info-outline").size(14.))
                                .on_click(move |_: &ClickEvent, window, cx| {
                                    click(DeliveryHistoryGesture::ToggleRetention, window, cx)
                                }),
                        ),
                )
                .when(input.retention_open, |footer| {
                    footer.child(
                        dsh_ui_prelude::div()
                            .mt(px(12.))
                            .px(px(14.))
                            .py(px(12.))
                            .rounded(px(radius::LG))
                            .bg(p.alias_bg_layer_1)
                            .child(t.t(
                                "delivery.retentionBounds",
                                &[
                                    ("days", page.retention.days.to_string()),
                                    ("records", page.retention.records.to_string()),
                                ],
                            ))
                            .child(t.t0("delivery.retentionExplanation")),
                    )
                }),
        );
    }
    root
}

fn render_delivery_record(
    record: &ScheduleDeliveryRecord,
    input: DeliveryHistoryViewInput<'_>,
    dispatch: &DeliveryHistoryDispatch,
    t: &dyn Translate,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let title = input
        .session_titles
        .get(&record.target_session_id)
        .cloned()
        .unwrap_or_else(|| t.t0("host.openDeliverySession"));
    let available = input
        .available_session_ids
        .contains(&record.target_session_id);
    let formatted = format_schedule_next_run(&record.scheduled_at, input.locale, input.time_zone);
    let mut body = dsh_ui_prelude::div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .py(px(2.))
        .child(
            dsh_ui_prelude::div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    dsh_ui_prelude::div()
                        .flex_1()
                        .font_weight(dsh_ui_prelude::gpui::FontWeight::MEDIUM)
                        .text_size(px(14.))
                        .line_height(px(22.))
                        .text_color(p.alias_label_primary)
                        .child(formatted),
                )
                .child(outline_button(
                    ElementId::Name(format!("open-delivery-{}", record.message_id).into()),
                    title,
                    available,
                    true,
                    DeliveryHistoryGesture::OpenSession(record.target_session_id.clone()),
                    dispatch,
                    cx,
                )),
        );
    if let Some(prompt) = &record.prompt {
        body = body.child(saved_prompt(
            &record.message_id,
            prompt,
            input.expanded_prompts.contains(&record.message_id),
            input.clamped_prompts.contains(&record.message_id),
            dispatch,
            t,
            cx,
        ));
    }
    dsh_ui_prelude::div()
        .flex()
        .items_start()
        .gap(px(12.))
        .mx(px(-8.))
        .px(px(8.))
        .py(px(14.))
        .rounded(px(radius::LG))
        .text_size(px(14.))
        .line_height(px(22.))
        .child(
            dsh_ui_prelude::div()
                .flex_none()
                .mt(px(6.))
                .text_color(p.alias_label_tertiary)
                .child(icon("clock-outline").size(16.)),
        )
        .child(body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u148a::model::{DeliveryRetentionBounds, ScheduleDeliveryRecord};

    fn record(id: &str) -> ScheduleDeliveryRecord {
        ScheduleDeliveryRecord {
            scheduled_at: "2099-01-01T00:00:00.000Z".into(),
            delivered_at: "2099-01-01T00:00:01.000Z".into(),
            message_id: id.into(),
            target_session_id: "session".into(),
            prompt: Some("prompt".into()),
        }
    }

    fn page(ids: &[&str], next: Option<&str>) -> ScheduleDeliveryHistoryPage {
        ScheduleDeliveryHistoryPage {
            id: "task".into(),
            records: ids.iter().map(|id| record(id)).collect(),
            earlier_records_unavailable: false,
            earlier_records_pruned: false,
            retention: DeliveryRetentionBounds {
                days: 30,
                records: 20,
            },
            next_before: next.map(str::to_owned),
        }
    }

    #[test]
    fn refresh_supersedes_stale_pages_and_dedups_older_records() {
        let mut reducer = DeliveryHistoryReducer::new("task".into());
        assert!(reducer.snapshot().loading);
        let effects = reducer.reduce(DeliveryHistoryEvent::Refresh);
        assert_eq!(
            effects,
            vec![DeliveryHistoryEffect::Load {
                epoch: 1,
                before: None
            }]
        );
        reducer.reduce(DeliveryHistoryEvent::Resolved {
            epoch: 1,
            before: None,
            result: RemoteResult::ok(DeliveryHistoryResult::Page(page(&["a", "b"], Some("b")))),
        });
        let effects = reducer.reduce(DeliveryHistoryEvent::Load {
            before: Some("b".into()),
        });
        assert_eq!(
            effects,
            vec![DeliveryHistoryEffect::Load {
                epoch: 2,
                before: Some("b".into())
            }]
        );
        reducer.reduce(DeliveryHistoryEvent::Resolved {
            epoch: 2,
            before: Some("b".into()),
            result: RemoteResult::ok(DeliveryHistoryResult::Page(page(&["b", "c"], None))),
        });
        let ids: Vec<_> = reducer
            .snapshot()
            .page
            .as_ref()
            .unwrap()
            .records
            .iter()
            .map(|record| record.message_id.as_str())
            .collect();
        assert_eq!(ids, ["a", "b", "c"]);
    }

    #[test]
    fn cursor_miss_refreshes_and_remote_failure_retries_same_cursor() {
        let mut reducer = DeliveryHistoryReducer::new("task".into());
        reducer.reduce(DeliveryHistoryEvent::Load {
            before: Some("x".into()),
        });
        reducer.reduce(DeliveryHistoryEvent::Resolved {
            epoch: 1,
            before: Some("x".into()),
            result: RemoteResult::ok(DeliveryHistoryResult::Miss(ScheduleDeliveryHistoryMiss {
                id: "task".into(),
                code: ScheduleDeliveryHistoryMissCode::DeliveryCursorNotFound,
            })),
        });
        assert_eq!(
            reducer.snapshot().failure,
            Some(DeliveryFailure {
                key: "delivery.cursorError",
                before: None
            })
        );
        reducer.reduce(DeliveryHistoryEvent::Load {
            before: Some("x".into()),
        });
        reducer.reduce(DeliveryHistoryEvent::Resolved {
            epoch: 2,
            before: Some("x".into()),
            result: RemoteResult::Err,
        });
        assert_eq!(
            reducer.snapshot().failure,
            Some(DeliveryFailure {
                key: "delivery.error",
                before: Some("x".into())
            })
        );
    }

    #[test]
    fn pending_requests_do_not_stack_and_stale_epochs_are_ignored() {
        let mut reducer = DeliveryHistoryReducer::new("task".into());
        assert_eq!(reducer.reduce(DeliveryHistoryEvent::Refresh).len(), 1);
        assert!(reducer.reduce(DeliveryHistoryEvent::Refresh).is_empty());
        reducer.reduce(DeliveryHistoryEvent::Invalidate);
        reducer.reduce(DeliveryHistoryEvent::Resolved {
            epoch: 1,
            before: None,
            result: RemoteResult::Err,
        });
        assert!(reducer.snapshot().failure.is_none());
    }
}
