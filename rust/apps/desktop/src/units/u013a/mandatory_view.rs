//! Native GPUI render adapter for the mandatory-update surface.

use dsh_ui_prelude::gpui::{
    ClickEvent, Context, EventEmitter, FontWeight, InteractiveElement, IntoElement, ParentElement,
    Render, ScrollHandle, StatefulInteractiveElement, Styled, Window, div, px,
};
use dsh_ui_prelude::{ActiveTheme, InputModality};

use super::mandatory_model::{MandatoryRenderModel, MandatoryUpdateAction};

/// User action emitted to the shell. The shell validates version/revision again;
/// this event never authorizes an update by itself.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MandatoryUpdateActionRequest {
    pub action: MandatoryUpdateAction,
}

/// Native mandatory-update modal. Geometry and copy follow `update-dialog.css`
/// plus `mandatory-update.css`: a centered maximum-380px panel, 24px radius,
/// 22/24px padding, 16/24 title, 14/22 body, 12px status spacing, and a sticky
/// vertical action column.
pub struct MandatoryUpdateSurface {
    model: MandatoryRenderModel,
    scroll: ScrollHandle,
}

impl EventEmitter<MandatoryUpdateActionRequest> for MandatoryUpdateSurface {}

impl MandatoryUpdateSurface {
    pub fn new() -> Self {
        Self {
            model: MandatoryRenderModel::default(),
            scroll: ScrollHandle::new(),
        }
    }

    pub fn apply_model(&mut self, model: MandatoryRenderModel, cx: &mut Context<Self>) {
        if self.model.technical_details != model.technical_details {
            self.scroll
                .set_offset(dsh_ui_prelude::gpui::point(px(0.0), px(0.0)));
        }
        self.model = model;
        cx.notify();
    }

    pub fn model(&self) -> &MandatoryRenderModel {
        &self.model
    }

    fn emit(action: MandatoryUpdateAction, cx: &mut Context<Self>) {
        cx.emit(MandatoryUpdateActionRequest { action });
        cx.notify();
    }

    fn button(
        &self,
        id: &'static str,
        label: String,
        action: MandatoryUpdateAction,
        primary: bool,
        disabled: bool,
        pill: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let palette = cx.theme().palette;
        let fill = if primary {
            palette.alias_button_primary_fill
        } else {
            palette.alias_interactive_bg_hover
        };
        let ink = if primary {
            palette.alias_label_primary_inverted
        } else {
            palette.alias_label_secondary
        };
        let mut button = div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .min_h(if primary { px(44.0) } else { px(32.0) })
            .px(if primary { px(16.0) } else { px(8.0) })
            .py(if primary { px(9.0) } else { px(5.0) })
            .rounded(if pill { px(999.0) } else { px(12.0) })
            .text_size(px(14.0))
            .line_height(px(22.0))
            .font_weight(FontWeight(500.0))
            .text_color(ink);
        if primary {
            button = button.bg(fill);
        }
        if disabled {
            button = button.opacity(0.5);
        } else {
            button = button
                .cursor_pointer()
                .hover(move |style| style.bg(fill))
                .on_click(cx.listener(move |_, event: &ClickEvent, _, cx| {
                    if event.is_keyboard() {
                        return;
                    }
                    InputModality::set(cx, InputModality::Pointer);
                    Self::emit(action, cx);
                }));
        }
        button.child(label)
    }
}

impl Render for MandatoryUpdateSurface {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let model = self.model.clone();
        let viewport = window.viewport_size();
        let palette = cx.theme().palette;
        let typography = cx.theme().typography.clone();
        let width = px(380.0).min((viewport.width - px(32.0)).max(px(0.0)));
        let max_height = (viewport.height - px(32.0)).max(px(0.0));
        let opacity = if model.visible { 1.0 } else { 0.0 };

        let mut panel = div()
            .id("mandatory-update-panel")
            .flex()
            .flex_col()
            .w(width)
            .max_h(max_height)
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .pt(px(22.0))
            .px(px(24.0))
            .pb(px(24.0))
            .rounded(px(24.0))
            .bg(palette.alias_bg_layer_1)
            .text_color(palette.alias_label_primary)
            .font_family(typography.text_family.clone())
            .child(
                div()
                    .min_h(px(28.0))
                    .mb(px(12.0))
                    .text_size(px(16.0))
                    .line_height(px(24.0))
                    .font_weight(FontWeight(500.0))
                    .child(model.title.clone()),
            )
            .child(
                div()
                    .text_size(px(14.0))
                    .line_height(px(22.0))
                    .whitespace_normal()
                    .child(model.detail.clone()),
            );

        if !model.version.is_empty() {
            panel = panel.child(
                div()
                    .mt(px(12.0))
                    .text_size(px(14.0))
                    .line_height(px(22.0))
                    .text_color(palette.alias_label_secondary)
                    .child(model.version.clone()),
            );
        }
        if !model.status.is_empty() {
            panel = panel.child(
                div()
                    .mt(px(12.0))
                    .text_size(px(14.0))
                    .line_height(px(22.0))
                    .text_color(palette.alias_label_secondary)
                    .child(model.status.clone()),
            );
        }
        if !model.progress_hidden {
            let percent = model.progress_value.clamp(0, 100) as f32 / 100.0;
            panel = panel.child(
                div()
                    .mt(px(12.0))
                    .h(px(4.0))
                    .w_full()
                    .bg(palette.alias_border_l2)
                    .child(
                        div()
                            .h(px(4.0))
                            .w(dsh_ui_prelude::gpui::relative(percent))
                            .bg(palette.alias_button_primary_fill),
                    ),
            );
        }
        if !model.error_hidden && !model.error.is_empty() {
            panel = panel.child(
                div()
                    .mt(px(12.0))
                    .text_size(px(14.0))
                    .line_height(px(22.0))
                    .text_color(palette.alias_state_error_primary)
                    .child(model.error.clone()),
            );
        }
        if !model.technical_details_hidden {
            panel = panel.child(
                div()
                    .mt(px(12.0))
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(palette.alias_label_secondary)
                    .child(model.technical_details_label.clone()),
            );
            if model.technical_details_open {
                panel = panel.child(
                    div()
                        .id("mandatory-technical-content")
                        .mt(px(8.0))
                        .p(px(10.0))
                        .max_h(px(180.0))
                        .overflow_y_scroll()
                        .rounded(px(8.0))
                        .bg(palette.alias_markdown_code_block)
                        .font_family(typography.code_family.clone())
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .whitespace_normal()
                        .child(model.technical_details.clone()),
                );
            }
        }

        if !model.actions_hidden {
            let mut actions = div()
                .id("mandatory-update-actions")
                .flex()
                .flex_col()
                .gap(px(8.0))
                .mt(px(20.0))
                .bg(palette.alias_bg_layer_1);
            if !model.update_hidden {
                let action = match model.update_action.as_str() {
                    "download" => MandatoryUpdateAction::Download,
                    "install" => MandatoryUpdateAction::Install,
                    _ => MandatoryUpdateAction::Refresh,
                };
                actions = actions.child(self.button(
                    "mandatory-update-primary",
                    model.update_label.clone(),
                    action,
                    true,
                    model.update_disabled,
                    true,
                    cx,
                ));
            }
            if !model.refresh_hidden {
                actions = actions.child(self.button(
                    "mandatory-update-refresh",
                    model.refresh_label.clone(),
                    MandatoryUpdateAction::Refresh,
                    false,
                    model.refresh_disabled,
                    true,
                    cx,
                ));
            }
            if !model.page_hidden {
                actions = actions.child(self.button(
                    "mandatory-update-page",
                    model.page_label.clone(),
                    MandatoryUpdateAction::Page,
                    false,
                    false,
                    false,
                    cx,
                ));
            }
            if !model.later_hidden {
                actions = actions.child(self.button(
                    "mandatory-update-later",
                    model.later_label.clone(),
                    MandatoryUpdateAction::Later,
                    false,
                    false,
                    false,
                    cx,
                ));
            }
            panel = panel.child(actions);
        }

        if !model.fallback_hidden {
            let mut fallback = div()
                .id("mandatory-update-fallback")
                .border_t(px(1.0))
                .border_color(palette.alias_border_l2)
                .mt(px(12.0))
                .pt(px(12.0))
                .text_size(px(12.0))
                .line_height(px(20.0))
                .text_color(palette.alias_label_secondary)
                .child(format!("{} ", model.browser_message));
            fallback = fallback.child(
                div()
                    .id("mandatory-update-copy")
                    .cursor_pointer()
                    .text_color(palette.alias_link)
                    .on_click(cx.listener(|_, event: &ClickEvent, _, cx| {
                        if !event.is_keyboard() {
                            Self::emit(MandatoryUpdateAction::Copy, cx);
                        }
                    }))
                    .child(model.copy_label.clone()),
            );
            if !model.copy_message.is_empty() {
                fallback = fallback.child(
                    div()
                        .text_color(palette.alias_state_error_primary)
                        .child(model.copy_message.clone()),
                );
            }
            if !model.manual_copy_hidden {
                fallback = fallback.child(
                    div().mt(px(8.0)).child(model.address_label.clone()).child(
                        div()
                            .mt(px(4.0))
                            .p(px(8.0))
                            .rounded(px(8.0))
                            .border(px(1.0))
                            .border_color(palette.alias_border_l2)
                            .bg(palette.alias_markdown_code_block)
                            .font_family(typography.code_family.clone())
                            .text_size(px(12.0))
                            .line_height(px(20.0))
                            .child(model.address.clone()),
                    ),
                );
            }
            panel = panel.child(fallback);
        }

        div()
            .id("mandatory-update-root")
            .w(viewport.width)
            .h(viewport.height)
            .flex()
            .items_center()
            .justify_center()
            .bg(palette.alias_bg_mask_1)
            .opacity(opacity)
            .occlude()
            .child(panel)
    }
}
