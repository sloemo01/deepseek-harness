//! Hidden system-prompt disclosure row.

use crate::units::u115a::locale::t;
use crate::units::u126a::commands::UiAction;
use crate::units::u126a::contracts::SystemPromptData;
use dsh_ui_prelude::gpui::{
    AnyElement, App, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, div, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale, icon};

/// Render a collapsed-by-default raw system prompt. The body mounts only while
/// open and bypasses Markdown/chat decoration, exactly as the opaque context row.
pub fn render_system_prompt_row(
    data: &SystemPromptData,
    open: bool,
    on_toggle: Option<UiAction>,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let title = if data.update == Some(true) {
        t(locale, "message.systemPromptUpdate")
    } else {
        t(locale, "message.systemPrompt")
    };
    let action = on_toggle;
    let mut header = div()
        .id("system-prompt-row")
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .pl(px(2.0))
        .pr(px(10.0))
        .h(px(24.0))
        .rounded(px(6.0))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(p.alias_label_tertiary)
        .child(
            icon(if open {
                "chevron-down-outline"
            } else {
                "chevron-right-outline"
            })
            .size(14.0),
        )
        .child(title);
    if let Some(action) = action.clone() {
        header = header
            .cursor_pointer()
            .focusable()
            .tab_index(0)
            .focus_ring(cx)
            .on_click(move |_, window, cx| action(window, cx));
    }
    let mut row = div().flex().flex_col().child(header);
    if open {
        row = row.child(
            div()
                .id("system-prompt-body")
                .mt(px(4.0))
                .ml(px(22.0))
                .max_h(px(141.0))
                .overflow_y_scroll()
                .px(px(16.0))
                .pt(px(10.0))
                .pb(px(12.0))
                .rounded(px(12.0))
                .bg(p.alias_markdown_code_block)
                .border(px(0.5))
                .border_color(p.alias_border_l1)
                .font_family("monospace")
                .text_size(px(11.0))
                .line_height(px(16.0))
                .child(data.text.clone()),
        );
    }
    row.into_any_element()
}

use dsh_ui_prelude::FocusRing;
