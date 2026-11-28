//! Native GPUI Timeline schedule and settings views.

use std::collections::BTreeMap;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{
    self, App, ClickEvent, FocusHandle, Render, ScrollHandle, Window, div, px, rgb,
};

use super::records::IntervalReport;
use super::time_scale::TimeScale;

/// Locale-owned English copy used by the native panel. Other languages resolve through the
/// host locale service; these keys deliberately mirror the TypeScript dictionary names.
pub mod copy {
    pub const SETTINGS: &str = "Timeline settings";
    pub const PROGRESS_DISPLAY: &str = "Progress display";
    pub const REPORTS: &str = "Reports";
    pub const SAVE: &str = "Save changes";
    pub const SAVING: &str = "Saving…";
    pub const DISCARD: &str = "Discard";
    pub const SAVED: &str = "Saved";
    pub const SAVE_FAILED: &str =
        "Could not save. Your draft is kept. Reload accepted values with Discard, then retry.";
    pub const UP_TO_DATE: &str = "All changes saved";
    pub const UNSAVED: &str = "Unsaved changes";
    pub const LOADING: &str = "Loading Timeline…";
    pub const UNAVAILABLE: &str =
        "Timeline settings are unavailable. Enable the plugin, then reconnect.";
    pub const TIME: &str = "Time";
    pub const HIERARCHY: &str = "Report hierarchy";
    pub const COLUMN: &str = "column";
    pub const EQUAL_COLUMNS: &str = "Show all columns equally";
    pub const SCROLL_HINT: &str =
        "Time runs down, newest first · Scroll for earlier reports · Ctrl/⌘ + scroll to zoom";
    pub const EMPTY_REPORTS: &str = "No reports in this range.";
    pub const RETURN_NOW: &str = "Back to now";
    pub const OPEN: &str = "Open";
    pub const UNDER_SECOND: &str = "<1s";
}

#[derive(Debug, Clone)]
pub struct ReportBlock {
    pub id: String,
    pub title: String,
    pub period_ms: f64,
    pub start_ms: f64,
    pub end_ms: f64,
    pub level: usize,
}

/// Reverse-time report lane model used by both hit testing and rendering.
pub fn report_blocks(
    reports: &[IntervalReport],
    scale: &TimeScale,
) -> Vec<(ReportBlock, f32, f32)> {
    reports
        .iter()
        .enumerate()
        .filter_map(|(index, report)| {
            let start = report.start;
            let end = report.end;
            let top = scale.position(end) as f32;
            let bottom = scale.position(start) as f32;
            Some((
                ReportBlock {
                    id: if report.id.is_empty() {
                        format!("report-{index}")
                    } else {
                        report.id.clone()
                    },
                    title: report.summary.progress.first().cloned().unwrap_or_default(),
                    period_ms: end - start,
                    start_ms: start,
                    end_ms: end,
                    level: report.level as usize,
                },
                top,
                bottom,
            ))
        })
        .collect()
}

/// Native reverse-time report schedule. GPUI owns focus, scrolling, pointer input, and paint;
/// no browser/WebView content participates in the product UI.
pub struct TimelineScheduleView {
    pub focus: FocusHandle,
    pub scroll: ScrollHandle,
    pub scale: TimeScale,
    pub reports: Vec<IntervalReport>,
    pub selected_report: Option<String>,
    pub at_now: bool,
}

impl TimelineScheduleView {
    pub fn new(
        anchor: f64,
        reports: Vec<IntervalReport>,
        _window: &mut Window,
        cx: &mut App,
    ) -> Self {
        Self {
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            scale: TimeScale::new(anchor, 64.0),
            reports,
            selected_report: None,
            at_now: true,
        }
    }

    pub fn zoom_in(&mut self) {
        self.scale = TimeScale::new(self.scale.anchor, self.scale.height / 168.0 * 1.25 * 48.0);
    }
    pub fn return_now(&mut self) {
        self.at_now = true;
        self.scroll.set_offset(gpui::point(px(0.0), px(0.0)));
    }
}

impl Render for TimelineScheduleView {
    fn render(
        &mut self,
        __window: &mut Window,
        _cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        let blocks = report_blocks(&self.reports, &self.scale);
        let mut lane = div().relative().w_full().h_full().bg(rgb(0x17181c));
        if blocks.is_empty() {
            lane = lane.child(
                div()
                    .absolute()
                    .top(px(24.0))
                    .left(px(24.0))
                    .text_color(rgb(0x9aa0a6))
                    .child(copy::EMPTY_REPORTS),
            );
        }
        for (block, top, bottom) in blocks {
            let selected = self.selected_report.as_deref() == Some(&block.id);
            let left = px(48.0 + block.level as f32 * 120.0);
            lane = lane.child(
                div()
                    .absolute()
                    .top(px(top))
                    .left(left)
                    .w(px(112.0))
                    .h(px((bottom - top).max(8.0)))
                    .bg(if selected {
                        rgb(0x315d9e)
                    } else {
                        rgb(0x2a2d35)
                    })
                    .border_1()
                    .border_color(rgb(0x4b5265))
                    .rounded_md()
                    .px_2()
                    .text_xs()
                    .text_color(rgb(0xf3f4f6))
                    .child(if block.title.is_empty() {
                        copy::OPEN.to_owned()
                    } else {
                        block.title
                    }),
            );
        }
        div()
            .size_full()
            .bg(rgb(0x111217))
            .text_color(rgb(0xe8eaed))
            .track_focus(&self.focus)
            .child(
                div()
                    .h(px(28.0))
                    .px_3()
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(rgb(0x30333b))
                    .child(copy::TIME)
                    .child(copy::SCROLL_HINT),
            )
            .child(
                div()
                    .id("timeline-schedule-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(lane),
            )
            .child(
                div()
                    .h(px(26.0))
                    .px_3()
                    .flex()
                    .items_center()
                    .justify_end()
                    .text_xs()
                    .text_color(rgb(0x9aa0a6))
                    .child(if self.at_now {
                        copy::HIERARCHY
                    } else {
                        copy::RETURN_NOW
                    }),
            )
    }
}

/// Native settings surface state. The actual store mutation remains owned by the timeline
/// storage edit RPC facade; this view only renders and delegates the user's intent.
pub struct TimelineSettingsView {
    pub focus: FocusHandle,
    pub dirty: bool,
    pub saving: bool,
    pub save_failed: bool,
    pub values: BTreeMap<String, String>,
}

impl TimelineSettingsView {
    pub fn new(values: BTreeMap<String, String>, cx: &mut App) -> Self {
        Self {
            focus: cx.focus_handle(),
            dirty: false,
            saving: false,
            save_failed: false,
            values,
        }
    }
}

impl Render for TimelineSettingsView {
    fn render(
        &mut self,
        __window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        let save_label = if self.saving {
            copy::SAVING
        } else {
            copy::SAVE
        };
        let status = if self.save_failed {
            copy::SAVE_FAILED
        } else if self.dirty {
            copy::UNSAVED
        } else {
            copy::UP_TO_DATE
        };
        div()
            .size_full()
            .bg(rgb(0x111217))
            .text_color(rgb(0xe8eaed))
            .track_focus(&self.focus)
            .p_4()
            .child(div().text_lg().mb_4().child(copy::SETTINGS))
            .child(div().mb_3().child(copy::PROGRESS_DISPLAY))
            .child(div().mb_3().child(copy::REPORTS))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        div()
                            .id("timeline-settings-save")
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(0x2f66d0))
                            .child(save_label)
                            .on_click(cx.listener(|this, _event: &ClickEvent, _window, cx| {
                                this.saving = true;
                                this.save_failed = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .id("timeline-settings-discard")
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .bg(rgb(0x33363f))
                            .child(copy::DISCARD)
                            .on_click(cx.listener(|this, _event: &ClickEvent, _window, cx| {
                                this.dirty = false;
                                this.saving = false;
                                this.save_failed = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .mt_3()
                    .text_xs()
                    .text_color(rgb(0x9aa0a6))
                    .child(status),
            )
    }
}
