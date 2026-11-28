//! GPUI render adapter of one file of the changes view.
//!
//! The visual translation follows `ChangesTab.module.css`: a sticky header
//! with the path, badges, line counts, and file actions, then the hunks
//! unified or side by side with the unchanged lines between them collapsed
//! into rows that expand them.

use std::collections::{HashMap, HashSet};

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{self, App, Context, FocusHandle, SharedString, Window};
use dsh_ui_prelude::{ActiveTheme, FocusRing, div, icon, px};

use crate::units::u044::types::{DiffSide, ForgeDiffFile};
use crate::units::u048a::diff_rows::{
    DiffRow, EXPAND_STEP, GapEdge, GapExpansion, GapReveal, SplitCell, SplitRow, drawn_lines,
    split_rows,
};
use crate::units::u048a::locales;
use crate::units::u048b::card::t;

use super::diff_file::{
    CountsLabel, GapRowKind, Prepared, counts, draws_lines, file_name, gap_label, gap_row_kind,
    maximum_line, number_width_ch, pair_kind, prepare_segments, sign_of, single_side, two_columns,
    whole_gap_expansion,
};

fn copy(locale: &str, key: &str) -> SharedString {
    SharedString::from(locales::copy(locale, key).unwrap_or(key).to_string())
}

/// Whether the reader marked this change viewed, or marked an earlier change of the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewedMark {
    Unviewed,
    Viewed,
    /// Marked viewed on an earlier change; the file changed since.
    Changed,
}

/// Intent the file section publishes to its owning view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffFileIntent {
    Toggle,
    Reveal,
    Expand {
        index: usize,
        expansion: GapExpansion,
    },
    View(bool),
    Unfold,
    NextThread,
}

/// One file of a diff: expansion, gap, and viewed state with the lines it draws.
pub struct DiffFileSection {
    pub file: ForgeDiffFile,
    /// The file's new side, which supplies collapsed unchanged lines; `None` before any read.
    pub lines: Option<Vec<String>>,
    /// Whether a read of the new side runs.
    pub loading: bool,
    pub expanded: bool,
    /// Whether the file shows the large-file notice until revealed.
    pub large: bool,
    /// Whether the user revealed a large file.
    pub revealed: bool,
    pub open: HashMap<usize, GapReveal>,
    /// Whether deletions and additions show in two columns.
    pub split: bool,
    /// Whether long lines wrap.
    pub wrap: bool,
    pub badge: String,
    pub viewed: ViewedMark,
    /// Unresolved host thread count, when threads are read.
    pub unresolved_threads: Option<u64>,
    /// Hunks the chosen lens folds, with the lens's title.
    pub folded: Option<(HashSet<usize>, String)>,
    pub locale: String,
    focus: FocusHandle,
}

impl DiffFileSection {
    pub fn new(file: ForgeDiffFile, locale: impl Into<String>, cx: &mut Context<Self>) -> Self {
        Self {
            file,
            lines: None,
            loading: false,
            expanded: true,
            large: false,
            revealed: false,
            open: HashMap::new(),
            split: false,
            wrap: false,
            badge: String::new(),
            viewed: ViewedMark::Unviewed,
            unresolved_threads: None,
            folded: None,
            locale: locale.into(),
            focus: cx.focus_handle(),
        }
    }

    pub fn expand_gap(&mut self, index: usize, expansion: GapExpansion, cx: &mut Context<Self>) {
        self.open = crate::units::u048a::diff_rows::reveal_gap(Some(&self.open), index, expansion);
        cx.notify();
    }

    /// Width of the number column in px from the widest line number: `calc(Nch + 12px)`.
    pub fn number_column_px(&self) -> f32 {
        // 1ch of the code font at 12px measures 7.2px in the panel's mono face.
        number_width_ch(maximum_line(&self.file, self.lines.as_deref())) as f32 * 7.2 + 12.0
    }

    fn gutter_number(&self, line: Option<u32>, width: f32, cx: &App) -> gpui::AnyElement {
        let p = cx.theme().palette;
        div()
            .flex_none()
            .w(px(width))
            .pr(px(6.0))
            .text_right()
            .text_color(p.alias_label_tertiary)
            .child(
                line.map(|line| SharedString::from(line.to_string()))
                    .unwrap_or_default(),
            )
            .into_any_element()
    }

    fn unified_row(
        &self,
        row: &DiffRow,
        width: f32,
        single: Option<DiffSide>,
        cx: &App,
    ) -> gpui::AnyElement {
        let p = cx.theme().palette;
        let (bg, sign_color, old, new, text) = match row {
            DiffRow::Add { new, text, .. } => (
                p.alias_file_diff_added_bg,
                p.alias_file_diff_added_marker,
                None,
                Some(*new),
                text.clone(),
            ),
            DiffRow::Del { old, text, .. } => (
                p.alias_file_diff_deleted_bg,
                p.alias_file_diff_deleted_marker,
                Some(*old),
                None,
                text.clone(),
            ),
            DiffRow::Context { old, new, text } => (
                gpui::Rgba::default(),
                p.alias_border_l1,
                Some(*old),
                Some(*new),
                text.clone(),
            ),
        };
        let mut line = div()
            .flex()
            .min_h(px(20.0))
            .bg(bg)
            .font_family(cx.theme().typography.code_family.clone())
            .text_size(px(12.0))
            .line_height(px(20.0));
        if single != Some(DiffSide::R) {
            line = line.child(self.gutter_number(old, width, cx));
        }
        if single != Some(DiffSide::L) {
            line = line.child(self.gutter_number(new, width, cx));
        }
        line = line.child(
            div()
                .flex_none()
                .w(px(14.0))
                .text_center()
                .text_color(sign_color)
                .child(sign_of(row)),
        );
        let mut code = div()
            .flex_1()
            .min_w_0()
            .text_color(p.alias_label_primary)
            .child(SharedString::from(text));
        if !self.wrap {
            code = code.whitespace_nowrap();
        }
        line.child(code).into_any_element()
    }

    fn split_cell(&self, cell: &Option<SplitCell>, width: f32, cx: &App) -> gpui::AnyElement {
        let p = cx.theme().palette;
        let Some(cell) = cell else {
            return div()
                .w_1_2()
                .min_h(px(20.0))
                .bg(p.alias_interactive_bg_hover)
                .into_any_element();
        };
        let bg = match cell.kind {
            "add" => p.alias_file_diff_added_bg,
            "del" => p.alias_file_diff_deleted_bg,
            _ => gpui::Rgba::default(),
        };
        let mut code = div()
            .flex_1()
            .min_w_0()
            .text_color(p.alias_label_primary)
            .child(SharedString::from(cell.text.clone()));
        if !self.wrap {
            code = code.whitespace_nowrap();
        }
        div()
            .w_1_2()
            .min_h(px(20.0))
            .bg(bg)
            .flex()
            .font_family(cx.theme().typography.code_family.clone())
            .text_size(px(12.0))
            .line_height(px(20.0))
            .child(self.gutter_number(Some(cell.no), width, cx))
            .child(code)
            .into_any_element()
    }

    fn gap_row(
        &self,
        index: usize,
        count: Option<u32>,
        edge: GapEdge,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let p = cx.theme().palette;
        let locale = self.locale.clone();
        let label = gap_label(count, &locale);
        let loading = self.loading;
        match gap_row_kind(count, edge) {
            GapRowKind::Whole => {
                let expansion = whole_gap_expansion(count);
                div()
                    .id(SharedString::from(format!("gap-{index}")))
                    .min_h(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(4.0))
                    .text_size(px(12.0))
                    .text_color(p.alias_label_tertiary)
                    .bg(p.alias_bg_layer_2)
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !loading {
                            this.expand_gap(index, expansion, cx);
                        }
                    }))
                    .child(
                        icon("chevrons-up-down-outline")
                            .size(12.0)
                            .color(p.alias_label_tertiary),
                    )
                    .child(SharedString::from(label))
                    .into_any_element()
            }
            GapRowKind::Steps { down, up } => {
                let mut row = div()
                    .min_h(px(24.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(4.0))
                    .text_size(px(12.0))
                    .text_color(p.alias_label_tertiary)
                    .bg(p.alias_bg_layer_2);
                for (expansion, shows, glyph) in [
                    (GapExpansion::Down, down, "chevron-down-outline"),
                    (GapExpansion::Up, up, "chevron-up-outline"),
                ] {
                    if shows {
                        row = row.child(
                            div()
                                .id(SharedString::from(format!("gap-{index}-{glyph}")))
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if !loading {
                                        this.expand_gap(index, expansion, cx);
                                    }
                                }))
                                .child(icon(glyph).size(12.0).color(p.alias_label_tertiary)),
                        );
                    }
                }
                let step = t(
                    &locale,
                    "diff.expandDown",
                    &[("count", &EXPAND_STEP.to_string())],
                );
                let _ = step;
                row.child(SharedString::from(label)).into_any_element()
            }
        }
    }

    fn folded_row(&self, hunks: &[usize], cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = cx.theme().palette;
        let locale = self.locale.clone();
        let lens = self
            .folded
            .as_ref()
            .map(|(_, lens)| lens.clone())
            .unwrap_or_default();
        let text = t(
            &locale,
            "filterLens.folded",
            &[("count", &hunks.len().to_string()), ("lens", &lens)],
        );
        div()
            .id("lens-fold")
            .min_h(px(24.0))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(6.0))
            .cursor_pointer()
            .text_size(px(12.0))
            .bg(p.alias_bg_layer_2)
            .on_click(cx.listener(|this, _, _window, cx| {
                this.folded = None;
                cx.notify();
            }))
            .child(
                icon("chevrons-up-down-outline")
                    .size(12.0)
                    .color(p.alias_label_tertiary),
            )
            .child(
                div()
                    .text_color(p.alias_label_tertiary)
                    .child(SharedString::from(text)),
            )
            .child(
                div()
                    .text_color(p.alias_link)
                    .child(copy(&self.locale, "filterLens.unfold")),
            )
            .into_any_element()
    }
}

impl Render for DiffFileSection {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let locale = self.locale.clone();
        let name = file_name(&self.file.path).to_string();
        let width = self.number_column_px();

        // The header: chevron, file type icon and label, changed tag, thread
        // count, badge, counts, the viewed mark, and the menu.
        let mut title = div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .flex_1()
            .min_w_0()
            .child(
                icon("files-diff-outline")
                    .size(16.0)
                    .color(p.alias_label_secondary),
            )
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_label_primary)
                    .child(SharedString::from(self.file.path.clone())),
            );
        if self.viewed == ViewedMark::Changed {
            title = title.child(
                div()
                    .flex_none()
                    .px(px(4.0))
                    .rounded(px(4.0))
                    .text_size(px(10.0))
                    .text_color(p.alias_state_warn_primary)
                    .child(copy(&locale, "viewed.changed")),
            );
        }
        if let Some(unresolved) = self.unresolved_threads.filter(|count| *count > 0) {
            let aria = t(
                &locale,
                "thread.unresolvedAria",
                &[("name", &name), ("count", &unresolved.to_string())],
            );
            let _ = aria;
            title = title.child(
                div()
                    .id("thread-count")
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .cursor_pointer()
                    .text_size(px(11.0))
                    .text_color(p.alias_label_tertiary)
                    .on_click(cx.listener(|this, _, _window, cx| {
                        // Thread navigation is the owning view's; collapse keeps the mark local.
                        cx.notify();
                        let _ = this;
                    }))
                    .child(SharedString::from(t(
                        &locale,
                        "thread.unresolvedCount",
                        &[("count", &unresolved.to_string())],
                    ))),
            );
        }
        if !self.badge.is_empty() {
            title = title.child(
                div()
                    .flex_none()
                    .text_size(px(11.0))
                    .text_color(p.alias_label_tertiary)
                    .child(SharedString::from(self.badge.clone())),
            );
        }

        let mut header = div()
            .flex()
            .items_center()
            .gap(px(7.0))
            .min_h(px(32.0))
            .px(px(8.0))
            .border_b_1()
            .border_color(p.alias_border_l2)
            .child(
                icon("chevron-down-outline")
                    .size(14.0)
                    .color(p.alias_label_tertiary),
            )
            .child(title);

        if !self.file.binary {
            match counts(&self.file, &locale) {
                CountsLabel::Binary(label) => {
                    header = header.child(
                        div()
                            .text_size(px(11.0))
                            .text_color(p.alias_label_tertiary)
                            .child(SharedString::from(label)),
                    );
                }
                CountsLabel::Lines { added, deleted } => {
                    header = header.child(
                        div()
                            .flex_none()
                            .flex()
                            .gap(px(4.0))
                            .text_size(px(11.0))
                            .child(
                                div()
                                    .text_color(p.alias_code_diff_added)
                                    .child(SharedString::from(added)),
                            )
                            .child(
                                div()
                                    .text_color(p.alias_code_diff_deleted)
                                    .child(SharedString::from(deleted)),
                            ),
                    );
                }
            }
        }

        // The viewed mark: a checkbox with the label.
        header = header.child(
            div()
                .id("viewed-mark")
                .flex_none()
                .flex()
                .items_center()
                .gap(px(4.0))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _window, cx| {
                    this.viewed = match this.viewed {
                        ViewedMark::Viewed => ViewedMark::Unviewed,
                        _ => ViewedMark::Viewed,
                    };
                    cx.notify();
                }))
                .child(
                    icon(if self.viewed == ViewedMark::Viewed {
                        "check-circle-fill"
                    } else {
                        "check-circle-outline"
                    })
                    .size(14.0)
                    .color(if self.viewed == ViewedMark::Viewed {
                        p.alias_state_success_primary
                    } else {
                        p.alias_label_tertiary
                    }),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(p.alias_label_secondary)
                        .child(copy(&locale, "viewed.label")),
                ),
        );
        header = header.child(
            icon("ellipsis-outline")
                .size(16.0)
                .color(p.alias_label_tertiary),
        );

        // The body: notes, the large-file strip, or the lines.
        let mut body = div().flex().flex_col();
        if self.expanded {
            if self.file.binary {
                body = body.child(file_note(copy(&locale, "diff.binary"), cx));
            } else if self.file.oversized {
                body = body.child(file_note(copy(&locale, "diff.fileTooLarge"), cx));
            } else if self.file.hunks.is_empty() {
                // No hunks: records and line threads only, which the owning view composes.
            } else if self.large && !self.revealed {
                let label = t(
                    &locale,
                    "diff.largeCollapsed",
                    &[(
                        "count",
                        &(self.file.additions + self.file.deletions).to_string(),
                    )],
                );
                body = body.child(
                    div()
                        .id("reveal-large")
                        .min_h(px(24.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(4.0))
                        .cursor_pointer()
                        .text_size(px(12.0))
                        .text_color(p.alias_label_tertiary)
                        .bg(p.alias_bg_layer_2)
                        .on_click(cx.listener(|this, _, _window, cx| {
                            this.revealed = true;
                            cx.notify();
                        }))
                        .child(
                            icon("chevrons-up-down-outline")
                                .size(12.0)
                                .color(p.alias_label_tertiary),
                        )
                        .child(SharedString::from(label)),
                );
            } else if draws_lines(&self.file, self.large, self.revealed) {
                let folded = self.folded.as_ref().map(|(hunks, _)| hunks.clone());
                let prepared = prepare_segments(
                    &self.file,
                    self.lines.as_deref(),
                    &self.open,
                    folded.as_ref(),
                );
                let single = single_side(&self.file);
                let columns = two_columns(&self.file, self.split);
                for segment in prepared {
                    match segment {
                        Prepared::Gap {
                            index, count, edge, ..
                        } => {
                            body = body.child(self.gap_row(index, count, edge, cx));
                        }
                        Prepared::Folded { hunks } => {
                            body = body.child(self.folded_row(&hunks, cx));
                        }
                        Prepared::Rows { rows, .. } => {
                            if columns {
                                for pair in split_rows(&rows) {
                                    let _kind = pair_kind(&pair);
                                    body = body.child(
                                        div()
                                            .flex()
                                            .min_h(px(20.0))
                                            .child(self.split_cell(&pair.left, width, cx))
                                            .child(self.split_cell(&pair.right, width, cx)),
                                    );
                                }
                            } else {
                                for row in &rows {
                                    body = body.child(self.unified_row(row, width, single, cx));
                                }
                            }
                        }
                    }
                }
            }
        }

        div()
            .id(SharedString::from(format!("diff-file-{}", self.file.path)))
            .track_focus(&self.focus)
            .tab_index(0)
            .focus_ring(cx)
            .flex()
            .flex_col()
            .border_1()
            .border_color(p.alias_border_l2)
            .rounded(px(6.0))
            .overflow_hidden()
            .bg(p.alias_bg_layer_1)
            .child(
                div()
                    .id("diff-file-header")
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.expanded = !this.expanded;
                        cx.notify();
                    }))
                    .child(header),
            )
            .child(body)
    }
}

fn file_note(text: SharedString, cx: &App) -> impl IntoElement {
    let p = cx.theme().palette;
    div()
        .px(px(12.0))
        .py(px(8.0))
        .text_size(px(12.0))
        .text_color(p.alias_label_tertiary)
        .child(text)
}

/// Height in px of the placeholder box an unreached expanded section draws:
/// about the height of its drawn lines at 20px per row.
pub fn unreached_height(file: &ForgeDiffFile) -> f32 {
    drawn_lines(file) as f32 * 20.0
}

/// Whether the section waits for the scrollport's reach before drawing.
pub fn waits_for_reach(
    expanded: bool,
    reached: bool,
    draw_now: bool,
    file: &ForgeDiffFile,
    large: bool,
    revealed: bool,
) -> bool {
    expanded && !reached && !draw_now && draws_lines(file, large, revealed)
}

/// Render one pair for tests and narrow surfaces: kind plus cells.
pub fn pair_model(pair: &SplitRow) -> (&'static str, bool, bool) {
    (pair_kind(pair), pair.left.is_some(), pair.right.is_some())
}
