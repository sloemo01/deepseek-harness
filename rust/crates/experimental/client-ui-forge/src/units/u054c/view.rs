//! Native GPUI adapter of the changes tab chrome.
//!
//! Data loading, writes, host streams, plugin slots, and review composition are
//! owned by integration lanes behind action ports. This view implements the
//! complete local chrome state: source headers, responsive toolbar controls,
//! notices, file tree, file ordering/navigation, expansion, viewed marks,
//! unified/split/wrap presentation state, keyboard shortcuts, and exact layout
//! metrics from unit `u054b`.

use std::collections::{HashMap, HashSet};

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{self, App, Context, FocusHandle, KeyDownEvent, SharedString, Window};
use dsh_ui_prelude::{ActiveTheme, FocusRing, div, icon, px};

use super::model::{
    self, ChangesData, FileExpansionState, ViewedMarks, ViewedState, badge_of, file_index,
    shown_by, viewed_state_of,
};
use crate::units::u044::types::{ForgeBaseBranch, ForgeDiffFile, ForgeFileLayer, ForgeLensKeep};
use crate::units::u048a::changes_store::ChangesLens;
use crate::units::u048a::diff_rows::{self, DiffRow, DiffSegment, GapReveal};
use crate::units::u048a::file_tree::{
    ChangedFileNode, changed_file_tree, filter_file_tree, viewed_nodes,
};
use crate::units::u048a::locales;
use crate::units::u054b::styles;

fn interpolate(template: &str, params: &[(&str, &str)]) -> String {
    let mut text = template.to_string();
    for (name, value) in params {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

pub fn translate(locale: &str, key: &str, params: &[(&str, &str)]) -> String {
    interpolate(locales::copy(locale, key).unwrap_or(key), params)
}

fn copy(locale: &str, key: &str) -> SharedString {
    SharedString::from(translate(locale, key, &[]))
}

/// UI action the host integration must perform. They are queued rather than
/// hidden behind callbacks so the same view can be driven by GPUI now and by a
/// future browser/WASM adapter.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangesUiAction {
    Refresh,
    Reconnect,
    CreateChangeRequest,
    OpenLink(String),
    CopyPath(String),
    OpenFile(String),
    MarkViewed { path: String, viewed: bool },
    ChooseScope(super::model::ScopeChoice),
    ChooseBase(Option<ForgeBaseBranch>),
    ShowAllCommits,
    ChooseLens(ChangesLens),
    ClearFilterLens,
}

/// Visual/business inputs supplied by the host for one frame.
#[derive(Clone, Debug, Default)]
pub struct ChangesViewInput {
    pub data: Option<ChangesData>,
    pub loading: bool,
    pub disconnected: bool,
    pub failure: Option<model::RemoteFailure>,
    pub base: Option<ForgeBaseBranch>,
    pub checkout_head: Option<String>,
    pub checkout_root: Option<String>,
    pub repository_known: bool,
    pub open_change_request: bool,
    pub review_count: usize,
    pub review_disabled: bool,
    pub review_error: Option<String>,
    pub review_queue_error: Option<model::ReviewQueueError>,
    pub change_title: Option<String>,
    pub change_number: Option<u64>,
    pub change_url: Option<String>,
    pub kept: Option<HashMap<String, ForgeLensKeep>>,
    pub filter_lens_title: Option<String>,
    pub viewed_marks: ViewedMarks,
    pub host_viewed_unavailable: bool,
    pub host_viewed_saving: HashSet<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewBodyState {
    Loading,
    Disconnected,
    Failed,
    Empty,
    LensEmpty,
    Files,
}

/// File-tree placement controlled by the tree toolbar button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileTreePosition {
    Left,
    Right,
    Hidden,
}

/// Complete native changes tab state.
pub struct ChangesNativeView {
    pub input: ChangesViewInput,
    pub source_kind: model::SourceKind,
    pub scope: model::ScopeChoice,
    pub lens: ChangesLens,
    pub hide_tests: bool,
    pub split: bool,
    pub wrap: bool,
    pub tree_position: FileTreePosition,
    pub tree_query: String,
    pub tree_selected: Option<String>,
    pub collapsed_directories: HashSet<String>,
    pub expansion: FileExpansionState,
    pub actions: Vec<ChangesUiAction>,
    pub locale: String,
    focus: FocusHandle,
}

impl ChangesNativeView {
    pub fn new(
        source_kind: model::SourceKind,
        locale: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            input: ChangesViewInput::default(),
            source_kind,
            scope: model::ScopeChoice::Branch,
            lens: ChangesLens::All,
            hide_tests: false,
            split: true,
            wrap: true,
            tree_position: FileTreePosition::Left,
            tree_query: String::new(),
            tree_selected: None,
            collapsed_directories: HashSet::new(),
            expansion: FileExpansionState::default(),
            actions: Vec::new(),
            locale: locale.into(),
            focus: cx.focus_handle(),
        }
    }

    pub fn replace_input(&mut self, input: ChangesViewInput) {
        if let Some(data) = &input.data {
            self.expansion.load(data.files(), &input.viewed_marks);
        }
        self.input = input;
    }

    pub fn take_actions(&mut self) -> Vec<ChangesUiAction> {
        std::mem::take(&mut self.actions)
    }

    pub fn visible_files(&self) -> Vec<ForgeDiffFile> {
        self.input
            .data
            .as_ref()
            .map(|data| {
                data.files()
                    .iter()
                    .filter(|file| {
                        shown_by(file, &self.lens, self.hide_tests, self.input.kept.as_ref())
                    })
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn all_files(&self) -> Vec<ForgeDiffFile> {
        self.input
            .data
            .as_ref()
            .map(|data| data.files().to_vec())
            .unwrap_or_default()
    }

    pub fn body_state(&self) -> ViewBodyState {
        if self.input.data.is_none() {
            if self.input.disconnected {
                ViewBodyState::Disconnected
            } else if self.input.failure.is_some() {
                ViewBodyState::Failed
            } else {
                ViewBodyState::Loading
            }
        } else if self
            .input
            .data
            .as_ref()
            .is_some_and(|data| data.files().is_empty())
        {
            ViewBodyState::Empty
        } else if self.visible_files().is_empty() {
            ViewBodyState::LensEmpty
        } else {
            ViewBodyState::Files
        }
    }

    pub fn move_file_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        let files = self.visible_files();
        if files.is_empty() {
            return;
        }
        let current = self
            .tree_selected
            .as_deref()
            .and_then(|path| file_index(&files, path))
            .unwrap_or(0) as isize;
        let next = (current + delta).clamp(0, files.len() as isize - 1) as usize;
        let path = files[next].path.clone();
        self.tree_selected = Some(path.clone());
        self.expansion.jump(&path, None);
        cx.notify();
    }

    pub fn toggle_current_viewed(&mut self, cx: &mut Context<Self>) {
        let files = self.visible_files();
        let Some(path) = self
            .tree_selected
            .clone()
            .or_else(|| files.first().map(|file| file.path.clone()))
        else {
            return;
        };
        let Some(file) = files.iter().find(|file| file.path == path) else {
            return;
        };
        let viewed = viewed_state_of(&self.input.viewed_marks, &file.path, &file.digest)
            != ViewedState::Viewed;
        self.expansion.marked(&file.path, viewed);
        self.actions.push(ChangesUiAction::MarkViewed {
            path: file.path.clone(),
            viewed,
        });
        cx.notify();
    }

    fn flatten_tree(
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
                        Self::flatten_tree(children, depth + 1, collapsed, out)
                    }
                }
            }
        }
    }

    fn notice(text: String, action: Option<gpui::AnyElement>, cx: &App) -> gpui::AnyElement {
        let p = cx.theme().palette;
        let mut row = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(styles::NOTICE_GAP_PX))
            .py(px(styles::NOTICE_PADDING_Y_PX))
            .px(px(styles::NOTICE_PADDING_X_PX))
            .border_b(px(styles::NOTICE_BORDER_PX))
            .border_color(p.alias_border_l3)
            .bg(p.alias_card_fill)
            .text_color(p.alias_label_secondary)
            .child(
                icon("info-outline")
                    .size(14.0)
                    .color(p.alias_label_secondary),
            )
            .child(div().flex_1().min_w_0().child(SharedString::from(text)));
        if let Some(action) = action {
            row = row.child(div().ml_auto().flex_none().child(action));
        }
        row.into_any_element()
    }

    fn small_button(label: SharedString, enabled: bool, cx: &App) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .h(px(24.0))
            .px(px(8.0))
            .flex()
            .items_center()
            .rounded(px(5.0))
            .border_1()
            .border_color(p.alias_border_l2)
            .text_size(px(12.0))
            .text_color(if enabled {
                p.alias_label_primary
            } else {
                p.alias_label_tertiary
            })
            .cursor_pointer()
            .child(label)
    }

    fn tool_button(
        id: &'static str,
        _label: SharedString,
        glyph: &'static str,
        pressed: bool,
        enabled: bool,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Context<Self>) + 'static,
    ) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .id(id)
            .w(px(styles::TOOL_SIZE_PX))
            .h(px(styles::TOOL_SIZE_PX))
            .flex()
            .items_center()
            .justify_center()
            .rounded(px(5.0))
            .bg(if pressed {
                p.alias_interactive_bg_hover
            } else {
                gpui::Rgba::default()
            })
            .text_color(if enabled {
                if pressed {
                    p.alias_label_primary
                } else {
                    p.alias_label_secondary
                }
            } else {
                p.alias_label_tertiary
            })
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                if enabled {
                    action(this, cx);
                }
            }))
            .child(icon(glyph).size(styles::TOOL_ICON_SIZE_PX))
    }

    fn render_header(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let locale = self.locale.clone();
        let mut header = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(styles::HEADER_GAP_PX))
            .min_h(px(styles::HEADER_MIN_HEIGHT_PX))
            .pl(px(styles::HEADER_PADDING_LEFT_PX))
            .pr(px(styles::HEADER_PADDING_RIGHT_PX))
            .border_b(px(styles::HEADER_BORDER_PX))
            .border_color(p.alias_border_l3);
        match self.source_kind {
            model::SourceKind::Local => {
                if self.scope == model::ScopeChoice::Branch {
                    let head = self
                        .input
                        .checkout_head
                        .clone()
                        .unwrap_or_else(|| "HEAD".into());
                    header = header
                        .child(
                            icon("branch-outline")
                                .size(15.0)
                                .color(p.alias_label_secondary),
                        )
                        .child(
                            div()
                                .min_w(px(40.0))
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .font_family(cx.theme().typography.code_family.clone())
                                .text_color(p.alias_label_secondary)
                                .child(SharedString::from(head)),
                        )
                        .child(div().text_color(p.alias_label_tertiary).child("→"))
                        .child(
                            div()
                                .text_color(p.alias_label_primary)
                                .child(SharedString::from(
                                    self.input
                                        .base
                                        .as_ref()
                                        .map(|base| base.name.clone())
                                        .unwrap_or_else(|| {
                                            translate(&locale, "diff.base.automatic", &[])
                                        }),
                                )),
                        )
                        .child(
                            div()
                                .text_color(p.alias_label_tertiary)
                                .child(copy(&locale, "diff.base.uncommitted")),
                        );
                } else {
                    let note_key = match self.scope {
                        model::ScopeChoice::Uncommitted => "diff.scopeNote.uncommitted",
                        model::ScopeChoice::Unstaged => "diff.scopeNote.unstaged",
                        model::ScopeChoice::Staged => "diff.scopeNote.staged",
                        model::ScopeChoice::Branch => unreachable!(),
                    };
                    header = header
                        .child(
                            icon("files-diff-outline")
                                .size(15.0)
                                .color(p.alias_label_secondary),
                        )
                        .child(
                            div()
                                .text_color(p.alias_label_secondary)
                                .child(copy(&locale, note_key)),
                        );
                }
                let creatable = self.input.repository_known && !self.input.open_change_request;
                if self.scope == model::ScopeChoice::Branch || creatable {
                    header = header.child(div().ml_auto().flex().items_center().gap(px(4.0)).when(
                        creatable,
                        |row| {
                            row.child(
                                div()
                                    .id("create-change-request")
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.actions.push(ChangesUiAction::CreateChangeRequest);
                                        cx.notify();
                                    }))
                                    .child(Self::small_button(
                                        copy(&locale, "changes.local.create"),
                                        true,
                                        cx,
                                    )),
                            )
                        },
                    ));
                }
            }
            model::SourceKind::Change => {
                let title = self
                    .input
                    .change_title
                    .clone()
                    .or_else(|| self.input.change_url.clone())
                    .unwrap_or_default();
                header = header
                    .child(
                        icon("git-pull-request-outline")
                            .size(15.0)
                            .color(p.alias_label_secondary),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(styles::HEADER_TITLE_FONT_SIZE_PX))
                            .line_height(px(styles::HEADER_TITLE_LINE_HEIGHT_PX))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .child(SharedString::from(title)),
                    );
                if let Some(number) = self.input.change_number {
                    header = header.child(
                        div()
                            .flex_none()
                            .font_family(cx.theme().typography.code_family.clone())
                            .text_color(p.alias_label_tertiary)
                            .child(SharedString::from(translate(
                                &locale,
                                "change.number",
                                &[("number", &number.to_string())],
                            ))),
                    );
                }
                let review_label = if self.input.review_count > 0 {
                    format!(
                        "{} ({})",
                        translate(&locale, "review.submit", &[]),
                        self.input.review_count
                    )
                } else {
                    translate(&locale, "review.submit", &[])
                };
                header = header.child(div().ml_auto().flex().items_center().gap(px(4.0)).child(
                    Self::small_button(
                        SharedString::from(review_label),
                        !self.input.review_disabled,
                        cx,
                    ),
                ));
                if let Some(url) = self.input.change_url.clone() {
                    header = header.child(
                        div()
                            .id("open-change-url")
                            .w(px(styles::TOOL_SIZE_PX))
                            .h(px(styles::TOOL_SIZE_PX))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.actions.push(ChangesUiAction::OpenLink(url.clone()));
                                cx.notify();
                            }))
                            .child(
                                icon("right-up-outline")
                                    .size(14.0)
                                    .color(p.alias_label_secondary),
                            ),
                    );
                }
            }
        }
        header
    }

    fn render_toolbar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let locale = self.locale.clone();
        let files = self.visible_files();
        let all = self.all_files();
        let mut additions = 0u64;
        let mut deletions = 0u64;
        let mut viewed = 0usize;
        for file in &files {
            additions += file.additions;
            deletions += file.deletions;
            if viewed_state_of(&self.input.viewed_marks, &file.path, &file.digest)
                == ViewedState::Viewed
            {
                viewed += 1;
            }
        }
        let scope_key = match self.scope {
            model::ScopeChoice::Branch => "diff.scope.branch",
            model::ScopeChoice::Uncommitted => "diff.scope.uncommitted",
            model::ScopeChoice::Unstaged => "diff.scope.unstaged",
            model::ScopeChoice::Staged => "diff.scope.staged",
        };
        let any_expanded = files
            .iter()
            .any(|file| self.expansion.is_expanded(file, &self.input.viewed_marks));
        let expansion_label = copy(
            &locale,
            if any_expanded {
                "diff.collapseAll"
            } else {
                "diff.expandAll"
            },
        );
        let mut row = div()
            .flex()
            .flex_1()
            .items_center()
            .gap(px(styles::TOOLBAR_COLUMN_GAP_PX))
            .min_w_0()
            .min_h(px(styles::TOOLBAR_MAIN_MIN_HEIGHT_PX))
            .py(px(styles::TOOLBAR_MAIN_PADDING_Y_PX))
            .px(px(styles::TOOLBAR_MAIN_PADDING_X_PX));
        if self.source_kind == model::SourceKind::Local {
            row = row.child(
                div()
                    .id("scope-menu")
                    .h(px(styles::SELECT_HEIGHT_PX))
                    .px(px(styles::SELECT_PADDING_LEFT_PX))
                    .flex()
                    .items_center()
                    .gap(px(styles::SELECT_GAP_PX))
                    .rounded(px(5.0))
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.scope = match this.scope {
                            model::ScopeChoice::Uncommitted => model::ScopeChoice::Unstaged,
                            model::ScopeChoice::Unstaged => model::ScopeChoice::Staged,
                            model::ScopeChoice::Staged => model::ScopeChoice::Branch,
                            model::ScopeChoice::Branch => model::ScopeChoice::Uncommitted,
                        };
                        this.actions.push(ChangesUiAction::ChooseScope(this.scope));
                        cx.notify();
                    }))
                    .child(copy(&locale, scope_key))
                    .child(
                        icon("chevron-down-outline")
                            .size(12.0)
                            .color(p.alias_label_secondary),
                    ),
            );
        }
        row =
            row.child(div().flex_none().text_color(p.alias_label_secondary).child(
                SharedString::from(translate(
                    &locale,
                    "diff.allFiles",
                    &[("count", &files.len().to_string())],
                )),
            ))
            .child(
                div()
                    .id("hide-tests")
                    .flex_none()
                    .cursor_pointer()
                    .text_color(if self.hide_tests {
                        p.alias_label_primary
                    } else {
                        p.alias_label_secondary
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.hide_tests = !this.hide_tests;
                        if this.hide_tests && this.lens == ChangesLens::Layer(ForgeFileLayer::Test)
                        {
                            this.lens = ChangesLens::All;
                        }
                        cx.notify();
                    }))
                    .child(copy(&locale, "tests.hide")),
            )
            .child(div().flex_1())
            .child(
                div()
                    .flex_none()
                    .text_color(p.alias_label_secondary)
                    .child(SharedString::from(translate(
                        &locale,
                        "viewed.count",
                        &[
                            ("viewed", &viewed.to_string()),
                            ("total", &files.len().to_string()),
                        ],
                    ))),
            )
            .child(
                div()
                    .flex_none()
                    .font_family(cx.theme().typography.code_family.clone())
                    .child(SharedString::from(format!("+{additions}")))
                    .text_color(p.alias_state_success_primary),
            )
            .child(
                div()
                    .flex_none()
                    .font_family(cx.theme().typography.code_family.clone())
                    .child(SharedString::from(format!("-{deletions}")))
                    .text_color(p.alias_state_error_primary),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(styles::TOOLS_GAP_PX))
                    .child(Self::tool_button(
                        "refresh",
                        copy(&locale, "diff.refresh"),
                        "refresh-outline",
                        false,
                        true,
                        cx,
                        |this, cx| {
                            this.actions.push(ChangesUiAction::Refresh);
                            cx.notify();
                        },
                    ))
                    .child(Self::tool_button(
                        "expand-all",
                        expansion_label,
                        "chevrons-up-down-outline",
                        any_expanded,
                        !files.is_empty(),
                        cx,
                        move |this, cx| {
                            let files = this.visible_files();
                            let expanded = !files.iter().any(|file| {
                                this.expansion.is_expanded(file, &this.input.viewed_marks)
                            });
                            this.expansion.set_all(&files, expanded);
                            cx.notify();
                        },
                    ))
                    .child(Self::tool_button(
                        "split",
                        copy(&locale, "diff.splitAria"),
                        "compare-split-outline",
                        self.split,
                        true,
                        cx,
                        |this, cx| {
                            this.split = !this.split;
                            cx.notify();
                        },
                    ))
                    .child(Self::tool_button(
                        "wrap",
                        copy(&locale, "diff.wrapAria"),
                        if self.wrap {
                            "nowrap-fill"
                        } else {
                            "wrap-fill"
                        },
                        self.wrap,
                        true,
                        cx,
                        |this, cx| {
                            this.wrap = !this.wrap;
                            cx.notify();
                        },
                    ))
                    .child(Self::tool_button(
                        "tree-toggle",
                        copy(&locale, "diff.fileTree"),
                        "workspace-tree-outline",
                        self.tree_position != FileTreePosition::Hidden,
                        !all.is_empty(),
                        cx,
                        |this, cx| {
                            this.tree_position = match this.tree_position {
                                FileTreePosition::Left => FileTreePosition::Right,
                                FileTreePosition::Right => FileTreePosition::Hidden,
                                FileTreePosition::Hidden => FileTreePosition::Left,
                            };
                            cx.notify();
                        },
                    )),
            );
        div()
            .flex()
            .flex_none()
            .border_b(px(styles::TOOLBAR_BORDER_PX))
            .border_color(p.alias_border_l3)
            .child(row)
    }

    fn diff_row(line: &DiffRow, wrap: bool, cx: &App) -> gpui::AnyElement {
        let p = cx.theme().palette;
        let (background, marker, sign, old, new, text) = match line {
            DiffRow::Add { new, text, .. } => (
                p.alias_file_diff_added_bg,
                p.alias_file_diff_added_marker,
                "+",
                String::new(),
                new.to_string(),
                text.clone(),
            ),
            DiffRow::Del { old, text, .. } => (
                p.alias_file_diff_deleted_bg,
                p.alias_file_diff_deleted_marker,
                "-",
                old.to_string(),
                String::new(),
                text.clone(),
            ),
            DiffRow::Context { old, new, text } => (
                gpui::Rgba::default(),
                p.alias_border_l1,
                " ",
                old.to_string(),
                new.to_string(),
                text.clone(),
            ),
        };
        let mut text_cell = div()
            .flex_1()
            .min_w_0()
            .pl(px(styles::DIFF_TEXT_PADDING_LEFT_PX))
            .pr(px(styles::DIFF_TEXT_PADDING_RIGHT_PX))
            .child(SharedString::from(text));
        if !wrap {
            text_cell = text_cell.whitespace_nowrap();
        }
        div()
            .flex()
            .min_h(px(styles::DIFF_LINE_HEIGHT_PX))
            .line_height(px(styles::DIFF_LINE_HEIGHT_PX))
            .bg(background)
            .child(
                div()
                    .w(px(52.0))
                    .pr(px(styles::DIFF_NUMBER_PADDING_RIGHT_PX))
                    .text_right()
                    .text_color(marker)
                    .child(SharedString::from(old)),
            )
            .child(
                div()
                    .w(px(52.0))
                    .pr(px(styles::DIFF_NUMBER_PADDING_RIGHT_PX))
                    .text_right()
                    .text_color(marker)
                    .child(SharedString::from(new)),
            )
            .child(
                div()
                    .w(px(20.0))
                    .text_center()
                    .text_color(marker)
                    .child(sign),
            )
            .child(text_cell)
            .into_any_element()
    }

    fn render_file(
        &mut self,
        file: ForgeDiffFile,
        index: usize,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let p = cx.theme().palette;
        let locale = self.locale.clone();
        let expanded = self.expansion.is_expanded(&file, &self.input.viewed_marks);
        let state = viewed_state_of(&self.input.viewed_marks, &file.path, &file.digest);
        let badge = self
            .input
            .data
            .as_ref()
            .map(|data| badge_of(&file, data, &|key, params| translate(&locale, key, params)));
        let path = file.path.clone();
        let digest = file.digest.clone();
        let mut header = div()
            .flex()
            .items_center()
            .gap(px(styles::FILE_HEADER_GAP_PX))
            .min_h(px(styles::FILE_HEADER_MIN_HEIGHT_PX))
            .pl(px(styles::FILE_HEADER_PADDING_LEFT_PX))
            .pr(px(styles::FILE_HEADER_PADDING_RIGHT_PX))
            .when(expanded, |this| this.border_b_1())
            .border_color(p.alias_border_l3)
            .bg(p.alias_interactive_bg_hover)
            .child(
                icon(if expanded {
                    "chevron-down-outline"
                } else {
                    "chevron-right-outline"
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
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(SharedString::from(file.path.clone())),
            );
        if let Some(badge) = badge.filter(|badge| !badge.is_empty()) {
            header = header.child(
                div()
                    .max_w(px(240.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .px(px(styles::BADGE_PADDING_X_PX))
                    .rounded(px(styles::BADGE_RADIUS_PX))
                    .bg(p.alias_card_fill)
                    .text_size(px(styles::BADGE_FONT_SIZE_PX))
                    .line_height(px(styles::BADGE_LINE_HEIGHT_PX))
                    .text_color(p.alias_label_secondary)
                    .child(SharedString::from(badge)),
            );
        }
        header = header
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(p.alias_code_diff_added)
                    .child(SharedString::from(format!("+{}", file.additions))),
            )
            .child(
                div()
                    .text_size(px(11.0))
                    .text_color(p.alias_code_diff_deleted)
                    .child(SharedString::from(format!("-{}", file.deletions))),
            )
            .child(
                div()
                    .id(SharedString::from(format!("viewed-{index}")))
                    .h(px(styles::VIEWED_HEIGHT_PX))
                    .px(px(styles::VIEWED_PADDING_RIGHT_PX))
                    .flex()
                    .items_center()
                    .gap(px(styles::VIEWED_GAP_PX))
                    .rounded(px(5.0))
                    .border_1()
                    .border_color(p.alias_border_l2)
                    .bg(if state == ViewedState::Viewed {
                        p.alias_interactive_bg_hover
                    } else {
                        gpui::Rgba::default()
                    })
                    .text_color(
                        if self.input.host_viewed_unavailable
                            || self.input.host_viewed_saving.contains(&file.path)
                        {
                            p.alias_label_tertiary
                        } else {
                            p.alias_label_secondary
                        },
                    )
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let next = viewed_state_of(&this.input.viewed_marks, &path, &digest)
                            != ViewedState::Viewed;
                        this.expansion.marked(&path, next);
                        this.actions.push(ChangesUiAction::MarkViewed {
                            path: path.clone(),
                            viewed: next,
                        });
                        cx.notify();
                    }))
                    .child(
                        icon(if state == ViewedState::Viewed {
                            "check-circle-fill"
                        } else {
                            "circle-outline"
                        })
                        .size(12.0),
                    )
                    .child(copy(&locale, "viewed.label")),
            );
        let toggle_path = file.path.clone();
        let mut body = div().flex().flex_col();
        if expanded {
            if file.binary {
                body = body.child(
                    div()
                        .min_h(px(styles::GAP_MIN_HEIGHT_PX))
                        .px(px(styles::GAP_PADDING_X_PX))
                        .flex()
                        .items_center()
                        .bg(p.alias_card_fill)
                        .text_color(p.alias_label_tertiary)
                        .child(copy(&locale, "diff.binary")),
                );
            } else if file.oversized {
                body = body.child(
                    div()
                        .min_h(px(styles::GAP_MIN_HEIGHT_PX))
                        .px(px(styles::GAP_PADDING_X_PX))
                        .flex()
                        .items_center()
                        .bg(p.alias_card_fill)
                        .text_color(p.alias_label_tertiary)
                        .child(copy(&locale, "diff.fileTooLarge")),
                );
            } else {
                let segments = diff_rows::segments_of(
                    &file,
                    None,
                    &HashMap::<usize, GapReveal>::new(),
                    &HashSet::new(),
                );
                for segment in segments {
                    match segment {
                        DiffSegment::Rows { rows } => {
                            if self.split {
                                for pair in diff_rows::split_rows(&rows) {
                                    body = body.child(
                                        div()
                                            .flex()
                                            .min_h(px(styles::DIFF_LINE_HEIGHT_PX))
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .child(
                                                        pair.left
                                                            .map(|cell| {
                                                                SharedString::from(format!(
                                                                    "{} {}",
                                                                    cell.no, cell.text
                                                                ))
                                                            })
                                                            .unwrap_or_default(),
                                                    )
                                                    .text_color(p.alias_label_secondary),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .border_l(px(styles::SPLIT_CELL_BORDER_PX))
                                                    .border_color(p.alias_border_l3)
                                                    .child(
                                                        pair.right
                                                            .map(|cell| {
                                                                SharedString::from(format!(
                                                                    "{} {}",
                                                                    cell.no, cell.text
                                                                ))
                                                            })
                                                            .unwrap_or_default(),
                                                    ),
                                            ),
                                    );
                                }
                            } else {
                                body = body.children(
                                    rows.iter().map(|row| Self::diff_row(row, self.wrap, cx)),
                                );
                            }
                        }
                        DiffSegment::Gap { count, .. } => {
                            body = body.child(
                                div()
                                    .min_h(px(styles::GAP_MIN_HEIGHT_PX))
                                    .px(px(styles::GAP_PADDING_X_PX))
                                    .flex()
                                    .items_center()
                                    .bg(p.alias_card_fill)
                                    .text_color(p.alias_label_tertiary)
                                    .child(SharedString::from(translate(
                                        &locale,
                                        "diff.unchanged",
                                        &[("count", &count.unwrap_or(0).to_string())],
                                    ))),
                            );
                        }
                        DiffSegment::Folded { hunks } => {
                            body = body.child(
                                div()
                                    .min_h(px(styles::GAP_MIN_HEIGHT_PX))
                                    .px(px(styles::GAP_PADDING_X_PX))
                                    .flex()
                                    .items_center()
                                    .bg(p.alias_card_fill)
                                    .text_color(p.alias_label_secondary)
                                    .child(SharedString::from(format!(
                                        "{} hunks folded",
                                        hunks.len()
                                    ))),
                            );
                        }
                    }
                }
            }
        }
        div()
            .mb(px(styles::FILE_GAP_PX))
            .border_1()
            .border_color(p.alias_border_l4)
            .rounded(px(10.0))
            .overflow_hidden()
            .bg(p.alias_bg_base)
            .child(
                div()
                    .id(SharedString::from(format!("file-header-{index}")))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.expansion.chosen.insert(toggle_path.clone(), !expanded);
                        cx.notify();
                    }))
                    .child(header),
            )
            .child(body)
            .into_any_element()
    }

    fn render_tree(&mut self, width: f32, cx: &mut Context<Self>) -> gpui::AnyElement {
        let p = cx.theme().palette;
        let files = self.visible_files();
        let tree = filter_file_tree(&changed_file_tree(&files), &self.tree_query);
        let dimmed = viewed_nodes(
            &tree,
            &self
                .input
                .viewed_marks
                .keys()
                .cloned()
                .collect::<HashSet<_>>(),
        );
        let mut rows = Vec::new();
        Self::flatten_tree(&tree, 0, &self.collapsed_directories, &mut rows);
        div()
            .w(px(width))
            .flex_none()
            .border_r_1()
            .border_color(p.alias_border_l3)
            .bg(p.alias_bg_layer_1)
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(36.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .border_b_1()
                    .border_color(p.alias_border_l3)
                    .text_color(p.alias_label_secondary)
                    .child(copy(&self.locale, "diff.fileTree")),
            )
            .child(
                div()
                    .id("tree-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .py(px(4.0))
                    .children(rows.into_iter().enumerate().map(
                        |(index, (path, name, depth, directory))| {
                            let selected = self.tree_selected.as_deref() == Some(path.as_str());
                            let subdued = dimmed.contains(&path);
                            let color = if selected {
                                p.alias_label_primary
                            } else if subdued {
                                p.alias_label_tertiary
                            } else {
                                p.alias_label_secondary
                            };
                            div()
                                .id(SharedString::from(format!("tree-row-{index}")))
                                .h(px(24.0))
                                .pl(px(8.0 + depth as f32 * 14.0))
                                .pr(px(8.0))
                                .flex()
                                .items_center()
                                .cursor_pointer()
                                .bg(if selected {
                                    p.alias_interactive_bg_hover
                                } else {
                                    gpui::Rgba::default()
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if directory {
                                        if !this.collapsed_directories.insert(path.clone()) {
                                            this.collapsed_directories.remove(&path);
                                        }
                                    } else {
                                        this.tree_selected = Some(path.clone());
                                        this.expansion.jump(&path, None);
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
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_ellipsis()
                                        .text_color(color)
                                        .child(SharedString::from(name)),
                                )
                        },
                    )),
            )
            .into_any_element()
    }
}

impl Render for ChangesNativeView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let locale = self.locale.clone();
        let body_state = self.body_state();
        let mut root = div()
            .id("forge-changes-root")
            .track_focus(&self.focus)
            .tab_index(0)
            .focus_ring(cx)
            .size_full()
            .min_h_0()
            .flex()
            .flex_col()
            .bg(p.alias_bg_base)
            .text_color(p.alias_label_primary)
            .text_size(px(styles::ROOT_FONT_SIZE_PX))
            .line_height(px(styles::ROOT_LINE_HEIGHT_PX))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers.alt
                    || event.keystroke.modifiers.control
                    || event.keystroke.modifiers.platform
                {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "arrowright" => {
                        this.move_file_selection(1, cx);
                        window.prevent_default();
                    }
                    "arrowleft" => {
                        this.move_file_selection(-1, cx);
                        window.prevent_default();
                    }
                    "v" if !event.keystroke.modifiers.shift => {
                        this.toggle_current_viewed(cx);
                        window.prevent_default();
                    }
                    _ => {}
                }
            }))
            .child(self.render_header(cx));

        if let Some(error) = self.input.review_error.clone() {
            root = root.child(Self::notice(error, None, cx));
        }
        root = root.child(self.render_toolbar(cx));

        if let Some(failure) = self.input.failure.clone() {
            let base_failure = model::base_failure_of(
                Some(&failure.code),
                self.input.base.as_ref(),
                &|key, params| translate(&locale, key, params),
            );
            let text = base_failure.unwrap_or_else(|| {
                translate(
                    &locale,
                    model::failure_key(&failure.code).unwrap_or("diff.error"),
                    &[],
                )
            });
            root = root.child(Self::notice(text, None, cx));
        }
        if let Some(data) = &self.input.data {
            match data {
                ChangesData::Change {
                    local_ahead: Some(count),
                    ..
                } if *count > 0 => {
                    root = root.child(Self::notice(
                        translate(&locale, "diff.stale", &[("count", &count.to_string())]),
                        None,
                        cx,
                    ));
                }
                ChangesData::Local { omitted, .. } if *omitted > 0 => {
                    root = root.child(Self::notice(
                        translate(&locale, "diff.omitted", &[("count", &omitted.to_string())]),
                        None,
                        cx,
                    ));
                }
                _ => {}
            }
        }

        let body: gpui::AnyElement = match body_state {
            ViewBodyState::Disconnected => div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .p(px(24.0))
                .text_color(p.alias_label_secondary)
                .child(copy(&locale, "stream.failed"))
                .child(
                    div()
                        .id("reconnect")
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.actions.push(ChangesUiAction::Reconnect);
                            cx.notify();
                        }))
                        .child(Self::small_button(copy(&locale, "retry"), true, cx)),
                )
                .into_any_element(),
            ViewBodyState::Loading => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.alias_label_secondary)
                .child(copy(&locale, "diff.loading"))
                .into_any_element(),
            ViewBodyState::Failed => div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .p(px(24.0))
                .text_color(p.alias_label_secondary)
                .child(copy(&locale, "diff.error"))
                .into_any_element(),
            ViewBodyState::Empty => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.alias_label_secondary)
                .child(copy(&locale, "diff.empty"))
                .into_any_element(),
            ViewBodyState::LensEmpty => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_color(p.alias_label_secondary)
                .child(copy(&locale, "lens.empty"))
                .into_any_element(),
            ViewBodyState::Files => {
                let files = self.visible_files();
                div()
                    .id("forge-changes-scroll")
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p(px(styles::FILES_INSET_PX))
                    .children(
                        files
                            .into_iter()
                            .enumerate()
                            .map(|(index, file)| self.render_file(file, index, cx)),
                    )
                    .into_any_element()
            }
        };

        let tree = if self.tree_position != FileTreePosition::Hidden && !self.all_files().is_empty()
        {
            Some(self.render_tree(230.0, cx))
        } else {
            None
        };
        let mut body_row = div().flex().flex_1().min_h_0();
        match self.tree_position {
            FileTreePosition::Left => {
                if let Some(tree) = tree {
                    body_row = body_row.child(tree);
                }
                body_row = body_row.child(body);
            }
            FileTreePosition::Right => {
                body_row = body_row.child(body);
                if let Some(tree) = tree {
                    body_row = body_row.child(tree);
                }
            }
            FileTreePosition::Hidden => {
                body_row = body_row.child(body);
            }
        }
        root.child(body_row)
    }
}
