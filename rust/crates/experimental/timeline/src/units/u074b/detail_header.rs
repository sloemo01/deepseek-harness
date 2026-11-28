//! Compact detail-page header with a back control.

use std::rc::Rc;

use dsh_ui_prelude::gpui::{AnyElement, App, Window, div, px};
use dsh_ui_prelude::{
    ActiveTheme, FocusRing, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, icon,
};

use super::locales::TimelineCopy;

pub type DetailBackAction = Rc<dyn Fn(&mut Window, &mut App)>;

/// A compact back control sits beside the detail title in both task and report views.
pub fn render_detail_header(
    title: impl Into<String>,
    back: DetailBackAction,
    copy: TimelineCopy<'_>,
    trailing: Option<AnyElement>,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let title = title.into();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.0))
        .mb(px(12.0))
        .child(
            div()
                .id(dsh_ui_prelude::gpui::SharedString::from(format!(
                    "timeline-detail-back:{}:{title}",
                    copy.t("back")
                )))
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(30.0))
                .ml(px(-6.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .text_color(p.alias_label_secondary)
                .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                .active(move |style| style.bg(p.alias_interactive_bg_active))
                .focus_ring(cx)
                .on_click(move |_, window, cx| back(window, cx))
                .child(icon("chevron-left-outline").size(18.0)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(14.0))
                .line_height(px(21.0))
                .font_weight(dsh_ui_prelude::gpui::FontWeight::SEMIBOLD)
                .text_color(p.alias_label_primary)
                .child(title),
        )
        .children(trailing)
        .into_any_element()
}

pub fn back_label(copy: TimelineCopy<'_>) -> String {
    copy.t("back").to_owned()
}
