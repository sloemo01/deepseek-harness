//! Shipped Start-page body: centered compass over pinned entry capsules.

use std::rc::Rc;

use dsh_ui_prelude::ActiveTheme;
use dsh_ui_prelude::gpui::{App, SharedString, Window, div, prelude::*, px};

use super::guide_icons::glyph_frame;
use crate::units::u161b::registry::SidebarRightGuideBox;

/// Entry count past which descriptions disappear.
pub const MAX_DESCRIBED_ENTRIES: usize = 4;

/// Render the fallback guide. `entries` are already filtered by pins and sorted
/// by the registry; native slot-chain replacement is an integration hook.
pub fn guide_body_element_with_open(
    entries: Vec<SidebarRightGuideBox>,
    has_entry_actions: bool,
    more_label: SharedString,
    on_open: Rc<dyn Fn(&str, &mut Window, &mut App)>,
    cx: &mut App,
) -> impl IntoElement {
    let p = cx.theme().palette;
    let described = entries.len() <= MAX_DESCRIBED_ENTRIES;
    let mut column = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_h_0()
        .items_center()
        .justify_center()
        .gap(px(14.0))
        .px(px(24.0))
        .py(px(14.0))
        .id("sidebar-right-guide-scroll")
        .overflow_y_scroll()
        .child(
            div()
                .flex_none()
                .w(px(56.0))
                .h(px(56.0))
                .mb(px(16.0))
                .text_color(p.alias_label_tertiary)
                .child(glyph_frame(56.0)),
        );

    for entry in entries {
        let title = (entry.title)();
        let description = if described {
            entry.description.as_ref().map(|copy| copy())
        } else {
            None
        };
        let kind = entry.kind.clone();
        let open = on_open.clone();
        let mut text = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(3.0))
            .child(
                div()
                    .text_size(px(14.0))
                    .line_height(px(19.6))
                    .truncate()
                    .child(title),
            );
        if let Some(description) = description {
            text = text.child(
                div()
                    .text_size(px(11.0))
                    .line_height(px(15.4))
                    .text_color(p.alias_label_tertiary)
                    .truncate()
                    .child(description),
            );
        }
        column = column.child(
            div()
                .id(SharedString::from(format!(
                    "guide-entry-{}-{}",
                    entry.kind, entry.id
                )))
                .flex()
                .items_center()
                .gap(px(14.0))
                .w(px(380.0))
                .max_w_full()
                .min_h(px(56.0))
                .px(px(20.0))
                .py(px(14.0))
                .rounded(px(12.0))
                .border_1()
                .border_color(p.alias_border_l3)
                .bg(p.alias_bg_layer_1)
                .cursor_pointer()
                .hover(|style| style.bg(p.alias_interactive_bg_hover))
                .on_mouse_down(
                    dsh_ui_prelude::gpui::MouseButton::Left,
                    move |_, window, app| open(&kind, window, app),
                )
                .child(
                    div()
                        .flex_none()
                        .w(px(26.0))
                        .h(px(26.0))
                        .items_center()
                        .justify_center()
                        .text_color(if entry.icon.is_some() {
                            p.alias_label_secondary
                        } else {
                            p.alias_label_tertiary
                        })
                        .child(glyph_frame(if description_present(&entry, described) {
                            26.0
                        } else {
                            22.0
                        })),
                )
                .child(text),
        );
    }

    if has_entry_actions {
        column = column.child(
            div()
                .flex()
                .items_center()
                .gap(px(14.0))
                .w(px(380.0))
                .max_w_full()
                .min_h(px(56.0))
                .px(px(20.0))
                .py(px(14.0))
                .rounded(px(12.0))
                .border_1()
                .border_color(p.alias_border_l3)
                .bg(p.alias_bg_layer_1)
                .child(
                    div()
                        .flex_none()
                        .w(px(26.0))
                        .h(px(26.0))
                        .items_center()
                        .justify_center()
                        .child(glyph_frame(22.0)),
                )
                .child(div().text_size(px(14.0)).child(more_label)),
        );
    }
    column.child(div().flex_none().h(px(1.0)))
}

fn description_present(entry: &SidebarRightGuideBox, described: bool) -> bool {
    described && entry.description.is_some()
}

/// Empty-chain convenience used by shell rendering before guide actions are wired.
pub fn guide_body_element(entries: Vec<SidebarRightGuideBox>, cx: &mut App) -> impl IntoElement {
    guide_body_element_with_open(
        entries,
        false,
        "More tools".into(),
        Rc::new(|_, _, _| {}),
        cx,
    )
}
