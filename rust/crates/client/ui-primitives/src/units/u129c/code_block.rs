//! Native markdown code block: diff row parsing, presentation model, and GPUI surface.

use std::{collections::HashMap, time::Duration};

use dsh_ui_prelude::{
    ActiveTheme, FluentBuilder, div,
    gpui::{
        AnyElement, App, ClipboardItem, Context, FontWeight, HighlightStyle, Hsla, Render,
        SharedString, StyledText, Timer, Window, prelude::*, px,
    },
    metrics::radius,
};

/// Fence info strings rendered as unified diffs.
pub fn is_diff_fence_language(lang: Option<&str>) -> bool {
    lang.is_some_and(|lang| matches!(lang.to_ascii_lowercase().as_str(), "diff" | "patch"))
}

/// One unified-diff line, split so the marker column stays out of the tokenized body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffRow {
    pub kind: DiffRowKind,
    pub marker: String,
    pub body: String,
    pub raw: String,
    pub file: isize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffRowKind {
    Add,
    Del,
    Context,
    Hunk,
    Meta,
}

/// Parsed fence rows plus the language each file section names.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiffFence {
    pub rows: Vec<DiffRow>,
    pub languages: HashMap<isize, String>,
}

#[derive(Clone, Copy, Default)]
struct HunkRemainder {
    old: isize,
    new: isize,
}

fn hunk_remainder(raw: &str) -> Option<HunkRemainder> {
    let rest = raw.strip_prefix("@@ -")?;
    let (old_part, rest) = rest.split_once(' ')?;
    let new_part = rest.strip_prefix('+')?.split_once(' ')?.0;
    // `-a,b` names start,count; a missing count means one line.
    let old = {
        let mut pieces = old_part.splitn(2, ',');
        let _start = pieces.next()?.parse::<isize>().ok()?;
        pieces.next().map_or(Ok(1), str::parse::<isize>).ok()?
    };
    let new = {
        let mut pieces = new_part.splitn(2, ',');
        let _start = pieces.next()?.parse::<isize>().ok()?;
        pieces.next().map_or(Ok(1), str::parse::<isize>).ok()?
    };
    Some(HunkRemainder { old, new })
}

fn is_diff_meta(raw: &str) -> bool {
    [
        "diff --git ",
        "index ",
        "old mode ",
        "new mode ",
        "new file mode ",
        "deleted file mode ",
        "similarity index ",
        "dissimilarity index ",
        "rename from ",
        "rename to ",
        "copy from ",
        "copy to ",
        "Binary files ",
        "GIT binary patch",
        "\\ No newline",
    ]
    .iter()
    .any(|prefix| raw.starts_with(prefix))
}

fn unescape_quoted_path(path: &str) -> String {
    if path.len() >= 2 && path.starts_with('"') && path.ends_with('"') {
        let mut out = String::new();
        let mut chars = path[1..path.len() - 1].chars();
        while let Some(char) = chars.next() {
            if char == '\\' {
                if let Some(next) = chars.next() {
                    if next == '"' || next == '\\' {
                        out.push(next);
                    } else {
                        out.push(char);
                        out.push(next);
                    }
                } else {
                    out.push(char);
                }
            } else {
                out.push(char);
            }
        }
        out
    } else {
        path.to_string()
    }
}

fn header_language(raw: &str) -> Option<String> {
    let path = raw.get(4..)?.split('\t').next()?.trim();
    let unquoted = unescape_quoted_path(path);
    if unquoted.is_empty() || unquoted == "/dev/null" {
        return None;
    }
    let stripped = unquoted
        .strip_prefix("a/")
        .or_else(|| unquoted.strip_prefix("b/"))
        .unwrap_or(&unquoted);
    let extension = stripped.rsplit('.').next()?;
    if extension.is_empty() || extension == stripped {
        return None;
    }
    Some(extension.to_ascii_lowercase())
}

fn diff_row(kind: DiffRowKind, marker: &str, body: &str, raw: &str, file: isize) -> DiffRow {
    DiffRow {
        kind,
        marker: marker.into(),
        body: body.into(),
        raw: raw.into(),
        file,
    }
}

/// Split a unified diff into rows without losing a byte.
pub fn parse_diff_fence(code: &str) -> DiffFence {
    let mut rows = Vec::new();
    let mut languages = HashMap::new();
    let mut in_hunk = false;
    let mut remainder: Option<HunkRemainder> = None;
    let mut file = -1isize;
    for raw in code.split('\n') {
        macro_rules! push {
            ($kind:expr, $marker:expr, $body:expr) => {
                rows.push(diff_row($kind, $marker, $body, raw, file))
            };
        }
        if raw.starts_with("diff --git ") {
            in_hunk = false;
            remainder = None;
            push!(DiffRowKind::Meta, "", "");
            continue;
        }
        if raw.starts_with("@@") {
            in_hunk = true;
            remainder = hunk_remainder(raw);
            push!(DiffRowKind::Hunk, "", "");
            continue;
        }
        if !in_hunk && (raw.starts_with("--- ") || raw.starts_with("+++ ")) {
            if raw.starts_with("--- ") {
                file += 1;
            }
            if let Some(language) = header_language(raw) {
                languages.insert(file, language);
            }
            push!(DiffRowKind::Meta, "", "");
            continue;
        }
        if is_diff_meta(raw) {
            push!(DiffRowKind::Meta, "", "");
            continue;
        }
        if raw.starts_with('+') {
            if let Some(remainder) = &mut remainder {
                remainder.new -= 1;
            }
            push!(DiffRowKind::Add, "+", &raw[1..]);
        } else if raw.starts_with('-') {
            if let Some(remainder) = &mut remainder {
                remainder.old -= 1;
            }
            push!(DiffRowKind::Del, "-", &raw[1..]);
        } else if raw.starts_with(' ') {
            if let Some(remainder) = &mut remainder {
                remainder.old -= 1;
                remainder.new -= 1;
            }
            push!(DiffRowKind::Context, " ", &raw[1..]);
        } else {
            push!(DiffRowKind::Context, "", raw);
        }
        if in_hunk && remainder.is_some_and(|remainder| remainder.old <= 0 && remainder.new <= 0) {
            in_hunk = false;
        }
    }
    DiffFence { rows, languages }
}

pub fn is_diff_content(row: &DiffRow) -> bool {
    matches!(
        row.kind,
        DiffRowKind::Add | DiffRowKind::Del | DiffRowKind::Context
    )
}

/// One syntax-highlighted run. The highlighter seam is explicit so the native
/// shiki-compatible tokenizer can integrate without changing the block model.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HighlightSpan {
    pub text: String,
    pub color: Option<String>,
}

/// Syntax highlighting seam. Returning `None` is the TypeScript fallback for an
/// unknown/unloaded grammar: render plain text rather than failing.
pub trait CodeHighlighter {
    fn highlight_lines(&self, code: &str, lang: Option<&str>) -> Option<Vec<Vec<HighlightSpan>>>;
}

/// Plain highlighter used until the workspace's native grammar service is integrated.
pub struct PlainCodeHighlighter;

impl CodeHighlighter for PlainCodeHighlighter {
    fn highlight_lines(&self, _: &str, _: Option<&str>) -> Option<Vec<Vec<HighlightSpan>>> {
        None
    }
}

/// Inputs of the markdown code block.
#[derive(Clone)]
pub struct CodeBlockProps {
    pub code: String,
    pub lang: Option<String>,
    pub diff: Option<bool>,
    pub streaming: bool,
    pub line_numbers: bool,
    pub show_header: bool,
    pub copy_label: String,
    pub copied_label: String,
    pub toolbar_labels: Option<CodeToolbarLabels>,
    pub wrap: Option<bool>,
}

/// Shared toolbar labels. The exact iconography belongs to the toolbar lane;
/// this primitive preserves the labels and state contract.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeToolbarLabels {
    pub wrap: String,
    pub unwrap: String,
    pub language: Option<String>,
}

/// Derived code-block state independent of the render technology.
#[derive(Clone)]
pub struct CodeBlockSnapshot {
    pub trimmed: String,
    pub diff_rows: Option<DiffFence>,
    pub source_lines: Option<Vec<String>>,
    pub line_number_width_ch: Option<usize>,
    pub wrapped: bool,
}

pub fn code_block_snapshot(props: &CodeBlockProps, local_wrapped: bool) -> CodeBlockSnapshot {
    let trimmed = props
        .code
        .strip_suffix('\n')
        .unwrap_or(&props.code)
        .to_string();
    let diff_rows = if props
        .diff
        .unwrap_or_else(|| is_diff_fence_language(props.lang.as_deref()))
    {
        Some(parse_diff_fence(&trimmed))
    } else {
        None
    };
    let source_lines = props
        .line_numbers
        .then(|| trimmed.split('\n').map(str::to_string).collect::<Vec<_>>());
    let line_number_width_ch = source_lines
        .as_ref()
        .map(|lines| lines.len().to_string().len().max(2));
    CodeBlockSnapshot {
        trimmed,
        diff_rows,
        source_lines,
        line_number_width_ch,
        wrapped: props.wrap.unwrap_or(local_wrapped),
    }
}

/// GPUI code block. Copy writes the exact displayed source text (never line
/// numbers or generated chrome) and holds confirmation for one second.
pub struct CodeBlockView {
    props: CodeBlockProps,
    copied: bool,
    local_wrapped: bool,
    copy_generation: u64,
}

impl CodeBlockView {
    pub fn new(props: CodeBlockProps) -> Self {
        Self {
            props,
            copied: false,
            local_wrapped: true,
            copy_generation: 0,
        }
    }

    pub fn copied(&self) -> bool {
        self.copied
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        if self.copied {
            return;
        }
        let snapshot = code_block_snapshot(&self.props, self.local_wrapped);
        cx.write_to_clipboard(ClipboardItem::new_string(snapshot.trimmed));
        self.copied = true;
        self.copy_generation = self.copy_generation.wrapping_add(1);
        let generation = self.copy_generation;
        cx.spawn(async move |view, cx| {
            Timer::after(Duration::from_millis(1000)).await;
            let _ = view.update(cx, |this, cx| {
                if this.copy_generation == generation {
                    this.copied = false;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}

fn styled_plain(text: &str) -> StyledText {
    StyledText::new(SharedString::from(text.to_string()))
        .with_highlights(Vec::<(std::ops::Range<usize>, HighlightStyle)>::new())
}

fn diff_row_color(kind: DiffRowKind, cx: &App) -> (Option<Hsla>, Hsla) {
    let p = cx.theme().palette;
    match kind {
        DiffRowKind::Add => (
            Some(p.alias_file_diff_added_bg.into()),
            p.alias_file_diff_added_marker.into(),
        ),
        DiffRowKind::Del => (
            Some(p.alias_file_diff_deleted_bg.into()),
            p.alias_file_diff_deleted_marker.into(),
        ),
        DiffRowKind::Context => (None, p.alias_label_secondary.into()),
        DiffRowKind::Hunk => (None, p.alias_label_secondary.into()),
        DiffRowKind::Meta => (None, p.alias_label_tertiary.into()),
    }
}

impl Render for CodeBlockView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let typography = cx.theme().typography.clone();
        let snapshot = code_block_snapshot(&self.props, self.local_wrapped);
        let copy_label = if self.copied {
            self.props.copied_label.clone()
        } else {
            self.props.copy_label.clone()
        };
        let mut card = div()
            .relative()
            .my(px(16.0))
            .text_color(p.alias_label_primary)
            .bg(p.alias_markdown_code_block)
            .rounded(px(radius::LG));
        if self.props.show_header {
            card = card.child(
                div()
                    .bg(p.alias_markdown_code_block_banner)
                    .px(px(14.0))
                    .py(px(9.0))
                    .flex()
                    .justify_between()
                    .items_center()
                    .gap(px(12.0))
                    .rounded_t(px(radius::LG))
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .font_family(typography.code_family.clone())
                            .text_size(px(11.0))
                            .line_height(px(18.0))
                            .child(self.props.lang.clone().unwrap_or_default()),
                    )
                    .child(
                        div()
                            .id("code-copy")
                            .flex_none()
                            .cursor_pointer()
                            .text_size(px(11.0))
                            .line_height(px(18.0))
                            .on_click(cx.listener(|this, _, _, cx| this.copy(cx)))
                            .child(copy_label),
                    ),
            );
        }

        let mut lines: Vec<AnyElement> = Vec::new();
        if let Some(diff) = &snapshot.diff_rows {
            for (index, row) in diff.rows.iter().enumerate() {
                if index > 0 {
                    // Rows are block-level in GPUI; source newlines are represented by row layout.
                }
                let (background, marker_color) = diff_row_color(row.kind, cx);
                let mut row_element = div()
                    .w_full()
                    .px(px(16.0))
                    .text_color(marker_color)
                    .font_family(typography.code_family.clone())
                    .text_size(px(typography.code_font_size))
                    .line_height(px((19.0 + typography.code_font_size - 11.0)));
                if let Some(background) = background {
                    row_element = row_element.bg(background);
                }
                let content = if is_diff_content(row) {
                    format!("{}{}", row.marker, row.body)
                } else {
                    row.raw.clone()
                };
                lines.push(row_element.child(styled_plain(&content)).into_any_element());
            }
        } else if let Some(source_lines) = &snapshot.source_lines {
            let width = snapshot.line_number_width_ch.unwrap_or(2);
            for (index, line) in source_lines.iter().enumerate() {
                lines.push(
                    div()
                        .flex()
                        .w_full()
                        .font_family(typography.code_family.clone())
                        .text_size(px(typography.code_font_size))
                        .line_height(px((19.0 + typography.code_font_size - 11.0)))
                        .child(
                            div()
                                .flex_none()
                                .w(px((width * 7) as f32))
                                .mr(px(12.0))
                                .text_color(p.alias_label_tertiary)
                                .child((index + 1).to_string()),
                        )
                        .child(div().min_w_0().child(styled_plain(line)))
                        .into_any_element(),
                );
            }
        } else {
            for line in snapshot.trimmed.split('\n') {
                lines.push(
                    div()
                        .w_full()
                        .font_family(typography.code_family.clone())
                        .text_size(px(typography.code_font_size))
                        .line_height(px((19.0 + typography.code_font_size - 11.0)))
                        .child(styled_plain(line))
                        .into_any_element(),
                );
            }
        }

        card.child(
            div()
                .id("code-content")
                .p(px(if self.props.toolbar_labels.is_some() {
                    6.0
                } else {
                    16.0
                }))
                .when(self.props.toolbar_labels.is_some(), |element| {
                    element.px(px(22.0)).pb(px(20.0))
                })
                .font_family(typography.code_family)
                .text_size(px(typography.code_font_size))
                .bg(p.alias_markdown_code_block)
                .rounded_b(px(radius::LG))
                .overflow_x_scroll()
                .when(snapshot.wrapped, |element| element.whitespace_normal())
                .when(!snapshot.wrapped, |element| element.whitespace_nowrap())
                .children(lines),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diff_rows_keep_hunk_budgets_and_file_headers() {
        let parsed = parse_diff_fence(
            "--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n-old\n+new\n context\n--- a/b.rs\n+++ b/b.rs\n",
        );
        assert_eq!(parsed.rows[0].kind, DiffRowKind::Meta);
        assert_eq!(parsed.rows[2].kind, DiffRowKind::Hunk);
        assert_eq!(parsed.rows[3].kind, DiffRowKind::Del);
        assert_eq!(parsed.rows[4].kind, DiffRowKind::Add);
        assert_eq!(parsed.rows[5].kind, DiffRowKind::Context);
        assert_eq!(parsed.rows[6].kind, DiffRowKind::Meta);
        assert_eq!(parsed.languages.get(&0).map(String::as_str), Some("rs"));
    }

    #[test]
    fn snapshot_trims_one_terminator_and_computes_number_width() {
        let props = CodeBlockProps {
            code: "a\nb\n".into(),
            lang: Some("rust".into()),
            diff: None,
            streaming: false,
            line_numbers: true,
            show_header: true,
            copy_label: "Copy".into(),
            copied_label: "Copied".into(),
            toolbar_labels: None,
            wrap: None,
        };
        let snapshot = code_block_snapshot(&props, true);
        assert_eq!(snapshot.trimmed, "a\nb");
        assert_eq!(snapshot.source_lines.as_ref().map(Vec::len), Some(2));
        assert_eq!(snapshot.line_number_width_ch, Some(2));
        assert!(snapshot.wrapped);
    }

    #[test]
    fn language_detection_is_case_insensitive() {
        assert!(is_diff_fence_language(Some("DIFF")));
        assert!(is_diff_fence_language(Some("patch")));
        assert!(!is_diff_fence_language(Some("rust")));
        assert!(!is_diff_fence_language(None));
    }
}
