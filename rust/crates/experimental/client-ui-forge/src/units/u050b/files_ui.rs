//! Native GPUI changed-file navigation surface.

use std::collections::{HashMap, HashSet};

use dsh_ui_prelude::composer::{ComposerInput, ComposerInputEvent, Draft};
use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{
    self, Context, EventEmitter, KeyDownEvent, SharedString, Subscription, Window, anchored,
    deferred, point, px,
};
use dsh_ui_prelude::{ActiveTheme, FocusRing, div, icon};

use super::changed_files::{
    ChangedFilesMenuModel, ChangedFilesState, changed_files_model, changed_files_trigger_label,
    directory_expanded,
};
use super::styles::changed_files as css;
use crate::units::u044::types::ForgeDiffFile;
use crate::units::u048a::file_tree::ChangedFileNode;
use crate::units::u048a::locales;

fn copy(locale: &str, key: &str) -> SharedString {
    SharedString::from(locales::copy(locale, key).unwrap_or(key).to_string())
}
fn text(locale: &str, key: &str, values: &[(&str, String)]) -> SharedString {
    let mut out = locales::copy(locale, key).unwrap_or(key).to_string();
    for (key, value) in values {
        out = out.replace(&format!("{{{key}}}"), value);
    }
    SharedString::from(out)
}

#[derive(Clone, Debug)]
pub enum ChangedFilesEvent {
    Filter(String),
    Toggle(String),
    Jump(String),
}
impl EventEmitter<ChangedFilesEvent> for ChangedFilesView {}
impl EventEmitter<ChangedFilesEvent> for ChangedFilesMenuView {}

fn counts(file: &ForgeDiffFile, locale: &str, cx: &gpui::App) -> gpui::Div {
    let p = cx.theme().palette;
    if file.binary {
        return div()
            .flex_none()
            .text_size(px(11.0))
            .text_color(p.alias_label_tertiary)
            .child(copy(locale, "diff.binaryLabel"));
    }
    div()
        .flex_none()
        .flex()
        .gap(px(5.0))
        .text_size(px(11.0))
        .child(
            div()
                .text_color(p.alias_code_diff_added)
                .child(SharedString::from(format!("+{}", file.additions))),
        )
        .child(
            div()
                .text_color(p.alias_code_diff_deleted)
                .child(SharedString::from(format!("−{}", file.deletions))),
        )
}

/// Searchable directory navigation without reading file contents.
pub struct ChangedFilesView {
    pub files: Vec<ForgeDiffFile>,
    pub state: ChangedFilesState,
    pub thread_counts: HashMap<String, usize>,
    pub viewed: HashSet<String>,
    pub locale: String,
    pub menu: bool,
    search: gpui::Entity<ComposerInput>,
    _search_events: Subscription,
}

impl ChangedFilesView {
    pub fn new(
        files: Vec<ForgeDiffFile>,
        state: ChangedFilesState,
        locale: impl Into<String>,
        menu: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let locale = locale.into();
        let placeholder = locales::copy(&locale, "diff.filterFiles")
            .unwrap_or("Filter files")
            .to_string();
        let initial = state.query.clone();
        let search = cx.new(|cx| ComposerInput::new(Draft::new(&initial), placeholder, cx));
        let events = cx.subscribe(&search, |this, input, event, cx| {
            if matches!(event, ComposerInputEvent::DraftChanged) {
                let query = input.read(cx).draft().text().to_owned();
                this.state.query = query.clone();
                cx.emit(ChangedFilesEvent::Filter(query));
                cx.notify();
            }
        });
        Self {
            files,
            state,
            thread_counts: HashMap::new(),
            viewed: HashSet::new(),
            locale,
            menu,
            search,
            _search_events: events,
        }
    }

    fn row(
        &self,
        node: &ChangedFileNode,
        depth: usize,
        done: &HashSet<String>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let p = cx.theme().palette;
        let directory = matches!(node, ChangedFileNode::Directory { .. });
        let expanded = directory_expanded(node, &self.state);
        let path = node.path().to_string();
        let selected = !directory && self.state.selected.as_deref() == Some(node.path());
        let viewed = done.contains(node.path());
        let threads = if directory {
            0
        } else {
            self.thread_counts.get(node.path()).copied().unwrap_or(0)
        };
        let indent = css::INDENT_BASE + depth as f32 * css::INDENT_DEPTH;
        let toggle_path = path.clone();
        let jump_path = path.clone();
        let mut row = div()
            .id(SharedString::from(format!("forge-file-row-{path}")))
            .flex()
            .items_center()
            .gap(px(css::ROW_GAP))
            .w_full()
            .min_w_0()
            .min_h(px(css::ROW_MIN_HEIGHT))
            .py(px(css::ROW_PADDING_BLOCK))
            .pr(px(css::ROW_PADDING_INLINE))
            .pl(px(indent))
            .rounded(px(5.0))
            .cursor_pointer()
            .text_size(px(css::FONT_SIZE))
            .text_color(if viewed {
                p.alias_label_tertiary
            } else {
                p.alias_label_primary
            })
            .when(selected, |row| row.bg(p.alias_interactive_bg_hover))
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
            .focus_ring_inset(cx)
            .on_click(cx.listener(move |_, _, _, cx| {
                if directory {
                    cx.emit(ChangedFilesEvent::Toggle(toggle_path.clone()));
                } else {
                    cx.emit(ChangedFilesEvent::Jump(jump_path.clone()));
                }
            }))
            .on_key_down(cx.listener(move |_, event: &KeyDownEvent, _, cx| {
                if !directory {
                    return;
                }
                let key = event.keystroke.key.as_str();
                let right = key == "arrowright" || key == "ArrowRight";
                let left = key == "arrowleft" || key == "ArrowLeft";
                if (right && !expanded) || (left && expanded) {
                    cx.emit(ChangedFilesEvent::Toggle(path.clone()));
                    cx.stop_propagation();
                }
            }))
            .child(div().flex_none().w(px(12.0)).children(directory.then(|| {
                icon("chevron-down-outline")
                    .size(12.0)
                    .color(p.alias_label_secondary)
            })))
            .child(
                icon(if directory {
                    "folder-close"
                } else {
                    "code-outline"
                })
                .size(14.0)
                .color(if viewed {
                    p.alias_label_tertiary
                } else {
                    p.alias_label_secondary
                }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(SharedString::from(node.name().to_string())),
            );
        if threads > 0 {
            row = row.child(
                div()
                    .flex_none()
                    .min_w(px(16.0))
                    .px(px(5.0))
                    .rounded(px(4.0))
                    .bg(gpui::Hsla::from(p.alias_label_primary_bluish).alpha(0.12))
                    .text_align(gpui::TextAlign::Center)
                    .text_size(px(css::THREAD_COUNT_SIZE))
                    .line_height(px(css::THREAD_COUNT_LINE_HEIGHT))
                    .text_color(p.alias_label_primary_bluish)
                    .child(SharedString::from(threads.to_string())),
            );
        }
        if let ChangedFileNode::File { file, .. } = node {
            row = row.child(counts(file, &self.locale, cx));
        }
        let mut out = div().flex().flex_col().child(row);
        if directory && expanded {
            out = out.children(
                node.children()
                    .iter()
                    .map(|child| self.row(child, depth + 1, done, cx)),
            );
        }
        out.into_any_element()
    }
}

impl Render for ChangedFilesView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let model = changed_files_model(&self.files, &self.state, &self.viewed);
        let rows: Vec<gpui::AnyElement> = if model.nodes.is_empty() {
            vec![
                div()
                    .px(px(8.0))
                    .py(px(12.0))
                    .text_color(p.alias_label_secondary)
                    .child(copy(&self.locale, "diff.noMatchingFiles"))
                    .into_any_element(),
            ]
        } else {
            model
                .nodes
                .iter()
                .map(|node| self.row(node, 0, &model.done, cx))
                .collect()
        };
        div()
            .id("forge-file-tree")
            .w_full()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .text_size(px(css::FONT_SIZE))
            .text_color(p.alias_label_primary)
            .child(div().p(px(css::SEARCH_PADDING)).child(self.search.clone()))
            .child(
                div()
                    .id("forge-file-tree-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .px(px(4.0))
                    .pb(px(6.0))
                    .children(rows),
            )
    }
}

/// Toolbar entry opening the same navigation as a dense overlay menu.
pub struct ChangedFilesMenuView {
    pub inner: gpui::Entity<ChangedFilesView>,
    pub visible: bool,
    pub loading: bool,
    pub model: ChangedFilesMenuModel,
    locale: String,
    _events: Subscription,
}

impl ChangedFilesMenuView {
    pub fn new(
        inner: gpui::Entity<ChangedFilesView>,
        visible: bool,
        loading: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let locale = inner.read(cx).locale.clone();
        let events = cx.subscribe(&inner, |_, _, event, cx| {
            cx.emit(event.clone());
        });
        Self {
            inner,
            visible,
            loading,
            model: ChangedFilesMenuModel::default(),
            locale,
            _events: events,
        }
    }
}

impl Render for ChangedFilesMenuView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let count = self.inner.read(cx).files.len();
        let shown = self.model.shown(self.visible);
        let label = changed_files_trigger_label(
            self.loading,
            count,
            || {
                locales::copy(&self.locale, "diff.allFilesLoading")
                    .unwrap_or("All files")
                    .into()
            },
            |count| {
                locales::copy(&self.locale, "diff.allFiles")
                    .unwrap_or("All files ({count})")
                    .replace("{count}", &count.to_string())
            },
        );
        let trigger = div()
            .id("forge-files-trigger")
            .flex()
            .items_center()
            .gap(px(4.0))
            .h(px(css::TRIGGER_HEIGHT))
            .px(px(8.0))
            .rounded(px(5.0))
            .cursor_pointer()
            .text_color(if count == 0 {
                p.alias_label_tertiary
            } else {
                p.alias_label_primary
            })
            .when(count == 0, |trigger| trigger.opacity(0.65))
            .when(count > 0, |trigger| {
                trigger.hover(move |style| style.bg(p.alias_interactive_bg_hover))
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                if count > 0 {
                    this.model.toggle();
                    cx.notify();
                }
            }))
            .child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(SharedString::from(label)),
            )
            .child(icon("chevron-down-outline").size(12.0));
        let mut root = div().relative().min_w_0().max_w_full().child(trigger);
        if shown {
            let menu = div()
                .w(px(css::MENU_WIDTH))
                .h(px(420.0))
                .rounded(px(7.0))
                .border(px(0.5))
                .border_color(p.alias_border_l2)
                .bg(p.alias_bg_layer_1)
                .shadow(cx.theme().elevation_panel(p.alias_border_l2))
                .child(self.inner.clone());
            root = root.child(
                deferred(
                    anchored()
                        .position(point(px(0.0), px(css::TRIGGER_HEIGHT + 2.0)))
                        .snap_to_window_with_margin(px(12.0))
                        .child(menu),
                )
                .with_priority(3),
            );
        }
        root
    }
}
