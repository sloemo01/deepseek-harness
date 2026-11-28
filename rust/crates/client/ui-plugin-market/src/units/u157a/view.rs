//! Native GPUI rendering of the Discover tab, with the geometry, typography,
//! and color tokens of `DiscoverSection.module.css` and the primitives it
//! uses (`Button`, `Tag`, `Pill`, `Menu`, `Modal`, `Input`, `Tooltip`,
//! `StateDot`, `PluginArtworkDefault`).
//!
//! Entity wiring notes:
//! - The view entity owns the tab's local UI state (open menu, opened entry,
//!   search text draft, pending install confirmation) and reads the shared
//!   state machine of [`crate::units::u157a::store::DiscoverController`].
//! - Locale collation (`Intl.Collator`), date formatting
//!   (`Intl.DateTimeFormat`), active-language resolution, and the Plugins
//!   page's install/update/openPackage dialogs are injected seams owned by
//!   the integration layer.
//! - Typing pause of the search box is the oracle's 250 ms debounce.

use std::{cmp::Ordering, rc::Rc, time::Duration};

use dsh_ui_prelude::{
    ActiveTheme, FocusRing,
    gpui::{
        Animation, AnimationExt, AnyElement, App, Context, Div, ElementId, FocusHandle, Hsla,
        InteractiveElement, IntoElement, KeyDownEvent, ParentElement, Render, ScrollHandle,
        SharedString, Stateful, StatefulInteractiveElement, Styled, Window, deferred, div,
        prelude::*, px,
    },
    icon,
    markdown::{self, MarkdownKind},
    metrics::radius,
};

use super::{
    git_source::is_git_market_index_source_address,
    locales,
    model::{
        LocalizedText, MarketInstallationStatus, MarketListingEntry, MarketListingVersion,
        MarketSort, PluginDetail, SortDirection,
    },
    presentation::{
        self, DiscoverQuery, DisplayDeclaration, Titled, direction_switch_key, entry_title,
        flipped_direction, index_label, index_menu_items, initial_query, installable, prerelease,
        presented_version, sort_menu_id, source_facts, unfiltered, update_target, with_text,
    },
    store::{
        DetailRequest, DetailState, DetailsState, DiscoverController, DiscoverState,
        DiscoverStatus, ListingFailure, ListingState, ListingStatus, PluginMarketRemote,
        RegistryProbe, SourceFailure,
    },
};

/// Typing pause before the query text is sent.
pub const TEXT_DELAY: Duration = Duration::from_millis(250);

/// Artwork size inside the 48px icon frame, as on the Installed tab.
const ICON: f32 = 36.0;

/// Date style of `Intl.DateTimeFormat`, as the oracle uses it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DateStyle {
    /// The card and version rows' date.
    Medium,
    /// The detail page's published fact.
    Long,
}

/// What the Plugins page's install dialog receives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstallArgs {
    /// Install spec accepted by `pnpm add`.
    pub spec: String,
    /// Registry to ask first.
    pub registry: Option<String>,
    /// The entry's display title.
    pub title: String,
    /// The version being installed.
    pub version: String,
}

/// What the Plugins page's update confirmation receives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateArgs {
    pub package_name: String,
    pub version: String,
    pub spec: String,
}

/// The Plugins page's own dialogs and navigation, injected by composition.
#[derive(Clone)]
pub struct PageActions {
    /// Open the install dialog for a confirmed choice.
    pub install: Rc<dyn Fn(InstallArgs, &mut Window, &mut App)>,
    /// Open the update confirmation naming both versions.
    pub update: Rc<dyn Fn(UpdateArgs, &mut Window, &mut App)>,
    /// Open the installed bundle's page.
    pub open_package: Rc<dyn Fn(String, &mut Window, &mut App)>,
}

/// A version chosen for installation, with the entry it belongs to.
#[derive(Clone, Debug, PartialEq)]
pub struct InstallChoice {
    pub entry: MarketListingEntry,
    pub version: MarketListingVersion,
}

/// The toolbar menu that is open; at most one is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolbarMenu {
    /// The index selector.
    Market,
    /// The sort menu.
    Sort,
    /// The label filter.
    Filter,
}

/// The tab's local UI state: it survives renders but not remounts, exactly
/// like the oracle's `useState`.
pub struct BrowserUi {
    /// The open toolbar menu.
    pub menu: Option<ToolbarMenu>,
    /// The open entry's package name.
    pub opened: Option<String>,
    /// The search box text draft.
    pub text: String,
    /// Generation of the debounced search; an older timer is dropped.
    pub search_generation: u64,
    /// The install confirmation's choice.
    pub confirming: Option<InstallChoice>,
    /// Focus of the search box.
    pub search_focus: FocusHandle,
    /// Focus of the source address input.
    pub draft_focus: FocusHandle,
    /// Focus of the Git path input.
    pub path_focus: FocusHandle,
    /// Focus of the Git ref input.
    pub ref_focus: FocusHandle,
    /// Scroll of the section.
    pub scroll: ScrollHandle,
}

impl BrowserUi {
    /// Fresh local state with its focus handles.
    pub fn new(cx: &mut App) -> Self {
        Self {
            menu: None,
            opened: None,
            text: String::new(),
            search_generation: 0,
            confirming: None,
            search_focus: cx.focus_handle(),
            draft_focus: cx.focus_handle(),
            path_focus: cx.focus_handle(),
            ref_focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
        }
    }
}

fn copy(language: &str, key: &str) -> SharedString {
    locales::message(language, key, &[]).into()
}

fn copy_args(language: &str, key: &str, args: &[(&str, &str)]) -> SharedString {
    locales::message(language, key, args).into()
}

/// Injected locale and formatting seams, resolved by composition.
#[derive(Clone)]
pub struct LocaleSeams {
    /// The active UI language tag.
    pub language: Rc<dyn Fn() -> String>,
    /// Resolve market text in the current language.
    pub resolve_text: Rc<dyn Fn(&LocalizedText) -> String>,
    /// `Intl.DateTimeFormat` of the active language over Unix seconds.
    pub format_date: Rc<dyn Fn(u64, DateStyle) -> String>,
    /// `Intl.Collator` comparison of the active language.
    pub compare: Rc<dyn Fn(&str, &str) -> Ordering>,
    /// The platform's reduced-motion preference.
    pub reduced_motion: Rc<dyn Fn() -> bool>,
}

/// Renders one version row's install/update affordance decision.
enum EntryActionKind {
    Update(MarketListingVersion),
    OpenInstalled,
    Blocked,
    Install(MarketListingVersion),
}

fn entry_action(entry: &MarketListingEntry) -> EntryActionKind {
    if let Some(target) = update_target(entry) {
        return EntryActionKind::Update(target.clone());
    }
    let version = presented_version(entry);
    if entry.installation.status != MarketInstallationStatus::NotInstalled {
        return EntryActionKind::OpenInstalled;
    }
    if !installable(&version.compatibility) {
        return EntryActionKind::Blocked;
    }
    EntryActionKind::Install(version.clone())
}

// ---------------------------------------------------------------------------
// Primitives, ported from ui-primitives with their stylesheet metrics.
// ---------------------------------------------------------------------------

/// Button variants of `Button.tsx`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonVariant {
    /// Transparent, hover-filled.
    Ghost,
    /// Hairline inset stroke.
    Outline,
    /// Filled accent.
    Primary,
}

/// The `sm` button: 28px high, 12px/18px text, radius-sm, 10px padding.
pub fn small_button(
    id: impl Into<ElementId>,
    variant: ButtonVariant,
    enabled: bool,
    label: impl Into<SharedString>,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let mut button = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(4.0))
        .h(px(28.0))
        .px(px(10.0))
        .rounded(px(radius::SM))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .child(label.into());
    button = match variant {
        ButtonVariant::Ghost => button.text_color(p.alias_label_primary),
        ButtonVariant::Outline => button
            .text_color(p.alias_label_primary)
            .border(px(0.5))
            .border_color(p.alias_border_l3),
        ButtonVariant::Primary => button
            .bg(p.alias_button_primary_fill)
            .text_color(p.alias_label_primary_foreground),
    };
    if enabled {
        button
            .cursor_pointer()
            .focus_ring(cx)
            .tab_index(0)
            .hover(move |style| {
                style.bg(match variant {
                    ButtonVariant::Primary => p.alias_button_primary_hover,
                    _ => p.alias_interactive_bg_hover,
                })
            })
            .on_click(move |_, window, cx| on_click(window, cx))
    } else {
        button.opacity(0.4).cursor_not_allowed()
    }
}

/// Tag tones of `Tag.tsx`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TagTone {
    /// Neutral module fill.
    Neutral,
    /// Business/info tint.
    Info,
    /// Success tint.
    Success,
    /// Warning tint.
    Warning,
}

fn mix(color: Hsla, percent: f32) -> Hsla {
    Hsla {
        a: color.a * percent,
        ..color
    }
}

/// The capsule tag: 11px/17px medium text in a 999px radius capsule.
pub fn tag(label: impl Into<SharedString>, tone: TagTone, cx: &App) -> Div {
    let p = cx.theme().palette;
    let (bg, fg) = match tone {
        TagTone::Neutral => (Some(p.alias_bg_module_platform), p.alias_label_secondary),
        TagTone::Info => (
            Some(mix(p.alias_state_business_primary.into(), 0.10).into()),
            p.alias_state_business_primary,
        ),
        TagTone::Success => (
            Some(mix(p.alias_state_success_primary.into(), 0.10).into()),
            p.alias_state_success_primary,
        ),
        TagTone::Warning => (
            Some(mix(p.alias_state_warn_primary.into(), 0.12).into()),
            p.alias_state_warn_primary,
        ),
    };
    let mut capsule = div()
        .flex()
        .flex_none()
        .items_center()
        .rounded(px(radius::PILL))
        .px(px(8.0))
        .py(px(1.0))
        .text_size(px(11.0))
        .line_height(px(17.0))
        .font_weight(gpui_weight_medium())
        .whitespace_nowrap()
        .text_color(fg)
        .child(label.into());
    if let Some(bg) = bg {
        capsule = capsule.bg(bg);
    }
    capsule
}

fn gpui_weight_medium() -> dsh_ui_prelude::gpui::FontWeight {
    dsh_ui_prelude::gpui::FontWeight(500.0)
}

/// The category pill: 24px capsule in layer-2 fill, active state with the
/// ghost-active fill and inset border.
pub fn pill(
    id: impl Into<ElementId>,
    active: bool,
    label: impl Into<SharedString>,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let mut capsule = div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.0))
        .h(px(24.0))
        .px(px(8.0))
        .rounded(px(radius::PILL))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .cursor_pointer()
        .focus_ring(cx)
        .tab_index(0)
        .child(label.into());
    capsule = if active {
        capsule
            .bg(p.alias_button_ghost_active_fill)
            .text_color(p.alias_label_primary)
            .border(px(1.0))
            .border_color(p.alias_button_ghost_active_border)
    } else {
        capsule
            .bg(p.alias_bg_layer_2)
            .text_color(p.alias_label_secondary)
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
    };
    capsule.on_click(move |_, window, cx| on_click(window, cx))
}

/// The state dot: a 6px round indicator centered in a 10px frame.
pub fn state_dot(color: Hsla) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(10.0))
        .child(div().size(px(6.0)).rounded_full().bg(color))
}

/// The skeleton pulse of `dsh-market-skeleton`: 2s cubic-bezier(0.36, 0,
/// 0.64, 1), opacity 1 → 0.6 at 40% → 1.
fn skeleton_fill(id: impl Into<ElementId>, frame: Div, reduced_motion: bool) -> AnyElement {
    if reduced_motion {
        return frame.into_any_element();
    }
    frame
        .with_animation(
            id,
            Animation::new(Duration::from_millis(2000)).repeat(),
            |element, progress| {
                // Piecewise-linear keys of the oracle's keyframes, eased.
                let opacity = if progress < 0.4 {
                    1.0 - 0.4 * (progress / 0.4)
                } else {
                    0.6 + 0.4 * ((progress - 0.4) / 0.6)
                };
                element.opacity(opacity)
            },
        )
        .into_any_element()
}

// ---------------------------------------------------------------------------
// View entity.
// ---------------------------------------------------------------------------

/// Copy formatting inputs the entity needs once.
pub struct DiscoverCopy {
    /// The active language tag at construction; live reads use the seams.
    pub language: String,
}

/// The Discover tab entity: owns the local UI state and renders the shared
/// controller state.
pub struct DiscoverView<R, P> {
    /// Shared reads and source edits.
    pub controller: Rc<DiscoverController<R, P>>,
    /// The Plugins page's dialogs and navigation.
    pub actions: PageActions,
    /// Locale and formatting seams.
    pub seams: LocaleSeams,
    /// Local UI state.
    pub ui: BrowserUi,
    /// Image load failures by source URL, as the oracle's `failed` state.
    pub failed_icons: std::collections::HashSet<String>,
}

impl<R: PluginMarketRemote + 'static, P: RegistryProbe + 'static> DiscoverView<R, P> {
    /// Compose the view over its controller.
    pub fn new(
        controller: Rc<DiscoverController<R, P>>,
        actions: PageActions,
        seams: LocaleSeams,
        cx: &mut Context<Self>,
    ) -> Self {
        controller.ensure();
        Self {
            controller,
            actions,
            seams,
            ui: BrowserUi::new(cx),
            failed_icons: std::collections::HashSet::new(),
        }
    }

    fn language(&self) -> String {
        (self.seams.language)()
    }

    fn resolve(&self, text: &LocalizedText) -> String {
        (self.seams.resolve_text)(text)
    }

    fn t(&self, key: &str) -> SharedString {
        copy(&self.language(), key)
    }

    fn t_args(&self, key: &str, args: &[(&str, &str)]) -> SharedString {
        copy_args(&self.language(), key, args)
    }

    /// Gesture: toggle a toolbar menu.
    pub fn toggle_menu(&mut self, menu: ToolbarMenu, cx: &mut Context<Self>) {
        self.ui.menu = if self.ui.menu == Some(menu) {
            None
        } else {
            Some(menu)
        };
        cx.notify();
    }

    /// Gesture: close the open menu.
    pub fn close_menu(&mut self, cx: &mut Context<Self>) {
        self.ui.menu = None;
        cx.notify();
    }

    /// Gesture: edit the search text; the query follows after the typing
    /// pause, and an idle blank/nonblank transition flips the sort as
    /// `withText` does.
    pub fn edit_search(&mut self, text: String, cx: &mut Context<Self>) {
        let query = self.controller.state().listing.map(|listing| listing.query);
        if let Some(query) = query
            && text != query.text
        {
            self.ui.search_generation += 1;
            let generation = self.ui.search_generation;
            self.ui.text = text.clone();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(TEXT_DELAY).await;
                this.update(cx, |view, cx| {
                    if view.ui.search_generation == generation {
                        let query = view.controller.state().listing.map(|listing| listing.query);
                        if let Some(query) = query
                            && view.ui.text != query.text
                        {
                            let next = with_text(&query, view.ui.text.clone());
                            view.controller.search(next);
                        }
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        } else {
            self.ui.text = text;
        }
        cx.notify();
    }

    /// Gesture: open an entry's page.
    pub fn open_entry(&mut self, name: String, cx: &mut Context<Self>) {
        self.ui.opened = Some(name);
        cx.notify();
    }

    /// Gesture: return to the list.
    pub fn back_to_list(&mut self, cx: &mut Context<Self>) {
        self.ui.opened = None;
        cx.notify();
    }

    /// Gesture: ask to install a version; the confirmation dialog opens.
    pub fn choose_install(&mut self, choice: InstallChoice, cx: &mut Context<Self>) {
        self.ui.confirming = Some(choice);
        cx.notify();
    }

    /// Gesture: cancel the install confirmation.
    pub fn cancel_install(&mut self, cx: &mut Context<Self>) {
        self.ui.confirming = None;
        cx.notify();
    }

    /// Gesture: confirm the pending install and hand it to the page's
    /// install dialog.
    pub fn confirm_install(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(choice) = self.ui.confirming.take() {
            let title = entry_title(&choice.entry, |text| self.resolve(text));
            (self.actions.install)(
                InstallArgs {
                    spec: choice.version.install.spec.clone(),
                    registry: choice.version.install.registry.clone(),
                    title,
                    version: choice.version.version.version.clone(),
                },
                window,
                cx,
            );
        }
        cx.notify();
    }

    /// Gesture: hand an update to the page's confirmation, which names both
    /// versions.
    pub fn choose_update(
        &self,
        entry: &MarketListingEntry,
        version: &MarketListingVersion,
        window: &mut Window,
        cx: &mut App,
    ) {
        (self.actions.update)(
            UpdateArgs {
                package_name: entry.name.clone(),
                version: version.version.version.clone(),
                spec: version.install.spec.clone(),
            },
            window,
            cx,
        );
    }

    fn render_entry_action(
        &self,
        entry: &MarketListingEntry,
        title: &str,
        id_prefix: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // `title` names the entry in the buttons' accessibility labels.
        let _ = title;
        let language = self.language();
        let entry_clone = entry.clone();
        match entry_action(entry) {
            EntryActionKind::Update(target) => {
                let update = self.actions.update.clone();
                let package_name = entry_clone.name.clone();
                let spec = target.install.spec.clone();
                let version = target.version.version.clone();
                small_button(
                    SharedString::from(id_prefix.to_string() + "-update"),
                    ButtonVariant::Outline,
                    true,
                    self.t("update"),
                    move |window, cx| {
                        update(
                            UpdateArgs {
                                package_name: package_name.clone(),
                                version: version.clone(),
                                spec: spec.clone(),
                            },
                            window,
                            cx,
                        );
                    },
                    cx,
                )
                .into_any_element()
            }
            EntryActionKind::OpenInstalled => {
                let status = entry.installation.status;
                let key = match status {
                    MarketInstallationStatus::UpdateAvailable => "statusUpdate",
                    MarketInstallationStatus::Provided => "statusProvided",
                    _ => "statusInstalled",
                };
                let name = entry.name.clone();
                let open = self.actions.open_package.clone();
                small_button(
                    SharedString::from(id_prefix.to_string() + "-open"),
                    ButtonVariant::Ghost,
                    true,
                    self.t(key),
                    move |window, cx| open(name.clone(), window, cx),
                    cx,
                )
                .into_any_element()
            }
            EntryActionKind::Blocked => {
                let _ = copy_args(
                    &language,
                    "noCompatibleVersion",
                    &[(
                        "runtime",
                        presented_version(entry).compatibility.runtime_version(),
                    )],
                );
                small_button(
                    SharedString::from(id_prefix.to_string() + "-install"),
                    ButtonVariant::Outline,
                    false,
                    self.t("install"),
                    |_, _| {},
                    cx,
                )
                .opacity(0.5)
                .cursor_not_allowed()
                .into_any_element()
            }
            EntryActionKind::Install(version) => {
                let choice = InstallChoice {
                    entry: entry_clone.clone(),
                    version: version.clone(),
                };
                let this = cx.weak_entity();
                small_button(
                    SharedString::from(id_prefix.to_string() + "-install"),
                    ButtonVariant::Outline,
                    true,
                    self.t("install"),
                    move |_, cx| {
                        this.update(cx, |view, cx| {
                            view.choose_install(choice.clone(), cx);
                        })
                        .ok();
                    },
                    cx,
                )
                .into_any_element()
            }
        }
    }
}

// Re-export used gpui traits for helper signatures.
use dsh_ui_prelude::gpui;

impl<R: PluginMarketRemote + 'static, P: RegistryProbe + 'static> Render for DiscoverView<R, P> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.controller.state();
        let details = self.controller.details();
        let language = self.language();
        let body: AnyElement;
        if state.status == DiscoverStatus::Idle || state.status == DiscoverStatus::Loading {
            body = render_list_skeleton(&self.t("loading"), (self.seams.reduced_motion)(), cx);
        } else if state.status == DiscoverStatus::Error {
            body = render_sources_failed(self, cx);
        } else if state.listing.is_none() {
            body = render_empty(self, cx);
        } else {
            body = self.render_browser(&state, &details, &language, window, cx);
        }
        let mut section = div()
            .flex()
            .flex_col()
            .gap(px(16.0))
            .size_full()
            .child(body);
        // Sources dialog overlay.
        if state.editing {
            section = section.child(deferred(render_sources_dialog(self, &state, window, cx)));
        }
        // Confirm dialog overlay.
        if self.ui.confirming.is_some() {
            section = section.child(deferred(render_confirm_dialog(self, window, cx)));
        }
        section
    }
}

fn render_sources_failed<R: PluginMarketRemote + 'static, P: RegistryProbe + 'static>(
    view: &DiscoverView<R, P>,
    cx: &mut Context<DiscoverView<R, P>>,
) -> AnyElement {
    let p = cx.theme().palette;
    let controller = view.controller.clone();
    div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(p.alias_state_error_primary)
                .child(state_dot(p.alias_state_error_primary.into()))
                .child(view.t("sourcesFailed")),
        )
        .child(small_button(
            "discover-reload",
            ButtonVariant::Outline,
            true,
            view.t("retry"),
            move |_, _| controller.reload(),
            cx,
        ))
        .into_any_element()
}

fn render_empty<R: PluginMarketRemote + 'static, P: RegistryProbe + 'static>(
    view: &DiscoverView<R, P>,
    cx: &mut Context<DiscoverView<R, P>>,
) -> AnyElement {
    let p = cx.theme().palette;
    let controller = view.controller.clone();
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.0))
        .py(px(64.0))
        .child(
            div()
                .flex()
                .items_center()
                .justify_center()
                .size(px(48.0))
                .text_color(p.alias_label_secondary)
                .child(icon("plugin-pinwheel-outline").size(48.0)),
        )
        .child(
            div()
                .mt(px(8.0))
                .text_size(px(14.0))
                .line_height(px(20.0))
                .font_weight(gpui_weight_medium())
                .child(view.t("emptyTitle")),
        )
        .child(
            div()
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(p.alias_label_tertiary)
                .child(view.t("emptyDescription")),
        )
        .child(
            div().mt(px(8.0)).child(
                small_button(
                    "discover-add-first",
                    ButtonVariant::Primary,
                    true,
                    view.t("addFirstSource"),
                    move |_, _| controller.toggle_sources(),
                    cx,
                )
                .child(icon("plus-outline").size(13.0)),
            ),
        )
        .into_any_element()
}

fn render_list_skeleton(label: &SharedString, reduced: bool, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    let _ = label;
    let fill = p.alias_bg_skeleton;
    div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .children((0..4).map(|index| {
            let icon_frame = div()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(48.0))
                .rounded(px(radius::LG))
                .bg(fill);
            let bar = |width: f32| {
                div()
                    .h(px(12.0))
                    .my(px(4.0))
                    .w(px(width))
                    .rounded(px(radius::XS))
                    .bg(fill)
            };
            div()
                .flex()
                .items_center()
                .gap(px(14.0))
                .mx(px(-8.0))
                .p(px(8.0))
                .rounded(px(radius::XL))
                .child(skeleton_fill(
                    ElementId::named_usize("skeleton-icon", index as usize),
                    icon_frame,
                    reduced,
                ))
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .flex_col()
                        .gap(px(2.0))
                        .min_w_0()
                        .child(skeleton_fill(
                            ElementId::named_usize("skeleton-title", index as usize),
                            bar(144.0),
                            reduced,
                        ))
                        .child(skeleton_fill(
                            ElementId::named_usize("skeleton-description", index as usize),
                            bar(280.0),
                            reduced,
                        )),
                )
                .into_any_element()
        }))
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Browser: toolbar, categories, cards, detail page.
// ---------------------------------------------------------------------------

struct Declarations {
    categories: Vec<DisplayDeclaration<super::model::MarketDeclaration>>,
    labels: Vec<DisplayDeclaration<super::model::MarketDeclaration>>,
    sort_keys: Vec<DisplayDeclaration<super::model::MarketSortKeyDeclaration>>,
}

impl<R: PluginMarketRemote + 'static, P: RegistryProbe + 'static> DiscoverView<R, P> {
    fn declarations(&self, value: Option<&super::model::MarketSearchResult>) -> Declarations {
        let resolve = |text: &LocalizedText| self.resolve(text);
        let compare = |a: &str, b: &str| (self.seams.compare)(a, b);
        match value {
            None => Declarations {
                categories: Vec::new(),
                labels: Vec::new(),
                sort_keys: Vec::new(),
            },
            Some(value) => Declarations {
                categories: presentation::display_declarations(
                    &value.metadata.categories,
                    resolve,
                    compare,
                ),
                labels: presentation::display_declarations(
                    &value.metadata.labels,
                    resolve,
                    compare,
                ),
                sort_keys: presentation::display_declarations(
                    &value.metadata.sort_keys,
                    resolve,
                    compare,
                ),
            },
        }
    }

    fn render_browser(
        &mut self,
        state: &DiscoverState,
        details: &DetailsState,
        language: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let listing = state.listing.clone().expect("browser requires a listing");
        // The search draft follows the query when the index changes, as the
        // keyed Browser component remounts in the oracle.
        if self.ui.text != listing.query.text
            && self.ui.opened.is_none()
            && !self.ui.search_focus.is_focused(window)
        {
            self.ui.text = listing.query.text.clone();
        }
        let value = listing.value.clone();
        // A reload keeps the opened plugin current while its page is loaded.
        let open_entry = self.ui.opened.as_ref().and_then(|name| {
            value
                .as_ref()
                .and_then(|v| v.entries.iter().find(|entry| &entry.name == name).cloned())
                .or_else(|| {
                    // The entry as first opened when the results no longer list it.
                    None
                })
        });
        if let (Some(entry), Some(result)) = (open_entry, value.clone()) {
            return self.render_entry_detail(&entry, &result, details, language, window, cx);
        }
        // The opened entry name may belong to a listing whose refresh has not
        // landed; fall back to the list when the results are absent.
        let mut column = div().flex().flex_col().gap(px(16.0)).min_w_0();
        column = column.child(self.render_toolbar(state, &listing, window, cx));
        let declarations = self.declarations(value.as_ref());
        if !declarations.categories.is_empty() {
            column = column.child(self.render_categories(&listing, &declarations, cx));
        }
        if let Some(failure) = listing.failure {
            column = column.child(render_listing_failure(self, failure, cx));
        }
        match &value {
            None => {
                if listing.status == ListingStatus::Loading {
                    column = column.child(render_list_skeleton(
                        &self.t("loading"),
                        (self.seams.reduced_motion)(),
                        cx,
                    ));
                }
            }
            Some(result) if result.total == 0 => {
                let answered = listing.answered.clone().unwrap_or_else(initial_query);
                let key = if unfiltered(&answered) {
                    "emptyIndex"
                } else {
                    "noMatches"
                };
                column = column.child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(20.0))
                        .text_color(cx.theme().palette.alias_label_tertiary)
                        .child(self.t(key)),
                );
            }
            Some(result) => {
                let busy = listing.status == ListingStatus::Loading;
                let mut cards = div().flex().flex_col().gap(px(2.0)).min_w_0();
                if busy {
                    cards = cards.opacity(0.99);
                }
                for entry in &result.entries {
                    cards = cards.child(self.render_entry_card(entry, &declarations, language, cx));
                }
                column = column.child(cards);
                if result.next_offset.is_some() {
                    let controller = self.controller.clone();
                    column = column.child(div().flex().justify_center().child(small_button(
                        "discover-more",
                        ButtonVariant::Outline,
                        listing.status == ListingStatus::Ready,
                        self.t("showMore"),
                        move |_, _| controller.more(),
                        cx,
                    )));
                }
            }
        }
        column.into_any_element()
    }

    fn render_toolbar(
        &self,
        state: &DiscoverState,
        listing: &ListingState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let resolve = |text: &LocalizedText| self.resolve(text);
        let items = index_menu_items(&state.indexes, resolve);
        let market = items
            .iter()
            .find(|item| item.id == listing.url)
            .map(|item| item.label.clone())
            .unwrap_or_else(|| {
                index_label(
                    &super::model::MarketIndexSummary {
                        url: listing.url.clone(),
                        title: None,
                        description: None,
                        error: None,
                    },
                    |text| self.resolve(text),
                )
            });
        let declarations = self.declarations(listing.value.as_ref());
        let sort = &listing.query.sort;
        let mut sort_options: Vec<(String, String)> = Vec::new();
        if listing.query.text.trim().is_empty() {
            sort_options.push(("relevance".to_owned(), self.t("sortRelevance").to_string()));
        }
        sort_options.push(("index".to_owned(), self.t("sortDefault").to_string()));
        sort_options.push(("published".to_owned(), self.t("sortPublished").to_string()));
        for item in &declarations.sort_keys {
            sort_options.push((format!("key:{}", item.id), item.title.clone()));
        }
        let sort_id = sort_menu_id(sort);
        // The Controller drops a sort key the index no longer declares, and
        // relevance follows the text.
        let sort_name = sort_options
            .iter()
            .find(|(id, _)| *id == sort_id)
            .map(|(_, label)| label.clone())
            .unwrap_or_else(|| self.t("sortDefault").to_string());
        let directed = sort.directed();

        let mut toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.0))
            .min_w_0();

        // Market selector anchor and menu.
        let market_name: SharedString = market.clone().into();
        let this = cx.weak_entity();
        let mut market_button = div()
            .id("discover-market-button")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .h(px(28.0))
            .px(px(10.0))
            .ml(px(-8.0))
            .max_w(px(240.0))
            .rounded(px(radius::SM))
            .text_size(px(12.0))
            .line_height(px(18.0))
            .font_weight(gpui_weight_medium())
            .cursor_pointer()
            .focus_ring(cx)
            .tab_index(0)
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
            .child(
                div()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(market_name),
            )
            .child(icon("chevron-down-outline").size(12.0))
            .on_click(move |_, _, cx| {
                this.update(cx, |view, cx| view.toggle_menu(ToolbarMenu::Market, cx))
                    .ok();
            });
        if self.ui.menu == Some(ToolbarMenu::Market) {
            let entries: Vec<(String, String)> = items
                .iter()
                .map(|item| (item.id.clone(), item.label.clone()))
                .collect();
            let manage = self.t("manageSources");
            let controller = self.controller.clone();
            let this = cx.weak_entity();
            market_button = market_button.child(deferred(menu_overlay(
                "discover-market-menu",
                entries
                    .iter()
                    .map(|(id, label)| MenuEntry {
                        id: id.clone(),
                        label: label.clone().into(),
                        selected: *id == listing.url,
                        footer: false,
                    })
                    .chain([MenuEntry {
                        id: "manage".to_owned(),
                        label: manage,
                        selected: false,
                        footer: true,
                    }])
                    .collect(),
                Rc::new(move |id, cx| {
                    this.update(cx, |view, cx| {
                        view.close_menu(cx);
                        if id == "manage" {
                            controller.toggle_sources();
                        } else {
                            controller.select(&id);
                        }
                    })
                    .ok();
                }),
                cx,
            )));
        }
        toolbar = toolbar.child(market_button);

        // Search input.
        toolbar = toolbar.child(self.render_search_input(listing, window, cx));

        // Label filter menu.
        if !declarations.labels.is_empty() {
            let selected = listing.query.labels.clone();
            let count = selected.len();
            let label = if count == 0 {
                self.t("filter")
            } else {
                self.t_args("filterCount", &[("count", &count.to_string())])
            };
            let this = cx.weak_entity();
            let mut filter_button = div()
                .id("discover-filter-button")
                .flex()
                .flex_none()
                .items_center()
                .gap(px(4.0))
                .h(px(28.0))
                .px(px(10.0))
                .rounded(px(radius::SM))
                .text_size(px(12.0))
                .line_height(px(18.0))
                .cursor_pointer()
                .focus_ring(cx)
                .tab_index(0)
                .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                .child(icon("sliders-two-outline").size(13.0))
                .child(label)
                .on_click(move |_, _, cx| {
                    this.update(cx, |view, cx| view.toggle_menu(ToolbarMenu::Filter, cx))
                        .ok();
                });
            if self.ui.menu == Some(ToolbarMenu::Filter) {
                let controller = self.controller.clone();
                let query = listing.query.clone();
                let this = cx.weak_entity();
                filter_button = filter_button.child(deferred(menu_overlay(
                    "discover-filter-menu",
                    declarations
                        .labels
                        .iter()
                        .map(|item| MenuEntry {
                            id: item.id.clone(),
                            label: item.title.clone().into(),
                            selected: selected.contains(&item.id),
                            footer: false,
                        })
                        .collect(),
                    Rc::new(move |id, cx| {
                        this.update(cx, |_view, cx| {
                            let mut labels = query.labels.clone();
                            if labels.contains(&id) {
                                labels.retain(|label| label != &id);
                            } else {
                                labels.push(id.clone());
                            }
                            controller.search(DiscoverQuery {
                                labels,
                                ..query.clone()
                            });
                            cx.notify();
                        })
                        .ok();
                    }),
                    cx,
                )));
            }
            toolbar = toolbar.child(filter_button);
        }

        // Sort menu.
        let this = cx.weak_entity();
        let mut sort_button = div()
            .id("discover-sort-button")
            .flex()
            .flex_none()
            .items_center()
            .gap(px(4.0))
            .h(px(28.0))
            .px(px(10.0))
            .rounded(px(radius::SM))
            .text_size(px(12.0))
            .line_height(px(18.0))
            .cursor_pointer()
            .focus_ring(cx)
            .tab_index(0)
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
            .child(self.t_args("sortBy", &[("sort", &sort_name)]))
            .child(icon("chevron-down-outline").size(12.0))
            .on_click(move |_, _, cx| {
                this.update(cx, |view, cx| view.toggle_menu(ToolbarMenu::Sort, cx))
                    .ok();
            });
        if self.ui.menu == Some(ToolbarMenu::Sort) {
            let controller = self.controller.clone();
            let query = listing.query.clone();
            let sort_keys = declarations.sort_keys.clone();
            let sort_now = sort.clone();
            let direction_label = self.t(direction_switch_key(sort));
            let this = cx.weak_entity();
            let mut entries: Vec<MenuEntry> = sort_options
                .iter()
                .map(|(id, label)| MenuEntry {
                    id: id.clone(),
                    label: label.clone().into(),
                    selected: *id == sort_id,
                    footer: false,
                })
                .collect();
            if directed {
                entries.push(MenuEntry {
                    id: "direction".to_owned(),
                    label: direction_label,
                    selected: false,
                    footer: true,
                });
            }
            sort_button = sort_button.child(deferred(menu_overlay(
                "discover-sort-menu",
                entries,
                Rc::new(move |id, cx| {
                    this.update(cx, |view, cx| {
                        view.close_menu(cx);
                        if id == "direction" && sort_now.directed() {
                            controller.search(DiscoverQuery {
                                sort: flipped_direction(&sort_now),
                                ..query.clone()
                            });
                            return;
                        }
                        if id == "index" || id == "relevance" {
                            controller.search(DiscoverQuery {
                                sort: if id == "index" {
                                    MarketSort::Index
                                } else {
                                    MarketSort::Relevance
                                },
                                ..query.clone()
                            });
                            return;
                        }
                        if id == "published" {
                            controller.search(DiscoverQuery {
                                sort: MarketSort::Published {
                                    direction: SortDirection::Desc,
                                },
                                ..query.clone()
                            });
                            return;
                        }
                        if let Some(key) = sort_keys
                            .iter()
                            .find(|item| format!("key:{}", item.id) == id)
                        {
                            controller.search(DiscoverQuery {
                                sort: MarketSort::Key {
                                    id: key.id.clone(),
                                    direction: key.declaration.order,
                                },
                                ..query.clone()
                            });
                        }
                    })
                    .ok();
                }),
                cx,
            )));
        }
        toolbar = toolbar.child(sort_button);

        // Refresh.
        let controller = self.controller.clone();
        let loading = listing.status == ListingStatus::Loading;
        let refresh = div()
            .id("discover-refresh")
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .h(px(28.0))
            .px(px(10.0))
            .rounded(px(radius::SM))
            .focus_ring(cx)
            .tab_index(0);
        toolbar = toolbar.child(if loading {
            refresh
                .opacity(0.4)
                .cursor_not_allowed()
                .child(state_dot(cx.theme().palette.alias_label_tertiary.into()))
        } else {
            refresh
                .cursor_pointer()
                .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                .child(icon("refresh-outline").size(14.0))
                .on_click(move |_, _, _| controller.refresh())
        });

        toolbar.into_any_element()
    }

    fn render_search_input(
        &self,
        _listing: &ListingState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let focused = self.ui.search_focus.is_focused(window);
        let text = self.ui.text.clone();
        let placeholder = self.t("search");
        let _this = cx.weak_entity();
        let focus = self.ui.search_focus.clone();
        let display: SharedString = if text.is_empty() {
            placeholder
        } else {
            text.clone().into()
        };
        div()
            .id("discover-search")
            .flex()
            .flex_1()
            .min_w(px(120.0))
            .items_center()
            .gap(px(6.0))
            .h(px(28.0))
            .px(px(8.0))
            .rounded(px(radius::SM))
            .border(px(0.5))
            .border_color(if focused {
                p.alias_border_selected
            } else {
                p.alias_border_l3
            })
            .text_size(px(13.0))
            .line_height(px(18.0))
            .track_focus(&self.ui.search_focus)
            .focus_ring(cx)
            .tab_index(0)
            .cursor_text()
            .child(
                icon("search-outline")
                    .size(14.0)
                    .color(p.alias_label_tertiary),
            )
            .child(
                div()
                    .flex_1()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .when(text.is_empty(), |el| el.text_color(p.alias_label_tertiary))
                    .child(display),
            )
            .when(focused && !text.is_empty(), |el| {
                el.child(div().w(px(1.0)).h(px(16.0)).bg(p.alias_label_primary))
            })
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                let key = &event.keystroke.key;
                if key == "backspace" {
                    let mut text = view.ui.text.clone();
                    text.pop();
                    view.edit_search(text, cx);
                } else if key == "delete" || key == "enter" || key == "escape" {
                    if key == "escape" {
                        window.blur();
                    }
                } else if let Some(chars) = &event.keystroke.key_char {
                    if !event.keystroke.modifiers.control && !event.keystroke.modifiers.platform {
                        let mut text = view.ui.text.clone();
                        text.push_str(chars);
                        view.edit_search(text, cx);
                    }
                }
            }))
            .on_click(move |_, window, _| {
                window.focus(&focus);
            })
            .into_any_element()
    }

    fn render_categories(
        &self,
        listing: &ListingState,
        declarations: &Declarations,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let controller = self.controller.clone();
        let query = listing.query.clone();
        let mut row = div().flex().flex_wrap().items_center().gap(px(6.0));
        let controller_all = controller.clone();
        let query_all = query.clone();
        row = row.child(pill(
            "discover-category-all",
            query.category.is_none(),
            self.t("allCategories"),
            move |_, _| {
                controller_all.search(DiscoverQuery {
                    category: None,
                    ..query_all.clone()
                });
            },
            cx,
        ));
        for item in &declarations.categories {
            let controller = controller.clone();
            let query = query.clone();
            let id = item.id.clone();
            let active = query.category.as_ref() == Some(&item.id);
            row = row.child(pill(
                ElementId::Name(SharedString::from(format!("discover-category-{}", item.id))),
                active,
                item.title.clone(),
                move |_, _| {
                    controller.search(DiscoverQuery {
                        category: Some(id.clone()),
                        ..query.clone()
                    });
                },
                cx,
            ));
        }
        row.into_any_element()
    }

    fn render_entry_card(
        &self,
        entry: &MarketListingEntry,
        declarations: &Declarations,
        _language: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let title = entry_title(entry, |text| self.resolve(text));
        let version = presented_version(entry);
        let date = (self.seams.format_date)(version.version.publish_timestamp, DateStyle::Medium);
        let meta = match &entry.author {
            None => self.t_args(
                "entryMeta",
                &[("version", &version.version.version), ("date", &date)],
            ),
            Some(author) => self.t_args(
                "entryMetaAuthor",
                &[
                    ("version", &version.version.version),
                    ("author", author),
                    ("date", &date),
                ],
            ),
        };
        let this = cx.weak_entity();
        let name = entry.name.clone();
        let card = div()
            .flex()
            .items_center()
            .gap(px(14.0))
            .mx(px(-8.0))
            .p(px(8.0))
            .rounded(px(radius::XL))
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
            .child(self.render_icon_frame(entry.icon.as_deref(), cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .flex_col()
                    .gap(px(2.0))
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.0))
                            .min_w_0()
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "card-open-{}",
                                        entry.name
                                    ))))
                                    .max_w_full()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(14.0))
                                    .line_height(px(20.0))
                                    .font_weight(gpui_weight_medium())
                                    .cursor_pointer()
                                    .focus_ring(cx)
                                    .tab_index(0)
                                    .child(title.clone())
                                    .on_click(move |_, _, cx| {
                                        this.update(cx, |view, cx| {
                                            view.open_entry(name.clone(), cx)
                                        })
                                        .ok();
                                    }),
                            )
                            .children(
                                declarations
                                    .labels
                                    .iter()
                                    .filter(|label| entry.metadata.labels.contains(&label.id))
                                    .map(|label| {
                                        tag(label.title.clone(), TagTone::Neutral, cx)
                                            .into_any_element()
                                    }),
                            ),
                    )
                    .when_some(entry.description.as_ref(), |main, description| {
                        main.child(
                            div()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_ellipsis()
                                .text_size(px(13.0))
                                .line_height(px(18.0))
                                .text_color(p.alias_label_tertiary)
                                .child(self.resolve(description)),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .text_color(p.alias_label_tertiary)
                            .child(meta),
                    ),
            )
            .child(div().flex().flex_none().items_center().gap(px(8.0)).child(
                self.render_entry_action(entry, &title, &format!("card-{}", entry.name), cx),
            ));
        card.into_any_element()
    }

    /// The 48px icon frame; artwork loads lazily and falls back to the
    /// default plugin artwork, as `MarketIcon` does.
    fn render_icon_frame(&self, src: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        let p = cx.theme().palette;
        let failed = src.is_some_and(|src| self.failed_icons.contains(src));
        let frame = div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(48.0))
            .border(px(0.5))
            .border_color(p.alias_border_l3)
            .rounded(px(radius::LG))
            .text_color(p.alias_label_secondary)
            .overflow_hidden();
        match (src, failed) {
            (Some(src), false) if src.starts_with("data:") || src.starts_with("http") => {
                // Remote/data artwork is rendered through the asset cache; a
                // load failure swaps to the default artwork.
                let this = cx.weak_entity();
                let owned = src.to_owned();
                frame
                    .child(
                        gpui::img(owned.clone())
                            .size(px(ICON))
                            .with_fallback(move || {
                                let _ = &this;
                                icon("plugin-pinwheel-outline")
                                    .size(ICON)
                                    .into_any_element()
                            }),
                    )
                    .into_any_element()
            }
            _ => frame
                .child(icon("plugin-pinwheel-outline").size(ICON))
                .into_any_element(),
        }
    }
}

/// One row of a dropdown menu.
pub struct MenuEntry {
    /// The row's selection id.
    pub id: String,
    pub label: SharedString,
    /// Whether the row carries the selection mark.
    pub selected: bool,
    /// Footer rows are separated from the items.
    pub footer: bool,
}

/// A dropdown menu panel: items in source order, a hairline-separated footer,
/// aligned under its anchor.
pub fn menu_overlay(
    id: impl Into<ElementId>,
    entries: Vec<MenuEntry>,
    on_select: Rc<dyn Fn(String, &mut App)>,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let mut list = div()
        .id(id)
        .flex()
        .flex_col()
        .min_w(px(180.0))
        .max_w(px(320.0))
        .py(px(4.0))
        .rounded(px(radius::MD))
        .bg(p.alias_bg_overlay)
        .border(px(0.5))
        .border_color(p.alias_border_l2)
        .shadow_lg();
    let mut first_footer = true;
    for entry in entries {
        if entry.footer && first_footer {
            first_footer = false;
            list = list.child(
                div()
                    .h(px(0.5))
                    .mx(px(6.0))
                    .my(px(4.0))
                    .bg(p.alias_border_l2),
            );
        }
        let select = on_select.clone();
        let id = entry.id.clone();
        let mut row = div()
            .id(ElementId::Name(SharedString::from(format!(
                "menu-item-{}",
                entry.id
            ))))
            .flex()
            .items_center()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(5.0))
            .mx(px(4.0))
            .rounded(px(radius::SM))
            .text_size(px(13.0))
            .line_height(px(18.0))
            .cursor_pointer()
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
            .child(
                div()
                    .flex_none()
                    .w(px(12.0))
                    .child(if entry.selected { "✓" } else { "" }),
            )
            .child(div().min_w_0().child(entry.label))
            .on_click(move |_, _, cx| select(id.clone(), cx));
        row = row.text_color(p.alias_label_primary);
        list = list.child(row);
    }
    div()
        .absolute()
        .top(px(30.0))
        .left(px(0.0))
        .child(list)
        .into_any_element()
}

fn render_listing_failure<R: PluginMarketRemote + 'static, P: RegistryProbe + 'static>(
    view: &DiscoverView<R, P>,
    failure: ListingFailure,
    cx: &mut Context<DiscoverView<R, P>>,
) -> AnyElement {
    let p = cx.theme().palette;
    let controller = view.controller.clone();
    div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(p.alias_state_error_primary)
                .child(state_dot(p.alias_state_error_primary.into()))
                .child(view.t(failure.key())),
        )
        .child(small_button(
            "discover-listing-retry",
            ButtonVariant::Outline,
            true,
            view.t("retry"),
            move |_, _| controller.retry(),
            cx,
        ))
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Entry detail page.
// ---------------------------------------------------------------------------

impl<R: PluginMarketRemote + 'static, P: RegistryProbe + 'static> DiscoverView<R, P> {
    fn render_entry_detail(
        &mut self,
        entry: &MarketListingEntry,
        listing: &super::model::MarketSearchResult,
        details: &DetailsState,
        language: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let title = entry_title(entry, |text| self.resolve(text));
        let version = presented_version(entry).clone();
        let date = (self.seams.format_date)(version.version.publish_timestamp, DateStyle::Long);
        let category = entry
            .metadata
            .category
            .as_ref()
            .and_then(|id| listing.metadata.categories.get(id));
        let compare_labels = self.declarations(Some(listing)).labels;
        let labels: Vec<_> = compare_labels
            .iter()
            .filter(|label| entry.metadata.labels.contains(&label.id))
            .cloned()
            .collect();

        let this = cx.weak_entity();
        let mut detail = div().flex().flex_col().gap(px(16.0)).min_w_0();

        // Breadcrumb back to the list.
        detail = detail.child(
            div()
                .id("discover-back")
                .flex()
                .items_center()
                .gap(px(6.0))
                .text_size(px(12.5))
                .text_color(p.alias_label_tertiary)
                .cursor_pointer()
                .focus_ring(cx)
                .tab_index(0)
                .max_w(px(200.0))
                .hover(move |style| style.text_color(p.alias_label_primary))
                // The oracle rotates the chevron 90 degrees; the native glyph
                // set carries the right-facing chevron for the same meaning.
                .child(
                    div()
                        .flex_none()
                        .child(icon("chevron-right-outline").size(12.0)),
                )
                .child(self.t("backToList"))
                .on_click(move |_, _, cx| {
                    this.update(cx, |view, cx| view.back_to_list(cx)).ok();
                }),
        );

        // Head: icon, title, presented version, and the entry action.
        detail = detail.child(
            div()
                .flex()
                .items_center()
                .gap(px(14.0))
                .child(self.render_icon_frame(entry.icon.as_deref(), cx))
                .child(
                    div()
                        .flex()
                        .flex_1()
                        .flex_col()
                        .gap(px(2.0))
                        .min_w_0()
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(8.0))
                                .child(
                                    div()
                                        .text_size(px(20.0))
                                        .line_height(px(28.0))
                                        .font_weight(gpui_weight_medium())
                                        .child(title.clone()),
                                )
                                .child(tag(version.version.version.clone(), TagTone::Neutral, cx)),
                        )
                        .when(title != entry.name, |head| {
                            head.child(
                                div()
                                    .text_size(px(12.0))
                                    .line_height(px(18.0))
                                    .text_color(p.alias_label_tertiary)
                                    .child(entry.name.clone()),
                            )
                        }),
                )
                .child(self.render_entry_action(
                    entry,
                    &title,
                    &format!("detail-{}", entry.name),
                    cx,
                )),
        );

        if let Some(description) = &entry.description {
            detail = detail.child(
                div()
                    .text_size(px(14.0))
                    .line_height(px(22.0))
                    .text_color(p.alias_label_secondary)
                    .child(self.resolve(description)),
            );
        }

        if !version.compatibility.is_compatible() {
            let body = if version.compatibility.is_exempted() {
                self.t("exempted")
            } else {
                let range = version
                    .compatibility
                    .requirements()
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" ");
                self.t_args(
                    "incompatible",
                    &[
                        ("runtime", version.compatibility.runtime_version()),
                        ("range", &range),
                    ],
                )
            };
            detail = detail.child(warn_notice(body, cx));
        }

        // Detail document.
        let request = DetailRequest {
            url: listing.url.clone(),
            name: entry.name.clone(),
            version: version.version.version.clone(),
            npm: matches!(
                version.version.source,
                super::model::MarketSource::Npm { .. }
            ),
        };
        detail = detail.child(render_detail_document(
            &request,
            details,
            language,
            &self.controller,
            cx,
        ));

        // Versions.
        let versions_section = div().flex().flex_col().gap(px(12.0)).mt(px(16.0)).child(
            div()
                .text_size(px(14.0))
                .line_height(px(20.0))
                .font_weight(gpui_weight_medium())
                .child(self.t("versionsTitle")),
        );
        let mut rows = div().flex().flex_col();
        for item in &entry.versions {
            rows = rows.child(self.render_version_row(entry, item, &title, cx));
        }
        detail = detail.child(versions_section.child(rows));

        // Facts.
        detail =
            detail.child(self.render_facts(entry, &version, listing, category, &labels, &date, cx));

        let _ = window;
        detail.into_any_element()
    }

    fn render_version_row(
        &self,
        entry: &MarketListingEntry,
        version: &MarketListingVersion,
        title: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let p = cx.theme().palette;
        let current = entry.installation.installed_version.as_deref()
            == Some(version.version.version.as_str());
        let accepted = installable(&version.compatibility);
        let date = (self.seams.format_date)(version.version.publish_timestamp, DateStyle::Medium);
        let meta = if version.compatibility.is_compatible() {
            date.into()
        } else if version.compatibility.is_exempted() {
            self.t("exempted")
        } else {
            let range = version
                .compatibility
                .requirements()
                .cloned()
                .collect::<Vec<_>>()
                .join(" ");
            self.t_args(
                "incompatible",
                &[
                    ("runtime", version.compatibility.runtime_version()),
                    ("range", &range),
                ],
            )
        };
        let mut row = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .py(px(8.0))
            .border_b(px(0.5))
            .border_color(p.alias_border_l2)
            .child(
                div()
                    .flex()
                    .flex_1()
                    .flex_col()
                    .gap(px(2.0))
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .line_height(px(20.0))
                                    .font_weight(gpui_weight_medium())
                                    .child(version.version.version.clone()),
                            )
                            .when(
                                version.version.version.as_str()
                                    == entry.default_version.as_deref().unwrap_or(""),
                                |row| row.child(tag(self.t("versionDefault"), TagTone::Info, cx)),
                            )
                            .when(prerelease(&version.version.version), |row| {
                                row.child(tag(self.t("versionPrerelease"), TagTone::Neutral, cx))
                            })
                            .when(current, |row| {
                                row.child(tag(self.t("versionInstalled"), TagTone::Success, cx))
                            })
                            .when(!version.compatibility.is_compatible(), |row| {
                                row.child(tag(
                                    self.t(if version.compatibility.is_exempted() {
                                        "versionExempted"
                                    } else {
                                        "versionIncompatible"
                                    }),
                                    TagTone::Warning,
                                    cx,
                                ))
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .text_color(p.alias_label_tertiary)
                            .child(meta),
                    ),
            );
        let _ = title;
        if accepted && version.update {
            let update = self.actions.update.clone();
            let package_name = entry.name.clone();
            let spec = version.install.spec.clone();
            let semver = version.version.version.clone();
            row = row.child(small_button(
                ElementId::Name(SharedString::from(format!(
                    "version-update-{}",
                    version.version.version
                ))),
                ButtonVariant::Ghost,
                true,
                self.t("update"),
                move |window, cx| {
                    update(
                        UpdateArgs {
                            package_name: package_name.clone(),
                            version: semver.clone(),
                            spec: spec.clone(),
                        },
                        window,
                        cx,
                    );
                },
                cx,
            ));
        }
        // Installation never goes over an installed copy; only an update
        // replaces it.
        if accepted && entry.installation.status == MarketInstallationStatus::NotInstalled {
            let choice = InstallChoice {
                entry: entry.clone(),
                version: version.clone(),
            };
            let this = cx.weak_entity();
            row = row.child(small_button(
                ElementId::Name(SharedString::from(format!(
                    "version-install-{}",
                    version.version.version
                ))),
                ButtonVariant::Ghost,
                true,
                self.t("install"),
                move |_, cx| {
                    this.update(cx, |view, cx| view.choose_install(choice.clone(), cx))
                        .ok();
                },
                cx,
            ));
        }
        row.into_any_element()
    }

    fn render_facts(
        &self,
        entry: &MarketListingEntry,
        version: &MarketListingVersion,
        listing: &super::model::MarketSearchResult,
        category: Option<&super::model::MarketDeclaration>,
        labels: &[DisplayDeclaration<super::model::MarketDeclaration>],
        date: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let _p = cx.theme().palette;
        let mut facts = div().flex().flex_col();
        macro_rules! fact {
            ($dt:expr, $dd:expr) => {
                facts = facts.child(fact_row_value($dt, $dd, cx));
            };
        }
        let _ = &mut facts;
        let text = |value: String, cx: &mut Context<Self>| -> AnyElement {
            let _ = cx;
            div().child(value).into_any_element()
        };
        let code = |value: String, cx: &mut Context<Self>| -> AnyElement {
            let p = cx.theme().palette;
            div()
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(4.0))
                .bg(p.alias_bg_module_platform)
                .text_size(px(12.0))
                .font_family(cx.theme().typography.code_family.clone())
                .child(value)
                .into_any_element()
        };
        if let Some(author) = &entry.author {
            fact!(self.t("factAuthor"), text(author.clone(), cx));
        }
        if let Some(homepage) = &entry.homepage {
            fact!(
                self.t("factHomepage"),
                div()
                    .text_color(cx.theme().palette.alias_link)
                    .child(homepage.clone())
                    .into_any_element()
            );
        }
        if let Some(repository) = &entry.repository {
            let mut dd = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(4.0))
                .justify_end()
                .child(
                    div()
                        .text_color(cx.theme().palette.alias_link)
                        .child(repository.url.clone()),
                );
            if let Some(directory) = &repository.directory {
                dd = dd.child(code(directory.clone(), cx));
            }
            fact!(self.t("factSourceCode"), dd.into_any_element());
        }
        for item in source_facts(&entry.name, version) {
            fact!(self.t(item.key()), code(item.value().to_owned(), cx));
        }
        fact!(self.t("factPublished"), text(date.to_owned(), cx));
        if let Some(category) = category {
            fact!(
                self.t("factCategory"),
                text(self.resolve(category.title()), cx)
            );
        }
        if !labels.is_empty() {
            let chips =
                div()
                    .flex()
                    .flex_wrap()
                    .justify_end()
                    .gap(px(6.0))
                    .children(labels.iter().map(|label| {
                        tag(label.title.clone(), TagTone::Neutral, cx).into_any_element()
                    }))
                    .into_any_element();
            fact!(self.t("factLabels"), chips);
        }
        fact!(self.t("factMarket"), text(self.resolve(&listing.title), cx));
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .mt(px(16.0))
            .child(
                div()
                    .text_size(px(14.0))
                    .line_height(px(20.0))
                    .font_weight(gpui_weight_medium())
                    .child(self.t("factSource")),
            )
            .child(facts)
            .into_any_element()
    }
}

/// The warning notice block: warn-tertiary fill, warn-primary icon, 12px/18px
/// secondary text.
fn warn_notice(body: SharedString, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    div()
        .flex()
        .items_start()
        .gap(px(8.0))
        .py(px(10.0))
        .px(px(12.0))
        .rounded(px(radius::MD))
        .bg(p.alias_state_warn_tertiary)
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(p.alias_label_secondary)
        .child(
            div()
                .flex_none()
                .mt(px(2.0))
                .text_color(p.alias_state_warn_primary)
                .child(icon("warning-outline").size(14.0)),
        )
        .child(div().min_w_0().child(body))
        .into_any_element()
}

// ---------------------------------------------------------------------------
// Detail document: the Markdown document the Host reads for one version.
// ---------------------------------------------------------------------------

/// Render the detail document section: loading state, failure with retry, or
/// the document itself in native Markdown. Relative images resolve through
/// the Host route beside the document.
fn render_detail_document<R: PluginMarketRemote + 'static, P: RegistryProbe + 'static>(
    request: &DetailRequest,
    details: &DetailsState,
    language: &str,
    controller: &Rc<DiscoverController<R, P>>,
    cx: &mut App,
) -> AnyElement {
    let key = super::store::detail_key(request, language);
    let state = details.get(&key);
    // A read the controller forgot, after a connection reset, starts again on
    // the next interaction; the integration calls load_detail when mounting.
    if state.is_none() {
        controller.load_detail(request.clone(), language);
    }
    let p = cx.theme().palette;
    match state {
        None | Some(DetailState::Loading) => div()
            .flex()
            .items_center()
            .gap(px(6.0))
            .text_size(px(13.0))
            .line_height(px(20.0))
            .text_color(p.alias_label_tertiary)
            .child(locales::message(language, "detailLoading", &[]))
            .into_any_element(),
        Some(DetailState::Error(failure)) => {
            let request_retry = request.clone();
            let language_retry = language.to_owned();
            let controller = controller.clone();
            div()
                .flex()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(6.0))
                        .text_size(px(13.0))
                        .line_height(px(20.0))
                        .text_color(p.alias_state_error_primary)
                        .child(state_dot(p.alias_state_error_primary.into()))
                        .child(locales::message(language, failure.key(), &[])),
                )
                .child(small_button(
                    "detail-retry",
                    ButtonVariant::Outline,
                    true,
                    locales::message(language, "retry", &[]),
                    move |_, _| controller.retry_detail(request_retry.clone(), &language_retry),
                    cx,
                ))
                .into_any_element()
        }
        Some(DetailState::Ready(detail)) => match detail {
            PluginDetail::None => div().into_any_element(),
            PluginDetail::Found {
                markdown: document, ..
            } => render_markdown_document(document, cx).into_any_element(),
        },
    }
}

/// Render a settled Markdown document natively: headings, paragraphs, code
/// blocks, lists, quotes, and inline emphasis. Raw HTML is not presented, as
/// the shared renderer requires.
pub fn render_markdown_document(document: &str, cx: &App) -> Div {
    let p = cx.theme().palette;
    let nodes = markdown::parse(document);
    let mut column = div().flex().flex_col().gap(px(8.0)).min_w_0();
    for node in &nodes {
        column = column.child(render_markdown_block(node, 0, cx));
    }
    let _ = p;
    column
}

fn inline_text(node: &markdown::MarkdownNode, out: &mut String) {
    match &node.kind {
        MarkdownKind::Text(text) | MarkdownKind::InlineCode(text) => out.push_str(text),
        MarkdownKind::SoftBreak | MarkdownKind::HardBreak => out.push('\n'),
        MarkdownKind::TaskMarker(checked) => out.push_str(if *checked { "☑ " } else { "☐ " }),
        MarkdownKind::FootnoteReference(name) => {
            out.push('[');
            out.push_str(name);
            out.push(']');
        }
        MarkdownKind::Rule => {}
        MarkdownKind::CodeBlock { text, .. } => out.push_str(text),
        MarkdownKind::Container(_) => {
            for child in &node.children {
                inline_text(child, out);
            }
        }
    }
}

fn render_markdown_block(node: &markdown::MarkdownNode, depth: usize, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    match &node.kind {
        MarkdownKind::Container(tag) => match tag {
            dsh_ui_prelude::markdown::Tag::Heading { level, .. } => {
                let mut text = String::new();
                for child in &node.children {
                    inline_text(child, &mut text);
                }
                let size = match level {
                    dsh_ui_prelude::markdown::HeadingLevel::H1 => 20.0,
                    dsh_ui_prelude::markdown::HeadingLevel::H2 => 17.0,
                    _ => 15.0,
                };
                div()
                    .text_size(px(size))
                    .line_height(px(size + 8.0))
                    .font_weight(gpui_weight_medium())
                    .child(text)
                    .into_any_element()
            }
            dsh_ui_prelude::markdown::Tag::CodeBlock(_) => div().into_any_element(),
            dsh_ui_prelude::markdown::Tag::BlockQuote(_) => {
                let mut column = div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .pl(px(8.0))
                    .border_l(px(2.0))
                    .border_color(p.alias_border_l3)
                    .text_color(p.alias_label_secondary);
                for child in &node.children {
                    column = column.child(render_markdown_block(child, depth + 1, cx));
                }
                column.into_any_element()
            }
            dsh_ui_prelude::markdown::Tag::List(first) => {
                let mut column = div().flex().flex_col().gap(px(2.0));
                let mut index = first.unwrap_or(1);
                for child in &node.children {
                    let ordered = first.is_some();
                    let marker = if ordered {
                        let marker = format!("{index}.");
                        index += 1;
                        marker
                    } else {
                        "•".to_owned()
                    };
                    let mut text = String::new();
                    for inline in &child.children {
                        inline_text(inline, &mut text);
                    }
                    column = column.child(
                        div()
                            .flex()
                            .gap(px(6.0))
                            .child(div().flex_none().w(px(18.0)).child(marker))
                            .child(div().min_w_0().child(text)),
                    );
                }
                column.into_any_element()
            }
            dsh_ui_prelude::markdown::Tag::Item => {
                let mut text = String::new();
                for child in &node.children {
                    inline_text(child, &mut text);
                }
                div().child(text).into_any_element()
            }
            dsh_ui_prelude::markdown::Tag::Paragraph => {
                let mut text = String::new();
                for child in &node.children {
                    inline_text(child, &mut text);
                }
                div()
                    .text_size(px(14.0))
                    .line_height(px(22.0))
                    .child(text)
                    .into_any_element()
            }
            _ => {
                let mut text = String::new();
                for child in &node.children {
                    inline_text(child, &mut text);
                }
                if text.trim().is_empty() {
                    div().into_any_element()
                } else {
                    div()
                        .text_size(px(14.0))
                        .line_height(px(22.0))
                        .child(text)
                        .into_any_element()
                }
            }
        },
        MarkdownKind::CodeBlock { text, .. } => div()
            .p(px(10.0))
            .rounded(px(radius::SM))
            .bg(p.alias_bg_module_platform)
            .text_size(px(12.0))
            .line_height(px(18.0))
            .font_family(cx.theme().typography.code_family.clone())
            .child(text.clone())
            .into_any_element(),
        MarkdownKind::Rule => div().h(px(0.5)).bg(p.alias_border_l2).into_any_element(),
        _ => {
            let mut text = String::new();
            inline_text(node, &mut text);
            div().child(text).into_any_element()
        }
    }
}

// ---------------------------------------------------------------------------
// Dialogs.
// ---------------------------------------------------------------------------

/// Modal chrome: centered panel over the dimmed backdrop, width min(480px,
/// 100vw - 32px).
fn dialog_panel(
    id: &'static str,
    title: SharedString,
    description: Option<SharedString>,
    body: AnyElement,
    footer: Option<AnyElement>,
    on_close: Rc<dyn Fn(&mut Window, &mut App)>,
    cx: &App,
) -> AnyElement {
    let p = cx.theme().palette;
    let close = on_close.clone();
    let mut panel = div()
        .id(id)
        .flex()
        .flex_col()
        .gap(px(12.0))
        .w(px(480.0))
        .p(px(16.0))
        .rounded(px(radius::LG))
        .bg(p.alias_bg_layer_3)
        .border(px(0.5))
        .border_color(p.alias_border_l2)
        .shadow_lg()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(14.0))
                        .line_height(px(20.0))
                        .font_weight(gpui_weight_medium())
                        .child(title),
                )
                .child(
                    div()
                        .id(ElementId::Name(SharedString::from(format!(
                            "dialog-close-{id}"
                        ))))
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(20.0))
                        .rounded(px(radius::XS))
                        .cursor_pointer()
                        .text_color(p.alias_label_tertiary)
                        .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                        .child("✕")
                        .on_click(move |_, window, cx| close(window, cx)),
                ),
        );
    if let Some(description) = description {
        panel = panel.child(
            div()
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(p.alias_label_tertiary)
                .child(description),
        );
    }
    panel = panel.child(body);
    if let Some(footer) = footer {
        panel = panel.child(div().flex().justify_end().gap(px(8.0)).child(footer));
    }
    div()
        .absolute()
        .size_full()
        .top(px(0.0))
        .left(px(0.0))
        .flex()
        .items_center()
        .justify_center()
        .bg(p.alias_bg_mask_1)
        .child(panel)
        .into_any_element()
}

fn source_failure_text(failure: &SourceFailure, language: &str) -> String {
    locales::message(language, failure.key(), &[])
}

fn render_sources_dialog<R: PluginMarketRemote + 'static, P: RegistryProbe + 'static>(
    view: &DiscoverView<R, P>,
    state: &DiscoverState,
    window: &mut Window,
    cx: &mut Context<DiscoverView<R, P>>,
) -> AnyElement {
    let p = cx.theme().palette;
    let language = view.language();
    let controller = view.controller.clone();
    let git = is_git_market_index_source_address(&state.draft);
    let close: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |_, _| controller.toggle_sources());

    let mut body = div().flex().flex_col().gap(px(12.0)).min_w_0();

    // The configured sources.
    if !state.indexes.is_empty() {
        let mut list = div().flex().flex_col();
        for index in &state.indexes {
            let label = index_label(index, |text| view.resolve(text));
            let remove_controller = view.controller.clone();
            let url = index.url.clone();
            list = list.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .py(px(8.0))
                    .border_b(px(0.5))
                    .border_color(p.alias_border_l2)
                    .child(
                        div()
                            .flex()
                            .flex_1()
                            .flex_col()
                            .gap(px(2.0))
                            .min_w_0()
                            .child(
                                div()
                                    .text_size(px(14.0))
                                    .line_height(px(20.0))
                                    .font_weight(gpui_weight_medium())
                                    .child(label),
                            )
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .line_height(px(18.0))
                                    .text_color(p.alias_label_tertiary)
                                    .child(index.url.clone()),
                            )
                            .when_some(index.error.as_ref(), |row, error| {
                                row.child(
                                    div()
                                        .text_size(px(12.0))
                                        .line_height(px(18.0))
                                        .text_color(p.alias_state_error_primary)
                                        .child(error.clone()),
                                )
                            }),
                    )
                    .child(small_button(
                        ElementId::Name(SharedString::from(format!("source-remove-{}", index.url))),
                        ButtonVariant::Ghost,
                        !state.saving,
                        view.t("removeSource"),
                        move |_, _| remove_controller.remove_source(&url),
                        cx,
                    )),
            );
        }
        body = body.child(list);
    }

    // The add form.
    let mut form = div().flex().flex_col().gap(px(8.0));
    let edit = view.controller.clone();
    let draft_value = state.draft.clone();
    form = form.child(render_field(
        view.t("sourceUrl"),
        &draft_value,
        if git {
            view.t("sourceRepositoryPlaceholder")
        } else {
            view.t("sourcePlaceholder")
        },
        state.saving,
        view.ui.draft_focus.is_focused(window),
        &view.ui.draft_focus,
        cx,
        move |text| edit.edit_draft(&text),
    ));
    if git {
        let edit = view.controller.clone();
        form = form.child(render_field(
            view.t("sourcePath"),
            &state.source_options.path,
            view.t("sourcePathPlaceholder"),
            state.saving,
            view.ui.path_focus.is_focused(window),
            &view.ui.path_focus,
            cx,
            move |text| edit.edit_source_options(Some(&text), None),
        ));
        let edit = view.controller.clone();
        form = form.child(render_field(
            view.t("sourceRef"),
            &state.source_options.git_ref,
            view.t("sourceDefaultRef"),
            state.saving,
            view.ui.ref_focus.is_focused(window),
            &view.ui.ref_focus,
            cx,
            move |text| edit.edit_source_options(None, Some(&text)),
        ));
    }
    let add = view.controller.clone();
    form = form.child(
        div().flex().justify_end().child(
            small_button(
                "source-add",
                ButtonVariant::Primary,
                !state.saving && !state.draft.trim().is_empty(),
                view.t("addSource"),
                move |_, _| add.add_source(),
                cx,
            )
            .child(icon("plus-outline").size(13.0)),
        ),
    );
    body = body.child(form);

    if let Some(failure) = &state.source_failure {
        body = body.child(
            div()
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(p.alias_state_error_primary)
                .child(source_failure_text(failure, &language)),
        );
    }
    body = body.child(warn_notice(view.t("sourcesTrust"), cx));

    dialog_panel(
        "sources-dialog",
        view.t("sourcesTitle"),
        Some(view.t("sourcesDescription")),
        body.into_any_element(),
        None,
        close,
        cx,
    )
}

/// A labeled single-line text field of the sources dialog: 13px/20px medium
/// label over a 28px input. Editing is append/backspace at the caret end;
/// selection and mid-string editing ride the integration input seat
/// documented in the unit README.
fn render_field(
    label: SharedString,
    value: &str,
    placeholder: SharedString,
    disabled: bool,
    focused: bool,
    focus: &FocusHandle,
    cx: &App,
    on_edit: impl Fn(String) + 'static,
) -> AnyElement {
    let p = cx.theme().palette;
    let shown: SharedString = if value.is_empty() {
        placeholder
    } else {
        value.to_owned().into()
    };
    let focus_click = focus.clone();
    let focus_key = focus.clone();
    let field_id = ElementId::Name(SharedString::from(format!("field-{label}")));
    let value = value.to_owned();
    div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .text_size(px(13.0))
                .line_height(px(20.0))
                .font_weight(gpui_weight_medium())
                .child(label),
        )
        .child(
            div()
                .id(field_id)
                .flex()
                .items_center()
                .h(px(28.0))
                .px(px(8.0))
                .rounded(px(radius::SM))
                .border(px(0.5))
                .border_color(if focused {
                    p.alias_border_selected
                } else {
                    p.alias_border_l3
                })
                .text_size(px(13.0))
                .line_height(px(18.0))
                .track_focus(&focus_key)
                .tab_index(0)
                .focus_ring(cx)
                .cursor_text()
                .when(disabled, |el| el.opacity(0.4))
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .when(value.is_empty(), |el| el.text_color(p.alias_label_tertiary))
                        .child(shown),
                )
                .on_click(move |_, window, _| {
                    if !disabled {
                        window.focus(&focus_click);
                    }
                })
                .on_key_down(move |event: &KeyDownEvent, window, cx| {
                    if disabled {
                        return;
                    }
                    let key = &event.keystroke.key;
                    if key == "backspace" {
                        let mut text = value.to_owned();
                        text.pop();
                        on_edit(text);
                        let _ = cx;
                    } else if key == "escape" {
                        window.blur();
                    } else if let Some(chars) = &event.keystroke.key_char {
                        if !event.keystroke.modifiers.control && !event.keystroke.modifiers.platform
                        {
                            let mut text = value.to_owned();
                            text.push_str(chars);
                            on_edit(text);
                            let _ = cx;
                        }
                    }
                }),
        )
        .into_any_element()
}

fn render_confirm_dialog<R: PluginMarketRemote + 'static, P: RegistryProbe + 'static>(
    view: &DiscoverView<R, P>,
    _window: &mut Window,
    cx: &mut Context<DiscoverView<R, P>>,
) -> AnyElement {
    let p = cx.theme().palette;
    let Some(choice) = view.ui.confirming.clone() else {
        return div().into_any_element();
    };
    let title = entry_title(&choice.entry, |text| view.resolve(text));
    let this = cx.weak_entity();
    let cancel: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |_, cx| {
        this.update(cx, |view, cx| view.cancel_install(cx)).ok();
    });

    let mut body = div().flex().flex_col().gap(px(12.0)).min_w_0();
    body = body.child(
        div()
            .flex()
            .items_center()
            .gap(px(14.0))
            .child(view.render_icon_frame(choice.entry.icon.as_deref(), cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .flex_col()
                    .gap(px(2.0))
                    .min_w_0()
                    .child(
                        div()
                            .text_size(px(14.0))
                            .line_height(px(20.0))
                            .font_weight(gpui_weight_medium())
                            .child(title.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .text_color(p.alias_label_tertiary)
                            .child(choice.version.version.version.clone()),
                    ),
            ),
    );

    let mut facts = div().flex().flex_col();
    if let Some(author) = &choice.entry.author {
        facts = facts.child(fact_row(view.t("factAuthor"), author.clone().into(), cx));
    }
    for item in source_facts(&choice.entry.name, &choice.version) {
        facts = facts.child(fact_row_code(
            view.t(item.key()),
            item.value().to_owned(),
            cx,
        ));
    }
    body = body.child(facts);

    if !choice.version.compatibility.is_compatible() {
        body = body.child(warn_notice(view.t("exempted"), cx));
    }
    body = body.child(warn_notice(view.t("installTrust"), cx));

    let this_cancel = cx.weak_entity();
    let this_confirm = cx.weak_entity();
    let footer = div()
        .flex()
        .gap(px(8.0))
        .child(small_button(
            "confirm-cancel",
            ButtonVariant::Outline,
            true,
            view.t("cancel"),
            move |_, cx| {
                this_cancel
                    .update(cx, |view, cx| view.cancel_install(cx))
                    .ok();
            },
            cx,
        ))
        .child(small_button(
            "confirm-install",
            ButtonVariant::Primary,
            true,
            view.t("install"),
            move |window, cx| {
                this_confirm
                    .update(cx, |view, cx| view.confirm_install(window, cx))
                    .ok();
            },
            cx,
        ))
        .into_any_element();
    let _ = this_confirm;

    dialog_panel(
        "confirm-dialog",
        view.t_args("confirmTitle", &[("name", &title)]),
        None,
        body.into_any_element(),
        Some(footer),
        cancel,
        cx,
    )
}

fn fact_row(label: SharedString, value: SharedString, cx: &App) -> AnyElement {
    fact_row_value(label, div().child(value).into_any_element(), cx)
}

fn fact_row_value(label: SharedString, value: AnyElement, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.0))
        .min_h(px(44.0))
        .py(px(8.0))
        .px(px(2.0))
        .border_b(px(0.5))
        .border_color(p.alias_border_l2)
        .child(
            div()
                .flex_none()
                .text_size(px(13.0))
                .line_height(px(20.0))
                .text_color(p.alias_label_secondary)
                .child(label),
        )
        .child(
            div()
                .min_w_0()
                .text_size(px(13.0))
                .line_height(px(20.0))
                .child(value),
        )
        .into_any_element()
}

fn fact_row_code(label: SharedString, value: String, cx: &App) -> AnyElement {
    let p = cx.theme().palette;
    fact_row_value(
        label,
        div()
            .px(px(6.0))
            .py(px(2.0))
            .rounded(px(4.0))
            .bg(p.alias_bg_module_platform)
            .text_size(px(12.0))
            .font_family(cx.theme().typography.code_family.clone())
            .child(value)
            .into_any_element(),
        cx,
    )
}
