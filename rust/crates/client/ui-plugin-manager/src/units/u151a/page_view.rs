//! Native GPUI render adapter for `PluginManagerPage`.
//!
//! The adapter is deliberately data-in/gesture-out: stores, Host calls, slot
//! rendering, focus retention, and scroll measurement remain owned by the
//! composition layer while this file reproduces the source page's render tree,
//! hit behavior, copy resolution, and geometry.

use std::{collections::HashMap, rc::Rc};

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, Locale,
    composer::ComposerInput,
    div,
    gpui::{
        AnyElement, App, Div, ElementId, Entity, FontWeight, Hsla, SharedString, Window, deferred,
        prelude::*, rgba,
    },
    icon,
    metrics::radius,
    px,
};

use crate::units::{
    u153a::config_ledger::{ConfigLedger, OfficialItem, row_config_key},
    u153b::{
        effects::Action as ManagerAction,
        navigation::{Navigation, Origin, View},
        presentation::management_text,
        protocol::{Availability, FiberPhase, LocalizedText},
        state::{PackageRow, PackageView, Snapshot, Status, row_key},
    },
    u153c::slots::Tab,
    u159a::{NoCommon, PluginManagerCopy},
};

use super::{
    page_model::{
        self, CARD_ARTWORK_SIZE, INSTALLED_TAB, PackageStatus, ROW_ARTWORK_SIZE, derive_lists,
        derive_page, display_package, display_row, filter_rows, package_status, parts_summary,
        row_dot_state, row_state_key, rows_visibility, update_available, updates_note,
        version_update,
    },
    style,
};

/// Gesture emitted by the page. `Manager` payloads are exactly the reducer's actions;
/// navigation and activation are registration-owned local state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PageGesture {
    Manager(ManagerAction),
    Navigate(View),
    Tab(String),
    Activate(Option<String>),
    /// Toggle a Versions section disclosure; `prereleases` selects which disclosure control.
    VersionDisclosure {
        package: String,
        prereleases: bool,
    },
    /// Toggle local visibility of the install guide.
    InstallGuideToggle,
}

pub type Dispatch = Rc<dyn Fn(PageGesture, &mut Window, &mut App)>;

fn emit(dispatch: &Dispatch, gesture: PageGesture, window: &mut Window, cx: &mut App) {
    dispatch(gesture, window, cx)
}

/// Contribution content already rendered by the slot host. Keeping these as elements
/// preserves the feature-plugin isolation rule: this page never reaches into another plugin.
#[derive(Default)]
pub struct SlotContent {
    pub add_actions: Vec<AnyElement>,
    pub tabs: HashMap<String, Vec<AnyElement>>,
    pub item_summaries: HashMap<String, Vec<AnyElement>>,
    pub item_pages: HashMap<String, Vec<AnyElement>>,
    pub bundle_configs: HashMap<String, Vec<AnyElement>>,
    pub row_summaries: HashMap<String, Vec<AnyElement>>,
    pub row_pages: HashMap<String, Vec<AnyElement>>,
    pub detail_actions: HashMap<String, Vec<AnyElement>>,
    pub detail_badges: HashMap<String, Vec<AnyElement>>,
    pub detail_sections: HashMap<String, Vec<AnyElement>>,
    pub bundle_activations: HashMap<String, Vec<AnyElement>>,
    pub settings_sections: HashMap<String, Vec<AnyElement>>,
    pub bundle_documents: HashMap<String, Vec<AnyElement>>,
}

/// Inputs normally assembled from the framework seats.
pub struct PageInput<'a> {
    pub snapshot: &'a Snapshot,
    pub navigation: &'a Navigation,
    pub ledger: &'a ConfigLedger,
    pub tabs: &'a [Tab],
    pub locale: Locale,
    /// Layout viewport width used by the stylesheet's clamp/media decisions.
    pub viewport_width: f32,
    pub slots: SlotContent,
    /// Row filter text keyed as `package#row`; ownership stays in the adapter/controller.
    pub row_filters: &'a HashMap<String, String>,
    /// Per-package Versions disclosure state owned by the adapter/controller.
    pub version_disclosures: &'a HashMap<String, crate::units::u153c::versions::Disclosure>,
    /// Local guide disclosure in the install dialog.
    pub install_guide_open: bool,
    /// Controlled native spec editor; its draft is synchronized to `snapshot.install.spec`.
    pub install_spec_editor: Option<Entity<ComposerInput>>,
    /// Controlled custom-registry editor while the registry panel is open.
    pub install_registry_editor: Option<Entity<ComposerInput>>,
    /// Controlled native row filter editors keyed as `package#row`.
    pub row_filter_editors: &'a HashMap<String, Entity<ComposerInput>>,
    pub activated: Option<&'a str>,
}

pub(crate) fn tr(locale: Locale, key: &str, params: &[(&str, &str)]) -> String {
    PluginManagerCopy::new(locale).t_key(key, Some(params), &NoCommon)
}

pub(crate) fn tr0(locale: Locale, key: &str) -> String {
    tr(locale, key, &[])
}

fn resolve_text(text: &LocalizedText, locale: Locale) -> String {
    match text {
        LocalizedText::Literal(value) => value.clone(),
        LocalizedText::Translations { english, values } => {
            crate::units::u159a::fallback_chain(locale)
                .iter()
                .find_map(|locale| values.get(locale.code()))
                .cloned()
                .unwrap_or_else(|| english.clone())
        }
    }
}

fn color_for_dot(state: page_model::DotState, p: dsh_ui_prelude::Palette) -> Hsla {
    match state {
        page_model::DotState::Idle => p.alias_label_tertiary.into(),
        page_model::DotState::Ongoing => p.alias_state_business_primary.into(),
        page_model::DotState::Done => p.alias_state_success_primary.into(),
        page_model::DotState::Error => p.alias_state_error_primary.into(),
    }
}

fn state_dot(state: page_model::DotState, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    div()
        .flex_none()
        .size(px(8.0))
        .rounded_full()
        .bg(color_for_dot(state, p))
        .into_any_element()
}

pub(crate) fn text(
    text: impl Into<SharedString>,
    size: f32,
    line: f32,
    color: impl Into<Hsla>,
) -> Div {
    div()
        .text_size(px(size))
        .line_height(px(line))
        .text_color(color)
        .child(text.into())
}

fn tag(text: String, tone: Option<dsh_ui_prelude::gpui::Rgba>, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    let color: Hsla = tone.unwrap_or(p.alias_label_secondary).into();
    div()
        .flex_none()
        .h(px(style::cards::STATUS_TAG_HEIGHT))
        .px(px(style::cards::STATUS_TAG_PAD_X))
        .rounded_full()
        .border(px(0.5))
        .border_color(color.opacity(0.35))
        .text_size(px(style::cards::STATUS_TAG_FONT))
        .line_height(px(style::cards::STATUS_TAG_HEIGHT - 1.0))
        .text_color(color)
        .child(text)
        .into_any_element()
}

fn clickable(
    element: Div,
    id: ElementId,
    enabled: bool,
    gesture: PageGesture,
    dispatch: Dispatch,
    cx: &App,
) -> dsh_ui_prelude::gpui::Stateful<Div> {
    let click = dispatch.clone();
    let key = dispatch;
    let click_gesture = gesture.clone();
    element
        .id(id)
        .focusable()
        .tab_index(0)
        .focus_ring(cx)
        .when(enabled, |el| {
            el.cursor_pointer()
                .on_click(move |_, window, cx| emit(&click, click_gesture.clone(), window, cx))
                .on_key_down(move |event, window, cx| {
                    if enabled
                        && !event.is_held
                        && matches!(event.keystroke.key.as_str(), "enter" | "space")
                    {
                        cx.stop_propagation();
                        emit(&key, gesture.clone(), window, cx);
                    }
                })
        })
        .when(!enabled, |el| el.opacity(0.45).cursor_default())
}

pub(crate) fn button(
    id: impl Into<ElementId>,
    label: String,
    primary: bool,
    enabled: bool,
    gesture: PageGesture,
    dispatch: Dispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let (bg, fg, border) = if primary {
        (
            p.alias_button_primary_fill,
            p.alias_label_primary_foreground,
            p.alias_button_primary_fill,
        )
    } else {
        (p.alias_bg_layer_2, p.alias_label_primary, p.alias_border_l3)
    };
    clickable(
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(px(style::add_menu::BUTTON_HEIGHT))
            .px(px(style::add_menu::BUTTON_PAD_X))
            .rounded(px(radius::MD))
            .bg(bg)
            .border(px(0.5))
            .border_color(border)
            .text_size(px(style::add_menu::BUTTON_FONT))
            .line_height(px(style::add_menu::BUTTON_LINE))
            .text_color(fg)
            .whitespace_nowrap()
            .child(label),
        id.into(),
        enabled,
        gesture,
        dispatch,
        cx,
    )
    .into_any_element()
}

fn icon_button(
    id: impl Into<ElementId>,
    glyph: &'static str,
    _label: String,
    enabled: bool,
    gesture: PageGesture,
    dispatch: Dispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    clickable(
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(28.0))
            .rounded(px(radius::SM))
            .text_color(p.alias_label_caption)
            .child(icon(glyph).size(14.0).color(p.alias_label_caption)),
        id.into(),
        enabled,
        gesture,
        dispatch,
        cx,
    )
    .into_any_element()
}

fn switch(
    id: impl Into<ElementId>,
    checked: bool,
    enabled: bool,
    gesture: PageGesture,
    dispatch: Dispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let track = if checked {
        p.alias_state_business_primary
    } else {
        p.alias_border_l3
    };
    let body = div()
        .flex()
        .flex_none()
        .items_center()
        .w(px(36.0))
        .h(px(20.0))
        .px(px(2.0))
        .rounded_full()
        .bg(track)
        .when(checked, |el| el.justify_end())
        .child(
            div()
                .size(px(16.0))
                .rounded_full()
                .bg(p.alias_label_primary_foreground),
        );
    clickable(body, id.into(), enabled, gesture, dispatch, cx).into_any_element()
}

fn item_glyph(id: &str) -> &'static str {
    match id {
        "shell" => "terminal-outline",
        "agent-loop" => "refresh-outline",
        "subagent" => "agent-preset-outline",
        "web-search" => "search-outline",
        _ => "cordis-plugin-outline",
    }
}

fn artwork(
    source: Option<&str>,
    glyph: &'static str,
    size: f32,
    row: bool,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let edge = if row { 40.0 } else { style::cards::ICON };
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(edge))
        .rounded(px(radius::LG))
        .border(px(0.5))
        .border_color(p.alias_border_l3)
        .text_color(p.alias_label_secondary)
        .child(source.map_or_else(
            || {
                icon(glyph)
                    .size(size)
                    .color(p.alias_label_secondary)
                    .into_any_element()
            },
            |source| {
                dsh_ui_prelude::gpui::img(SharedString::from(source.to_owned()))
                    .size(px(size))
                    .into_any_element()
            },
        ))
        .into_any_element()
}

fn status_tag(status: PackageStatus, locale: Locale, cx: &App) -> Option<AnyElement> {
    status.tag_key().map(|key| {
        tag(
            tr0(locale, key),
            Some(cx.theme().palette.alias_state_error_primary.into()),
            cx,
        )
    })
}

fn reason_line(text: String, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    div()
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(p.alias_state_error_primary)
        .whitespace_normal()
        .child(text)
        .into_any_element()
}

fn enable_switch(
    pkg: &PackageView,
    _title: &str,
    busy: bool,
    _locale: Locale,
    dispatch: Dispatch,
    cx: &App,
) -> AnyElement {
    let enabled = !(busy
        || pkg.read_only_reason.is_some()
        || (!pkg.enabled
            && pkg.error.as_ref().is_some_and(|error| {
                error.code == crate::units::u153b::protocol::ErrorCode::UnsupportedPlatform
                    || !(pkg.availability == Availability::Missing && pkg.install_target.is_some())
            })));
    let name = pkg.name.clone();
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(style::cards::TOGGLE_GAP))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(style::cards::PROGRESS))
                .when(busy, |el| {
                    el.child(state_dot(page_model::DotState::Ongoing, cx))
                }),
        )
        .child(switch(
            ElementId::Name(SharedString::from(format!("enable-{}", pkg.name))),
            pkg.enabled,
            enabled,
            PageGesture::Manager(ManagerAction::SetEnabled {
                package: name,
                enabled: !pkg.enabled,
            }),
            dispatch,
            cx,
        ))
        .into_any_element()
}

fn card_head(
    id_prefix: &str,
    title: &str,
    description: Option<String>,
    tags: Vec<AnyElement>,
    artwork_el: AnyElement,
    end: Option<AnyElement>,
    open: PageGesture,
    dispatch: Dispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let open_title = clickable(
        div()
            .max_w_full()
            .text_size(px(style::cards::TITLE_FONT))
            .line_height(px(style::cards::TITLE_LINE))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.alias_label_primary)
            .whitespace_nowrap()
            .text_ellipsis()
            .overflow_hidden()
            .child(title.to_owned()),
        ElementId::Name(SharedString::from(format!("{id_prefix}-open"))),
        true,
        open,
        dispatch,
        cx,
    );
    div()
        .flex()
        .items_center()
        .gap(px(style::cards::CARD_HEAD_GAP))
        .p(px(style::cards::HEAD_INSET))
        .child(artwork_el)
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(style::cards::MAIN_GAP))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(style::cards::TITLE_ROW_GAP))
                        .min_w_0()
                        .child(open_title)
                        .children(tags),
                )
                .children(description.map(|description| {
                    text(
                        description,
                        style::cards::DESCRIPTION_FONT,
                        style::cards::DESCRIPTION_LINE,
                        p.alias_label_tertiary,
                    )
                    .line_clamp(1)
                    .overflow_hidden()
                    .into_any_element()
                })),
        )
        .children(end)
        .into_any_element()
}

fn package_card(
    pkg: &PackageView,
    locale: Locale,
    busy: bool,
    highlighted: bool,
    newer: Option<&str>,
    in_more: bool,
    dispatch: Dispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let (title, description, beta) = display_package(pkg, |text| resolve_text(text, locale));
    let status = package_status(pkg);
    let mut tags = Vec::new();
    if beta {
        tags.push(tag(
            tr0(locale, "statusBeta"),
            Some(p.alias_state_business_primary),
            cx,
        ));
    }
    tags.extend(status_tag(status, locale, cx));
    if pkg.availability == Availability::Missing {
        tags.push(tag(
            tr0(
                locale,
                if pkg.installed {
                    "statusMissingFiles"
                } else {
                    "statusNotInstalled"
                },
            ),
            None,
            cx,
        ));
    }
    if update_available(pkg) || newer.is_some() {
        tags.push(tag(
            tr0(locale, "statusUpdateAvailable"),
            Some(p.alias_state_business_primary),
            cx,
        ));
    }
    let mut card = div()
        .min_w_0()
        .mx(px(style::cards::CARD_MARGIN_X))
        .rounded(px(radius::XL))
        .when(highlighted, |el| {
            el.border(px(2.0))
                .border_color(Hsla::from(p.alias_state_business_primary).opacity(0.4))
        })
        .hover(|s| s.bg(p.alias_interactive_bg_hover))
        .child(card_head(
            &format!("package-{}", pkg.name),
            &title,
            description,
            tags,
            artwork(
                pkg.meta.as_ref().and_then(|meta| meta.icon.as_deref()),
                "cordis-plugin-outline",
                CARD_ARTWORK_SIZE,
                false,
                cx,
            ),
            Some(enable_switch(
                pkg,
                &title,
                busy,
                locale,
                dispatch.clone(),
                cx,
            )),
            PageGesture::Navigate(View::Package {
                name: pkg.name.clone(),
                origin: Origin {
                    from_more: in_more,
                    return_tab: None,
                },
            }),
            dispatch,
            cx,
        ));
    if let Some(meta) = &pkg.meta
        && let Some(error) = &meta.error
    {
        card = card.child(reason_line(
            tr(locale, "metadataError", &[("error", error)]),
            cx,
        ));
    }
    if let Some(error) = &pkg.error
        && (status == PackageStatus::NotRunning
            || error.code == crate::units::u153b::protocol::ErrorCode::UnsupportedPlatform)
    {
        card = card.child(reason_line(
            management_text(
                error.code,
                error.diagnostic.as_deref(),
                &[],
                false,
                &|key, params| tr(locale, key, params),
            ),
            cx,
        ));
    }
    card.into_any_element()
}

fn item_card(
    item: &OfficialItem,
    summary: Vec<AnyElement>,
    _locale: Locale,
    dispatch: Dispatch,
    cx: &App,
) -> AnyElement {
    let summary_text = if summary.is_empty() {
        None
    } else {
        Some(String::new())
    };
    let mut tags = Vec::new();
    div()
        .min_w_0()
        .mx(px(style::cards::CARD_MARGIN_X))
        .rounded(px(radius::XL))
        .hover(|s| s.bg(cx.theme().palette.alias_interactive_bg_hover))
        .child(card_head(
            &format!("item-{}", item.id),
            &item.label,
            summary_text,
            std::mem::take(&mut tags),
            artwork(None, item_glyph(&item.id), CARD_ARTWORK_SIZE, false, cx),
            None,
            PageGesture::Navigate(View::Item {
                id: item.id.clone(),
            }),
            dispatch,
            cx,
        ))
        .children(summary)
        .into_any_element()
}

fn render_group(
    id: &'static str,
    heading: String,
    cards: Vec<AnyElement>,
    more_action: Option<(String, PageGesture, Dispatch)>,
    cx: &App,
) -> Option<AnyElement> {
    if cards.is_empty() && more_action.is_none() {
        return None;
    }
    let p = cx.theme().palette;
    Some(
        div()
            .flex()
            .flex_col()
            .gap(px(style::cards::GROUP_GAP))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(style::cards::GROUP_HEAD_GAP))
                    .child(
                        text(
                            heading,
                            style::cards::GROUP_TITLE_FONT,
                            style::cards::GROUP_TITLE_LINE,
                            p.alias_label_primary,
                        )
                        .flex_1()
                        .font_weight(FontWeight::MEDIUM),
                    )
                    .children(more_action.map(|(label, gesture, dispatch)| {
                        clickable(
                            text(label, 14.0, 22.0, p.alias_label_secondary).px(px(8.0)),
                            ElementId::Name(SharedString::from(format!("{id}-more"))),
                            true,
                            gesture,
                            dispatch,
                            cx,
                        )
                        .into_any_element()
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(style::cards::LIST_GAP))
                    .children(cards),
            )
            .into_any_element(),
    )
}

fn row_view(
    pkg: &PackageView,
    row: &PackageRow,
    locale: Locale,
    can_toggle: bool,
    busy: bool,
    configured: bool,
    dispatch: Dispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let (title, description) = display_row(row, |text| resolve_text(text, locale));
    let off = !row.enabled;
    let failed = row.phase == Some(FiberPhase::Failed);
    let entry = row.declared.entry_id.clone();
    let mut title_row: AnyElement = text(
        title.clone(),
        style::detail::ROW_ID_FONT,
        style::detail::ROW_ID_LINE,
        if off {
            p.alias_label_secondary
        } else {
            p.alias_label_primary
        },
    )
    .font_weight(FontWeight::MEDIUM)
    .into_any_element();
    if configured {
        title_row = clickable(
            div()
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(text(
                    title.clone(),
                    style::detail::ROW_ID_FONT,
                    style::detail::ROW_ID_LINE,
                    p.alias_label_primary,
                ))
                .child(
                    icon("chevron-right-outline")
                        .size(14.0)
                        .color(p.alias_label_tertiary),
                ),
            ElementId::Name(SharedString::from(format!(
                "configure-{}-{}",
                pkg.name, row.declared.row_id
            ))),
            true,
            PageGesture::Navigate(View::Row {
                name: pkg.name.clone(),
                row_id: row.declared.row_id.clone(),
                origin: Origin::default(),
            }),
            dispatch.clone(),
            cx,
        )
        .into_any_element();
    }
    let mut main = div()
        .flex()
        .flex_1()
        .min_w_0()
        .flex_col()
        .gap(px(style::detail::ROW_MAIN_GAP))
        .child(title_row);
    if let Some(description) = description {
        main = main.child(text(
            description,
            style::detail::ROW_MODULE_FONT,
            style::detail::ROW_MODULE_LINE,
            p.alias_label_tertiary,
        ));
    }
    if title != row.declared.row_id {
        main = main.child(text(
            row.declared.row_id.clone(),
            style::detail::ROW_MODULE_FONT,
            style::detail::ROW_MODULE_LINE,
            p.alias_label_tertiary,
        ));
    }
    if title != row.declared.module_name {
        main = main.child(text(
            row.declared.module_name.clone(),
            style::detail::ROW_MODULE_FONT,
            style::detail::ROW_MODULE_LINE,
            p.alias_label_tertiary,
        ));
    }
    let mut line = div()
        .flex()
        .items_center()
        .gap(px(style::detail::ROW_LINE_GAP))
        .py(px(style::detail::ROW_PAD_Y))
        .child(artwork(
            row.declared
                .meta
                .as_ref()
                .and_then(|meta| meta.icon.as_deref()),
            "agent-preset-outline",
            ROW_ARTWORK_SIZE,
            true,
            cx,
        ))
        .child(main)
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(px(6.0))
                .child(state_dot(row_dot_state(row), cx))
                .child(text(
                    tr0(locale, row_state_key(row)),
                    style::detail::ROW_STATE_FONT,
                    style::detail::ROW_STATE_LINE,
                    if failed {
                        p.alias_state_error_primary
                    } else {
                        p.alias_label_secondary
                    },
                )),
        );
    if can_toggle && let Some(entry) = entry {
        line = line.child(switch(
            ElementId::Name(SharedString::from(format!("row-{}", entry.0))),
            row.enabled,
            !busy && !page_model::row_locked(row),
            PageGesture::Manager(ManagerAction::SetRowEnabled {
                entry,
                enabled: !row.enabled,
            }),
            dispatch,
            cx,
        ));
    }
    let mut item = div()
        .flex()
        .flex_col()
        .border_b(px(0.5))
        .border_color(p.alias_border_l2)
        .child(line);
    if let Some(meta) = &row.declared.meta
        && let Some(error) = &meta.error
    {
        item = item.child(reason_line(
            tr(locale, "metadataError", &[("error", error)]),
            cx,
        ));
    }
    if let Some(error) = &row.diagnostic {
        item = item.child(reason_line(
            format!("{}: {error}", tr0(locale, "reasonLabel")),
            cx,
        ));
    }
    item.into_any_element()
}

fn rows_section(
    pkg: &PackageView,
    rows: &[PackageRow],
    filter: Option<&str>,
    filter_editor: Option<Entity<ComposerInput>>,
    locale: Locale,
    can_toggle: bool,
    busy: bool,
    row_busy: impl Fn(&PackageRow) -> bool,
    configured: impl Fn(&PackageRow) -> bool,
    dispatch: Dispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let shown = filter.map_or_else(
        || rows.iter().collect::<Vec<_>>(),
        |query| filter_rows(rows, query),
    );
    let visibility = rows_visibility(rows.len(), shown.len());
    let t = |key: &str, params: &[(&str, &str)]| tr(locale, key, params);
    div()
        .flex()
        .flex_col()
        .gap(px(style::detail::SECTION_GAP))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .child(text(
                    tr0(locale, "partsLabel"),
                    style::detail::SECTION_TITLE_FONT,
                    style::detail::SECTION_TITLE_LINE,
                    p.alias_label_primary,
                ))
                .when(!rows.is_empty(), |el| {
                    el.child(text(
                        parts_summary(rows, &t),
                        style::detail::SECTION_COUNT_FONT,
                        style::detail::SECTION_COUNT_LINE,
                        p.alias_label_tertiary,
                    ))
                }),
        )
        .when(visibility.empty, |el| {
            el.child(text(
                tr0(locale, "partsEmpty"),
                13.0,
                20.0,
                p.alias_label_tertiary,
            ))
        })
        .when(visibility.show_filter, |el| {
            el.child(
                div()
                    .w(px(style::detail::FILTER_WIDTH))
                    .h(px(32.0))
                    .px(px(10.0))
                    .rounded(px(radius::MD))
                    .border(px(0.5))
                    .border_color(p.alias_border_l4)
                    .bg(p.alias_bg_layer_3)
                    .text_size(px(13.0))
                    .text_color(p.alias_label_tertiary)
                    .child(
                        filter_editor
                            .map(IntoElement::into_any_element)
                            .unwrap_or_else(|| {
                                filter.unwrap_or_default().to_owned().into_any_element()
                            }),
                    ),
            )
        })
        .when(visibility.filter_empty, |el| {
            el.child(text(
                tr0(locale, "partsFilterEmpty"),
                13.0,
                20.0,
                p.alias_label_tertiary,
            ))
        })
        .child(
            div()
                .flex()
                .flex_col()
                .children(shown.into_iter().map(|row| {
                    row_view(
                        pkg,
                        row,
                        locale,
                        can_toggle,
                        busy || row_busy(row),
                        configured(row),
                        dispatch.clone(),
                        cx,
                    )
                })),
        )
        .into_any_element()
}

fn source_section(pkg: &PackageView, locale: Locale, cx: &App) -> Option<AnyElement> {
    if pkg.source.is_none()
        && !pkg.installed
        && pkg.availability == Availability::Installation
        && !pkg.optional
    {
        return None;
    }
    let p = cx.theme().palette;
    let spec = pkg.source.clone().unwrap_or_else(|| {
        if pkg.availability == Availability::Missing {
            tr0(
                locale,
                if pkg.installed {
                    "statusMissingFiles"
                } else {
                    "sourceNotInstalled"
                },
            )
        } else {
            tr0(locale, "sourceBuiltIn")
        }
    });
    let mut facts = vec![(tr0(locale, "sourceSpec"), spec)];
    if let Some(version) = &pkg.version {
        facts.push((tr0(locale, "sourceVersion"), version.clone()));
    }
    if let Some(target) = &pkg.install_target {
        facts.push((tr0(locale, "sourceTargetSpec"), target.spec.clone()));
        facts.push((tr0(locale, "sourceTargetVersion"), target.version.clone()));
    }
    Some(
        div()
            .flex()
            .flex_col()
            .gap(px(style::detail::SECTION_GAP))
            .child(text(
                tr0(locale, "sourceTitle"),
                style::detail::SECTION_TITLE_FONT,
                style::detail::SECTION_TITLE_LINE,
                p.alias_label_primary,
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .children(facts.into_iter().map(|(name, value)| {
                        div()
                            .flex()
                            .gap(px(16.0))
                            .child(
                                text(name, 12.0, 18.0, p.alias_label_tertiary)
                                    .w(px(120.0))
                                    .flex_none(),
                            )
                            .child(
                                text(value, 12.0, 18.0, p.alias_label_secondary)
                                    .flex_1()
                                    .min_w_0(),
                            )
                            .into_any_element()
                    })),
            )
            .into_any_element(),
    )
}

fn detail_top(
    crumb: String,
    icon_el: AnyElement,
    actions: Vec<AnyElement>,
    back: PageGesture,
    dispatch: Dispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .pt(px(style::detail::TOP_INSET))
        .child(clickable(
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(p.alias_label_secondary)
                .child(
                    icon("chevron-left-outline")
                        .size(18.0)
                        .color(p.alias_label_secondary),
                )
                .child(crumb),
            ElementId::Name("plugin-detail-back".into()),
            true,
            back,
            dispatch,
            cx,
        ))
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(16.0))
                .child(icon_el)
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(style::detail::ACTIONS_GAP))
                        .children(actions),
                ),
        )
        .into_any_element()
}

#[allow(clippy::too_many_arguments)]
fn package_detail(
    pkg: &PackageView,
    snapshot: &Snapshot,
    ledger: &ConfigLedger,
    row_filters: &HashMap<String, String>,
    row_filter_editors: &HashMap<String, Entity<ComposerInput>>,
    version_disclosures: &HashMap<String, crate::units::u153c::versions::Disclosure>,
    locale: Locale,
    busy: bool,
    in_more: bool,
    return_tab: Option<String>,
    slots: &mut SlotContent,
    dispatch: Dispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let (title, description, beta) = display_package(pkg, |text| resolve_text(text, locale));
    let status = package_status(pkg);
    let newer = version_update(snapshot.versions.get(&pkg.name));
    let mut actions = slots.detail_actions.remove(&pkg.name).unwrap_or_default();
    if update_available(pkg) {
        actions.push(button(
            ElementId::Name(SharedString::from(format!("update-{}", pkg.name))),
            tr0(locale, "update"),
            false,
            !busy,
            PageGesture::Manager(ManagerAction::UpdateCatalog(pkg.name.clone())),
            dispatch.clone(),
            cx,
        ));
    }
    if let Some(version) = newer {
        actions.push(button(
            ElementId::Name(SharedString::from(format!("update-version-{}", pkg.name))),
            tr(locale, "versionsUpdateLabel", &[("version", version)]),
            true,
            !busy,
            PageGesture::Manager(ManagerAction::OpenUpdate {
                package: pkg.name.clone(),
                version: version.to_owned(),
            }),
            dispatch.clone(),
            cx,
        ));
    }
    if pkg.installed || pkg.removable {
        actions.push(button(
            ElementId::Name(SharedString::from(format!("uninstall-{}", pkg.name))),
            tr0(locale, "uninstall"),
            false,
            !busy && pkg.removable && pkg.read_only_reason.is_none(),
            PageGesture::Manager(ManagerAction::Uninstall(pkg.name.clone())),
            dispatch.clone(),
            cx,
        ));
    }
    actions.push(enable_switch(
        pkg,
        &title,
        busy,
        locale,
        dispatch.clone(),
        cx,
    ));

    let mut tags = Vec::new();
    if let Some(version) = &pkg.version {
        tags.push(tag(
            tr(locale, "versionTag", &[("version", version)]),
            None,
            cx,
        ));
    }
    if beta {
        tags.push(tag(
            tr0(locale, "statusBeta"),
            Some(p.alias_state_business_primary),
            cx,
        ));
    }
    tags.extend(status_tag(status, locale, cx));
    if pkg.availability == Availability::Missing {
        tags.push(tag(
            tr0(
                locale,
                if pkg.installed {
                    "statusMissingFiles"
                } else {
                    "statusNotInstalled"
                },
            ),
            None,
            cx,
        ));
    }
    if update_available(pkg) || newer.is_some() {
        tags.push(tag(
            tr0(locale, "statusUpdateAvailable"),
            Some(p.alias_state_business_primary),
            cx,
        ));
    }
    tags.extend(slots.detail_badges.remove(&pkg.name).unwrap_or_default());

    let crumb_root = tr0(locale, if in_more { "moreTitle" } else { "crumbRoot" });
    let back = if let Some(tab) = return_tab {
        PageGesture::Tab(tab)
    } else if in_more {
        PageGesture::Navigate(View::More)
    } else {
        PageGesture::Navigate(View::List)
    };
    let mut sections = Vec::new();
    sections.extend(slots.bundle_documents.remove(&pkg.name).unwrap_or_default());
    if ledger.bundles.contains(&pkg.name) {
        sections.extend(slots.bundle_configs.remove(&pkg.name).unwrap_or_default());
    }
    for section in ledger
        .sections
        .iter()
        .filter(|s| s.module.as_deref() == Some(pkg.name.as_str()))
    {
        sections.extend(
            slots
                .settings_sections
                .remove(&section.id)
                .unwrap_or_default(),
        );
    }
    if pkg.availability != Availability::Missing && !(pkg.error.is_some() && pkg.rows.is_empty()) {
        let key = pkg.name.clone();
        sections.push(rows_section(
            pkg,
            &pkg.rows,
            row_filters.get(&key).map(String::as_str),
            row_filter_editors.get(&key).cloned(),
            locale,
            pkg.enabled,
            busy,
            |row| {
                row.declared
                    .entry_id
                    .as_ref()
                    .is_some_and(|id| snapshot.busy.contains(&row_key(id)))
            },
            |row| {
                ledger
                    .rows
                    .contains(&row_config_key(&pkg.name, &row.declared.row_id))
                    || ledger
                        .sections
                        .iter()
                        .any(|s| s.module.as_deref() == Some(row.declared.module_name.as_str()))
            },
            dispatch.clone(),
            cx,
        ));
    }
    if let Some(check) = snapshot.versions.get(&pkg.name)
        && pkg.availability != Availability::Missing
        && pkg.install_target.is_none()
    {
        let view_check = super::version_bridge::check(check);
        let disclosure =
            version_disclosures
                .get(&pkg.name)
                .map_or_else(Default::default, |state| {
                    crate::units::u153c::versions::Disclosure {
                        open: state.open,
                        prereleases: state.prereleases,
                    }
                });
        let version_dispatch = super::version_bridge::dispatch(pkg.name.clone(), dispatch.clone());
        sections.push(
            crate::units::u153c::versions::render_section(
                &view_check,
                &disclosure,
                busy,
                &super::version_bridge::VersionCopy { locale },
                &version_dispatch,
                cx,
            )
            .into_any_element(),
        );
    }
    sections.extend(slots.detail_sections.remove(&pkg.name).unwrap_or_default());
    if let Some(source) = source_section(pkg, locale, cx) {
        sections.push(source);
    }

    div()
        .flex()
        .flex_col()
        .gap(px(style::detail::SECTIONS_GAP))
        .child(detail_top(
            crumb_root,
            artwork(
                pkg.meta.as_ref().and_then(|meta| meta.icon.as_deref()),
                "cordis-plugin-outline",
                CARD_ARTWORK_SIZE,
                false,
                cx,
            ),
            actions,
            back,
            dispatch,
            cx,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(style::detail::MAIN_GAP))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            text(
                                title,
                                style::detail::TITLE_FONT,
                                style::detail::TITLE_LINE,
                                p.alias_label_primary,
                            )
                            .font_weight(FontWeight::MEDIUM),
                        )
                        .children(tags),
                )
                .child(text(
                    pkg.name.clone(),
                    style::detail::NAME_FONT,
                    style::detail::NAME_LINE,
                    p.alias_label_tertiary,
                ))
                .children(description.map(|d| {
                    text(
                        d,
                        style::detail::DESCRIPTION_FONT,
                        style::detail::DESCRIPTION_LINE,
                        p.alias_label_secondary,
                    )
                    .into_any_element()
                })),
        )
        .children(pkg.error.as_ref().map(|error| {
            reason_line(
                format!(
                    "{}: {}",
                    tr0(locale, "reasonLabel"),
                    management_text(
                        error.code,
                        error.diagnostic.as_deref(),
                        &error.incompatible,
                        false,
                        &|key, params| tr(locale, key, params)
                    )
                ),
                cx,
            )
        }))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(style::detail::SECTIONS_GAP))
                .children(sections),
        )
        .into_any_element()
}

fn item_detail(
    item: &OfficialItem,
    locale: Locale,
    slots: &mut SlotContent,
    dispatch: Dispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let subject = format!("item:{}", item.id);
    let actions = slots.detail_actions.remove(&subject).unwrap_or_default();
    let summary = slots.item_summaries.remove(&item.id).unwrap_or_default();
    let page = slots.item_pages.remove(&item.id).unwrap_or_default();
    let badges = slots.detail_badges.remove(&subject).unwrap_or_default();
    let sections = slots.detail_sections.remove(&subject).unwrap_or_default();
    div()
        .flex()
        .flex_col()
        .gap(px(style::detail::SECTIONS_GAP))
        .child(detail_top(
            tr0(locale, "crumbRoot"),
            artwork(None, item_glyph(&item.id), CARD_ARTWORK_SIZE, false, cx),
            actions,
            PageGesture::Navigate(View::List),
            dispatch,
            cx,
        ))
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(style::detail::MAIN_GAP))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            text(
                                item.label.clone(),
                                style::detail::TITLE_FONT,
                                style::detail::TITLE_LINE,
                                p.alias_label_primary,
                            )
                            .font_weight(FontWeight::MEDIUM),
                        )
                        .children(badges),
                )
                .child(div().flex().flex_col().children(summary)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(style::detail::SECTIONS_GAP))
                .children(page)
                .children(sections),
        )
        .into_any_element()
}

fn skeleton(_locale: Locale, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    let bar = |width: f32| {
        div()
            .h(px(style::cards::SKELETON_BAR_HEIGHT))
            .w(px(width))
            .rounded(px(radius::XS))
            .bg(p.alias_bg_skeleton)
            .into_any_element()
    };
    div()
        .flex()
        .flex_col()
        .gap(px(style::cards::GROUP_GAP))
        .child(bar(style::cards::SKELETON_HEADING_WIDTH))
        .children((0..4).map(|_| {
            div()
                .flex()
                .items_center()
                .gap(px(style::cards::CARD_HEAD_GAP))
                .p(px(style::cards::HEAD_INSET))
                .child(
                    div()
                        .size(px(style::cards::ICON))
                        .rounded(px(radius::LG))
                        .bg(p.alias_bg_skeleton),
                )
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .flex_col()
                        .gap(px(8.0))
                        .child(bar(style::cards::SKELETON_TITLE_WIDTH))
                        .child(bar(style::cards::SKELETON_DESCRIPTION_WIDTH)),
                )
                .child(
                    div()
                        .w(px(style::cards::SKELETON_ACTIONS_WIDTH))
                        .h(px(style::cards::SKELETON_ACTIONS_HEIGHT)),
                )
                .into_any_element()
        }))
        .into_any_element()
}

fn page_header(
    input: &PageInput<'_>,
    loaded: bool,
    refreshing: bool,
    updates: Option<(String, Option<page_model::UpdateNoteTone>)>,
    slots: Vec<AnyElement>,
    dispatch: Dispatch,
    cx: &App,
) -> AnyElement {
    let locale = input.locale;
    let p = cx.theme().palette;
    let has_install_task = input.snapshot.install.request_id.is_some();
    let add_label = tr0(
        locale,
        if has_install_task {
            "installViewTask"
        } else {
            "addPlugin"
        },
    );
    let mut toolbar = div()
        .flex()
        .items_center()
        .justify_end()
        .flex_wrap()
        .gap(px(8.0))
        .min_w_0();
    if let Some((note, tone)) = updates {
        toolbar = toolbar.child(text(
            note,
            12.0,
            18.0,
            match tone {
                Some(page_model::UpdateNoteTone::Info) => p.alias_state_business_primary,
                Some(page_model::UpdateNoteTone::Error) => p.alias_state_error_primary,
                None => p.alias_label_tertiary,
            },
        ));
    }
    toolbar = toolbar.child(button(
        ElementId::Name("plugin-refresh".into()),
        tr0(locale, "refresh"),
        false,
        loaded && !refreshing,
        PageGesture::Manager(ManagerAction::Refresh),
        dispatch.clone(),
        cx,
    ));
    toolbar = toolbar.child(button(
        ElementId::Name("plugin-add".into()),
        add_label,
        true,
        loaded,
        PageGesture::Manager(ManagerAction::OpenInstall),
        dispatch.clone(),
        cx,
    ));
    toolbar = toolbar.child(div().flex().children(slots));

    div()
        .flex()
        .flex_wrap()
        .items_start()
        .justify_between()
        .gap(px(16.0))
        .pt(px(style::page::TOP_INSET))
        .child(
            div()
                .min_w_0()
                .max_w_full()
                .child(
                    text(
                        tr0(locale, "title"),
                        style::page::TITLE_FONT,
                        style::page::TITLE_LINE,
                        p.alias_label_primary,
                    )
                    .font_weight(FontWeight::MEDIUM),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .mt(px(4.0))
                        .child(text(
                            tr0(locale, "intro"),
                            style::page::INTRO_FONT,
                            style::page::INTRO_LINE,
                            p.alias_label_secondary,
                        ))
                        .child(icon_button(
                            ElementId::Name("plugin-info".into()),
                            "info-outline",
                            tr0(locale, "infoLabel"),
                            true,
                            PageGesture::Activate(None),
                            dispatch,
                            cx,
                        )),
                ),
        )
        .child(toolbar)
        .into_any_element()
}

fn tab_strip(input: &PageInput<'_>, dispatch: Dispatch, cx: &App) -> Option<AnyElement> {
    if input.tabs.is_empty() {
        return None;
    }
    let p = cx.theme().palette;
    let selected = input.navigation.tab.clone();
    let mut tabs = vec![(INSTALLED_TAB.to_owned(), tr0(input.locale, "installedTab"))];
    tabs.extend(
        input
            .tabs
            .iter()
            .map(|tab| (tab.id.clone(), tab.label.clone())),
    );
    Some(
        div()
            .flex()
            .items_center()
            .gap(px(2.0))
            .min_w(px(style::page::TAB_MIN_WIDTH))
            .children(tabs.into_iter().map(|(id, label)| {
                let active = id == selected;
                clickable(
                    div()
                        .h(px(28.0))
                        .px(px(10.0))
                        .flex()
                        .items_center()
                        .rounded(px(radius::SM))
                        .text_size(px(12.0))
                        .line_height(px(18.0))
                        .text_color(if active {
                            p.alias_label_primary
                        } else {
                            p.alias_label_secondary
                        })
                        .when(active, |el| el.bg(p.alias_interactive_bg_active))
                        .child(label),
                    ElementId::Name(SharedString::from(format!("plugin-tab-{id}"))),
                    true,
                    PageGesture::Tab(id.clone()),
                    dispatch.clone(),
                    cx,
                )
                .into_any_element()
            }))
            .into_any_element(),
    )
}

/// Centered modal chrome matching the page's dialog metrics. The host adapter owns
/// focus containment/restoration; this shell carries the visual, dismissal and Escape contract.
pub(crate) fn modal_shell(
    id: &'static str,
    title: String,
    close_label: String,
    dismissible: bool,
    max_width: f32,
    body: Div,
    footer: Div,
    close: PageGesture,
    dispatch: Dispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let mut panel = div()
        .id(SharedString::from(format!("{id}-panel")))
        .flex()
        .flex_col()
        .w_full()
        .max_w(px(max_width))
        .max_h(px(style::install::DIALOG_MAX_HEIGHT))
        .rounded(px(12.0))
        .border(px(0.5))
        .border_color(p.alias_border_l1)
        .bg(p.alias_bg_module_platform)
        .shadow_lg()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(20.0))
                .pt(px(20.0))
                .pb(px(12.0))
                .child(
                    div()
                        .text_size(px(16.0))
                        .line_height(px(24.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(title),
                )
                .child(icon_button(
                    SharedString::from(format!("{id}-close")),
                    "close-outline",
                    close_label,
                    dismissible,
                    close.clone(),
                    dispatch.clone(),
                    cx,
                )),
        )
        .child(
            div()
                .id(SharedString::from(format!("{id}-body")))
                .flex()
                .flex_col()
                .min_h_0()
                .px(px(20.0))
                .pb(px(12.0))
                .overflow_y_scroll()
                .child(body),
        )
        .child(div().px(px(20.0)).pb(px(20.0)).child(footer));
    if dismissible {
        let key_close = close.clone();
        let key_dispatch = dispatch.clone();
        panel = panel.on_key_down(move |event, window, cx| {
            if event.keystroke.key == "escape" {
                cx.stop_propagation();
                emit(&key_dispatch, key_close.clone(), window, cx);
            }
        });
    }
    let mut overlay = div()
        .id(SharedString::from(format!("{id}-overlay")))
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(div().absolute().inset_0().bg(rgba(0x00000066)));
    if dismissible {
        let click_close = close.clone();
        let click_dispatch = dispatch.clone();
        overlay = overlay.on_click(move |_, window, cx| {
            emit(&click_dispatch, click_close.clone(), window, cx);
        });
        panel = panel.on_click(|_, _, cx| cx.stop_propagation());
    }
    deferred(overlay.child(panel))
        .with_priority(1000)
        .into_any_element()
}

/// Render the complete page for one synchronous snapshot.
pub fn render_plugin_manager_page(
    mut input: PageInput<'_>,
    dispatch: Dispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let snapshot = input.snapshot;
    let lists = derive_lists(&snapshot.packages);
    let selected_tab_exists = input.tabs.iter().any(|tab| tab.id == input.navigation.tab);
    let derived = derive_page(
        snapshot,
        &lists,
        &input.navigation.view,
        &input.navigation.tab,
        selected_tab_exists,
    );
    let updates = updates_note(
        &lists
            .mine
            .iter()
            .map(|pkg| (*pkg).clone())
            .collect::<Vec<_>>(),
        &snapshot.versions,
        &|key, params| tr(input.locale, key, params),
    );
    let loaded = derived.loaded;
    let refreshing = derived.refreshing;

    let mut body = div()
        .flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .max_w(px(style::page::CONTENT_MAX_WIDTH))
        .flex_col()
        .gap(px(style::page::BODY_GAP))
        .pb(px(style::page::BODY_BOTTOM_PADDING))
        .id("plugin-page-body")
        .overflow_y_scroll();

    if derived.shows_more_list {
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .pt(px(style::page::TOP_INSET))
                .child(icon_button(
                    ElementId::Name("plugin-more-back".into()),
                    "chevron-left-outline",
                    tr0(input.locale, "backToList"),
                    true,
                    PageGesture::Navigate(View::List),
                    dispatch.clone(),
                    cx,
                ))
                .child(
                    text(
                        tr0(input.locale, "moreTitle"),
                        style::page::TITLE_FONT,
                        style::page::TITLE_LINE,
                        p.alias_label_primary,
                    )
                    .font_weight(FontWeight::MEDIUM),
                ),
        );
    }

    if derived.shows_main_list {
        let add_actions = std::mem::take(&mut input.slots.add_actions);
        let header = page_header(
            &input,
            loaded,
            refreshing,
            updates,
            add_actions,
            dispatch.clone(),
            cx,
        );
        let mut bar = div().flex().flex_col().w_full().child(header);
        if let Some(tabs) = tab_strip(&input, dispatch.clone(), cx) {
            bar = bar.child(tabs);
        }
        body = body.child(bar);
    }

    if !derived.on_installed {
        if let Some(children) = input.slots.tabs.remove(&input.navigation.tab) {
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(style::page::TAB_PANEL_GAP))
                    .children(children),
            );
        }
    }

    if derived.installed_cards && !loaded {
        if snapshot.status == Status::Loading {
            body = body.child(skeleton(input.locale, cx));
        } else if snapshot.status == Status::Unavailable {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(state_dot(page_model::DotState::Idle, cx))
                    .child(text(
                        tr0(input.locale, "unavailable"),
                        13.0,
                        20.0,
                        p.alias_label_tertiary,
                    )),
            );
        }
    }

    if snapshot.status == Status::Error && !refreshing {
        body = body.child(
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .child(state_dot(page_model::DotState::Error, cx))
                        .child(text(
                            tr0(
                                input.locale,
                                if snapshot.refresh_status
                                    == crate::units::u153b::state::RefreshStatus::Failed
                                {
                                    "refreshError"
                                } else {
                                    "error"
                                },
                            ),
                            13.0,
                            20.0,
                            p.alias_state_error_primary,
                        )),
                )
                .child(button(
                    ElementId::Name("plugin-retry".into()),
                    tr0(input.locale, "retry"),
                    false,
                    true,
                    PageGesture::Manager(ManagerAction::Refresh),
                    dispatch.clone(),
                    cx,
                )),
        );
    }

    if loaded && derived.on_installed {
        if let (Some(pkg), Some(row)) = (derived.open_package, derived.open_row) {
            // A row detail keeps package identity and the row configuration surface. The full form
            // arrives through `row_pages`; native metadata/error structure remains owned here.
            let key = row_config_key(&pkg.name, &row.declared.row_id);
            let subject = format!("row:{key}");
            let actions = input
                .slots
                .detail_actions
                .remove(&subject)
                .unwrap_or_default();
            let page = input.slots.row_pages.remove(&key).unwrap_or_default();
            let badges = input
                .slots
                .detail_badges
                .remove(&subject)
                .unwrap_or_default();
            let sections = input
                .slots
                .detail_sections
                .remove(&subject)
                .unwrap_or_default();
            let (row_title, row_desc) = display_row(row, |text| resolve_text(text, input.locale));
            let (pkg_title, _, _) = display_package(pkg, |text| resolve_text(text, input.locale));
            body = body.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(style::detail::SECTIONS_GAP))
                    .child(detail_top(
                        pkg_title,
                        artwork(
                            row.declared
                                .meta
                                .as_ref()
                                .and_then(|meta| meta.icon.as_deref()),
                            item_glyph(&row.declared.row_id),
                            CARD_ARTWORK_SIZE,
                            false,
                            cx,
                        ),
                        actions,
                        PageGesture::Navigate(View::Package {
                            name: pkg.name.clone(),
                            origin: Origin::default(),
                        }),
                        dispatch.clone(),
                        cx,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(style::detail::MAIN_GAP))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(8.0))
                                    .child(
                                        text(
                                            row_title.clone(),
                                            style::detail::TITLE_FONT,
                                            style::detail::TITLE_LINE,
                                            p.alias_label_primary,
                                        )
                                        .font_weight(FontWeight::MEDIUM),
                                    )
                                    .children(badges),
                            )
                            .when(row_title != row.declared.row_id, |el| {
                                el.child(text(
                                    row.declared.row_id.clone(),
                                    style::detail::NAME_FONT,
                                    style::detail::NAME_LINE,
                                    p.alias_label_tertiary,
                                ))
                            })
                            .child(text(
                                row.declared.module_name.clone(),
                                style::detail::NAME_FONT,
                                style::detail::NAME_LINE,
                                p.alias_label_tertiary,
                            ))
                            .children(row_desc.map(|d| {
                                text(d, 13.0, 20.0, p.alias_label_secondary).into_any_element()
                            })),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(style::detail::SECTIONS_GAP))
                            .children(page)
                            .children(sections),
                    ),
            );
        } else if let Some(pkg) = derived.open_package {
            let busy = snapshot.bundle_busy(&pkg.name);
            body = body.child(package_detail(
                pkg,
                snapshot,
                input.ledger,
                input.row_filters,
                input.row_filter_editors,
                input.version_disclosures,
                input.locale,
                busy,
                derived.back_to_more,
                derived.return_tab.clone(),
                &mut input.slots,
                dispatch.clone(),
                cx,
            ));
        } else if let View::Item { id } = &input.navigation.view
            && let Some(item) = input.ledger.items.iter().find(|item| &item.id == id)
        {
            body = body.child(item_detail(
                item,
                input.locale,
                &mut input.slots,
                dispatch.clone(),
                cx,
            ));
        }
    }

    if loaded && derived.installed_cards && derived.open_package.is_none() {
        let in_more = derived.shows_more_list;
        let mut installed = div()
            .flex()
            .flex_col()
            .gap(px(style::page::INSTALLED_PANEL_GAP));
        if in_more {
            let cards = lists
                .more
                .iter()
                .map(|pkg| {
                    package_card(
                        pkg,
                        input.locale,
                        snapshot.bundle_busy(&pkg.name),
                        snapshot.highlight.as_deref() == Some(pkg.name.as_str()),
                        version_update(snapshot.versions.get(&pkg.name)),
                        true,
                        dispatch.clone(),
                        cx,
                    )
                })
                .collect::<Vec<_>>();
            installed = installed.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(style::cards::LIST_GAP))
                    .children(cards),
            );
        } else {
            let basics = input
                .ledger
                .items
                .iter()
                .map(|item| {
                    item_card(
                        item,
                        input
                            .slots
                            .item_summaries
                            .remove(&item.id)
                            .unwrap_or_default(),
                        input.locale,
                        dispatch.clone(),
                        cx,
                    )
                })
                .collect::<Vec<_>>();
            let ext_cards = lists
                .extensions
                .iter()
                .map(|pkg| {
                    package_card(
                        pkg,
                        input.locale,
                        snapshot.bundle_busy(&pkg.name),
                        snapshot.highlight.as_deref() == Some(pkg.name.as_str()),
                        version_update(snapshot.versions.get(&pkg.name)),
                        false,
                        dispatch.clone(),
                        cx,
                    )
                })
                .collect::<Vec<_>>();
            let mine_cards = lists
                .mine
                .iter()
                .map(|pkg| {
                    package_card(
                        pkg,
                        input.locale,
                        snapshot.bundle_busy(&pkg.name),
                        snapshot.highlight.as_deref() == Some(pkg.name.as_str()),
                        version_update(snapshot.versions.get(&pkg.name)),
                        false,
                        dispatch.clone(),
                        cx,
                    )
                })
                .collect::<Vec<_>>();
            if basics.is_empty()
                && ext_cards.is_empty()
                && mine_cards.is_empty()
                && snapshot.status != Status::Error
            {
                installed = installed.child(text(
                    tr0(input.locale, "empty"),
                    13.0,
                    20.0,
                    p.alias_label_tertiary,
                ));
            } else {
                if let Some(group) =
                    render_group("basic", tr0(input.locale, "basicTitle"), basics, None, cx)
                {
                    installed = installed.child(group);
                }
                let more_action = (!lists.more.is_empty()).then(|| {
                    (
                        tr0(input.locale, "moreAction"),
                        PageGesture::Navigate(View::More),
                        dispatch.clone(),
                    )
                });
                if let Some(group) = render_group(
                    "extensions",
                    tr0(input.locale, "extensionsTitle"),
                    ext_cards,
                    more_action,
                    cx,
                ) {
                    installed = installed.child(group);
                }
                if let Some(group) = render_group(
                    "bundles",
                    tr0(input.locale, "bundlesTitle"),
                    mine_cards,
                    None,
                    cx,
                ) {
                    installed = installed.child(group);
                }
            }
        }
        body = body.child(installed);
    }

    if let Some(activated) = input.activated
        && derived.on_installed
        && !snapshot.install.open
        && let Some(children) = input.slots.bundle_activations.remove(activated)
    {
        body = body.child(div().children(children));
    }

    let mut root = div()
        .flex()
        .flex_col()
        .items_center()
        .h_full()
        .w_full()
        .px(px(style::page_inline_inset(input.viewport_width)))
        .text_color(p.alias_label_primary)
        .child(body);

    if snapshot.install.open {
        root = root.child(super::install_view::install_dialog(
            &snapshot.install,
            input.locale,
            input.install_guide_open,
            input.install_spec_editor.clone(),
            input.install_registry_editor.clone(),
            dispatch.clone(),
            cx,
        ));
    }

    if let Some(name) = &snapshot.confirm {
        let body = div().child(text(
            tr0(input.locale, "confirmUninstallDescription"),
            13.0,
            20.0,
            p.alias_label_secondary,
        ));
        let footer = div()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(8.0))
            .child(button(
                "confirm-uninstall-cancel",
                tr0(input.locale, "cancel"),
                false,
                true,
                PageGesture::Manager(ManagerAction::CancelConfirm),
                dispatch.clone(),
                cx,
            ))
            .child(button(
                "confirm-uninstall-confirm",
                tr0(input.locale, "confirmUninstall"),
                true,
                true,
                PageGesture::Manager(ManagerAction::Confirm),
                dispatch.clone(),
                cx,
            ));
        root = root.child(modal_shell(
            "plugin-confirm-dialog",
            tr(input.locale, "confirmUninstallTitle", &[("name", name)]),
            tr0(input.locale, "close"),
            true,
            440.0,
            body,
            footer,
            PageGesture::Manager(ManagerAction::CancelConfirm),
            dispatch.clone(),
            cx,
        ));
    }

    if let Some(update) = &snapshot.update {
        let update_view = super::version_bridge::update(update);
        let update_dispatch =
            super::version_bridge::dispatch(update.package.clone(), dispatch.clone());
        let dialog = crate::units::u153c::versions::render_dialog(
            &update_view,
            &snapshot
                .packages
                .iter()
                .find(|pkg| pkg.name == update.package)
                .map(|pkg| display_package(pkg, |text| resolve_text(text, input.locale)).0)
                .unwrap_or_else(|| update.package.clone()),
            &super::version_bridge::VersionCopy {
                locale: input.locale,
            },
            &update_dispatch,
            cx,
        );
        root = root.child(modal_shell(
            "plugin-update-dialog",
            dialog.title,
            dialog.close_label,
            dialog.dismissible,
            dialog.max_width,
            dialog.body,
            dialog.footer,
            PageGesture::Manager(ManagerAction::CloseUpdate),
            dispatch.clone(),
            cx,
        ));
    }

    root.into_any_element()
}
