//! Native line-numbered read-result card from `ReadBlock.tsx`.

use std::{sync::Arc, time::Duration};

use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::{
        AnyElement, App, ClipboardItem, Context, IntoElement, Render, Timer, Window, prelude::*,
    },
    metrics::radius,
    px,
};

use crate::units::u129a::geometry::{COPY_FEEDBACK_MS, head_tail_cap};

pub const DEFAULT_READ_MAX_LINES: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadBlockLine {
    /// 1-based file line number, retained when the tool returns a window.
    pub number: usize,
    pub text: String,
}

type WindowText = Arc<dyn Fn(usize, usize) -> String + Send + Sync>;
type CountText = Arc<dyn Fn(usize) -> String + Send + Sync>;

#[derive(Clone)]
pub struct ReadBlockLabels {
    pub window: WindowText,
    pub copy: Arc<str>,
    pub copied: Arc<str>,
    pub collapse_aria: Arc<str>,
    pub expand_aria: CountText,
    pub collapse: Arc<str>,
    pub expand: CountText,
    pub code: Arc<str>,
    pub wrap: Arc<str>,
    pub unwrap: Arc<str>,
}

impl ReadBlockLabels {
    pub fn english() -> Self {
        Self {
            window: Arc::new(|shown, total| format!("Showing {shown} / {total} lines")),
            copy: "Copy".into(),
            copied: "Copied".into(),
            collapse_aria: "Collapse content".into(),
            expand_aria: Arc::new(|hidden| format!("Expand {hidden} hidden rows")),
            collapse: "Collapse".into(),
            expand: Arc::new(|hidden| format!("… {hidden} more rows")),
            code: "Code".into(),
            wrap: "Wrap".into(),
            unwrap: "Unwrap".into(),
        }
    }
}

/// One syntax run. The highlighter integration point is deliberately data-only:
/// markdown/highlight units can provide these spans without this card depending
/// on their implementation ownership.
#[derive(Clone, Debug, PartialEq)]
pub struct ReadHighlightSpan {
    pub text: String,
    pub color: Option<dsh_ui_prelude::gpui::Hsla>,
}

/// Capped head/tail row projection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReadRowsProjection {
    pub head: Vec<ReadBlockLine>,
    pub tail: Vec<ReadBlockLine>,
    pub hidden: isize,
    pub capped: bool,
}

pub fn project_read_rows(
    lines: &[ReadBlockLine],
    max_lines: usize,
    expanded: bool,
) -> ReadRowsProjection {
    let cap = head_tail_cap(lines.len(), max_lines, expanded);
    let head = if cap.capped {
        lines.iter().take(cap.head_lines).cloned().collect()
    } else {
        lines.to_vec()
    };
    let tail = if cap.capped {
        lines
            .iter()
            .skip(lines.len().saturating_sub(cap.tail_lines))
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    ReadRowsProjection {
        head,
        tail,
        hidden: cap.hidden,
        capped: cap.capped,
    }
}

pub fn read_raw_text(lines: &[ReadBlockLine]) -> String {
    lines
        .iter()
        .map(|line| line.text.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn read_gutter_digits(lines: &[ReadBlockLine]) -> usize {
    lines
        .iter()
        .map(|line| line.number.to_string().len())
        .max()
        .unwrap_or(3)
        .max(3)
}

pub struct ReadBlockView {
    pub label: Option<String>,
    pub lines: Vec<ReadBlockLine>,
    pub labels: ReadBlockLabels,
    pub total_lines: usize,
    pub lang: Option<String>,
    pub max_lines: usize,
    pub highlighted: Option<Vec<Vec<ReadHighlightSpan>>>,
    expanded: bool,
    copied: bool,
    wrapped: bool,
    copy_epoch: u64,
}

impl ReadBlockView {
    pub fn new(lines: Vec<ReadBlockLine>, total_lines: usize, labels: ReadBlockLabels) -> Self {
        Self {
            label: None,
            lines,
            labels,
            total_lines,
            lang: None,
            max_lines: DEFAULT_READ_MAX_LINES,
            highlighted: None,
            expanded: false,
            copied: false,
            wrapped: false,
            copy_epoch: 0,
        }
    }

    pub fn raw_text(&self) -> String {
        read_raw_text(&self.lines)
    }

    pub fn windowed(&self) -> bool {
        self.lines.len() < self.total_lines
    }

    pub fn projection(&self) -> ReadRowsProjection {
        project_read_rows(&self.lines, self.max_lines, self.expanded)
    }

    pub fn toggle_expanded(&mut self) {
        self.expanded = !self.expanded;
    }

    pub fn toggle_wrapped(&mut self) {
        self.wrapped = !self.wrapped;
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        if self.copied || self.lines.is_empty() {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(self.raw_text()));
        self.copied = true;
        self.copy_epoch = self.copy_epoch.wrapping_add(1);
        let epoch = self.copy_epoch;
        cx.spawn(async move |view, cx| {
            Timer::after(Duration::from_millis(COPY_FEEDBACK_MS)).await;
            let _ = view.update(cx, |this, cx| {
                if this.copy_epoch == epoch {
                    this.copied = false;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn row_element(
        &self,
        line: &ReadBlockLine,
        index: usize,
        gutter_width: f32,
        cx: &App,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let content: AnyElement = match self.highlighted.as_ref().and_then(|rows| rows.get(index)) {
            Some(spans) if !spans.is_empty() => div()
                .min_w_0()
                .children(spans.iter().cloned().map(|span| {
                    let mut part = div().child(span.text);
                    if let Some(color) = span.color {
                        part = part.text_color(color);
                    }
                    part.into_any_element()
                }))
                .into_any_element(),
            _ => div().min_w_0().child(line.text.clone()).into_any_element(),
        };
        div()
            .flex()
            .min_h(px(22.0))
            .child(
                div()
                    .flex_none()
                    .w(px(gutter_width))
                    .pr(px(8.0))
                    .text_right()
                    .text_color(p.alias_label_tertiary)
                    .child(line.number.to_string()),
            )
            .child(content)
            .into_any_element()
    }
}

impl Render for ReadBlockView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let typography = cx.theme().typography.clone();
        let line_height = 19.0 + typography.code_font_size - 11.0;
        let projection = self.projection();
        let gutter_digits = read_gutter_digits(&self.lines);
        let gutter_width = gutter_digits as f32 * 7.0 + 12.0;
        let labels = self.labels.clone();
        let expanded = self.expanded;
        let copied = self.copied;
        let mut rows = Vec::new();
        let mut push_rows = |slice: &[ReadBlockLine], rows: &mut Vec<AnyElement>| {
            for line in slice {
                let index = self
                    .lines
                    .iter()
                    .position(|candidate| {
                        candidate.number == line.number && candidate.text == line.text
                    })
                    .unwrap_or(0);
                rows.push(self.row_element(line, index, gutter_width, cx));
            }
        };
        push_rows(&projection.head, &mut rows);
        if projection.hidden > 0 {
            let text = if expanded {
                labels.collapse.to_string()
            } else {
                (labels.expand)(projection.hidden as usize)
            };
            rows.push(
                div()
                    .id("read-expand")
                    .w_full()
                    .cursor_pointer()
                    .text_color(p.alias_label_tertiary)
                    .hover(move |s| s.text_color(p.alias_label_secondary))
                    .child(text)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_expanded();
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        push_rows(&projection.tail, &mut rows);

        let title = self
            .label
            .clone()
            .or_else(|| self.lang.clone())
            .unwrap_or_else(|| labels.code.to_string());
        let status = self
            .windowed()
            .then(|| (labels.window)(self.lines.len(), self.total_lines));

        div()
            .my(px(16.0))
            .rounded(px(radius::LG))
            .bg(p.alias_markdown_code_block)
            .text_color(p.alias_label_primary)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .px(px(14.0))
                    .py(px(9.0))
                    .bg(p.alias_markdown_code_block_banner)
                    .rounded_t(px(radius::LG))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_size(px(13.0))
                            .line_height(px(20.0))
                            .text_color(p.alias_label_secondary)
                            .child(title),
                    )
                    .when_some(status, |header, status| {
                        header.child(
                            div()
                                .flex_none()
                                .text_size(px(13.0))
                                .text_color(p.alias_label_tertiary)
                                .child(status),
                        )
                    })
                    .child(
                        div()
                            .id("read-wrap")
                            .cursor_pointer()
                            .text_size(px(13.0))
                            .text_color(p.alias_label_secondary)
                            .child(if self.wrapped {
                                labels.unwrap.to_string()
                            } else {
                                labels.wrap.to_string()
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_wrapped();
                                cx.notify();
                            })),
                    )
                    .when(!self.lines.is_empty(), |header| {
                        header.child(
                            div()
                                .id("read-copy")
                                .cursor_pointer()
                                .text_size(px(13.0))
                                .text_color(p.alias_label_secondary)
                                .child(if copied {
                                    labels.copied.to_string()
                                } else {
                                    labels.copy.to_string()
                                })
                                .on_click(cx.listener(|this, _, _, cx| this.copy(cx))),
                        )
                    }),
            )
            .child(
                div()
                    .id("read-body-scroll")
                    .py(px(8.0))
                    .pr(px(14.0))
                    .font_family(typography.code_family)
                    .text_size(px(typography.code_font_size))
                    .line_height(px(line_height))
                    .overflow_x_scroll()
                    .when(self.wrapped, |body| body.whitespace_normal())
                    .when(!self.wrapped, |body| body.whitespace_nowrap())
                    .children(rows),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(count: usize) -> Vec<ReadBlockLine> {
        (1..=count)
            .map(|number| ReadBlockLine {
                number,
                text: format!("line {number}"),
            })
            .collect()
    }

    #[test]
    fn cap_slices_head_and_tail_like_oracle() {
        let projection = project_read_rows(&lines(10), 4, false);
        assert_eq!(
            projection.head.iter().map(|l| l.number).collect::<Vec<_>>(),
            [1, 2]
        );
        assert_eq!(
            projection.tail.iter().map(|l| l.number).collect::<Vec<_>>(),
            [9, 10]
        );
        assert_eq!(projection.hidden, 6);
    }

    #[test]
    fn raw_copy_has_no_gutter_and_gutter_has_three_digit_minimum() {
        let lines = lines(3);
        assert_eq!(read_raw_text(&lines), "line 1\nline 2\nline 3");
        assert_eq!(read_gutter_digits(&lines), 3);
        assert_eq!(
            read_gutter_digits(&[ReadBlockLine {
                number: 1234,
                text: String::new()
            }]),
            4
        );
    }
}
