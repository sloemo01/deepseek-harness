//! Small native control adapters shared by this unit's rows.

use dsh_ui_prelude::gpui::prelude::*;
use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    AnyElement, App, Div, ElementId, IntoElement, Render, SharedString, Stateful, Window, div, px,
};
use dsh_ui_prelude::{ActiveTheme, FluentBuilder, FocusRing};

/// Callback used by row-local disclosure and action controls.
pub type RowCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// Keyboard- and pointer-operable row control. Enter and Space activate once;
/// held key repeats do not, matching the browser button activation shape.
pub fn action_control(
    id: impl Into<ElementId>,
    element: Div,
    action: RowCallback,
    cx: &App,
) -> Stateful<Div> {
    let click = action.clone();
    element
        .id(id)
        .focusable()
        .tab_index(0)
        .focus_ring(cx)
        .cursor_pointer()
        .on_click(move |_, window, cx| click(window, cx))
        .on_key_down(move |event, window, cx| {
            if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                action(window, cx);
            }
        })
}

/// Non-interactive container used when a source row is explicitly not expandable.
pub fn static_control(element: Div) -> Div {
    element
}

/// Compact product tooltip matching the shared primitive surface.
pub struct TextTooltip(pub SharedString);

impl Render for TextTooltip {
    fn render(
        &mut self,
        _: &mut Window,
        cx: &mut dsh_ui_prelude::gpui::Context<Self>,
    ) -> impl IntoElement {
        let palette = cx.theme().palette;
        div()
            .rounded(px(8.0))
            .max_w(px(360.0))
            .px(px(8.0))
            .py(px(4.0))
            .text_size(px(12.0))
            .bg(palette.alias_tooltip_bg)
            .text_color(palette.alias_tooltip_label)
            .child(self.0.clone())
    }
}

/// Attach a plain text tooltip whose copy is resolved when GPUI requests it.
pub fn with_tooltip(element: Stateful<Div>, label: impl Into<SharedString>) -> Stateful<Div> {
    let label = label.into();
    element.tooltip(move |_, cx| cx.new(|_| TextTooltip(label.clone())).into())
}

/// Render optional inline content without forcing callers to know GPUI's builder type.
pub fn optional_children(element: Div, children: Vec<AnyElement>) -> Div {
    element.when(!children.is_empty(), |element| element.children(children))
}
