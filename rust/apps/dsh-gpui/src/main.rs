//! Native GPUI shell for DeepSeek Harness: AppFrame columns, sidebar, conversation and composer.

mod launch;

use std::{
    collections::BTreeMap,
    rc::Rc,
    sync::{Arc, mpsc},
    time::Duration,
};

use dsh_client_ui_agent_preset::units::u154a::AgentPresetCopy;
use dsh_client_ui_permission_presets::units::u147b::copy as permission_copy;
use dsh_client_ui_plugin_manager::units::u153b::presentation::translate as plugin_copy;
use dsh_client_ui_schedule::units::u148a::copy::ScheduleCopy;
use dsh_client_ui_settings_account::units::u152c::locales::copy as account_copy;
use dsh_client_ui_settings_general::units::u158a::{
    self as settings_shell, ConnectionIndicatorState, DesktopUpdateView, SettingsDocumentState,
    SettingsSectionRow, SettingsShellState,
};
use dsh_client_ui_settings_models::units::u155b::ModelsCopy;
use dsh_client_ui_settings_session_log::units::u152c::locales::copy as session_log_copy;
use dsh_client_ui_sidebar::units::u168a::{
    self as sidebar_shell, SidebarAction, SidebarPanelMetadata, SidebarState,
};
use dsh_client_ui_theme::units::u138a::locales::t as theme_copy;
use dsh_host::supervisor::{BackendController, ProcessBackend};
use dsh_ui_prelude::components::{icon_button, scroll_area, truncated};
use dsh_ui_prelude::gpui::{
    self, App, Application, Context, Div, FocusHandle, FontWeight, KeyBinding, KeyDownEvent,
    MouseButton, ScrollHandle, SharedString, Subscription, Timer, Window, actions, div,
    linear_color_stop, linear_gradient, prelude::*, px, relative,
};
use dsh_ui_prelude::layout::{self, SidebarPresentation};
use dsh_ui_prelude::locale::ns;
use dsh_ui_prelude::metrics::{composer as cm, conversation as conv, radius, sidebar as sb};
use dsh_ui_prelude::theme::TextToken;
use dsh_ui_prelude::window::{
    leading_chrome_clearance, main_window_options, windows_caption_controls,
};
use dsh_ui_prelude::{
    ActiveTheme, Appearance, Catalog, DshAssets, Elevation, FishLogo, FocusRing, InputModality,
    Locale, Localize, Platform, Theme, WindowDragRegion, icon,
};
use serde_json::{Value, json};

actions!(
    dsh,
    [
        ToggleSidebar,
        NewSession,
        SendMessage,
        FocusNext,
        FocusPrevious,
        CloseDrawer,
        OpenSettings,
        Quit
    ]
);

struct Message {
    from_user: bool,
    body: SharedString,
}

#[derive(Clone)]
struct HostBridge {
    backend: Option<Arc<BackendController<ProcessBackend>>>,
    runtime: tokio::runtime::Handle,
}

#[derive(Debug)]
struct HostEvent {
    method: &'static str,
    result: Result<Value, String>,
}

impl HostBridge {
    fn spawn_rpc(&self, method: &'static str, args: Vec<Value>, events: mpsc::Sender<HostEvent>) {
        let Some(backend) = self.backend.clone() else {
            let _ = events.send(HostEvent {
                method,
                result: Err("desktop backend is unavailable".into()),
            });
            return;
        };
        self.runtime.spawn(async move {
            let result = host_rpc(&backend, method, args).await;
            let _ = events.send(HostEvent { method, result });
        });
    }
}

async fn host_rpc(
    backend: &Arc<BackendController<ProcessBackend>>,
    method: &str,
    args: Vec<Value>,
) -> Result<Value, String> {
    let (_, process_backend) = backend
        .host()
        .ok_or_else(|| "desktop backend is not ready".to_owned())?;
    let process = process_backend
        .process()
        .ok_or_else(|| "desktop host process is not ready".to_owned())?;
    let mut ready_receiver = process.ready_receiver();
    let ready = ready_receiver
        .wait_for(Option::is_some)
        .await
        .map_err(|_| "desktop host readiness channel closed".to_owned())?
        .clone()
        .expect("ready receiver settled")
        .map_err(|error| error.to_string())?;
    let url = format!(
        "{}/api/{method}",
        ready.url.trim_end_matches('/'),
        method = method
    );
    let body = json!({
        "type": "client-request",
        "rpcId": uuid::Uuid::new_v4().to_string(),
        "method": method,
        "payload": { "args": args },
    });
    let response = reqwest::Client::new()
        .post(url)
        .header(reqwest::header::COOKIE, ready.authentication_cookie)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .json(&body)
        .send()
        .await
        .map_err(|error| format!("transport failure for {method}: {error}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "transport failure for {method}: HTTP {}",
            response.status()
        ));
    }
    let envelope: Value = response
        .json()
        .await
        .map_err(|error| format!("invalid response for {method}: {error}"))?;
    let result = envelope
        .get("result")
        .ok_or_else(|| format!("invalid response for {method}: missing result"))?;
    if result.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(result.get("value").cloned().unwrap_or(Value::Null))
    } else {
        Err(result
            .get("error")
            .and_then(|error| error.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("remote settings call failed")
            .to_owned())
    }
}

struct HarnessShell {
    sidebar_open: bool,
    sidebar_state: SidebarState,
    sidebar_panels: Vec<SidebarPanelMetadata>,
    sidebar_dispatch: sidebar_shell::Dispatch,
    settings_state: SettingsShellState,
    settings_document: SettingsDocumentState,
    settings_desktop_update: DesktopUpdateView,
    settings_nav_scroll: ScrollHandle,
    settings_options_scroll: ScrollHandle,
    settings_dispatch: settings_shell::Dispatch,
    host_bridge: HostBridge,
    host_events: mpsc::Sender<HostEvent>,
    settings_values: BTreeMap<String, Value>,
    settings_loading: bool,
    settings_writable: bool,
    settings_error: Option<String>,
    agent_presets: Option<Value>,
    plugin_bundles: Option<Value>,
    connection_indicator: Option<ConnectionIndicatorState>,
    developer_tools: bool,
    session_log_upload: bool,
    sidebar_width: f32,
    last_viewport: f32,
    composer_focus: FocusHandle,
    toggle_focus: FocusHandle,
    new_session_focus: FocusHandle,
    draft: String,
    messages: Vec<Message>,
    transcript_scroll: ScrollHandle,
    sidebar_scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl HarnessShell {
    fn new(window: &mut Window, cx: &mut Context<Self>, host_bridge: HostBridge) -> Self {
        let appearance = cx.observe_window_appearance(window, |_, window, cx| {
            let system = Appearance::from_window(window.appearance());
            cx.update_global::<Theme, _>(|theme, _| theme.set_system_appearance(system));
            cx.notify();
        });
        let composer_focus = cx.focus_handle().tab_index(3).tab_stop(true);
        window.focus(&composer_focus);
        let entity = cx.entity();
        let sidebar_entity = entity.clone();
        let sidebar_dispatch: sidebar_shell::Dispatch = Rc::new(move |action, _window, cx| {
            let _ = sidebar_entity.update(cx, |this, cx| this.handle_sidebar_action(action, cx));
        });
        let settings_entity = entity;
        let settings_dispatch: settings_shell::Dispatch = Rc::new(move |gesture, _window, cx| {
            let _ =
                settings_entity.update(cx, |this, cx| this.handle_settings_gesture(gesture, cx));
        });
        let locale = cx.global::<Catalog>().locale();
        let language = locale.code();
        let sidebar_panels = vec![
            SidebarPanelMetadata {
                id: "plugins".into(),
                order: 0,
                label: plugin_copy(language, "panel", &[]),
                icon_glyph: "personalization-outline",
                trailing_badge: None,
            },
            SidebarPanelMetadata {
                id: "schedule".into(),
                order: 10,
                label: ScheduleCopy::manager(language).template("panel").to_owned(),
                icon_glyph: "clock-outline",
                trailing_badge: None,
            },
        ];
        let sidebar_open = f32::from(window.viewport_size().width) >= layout::SIDEBAR_AUTO_COLLAPSE;
        let mut sidebar_state = SidebarState::default();
        sidebar_state.collapsed = !sidebar_open;
        sidebar_state.width = layout::SIDEBAR_DEFAULT;
        let (host_events, host_rx) = mpsc::channel();
        let mut this = Self {
            sidebar_open,
            sidebar_state,
            sidebar_panels,
            sidebar_dispatch,
            settings_state: SettingsShellState::default(),
            settings_document: SettingsDocumentState::default(),
            settings_desktop_update: DesktopUpdateView::default(),
            settings_nav_scroll: ScrollHandle::new(),
            settings_options_scroll: ScrollHandle::new(),
            settings_dispatch,
            host_bridge,
            host_events,
            settings_values: BTreeMap::new(),
            settings_loading: false,
            settings_writable: false,
            settings_error: None,
            agent_presets: None,
            plugin_bundles: None,
            connection_indicator: Some(ConnectionIndicatorState::Connecting),
            developer_tools: false,
            session_log_upload: false,
            sidebar_width: layout::SIDEBAR_DEFAULT,
            last_viewport: f32::from(window.viewport_size().width),
            composer_focus,
            toggle_focus: cx.focus_handle().tab_index(1).tab_stop(true),
            new_session_focus: cx.focus_handle().tab_index(2).tab_stop(true),
            draft: String::new(),
            messages: Vec::new(),
            transcript_scroll: ScrollHandle::new(),
            sidebar_scroll: ScrollHandle::new(),
            _subscriptions: vec![appearance],
        };
        this.start_host_listener(host_rx, cx);
        this.request_settings_describe();
        this
    }

    fn start_host_listener(&mut self, rx: mpsc::Receiver<HostEvent>, cx: &mut Context<Self>) {
        cx.spawn(async move |entity, cx| {
            loop {
                let mut events = Vec::new();
                while let Ok(event) = rx.try_recv() {
                    events.push(event);
                }
                if !events.is_empty() {
                    let _ = entity.update(cx, |this, cx| {
                        for event in events {
                            this.apply_host_event(event, cx);
                        }
                        cx.notify();
                    });
                }
                Timer::after(Duration::from_millis(50)).await;
            }
        })
        .detach();
    }

    fn request_settings_describe(&mut self) {
        if self.settings_loading {
            return;
        }
        self.settings_loading = true;
        self.host_bridge
            .spawn_rpc("settings/describe", Vec::new(), self.host_events.clone());
    }

    fn apply_host_event(&mut self, event: HostEvent, cx: &mut Context<Self>) {
        match event.method {
            "settings/describe" => {
                self.settings_loading = false;
                match event.result {
                    Ok(value) => {
                        self.connection_indicator = None;
                        self.apply_settings_describe(&value, cx);
                    }
                    Err(error) => {
                        self.connection_indicator = Some(ConnectionIndicatorState::Disconnected);
                        self.settings_error = Some(error.clone());
                        self.settings_document.apply_describe(None, Some(error));
                    }
                }
            }
            "settings/mutate" => match event.result {
                Ok(value) => {
                    self.settings_error = None;
                    if let Some(ns) = value.get("ns").and_then(Value::as_str) {
                        self.settings_values.insert(ns.to_owned(), value);
                    }
                }
                Err(error) => {
                    self.settings_error = Some(error);
                    self.request_settings_describe();
                }
            },
            "settings/openSettingsDocument" => {
                self.settings_document
                    .finish_open(event.result.err().map(Into::into));
            }
            "agentPresets/list" => {
                if let Ok(value) = event.result {
                    self.agent_presets = Some(value);
                }
            }
            "pluginManager/listBundles" => {
                if let Ok(value) = event.result {
                    self.plugin_bundles = Some(value);
                }
            }
            _ => {}
        }
    }

    fn apply_settings_describe(&mut self, value: &Value, cx: &mut Context<Self>) {
        self.settings_error = None;
        self.settings_writable = value
            .get("writable")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        self.settings_document
            .apply_describe(value.get("hasDocument").and_then(Value::as_bool), None);
        if let Some(namespaces) = value.get("namespaces").and_then(Value::as_array) {
            for namespace in namespaces {
                if let Some(ns) = namespace.get("ns").and_then(Value::as_str) {
                    self.settings_values
                        .insert(ns.to_owned(), namespace.clone());
                }
            }
        }
        if let Some(preference) = self.setting("locale", "preference").and_then(Value::as_str) {
            if let Some(locale) = Locale::ALL
                .iter()
                .copied()
                .find(|locale| locale.code() == preference)
            {
                cx.update_global::<Catalog, _>(|catalog, _| catalog.set_locale(locale));
            }
        }
        if let Some(preference) = self
            .setting("ui-theme", "preference")
            .and_then(Value::as_str)
        {
            let preference = match preference {
                "light" => Some(dsh_ui_prelude::ThemePreference::Light),
                "dark" => Some(dsh_ui_prelude::ThemePreference::Dark),
                "system" => Some(dsh_ui_prelude::ThemePreference::System),
                _ => None,
            };
            if let Some(preference) = preference {
                cx.update_global::<Theme, _>(|theme, _| theme.set_preference(preference));
            }
        }
        if let Some(enabled) = self
            .setting("ui-settings", "enabled")
            .and_then(Value::as_bool)
        {
            self.developer_tools = enabled;
        }
        if let Some(enabled) = self
            .setting("session-log-deepseek", "enabled")
            .and_then(Value::as_bool)
        {
            self.session_log_upload = enabled;
        }
    }

    fn setting(&self, ns: &str, key: &str) -> Option<&Value> {
        self.settings_values.get(ns)?.get("value")?.get(key)
    }

    fn persist_setting(&mut self, ns: &'static str, key: &'static str, value: Value) {
        let revision = self
            .settings_values
            .get(ns)
            .and_then(|namespace| namespace.get("revision"))
            .and_then(Value::as_u64);
        let ops = json!([{ "op": "set", "path": [key], "value": value }]);
        let mut args = vec![json!(ns), ops];
        if let Some(revision) = revision {
            args.push(json!(revision));
        }
        self.host_bridge
            .spawn_rpc("settings/mutate", args, self.host_events.clone());
    }

    fn request_section_data(&mut self, section: &str) {
        match section {
            "agent-presets" if self.agent_presets.is_none() => self.host_bridge.spawn_rpc(
                "agentPresets/list",
                Vec::new(),
                self.host_events.clone(),
            ),
            "plugins" if self.plugin_bundles.is_none() => self.host_bridge.spawn_rpc(
                "pluginManager/listBundles",
                Vec::new(),
                self.host_events.clone(),
            ),
            _ => {}
        }
    }

    fn handle_sidebar_action(&mut self, action: SidebarAction, cx: &mut Context<Self>) {
        match action {
            SidebarAction::ToggleSidebar => {
                self.sidebar_open = !self.sidebar_open;
                self.sidebar_state.toggle_collapsed();
            }
            SidebarAction::StartSession(_) => {
                self.messages.clear();
                self.draft.clear();
            }
            SidebarAction::SelectPanel(id) => {
                self.sidebar_state.select_panel(id.clone());
            }
            SidebarAction::SetPinned { id, pinned } => {
                self.sidebar_state.pins.set_pinned(&id, pinned);
            }
            SidebarAction::ToggleMoreMenu => {
                self.sidebar_state.more_open = !self.sidebar_state.more_open;
            }
            SidebarAction::DismissMoreMenu => {
                self.sidebar_state.more_open = false;
            }
            SidebarAction::CopyBuildVersion(_) => {}
        }
        cx.notify();
    }

    fn handle_settings_gesture(
        &mut self,
        gesture: settings_shell::Gesture,
        cx: &mut Context<Self>,
    ) {
        use settings_shell::Gesture as G;
        match gesture {
            G::Open => {
                self.settings_state.open();
                self.request_settings_describe();
            }
            G::Close => self.settings_state.close(),
            G::SelectSection(id) => {
                self.settings_state.select(id.clone());
                self.request_section_data(&id);
            }
            G::OpenSection(id) => {
                self.settings_state.open();
                self.request_section_data(&id);
                self.settings_state.select(id);
            }
            G::ToggleDeveloperTools(enabled) => {
                self.developer_tools = enabled;
                self.persist_setting("ui-settings", "enabled", json!(enabled));
            }
            G::OpenSettingsDocument => {
                if self.settings_document.begin_open() {
                    self.host_bridge.spawn_rpc(
                        "settings/openSettingsDocument",
                        Vec::new(),
                        self.host_events.clone(),
                    );
                }
            }
            G::SelectDesktopChannel(_)
            | G::DismissChannelNotice(_)
            | G::OpenDesktopUpdate
            | G::DismissReleasePrompt
            | G::ReloadPage => {}
            G::Reconnect => {
                self.connection_indicator = Some(ConnectionIndicatorState::Connecting);
                self.request_settings_describe();
            }
        }
        cx.notify();
    }

    fn open_settings(&mut self, _: &OpenSettings, _: &mut Window, cx: &mut Context<Self>) {
        self.settings_state.open();
        self.request_settings_describe();
        cx.notify();
    }

    fn toggle_sidebar(&mut self, _: &ToggleSidebar, _: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        self.sidebar_state.collapsed = !self.sidebar_open;
        cx.notify();
    }

    fn close_drawer(&mut self, _: &CloseDrawer, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_state.open {
            self.settings_state.close();
            cx.notify();
            return;
        }
        if self.sidebar_state.more_open {
            self.sidebar_state.more_open = false;
            cx.notify();
            return;
        }
        if SidebarPresentation::for_viewport(f32::from(window.viewport_size().width))
            == SidebarPresentation::Drawer
        {
            self.sidebar_open = false;
            self.sidebar_state.collapsed = true;
            cx.notify();
        }
    }

    fn new_session(&mut self, _: &NewSession, window: &mut Window, cx: &mut Context<Self>) {
        self.messages.clear();
        self.draft.clear();
        window.focus(&self.composer_focus);
        cx.notify();
    }

    fn send(&mut self, _: &SendMessage, _: &mut Window, cx: &mut Context<Self>) {
        let body = self.draft.trim().to_string();
        if body.is_empty() {
            return;
        }
        self.messages.push(Message {
            from_user: true,
            body: body.into(),
        });
        self.draft.clear();
        self.transcript_scroll.scroll_to_bottom();
        cx.notify();
    }

    fn composer_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        if ks.modifiers.platform || ks.modifiers.control {
            return;
        }
        match ks.key.as_str() {
            "enter" if ks.modifiers.shift => self.draft.push('\n'),
            "enter" => return self.send(&SendMessage, window, cx),
            "backspace" => {
                self.draft.pop();
            }
            "tab" | "escape" => return,
            _ => match &ks.key_char {
                Some(ch) => self.draft.push_str(ch),
                None => return,
            },
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn text(token: TextToken) -> gpui::Div {
        div()
            .text_size(px(token.size))
            .line_height(px(token.line_height))
            .font_weight(token.weight)
    }

    fn sidebar_toggle(&self, wide: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let label = cx.t(
            ns::SIDEBAR,
            if self.sidebar_open {
                "toggle.collapse"
            } else {
                "toggle.open"
            },
        );
        let size = if wide {
            sb::ICON_BUTTON
        } else {
            sb::RAIL_BUTTON
        };
        let p = cx.theme().palette;
        let button = if wide {
            icon_button("sidebar-toggle", "panel-left-outline", 16.0, cx)
        } else {
            div()
                .id("sidebar-toggle")
                .group("rail-toggle")
                .flex()
                .items_center()
                .justify_center()
                .size(px(size))
                .rounded(px(radius::MD))
                .cursor_pointer()
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .child(
                    div()
                        .group_hover("rail-toggle", |s| s.invisible())
                        .child(FishLogo::new(sb::BRAND_MARK)),
                )
                .child(
                    div()
                        .absolute()
                        .invisible()
                        .group_hover("rail-toggle", |s| s.visible())
                        .child(icon("panel-left-outline").size(18.0)),
                )
        };
        button
            .relative()
            .track_focus(&self.toggle_focus)
            .focus_ring_inset(cx)
            .tooltip(move |_, cx| cx.new(|_| Tooltip(label.clone())).into())
            .on_click(
                cx.listener(|this, _, window, cx| this.toggle_sidebar(&ToggleSidebar, window, cx)),
            )
    }

    fn new_session_button(&self, wide: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        let glass = theme.platform.has_vibrancy();
        let (fill, hover) = if glass {
            (
                p.specific_sidebar_glass_fill,
                p.specific_sidebar_glass_hover,
            )
        } else {
            (p.alias_button_elevated_fill, p.alias_button_floating_hover)
        };
        let label = cx.t(ns::SIDEBAR, "session.new");
        let base = div()
            .id("new-session")
            .flex()
            .items_center()
            .justify_center()
            .overflow_hidden()
            .cursor_pointer()
            .border(px(sb::NEW_SESSION_BORDER))
            .border_color(p.alias_border_l3)
            .bg(fill)
            .hover(move |s| s.bg(hover))
            .text_color(p.alias_label_primary)
            .track_focus(&self.new_session_focus)
            .focus_ring(cx)
            .on_click(cx.listener(|this, _, window, cx| this.new_session(&NewSession, window, cx)));
        if wide {
            base.flex_1()
                .min_w_0()
                .gap(px(sb::LABEL_GAP))
                .h(px(sb::NEW_SESSION_HEIGHT))
                .px(px(sb::NEW_SESSION_PADDING_X))
                .py(px(sb::NEW_SESSION_PADDING_Y))
                .rounded(px(radius::MD))
                .text_size(px(sb::FONT_SIZE))
                .font_weight(FontWeight::MEDIUM)
                .line_height(px(sb::NEW_SESSION_LINE_HEIGHT))
                .child(
                    icon("new-chat-outline")
                        .medium()
                        .size(16.0)
                        .color(p.alias_label_primary),
                )
                .child(truncated(label))
        } else {
            base.size(px(sb::RAIL_BUTTON))
                .rounded(px(radius::MD))
                .child(
                    icon("new-chat-outline")
                        .size(18.0)
                        .color(p.alias_label_primary),
                )
        }
    }

    fn brand(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        let family = theme.typography.brand_family.clone();
        div()
            .flex()
            .flex_1()
            .min_w_0()
            .items_center()
            .gap(px(sb::LOGO_ROW_GAP))
            .child(FishLogo::new(sb::BRAND_MARK))
            .child(
                truncated(cx.t(ns::COMMON, "brand.localBuild"))
                    .h(px(sb::BRAND_NAME_LINE_HEIGHT))
                    .font_family(family)
                    .text_size(px(sb::BRAND_NAME_SIZE))
                    .line_height(px(sb::BRAND_NAME_LINE_HEIGHT))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(p.alias_label_primary),
            )
    }

    fn panel_navigation(&self, wide: bool, cx: &App) -> Div {
        let p = cx.theme().palette;
        let mut list = div().flex().flex_col().gap(px(2.0)).mb(px(6.0));
        if !wide {
            list = list.items_center();
        }
        for panel in self
            .sidebar_state
            .visible_pinned_panels(&self.sidebar_panels)
        {
            let active = self.sidebar_state.active_panel_id.as_deref() == Some(panel.id.as_str());
            let dispatch = self.sidebar_dispatch.clone();
            let id = panel.id.clone();
            let glyph = panel.icon_glyph;
            let label = panel.label.clone();
            let row = div()
                .id(SharedString::from(format!("sidebar-panel-{}", panel.id)))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(radius::MD))
                .cursor_pointer()
                .when(active, |d| d.bg(p.alias_interactive_bg_hover))
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    dispatch(SidebarAction::SelectPanel(id.clone()), window, cx);
                })
                .child(
                    icon(glyph)
                        .size(if wide { 16.0 } else { 18.0 })
                        .color(if active {
                            p.alias_label_primary
                        } else {
                            p.alias_label_secondary
                        }),
                );
            if wide {
                list = list.child(
                    row.h(px(34.0))
                        .px(px(sb::ROW_PADDING - sb::PAINT_INSET))
                        .justify_start()
                        .gap(px(sb::LABEL_GAP))
                        .child(truncated(label).text_size(px(sb::FONT_SIZE)).text_color(
                            if active {
                                p.alias_label_primary
                            } else {
                                p.alias_label_secondary
                            },
                        )),
                );
            } else {
                list = list.child(row.size(px(sb::RAIL_BUTTON)));
            }
        }
        if self.sidebar_state.has_entry_actions {
            let dispatch = self.sidebar_dispatch.clone();
            let more = div()
                .id(if wide {
                    "sidebar-more"
                } else {
                    "sidebar-rail-more"
                })
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(radius::MD))
                .cursor_pointer()
                .when(self.sidebar_state.more_open, |d| {
                    d.bg(p.alias_interactive_bg_hover)
                })
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                    dispatch(SidebarAction::ToggleMoreMenu, window, cx);
                })
                .child(
                    icon("apps-add-outline")
                        .size(if wide { 16.0 } else { 18.0 })
                        .color(p.alias_label_secondary),
                );
            list = list.child(if wide {
                more.h(px(34.0))
                    .px(px(sb::ROW_PADDING - sb::PAINT_INSET))
                    .justify_start()
                    .gap(px(sb::LABEL_GAP))
                    .child(
                        truncated(sidebar_shell::t(cx.global::<Catalog>().locale(), "more"))
                            .text_size(px(sb::FONT_SIZE))
                            .text_color(p.alias_label_secondary),
                    )
            } else {
                more.size(px(sb::RAIL_BUTTON))
            });
            if self.sidebar_state.more_open {
                let mut menu = div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .p(px(4.0))
                    .mt(px(2.0))
                    .rounded(px(radius::MD))
                    .bg(p.alias_bg_layer_2)
                    .border(px(0.5))
                    .border_color(p.alias_border_l2);
                for panel in &self.sidebar_panels {
                    let pinned = self.sidebar_state.pins.is_pinned(&panel.id);
                    let open_dispatch = self.sidebar_dispatch.clone();
                    let pin_dispatch = self.sidebar_dispatch.clone();
                    let open_id = panel.id.clone();
                    let pin_id = panel.id.clone();
                    let mut item = div()
                        .id(SharedString::from(format!(
                            "sidebar-more-item-{}",
                            panel.id
                        )))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .h(px(32.0))
                        .px(px(8.0))
                        .rounded(px(radius::SM))
                        .cursor_pointer()
                        .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                        .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                            open_dispatch(SidebarAction::SelectPanel(open_id.clone()), window, cx);
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.0))
                                .min_w_0()
                                .child(
                                    icon(panel.icon_glyph)
                                        .size(15.0)
                                        .color(p.alias_label_secondary),
                                )
                                .child(truncated(panel.label.clone()).text_size(px(13.0))),
                        );
                    if panel.id != sidebar_shell::FIXED_PANEL_ID {
                        item = item.child(
                            div()
                                .id(SharedString::from(format!("sidebar-more-pin-{}", panel.id)))
                                .flex()
                                .items_center()
                                .justify_center()
                                .size(px(22.0))
                                .rounded(px(radius::XS))
                                .hover(move |s| s.bg(p.alias_interactive_bg_active))
                                .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                    cx.stop_propagation();
                                    pin_dispatch(
                                        SidebarAction::SetPinned {
                                            id: pin_id.clone(),
                                            pinned: !pinned,
                                        },
                                        window,
                                        cx,
                                    );
                                })
                                .child(
                                    icon(if pinned { "pin-fill" } else { "pin-outline" })
                                        .size(12.0)
                                        .color(if pinned {
                                            p.alias_brand_primary
                                        } else {
                                            p.alias_label_tertiary
                                        }),
                                ),
                        );
                    }
                    menu = menu.child(item);
                }
                list = list.child(menu);
            }
        }
        list
    }

    fn settings_trigger(&self, wide: bool, cx: &App) -> Div {
        settings_shell::render_trigger(
            wide,
            self.settings_state.open,
            self.connection_indicator,
            &self.settings_desktop_update,
            cx.global::<Catalog>().locale(),
            &self.settings_dispatch,
            cx,
        )
    }

    fn sidebar(&self, width: f32, drawer: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        let platform = theme.platform;
        let wide = self.sidebar_open;
        let mut root = div()
            .relative()
            .flex()
            .flex_col()
            .flex_none()
            .h_full()
            .w(px(width))
            .overflow_hidden();
        root = if platform.has_vibrancy() && !drawer {
            root.bg(p.specific_sidebar_tint)
                .child(div().absolute().inset_0().bg(linear_gradient(
                    180.0,
                    linear_color_stop(p.specific_sidebar_wash_top, 0.0),
                    linear_color_stop(p.specific_sidebar_wash_bottom, 1.0),
                )))
        } else {
            root.bg(p.specific_sidebar_fill)
        };
        if !drawer && !platform.has_vibrancy() {
            root = root.border_r(px(0.5)).border_color(p.alias_border_l1);
        }
        let navigation = cx.t(ns::SIDEBAR, "navigation.label");
        let content = if wide {
            let mut column = div()
                .relative()
                .flex()
                .flex_col()
                .size_full()
                .py(px(sb::BLOCK_PADDING))
                .px(px(sb::INLINE_PADDING))
                .text_size(px(sb::FONT_SIZE))
                .text_color(p.alias_label_primary);
            if platform == Platform::MacOs {
                column = column.child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_end()
                        .h(px(sb::TOP_STRIP_HEIGHT))
                        .mt(px(-sb::BLOCK_PADDING))
                        .mx(px(-sb::INLINE_PADDING))
                        .px(px(sb::INLINE_PADDING + sb::PAINT_INSET))
                        .window_drag_region()
                        .child(self.sidebar_toggle(true, cx)),
                );
            }
            let mut logo_row = div()
                .flex()
                .flex_none()
                .items_center()
                .justify_end()
                .gap(px(sb::LOGO_ROW_GAP))
                .h(px(sb::LOGO_ROW_HEIGHT))
                .pt(px(8.0))
                .pb(px(8.0))
                .pl(px(8.0))
                .window_drag_region()
                .child(self.brand(cx));
            if platform == Platform::MacOs {
                logo_row = logo_row.mt(px(-sb::TOP_STRIP_LOGO_OVERLAP));
            } else {
                logo_row = logo_row.child(self.sidebar_toggle(true, cx));
            }
            column
                .child(logo_row)
                .child(
                    div()
                        .flex()
                        .flex_none()
                        .items_center()
                        .gap(px(sb::LABEL_GAP))
                        .mx(px(sb::PAINT_INSET + 1.0))
                        .mb(px(6.0))
                        .child(self.new_session_button(true, cx)),
                )
                .child(
                    div().flex_1().min_h_0().child(scroll_area(
                        "sidebar-scroll",
                        &self.sidebar_scroll,
                        Elevation::L2,
                        div()
                            .flex()
                            .flex_col()
                            .px(px(sb::PAINT_INSET))
                            .child(self.panel_navigation(true, cx))
                            .child(
                                div()
                                    .px(px(sb::ROW_PADDING - sb::PAINT_INSET))
                                    .pt(px(12.0))
                                    .text_size(px(12.0))
                                    .line_height(px(20.0))
                                    .text_color(p.alias_label_tertiary)
                                    .child(truncated(navigation)),
                            ),
                        cx,
                    )),
                )
                .child(self.settings_trigger(true, cx))
        } else {
            div()
                .flex()
                .flex_col()
                .items_center()
                .size_full()
                .gap(px(sb::RAIL_GAP))
                .pt(px(sb::RAIL_PADDING_TOP
                    + if platform == Platform::MacOs {
                        sb::TOP_STRIP_HEIGHT - sb::RAIL_PADDING_TOP
                    } else {
                        0.0
                    }))
                .px(px(sb::RAIL_PADDING_X))
                .pb(px(sb::RAIL_PADDING_BOTTOM))
                .window_drag_region()
                .child(self.sidebar_toggle(false, cx))
                .child(self.new_session_button(false, cx))
                .child(self.panel_navigation(false, cx))
                .child(div().flex_1())
                .child(self.settings_trigger(false, cx))
        };
        root.child(content)
    }

    fn cycle_locale(&mut self, cx: &mut Context<Self>) {
        let current = cx.global::<Catalog>().locale();
        let index = Locale::ALL.iter().position(|l| *l == current).unwrap_or(0);
        let next = Locale::ALL[(index + 1) % Locale::ALL.len()];
        cx.update_global::<Catalog, _>(|catalog, _| catalog.set_locale(next));
        self.persist_setting("locale", "preference", json!(next.code()));
        cx.notify();
    }

    fn cycle_appearance(&mut self, cx: &mut Context<Self>) {
        let preference = cx.theme().preference.next();
        cx.update_global::<Theme, _>(|theme, _| {
            theme.set_preference(preference);
        });
        let stored = match preference {
            dsh_ui_prelude::ThemePreference::System => "system",
            dsh_ui_prelude::ThemePreference::Light => "light",
            dsh_ui_prelude::ThemePreference::Dark => "dark",
        };
        self.persist_setting("ui-theme", "preference", json!(stored));
        cx.notify();
    }

    fn settings_rows(&self, cx: &App) -> Vec<SettingsSectionRow> {
        let locale = cx.global::<Catalog>().locale();
        let language = locale.code();
        let models = ModelsCopy::current(cx);
        vec![
            SettingsSectionRow {
                id: "account".into(),
                order: -10,
                label: account_copy(locale, "nav").unwrap_or("Account").into(),
            },
            SettingsSectionRow {
                id: "general".into(),
                order: 0,
                label: settings_shell::copy(locale, "general.nav").into(),
            },
            SettingsSectionRow {
                id: "models".into(),
                order: 10,
                label: models.text("nav"),
            },
            SettingsSectionRow {
                id: "agent-presets".into(),
                order: 20,
                label: AgentPresetCopy::new(locale).t("nav").to_string(),
            },
            SettingsSectionRow {
                id: "plugins".into(),
                order: 30,
                label: plugin_copy(language, "settingsEntry", &[]),
            },
        ]
    }

    fn settings_row(
        &self,
        title: impl Into<SharedString>,
        description: Option<SharedString>,
        control: Option<gpui::AnyElement>,
        cx: &App,
    ) -> Div {
        let p = cx.theme().palette;
        let mut text = div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .gap(px(3.0))
            .pr(px(24.0))
            .child(
                truncated(title.into())
                    .text_size(px(14.0))
                    .line_height(px(22.0))
                    .text_color(p.alias_label_primary),
            );
        if let Some(description) = description {
            text = text.child(
                div()
                    .text_size(px(12.0))
                    .line_height(px(18.0))
                    .text_color(p.alias_label_tertiary)
                    .child(description),
            );
        }
        let mut row = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.0))
            .py(px(14.0))
            .border_b(px(0.5))
            .border_color(p.alias_border_l2)
            .child(text);
        if let Some(control) = control {
            row = row.child(control);
        }
        row
    }

    fn settings_button(
        &self,
        id: &'static str,
        label: SharedString,
        on_click: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let p = cx.theme().palette;
        div()
            .id(id)
            .flex()
            .items_center()
            .justify_center()
            .min_w(px(88.0))
            .h(px(34.0))
            .px(px(12.0))
            .rounded(px(radius::MD))
            .bg(p.alias_bg_module_platform)
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .cursor_pointer()
            .text_size(px(13.0))
            .text_color(p.alias_label_primary)
            .child(label)
            .on_click(cx.listener(move |this, _, window, cx| on_click(this, window, cx)))
            .into_any_element()
    }

    fn general_settings_body(&mut self, cx: &mut Context<Self>) -> Div {
        let locale = cx.global::<Catalog>().locale();
        let language = locale.code();
        let p = cx.theme().palette;
        let mut col = div().flex().flex_col().w_full();

        let language_label = match locale {
            Locale::Zh => "中文",
            Locale::En => "English",
            Locale::Ja => "日本語",
            Locale::Es => "Español",
            Locale::Fr => "Français",
            Locale::De => "Deutsch",
            Locale::Ru => "Русский",
            Locale::Pt => "Português",
        };
        let language_title = match locale {
            Locale::Zh => "语言",
            Locale::Ja => "言語",
            Locale::Es => "Idioma",
            Locale::Fr => "Langue",
            Locale::De => "Sprache",
            Locale::Ru => "Язык",
            Locale::Pt => "Idioma",
            Locale::En => "Language",
        };
        if self.settings_loading {
            col = col.child(
                div()
                    .py(px(8.0))
                    .text_size(px(13.0))
                    .text_color(p.alias_label_secondary)
                    .child(cx.t(ns::COMMON, "loading")),
            );
        }
        if self.settings_error.is_some() {
            col = col.child(
                div()
                    .py(px(8.0))
                    .text_size(px(13.0))
                    .text_color(p.alias_state_error_primary)
                    .child(cx.t(ns::COMMON, "load.failed")),
            );
        }

        col = col.child(self.settings_row(
            language_title,
            None,
            Some(self.settings_button(
                "settings-language",
                language_label.into(),
                |this, _, cx| {
                    if this.settings_writable {
                        this.cycle_locale(cx);
                    }
                },
                cx,
            )),
            cx,
        ));

        let appearance = match cx.theme().preference {
            dsh_ui_prelude::ThemePreference::System => theme_copy(language, "appearance.system"),
            dsh_ui_prelude::ThemePreference::Light => theme_copy(language, "appearance.light"),
            dsh_ui_prelude::ThemePreference::Dark => theme_copy(language, "appearance.dark"),
        };
        col = col.child(self.settings_row(
            theme_copy(language, "appearance.title"),
            None,
            Some(self.settings_button(
                "settings-appearance",
                appearance.into(),
                |this, _, cx| {
                    if this.settings_writable {
                        this.cycle_appearance(cx);
                    }
                },
                cx,
            )),
            cx,
        ));

        let dev_title = settings_shell::copy(locale, "developerTools.title");
        let dev_description = settings_shell::copy(locale, "developerTools.description");
        let toggle_label = if self.developer_tools {
            cx.t(ns::COMMON, "close")
        } else {
            cx.t(ns::COMMON, "ok")
        };
        let enabled = self.developer_tools;
        col = col.child(
            self.settings_row(
                dev_title,
                Some(dev_description.into()),
                Some(
                    div()
                        .id("settings-developer-tools")
                        .flex()
                        .items_center()
                        .w(px(36.0))
                        .h(px(20.0))
                        .p(px(2.0))
                        .rounded(px(radius::PILL))
                        .cursor_pointer()
                        .bg(if enabled {
                            p.alias_brand_primary
                        } else {
                            p.alias_border_l1
                        })
                        .when(enabled, |d| d.justify_end())
                        .when(!enabled, |d| d.justify_start())
                        .child(
                            div()
                                .size(px(16.0))
                                .rounded(px(radius::PILL))
                                .bg(p.alias_label_on_color),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.developer_tools = !this.developer_tools;
                            cx.notify();
                        }))
                        .into_any_element(),
                ),
                cx,
            ),
        );
        let _ = toggle_label;

        col = col.child(
            self.settings_row(
                permission_copy::settings(locale, "title"),
                Some(permission_copy::settings(locale, "description").into()),
                Some(
                    div()
                        .text_size(px(13.0))
                        .text_color(p.alias_label_secondary)
                        .child(permission_copy::settings(locale, "preset.workspaceWrite"))
                        .into_any_element(),
                ),
                cx,
            ),
        );

        col = col.child(
            self.settings_row(
                session_log_copy(locale, "title").unwrap_or("Session log"),
                Some(session_log_copy(locale, "description").unwrap_or("").into()),
                Some(
                    div()
                        .id("settings-session-log-upload")
                        .flex()
                        .items_center()
                        .w(px(36.0))
                        .h(px(20.0))
                        .p(px(2.0))
                        .rounded(px(radius::PILL))
                        .cursor_pointer()
                        .bg(if self.session_log_upload {
                            p.alias_brand_primary
                        } else {
                            p.alias_border_l1
                        })
                        .when(self.session_log_upload, |d| d.justify_end())
                        .when(!self.session_log_upload, |d| d.justify_start())
                        .child(
                            div()
                                .size(px(16.0))
                                .rounded(px(radius::PILL))
                                .bg(p.alias_label_on_color),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.session_log_upload = !this.session_log_upload;
                            cx.notify();
                        }))
                        .into_any_element(),
                ),
                cx,
            ),
        );

        col.child(
            self.settings_row(
                settings_shell::copy(locale, "version.label"),
                None,
                Some(
                    div()
                        .text_size(px(13.0))
                        .text_color(p.alias_label_secondary)
                        .child(env!("CARGO_PKG_VERSION"))
                        .into_any_element(),
                ),
                cx,
            ),
        )
    }

    fn simple_settings_body(&self, active: &str, cx: &mut Context<Self>) -> Div {
        let locale = cx.global::<Catalog>().locale();
        let p = cx.theme().palette;
        let title: SharedString = match active {
            "account" => account_copy(locale, "signedOut")
                .unwrap_or("Not signed in")
                .into(),
            "models" => ModelsCopy::current(cx).text("title").into(),
            "agent-presets" => AgentPresetCopy::new(locale).t("sectionIntro"),
            "plugins" => plugin_copy(locale.code(), "manager.title", &[]).into(),
            _ => active.to_string().into(),
        };
        let detail: SharedString = match active {
            "account" => account_copy(locale, "profileUnavailable")
                .unwrap_or("Account details are not available yet.")
                .into(),
            "models" => ModelsCopy::current(cx).text("intro").into(),
            "agent-presets" => AgentPresetCopy::new(locale).t("sectionIntro"),
            "plugins" => plugin_copy(locale.code(), "manager.search.placeholder", &[]).into(),
            _ => "".into(),
        };
        let mut body = div().flex().flex_col().gap(px(12.0)).w_full().child(
            div()
                .text_size(px(15.0))
                .line_height(px(22.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.alias_label_primary)
                .child(title),
        );
        if !detail.is_empty() {
            body = body.child(
                div()
                    .text_size(px(13.0))
                    .line_height(px(20.0))
                    .text_color(p.alias_label_secondary)
                    .child(detail),
            );
        }
        if active == "agent-presets" {
            if let Some(roster) = &self.agent_presets {
                if let Some(presets) = roster.get("presets").and_then(Value::as_array) {
                    for preset in presets {
                        let id = preset.get("id").and_then(Value::as_str).unwrap_or("");
                        let copy = AgentPresetCopy::new(locale);
                        let builtin = match id {
                            "standard" => Some(copy.t("presetStandardName")),
                            "ptc" => Some(copy.t("presetPtcName")),
                            "minimal" => Some(copy.t("presetMinimalName")),
                            "cordis" => Some(copy.t("presetCordisName")),
                            _ => None,
                        };
                        let name = builtin.unwrap_or_else(|| {
                            SharedString::from(
                                preset
                                    .get("name")
                                    .and_then(Value::as_str)
                                    .unwrap_or(id)
                                    .to_owned(),
                            )
                        });
                        let description = preset
                            .get("description")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .unwrap_or_else(|| copy.t("noDescription").to_string());
                        let mut row = self.settings_row(name, Some(description.into()), None, cx);
                        if preset.get("broken").and_then(Value::as_str).is_some() {
                            row = row.child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(p.alias_state_error_primary)
                                    .child(copy.t("brokenBadge")),
                            );
                        }
                        body = body.child(row);
                    }
                }
            } else {
                body = body.child(
                    div()
                        .text_color(p.alias_label_secondary)
                        .child(cx.t(ns::COMMON, "loading")),
                );
            }
        }
        if active == "plugins" {
            if let Some(bundles) = &self.plugin_bundles {
                if let Some(bundles) = bundles.as_array() {
                    for bundle in bundles {
                        let name = bundle.get("name").and_then(Value::as_str).unwrap_or("");
                        let description = bundle
                            .get("description")
                            .and_then(Value::as_str)
                            .or_else(|| {
                                bundle
                                    .pointer("/meta/description/english")
                                    .and_then(Value::as_str)
                            });
                        let enabled = bundle
                            .get("enabled")
                            .and_then(Value::as_bool)
                            .unwrap_or(false);
                        body =
                            body.child(
                                self.settings_row(
                                    SharedString::from(name.to_owned()),
                                    description.map(|text| SharedString::from(text.to_owned())),
                                    Some(
                                        div()
                                            .text_size(px(12.0))
                                            .text_color(if enabled {
                                                p.alias_brand_primary
                                            } else {
                                                p.alias_label_tertiary
                                            })
                                            .child(
                                                icon(if enabled {
                                                    "check-outline"
                                                } else {
                                                    "close-outline"
                                                })
                                                .size(14.0)
                                                .color(if enabled {
                                                    p.alias_brand_primary
                                                } else {
                                                    p.alias_label_tertiary
                                                }),
                                            )
                                            .into_any_element(),
                                    ),
                                    cx,
                                ),
                            );
                    }
                }
            } else {
                body = body.child(
                    div()
                        .text_color(p.alias_label_secondary)
                        .child(cx.t(ns::COMMON, "loading")),
                );
            }
        }
        if false {
            body = body.child(
                div()
                    .id("settings-open-plugins-panel")
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(180.0))
                    .h(px(34.0))
                    .rounded(px(radius::MD))
                    .bg(p.alias_bg_module_platform)
                    .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                    .cursor_pointer()
                    .child(plugin_copy(locale.code(), "panel", &[]))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.sidebar_state.select_panel("plugins");
                        this.settings_state.close();
                        cx.notify();
                    })),
            );
        }
        body
    }

    fn settings_section_body(
        &mut self,
        active: Option<&str>,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        match active.unwrap_or("general") {
            "general" => self.general_settings_body(cx).into_any_element(),
            other => self.simple_settings_body(other, cx).into_any_element(),
        }
    }

    fn composer(
        &self,
        hero: bool,
        column: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        let token = theme.typography.composer();
        let family = theme.typography.text_family.clone();
        let shadow = theme.elevation_soft(p.alias_border_l2);
        let focused = self.composer_focus.is_focused(window);
        let placeholder = cx.t(
            ns::CONVERSATION,
            if hero {
                "placeholder.hero"
            } else {
                "placeholder.default"
            },
        );
        let empty = self.draft.is_empty();
        let caret = || {
            div()
                .flex_none()
                .w(px(1.5))
                .h(px(token.size + 4.0))
                .bg(p.alias_state_business_primary)
        };
        let lines: Vec<_> = self
            .draft
            .split('\n')
            .map(|l| SharedString::from(l.to_string()))
            .collect();
        let last = lines.len().saturating_sub(1);
        let text = div()
            .flex()
            .flex_col()
            .text_color(p.alias_label_primary)
            .children(lines.into_iter().enumerate().map(|(i, line)| {
                div()
                    .flex()
                    .items_center()
                    .min_h(px(token.line_height))
                    .child(line)
                    .when(focused && i == last, |row| row.child(caret()))
            }));
        let input = div()
            .relative()
            .min_h(px(if hero {
                cm::INPUT_MIN_HERO
            } else {
                cm::INPUT_MIN_DOCKED
            }))
            .max_h(px(cm::TEXT_MAX_HEIGHT))
            .mr(px(cm::SCROLL_MARGIN_RIGHT))
            .pt(px(cm::INPUT_PADDING.0))
            .pr(px(cm::INPUT_PADDING.1))
            .pl(px(cm::INPUT_PADDING.3))
            .font_family(family)
            .child(text)
            .when(empty, |el| {
                el.child(
                    truncated(placeholder)
                        .absolute()
                        .top(px(cm::INPUT_PADDING.0))
                        .left(px(cm::INPUT_PADDING.3 + if focused { 2.0 } else { 0.0 }))
                        .right(px(cm::INPUT_PADDING.1))
                        .text_color(p.alias_label_caption),
                )
            });
        let round = |id: &'static str, glyph: &'static str, bg, fg| {
            div()
                .id(id)
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(cm::ROUND_BUTTON))
                .rounded(px(radius::PILL))
                .cursor_pointer()
                .bg(bg)
                .child(icon(glyph).size(16.0).color(fg))
        };
        let send = round(
            "composer-send",
            "send-outline",
            p.alias_button_info_fill,
            p.alias_label_on_color,
        )
        .when(empty, |b| b.opacity(0.4).cursor_default())
        .on_click(cx.listener(|this, _, window, cx| this.send(&SendMessage, window, cx)));
        let card = div()
            .id("composer-card")
            .flex()
            .flex_col()
            .gap(px(cm::CARD_GAP))
            .w_full()
            .max_w(px(cm::card_max_width(column)))
            .pt(px(cm::CARD_PADDING_TOP))
            .rounded(px(cm::CARD_RADIUS))
            .bg(p.specific_input_major)
            .shadow(shadow)
            .text_size(px(token.size))
            .line_height(px(token.line_height))
            .track_focus(&self.composer_focus)
            .on_key_down(cx.listener(Self::composer_key))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.composer_focus);
                    cx.notify();
                }),
            )
            .child(input)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(cm::ROW_GAP))
                    .pt(px(cm::ROW_PADDING.0))
                    .px(px(cm::ROW_PADDING.1))
                    .pb(px(cm::ROW_PADDING.2))
                    .child(round(
                        "composer-add",
                        "plus-outline",
                        p.specific_selector,
                        p.alias_label_primary,
                    ))
                    .child(send),
            );
        div().flex().justify_center().w_full().child(card)
    }

    fn conversation(
        &self,
        column: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        let platform = theme.platform;
        let typography = theme.typography.clone();
        let blank = self.messages.is_empty();
        let clearance = if self.sidebar_open {
            0.0
        } else {
            leading_chrome_clearance(platform, window.is_fullscreen())
        };
        let title: SharedString = self
            .messages
            .first()
            .map(|m| m.body.clone())
            .unwrap_or_else(|| cx.t(ns::SIDEBAR, "session.new.label"));
        let header = div()
            .flex()
            .flex_none()
            .items_start()
            .w_full()
            .min_h(px(if blank {
                conv::HEADER_BLANK_HEIGHT
            } else {
                conv::HEADER_MIN_HEIGHT
            }))
            .pt(px(conv::HEADER_PADDING_TOP))
            .pl(px(conv::HEADER_PADDING_LEFT + clearance))
            .pr(px(conv::HEADER_PADDING_RIGHT))
            .window_drag_region()
            .when(!blank, |h| {
                h.child(
                    div()
                        .flex()
                        .items_center()
                        .min_w_0()
                        .min_h(px(conv::TITLE_ROW_MIN_HEIGHT))
                        .child(
                            truncated(title)
                                .text_size(px(16.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.alias_label_primary),
                        ),
                )
            })
            .when(platform.has_custom_titlebar(), |h| {
                h.child(div().flex_1()).child(windows_caption_controls(cx))
            });
        let body = if blank {
            div()
                .flex()
                .flex_1()
                .items_center()
                .justify_center()
                .min_w_0()
                .px(px(conv::HERO_PADDING_X))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(conv::HERO_STACK_GAP))
                        .w_full()
                        .max_w(px(cm::card_max_width(column)))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .justify_center()
                                .gap(px(conv::HERO_HEADLINE_GAP))
                                .text_size(px(conv::HERO_HEADLINE_SIZE))
                                .line_height(px(conv::HERO_HEADLINE_LINE_HEIGHT))
                                .font_weight(FontWeight(conv::HERO_HEADLINE_WEIGHT))
                                .text_color(p.alias_label_primary)
                                .child(FishLogo::new(36.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(conv::HERO_TITLE_GAP))
                                        .child(cx.t(ns::CONVERSATION, "hero.headline"))
                                        .child(
                                            div()
                                                .mt(px(2.0))
                                                .pt(px(1.0))
                                                .px(px(7.0))
                                                .border(px(0.5))
                                                .border_color(p.alias_interactive_bg_hover)
                                                .rounded(px(radius::PILL))
                                                .bg(p.alias_state_business_tertiary)
                                                .text_color(p.alias_label_primary_bluish)
                                                .font_family(typography.code_family.clone())
                                                .text_size(px(12.0))
                                                .line_height(px(18.0))
                                                .font_weight(FontWeight::MEDIUM)
                                                .whitespace_nowrap()
                                                .child(cx.t(ns::CONVERSATION, "hero.preview")),
                                        ),
                                ),
                        )
                        .child(self.composer(true, column, window, cx)),
                )
                .into_any_element()
        } else {
            let width = conv::chat_content_width(column);
            let base = typography.markdown_base();
            let transcript = div()
                .flex()
                .flex_col()
                .items_center()
                .w_full()
                .py(px(16.0))
                .gap(px(16.0))
                .children(self.messages.iter().map(|m| {
                    let row = div().flex().w(px(width)).max_w(relative(1.0));
                    let text = Self::text(base)
                        .text_color(p.alias_label_primary)
                        .child(m.body.clone());
                    if m.from_user {
                        row.justify_end().child(
                            text.max_w(relative(0.8))
                                .px(px(12.0))
                                .py(px(8.0))
                                .rounded(px(radius::MD))
                                .bg(p.specific_bubble),
                        )
                    } else {
                        row.child(text)
                    }
                }));
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(scroll_area(
                    "transcript",
                    &self.transcript_scroll,
                    Elevation::L1,
                    transcript,
                    cx,
                ))
                .child(
                    div()
                        .px(px(cm::SIDE_CLEARANCE))
                        .pb(px(cm::DOCK_BOTTOM))
                        .child(self.composer(false, column, window, cx)),
                )
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .bg(p.alias_bg_base)
            .font_family(typography.text_family.clone())
            .child(header)
            .child(body)
    }
}

impl Render for HarnessShell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = f32::from(window.viewport_size().width);
        if layout::should_auto_collapse(self.last_viewport, viewport) {
            self.sidebar_open = false;
        }
        self.last_viewport = viewport;
        let presentation = SidebarPresentation::for_viewport(viewport);
        let drawer = presentation == SidebarPresentation::Drawer;
        let requested = if self.sidebar_open && !drawer {
            self.sidebar_width
        } else {
            0.0
        };
        let collapsed = if drawer {
            0.0
        } else {
            layout::SIDEBAR_COLLAPSED
        };
        let columns = layout::compute_columns(viewport, requested, 0.0, collapsed, false);
        let theme = cx.theme();
        let p = theme.palette;
        let background = theme.window_background();
        let mut root = div()
            .id("harness-shell")
            .relative()
            .flex()
            .size_full()
            .bg(background)
            .key_context("HarnessShell")
            .on_action(cx.listener(Self::toggle_sidebar))
            .on_action(cx.listener(Self::new_session))
            .on_action(cx.listener(Self::close_drawer))
            .on_action(cx.listener(Self::open_settings))
            .on_action(cx.listener(|_, _: &FocusNext, window, _| window.focus_next()))
            .on_action(cx.listener(|_, _: &FocusPrevious, window, _| window.focus_prev()))
            .capture_key_down(cx.listener(|_, _: &KeyDownEvent, _, cx| {
                if InputModality::set(cx, InputModality::Keyboard) {
                    cx.notify();
                }
            }))
            .capture_any_mouse_down(cx.listener(|_, _, _, cx| {
                if InputModality::set(cx, InputModality::Pointer) {
                    cx.notify();
                }
            }))
            .on_scroll_wheel(cx.listener(|_, _, _, cx| cx.notify()));
        if columns.sidebar > 0.0 {
            root = root.child(self.sidebar(columns.sidebar, false, cx));
        }
        root = root.child(self.conversation(columns.center, window, cx));
        if self.settings_state.open {
            let rows = self.settings_rows(cx);
            let active = self
                .settings_state
                .resolved_active(&rows)
                .map(str::to_owned);
            let body = self.settings_section_body(active.as_deref(), cx);
            root = root.child(settings_shell::render_settings_modal(
                &rows,
                active.as_deref(),
                Some(&self.settings_document),
                &self.settings_nav_scroll,
                &self.settings_options_scroll,
                body,
                cx.global::<Catalog>().locale(),
                &self.settings_dispatch,
                cx,
            ));
        }
        if drawer && self.sidebar_open {
            let width = layout::SIDEBAR_DEFAULT.min(viewport);
            root = root
                .child(
                    div()
                        .id("drawer-mask")
                        .absolute()
                        .inset_0()
                        .bg(p.alias_bg_mask_1)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.sidebar_open = false;
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .h_full()
                        .shadow(cx.theme().elevation_prominent(p.alias_border_l2))
                        .child(self.sidebar(width, true, cx)),
                );
        }
        root
    }
}

struct Tooltip(SharedString);

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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

#[cfg(target_os = "macos")]
fn apply_sidebar_vibrancy_material() {
    use cocoa::appkit::{NSVisualEffectMaterial, NSVisualEffectView, NSWindow};
    use cocoa::base::id;
    use objc::{class, msg_send, sel, sel_impl};

    unsafe {
        let app: id = msg_send![class!(NSApplication), sharedApplication];
        let windows: id = msg_send![app, windows];
        let window_count: usize = msg_send![windows, count];
        for window_index in 0..window_count {
            let window: id = msg_send![windows, objectAtIndex: window_index];
            let content: id = window.contentView();
            if content.is_null() {
                continue;
            }
            let subviews: id = msg_send![content, subviews];
            let view_count: usize = msg_send![subviews, count];
            for view_index in 0..view_count {
                let view: id = msg_send![subviews, objectAtIndex: view_index];
                let is_effect_view: bool =
                    msg_send![view, isKindOfClass: class!(NSVisualEffectView)];
                if is_effect_view {
                    // gpui's generic blurred window uses Selection; Electron's
                    // `vibrancy: "sidebar"` contract requires Sidebar.
                    view.setMaterial_(NSVisualEffectMaterial::Sidebar);
                }
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
fn apply_sidebar_vibrancy_material() {}

fn open_main_window(cx: &mut App, host_bridge: &HostBridge) {
    let platform = Platform::current();
    let title = cx.t(ns::COMMON, "brand.localBuild");
    let options = main_window_options(cx, platform, title);
    cx.open_window(options, |window, cx| {
        cx.new(|cx| HarnessShell::new(window, cx, host_bridge.clone()))
    })
    .expect("open main window");
    apply_sidebar_vibrancy_material();
}

/// Focus or recreate the primary window, never during quit.
fn focus_primary_window(launch: &launch::Launch, host_bridge: &HostBridge, cx: &mut App) {
    if launch.is_quitting() {
        return;
    }
    match cx.windows().first().copied() {
        Some(window) => {
            let _ = window.update(cx, |_, window, _| window.activate_window());
        }
        None => open_main_window(cx, host_bridge),
    }
    cx.activate(true);
}

fn main() {
    let mut launch = match launch::Launch::claim() {
        launch::Startup::Owner(launch) => launch,
        launch::Startup::Forwarded => return,
    };
    let activations = launch.activations();
    let backend_states = launch.backend_states();
    let launch = std::rc::Rc::new(launch);
    let host_bridge = HostBridge {
        backend: launch.backend(),
        runtime: launch.runtime_handle(),
    };
    let application = Application::new().with_assets(DshAssets::new());
    {
        let launch = launch.clone();
        application.on_open_urls(move |urls| launch.open_urls(urls));
    }
    {
        let launch = launch.clone();
        let host_bridge = host_bridge.clone();
        application.on_reopen(move |cx| {
            if cx.windows().is_empty() {
                focus_primary_window(&launch, &host_bridge, cx);
            }
        });
    }
    application.run(move |cx: &mut App| {
        let system = Appearance::from_window(cx.window_appearance());
        dsh_ui_prelude::init(cx, system, Locale::detect());
        cx.bind_keys([
            KeyBinding::new("secondary-b", ToggleSidebar, None),
            KeyBinding::new("secondary-n", NewSession, None),
            KeyBinding::new("tab", FocusNext, None),
            KeyBinding::new("shift-tab", FocusPrevious, None),
            KeyBinding::new("escape", CloseDrawer, None),
            KeyBinding::new("secondary-comma", OpenSettings, None),
            KeyBinding::new("cmd-q", Quit, None),
        ]);
        {
            let launch = launch.clone();
            cx.on_action(move |_: &Quit, cx| {
                let stopped = launch.quit();
                cx.spawn(async move |cx| {
                    stopped.await;
                    let _ = cx.update(|cx| cx.quit());
                })
                .detach();
            });
        }
        if let Some(mut activations) = activations {
            let launch = launch.clone();
            let host_bridge = host_bridge.clone();
            cx.spawn(async move |cx| {
                while activations.recv().await.is_some() {
                    let launch = launch.clone();
                    if cx
                        .update(|cx| focus_primary_window(&launch, &host_bridge, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        if let Some(mut states) = backend_states {
            cx.spawn(async move |_| {
                while let Some(state) = states.recv().await {
                    eprintln!("dsh-gpui: backend {state:?}");
                }
            })
            .detach();
        }
        launch.start_backend();
        open_main_window(cx, &host_bridge);
        cx.activate(true);
    });
}
