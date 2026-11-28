//! Native GPUI Plugin Marketplace (`pluginMarket`).
//!
//! Mirrors `packages/client/ui-plugin-market/src/client`:
//! - Catalog search, category & official-only filtering, sort order.
//! - Per-plugin install/update/uninstall lifecycle state.
//! - GPUI view: `render_plugin_market` with search/filter bar, plugin cards, and action buttons.

pub mod locales;

use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    App, Div, ElementId, FontWeight, MouseButton, SharedString, Window, div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale, icon, metrics::radius};

pub const LOCALE_NAMESPACE: &str = "pluginMarket";

pub fn t(locale: Locale, key: &str) -> &'static str {
    locales::lookup(locale, key)
        .or_else(|| locales::lookup(Locale::En, key))
        .unwrap_or("")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PluginInstallState {
    NotInstalled,
    Installing,
    Installed,
    UpdateAvailable,
    Uninstalling,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarketPluginEntry {
    pub id: String,
    pub name: String,
    pub summary: String,
    pub author: String,
    pub version: String,
    pub category: String,
    pub official: bool,
    pub install_state: PluginInstallState,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PluginMarketState {
    pub query: String,
    pub selected_category: Option<String>,
    pub official_only: bool,
    pub loading: bool,
    pub error: Option<String>,
    pub plugins: Vec<MarketPluginEntry>,
    pub selected_plugin_id: Option<String>,
}

impl PluginMarketState {
    pub fn filtered_plugins(&self) -> Vec<&MarketPluginEntry> {
        let q = self.query.trim().to_lowercase();
        self.plugins
            .iter()
            .filter(|p| {
                if self.official_only && !p.official {
                    return false;
                }
                if let Some(cat) = &self.selected_category {
                    if !p.category.eq_ignore_ascii_case(cat) {
                        return false;
                    }
                }
                if q.is_empty() {
                    return true;
                }
                p.name.to_lowercase().contains(&q)
                    || p.summary.to_lowercase().contains(&q)
                    || p.id.to_lowercase().contains(&q)
                    || p.author.to_lowercase().contains(&q)
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginMarketAction {
    SelectPlugin(String),
    Install(String),
    Update(String),
    Uninstall(String),
    ToggleOfficialOnly,
    SelectCategory(Option<String>),
    Refresh,
}

pub type Dispatch = Rc<dyn Fn(PluginMarketAction, &mut Window, &mut App)>;

pub fn render_plugin_market(
    state: &PluginMarketState,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let d_official = Rc::clone(dispatch);
    let d_refresh = Rc::clone(dispatch);

    let header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .pb(px(12.0))
        .border_b_1()
        .border_color(p.alias_border_l1)
        .child(
            div()
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.alias_label_primary)
                .child(t(locale, "title")),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .id("market-official-filter")
                        .px(px(10.0))
                        .py(px(4.0))
                        .rounded(px(radius::PILL))
                        .bg(if state.official_only {
                            p.alias_brand_primary
                        } else {
                            p.alias_bg_layer_1
                        })
                        .text_size(px(12.0))
                        .text_color(if state.official_only {
                            p.alias_label_on_color
                        } else {
                            p.alias_label_secondary
                        })
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                            d_official(PluginMarketAction::ToggleOfficialOnly, w, cx);
                        })
                        .child("Official"),
                )
                .child(
                    div()
                        .id("market-refresh-btn")
                        .flex()
                        .items_center()
                        .justify_center()
                        .w(px(28.0))
                        .h(px(28.0))
                        .rounded(px(radius::SM))
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                            d_refresh(PluginMarketAction::Refresh, w, cx);
                        })
                        .child(
                            icon("refresh-outline")
                                .size(14.0)
                                .color(p.alias_label_secondary),
                        ),
                ),
        );

    let mut grid = div().flex().flex_col().gap(px(8.0)).pt(px(12.0));
    let filtered = state.filtered_plugins();

    if state.loading {
        grid = grid.child(
            div()
                .p(px(20.0))
                .text_size(px(13.0))
                .text_color(p.alias_label_tertiary)
                .child(t(locale, "loading")),
        );
    } else if filtered.is_empty() {
        grid = grid.child(
            div()
                .p(px(20.0))
                .text_size(px(13.0))
                .text_color(p.alias_label_tertiary)
                .child(t(locale, "empty")),
        );
    } else {
        for plugin in filtered {
            let id_sel = plugin.id.clone();
            let d_sel = Rc::clone(dispatch);
            let id_act = plugin.id.clone();
            let d_act = Rc::clone(dispatch);
            let st = plugin.install_state;

            let (btn_label, btn_action) = match st {
                PluginInstallState::NotInstalled | PluginInstallState::Error => (
                    t(locale, "install"),
                    Some(PluginMarketAction::Install(id_act)),
                ),
                PluginInstallState::Installing => (t(locale, "installing"), None),
                PluginInstallState::Installed => (
                    t(locale, "uninstall"),
                    Some(PluginMarketAction::Uninstall(id_act)),
                ),
                PluginInstallState::UpdateAvailable => (
                    t(locale, "update"),
                    Some(PluginMarketAction::Update(id_act)),
                ),
                PluginInstallState::Uninstalling => (t(locale, "uninstalling"), None),
            };

            let mut card = div()
                .id(ElementId::Name(SharedString::from(format!(
                    "market-plugin-{}",
                    plugin.id
                ))))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .p(px(12.0))
                .rounded(px(radius::MD))
                .border_1()
                .border_color(p.alias_border_l2)
                .bg(p.alias_bg_layer_1)
                .cursor_pointer()
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    d_sel(PluginMarketAction::SelectPlugin(id_sel.clone()), w, cx);
                })
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.0))
                                .child(
                                    icon("plugin-pinwheel-outline")
                                        .size(15.0)
                                        .color(p.alias_brand_primary),
                                )
                                .child(
                                    div()
                                        .text_size(px(14.0))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(p.alias_label_primary)
                                        .truncate()
                                        .child(SharedString::from(plugin.name.clone())),
                                )
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(p.alias_label_tertiary)
                                        .child(SharedString::from(format!("v{}", plugin.version))),
                                ),
                        )
                        .child(
                            div()
                                .text_size(px(12.0))
                                .text_color(p.alias_label_secondary)
                                .truncate()
                                .child(SharedString::from(plugin.summary.clone())),
                        ),
                );

            let btn = div()
                .id(ElementId::Name(SharedString::from(format!(
                    "market-plugin-action-{}",
                    plugin.id
                ))))
                .px(px(12.0))
                .py(px(5.0))
                .rounded(px(radius::SM))
                .bg(
                    if matches!(
                        st,
                        PluginInstallState::NotInstalled | PluginInstallState::UpdateAvailable
                    ) {
                        p.alias_brand_primary
                    } else {
                        p.alias_bg_layer_2
                    },
                )
                .text_size(px(12.0))
                .text_color(
                    if matches!(
                        st,
                        PluginInstallState::NotInstalled | PluginInstallState::UpdateAvailable
                    ) {
                        p.alias_label_on_color
                    } else {
                        p.alias_label_secondary
                    },
                )
                .when_some(btn_action, |el, act| {
                    el.cursor_pointer()
                        .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                            cx.stop_propagation();
                            d_act(act.clone(), w, cx);
                        })
                })
                .child(SharedString::from(if btn_label.is_empty() {
                    format!("{st:?}")
                } else {
                    btn_label.to_string()
                }));

            card = card.child(btn);
            grid = grid.child(card);
        }
    }

    div()
        .flex()
        .flex_col()
        .size_full()
        .p(px(16.0))
        .child(header)
        .child(grid)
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
    fn filters_by_query_category_and_official() {
        let mut s = PluginMarketState {
            plugins: vec![
                MarketPluginEntry {
                    id: "dsh-web".into(),
                    name: "Web Search".into(),
                    summary: "Search the web".into(),
                    author: "DeepSeek".into(),
                    version: "1.0.0".into(),
                    category: "tools".into(),
                    official: true,
                    install_state: PluginInstallState::Installed,
                },
                MarketPluginEntry {
                    id: "comm-theme".into(),
                    name: "Nord Theme".into(),
                    summary: "Dark theme".into(),
                    author: "Community".into(),
                    version: "0.2.0".into(),
                    category: "themes".into(),
                    official: false,
                    install_state: PluginInstallState::NotInstalled,
                },
            ],
            ..Default::default()
        };
        assert_eq!(s.filtered_plugins().len(), 2);
        s.official_only = true;
        assert_eq!(s.filtered_plugins().len(), 1);
        s.query = "theme".into();
        assert!(s.filtered_plugins().is_empty());
    }
}
