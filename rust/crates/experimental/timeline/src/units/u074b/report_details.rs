//! Timed-report detail page logic and native GPUI presentation.

use std::rc::Rc;

use dsh_ui_prelude::gpui::{self, AnyElement, App, ElementId, Window, div, px};
use dsh_ui_prelude::{
    ActiveTheme, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled,
};

use super::datetime::local_datetime;
use super::detail_header::{DetailBackAction, render_detail_header};
use super::locales::TimelineCopy;
use crate::units::u053b::{
    IntervalReport, ReportId, TimelineView, format_duration, format_period, saved_period,
};

pub type OpenReportAction = Rc<dyn Fn(ReportId, &mut Window, &mut App)>;
pub type ToggleDetailsAction = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// Cross-lane annotation views supplied by the owner of `Annotations.tsx`.
///
/// This is the narrow integration facade required by the migration split: u074b owns
/// placement and scroll geometry, while the annotation unit owns editor control and exact
/// discussion row behavior. Supplying `None` is only valid while that lane is inactive.
#[derive(Default)]
pub struct ReportDetailSlots {
    pub annotations: Option<AnyElement>,
    pub annotation_editor: Option<AnyElement>,
    pub add_annotation_action: Option<AnyElement>,
}

/// Report metadata line content in display order.
pub fn report_meta_parts(report: &IntervalReport, copy: TimelineCopy<'_>) -> Vec<String> {
    let mut parts = vec![format!("{} {}", report.tool_count, copy.t("toolCalls"))];
    if let Some(period) = saved_period(report) {
        parts.push(format!(
            "{}: {}",
            copy.t("savedPeriod"),
            format_period(period)
        ));
    }
    let period = saved_period(report);
    if report.work_ms.is_some_and(|work| Some(work) != period) {
        parts.push(format!(
            "{}: {}",
            copy.t("coveredWork"),
            format_duration(report.work_ms.unwrap_or(0.0))
        ));
    }
    parts
}

/// Level color cycle from `timeline.css` (`data-level=0..4`).
pub fn report_level_color(level: u32, cx: &App) -> gpui::Rgba {
    let p = cx.theme().palette;
    match level {
        0 => p.alias_chart_messages,
        1 => p.alias_state_success_primary,
        2 => p.alias_state_done_primary,
        3 => p.alias_state_warn_primary,
        _ => p.alias_state_error_primary,
    }
}

fn summary_section(
    _key: &'static str,
    title: &'static str,
    lines: &[String],
    cx: &App,
) -> Option<AnyElement> {
    if lines.is_empty() {
        return None;
    }
    let p = cx.theme().palette;
    Some(
        div()
            .flex()
            .flex_col()
            .gap(px(6.0))
            .mt(px(16.0))
            .child(
                div()
                    .text_size(px(13.0))
                    .font_weight(gpui::FontWeight::MEDIUM)
                    .child(title),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .text_color(p.alias_label_primary)
                    .children(
                        lines
                            .iter()
                            .map(|line| div().child(format!("• {line}")).into_any_element()),
                    ),
            )
            .into_any_element(),
    )
}

/// Short report content, with actual duration and links to included reports.
#[allow(clippy::too_many_arguments)]
pub fn render_report_details(
    view: &TimelineView,
    locale: &str,
    report_id: Option<&str>,
    open_report: OpenReportAction,
    back: DetailBackAction,
    children_open: bool,
    toggle_children: ToggleDetailsAction,
    copy: TimelineCopy<'_>,
    slots: ReportDetailSlots,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let report = report_id.and_then(|id| view.reports.iter().find(|report| report.id == id));
    let Some(report) = report else {
        return div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .child(render_detail_header(
                copy.t("details"),
                back,
                copy,
                None,
                cx,
            ))
            .child(
                div()
                    .text_color(p.alias_label_secondary)
                    .child(copy.t("selectReport")),
            )
            .into_any_element();
    };

    let _level_color = report_level_color(report.level, cx);
    let duration = format_duration(report.end - report.start);
    let mut scroll = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .id(ElementId::Name("report-detail-scroll".into()))
        .overflow_y_scroll()
        .pb(px(12.0))
        .child(div().text_color(p.alias_label_secondary).child(format!(
            "{} – {}",
            local_datetime(report.start, locale),
            local_datetime(report.end, locale)
        )))
        .child(
            div()
                .mt(px(4.0))
                .text_color(p.alias_label_secondary)
                .child(report_meta_parts(report, copy).join(" · ")),
        );

    for (title, lines) in [
        (copy.t("reportProgress"), &report.summary.progress),
        (copy.t("uncertainties"), &report.summary.uncertainties),
        (copy.t("userActions"), &report.summary.user_actions),
    ] {
        if let Some(section) = summary_section("summary", title, lines, cx) {
            scroll = scroll.child(section);
        }
    }

    if !report.children.is_empty() {
        let mut child_rows = div().flex().flex_col().gap(px(4.0));
        if children_open {
            for id in &report.children {
                let Some(child) = view.reports.iter().find(|item| item.id == *id) else {
                    continue;
                };
                let child_color = report_level_color(child.level, cx);
                let first = child.summary.progress.first().cloned().unwrap_or_default();
                let id = id.clone();
                let open = open_report.clone();
                child_rows = child_rows.child(
                    div()
                        .id(dsh_ui_prelude::gpui::SharedString::from(format!(
                            "timeline-report-link:{id}"
                        )))
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .w_full()
                        .px(px(6.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                        .on_click(move |_, window, cx| open(id.clone(), window, cx))
                        .child(div().size(px(6.0)).rounded_full().bg(child_color))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(first),
                        ),
                );
            }
        }
        scroll = scroll.child(
            div()
                .mt(px(16.0))
                .child(
                    div()
                        .id("timeline-report-children-toggle")
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .min_h(px(30.0))
                        .cursor_pointer()
                        .text_color(p.alias_label_secondary)
                        .on_click(move |_, window, cx| toggle_children(!children_open, window, cx))
                        .child(format!(
                            "{} · {}",
                            copy.t("children"),
                            report.children.len()
                        )),
                )
                .child(child_rows),
        );
    }

    if let Some(annotations) = slots.annotations {
        scroll = scroll.child(annotations);
    }

    let mut footer = div()
        .flex()
        .flex_col()
        .flex_none()
        .gap(px(8.0))
        .pt(px(12.0))
        .border_t(px(0.5))
        .border_color(p.alias_border_l1)
        .bg(p.alias_bg_base);
    if let Some(editor) = slots.annotation_editor {
        footer = footer.child(editor);
    }
    if let Some(action) = slots.add_annotation_action {
        footer = footer.child(action);
    }

    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .child(render_detail_header(
            format!(
                "{} · {} {}",
                copy.t("rollup"),
                copy.t("level"),
                report.level + 1
            ),
            back,
            copy,
            Some(
                div()
                    .flex_none()
                    .text_color(p.alias_label_secondary)
                    .child(duration)
                    .into_any_element(),
            ),
            cx,
        ))
        .child(scroll)
        .child(footer)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u053b::{ReportSource, Summary};

    fn report(work_ms: Option<f64>) -> IntervalReport {
        IntervalReport {
            id: "report".into(),
            level: 0,
            start: 0.0,
            end: 3_600_000.0,
            created_at: None,
            policy: "period:3600000".into(),
            children: vec![],
            source: ReportSource::Model,
            tool_count: 3,
            covered: 1,
            context_seq: 1,
            work_ms,
            ranges: None,
            summary: Summary {
                progress: vec!["progress".into()],
                uncertainties: vec![],
                user_actions: vec![],
            },
        }
    }

    #[test]
    fn meta_contains_counts_saved_period_and_distinct_work() {
        let parts = report_meta_parts(&report(Some(1_800_000.0)), TimelineCopy::new("en"));
        assert_eq!(parts[0], "3 tool calls");
        assert!(parts[1].starts_with("Interval at the time: "));
        assert_eq!(parts[2], "Agent work time: 30m 0s");
    }
}
