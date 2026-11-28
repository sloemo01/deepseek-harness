//! GPUI Language preference row (`settings.general.item`).

use std::sync::Arc;

use dsh_ui_prelude::{
    ActiveTheme, FocusRing,
    gpui::prelude::*,
    gpui::{self, Context, FocusHandle, Render, Window, div, px},
    icon,
};

use super::runtime::{LocaleRuntime, LocaleSnapshot, SETTINGS_NS};

/// Native state behind the Language settings row. One row entity mirrors the
/// locale service snapshot; the runtime remains the only preference writer.
pub struct LanguageRow {
    runtime: Arc<LocaleRuntime>,
    snapshot: LocaleSnapshot,
    open: bool,
    focus: FocusHandle,
}

impl LanguageRow {
    pub fn new(runtime: Arc<LocaleRuntime>, cx: &mut Context<Self>) -> Self {
        let snapshot = runtime.snapshot();
        let focus = cx.focus_handle();
        Self {
            runtime,
            snapshot,
            open: false,
            focus,
        }
    }

    /// Mirror a locale snapshot after a service notification.
    pub fn sync(&mut self, cx: &mut Context<Self>) {
        let snapshot = self.runtime.snapshot();
        if snapshot != self.snapshot {
            self.snapshot = snapshot;
            cx.notify();
        }
    }

    fn active_label(&self) -> String {
        self.snapshot
            .locales
            .iter()
            .find(|option| option.id == self.snapshot.active)
            .map(|option| option.label.clone())
            .unwrap_or_else(|| self.snapshot.active.clone())
    }

    fn choose(&mut self, id: String, cx: &mut Context<Self>) {
        if let Err(error) = self.runtime.set_locale(&id) {
            dsh_ui_prelude::tracing::error!(%error, locale = id, "locale selection failed");
        }
        self.open = false;
        self.sync(cx);
    }
}

impl Render for LanguageRow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let palette = &cx.theme().palette;
        let title = self.runtime.translate(SETTINGS_NS, "language.title", None);
        let active = self.snapshot.active.clone();
        let active_label = self.active_label();
        let mut control = div().relative().flex_none().child(
            div()
                .id("language-selector")
                .track_focus(&self.focus)
                .focus_ring(cx)
                .flex()
                .items_center()
                .gap(px(12.0))
                .h(px(36.0))
                .px(px(14.0))
                .rounded(px(8.0))
                .bg(palette.alias_bg_module_platform)
                .hover(|style| style.bg(palette.alias_interactive_bg_hover))
                .cursor_pointer()
                .text_size(px(14.0))
                .line_height(px(22.0))
                .text_color(palette.alias_label_primary)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.open = !this.open;
                    cx.notify();
                }))
                .child(active_label)
                .child(
                    icon("chevron-down-outline")
                        .size(16.0)
                        .color(palette.alias_label_secondary),
                ),
        );
        if self.open {
            control = control.child(
                div()
                    .absolute()
                    .top(px(40.0))
                    .right(px(0.0))
                    .min_w(px(144.0))
                    .p(px(4.0))
                    .rounded(px(16.0))
                    .bg(palette.alias_bg_layer_3)
                    .shadow(cx.theme().elevation_panel(palette.alias_border_l2))
                    .flex()
                    .flex_col()
                    .children(self.snapshot.locales.iter().map(|option| {
                        let id = option.id.clone();
                        let selected = option.id == active;
                        div()
                            .id(gpui::SharedString::from(format!(
                                "language-option-{}",
                                option.id
                            )))
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(16.0))
                            .h(px(34.0))
                            .px(px(8.0))
                            .rounded(px(12.0))
                            .cursor_pointer()
                            .text_size(px(13.0))
                            .line_height(px(20.0))
                            .text_color(palette.alias_label_primary)
                            .hover(|style| style.bg(palette.alias_interactive_bg_hover))
                            .on_click(
                                cx.listener(move |this, _, _, cx| this.choose(id.clone(), cx)),
                            )
                            .child(option.label.clone())
                            .child(div().w(px(16.0)).when(selected, |check| {
                                check.child(
                                    icon("check-outline")
                                        .size(16.0)
                                        .color(palette.alias_label_secondary),
                                )
                            }))
                    })),
            );
        }

        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .py(px(16.0))
            .border_b(px(0.5))
            .border_color(palette.alias_border_l2)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .pr(px(48.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .line_height(px(22.0))
                            .text_color(palette.alias_label_primary)
                            .child(title),
                    ),
            )
            .child(control)
    }
}
