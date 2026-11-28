//! Compact read-only or clickable viewer-mode seat.
use dsh_ui_prelude::{
    ActiveTheme,
    gpui::{
        AnyElement, App, InteractiveElement, IntoElement, MouseButton, ParentElement, SharedString,
        Styled, div, px,
    },
};
use std::sync::Arc;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewerSeatKind {
    Permission,
    Context,
}
pub struct ViewerSeat {
    pub kind: ViewerSeatKind,
    pub title: String,
    pub value: String,
    pub note: Option<String>,
    pub read_only: bool,
    pub on_click: Option<Arc<dyn Fn() + Send + Sync>>,
}
impl ViewerSeat {
    /// Exact seat chrome: no border or fill, 4px gaps and 6px horizontal padding; read-only seats
    /// dim to 65% and notes stay 11px at 85% opacity.
    pub fn render(self, cx: &App) -> AnyElement {
        let palette = cx.theme().palette;
        let mut row = div()
            .flex()
            .items_center()
            .gap(px(4.0))
            .py(px(0.0))
            .px(px(6.0))
            .text_size(px(12.0))
            .whitespace_nowrap()
            .text_color(palette.alias_label_tertiary)
            .overflow_hidden()
            .child(SharedString::from(self.title))
            .child(SharedString::from(self.value));
        if let Some(note) = self.note {
            row = row.child(
                div()
                    .text_size(px(11.0))
                    .opacity(0.85)
                    .child(SharedString::from(note)),
            );
        }
        if self.read_only {
            row = row.opacity(0.65);
        } else if let Some(click) = self.on_click {
            row = row
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, move |_event, _window, _cx| click());
        }
        row.into_any_element()
    }
}
