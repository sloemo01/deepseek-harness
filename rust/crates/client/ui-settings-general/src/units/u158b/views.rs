//! GPUI presentations for Desktop updates, channel feedback, the current
//! version row, and the Host release-change prompt.

use dsh_ui_prelude::gpui::{App, Div, FontWeight, MouseButton, Stateful, Window, prelude::*};
use dsh_ui_prelude::metrics::radius;
use dsh_ui_prelude::{ActiveTheme, Locale, components, div, icon, px};

use super::desktop_channel_source::DesktopChannelSnapshot;
use super::host_release::{ClientReleaseChange, transition_text};
use crate::units::u158a::types::{
    DesktopChannelError, DesktopUpdateChannel, DesktopUpdateFailureKind, DesktopUpdatePhase,
    DesktopUpdatePresentation, DesktopUpdateView,
};
use crate::units::u158a::{Dispatch, Gesture, copy};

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
        .child(dsh_ui_prelude::gpui::SharedString::from(
            crate::units::u158c::copy_with(
                locale,
                "general.currentVersion",
                &[("version", version.to_owned())],
            ),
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
