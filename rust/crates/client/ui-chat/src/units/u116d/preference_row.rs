//! Native equivalent of `settings/PreferenceRow.module.css` plus its row layout.

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{App, Div, FontWeight, ParentElement, SharedString, Styled, div, px};
use dsh_ui_prelude::metrics::radius;
use dsh_ui_prelude::theme::{ActiveTheme, Platform};

/// Exact metrics transcribed from `PreferenceRow.module.css`.
pub mod metrics {
    pub const ROW_GAP: f32 = 8.0;
    pub const ROW_VERTICAL_PADDING: f32 = 16.0;
    pub const BORDER_WIDTH: f32 = 0.5;
    pub const TEXT_GAP: f32 = 4.0;
    pub const TEXT_RIGHT_PADDING: f32 = 48.0;
    pub const TEXT_RIGHT_PADDING_NARROW: f32 = 16.0;
    pub const NARROW_MEDIA_MAX_WIDTH: f32 = 767.0;
    pub const TITLE_SIZE: f32 = 14.0;
    pub const TITLE_LINE_HEIGHT: f32 = 22.0;
    pub const DESCRIPTION_SIZE: f32 = 12.0;
    pub const DESCRIPTION_LINE_HEIGHT: f32 = 18.0;
    pub const SELECTOR_GAP: f32 = 12.0;
    pub const SELECTOR_HEIGHT: f32 = 36.0;
    pub const SELECTOR_HORIZONTAL_PADDING: f32 = 14.0;
    pub const SELECTOR_FONT_SIZE: f32 = 14.0;
    pub const SELECTOR_LINE_HEIGHT: f32 = 22.0;
}

/// Whether the CSS narrow-media padding exception applies.
pub fn narrow_text_padding(width: f32, platform: Platform, custom_titlebar: bool) -> bool {
    width <= metrics::NARROW_MEDIA_MAX_WIDTH
        && platform != Platform::MacOs
        && !(platform == Platform::Windows && custom_titlebar)
}

/// Render the shared settings preference row shape: title/description text at
/// the leading side and a caller-provided selector at the trailing side.
pub fn preference_row(
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    selector: impl IntoElement,
    width: f32,
    custom_titlebar: bool,
    cx: &App,
) -> Div {
    let palette = cx.theme().palette;
    let right = if narrow_text_padding(width, cx.theme().platform, custom_titlebar) {
        metrics::TEXT_RIGHT_PADDING_NARROW
    } else {
        metrics::TEXT_RIGHT_PADDING
    };
    div()
        .flex()
        .items_center()
        .gap(px(metrics::ROW_GAP))
        .py(px(metrics::ROW_VERTICAL_PADDING))
        .border_b(px(metrics::BORDER_WIDTH))
        .border_color(palette.alias_border_l2)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(metrics::TEXT_GAP))
                .pr(px(right))
                .child(
                    div()
                        .text_size(px(metrics::TITLE_SIZE))
                        .line_height(px(metrics::TITLE_LINE_HEIGHT))
                        .font_weight(FontWeight::NORMAL)
                        .text_color(palette.alias_label_primary)
                        .child(title.into()),
                )
                .child(
                    div()
                        .text_size(px(metrics::DESCRIPTION_SIZE))
                        .line_height(px(metrics::DESCRIPTION_LINE_HEIGHT))
                        .text_color(palette.alias_label_tertiary)
                        .child(description.into()),
                ),
        )
        .child(selector)
}

/// Selector chrome shared by the three transcript preferences.
pub fn selector_shell(content: impl IntoElement, cx: &App) -> Div {
    let palette = cx.theme().palette;
    div()
        .flex()
        .items_center()
        .gap(px(metrics::SELECTOR_GAP))
        .h(px(metrics::SELECTOR_HEIGHT))
        .px(px(metrics::SELECTOR_HORIZONTAL_PADDING))
        .rounded(px(radius::MD))
        .bg(palette.alias_bg_module_platform)
        .text_size(px(metrics::SELECTOR_FONT_SIZE))
        .line_height(px(metrics::SELECTOR_LINE_HEIGHT))
        .text_color(palette.alias_label_primary)
        .cursor_pointer()
        .hover(move |style| style.bg(palette.alias_interactive_bg_hover))
        .child(content)
}
