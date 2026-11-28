//! GPUI right-sidebar shell: tab strip, pane stack, floating panes and empty state.

use dsh_ui_prelude::gpui::{
    Context, MouseButton, Render, SharedString, Window, div, prelude::*, px,
};
use dsh_ui_prelude::locale::Catalog;
use dsh_ui_prelude::{ActiveTheme, Locale, icon};

use super::controller::SidebarRightController;
use super::locales;
use super::model::{SidebarPaneState, occurrence_key};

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

    fn pane(
        &mut self,
        pane: SidebarPaneState,
        floating: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let p = cx.theme().palette;
        let mut strip = div()
            .flex()
            .items_center()
            .h(px(32.0))
            .border_b_1()
            .border_color(p.alias_border_l1)
            .overflow_hidden();
        for tab in pane.tabs.clone() {
            let key = occurrence_key(&tab);
            let active = pane.active.as_deref() == Some(key.as_str());
            let close_key = key.clone();
            let pane_id = pane.id.clone();
            strip = strip.child(
                div()
                    .id(SharedString::from(format!("right-tab-{key}")))
                    .flex()
                    .items_center()
                    .h_full()
                    .pl(px(9.0))
                    .pr(px(4.0))
                    .gap(px(5.0))
                    .cursor_pointer()
                    .bg(if active {
                        p.alias_bg_base
                    } else {
                        p.alias_bg_layer_1
                    })
                    .text_color(if active {
                        p.alias_label_primary
                    } else {
                        p.alias_label_secondary
                    })
                    .hover(move |style| {
                        style.bg(if active {
                            p.alias_bg_base
                        } else {
                            p.alias_bg_layer_2
                        })
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(target) =
                                pane_mut_for_select(&mut this.controller, &pane_id)
                            {
                                target.active = Some(key.clone());
                                this.controller.layout.revision += 1;
                            }
                            cx.notify();
                        }),
                    )
                    .child(icon(if tab.guide { "fish" } else { "file" }).size(12.0))
                    .child(tab.title.clone().unwrap_or_else(|| tab.page.clone()))
                    .when(tab.dirty, |this| {
                        this.child(div().size(px(6.0)).rounded_full().bg(p.alias_label_caption))
                    })
                    .child(
                        div()
                            .id(SharedString::from(format!("right-close-{close_key}")))
                            .size(px(18.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .hover(move |style| style.bg(p.alias_button_tool_bar_hover))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, _, cx| {
                                    this.controller.close(&close_key);
                                    cx.notify();
                                    cx.stop_propagation();
                                }),
                            )
                            .child(icon("close").size(10.0)),
                    ),
            );
        }
        let mut body = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .bg(p.alias_bg_base);
        if pane.tabs.is_empty() {
            body = body.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(p.alias_label_secondary)
                    .child(sidebar_copy(cx, "empty", &[])),
            );
        } else if let Some(render) = self.render_body {
            body = body.child(render(&pane, cx));
        }
        div()
            .flex()
            .flex_col()
            .h_full()
            .flex_1()
            .when(floating, |this| {
                this.border_1()
                    .border_color(p.alias_border_l1)
                    .rounded(px(8.0))
                    .shadow_md()
            })
            .child(strip)
            .child(body)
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
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let expanded = self.controller.is_expanded();
        let width = self.controller.layout.width;
        let mut root = div()
            .h_full()
            .w(px(if expanded { width } else { 0.0 }))
            .when(!expanded, |this| this.overflow_hidden())
            .flex()
            .bg(p.alias_bg_layer_1)
            .border_l_1()
            .border_color(p.alias_border_l1)
            .text_color(p.alias_label_primary)
            .text_size(px(13.0));
        if expanded {
            let primary = self.controller.layout.primary.clone();
            let secondary = self.controller.layout.secondary.clone();
            let mut panes = div().flex().flex_col().size_full();
            panes = panes.child(self.pane(primary, false, cx));
            if let Some(secondary) = secondary {
                panes = panes
                    .child(div().h(px(1.0)).bg(p.alias_border_l1))
                    .child(self.pane(secondary, false, cx));
            }
            root = root.child(panes);
        }
        root
    }
}
