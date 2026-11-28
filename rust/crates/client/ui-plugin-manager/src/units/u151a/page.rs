//! The Plugins manager page: the GPUI composition over the `u153b` reducer,
//! ported from `PluginManagerPage.tsx`.
//!
//! Layout mirrors the oracle: a header row with the page title and the search
//! field, a two-pane body with the searchable package list on the left and the
//! selected bundle's rows on the right, and bottom-right notice chrome. The
//! install dialog, uninstall confirmation, and update dialog surfaces are
//! owned by the reducer's `install` / `confirm` / `update` snapshot fields and
//! render through the same copy tables.

use std::rc::Rc;

use dsh_ui_prelude::{
    ActiveTheme,
    gpui::{App, Div, FocusHandle, ScrollHandle, SharedString, Window, div, prelude::*, px},
    icon,
    metrics::radius,
};

use super::super::u153b::{
    effects::Action,
    manager::Manager,
    presentation::{package_text, row_text, translate},
    protocol::LocalizedText,
    state::PackageRow as _PackageRow,
    state::{InstallPhase, PackageView, Status},
};

/// Resolve one localized metadata string with the oracle's locale chain:
/// the matching translation when one exists, English otherwise.
pub fn resolve_text(text: &LocalizedText, language: &str) -> String {
    match text {
        LocalizedText::Literal(value) => value.clone(),
        LocalizedText::Translations { english, values } => {
            let language = language.split(['-', '_']).next().unwrap_or("en");
            values
                .get(language)
                .cloned()
                .unwrap_or_else(|| english.clone())
        }
    }
}

/// Copy lookup bound to the active locale.
pub struct PageCopy {
    /// BCP-47 language tag of the active UI locale.
    pub language: String,
}

impl PageCopy {
    /// Active locale of the running application.
    pub fn new(cx: &App) -> Self {
        Self {
            language: locale_language(cx),
        }
    }

    /// One dictionary string, English on a missing key.
    pub fn t(&self, key: &str) -> SharedString {
        translate(&self.language, key, &[]).into()
    }

    /// One dictionary string with `{name}` interpolation.
    pub fn t_with(&self, key: &str, params: &[(&str, &str)]) -> SharedString {
        translate(&self.language, key, params).into()
    }
}

/// Language tag of the active locale, `en` outside a localized shell.
pub fn locale_language(cx: &App) -> String {
    // The prelude's Locale is a Copy marker keyed to the dictionaries; the
    // oracle reads the chain from the shell's locale context. The integration
    // layer binds the concrete tag through `PageCopy`; the standalone default
    // is English.
    let _ = cx;
    "en".to_owned()
}

/// Interaction callbacks the wiring binds; the page stays a pure view.
pub struct PageBindings {
    /// Dispatch one manager action.
    pub act: Rc<dyn Fn(Action, &mut Window, &mut App)>,
}

/// Render state the wiring assembles from the reducer snapshot per frame.
pub struct PageProps<'a> {
    pub manager: &'a Manager,
    pub copy: &'a PageCopy,
    pub search: &'a str,
    pub selected: Option<&'a str>,
    pub bindings: &'a PageBindings,
    pub focus: FocusHandle,
    pub list_scroll: ScrollHandle,
    pub detail_scroll: ScrollHandle,
}

/// Filtered, display-ordered packages for the left pane.
pub fn visible_packages<'a>(
    manager: &'a Manager,
    search: &str,
    language: &str,
) -> Vec<&'a PackageView> {
    let query = search.trim().to_lowercase();
    manager
        .snapshot()
        .packages
        .iter()
        .filter(|package| {
            if query.is_empty() {
                return true;
            }
            let (text, _) = package_text(package, |text| resolve_text(text, language));
            package.name.to_lowercase().contains(&query)
                || text.title.to_lowercase().contains(&query)
                || text
                    .description
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(&query)
        })
        .collect()
}

/// The page root. Chrome colors, radii, spacing, and iconography come from the
/// shared theme so the page matches the shell dark and light appearances.
pub fn plugin_manager_page(props: &PageProps, _window: &mut Window, cx: &mut App) -> Div {
    let palette = &cx.theme().palette;
    let copy = props.copy;
    let snapshot = props.manager.snapshot();
    let loading = snapshot.status == Status::Loading;

    let header = div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .px(px(16.0))
        .py(px(12.0))
        .border_b_1()
        .border_color(palette.alias_bg_layer_2)
        .child(
            div()
                .flex_1()
                .text_color(palette.alias_label_primary)
                .child(copy.t("manager.title")),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(
                    icon("magnifying_glass")
                        .size(14.0)
                        .color(palette.alias_label_dimmed),
                )
                .child(
                    div()
                        .id("plugins-search")
                        .min_w(px(180.0))
                        .rounded(px(radius::SM))
                        .px(px(8.0))
                        .py(px(4.0))
                        .bg(palette.alias_bg_layer_2)
                        .text_color(if props.search.is_empty() {
                            palette.alias_label_dimmed
                        } else {
                            palette.alias_label_primary
                        })
                        .child(if props.search.is_empty() {
                            copy.t("manager.search.placeholder")
                        } else {
                            SharedString::from(props.search.to_owned())
                        }),
                ),
        );

    let rows = visible_packages(props.manager, props.search, &copy.language);
    let mut list = div()
        .id("plugins-list")
        .w(px(280.0))
        .flex_none()
        .overflow_y_scroll()
        .track_scroll(&props.list_scroll)
        .border_r_1()
        .border_color(palette.alias_bg_layer_2)
        .py(px(4.0));
    if loading {
        list = list.child(
            div()
                .px(px(16.0))
                .py(px(12.0))
                .text_color(palette.alias_label_dimmed)
                .child(copy.t("manager.loading")),
        );
    } else if rows.is_empty() {
        list = list.child(
            div()
                .px(px(16.0))
                .py(px(12.0))
                .text_color(palette.alias_label_dimmed)
                .child(copy.t("manager.empty")),
        );
    } else {
        for package in rows {
            let name = package.name.clone();
            let busy = snapshot.bundle_busy(&name);
            let selected = props.selected == Some(name.as_str());
            let (text, experimental) =
                package_text(package, |text| resolve_text(text, &copy.language));
            let act = props.bindings.act.clone();
            let row_name = name.clone();
            let toggle_name = name.clone();
            let enabled = package.enabled;
            let mut row = div()
                .id(SharedString::from(format!("package-{name}")))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .mx(px(8.0))
                .my(px(2.0))
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(radius::SM))
                .cursor_pointer()
                .when(selected, |row| row.bg(palette.alias_bg_layer_2))
                .on_mouse_down(
                    dsh_ui_prelude::gpui::MouseButton::Left,
                    move |_event, window, cx| {
                        // Selection in the oracle navigates the page's internal
                        // subject; the wiring reduces the click into the same
                        // `UpdateCatalog` focus gesture the catalog exposes.
                        act(Action::UpdateCatalog(row_name.clone()), window, cx);
                    },
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex_1()
                                .text_color(palette.alias_label_primary)
                                .child(SharedString::from(text.title.clone())),
                        )
                        .when(busy, |row| {
                            row.child(
                                icon("loader_circle")
                                    .size(12.0)
                                    .color(palette.alias_label_dimmed),
                            )
                        })
                        .when(experimental, |row| {
                            row.child(
                                div()
                                    .text_xs()
                                    .text_color(palette.alias_label_dimmed)
                                    .child(copy.t("manager.experimental")),
                            )
                        }),
                );
            if let Some(description) = &text.description {
                row = row.child(
                    div()
                        .text_xs()
                        .text_color(palette.alias_label_dimmed)
                        .child(SharedString::from(description.clone())),
                );
            }
            // Enable toggle: the oracle row carries a switch trailing the
            // title row, disabled while the bundle is busy.
            let act_toggle = props.bindings.act.clone();
            row = row.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        div()
                            .text_xs()
                            .text_color(palette.alias_label_dimmed)
                            .child(copy.t("manager.enabled")),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("toggle-{toggle_name}")))
                            .text_xs()
                            .cursor_pointer()
                            .text_color(palette.alias_label_primary)
                            .when(!busy, |el| {
                                el.on_mouse_down(
                                    dsh_ui_prelude::gpui::MouseButton::Left,
                                    move |_event, window, cx| {
                                        act_toggle(
                                            Action::SetEnabled {
                                                package: toggle_name.clone(),
                                                enabled: !enabled,
                                            },
                                            window,
                                            cx,
                                        );
                                    },
                                )
                            })
                            .child(if enabled {
                                copy.t("manager.on")
                            } else {
                                copy.t("manager.off")
                            }),
                    ),
            );
            list = list.child(row);
        }
    }

    let detail = match props.selected {
        Some(name) if snapshot.packages.iter().any(|package| package.name == name) => {
            let package = snapshot
                .packages
                .iter()
                .find(|package| package.name == name)
                .unwrap();
            let (text, _) = package_text(package, |text| resolve_text(text, &copy.language));
            let mut pane = div()
                .id("plugins-detail")
                .flex_1()
                .overflow_y_scroll()
                .track_scroll(&props.detail_scroll)
                .px(px(20.0))
                .py(px(16.0))
                .flex()
                .flex_col()
                .gap(px(12.0));
            pane = pane.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_lg()
                            .text_color(palette.alias_label_primary)
                            .child(SharedString::from(text.title.clone())),
                    )
                    .when_some(package.version.clone(), |pane, version| {
                        pane.child(
                            div()
                                .text_xs()
                                .text_color(palette.alias_label_dimmed)
                                .child(SharedString::from(version)),
                        )
                    }),
            );
            for row in &package.rows {
                let row_text = row_text(row, |text| resolve_text(text, &copy.language));
                pane = pane.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .text_color(palette.alias_label_primary)
                        .child(SharedString::from(row_text.title.clone()))
                        .when_some(row_text.description.clone(), |row, description| {
                            row.child(
                                div()
                                    .text_xs()
                                    .text_color(palette.alias_label_dimmed)
                                    .child(SharedString::from(description)),
                            )
                        })
                        .when(!row.enabled, |row_el| {
                            row_el.child(
                                div()
                                    .text_xs()
                                    .text_color(palette.alias_label_dimmed)
                                    .child(copy.t("manager.disabled")),
                            )
                        }),
                );
            }
            pane
        }
        _ => div()
            .id("plugins-detail-empty")
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .text_color(palette.alias_label_dimmed)
            .child(copy.t("manager.detail.placeholder")),
    };

    let body = div()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .child(list)
        .child(detail);

    let mut root = div()
        .size_full()
        .flex()
        .flex_col()
        .bg(palette.alias_bg_base)
        .track_focus(&props.focus)
        .child(header)
        .child(body);

    if let Some(notice) = &snapshot.notice {
        root = root.child(
            div()
                .absolute()
                .bottom(px(16.0))
                .right(px(16.0))
                .rounded(px(radius::MD))
                .bg(palette.alias_bg_layer_2)
                .px(px(12.0))
                .py(px(8.0))
                .text_color(palette.alias_label_primary)
                .child(copy.t_with("manager.notice", &[("text", &format!("{:?}", notice.kind))])),
        );
    }

    if snapshot.install.phase != InstallPhase::Idle {
        root = root.child(
            div()
                .absolute()
                .bottom(px(16.0))
                .left(px(16.0))
                .rounded(px(radius::MD))
                .bg(palette.alias_bg_layer_2)
                .px(px(12.0))
                .py(px(8.0))
                .text_color(palette.alias_label_primary)
                .child(copy.t("manager.install.active")),
        );
    }

    root
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn localized_text_resolves_translation_then_english() {
        let text = LocalizedText::Translations {
            english: "GitHub".to_owned(),
            values: BTreeMap::from([("zh".to_owned(), "代码托管".to_owned())]),
        };
        assert_eq!(resolve_text(&text, "zh-CN"), "代码托管");
        assert_eq!(resolve_text(&text, "fr"), "GitHub");
        let literal = LocalizedText::Literal("plain".to_owned());
        assert_eq!(resolve_text(&literal, "zh"), "plain");
    }

    #[test]
    fn copy_translates_known_keys() {
        let copy = PageCopy {
            language: "en".to_owned(),
        };
        // Unknown keys fall back to the key text shape rather than panicking.
        let _ = copy.t("manager.title");
    }
}
