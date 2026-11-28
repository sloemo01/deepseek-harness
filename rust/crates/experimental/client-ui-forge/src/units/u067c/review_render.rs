//! Small native GPUI render adapters for review navigation and labels.

use crate::units::u044::types::ChangeRequestLabel;
use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{self, App, SharedString};
use dsh_ui_prelude::{ActiveTheme, div, px};

use super::review_labels::label_style;
use super::review_nav::review_nav_count_text;

fn parse_hex(color: &str) -> Option<gpui::Hsla> {
    let value = u32::from_str_radix(color.trim_start_matches('#'), 16).ok()?;
    Some(
        gpui::Rgba {
            r: ((value >> 16) & 0xff) as f32 / 255.0,
            g: ((value >> 8) & 0xff) as f32 / 255.0,
            b: (value & 0xff) as f32 / 255.0,
            a: 1.0,
        }
        .into(),
    )
}

/// Sidebar row glyph: open, untinted, at the size the sidebar supplies.
pub fn review_nav_icon(size: f32, cx: &App) -> impl IntoElement {
    crate::units::u048a::ui::change_request_glyph(
        crate::units::u048a::status::ChangeRequestTone::Open,
        None,
        size,
        cx,
    )
}

/// The sidebar trailing count: hidden before the first count and at zero.
pub fn review_nav_count(count: Option<u64>, wide: bool, cx: &App) -> impl IntoElement {
    let p = cx.theme().palette;
    div()
        .flex()
        .items_center()
        .h(px(18.0))
        .min_w(px(if wide { 22.0 } else { 18.0 }))
        .px(px(5.0))
        .rounded(px(9.0))
        .bg(p.alias_interactive_bg_hover)
        .text_size(px(11.0))
        .line_height(px(16.0))
        .text_color(p.alias_label_secondary)
        .child(SharedString::from(
            count.and_then(review_nav_count_text).unwrap_or_default(),
        ))
}

/// One-line native projection of review labels. The caller passes `shown` computed by
/// `label_fold` after measuring; hidden labels are represented only in the overflow chip text.
pub fn review_labels(
    labels: &[ChangeRequestLabel],
    shown: usize,
    truncated: bool,
    more_text: impl Into<String>,
    cx: &App,
) -> impl IntoElement {
    let p = cx.theme().palette;
    let hidden = labels.len().saturating_sub(shown);
    div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .overflow_hidden()
        .children(labels.iter().take(shown).map(|label| {
            let style = label
                .color
                .as_deref()
                .and_then(|color| label_style(Some(color)));
            let bg = style
                .as_ref()
                .and_then(|style| parse_hex(&style.background))
                .unwrap_or(p.alias_interactive_bg_hover.into());
            let fg = style
                .as_ref()
                .and_then(|style| parse_hex(&style.foreground))
                .unwrap_or(p.alias_label_secondary.into());
            div()
                .flex_none()
                .px(px(5.0))
                .h(px(16.0))
                .rounded(px(4.0))
                .bg(bg)
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(fg)
                .child(SharedString::from(label.name.clone()))
        }))
        .when(hidden > 0 || truncated, |this| {
            this.child(
                div()
                    .flex_none()
                    .px(px(5.0))
                    .h(px(16.0))
                    .rounded(px(4.0))
                    .bg(p.alias_interactive_bg_hover)
                    .text_size(px(11.0))
                    .line_height(px(16.0))
                    .text_color(p.alias_label_secondary)
                    .child(SharedString::from(more_text.into())),
            )
        })
}
