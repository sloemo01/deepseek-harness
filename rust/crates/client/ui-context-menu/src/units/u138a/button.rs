//! Native shared ellipsis trigger (`Button.tsx`).

use std::rc::Rc;

use dsh_ui_prelude::{
    ActiveTheme, FocusRing,
    gpui::{
        self, App, Context, FocusHandle, IntoElement, MouseButton, Render, SharedString, Window,
        div, prelude::*,
    },
    icon, px,
};

/// Activation requested by the explicit menu button. Geometry remains the
/// owner's because GPUI click events do not carry the trigger's layout bounds.
pub struct ContextMenuButtonToggle;

struct TooltipLabel(SharedString);

impl Render for TooltipLabel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .rounded(px(8.0))
            .max_w(px(360.0))
            .px(px(8.0))
            .py(px(4.0))
            .text_size(px(12.0))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .child(self.0.clone())
    }
}

/// Shared ellipsis control. It renders nothing while its target kind has no
/// registered contribution; compact form is the 28px ghost toolbar button with
/// a bottom/end label tooltip, while the row form leaves geometry to its caller.
pub struct ContextMenuButton {
    label: SharedString,
    compact: bool,
    expanded: bool,
    available: bool,
    focus: FocusHandle,
    toggle: Rc<dyn Fn(&mut Window, &mut App)>,
}

impl gpui::EventEmitter<ContextMenuButtonToggle> for ContextMenuButton {}

impl ContextMenuButton {
    pub fn new(
        label: impl Into<SharedString>,
        compact: bool,
        toggle: impl Fn(&mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            label: label.into(),
            compact,
            expanded: false,
            available: false,
            focus: cx.focus_handle(),
            toggle: Rc::new(toggle),
        }
    }

    pub fn set_expanded(&mut self, expanded: bool, cx: &mut Context<Self>) {
        self.expanded = expanded;
        cx.notify();
    }

    pub fn set_available(&mut self, available: bool, cx: &mut Context<Self>) {
        self.available = available;
        cx.notify();
    }

    pub fn expanded(&self) -> bool {
        self.expanded
    }
}

impl Render for ContextMenuButton {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.available {
            return div().into_any_element();
        }
        let _ = window;
        let p = cx.theme().palette;
        let toggle = self.toggle.clone();
        let mut button = div()
            .id("context-menu-button")
            .track_focus(&self.focus)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(p.alias_label_primary)
            .child(icon("ellipsis-outline").size(16.0));
        if self.compact {
            button = button
                .h(px(28.0))
                .px(px(10.0))
                .rounded(px(8.0))
                .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                .active(move |style| style.bg(p.alias_interactive_bg_active))
                .focus_ring(cx);
        }
        button
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                window.focus(&this.focus);
                toggle(window, cx);
                cx.emit(ContextMenuButtonToggle);
            }))
            .when(self.compact, |button| {
                let label = self.label.clone();
                button.tooltip(move |_, cx| cx.new(|_| TooltipLabel(label.clone())).into())
            })
            .into_any_element()
    }
}
