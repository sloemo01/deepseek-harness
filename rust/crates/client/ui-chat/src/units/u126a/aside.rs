//! Chat aside layer.

use dsh_ui_prelude::gpui::{AnyElement, App, IntoElement, ParentElement, Styled, div, px};

/// Render the zero-height aside layer with its occupant. In the web stylesheet
/// this absolute/sticky layer passes pointer events through and publishes the
/// end gutter; the native occupant already receives exact shell geometry, so the
/// layer itself is a zero-height full-width positioning seat.
pub fn render_chat_aside(occupant: Option<AnyElement>, _cx: &App) -> AnyElement {
    div()
        .relative()
        .w_full()
        .h(px(0.0))
        .when_some(occupant, |layer, occupant| layer.child(occupant))
        .into_any_element()
}

use dsh_ui_prelude::FluentBuilder;
