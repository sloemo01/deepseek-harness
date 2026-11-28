//! Settings shell, navigation modal, and General section (`packages/client/ui-settings-general`).
//!
//! Renders the sidebar-foot settings trigger row and the centered 824×800
//! settings modal with a 212px navigation rail, independently scrollable options
//! pane, local settings-document header action, and connection/update affordances.
//! Feature sections supply the options body through the embedding shell.

pub mod locales;
pub mod stores;
pub mod types;

use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    AnyElement, App, Div, FocusHandle, FontWeight, MouseButton, ScrollHandle, SharedString, Window,
    prelude::*,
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
/// Time the web indicator spends fading after the confirmation window.
pub const CONNECTION_RECOVERY_FADE_MS: u64 = 150;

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

/// Translate one owned key. Unknown keys never panic: the lookup falls back
/// through English and Chinese (the oracle per-key fallback chain, where the
/// shipped zh/en key sets are identical) and finally renders the visible
/// `namespace:key` form used by the native catalog, matching the TypeScript
/// locale service showing the key itself instead of crashing the shell.
pub fn copy(locale: Locale, key: &str) -> String {
    locales::lookup(locale, key)
        .or_else(|| locales::lookup(Locale::En, key))
        .or_else(|| locales::lookup(Locale::Zh, key))
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{LOCALE_NAMESPACE}:{key}"))
}

/// Translate and substitute every `{name}` placeholder, matching the oracle
/// `translate` interpolation that stringifies each substituted value.
pub fn copy_with(locale: Locale, key: &str, args: &[(&str, String)]) -> String {
    let mut text = copy(locale, key);
    for (name, value) in args {
        text = text.replace(&format!("{{{name}}}"), value);
    }
    text
}

struct TextTooltip(String);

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

pub(crate) fn interactive_row(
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
    trigger_focus: &FocusHandle,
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
                    .medium()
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
                    .medium()
                    .size(18.0)
                    .color(p.alias_label_primary),
            )
    };

    let mut trigger_el = interactive_row(
        "settings-trigger",
        trigger_body,
        Gesture::Open,
        dispatch,
        cx,
    )
    .track_focus(trigger_focus);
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
        }
        let installing = desktop_update
            .presentation
            .as_ref()
            .is_some_and(|pres| pres.phase == DesktopUpdatePhase::Installing);
        if let Some(indicator) = crate::units::u158b::views::render_desktop_update_indicator(
            wide,
            connection_indicator.is_some() && !installing,
            desktop_update,
            locale,
            dispatch,
            cx,
        ) {
            row = row.child(indicator);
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

    // Oracle `.nav`: 10px top air, 12px side padding, no bottom padding;
    // `.navList` cells are separated by 4px.
    let mut nav_list = div()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .pt(px(10.0))
        .px(px(12.0));
    for (idx, row) in rows.iter().enumerate() {
        let is_active = active == Some(row.id.as_str());
        // Oracle `.navCell`: 40×auto, 12/16px asymmetric inline padding,
        // 12px radius, 14/22 regular primary label, medium-weight artwork.
        let cell = div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .h(px(40.0))
            .pl(px(12.0))
            .pr(px(16.0))
            .rounded(px(radius::MD))
            .text_size(px(14.0))
            .line_height(px(22.0))
            .font_weight(FontWeight::NORMAL)
            .text_color(p.alias_label_primary)
            .when(is_active, |d| d.bg(p.specific_sidebar_nav_item_active))
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .child(
                icon(section_icon(&row.id, is_active))
                    .medium()
                    .size(16.0)
                    .color(p.alias_label_primary),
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
            let mut action = div().flex().min_w_0().items_center().gap(px(8.0));
            if doc.error.is_some() {
                action = action.child(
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
            let doc_btn = div()
                .px(px(10.0))
                .py(px(4.0))
                .rounded(px(radius::SM))
                .border_1()
                .border_color(p.alias_border_l1)
                .text_size(px(12.0))
                .text_color(p.alias_label_secondary)
                .when(doc.opening, |d| d.opacity(0.55))
                .when(!doc.opening, |d| {
                    d.hover(move |s| s.bg(p.alias_interactive_bg_hover))
                })
                .child(copy(locale, "openDocument"));
            if doc.opening {
                action = action.child(doc_btn);
            } else {
                action = action.child(interactive_row(
                    "settings-open-document",
                    doc_btn,
                    Gesture::OpenSettingsDocument,
                    dispatch,
                    cx,
                ));
            }
            header_actions = header_actions.child(action);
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
            .text_color(p.alias_label_primary)
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .child(icon("close-outline").size(14.0)),
        Gesture::Close,
        dispatch,
        cx,
    )
    .tooltip({
        let label = copy(locale, "close").to_owned();
        move |_, cx| cx.new(|_| TextTooltip(label.clone())).into()
    });

    // Oracle grid areas: `title header / nav options`. Keeping the seats in
    // this two-row structure preserves the shared 54px first row without the
    // incorrect rail separator or the former 56px independent columns.
    let nav_title = div()
        .flex_none()
        .w(px(NAV_RAIL_WIDTH))
        .h(px(54.0))
        .pt(px(22.0))
        .pr(px(12.0))
        .pb(px(8.0))
        .pl(px(24.0))
        .text_size(px(16.0))
        .line_height(px(24.0))
        .font_weight(FontWeight::MEDIUM)
        .text_color(p.alias_label_primary)
        .child(copy(locale, "title"));

    let header = div()
        .flex()
        .flex_1()
        .min_w_0()
        .items_start()
        .justify_end()
        .gap(px(8.0))
        .h(px(54.0))
        .pt(px(20.0))
        .pr(px(14.0))
        .pb(px(8.0))
        .pl(px(10.0))
        .child(header_actions)
        .child(close_btn);

    let top_row = div()
        .flex()
        .flex_none()
        .w_full()
        .child(nav_title)
        .child(header);

    let nav_column =
        div()
            .flex_none()
            .w(px(NAV_RAIL_WIDTH))
            .h_full()
            .child(components::scroll_area(
                "settings-nav-scroll",
                nav_scroll,
                Elevation::L2,
                nav_list,
                cx,
            ));

    let options = div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .h_full()
        .px(px(24.0))
        .pb(px(24.0))
        .child(components::scroll_area(
            "settings-options-scroll",
            options_scroll,
            Elevation::L2,
            active_section_body,
            cx,
        ));

    let bottom_row = div()
        .flex()
        .flex_1()
        .min_h_0()
        .w_full()
        .child(nav_column)
        .child(options);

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
        .flex_col()
        .child(top_row)
        .child(bottom_row);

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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smp001_copy_never_panics_on_unknown_keys() {
        // The invalid key is built at runtime so the static key-reference
        // check below does not flag this deliberate fallback probe.
        let missing = format!("version.{}", "label");
        assert_eq!(copy(Locale::En, &missing), "settings:version.label");
        assert_eq!(
            copy_with(
                Locale::En,
                "general.currentVersion",
                &[("version", "1.2.3".into())]
            ),
            "Current version: 1.2.3"
        );
    }

    /// Static locale-key reference check (SMP-001): every literal key passed
    /// to `copy`/`copy_with` in production sources of this crate and in the
    /// gpui shell must belong to the settings dictionary. Dynamic keys are
    /// validated at runtime by the non-panicking fallback chain.
    #[test]
    fn smp001_static_copy_key_references_exist() {
        fn collect_sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for entry in std::fs::read_dir(dir).expect("read source dir") {
                let path = entry.expect("dir entry").path();
                if path.is_dir() {
                    collect_sources(&path, out);
                } else if path.extension().is_some_and(|ext| ext == "rs") {
                    out.push(path);
                }
            }
        }
        let crate_root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut sources = Vec::new();
        collect_sources(&crate_root.join("src"), &mut sources);
        let shell_main = crate_root
            .join("../../..")
            .join("apps/dsh-gpui/src/main.rs");
        assert!(shell_main.exists(), "gpui shell main.rs missing");
        sources.push(shell_main);

        let mut violations = Vec::new();
        for path in sources {
            let text = std::fs::read_to_string(&path).expect("read source");
            // Only production code is scanned: tests may probe the fallback
            // with deliberately unknown keys.
            let production = text.split("#[cfg(test)]").next().expect("split");
            // Whitespace removal is safe for key extraction because dictionary
            // keys never contain whitespace.
            let collapsed: String = production.chars().filter(|c| !c.is_whitespace()).collect();
            for marker in ["copy_with(locale,\"", "copy(locale,\""] {
                for (at, _) in collapsed.match_indices(marker) {
                    // Skip namespaced lookalikes such as `account_copy` or
                    // `session_log_copy` whose dictionaries live elsewhere.
                    let preceded = collapsed.as_bytes()[..at]
                        .last()
                        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
                    if preceded {
                        continue;
                    }
                    let after = &collapsed[at + marker.len()..];
                    let end = after.find('"').expect("closing quote");
                    let key = &after[..end];
                    assert!(
                        !key.is_empty()
                            && key
                                .chars()
                                .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '_'),
                        "{}:{key} does not look like a settings key literal; \
                         dynamic keys must use variables instead",
                        path.display()
                    );
                    if !locales::KEYS.contains(&key) {
                        violations.push(format!("{}: {key}", path.display()));
                    }
                }
            }
        }
        assert!(
            violations.is_empty(),
            "unknown settings keys: {violations:?}"
        );
    }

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
    fn literal_copy_keys_exist_in_the_settings_catalog() {
        let source = include_str!("mod.rs");
        let production = source.split("#[cfg(test)]").next().unwrap_or(source);
        let marker = concat!("copy(locale, ", "\"");
        let mut rest = production;
        let mut referenced = Vec::new();
        while let Some(start) = rest.find(marker) {
            rest = &rest[start + marker.len()..];
            let Some(end) = rest.find('"') else {
                break;
            };
            referenced.push(&rest[..end]);
            rest = &rest[end + 1..];
        }
        // General-section rows are split between this crate and the embedding
        // shell; the comprehensive scan above owns cross-file coverage. This
        // legacy scan only needs enough local literals to keep the catalog
        // lookup path exercised.
        assert!(!referenced.is_empty());
        for key in referenced {
            assert!(
                locales::KEYS.contains(&key),
                "copy key {key} is absent from the settings catalog"
            );
        }
        for key in ["desktop.channel.stable", "desktop.channel.nightly"] {
            assert!(locales::KEYS.contains(&key));
        }
        for legacy in [
            "desktopChannel.",
            "developerTools.label",
            "hostRelease.body",
            "version.label",
        ] {
            assert!(!production.contains(legacy), "legacy invalid key {legacy}");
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
