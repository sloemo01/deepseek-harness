//! Small native controls shared by the forge panel rows in this unit.

use std::rc::Rc;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{self, App, Context, Div, ElementId, SharedString, Stateful, Window};
use dsh_ui_prelude::{ActiveTheme, FocusRing, div, px};

pub type Action = Rc<dyn Fn()>;

/// Native replacement for the primitive text tooltip.
pub struct TextTip(pub SharedString);

impl Render for TextTip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .rounded(px(8.0))
            .max_w(px(360.0))
            .px(px(8.0))
            .py(px(4.0))
            .text_size(px(12.0))
            .line_height(px(18.0))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .child(self.0.clone())
    }
}

pub fn tooltip(text: String) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView {
    let text = SharedString::from(text);
    move |_, cx| cx.new(|_| TextTip(text.clone())).into()
}

/// 28px outline button matching the primitive small outline control.
pub fn small_outline_button(
    id: impl Into<ElementId>,
    label: impl IntoElement,
    action: Option<Action>,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let control = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .h(px(28.0))
        .px(px(10.0))
        .border(px(0.5))
        .border_color(p.alias_border_l3)
        .rounded(px(5.0))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(p.alias_label_primary)
        .child(label);
    match action {
        Some(action) => control
            .tab_index(0)
            .cursor_pointer()
            .focus_ring(cx)
            .hover(|style| style.bg(p.alias_interactive_bg_hover))
            .on_click(move |_, _, _| action()),
        None => control.opacity(0.45),
    }
}

/// 28px ghost button matching the primitive small ghost control.
pub fn small_ghost_button(
    id: impl Into<ElementId>,
    label: impl IntoElement,
    action: Option<Action>,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let control = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .h(px(28.0))
        .px(px(8.0))
        .rounded(px(5.0))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(p.alias_label_primary)
        .child(label);
    match action {
        Some(action) => control
            .tab_index(0)
            .cursor_pointer()
            .focus_ring(cx)
            .hover(|style| style.bg(p.alias_interactive_bg_hover))
            .on_click(move |_, _, _| action()),
        None => control.opacity(0.45),
    }
}

/// 28px primary button matching the primitive small primary control.
pub fn small_primary_button(
    id: impl Into<ElementId>,
    label: impl IntoElement,
    action: Option<Action>,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let control = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .h(px(28.0))
        .px(px(10.0))
        .rounded(px(5.0))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(p.alias_label_primary_foreground)
        .bg(p.alias_button_primary_fill)
        .child(label);
    match action {
        Some(action) => control
            .tab_index(0)
            .cursor_pointer()
            .focus_ring(cx)
            .hover(|style| style.bg(p.alias_button_primary_hover))
            .on_click(move |_, _, _| action()),
        None => control.opacity(0.45),
    }
}

/// 14px waiting ring used by worktree creation steps.
pub fn waiting_ring(cx: &App) -> Div {
    let p = cx.theme().palette;
    div()
        .flex_none()
        .size(px(14.0))
        .border(px(1.5))
        .border_color(p.alias_label_dimmed)
        .rounded_full()
}
