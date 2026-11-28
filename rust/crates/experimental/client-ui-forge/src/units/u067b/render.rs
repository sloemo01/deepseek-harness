//! Native GPUI render adapters for the small forge chrome components.

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{self, App, SharedString, relative};
use dsh_ui_prelude::{ActiveTheme, div, icon, px};

use super::changes_loading::{SKELETON_FILES, code_width_percent, skeleton_columns};
use super::file_label::{FileLabelParts, file_label};

/// Yellow attention dot named for assistive technology. `visible` is the pure derivation from
/// `attention_needed`; hidden state renders an empty zero-size element rather than a DOM-null.
pub fn attention_indicator(visible: bool, label: impl Into<String>, cx: &App) -> impl IntoElement {
    let p = cx.theme().palette;
    div()
        .flex_none()
        .size(px(if visible { 6.0 } else { 0.0 }))
        .rounded(px(3.0))
        .bg(if visible {
            p.alias_state_warn_primary
        } else {
            gpui::Rgba::default().into()
        })
        .child(if visible {
            SharedString::from(label.into())
        } else {
            SharedString::from("")
        })
        .text_size(px(1.0))
        .text_color(gpui::Rgba::default())
}

/// Refresh glyph; rotation is driven by the GPUI animation integration, while
/// `RefreshGlyphState` owns the exact finish-at-turn-boundary behavior.
pub fn refresh_glyph(turning: bool, size: f32, cx: &App) -> impl IntoElement {
    let p = cx.theme().palette;
    div()
        .flex_none()
        .size(px(size))
        .opacity(if turning { 1.0 } else { 0.82 })
        .child(
            icon("refresh-outline")
                .size(size)
                .color(p.alias_label_secondary),
        )
}

/// Info button whose native tooltip is owned by the integration layer.
pub fn reason_button(label: impl Into<String>, cx: &App) -> impl IntoElement {
    let p = cx.theme().palette;
    div()
        .id("forge-reason")
        .flex_none()
        .size(px(20.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .cursor_pointer()
        .child(
            icon("info-outline")
                .size(16.0)
                .color(p.alias_label_tertiary),
        )
        .child(div().invisible().child(SharedString::from(label.into())))
}

/// One text whose start ellipsizes while its end remains whole.
fn shortened(
    parts: &super::file_label::ShortenedParts,
    color: gpui::Hsla,
    size: f32,
) -> impl IntoElement {
    div()
        .flex()
        .min_w(px(0.0))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_color(color)
        .text_size(px(size))
        .child(
            div()
                .min_w(px(0.0))
                .overflow_hidden()
                .text_ellipsis()
                .child(SharedString::from(parts.start.clone())),
        )
        .when(!parts.end.is_empty(), |this| {
            this.child(
                div()
                    .flex_none()
                    .child(SharedString::from(parts.end.clone())),
            )
        })
}

/// Changed-file label: name in primary type, directory in smaller subdued type.
pub fn file_label_element(path: &str, tooltip: Option<&str>, cx: &App) -> impl IntoElement {
    let p = cx.theme().palette;
    let parts: FileLabelParts = file_label(path, tooltip);
    div()
        .flex()
        .min_w(px(0.0))
        .items_baseline()
        .gap(px(6.0))
        .overflow_hidden()
        .whitespace_nowrap()
        .child(shortened(&parts.name, p.alias_label_primary.into(), 12.0))
        .when_some(parts.directory.as_ref(), |this, directory| {
            this.child(shortened(directory, p.alias_label_tertiary.into(), 11.0))
        })
}

fn skeleton_fill(width: Option<f32>, height: f32, cx: &App) -> impl IntoElement {
    let p = cx.theme().palette;
    div()
        .h(px(height))
        .when_some(width, |this, width| this.w(px(width)))
        .rounded(px(3.0))
        .bg(p.alias_bg_skeleton)
}

fn skeleton_column(lines: usize, offset: usize, cx: &App) -> impl IntoElement {
    div().flex().flex_col().children((0..lines).map(|index| {
        div()
            .flex()
            .items_center()
            .gap(px(12.0))
            .h(px(18.0))
            .px(px(12.0))
            .child(skeleton_fill(Some(20.0), 8.0, cx))
            .child(
                div()
                    .h(px(8.0))
                    .w(relative(code_width_percent(index, offset) as f32 / 100.0))
                    .rounded(px(3.0))
                    .bg(cx.theme().palette.alias_bg_skeleton),
            )
    }))
}

/// Reading state of the changes view: status line then skeleton file cards.
pub fn changes_loading(split: bool, status: impl Into<String>, cx: &App) -> impl IntoElement {
    let p = cx.theme().palette;
    div()
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_center()
                .min_h(px(20.0))
                .mb(px(10.0))
                .px(px(4.0))
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(p.alias_label_secondary)
                .child(SharedString::from(status.into())),
        )
        .children(SKELETON_FILES.iter().enumerate().map(|(index, file)| {
            let columns = skeleton_columns(*file, split);
            div()
                .mt(px(if index == 0 { 0.0 } else { 12.0 }))
                .overflow_hidden()
                .border(px(0.5))
                .border_color(p.alias_border_l4)
                .rounded(px(8.0))
                .bg(p.alias_bg_layer_1)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .min_h(px(36.0))
                        .px(px(10.0))
                        .border_b(px(if file.lines == 0 { 0.0 } else { 0.5 }))
                        .border_color(p.alias_border_l3)
                        .child(skeleton_fill(Some(14.0), 14.0, cx))
                        .child(
                            div()
                                .h(px(10.0))
                                .w(relative(file.path_percent as f32 / 100.0))
                                .rounded(px(3.0))
                                .bg(p.alias_bg_skeleton),
                        )
                        .child(div().flex_1())
                        .child(skeleton_fill(Some(52.0), 10.0, cx))
                        .child(skeleton_fill(Some(14.0), 14.0, cx)),
                )
                .when(file.lines > 0, |this| {
                    this.child(
                        div()
                            .flex()
                            .py(px(5.0))
                            .child(skeleton_column(file.lines, index * 5, cx).into_any_element())
                            .when(columns == 2, |this| {
                                this.child(
                                    div()
                                        .border_l(px(0.5))
                                        .border_color(p.alias_border_l3)
                                        .child(skeleton_column(file.lines, index * 5, cx)),
                                )
                            }),
                    )
                })
        }))
}

/// Trigger of the filter-lens menu: layers glyph, label, optional count/progress, chevron.
pub fn lens_filter_trigger(
    label: impl Into<String>,
    status: Option<String>,
    active: bool,
    cx: &App,
) -> impl IntoElement {
    let p = cx.theme().palette;
    let (bg, fg) = if active {
        (
            p.alias_state_business_tertiary,
            p.alias_state_business_primary,
        )
    } else {
        (gpui::Rgba::default().into(), p.alias_label_secondary.into())
    };
    div()
        .id("forge-filter-lens")
        .flex_none()
        .flex()
        .items_center()
        .gap(px(4.0))
        .max_w(px(220.0))
        .h(px(28.0))
        .pl(px(8.0))
        .pr(px(6.0))
        .rounded(px(4.0))
        .bg(bg)
        .text_color(fg)
        .cursor_pointer()
        .child(icon("layers-outline").size(14.0).color(fg))
        .child(
            div()
                .min_w(px(0.0))
                .overflow_hidden()
                .text_ellipsis()
                .whitespace_nowrap()
                .text_size(px(12.0))
                .child(SharedString::from(label.into())),
        )
        .when_some(status, |this, status| {
            this.child(
                div()
                    .flex_none()
                    .text_size(px(12.0))
                    .opacity(0.8)
                    .child(SharedString::from(status)),
            )
        })
        .child(icon("chevron-down-outline").size(12.0).color(fg))
}

/// More-options toolbar button. Its menu entries are pure `view_menu_entries` data.
pub fn view_options_button(expanded: bool, cx: &App) -> impl IntoElement {
    let p = cx.theme().palette;
    div()
        .id("forge-view-options")
        .flex_none()
        .size(px(28.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.0))
        .cursor_pointer()
        .bg(if expanded {
            p.alias_interactive_bg_hover
        } else {
            gpui::Rgba::default().into()
        })
        .child(
            icon("ellipsis-outline")
                .size(16.0)
                .color(p.alias_label_secondary),
        )
}

/// Resting seats of a Session row: worktree branch plus most-urgent change-request glyph.
pub fn session_row_icons(
    worktree: bool,
    top: Option<(
        crate::units::u048a::status::ChangeRequestTone,
        crate::units::u044::types::ChecksRollup,
    )>,
    cx: &App,
) -> impl IntoElement {
    let p = cx.theme().palette;
    div()
        .flex()
        .items_center()
        .when(worktree, |this| {
            this.child(
                div()
                    .flex_none()
                    .h(px(20.0))
                    .flex()
                    .items_center()
                    .text_color(p.alias_label_tertiary)
                    .child(
                        icon("branch-outline")
                            .size(13.0)
                            .color(p.alias_label_tertiary),
                    ),
            )
        })
        .when_some(top, |this, (tone, checks)| {
            let checks =
                (checks != crate::units::u044::types::ChecksRollup::None).then_some(checks);
            this.child(div().flex_none().h(px(20.0)).flex().items_center().child(
                crate::units::u048a::ui::change_request_glyph(tone, checks, 14.0, cx),
            ))
        })
}

/// Native hover-card section rows derived by `session_hover_model`.
pub fn session_hover_section(
    model: &crate::units::u067b::session_hover::SessionHoverModel,
    worktree_note: impl Into<String>,
    state_text: impl Fn(&crate::units::u067b::session_hover::SessionHoverChange) -> String,
    more_text: Option<String>,
    cx: &App,
) -> impl IntoElement {
    let p = cx.theme().palette;
    div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .when_some(model.worktree.as_ref(), |this, worktree| {
            this.child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.0))
                    .child(
                        icon("branch-outline")
                            .size(12.0)
                            .color(p.alias_label_tertiary),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .min_w(px(0.0))
                            .child(
                                div()
                                    .font_family(cx.theme().typography.code_family.clone())
                                    .text_size(px(12.0))
                                    .line_height(px(16.0))
                                    .text_color(p.alias_label_primary)
                                    .overflow_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(SharedString::from(worktree.branch.clone())),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .line_height(px(16.0))
                                    .text_color(p.alias_label_tertiary)
                                    .child(SharedString::from(worktree_note.into())),
                            ),
                    ),
            )
        })
        .children(model.changes.iter().map(|change| {
            div()
                .flex()
                .items_start()
                .gap(px(8.0))
                .child(div().flex_none().h(px(16.0)).flex().items_center().child(
                    crate::units::u048a::ui::change_request_glyph(change.tone, None, 12.0, cx),
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .min_w(px(0.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .line_height(px(16.0))
                                .text_color(p.alias_label_primary)
                                .overflow_hidden()
                                .text_ellipsis()
                                .whitespace_nowrap()
                                .child(SharedString::from(change.title.clone())),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .line_height(px(16.0))
                                .text_color(p.alias_label_tertiary)
                                .child(SharedString::from(state_text(change))),
                        ),
                )
        }))
        .when_some(more_text, |this, text| {
            this.child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(16.0))
                    .text_color(p.alias_label_tertiary)
                    .child(SharedString::from(text)),
            )
        })
}
