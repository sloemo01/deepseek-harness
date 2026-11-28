//! Responsive Settings panel chrome owned by the shell composition layer.

use dsh_ui_prelude::gpui::{
    AnyElement, App, Div, FocusHandle, FontWeight, MouseButton, ScrollHandle, prelude::*,
};
use dsh_ui_prelude::metrics::radius;
use dsh_ui_prelude::{ActiveTheme, Elevation, Locale, Platform, components, div, icon, px};

use super::super::u158a::{
    Dispatch, Gesture, NAV_RAIL_WIDTH, PANEL_MAX_HEIGHT, PANEL_WIDTH, SettingsDocumentState,
    SettingsDocumentStatus, SettingsSectionRow, copy, interactive_row,
};
use super::composition::SettingsSectionRegistry;

/// Narrow browser-layout threshold. Native Windows and macOS chrome retain the
/// desktop rail exactly like the oracle's platform exclusions; Linux follows
/// the browser full-viewport composition below this width.
pub const NARROW_PANEL_VIEWPORT: f32 = 768.0;

pub fn uses_compact_panel(viewport_width: f32, platform: Platform) -> bool {
    platform == Platform::Linux && viewport_width < NARROW_PANEL_VIEWPORT
}

#[allow(clippy::too_many_arguments)]
pub fn render_settings_panel(
    registry: &SettingsSectionRegistry,
    rows: &[SettingsSectionRow],
    active_id: Option<&str>,
    document: Option<&SettingsDocumentState>,
    nav_scroll: &ScrollHandle,
    options_scroll: &ScrollHandle,
    active_section_body: AnyElement,
    viewport_width: f32,
    panel_focus: &FocusHandle,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> dsh_ui_prelude::gpui::Stateful<Div> {
    let theme = cx.theme();
    let p = theme.palette;
    let compact = uses_compact_panel(viewport_width, theme.platform);
    let active = active_id
        .filter(|id| rows.iter().any(|r| r.id == *id))
        .or_else(|| rows.first().map(|r| r.id.as_str()));

    let close_mask = dispatch.clone();
    let close_esc = dispatch.clone();

    let mut nav_list =
        div()
            .id("settings-nav-list")
            .flex()
            .gap(px(if compact { 4.0 } else { 2.0 }));
    nav_list = if compact {
        nav_list
            .flex_row()
            .px(px(16.0))
            .pt(px(12.0))
            .pb(px(14.0))
            .overflow_x_scroll()
    } else {
        nav_list.flex_col().px(px(12.0)).pb(px(16.0))
    };
    for (idx, row) in rows.iter().enumerate() {
        let is_active = active == Some(row.id.as_str());
        let cell = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .h(px(if compact { 40.0 } else { 36.0 }))
            .when(compact, |d| {
                d.flex_1()
                    .flex_none()
                    .justify_center()
                    .min_w(px(108.0))
                    .px(px(14.0))
            })
            .when(!compact, |d| d.px(px(10.0)))
            .rounded(px(radius::MD))
            .text_size(px(14.0))
            .line_height(px(22.0))
            .text_color(if is_active {
                p.alias_label_primary
            } else {
                p.alias_label_secondary
            })
            .when(is_active, |d| {
                d.bg(p.specific_sidebar_nav_item_active)
                    .font_weight(FontWeight::MEDIUM)
            })
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .child(
                icon(registry.icon_glyph(&row.id, is_active))
                    .size(16.0)
                    .color(if is_active {
                        p.alias_label_primary
                    } else {
                        p.alias_label_secondary
                    }),
            )
            .child(components::truncated(row.label.clone()));

        let item = interactive_row(
            ("settings-nav", idx),
            cell,
            Gesture::SelectSection(row.id.clone()),
            dispatch,
            cx,
        );
        nav_list = nav_list.child(if is_active {
            item.track_focus(panel_focus)
        } else {
            item
        });
    }

    let mut header_actions = div().flex().items_center().justify_end().gap(px(8.0));
    if let Some(doc) = document
        && doc.status == SettingsDocumentStatus::Ready
    {
        if doc.error.is_some() {
            header_actions = header_actions.child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_state_error_primary)
                    .child(copy(locale, "openDocument.error")),
            );
        }
        let doc_btn = div()
            .px(px(10.0))
            .py(px(4.0))
            .rounded(px(radius::SM))
            .border_1()
            .border_color(p.alias_border_l1)
            .text_size(px(12.0))
            .text_color(if doc.opening {
                p.alias_label_tertiary
            } else {
                p.alias_label_secondary
            })
            .when(!doc.opening, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            })
            .when(doc.opening, |d| d.cursor_default().opacity(0.55))
            .child(copy(locale, "openDocument"));
        if doc.opening {
            header_actions = header_actions.child(doc_btn.id("settings-open-document"));
        } else {
            header_actions = header_actions.child(interactive_row(
                "settings-open-document",
                doc_btn,
                Gesture::OpenSettingsDocument,
                dispatch,
                cx,
            ));
        }
    }

    let close_btn = interactive_row(
        "settings-close",
        div()
            .flex()
            .items_center()
            .justify_center()
            .size(px(28.0))
            .rounded(px(radius::SM))
            .text_color(p.alias_label_secondary)
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .child(icon("close-outline").size(14.0)),
        Gesture::Close,
        dispatch,
        cx,
    );

    let mut title = div()
        .flex()
        .flex_none()
        .items_center()
        .text_size(px(16.0))
        .line_height(px(24.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.alias_label_primary)
        .child(copy(locale, "title"));
    if active.is_none() {
        title = title.track_focus(panel_focus);
    }

    let header = div()
        .flex()
        .flex_none()
        .items_center()
        .justify_end()
        .gap(px(8.0))
        .when(compact, |d| h_auto_header(d))
        .when(!compact, |d| d.h(px(54.0)).px(px(20.0)))
        .child(header_actions)
        .child(close_btn);

    fn h_auto_header(d: Div) -> Div {
        d.h_auto().pt(px(20.0)).pr(px(16.0)).pl(px(10.0))
    }

    let options = div()
        .flex_1()
        .min_h_0()
        .when(compact, |d| d.px(px(16.0)).pb(px(24.0)))
        .when(!compact, |d| d.px(px(24.0)).pb(px(24.0)))
        .child(components::scroll_area(
            "settings-options-scroll",
            options_scroll,
            Elevation::L2,
            active_section_body,
            cx,
        ));

    let panel_body = if compact {
        let nav_strip = div().flex_none().w_full().overflow_hidden().child(nav_list);
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_start()
                    .justify_between()
                    .child(title.pt(px(22.0)).pl(px(16.0)).min_w_0())
                    .child(header),
            )
            .child(nav_strip)
            .child(options)
    } else {
        let left_column = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(NAV_RAIL_WIDTH))
            .h_full()
            .border_r(px(0.5))
            .border_color(p.alias_border_l2)
            .child(title.h(px(54.0)).px(px(20.0)))
            .child(div().flex_1().min_h_0().child(components::scroll_area(
                "settings-nav-scroll",
                nav_scroll,
                Elevation::L2,
                nav_list,
                cx,
            )));
        let right_column = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(header)
            .child(options);
        div()
            .flex()
            .size_full()
            .child(left_column)
            .child(right_column)
    };

    let mut panel = div()
        .id("settings-modal-panel")
        .flex()
        .when(compact, |d| d.size_full().rounded(px(0.0)))
        .when(!compact, |d| {
            d.w(px(PANEL_WIDTH))
                .h(px(PANEL_MAX_HEIGHT))
                .max_w_full()
                .max_h_full()
                .rounded(px(radius::PANEL))
        })
        .overflow_hidden()
        .bg(p.alias_bg_layer_2)
        .shadow(theme.elevation_prominent(p.alias_border_l1))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_key_down(move |event, window, cx| {
            if !event.is_held && event.keystroke.key == "escape" {
                cx.stop_propagation();
                close_esc(Gesture::Close, window, cx);
            }
        })
        .child(panel_body);
    panel = panel.track_focus(panel_focus);

    div()
        .id("settings-modal-overlay")
        .absolute()
        .inset_0()
        .flex()
        .when(!compact, |d| d.items_center().justify_center().p(px(24.0)))
        .when(compact, |d| d.items_start().justify_start())
        .bg(p.alias_bg_mask_1)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            close_mask(Gesture::Close, window, cx);
        })
        .child(panel)
}
