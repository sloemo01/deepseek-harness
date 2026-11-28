//! Tool-call receipt card for `timeline_tasks` results.

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{self, App, ClickEvent, Render, Window, div, px};
use dsh_ui_prelude::icons::icon;
use dsh_ui_prelude::theme::ActiveTheme;
use serde_json::Value;

use crate::units::u053b::policy::MINUTE_MS;
use crate::units::u053b::records::{TaskReceipt, TaskStatus};
use crate::units::u057b::annotations::{format_time, format_timestamp};
use crate::units::u057b::progress::format_progress;
use crate::units::u057c::copy;
use crate::units::u057c::style;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolCallPhase {
    Start,
    Result,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TimelineToolBlock {
    pub is_error: bool,
    pub meta: Value,
    /// Already concatenated text content, or raw result text for fallback rendering.
    pub text: String,
}

/// Render a fixed saved receipt; pending, rejected and older calls keep ordinary tool details.
pub fn extract_receipt(phase: ToolCallPhase, is_error: bool, meta: &Value) -> Option<TaskReceipt> {
    if phase != ToolCallPhase::Result || is_error {
        return None;
    }
    serde_json::from_value(meta.get("timeline")?.clone()).ok()
}

pub fn percent(value: f64, decimals: u32) -> String {
    format!("{}%", format_progress(value, decimals))
}

/// A change that rounds to the same displayed value shows only that value.
pub fn progress_change(before: f64, after: f64, decimals: u32) -> String {
    let before_text = percent(before, decimals);
    let after_text = percent(after, decimals);
    if before_text == after_text {
        after_text
    } else {
        format!("{before_text} → {after_text}")
    }
}

/// Exact `< 1 min` / hour+minute gap text used by the tool card.
pub fn update_gap_duration(gap_ms: f64, language: &str) -> String {
    let minutes = (gap_ms / MINUTE_MS).floor() as u64;
    if minutes < 1 {
        return format!("< 1 {}", copy::translate(language, "minutes", &[]));
    }
    let hours = minutes / 60;
    let mut parts = Vec::new();
    if hours > 0 {
        parts.push(format!(
            "{hours} {}",
            copy::translate(language, "hours", &[])
        ));
    }
    if minutes % 60 > 0 {
        parts.push(format!(
            "{} {}",
            minutes % 60,
            copy::translate(language, "minutes", &[])
        ));
    }
    parts.join(" ")
}

pub fn update_gap_label(gap_ms: f64, language: &str) -> String {
    let duration = update_gap_duration(gap_ms, language);
    copy::translate(language, "taskUpdateGap", &[("duration", &duration)])
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskCardEvent {
    OpenTree(String),
    OpenTask(String, String),
    Inspect,
}

/// Native disclosure card. It renders saved receipt data immutably; live task state never rewrites it.
pub struct TaskCardView {
    pub phase: ToolCallPhase,
    pub block: TimelineToolBlock,
    pub expanded: bool,
    pub language: String,
    pub decimals: u32,
    pub inspect_available: bool,
    pub events: Vec<TaskCardEvent>,
}

impl TaskCardView {
    pub fn new(
        block: TimelineToolBlock,
        phase: ToolCallPhase,
        language: impl Into<String>,
    ) -> Self {
        Self {
            phase,
            block,
            expanded: false,
            language: language.into(),
            decimals: 2,
            inspect_available: false,
            events: vec![],
        }
    }

    pub fn receipt(&self) -> Option<TaskReceipt> {
        extract_receipt(self.phase, self.block.is_error, &self.block.meta)
    }

    pub fn take_events(&mut self) -> Vec<TaskCardEvent> {
        std::mem::take(&mut self.events)
    }
}

fn receipt_task_row(
    receipt_tree: &str,
    task: &crate::units::u053b::records::TaskReceiptItem,
    index: usize,
    decimals: u32,
    language: &str,
    cx: &mut gpui::Context<TaskCardView>,
) -> gpui::Stateful<gpui::Div> {
    let status_name = task.status.as_str();
    let status_label = copy::translate(language, status_name, &[]);
    let glyph = if task.status == TaskStatus::Done {
        "check-outline"
    } else if task.status == TaskStatus::Active {
        "clock-outline"
    } else {
        "tree-corner"
    };
    let tree = receipt_tree.to_owned();
    let id = task.id.clone();
    div()
        .id(("timeline-card-task", index))
        .flex()
        .items_center()
        .gap(px(8.0))
        .w_full()
        .min_h(px(style::CARD_TASK_MIN_HEIGHT))
        .px(px(6.0))
        .py(px(5.0))
        .rounded(px(6.0))
        .cursor_pointer()
        .child(
            div()
                .flex_none()
                .w(px(14.0))
                .text_color(match task.status {
                    TaskStatus::Done => cx.theme().palette.alias_state_success_primary,
                    TaskStatus::Active => cx.theme().palette.alias_state_business_primary,
                    TaskStatus::Blocked => cx.theme().palette.alias_state_warn_primary,
                    _ => cx.theme().palette.alias_label_secondary,
                })
                .child(icon(glyph).size(14.0)),
        )
        .child(
            div()
                .flex()
                .items_baseline()
                .gap(px(8.0))
                .flex_1()
                .min_w_0()
                .child(div().text_size(px(12.0)).child(task.title.clone()))
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(cx.theme().palette.alias_label_secondary)
                        .child(task.note.clone()),
                ),
        )
        .when(
            matches!(
                task.status,
                TaskStatus::Blocked | TaskStatus::Paused | TaskStatus::Retired
            ),
            |this| {
                this.child(
                    div()
                        .flex_none()
                        .text_size(px(10.0))
                        .text_color(cx.theme().palette.alias_label_secondary)
                        .child(status_label.clone()),
                )
            },
        )
        .child(
            div()
                .flex_none()
                .text_size(px(11.0))
                .text_color(cx.theme().palette.alias_label_secondary)
                .child(progress_change(task.before, task.after, decimals)),
        )
        .on_click(cx.listener(move |this, _event: &ClickEvent, _window, cx| {
            this.events
                .push(TaskCardEvent::OpenTask(tree.clone(), id.clone()));
            cx.notify();
        }))
}

impl Render for TaskCardView {
    fn render(
        &mut self,
        _window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> impl gpui::IntoElement {
        let theme = cx.theme().clone();
        let language = self.language.clone();
        let receipt = self.receipt();
        let failed = self.phase == ToolCallPhase::Result && self.block.is_error;
        let pending = self.phase != ToolCallPhase::Result;
        let title_key = if failed {
            "taskUpdateFailed"
        } else if self.phase == ToolCallPhase::Start {
            "taskUpdatePending"
        } else {
            "taskUpdate"
        };
        let mut header = div()
            .id("timeline-card-disclosure")
            .flex()
            .items_center()
            .gap(px(6.0))
            .min_h(px(32.0))
            .cursor_pointer()
            .child(icon("checklist-outline").size(14.0))
            .child(copy::translate(&language, title_key, &[]))
            .on_click(cx.listener(|this, _event: &ClickEvent, _window, cx| {
                if this.phase == ToolCallPhase::Result {
                    this.expanded = !this.expanded;
                }
                cx.notify();
            }));
        if let Some(receipt) = &receipt {
            header = header.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_color(theme.palette.alias_label_secondary)
                    .child(format!(
                        "{}  {}",
                        receipt.title,
                        progress_change(receipt.before, receipt.after, self.decimals)
                    )),
            );
            let tree = receipt.tree.clone();
            header = header.child(
                div()
                    .id("timeline-card-open")
                    .flex()
                    .items_center()
                    .justify_center()
                    .size(px(24.0))
                    .rounded(px(6.0))
                    .cursor_pointer()
                    .text_color(theme.palette.alias_label_tertiary)
                    .child(icon("right-up-outline").size(14.0))
                    .on_click(cx.listener(move |this, _event: &ClickEvent, _window, cx| {
                        this.events.push(TaskCardEvent::OpenTree(tree.clone()));
                        cx.stop_propagation();
                        cx.notify();
                    })),
            );
        }
        let mut root = div()
            .flex()
            .flex_col()
            .text_size(px(style::CONTENT_FONT_SIZE))
            .child(header);
        if !self.expanded {
            return root;
        }
        let Some(receipt) = receipt else {
            root = root.child(
                div()
                    .mt(px(6.0))
                    .mb(px(12.0))
                    .ml(px(style::CARD_MARGIN_START))
                    .text_size(px(12.0))
                    .text_color(if failed {
                        theme.palette.alias_state_error_primary
                    } else {
                        theme.palette.alias_label_primary
                    })
                    .child(self.block.text.clone()),
            );
            if !failed && self.inspect_available {
                root = root.child(
                    div()
                        .id("timeline-card-inspect")
                        .ml(px(style::CARD_MARGIN_START))
                        .px(px(8.0))
                        .py(px(4.0))
                        .rounded(px(6.0))
                        .cursor_pointer()
                        .child(copy::translate(&language, "details", &[]))
                        .on_click(cx.listener(|this, _event: &ClickEvent, _window, cx| {
                            this.events.push(TaskCardEvent::Inspect);
                            cx.notify();
                        })),
                );
            }
            return root;
        };

        let mut card = div()
            .mt(px(style::CARD_MARGIN_TOP))
            .mb(px(style::CARD_MARGIN_BOTTOM))
            .ml(px(style::CARD_MARGIN_START))
            .pt(px(12.0))
            .border_1()
            .border_color(theme.palette.alias_border_l2)
            .rounded(px(style::CARD_RADIUS))
            .bg(theme.palette.specific_sidebar_fill)
            .overflow_hidden();
        let change = progress_change(receipt.before, receipt.after, self.decimals);
        card = card.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .px(px(style::CARD_HEADER_PADDING_X))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .min_w_0()
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .child(icon("checklist-outline").size(14.0))
                        .child(receipt.title.clone()),
                )
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(8.0))
                        .flex_none()
                        .child(
                            div()
                                .text_size(px(style::CARD_PROGRESS_FONT))
                                .line_height(px(style::CARD_PROGRESS_LINE))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(if receipt.after > receipt.before {
                                    theme.palette.alias_state_success_primary
                                } else {
                                    theme.palette.alias_label_primary
                                })
                                .child(format!(
                                    "{}%",
                                    format_progress(receipt.after, self.decimals)
                                )),
                        ),
                ),
        );
        let gap = receipt.previous_at.map(|previous| receipt.at - previous);
        let mut meta_right = format_time(receipt.at);
        if let Some(gap) = gap.filter(|gap| *gap >= 0.0) {
            meta_right.push_str(" · ");
            meta_right.push_str(&update_gap_label(gap, &language));
        }
        card = card.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.0))
                .mx(px(14.0))
                .mb(px(10.0))
                .text_size(px(style::CARD_META_FONT))
                .text_color(theme.palette.alias_label_secondary)
                .child(receipt.branch.clone().unwrap_or_default())
                .child(div().flex_none().child(meta_right)),
        );
        let mut list = div()
            .flex()
            .flex_col()
            .border_t_1()
            .border_color(theme.palette.alias_border_l1)
            .px(px(8.0))
            .py(px(4.0));
        for (index, task) in receipt.tasks.iter().enumerate() {
            list = list.child(receipt_task_row(
                &receipt.tree,
                task,
                index,
                self.decimals,
                &language,
                cx,
            ));
        }
        card = card.child(list);
        if receipt.total as usize > receipt.tasks.len() {
            let count = (receipt.total as usize - receipt.tasks.len()).to_string();
            let tree = receipt.tree.clone();
            card = card.child(
                div()
                    .id("timeline-card-more")
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.0))
                    .min_h(px(32.0))
                    .border_t_1()
                    .border_color(theme.palette.alias_border_l1)
                    .text_size(px(11.0))
                    .text_color(theme.palette.alias_label_secondary)
                    .cursor_pointer()
                    .child(copy::translate(
                        &language,
                        "taskUpdateMore",
                        &[("count", &count)],
                    ))
                    .child(icon("right-up-outline").size(14.0))
                    .on_click(cx.listener(move |this, _event: &ClickEvent, _window, cx| {
                        this.events.push(TaskCardEvent::OpenTree(tree.clone()));
                        cx.stop_propagation();
                        cx.notify();
                    })),
            );
        }
        root.child(card)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_change_hides_rounding_identity() {
        assert_eq!(progress_change(0.99001, 0.99999, 2), "99.99%");
        assert_eq!(progress_change(0.1, 0.5, 0), "10% → 50%");
    }

    #[test]
    fn non_result_metadata_does_not_create_receipt() {
        assert!(
            extract_receipt(
                ToolCallPhase::Start,
                false,
                &serde_json::json!({"timeline":{}})
            )
            .is_none()
        );
        assert!(
            extract_receipt(
                ToolCallPhase::Result,
                true,
                &serde_json::json!({"timeline":{}})
            )
            .is_none()
        );
    }

    #[test]
    fn gap_uses_oracle_units() {
        assert_eq!(update_gap_duration(30_000.0, "en"), "< 1 min");
        assert_eq!(update_gap_duration(125.0 * 60_000.0, "en"), "2 hour 5 min");
    }
}
