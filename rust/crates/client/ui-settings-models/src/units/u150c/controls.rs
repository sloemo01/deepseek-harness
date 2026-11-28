//! Vendored native controls mirrored from the sibling Models units.
//!
//! `u155b` re-exports only `FieldInput`, `ApiKeyField` and `editor_footer`;
//! this copy carries the remaining exact control surface (`SelectInput` and
//! the field/label/error/button helpers) with unchanged geometry. Kept in
//! step with `u155b/controls.rs`.

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, div,
    gpui::prelude::*,
    gpui::{
        self, App, Context, Div, EventEmitter, FocusHandle, KeyDownEvent, MouseButton, Render,
        Stateful, Window,
    },
    icon,
    metrics::radius,
    px,
};
use std::rc::Rc;

pub(crate) fn control(
    id: impl Into<gpui::SharedString>,
    focus: &FocusHandle,
    disabled: bool,
    cx: &App,
    fire: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let mut node = div().id(id.into()).flex().items_center().justify_center();
    if disabled {
        return node.opacity(0.4);
    }
    let fire = Rc::new(fire);
    let click = fire.clone();
    let handle = focus.clone();
    node = node
        .track_focus(focus)
        .cursor_pointer()
        .focus_ring(cx)
        .on_click(move |_, window, cx| {
            handle.focus(window);
            click(window, cx);
        })
        .on_key_down(move |e, window, cx| {
            if matches!(e.keystroke.key.as_str(), "enter" | "space") && !e.is_held {
                cx.stop_propagation();
                fire(window, cx);
            }
        });
    node
}

#[allow(dead_code)]
pub(crate) fn button(
    label: String,
    focus: &FocusHandle,
    disabled: bool,
    primary: bool,
    cx: &App,
    action: impl Fn(&mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let node = control(label.clone(), focus, disabled, cx, action)
        .h(px(36.))
        .px(px(14.))
        .rounded(px(radius::MD))
        .text_size(px(14.))
        .line_height(px(22.))
        .child(label);
    if primary {
        let node = node
            .bg(p.alias_button_primary_fill)
            .text_color(p.alias_label_primary_foreground);
        if disabled {
            node
        } else {
            node.hover(move |s| s.bg(p.alias_button_primary_hover))
        }
    } else {
        let node = node
            .border(px(0.5))
            .border_color(p.alias_border_l3)
            .text_color(p.alias_label_primary);
        if disabled {
            node
        } else {
            node.hover(move |s| s.bg(p.alias_interactive_bg_hover_solid))
        }
    }
}

pub(crate) fn label(text: String, cx: &App) -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(cx.theme().palette.alias_label_tertiary)
        .child(text)
}

pub(crate) fn error(text: String, cx: &App) -> Div {
    label(text, cx).text_color(cx.theme().palette.alias_state_error_primary)
}

pub(crate) fn field(text: String, input: impl IntoElement, cx: &App) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w(px(0.))
        .gap(px(6.))
        .child(
            label(text, cx)
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(cx.theme().palette.alias_label_secondary),
        )
        .child(input)
}

pub(crate) struct SelectInput {
    focus: FocusHandle,
    options: Vec<(String, String)>,
    value: String,
    disabled: bool,
    active: Option<usize>,
    _blur: gpui::Subscription,
}

#[derive(Clone)]
pub(crate) struct Selected(pub String);

impl EventEmitter<Selected> for SelectInput {}

impl SelectInput {
    pub(crate) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle().tab_stop(true);
        let blur = cx.on_blur(&focus, window, |view: &mut Self, _, cx| {
            if view.active.take().is_some() {
                cx.notify();
            }
        });
        Self {
            focus,
            options: Vec::new(),
            value: String::new(),
            disabled: false,
            active: None,
            _blur: blur,
        }
    }

    pub(crate) fn configure(
        &mut self,
        value: String,
        options: Vec<(String, String)>,
        disabled: bool,
        cx: &mut Context<Self>,
    ) {
        if (self.value.as_str(), &self.options, self.disabled)
            != (value.as_str(), &options, disabled)
        {
            self.value = value;
            self.options = options;
            self.disabled = disabled;
            if disabled || self.active.is_some_and(|index| index >= self.options.len()) {
                self.active = None;
            }
            cx.notify();
        }
    }

    fn selected(&self) -> usize {
        self.options
            .iter()
            .position(|(value, _)| *value == self.value)
            .unwrap_or_default()
    }

    fn choose(&mut self, index: usize, cx: &mut Context<Self>) {
        self.active = None;
        if let Some((value, _)) = self.options.get(index) {
            if *value != self.value {
                cx.emit(Selected(value.clone()));
            }
        }
        cx.notify();
    }
}

impl Render for SelectInput {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let current = self.selected();
        let title = self
            .options
            .get(current)
            .map(|(_, title)| title.clone())
            .unwrap_or_default();
        let mut trigger = div()
            .id("select-input")
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .w_full()
            .max_w(px(240.))
            .h(px(32.))
            .px(px(10.))
            .rounded(px(radius::MD))
            .border(px(0.5))
            .border_color(p.alias_border_l4)
            .bg(p.alias_bg_layer_1)
            .text_color(p.alias_label_primary)
            .text_size(px(14.))
            .line_height(px(22.))
            .child(div().min_w(px(0.)).truncate().child(title))
            .child(
                icon("chevron-down-outline")
                    .size(12.)
                    .color(gpui::rgb(0x81858c)),
            );
        if self.disabled || self.options.is_empty() {
            trigger = trigger.opacity(0.6);
        } else {
            trigger = trigger
                .track_focus(&self.focus)
                .cursor_pointer()
                .focus(move |s| s.border_color(p.alias_state_business_primary))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.focus.focus(window);
                    this.active = if this.active.is_some() {
                        None
                    } else {
                        Some(current)
                    };
                    cx.notify();
                }))
                .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                    let current = this.active.unwrap_or_else(|| this.selected());
                    let last = this.options.len().saturating_sub(1);
                    match event.keystroke.key.as_str() {
                        "up" | "down" | "home" | "end" => {
                            let next = match event.keystroke.key.as_str() {
                                "up" => current.saturating_sub(1),
                                "down" => (current + 1).min(last),
                                "home" => 0,
                                _ => last,
                            };
                            if this.active.is_some() {
                                this.active = Some(next);
                            } else {
                                this.choose(next, cx);
                            }
                        }
                        "enter" | "space" => {
                            if this.active.is_some() {
                                this.choose(current, cx);
                            } else {
                                this.active = Some(current);
                            }
                        }
                        "escape" if this.active.is_some() => {
                            this.active = None;
                        }
                        "tab" if this.active.is_some() => {
                            this.active = None;
                            cx.notify();
                            return;
                        }
                        key if key.len() == 1
                            && !event.keystroke.modifiers.platform
                            && !event.keystroke.modifiers.control =>
                        {
                            let Some(index) = (1..=this.options.len())
                                .map(|step| (current + step) % this.options.len())
                                .find(|index| {
                                    this.options[*index].1.to_lowercase().starts_with(key)
                                })
                            else {
                                return;
                            };
                            if this.active.is_some() {
                                this.active = Some(index);
                            } else {
                                this.choose(index, cx);
                            }
                        }
                        _ => return,
                    }
                    cx.stop_propagation();
                    cx.notify();
                }));
        }
        let menu = self.active.map(|active| {
            let options = self.options.iter().enumerate().map(|(index, (_, title))| {
                div()
                    .id(("select-choice", index))
                    .cursor_pointer()
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(radius::SM))
                    .truncate()
                    .when(index == active, |row| row.bg(p.alias_interactive_bg_hover))
                    .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |view, _, _, cx| view.choose(index, cx)))
                    .child(title.clone())
            });
            let body = div()
                .id("select-menu")
                .w(px(240.))
                .max_h(px(240.))
                .overflow_y_scroll()
                .occlude()
                .p(px(4.))
                .rounded(px(radius::MD))
                .bg(p.alias_bg_layer_2)
                .shadow(cx.theme().elevation_panel(p.alias_border_l3))
                .text_size(px(14.))
                .text_color(p.alias_label_primary)
                .children(options)
                .on_mouse_down_out(cx.listener(|view, _: &gpui::MouseDownEvent, _, cx| {
                    view.active = None;
                    cx.notify();
                }));
            div().absolute().top(px(34.)).left(px(0.)).child(
                gpui::deferred(
                    gpui::anchored()
                        .snap_to_window_with_margin(px(8.))
                        .child(body),
                )
                .with_priority(2),
            )
        });
        div()
            .relative()
            .min_w(px(0.))
            .w_full()
            .child(trigger)
            .children(menu)
    }
}

pub(crate) struct Caption(pub String);

impl Render for Caption {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .max_w(px(320.))
            .px(px(8.))
            .py(px(4.))
            .rounded(px(radius::SM))
            .bg(p.alias_bg_layer_2)
            .shadow(cx.theme().elevation_panel(p.alias_border_l3))
            .text_color(p.alias_label_primary)
            .text_size(px(12.))
            .line_height(px(18.))
            .child(self.0.clone())
    }
}

pub(crate) fn tooltip(node: Stateful<Div>, text: String) -> Stateful<Div> {
    node.tooltip(move |_, cx| cx.new(|_| Caption(text.clone())).into())
}
