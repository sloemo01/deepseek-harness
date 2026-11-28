//! GPUI file navigator body and search input chrome.

use dsh_ui_prelude::gpui::{
    Context, FocusHandle, KeyDownEvent, MouseButton, Render, SharedString, Window, div, prelude::*,
    px,
};
use dsh_ui_prelude::locale::Catalog;
use dsh_ui_prelude::{ActiveTheme, Locale, icon};

use super::controller::FilesController;
use super::locales;
use super::model::EntryKind;

fn locale(cx: &dsh_ui_prelude::gpui::App) -> Locale {
    cx.try_global::<Catalog>()
        .map_or(Locale::En, |catalog| catalog.locale())
}

pub fn files_copy(
    cx: &dsh_ui_prelude::gpui::App,
    key: &str,
    args: &[(&str, &str)],
) -> SharedString {
    locales::copy(locale(cx), key, args).into()
}

/// Native file navigator. The controller supplies host-normalized rows; this
/// view owns click selection, disclosure expansion, search editing, keyboard
/// behavior, hover and exact theme layering.
pub struct FilesNavigatorView {
    pub controller: FilesController,
    focus: FocusHandle,
    editing_search: bool,
}

impl FilesNavigatorView {
    pub fn new(controller: FilesController, cx: &mut Context<Self>) -> Self {
        Self {
            controller,
            focus: cx.focus_handle(),
            editing_search: false,
        }
    }

    fn search_row(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let query = self.controller.state().query.clone();
        div()
            .flex()
            .items_center()
            .h(px(28.0))
            .mx(px(8.0))
            .mt(px(8.0))
            .px(px(6.0))
            .gap(px(5.0))
            .rounded(px(6.0))
            .bg(p.alias_bg_layer_1)
            .border_1()
            .border_color(p.alias_border_l1)
            .track_focus(&self.focus)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, _cx| {
                    this.editing_search = true;
                    // Focus transfer is supplied by the window-level input carrier.
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                let key = event.keystroke.key.as_str();
                match key {
                    "escape" => {
                        if this.controller.state().query.is_empty() {
                            this.editing_search = false;
                        } else {
                            this.controller.set_query("");
                        }
                    }
                    "backspace" => {
                        let mut value = this.controller.state().query.clone();
                        value.pop();
                        this.controller.set_query(&value);
                    }
                    _ if event.keystroke.modifiers.control
                        || event.keystroke.modifiers.platform =>
                    {
                        if key.eq_ignore_ascii_case("v") {
                            if let Some(item) =
                                cx.read_from_clipboard().and_then(|item| item.text())
                            {
                                let mut value = this.controller.state().query.clone();
                                value.push_str(&item);
                                this.controller.set_query(&value);
                            }
                        }
                    }
                    _ if key.len() == 1 && !key.chars().next().is_some_and(|c| c.is_control()) => {
                        let mut value = this.controller.state().query.clone();
                        value.push_str(key);
                        this.controller.set_query(&value);
                    }
                    _ => {}
                }
                cx.notify();
            }))
            .child(icon("search-outline").size(13.0))
            .child(if query.is_empty() {
                SharedString::from(files_copy(cx, "searchPlaceholder", &[]))
            } else {
                SharedString::from(query)
            })
    }
}

impl Render for FilesNavigatorView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let state_open = self.controller.state().open;
        let width = self.controller.state().width;
        let mut root = div()
            .h_full()
            .w(px(if state_open { width } else { 0.0 }))
            .when(!state_open, |this| this.overflow_hidden())
            .flex()
            .flex_col()
            .bg(p.alias_bg_base)
            .border_r_1()
            .border_color(p.alias_border_l1)
            .text_color(p.alias_label_primary)
            .text_size(px(13.0));
        if !state_open {
            return root;
        }
        root = root.child(self.search_row(cx));
        let rows = self.controller.rows();
        let mut list = div().flex().flex_col().flex_1().min_h_0().py(px(4.0));
        if rows.is_empty() {
            list = list.child(
                div()
                    .px(px(14.0))
                    .py(px(12.0))
                    .text_color(p.alias_label_secondary)
                    .child(files_copy(
                        cx,
                        if self.controller.state().query.is_empty() {
                            "empty"
                        } else {
                            "searchEmpty"
                        },
                        &[],
                    )),
            );
        } else {
            for row in rows {
                let path = row.path.clone();
                let icon_name = match row.kind {
                    EntryKind::Directory => "folder",
                    EntryKind::File => "file",
                };
                let disclosure = if row.kind == EntryKind::Directory {
                    if row.expanded {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    }
                } else {
                    ""
                };
                let selected = row.selected;
                let mut item = div()
                    .id(SharedString::from(format!("file-row-{path}")))
                    .flex()
                    .items_center()
                    .h(px(24.0))
                    .pr(px(8.0))
                    .gap(px(4.0))
                    .pl(px(8.0 + row.depth as f32 * 14.0))
                    .cursor_pointer()
                    .text_color(if selected {
                        p.alias_label_on_color
                    } else {
                        p.alias_label_primary
                    })
                    .bg(if selected {
                        p.alias_border_selected
                    } else {
                        p.alias_bg_base
                    })
                    .hover(move |style| {
                        if selected {
                            style
                        } else {
                            style.bg(p.alias_bg_layer_1)
                        }
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            match row.kind {
                                EntryKind::Directory => this.controller.toggle(&path),
                                EntryKind::File => this.controller.select(&path),
                            }
                            cx.notify();
                        }),
                    );
                if !disclosure.is_empty() {
                    item = item.child(icon(disclosure).size(10.0));
                }
                item = item
                    .child(icon(icon_name).size(13.0))
                    .child(row.name.clone());
                list = list.child(item);
            }
        }
        root.child(list)
    }
}

/// Search-file occurrence rows preserve ordering and expose range metadata for
/// renderers; highlighting itself happens at paint time to avoid rebuilding paths.
pub fn occurrence_label(path: &str, name: &str) -> String {
    if path.ends_with(name) {
        path.into()
    } else {
        format!("{path}/{name}")
    }
}
