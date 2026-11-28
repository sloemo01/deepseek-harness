//! GPUI presentations for Desktop updates, channel feedback, the current
//! version row, and the Host release-change prompt.

use std::collections::BTreeMap;

use dsh_ui_prelude::gpui::{
    AnyElement, App, Div, FocusHandle, FontWeight, MouseButton, ScrollHandle, Stateful, Window,
    prelude::*,
};
use dsh_ui_prelude::metrics::radius;
use dsh_ui_prelude::{ActiveTheme, Elevation, Locale, Platform, components, div, icon, px};

use super::composition::SettingsSectionRegistry;
use super::desktop_channel_source::DesktopChannelSnapshot;
use super::host_release::{ClientReleaseChange, transition_text};
use crate::units::u158a::types::{
    DesktopChannelError, DesktopUpdateChannel, DesktopUpdateFailureKind, DesktopUpdatePhase,
    DesktopUpdatePresentation, DesktopUpdateView,
};
use crate::units::u158a::{
    Dispatch, Gesture, NAV_RAIL_WIDTH, PANEL_MAX_HEIGHT, PANEL_WIDTH, SettingsDocumentState,
    SettingsDocumentStatus, SettingsSectionRow, copy, interactive_row,
};

fn number_text(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

pub fn interpolate(template: &str, values: &[(&str, String)]) -> String {
    let mut output = template.to_owned();
    for (name, value) in values {
        output = output.replace(&format!("{{{name}}}"), value);
    }
    output
}

fn failure_key(failure: DesktopUpdateFailureKind) -> &'static str {
    match failure {
        DesktopUpdateFailureKind::Configuration => "desktop.update.configurationFailed",
        DesktopUpdateFailureKind::Check => "desktop.update.checkFailed",
        DesktopUpdateFailureKind::CheckNetwork => "desktop.update.checkNetworkFailed",
        DesktopUpdateFailureKind::Download => "desktop.update.downloadFailed",
        DesktopUpdateFailureKind::DownloadNetwork => "desktop.update.downloadNetworkFailed",
        DesktopUpdateFailureKind::DownloadSpace => "desktop.update.downloadSpaceFailed",
        DesktopUpdateFailureKind::DownloadPermission => "desktop.update.downloadPermissionFailed",
        DesktopUpdateFailureKind::DownloadBusy => "desktop.update.downloadBusyFailed",
        DesktopUpdateFailureKind::Install => "desktop.update.installFailed",
        DesktopUpdateFailureKind::InstallNetwork => "desktop.update.installNetworkFailed",
        DesktopUpdateFailureKind::StopFailed => "desktop.update.stopFailed",
        DesktopUpdateFailureKind::TasksChanged => "desktop.update.tasksChanged",
        DesktopUpdateFailureKind::TasksUnavailable => "desktop.update.tasksUnavailable",
        DesktopUpdateFailureKind::FullscreenTimeout => "desktop.update.fullscreenTimeout",
    }
}

fn channel_error_key(error: DesktopChannelError) -> &'static str {
    match error {
        DesktopChannelError::Read => "desktop.update.configuration.read",
        DesktopChannelError::Format => "desktop.update.configuration.format",
        DesktopChannelError::Channel => "desktop.update.configuration.channel",
        DesktopChannelError::Cleanup => "desktop.update.configuration.cleanup",
    }
}

/// Exact label/detail selection of `DesktopUpdateIndicator.tsx`.
pub fn update_copy(state: &DesktopUpdatePresentation, locale: Locale) -> (String, String) {
    if let Some(error) = state.configuration_error {
        return (
            copy(locale, "desktop.channel.unavailable").to_owned(),
            copy(locale, channel_error_key(error)).to_owned(),
        );
    }
    let label = match state.phase {
        DesktopUpdatePhase::Idle => String::new(),
        DesktopUpdatePhase::Checking => copy(locale, "desktop.update.checking").to_owned(),
        DesktopUpdatePhase::Available => copy(locale, "desktop.update.available").to_owned(),
        DesktopUpdatePhase::Downloading => interpolate(
            copy(locale, "desktop.update.progress"),
            &[("percent", number_text(state.percent.unwrap_or(0.0)))],
        ),
        DesktopUpdatePhase::Verifying => copy(locale, "desktop.update.verifying").to_owned(),
        DesktopUpdatePhase::Installing => copy(locale, "desktop.update.installing").to_owned(),
        DesktopUpdatePhase::Ready => copy(locale, "desktop.update.ready").to_owned(),
        DesktopUpdatePhase::Error => copy(locale, "desktop.update.retry").to_owned(),
    };
    if matches!(
        state.phase,
        DesktopUpdatePhase::Checking
            | DesktopUpdatePhase::Verifying
            | DesktopUpdatePhase::Installing
    ) {
        return (label.clone(), state.version.clone().unwrap_or(label));
    }
    if state.phase == DesktopUpdatePhase::Error {
        return (
            label,
            copy(
                locale,
                failure_key(state.failure.unwrap_or(DesktopUpdateFailureKind::Install)),
            )
            .to_owned(),
        );
    }
    if state.phase == DesktopUpdatePhase::Downloading && state.version.is_some() {
        return (
            label,
            interpolate(
                copy(locale, "desktop.update.downloadDetail"),
                &[
                    ("percent", number_text(state.percent.unwrap_or(0.0))),
                    ("version", state.version.clone().unwrap_or_default()),
                ],
            ),
        );
    }
    let Some(version) = &state.version else {
        return (label.clone(), label);
    };
    let detail = interpolate(
        copy(locale, "desktop.update.versionDetail"),
        &[("label", label.clone()), ("version", version.clone())],
    );
    (label, detail)
}

fn visible_update(view: &DesktopUpdateView) -> bool {
    view.failed
        || view.presentation.as_ref().is_some_and(|state| {
            state.phase != DesktopUpdatePhase::Idle || state.configuration_error.is_some()
        })
}

/// Brand-blue Desktop update status beside the settings trigger.
pub fn render_desktop_update_indicator(
    wide: bool,
    hidden: bool,
    view: &DesktopUpdateView,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Option<Stateful<Div>> {
    if !wide || hidden || !visible_update(view) {
        return None;
    }
    let p = cx.theme().palette;
    let retry = copy(locale, "desktop.update.retry").to_owned();
    let (copy_label, detail) = view
        .presentation
        .as_ref()
        .map(|state| update_copy(state, locale))
        .unwrap_or_else(|| (retry.clone(), retry.clone()));
    let label = if view.failed { retry } else { copy_label };
    let error = view.failed
        || view.presentation.as_ref().is_some_and(|state| {
            state.phase == DesktopUpdatePhase::Error || state.configuration_error.is_some()
        });
    let busy = view.opening
        || view.presentation.as_ref().is_some_and(|state| {
            state.configuration_error.is_none()
                && matches!(
                    state.phase,
                    DesktopUpdatePhase::Checking
                        | DesktopUpdatePhase::Downloading
                        | DesktopUpdatePhase::Verifying
                        | DesktopUpdatePhase::Installing
                )
        });
    let click = dispatch.clone();
    Some(
        div()
            .id("desktop-update-indicator")
            .flex()
            .items_center()
            .gap(px(4.0))
            .max_w(px(128.0))
            .px(px(6.0))
            .py(px(3.0))
            .rounded(px(radius::PILL))
            .bg(p.alias_interactive_bg_hover)
            .text_size(px(12.0))
            .line_height(px(16.0))
            .text_color(if error {
                p.alias_state_error_primary
            } else {
                p.alias_brand_primary
            })
            .cursor_pointer()
            .on_click(move |_, window, cx| click(Gesture::OpenDesktopUpdate, window, cx))
            .child(if error {
                icon("warning-outline")
                    .size(12.0)
                    .color(p.alias_state_error_primary)
            } else if busy {
                icon("loading-outline")
                    .size(12.0)
                    .color(p.alias_brand_primary)
            } else {
                icon("download-outline")
                    .size(12.0)
                    .color(p.alias_brand_primary)
            })
            .child(components::truncated(label))
            .tooltip(move |_window, cx| {
                cx.new(|_| crate::units::u158b::views::TextTooltip(detail.clone()))
                    .into()
            }),
    )
}

/// Non-interactive collapsed-sidebar update badge.
pub fn render_desktop_update_badge(
    view: &DesktopUpdateView,
    connection_disconnected: bool,
    locale: Locale,
    cx: &App,
) -> Option<Stateful<Div>> {
    let installing = view
        .presentation
        .as_ref()
        .is_some_and(|state| state.phase == DesktopUpdatePhase::Installing);
    if (connection_disconnected && !installing) || !visible_update(view) {
        return None;
    }
    let p = cx.theme().palette;
    let retry = copy(locale, "desktop.update.retry").to_owned();
    let (label, detail) = view
        .presentation
        .as_ref()
        .map(|state| update_copy(state, locale))
        .unwrap_or_else(|| (retry.clone(), retry.clone()));
    let label = if view.failed { retry } else { label };
    Some(
        div()
            .id("desktop-update-badge")
            .size(px(8.0))
            .rounded(px(radius::PILL))
            .bg(
                if view.failed
                    || view.presentation.as_ref().is_some_and(|state| {
                        state.phase == DesktopUpdatePhase::Error
                            || state.configuration_error.is_some()
                    })
                {
                    p.alias_state_error_primary
                } else {
                    p.alias_brand_primary
                },
            )
            .tooltip(move |_window, cx| {
                cx.new(|_| TextTooltip(format!("{label}: {detail}"))).into()
            }),
    )
}

/// Selector and menu for the shell-owned update channel.
pub fn render_desktop_channel_row(
    snapshot: &DesktopChannelSnapshot,
    menu_open: bool,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let busy =
        snapshot.pending.is_some() || snapshot.state.as_ref().is_some_and(|state| state.changing);
    let channel = snapshot
        .pending
        .or_else(|| snapshot.state.as_ref().and_then(|state| state.channel));
    let selected_label = match channel {
        Some(DesktopUpdateChannel::Stable) => copy(locale, "desktop.channel.stable"),
        Some(DesktopUpdateChannel::Nightly) => copy(locale, "desktop.channel.nightly"),
        None => copy(locale, "desktop.channel.unavailable"),
    };
    let toggle = dispatch.clone();
    let mut selector = div()
        .id("desktop-channel-selector")
        .flex()
        .items_center()
        .gap(px(6.0))
        .min_w(px(112.0))
        .h(px(32.0))
        .px(px(10.0))
        .rounded(px(radius::MD))
        .border_1()
        .border_color(p.alias_border_l1)
        .bg(p.alias_bg_layer_2)
        .text_size(px(13.0))
        .text_color(p.alias_label_primary)
        .when(busy || snapshot.state.is_none(), |style| {
            style.opacity(0.55)
        })
        .when(!(busy || snapshot.state.is_none()), |style| {
            style.cursor_pointer().on_click(move |_, window, cx| {
                toggle(Gesture::ToggleDesktopChannelMenu, window, cx)
            })
        })
        .child(selected_label)
        .child(if busy {
            icon("loading-outline").size(13.0)
        } else {
            icon("chevron-down-outline").size(13.0)
        });
    if menu_open && !busy && snapshot.state.is_some() {
        let mut menu = div()
            .absolute()
            .right_0()
            .top(px(36.0))
            .flex()
            .flex_col()
            .min_w(px(140.0))
            .rounded(px(radius::MD))
            .border_1()
            .border_color(p.alias_border_l1)
            .bg(p.alias_bg_layer_2)
            .shadow(cx.theme().elevation_soft(p.alias_border_l1))
            .py(px(4.0));
        for (index, item, label) in [
            (
                0usize,
                DesktopUpdateChannel::Stable,
                copy(locale, "desktop.channel.stable"),
            ),
            (
                1usize,
                DesktopUpdateChannel::Nightly,
                copy(locale, "desktop.channel.nightly"),
            ),
        ] {
            let choose = dispatch.clone();
            let selected = channel == Some(item);
            menu = menu.child(
                div()
                    .id(("desktop-channel-choice", index))
                    .h(px(30.0))
                    .px(px(10.0))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .cursor_pointer()
                    .text_color(if selected {
                        p.alias_brand_primary
                    } else {
                        p.alias_label_primary
                    })
                    .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                    .on_click(move |_, window, cx| {
                        choose(Gesture::SelectDesktopChannel(item), window, cx)
                    })
                    .child(label),
            );
        }
        selector = selector.child(menu);
    }

    let mut text = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .gap(px(3.0))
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
            .and_then(|state| state.error)
            .is_some()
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
    div()
        .relative()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .py(px(14.0))
        .border_b(px(0.5))
        .border_color(p.alias_border_l2)
        .child(text)
        .child(selector)
}

/// Latest channel operation feedback outside Settings.
pub fn render_desktop_channel_toast(
    snapshot: &DesktopChannelSnapshot,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Option<Div> {
    let notice = snapshot.notice?;
    let p = cx.theme().palette;
    let dismiss = dispatch.clone();
    let mut actions = div().flex().items_center().gap(px(8.0));
    if notice.outcome == super::desktop_channel_source::ChannelNoticeOutcome::Configuration {
        let open = dispatch.clone();
        actions = actions.child(
            div()
                .id("desktop-channel-toast-details")
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(radius::SM))
                .bg(p.alias_interactive_bg_hover)
                .cursor_pointer()
                .text_color(p.alias_label_primary)
                .on_click(move |_, window, cx| open(Gesture::OpenDesktopUpdate, window, cx))
                .child(copy(locale, "desktop.channel.details")),
        );
    }
    actions = actions.child(
        div()
            .id("desktop-channel-toast-dismiss")
            .px(px(6.0))
            .cursor_pointer()
            .text_color(p.alias_label_secondary)
            .on_click(move |_, window, cx| {
                dismiss(Gesture::DismissChannelNotice(notice.sequence), window, cx)
            })
            .child("×"),
    );
    Some(
        div()
            .absolute()
            .right(px(20.0))
            .bottom(px(20.0))
            .flex()
            .items_center()
            .gap(px(10.0))
            .max_w(px(420.0))
            .px(px(12.0))
            .py(px(9.0))
            .rounded(px(radius::MD))
            .bg(p.alias_bg_layer_2)
            .border_1()
            .border_color(
                if notice.outcome == super::desktop_channel_source::ChannelNoticeOutcome::Applied {
                    p.alias_brand_primary
                } else {
                    p.alias_state_warn_primary
                },
            )
            .shadow(cx.theme().elevation_soft(p.alias_border_l1))
            .text_size(px(13.0))
            .text_color(p.alias_label_primary)
            .child(copy(locale, notice.outcome.locale_key()))
            .child(actions),
    )
}

/// Exact row shape: one localized `general.currentVersion` string, omitted by
/// the caller when compiled build metadata is unavailable.
pub fn render_current_version_row(version: &str, locale: Locale, cx: &App) -> Div {
    let p = cx.theme().palette;
    div()
        .py(px(14.0))
        .border_b(px(0.5))
        .border_color(p.alias_border_l2)
        .text_size(px(14.0))
        .line_height(px(22.0))
        .text_color(p.alias_label_primary)
        .child(interpolate(
            copy(locale, "general.currentVersion"),
            &[("version", version.to_owned())],
        ))
}

/// Host release-change reload/restart confirmation with service/page transitions.
pub fn render_host_release_prompt(
    change: &ClientReleaseChange,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    let p = theme.palette;
    let unknown = copy(locale, "hostRelease.unknown");
    let (service_from, service_to) =
        transition_text(change.previous.as_ref(), change.host.as_ref(), unknown);
    let (page_from, page_to) = transition_text(change.page.as_ref(), change.host.as_ref(), unknown);
    let transition = |label: &'static str, from: String, to: String, done: bool| {
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .w(px(64.0))
                    .text_size(px(12.0))
                    .text_color(p.alias_label_tertiary)
                    .child(label),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(if done {
                        p.alias_label_tertiary
                    } else {
                        p.alias_label_primary
                    })
                    .child(from),
            )
            .child(div().w(px(28.0)).h(px(1.0)).bg(if done {
                p.alias_brand_primary
            } else {
                p.alias_border_l1
            }))
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(if done {
                        p.alias_label_primary
                    } else {
                        p.alias_label_tertiary
                    })
                    .child(to),
            )
    };
    let later = dispatch.clone();
    let reload = dispatch.clone();
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(p.alias_bg_mask_1)
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(14.0))
                .w(px(460.0))
                .p(px(20.0))
                .rounded(px(radius::LG))
                .bg(p.alias_bg_layer_2)
                .shadow(theme.elevation_prominent(p.alias_border_l1))
                .child(
                    div()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.alias_label_primary)
                        .child(copy(locale, "hostRelease.title")),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .line_height(px(20.0))
                        .text_color(p.alias_label_secondary)
                        .child(copy(locale, "hostRelease.description")),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(transition(
                            copy(locale, "hostRelease.service"),
                            service_from,
                            service_to,
                            true,
                        ))
                        .child(transition(
                            copy(locale, "hostRelease.page"),
                            page_from,
                            page_to,
                            false,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .justify_end()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("host-release-later")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(radius::SM))
                                .bg(p.alias_interactive_bg_hover)
                                .cursor_pointer()
                                .text_size(px(13.0))
                                .text_color(p.alias_label_primary)
                                .on_click(move |_, window, cx| {
                                    later(Gesture::DismissReleasePrompt, window, cx)
                                })
                                .child(copy(locale, "hostRelease.later")),
                        )
                        .child(
                            div()
                                .id("host-release-reload")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(radius::SM))
                                .bg(p.alias_brand_primary)
                                .cursor_pointer()
                                .text_size(px(13.0))
                                .text_color(p.alias_label_on_color)
                                .on_click(move |_, window, cx| {
                                    reload(Gesture::ReloadPage, window, cx)
                                })
                                .child(copy(locale, "hostRelease.reload")),
                        ),
                ),
        )
}

/// Narrow browser-layout threshold. Native Windows and macOS chrome retain the
/// desktop rail exactly like the oracle's platform exclusions; Linux follows
/// the browser full-viewport composition below this width.
pub const NARROW_PANEL_VIEWPORT: f32 = 768.0;
const MODAL_FOCUS_SCAN_LIMIT: usize = 512;
const FRAME_OVERLAY_ADDITION: f32 = 20.0;
const MAC_FRAME_TOP_CLEARANCE: f32 = 48.0;
const WINDOWS_FRAME_TOP_CLEARANCE: f32 = 40.0;
const PANEL_VIEWPORT_AIR: f32 = 24.0;

pub fn uses_compact_panel(viewport_width: f32, platform: Platform) -> bool {
    platform == Platform::Linux && viewport_width < NARROW_PANEL_VIEWPORT
}

/// `--dsh-frame-overlay-top`: the native frame clearance plus the overlay's
/// 20px inset, reduced to 20px in native fullscreen and absent (therefore the
/// panel's own 24px minimum) for an ordinary Linux frame.
pub fn frame_overlay_top(platform: Platform, fullscreen: bool) -> f32 {
    match (platform, fullscreen) {
        (Platform::MacOs, true) | (Platform::Windows, true) => FRAME_OVERLAY_ADDITION,
        (Platform::MacOs, false) => MAC_FRAME_TOP_CLEARANCE + FRAME_OVERLAY_ADDITION,
        (Platform::Windows, false) => WINDOWS_FRAME_TOP_CLEARANCE + FRAME_OVERLAY_ADDITION,
        (Platform::Linux, _) => PANEL_VIEWPORT_AIR,
    }
}

/// `--dsh-frame-chrome-top`: only the custom Windows caption is excluded from
/// mask painting; fullscreen removes that exclusion.
pub fn frame_chrome_top(platform: Platform, fullscreen: bool) -> f32 {
    match (platform, fullscreen) {
        (Platform::Windows, false) => WINDOWS_FRAME_TOP_CLEARANCE,
        _ => 0.0,
    }
}

fn wide_panel_size(viewport_width: f32, viewport_height: f32, overlay_top: f32) -> (f32, f32) {
    let vertical_air = PANEL_VIEWPORT_AIR.max(overlay_top);
    (
        (viewport_width - 48.0).max(0.0).min(PANEL_WIDTH),
        (viewport_height - 2.0 * vertical_air)
            .max(0.0)
            .min(PANEL_MAX_HEIGHT),
    )
}

/// Focus handles owned by the shell for the modal layer. The nav map is pruned
/// to the currently registered rows on every open render, so its retention is
/// exactly the visible section roster rather than a cumulative id cache.
pub struct SettingsPanelFocus {
    pub panel: FocusHandle,
    pub title: FocusHandle,
    pub nav: BTreeMap<String, FocusHandle>,
}

impl SettingsPanelFocus {
    pub fn new(cx: &App) -> Self {
        Self {
            panel: cx.focus_handle().tab_stop(false),
            title: cx.focus_handle().tab_stop(false),
            nav: BTreeMap::new(),
        }
    }

    pub fn sync_rows(&mut self, rows: &[SettingsSectionRow], cx: &App) {
        self.nav
            .retain(|id, _| rows.iter().any(|row| row.id == *id));
        for row in rows {
            if !self.nav.contains_key(&row.id) {
                self.nav.insert(
                    row.id.clone(),
                    cx.focus_handle().tab_index(0).tab_stop(true),
                );
            }
        }
    }

    pub fn initial_focus(&self, active: Option<&str>) -> &FocusHandle {
        active
            .and_then(|id| self.nav.get(id))
            .unwrap_or(&self.title)
    }

    pub fn traversal_focus(&self, rows: &[SettingsSectionRow]) -> &FocusHandle {
        rows.first()
            .and_then(|row| self.nav.get(&row.id))
            .unwrap_or(&self.title)
    }
}

fn focus_last_within(
    panel_focus: &FocusHandle,
    first_focus: &FocusHandle,
    window: &mut Window,
    cx: &mut App,
) {
    first_focus.focus(window);
    let mut last = first_focus.clone();
    for _ in 0..MODAL_FOCUS_SCAN_LIMIT {
        let before = window.focused(cx);
        window.focus_next();
        let after = window.focused(cx);
        if after == before {
            break;
        }
        let Some(current) = after else {
            break;
        };
        if !panel_focus.contains_focused(window, cx) {
            break;
        }
        last = current;
    }
    last.focus(window);
}

fn cycle_modal_focus(
    panel_focus: &FocusHandle,
    first_focus: &FocusHandle,
    backward: bool,
    window: &mut Window,
    cx: &mut App,
) {
    if !panel_focus.contains_focused(window, cx) {
        first_focus.focus(window);
        return;
    }
    let before = window.focused(cx);
    if backward {
        window.focus_prev();
    } else {
        window.focus_next();
    }
    let after = window.focused(cx);
    if after != before && panel_focus.contains_focused(window, cx) {
        return;
    }
    if backward {
        focus_last_within(panel_focus, first_focus, window, cx);
    } else {
        first_focus.focus(window);
    }
}

fn nav_scroller(scroller: Stateful<Div>, handle: &ScrollHandle, compact: bool) -> Stateful<Div> {
    if compact {
        scroller.overflow_x_scroll().track_scroll(handle)
    } else {
        scroller.overflow_y_scroll().track_scroll(handle)
    }
}

/// Render the responsive settings dialog shell. GPUI does not yet expose ARIA
/// role primitives; the shell therefore implements the complete keyboard focus
/// lifetime explicitly and keeps the visually hidden close label in the tree
/// for the accessibility adapter boundary.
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
    viewport_height: f32,
    fullscreen: bool,
    focus: &SettingsPanelFocus,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Stateful<Div> {
    let theme = cx.theme();
    let p = theme.palette;
    let compact = uses_compact_panel(viewport_width, theme.platform);
    let overlay_top = frame_overlay_top(theme.platform, fullscreen);
    let chrome_top = frame_chrome_top(theme.platform, fullscreen);
    let (panel_width, panel_height) = wide_panel_size(viewport_width, viewport_height, overlay_top);
    let active = active_id
        .filter(|id| rows.iter().any(|r| r.id == *id))
        .or_else(|| rows.first().map(|r| r.id.as_str()));

    let close_mask = dispatch.clone();
    let close_esc = dispatch.clone();
    let panel_focus_key = focus.panel.clone();
    let traversal_focus_key = focus.traversal_focus(rows).clone();

    let mut nav_list = div()
        .flex()
        .gap(px(4.0))
        .when(compact, |d| {
            d.flex_row().px(px(16.0)).pt(px(12.0)).pb(px(14.0))
        })
        .when(!compact, |d| d.flex_col());
    for (idx, row) in rows.iter().enumerate() {
        let is_active = active == Some(row.id.as_str());
        if is_active {
            nav_scroll.scroll_to_item(idx);
        }
        let cell = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .h(px(40.0))
            .when(compact, |d| {
                d.flex_grow()
                    .flex_shrink_0()
                    .justify_center()
                    .min_w(px(108.0))
                    .px(px(14.0))
            })
            .when(!compact, |d| d.pl(px(12.0)).pr(px(16.0)))
            .rounded(px(radius::MD))
            .text_size(px(14.0))
            .line_height(px(22.0))
            .text_color(p.alias_label_primary)
            .when(is_active, |d| d.bg(p.specific_sidebar_nav_item_active))
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .child(
                icon(registry.icon_glyph(&row.id, is_active))
                    .size(16.0)
                    .color(p.alias_label_primary),
            )
            .child(
                div()
                    .when(compact, |d| d.flex_none())
                    .when(!compact, |d| d.flex_1().min_w_0())
                    .child(components::truncated(row.label.clone())),
            );

        let item = interactive_row(
            ("settings-nav", idx),
            cell,
            Gesture::SelectSection(row.id.clone()),
            dispatch,
            cx,
        );
        nav_list = nav_list.child(if let Some(handle) = focus.nav.get(&row.id) {
            item.track_focus(handle)
        } else {
            item
        });
    }
    let nav_list = nav_list.id("settings-nav-scroll");
    let nav_list = nav_scroller(
        if compact {
            nav_list.w_full()
        } else {
            nav_list.size_full()
        },
        nav_scroll,
        compact,
    );

    let mut header_actions = div()
        .flex()
        .min_w_0()
        .items_center()
        .justify_end()
        .gap(px(8.0))
        .ml_auto();
    if let Some(doc) = document
        && doc.status == SettingsDocumentStatus::Ready
    {
        if let Some(error) = &doc.error {
            header_actions = header_actions.child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_state_error_primary)
                    .child(error.clone()),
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
            .relative()
            .flex()
            .items_center()
            .justify_center()
            .size(px(28.0))
            .rounded(px(radius::SM))
            .text_color(p.alias_label_primary)
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .child(icon("close-outline").size(14.0))
            .child(
                div()
                    .absolute()
                    .size(px(1.0))
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .opacity(0.0)
                    .child(copy(locale, "close")),
            ),
        Gesture::Close,
        dispatch,
        cx,
    );

    let title = div()
        .flex_none()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_size(px(16.0))
        .line_height(px(24.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.alias_label_primary)
        .when(compact, |d| d.pt(px(22.0)).pl(px(16.0)))
        .when(!compact, |d| {
            d.pt(px(22.0)).pr(px(12.0)).pb(px(8.0)).pl(px(24.0))
        })
        .child(components::truncated(copy(locale, "title")))
        .track_focus(&focus.title);

    let header = div()
        .flex()
        .flex_none()
        .items_start()
        .justify_end()
        .gap(px(8.0))
        .when(compact, |d| {
            d.h_auto().pt(px(20.0)).pr(px(16.0)).pl(px(10.0))
        })
        .when(!compact, |d| {
            d.h(px(54.0))
                .pt(px(20.0))
                .pr(px(14.0))
                .pb(px(8.0))
                .pl(px(10.0))
        })
        .child(header_actions)
        .child(close_btn);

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
                    .child(title)
                    .child(header),
            )
            .child(div().flex_none().w_full().overflow_hidden().child(nav_list))
            .child(options)
    } else {
        let left_column = div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(NAV_RAIL_WIDTH))
            .h_full()
            .child(title)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px(px(12.0))
                    .pt(px(10.0))
                    .child(nav_list),
            );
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

    div()
        .id("settings-modal-overlay")
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .when(!compact, |d| d.items_center().justify_center().p(px(24.0)))
        .when(compact, |d| d.items_start().justify_start())
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            close_mask(Gesture::Close, window, cx);
        })
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .top(px(chrome_top))
                .bg(if compact {
                    p.alias_bg_layer_2
                } else {
                    p.alias_bg_mask_1
                }),
        )
        .child(
            div()
                .id("settings-modal-panel")
                .flex()
                .when(compact, |d| d.size_full().rounded(px(0.0)))
                .when(!compact, |d| {
                    d.w(px(panel_width))
                        .h(px(panel_height))
                        .max_w_full()
                        .max_h_full()
                        .rounded(px(radius::PANEL))
                })
                .overflow_hidden()
                .bg(p.alias_bg_layer_2)
                .shadow(theme.elevation_prominent(p.alias_border_l1))
                .track_focus(&focus.panel)
                .tab_group()
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .on_key_down(move |event, window, cx| {
                    if event.is_held {
                        return;
                    }
                    let key = event.keystroke.key.as_str();
                    let modifiers = event.keystroke.modifiers;
                    if key == "escape" && !modifiers.shift {
                        cx.stop_propagation();
                        close_esc(Gesture::Close, window, cx);
                    } else if key == "tab"
                        && !modifiers.control
                        && !modifiers.alt
                        && !modifiers.platform
                        && !modifiers.function
                    {
                        cx.stop_propagation();
                        cycle_modal_focus(
                            &panel_focus_key,
                            &traversal_focus_key,
                            modifiers.shift,
                            window,
                            cx,
                        );
                    }
                })
                .child(panel_body),
        )
}

pub struct TextTooltip(pub String);

impl Render for TextTooltip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .px(px(8.0))
            .py(px(4.0))
            .rounded(px(radius::SM))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .text_size(px(12.0))
            .line_height(px(18.0))
            .child(self.0.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u158a::types::DesktopChannelError;

    #[test]
    fn copy_classification_matches_oracle_priority() {
        let state = DesktopUpdatePresentation {
            phase: DesktopUpdatePhase::Error,
            failure: Some(DesktopUpdateFailureKind::DownloadNetwork),
            ..DesktopUpdatePresentation::idle()
        };
        let (label, detail) = update_copy(&state, Locale::En);
        assert_eq!(label, "Retry update");
        assert_eq!(
            detail,
            "Could not download the update. Check your connection and try again."
        );
        let configured = DesktopUpdatePresentation {
            configuration_error: Some(DesktopChannelError::Channel),
            ..DesktopUpdatePresentation::idle()
        };
        assert_eq!(
            update_copy(&configured, Locale::En).1,
            "Updates paused: channel must be nightly or stable"
        );
    }

    #[test]
    fn compact_layout_is_linux_only_below_the_oracle_threshold() {
        assert!(uses_compact_panel(767.0, Platform::Linux));
        assert!(!uses_compact_panel(768.0, Platform::Linux));
        assert!(!uses_compact_panel(390.0, Platform::MacOs));
        assert!(!uses_compact_panel(390.0, Platform::Windows));
    }

    #[test]
    fn wide_panel_size_caps_at_design_size_and_viewport_air() {
        assert_eq!(wide_panel_size(1_440.0, 900.0, 24.0), (824.0, 800.0));
        assert_eq!(wide_panel_size(500.0, 600.0, 24.0), (452.0, 552.0));
        assert_eq!(wide_panel_size(1_440.0, 900.0, 68.0), (824.0, 764.0));
        assert_eq!(wide_panel_size(24.0, 24.0, 24.0), (0.0, 0.0));
    }

    #[test]
    fn frame_overlay_matches_the_native_layout_contract() {
        assert_eq!(frame_overlay_top(Platform::MacOs, false), 68.0);
        assert_eq!(frame_overlay_top(Platform::Windows, false), 60.0);
        assert_eq!(frame_overlay_top(Platform::MacOs, true), 20.0);
        assert_eq!(frame_overlay_top(Platform::Linux, false), 24.0);
        assert_eq!(frame_chrome_top(Platform::Windows, false), 40.0);
        assert_eq!(frame_chrome_top(Platform::Windows, true), 0.0);
        assert_eq!(frame_chrome_top(Platform::MacOs, false), 0.0);
    }

    #[test]
    fn interpolates_oracle_templates_without_residual_names() {
        assert_eq!(
            interpolate(
                "{label}: {version}",
                &[("label", "Update".into()), ("version", "1".into())]
            ),
            "Update: 1"
        );
    }
}
