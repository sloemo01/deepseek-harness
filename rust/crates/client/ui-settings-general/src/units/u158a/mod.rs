//! Settings shell, navigation modal, and General section (`packages/client/ui-settings-general`).
//!
//! Renders the sidebar-foot settings trigger row, the centered 824×800 settings
//! modal with a 212px navigation rail and independently scrollable options pane,
//! the General section items (Developer Tools, Desktop Update Channel, Current
//! Version), the local settings-document header action, desktop update indicator,
//! connection indicator, and Host release change reload prompt.

pub mod locales;
pub mod stores;
pub mod types;

use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    AnyElement, App, Div, FontWeight, MouseButton, ScrollHandle, SharedString, Window, prelude::*,
};
use dsh_ui_prelude::metrics::{radius, sidebar};
use dsh_ui_prelude::{ActiveTheme, Elevation, FocusRing, Locale, components, div, icon, px};

pub use stores::*;

pub const LOCALE_NAMESPACE: &str = "settings";
pub const PANEL_WIDTH: f32 = 824.0;
pub const PANEL_MAX_HEIGHT: f32 = 800.0;
pub const NAV_RAIL_WIDTH: f32 = 212.0;
pub const TRIGGER_HEIGHT_WIDE: f32 = 42.0;
pub const TRIGGER_SIZE_RAIL: f32 = 36.0;
pub const RECOVERY_CONFIRMATION_MS: u64 = 2_000;
pub const CONNECTING_MIN_VISIBLE_MS: u64 = 800;

/// Map a settings section id to its sidebar navigation glyph.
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

pub fn copy(locale: Locale, key: &str) -> &'static str {
    locales::lookup(locale, key).expect("owned settings shell copy")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gesture {
    Open,
    Close,
    SelectSection(String),
    OpenSection(String),
    OpenOnboarding(String),
    OpenSettingsDocument,
    ToggleDeveloperTools(bool),
    SelectDesktopChannel(DesktopUpdateChannel),
    ToggleDesktopChannelMenu,
    DismissChannelNotice(u64),
    OpenDesktopUpdate,
    Reconnect,
    DismissReleasePrompt,
    ReloadPage,
}

pub type Dispatch = Rc<dyn Fn(Gesture, &mut Window, &mut App)>;

/// Effective shortcut presentation supplied by the shell's shortcut catalog.
/// `keys` are platform-formatted keycap tokens (including any Windows `+`
/// separator), while `aria` is the one-key ARIA shortcut spelling when valid.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SettingsShortcutPresentation {
    pub keys: Vec<String>,
    pub aria: Option<String>,
}

struct SettingsTriggerTooltip {
    label: SharedString,
    keys: Vec<String>,
    aria: Option<String>,
}

impl SettingsTriggerTooltip {
    /// Accessible bubble name in the same token order as the oracle Tooltip.
    pub fn accessibility_label(&self) -> String {
        let mut parts = vec![self.label.to_string()];
        if let Some(aria) = &self.aria {
            parts.push(aria.clone());
        }
        parts.join(" ")
    }
}

impl Render for SettingsTriggerTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let mut content = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .whitespace_nowrap()
            .child(self.label.clone());
        if !self.keys.is_empty() {
            let joined = self.keys.iter().any(|key| key == "+");
            let mut keycaps = div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(2.0))
                .text_size(px(11.0))
                .line_height(px(14.0));
            if joined {
                keycaps = keycaps
                    .h(px(16.0))
                    .px(px(4.0))
                    .rounded(px(4.0))
                    .bg(p.alias_tooltip_key_bg);
            }
            for key in &self.keys {
                if key == "+" {
                    keycaps = keycaps.child(div().flex_none().child(key.clone()));
                    continue;
                }
                let mut cap = div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .min_w(px(16.0))
                    .h(px(16.0))
                    .px(px(2.0))
                    .rounded(px(4.0));
                if !joined {
                    cap = cap.bg(p.alias_tooltip_key_bg);
                }
                keycaps = keycaps.child(cap.child(key.clone()));
            }
            content = content.child(keycaps);
        }
        div()
            .max_w(px(360.0))
            .px(px(7.0))
            .py(px(3.0))
            .rounded(px(radius::SM))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .text_size(px(13.0))
            .line_height(px(20.0))
            .child(content)
    }
}

fn interactive_row(
    id: impl Into<dsh_ui_prelude::gpui::ElementId>,
    body: Div,
    gesture: Gesture,
    dispatch: &Dispatch,
    cx: &App,
) -> dsh_ui_prelude::gpui::Stateful<Div> {
    let click = dispatch.clone();
    let key = dispatch.clone();
    let key_gesture = gesture.clone();
    body.id(id)
        .focusable()
        .tab_index(0)
        .focus_ring(cx)
        .cursor_pointer()
        .on_click(move |_, window, cx| click(gesture.clone(), window, cx))
        .on_key_down(move |event, window, cx| {
            if !event.is_held && matches!(event.keystroke.key.as_str(), "enter" | "space") {
                cx.stop_propagation();
                key(key_gesture.clone(), window, cx);
            }
        })
}

/// Render the sidebar-foot settings trigger button (wide row or 36×36 rail icon).
pub fn render_trigger(
    wide: bool,
    open: bool,
    shortcut: &SettingsShortcutPresentation,
    connection_indicator: Option<ConnectionIndicatorState>,
    desktop_update: &DesktopUpdateView,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let trigger_body = if wide {
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(sidebar::LABEL_GAP))
            .h(px(TRIGGER_HEIGHT_WIDE))
            .px(px(sidebar::ROW_PADDING - sidebar::PAINT_INSET))
            .rounded(px(radius::MD))
            .text_size(px(14.0))
            .line_height(px(22.0))
            .text_color(p.alias_label_primary)
            .when(open, |d| d.bg(p.alias_interactive_bg_hover))
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .child(
                icon("settings-outline")
                    .size(16.0)
                    .color(p.alias_label_primary),
            )
            .child(components::truncated(copy(locale, "trigger")))
    } else {
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(TRIGGER_SIZE_RAIL))
            .rounded(px(radius::MD))
            .text_color(p.alias_label_primary)
            .when(open, |d| d.bg(p.alias_interactive_bg_hover))
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .child(
                icon("settings-outline")
                    .size(16.0)
                    .color(p.alias_label_primary),
            )
    };

    let mut trigger_el = interactive_row(
        "settings-trigger",
        trigger_body,
        Gesture::Open,
        dispatch,
        cx,
    );
    if !open {
        let label = SharedString::from(copy(locale, "trigger"));
        let keys = shortcut.keys.clone();
        let aria = shortcut.aria.clone();
        trigger_el = trigger_el.tooltip(move |_, cx| {
            cx.new(|_| SettingsTriggerTooltip {
                label: label.clone(),
                keys: keys.clone(),
                aria: aria.clone(),
            })
            .into()
        });
    }

    let mut row = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(8.0))
        .when(wide, |d| d.w_full().my(px(4.0)))
        .when(!wide, |d| {
            d.w(px(TRIGGER_SIZE_RAIL)).mt(px(8.0)).mb(px(10.0))
        })
        .child(trigger_el);

    if wide {
        if let Some(conn) = connection_indicator {
            let (label, color) = match conn {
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
            let pill = div()
                .flex()
                .items_center()
                .gap(px(4.0))
                .px(px(8.0))
                .py(px(3.0))
                .rounded(px(radius::PILL))
                .bg(p.alias_interactive_bg_hover)
                .text_size(px(12.0))
                .text_color(color)
                .child(label);
            if conn == ConnectionIndicatorState::Disconnected {
                row = row.child(interactive_row(
                    "settings-reconnect",
                    pill,
                    Gesture::Reconnect,
                    dispatch,
                    cx,
                ));
            } else {
                row = row.child(pill);
            }
        } else if let Some(pres) = &desktop_update.presentation {
            if matches!(
                pres.phase,
                DesktopUpdatePhase::Available
                    | DesktopUpdatePhase::Downloading
                    | DesktopUpdatePhase::Ready
                    | DesktopUpdatePhase::Installing
            ) {
                row = row.child(interactive_row(
                    "settings-desktop-update",
                    div()
                        .px(px(8.0))
                        .py(px(3.0))
                        .rounded(px(radius::PILL))
                        .bg(p.alias_brand_primary)
                        .text_size(px(12.0))
                        .text_color(p.alias_label_on_color)
                        .child(pres.version.clone().unwrap_or_else(|| "Update".into())),
                    Gesture::OpenDesktopUpdate,
                    dispatch,
                    cx,
                ));
            }
        }
    }

    row
}

/// Render the centered 824×800 settings modal overlay with left nav rail and scrollable options body.
#[allow(clippy::too_many_arguments)]
pub fn render_settings_modal(
    rows: &[SettingsSectionRow],
    active_id: Option<&str>,
    section_icon: &dyn Fn(&str, bool) -> &'static str,
    document: Option<&SettingsDocumentState>,
    nav_scroll: &ScrollHandle,
    options_scroll: &ScrollHandle,
    active_section_body: AnyElement,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> dsh_ui_prelude::gpui::Stateful<Div> {
    let theme = cx.theme();
    let p = theme.palette;
    let active = active_id
        .filter(|id| rows.iter().any(|r| r.id == *id))
        .or_else(|| rows.first().map(|r| r.id.as_str()));

    let close_mask = dispatch.clone();
    let close_esc = dispatch.clone();

    let mut nav_list = div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .px(px(12.0))
        .pb(px(16.0));
    for (idx, row) in rows.iter().enumerate() {
        let is_active = active == Some(row.id.as_str());
        let cell = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .h(px(36.0))
            .px(px(10.0))
            .rounded(px(radius::SM))
            .text_size(px(14.0))
            .line_height(px(20.0))
            .text_color(if is_active {
                p.alias_label_primary
            } else {
                p.alias_label_secondary
            })
            .when(is_active, |d| {
                d.bg(p.alias_interactive_bg_hover)
                    .font_weight(FontWeight::MEDIUM)
            })
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .child(
                icon(section_icon(&row.id, is_active))
                    .size(16.0)
                    .color(if is_active {
                        p.alias_label_primary
                    } else {
                        p.alias_label_secondary
                    }),
            )
            .child(components::truncated(row.label.clone()));

        nav_list = nav_list.child(interactive_row(
            ("settings-nav", idx),
            cell,
            Gesture::SelectSection(row.id.clone()),
            dispatch,
            cx,
        ));
    }

    let mut header_actions = div().flex().items_center().gap(px(8.0));
    if let Some(doc) = document {
        if doc.status == SettingsDocumentStatus::Ready {
            let doc_btn = div()
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(radius::SM))
                .border_1()
                .border_color(p.alias_border_l1)
                .text_size(px(12.0))
                .text_color(p.alias_label_secondary)
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .child(copy(locale, "openDocument"));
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
            .flex()
            .items_center()
            .justify_center()
            .size(px(28.0))
            .rounded(px(radius::SM))
            .text_color(p.alias_label_secondary)
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .child(icon("close-outline").size(14.0)),
        Gesture::Close,
        dispatch,
        cx,
    );

    let left_column = div()
        .flex()
        .flex_col()
        .flex_none()
        .w(px(NAV_RAIL_WIDTH))
        .h_full()
        .border_r(px(0.5))
        .border_color(p.alias_border_l2)
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(px(56.0))
                .px(px(20.0))
                .text_size(px(16.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(p.alias_label_primary)
                .child(copy(locale, "title")),
        )
        .child(div().flex_1().min_h_0().child(components::scroll_area(
            "settings-nav-scroll",
            nav_scroll,
            Elevation::L2,
            nav_list,
            cx,
        )));

    let right_column =
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_end()
                    .gap(px(8.0))
                    .h(px(56.0))
                    .px(px(20.0))
                    .child(header_actions)
                    .child(close_btn),
            )
            .child(div().flex_1().min_h_0().px(px(24.0)).pb(px(24.0)).child(
                components::scroll_area(
                    "settings-options-scroll",
                    options_scroll,
                    Elevation::L2,
                    active_section_body,
                    cx,
                ),
            ));

    let panel = div()
        .id("settings-modal-panel")
        .flex()
        .w(px(PANEL_WIDTH))
        .h(px(PANEL_MAX_HEIGHT))
        .max_w_full()
        .max_h_full()
        .rounded(px(radius::PANEL))
        .overflow_hidden()
        .bg(p.alias_bg_layer_2)
        .shadow(theme.elevation_prominent(p.alias_border_l1))
        .on_mouse_down(MouseButton::Left, |_, _, cx| {
            cx.stop_propagation();
        })
        .on_key_down(move |event, window, cx| {
            if !event.is_held && event.keystroke.key == "escape" {
                cx.stop_propagation();
                close_esc(Gesture::Close, window, cx);
            }
        })
        .child(left_column)
        .child(right_column);

    div()
        .id("settings-modal-overlay")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .p(px(24.0))
        .bg(p.alias_bg_mask_1)
        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
            close_mask(Gesture::Close, window, cx);
        })
        .child(panel)
}

/// Render the General section column containing feature-owned items + Developer Tools,
/// optional Desktop Channel row, and Current Version row.
pub fn render_general_section(
    feature_items: impl IntoIterator<Item = AnyElement>,
    developer_tools_enabled: bool,
    desktop_channel: Option<&DesktopChannelSnapshot>,
    current_version: &str,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let mut col = div()
        .flex()
        .flex_col()
        .gap(px(16.0))
        .w_full()
        .children(feature_items);

    // Developer tools toggle row
    let switch_track = div()
        .flex()
        .items_center()
        .w(px(36.0))
        .h(px(20.0))
        .p(px(2.0))
        .rounded(px(radius::PILL))
        .bg(if developer_tools_enabled {
            p.alias_brand_primary
        } else {
            p.alias_border_l1
        })
        .when(developer_tools_enabled, |d| d.justify_end())
        .when(!developer_tools_enabled, |d| d.justify_start())
        .child(
            div()
                .size(px(16.0))
                .rounded(px(radius::PILL))
                .bg(p.alias_label_on_color),
        );

    col = col.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .py(px(8.0))
            .border_t(px(0.5))
            .border_color(p.alias_border_l2)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_size(px(14.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(p.alias_label_primary)
                            .child(copy(locale, "developerTools.label")),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(p.alias_label_tertiary)
                            .child(copy(locale, "developerTools.description")),
                    ),
            )
            .child(interactive_row(
                "general-developer-tools-toggle",
                switch_track,
                Gesture::ToggleDeveloperTools(!developer_tools_enabled),
                dispatch,
                cx,
            )),
    );

    // Optional desktop update channel row
    if let Some(ch_snap) = desktop_channel {
        let active_channel = ch_snap
            .pending
            .or_else(|| ch_snap.state.as_ref().and_then(|s| s.channel))
            .unwrap_or(DesktopUpdateChannel::Stable);
        let mut pills = div().flex().gap(px(6.0));
        for (idx, ch, label_key) in [
            (
                0usize,
                DesktopUpdateChannel::Stable,
                "desktopChannel.stable",
            ),
            (
                1usize,
                DesktopUpdateChannel::Nightly,
                "desktopChannel.nightly",
            ),
        ] {
            let selected = active_channel == ch;
            pills = pills.child(interactive_row(
                ("desktop-channel", idx),
                div()
                    .px(px(10.0))
                    .py(px(4.0))
                    .rounded(px(radius::SM))
                    .border_1()
                    .border_color(if selected {
                        p.alias_brand_primary
                    } else {
                        p.alias_border_l1
                    })
                    .bg(if selected {
                        p.alias_interactive_bg_hover
                    } else {
                        p.alias_bg_layer_2
                    })
                    .text_size(px(12.0))
                    .text_color(p.alias_label_primary)
                    .child(copy(locale, label_key)),
                Gesture::SelectDesktopChannel(ch),
                dispatch,
                cx,
            ));
        }
        col = col.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(12.0))
                .py(px(8.0))
                .border_t(px(0.5))
                .border_color(p.alias_border_l2)
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(p.alias_label_primary)
                        .child(copy(locale, "desktopChannel.label")),
                )
                .child(pills),
        );
    }

    // Current version row
    col = col.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .py(px(8.0))
            .border_t(px(0.5))
            .border_color(p.alias_border_l2)
            .child(
                div()
                    .text_size(px(14.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.alias_label_primary)
                    .child(copy(locale, "version.label")),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(p.alias_label_secondary)
                    .child(current_version.to_string()),
            ),
    );

    col
}

/// Render the Host release-change reload confirmation dialog overlay.
pub fn render_host_release_prompt(
    release: &HostReleaseChange,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Option<Div> {
    if release.dismissed {
        return None;
    }
    let theme = cx.theme();
    let p = theme.palette;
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
                    .flex()
                    .flex_col()
                    .gap(px(12.0))
                    .w(px(400.0))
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
                            .child(copy(locale, "hostRelease.body")),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap(px(8.0))
                            .child(interactive_row(
                                "host-release-later",
                                div()
                                    .px(px(12.0))
                                    .py(px(6.0))
                                    .rounded(px(radius::SM))
                                    .bg(p.alias_interactive_bg_hover)
                                    .text_size(px(13.0))
                                    .text_color(p.alias_label_primary)
                                    .child(copy(locale, "hostRelease.later")),
                                Gesture::DismissReleasePrompt,
                                dispatch,
                                cx,
                            ))
                            .child(interactive_row(
                                "host-release-reload",
                                div()
                                    .px(px(12.0))
                                    .py(px(6.0))
                                    .rounded(px(radius::SM))
                                    .bg(p.alias_brand_primary)
                                    .text_size(px(13.0))
                                    .text_color(p.alias_label_on_color)
                                    .child(copy(locale, "hostRelease.reload")),
                                Gesture::ReloadPage,
                                dispatch,
                                cx,
                            )),
                    ),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_eight_locales_cover_all_65_keys() {
        for locale in [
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
                assert!(locales::lookup(locale, key).is_some(), "missing {key}");
            }
        }
    }

    #[test]
    fn shell_state_resolves_fallback_section_and_onboarding() {
        let rows = vec![
            SettingsSectionRow {
                id: "general".into(),
                order: 0,
                label: "General".into(),
            },
            SettingsSectionRow {
                id: "models".into(),
                order: 10,
                label: "Models".into(),
            },
        ];
        let mut shell = SettingsShellState::default();
        assert_eq!(shell.resolved_active(&rows), Some("general"));
        shell.open_section("models");
        assert!(shell.open);
        assert_eq!(shell.resolved_active(&rows), Some("models"));
        shell.select("removed");
        assert_eq!(shell.resolved_active(&rows), Some("general"));

        let steps = vec![
            SettingsOnboardingStep {
                id: "models".into(),
                order: 0,
            },
            SettingsOnboardingStep {
                id: "account".into(),
                order: 1,
            },
        ];
        assert_eq!(
            shell.active_onboarding(&steps, true).map(|s| s.id.as_str()),
            Some("models")
        );
        shell.complete_onboarding("models");
        assert_eq!(
            shell.active_onboarding(&steps, true).map(|s| s.id.as_str()),
            Some("account")
        );
        shell.request_onboarding("models");
        assert!(!shell.open);
        assert_eq!(
            shell
                .active_onboarding(&steps, false)
                .map(|s| s.id.as_str()),
            Some("models")
        );
    }

    #[test]
    fn trigger_tooltip_accessible_name_combines_label_and_effective_aria_shortcut() {
        let tooltip = SettingsTriggerTooltip {
            label: "Settings".into(),
            keys: vec!["Ctrl".into(), "+".into(), ",".into()],
            aria: Some("Control+,".into()),
        };
        assert_eq!(tooltip.accessibility_label(), "Settings Control+,");
    }

    #[test]
    fn document_and_channel_stores_guard_concurrent_actions() {
        let mut doc = SettingsDocumentState::default();
        doc.begin_load();
        assert!(!doc.begin_open());
        doc.apply_describe(Some(true), None);
        assert!(doc.begin_open());
        assert!(!doc.begin_open()); // concurrent gesture collapsed
        doc.finish_open(None);
        assert!(!doc.opening);

        let mut ch = DesktopChannelSnapshot::default();
        ch.receive(DesktopChannelState {
            channel: Some(DesktopUpdateChannel::Stable),
            packaged_channel: DesktopUpdateChannel::Stable,
            changing: false,
            error: None,
        });
        assert!(!ch.begin_select(DesktopUpdateChannel::Stable)); // unchanged
        assert!(ch.begin_select(DesktopUpdateChannel::Nightly));
        assert!(!ch.begin_select(DesktopUpdateChannel::Stable)); // pending
        ch.finish_select(
            Some(DesktopChannelState {
                channel: Some(DesktopUpdateChannel::Nightly),
                packaged_channel: DesktopUpdateChannel::Stable,
                changing: false,
                error: None,
            }),
            Some(ChannelNoticeOutcome::Applied),
        );
        let seq = ch.notice.unwrap().sequence;
        ch.dismiss_notice(seq);
        assert!(ch.notice.is_none());
    }
}
