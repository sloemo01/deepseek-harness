//! The GPUI render adapter of `PluginManagerPage.tsx`: grouped cards for
//! official configuration and optional bundles, the Installed group's cards,
//! row switches, the install dialog with its guide and folded pnpm output,
//! the uninstall confirmation, and the notice toast.
//!
//! Every conditional, ordering, copy key, and state derivation mirrors the
//! oracle through the pure ports in [`super::logic`]; this file owns only the
//! translation of the JSX tree into GPUI elements. Exact pixel geometry binds
//! through the shared theme metrics and the `u151a` stylesheet tokens at
//! integration time.

use std::rc::Rc;

use dsh_ui_prelude::{
    ActiveTheme,
    gpui::{AnyElement, App, Div, ElementId, SharedString, div, prelude::*, px},
    icon,
    metrics::radius,
};

use super::super::u153a::config_ledger::{
    ConfigLedger, OfficialItem, SettingsSectionItem, row_config_key,
};
use super::super::u153b::{
    asks_mirror,
    effects::Action,
    github_recovery_registry,
    navigation::View,
    offered_registries,
    presentation::{management_text, notice_text, package_text, restart_text, row_text},
    protocol::{Availability, LocalizedText, ReadOnlyReason},
    state::{
        InstallPhase, InstallState, PackageRow, PackageView, RegistryChoice, Snapshot, Status,
    },
};
use super::artwork::{Artwork, artwork};
use super::copy::PageCopy;
use super::gestures::{Dispatch, Gesture};
use super::logic::{
    CARD_ARTWORK_SIZE, GUIDE_EXAMPLES, INSTALL_TERMINAL_LINES, INSTALLED_TAB, NoteTone,
    PackageStatus, ROW_ARTWORK_SIZE, ROW_FILTER_THRESHOLD, failure_text, input_problem_sentence,
    item_artwork, listed_packages, package_status, partition_listed, parts_summary, row_dot_state,
    row_state_text, screen_title_key, status_tag_key, subject_card_lines, toast_hold_ms,
    update_available, updates_note, version_update,
};
use super::widgets::{ButtonStyle, TagTone, button, clickable, medium, state_dot, switch, tag};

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

/// Subject of the detail slots, as the oracle's `PluginsSubject`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Subject {
    Item(String),
    Bundle(String),
    Row(String, String),
}

/// Cross-lane facade for the slots/factories the oracle renders through
/// `renderSlot`/`renderFactorySlot`.
///
/// The slot registry lives in the composition root lane; this trait is the
/// narrow seam the page needs. Each method answers the elements registered
/// for one oracle `renderSlot` call site, in registration order, or `None`
/// when nothing registered — matching the oracle rendering nothing.
pub trait PageSlots {
    /// `renderSlot('plugins.item', { view: 'summary' }, { only: id })`.
    fn item_summary(&self, id: &str) -> Vec<AnyElement>;
    /// `renderSlot('plugins.item', { view: 'page', form }, { only: id })`.
    fn item_page(&self, id: &str) -> Vec<AnyElement>;
    /// `renderSlot('plugins.row.config', { view: 'summary' }, { entryKey })`.
    fn row_summary(&self, key: &str) -> Vec<AnyElement>;
    /// `renderSlot('plugins.row.config', { view: 'page', form }, { entryKey })`.
    fn row_page(&self, key: &str) -> Vec<AnyElement>;
    /// `renderSlot('plugins.bundle.config', { view: 'page' }, { entryKey: name })`.
    fn bundle_config(&self, name: &str) -> Vec<AnyElement>;
    /// `renderSlot('plugins.detail.actions', { subject })`.
    fn detail_actions(&self, subject: &Subject) -> Vec<AnyElement>;
    /// `renderSlot('plugins.detail.badge', { subject })`.
    fn detail_badge(&self, subject: &Subject) -> Vec<AnyElement>;
    /// `renderSlot('plugins.detail.section', { subject })`.
    fn detail_section(&self, subject: &Subject) -> Vec<AnyElement>;
    /// `renderSlot('plugins.add.actions', { onDismiss })`.
    fn add_actions(&self) -> Vec<AnyElement>;
    /// `renderSlot('plugins.tab', { install, update, openPackage }, { only: tab })`.
    fn tab_panel(&self, tab: &str) -> Vec<AnyElement>;
    /// `renderSlot('plugins.bundle.activation', ..., { entryKey: name })`.
    fn activation(&self, package: &str) -> Vec<AnyElement>;
    /// `renderFactory('settings.section.view', { id, close })`.
    fn settings_section(&self, id: &str) -> Option<AnyElement>;
}

/// Empty slot host: nothing contributed, as a profile without configuration plugins.
pub struct NoSlots;

impl PageSlots for NoSlots {
    fn item_summary(&self, _id: &str) -> Vec<AnyElement> {
        Vec::new()
    }
    fn item_page(&self, _id: &str) -> Vec<AnyElement> {
        Vec::new()
    }
    fn row_summary(&self, _key: &str) -> Vec<AnyElement> {
        Vec::new()
    }
    fn row_page(&self, _key: &str) -> Vec<AnyElement> {
        Vec::new()
    }
    fn bundle_config(&self, _name: &str) -> Vec<AnyElement> {
        Vec::new()
    }
    fn detail_actions(&self, _subject: &Subject) -> Vec<AnyElement> {
        Vec::new()
    }
    fn detail_badge(&self, _subject: &Subject) -> Vec<AnyElement> {
        Vec::new()
    }
    fn detail_section(&self, _subject: &Subject) -> Vec<AnyElement> {
        Vec::new()
    }
    fn add_actions(&self) -> Vec<AnyElement> {
        Vec::new()
    }
    fn tab_panel(&self, _tab: &str) -> Vec<AnyElement> {
        Vec::new()
    }
    fn activation(&self, _package: &str) -> Vec<AnyElement> {
        Vec::new()
    }
    fn settings_section(&self, _id: &str) -> Option<AnyElement> {
        None
    }
}

/// Everything the page render reads, assembled per frame by the integrator.
pub struct PageInput<'a> {
    /// Manager snapshot.
    pub state: &'a Snapshot,
    /// Navigation selection (view + tab).
    pub view: &'a super::super::u153b::navigation::Navigation,
    /// Configuration ledger projection.
    pub ledger: &'a ConfigLedger,
    /// Contributed tabs, in registration order.
    pub tabs: &'a [super::super::u153c::slots::Tab],
    /// Page copy in the active language.
    pub copy: &'a PageCopy,
    /// Slot host.
    pub slots: &'a dyn PageSlots,
    /// Gesture dispatch.
    pub dispatch: &'a Dispatch,
    /// Transient view state the oracle keeps in React locals.
    pub transient: &'a Transient,
}

/// View-local state the oracle keeps in `useState`/`useRef`.
#[derive(Clone, Debug, Default)]
pub struct Transient {
    /// Bundle an install just enabled, awaiting its activation slot.
    pub activation: Option<String>,
    /// Install guide unfolded.
    pub guide_open: bool,
    /// Custom registry draft before selection.
    pub custom_registry: String,
    /// Rows filter of the open detail.
    pub row_filter: String,
    /// The add-plugin menu is open.
    pub add_menu_open: bool,
    /// The install spec field's text mirrors `state.install.spec`; this is
    /// the composition draft while the field owns editing.
    pub spec_focused: bool,
    /// Versions disclosure of the open detail is expanded.
    pub versions_open: bool,
    /// Prereleases show inside the versions disclosure.
    pub versions_prereleases: bool,
}

// ---------------------------------------------------------------------------
// Cards and shared fragments
// ---------------------------------------------------------------------------

fn text_block(
    text: impl Into<SharedString>,
    size: f32,
    color: impl Into<dsh_ui_prelude::gpui::Hsla>,
) -> Div {
    div()
        .text_size(px(size))
        .line_height(px(size + 5.0))
        .text_color(color.into())
        .child(text.into())
}

/// Manifest images remain isolated; a failed decode keeps the position's
/// default artwork (`PackageArtwork`).
pub fn package_artwork(src: Option<&str>, row: bool, size: f32) -> AnyElement {
    let fallback = if row {
        Artwork::Subagent
    } else {
        Artwork::Default
    };
    match src {
        Some(src) if src.starts_with("data:") || src.starts_with("http") => {
            dsh_ui_prelude::gpui::img(src.to_owned())
                .size(px(size))
                .with_fallback(move || artwork(fallback, size).into_any_element())
                .into_any_element()
        }
        _ => artwork(fallback, size).into_any_element(),
    }
}

/// An official plugin's card and page artwork; plugins without their own get
/// the default (`itemArtwork`).
pub fn official_artwork(id: &str, size: f32) -> AnyElement {
    let kind = match item_artwork(id) {
        "terminal" => Artwork::Terminal,
        "loop" => Artwork::Loop,
        "subagent" => Artwork::Subagent,
        "search" => Artwork::Search,
        _ => Artwork::Default,
    };
    artwork(kind, size).into_any_element()
}

/// The danger tag a status carries (`StatusTag`).
fn status_tag(status: PackageStatus, copy: &PageCopy, cx: &App) -> Option<AnyElement> {
    status_tag_key(status).map(|key| tag(copy.t(key), TagTone::Danger, cx).into_any_element())
}

/// The head every card shares: the artwork, the name that opens the page
/// beside its tags, its one-liner, and what sits at the end (`CardHead`).
fn card_head(
    id: impl Into<ElementId>,
    title: &str,
    open_label: String,
    icon: AnyElement,
    tags: Vec<AnyElement>,
    description: Option<AnyElement>,
    end: Option<AnyElement>,
    open: Gesture,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let mut title_row = div().flex().items_center().gap(px(6.0)).child(button(
        id,
        div()
            .text_size(px(13.0))
            .line_height(px(18.0))
            .font_weight(medium())
            .text_color(p.alias_label_primary)
            .child(SharedString::from(title.to_owned())),
        ButtonStyle::Ghost,
        false,
        open,
        dispatch,
        cx,
    ));
    for tag_el in tags {
        title_row = title_row.child(tag_el);
    }
    let _ = open_label;
    let mut main = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(2.0))
        .child(title_row);
    if let Some(description) = description {
        main = main.child(
            div()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(p.alias_label_tertiary)
                .child(description),
        );
    }
    let mut head = div()
        .flex()
        .items_start()
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(48.0))
                .rounded(px(radius::LG))
                .border(px(0.5))
                .border_color(p.alias_border_l3)
                .overflow_hidden()
                .child(icon),
        )
        .child(main);
    if let Some(end) = end {
        head = head.child(div().flex_none().child(end));
    }
    head
}

/// A bundle's enable switch on its card and its page: locked for one the
/// Host protects; off and locked for one it cannot read (`EnableSwitch`).
fn enable_switch(
    id: impl Into<ElementId>,
    pkg: &PackageView,
    busy: bool,
    dispatch: &Dispatch,
    cx: &App,
) -> AnyElement {
    let disabled = busy
        || pkg.read_only_reason.is_some()
        || (!pkg.enabled
            && pkg.error.is_some()
            && (pkg.error.as_ref().is_some_and(|e| {
                e.code == super::super::u153b::protocol::ErrorCode::UnsupportedPlatform
            }) || !(pkg.availability == Availability::Missing
                && pkg.install_target.is_some())));
    switch(
        id,
        pkg.enabled,
        disabled,
        Gesture::SetBundleEnabled {
            name: pkg.name.clone(),
            enabled: !pkg.enabled,
        },
        dispatch,
        cx,
    )
}

/// One package as a card that opens its page (`PackageCard`).
fn package_card(
    pkg: &PackageView,
    copy: &PageCopy,
    busy: bool,
    highlighted: bool,
    newer: Option<&str>,
    dispatch: &Dispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let (text, beta) = package_text(pkg, |text| resolve_text(text, &copy.language));
    let status = package_status(pkg);
    let mut tags = Vec::new();
    if beta {
        tags.push(tag(copy.t("statusBeta"), TagTone::Info, cx).into_any_element());
    }
    if let Some(el) = status_tag(status, copy, cx) {
        tags.push(el);
    }
    if pkg.availability == Availability::Missing {
        tags.push(
            tag(
                copy.t(if pkg.installed {
                    "statusMissingFiles"
                } else {
                    "statusNotInstalled"
                }),
                TagTone::Neutral,
                cx,
            )
            .into_any_element(),
        );
    }
    if update_available(pkg) || newer.is_some() {
        tags.push(tag(copy.t("statusUpdateAvailable"), TagTone::Info, cx).into_any_element());
    }
    let description = text.description.as_ref().map(|d| {
        div()
            .child(SharedString::from(d.clone()))
            .into_any_element()
    });
    let open = Gesture::SetView(View::Package {
        name: pkg.name.clone(),
        origin: Default::default(),
    });
    let head = card_head(
        ElementId::Name(SharedString::from(format!("open-{}", pkg.name))),
        &text.title,
        copy.text("openDetail", &[("name", &text.title)]),
        package_artwork(
            pkg.meta.as_ref().and_then(|m| m.icon.as_deref()),
            false,
            CARD_ARTWORK_SIZE,
        ),
        tags,
        description,
        Some(enable_switch(
            ElementId::Name(SharedString::from(format!("enable-{}", pkg.name))),
            pkg,
            busy,
            dispatch,
            cx,
        )),
        open,
        dispatch,
        cx,
    );
    let mut card = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .px(px(16.0))
        .py(px(12.0))
        .rounded(px(radius::LG))
        .border(px(0.5))
        .border_color(if highlighted {
            p.alias_border_selected
        } else {
            p.alias_border_l3
        })
        .bg(p.alias_bg_layer_2)
        .child(head);
    if let Some(meta) = &pkg.meta
        && let Some(error) = &meta.error
    {
        card = card.child(reason_line(
            copy.text("metadataError", &[("error", error)]),
            cx,
        ));
    }
    // The card names an incompatibility without its requirement list; the
    // page lists them.
    if let Some(error) = &pkg.error
        && (status == PackageStatus::NotRunning
            || error.code == super::super::u153b::protocol::ErrorCode::UnsupportedPlatform)
    {
        let t = copy.as_translate();
        let line = management_text(error.code, error.diagnostic.as_deref(), &[], false, &t);
        card = card.child(reason_line(line, cx));
    }
    card.into_any_element()
}

fn reason_line(text: String, cx: &App) -> Div {
    text_block(text, 12.0, cx.theme().palette.alias_state_error_primary)
}

/// One official plugin as a card that opens its page (`ItemCard`).
fn item_card(
    item: &OfficialItem,
    copy: &PageCopy,
    slots: &dyn PageSlots,
    dispatch: &Dispatch,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let summary = slots.item_summary(&item.id);
    let description = if summary.is_empty() {
        None
    } else {
        Some(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .children(summary)
                .into_any_element(),
        )
    };
    let head = card_head(
        ElementId::Name(SharedString::from(format!("open-item-{}", item.id))),
        &item.label,
        copy.text("openDetail", &[("name", &item.label)]),
        official_artwork(&item.id, CARD_ARTWORK_SIZE),
        Vec::new(),
        description,
        None,
        Gesture::SetView(View::Item {
            id: item.id.clone(),
        }),
        dispatch,
        cx,
    );
    div()
        .px(px(16.0))
        .py(px(12.0))
        .rounded(px(radius::LG))
        .border(px(0.5))
        .border_color(p.alias_border_l3)
        .bg(p.alias_bg_layer_2)
        .child(head)
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Detail pages
// ---------------------------------------------------------------------------

/// The top every page shares: the crumb that leads back, then the icon with
/// the page's actions at its right (`DetailTop`).
fn detail_top(
    crumb_text: String,
    icon_el: AnyElement,
    actions: Vec<AnyElement>,
    back: Gesture,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let mut top = div().flex().flex_col().gap(px(8.0));
    let crumb = div()
        .flex()
        .items_center()
        .gap(px(4.0))
        .text_size(px(12.0))
        .text_color(p.alias_label_secondary)
        .child(icon("chevron-down-outline").size(12.0))
        .child(SharedString::from(crumb_text));
    top = top.child(clickable("detail-crumb", crumb, back, dispatch, cx));
    let mut head = div().flex().items_center().child(
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(48.0))
            .rounded(px(radius::LG))
            .border(px(0.5))
            .border_color(p.alias_border_l3)
            .overflow_hidden()
            .child(icon_el),
    );
    if !actions.is_empty() {
        head = head.child(
            div()
                .flex()
                .flex_1()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .children(actions),
        );
    }
    top.child(head)
}

/// A Host metadata diagnostic does not change the package's management
/// permissions (`MetadataError`).
fn metadata_error(error: Option<&str>, copy: &PageCopy, cx: &App) -> Option<Div> {
    error.map(|error| reason_line(copy.text("metadataError", &[("error", error)]), cx))
}

/// A failed component keeps its current Host diagnostic beside its controls
/// (`RuntimeError`).
fn runtime_error(error: Option<&String>, copy: &PageCopy, cx: &App) -> Option<Div> {
    error.map(|error| reason_line(format!("{}: {error}", copy.t("reasonLabel")), cx))
}

/// A row's switch: locked when the Host refuses to address the row through
/// the profile patch (`RowSwitch`).
fn row_switch(row: &PackageRow, busy: bool, dispatch: &Dispatch, cx: &App) -> Option<AnyElement> {
    let entry = row.declared.entry_id.clone()?;
    let locked = row.read_only_reason.is_some() || row.declared.entry_id.is_none();
    Some(switch(
        ElementId::Name(SharedString::from(format!(
            "row-switch-{}",
            row.declared.row_id
        ))),
        row.enabled,
        busy || locked,
        Gesture::SetRowEnabled {
            entry,
            enabled: !row.enabled,
        },
        dispatch,
        cx,
    ))
}

/// A pack's rows as a list in the order the pack declares them
/// (`RowsSection`); rows beyond the threshold get a filter box.
fn rows_section(
    rows: &[PackageRow],
    filter: &str,
    copy: &PageCopy,
    show_toggle: bool,
    busy: bool,
    row_busy: &dyn Fn(&PackageRow) -> bool,
    configure_has: &dyn Fn(&PackageRow) -> bool,
    open_row: &dyn Fn(&PackageRow) -> Gesture,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let query = filter.trim().to_lowercase();
    let shown: Vec<&PackageRow> = rows
        .iter()
        .filter(|row| {
            if query.is_empty() {
                return true;
            }
            // Rows display one language; matching covers every language a value carries.
            let text = row_text(row, |text| resolve_text(text, &copy.language));
            row.declared.row_id.to_lowercase().contains(&query)
                || row.declared.module_name.to_lowercase().contains(&query)
                || text.title.to_lowercase().contains(&query)
                || text
                    .description
                    .as_deref()
                    .unwrap_or("")
                    .to_lowercase()
                    .contains(&query)
        })
        .collect();
    let mut section = div().flex().flex_col().gap(px(8.0));
    let mut head = div().flex().items_center().gap(px(8.0)).child(
        div()
            .text_size(px(14.0))
            .font_weight(medium())
            .child(copy.t("partsLabel")),
    );
    if !rows.is_empty() {
        let t = copy.as_translate();
        head = head.child(
            div()
                .text_size(px(12.0))
                .text_color(p.alias_label_tertiary)
                .child(parts_summary(rows, &t)),
        );
    }
    section = section.child(head);
    if rows.is_empty() {
        section = section.child(text_block(
            copy.t("partsEmpty"),
            13.0,
            p.alias_label_tertiary,
        ));
    }
    if rows.len() > ROW_FILTER_THRESHOLD {
        section = section.child(
            div()
                .flex()
                .items_center()
                .h(px(28.0))
                .px(px(8.0))
                .rounded(px(radius::SM))
                .border(px(0.5))
                .border_color(p.alias_border_l3)
                .text_size(px(13.0))
                .child(if filter.is_empty() {
                    div()
                        .text_color(p.alias_label_tertiary)
                        .child(copy.t("partsFilter"))
                        .into_any_element()
                } else {
                    div()
                        .child(SharedString::from(filter.to_owned()))
                        .into_any_element()
                }),
        );
    }
    if !rows.is_empty() && shown.is_empty() {
        section = section.child(text_block(
            copy.t("partsFilterEmpty"),
            13.0,
            p.alias_label_tertiary,
        ));
    }
    if shown.is_empty() {
        return section;
    }
    let mut list = div().flex().flex_col();
    for row in shown {
        let text = row_text(row, |text| resolve_text(text, &copy.language));
        let t = copy.as_translate();
        let state_line = row_state_text(row, &t);
        let dot = row_dot_state(row);
        let mut main = div().flex().flex_col().flex_1().min_w_0().gap(px(1.0));
        if configure_has(row) {
            main = main.child(clickable(
                ElementId::Name(SharedString::from(format!(
                    "row-open-{}",
                    row.declared.row_id
                ))),
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .text_size(px(13.0))
                    .font_weight(medium())
                    .text_color(p.alias_label_primary)
                    .child(SharedString::from(text.title.clone()))
                    .child(icon("chevron-right-outline").size(12.0)),
                open_row(row),
                dispatch,
                cx,
            ));
        } else {
            main = main.child(
                div()
                    .text_size(px(13.0))
                    .font_weight(medium())
                    .child(SharedString::from(text.title.clone())),
            );
        }
        if let Some(description) = &text.description {
            main = main.child(
                div()
                    .text_size(px(12.0))
                    .text_color(p.alias_label_tertiary)
                    .child(SharedString::from(description.clone())),
            );
        }
        if text.title != row.declared.row_id {
            main = main.child(
                div()
                    .text_size(px(11.0))
                    .font_family("monospace")
                    .text_color(p.alias_label_tertiary)
                    .child(SharedString::from(row.declared.row_id.clone())),
            );
        }
        if text.title != row.declared.module_name {
            main = main.child(
                div()
                    .text_size(px(11.0))
                    .font_family("monospace")
                    .text_color(p.alias_label_tertiary)
                    .child(SharedString::from(row.declared.module_name.clone())),
            );
        }
        let mut line = div()
            .flex()
            .items_center()
            .gap(px(10.0))
            .py(px(8.0))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .size(px(40.0))
                    .rounded(px(radius::MD))
                    .border(px(0.5))
                    .border_color(p.alias_border_l3)
                    .overflow_hidden()
                    .child(package_artwork(
                        row.declared.meta.as_ref().and_then(|m| m.icon.as_deref()),
                        true,
                        ROW_ARTWORK_SIZE,
                    )),
            )
            .child(main)
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(6.0))
                    .text_size(px(12.0))
                    .text_color(p.alias_label_tertiary)
                    .child(state_dot(dot, 8.0, cx))
                    .child(state_line),
            );
        if show_toggle {
            let row_busy = busy || row_busy(row);
            if let Some(sw) = row_switch(row, row_busy, dispatch, cx) {
                line = line.child(sw);
            }
        }
        let mut item = div().flex().flex_col().child(line);
        if let Some(el) = metadata_error(
            row.declared.meta.as_ref().and_then(|m| m.error.as_deref()),
            copy,
            cx,
        ) {
            item = item.child(el);
        }
        if let Some(el) = runtime_error(row.diagnostic.as_ref(), copy, cx) {
            item = item.child(el);
        }
        list = list.child(item);
    }
    section.child(list)
}

/// Declared install source and versions; unavailable files retain their
/// recorded dependency spec (`SourceSection`).
fn source_section(pkg: &PackageView, copy: &PageCopy, cx: &App) -> Option<Div> {
    if pkg.source.is_none()
        && !pkg.installed
        && pkg.availability == Availability::Installation
        && !pkg.optional
    {
        return None;
    }
    let p = cx.theme().palette;
    let fact = |label: String, value: AnyElement| {
        div()
            .flex()
            .flex_wrap()
            .gap(px(6.0))
            .text_size(px(12.0))
            .line_height(px(18.0))
            .child(div().text_color(p.alias_label_tertiary).child(label))
            .child(div().text_color(p.alias_label_secondary).child(value))
    };
    let mono = |text: String| {
        div()
            .font_family("monospace")
            .child(SharedString::from(text))
            .into_any_element()
    };
    let plain = |text: String| div().child(SharedString::from(text)).into_any_element();
    let spec_value = match &pkg.source {
        Some(spec) => mono(spec.clone()),
        None => plain(copy.t(if pkg.availability == Availability::Missing {
            if pkg.installed {
                "statusMissingFiles"
            } else {
                "sourceNotInstalled"
            }
        } else {
            "sourceBuiltIn"
        })),
    };
    let mut facts = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(fact(copy.t("sourceSpec"), spec_value));
    if let Some(version) = &pkg.version {
        facts = facts.child(fact(copy.t("sourceVersion"), plain(version.clone())));
    }
    if let Some(target) = &pkg.install_target {
        facts = facts
            .child(fact(copy.t("sourceTargetSpec"), mono(target.spec.clone())))
            .child(fact(
                copy.t("sourceTargetVersion"),
                plain(target.version.clone()),
            ));
    }
    Some(
        div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(medium())
                    .child(copy.t("sourceTitle")),
            )
            .child(facts),
    )
}

// ---------------------------------------------------------------------------
// Detail pages
// ---------------------------------------------------------------------------

/// An official plugin's page (`ItemDetail`).
fn item_detail(
    item: &OfficialItem,
    copy: &PageCopy,
    slots: &dyn PageSlots,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let subject = Subject::Item(item.id.clone());
    let mut actions = slots.detail_actions(&subject);
    let top = detail_top(
        copy.t("crumbRoot"),
        official_artwork(&item.id, CARD_ARTWORK_SIZE),
        std::mem::take(&mut actions),
        Gesture::SetView(View::List),
        dispatch,
        cx,
    );
    let mut title_row = div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(16.0))
                .line_height(px(24.0))
                .font_weight(medium())
                .child(SharedString::from(item.label.clone())),
        )
        .children(slots.detail_badge(&subject));
    let _ = &mut title_row;
    let summary = slots.item_summary(&item.id);
    let mut main = div().flex().flex_col().gap(px(4.0)).child(title_row);
    if !summary.is_empty() {
        main = main.child(
            div()
                .text_size(px(13.0))
                .text_color(p.alias_label_tertiary)
                .children(summary),
        );
    }
    let mut sections = div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .children(slots.item_page(&item.id));
    for el in slots.detail_section(&subject) {
        sections = sections.child(el);
    }
    div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .px(px(20.0))
        .py(px(16.0))
        .child(top)
        .child(main)
        .child(sections)
}

/// A row's configuration page (`RowDetail`).
#[allow(clippy::too_many_arguments)]
fn row_detail(
    pkg: &PackageView,
    row: &PackageRow,
    sections: &[SettingsSectionItem],
    copy: &PageCopy,
    slots: &dyn PageSlots,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let (pkg_text, _) = package_text(pkg, |text| resolve_text(text, &copy.language));
    let row_text = row_text(row, |text| resolve_text(text, &copy.language));
    let key = row_config_key(&pkg.name, &row.declared.row_id);
    let subject = Subject::Row(pkg.name.clone(), row.declared.row_id.clone());
    let top = detail_top(
        pkg_text.title.clone(),
        package_artwork(
            row.declared.meta.as_ref().and_then(|m| m.icon.as_deref()),
            true,
            CARD_ARTWORK_SIZE,
        ),
        slots.detail_actions(&subject),
        Gesture::SetView(View::Package {
            name: pkg.name.clone(),
            origin: Default::default(),
        }),
        dispatch,
        cx,
    );
    let mut main = div().flex().flex_col().gap(px(4.0)).child(
        div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .text_size(px(16.0))
                    .line_height(px(24.0))
                    .font_weight(medium())
                    .child(SharedString::from(row_text.title.clone())),
            )
            .children(slots.detail_badge(&subject)),
    );
    if row_text.title != row.declared.row_id {
        main = main.child(mono_line(&row.declared.row_id, cx));
    }
    main = main.child(mono_line(&row.declared.module_name, cx));
    if let Some(description) = &row_text.description {
        main = main.child(
            div()
                .text_size(px(13.0))
                .text_color(p.alias_label_tertiary)
                .child(SharedString::from(description.clone())),
        );
    } else {
        let summary = slots.row_summary(&key);
        if !summary.is_empty() {
            main = main.child(
                div()
                    .text_size(px(13.0))
                    .text_color(p.alias_label_tertiary)
                    .children(summary),
            );
        }
    }
    let mut detail = div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .px(px(20.0))
        .py(px(16.0))
        .child(top)
        .child(main);
    if let Some(el) = metadata_error(
        row.declared.meta.as_ref().and_then(|m| m.error.as_deref()),
        copy,
        cx,
    ) {
        detail = detail.child(el);
    }
    if let Some(el) = runtime_error(row.diagnostic.as_ref(), copy, cx) {
        detail = detail.child(el);
    }
    let mut sections_el = div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .children(slots.row_page(&key));
    for section in sections {
        if let Some(el) = slots.settings_section(&section.id) {
            sections_el = sections_el.child(el);
        }
    }
    for el in slots.detail_section(&subject) {
        sections_el = sections_el.child(el);
    }
    detail.child(sections_el)
}

fn mono_line(text: &str, cx: &App) -> Div {
    div()
        .text_size(px(12.0))
        .font_family("monospace")
        .text_color(cx.theme().palette.alias_label_tertiary)
        .child(SharedString::from(text.to_owned()))
}

/// One package's page (`PackageDetail`): crumb, switch and uninstall actions,
/// tags, configuration sections, rows, versions, source.
#[allow(clippy::too_many_arguments)]
fn package_detail(
    pkg: &PackageView,
    filter: &str,
    copy: &PageCopy,
    ledger: &ConfigLedger,
    busy: bool,
    busy_keys: &[String],
    in_more: bool,
    newer: Option<&str>,
    detail_document: Option<AnyElement>,
    versions_section: Option<AnyElement>,
    slots: &dyn PageSlots,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let (text, beta) = package_text(pkg, |t2| resolve_text(t2, &copy.language));
    let status = package_status(pkg);
    let subject = Subject::Bundle(pkg.name.clone());

    // Actions: contributed, update, newer-version update, uninstall, switch.
    let mut actions = slots.detail_actions(&subject);
    if update_available(pkg) {
        actions.push(button(
            "detail-update",
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(icon("refresh-outline").size(13.0))
                .child(copy.t("update")),
            ButtonStyle::Outline,
            busy,
            Gesture::Act(Action::OpenGitUpdate {
                package: pkg.name.clone(),
                version: pkg
                    .install_target
                    .as_ref()
                    .map(|t| t.version.clone())
                    .unwrap_or_default(),
                spec: pkg
                    .install_target
                    .as_ref()
                    .map(|t| t.spec.clone())
                    .unwrap_or_default(),
            }),
            dispatch,
            cx,
        ));
    }
    if let Some(newer) = newer {
        actions.push(button(
            "detail-update-newer",
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(icon("refresh-outline").size(13.0))
                .child(copy.text("versionsUpdateLabel", &[("version", newer)])),
            ButtonStyle::Primary,
            busy,
            Gesture::Act(Action::OpenUpdate {
                package: pkg.name.clone(),
                version: newer.to_owned(),
            }),
            dispatch,
            cx,
        ));
    }
    if pkg.installed || pkg.removable {
        actions.push(button(
            "detail-uninstall",
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(icon("trash-outline").size(13.0))
                .child(copy.t("uninstall")),
            ButtonStyle::Outline,
            busy || !pkg.removable || pkg.read_only_reason.is_some(),
            Gesture::Act(Action::Uninstall(pkg.name.clone())),
            dispatch,
            cx,
        ));
    }
    actions.push(enable_switch("detail-enable", pkg, busy, dispatch, cx));

    let top = detail_top(
        copy.t("crumbRoot"),
        package_artwork(
            pkg.meta.as_ref().and_then(|m| m.icon.as_deref()),
            false,
            CARD_ARTWORK_SIZE,
        ),
        actions,
        Gesture::SetView(View::List),
        dispatch,
        cx,
    );

    let mut title_row = div().flex().items_center().flex_wrap().gap(px(6.0)).child(
        div()
            .text_size(px(16.0))
            .line_height(px(24.0))
            .font_weight(medium())
            .child(SharedString::from(text.title.clone())),
    );
    if let Some(version) = &pkg.version {
        title_row = title_row.child(
            tag(
                copy.text("versionTag", &[("version", version)]),
                TagTone::Neutral,
                cx,
            )
            .into_any_element(),
        );
    }
    if beta {
        title_row =
            title_row.child(tag(copy.t("statusBeta"), TagTone::Info, cx).into_any_element());
    }
    if let Some(el) = status_tag(status, copy, cx) {
        title_row = title_row.child(el);
    }
    if pkg.availability == Availability::Missing {
        title_row = title_row.child(
            tag(
                copy.t(if pkg.installed {
                    "statusMissingFiles"
                } else {
                    "statusNotInstalled"
                }),
                TagTone::Neutral,
                cx,
            )
            .into_any_element(),
        );
    }
    if update_available(pkg) || newer.is_some() {
        title_row = title_row
            .child(tag(copy.t("statusUpdateAvailable"), TagTone::Info, cx).into_any_element());
    }
    for el in slots.detail_badge(&subject) {
        title_row = title_row.child(el);
    }

    let mut main = div().flex().flex_col().gap(px(4.0)).child(title_row);
    main = main.child(mono_line(&pkg.name, cx));
    if let Some(description) = &text.description {
        main = main.child(
            div()
                .text_size(px(13.0))
                .text_color(p.alias_label_tertiary)
                .child(SharedString::from(description.clone())),
        );
    }

    let mut detail = div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .px(px(20.0))
        .py(px(16.0))
        .child(top)
        .child(main);
    if let Some(el) = metadata_error(pkg.meta.as_ref().and_then(|m| m.error.as_deref()), copy, cx) {
        detail = detail.child(el);
    }
    if let Some(error) = &pkg.error {
        let t = copy.as_translate();
        let line = management_text(
            error.code,
            error.diagnostic.as_deref(),
            &error.incompatible,
            false,
            &t,
        );
        detail = detail.child(reason_line(
            format!("{}: {line}", copy.t("reasonLabel")),
            cx,
        ));
    }
    if let Some(reason) = pkg.read_only_reason {
        let t = copy.as_translate();
        let code = match reason {
            ReadOnlyReason::ManagementRequired => {
                super::super::u153b::protocol::ErrorCode::ManagementRequired
            }
            ReadOnlyReason::Unaddressable => {
                super::super::u153b::protocol::ErrorCode::Unaddressable
            }
        };
        detail = detail.child(reason_line(management_text(code, None, &[], false, &t), cx));
    }

    let mut sections = div().flex().flex_col().gap(px(16.0));
    if let Some(document) = detail_document {
        sections = sections.child(document);
    }
    if ledger.bundles.contains(&pkg.name) {
        sections = sections.children(slots.bundle_config(&pkg.name));
    }
    // Settings sections of the bundle's own package, when the bundle
    // registers no configuration and no listed row's module is that package.
    let row_modules_pkg = pkg
        .rows
        .iter()
        .any(|row| row.declared.module_name == pkg.name);
    if !ledger.bundles.contains(&pkg.name) && !row_modules_pkg {
        for section in ledger
            .sections
            .iter()
            .filter(|section| section.module.as_deref() == Some(pkg.name.as_str()))
        {
            if let Some(el) = slots.settings_section(&section.id) {
                sections = sections.child(el);
            }
        }
    }
    // A Host error with no rows can mean the Host never read the patch, so
    // the page does not claim the bundle has no components.
    let hide_rows =
        pkg.availability == Availability::Missing || (pkg.error.is_some() && pkg.rows.is_empty());
    if !hide_rows {
        sections = sections.child(rows_section(
            &pkg.rows,
            filter,
            copy,
            pkg.enabled,
            busy,
            &|row| {
                row.declared
                    .entry_id
                    .as_ref()
                    .is_some_and(|id| busy_keys.contains(&super::super::u153b::state::row_key(id)))
            },
            &|row| {
                ledger
                    .rows
                    .contains(&row_config_key(&pkg.name, &row.declared.row_id))
                    || ledger.sections.iter().any(|section| {
                        section.module.as_deref() == Some(row.declared.module_name.as_str())
                    })
            },
            &|row| {
                Gesture::SetView(View::Row {
                    name: pkg.name.clone(),
                    row_id: row.declared.row_id.clone(),
                    origin: Default::default(),
                })
            },
            dispatch,
            cx,
        ));
    }
    if let Some(versions) = versions_section {
        sections = sections.child(versions);
    }
    if let Some(source) = source_section(pkg, copy, cx) {
        sections = sections.child(source);
    }
    for el in slots.detail_section(&subject) {
        sections = sections.child(el);
    }
    detail.child(sections)
}

// ---------------------------------------------------------------------------
// Install dialog
// ---------------------------------------------------------------------------

use super::super::u159a::{INSTALL_GIT_EXAMPLE, INSTALL_PATH_EXAMPLE};
use super::widgets::modal_panel;

/// The package an install is about (`SubjectBlock`).
fn subject_block(lines: &super::logic::SubjectLines, copy: &PageCopy, cx: &App) -> Div {
    let p = cx.theme().palette;
    let mut block = div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .rounded(px(radius::MD))
        .border(px(0.5))
        .border_color(p.alias_border_l3)
        .bg(p.alias_bg_layer_2)
        .px(px(12.0))
        .py(px(10.0))
        .child(
            div()
                .text_size(px(13.0))
                .font_weight(medium())
                .child(SharedString::from(lines.title.clone())),
        );
    if let Some(description) = &lines.description {
        block = block.child(
            div()
                .text_size(px(12.0))
                .text_color(p.alias_label_tertiary)
                .child(SharedString::from(description.clone())),
        );
    }
    if let Some(version) = &lines.version {
        block = block.child(
            div()
                .text_size(px(12.0))
                .text_color(p.alias_label_tertiary)
                .child(copy.text("installVersion", &[("version", version)])),
        );
    }
    if lines.show_spec {
        block = block.child(
            div()
                .text_size(px(11.0))
                .font_family("monospace")
                .text_color(p.alias_label_tertiary)
                .child(SharedString::from(lines.spec.clone())),
        );
    }
    block
}

fn dialog_footer(children: Vec<AnyElement>) -> AnyElement {
    div()
        .flex()
        .items_center()
        .justify_end()
        .gap(px(8.0))
        .children(children)
        .into_any_element()
}

fn error_sentence(text: String, cx: &App) -> Div {
    text_block(text, 12.0, cx.theme().palette.alias_state_error_primary)
}

fn status_line(text: String, cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(6.0))
        .child(state_dot(super::logic::DotState::Ongoing, 10.0, cx))
        .child(text_block(
            text,
            13.0,
            cx.theme().palette.alias_label_secondary,
        ))
}

/// The install dialog: the spec and its check, then the installing,
/// installed, and failed screens over the same subject card (`InstallDialog`).
fn install_dialog(
    install: &InstallState,
    transient: &Transient,
    copy: &PageCopy,
    spec_field: Option<AnyElement>,
    dispatch: &Dispatch,
    cx: &App,
) -> Option<AnyElement> {
    if !install.open {
        return None;
    }
    let p = cx.theme().palette;
    let phase = install.phase;

    // GitHub recovery: offer the public mirror for an attributed GitHub
    // network failure or timeout.
    if github_recovery_registry(install).is_some() {
        let another_way = asks_mirror(install);
        let timeout = install.failure.as_ref().and_then(|f| f.kind)
            == Some(super::super::u153b::protocol::FailureKind::Timeout);
        let footer = dialog_footer(vec![
            button(
                "github-cancel",
                copy.t("cancel"),
                ButtonStyle::Outline,
                false,
                Gesture::Act(Action::CloseInstall),
                dispatch,
                cx,
            ),
            button(
                "github-mirror",
                copy.t(if another_way {
                    "installTryAnotherWay"
                } else {
                    "installUseGithubMirror"
                }),
                ButtonStyle::Primary,
                false,
                Gesture::Act(Action::UseGithubMirror),
                dispatch,
                cx,
            ),
        ]);
        return Some(modal_panel(
            "install-dialog",
            copy.t(if timeout {
                "installGithubTimeoutTitle"
            } else {
                "installGithubFailedTitle"
            }),
            Some(copy.t("installGithubFailedDescription").into()),
            div(),
            Some(footer),
            Gesture::Act(Action::CloseInstall),
            dispatch,
            cx,
        ));
    }

    // A confirmed spec has no form to return to.
    if matches!(phase, InstallPhase::Idle | InstallPhase::Checking) && install.confirmed.is_some() {
        let checking = phase == InstallPhase::Checking;
        let problem = install.input_error.as_ref();
        let confirmed = install.confirmed.as_ref().expect("checked above");
        let lines = super::logic::SubjectLines {
            spec: install.spec.clone(),
            title: confirmed.title.clone(),
            description: None,
            version: Some(confirmed.version.clone()),
            show_spec: true,
        };
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(subject_block(&lines, copy, cx));
        if checking {
            body = body.child(status_line(copy.t("installChecking"), cx));
        } else if let Some(problem) = problem {
            let t = copy.as_translate();
            let resolved = install
                .registries
                .as_ref()
                .and_then(|r| r.resolved.as_deref());
            body = body.child(error_sentence(
                input_problem_sentence(problem, &t, resolved),
                cx,
            ));
        }
        let footer = if checking {
            None
        } else {
            Some(dialog_footer(vec![
                button(
                    "confirmed-close",
                    copy.t("close"),
                    ButtonStyle::Outline,
                    false,
                    Gesture::Act(Action::CloseInstall),
                    dispatch,
                    cx,
                ),
                button(
                    "confirmed-run",
                    copy.t(if problem.is_none() {
                        "installRun"
                    } else {
                        "retry"
                    }),
                    ButtonStyle::Primary,
                    false,
                    Gesture::Act(Action::RunInstall),
                    dispatch,
                    cx,
                ),
            ]))
        };
        return Some(modal_panel(
            "install-dialog",
            copy.t(if problem.is_none() {
                "installConfirmedTitle"
            } else {
                "installConfirmedRefused"
            }),
            None,
            body,
            footer,
            Gesture::Act(Action::CloseInstall),
            dispatch,
            cx,
        ));
    }

    // The spec form.
    if matches!(phase, InstallPhase::Idle | InstallPhase::Checking) {
        let checking = phase == InstallPhase::Checking;
        let empty = install.spec.trim().is_empty();
        let resolved = install
            .registries
            .as_ref()
            .and_then(|r| r.resolved.as_deref());
        let t = copy.as_translate();
        let input_sentence = install
            .input_error
            .as_ref()
            .map(|problem| input_problem_sentence(problem, &t, resolved));
        let template_hint = if install.spec == INSTALL_GIT_EXAMPLE {
            Some(copy.t("installGitTemplateHint"))
        } else if install.spec == INSTALL_PATH_EXAMPLE {
            Some(copy.t("installPathTemplateHint"))
        } else {
            None
        };
        let chosen_title = match &install.registry {
            RegistryChoice::Custom(_) => copy.t("registryCustom"),
            RegistryChoice::Offered(registry) => {
                super::super::u153b::presentation::registry_text(registry.as_deref(), resolved, &t)
                    .0
            }
        };

        let mut body = div().flex().flex_col().gap(px(12.0));
        if let Some(field) = spec_field {
            body = body.child(field);
        } else {
            body = body.child(
                div()
                    .flex()
                    .items_center()
                    .h(px(32.0))
                    .px(px(10.0))
                    .rounded(px(radius::SM))
                    .border(px(0.5))
                    .border_color(p.alias_border_l3)
                    .text_size(px(13.0))
                    .child(if install.spec.is_empty() {
                        div()
                            .text_color(p.alias_label_tertiary)
                            .child(copy.t("installSpecPlaceholder"))
                            .into_any_element()
                    } else {
                        div()
                            .child(SharedString::from(install.spec.clone()))
                            .into_any_element()
                    }),
            );
        }
        if let Some(sentence) = input_sentence {
            body = body.child(error_sentence(sentence, cx));
        } else if let Some(hint) = template_hint {
            body = body.child(text_block(hint, 12.0, p.alias_label_tertiary));
        }
        // Options row: guide toggle and registry toggle.
        body = body.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(clickable(
                    "install-guide-toggle",
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .text_size(px(12.0))
                        .text_color(p.alias_label_secondary)
                        .child(icon("chevron-down-outline").size(12.0))
                        .child(copy.t(if transient.guide_open {
                            "installGuideHide"
                        } else {
                            "installGuideToggle"
                        })),
                    Gesture::ToggleGuide,
                    dispatch,
                    cx,
                ))
                .child(clickable(
                    "install-registry-toggle",
                    div()
                        .flex()
                        .items_center()
                        .gap(px(4.0))
                        .text_size(px(12.0))
                        .text_color(p.alias_label_secondary)
                        .child(copy.t("registryToggle"))
                        .child(div().text_color(p.alias_label_tertiary).child(chosen_title))
                        .child(icon("chevron-down-outline").size(12.0)),
                    Gesture::Act(Action::ToggleRegistry),
                    dispatch,
                    cx,
                )),
        );
        // The install guide.
        if transient.guide_open {
            let mut list = div().flex().flex_col().gap(px(8.0));
            for (key, title_key, example_key, hint_key) in GUIDE_EXAMPLES {
                let example = copy.t(example_key);
                let fill = button(
                    ElementId::Name(SharedString::from(format!("guide-fill-{key}"))),
                    copy.t("installGuideFill"),
                    ButtonStyle::Outline,
                    checking,
                    Gesture::EditSpec(example.clone()),
                    dispatch,
                    cx,
                );
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.0))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_size(px(13.0))
                                        .font_weight(medium())
                                        .child(copy.t(title_key)),
                                )
                                .child(
                                    div()
                                        .text_size(px(12.0))
                                        .text_color(p.alias_label_tertiary)
                                        .child(copy.t(hint_key)),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.0))
                                        .text_size(px(12.0))
                                        .child(
                                            div()
                                                .text_color(p.alias_label_tertiary)
                                                .child(copy.t("installGuideExampleLabel")),
                                        )
                                        .child(div().font_family("monospace").child(example)),
                                ),
                        )
                        .child(fill),
                );
            }
            body = body.child(list);
        }
        // The registry options, unfolded in place (the oracle portals them;
        // the GPUI overlay system positions panels at integration).
        if install.registry_open && phase == InstallPhase::Idle {
            let mut panel = div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .rounded(px(radius::MD))
                .border(px(0.5))
                .border_color(p.alias_border_l2)
                .bg(p.alias_bg_overlay)
                .p(px(8.0));
            for registry in offered_registries(install.registries.as_ref()) {
                let checked = matches!(
                    &install.registry,
                    RegistryChoice::Offered(current) if *current == registry
                );
                let label = {
                    let (name, host) = super::super::u153b::presentation::registry_text(
                        registry.as_deref(),
                        resolved,
                        &t,
                    );
                    if name == host {
                        name
                    } else {
                        format!("{name} {host}")
                    }
                };
                panel = panel.child(clickable(
                    ElementId::Name(SharedString::from(format!(
                        "registry-{}",
                        registry.clone().unwrap_or_default()
                    ))),
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(8.0))
                        .py(px(6.0))
                        .rounded(px(radius::SM))
                        .text_size(px(13.0))
                        .when(checked, |el| el.bg(p.alias_bg_layer_2))
                        .child(if checked { "●" } else { "○" })
                        .child(label),
                    Gesture::ChooseRegistry(RegistryChoice::Offered(registry.clone())),
                    dispatch,
                    cx,
                ));
            }
            let custom_checked = matches!(install.registry, RegistryChoice::Custom(_));
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .px(px(8.0))
                    .py(px(6.0))
                    .child(clickable(
                        "registry-custom-pick",
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.0))
                            .text_size(px(13.0))
                            .child(if custom_checked { "●" } else { "○" })
                            .child(copy.t("registryCustom")),
                        Gesture::ChooseRegistry(RegistryChoice::Custom(
                            transient.custom_registry.clone(),
                        )),
                        dispatch,
                        cx,
                    ))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(p.alias_label_tertiary)
                            .child(copy.t("registryCustomHint")),
                    ),
            );
            if install.registry_error {
                panel = panel.child(error_sentence(copy.t("registryCustomInvalid"), cx));
            }
            body = body.child(panel);
        }
        // Footer: the safety note, then the wide primary action.
        let footer = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(6.0))
                    .text_size(px(12.0))
                    .text_color(p.alias_label_tertiary)
                    .child(icon("warning-outline").size(14.0))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(copy.t("installGuideSafety"))
                            .child(copy.t("installUpgradeNotice")),
                    ),
            )
            .child(button(
                "install-run",
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .when(checking, |el| {
                        el.child(state_dot(super::logic::DotState::Ongoing, 10.0, cx))
                    })
                    .child(copy.t(if checking {
                        "installChecking"
                    } else {
                        "installRun"
                    })),
                ButtonStyle::Primary,
                checking || empty,
                Gesture::Act(Action::RunInstall),
                dispatch,
                cx,
            ))
            .into_any_element();
        return Some(modal_panel(
            "install-dialog",
            copy.t("installTitle"),
            if install.mirror_recovery {
                None
            } else {
                Some(copy.t("installDescription").into())
            },
            body,
            Some(footer),
            Gesture::Act(Action::CloseInstall),
            dispatch,
            cx,
        ));
    }

    // The wizard screens past the spec.
    let heading =
        if phase == InstallPhase::Done && install.subject.as_ref().is_some_and(|s| s.bundled) {
            copy.t("installBundledTitle")
        } else {
            screen_title_key(phase).map_or_else(|| copy.t("installTitle"), |key| copy.t(key))
        };
    let pending = phase.pending();
    let settled_details = matches!(
        phase,
        InstallPhase::Failed | InstallPhase::Done | InstallPhase::Unknown
    );
    let cancellable = matches!(
        phase,
        InstallPhase::Starting | InstallPhase::Running | InstallPhase::Unconfirmed
    );
    let failure = install.failure.as_ref();
    let uncertainty_text = failure.and_then(|f| f.uncertainty).map(|uncertainty| {
        let key = match uncertainty {
            super::super::u153b::state::Uncertainty::Result => "installResultUnconfirmed",
            super::super::u153b::state::Uncertainty::Cancellation => {
                if phase == InstallPhase::Applying {
                    "installApplyingCancellationError"
                } else {
                    "installCancelUnconfirmed"
                }
            }
            super::super::u153b::state::Uncertainty::Acceptance => "installAwaitingAcceptance",
        };
        copy.text(
            key,
            &[("reason", failure.map(|f| f.reason.as_str()).unwrap_or(""))],
        )
    });
    let pending_builds: &[String] = if phase == InstallPhase::Failed {
        failure.map_or(&[], |f| f.pending_builds.as_slice())
    } else {
        &[]
    };
    let approvable = !pending_builds.is_empty();
    let asked = install.attempts.as_ref().filter(|a| a.registries.len() > 1);
    let resolved = install
        .registries
        .as_ref()
        .and_then(|r| r.resolved.as_deref());
    let t = copy.as_translate();
    let attempt_line = if pending {
        asked.and_then(|asked| {
            let current = asked.registries.last()?;
            let previous = asked
                .registries
                .get(asked.registries.len().checked_sub(2)?)?;
            Some(
                copy.text(
                    "installAttempt",
                    &[
                        (
                            "previous",
                            &super::super::u153b::presentation::registry_text(
                                previous.as_deref(),
                                resolved,
                                &t,
                            )
                            .0,
                        ),
                        (
                            "registry",
                            &super::super::u153b::presentation::registry_text(
                                current.as_deref(),
                                resolved,
                                &t,
                            )
                            .0,
                        ),
                        ("index", &asked.registries.len().to_string()),
                        ("total", &asked.total.to_string()),
                    ],
                ),
            )
        })
    } else {
        None
    };
    let changeable = phase == InstallPhase::Failed
        && !approvable
        && failure.and_then(|f| f.failed_at)
            == Some(super::super::u153b::protocol::FailureSite::Registry)
        && install.confirmed.is_none();

    let mut body = div().flex().flex_col().gap(px(16.0));
    // Hero: status glyph, heading, state lines.
    let mut hero = div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.0))
        .child(if pending {
            state_dot(super::logic::DotState::Ongoing, 28.0, cx).into_any_element()
        } else if phase == InstallPhase::Done {
            icon("check-circle-fill")
                .size(28.0)
                .color(p.alias_state_success_primary)
                .into_any_element()
        } else {
            icon("warning-outline")
                .size(28.0)
                .color(p.alias_state_error_primary)
                .into_any_element()
        })
        .child(
            div()
                .text_size(px(15.0))
                .font_weight(medium())
                .child(heading.clone()),
        );
    if phase == InstallPhase::Done && install.subject.as_ref().is_some_and(|s| s.bundled) {
        hero = hero.child(text_block(
            copy.t("installBundledDescription"),
            13.0,
            p.alias_label_tertiary,
        ));
    }
    if phase == InstallPhase::Failed {
        hero = hero.child(text_block(
            failure_text(install.failure.as_ref(), &t, Some(install)),
            13.0,
            p.alias_label_tertiary,
        ));
        if let Some(failure) = failure
            && failure.stage == Some(super::super::u153b::protocol::Stage::Enable)
            && failure.enabled == Some(true)
            && (failure.code.is_some() || !failure.reason.is_empty())
        {
            hero = hero.child(text_block(
                copy.t("installFailedEnabling"),
                13.0,
                p.alias_label_tertiary,
            ));
        }
    }
    if let Some(line) = attempt_line {
        hero = hero.child(text_block(line, 13.0, p.alias_label_tertiary));
    }
    if let Some(text) = uncertainty_text {
        hero = hero.child(error_sentence(text, cx));
    }
    if phase == InstallPhase::Unknown {
        hero = hero.child(text_block(
            copy.t("installUnknownDescription"),
            13.0,
            p.alias_label_tertiary,
        ));
    }
    body = body.child(hero);

    // The subject card; a done install names the installed version.
    if let Some(subject) = &install.subject {
        let mut subject = subject.clone();
        if phase == InstallPhase::Done
            && let Some(version) = &install.installed_version
        {
            subject.accepted.version = Some(version.clone());
        }
        let lines = subject_card_lines(&subject, install.confirmed.as_ref(), &t);
        body = body.child(subject_block(&lines, copy, cx));
    }

    // Script approval in place of plain retry.
    if approvable {
        let mut approval = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(medium())
                    .child(copy.t("installApprovalTitle")),
            )
            .child(text_block(
                copy.t("installApprovalDescription"),
                13.0,
                p.alias_label_secondary,
            ));
        let mut list = div().flex().flex_col().gap(px(2.0));
        for name in pending_builds {
            list = list.child(mono_line(name, cx));
        }
        approval = approval
            .child(list)
            .child(text_block(
                copy.t("installApprovalConsequence"),
                13.0,
                p.alias_label_secondary,
            ))
            .child(text_block(
                copy.t("installApprovalCaution"),
                13.0,
                p.alias_state_warn_primary,
            ))
            .child(button(
                "install-approve",
                copy.t("installApproveAndRetry"),
                ButtonStyle::Primary,
                false,
                Gesture::Act(Action::ApproveBuildsAndRetry),
                dispatch,
                cx,
            ));
        body = body.child(approval);
    }

    if phase == InstallPhase::Done && install.installed.is_none() {
        body = body.child(text_block(
            copy.t("installDoneNothing"),
            13.0,
            p.alias_label_secondary,
        ));
    }
    if phase == InstallPhase::Done && install.restart_required {
        body = body.child(text_block(
            restart_text("installDoneRestart", install.restart_reason, &t),
            13.0,
            p.alias_state_warn_primary,
        ));
    }
    if phase == InstallPhase::Done
        && let Some(subject) = &install.subject
        && subject.accepted.kind == super::super::u153b::protocol::SpecKind::Registry
        && let (Some(name), Some(version)) = (&subject.accepted.name, &subject.accepted.version)
        && let Some(installed) = &install.installed_version
        && installed != version
        && install.attempts.as_ref().map_or(1, |a| a.registries.len()) == 1
    {
        body = body.child(text_block(
            copy.text(
                "installDoneOtherVersion",
                &[
                    ("installed", installed.as_str()),
                    ("version", version.as_str()),
                    ("exact", &format!("{name}@{version}")),
                ],
            ),
            13.0,
            p.alias_state_warn_primary,
        ));
    }
    if phase == InstallPhase::Done && !install.approved_builds.is_empty() {
        body = body.child(text_block(
            copy.text(
                "installDoneApproved",
                &[("names", &install.approved_builds.join(", "))],
            ),
            13.0,
            p.alias_label_secondary,
        ));
    }

    // Footer actions: details toggle, reconcile, cancel, retry.
    let mut foot = div().flex().items_center().gap(px(8.0));
    if !install.subject.as_ref().is_some_and(|s| s.bundled) {
        foot = foot.child(clickable(
            "install-details-toggle",
            div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .text_size(px(12.0))
                .text_color(p.alias_label_secondary)
                .child(copy.t(if install.details_open {
                    "installDetailsHide"
                } else {
                    "installDetailsShow"
                }))
                .child(icon("chevron-down-outline").size(12.0)),
            Gesture::Act(Action::ToggleInstallDetails),
            dispatch,
            cx,
        ));
    }
    foot = foot.child(div().flex_1());
    if failure.and_then(|f| f.uncertainty) == Some(super::super::u153b::state::Uncertainty::Result)
    {
        foot = foot.child(button(
            "install-reconcile",
            copy.t("installReconcile"),
            ButtonStyle::Outline,
            false,
            Gesture::Act(Action::ReconcileInstall),
            dispatch,
            cx,
        ));
    }
    if pending {
        foot = foot.child(button(
            "install-cancel",
            copy.t(if phase == InstallPhase::Cancelling {
                "installCancelling"
            } else {
                "installCancel"
            }),
            ButtonStyle::Outline,
            !cancellable,
            Gesture::Act(Action::CancelInstall),
            dispatch,
            cx,
        ));
    }
    if phase == InstallPhase::Failed && !approvable {
        if changeable {
            foot = foot.child(button(
                "install-change-registry",
                copy.t("installChangeRegistry"),
                ButtonStyle::Outline,
                false,
                Gesture::Act(Action::ChangeRegistry),
                dispatch,
                cx,
            ));
        }
        foot = foot.child(button(
            "install-retry",
            copy.t("installRetry"),
            ButtonStyle::Primary,
            false,
            Gesture::Act(Action::RunInstall),
            dispatch,
            cx,
        ));
    }
    body = body.child(foot);

    // Folded pnpm output.
    if install.details_open {
        let mut details = div().flex().flex_col().gap(px(8.0));
        if let Some(first) = install.runs.first() {
            details = details.child(text_block(
                copy.text("installLocation", &[("dir", &first.cwd)]),
                12.0,
                p.alias_label_tertiary,
            ));
        } else if settled_details {
            details = details.child(text_block(
                copy.t("installDetailsNoOutput"),
                12.0,
                p.alias_label_tertiary,
            ));
        }
        for (index, run) in install.runs.iter().enumerate() {
            let mut run_el = div().flex().flex_col().gap(px(4.0));
            if let Some(registry) = asked.and_then(|a| a.registries.get(index)) {
                run_el = run_el.child(text_block(
                    copy.text(
                        "installAttemptBadge",
                        &[
                            ("index", &(index + 1).to_string()),
                            (
                                "registry",
                                &super::super::u153b::presentation::registry_text(
                                    registry.as_deref(),
                                    resolved,
                                    &t,
                                )
                                .0,
                            ),
                        ],
                    ),
                    12.0,
                    p.alias_label_tertiary,
                ));
            }
            // The terminal: command, then output lines folded in the middle
            // past INSTALL_TERMINAL_LINES.
            let mut terminal = div()
                .flex()
                .flex_col()
                .rounded(px(radius::MD))
                .border(px(0.5))
                .border_color(p.alias_border_l3)
                .bg(p.alias_bg_layer_2)
                .px(px(10.0))
                .py(px(8.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_family("monospace")
                        .text_color(p.alias_label_secondary)
                        .child(SharedString::from(run.command.clone())),
                );
            let lines: Vec<&str> = run.output.lines().collect();
            let shown: Vec<&str> = if lines.len() > INSTALL_TERMINAL_LINES {
                let half = INSTALL_TERMINAL_LINES / 2;
                lines[..half]
                    .iter()
                    .chain(lines[lines.len() - half..].iter())
                    .copied()
                    .collect()
            } else {
                lines.clone()
            };
            for line in shown {
                terminal = terminal.child(
                    div()
                        .text_size(px(11.0))
                        .font_family("monospace")
                        .text_color(p.alias_label_tertiary)
                        .child(SharedString::from(line.to_owned())),
                );
            }
            if lines.len() > INSTALL_TERMINAL_LINES {
                terminal = terminal.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(p.alias_label_tertiary)
                        .child(copy.text(
                            "terminalExpand",
                            &[("n", &(lines.len() - INSTALL_TERMINAL_LINES).to_string())],
                        )),
                );
            }
            if lines.is_empty() {
                terminal = terminal.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(p.alias_label_tertiary)
                        .child(copy.t("terminalNoOutput")),
                );
            }
            run_el = run_el.child(terminal);
            details = details.child(run_el);
        }
        if let Some(path) = &install.log_path {
            details = details.child(text_block(
                copy.text("installLogPath", &[("path", path)]),
                12.0,
                p.alias_label_tertiary,
            ));
        }
        body = body.child(details);
    }

    // Done screen's final action.
    if phase == InstallPhase::Done {
        let enable_now = install.installed.is_some()
            && install.subject.as_ref().and_then(|s| s.selection).is_none();
        body = body.child(button(
            "install-finish",
            copy.t(if enable_now {
                "installEnableNow"
            } else {
                "installClose"
            }),
            ButtonStyle::Primary,
            enable_now && install.enabling,
            if enable_now {
                Gesture::Act(Action::EnableInstalled)
            } else {
                Gesture::Act(Action::CloseInstall)
            },
            dispatch,
            cx,
        ));
    }

    Some(modal_panel(
        "install-dialog",
        heading,
        None,
        body,
        None,
        Gesture::Act(Action::CloseInstall),
        dispatch,
        cx,
    ))
}

/// The confirmation an uninstall waits on (`ConfirmDialog`).
fn confirm_dialog(name: &str, copy: &PageCopy, dispatch: &Dispatch, cx: &App) -> AnyElement {
    let footer = dialog_footer(vec![
        button(
            "confirm-cancel",
            copy.t("cancel"),
            ButtonStyle::Outline,
            false,
            Gesture::Act(Action::CancelConfirm),
            dispatch,
            cx,
        ),
        button(
            "confirm-uninstall",
            copy.t("confirmUninstall"),
            ButtonStyle::Primary,
            false,
            Gesture::Act(Action::Confirm),
            dispatch,
            cx,
        ),
    ]);
    modal_panel(
        "confirm-dialog",
        copy.text("confirmUninstallTitle", &[("name", name)]),
        Some(copy.t("confirmUninstallDescription").into()),
        div(),
        Some(footer),
        Gesture::Act(Action::CancelConfirm),
        dispatch,
        cx,
    )
}

// ---------------------------------------------------------------------------
// Page root
// ---------------------------------------------------------------------------

use super::convert::{convert_check, convert_update};
use super::copy::VersionsCopy;

/// First-read placeholders share the core configuration group's card and
/// text-line layout (`ListSkeleton`).
fn list_skeleton(copy: &PageCopy, cx: &App) -> Div {
    let p = cx.theme().palette;
    let bar = |width: f32| {
        div()
            .h(px(10.0))
            .w(px(width))
            .rounded_full()
            .bg(p.alias_bg_layer_2)
            .into_any_element()
    };
    let mut cards = div().flex().flex_col().gap(px(8.0));
    for _ in 0..4 {
        cards = cards.child(
            div()
                .flex()
                .items_center()
                .gap(px(12.0))
                .px(px(16.0))
                .py(px(12.0))
                .rounded(px(radius::LG))
                .border(px(0.5))
                .border_color(p.alias_border_l3)
                .child(
                    div()
                        .size(px(48.0))
                        .rounded(px(radius::LG))
                        .bg(p.alias_bg_layer_2),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.0))
                        .flex_1()
                        .child(bar(160.0))
                        .child(bar(280.0)),
                ),
        );
    }
    div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .child(bar(120.0))
                .child(div().invisible().child(copy.t("loading"))),
        )
        .child(cards)
}

/// One group's heading row with its optional More action.
fn group(
    id: &'static str,
    heading: String,
    cards: Vec<AnyElement>,
    more: Option<Gesture>,
    copy: &PageCopy,
    dispatch: &Dispatch,
    cx: &App,
) -> Option<Div> {
    if cards.is_empty() && more.is_none() {
        return None;
    }
    let p = cx.theme().palette;
    let mut head = div().flex().items_center().child(
        div()
            .flex_1()
            .text_size(px(14.0))
            .line_height(px(20.0))
            .font_weight(medium())
            .text_color(p.alias_label_primary)
            .child(heading.clone()),
    );
    if let Some(open) = more {
        head = head.child(button(
            ElementId::Name(SharedString::from(format!("group-more-{id}"))),
            div()
                .flex()
                .items_center()
                .gap(px(2.0))
                .child(copy.t("moreAction"))
                .child(icon("chevron-right-outline").size(14.0)),
            ButtonStyle::Ghost,
            false,
            open,
            dispatch,
            cx,
        ));
    }
    let mut section = div().flex().flex_col().gap(px(8.0)).child(head);
    if !cards.is_empty() {
        section = section.child(div().flex().flex_col().gap(px(8.0)).children(cards));
    }
    Some(section)
}

/// The failure line trailing the groups a failed package read left
/// incomplete: first-load failures and refresh failures over stale data.
fn failure_block(copy: &PageCopy, refresh_failed: bool, dispatch: &Dispatch, cx: &App) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .flex_1()
                .items_center()
                .gap(px(6.0))
                .child(state_dot(super::logic::DotState::Error, 10.0, cx))
                .child(text_block(
                    copy.t(if refresh_failed {
                        "refreshError"
                    } else {
                        "error"
                    }),
                    13.0,
                    cx.theme().palette.alias_state_error_primary,
                )),
        )
        .child(button(
            "failure-retry",
            copy.t("retry"),
            ButtonStyle::Outline,
            false,
            Gesture::Act(Action::Refresh),
            dispatch,
            cx,
        ))
}

/// Render the plugin manager: the official plugins and installed bundles,
/// their pages, the install dialog, and the confirmation.
///
/// The derivation mirrors the oracle's `PluginManagerPage` body line by
/// line; the install spec field, update dialog, version section, and detail
/// document are pre-composed inputs because they own cross-unit state.
pub fn render_page(input: &PageInput, cx: &App) -> Div {
    let p = cx.theme().palette;
    let copy = input.copy;
    let state = input.state;
    let dispatch = input.dispatch;
    let language = copy.language.as_str();
    let _ = language;

    let t = copy.as_translate();
    let listed = listed_packages(&state.packages);
    let partition = partition_listed(&listed);
    let loaded = matches!(state.status, Status::Ready | Status::Error);
    let refreshing = state.refresh_status == super::super::u153b::state::RefreshStatus::Refreshing;

    let navigation = input.view;
    let tab_is_installed =
        navigation.tab == INSTALLED_TAB || !input.tabs.iter().any(|item| item.id == navigation.tab);
    let on_installed = tab_is_installed;

    let open_pkg = match &navigation.view {
        View::Package { name, .. } | View::Row { name, .. } => {
            listed.iter().find(|pkg| pkg.name == *name).copied()
        }
        _ => None,
    };
    let open_item = match &navigation.view {
        View::Item { id } => input.ledger.items.iter().find(|item| item.id == *id),
        _ => None,
    };
    let open_row = match (&navigation.view, open_pkg) {
        (View::Row { row_id, .. }, Some(pkg)) => {
            pkg.rows.iter().find(|row| row.declared.row_id == *row_id)
        }
        _ => None,
    };
    let shows_cards = !on_installed || (open_pkg.is_none() && open_item.is_none());
    let detail_from_more = match &navigation.view {
        View::Package { name, origin } | View::Row { name, origin, .. } => {
            origin.from_more
                || (open_pkg.is_some()
                    && dsh_util_official_bundles::units::u072b::MORE_BUNDLES
                        .contains(&name.as_str())
                    && !partition.extensions.iter().any(|pkg| &pkg.name == name))
        }
        _ => false,
    };
    let shows_more_list =
        on_installed && shows_cards && (navigation.view == View::More || detail_from_more);
    let shows_main_list = shows_cards && !shows_more_list;
    let installed_cards = on_installed && shows_cards;

    let notice_line = state.notice.as_ref().and_then(|notice| {
        if matches!(
            notice.kind,
            super::super::u153b::state::NoticeKind::RefreshFailed
        ) {
            None
        } else {
            Some(notice_text(notice, &t))
        }
    });

    let mut root = div()
        .size_full()
        .flex()
        .flex_col()
        .bg(p.alias_bg_base)
        .overflow_hidden();

    // The More list header replaces the main page bar.
    if shows_more_list {
        root = root.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(16.0))
                .py(px(12.0))
                .border_b(px(0.5))
                .border_color(p.alias_border_l3)
                .child(button(
                    "more-back",
                    icon("chevron-left-outline").size(20.0),
                    ButtonStyle::Ghost,
                    false,
                    Gesture::SetView(View::List),
                    dispatch,
                    cx,
                ))
                .child(
                    div()
                        .text_size(px(16.0))
                        .font_weight(medium())
                        .child(copy.t("moreTitle")),
                ),
        );
    }

    let mut body = div()
        .id("plugins-body")
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .overflow_y_scroll();

    // The main list chrome: title, intro, toolbar, tabs.
    if shows_main_list {
        let updates = updates_note(
            &partition
                .mine
                .iter()
                .collect::<Vec<_>>()
                .iter()
                .map(|pkg| *pkg)
                .collect::<Vec<_>>(),
            &state.versions,
            &t,
        );
        let mut toolbar = div().flex().items_center().gap(px(8.0));
        if let Some((text, tone)) = updates {
            toolbar = toolbar.child(
                div()
                    .text_size(px(12.0))
                    .text_color(match tone {
                        Some(NoteTone::Info) => p.alias_state_business_primary,
                        Some(NoteTone::Error) => p.alias_state_error_primary,
                        None => p.alias_label_tertiary,
                    })
                    .child(text),
            );
        }
        toolbar = toolbar.child(button(
            "toolbar-refresh",
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(if refreshing {
                    state_dot(super::logic::DotState::Ongoing, 13.0, cx).into_any_element()
                } else {
                    icon("refresh-outline").size(13.0).into_any_element()
                })
                .child(copy.t("refresh")),
            ButtonStyle::Outline,
            !loaded || refreshing,
            Gesture::Act(Action::Refresh),
            dispatch,
            cx,
        ));
        if state.install.request_id.is_none() {
            toolbar = toolbar.child(button(
                "toolbar-add",
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(icon("plus-outline").size(13.0))
                    .child(copy.t("addPlugin")),
                ButtonStyle::Primary,
                !loaded,
                Gesture::Act(Action::OpenInstall),
                dispatch,
                cx,
            ));
        } else {
            toolbar = toolbar.child(button(
                "toolbar-install-task",
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(icon("plus-outline").size(13.0))
                    .child(copy.t("installViewTask")),
                ButtonStyle::Primary,
                !loaded,
                Gesture::Act(Action::OpenInstall),
                dispatch,
                cx,
            ));
        }
        let mut header = div()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .px(px(16.0))
            .py(px(12.0))
            .border_b(px(0.5))
            .border_color(p.alias_border_l3)
            .child(
                div()
                    .flex()
                    .items_start()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(20.0))
                                    .line_height(px(28.0))
                                    .font_weight(medium())
                                    .child(copy.t("title")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.0))
                                    .text_size(px(13.0))
                                    .text_color(p.alias_label_tertiary)
                                    .child(copy.t("intro"))
                                    .child(icon("info-outline").size(11.0)),
                            ),
                    )
                    .child(toolbar),
            );
        // Contributed tabs beside the page's own Installed tab.
        if !input.tabs.is_empty() {
            let mut tabs_row = div().flex().items_center().gap(px(4.0));
            let active = if tab_is_installed {
                INSTALLED_TAB.to_owned()
            } else {
                navigation.tab.clone()
            };
            let mut entries = vec![(INSTALLED_TAB.to_owned(), copy.t("installedTab"))];
            for item in input.tabs {
                entries.push((item.id.clone(), item.label.clone()));
            }
            for (id, label) in entries {
                let selected = id == active;
                tabs_row = tabs_row.child(clickable(
                    ElementId::Name(SharedString::from(format!("tab-{id}"))),
                    div()
                        .px(px(10.0))
                        .h(px(26.0))
                        .flex()
                        .items_center()
                        .rounded(px(radius::SM))
                        .text_size(px(12.0))
                        .when(selected, |el| {
                            el.bg(p.alias_bg_layer_2).text_color(p.alias_label_primary)
                        })
                        .when(!selected, |el| el.text_color(p.alias_label_tertiary))
                        .child(label),
                    Gesture::SetTab(id),
                    dispatch,
                    cx,
                ));
            }
            header = header.child(tabs_row);
        }
        body = body.child(header);
    }

    // A contributed tab's panel replaces the installed content.
    if !on_installed {
        body = body.child(
            div()
                .flex()
                .flex_col()
                .children(input.slots.tab_panel(&navigation.tab)),
        );
    }

    let mut content = div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .px(px(16.0))
        .py(px(12.0));

    // Loading and unavailable states of the installed panel.
    if installed_cards && !loaded {
        if state.status == Status::Loading {
            content = content.child(list_skeleton(copy, cx));
        }
        if state.status == Status::Unavailable {
            content = content.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .child(state_dot(super::logic::DotState::Idle, 10.0, cx))
                    .child(text_block(
                        copy.t("unavailable"),
                        13.0,
                        p.alias_label_secondary,
                    )),
            );
        }
    }

    // Row detail, package detail, item detail.
    if on_installed
        && loaded
        && let (Some(pkg), Some(row)) = (open_pkg, open_row)
    {
        let key = row_config_key(&pkg.name, &row.declared.row_id);
        let configured = input.ledger.rows.contains(&key);
        let sections: Vec<SettingsSectionItem> = if configured {
            Vec::new()
        } else {
            input
                .ledger
                .sections
                .iter()
                .filter(|section| {
                    section.module.as_deref() == Some(row.declared.module_name.as_str())
                })
                .cloned()
                .collect()
        };
        content = content.child(row_detail(
            pkg,
            row,
            &sections,
            copy,
            input.slots,
            dispatch,
            cx,
        ));
    } else if on_installed
        && loaded
        && open_row.is_none()
        && let Some(pkg) = open_pkg
    {
        let check = state.versions.get(&pkg.name);
        let newer = version_update(check);
        // The shared Versions section composes when the bundle updates
        // through a registry, as the oracle's VersionSection does.
        let versions_section =
            if pkg.update == Some(super::super::u153b::protocol::UpdateKind::Registry) {
                check.map(|check| {
                    let disclosure = super::super::u153c::versions::Disclosure {
                        open: input.transient.versions_open,
                        prereleases: input.transient.versions_prereleases,
                    };
                    let converted = convert_check(check);
                    let versions_copy = VersionsCopy { copy };
                    let pkg_name = pkg.name.clone();
                    let outer = dispatch.clone();
                    let version_dispatch: super::super::u153c::versions::Dispatch =
                        Rc::new(move |action, window, cx| {
                            let gesture = match action {
                                super::super::u153c::versions::Action::Toggle => {
                                    Gesture::ToggleVersionsDisclosure
                                }
                                super::super::u153c::versions::Action::TogglePrereleases => {
                                    Gesture::ToggleVersionsPrereleases
                                }
                                super::super::u153c::versions::Action::Recheck => {
                                    Gesture::Act(Action::CheckVersions(pkg_name.clone()))
                                }
                                super::super::u153c::versions::Action::Update(version) => {
                                    Gesture::Act(Action::OpenUpdate {
                                        package: pkg_name.clone(),
                                        version,
                                    })
                                }
                                super::super::u153c::versions::Action::Run
                                | super::super::u153c::versions::Action::Close
                                | super::super::u153c::versions::Action::ToggleOutput => return,
                            };
                            outer(gesture, window, cx);
                        });
                    super::super::u153c::versions::render_section(
                        &converted,
                        &disclosure,
                        state.bundle_busy(&pkg.name),
                        &versions_copy,
                        &version_dispatch,
                        cx,
                    )
                    .into_any_element()
                })
            } else {
                None
            };
        // Back leads to the More list when the detail opened from it and
        // no contributed tab claims the return (`backToMore`).
        let return_tab = match &navigation.view {
            View::Package { origin, .. } | View::Row { origin, .. } => origin.return_tab.clone(),
            _ => None,
        };
        let back_to_more = pkg.official && detail_from_more && return_tab.is_none();
        let detail = package_detail(
            pkg,
            &input.transient.row_filter,
            copy,
            input.ledger,
            state.bundle_busy(&pkg.name),
            &state.busy,
            back_to_more,
            newer,
            None,
            versions_section,
            input.slots,
            dispatch,
            cx,
        );
        // Ensure a version check starts for registry packages, as the
        // oracle's onEnsureVersions does when the section mounts; the
        // integrator dispatches it once per open package.
        content = content.child(detail);
    } else if on_installed
        && loaded
        && let Some(item) = open_item
    {
        content = content.child(item_detail(item, copy, input.slots, dispatch, cx));
    }

    // The cards: empty state or the groups.
    if loaded && installed_cards {
        if input.ledger.items.is_empty()
            && partition.extensions.is_empty()
            && partition.mine.is_empty()
            && state.status != Status::Error
        {
            content = content.child(text_block(copy.t("empty"), 13.0, p.alias_label_tertiary));
        } else if shows_more_list {
            let cards = partition
                .more
                .iter()
                .map(|pkg| {
                    package_card(
                        pkg,
                        copy,
                        state.bundle_busy(&pkg.name),
                        state.highlight.as_deref() == Some(pkg.name.as_str()),
                        version_update(state.versions.get(&pkg.name)),
                        dispatch,
                        cx,
                    )
                })
                .collect();
            if let Some(section) = group("more", String::new(), cards, None, copy, dispatch, cx) {
                content = content.child(section);
            }
        } else {
            let item_cards = input
                .ledger
                .items
                .iter()
                .map(|item| item_card(item, copy, input.slots, dispatch, cx))
                .collect();
            if let Some(section) = group(
                "basic",
                copy.t("basicTitle"),
                item_cards,
                None,
                copy,
                dispatch,
                cx,
            ) {
                content = content.child(section);
            }
            let extension_cards = partition
                .extensions
                .iter()
                .map(|pkg| {
                    package_card(
                        pkg,
                        copy,
                        state.bundle_busy(&pkg.name),
                        state.highlight.as_deref() == Some(pkg.name.as_str()),
                        version_update(state.versions.get(&pkg.name)),
                        dispatch,
                        cx,
                    )
                })
                .collect();
            let more_gesture = if partition.more.is_empty() {
                None
            } else {
                Some(Gesture::SetView(View::More))
            };
            if let Some(section) = group(
                "extensions",
                copy.t("extensionsTitle"),
                extension_cards,
                more_gesture,
                copy,
                dispatch,
                cx,
            ) {
                content = content.child(section);
            }
            let bundle_cards = partition
                .mine
                .iter()
                .map(|pkg| {
                    package_card(
                        pkg,
                        copy,
                        state.bundle_busy(&pkg.name),
                        state.highlight.as_deref() == Some(pkg.name.as_str()),
                        version_update(state.versions.get(&pkg.name)),
                        dispatch,
                        cx,
                    )
                })
                .collect();
            if let Some(section) = group(
                "bundles",
                copy.t("bundlesTitle"),
                bundle_cards,
                None,
                copy,
                dispatch,
                cx,
            ) {
                content = content.child(section);
            }
            // A failed package read trails the groups it left incomplete.
            if state.status == Status::Error && !refreshing {
                content = content.child(failure_block(
                    copy,
                    state.refresh_status == super::super::u153b::state::RefreshStatus::Failed,
                    dispatch,
                    cx,
                ));
            }
        }
    }

    // The standalone failure when nothing else shows.
    if !shows_cards && state.status == Status::Error && !refreshing {
        content = content.child(failure_block(
            copy,
            state.refresh_status == super::super::u153b::state::RefreshStatus::Failed,
            dispatch,
            cx,
        ));
    }

    // The activation slot of a bundle an install just enabled.
    if on_installed
        && let Some(name) = &input.transient.activation
        && !state.install.open
    {
        for el in input.slots.activation(name) {
            content = content.child(el);
        }
    }

    body = body.child(content);
    root = root.child(body);

    // The notice toast, bottom-right, holding long enough to read.
    if let Some(line) = notice_line
        && let Some(notice) = &state.notice
    {
        let hold = toast_hold_ms(&line);
        let _ = hold; // the toast lifetime binds at integration through DismissNotice
        let seq = notice.seq;
        let _ = seq;
        root = root.child(
            div()
                .absolute()
                .bottom(px(16.0))
                .right(px(16.0))
                .flex()
                .items_center()
                .gap(px(8.0))
                .rounded(px(radius::MD))
                .bg(p.alias_bg_layer_3)
                .border(px(0.5))
                .border_color(p.alias_border_l2)
                .shadow_lg()
                .px(px(12.0))
                .py(px(8.0))
                .child(icon("warning-outline").size(14.0))
                .child(text_block(line, 13.0, p.alias_label_primary)),
        );
    }

    root
}

/// The dialogs layered over the page: install wizard, uninstall
/// confirmation, and the update dialog the integrator pre-composes from
/// [`convert_update`].
pub fn render_dialogs(
    input: &PageInput,
    spec_field: Option<AnyElement>,
    cx: &App,
) -> Vec<AnyElement> {
    let mut layers = Vec::new();
    let copy = input.copy;
    let dispatch = input.dispatch;
    if let Some(dialog) = install_dialog(
        &input.state.install,
        input.transient,
        copy,
        spec_field,
        dispatch,
        cx,
    ) {
        layers.push(dialog);
    }
    if let Some(name) = &input.state.confirm {
        let title = input
            .state
            .packages
            .iter()
            .find(|pkg| &pkg.name == name)
            .map(|pkg| {
                package_text(pkg, |text| resolve_text(text, &copy.language))
                    .0
                    .title
            })
            .unwrap_or_else(|| name.clone());
        layers.push(confirm_dialog(&title, copy, dispatch, cx));
    }
    // The update dialog composes through the shared presentation when an
    // update is open.
    if let Some(update) = &input.state.update {
        let converted = convert_update(update);
        let versions_copy = VersionsCopy { copy };
        let title = input
            .state
            .packages
            .iter()
            .find(|pkg| pkg.name == update.package)
            .map(|pkg| {
                package_text(pkg, |text| resolve_text(text, &copy.language))
                    .0
                    .title
            })
            .unwrap_or_else(|| update.package.clone());
        let outer = dispatch.clone();
        let update_dispatch: super::super::u153c::versions::Dispatch =
            Rc::new(move |action, window, cx| {
                let gesture = match action {
                    super::super::u153c::versions::Action::Run => Gesture::Act(Action::RunUpdate),
                    super::super::u153c::versions::Action::Close => {
                        Gesture::Act(Action::CloseUpdate)
                    }
                    super::super::u153c::versions::Action::ToggleOutput => {
                        Gesture::Act(Action::ToggleUpdateOutput)
                    }
                    _ => return,
                };
                outer(gesture, window, cx);
            });
        let dialog = super::super::u153c::versions::render_dialog(
            &converted,
            &title,
            &versions_copy,
            &update_dispatch,
            cx,
        );
        layers.push(modal_panel(
            "update-dialog",
            dialog.title,
            None,
            dialog.body,
            Some(dialog.footer.into_any_element()),
            Gesture::Act(Action::CloseUpdate),
            dispatch,
            cx,
        ));
    }
    layers
}
