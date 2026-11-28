//! Session-header schedule catalog trigger and popover behavior.

use std::collections::BTreeSet;
use std::rc::Rc;

use dsh_ui_prelude::{
    ActiveTheme, FocusRing,
    gpui::{App, ClickEvent, Div, ElementId, KeyDownEvent, Stateful, Window, prelude::*},
    icon, px,
};

use crate::units::u148a::model::{ScheduleCatalogEntry, ScheduleId};
use crate::units::u148a::schedule_format::{
    format_schedule_frequency, next_run_parts, order_schedule_records,
};
use crate::units::u148a::task_record::TaskView;
use crate::units::u148a::text::Translate;

/// Accessible label of the catalog trigger.
pub fn trigger_label(records: &[ScheduleCatalogEntry], t: &dyn Translate) -> String {
    match records.len() {
        0 => t.t0("trigger.label"),
        1 => t.t("trigger.one", &[("count", "1".to_owned())]),
        count => t.t("trigger.other", &[("count", count.to_string())]),
    }
}

/// Whether the header shows the trigger at all. The oracle hides it in a
/// closed session, but this pure helper receives `session_open` explicitly so
/// the platform-neutral reducer remains transport-independent.
pub fn trigger_visible(
    session_open: bool,
    records: &[ScheduleCatalogEntry],
    catalog_error: bool,
) -> bool {
    session_open && (!records.is_empty() || catalog_error)
}

/// Catalog read state as the Session catalog injection publishes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogReadStatus {
    Loading,
    Error,
    Ready,
}

/// Press behavior: one ready task opens its detail directly unless the popover
/// is already open; every refresh keeps the rows expandable while the read is
/// pending, exactly as the oracle's `soleTask`/`expandable` pair does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CatalogTriggerAction {
    OpenDetail(ScheduleId),
    OpenPopover,
    TogglePopover,
}

pub fn catalog_trigger_action(
    records: &[ScheduleCatalogEntry],
    popover_open: bool,
    status: CatalogReadStatus,
) -> CatalogTriggerAction {
    let sole = status == CatalogReadStatus::Ready && records.len() == 1;
    if sole && !popover_open {
        CatalogTriggerAction::OpenDetail(records[0].id().to_owned())
    } else if popover_open {
        CatalogTriggerAction::TogglePopover
    } else {
        CatalogTriggerAction::OpenPopover
    }
}

/// Exact next target for one row: the wall clock owns the delivery floor.
pub fn catalog_next_run(entry: &ScheduleCatalogEntry) -> String {
    TaskView { entry }.next_run_at()
}

/// Overdue rows compare `Date.parse(nextRunAt) <= now`; unparsable values are
/// `NaN` in the oracle and therefore not overdue.
pub fn catalog_row_overdue(next_run_at: &str, now_ms: i64) -> bool {
    crate::units::u148a::cron::parse_instant_ms(next_run_at).is_some_and(|at| at <= now_ms)
}

#[derive(Clone, Debug, PartialEq)]
pub enum CatalogGesture {
    Trigger,
    OpenTask(ScheduleId),
    DeleteTask(ScheduleId),
    Retry,
    Close,
}

pub type CatalogDispatch = Rc<dyn Fn(CatalogGesture, &mut Window, &mut App)>;

/// Render the icon-only header trigger. Popover rows are rendered by
/// [`render_catalog_menu`]; integration owns anchoring/flipping exactly as CSS
/// anchor positioning does in the browser.
pub fn render_catalog_trigger(
    records: &[ScheduleCatalogEntry],
    catalog_error: bool,
    session_open: bool,
    popover_open: bool,
    status: CatalogReadStatus,
    dispatch: &CatalogDispatch,
    t: &dyn Translate,
    cx: &App,
) -> Option<impl IntoElement> {
    if !trigger_visible(session_open, records, catalog_error) {
        return None;
    }
    let p = cx.theme().palette;
    let click = dispatch.clone();
    // GPUI's accessibility bridge is still a cross-crate integration seat; keep
    // the exact accessible-name computation explicit at this adapter boundary.
    let _accessible_label = trigger_label(records, t);
    Some(
        dsh_ui_prelude::div()
            .id("schedule-catalog-trigger")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(
                crate::units::u149a::task_menu::catalog_menu::TRIGGER_SIZE,
            ))
            .rounded(px(28.))
            .cursor_pointer()
            .tab_index(0)
            .focus_ring(cx)
            .text_color(p.alias_label_tertiary)
            .when(popover_open, |control| {
                control.bg(p.alias_interactive_bg_hover)
            })
            .when(status == CatalogReadStatus::Loading, |control| {
                control.opacity(0.72)
            })
            .hover(move |style| {
                style
                    .text_color(p.alias_label_secondary)
                    .bg(p.alias_interactive_bg_hover)
            })
            .child(icon("clock-outline").size(16.))
            .on_click(move |_: &ClickEvent, window, cx| click(CatalogGesture::Trigger, window, cx)),
    )
}

/// Render the compact translucent catalog card. Rows follow
/// `ScheduleCatalogAction.module.css`: 336px max width, 16px radius, 3px
/// padding, 1px row gap, rows min-height 48px with 10/12px padding and 10px
/// radius; the delete control is a 20px hit target.
pub fn render_catalog_menu(
    records: &[ScheduleCatalogEntry],
    deleting: &BTreeSet<ScheduleId>,
    status: CatalogReadStatus,
    now_ms: i64,
    locale: &str,
    dispatch: &CatalogDispatch,
    t: &dyn Translate,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let mut menu = dsh_ui_prelude::div()
        .id("schedule-catalog-menu")
        .flex()
        .flex_col()
        .gap(px(crate::units::u149a::task_menu::catalog_menu::ROW_GAP))
        .w(px(crate::units::u149a::task_menu::catalog_menu::WIDTH))
        .max_w(px(crate::units::u149a::task_menu::catalog_menu::WIDTH))
        .max_h(px(crate::units::u149a::task_menu::catalog_menu::MAX_HEIGHT))
        .p(px(crate::units::u149a::task_menu::catalog_menu::PADDING))
        .overflow_y_scroll()
        .rounded(px(crate::units::u149a::task_menu::catalog_menu::RADIUS))
        .bg(p.specific_menu)
        .text_color(p.alias_label_primary);
    if status == CatalogReadStatus::Loading {
        menu = menu.child(
            dsh_ui_prelude::div()
                .px(px(
                    crate::units::u149a::task_menu::catalog_menu::ROW_X_PADDING,
                ))
                .py(px(
                    crate::units::u149a::task_menu::catalog_menu::ROW_Y_PADDING,
                ))
                .min_h(px(
                    crate::units::u149a::task_menu::catalog_menu::ROW_MIN_HEIGHT,
                ))
                .text_size(px(
                    crate::units::u149a::task_menu::catalog_menu::TITLE_FONT_SIZE,
                ))
                .line_height(px(
                    crate::units::u149a::task_menu::catalog_menu::TITLE_LINE_HEIGHT,
                ))
                .text_color(p.alias_label_tertiary)
                .child(t.t0("list.loading")),
        );
    }
    if status == CatalogReadStatus::Error {
        let retry = dispatch.clone();
        menu = menu.child(
            dsh_ui_prelude::div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(
                    crate::units::u149a::task_menu::catalog_menu::ROW_X_PADDING,
                ))
                .py(px(
                    crate::units::u149a::task_menu::catalog_menu::ROW_Y_PADDING,
                ))
                .min_h(px(
                    crate::units::u149a::task_menu::catalog_menu::ROW_MIN_HEIGHT,
                ))
                .text_size(px(
                    crate::units::u149a::task_menu::catalog_menu::TITLE_FONT_SIZE,
                ))
                .line_height(px(
                    crate::units::u149a::task_menu::catalog_menu::TITLE_LINE_HEIGHT,
                ))
                .text_color(p.alias_label_tertiary)
                .child(dsh_ui_prelude::div().flex_1().child(t.t0("list.error")))
                .child(
                    dsh_ui_prelude::div()
                        .id("schedule-catalog-retry")
                        .cursor_pointer()
                        .text_color(p.alias_label_primary)
                        .child(t.t0("list.retry"))
                        .on_click(move |_: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            retry(CatalogGesture::Retry, window, cx)
                        }),
                ),
        );
    }
    let rows = order_schedule_records(records, now_ms, |entry| catalog_next_run(entry));
    for entry in &rows {
        let next_run_at = catalog_next_run(entry);
        let overdue = catalog_row_overdue(&next_run_at, now_ms);
        let busy = deleting.contains(entry.id());
        let open = dispatch.clone();
        let delete = dispatch.clone();
        let id = entry.id().to_owned();
        let mut row = dsh_ui_prelude::div()
            .id(ElementId::Name(format!("catalog-row-{id}").into()))
            .flex()
            .items_start()
            .flex_none()
            .gap(px(crate::units::u149a::task_menu::catalog_menu::ROW_GAP_X))
            .w_full()
            .min_h(px(
                crate::units::u149a::task_menu::catalog_menu::ROW_MIN_HEIGHT,
            ))
            .px(px(
                crate::units::u149a::task_menu::catalog_menu::ROW_X_PADDING,
            ))
            .py(px(
                crate::units::u149a::task_menu::catalog_menu::ROW_Y_PADDING,
            ))
            .rounded(px(crate::units::u149a::task_menu::catalog_menu::ROW_RADIUS))
            .cursor_pointer()
            .hover(move |style| {
                if overdue {
                    style.bg(p.alias_state_warn_tertiary)
                } else {
                    style.bg(p.alias_interactive_bg_hover)
                }
            });
        if overdue {
            row = row.bg(p.alias_state_warn_tertiary);
        }
        let (absolute, relative) = next_run_parts(&next_run_at, locale, now_ms, t);
        let metadata_color = if overdue {
            p.alias_state_warn_label
        } else {
            p.alias_label_tertiary
        };
        row = row
            .child(
                dsh_ui_prelude::div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .gap(px(crate::units::u149a::task_menu::catalog_menu::BODY_GAP))
                    .min_w_0()
                    .child(
                        dsh_ui_prelude::div()
                            .text_size(px(
                                crate::units::u149a::task_menu::catalog_menu::TITLE_FONT_SIZE,
                            ))
                            .line_height(px(
                                crate::units::u149a::task_menu::catalog_menu::TITLE_LINE_HEIGHT,
                            ))
                            .child(entry.title().to_owned()),
                    )
                    .child(
                        dsh_ui_prelude::div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(
                                crate::units::u149a::task_menu::catalog_menu::METADATA_FONT_SIZE,
                            ))
                            .line_height(px(
                                crate::units::u149a::task_menu::catalog_menu::METADATA_LINE_HEIGHT,
                            ))
                            .text_color(metadata_color)
                            .child(format_schedule_frequency(&entry.record, t, None)),
                    )
                    .child(
                        dsh_ui_prelude::div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(
                                crate::units::u149a::task_menu::catalog_menu::METADATA_FONT_SIZE,
                            ))
                            .line_height(px(
                                crate::units::u149a::task_menu::catalog_menu::METADATA_LINE_HEIGHT,
                            ))
                            .text_color(metadata_color)
                            .child(format!("{} ", t.t0("list.nextRun")))
                            .child(absolute)
                            .child(relative),
                    ),
            )
            .child({
                let mut button = dsh_ui_prelude::div()
                    .id(ElementId::Name(format!("catalog-delete-{id}").into()))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(
                        crate::units::u149a::task_menu::catalog_menu::DELETE_SIZE,
                    ))
                    .rounded(px(
                        crate::units::u149a::task_menu::catalog_menu::DELETE_RADIUS,
                    ))
                    .text_color(p.alias_label_secondary)
                    .child(icon("trash-outline").size(14.));
                if busy {
                    button = button.opacity(0.4).cursor_not_allowed();
                } else {
                    let delete_id = id.clone();
                    button = button
                        .cursor_pointer()
                        .on_click(move |_: &ClickEvent, window, cx| {
                            cx.stop_propagation();
                            delete(CatalogGesture::DeleteTask(delete_id.clone()), window, cx)
                        });
                }
                button
            })
            .on_click(move |_: &ClickEvent, window, cx| {
                open(CatalogGesture::OpenTask(id.clone()), window, cx)
            });
        menu = menu.child(row);
    }
    let close = dispatch.clone();
    menu.on_key_down(move |event: &KeyDownEvent, window, cx| {
        if event.keystroke.key == "escape" {
            cx.stop_propagation();
            close(CatalogGesture::Close, window, cx);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u148a::copy::ScheduleCopy;
    use crate::units::u148a::model::{
        AtScheduleRecord, CatalogStatus, ScheduleRecord, ScheduleSessionCreateSpec, ScheduleTarget,
    };

    fn entry(id: &str, at: &str) -> ScheduleCatalogEntry {
        ScheduleCatalogEntry {
            record: ScheduleRecord::At(AtScheduleRecord {
                id: id.into(),
                title: "Task".into(),
                prompt: "Prompt".into(),
                scheduled_at: at.into(),
            }),
            target: ScheduleTarget::New {
                create: ScheduleSessionCreateSpec::default(),
            },
            involved_session_ids: vec![],
            status: CatalogStatus::Active,
            created_at: None,
            updated_at: None,
            execution_active: None,
            delivery_floor_ends_at: None,
            last_delivery: None,
            ended_reason: None,
        }
    }

    #[test]
    fn singular_catalog_press_opens_detail_unless_popover_is_open() {
        let records = vec![entry("one", "2099-01-01T00:00:00.000Z")];
        assert_eq!(
            catalog_trigger_action(&records, false, CatalogReadStatus::Ready),
            CatalogTriggerAction::OpenDetail("one".into())
        );
        assert_eq!(
            catalog_trigger_action(&records, true, CatalogReadStatus::Ready),
            CatalogTriggerAction::TogglePopover
        );
        assert_eq!(
            catalog_trigger_action(&records, false, CatalogReadStatus::Loading),
            CatalogTriggerAction::OpenPopover
        );
    }

    #[test]
    fn trigger_copy_counts_zero_singular_and_plural() {
        let t = ScheduleCopy::catalog("en");
        assert_eq!(trigger_label(&[], &t), "Automation tasks");
        assert_eq!(
            trigger_label(&[entry("a", "2099-01-01T00:00:00.000Z")], &t),
            "1 automation task"
        );
        assert_eq!(
            trigger_label(
                &[
                    entry("a", "2099-01-01T00:00:00.000Z"),
                    entry("b", "2099-01-02T00:00:00.000Z")
                ],
                &t
            ),
            "2 automation tasks"
        );
    }

    #[test]
    fn delivery_floor_is_the_wall_clock_next_target_and_overdue_is_inclusive() {
        let mut item = entry("task", "2099-01-01T00:00:00.000Z");
        item.delivery_floor_ends_at = Some("2099-01-02T00:00:00.000Z".into());
        assert_eq!(catalog_next_run(&item), "2099-01-02T00:00:00.000Z");
        let at = crate::units::u148a::cron::parse_instant_ms("2099-01-02T00:00:00.000Z").unwrap();
        assert!(catalog_row_overdue(&catalog_next_run(&item), at));
        assert!(!catalog_row_overdue("not a date", at + 1));
    }
}
