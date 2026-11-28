//! Native GPUI shell for DeepSeek Harness: AppFrame columns, sidebar, conversation and composer.

mod launch;
mod terminal;

use dsh_client_ui_sidebar_right::units::u161a::{SidebarRightController, occurrence_key};
use dsh_client_ui_sidebar_terminal::units::u168c::{
    TerminalPhase, TerminalProcessState, TerminalStatus, TerminalViewState, fit_grid,
    status_locale_key, terminal_copy, terminal_status,
};
use std::time::Duration;
use terminal::{ProcessState, TerminalManager, TerminalSnapshot, discover_shells};

use dsh_ui_prelude::components::{icon_button, scroll_area, truncated};
use dsh_ui_prelude::gpui::{
    self, App, Application, Context, FocusHandle, FontWeight, KeyBinding, KeyDownEvent,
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
    ActiveTheme, Appearance, DshAssets, Elevation, FishLogo, FocusRing, InputModality, Locale,
    Localize, Platform, Theme, WindowDragRegion, icon,
};

actions!(
    dsh,
    [
        ToggleSidebar,
        NewSession,
        SendMessage,
        FocusNext,
        FocusPrevious,
        CloseDrawer,
        ToggleTerminal,
        NewTerminal,
        Quit
    ]
);

struct Message {
    from_user: bool,
    body: SharedString,
}

struct HarnessShell {
    sidebar_open: bool,
    sidebar_width: f32,
    last_viewport: f32,
    composer_focus: FocusHandle,
    toggle_focus: FocusHandle,
    new_session_focus: FocusHandle,
    terminal_focus: FocusHandle,
    terminal_sidebar: SidebarRightController,
    terminal_manager: TerminalManager,
    terminal_shells: Vec<terminal::TerminalShell>,
    terminal_selected_shell: Option<String>,
    terminal_error: Option<String>,
    terminal_scroll: ScrollHandle,
    terminal_pump_started: bool,
    draft: String,
    messages: Vec<Message>,
    transcript_scroll: ScrollHandle,
    sidebar_scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl HarnessShell {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let appearance = cx.observe_window_appearance(window, |_, window, cx| {
            let system = Appearance::from_window(window.appearance());
            cx.update_global::<Theme, _>(|theme, _| theme.set_system_appearance(system));
            cx.notify();
        });
        let composer_focus = cx.focus_handle().tab_index(3).tab_stop(true);
        window.focus(&composer_focus);
        let terminal_shutdown = cx.on_app_quit(|this, _| {
            this.terminal_manager.close_all();
            async move {}
        });
        Self {
            sidebar_open: f32::from(window.viewport_size().width) >= layout::SIDEBAR_AUTO_COLLAPSE,
            sidebar_width: layout::SIDEBAR_DEFAULT,
            last_viewport: f32::from(window.viewport_size().width),
            composer_focus,
            toggle_focus: cx.focus_handle().tab_index(1).tab_stop(true),
            new_session_focus: cx.focus_handle().tab_index(2).tab_stop(true),
            terminal_focus: cx.focus_handle().tab_index(4).tab_stop(true),
            terminal_sidebar: SidebarRightController::new("gpui-local"),
            terminal_manager: TerminalManager::default(),
            terminal_shells: discover_shells(),
            terminal_selected_shell: None,
            terminal_error: None,
            terminal_scroll: ScrollHandle::new(),
            terminal_pump_started: false,
            draft: String::new(),
            messages: Vec::new(),
            transcript_scroll: ScrollHandle::new(),
            sidebar_scroll: ScrollHandle::new(),
            _subscriptions: vec![appearance, terminal_shutdown],
        }
    }

    fn toggle_sidebar(&mut self, _: &ToggleSidebar, _: &mut Window, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        cx.notify();
    }

    fn close_drawer(&mut self, _: &CloseDrawer, window: &mut Window, cx: &mut Context<Self>) {
        if SidebarPresentation::for_viewport(f32::from(window.viewport_size().width))
            == SidebarPresentation::Drawer
        {
            self.sidebar_open = false;
            cx.notify();
        }
    }

    fn new_session(&mut self, _: &NewSession, window: &mut Window, cx: &mut Context<Self>) {
        self.messages.clear();
        self.draft.clear();
        window.focus(&self.composer_focus);
        cx.notify();
    }

    fn toggle_terminal(&mut self, _: &ToggleTerminal, _: &mut Window, cx: &mut Context<Self>) {
        self.terminal_sidebar.toggle_expanded();
        cx.notify();
    }

    fn new_terminal(&mut self, _: &NewTerminal, window: &mut Window, cx: &mut Context<Self>) {
        self.open_terminal(None, window, cx);
    }

    fn open_terminal(
        &mut self,
        shell_path: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shell = shell_path.or_else(|| self.terminal_selected_shell.clone());
        match self.terminal_manager.create(shell.as_deref(), 120, 32) {
            Ok(terminal_id) => {
                self.terminal_error = None;
                let key = self.terminal_sidebar.open_content(
                    "terminal",
                    Some(format!("sidebar://terminal/{terminal_id}")),
                    Some(terminal_id),
                    None,
                );
                self.terminal_sidebar.layout.primary.active = Some(key);
                window.focus(&self.terminal_focus);
            }
            Err(error) => {
                self.terminal_error = Some(error);
                self.terminal_sidebar.layout.expanded = true;
                self.terminal_sidebar.hidden = false;
            }
        }
        cx.notify();
    }

    fn terminal_id_for_key(&self, key: &str) -> Option<String> {
        let panes = [&self.terminal_sidebar.layout.primary]
            .into_iter()
            .chain(self.terminal_sidebar.layout.secondary.iter())
            .chain(self.terminal_sidebar.layout.floating.values());
        for pane in panes {
            if let Some(tab) = pane.tabs.iter().find(|tab| occurrence_key(tab) == key) {
                return tab.content_key.clone();
            }
        }
        None
    }

    fn select_terminal_tab(&mut self, key: &str) {
        if self
            .terminal_sidebar
            .layout
            .primary
            .tabs
            .iter()
            .any(|tab| occurrence_key(tab) == key)
        {
            self.terminal_sidebar.layout.primary.active = Some(key.into());
            return;
        }
        if let Some(secondary) = &mut self.terminal_sidebar.layout.secondary
            && secondary.tabs.iter().any(|tab| occurrence_key(tab) == key)
        {
            secondary.active = Some(key.into());
            return;
        }
        for pane in self.terminal_sidebar.layout.floating.values_mut() {
            if pane.tabs.iter().any(|tab| occurrence_key(tab) == key) {
                pane.active = Some(key.into());
                return;
            }
        }
    }

    fn close_terminal_tab(&mut self, key: &str) {
        if let Some(terminal_id) = self.terminal_id_for_key(key) {
            self.terminal_manager.close(&terminal_id);
        }
        self.terminal_sidebar.close(key);
    }

    fn active_terminal(&self) -> Option<(String, TerminalSnapshot)> {
        let key = self
            .terminal_sidebar
            .layout
            .primary
            .active
            .clone()
            .or_else(|| {
                self.terminal_sidebar
                    .layout
                    .secondary
                    .as_ref()
                    .and_then(|pane| pane.active.clone())
            })?;
        let id = self.terminal_id_for_key(&key)?;
        let terminal = self.terminal_manager.get(&id)?;
        Some((key, terminal.snapshot()))
    }

    fn terminal_view_state(snapshot: &TerminalSnapshot) -> TerminalViewState {
        let running = snapshot.state == ProcessState::Running;
        TerminalViewState {
            phase: TerminalPhase::Connected,
            process_state: Some(match snapshot.state {
                ProcessState::Running => TerminalProcessState::Running,
                ProcessState::Exited => TerminalProcessState::Exited,
                ProcessState::Failed => TerminalProcessState::Failed,
            }),
            exit_code: snapshot.exit_code,
            title: Some(snapshot.title.clone()),
            writable: running,
            error: snapshot.error.clone(),
            issue: None,
            agent_controlled: false,
            sandbox_mode: None,
            screen_text: snapshot.screen.clone(),
            render_revision: snapshot.revision,
            acknowledged_revision: snapshot.revision,
            cols: snapshot.cols,
            rows: snapshot.rows,
            max_cols: terminal::MAX_COLS,
            max_rows: terminal::MAX_ROWS,
        }
    }

    fn write_terminal_input(&mut self, data: &str, typed: bool, cx: &mut Context<Self>) {
        let Some((_, snapshot)) = self.active_terminal() else {
            return;
        };
        if let Some(terminal) = self.terminal_manager.get(&snapshot.id)
            && let Err(error) = terminal.write(data, typed)
        {
            self.terminal_error = Some(error);
        }
        cx.notify();
    }

    fn terminal_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        let paste =
            (ks.modifiers.platform || ks.modifiers.control) && ks.key.eq_ignore_ascii_case("v");
        if paste {
            if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                self.write_terminal_input(&text, true, cx);
            }
            cx.stop_propagation();
            return;
        }
        if ks.modifiers.platform || ks.modifiers.alt {
            return;
        }
        let data = if ks.modifiers.control && ks.key.len() == 1 {
            let byte = ks.key.as_bytes()[0].to_ascii_lowercase();
            match byte {
                b'a'..=b'z' => Some(char::from(byte - b'a' + 1).to_string()),
                b'[' => Some("\x1b".into()),
                b'\\' => Some("\x1c".into()),
                b']' => Some("\x1d".into()),
                _ => None,
            }
        } else {
            match ks.key.as_str() {
                "enter" => Some("\r".into()),
                "backspace" => Some("\x7f".into()),
                "tab" => Some("\t".into()),
                "escape" => Some("\x1b".into()),
                "up" => Some("\x1b[A".into()),
                "down" => Some("\x1b[B".into()),
                "right" => Some("\x1b[C".into()),
                "left" => Some("\x1b[D".into()),
                "home" => Some("\x1b[H".into()),
                "end" => Some("\x1b[F".into()),
                "pageup" => Some("\x1b[5~".into()),
                "pagedown" => Some("\x1b[6~".into()),
                "delete" => Some("\x1b[3~".into()),
                _ => ks.key_char.clone(),
            }
        };
        let Some(data) = data else {
            return;
        };
        let typed = dsh_client_ui_sidebar_terminal::units::u168c::is_typed_input(&data, 0);
        self.write_terminal_input(&data, typed, cx);
        cx.stop_propagation();
    }

    fn start_terminal_pump(&mut self, cx: &mut Context<Self>) {
        if self.terminal_pump_started {
            return;
        }
        self.terminal_pump_started = true;
        cx.spawn(async move |view, cx| {
            loop {
                Timer::after(Duration::from_millis(50)).await;
                let updated = view.update(cx, |this, cx| {
                    let events = this.terminal_manager.drain_events();
                    let dirty = events.iter().any(|event| {
                        let (terminal::TerminalEvent::Output(id)
                        | terminal::TerminalEvent::State(id)) = event;
                        this.terminal_manager.get(id).is_some()
                    });
                    if dirty {
                        cx.notify();
                    }
                });
                if updated.is_err() {
                    break;
                }
            }
        })
        .detach();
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
                .child(scroll_area(
                    "sidebar-scroll",
                    &self.sidebar_scroll,
                    Elevation::L2,
                    div().flex().flex_col().px(px(sb::PAINT_INSET)).child(
                        div()
                            .px(px(sb::ROW_PADDING - sb::PAINT_INSET))
                            .pt(px(12.0))
                            .text_size(px(12.0))
                            .line_height(px(20.0))
                            .text_color(p.alias_label_tertiary)
                            .child(truncated(navigation)),
                    ),
                    cx,
                ))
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
        };
        root.child(content)
    }

    fn terminal_sidebar(
        &self,
        width: f32,
        height: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        let title = terminal_copy(cx, "title", &[]);
        let new_label = terminal_copy(cx, "new", &[]);
        let snapshots = self.terminal_manager.list();
        let active = self.active_terminal();
        let body_height = (height - 118.0).max(80.0);
        if let Some((cols, rows)) = fit_grid(
            width - 18.0,
            body_height,
            7.8,
            18.0,
            terminal::MAX_COLS,
            terminal::MAX_ROWS,
        ) {
            for snapshot in &snapshots {
                if snapshot.state == ProcessState::Running
                    && (snapshot.cols != cols || snapshot.rows != rows)
                    && let Some(terminal) = self.terminal_manager.get(&snapshot.id)
                {
                    let _ = terminal.resize(cols, rows);
                }
            }
        }

        let mut strip = div()
            .flex()
            .flex_none()
            .items_center()
            .h(px(34.0))
            .border_b(px(0.5))
            .border_color(p.alias_border_l1)
            .overflow_hidden();
        for tab in self.terminal_sidebar.layout.primary.tabs.clone() {
            let key = occurrence_key(&tab);
            let active_key =
                self.terminal_sidebar.layout.primary.active.as_deref() == Some(key.as_str());
            let terminal_title = tab
                .content_key
                .as_deref()
                .and_then(|id| self.terminal_manager.get(id))
                .map(|terminal| terminal.snapshot().title)
                .or(tab.title.clone())
                .unwrap_or_else(|| title.to_string());
            let select_key = key.clone();
            let close_key = key.clone();
            strip = strip.child(
                div()
                    .id(SharedString::from(format!("terminal-tab-{key}")))
                    .flex()
                    .items_center()
                    .gap(px(5.0))
                    .h_full()
                    .pl(px(9.0))
                    .pr(px(4.0))
                    .max_w(px(170.0))
                    .cursor_pointer()
                    .border_r(px(0.5))
                    .border_color(p.alias_border_l1)
                    .bg(if active_key {
                        p.alias_bg_base
                    } else {
                        p.alias_bg_layer_1
                    })
                    .text_color(if active_key {
                        p.alias_label_primary
                    } else {
                        p.alias_label_secondary
                    })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.select_terminal_tab(&select_key);
                        window.focus(&this.terminal_focus);
                        cx.notify();
                    }))
                    .child(icon("code-outline").size(12.0))
                    .child(truncated(terminal_title))
                    .child(
                        div()
                            .id(SharedString::from(format!("terminal-close-{close_key}")))
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(18.0))
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .hover(move |style| style.bg(p.alias_button_tool_bar_hover))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.close_terminal_tab(&close_key);
                                cx.stop_propagation();
                                cx.notify();
                            }))
                            .child(icon("close-outline").size(10.0)),
                    ),
            );
        }
        strip = strip.child(
            div()
                .id("terminal-new-tab")
                .flex()
                .items_center()
                .justify_center()
                .size(px(28.0))
                .ml(px(3.0))
                .rounded(px(radius::MD))
                .cursor_pointer()
                .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                .tooltip({
                    let label = new_label.clone();
                    move |_, cx| cx.new(|_| Tooltip(label.clone())).into()
                })
                .on_click(cx.listener(|this, _, window, cx| this.open_terminal(None, window, cx)))
                .child(icon("plus-outline").size(15.0).color(p.alias_label_primary)),
        );

        let mut body = div().flex().flex_col().flex_1().min_h_0();
        if let Some((_, snapshot)) = active {
            let state = Self::terminal_view_state(&snapshot);
            let status = terminal_status(&state);
            if let Some(status) = status {
                let code = snapshot
                    .exit_code
                    .map_or_else(|| "—".into(), |code| code.to_string());
                let text = if matches!(status, TerminalStatus::Exited(_)) {
                    terminal_copy(cx, status_locale_key(&status), &[("code", &code)])
                } else {
                    terminal_copy(cx, status_locale_key(&status), &[])
                };
                let mut row = div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .min_h(px(28.0))
                    .px(px(10.0))
                    .gap(px(8.0))
                    .text_size(px(12.0))
                    .text_color(p.alias_label_secondary)
                    .child(text);
                if matches!(status, TerminalStatus::Exited(_) | TerminalStatus::Closed) {
                    row = row.child(
                        div()
                            .id("terminal-new-ended")
                            .px(px(8.0))
                            .h(px(22.0))
                            .flex()
                            .items_center()
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .bg(p.alias_button_tool_bar_fill)
                            .text_color(p.alias_label_primary)
                            .hover(move |style| style.bg(p.alias_button_tool_bar_hover))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_terminal(None, window, cx)
                            }))
                            .child(new_label.clone()),
                    );
                }
                body = body.child(row);
            }
            let lines: Vec<String> = if snapshot.screen.is_empty() {
                vec![String::new()]
            } else {
                snapshot.screen.lines().map(str::to_owned).collect()
            };
            let focused = self.terminal_focus.is_focused(window);
            let screen_lines = div()
                .flex()
                .flex_col()
                .min_w_0()
                .children(lines.into_iter().map(|line| {
                    div()
                        .h(px(18.0))
                        .whitespace_nowrap()
                        .child(if line.is_empty() {
                            SharedString::from(" ")
                        } else {
                            SharedString::from(line)
                        })
                }));
            body = body.child(
                div()
                    .id("terminal-screen")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .m(px(4.0))
                    .p(px(8.0))
                    .rounded(px(4.0))
                    .bg(p.alias_bg_layer_1)
                    .text_color(if focused {
                        p.alias_label_primary
                    } else {
                        p.alias_label_secondary
                    })
                    .font_family("ui-monospace, SFMono-Regular, Menlo, Consolas, monospace")
                    .text_size(px(13.0))
                    .line_height(px(18.0))
                    .track_focus(&self.terminal_focus)
                    .focus_ring(cx)
                    .on_key_down(cx.listener(Self::terminal_key))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            window.focus(&this.terminal_focus);
                            cx.notify();
                        }),
                    )
                    .relative()
                    .when(
                        focused
                            && snapshot.state == ProcessState::Running
                            && !snapshot.cursor_hidden,
                        |this| {
                            this.child(
                                div()
                                    .absolute()
                                    .left(px(8.0 + f32::from(snapshot.cursor_col) * 7.8))
                                    .top(px(8.0 + f32::from(snapshot.cursor_row) * 18.0))
                                    .w(px(8.0))
                                    .h(px(17.0))
                                    .rounded(px(1.0))
                                    .bg(p.alias_state_business_primary)
                                    .opacity(0.75),
                            )
                        },
                    )
                    .child(scroll_area(
                        "terminal-scroll",
                        &self.terminal_scroll,
                        Elevation::L1,
                        screen_lines,
                        cx,
                    )),
            );
            if let Some(error) = snapshot.error.or(self.terminal_error.clone()) {
                body = body.child(
                    div()
                        .flex_none()
                        .px(px(10.0))
                        .py(px(5.0))
                        .text_size(px(12.0))
                        .text_color(p.alias_state_error_primary)
                        .child(terminal_copy(cx, "failed", &[("message", &error)])),
                );
            }
        } else {
            let mut guide = div()
                .flex()
                .flex_col()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(12.0))
                .px(px(18.0))
                .child(
                    icon("code-outline")
                        .size(34.0)
                        .color(p.alias_label_secondary),
                )
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::MEDIUM)
                        .child(title.clone()),
                )
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(p.alias_label_secondary)
                        .child(terminal_copy(cx, "description", &[])),
                );
            if self.terminal_shells.is_empty() {
                guide = guide.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(p.alias_state_error_primary)
                        .child(terminal_copy(cx, "shellEmpty", &[])),
                );
            } else {
                guide = guide.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .justify_center()
                        .gap(px(6.0))
                        .children(self.terminal_shells.clone().into_iter().map(|shell| {
                            let path = shell.path.clone();
                            div()
                                .id(SharedString::from(format!("terminal-shell-{}", shell.name)))
                                .h(px(26.0))
                                .px(px(9.0))
                                .flex()
                                .items_center()
                                .rounded(px(radius::MD))
                                .cursor_pointer()
                                .bg(p.alias_button_tool_bar_fill)
                                .hover(move |style| style.bg(p.alias_button_tool_bar_hover))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.terminal_selected_shell = Some(path.clone());
                                    this.open_terminal(Some(path.clone()), window, cx);
                                }))
                                .child(shell.name)
                        })),
                );
            }
            if let Some(error) = &self.terminal_error {
                guide = guide.child(
                    div()
                        .text_size(px(12.0))
                        .text_color(p.alias_state_error_primary)
                        .child(terminal_copy(cx, "failed", &[("message", error)])),
                );
            }
            body = body.child(guide);
        }

        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(width))
            .h_full()
            .bg(p.alias_bg_layer_1)
            .border_l(px(0.5))
            .border_color(p.alias_border_l1)
            .text_color(p.alias_label_primary)
            .text_size(px(13.0))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_between()
                    .h(px(38.0))
                    .px(px(10.0))
                    .border_b(px(0.5))
                    .border_color(p.alias_border_l1)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(7.0))
                            .child(icon("code-outline").size(15.0))
                            .child(title)
                            .when(!self.terminal_shells.is_empty(), |this| {
                                let selected = self
                                    .terminal_selected_shell
                                    .clone()
                                    .or_else(|| {
                                        self.terminal_shells.first().map(|shell| shell.path.clone())
                                    })
                                    .and_then(|path| {
                                        self.terminal_shells
                                            .iter()
                                            .find(|shell| shell.path == path)
                                            .map(|shell| shell.name.clone())
                                    })
                                    .unwrap_or_default();
                                this.child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(p.alias_label_tertiary)
                                        .child(selected),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id("terminal-sidebar-collapse")
                            .flex()
                            .items_center()
                            .justify_center()
                            .size(px(24.0))
                            .rounded(px(radius::MD))
                            .cursor_pointer()
                            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_terminal(&ToggleTerminal, window, cx)
                            }))
                            .child(icon("panel-left-outline").size(15.0)),
                    ),
            )
            .child(strip)
            .child(body)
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

    fn terminal_header_button(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let label = terminal_copy(cx, "title", &[]);
        div()
            .id("conversation-terminal-toggle")
            .flex()
            .items_center()
            .justify_center()
            .size(px(28.0))
            .rounded(px(radius::MD))
            .cursor_pointer()
            .hover(move |style| style.bg(p.alias_interactive_bg_hover))
            .tooltip(move |_, cx| cx.new(|_| Tooltip(label.clone())).into())
            .on_click(
                cx.listener(|this, _, window, cx| {
                    this.toggle_terminal(&ToggleTerminal, window, cx)
                }),
            )
            .child(icon("code-outline").size(16.0).color(p.alias_label_primary))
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
            .when(!platform.has_custom_titlebar(), |h| {
                h.child(div().flex_1())
                    .child(self.terminal_header_button(cx))
            })
            .when(platform.has_custom_titlebar(), |h| {
                h.child(div().flex_1())
                    .child(self.terminal_header_button(cx))
                    .child(windows_caption_controls(cx))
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
        self.start_terminal_pump(cx);
        let right_requested = if self.terminal_sidebar.is_expanded() {
            self.terminal_sidebar.layout.width
        } else {
            0.0
        };
        let columns =
            layout::compute_columns(viewport, requested, right_requested, collapsed, false);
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
            .on_action(cx.listener(Self::toggle_terminal))
            .on_action(cx.listener(Self::new_terminal))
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
        if columns.rightbar > 0.0 {
            let height = f32::from(window.viewport_size().height);
            root = root.child(self.terminal_sidebar(columns.rightbar, height, window, cx));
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

fn open_main_window(cx: &mut App) {
    let platform = Platform::current();
    let title = cx.t(ns::COMMON, "brand.localBuild");
    let options = main_window_options(cx, platform, title);
    cx.open_window(options, |window, cx| {
        cx.new(|cx| HarnessShell::new(window, cx))
    })
    .expect("open main window");
    apply_sidebar_vibrancy_material();
}

/// Focus or recreate the primary window, never during quit.
fn focus_primary_window(launch: &launch::Launch, cx: &mut App) {
    if launch.is_quitting() {
        return;
    }
    match cx.windows().first().copied() {
        Some(window) => {
            let _ = window.update(cx, |_, window, _| window.activate_window());
        }
        None => open_main_window(cx),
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
    let application = Application::new().with_assets(DshAssets::new());
    {
        let launch = launch.clone();
        application.on_open_urls(move |urls| launch.open_urls(urls));
    }
    {
        let launch = launch.clone();
        application.on_reopen(move |cx| {
            if cx.windows().is_empty() {
                focus_primary_window(&launch, cx);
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
            KeyBinding::new("secondary-j", ToggleTerminal, None),
            KeyBinding::new("secondary-t", NewTerminal, None),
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
            cx.spawn(async move |cx| {
                while activations.recv().await.is_some() {
                    let launch = launch.clone();
                    if cx.update(|cx| focus_primary_window(&launch, cx)).is_err() {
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
        open_main_window(cx);
        cx.activate(true);
    });
}
