//! Native inline diff card from `DiffBlock.tsx`.

use std::{sync::Arc, time::Duration};

use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::{
        AnyElement, App, ClipboardItem, Context, FontWeight, IntoElement, Render, Timer, Window,
        prelude::*,
    },
    metrics::radius,
    px,
};

use crate::units::u129a::geometry::{COPY_FEEDBACK_MS, head_tail_cap};

pub const DEFAULT_DIFF_MAX_LINES: usize = 16;
const MAX_DIFF_EDIT_LENGTH: usize = 256;
const CONTEXT_LINES: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffHunk {
    pub path: String,
    pub old_text: Option<String>,
    pub new_text: String,
}

impl DiffHunk {
    pub fn new(
        path: impl Into<String>,
        old_text: Option<String>,
        new_text: impl Into<String>,
    ) -> Self {
        Self {
            path: path.into(),
            old_text,
            new_text: new_text.into(),
        }
    }
}

type CountText = Arc<dyn Fn(usize) -> String + Send + Sync>;

#[derive(Clone)]
pub struct DiffBlockLabels {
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

impl DiffBlockLabels {
    pub fn english() -> Self {
        Self {
            copy: "Copy".into(),
            copied: "Copied".into(),
            collapse_aria: "Collapse diff".into(),
            expand_aria: Arc::new(|hidden| format!("Expand {hidden} hidden rows")),
            collapse: "Collapse".into(),
            expand: Arc::new(|hidden| format!("… {hidden} more rows")),
            code: "Code".into(),
            wrap: "Wrap".into(),
            unwrap: "Unwrap".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffRowKind {
    Path,
    Del,
    Add,
    Context,
    Gap,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffRow {
    pub kind: DiffRowKind,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalHunk {
    pub lines: Vec<String>,
}

pub fn content_lines(text: &str) -> Vec<&str> {
    if text.is_empty() {
        return Vec::new();
    }
    let body = text.strip_suffix('\n').unwrap_or(text);
    body.split('\n').collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Eq,
    Del,
    Ins,
}

fn strip_common<'a>(old: &'a [&'a str], new: &'a [&'a str]) -> (usize, usize, usize) {
    let mut prefix = 0;
    while prefix < old.len() && prefix < new.len() && old[prefix] == new[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old.len() - prefix
        && suffix < new.len() - prefix
        && old[old.len() - 1 - suffix] == new[new.len() - 1 - suffix]
    {
        suffix += 1;
    }
    (
        prefix,
        old.len() - prefix - suffix,
        new.len() - prefix - suffix,
    )
}

fn lcs_ops(old: &[&str], new: &[&str]) -> (Vec<Op>, usize) {
    let (prefix, old_mid_len, new_mid_len) = strip_common(old, new);
    let old_mid = &old[prefix..prefix + old_mid_len];
    let new_mid = &new[prefix..prefix + new_mid_len];
    let suffix_start = old.len() - (old.len() - prefix - old_mid_len);
    let _ = suffix_start;

    if old_mid.is_empty() && new_mid.is_empty() {
        return (vec![Op::Eq; old.len()], 0);
    }
    let cells = old_mid.len().saturating_mul(new_mid.len());
    // Very large unrelated middles cannot remain within the 256-edit budget unless
    // almost every line is shared; such sharing is normally consumed by prefix/suffix.
    // Use a memory-safe full-replacement fallback there, as the oracle does once the
    // bounded edit search is exceeded.
    if cells > 8_000_000 && old_mid.len().min(new_mid.len()) > MAX_DIFF_EDIT_LENGTH {
        let mut ops = vec![Op::Eq; prefix];
        ops.extend(std::iter::repeat_n(Op::Del, old_mid.len()));
        ops.extend(std::iter::repeat_n(Op::Ins, new_mid.len()));
        ops.extend(std::iter::repeat_n(
            Op::Eq,
            old.len() - prefix - old_mid.len(),
        ));
        return (ops, usize::MAX);
    }

    let n = old_mid.len();
    let m = new_mid.len();
    let mut dp = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if old_mid[i] == new_mid[j] {
                dp[i + 1][j + 1] + 1
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let lcs = dp[0][0];
    let edit_length = n + m - 2 * lcs;
    let mut ops = vec![Op::Eq; prefix];
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if old_mid[i] == new_mid[j] {
            ops.push(Op::Eq);
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            ops.push(Op::Del);
            i += 1;
        } else {
            ops.push(Op::Ins);
            j += 1;
        }
    }
    ops.extend(std::iter::repeat_n(Op::Del, n - i));
    ops.extend(std::iter::repeat_n(Op::Ins, m - j));
    ops.extend(std::iter::repeat_n(Op::Eq, old.len() - prefix - n));
    (ops, edit_length)
}

fn exact_patch_lines(old_lines: &[&str], new_lines: &[&str]) -> Option<Vec<Vec<String>>> {
    let (ops, edit_length) = lcs_ops(old_lines, new_lines);
    if edit_length > MAX_DIFF_EDIT_LENGTH {
        return None;
    }
    // Map operations back to source lines. Insertions carry their new line;
    // deletions their old line. Equal lines advance both cursors.
    #[derive(Clone)]
    struct Item<'a> {
        op: Op,
        text: &'a str,
    }
    let mut items = Vec::new();
    let (mut oi, mut ni) = (0usize, 0usize);
    for op in ops {
        match op {
            Op::Eq => {
                items.push(Item {
                    op,
                    text: old_lines[oi],
                });
                oi += 1;
                ni += 1;
            }
            Op::Del => {
                items.push(Item {
                    op,
                    text: old_lines[oi],
                });
                oi += 1;
            }
            Op::Ins => {
                items.push(Item {
                    op,
                    text: new_lines[ni],
                });
                ni += 1;
            }
        }
    }

    // Collect change islands, merging islands separated by no more than six
    // equal lines because three context lines belong to both adjacent hunks.
    let mut hunks: Vec<Vec<String>> = Vec::new();
    let mut index = 0usize;
    while index < items.len() {
        if items[index].op == Op::Eq {
            index += 1;
            continue;
        }
        let start = index.saturating_sub(CONTEXT_LINES);
        let mut end = index;
        let mut last_change = index;
        while end < items.len() {
            if items[end].op == Op::Eq {
                let mut lookahead = end;
                let mut equals = 0usize;
                while lookahead < items.len() && items[lookahead].op == Op::Eq {
                    equals += 1;
                    lookahead += 1;
                }
                if lookahead < items.len() && equals <= CONTEXT_LINES * 2 {
                    end = lookahead;
                    last_change = end;
                    continue;
                }
                break;
            }
            last_change = end;
            end += 1;
        }
        let end = (last_change + 1 + CONTEXT_LINES).min(items.len());
        let mut lines = Vec::new();
        for item in &items[start..end] {
            let prefix = match item.op {
                Op::Del => '-',
                Op::Ins => '+',
                Op::Eq => ' ',
            };
            lines.push(format!("{prefix}{}", item.text));
        }
        hunks.push(lines);
        index = end.max(last_change + 1);
    }
    Some(hunks)
}

/// Exact local patches, or a whole-fragment replacement once the bounded edit
/// search exceeds the oracle's 256-edit maximum.
pub fn local_hunks(diff: &DiffHunk) -> Vec<LocalHunk> {
    let old_lines = content_lines(diff.old_text.as_deref().unwrap_or(""));
    let new_lines = content_lines(&diff.new_text);
    if let Some(hunks) = exact_patch_lines(&old_lines, &new_lines) {
        return hunks.into_iter().map(|lines| LocalHunk { lines }).collect();
    }
    vec![LocalHunk {
        lines: old_lines
            .iter()
            .map(|line| format!("-{line}"))
            .chain(new_lines.iter().map(|line| format!("+{line}")))
            .collect(),
    }]
}

pub fn diff_totals(diffs: &[DiffHunk]) -> (usize, usize) {
    let mut added = 0;
    let mut removed = 0;
    for diff in diffs {
        for hunk in local_hunks(diff) {
            for line in &hunk.lines {
                if line.starts_with('+') {
                    added += 1;
                }
                if line.starts_with('-') {
                    removed += 1;
                }
            }
        }
    }
    (added, removed)
}

pub fn build_rows(diffs: &[DiffHunk]) -> Vec<DiffRow> {
    let mut rows = Vec::new();
    let mut previous_path: Option<&str> = None;
    for diff in diffs {
        if previous_path == Some(diff.path.as_str()) {
            rows.push(DiffRow {
                kind: DiffRowKind::Gap,
                text: "⋯".into(),
            });
        } else {
            rows.push(DiffRow {
                kind: DiffRowKind::Path,
                text: diff.path.clone(),
            });
        }
        previous_path = Some(diff.path.as_str());
        for (index, hunk) in local_hunks(diff).iter().enumerate() {
            if index > 0 {
                rows.push(DiffRow {
                    kind: DiffRowKind::Gap,
                    text: "⋯".into(),
                });
            }
            for line in &hunk.lines {
                let (kind, text) = if line.starts_with('-') {
                    (DiffRowKind::Del, &line[1..])
                } else if line.starts_with('+') {
                    (DiffRowKind::Add, &line[1..])
                } else {
                    (DiffRowKind::Context, &line[1..])
                };
                rows.push(DiffRow {
                    kind,
                    text: text.into(),
                });
            }
        }
    }
    rows
}

pub fn diff_copy_text(rows: &[DiffRow]) -> String {
    rows.iter()
        .map(|row| match row.kind {
            DiffRowKind::Del => format!("- {}", row.text),
            DiffRowKind::Add => format!("+ {}", row.text),
            DiffRowKind::Context => format!("  {}", row.text),
            DiffRowKind::Path | DiffRowKind::Gap => row.text.clone(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// State and native rendering for a diff card. The copy text and row slicing are
/// independent of expansion exactly as in the React primitive.
pub struct DiffBlockView {
    pub diffs: Vec<DiffHunk>,
    pub labels: DiffBlockLabels,
    pub language: Option<String>,
    pub max_lines: usize,
    expanded: bool,
    copied: bool,
    wrapped: bool,
    copy_epoch: u64,
}

impl DiffBlockView {
    pub fn new(diffs: Vec<DiffHunk>, labels: DiffBlockLabels, language: Option<String>) -> Self {
        Self {
            diffs,
            labels,
            language,
            max_lines: DEFAULT_DIFF_MAX_LINES,
            expanded: false,
            copied: false,
            wrapped: false,
            copy_epoch: 0,
        }
    }

    pub fn rows(&self) -> Vec<DiffRow> {
        build_rows(&self.diffs)
    }

    pub fn copy_text(&self) -> String {
        diff_copy_text(&self.rows())
    }

    pub fn toggle_expanded(&mut self) {
        self.expanded = !self.expanded;
    }

    pub fn toggle_wrapped(&mut self) {
        self.wrapped = !self.wrapped;
    }

    pub fn projection(&self) -> (Vec<DiffRow>, Vec<DiffRow>, isize, bool) {
        let rows = self.rows();
        let cap = head_tail_cap(rows.len(), self.max_lines, self.expanded);
        let head = if cap.capped {
            rows.iter().take(cap.head_lines).cloned().collect()
        } else {
            rows.clone()
        };
        let tail = if cap.capped {
            rows.iter()
                .skip(rows.len().saturating_sub(cap.tail_lines))
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        (head, tail, cap.hidden, cap.capped)
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        if self.copied {
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(self.copy_text()));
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

    fn row_element(row: &DiffRow, cx: &App) -> AnyElement {
        let p = cx.theme().palette;
        let (color, weight) = match row.kind {
            DiffRowKind::Path => (p.alias_label_secondary, FontWeight::SEMIBOLD),
            DiffRowKind::Del => (p.alias_code_diff_deleted, FontWeight::NORMAL),
            DiffRowKind::Add => (p.alias_code_diff_added, FontWeight::NORMAL),
            DiffRowKind::Context => (p.alias_label_primary, FontWeight::NORMAL),
            DiffRowKind::Gap => (p.alias_label_tertiary, FontWeight::NORMAL),
        };
        div()
            .min_h(px(22.0))
            .text_color(color)
            .font_weight(weight)
            .whitespace_nowrap()
            .child(row.text.clone())
            .into_any_element()
    }
}

impl Render for DiffBlockView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let code_family = cx.theme().typography.code_family.clone();
        let code_size = cx.theme().typography.code_font_size;
        let line_height = 19.0 + code_size - 11.0;
        let rows = self.rows();
        if rows.is_empty() {
            return div().into_any_element();
        }
        let (head, tail, hidden, _) = self.projection();
        let expanded = self.expanded;
        let copied = self.copied;
        let labels = self.labels.clone();
        let mut body_rows = Vec::new();
        for row in &head {
            body_rows.push(Self::row_element(row, cx));
        }
        if hidden > 0 {
            let text = if expanded {
                labels.collapse.to_string()
            } else {
                (labels.expand)(hidden as usize)
            };
            body_rows.push(
                div()
                    .id("diff-expand")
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
        for row in &tail {
            body_rows.push(Self::row_element(row, cx));
        }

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
                            .text_size(px(13.0))
                            .line_height(px(20.0))
                            .text_color(p.alias_label_secondary)
                            .child(
                                self.language
                                    .clone()
                                    .unwrap_or_else(|| labels.code.to_string()),
                            ),
                    )
                    .child(
                        div()
                            .id("diff-wrap")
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
                    .child(
                        div()
                            .id("diff-copy")
                            .cursor_pointer()
                            .text_size(px(13.0))
                            .text_color(p.alias_label_secondary)
                            .child(if copied {
                                labels.copied.to_string()
                            } else {
                                labels.copy.to_string()
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.copy(cx))),
                    ),
            )
            .child(
                div()
                    .id("diff-body-scroll")
                    .py(px(8.0))
                    .px(px(14.0))
                    .font_family(code_family)
                    .text_size(px(code_size))
                    .line_height(px(line_height))
                    .overflow_x_scroll()
                    .when(self.wrapped, |body| body.whitespace_normal())
                    .when(!self.wrapped, |body| body.whitespace_nowrap())
                    .children(body_rows),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn diff(old: &str, new: &str) -> DiffHunk {
        DiffHunk::new("a.txt", Some(old.into()), new)
    }

    #[test]
    fn content_lines_treat_one_trailing_newline_as_terminator() {
        assert_eq!(content_lines(""), Vec::<&str>::new());
        assert_eq!(content_lines("a\n"), vec!["a"]);
        assert_eq!(content_lines("a\n\n"), vec!["a", ""]);
    }

    #[test]
    fn local_patch_keeps_three_context_lines_and_hunk_gap() {
        let before = (0..50).map(|i| format!("item {i}")).collect::<Vec<_>>();
        let mut after = before.clone();
        after[10] = "changed 10".into();
        after[40] = "changed 40".into();
        let rows = build_rows(&[diff(&before.join("\n"), &after.join("\n"))]);
        let texts = rows.iter().map(|r| r.text.as_str()).collect::<Vec<_>>();
        assert_eq!(
            texts,
            vec![
                "a.txt",
                "item 7",
                "item 8",
                "item 9",
                "item 10",
                "changed 10",
                "item 11",
                "item 12",
                "item 13",
                "⋯",
                "item 37",
                "item 38",
                "item 39",
                "item 40",
                "changed 40",
                "item 41",
                "item 42",
                "item 43",
            ]
        );
    }

    #[test]
    fn bounded_edit_limit_switches_to_whole_fragment_replacement() {
        let count = 129;
        let old_lines = std::iter::once("shared context".to_string())
            .chain((0..count).map(|i| format!("old {i}")))
            .collect::<Vec<_>>();
        let new_lines = std::iter::once("shared context".to_string())
            .chain((0..count).map(|i| format!("new {i}")))
            .collect::<Vec<_>>();
        let d = diff(&old_lines.join("\n"), &new_lines.join("\n"));
        assert_eq!(diff_totals(&[d]), (130, 130));
    }

    #[test]
    fn copy_prefixes_rows_verbatim() {
        let rows = build_rows(&[
            DiffHunk::new("a.ts", Some("old".into()), "new"),
            DiffHunk::new("a.ts", Some("p".into()), "q"),
        ]);
        assert_eq!(diff_copy_text(&rows), "a.ts\n- old\n+ new\n⋯\n- p\n+ q");
    }
}
