//! Small GPUI building blocks of the Plugins page, mirroring the oracle's
//! ui-primitives (`Button`, `Tag`, `Switch`, `StateDot`, `Modal`) with the
//! shell theme. Geometry follows the shared metrics tokens; the oracle's
//! exact CSS pixel values live in the `u151a` stylesheet port and bind at
//! integration time.

use dsh_ui_prelude::{
    ActiveTheme, FocusRing,
    gpui::{
        AnyElement, App, Div, ElementId, FontWeight, Hsla, SharedString, Stateful, div, prelude::*,
        px,
    },
    icon,
    metrics::radius,
};

use super::gestures::{Dispatch, Gesture};
use super::logic::DotState;

/// Weight used by titles across the oracle's cards and detail pages.
pub fn medium() -> FontWeight {
    FontWeight(500.0)
}

/// The `StateDot` primitive: a small status dot, ongoing states pulsing.
pub fn state_dot(state: DotState, size: f32, cx: &App) -> Div {
    let p = cx.theme().palette;
    let color: Hsla = match state {
        DotState::Idle => p.alias_label_dimmed.into(),
        DotState::Ongoing => p.alias_state_business_primary.into(),
        DotState::Done => p.alias_state_success_primary.into(),
        DotState::Error => p.alias_state_error_primary.into(),
    };
    div().flex_none().size(px(size)).rounded_full().bg(color)
}

/// The `Tag` primitive in its neutral/info/danger tones.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TagTone {
    Neutral,
    Info,
    Danger,
}

pub fn tag(text: impl Into<SharedString>, tone: TagTone, cx: &App) -> Div {
    let p = cx.theme().palette;
    let color = match tone {
        TagTone::Neutral => p.alias_label_secondary,
        TagTone::Info => p.alias_state_business_primary,
        TagTone::Danger => p.alias_state_error_primary,
    };
    div()
        .flex_none()
        .px(px(6.0))
        .rounded(px(4.0))
        .border(px(0.5))
        .border_color(p.alias_border_l1)
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(color)
        .child(text.into())
}

/// The oracle's `Button` variants.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonStyle {
    Primary,
    Outline,
    Ghost,
}

/// A clickable button row. `sm` sizing: 28px height, 12px text, 8px radius.
pub fn button(
    id: impl Into<ElementId>,
    content: impl IntoElement,
    style: ButtonStyle,
    disabled: bool,
    gesture: Gesture,
    dispatch: &Dispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let mut base = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(px(28.0))
        .px(px(10.0))
        .gap(px(6.0))
        .rounded(px(radius::SM))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .child(content);
    match style {
        ButtonStyle::Primary => {
            base = base
                .bg(p.alias_button_primary_fill)
                .text_color(p.alias_label_primary_inverted)
        }
        ButtonStyle::Outline => {
            base = base
                .border(px(0.5))
                .border_color(p.alias_border_l1)
                .text_color(p.alias_label_primary)
        }
        ButtonStyle::Ghost => base = base.text_color(p.alias_label_secondary),
    }
    if disabled {
        base.opacity(0.45).into_any_element()
    } else {
        clickable(id, base, gesture, dispatch, cx).into_any_element()
    }
}

/// Focusable, keyboard-operable click target, as the oracle's native buttons.
pub fn clickable(
    id: impl Into<ElementId>,
    base: Div,
    gesture: Gesture,
    dispatch: &Dispatch,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let click = dispatch.clone();
    let key = dispatch.clone();
    let key_gesture = gesture.clone();
    base.id(id)
        .focusable()
        .tab_index(0)
        .focus_ring(cx)
        .cursor_pointer()
        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
        .on_click(move |_, window, cx| click(gesture.clone(), window, cx))
        .on_key_down(move |event, window, cx| {
            if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                key(key_gesture.clone(), window, cx);
            }
        })
}

/// The `Switch` primitive: a sliding toggle with its accessible state.
pub fn switch(
    id: impl Into<ElementId>,
    checked: bool,
    disabled: bool,
    gesture: Gesture,
    dispatch: &Dispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let track = div()
        .flex()
        .items_center()
        .w(px(32.0))
        .h(px(18.0))
        .rounded_full()
        .px(px(2.0))
        .bg(if checked {
            p.alias_button_primary_fill
        } else {
            p.alias_bg_layer_2
        })
        .child(
            div()
                .size(px(14.0))
                .rounded_full()
                .bg(p.alias_label_primary_inverted)
                .when(checked, |thumb| thumb.ml_auto()),
        );
    if disabled {
        track.opacity(0.45).into_any_element()
    } else {
        clickable(id, track, gesture, dispatch, cx).into_any_element()
    }
}

/// Modal chrome: centered panel over the dimmed backdrop, Escape and the
/// close control routed through the oracle's `onClose`. Width follows the
/// install dialog's `min(520px, 100vw - 32px)`.
pub fn modal_panel(
    id: &'static str,
    title: impl Into<SharedString>,
    description: Option<SharedString>,
    body: impl IntoElement,
    footer: Option<AnyElement>,
    close: Gesture,
    dispatch: &Dispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let close_click = dispatch.clone();
    let close_gesture = close.clone();
    let key_dispatch = dispatch.clone();
    let mut panel = div()
        .id(id)
        .flex()
        .flex_col()
        .gap(px(12.0))
        .w(px(520.0))
        .max_h(px(560.0))
        .p(px(16.0))
        .rounded(px(radius::LG))
        .bg(p.alias_bg_layer_3)
        .border(px(0.5))
        .border_color(p.alias_border_l2)
        .shadow_lg()
        .on_key_down(move |event, window, cx| {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                key_dispatch(close.clone(), window, cx);
            }
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(14.0))
                        .line_height(px(20.0))
                        .font_weight(medium())
                        .child(title.into()),
                )
                .child(
                    div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "modal-close-{id}"
                        ))))
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(20.0))
                        .rounded(px(radius::XS))
                        .cursor_pointer()
                        .text_color(p.alias_label_tertiary)
                        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                        .child(icon("close-outline").size(14.0))
                        .on_click(move |_, window, cx| {
                            close_click(close_gesture.clone(), window, cx)
                        }),
                ),
        );
    if let Some(description) = description {
        panel = panel.child(
            div()
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(p.alias_label_tertiary)
                .child(description),
        );
    }
    panel = panel.child(body);
    if let Some(footer) = footer {
        panel = panel.child(footer);
    }
    div()
        .absolute()
        .size_full()
        .top(px(0.0))
        .left(px(0.0))
        .flex()
        .items_center()
        .justify_center()
        .bg(p.alias_bg_mask_1)
        .child(panel)
        .into_any_element()
}

/// A single-line text field rendering its value with a fake caret while
/// focused, keyed text editing routed through the returned gesture. This
/// mirrors the oracle's `<input type="text">`; the shell's input method
/// machinery binds composition at the platform layer.
pub fn text_field(
    id: impl Into<ElementId>,
    value: &str,
    placeholder: SharedString,
    focused: bool,
    disabled: bool,
    edit: impl Fn(String) -> Gesture + 'static,
    submit: Option<Gesture>,
    focus_handle: &dsh_ui_prelude::gpui::FocusHandle,
    dispatch: &Dispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let display: SharedString = if value.is_empty() {
        placeholder
    } else {
        value.to_owned().into()
    };
    let focus = focus_handle.clone();
    let key_dispatch = dispatch.clone();
    let submit_gesture = submit.clone();
    let owned = value.to_owned();
    div()
        .id(id)
        .flex()
        .items_center()
        .h(px(32.0))
        .px(px(10.0))
        .rounded(px(radius::SM))
        .border(px(0.5))
        .border_color(if focused {
            p.alias_border_selected
        } else {
            p.alias_border_l3
        })
        .text_size(px(13.0))
        .line_height(px(18.0))
        .track_focus(focus_handle)
        .focus_ring(cx)
        .tab_index(0)
        .cursor_text()
        .child(
            div()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .when(value.is_empty(), |el| el.text_color(p.alias_label_tertiary))
                .child(display),
        )
        .when(focused && !value.is_empty(), |el| {
            el.child(div().w(px(1.0)).h(px(16.0)).bg(p.alias_label_primary))
        })
        .when(!disabled, |el| {
            el.on_key_down(move |event, window, cx| {
                let key = &event.keystroke.key;
                let current = owned.clone();
                if key == "backspace" {
                    let mut next = current.clone();
                    next.pop();
                    key_dispatch(edit(next), window, cx);
                    cx.stop_propagation();
                } else if key == "enter"
                    && let Some(gesture) = submit_gesture.clone()
                {
                    cx.stop_propagation();
                    key_dispatch(gesture, window, cx);
                } else if let Some(chars) = &event.keystroke.key_char
                    && !event.keystroke.modifiers.control
                    && !event.keystroke.modifiers.platform
                {
                    let mut next = current;
                    next.push_str(chars);
                    key_dispatch(edit(next), window, cx);
                    cx.stop_propagation();
                }
            })
        })
        .on_click(move |_, window, _| {
            window.focus(&focus);
        })
        .into_any_element()
}

/// Chevron glyph used by disclosure toggles and the detail crumb.
pub fn chevron(name: &'static str, size: f32) -> impl IntoElement {
    icon(name).size(size)
}
