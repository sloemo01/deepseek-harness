//! GPUI Appearance and font settings rows.

use std::sync::Arc;

use dsh_ui_prelude::{
    ActiveTheme, FocusRing,
    gpui::{self, Context, FocusHandle, Render, Window, div, prelude::*, px},
    icon,
};

use super::{
    locales,
    runtime::ThemeRuntime,
    settings::{FontRole, ThemePreference},
};

fn key(role: FontRole, suffix: &str) -> String {
    format!("fontSize.{}.{}", role.as_str(), suffix)
}

/// Appearance preference row: title plus Light/Dark/System cubes. Selection
/// follows the persisted preference, never the resolved active theme.
pub struct AppearanceRow {
    runtime: Arc<ThemeRuntime>,
    locale: String,
    focus: FocusHandle,
}

impl AppearanceRow {
    pub fn new(
        runtime: Arc<ThemeRuntime>,
        locale: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            runtime,
            locale: locale.into(),
            focus: cx.focus_handle(),
        }
    }

    pub fn sync(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }
}

impl Render for AppearanceRow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let palette = &cx.theme().palette;
        let snapshot = self.runtime.snapshot();
        let locale = self.locale.clone();
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .py(px(16.0))
            .border_b(px(0.5))
            .border_color(palette.alias_border_l2)
            .child(div().text_size(px(14.0)).line_height(px(22.0)).text_color(palette.alias_label_primary).child(locales::t(&locale, "appearance.title")))
            .child(
                div()
                    .flex()
                    .gap(px(12.0))
                    .children([
                        (ThemePreference::Light, "appearance.light", "sun-outline"),
                        (ThemePreference::Dark, "appearance.dark", "moon-outline"),
                        (ThemePreference::System, "appearance.system", "follow-system-outline"),
                    ].into_iter().map(|(preference, label_key, glyph)| {
                        let selected = snapshot.preference == preference;
                        div()
                            .id(gpui::SharedString::from(format!("appearance-{}", preference.as_str())))
                            .track_focus(&self.focus)
                            .focus_ring(cx)
                            .w(px(183.0))
                            .h(px(84.0))
                            .px(px(32.0))
                            .py(px(20.0))
                            .rounded(px(20.0))
                            .border(px(1.0))
                            .border_color(if selected { palette.alias_border_selected } else { palette.alias_border_l2 })
                            .when(selected, |style| style.bg(palette.alias_interactive_bg_hover))
                            .hover(|style| style.bg(palette.alias_interactive_bg_hover).border_color(palette.alias_border_selected))
                            .cursor_pointer()
                            .flex()
                            .flex_col()
                            .items_center()
                            .justify_center()
                            .gap(px(4.0))
                            .text_size(px(14.0))
                            .line_height(px(22.0))
                            .text_color(palette.alias_label_primary)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Err(error) = this.runtime.set_theme(preference.as_str()) {
                                    dsh_ui_prelude::tracing::error!(%error, "theme preference write failed");
                                }
                                cx.notify();
                            }))
                            .child(icon(glyph).medium().size(20.0).color(palette.alias_label_secondary))
                            .child(locales::t(&locale, label_key))
                    })),
            )
    }
}

/// Font settings group: text size row, disclosure, family rows and code/terminal steppers.
pub struct FontSettingsGroup {
    runtime: Arc<ThemeRuntime>,
    locale: String,
    open: bool,
    focus: FocusHandle,
}

impl FontSettingsGroup {
    pub fn new(
        runtime: Arc<ThemeRuntime>,
        locale: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            runtime,
            locale: locale.into(),
            open: false,
            focus: cx.focus_handle(),
        }
    }

    fn adjust(&mut self, role: FontRole, delta: i32, cx: &mut Context<Self>) {
        let snapshot = self.runtime.snapshot();
        let spec = role.spec();
        let next = (snapshot.font_sizes.get(role) as i32 + delta)
            .clamp(spec.min as i32, spec.max as i32) as u32;
        if let Err(error) = self.runtime.set_font_size(role, next) {
            dsh_ui_prelude::tracing::error!(%error, "font size write failed");
        }
        cx.notify();
    }

    fn size_row(
        &self,
        role: FontRole,
        cx: &mut Context<Self>,
        expander: bool,
    ) -> impl gpui::IntoElement {
        let palette = &cx.theme().palette;
        let snapshot = self.runtime.snapshot();
        let value = snapshot.font_sizes.get(role);
        let spec = role.spec();
        let locale = self.locale.clone();
        let title = locales::t(&locale, &key(role, "title"));
        let description = locales::t(&locale, &key(role, "description"));
        let up_id = format!("font-{}-increase", role.as_str());
        let down_id = format!("font-{}-decrease", role.as_str());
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
                    .pr(px(48.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .line_height(px(22.0))
                            .text_color(palette.alias_label_primary)
                            .child(title),
                    )
                    .child(
                        div()
                            .mt(px(4.0))
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .text_color(palette.alias_label_tertiary)
                            .child(description),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .h(px(36.0))
                            .min_w(px(72.0))
                            .px(px(12.0))
                            .rounded(px(8.0))
                            .bg(palette.alias_bg_module_platform)
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().text_size(px(14.0)).child(value.to_string()))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .id(gpui::SharedString::from(up_id))
                                            .cursor_pointer()
                                            .when(value >= spec.max, |style| style.opacity(0.35))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.adjust(role, 1, cx)
                                            }))
                                            .child(icon("chevron-up-outline").size(9.0)),
                                    )
                                    .child(
                                        div()
                                            .id(gpui::SharedString::from(down_id))
                                            .cursor_pointer()
                                            .when(value <= spec.min, |style| style.opacity(0.35))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.adjust(role, -1, cx)
                                            }))
                                            .child(icon("chevron-down-outline").size(9.0)),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(14.0))
                            .text_color(palette.alias_label_secondary)
                            .child(locales::t(&locale, "fontSize.unit")),
                    )
                    .when(expander, |control| {
                        control.child(
                            div()
                                .id("font-settings-expander")
                                .track_focus(&self.focus)
                                .focus_ring(cx)
                                .cursor_pointer()
                                .size(px(28.0))
                                .rounded(px(8.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|style| style.bg(palette.alias_interactive_bg_hover))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.open = !this.open;
                                    cx.notify();
                                }))
                                .child(
                                    icon("chevron-down-outline")
                                        .size(12.0)
                                        .color(palette.alias_label_secondary),
                                ),
                        )
                    }),
            )
    }

    fn family_row(&self, role: FontRole, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let palette = &cx.theme().palette;
        let snapshot = self.runtime.snapshot();
        let locale = self.locale.clone();
        let value = snapshot.font_families.get(role).to_owned();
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
                    .pr(px(48.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .line_height(px(22.0))
                            .child(locales::t(
                                &locale,
                                &format!("fontFamily.{}.title", role.as_str()),
                            )),
                    )
                    .child(
                        div()
                            .mt(px(4.0))
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .text_color(palette.alias_label_tertiary)
                            .child(locales::t(
                                &locale,
                                &format!("fontFamily.{}.description", role.as_str()),
                            )),
                    ),
            )
            .child(
                div()
                    .h(px(36.0))
                    .w(px(220.0))
                    .px(px(10.0))
                    .rounded(px(8.0))
                    .bg(palette.alias_bg_module_platform)
                    .flex()
                    .items_center()
                    .text_size(px(14.0))
                    .text_color(if value.is_empty() {
                        palette.alias_label_tertiary
                    } else {
                        palette.alias_label_primary
                    })
                    .child(if value.is_empty() {
                        locales::t(&locale, "fontFamily.placeholder")
                    } else {
                        value
                    }),
            )
    }
}

impl Render for FontSettingsGroup {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let mut group = div()
            .flex()
            .flex_col()
            .child(self.size_row(FontRole::Text, cx, true));
        if self.open {
            group = group.child(
                div()
                    .id("font-settings-region")
                    .child(self.family_row(FontRole::Text, cx))
                    .child(self.family_row(FontRole::Code, cx))
                    .child(self.size_row(FontRole::Code, cx, false))
                    .child(self.family_row(FontRole::Terminal, cx))
                    .child(self.size_row(FontRole::Terminal, cx, false)),
            );
        }
        group
    }
}
