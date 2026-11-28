//! GPUI render adapters for the General settings components.
//!
//! These functions translate the JSX trees one node at a time while keeping
//! interaction state outside the tree. Slot/factory composition is represented
//! by already rendered `AnyElement` children; object-layer behavior remains in
//! the sibling modules.

use std::rc::Rc;

use dsh_client_ui_primitives::units::u129a::{ButtonKind, ButtonSize, button, switch};
use dsh_ui_prelude::{
    ActiveTheme, Elevation, FocusRing, Locale, Platform,
    gpui::{
        AnyElement, App, ClickEvent, Context, Div, FontWeight, MouseButton, Render, ScrollHandle,
        SharedString, Stateful, Window, prelude::*,
    },
    metrics::{radius, sidebar},
};
use dsh_ui_prelude::{components, div, icon, px};

use crate::units::u158a::types::DesktopUpdateChannel;
use crate::units::u158b::desktop_channel_source::{
    ChannelNotice, ChannelNoticeOutcome, DesktopChannelSnapshot,
};
use crate::units::u158b::host_release::{HostReleasePromptModel, ReleaseTransition};
use crate::units::u158b::shell_runtime::ConnectionIndicatorState;
use crate::units::u158b::update_indicator::{DesktopUpdateBadgeModel, DesktopUpdateIndicatorModel};
use crate::units::u158c::{
    SettingsDocumentState, SettingsDocumentStatus, SettingsSectionRow, copy, copy_with,
    resolved_active_id,
};

/// Callback used by native controls.
pub type UiAction = Rc<dyn Fn(&mut Window, &mut App)>;
/// Boolean control action.
pub type BoolAction = Rc<dyn Fn(bool, &mut Window, &mut App)>;
/// Channel selection action.
pub type ChannelAction = Rc<dyn Fn(DesktopUpdateChannel, &mut Window, &mut App)>;
/// Section selection action.
pub type SectionAction = Rc<dyn Fn(String, &mut Window, &mut App)>;

fn with_alpha(mut color: dsh_ui_prelude::gpui::Rgba, alpha: f32) -> dsh_ui_prelude::gpui::Rgba {
    color.a *= alpha;
    color
}

struct TextTooltip(SharedString);

impl Render for TextTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .rounded(px(radius::SM))
            .max_w(px(360.0))
            .px(px(8.0))
            .py(px(4.0))
            .text_size(px(12.0))
            .line_height(px(18.0))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .child(self.0.clone())
    }
}

fn keyboard_click(element: Stateful<Div>, action: UiAction) -> Stateful<Div> {
    element.on_key_down(move |event, window, cx| {
        if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
            cx.stop_propagation();
            action(window, cx);
        }
    })
}

/// Render the version embedded by the client build; partial builds without
/// metadata omit the row.
pub fn render_current_version_row(version: Option<&str>, locale: Locale, cx: &App) -> Option<Div> {
    let version = version?;
    let p = cx.theme().palette;
    Some(
        div()
            .py(px(16.0))
            .text_size(px(14.0))
            .line_height(px(22.0))
            .text_color(p.alias_label_primary)
            .whitespace_normal()
            .child(copy_with(
                locale,
                "general.currentVersion",
                &[("version", version.to_owned())],
            )),
    )
}

/// Render the developer-tool toggle row (`DeveloperToolsRow.module.css`).
pub fn render_developer_tools_row(
    enabled: bool,
    busy: bool,
    failed: bool,
    set_enabled: BoolAction,
    locale: Locale,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let label = copy(locale, "developerTools.title");
    let toggle_action = set_enabled.clone();
    let control = switch(
        "developer-tools-switch",
        enabled,
        (!busy).then_some(move |next: bool, window: &mut Window, cx: &mut App| {
            toggle_action(next, window, cx);
        }),
        cx,
    );
    let key_action = set_enabled.clone();
    let control = control.on_key_down(move |event, window, cx| {
        if !busy && !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
            cx.stop_propagation();
            key_action(!enabled, window, cx);
        }
    });
    let mut text = div()
        .child(
            div()
                .text_size(px(14.0))
                .line_height(px(20.0))
                .text_color(p.alias_label_primary)
                .child(label),
        )
        .child(
            div()
                .mt(px(4.0))
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(p.alias_label_secondary)
                .child(copy(locale, "developerTools.description")),
        );
    if failed {
        text = text.child(
            div()
                .mt(px(4.0))
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(p.alias_state_error_primary)
                .child(copy(locale, "developerTools.error")),
        );
    }
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(24.0))
        .py(px(16.0))
        .border_b(px(0.5))
        .border_color(p.alias_border_l2)
        .child(text)
        .child(control)
}

/// Actions bound by the channel row's owner.
#[derive(Clone)]
pub struct DesktopChannelRowActions {
    pub set_open: BoolAction,
    pub select: ChannelAction,
}

/// Render the Desktop-only channel control. `open` is local view state because
/// the oracle owns it with `useState`; the integration entity supplies it here.
pub fn render_desktop_channel_row(
    snapshot: &DesktopChannelSnapshot,
    open: bool,
    actions: DesktopChannelRowActions,
    locale: Locale,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let busy =
        snapshot.pending.is_some() || snapshot.state.as_ref().is_some_and(|state| state.changing);
    let channel = snapshot
        .pending
        .or_else(|| snapshot.state.as_ref().and_then(|state| state.channel));
    let channel_label = match channel {
        None => copy(locale, "desktop.channel.unavailable"),
        Some(DesktopUpdateChannel::Stable) => copy(locale, "desktop.channel.stable"),
        Some(DesktopUpdateChannel::Nightly) => copy(locale, "desktop.channel.nightly"),
    };
    let mut text = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .flex_1()
        .min_w_0()
        .pr(px(48.0))
        .child(
            div()
                .text_size(px(14.0))
                .line_height(px(22.0))
                .text_color(p.alias_label_primary)
                .child(copy(locale, "desktop.channel.title")),
        )
        .child(
            div()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(p.alias_label_tertiary)
                .child(copy(locale, "desktop.channel.description")),
        );
    if snapshot.failed
        || snapshot
            .state
            .as_ref()
            .is_some_and(|state| state.error.is_some())
    {
        text = text.child(
            div()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(p.alias_state_error_primary)
                .child(copy(
                    locale,
                    if snapshot.failed {
                        "desktop.channel.readError"
                    } else {
                        "desktop.channel.error"
                    },
                )),
        );
    }

    let glyph = if busy {
        icon("loading-outline").size(14.0)
    } else {
        icon("chevron-down-outline").size(14.0)
    };
    let disabled = busy || snapshot.state.is_none();
    let toggle = actions.set_open.clone();
    let mut selector = div()
        .id("desktop-channel-selector")
        .flex()
        .flex_none()
        .items_center()
        .gap(px(12.0))
        .h(px(36.0))
        .px(px(14.0))
        .rounded(px(radius::MD))
        .bg(p.alias_bg_module_platform)
        .text_size(px(14.0))
        .line_height(px(22.0))
        .text_color(p.alias_label_primary)
        .child(channel_label)
        .child(glyph);
    if disabled {
        selector = selector.opacity(0.5);
    } else {
        selector = selector
            .tab_index(0)
            .cursor_pointer()
            .focus_ring(cx)
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
            .on_click(move |_, window, cx| toggle(!open, window, cx));
        let key_open = actions.set_open.clone();
        selector = selector.on_key_down(move |event, window, cx| {
            if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                key_open(!open, window, cx);
            }
        });
    }

    let mut anchor = div().relative().child(selector);
    if open && !disabled {
        let mut items = div()
            .id("desktop-channel-menu")
            .absolute()
            .top(px(40.0))
            .right_0()
            .min_w(px(148.0))
            .p(px(4.0))
            .flex()
            .flex_col()
            .rounded(px(radius::MD))
            .bg(p.menu_surface_fill)
            .shadow(cx.theme().elevation_soft(p.alias_border_l3))
            .text_size(px(14.0))
            .line_height(px(22.0))
            .text_color(p.alias_label_primary);
        for (index, item_channel, key) in [
            (
                0usize,
                DesktopUpdateChannel::Stable,
                "desktop.channel.stable",
            ),
            (
                1usize,
                DesktopUpdateChannel::Nightly,
                "desktop.channel.nightly",
            ),
        ] {
            let selected = channel == Some(item_channel);
            let close = actions.set_open.clone();
            let select = actions.select.clone();
            let item = div()
                .id(("desktop-channel-item", index))
                .flex()
                .items_center()
                .h(px(32.0))
                .px(px(10.0))
                .rounded(px(radius::SM))
                .cursor_pointer()
                .when(selected, |item| item.bg(p.alias_interactive_bg_hover))
                .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                .child(copy(locale, key))
                .on_click(move |_, window, cx| {
                    close(false, window, cx);
                    select(item_channel, window, cx);
                });
            items = items.child(item);
        }
        anchor = anchor.child(items);
    }

    div()
        .flex()
        .items_center()
        .gap(px(8.0))
        .py(px(16.0))
        .border_b(px(0.5))
        .border_color(p.alias_border_l2)
        .child(text)
        .child(anchor)
}

/// Toast presentation model for one channel notice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DesktopChannelToastModel {
    pub sequence: u64,
    pub text: String,
    pub hold_ms: u64,
    pub success: bool,
    pub details_label: Option<String>,
}

/// Exact toast copy/tone/hold decision.
pub fn desktop_channel_toast_model(
    notice: Option<ChannelNotice>,
    locale: Locale,
) -> Option<DesktopChannelToastModel> {
    let notice = notice?;
    let outcome_key = match notice.outcome {
        ChannelNoticeOutcome::Configuration => "desktop.channel.result.configuration",
        ChannelNoticeOutcome::Applied => "desktop.channel.result.applied",
        ChannelNoticeOutcome::Save => "desktop.channel.result.save",
        ChannelNoticeOutcome::Format => "desktop.channel.result.format",
        ChannelNoticeOutcome::Permission => "desktop.channel.result.permission",
        ChannelNoticeOutcome::Apply => "desktop.channel.result.apply",
        ChannelNoticeOutcome::Uncertain => "desktop.channel.result.uncertain",
    };
    Some(DesktopChannelToastModel {
        sequence: notice.sequence,
        text: copy(locale, outcome_key),
        hold_ms: if notice.outcome == ChannelNoticeOutcome::Configuration {
            10_000
        } else {
            3_000
        },
        success: notice.outcome == ChannelNoticeOutcome::Applied,
        details_label: (notice.outcome == ChannelNoticeOutcome::Configuration)
            .then(|| copy(locale, "desktop.channel.details")),
    })
}

/// Render the latest channel save result outside Settings. Lifetime timing is
/// owned by the overlay entity, which must call `dismiss` after `hold_ms` plus
/// the shared 1000ms toast fade.
pub fn render_desktop_channel_toast(
    model: Option<&DesktopChannelToastModel>,
    open_configuration: UiAction,
    cx: &App,
) -> Option<Div> {
    let model = model?;
    let p = cx.theme().palette;
    let icon_name = if model.success {
        "check-circle-outline"
    } else {
        "warning-outline"
    };
    let mut row = div()
        .flex()
        .items_center()
        .gap(px(10.0))
        .max_w(px(640.0))
        .px(px(16.0))
        .py(px(12.0))
        .rounded(px(radius::LG))
        .bg(p.alias_toast_bg)
        .text_color(p.alias_toast_label)
        .text_size(px(14.0))
        .line_height(px(22.0))
        .shadow(cx.theme().elevation_prominent(p.alias_border_l2))
        .child(icon(icon_name).size(14.0).color(if model.success {
            p.alias_state_success_primary
        } else {
            p.alias_state_warn_label
        }))
        .child(model.text.clone());
    if let Some(label) = &model.details_label {
        let action = open_configuration.clone();
        row = row.child(
            div()
                .id("desktop-channel-toast-details")
                .cursor_pointer()
                .text_color(p.alias_link)
                .hover(|style| style.underline())
                .child(label.clone())
                .on_click(move |_, window, cx| action(window, cx)),
        );
    }
    Some(row)
}

/// Render update status with connection-indicator geometry and brand-blue labels.
pub fn render_desktop_update_indicator(
    model: Option<&DesktopUpdateIndicatorModel>,
    on_open: UiAction,
    cx: &App,
) -> Option<Stateful<Div>> {
    let model = model?;
    let p = cx.theme().palette;
    let brand = p.alias_brand_primary_new_colorprimary_new_color;
    let glyph: AnyElement = if model.error {
        div()
            .size(px(6.0))
            .rounded_full()
            .bg(brand)
            .into_any_element()
    } else if model.busy {
        icon("loading-outline").size(14.0).into_any_element()
    } else {
        icon("download-outline").size(14.0).into_any_element()
    };
    let mut label = div().child(model.label.clone());
    if model.progress {
        label = label.min_w(px(34.0)).text_right();
    }
    let action = on_open.clone();
    let mut control = div()
        .id("desktop-update-indicator")
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.0))
        .h(px(28.0))
        .px(px(8.0))
        .border_1()
        .border_color(with_alpha(brand, 0.20))
        .rounded(px(radius::SM))
        .bg(with_alpha(brand, 0.08))
        .text_size(px(12.0))
        .font_weight(FontWeight::MEDIUM)
        .line_height(px(18.0))
        .text_color(brand)
        .whitespace_nowrap()
        .child(
            div()
                .flex()
                .flex_none()
                .size(px(14.0))
                .items_center()
                .justify_center()
                .child(glyph),
        )
        .child(label);
    if model.disabled {
        control = control.opacity(0.65);
    } else {
        control = control
            .cursor_pointer()
            .focus_ring(cx)
            .tab_index(0)
            .on_click(move |_, window, cx| action(window, cx));
        let key_action = on_open.clone();
        control = keyboard_click(control, key_action);
    }
    let tooltip: SharedString = model.tooltip.clone().into();
    Some(control.tooltip(move |_, cx| cx.new(|_| TextTooltip(tooltip.clone())).into()))
}

/// Render the non-interactive brand-blue notification dot on the sidebar
/// expand button. The returned element is the dot itself; the toggle owner
/// positions it at inset-inline-end 2px/top 2px.
pub fn render_desktop_update_badge(
    model: Option<&DesktopUpdateBadgeModel>,
    cx: &App,
) -> Option<Stateful<Div>> {
    let model = model?;
    let p = cx.theme().palette;
    let brand = p.alias_brand_primary_new_colorprimary_new_color;
    let tooltip: SharedString = model.tooltip.clone().into();
    Some(
        div()
            .id("desktop-update-badge")
            .size(px(6.0))
            .rounded_full()
            .bg(brand)
            .tooltip(move |_, cx| cx.new(|_| TextTooltip(tooltip.clone())).into()),
    )
}

/// Render the open-document action only after Host metadata confirms document
/// availability. The owner entity must invoke `SettingsDocumentStore::load` on mount.
pub fn render_settings_document_action(
    state: &SettingsDocumentState,
    open_document: UiAction,
    locale: Locale,
    cx: &App,
) -> Option<Div> {
    if state.status != SettingsDocumentStatus::Ready {
        return None;
    }
    let p = cx.theme().palette;
    let mut row = div().flex().min_w_0().items_center().gap(px(8.0));
    if state.error.is_some() {
        row = row.child(
            div()
                .max_w(px(180.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(12.0))
                .line_height(px(18.0))
                .text_color(p.alias_state_error_primary)
                .child(copy(locale, "openDocument.error")),
        );
    }
    let action = open_document.clone();
    row = row.child(button(
        "settings-open-document",
        ButtonKind::Outline,
        ButtonSize::Small,
        copy(locale, "openDocument"),
        (!state.opening)
            .then_some(move |_: &ClickEvent, window: &mut Window, cx: &mut App| action(window, cx)),
        cx,
    ));
    Some(row)
}

/// Render the General section content column from already composed feature items.
pub fn render_general_section(items: Vec<AnyElement>) -> Div {
    div().flex().flex_col().w_full().children(items)
}

fn render_transition(transition: &ReleaseTransition, cx: &App) -> Div {
    let p = cx.theme().palette;
    let (from_color, to_color, line_color) = if transition.done {
        (
            p.alias_label_tertiary,
            p.alias_label_primary,
            p.alias_state_success_primary,
        )
    } else {
        (
            p.alias_label_primary,
            p.alias_label_tertiary,
            p.alias_label_tertiary,
        )
    };
    div()
        .flex()
        .items_center()
        .gap(px(12.0))
        .text_size(px(13.0))
        .line_height(px(20.0))
        .child(
            div()
                .flex_none()
                .text_color(p.alias_label_secondary)
                .child(transition.label.clone()),
        )
        .child(
            div()
                .min_w_0()
                .font_family("monospace")
                .whitespace_normal()
                .text_color(from_color)
                .child(transition.from.clone()),
        )
        .child(
            div()
                .relative()
                .flex_none()
                .w(px(56.0))
                .h(px(1.0))
                .border_t_1()
                .border_color(line_color)
                .child(
                    div()
                        .absolute()
                        .right(px(-2.0))
                        .top(px(-7.0))
                        .text_color(line_color)
                        .child(icon("chevron-right-outline").size(12.0)),
                ),
        )
        .child(
            div()
                .min_w_0()
                .font_family("monospace")
                .whitespace_normal()
                .text_color(to_color)
                .child(transition.to.clone()),
        )
}

/// Render the Host release-change reload confirmation dialog overlay.
pub fn render_host_release_prompt(
    model: Option<&HostReleasePromptModel>,
    dismiss: UiAction,
    reload: UiAction,
    cx: &App,
) -> Option<Div> {
    let model = model?;
    let theme = cx.theme();
    let p = theme.palette;
    let close = dismiss.clone();
    let footer = div()
        .flex()
        .justify_end()
        .gap(px(8.0))
        .child(button(
            "host-release-later",
            ButtonKind::Outline,
            ButtonSize::Medium,
            model.later.clone(),
            Some(move |_: &ClickEvent, window: &mut Window, cx: &mut App| close(window, cx)),
            cx,
        ))
        .child(button(
            "host-release-reload",
            ButtonKind::Primary,
            ButtonSize::Medium,
            model.reload.clone(),
            Some(move |_: &ClickEvent, window: &mut Window, cx: &mut App| reload(window, cx)),
            cx,
        ));
    let transitions = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(render_transition(&model.service, cx))
        .child(render_transition(&model.page, cx));
    Some(
        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(p.alias_bg_mask_1)
            .child(
                div()
                    .id("host-release-prompt")
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .w(px(480.0))
                    .max_w_full()
                    .p(px(16.0))
                    .rounded(px(radius::LG))
                    .bg(p.alias_bg_layer_3)
                    .border(px(0.5))
                    .border_color(p.alias_border_l2)
                    .shadow(theme.elevation_prominent(p.alias_border_l2))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .line_height(px(20.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.alias_label_primary)
                            .child(model.title.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .line_height(px(20.0))
                            .text_color(p.alias_label_tertiary)
                            .child(model.description.clone()),
                    )
                    .child(transitions)
                    .child(footer),
            ),
    )
}

/// Trigger row content: icon and, in the wide column, localized label.
pub fn render_trigger_content(wide: bool, locale: Locale, cx: &App) -> Div {
    let p = cx.theme().palette;
    let mut content = div()
        .flex()
        .items_center()
        .gap(px(sidebar::LABEL_GAP))
        .min_w_0()
        .text_color(p.alias_label_primary)
        .child(icon("settings-outline").size(if wide { 16.0 } else { 18.0 }));
    if wide {
        content = content.child(
            div()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(copy(locale, "trigger")),
        );
    }
    content
}

/// Panel title text seat.
pub fn render_header_content(locale: Locale) -> Div {
    div().child(copy(locale, "title"))
}

/// Close button's visually-hidden label text seat. Native accessibility uses
/// the label directly, but the composition slot still renders this content.
pub fn render_close_label(locale: Locale) -> Div {
    div().child(copy(locale, "close"))
}

/// Fallback nav glyph by section id; unknown ids fall back to the settings gear.
pub fn nav_icon_glyph(section_id: &str) -> &'static str {
    match section_id {
        "account" => "user-outline",
        "models" => "data-outline",
        "agent-presets" => "agent-preset-outline",
        "plugins" => "personalization-outline",
        "archived-sessions" => "archive-outline",
        "remote-connection" => "remote-connection-outline",
        _ => "settings-outline",
    }
}

/// Inputs needed to render the settings modal panel. Slot content arrives as
/// native elements because the registry/renderer lane owns composition.
pub struct SettingsPanelContent {
    pub rows: Vec<SettingsSectionRow>,
    pub requested_active_id: Option<String>,
    pub header: AnyElement,
    pub actions: Vec<AnyElement>,
    pub close_label: AnyElement,
    pub active_section: Option<AnyElement>,
    pub section_icons: Vec<(String, AnyElement)>,
    pub nav_scroll: ScrollHandle,
    pub options_scroll: ScrollHandle,
}

/// Render the centered settings modal. Geometry follows
/// `SettingsRoot.module.css`: 824×min(800, viewport-48) panel, 212px nav rail,
/// independent nav/options scrollers, 54px header, and the narrow Linux/browser
/// horizontal-strip adaptation below 768px.
pub fn render_settings_panel(
    content: SettingsPanelContent,
    on_select: SectionAction,
    on_close: UiAction,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let viewport = window.viewport_size();
    let viewport_w = f32::from(viewport.width);
    let viewport_h = f32::from(viewport.height);
    let narrow = viewport_w < 768.0 && cx.theme().platform == Platform::Linux;
    let active = resolved_active_id(content.requested_active_id.as_deref(), &content.rows)
        .map(str::to_owned);
    let mut section_icons = content.section_icons;

    let mut nav_list = div().flex().flex_col().gap(px(4.0)).min_h_0();
    for (index, row) in content.rows.iter().enumerate() {
        let selected = active.as_deref() == Some(row.id.as_str());
        let select = on_select.clone();
        let id = row.id.clone();
        let supplied_icon = section_icons
            .iter()
            .position(|(icon_id, _)| icon_id == &row.id);
        let icon_element: AnyElement = if let Some(position) = supplied_icon {
            section_icons.remove(position).1
        } else {
            icon(nav_icon_glyph(&row.id)).size(16.0).into_any_element()
        };
        nav_list = nav_list.child(
            div()
                .id(("settings-nav", index))
                .flex()
                .items_center()
                .gap(px(8.0))
                .h(px(40.0))
                .py(px(9.0))
                .pl(px(12.0))
                .pr(px(16.0))
                .rounded(px(radius::MD))
                .cursor_pointer()
                .tab_index(0)
                .focus_ring(cx)
                .text_size(px(14.0))
                .line_height(px(22.0))
                .text_color(p.alias_label_primary)
                .when(selected, |item| item.bg(p.specific_sidebar_nav_item_active))
                .when(!selected, |item| {
                    item.hover(move |style| style.bg(p.alias_interactive_bg_hover))
                })
                .when(narrow, |item| {
                    item.flex_none()
                        .justify_center()
                        .min_w(px(108.0))
                        .px(px(14.0))
                        .py(px(0.0))
                })
                .child(div().flex().flex_none().child(icon_element))
                .child(components::truncated(row.label.clone()))
                .on_click(move |_, window, cx| select(id.clone(), window, cx)),
        );
    }

    let nav_title = div()
        .px(px(12.0))
        .pl(px(24.0))
        .pt(px(22.0))
        .pb(px(8.0))
        .text_size(px(16.0))
        .line_height(px(24.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.alias_label_primary)
        .child(content.header);

    let close = on_close.clone();
    let close_control = div()
        .id("settings-close")
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(28.0))
        .rounded(px(radius::SM))
        .cursor_pointer()
        .tab_index(0)
        .focus_ring(cx)
        .text_color(p.alias_label_primary)
        .hover(move |style| style.bg(p.alias_interactive_bg_hover))
        .child(icon("close-outline").size(14.0))
        .on_click(move |_, window, cx| close(window, cx));
    let close_control = keyboard_click(close_control, on_close.clone());

    let header = div()
        .flex()
        .items_start()
        .justify_between()
        .gap(px(8.0))
        .h(px(54.0))
        .pt(px(20.0))
        .pr(px(14.0))
        .pb(px(8.0))
        .pl(px(10.0))
        .child(
            div()
                .min_w_0()
                .flex()
                .items_center()
                .justify_end()
                .gap(px(8.0))
                .ml_auto()
                .children(content.actions),
        )
        .child(close_control);

    let options_body: AnyElement = match content.active_section {
        Some(element) => element,
        None => div().into_any_element(),
    };
    let options = div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .pr(px(24.0))
        .pb(px(24.0))
        .child(components::scroll_area(
            "settings-options-scroll",
            &content.options_scroll,
            Elevation::L2,
            options_body,
            cx,
        ));

    let (nav_scroller, horizontal_nav) = if narrow {
        (None, Some(nav_list))
    } else {
        (
            Some(div().flex_1().min_h_0().child(components::scroll_area(
                "settings-nav-scroll",
                &content.nav_scroll,
                Elevation::L2,
                nav_list,
                cx,
            ))),
            None,
        )
    };
    let nav = div()
        .flex()
        .flex_none()
        .flex_col()
        .min_w_0()
        .min_h_0()
        .pt(px(10.0))
        .px(px(12.0))
        .children(nav_scroller);

    let panel_body = if narrow {
        div()
            .flex()
            .flex_col()
            .size_full()
            .child(
                div()
                    .flex()
                    .items_start()
                    .justify_between()
                    .child(nav_title)
                    .child(header),
            )
            .child(
                div()
                    .id("settings-nav-strip")
                    .flex_none()
                    .overflow_x_scroll()
                    .pt(px(12.0))
                    .px(px(16.0))
                    .pb(px(14.0))
                    .children(horizontal_nav),
            )
            .child(options)
    } else {
        div()
            .flex()
            .size_full()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_none()
                    .w(px(212.0))
                    .min_h_0()
                    .child(nav_title)
                    .child(nav),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .min_h_0()
                    .child(header)
                    .child(options),
            )
    };

    let panel = if narrow {
        div()
            .id("settings-panel")
            .size_full()
            .overflow_hidden()
            .bg(p.alias_bg_layer_2)
            .child(panel_body)
    } else {
        let width = 824.0f32.min((viewport_w - 48.0).max(0.0));
        let height = 800.0f32.min((viewport_h - 48.0).max(0.0));
        div()
            .id("settings-panel")
            .w(px(width))
            .h(px(height))
            .max_w_full()
            .rounded(px(radius::PANEL))
            .overflow_hidden()
            .bg(p.alias_bg_layer_2)
            .shadow(cx.theme().elevation_prominent(p.alias_border_l1))
            .child(panel_body)
    };
    let close_mask = on_close.clone();
    div()
        .id("settings-overlay")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(p.alias_bg_mask_1)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            close_mask(window, cx);
        })
        .child(panel.on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        }))
}

/// Sidebar-foot trigger fallback chrome. Slot-provided launcher content is an
/// integration concern; this is the oracle's fallback button geometry.
pub fn render_settings_trigger_fallback(
    wide: bool,
    open: bool,
    trigger_content: AnyElement,
    on_open: UiAction,
    locale: Locale,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let action = on_open.clone();
    let control = div()
        .id("settings-trigger")
        .flex()
        .items_center()
        .rounded(px(radius::MD))
        .text_size(px(14.0))
        .line_height(px(22.0))
        .text_color(p.alias_label_primary)
        .when(wide, |element| {
            element
                .flex_1()
                .min_w_0()
                .gap(px(sidebar::LABEL_GAP))
                .h(px(42.0))
                .px(px(sidebar::ROW_PADDING - sidebar::PAINT_INSET))
        })
        .when(!wide, |element| {
            element.flex_none().justify_center().size(px(36.0))
        })
        .when(open, |element| element.bg(p.alias_interactive_bg_hover))
        .cursor_pointer()
        .tab_index(0)
        .focus_ring(cx)
        .hover(move |style| style.bg(p.alias_interactive_bg_hover))
        .child(trigger_content)
        .on_click(move |_, window, cx| action(window, cx));
    let control = keyboard_click(control, on_open);
    let tooltip: SharedString = copy(locale, "trigger").into();
    control.tooltip(move |_, cx| cx.new(|_| TextTooltip(tooltip.clone())).into())
}

/// Render the compact connection pill beside the trigger. This is a narrow
/// facade for the shared `ConnectionIndicator` primitive until its owner lane
/// lands; update priority logic remains in `shell_runtime`.
pub fn render_connection_indicator(
    state: Option<ConnectionIndicatorState>,
    reconnect: UiAction,
    locale: Locale,
    cx: &App,
) -> Option<Stateful<Div>> {
    let state = state?;
    let p = cx.theme().palette;
    let (label, color) = match state {
        ConnectionIndicatorState::Connecting => (
            copy(locale, "connection.connecting"),
            p.alias_label_secondary,
        ),
        ConnectionIndicatorState::Disconnected => (
            copy(locale, "connection.error"),
            p.alias_state_error_primary,
        ),
        ConnectionIndicatorState::Recovered => {
            (copy(locale, "connection.connected"), p.alias_brand_primary)
        }
    };
    let action = reconnect.clone();
    Some(
        div()
            .id("settings-connection-indicator")
            .flex()
            .items_center()
            .gap(px(4.0))
            .px(px(8.0))
            .py(px(3.0))
            .rounded(px(radius::PILL))
            .bg(p.alias_interactive_bg_hover)
            .text_size(px(12.0))
            .line_height(px(18.0))
            .text_color(color)
            .cursor_pointer()
            .child(label)
            .on_click(move |_, window, cx| action(window, cx)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u158b::desktop_channel_source::ChannelNotice;

    #[test]
    fn channel_notice_copy_tone_and_hold_match_oracle() {
        let applied = desktop_channel_toast_model(
            Some(ChannelNotice {
                sequence: 7,
                outcome: ChannelNoticeOutcome::Applied,
            }),
            Locale::En,
        )
        .unwrap();
        assert_eq!(applied.text, "Update channel changed");
        assert_eq!(applied.hold_ms, 3_000);
        assert!(applied.success);
        assert_eq!(applied.details_label, None);

        let configuration = desktop_channel_toast_model(
            Some(ChannelNotice {
                sequence: 8,
                outcome: ChannelNoticeOutcome::Configuration,
            }),
            Locale::En,
        )
        .unwrap();
        assert_eq!(configuration.hold_ms, 10_000);
        assert!(!configuration.success);
        assert_eq!(configuration.details_label.as_deref(), Some("View details"));
    }

    #[test]
    fn nav_icon_fallbacks_match_oracle() {
        assert_eq!(nav_icon_glyph("account"), "user-outline");
        assert_eq!(nav_icon_glyph("models"), "data-outline");
        assert_eq!(nav_icon_glyph("agent-presets"), "agent-preset-outline");
        assert_eq!(nav_icon_glyph("plugins"), "personalization-outline");
        assert_eq!(nav_icon_glyph("archived-sessions"), "archive-outline");
        assert_eq!(
            nav_icon_glyph("remote-connection"),
            "remote-connection-outline"
        );
        assert_eq!(nav_icon_glyph("unknown"), "settings-outline");
    }
}
