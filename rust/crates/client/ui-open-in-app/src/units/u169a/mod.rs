//! Native GPUI "Open in App" Launcher (`openInApp`).
//!
//! Mirrors `packages/client/ui-open-in-app/src/client`:
//! - Discovered external applications (VS Code, Cursor, Zed, Finder/Explorer, Terminal, etc.)
//!   with preferred/default app pinning.
//! - GPUI split-button / dropdown launcher: `render_open_in_app_menu`.

pub mod locales;

use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    App, Div, ElementId, MouseButton, SharedString, Window, div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale, icon, metrics::radius};

pub const LOCALE_NAMESPACE: &str = "openInApp";

pub fn t(locale: Locale, key: &str) -> &'static str {
    locales::lookup(locale, key)
        .or_else(|| locales::lookup(Locale::En, key))
        .unwrap_or("")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalAppEntry {
    pub id: String,
    pub label: String,
    pub available: bool,
    pub is_terminal: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenInAppState {
    pub apps: Vec<ExternalAppEntry>,
    pub preferred_app_id: Option<String>,
    pub menu_open: bool,
    pub last_error: Option<String>,
}

impl OpenInAppState {
    pub fn available_apps(&self) -> Vec<&ExternalAppEntry> {
        self.apps.iter().filter(|a| a.available).collect()
    }

    pub fn primary_app(&self) -> Option<&ExternalAppEntry> {
        self.preferred_app_id
            .as_deref()
            .and_then(|id| self.apps.iter().find(|a| a.available && a.id == id))
            .or_else(|| self.apps.iter().find(|a| a.available))
    }

    pub fn select_preferred(&mut self, app_id: impl Into<String>) {
        self.preferred_app_id = Some(app_id.into());
        self.menu_open = false;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenInAppAction {
    OpenWith { app_id: String, target_path: String },
    ToggleMenu,
    DismissMenu,
}

pub type Dispatch = Rc<dyn Fn(OpenInAppAction, &mut Window, &mut App)>;

pub fn render_open_in_app_menu(
    state: &OpenInAppState,
    target_path: &str,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let primary = state.primary_app();
    let d_toggle = Rc::clone(dispatch);

    let mut trigger_row = div().flex().items_center().gap(px(2.0));
    if let Some(app) = primary {
        let app_id = app.id.clone();
        let path = target_path.to_string();
        let d_open = Rc::clone(dispatch);
        trigger_row = trigger_row.child(
            div()
                .id("open-in-app-primary")
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(28.0))
                .px(px(10.0))
                .rounded_l(px(radius::SM))
                .border_1()
                .border_color(p.alias_border_l2)
                .bg(p.alias_bg_layer_1)
                .cursor_pointer()
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    d_open(
                        OpenInAppAction::OpenWith {
                            app_id: app_id.clone(),
                            target_path: path.clone(),
                        },
                        w,
                        cx,
                    );
                })
                .child(
                    icon("right-up-outline")
                        .size(13.0)
                        .color(p.alias_label_secondary),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(p.alias_label_primary)
                        .child(SharedString::from(app.label.clone())),
                ),
        );
    }

    trigger_row = trigger_row.child(
        div()
            .id("open-in-app-chevron")
            .flex()
            .items_center()
            .justify_center()
            .w(px(24.0))
            .h(px(28.0))
            .rounded_r(px(radius::SM))
            .border_1()
            .border_color(p.alias_border_l2)
            .bg(p.alias_bg_layer_1)
            .cursor_pointer()
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                d_toggle(OpenInAppAction::ToggleMenu, w, cx);
            })
            .child(
                icon("chevron-down-outline")
                    .size(12.0)
                    .color(p.alias_label_secondary),
            ),
    );

    let mut wrap = div().flex().flex_col().gap(px(4.0)).child(trigger_row);
    if state.menu_open {
        let mut menu = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(4.0))
            .min_w(px(180.0))
            .rounded(px(radius::MD))
            .bg(p.alias_bg_layer_2)
            .border_1()
            .border_color(p.alias_border_l2);

        let avail = state.available_apps();
        if avail.is_empty() {
            menu = menu.child(
                div()
                    .px(px(8.0))
                    .py(px(6.0))
                    .text_size(px(12.0))
                    .text_color(p.alias_label_tertiary)
                    .child(t(locale, "empty")),
            );
        } else {
            for app in avail {
                let id = app.id.clone();
                let path = target_path.to_string();
                let is_pref = state.preferred_app_id.as_deref() == Some(app.id.as_str());
                let d_item = Rc::clone(dispatch);
                menu = menu.child(
                    div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "open-in-app-item-{}",
                            app.id
                        ))))
                        .flex()
                        .items_center()
                        .justify_between()
                        .h(px(30.0))
                        .px(px(8.0))
                        .rounded(px(radius::SM))
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                            d_item(
                                OpenInAppAction::OpenWith {
                                    app_id: id.clone(),
                                    target_path: path.clone(),
                                },
                                w,
                                cx,
                            );
                        })
                        .child(
                            div()
                                .text_size(px(13.0))
                                .text_color(p.alias_label_primary)
                                .child(SharedString::from(app.label.clone())),
                        )
                        .when(is_pref, |s| {
                            s.child(
                                icon("check-outline")
                                    .size(13.0)
                                    .color(p.alias_brand_primary),
                            )
                        }),
                );
            }
        }
        wrap = wrap.child(menu);
    }

    wrap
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

    #[test]
    fn primary_app_prefers_available_pinned_app() {
        let mut s = OpenInAppState {
            apps: vec![
                ExternalAppEntry {
                    id: "vscode".into(),
                    label: "VS Code".into(),
                    available: false,
                    is_terminal: false,
                },
                ExternalAppEntry {
                    id: "zed".into(),
                    label: "Zed".into(),
                    available: true,
                    is_terminal: false,
                },
                ExternalAppEntry {
                    id: "finder".into(),
                    label: "Finder".into(),
                    available: true,
                    is_terminal: false,
                },
            ],
            preferred_app_id: Some("vscode".into()),
            ..Default::default()
        };
        assert_eq!(s.primary_app().map(|a| a.id.as_str()), Some("zed"));
        s.select_preferred("finder");
        assert_eq!(s.primary_app().map(|a| a.id.as_str()), Some("finder"));
    }
}
