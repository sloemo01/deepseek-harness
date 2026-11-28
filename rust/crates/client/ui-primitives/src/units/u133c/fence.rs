//! The built-in fence code block (`FenceBlocks.tsx` is owned by unit u131c;
//! this is the lane-local default the renderer seats when no owner fence
//! renderer exists): a code card with copy button using the exact labels,
//! streaming-aware, and math fences staying literal while streaming.

use std::rc::Rc;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{AnyElement, App, FontWeight, Window, div, px};
use dsh_ui_prelude::metrics::radius;
use dsh_ui_prelude::{ActiveTheme, icon};

use super::render::MarkdownCodeLabels;

/// The shared copy-feedback window of the browser fence copy button (1s).
pub const COPY_FEEDBACK_MS: u64 = 1000;

/// Render the built-in fence code block. Streaming fences carry the same
/// chrome; incremental highlighting belongs to the owner's highlight session
/// (unit u133b) seated through `MarkdownDelegate::render_code`.
pub fn fence_code_block(
    lang: Option<&str>,
    code: &str,
    streaming: bool,
    labels: &MarkdownCodeLabels,
    cx: &App,
) -> AnyElement {
    let _ = streaming; // incremental highlight is the owner seat's concern
    let p = cx.theme().palette;
    let typography = cx.theme().typography.clone();
    let copy: Rc<dyn Fn(&mut Window, &mut App)> = {
        let code = code.to_string();
        Rc::new(move |_, cx| {
            cx.write_to_clipboard(dsh_ui_prelude::gpui::ClipboardItem::new_string(
                code.clone(),
            ));
        })
    };
    div()
        .flex()
        .flex_col()
        .my(px(16.0))
        .rounded(px(radius::LG))
        .border(px(0.5))
        .border_color(p.alias_border_l1)
        .bg(p.alias_markdown_code_block)
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .pl(px(12.0))
                .pr(px(6.0))
                .py(px(4.0))
                .border_b(px(0.5))
                .border_color(p.alias_border_l1)
                .child(
                    div()
                        .text_size(px(11.0))
                        .line_height(px(16.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.alias_label_tertiary)
                        .child(lang.unwrap_or("text").to_string()),
                )
                .child(
                    div()
                        .id("fence-copy")
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(radius::SM))
                        .cursor_pointer()
                        .text_size(px(11.0))
                        .line_height(px(16.0))
                        .text_color(p.alias_label_secondary)
                        .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                        .on_click(move |_, window, cx| copy(window, cx))
                        .child(icon("copy-outline").size(14.0))
                        .child(labels.copy_label.clone()),
                ),
        )
        .child(
            div()
                .px(px(12.0))
                .py(px(10.0))
                .font_family(typography.code_family.clone())
                .text_size(px(typography.code_font_size))
                .line_height(px(typography.code_font_size + 5.0))
                .text_color(p.alias_label_primary)
                .child(code.to_string()),
        )
        .into_any_element()
}

/// A math fence once settled renders display TeX through the owner facade;
/// while streaming (and without one) it stays the literal fence.
pub fn fence_math_block(code: &str, labels: &MarkdownCodeLabels, cx: &App) -> AnyElement {
    fence_code_block(Some("math"), code, false, labels, cx)
}
