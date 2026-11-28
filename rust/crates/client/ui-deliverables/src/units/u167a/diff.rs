//! Numbering, pairing, truncation, syntax-highlight plumbing, and native GPUI
//! rendering shared by hover previews and the Sidebar review.

use std::{ops::Range, rc::Rc};

use crate::units::u167a::foundation::{
    ActiveTheme, Locale,
    gpui::{
        AnyElement, App, Context, HighlightStyle, Render, ScrollHandle, StyledText, Window, div,
        prelude::*, px,
    },
};

use super::{
    locales,
    wire::{ChangesDiff, WorkspaceDiffHunk},
};

pub const MAX_RENDERED_LINES: usize = 5000;
const ROW_HEIGHT: f32 = 22.0;
const NUMBER_WIDTH_EM: f32 = 3.5;
const SIGN_WIDTH_EM: f32 = 1.2;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffRow {
    pub kind: DiffRowKind,
    pub old: Option<i64>,
    pub new: Option<i64>,
    pub text: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffRowKind {
    Add,
    Del,
    Context,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SplitRow {
    pub left: Option<SplitCell>,
    pub right: Option<SplitCell>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SplitCell {
    pub no: i64,
    pub text: String,
    pub kind: DiffRowKind,
}

/// One foreground run supplied by the syntax-highlighter seam.
#[derive(Clone, Debug, PartialEq)]
pub struct HighlightSpan {
    pub text: String,
    pub color: Option<crate::units::u167a::foundation::gpui::Hsla>,
}

/// Cross-lane facade for `ui-primitives`' asynchronous Shiki highlighter.
/// Input is the full source of one diff side; output rows align with that source's
/// newline-separated lines, with the terminal-empty-row compatibility rule applied by callers.
pub type DiffHighlighter = Rc<dyn Fn(&str, &str) -> Option<Vec<Vec<HighlightSpan>>>>;

pub fn hunk_rows(hunk: &WorkspaceDiffHunk) -> Vec<DiffRow> {
    let mut old_no = hunk.old_start;
    let mut new_no = hunk.new_start;
    hunk.lines
        .iter()
        .map(|line| {
            let text = line.chars().skip(1).collect::<String>();
            match line.as_bytes().first().copied().unwrap_or(b' ') {
                b'+' => {
                    let row = DiffRow {
                        kind: DiffRowKind::Add,
                        old: None,
                        new: Some(new_no),
                        text,
                    };
                    new_no += 1;
                    row
                }
                b'-' => {
                    let row = DiffRow {
                        kind: DiffRowKind::Del,
                        old: Some(old_no),
                        new: None,
                        text,
                    };
                    old_no += 1;
                    row
                }
                _ => {
                    let row = DiffRow {
                        kind: DiffRowKind::Context,
                        old: Some(old_no),
                        new: Some(new_no),
                        text,
                    };
                    old_no += 1;
                    new_no += 1;
                    row
                }
            }
        })
        .collect()
}

pub fn split_rows(hunk: &WorkspaceDiffHunk) -> Vec<SplitRow> {
    let mut rows = Vec::new();
    let mut dels = Vec::<SplitCell>::new();
    let mut adds = Vec::<SplitCell>::new();
    fn flush(rows: &mut Vec<SplitRow>, dels: &mut Vec<SplitCell>, adds: &mut Vec<SplitCell>) {
        for at in 0..dels.len().max(adds.len()) {
            rows.push(SplitRow {
                left: dels.get(at).cloned(),
                right: adds.get(at).cloned(),
            });
        }
        dels.clear();
        adds.clear();
    }
    for row in hunk_rows(hunk) {
        match row.kind {
            DiffRowKind::Del => dels.push(SplitCell {
                no: row.old.expect("delete rows carry an old number"),
                text: row.text,
                kind: DiffRowKind::Del,
            }),
            DiffRowKind::Add => adds.push(SplitCell {
                no: row.new.expect("add rows carry a new number"),
                text: row.text,
                kind: DiffRowKind::Add,
            }),
            DiffRowKind::Context => {
                flush(&mut rows, &mut dels, &mut adds);
                rows.push(SplitRow {
                    left: Some(SplitCell {
                        no: row.old.expect("context rows carry an old number"),
                        text: row.text.clone(),
                        kind: DiffRowKind::Context,
                    }),
                    right: Some(SplitCell {
                        no: row.new.expect("context rows carry a new number"),
                        text: row.text,
                        kind: DiffRowKind::Context,
                    }),
                });
            }
        }
    }
    flush(&mut rows, &mut dels, &mut adds);
    rows
}

pub fn rendered_hunks(hunks: &[WorkspaceDiffHunk]) -> (Vec<WorkspaceDiffHunk>, bool) {
    let mut budget = MAX_RENDERED_LINES;
    let mut kept = Vec::new();
    for hunk in hunks {
        if budget == 0 {
            return (kept, true);
        }
        let shortened = hunk.lines.len() > budget;
        kept.push(WorkspaceDiffHunk {
            lines: hunk.lines.iter().take(budget).cloned().collect(),
            ..hunk.clone()
        });
        budget -= budget.min(hunk.lines.len());
        if shortened {
            // The shortened hunk consumes the remainder; later hunks are cut below.
        }
    }
    let truncated = hunks.len() != kept.len()
        || hunks
            .iter()
            .zip(kept.iter())
            .any(|(source, kept)| source.lines.len() != kept.lines.len())
        || hunks.len() > kept.len();
    (kept, truncated)
}

pub fn hunk_header(hunk: &WorkspaceDiffHunk) -> String {
    format!(
        "@@ -{},{} +{},{} @@",
        hunk.old_start, hunk.old_lines, hunk.new_start, hunk.new_lines
    )
}

pub fn split_row_kind(row: &SplitRow) -> DiffRowKind {
    if row
        .left
        .as_ref()
        .is_some_and(|cell| cell.kind == DiffRowKind::Del)
    {
        DiffRowKind::Del
    } else if row
        .right
        .as_ref()
        .is_some_and(|cell| cell.kind == DiffRowKind::Add)
    {
        DiffRowKind::Add
    } else {
        DiffRowKind::Context
    }
}

#[derive(Clone, Debug, Default)]
pub struct HunkHighlights {
    pub old: Option<Vec<(i64, Vec<HighlightSpan>)>>,
    pub new: Option<Vec<(i64, Vec<HighlightSpan>)>>,
}

fn highlighted_side(
    rows: &[DiffRow],
    old_side: bool,
    highlighter: &DiffHighlighter,
    language: &str,
) -> Option<Vec<(i64, Vec<HighlightSpan>)>> {
    let source = rows
        .iter()
        .filter_map(|row| {
            let no = if old_side { row.old } else { row.new };
            no.map(|no| (no, row.text.clone()))
        })
        .collect::<Vec<_>>();
    if source.is_empty() {
        return Some(Vec::new());
    }
    let joined = source
        .iter()
        .map(|(_, text)| text.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    let highlighted = highlighter(language, &joined)?;
    Some(
        source
            .into_iter()
            .enumerate()
            .map(|(at, (no, _))| {
                // Shiki omits one terminal empty token row; retain an aligned empty run.
                (no, highlighted.get(at).cloned().unwrap_or_default())
            })
            .collect(),
    )
}

pub fn hunk_highlights(
    hunk: &WorkspaceDiffHunk,
    language: &str,
    highlighter: &DiffHighlighter,
) -> HunkHighlights {
    let rows = hunk_rows(hunk);
    HunkHighlights {
        old: highlighted_side(&rows, true, highlighter, language),
        new: highlighted_side(&rows, false, highlighter, language),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum ChangesDiffState {
    Diff(ChangesDiff),
    Missing,
    Error,
    Loading,
}

pub type Retry = Rc<dyn Fn(&mut Window, &mut App)>;

/// Shared native comparison view. Its parent owns loading and supplies a new
/// state snapshot; layout choices match `FileDiff.tsx` exactly.
pub struct FileDiffView {
    pub state: Option<ChangesDiffState>,
    pub split: bool,
    pub wrap: bool,
    pub retry: Retry,
    pub locale: Locale,
    pub highlighter: Option<DiffHighlighter>,
    left_scroll: ScrollHandle,
    right_scroll: ScrollHandle,
    unified_scroll: ScrollHandle,
}

impl FileDiffView {
    pub fn new(
        state: Option<ChangesDiffState>,
        split: bool,
        wrap: bool,
        retry: Retry,
        locale: Locale,
        highlighter: Option<DiffHighlighter>,
    ) -> Self {
        Self {
            state,
            split,
            wrap,
            retry,
            locale,
            highlighter,
            left_scroll: ScrollHandle::new(),
            right_scroll: ScrollHandle::new(),
            unified_scroll: ScrollHandle::new(),
        }
    }

    pub fn set_state(&mut self, state: Option<ChangesDiffState>, cx: &mut Context<Self>) {
        self.state = state;
        cx.notify();
    }

    pub fn set_layout(&mut self, split: bool, wrap: bool, cx: &mut Context<Self>) {
        self.split = split;
        self.wrap = wrap;
        cx.notify();
    }

    fn status(&self, text: String, error: bool, cx: &App) -> AnyElement {
        let p = cx.theme().palette;
        let mut row = div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .p(px(16.0))
            .text_size(px(13.0))
            .text_color(if error {
                p.alias_state_error_primary
            } else {
                p.alias_label_secondary
            })
            .child(text);
        if error {
            let retry = self.retry.clone();
            row = row.child(
                div()
                    .id("diff-retry")
                    .px(px(10.0))
                    .py(px(3.0))
                    .rounded(px(8.0))
                    .bg(p.alias_interactive_bg_hover)
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.alias_interactive_bg_active))
                    .child(locales::message(self.locale, "presented.retry").to_owned())
                    .on_click(move |_, window, cx| retry(window, cx)),
            );
        }
        row.into_any_element()
    }
}

fn spans_for(
    highlights: Option<&Vec<(i64, Vec<HighlightSpan>)>>,
    no: i64,
) -> Option<&[HighlightSpan]> {
    highlights?
        .iter()
        .find_map(|(line, spans)| (*line == no).then_some(spans.as_slice()))
}

fn diff_text(
    text: &str,
    spans: Option<&[HighlightSpan]>,
    default_color: crate::units::u167a::foundation::gpui::Hsla,
) -> AnyElement {
    let Some(spans) = spans else {
        return div()
            .pr(px(16.0))
            .text_color(default_color)
            .child(text.to_owned())
            .into_any_element();
    };
    let mut full = String::new();
    let mut highlights = Vec::<(Range<usize>, HighlightStyle)>::new();
    for span in spans {
        let start = full.len();
        full.push_str(&span.text);
        if let Some(color) = span.color {
            highlights.push((
                start..full.len(),
                HighlightStyle {
                    color: Some(color),
                    ..Default::default()
                },
            ));
        }
    }
    if full.is_empty() {
        full = text.to_owned();
    }
    // The highlighter owns segment text; the host text style supplies family, size and whitespace.
    let style = crate::units::u167a::foundation::gpui::TextStyle {
        color: default_color,
        ..Default::default()
    };
    div()
        .pr(px(16.0))
        .child(StyledText::new(full).with_default_highlights(&style, highlights))
        .into_any_element()
}

fn row_colors(
    kind: DiffRowKind,
    cx: &App,
) -> (
    crate::units::u167a::foundation::gpui::Rgba,
    crate::units::u167a::foundation::gpui::Rgba,
    crate::units::u167a::foundation::gpui::Rgba,
) {
    let p = cx.theme().palette;
    match kind {
        DiffRowKind::Add => (
            p.alias_file_diff_added_bg,
            p.alias_file_diff_added_gutter,
            p.alias_file_diff_added_marker,
        ),
        DiffRowKind::Del => (
            p.alias_file_diff_deleted_bg,
            p.alias_file_diff_deleted_gutter,
            p.alias_file_diff_deleted_marker,
        ),
        DiffRowKind::Context => (
            gpui_transparent(),
            gpui_transparent(),
            p.alias_label_tertiary,
        ),
    }
}

fn gpui_transparent() -> crate::units::u167a::foundation::gpui::Rgba {
    crate::units::u167a::foundation::gpui::Rgba {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    }
}

fn number_cell(
    no: Option<i64>,
    width: f32,
    gutter: crate::units::u167a::foundation::gpui::Rgba,
    color: crate::units::u167a::foundation::gpui::Rgba,
    marker: bool,
) -> impl IntoElement {
    let mut cell = div()
        .flex_none()
        .w(px(width))
        .pr(px(8.0))
        .text_right()
        .text_color(color)
        .child(no.map_or_else(String::new, |no| no.to_string()));
    if marker {
        cell = cell.bg(gutter).border_l(px(3.0)).border_color(color);
    } else if gutter.a > 0.0 {
        cell = cell.bg(gutter);
    }
    cell
}

fn empty_fill(cx: &App) -> crate::units::u167a::foundation::gpui::Rgba {
    let mut color = cx.theme().palette.alias_interactive_bg_hover;
    color.a *= 0.5;
    color
}

impl Render for FileDiffView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        let ty = theme.typography.clone();
        let locale = self.locale;
        let t = |key: &str| locales::message(locale, key).to_owned();
        let root = div()
            .flex()
            .flex_col()
            .w_full()
            .min_h_0()
            .font_family(ty.code_family.clone())
            .text_size(px(ty.code_font_size))
            .text_color(p.alias_label_primary);
        let state = self.state.clone();
        let Some(state) = state else {
            return root.child(self.status(t("diff.loading"), false, cx));
        };
        match state {
            ChangesDiffState::Loading => root.child(self.status(t("diff.loading"), false, cx)),
            ChangesDiffState::Missing => root.child(self.status(t("diff.missing"), false, cx)),
            ChangesDiffState::Error => root.child(self.status(t("diff.error"), true, cx)),
            ChangesDiffState::Diff(ChangesDiff::Binary { .. }) => {
                root.child(self.status(t("diff.binary"), false, cx))
            }
            ChangesDiffState::Diff(ChangesDiff::Oversized { .. }) => {
                root.child(self.status(t("diff.oversized"), false, cx))
            }
            ChangesDiffState::Diff(ChangesDiff::Text {
                before,
                after,
                hunks,
                coarse,
                path,
                ..
            }) => {
                let has_additions = hunks
                    .iter()
                    .any(|h| h.lines.iter().any(|l| l.starts_with('+')));
                let has_deletions = hunks
                    .iter()
                    .any(|h| h.lines.iter().any(|l| l.starts_with('-')));
                let one_sided = has_additions != has_deletions;
                let split = self.split && !one_sided;
                let note = if !before {
                    Some("diff.created")
                } else if !after {
                    Some("diff.deleted")
                } else if hunks.is_empty() {
                    Some("diff.unchanged")
                } else {
                    None
                };
                let (hunks, truncated) = rendered_hunks(&hunks);
                let highlights = self.highlighter.as_ref().map(|highlighter| {
                    hunks
                        .iter()
                        .map(|hunk| hunk_highlights(hunk, &path, highlighter))
                        .collect::<Vec<_>>()
                });
                let line_height = ROW_HEIGHT + (ty.code_font_size - 11.0);
                let number_width = ty.code_font_size * NUMBER_WIDTH_EM;
                let mut body = div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .pt(px(8.0))
                    .pb(px(16.0))
                    .line_height(px(line_height));
                if let Some(note) = note {
                    body = body.child(
                        div()
                            .px(px(16.0))
                            .pt(px(4.0))
                            .pb(px(8.0))
                            .font_family(ty.text_family.clone())
                            .text_size(px(12.0))
                            .line_height(px(13.0))
                            .text_color(p.alias_label_tertiary)
                            .child(t(note)),
                    );
                }
                if coarse {
                    body = body.child(
                        div()
                            .px(px(16.0))
                            .pt(px(4.0))
                            .pb(px(8.0))
                            .font_family(ty.text_family.clone())
                            .text_size(px(12.0))
                            .line_height(px(13.0))
                            .text_color(p.alias_label_tertiary)
                            .child(t("diff.coarse")),
                    );
                }
                if truncated {
                    body = body.child(
                        div()
                            .px(px(16.0))
                            .pt(px(4.0))
                            .pb(px(8.0))
                            .font_family(ty.text_family.clone())
                            .text_size(px(12.0))
                            .line_height(px(13.0))
                            .text_color(p.alias_label_tertiary)
                            .child(locales::tr(
                                locale,
                                "diff.truncated",
                                &[("count", MAX_RENDERED_LINES.to_string())],
                            )),
                    );
                }

                let default_context = p.alias_label_secondary.into();
                let make_unified =
                    |hunks: &[WorkspaceDiffHunk], highlights: Option<&Vec<HunkHighlights>>| {
                        let mut out = div().flex().flex_col().min_w_full();
                        for (position, hunk) in hunks.iter().enumerate() {
                            let mut section = div().flex().flex_col().mb(px(8.0));
                            section = section.child(
                                div()
                                    .px(px(16.0))
                                    .py(px(4.0))
                                    .whitespace_nowrap()
                                    .text_color(p.alias_label_tertiary)
                                    .child(hunk_header(hunk)),
                            );
                            for row in hunk_rows(hunk) {
                                let (bg, gutter, marker) = row_colors(row.kind, cx);
                                let spans = match row.kind {
                                    DiffRowKind::Add => row.new.and_then(|no| {
                                        spans_for(
                                            highlights.and_then(|h| h[position].new.as_ref()),
                                            no,
                                        )
                                    }),
                                    _ => row.old.and_then(|no| {
                                        spans_for(
                                            highlights.and_then(|h| h[position].old.as_ref()),
                                            no,
                                        )
                                    }),
                                };
                                section = section.child(
                                    div()
                                        .flex()
                                        .min_h(px(line_height))
                                        .whitespace_nowrap()
                                        .bg(bg)
                                        .child(number_cell(
                                            row.old,
                                            number_width,
                                            if row.kind == DiffRowKind::Del {
                                                gutter
                                            } else {
                                                gpui_transparent()
                                            },
                                            if row.kind == DiffRowKind::Del {
                                                marker
                                            } else {
                                                p.alias_label_tertiary
                                            },
                                            row.kind == DiffRowKind::Del,
                                        ))
                                        .child(number_cell(
                                            row.new,
                                            number_width,
                                            if row.kind == DiffRowKind::Add {
                                                gutter
                                            } else {
                                                gpui_transparent()
                                            },
                                            if row.kind == DiffRowKind::Add {
                                                marker
                                            } else {
                                                p.alias_label_tertiary
                                            },
                                            row.kind == DiffRowKind::Add,
                                        ))
                                        .child(
                                            div()
                                                .flex_none()
                                                .w(px(ty.code_font_size * SIGN_WIDTH_EM))
                                                .text_center()
                                                .text_color(if row.kind == DiffRowKind::Context {
                                                    p.alias_label_tertiary
                                                } else {
                                                    marker
                                                })
                                                .child(match row.kind {
                                                    DiffRowKind::Add => "+",
                                                    DiffRowKind::Del => "-",
                                                    DiffRowKind::Context => " ",
                                                }),
                                        )
                                        .child(diff_text(
                                            &row.text,
                                            spans,
                                            if row.kind == DiffRowKind::Context {
                                                default_context
                                            } else {
                                                p.alias_label_primary.into()
                                            },
                                        )),
                                );
                            }
                            out = out.child(section);
                        }
                        out
                    };

                if split && !self.wrap {
                    // Keep both columns synchronized on both axes. The latest moved side wins;
                    // GPUI clamps out-of-range writes just as the browser did.
                    if self.left_scroll.offset() != self.right_scroll.offset() {
                        let left = self.left_scroll.offset();
                        let right = self.right_scroll.offset();
                        if left.y <= right.y {
                            self.right_scroll.set_offset(left);
                        } else {
                            self.left_scroll.set_offset(right);
                        }
                    }
                    let mut columns = div().grid().grid_cols(2).flex_1().min_h_0();
                    for side in 0..2 {
                        let mut column_content = div().flex().flex_col().min_w_full();
                        for (position, hunk) in hunks.iter().enumerate() {
                            column_content = column_content.child(
                                div()
                                    .px(px(16.0))
                                    .py(px(4.0))
                                    .whitespace_nowrap()
                                    .text_color(p.alias_label_tertiary)
                                    .child(hunk_header(hunk)),
                            );
                            for row in split_rows(hunk) {
                                let kind = split_row_kind(&row);
                                let cell = if side == 0 { row.left } else { row.right };
                                let (bg, gutter, marker) = cell.as_ref().map_or(
                                    (empty_fill(cx), gpui_transparent(), p.alias_label_tertiary),
                                    |cell| row_colors(cell.kind, cx),
                                );
                                let spans = cell.as_ref().and_then(|cell| {
                                    let side_highlights = if side == 0 {
                                        highlights.as_ref().and_then(|h| h[position].old.as_ref())
                                    } else {
                                        highlights.as_ref().and_then(|h| h[position].new.as_ref())
                                    };
                                    spans_for(side_highlights, cell.no)
                                });
                                let text_color = if cell
                                    .as_ref()
                                    .is_some_and(|c| c.kind == DiffRowKind::Context)
                                {
                                    default_context
                                } else {
                                    p.alias_label_primary.into()
                                };
                                let _ = kind;
                                column_content = column_content.child(
                                    div()
                                        .flex()
                                        .min_w_full()
                                        .min_h(px(line_height))
                                        .whitespace_nowrap()
                                        .bg(bg)
                                        .child(number_cell(
                                            cell.as_ref().map(|c| c.no),
                                            number_width,
                                            gutter,
                                            if bg.a > 0.0 {
                                                marker
                                            } else {
                                                p.alias_label_tertiary
                                            },
                                            cell.as_ref()
                                                .is_some_and(|c| c.kind != DiffRowKind::Context),
                                        ))
                                        .child(diff_text(
                                            cell.as_ref().map_or("", |c| c.text.as_str()),
                                            spans,
                                            text_color,
                                        )),
                                );
                            }
                        }
                        let handle = if side == 0 {
                            &self.left_scroll
                        } else {
                            &self.right_scroll
                        };
                        let mut column = div()
                            .id(if side == 0 { "diff-left" } else { "diff-right" })
                            .size_full()
                            .overflow_x_scroll()
                            .overflow_y_scroll()
                            .track_scroll(handle)
                            .child(column_content);
                        if side == 1 {
                            column = column.border_l(px(0.5)).border_color(p.alias_border_l3);
                        }
                        columns = columns.child(column);
                    }
                    body = body.child(columns);
                } else if split {
                    let mut split_body = div().flex().flex_col().min_w_0();
                    for (position, hunk) in hunks.iter().enumerate() {
                        let mut section = div().flex().flex_col().mb(px(8.0));
                        section = section.child(
                            div()
                                .px(px(16.0))
                                .py(px(4.0))
                                .whitespace_nowrap()
                                .text_color(p.alias_label_tertiary)
                                .child(hunk_header(hunk)),
                        );
                        for row in split_rows(hunk) {
                            let mut line = div().grid().grid_cols(2).min_h(px(line_height));
                            for cell in [row.left, row.right] {
                                let kind = cell.as_ref().map_or(DiffRowKind::Context, |c| c.kind);
                                let (bg, gutter, marker) = if cell.is_some() {
                                    row_colors(kind, cx)
                                } else {
                                    (empty_fill(cx), gpui_transparent(), p.alias_label_tertiary)
                                };
                                let spans = cell.as_ref().and_then(|cell| {
                                    let map = if kind == DiffRowKind::Add {
                                        highlights.as_ref().and_then(|h| h[position].new.as_ref())
                                    } else {
                                        highlights.as_ref().and_then(|h| h[position].old.as_ref())
                                    };
                                    spans_for(map, cell.no)
                                });
                                line = line.child(
                                    div()
                                        .flex()
                                        .min_w_0()
                                        .bg(bg)
                                        .child(number_cell(
                                            cell.as_ref().map(|c| c.no),
                                            number_width,
                                            gutter,
                                            if cell
                                                .as_ref()
                                                .is_some_and(|c| c.kind != DiffRowKind::Context)
                                            {
                                                marker
                                            } else {
                                                p.alias_label_tertiary
                                            },
                                            cell.as_ref()
                                                .is_some_and(|c| c.kind != DiffRowKind::Context),
                                        ))
                                        .child(diff_text(
                                            cell.as_ref().map_or("", |c| c.text.as_str()),
                                            spans,
                                            if kind == DiffRowKind::Context {
                                                default_context
                                            } else {
                                                p.alias_label_primary.into()
                                            },
                                        )),
                                );
                            }
                            section = section.child(line);
                        }
                        split_body = split_body.child(section);
                    }
                    body = body.child(
                        div()
                            .id("diff-unified-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .track_scroll(&self.unified_scroll)
                            .child(split_body),
                    );
                } else {
                    body = body.child(
                        div()
                            .id("diff-unified-scroll")
                            .flex_1()
                            .min_h_0()
                            .overflow_y_scroll()
                            .when(!self.wrap, |d| d.overflow_x_scroll())
                            .track_scroll(&self.unified_scroll)
                            .child(make_unified(&hunks, highlights.as_ref())),
                    );
                }
                if self.wrap {
                    body = body.whitespace_normal();
                } else {
                    body = body.whitespace_nowrap();
                }
                root.child(body)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hunk(lines: &[&str]) -> WorkspaceDiffHunk {
        WorkspaceDiffHunk {
            old_start: 10,
            old_lines: 3,
            new_start: 12,
            new_lines: 4,
            lines: lines.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    #[test]
    fn rows_are_numbered_like_the_oracle() {
        let rows = hunk_rows(&hunk(&[" context", "-old", "+new"]));
        assert_eq!(
            rows.iter()
                .map(|r| (r.kind, r.old, r.new))
                .collect::<Vec<_>>(),
            [
                (DiffRowKind::Context, Some(10), Some(12)),
                (DiffRowKind::Del, Some(11), None),
                (DiffRowKind::Add, None, Some(13)),
            ]
        );
    }

    #[test]
    fn split_rows_pair_delete_add_runs() {
        let rows = split_rows(&hunk(&["-a", "-b", "+x", " ctx", "+y"]));
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].left.as_ref().unwrap().text, "a");
        assert_eq!(rows[0].right.as_ref().unwrap().text, "x");
        assert!(rows[1].right.is_none());
        assert!(rows[2].left.is_some() && rows[2].right.is_some());
        assert!(rows[3].left.is_none());
    }

    #[test]
    fn rendered_hunks_cut_at_global_budget() {
        let lots = vec![" x".to_owned(); MAX_RENDERED_LINES + 1];
        let (kept, truncated) = rendered_hunks(&[WorkspaceDiffHunk {
            old_start: 0,
            old_lines: 0,
            new_start: 0,
            new_lines: 0,
            lines: lots,
        }]);
        assert!(truncated);
        assert_eq!(kept[0].lines.len(), MAX_RENDERED_LINES);
    }
}
