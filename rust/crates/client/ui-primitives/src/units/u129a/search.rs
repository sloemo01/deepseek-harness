//! Grouped search-result card from `SearchBlock.tsx` and `SearchBlock.module.css`.

use std::{collections::BTreeSet, sync::Arc, time::Duration};

use dsh_ui_prelude::{
    ActiveTheme, div,
    gpui::{
        AnyElement, ClipboardItem, Context, FontWeight, IntoElement, Render, Timer, Window,
        prelude::*,
    },
    metrics::radius,
    px,
};

use super::geometry::{COPY_FEEDBACK_MS, head_tail_cap};

/// Result rows shown before the height cap collapses the middle.
pub const DEFAULT_SEARCH_MAX_LINES: usize = 16;

type Summary2 = Arc<dyn Fn(usize, usize, bool) -> String + Send + Sync>;
type MatchesSummary = Arc<dyn Fn(usize, usize, usize, bool) -> String + Send + Sync>;
type CountText = Arc<dyn Fn(usize) -> String + Send + Sync>;

/// Localized chrome for [`SearchBlockView`]. Callback shapes mirror the TypeScript labels.
#[derive(Clone)]
pub struct SearchBlockLabels {
    pub paths_summary: Summary2,
    pub matches_summary: MatchesSummary,
    pub copy: Arc<str>,
    pub copied: Arc<str>,
    pub no_results: Arc<str>,
    pub collapse_aria: Arc<str>,
    pub expand_aria: CountText,
    pub collapse: Arc<str>,
    pub expand: CountText,
}

impl SearchBlockLabels {
    pub fn new(
        paths_summary: Summary2,
        matches_summary: MatchesSummary,
        copy: impl Into<Arc<str>>,
        copied: impl Into<Arc<str>>,
        no_results: impl Into<Arc<str>>,
        collapse_aria: impl Into<Arc<str>>,
        expand_aria: CountText,
        collapse: impl Into<Arc<str>>,
        expand: CountText,
    ) -> Self {
        Self {
            paths_summary,
            matches_summary,
            copy: copy.into(),
            copied: copied.into(),
            no_results: no_results.into(),
            collapse_aria: collapse_aria.into(),
            collapse: collapse.into(),
            expand_aria,
            expand,
        }
    }

    /// English fixture labels used by native smoke tests and fallback hosts.
    pub fn english() -> Self {
        Self::new(
            Arc::new(|shown, total, truncated| {
                if truncated {
                    format!("{shown} / {total} paths")
                } else {
                    format!("{shown} paths")
                }
            }),
            Arc::new(|shown, total, files, truncated| {
                if truncated {
                    format!("{shown} / {total} matches · {files} files")
                } else {
                    format!("{shown} matches · {files} files")
                }
            }),
            "Copy",
            "Copied",
            "No results",
            "Collapse search results",
            Arc::new(|hidden| format!("Expand {hidden} hidden rows")),
            "Collapse",
            Arc::new(|hidden| format!("Expand {hidden} rows")),
        )
    }
}

/// One matched line inside a file group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchBlockLineMatch {
    /// 1-based line number of the match within its file.
    pub line_number: usize,
    /// The matched line text, as the tool surfaced it.
    pub line: String,
}

/// One file's grouped matches, in first-seen file order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchFileGroup {
    pub path: String,
    pub matches: Vec<SearchBlockLineMatch>,
}

/// The two discriminated tool-result shapes carried by one card.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchBlockData {
    Matches { files: Vec<SearchFileGroup> },
    Paths { paths: Vec<String> },
}

impl SearchBlockData {
    pub fn kind(&self) -> SearchBlockKind {
        match self {
            Self::Matches { .. } => SearchBlockKind::Matches,
            Self::Paths { .. } => SearchBlockKind::Paths,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchBlockKind {
    Matches,
    Paths,
}

/// One flattened render row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SearchRow {
    File {
        path: String,
        count: usize,
        index: usize,
        collapsed: bool,
    },
    Match {
        line_number: usize,
        line: String,
        key: String,
        file_index: usize,
    },
    Path {
        path: String,
    },
}

impl SearchRow {
    /// Stable row identity matching the React key ladder.
    pub fn key(&self) -> String {
        match self {
            Self::Match { key, .. } => format!("match:{key}"),
            Self::File { index, .. } => format!("file:{index}"),
            Self::Path { path } => format!("path:{path}"),
        }
    }
}

/// Row slices produced by the height cap. Concatenating head, expansion control,
/// optional restored tail header, and tail reproduces the visible DOM structure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchRowsProjection {
    pub head: Vec<SearchRow>,
    pub tail_header: Option<SearchRow>,
    pub tail: Vec<SearchRow>,
    pub hidden: isize,
    pub capped: bool,
}

/// A completed search result with its viewing state. Data replacement is explicit;
/// expansion and per-file collapse are view state exactly as in the React component.
pub struct SearchBlockView {
    pub data: SearchBlockData,
    pub labels: SearchBlockLabels,
    pub truncated: bool,
    pub total: usize,
    pub max_lines: usize,
    expanded: bool,
    collapsed: BTreeSet<usize>,
    copied: bool,
    copy_pending: bool,
    copy_epoch: u64,
}

impl SearchBlockView {
    pub fn new(
        data: SearchBlockData,
        labels: SearchBlockLabels,
        truncated: bool,
        total: usize,
    ) -> Self {
        Self {
            data,
            labels,
            truncated,
            total,
            max_lines: DEFAULT_SEARCH_MAX_LINES,
            expanded: false,
            collapsed: BTreeSet::new(),
            copied: false,
            copy_pending: false,
            copy_epoch: 0,
        }
    }

    pub fn matches(
        files: Vec<SearchFileGroup>,
        labels: SearchBlockLabels,
        truncated: bool,
        total: usize,
    ) -> Self {
        Self::new(SearchBlockData::Matches { files }, labels, truncated, total)
    }

    pub fn paths(
        paths: Vec<String>,
        labels: SearchBlockLabels,
        truncated: bool,
        total: usize,
    ) -> Self {
        Self::new(SearchBlockData::Paths { paths }, labels, truncated, total)
    }

    pub fn set_max_lines(&mut self, max_lines: usize) {
        self.max_lines = max_lines;
    }

    pub fn expanded(&self) -> bool {
        self.expanded
    }

    pub fn toggle_expanded(&mut self) {
        self.expanded = !self.expanded;
    }

    pub fn toggle_file(&mut self, index: usize) {
        if !self.collapsed.remove(&index) {
            self.collapsed.insert(index);
        }
    }

    pub fn copied(&self) -> bool {
        self.copied
    }

    /// The plain-text clipboard form: the complete structured result regardless
    /// of height cap or collapsed groups.
    pub fn copy_text(&self) -> String {
        match &self.data {
            SearchBlockData::Paths { paths } => paths.join("\n"),
            SearchBlockData::Matches { files } => files
                .iter()
                .map(|file| {
                    std::iter::once(file.path.clone())
                        .chain(
                            file.matches
                                .iter()
                                .map(|m| format!("{}: {}", m.line_number, m.line)),
                        )
                        .collect::<Vec<_>>()
                        .join("\n")
                })
                .collect::<Vec<_>>()
                .join("\n\n"),
        }
    }

    /// Number of retained results the card holds (matches across files, or paths).
    pub fn shown_count(&self) -> usize {
        match &self.data {
            SearchBlockData::Paths { paths } => paths.len(),
            SearchBlockData::Matches { files } => files.iter().map(|file| file.matches.len()).sum(),
        }
    }

    /// Banner summary, including the pre-cap total when the tool result was capped.
    pub fn summary_text(&self) -> String {
        let shown = self.shown_count();
        match &self.data {
            SearchBlockData::Paths { .. } => {
                (self.labels.paths_summary)(shown, self.total, self.truncated)
            }
            SearchBlockData::Matches { files } => {
                (self.labels.matches_summary)(shown, self.total, files.len(), self.truncated)
            }
        }
    }

    /// Flatten the discriminated shape, dropping collapsed file groups' match rows.
    pub fn rows(&self) -> Vec<SearchRow> {
        match &self.data {
            SearchBlockData::Paths { paths } => paths
                .iter()
                .map(|path| SearchRow::Path { path: path.clone() })
                .collect(),
            SearchBlockData::Matches { files } => {
                let mut rows = Vec::new();
                for (index, file) in files.iter().enumerate() {
                    let collapsed = self.collapsed.contains(&index);
                    rows.push(SearchRow::File {
                        path: file.path.clone(),
                        count: file.matches.len(),
                        index,
                        collapsed,
                    });
                    if collapsed {
                        continue;
                    }
                    rows.extend(file.matches.iter().map(|line| SearchRow::Match {
                        line_number: line.line_number,
                        line: line.line.clone(),
                        key: format!("{}:{}", index, line.line_number),
                        file_index: index,
                    }));
                }
                rows
            }
        }
    }

    /// Apply the height cap and restore the tail file header exactly as the web card does.
    pub fn projection(&self) -> SearchRowsProjection {
        let rows = self.rows();
        let cap = head_tail_cap(rows.len(), self.max_lines, self.expanded);
        let (head_len, tail_len) = (cap.head_lines, cap.tail_lines);
        let head = if cap.capped {
            rows.iter().take(head_len).cloned().collect::<Vec<_>>()
        } else {
            rows.clone()
        };
        let natural_tail = if cap.capped {
            rows.iter()
                .skip(rows.len().saturating_sub(tail_len))
                .cloned()
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let tail_lead = natural_tail.first();
        let lead_file_index = match tail_lead {
            Some(SearchRow::Match { file_index, .. }) => Some(*file_index),
            _ => None,
        };
        let tail_header = lead_file_index.and_then(|file_index| {
            let head_has_header = head
                .iter()
                .any(|row| matches!(row, SearchRow::File { index, .. } if *index == file_index));
            (!head_has_header)
                .then(|| {
                    rows.iter().find(|row| {
                    matches!(row, SearchRow::File { index, .. } if *index == file_index)
                }).cloned()
                })
                .flatten()
        });
        let tail = if tail_header.is_some() {
            natural_tail.into_iter().skip(1).collect()
        } else {
            natural_tail
        };
        SearchRowsProjection {
            head,
            tail_header,
            tail,
            hidden: cap.hidden,
            capped: cap.capped,
        }
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        if self.copied || self.copy_pending {
            return;
        }
        self.copy_pending = true;
        cx.write_to_clipboard(ClipboardItem::new_string(self.copy_text()));
        self.copy_pending = false;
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

    fn row_element(&self, row: &SearchRow, cx: &mut Context<Self>) -> AnyElement {
        let p = cx.theme().palette;
        match row {
            SearchRow::Path { path } => div()
                .min_h(px(22.0))
                .pl(px(14.0))
                .whitespace_nowrap()
                .child(path.clone())
                .into_any_element(),
            SearchRow::Match {
                line_number, line, ..
            } => div()
                .flex()
                .min_h(px(22.0))
                .pl(px(14.0))
                .whitespace_nowrap()
                .child(
                    div()
                        .flex_none()
                        .text_color(p.alias_label_tertiary)
                        .child(format!("{line_number}: ")),
                )
                .child(line.clone())
                .into_any_element(),
            SearchRow::File {
                path, count, index, ..
            } => {
                let index = *index;
                div()
                    .id(("search-file", index))
                    .flex()
                    .items_baseline()
                    .gap(px(8.0))
                    .w_full()
                    .min_h(px(22.0))
                    .px(px(14.0))
                    .cursor_pointer()
                    .child(
                        div()
                            .min_w_0()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(p.alias_label_primary)
                            .whitespace_nowrap()
                            .child(path.clone()),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_color(p.alias_label_tertiary)
                            .child(count.to_string()),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle_file(index);
                        cx.notify();
                    }))
                    .into_any_element()
            }
        }
    }
}

impl Render for SearchBlockView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let code_family = cx.theme().typography.code_family.clone();
        let projection = self.projection();
        let empty = projection.head.is_empty()
            && projection.tail.is_empty()
            && projection.tail_header.is_none();
        let copied = self.copied;
        let labels = self.labels.clone();
        let summary = self.summary_text();
        let code_size = cx.theme().typography.code_font_size;
        // `--dsw-font-markdown-code-block`: size / calc(19px + code-size-delta),
        // with the delta measured from the 11px default.
        let code_line_height = 19.0 + code_size - 11.0;
        let mut rows = Vec::new();
        for row in &projection.head {
            rows.push(self.row_element(row, cx));
        }
        if projection.hidden > 0 {
            let expanded = self.expanded;
            let text = if expanded {
                labels.collapse.to_string()
            } else {
                (labels.expand)(projection.hidden as usize)
            };
            rows.push(
                div()
                    .id("search-expand")
                    .w_full()
                    .px(px(14.0))
                    .cursor_pointer()
                    .text_color(p.alias_label_tertiary)
                    .hover(move |style| style.text_color(p.alias_label_secondary))
                    .child(text)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toggle_expanded();
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        if let Some(row) = &projection.tail_header {
            rows.push(self.row_element(row, cx));
        }
        for row in &projection.tail {
            rows.push(self.row_element(row, cx));
        }

        let mut body = div()
            .id("search-body")
            .pt(px(8.0))
            .pr(px(14.0))
            .pb(px(12.0))
            .font_family(code_family.clone())
            .text_size(px(code_size))
            .line_height(px(code_line_height))
            .overflow_x_scroll()
            .children(rows);
        if empty {
            body = div()
                .id("search-body")
                .px(px(14.0))
                .py(px(12.0))
                .font_family(code_family.clone())
                .text_size(px(code_size))
                .line_height(px(code_line_height))
                .text_color(p.alias_label_tertiary)
                .child(labels.no_results.to_string());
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
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(13.0))
                            .line_height(px(20.0))
                            .text_color(p.alias_label_secondary)
                            .child(summary),
                    )
                    .when(!empty, |header| {
                        header.child(
                            div()
                                .id("search-copy")
                                .flex_none()
                                .cursor_pointer()
                                .text_size(px(13.0))
                                .line_height(px(20.0))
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
            .child(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn matches() -> Vec<SearchFileGroup> {
        vec![
            SearchFileGroup {
                path: "a.rs".into(),
                matches: (1..=10)
                    .map(|line_number| SearchBlockLineMatch {
                        line_number,
                        line: format!("a{line_number}"),
                    })
                    .collect(),
            },
            SearchFileGroup {
                path: "b.rs".into(),
                matches: (1..=10)
                    .map(|line_number| SearchBlockLineMatch {
                        line_number,
                        line: format!("b{line_number}"),
                    })
                    .collect(),
            },
        ]
    }

    fn view() -> SearchBlockView {
        SearchBlockView::matches(matches(), SearchBlockLabels::english(), true, 25)
    }

    #[test]
    fn copy_text_contains_uncapped_structure_and_collapsed_groups() {
        let mut view = SearchBlockView::matches(
            vec![SearchFileGroup {
                path: "a.rs".into(),
                matches: vec![SearchBlockLineMatch {
                    line_number: 3,
                    line: "hit".into(),
                }],
            }],
            SearchBlockLabels::english(),
            false,
            1,
        );
        view.toggle_file(0);
        assert_eq!(view.copy_text(), "a.rs\n3: hit");
        assert_eq!(view.shown_count(), 1);
        assert_eq!(view.summary_text(), "1 matches · 1 files");
    }

    #[test]
    fn paths_copy_and_summary_are_flat() {
        let view = SearchBlockView::paths(
            vec!["a".into(), "b".into()],
            SearchBlockLabels::english(),
            false,
            2,
        );
        assert_eq!(view.copy_text(), "a\nb");
        assert_eq!(view.summary_text(), "2 paths");
    }

    #[test]
    fn flattened_rows_drop_only_collapsed_matches() {
        let mut view = view();
        view.toggle_file(0);
        let rows = view.rows();
        assert!(matches!(
            rows[0],
            SearchRow::File {
                collapsed: true,
                ..
            }
        ));
        assert_eq!(
            rows.iter()
                .filter(|row| matches!(row, SearchRow::Match { file_index: 0, .. }))
                .count(),
            0
        );
        assert_eq!(
            rows.iter()
                .filter(|row| matches!(row, SearchRow::Match { file_index: 1, .. }))
                .count(),
            10
        );
    }

    #[test]
    fn tail_header_is_restored_without_exceeding_visible_cap() {
        let view = view();
        let projection = view.projection();
        assert_eq!(projection.hidden, 6);
        assert_eq!(projection.head.len(), 8);
        assert_eq!(
            projection.tail.len() + usize::from(projection.tail_header.is_some()),
            8
        );
        assert!(matches!(
            projection.tail_header,
            Some(SearchRow::File { index: 1, .. })
        ));
    }

    #[test]
    fn tail_header_is_not_duplicated_when_head_already_contains_it() {
        let files = vec![SearchFileGroup {
            path: "big.rs".into(),
            matches: (1..=30)
                .map(|line_number| SearchBlockLineMatch {
                    line_number,
                    line: format!("line {line_number}"),
                })
                .collect(),
        }];
        let view = SearchBlockView::matches(files, SearchBlockLabels::english(), false, 30);
        let projection = view.projection();
        assert!(projection.tail_header.is_none());
    }

    #[test]
    fn expanded_uncaps_rows_but_hidden_count_stays_exact() {
        let mut view = view();
        view.toggle_expanded();
        let projection = view.projection();
        assert!(!projection.capped);
        assert_eq!(projection.hidden, 6);
        assert_eq!(projection.head.len(), view.rows().len());
    }
}
