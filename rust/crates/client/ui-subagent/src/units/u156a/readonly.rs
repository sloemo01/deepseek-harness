//! Read-only composer replacement for catalog-addressed subagent conversations.

use dsh_ui_prelude::ActiveTheme;
use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{Context, FontWeight, Render, Window, div, px};
use dsh_ui_prelude::metrics::radius;

use super::copy::SubagentCopy;
use super::model::ReadOnlyReason;

/// Explains why the normal composer is unavailable for the addressed child.
pub struct SubagentReadOnlyComposerView {
    reason: ReadOnlyReason,
    copy: SubagentCopy,
}

impl SubagentReadOnlyComposerView {
    pub fn new(reason: ReadOnlyReason, copy: SubagentCopy) -> Self {
        Self { reason, copy }
    }

    pub fn reason(&self) -> ReadOnlyReason {
        self.reason
    }

    pub fn set_reason(&mut self, reason: ReadOnlyReason, cx: &mut Context<Self>) {
        self.reason = reason;
        cx.notify();
    }
}

impl Render for SubagentReadOnlyComposerView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let one_shot = self.reason == ReadOnlyReason::OneShot;
        let title = self.copy.t(if one_shot {
            "readonly.oneShot.title"
        } else {
            "readonly.title"
        });
        let body = self.copy.t(if one_shot {
            "readonly.oneShot.body"
        } else {
            "readonly.unknown.body"
        });
        div()
            .flex()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .mx(px(24.0))
            .mb(px(20.0))
            .min_h(px(54.0))
            .px(px(16.0))
            .py(px(10.0))
            .border(px(0.5))
            .border_color(p.alias_border_l4)
            .rounded(px(radius::LG))
            .bg(p.alias_bg_layer_1)
            .text_color(p.alias_label_tertiary)
            .text_size(px(13.0))
            .line_height(px(20.0))
            .child(
                div()
                    .flex_none()
                    .text_color(p.alias_label_primary)
                    .font_weight(FontWeight(510.0))
                    .child(title),
            )
            .child(div().min_w_0().child(body))
    }
}
