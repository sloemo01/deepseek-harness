//! GPUI right-sidebar shell: tab strip, pane stack, floating panes and empty state.

use dsh_ui_prelude::components::{icon_button, truncated};
use dsh_ui_prelude::gpui::{
    Context, Div, MouseButton, Render, SharedString, Window, div, prelude::*, px,
};
use dsh_ui_prelude::locale::Catalog;
use dsh_ui_prelude::metrics::radius;
use dsh_ui_prelude::{ActiveTheme, Locale, icon};

use super::controller::SidebarRightController;
use super::locales;
use super::model::{SidebarPaneState, occurrence_key};

/// Oracle docking-kit strip geometry (`dockkit.module.css`): a 38px row whose
/// 28px content band sits at its bottom.
const STRIP_HEIGHT: f32 = 38.0;
const STRIP_TOP_INSET: f32 = 10.0;
const STRIP_START_INSET: f32 = 10.0;
const STRIP_END_INSET: f32 = 6.0;
const STRIP_GAP: f32 = 4.0;
const CHIP_HEIGHT: f32 = 28.0;
const CHIP_MIN_WIDTH: f32 = 80.0;
const CHIP_MAX_WIDTH: f32 = 170.0;
const CHIP_PADDING_X: f32 = 10.0;
const CHIP_TITLE_GAP: f32 = 5.0;
const CHIP_CLOSE_SIZE: f32 = 20.0;
const CONTROL_GLYPH: f32 = 15.0;

fn locale(cx: &dsh_ui_prelude::gpui::App) -> Locale {
    cx.try_global::<Catalog>()
        .map_or(Locale::En, |catalog| catalog.locale())
}

pub fn sidebar_copy(
    cx: &dsh_ui_prelude::gpui::App,
    key: &str,
    args: &[(&str, &str)],
) -> SharedString {
    locales::copy(locale(cx), key, args).into()
}

/// Native right sidebar controller view. Page bodies are supplied by narrow
/// registration facades; this shell owns every tab/layout interaction.
pub struct SidebarRightView {
    pub controller: SidebarRightController,
    pub render_body: Option<fn(&SidebarPaneState, &mut Context<Self>) -> SharedString>,
}

impl SidebarRightView {
    pub fn new(controller: SidebarRightController) -> Self {
        Self {
            controller,
            render_body: None,
        }
    }

    fn strip_control(
        &self,
        id: &'static str,
        glyph: &'static str,
        label: SharedString,
        cx: &mut Context<Self>,
    ) -> dsh_ui_prelude::gpui::Stateful<Div> {
        icon_button(id, glyph, CONTROL_GLYPH, cx)
            .tooltip(move |_, cx| cx.new(|_| StripTooltip(label.clone())).into())
    }

    fn pane(
        &mut self,
        pane: SidebarPaneState,
        floating: bool,
        fullscreen: bool,
        first_column: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = cx.theme().palette;
        let has_guide = pane.tabs.iter().any(|tab| tab.guide);
        let pane_id = pane.id.clone();
        let mut strip = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(STRIP_GAP))
            .h(px(STRIP_HEIGHT))
            .pt(px(STRIP_TOP_INSET))
            .pl(px(if fullscreen && first_column {
                88.0
            } else {
                STRIP_START_INSET
            }))
            .pr(px(STRIP_END_INSET))
            .overflow_hidden();
        let mut tabs_row = div().flex().items_center().min_w_0().overflow_hidden();
        for (index, tab) in pane.tabs.iter().cloned().enumerate() {
            let key = occurrence_key(&tab);
            let active = pane.active.as_deref() == Some(key.as_str());
            let close_key = key.clone();
            let pane_id_for_click = pane_id.clone();
            let title: SharedString = if tab.guide {
                sidebar_copy(cx, "tab.guide.title", &[])
            } else {
                tab.title.clone().unwrap_or_else(|| tab.page.clone()).into()
            };
            let mut chip = div()
                .id(SharedString::from(format!("right-tab-{key}")))
                .group("right-tab-chip")
                .relative()
                .flex()
                .flex_none()
                .items_center()
                .min_w(px(CHIP_MIN_WIDTH))
                .max_w(px(CHIP_MAX_WIDTH))
                .h(px(CHIP_HEIGHT))
                .px(px(CHIP_PADDING_X))
                .cursor_pointer()
                .rounded(px(radius::SM))
                .text_size(px(13.0))
                .line_height(px(18.0))
                .whitespace_nowrap()
                .text_color(if active {
                    p.alias_label_primary
                } else {
                    p.alias_label_secondary
                })
                .when(active, |this| this.bg(p.alias_markdown_tag))
                .hover(move |style| {
                    if active {
                        style.bg(p.alias_markdown_tag)
                    } else {
                        style.bg(p.alias_interactive_bg_hover)
                    }
                })
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, _, cx| {
                        if let Some(target) =
                            pane_mut_for_select(&mut this.controller, &pane_id_for_click)
                        {
                            target.active = Some(key.clone());
                            this.controller.layout.revision += 1;
                        }
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(CHIP_TITLE_GAP))
                        .min_w_0()
                        .overflow_hidden()
                        .when(tab.guide, |this| {
                            this.child(icon("compass-outline").size(16.0))
                        })
                        .child(truncated(title)),
                );
            if !tab.guide {
                chip = chip.child(
                    div()
                        .id(SharedString::from(format!("right-close-{close_key}")))
                        .absolute()
                        .top(px(4.0))
                        .right(px(4.0))
                        .size(px(CHIP_CLOSE_SIZE))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(radius::SM))
                        .cursor_pointer()
                        .text_color(p.alias_label_tertiary)
                        .when(!active, |this| this.invisible())
                        .group_hover("right-tab-chip", |style| style.visible())
                        .hover(move |style| {
                            style
                                .visible()
                                .bg(p.alias_interactive_bg_hover)
                                .text_color(p.alias_label_primary)
                        })
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _, _, cx| {
                                this.controller.close(&close_key);
                                cx.notify();
                                cx.stop_propagation();
                            }),
                        )
                        .child(icon("close-outline").size(14.0)),
                );
            }
            if index > 0 {
                tabs_row = tabs_row.child(
                    div()
                        .flex_none()
                        .w(px(10.0))
                        .h(px(CHIP_HEIGHT))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            div()
                                .w(px(0.5))
                                .h(px(14.0))
                                .bg(p.alias_border_l4)
                                .opacity(if active { 0.0 } else { 1.0 }),
                        ),
                );
            }
            tabs_row = tabs_row.child(chip);
        }
        strip = strip.child(tabs_row).child(div().flex_1().min_w_0());
        if !has_guide {
            let add_label = sidebar_copy(cx, "dock.addTab", &[]);
            strip = strip.child(
                self.strip_control("right-add-tab", "plus-outline", add_label, cx)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.controller.open_guide();
                        cx.notify();
                    })),
            );
        }
        let can_split = pane.active.is_some() && !floating;
        let split_key = pane.active.clone();
        let split_label = sidebar_copy(cx, "dock.splitPane", &[]);
        strip = strip.child(
            self.strip_control("right-split-pane", "compare-split-outline", split_label, cx)
                .when(!can_split, |this| this.opacity(0.4))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(key) = split_key.clone() {
                        let _ = this.controller.split(&key);
                        cx.notify();
                    }
                })),
        );
        if first_column {
            let mode_label = sidebar_copy(
                cx,
                if fullscreen {
                    "chrome.exitFullscreen"
                } else {
                    "chrome.toFullscreen"
                },
                &[],
            );
            strip = strip.child(
                self.strip_control(
                    "right-toggle-fullscreen",
                    if fullscreen {
                        "sidebar-right-exit-fullscreen"
                    } else {
                        "sidebar-right-fullscreen"
                    },
                    mode_label,
                    cx,
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    this.controller.toggle_fullscreen();
                    cx.notify();
                })),
            );
            let collapse_label = sidebar_copy(cx, "chrome.collapse", &[]);
            strip = strip.child(
                self.strip_control("right-collapse", "panel-left-outline", collapse_label, cx)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.controller.toggle_expanded();
                        cx.notify();
                    })),
            );
        }

        let mut body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .overflow_hidden()
            .bg(p.alias_bg_base);
        if pane.tabs.is_empty() {
            body = body.child(
                div()
                    .p(px(12.0))
                    .text_size(px(13.0))
                    .text_color(p.alias_label_tertiary)
                    .child(sidebar_copy(cx, "dock.emptyPane", &[])),
            );
        } else if let Some(render) = self.render_body {
            body = body.child(render(&pane, cx));
        } else {
            body = body.child(
                div()
                    .p(px(12.0))
                    .text_size(px(13.0))
                    .text_color(p.alias_label_tertiary)
                    .child(sidebar_copy(cx, "tab.unavailable", &[])),
            );
        }
        div()
            .flex()
            .flex_col()
            .h_full()
            .flex_1()
            .min_w_0()
            .bg(p.alias_bg_base)
            .when(floating, |this| {
                this.border(px(0.5))
                    .border_color(p.alias_border_l2)
                    .rounded(px(radius::LG))
                    .shadow_md()
            })
            .child(strip)
            .child(body)
    }
}

struct StripTooltip(SharedString);

impl Render for StripTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(radius::SM))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .text_size(px(12.0))
            .line_height(px(18.0))
            .child(self.0.clone())
    }
}

fn pane_mut_for_select<'a>(
    controller: &'a mut SidebarRightController,
    id: &str,
) -> Option<&'a mut SidebarPaneState> {
    if controller.layout.primary.id == id {
        return Some(&mut controller.layout.primary);
    }
    if controller
        .layout
        .secondary
        .as_ref()
        .is_some_and(|pane| pane.id == id)
    {
        return controller.layout.secondary.as_mut();
    }
    controller.layout.floating.get_mut(id)
}

impl Render for SidebarRightView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let expanded = self.controller.is_expanded();
        let viewport_width = f32::from(window.viewport_size().width);
        let fullscreen = self.controller.layout.fullscreen || viewport_width < 768.0;
        let width = if fullscreen {
            viewport_width + 1.0
        } else {
            self.controller.layout.width
        };
        let mut root = div()
            .relative()
            .h_full()
            .w(px(if expanded { width } else { 0.0 }))
            .when(!expanded, |this| this.overflow_hidden())
            .flex()
            .bg(p.alias_bg_base)
            .border_l(px(0.5))
            .border_color(p.alias_border_l4)
            .text_color(p.alias_label_primary)
            .text_size(px(13.0));
        if expanded {
            let primary = self.controller.layout.primary.clone();
            let secondary = self.controller.layout.secondary.clone();
            let floating = self.controller.layout.floating.clone();
            let mut panes = div().flex().flex_row().size_full().min_w_0();
            panes = panes.child(self.pane(primary, false, fullscreen, true, cx));
            if let Some(secondary) = secondary {
                panes = panes
                    .child(div().flex_none().w(px(0.5)).h_full().bg(p.alias_border_l4))
                    .child(self.pane(secondary, false, fullscreen, false, cx));
            }
            root = root.child(panes);
            for pane in floating.into_values() {
                let x = pane.x.unwrap_or(72.0);
                let y = pane.y.unwrap_or(72.0);
                let width = pane.width.max(240.0);
                let height = pane.height.unwrap_or(480.0).max(160.0);
                root = root.child(
                    div()
                        .absolute()
                        .left(px(x))
                        .top(px(y))
                        .w(px(width))
                        .h(px(height))
                        .child(self.pane(pane, true, fullscreen, false, cx)),
                );
            }
        }
        root
    }
}
