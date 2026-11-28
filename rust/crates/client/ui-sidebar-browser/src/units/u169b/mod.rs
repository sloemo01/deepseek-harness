//! Native GPUI Right-Sidebar Browser Preview (`sidebarBrowser`).
//!
//! Mirrors `packages/client/ui-sidebar-browser/src/client`:
//! - Browser session state (URL, title, navigation history, loading/error, viewport dimensions,
//!   interactive takeover mode vs read-only stream).
//! - GPUI view: `render_browser_body` with navigation controls, URL bar, takeover toggle,
//!   and viewport status/frame container.

pub mod locales;

use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    App, Div, FontWeight, MouseButton, SharedString, Window, div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale, icon, metrics::radius};

pub const LOCALE_NAMESPACE: &str = "sidebarBrowser";
pub const BROWSER_KIND: &str = "browser";
pub const BROWSER_ID: &str = "dsh.sidebar-right.browser";

pub fn t(locale: Locale, key: &str) -> &'static str {
    locales::lookup(locale, key)
        .or_else(|| locales::lookup(Locale::En, key))
        .unwrap_or("")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserConnectionState {
    Idle,
    Connecting,
    Connected,
    Disconnected,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserState {
    pub url: String,
    pub title: String,
    pub can_go_back: bool,
    pub can_go_forward: bool,
    pub loading: bool,
    pub interactive_control: bool,
    pub connection: BrowserConnectionState,
    pub error: Option<String>,
    pub viewport_width: u32,
    pub viewport_height: u32,
}

impl Default for BrowserState {
    fn default() -> Self {
        Self {
            url: String::new(),
            title: String::new(),
            can_go_back: false,
            can_go_forward: false,
            loading: false,
            interactive_control: false,
            connection: BrowserConnectionState::Idle,
            error: None,
            viewport_width: 1280,
            viewport_height: 800,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrowserAction {
    Back,
    Forward,
    Reload,
    Navigate(String),
    ToggleControl,
    OpenExternal(String),
    Reconnect,
}

pub type Dispatch = Rc<dyn Fn(BrowserAction, &mut Window, &mut App)>;

pub fn render_browser_body(
    state: &BrowserState,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let d_back = Rc::clone(dispatch);
    let d_fwd = Rc::clone(dispatch);
    let d_reload = Rc::clone(dispatch);
    let d_ctrl = Rc::clone(dispatch);

    let toolbar =
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .h(px(40.0))
            .px(px(10.0))
            .border_b_1()
            .border_color(p.alias_border_l1)
            .child(
                div()
                    .id("browser-back-btn")
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(26.0))
                    .h(px(26.0))
                    .rounded(px(radius::XS))
                    .when(state.can_go_back, |s| {
                        s.cursor_pointer()
                            .hover(move |h| h.bg(p.alias_interactive_bg_hover))
                            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                d_back(BrowserAction::Back, w, cx);
                            })
                    })
                    .child(
                        icon("chevron-left-outline")
                            .size(14.0)
                            .color(if state.can_go_back {
                                p.alias_label_secondary
                            } else {
                                p.alias_label_dimmed
                            }),
                    ),
            )
            .child(
                div()
                    .id("browser-forward-btn")
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(26.0))
                    .h(px(26.0))
                    .rounded(px(radius::XS))
                    .when(state.can_go_forward, |s| {
                        s.cursor_pointer()
                            .hover(move |h| h.bg(p.alias_interactive_bg_hover))
                            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                d_fwd(BrowserAction::Forward, w, cx);
                            })
                    })
                    .child(icon("chevron-right-outline").size(14.0).color(
                        if state.can_go_forward {
                            p.alias_label_secondary
                        } else {
                            p.alias_label_dimmed
                        },
                    )),
            )
            .child(
                div()
                    .id("browser-reload-btn")
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(26.0))
                    .h(px(26.0))
                    .rounded(px(radius::XS))
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                        d_reload(BrowserAction::Reload, w, cx);
                    })
                    .child(
                        icon("refresh-outline")
                            .size(14.0)
                            .color(p.alias_label_secondary),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .flex_1()
                    .min_w_0()
                    .h(px(28.0))
                    .px(px(10.0))
                    .rounded(px(radius::SM))
                    .bg(p.alias_bg_layer_1)
                    .border_1()
                    .border_color(p.alias_border_l1)
                    .child(
                        icon("globe-outline")
                            .size(13.0)
                            .color(p.alias_label_tertiary),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(if state.url.is_empty() {
                                p.alias_label_tertiary
                            } else {
                                p.alias_label_primary
                            })
                            .truncate()
                            .child(SharedString::from(if state.url.is_empty() {
                                "about:blank".to_string()
                            } else {
                                state.url.clone()
                            })),
                    ),
            )
            .child(
                div()
                    .id("browser-control-toggle")
                    .px(px(8.0))
                    .py(px(4.0))
                    .rounded(px(radius::SM))
                    .bg(if state.interactive_control {
                        p.alias_brand_primary
                    } else {
                        p.alias_bg_layer_1
                    })
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if state.interactive_control {
                        p.alias_label_on_color
                    } else {
                        p.alias_label_secondary
                    })
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                        d_ctrl(BrowserAction::ToggleControl, w, cx);
                    })
                    .child(if state.interactive_control {
                        t(locale, "control.release")
                    } else {
                        t(locale, "control.take")
                    }),
            );

    let stage = div()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .flex_1()
        .min_h_0()
        .bg(p.alias_bg_layer_1)
        .gap(px(8.0))
        .child(
            icon("browse-outline")
                .size(28.0)
                .color(p.alias_label_tertiary),
        )
        .child(
            div()
                .text_size(px(13.0))
                .text_color(p.alias_label_secondary)
                .child(SharedString::from(state.error.clone().unwrap_or_else(
                    || format!("{} × {}", state.viewport_width, state.viewport_height),
                ))),
        );

    div()
        .flex()
        .flex_col()
        .size_full()
        .child(toolbar)
        .child(stage)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_eight_locales_cover_all_keys() {
        for lang in [
            Locale::En,
            Locale::Zh,
            Locale::Ja,
            Locale::Es,
            Locale::Fr,
            Locale::De,
            Locale::Ru,
            Locale::Pt,
        ] {
            for key in locales::KEYS {
                assert!(locales::lookup(lang, key).is_some(), "missing {key}");
            }
        }
    }
}
