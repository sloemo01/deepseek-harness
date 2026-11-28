//! Native GPUI forge panel, changes tab, diff, worktree, and review surfaces.

use std::collections::{HashMap, HashSet};

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{
    self, App, Context, FocusHandle, KeyDownEvent, SharedString, Window, canvas, point,
};
use dsh_ui_prelude::{ActiveTheme, FocusRing, div, icon, px};

use super::{
    diff_rows::{self, DiffRow, DiffSegment, GapExpansion, GapReveal},
    file_tree::{ChangedFileNode, changed_file_tree, filter_file_tree, viewed_nodes},
    locales,
    status::{self, ChangeRequestTone},
};
use crate::units::u044::types::{
    ChangeRequestSnapshot, CheckState, ChecksRollup, ForgeDiffFile, ForgePanelChangeRequest,
    ForgeReviewThread,
};

fn copy(locale: &str, key: &str) -> SharedString {
    SharedString::from(locales::copy(locale, key).unwrap_or(key).to_string())
}

fn tone_color(tone: ChangeRequestTone, cx: &App) -> gpui::Hsla {
    let p = cx.theme().palette;
    match tone {
        ChangeRequestTone::Open => p.alias_state_success_primary.into(),
        ChangeRequestTone::Blocked | ChangeRequestTone::Closed => {
            p.alias_state_error_primary.into()
        }
        ChangeRequestTone::Merged => p.alias_label_primary_bluish.into(),
        ChangeRequestTone::Draft | ChangeRequestTone::Unknown => p.alias_label_tertiary.into(),
    }
}

/// Native vector approximation of the forge lifecycle glyph, including the head-end CI mark.
pub fn change_request_glyph(
    tone: ChangeRequestTone,
    checks: Option<ChecksRollup>,
    size: f32,
    cx: &App,
) -> impl IntoElement {
    let color = tone_color(tone, cx);
    let check_color: Option<gpui::Hsla> = checks.map(|checks| {
        let p = cx.theme().palette;
        match checks {
            ChecksRollup::Success => p.alias_state_success_primary,
            ChecksRollup::Failure => p.alias_state_error_primary,
            _ => p.alias_label_tertiary,
        }
        .into()
    });
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let scale = bounds.size.width / px(16.0);
            let at = |x: f32, y: f32| bounds.origin + point(px(x) * scale, px(y) * scale);
            let stroke = px(1.3) * scale;
            let mut line = gpui::PathBuilder::stroke(stroke);
            line.move_to(at(4.0, 5.1));
            line.line_to(at(4.0, 10.9));
            match tone {
                ChangeRequestTone::Merged => {
                    line.move_to(at(4.5, 5.1));
                    line.line_to(at(9.9, 8.0));
                }
                ChangeRequestTone::Draft => {
                    for y in [10.4, 7.9, 5.4] {
                        line.move_to(at(12.0, y));
                        line.line_to(at(12.0, y - 0.8));
                    }
                }
                ChangeRequestTone::Closed => {
                    line.move_to(at(12.0, 10.9));
                    line.line_to(at(12.0, 8.6));
                    line.move_to(at(10.4, 3.2));
                    line.line_to(at(13.6, 6.4));
                    line.move_to(at(13.6, 3.2));
                    line.line_to(at(10.4, 6.4));
                }
                _ => {
                    line.move_to(at(12.0, 10.9));
                    line.line_to(at(12.0, 6.6));
                    line.line_to(at(10.0, 4.6));
                    line.line_to(at(8.2, 4.6));
                    line.move_to(at(9.6, 3.0));
                    line.line_to(at(8.0, 4.6));
                    line.line_to(at(9.6, 6.2));
                    if tone == ChangeRequestTone::Blocked {
                        line.move_to(at(2.6, 2.1));
                        line.line_to(at(5.4, 4.9));
                        line.move_to(at(5.4, 2.1));
                        line.line_to(at(2.6, 4.9));
                    }
                }
            }
            if let Ok(path) = line.build() {
                window.paint_path(path, color);
            }
            let ends: &[(f32, f32)] = match tone {
                ChangeRequestTone::Merged => &[(4.5, 3.5), (4.5, 12.5), (11.5, 8.0)],
                ChangeRequestTone::Blocked => &[(4.0, 12.5), (12.0, 12.5)],
                _ => &[(4.0, 3.5), (4.0, 12.5), (12.0, 12.5)],
            };
            for &(x, y) in ends {
                let mut circle = gpui::PathBuilder::stroke(stroke);
                let c = at(x, y);
                let r = px(1.6) * scale;
                circle.move_to(c + point(r, px(0.0)));
                circle.arc_to(point(r, r), px(0.0), false, true, c - point(r, px(0.0)));
                circle.arc_to(point(r, r), px(0.0), false, true, c + point(r, px(0.0)));
                circle.close();
                if let Ok(path) = circle.build() {
                    window.paint_path(path, color);
                }
            }
            if let Some(mark) = check_color {
                let (x, y) = if tone == ChangeRequestTone::Merged {
                    (11.5, 8.0)
                } else {
                    (12.0, 12.5)
                };
                let c = at(x, y);
                let r = px(2.3) * scale;
                let mut fill = gpui::PathBuilder::fill();
                fill.move_to(c + point(r, px(0.0)));
                fill.arc_to(point(r, r), px(0.0), false, true, c - point(r, px(0.0)));
                fill.arc_to(point(r, r), px(0.0), false, true, c + point(r, px(0.0)));
                fill.close();
                if let Ok(path) = fill.build() {
                    window.paint_path(path, mark);
                }
            }
        },
    )
    .flex_none()
    .size(px(size))
}

/// Decorative outcome glyph of one check.
pub fn check_glyph(state: CheckState, size: f32, cx: &App) -> impl IntoElement {
    let p = cx.theme().palette;
    let color: gpui::Hsla = match state {
        CheckState::Success => p.alias_state_success_primary,
        CheckState::Failure => p.alias_state_error_primary,
        CheckState::Pending => p.alias_state_warn_primary,
        _ => p.alias_label_tertiary,
    }
    .into();
    if state == CheckState::Success {
        return icon("check-circle-fill")
            .size(size)
            .color(p.alias_state_success_primary)
            .into_any_element();
    }
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let scale = bounds.size.width / px(16.0);
            let at = |x: f32, y: f32| bounds.origin + point(px(x) * scale, px(y) * scale);
            let center = at(8.0, 8.0);
            let radius = px(7.25) * scale;
            let mut ring = gpui::PathBuilder::stroke(px(1.3) * scale);
            ring.move_to(center + point(radius, px(0.0)));
            ring.arc_to(
                point(radius, radius),
                px(0.0),
                false,
                true,
                center - point(radius, px(0.0)),
            );
            ring.arc_to(
                point(radius, radius),
                px(0.0),
                false,
                true,
                center + point(radius, px(0.0)),
            );
            ring.close();
            if let Ok(path) = ring.build() {
                window.paint_path(path, color)
            }
            match state {
                CheckState::Failure => {
                    let mut cross = gpui::PathBuilder::stroke(px(1.5) * scale);
                    cross.move_to(at(5.9, 5.9));
                    cross.line_to(at(10.1, 10.1));
                    cross.move_to(at(10.1, 5.9));
                    cross.line_to(at(5.9, 10.1));
                    if let Ok(path) = cross.build() {
                        window.paint_path(path, color)
                    }
                }
                CheckState::Pending => {
                    // Right half of the inner circle, exactly the TypeScript path's visual effect.
                    let inner = px(5.2) * scale;
                    let mut half = gpui::PathBuilder::fill();
                    half.move_to(center - point(px(0.0), inner));
                    half.arc_to(
                        point(inner, inner),
                        px(0.0),
                        false,
                        true,
                        center + point(px(0.0), inner),
                    );
                    half.close();
                    if let Ok(path) = half.build() {
                        window.paint_path(path, color)
                    }
                }
                _ => {
                    let mut dash = gpui::PathBuilder::stroke(px(1.5) * scale);
                    dash.move_to(at(5.5, 8.0));
                    dash.line_to(at(10.5, 8.0));
                    if let Ok(path) = dash.build() {
                        window.paint_path(path, color)
                    }
                }
            }
        },
    )
    .size(px(size))
    .into_any_element()
}

fn snapshot_title(snapshot: Option<&ChangeRequestSnapshot>, url: &str) -> String {
    snapshot
        .map(|s| s.title.clone())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| url.to_string())
}

/// One change-request card in the session forge section.
pub fn change_request_card(
    entry: &ForgePanelChangeRequest,
    expanded: bool,
    locale: &str,
    cx: &App,
) -> impl IntoElement {
    let p = cx.theme().palette;
    let snapshot = entry.snapshot.as_ref();
    let tone = status::tone_of(snapshot);
    let checks =
        snapshot.and_then(|s| (s.checks_rollup != ChecksRollup::None).then_some(s.checks_rollup));
    let number = status::number_of(&entry.url, entry.r#ref.as_ref().map(|r| r.number));
    let title = snapshot_title(snapshot, &entry.url);
    let mut card = div()
        .flex()
        .flex_col()
        .rounded(px(8.0))
        .border_1()
        .border_color(p.alias_border_l2)
        .bg(p.alias_bg_layer_1)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(10.0))
                .py(px(8.0))
                .child(change_request_glyph(tone, checks, 15.0, cx))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(px(13.0))
                                .line_height(px(18.0))
                                .text_color(p.alias_label_primary)
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .child(SharedString::from(title)),
                        )
                        .child(
                            div()
                                .text_size(px(11.0))
                                .line_height(px(16.0))
                                .text_color(p.alias_label_tertiary)
                                .child(SharedString::from(
                                    number.map(|n| format!("#{n}")).unwrap_or_else(|| {
                                        copy(locale, tone.label_key()).to_string()
                                    }),
                                )),
                        ),
                )
                .child(
                    icon(if expanded {
                        "chevron-up-outline"
                    } else {
                        "chevron-down-outline"
                    })
                    .size(14.0)
                    .color(p.alias_label_tertiary),
                ),
        );
    if expanded {
        if let Some(snapshot) = snapshot {
            let mut details = div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .px(px(10.0))
                .pb(px(10.0))
                .pt(px(2.0));
            details = details.child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_label_secondary)
                    .child(SharedString::from(format!(
                        "{} → {}",
                        snapshot.head_branch, snapshot.base_branch
                    ))),
            );
            details = details.child(
                div()
                    .flex()
                    .gap(px(8.0))
                    .text_size(px(12.0))
                    .child(
                        div()
                            .text_color(p.alias_code_diff_added)
                            .child(SharedString::from(format!("+{}", snapshot.additions))),
                    )
                    .child(
                        div()
                            .text_color(p.alias_code_diff_deleted)
                            .child(SharedString::from(format!("-{}", snapshot.deletions))),
                    ),
            );
            if !snapshot.checks.is_empty() {
                details = details.child(div().flex().flex_col().gap(px(3.0)).children(
                    snapshot.checks.iter().take(8).map(|check| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .text_size(px(12.0))
                            .line_height(px(17.0))
                            .child(check_glyph(check.state, 14.0, cx))
                            .child(
                                div()
                                    .flex_1()
                                    .text_color(p.alias_label_secondary)
                                    .child(SharedString::from(check.name.clone())),
                            )
                    }),
                ));
            }
            card = card.child(details);
        } else {
            card = card.child(
                div()
                    .px(px(10.0))
                    .pb(px(10.0))
                    .text_size(px(12.0))
                    .text_color(p.alias_label_tertiary)
                    .child(copy(locale, "change.loading")),
            );
        }
    }
    card
}

/// Forge section shown in the Session panel.
pub struct ForgePanelView {
    pub entries: Vec<ForgePanelChangeRequest>,
    pub expanded: HashSet<String>,
    pub locale: String,
    focus: FocusHandle,
}

impl ForgePanelView {
    pub fn new(
        entries: Vec<ForgePanelChangeRequest>,
        locale: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let expanded = status::default_expanded(&entries);
        Self {
            entries,
            expanded,
            locale: locale.into(),
            focus: cx.focus_handle(),
        }
    }
}

impl Render for ForgePanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let locale = self.locale.clone();
        div()
            .id("forge-panel")
            .track_focus(&self.focus)
            .tab_index(0)
            .focus_ring(cx)
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(p.alias_label_primary)
                    .child(copy(&locale, "section.changeRequests")),
            )
            .children(self.entries.iter().map(|entry| {
                let url = entry.url.clone();
                let expanded = self.expanded.contains(&entry.url);
                div()
                    .id(SharedString::from(format!("forge-cr-{url}")))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.expanded.contains(&url) {
                            this.expanded.remove(&url);
                        } else {
                            this.expanded.insert(url.clone());
                        }
                        cx.notify();
                    }))
                    .child(change_request_card(entry, expanded, &locale, cx))
            }))
    }
}

/// Diff display mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffMode {
    Unified,
    Split,
}

/// One file diff section with expansion, viewed state, keyboard navigation, and line selection state.
pub struct DiffFileView {
    pub file: ForgeDiffFile,
    pub lines: Option<Vec<String>>,
    pub viewed: bool,
    pub open_gaps: HashMap<usize, GapReveal>,
    pub folded_hunks: HashSet<usize>,
    pub collapsed: bool,
    pub mode: DiffMode,
    pub locale: String,
    focus: FocusHandle,
}

impl DiffFileView {
    pub fn new(
        file: ForgeDiffFile,
        lines: Option<Vec<String>>,
        locale: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            file,
            lines,
            viewed: false,
            open_gaps: HashMap::new(),
            folded_hunks: HashSet::new(),
            collapsed: false,
            mode: DiffMode::Unified,
            locale: locale.into(),
            focus: cx.focus_handle(),
        }
    }

    pub fn reveal(&mut self, index: usize, expansion: GapExpansion, cx: &mut Context<Self>) {
        self.open_gaps = diff_rows::reveal_gap(Some(&self.open_gaps), index, expansion);
        cx.notify();
    }

    fn row(line: &DiffRow, cx: &App) -> gpui::AnyElement {
        let p = cx.theme().palette;
        let (bg, gutter, sign, old, new, text) = match line {
            DiffRow::Add { new, text, .. } => (
                p.alias_file_diff_added_bg,
                p.alias_file_diff_added_marker,
                "+",
                String::new(),
                new.to_string(),
                text,
            ),
            DiffRow::Del { old, text, .. } => (
                p.alias_file_diff_deleted_bg,
                p.alias_file_diff_deleted_marker,
                "-",
                old.to_string(),
                String::new(),
                text,
            ),
            DiffRow::Context { old, new, text } => (
                gpui::Rgba::default(),
                p.alias_border_l1,
                " ",
                old.to_string(),
                new.to_string(),
                text,
            ),
        };
        div()
            .flex()
            .h(px(20.0))
            .bg(bg)
            .font_family(cx.theme().typography.code_family.clone())
            .text_size(px(12.0))
            .line_height(px(20.0))
            .child(
                div()
                    .w(px(44.0))
                    .text_right()
                    .pr(px(8.0))
                    .text_color(p.alias_label_tertiary)
                    .child(SharedString::from(old)),
            )
            .child(
                div()
                    .w(px(44.0))
                    .text_right()
                    .pr(px(8.0))
                    .text_color(p.alias_label_tertiary)
                    .child(SharedString::from(new)),
            )
            .child(div().w(px(14.0)).text_color(gutter).child(sign))
            .child(
                div()
                    .flex_1()
                    .text_color(p.alias_label_primary)
                    .whitespace_nowrap()
                    .child(SharedString::from(text.clone())),
            )
            .into_any_element()
    }
}

impl Render for DiffFileView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let locale = self.locale.clone();
        let mut header = div()
            .flex()
            .items_center()
            .gap(px(7.0))
            .h(px(32.0))
            .px(px(8.0))
            .border_b_1()
            .border_color(p.alias_border_l2)
            .child(
                icon(if self.collapsed {
                    "chevron-right-outline"
                } else {
                    "chevron-down-outline"
                })
                .size(13.0)
                .color(p.alias_label_tertiary),
            )
            .child(
                icon("files-diff-outline")
                    .size(14.0)
                    .color(p.alias_label_secondary),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_label_primary)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(SharedString::from(self.file.path.clone())),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(p.alias_code_diff_added)
                    .child(SharedString::from(format!("+{}", self.file.additions))),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(p.alias_code_diff_deleted)
                    .child(SharedString::from(format!("-{}", self.file.deletions))),
            );
        if self.viewed {
            header = header.child(
                icon("check-circle-fill")
                    .size(14.0)
                    .color(p.alias_state_success_primary),
            );
        }
        let mut body = div().flex().flex_col();
        if !self.collapsed {
            let segments = diff_rows::segments_of(
                &self.file,
                self.lines.as_deref(),
                &self.open_gaps,
                &self.folded_hunks,
            );
            for segment in segments {
                match segment {
                    DiffSegment::Rows { rows } => {
                        if self.mode == DiffMode::Unified {
                            body = body.children(rows.iter().map(|row| Self::row(row, cx)));
                        } else {
                            body = body.children(diff_rows::split_rows(&rows).into_iter().map(
                                |pair| {
                                    div()
                                        .flex()
                                        .h(px(20.0))
                                        .font_family(cx.theme().typography.code_family.clone())
                                        .text_size(px(12.0))
                                        .child(
                                            div()
                                                .w_1_2()
                                                .border_r_1()
                                                .border_color(p.alias_border_l2)
                                                .child(
                                                    pair.left
                                                        .map(|c| SharedString::from(c.text))
                                                        .unwrap_or_default(),
                                                ),
                                        )
                                        .child(
                                            div().w_1_2().child(
                                                pair.right
                                                    .map(|c| SharedString::from(c.text))
                                                    .unwrap_or_default(),
                                            ),
                                        )
                                },
                            ));
                        }
                    }
                    DiffSegment::Gap { index, count, .. } => {
                        let label = copy(&locale, "diff.expandHiddenLines").to_string().replace(
                            "{count}",
                            &count.map(|n| n.to_string()).unwrap_or_else(|| "…".into()),
                        );
                        body = body.child(
                            div()
                                .id(SharedString::from(format!("gap-{index}")))
                                .h(px(24.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .text_size(px(11.0))
                                .text_color(p.alias_label_tertiary)
                                .bg(p.alias_bg_layer_2)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.reveal(index, GapExpansion::All, cx)
                                }))
                                .child(SharedString::from(label)),
                        );
                    }
                    DiffSegment::Folded { hunks } => {
                        body = body.child(
                            div()
                                .h(px(24.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(11.0))
                                .text_color(p.alias_label_tertiary)
                                .bg(p.alias_bg_layer_2)
                                .child(SharedString::from(format!("{} folded hunks", hunks.len()))),
                        );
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
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "enter" | "space" => {
                        this.collapsed = !this.collapsed;
                        window.prevent_default();
                        cx.stop_propagation();
                        cx.notify();
                    }
                    "v" => {
                        this.viewed = !this.viewed;
                        window.prevent_default();
                        cx.stop_propagation();
                        cx.notify();
                    }
                    "u" => {
                        this.mode = DiffMode::Unified;
                        cx.notify();
                    }
                    "s" => {
                        this.mode = DiffMode::Split;
                        cx.notify();
                    }
                    _ => {}
                }
            }))
            .child(
                div()
                    .id("diff-file-header")
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.collapsed = !this.collapsed;
                        cx.notify();
                    }))
                    .child(header),
            )
            .child(body)
    }
}

/// Complete native changes tab: file tree/filter plus diff sections.
pub struct ChangesTabView {
    pub files: Vec<ForgeDiffFile>,
    pub file_text: HashMap<String, Vec<String>>,
    pub viewed: HashSet<String>,
    pub query: String,
    pub selected: Option<String>,
    pub collapsed_directories: HashSet<String>,
    pub locale: String,
    focus: FocusHandle,
}

impl ChangesTabView {
    pub fn new(
        files: Vec<ForgeDiffFile>,
        locale: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let selected = files.first().map(|f| f.path.clone());
        Self {
            files,
            file_text: HashMap::new(),
            viewed: HashSet::new(),
            query: String::new(),
            selected,
            collapsed_directories: HashSet::new(),
            locale: locale.into(),
            focus: cx.focus_handle(),
        }
    }

    fn flatten(
        nodes: &[ChangedFileNode],
        depth: usize,
        collapsed: &HashSet<String>,
        out: &mut Vec<(String, String, usize, bool)>,
    ) {
        for node in nodes {
            match node {
                ChangedFileNode::File { path, name, .. } => {
                    out.push((path.clone(), name.clone(), depth, false))
                }
                ChangedFileNode::Directory {
                    path,
                    name,
                    children,
                } => {
                    out.push((path.clone(), name.clone(), depth, true));
                    if !collapsed.contains(path) {
                        Self::flatten(children, depth + 1, collapsed, out)
                    }
                }
            }
        }
    }
}

impl Render for ChangesTabView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let tree = filter_file_tree(&changed_file_tree(&self.files), &self.query);
        let dimmed = viewed_nodes(&tree, &self.viewed);
        let mut rows = Vec::new();
        Self::flatten(&tree, 0, &self.collapsed_directories, &mut rows);
        let locale = self.locale.clone();
        let tree_view = div()
            .w(px(230.0))
            .flex_none()
            .border_r_1()
            .border_color(p.alias_border_l2)
            .bg(p.alias_bg_layer_1)
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(36.0))
                    .flex()
                    .items_center()
                    .px(px(10.0))
                    .border_b_1()
                    .border_color(p.alias_border_l2)
                    .text_size(px(12.0))
                    .text_color(p.alias_label_secondary)
                    .child(copy(&locale, "diff.fileTree")),
            )
            .child(
                div()
                    .id("forge-file-tree-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .py(px(4.0))
                    .children(rows.into_iter().map(|(path, name, depth, directory)| {
                        let selected = self.selected.as_deref() == Some(&path);
                        let subdued = dimmed.contains(&path);
                        let color = if selected {
                            p.alias_label_primary
                        } else if subdued {
                            p.alias_label_tertiary
                        } else {
                            p.alias_label_secondary
                        };
                        div()
                            .id(SharedString::from(format!("tree-{path}")))
                            .flex()
                            .items_center()
                            .h(px(24.0))
                            .pl(px(8.0 + depth as f32 * 14.0))
                            .pr(px(8.0))
                            .cursor_pointer()
                            .bg(if selected {
                                p.alias_interactive_bg_hover
                            } else {
                                gpui::Rgba::default()
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if directory {
                                    if this.collapsed_directories.contains(&path) {
                                        this.collapsed_directories.remove(&path);
                                    } else {
                                        this.collapsed_directories.insert(path.clone());
                                    }
                                } else {
                                    this.selected = Some(path.clone())
                                }
                                cx.notify();
                            }))
                            .child(
                                icon(if directory {
                                    "folder-close"
                                } else {
                                    "files-diff-outline"
                                })
                                .size(13.0)
                                .color(color),
                            )
                            .child(
                                div()
                                    .ml(px(5.0))
                                    .text_size(px(12.0))
                                    .line_height(px(18.0))
                                    .text_color(color)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(SharedString::from(name)),
                            )
                    })),
            );
        let selected_file = self
            .selected
            .as_ref()
            .and_then(|path| self.files.iter().find(|f| &f.path == path))
            .or(self.files.first());
        let content = if let Some(file) = selected_file {
            let lines = self.file_text.get(&file.path).cloned();
            let viewed = self.viewed.contains(&file.path);
            let locale = self.locale.clone();
            let file = file.clone();
            div()
                .id("forge-diff-scroll")
                .flex_1()
                .overflow_y_scroll()
                .p(px(10.0))
                .child(cx.new(|cx| {
                    let mut file_view = DiffFileView::new(file, lines, locale, cx);
                    file_view.viewed = viewed;
                    file_view
                }))
                .into_any_element()
        } else {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.alias_label_tertiary)
                .child(copy(&self.locale, "diff.empty"))
                .into_any_element()
        };
        div()
            .id("forge-changes-tab")
            .track_focus(&self.focus)
            .tab_index(0)
            .focus_ring(cx)
            .size_full()
            .flex()
            .bg(p.alias_bg_base)
            .child(tree_view)
            .child(content)
    }
}

/// Worktree creation/restoration progress card.
pub fn worktree_progress(
    title: &str,
    detail: Option<&str>,
    indeterminate: bool,
    cx: &App,
) -> impl IntoElement {
    let p = cx.theme().palette;
    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(8.0))
        .rounded(px(7.0))
        .bg(p.alias_bg_layer_2)
        .child(icon("refresh-outline").size(14.0).color(if indeterminate {
            p.alias_label_primary_bluish
        } else {
            p.alias_label_secondary
        }))
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(p.alias_label_primary)
                        .child(SharedString::from(title.to_string())),
                )
                .children(detail.map(|detail| {
                    div()
                        .text_size(px(11.0))
                        .line_height(px(16.0))
                        .text_color(p.alias_label_tertiary)
                        .child(SharedString::from(detail.to_string()))
                })),
        )
}

/// Native review-thread row used by both the changes tab and the review page.
pub fn review_thread_row(
    thread: &ForgeReviewThread,
    range: Option<String>,
    cx: &App,
) -> impl IntoElement {
    let p = cx.theme().palette;
    let first = thread.comments.first();
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .px(px(8.0))
        .py(px(7.0))
        .rounded(px(6.0))
        .bg(p.alias_bg_layer_2)
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    icon(if thread.resolved {
                        "check-circle-fill"
                    } else {
                        "warning-outline"
                    })
                    .size(13.0)
                    .color(if thread.resolved {
                        p.alias_state_success_primary
                    } else {
                        p.alias_label_primary_bluish
                    }),
                )
                .child(
                    div()
                        .flex_1()
                        .text_size(px(12.0))
                        .text_color(p.alias_label_primary)
                        .child(SharedString::from(
                            range.unwrap_or_else(|| thread.path.clone()),
                        )),
                ),
        )
        .children(first.map(|comment| {
            div()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(p.alias_label_secondary)
                .child(SharedString::from(comment.body.clone()))
        }))
}

/// One row in the review-page change request list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewListItem {
    pub url: String,
    pub title: String,
    pub repository: String,
    pub number: Option<u64>,
    pub updated_at: Option<String>,
    pub snapshot: Option<ChangeRequestSnapshot>,
    pub requested: bool,
    pub authored: bool,
}

/// Review-page list/detail surface with filtering, keyboard navigation, and chat actions.
pub struct ReviewPageView {
    pub items: Vec<ReviewListItem>,
    pub query: String,
    pub detailed: bool,
    pub include_team_requests: bool,
    pub selected: Option<String>,
    pub locale: String,
    focus: FocusHandle,
}

impl ReviewPageView {
    pub fn new(
        items: Vec<ReviewListItem>,
        locale: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        let selected = items.first().map(|item| item.url.clone());
        Self {
            items,
            query: String::new(),
            detailed: true,
            include_team_requests: false,
            selected,
            locale: locale.into(),
            focus: cx.focus_handle(),
        }
    }

    fn visible_items(&self) -> Vec<ReviewListItem> {
        let needle = self.query.trim().to_lowercase();
        self.items
            .iter()
            .filter(|item| {
                (needle.is_empty()
                    || item.title.to_lowercase().contains(&needle)
                    || item.repository.to_lowercase().contains(&needle))
                    && (self.include_team_requests
                        || !item.requested
                        || item.snapshot.as_ref().is_some_and(|s| {
                            s.review_decision
                                != crate::units::u044::types::ReviewDecision::ReviewRequired
                        }))
            })
            .cloned()
            .collect()
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let visible = self.visible_items();
        if visible.is_empty() {
            self.selected = None;
            cx.notify();
            return;
        }
        let at = visible
            .iter()
            .position(|item| Some(item.url.as_str()) == self.selected.as_deref())
            .unwrap_or(0) as isize;
        let next = (at + delta).clamp(0, visible.len() as isize - 1) as usize;
        self.selected = Some(visible[next].url.clone());
        cx.notify();
    }
}

impl Render for ReviewPageView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let locale = self.locale.clone();
        let visible = self.visible_items();
        let replacement = if self
            .selected
            .as_deref()
            .is_none_or(|selected| !visible.iter().any(|item| item.url == selected))
        {
            visible.first().map(|item| item.url.clone())
        } else {
            None
        };
        if let Some(replacement) = replacement {
            self.selected = Some(replacement);
        }
        let rows = visible
            .iter()
            .map(|item| {
                let selected = self.selected.as_deref() == Some(item.url.as_str());
                let tone = status::tone_of(item.snapshot.as_ref());
                let url = item.url.clone();
                let mut row = div()
                    .id(SharedString::from(format!("review-item-{url}")))
                    .cursor_pointer()
                    .flex()
                    .items_center()
                    .gap(px(9.0))
                    .px(px(10.0))
                    .py(px(8.0))
                    .border_b_1()
                    .border_color(p.alias_border_l1)
                    .bg(if selected {
                        p.alias_interactive_bg_hover
                    } else {
                        gpui::Rgba::default()
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected = Some(url.clone());
                        cx.notify();
                    }))
                    .child(change_request_glyph(
                        tone,
                        item.snapshot
                            .as_ref()
                            .map(|s| s.checks_rollup)
                            .filter(|r| *r != ChecksRollup::None),
                        15.0,
                        cx,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .line_height(px(19.0))
                                    .text_color(p.alias_label_primary)
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .child(SharedString::from(item.title.clone())),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .line_height(px(16.0))
                                    .text_color(p.alias_label_tertiary)
                                    .child(SharedString::from(format!(
                                        "{}{}",
                                        item.repository,
                                        item.number.map(|n| format!(" · #{n}")).unwrap_or_default()
                                    ))),
                            ),
                    );
                if self.detailed {
                    if let Some(snapshot) = &item.snapshot {
                        row =
                            row.child(
                                div()
                                    .flex()
                                    .gap(px(5.0))
                                    .text_size(px(11.0))
                                    .child(div().text_color(p.alias_code_diff_added).child(
                                        SharedString::from(format!("+{}", snapshot.additions)),
                                    ))
                                    .child(div().text_color(p.alias_code_diff_deleted).child(
                                        SharedString::from(format!("-{}", snapshot.deletions)),
                                    )),
                            );
                    }
                }
                row
            })
            .collect::<Vec<_>>();
        let list = div()
            .w(px(390.0))
            .flex_none()
            .h_full()
            .border_r_1()
            .border_color(p.alias_border_l2)
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(42.0))
                    .flex()
                    .items_center()
                    .gap(px(7.0))
                    .px(px(10.0))
                    .border_b_1()
                    .border_color(p.alias_border_l2)
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(14.0))
                            .text_color(p.alias_label_primary)
                            .child(copy(&locale, "reviewPage.title")),
                    )
                    .child(
                        icon("refresh-outline")
                            .size(14.0)
                            .color(p.alias_label_secondary),
                    ),
            )
            .child(
                div()
                    .id("review-list-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .children(rows),
            );
        let detail = if let Some(item) = visible
            .iter()
            .find(|item| Some(item.url.as_str()) == self.selected.as_deref())
        {
            let mut body = div()
                .id("review-detail-body")
                .flex_1()
                .overflow_y_scroll()
                .p(px(18.0))
                .flex()
                .flex_col()
                .gap(px(12.0));
            body = body.child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(10.0))
                    .child(change_request_glyph(
                        status::tone_of(item.snapshot.as_ref()),
                        None,
                        18.0,
                        cx,
                    ))
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(18.0))
                                    .line_height(px(25.0))
                                    .text_color(p.alias_label_primary)
                                    .child(SharedString::from(item.title.clone())),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(p.alias_label_tertiary)
                                    .child(SharedString::from(format!(
                                        "{}{}",
                                        item.repository,
                                        item.number.map(|n| format!(" · #{n}")).unwrap_or_default()
                                    ))),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(6.0))
                            .child(
                                div()
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(5.0))
                                    .bg(p.alias_interactive_bg_hover)
                                    .text_size(px(12.0))
                                    .text_color(p.alias_label_primary)
                                    .child(copy(&locale, "reviewPage.chat.new")),
                            )
                            .child(
                                div()
                                    .px(px(8.0))
                                    .py(px(4.0))
                                    .rounded(px(5.0))
                                    .border_1()
                                    .border_color(p.alias_border_l2)
                                    .text_size(px(12.0))
                                    .text_color(p.alias_label_secondary)
                                    .child(copy(&locale, "reviewPage.chat.openMain")),
                            ),
                    ),
            );
            if let Some(snapshot) = &item.snapshot {
                body = body.child(
                    div()
                        .flex()
                        .gap(px(10.0))
                        .text_size(px(12.0))
                        .text_color(p.alias_label_secondary)
                        .child(SharedString::from(format!(
                            "{} → {}",
                            snapshot.head_branch, snapshot.base_branch
                        )))
                        .child(
                            div()
                                .text_color(p.alias_code_diff_added)
                                .child(SharedString::from(format!("+{}", snapshot.additions))),
                        )
                        .child(
                            div()
                                .text_color(p.alias_code_diff_deleted)
                                .child(SharedString::from(format!("-{}", snapshot.deletions))),
                        ),
                );
                body = body.child(div().flex().flex_col().gap(px(4.0)).children(
                    snapshot.checks.iter().take(12).map(|check| {
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.0))
                            .child(check_glyph(check.state, 14.0, cx))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(p.alias_label_secondary)
                                    .child(SharedString::from(check.name.clone())),
                            )
                    }),
                ));
            }
            body.into_any_element()
        } else {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.alias_label_tertiary)
                .child(copy(&locale, "reviewPage.empty"))
                .into_any_element()
        };
        div()
            .id("forge-review-page")
            .track_focus(&self.focus)
            .tab_index(0)
            .focus_ring(cx)
            .size_full()
            .flex()
            .bg(p.alias_bg_base)
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                match event.keystroke.key.as_str() {
                    "j" | "arrowdown" => {
                        this.move_selection(1, cx);
                        window.prevent_default();
                    }
                    "k" | "arrowup" => {
                        this.move_selection(-1, cx);
                        window.prevent_default();
                    }
                    "/" => {
                        window.prevent_default();
                    }
                    _ => {}
                }
            }))
            .child(list)
            .child(
                div()
                    .id("review-detail-scroll")
                    .flex_1()
                    .flex()
                    .child(detail),
            )
    }
}

/// Archive-cleanup worktree settings row, preserving native switch semantics.
pub struct WorktreeSettingsView {
    pub retain_on_archive: bool,
    pub read_only: bool,
    pub saving: bool,
    pub locale: String,
}

impl WorktreeSettingsView {
    pub fn new(retain_on_archive: bool, read_only: bool, locale: impl Into<String>) -> Self {
        Self {
            retain_on_archive,
            read_only,
            saving: false,
            locale: locale.into(),
        }
    }
}

impl Render for WorktreeSettingsView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let enabled = !self.read_only && !self.saving;
        div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .py(px(7.0))
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(13.0))
                            .line_height(px(19.0))
                            .text_color(p.alias_label_primary)
                            .child(copy(&self.locale, "settings.retainOnArchive.title")),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .text_color(p.alias_label_tertiary)
                            .child(copy(&self.locale, "settings.retainOnArchive.description")),
                    ),
            )
            .child(
                div()
                    .id("worktree-retain-switch")
                    .w(px(34.0))
                    .h(px(20.0))
                    .rounded(px(10.0))
                    .cursor_pointer()
                    .bg(if self.retain_on_archive {
                        p.alias_label_primary_bluish
                    } else {
                        p.alias_bg_skeleton
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if enabled {
                            this.retain_on_archive = !this.retain_on_archive;
                            cx.notify();
                        }
                    }))
                    .child(
                        div()
                            .absolute()
                            .top(px(2.0))
                            .left(px(if self.retain_on_archive { 16.0 } else { 2.0 }))
                            .size(px(16.0))
                            .rounded(px(8.0))
                            .bg(p.alias_bg_base),
                    ),
            )
    }
}
