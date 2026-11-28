//! Native GPUI shell for DeepSeek Harness: AppFrame columns, sidebar, conversation and composer.

mod launch;
mod remote;
mod resilience;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use dsh_api_session_controller::units::u003::{
    self as api, BeginSubmissionInput, ClientSessions, PromptMode, SessionReference, SessionTarget,
};
use dsh_client_central_workflows::{
    CentralConversationEngine, CentralEvent, CentralWorkflowEffects, DefinitionRegistry,
    register_central_definitions,
};
use dsh_client_ui_chat::units::u115a::transcript::{Row, render_row, rows};
use dsh_client_ui_conversation::units::u117a::assembler::{
    ConversationAssembler, ConversationSnapshot, Event,
};
use dsh_client_ui_conversation::units::u117a::records::{ConversationNode, content_text};
use dsh_client_ui_workflow_run::units::u156c::{SessionId, SubagentAddress, WorkflowRunPanel};
use dsh_client_ui_sidebar_right::units::u161a::{SidebarRightController, SidebarRightView};
use dsh_client_ui_workspace::units::u163a::{
    WorkspaceBrowser, WorkspaceBrowserEvent, WorkspaceBrowserSnapshot,
};
use dsh_ui_prelude::components::{icon_button, list_scroll_area, truncated};
use dsh_ui_prelude::composer::{ComposerInput, ComposerInputEvent, Draft};
use dsh_ui_prelude::gpui::{
    self, App, Application, Context, Entity, FocusHandle, Focusable, FontWeight, KeyBinding,
    KeyDownEvent, ListAlignment, ListState, MouseButton, ScrollHandle, SharedString, Subscription,
    Window, actions, div, linear_color_stop, linear_gradient, prelude::*, px, relative,
};
use dsh_ui_prelude::layout::{self, SidebarPresentation};
use dsh_ui_prelude::locale::ns;
use dsh_ui_prelude::metrics::{composer as cm, conversation as conv, radius, sidebar as sb};
use dsh_ui_prelude::window::{
    leading_chrome_clearance, main_window_options, windows_caption_controls,
};
use dsh_ui_prelude::{
    ActiveTheme, Appearance, Catalog, DshAssets, Elevation, FishLogo, FocusRing, InputModality,
    Locale, Localize, Platform, Theme, WindowDragRegion, icon,
};
use resilience::ResidencyLimits;

actions!(
    dsh,
    [
        ToggleSidebar,
        NewSession,
        SendMessage,
        FocusNext,
        FocusPrevious,
        CloseDrawer,
        Quit
    ]
);

#[derive(Default)]
struct ChatRuntime {
    assembler: ConversationAssembler,
    entries: Vec<api::SessionEventLikeEntry>,
    session: Option<std::sync::Arc<api::Session>>,
    sessions: Option<std::sync::Arc<ClientSessions>>,
    reference: Option<SessionReference>,
    error: Option<String>,
    revision: u64,
}

fn runtime_event(entry: &api::SessionEventLikeEntry) -> Event {
    match entry {
        api::SessionEventLikeEntry::Event(event) => Event {
            kind: event.event_type.clone(),
            seq: event.seq.max(0) as u64,
            time: event.time,
            data: event.data.clone(),
        },
        api::SessionEventLikeEntry::Transient(event) => Event {
            kind: event.event_type.clone(),
            seq: event.seq.max(0.0) as u64,
            time: event.time,
            data: serde_json::json!({
                "attemptId": event.data.attempt_id,
                "turn": event.data.turn,
                "step": event.data.step,
                "chunk": event.data.chunk,
            }),
        },
    }
}

fn runtime_central_event(entry: &api::SessionEventLikeEntry) -> CentralEvent {
    let event = runtime_event(entry);
    CentralEvent {
        type_name: event.kind,
        seq: event.seq,
        time: event.time,
        data: event.data,
        transient: matches!(entry, api::SessionEventLikeEntry::Transient(_)),
        surface_op: None,
    }
}

impl ChatRuntime {
    fn snapshot(&self) -> ConversationSnapshot {
        self.assembler.snapshot()
    }

    fn rebuild(&mut self) {
        self.assembler = ConversationAssembler::default();
        for entry in &self.entries {
            self.assembler.apply(&runtime_event(entry));
        }
    }

    fn replace_entries(&mut self, entries: Vec<api::SessionEventLikeEntry>) {
        self.entries = entries;
        self.rebuild();
        self.revision = self.revision.saturating_add(1);
    }

    fn central_events(&self) -> Vec<CentralEvent> {
        self.entries.iter().map(runtime_central_event).collect()
    }

    fn send_text(&mut self, text: String) {
        let Some(session) = self.session.clone() else {
            self.error = Some("Host session is not connected".into());
            return;
        };
        session.begin_submission(BeginSubmissionInput {
            mode: PromptMode::Queue,
            text,
            attachments: Vec::new(),
            on_accept: None,
            on_retire: None,
        });
    }
}

fn install_session_runtime(
    runtime_entity: Entity<ChatRuntime>,
    sessions: std::sync::Arc<ClientSessions>,
    session_id: api::SessionId,
    cx: &mut App,
) {
    let Ok(reference) = sessions.retain(
        SessionTarget::Session(session_id),
        "dsh-gpui central chat",
        vec!["chat".into()],
        Some(true),
        None,
    ) else {
        let _ = runtime_entity.update(cx, |runtime, cx| {
            runtime.error = Some("Unable to retain session".into());
            cx.notify();
        });
        return;
    };
    let entity = runtime_entity.clone();
    cx.spawn(async move |cx| match reference.ready().await {
        Ok(binding) => {
            let source = binding.event_source.clone();
            let initial = source.snapshot().entries.clone();
            let _ = entity.update(cx, |runtime, cx| {
                runtime.reference = Some(reference);
                runtime.session = Some(binding.session.clone());
                runtime.sessions = Some(sessions.clone());
                runtime.replace_entries(initial);
                cx.notify();
            });
            let source = binding.event_source.clone();
            cx.spawn(async move |cx| {
                let mut revision = 0;
                loop {
                    gpui::Timer::after(std::time::Duration::from_millis(100)).await;
                    let window = source.snapshot();
                    if window.revision == revision {
                        continue;
                    }
                    revision = window.revision;
                    let entries = window.entries.clone();
                    if entity
                        .update(cx, |runtime, cx| {
                            runtime.replace_entries(entries);
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        Err(error) => {
            let _ = entity.update(cx, |runtime, cx| {
                runtime.error = Some(error);
                cx.notify();
            });
        }
    })
    .detach();
}

fn row_resident_bytes(row: &Row) -> usize {
    let text_bytes = match row {
        Row::User { text, .. }
        | Row::Assistant { text, .. }
        | Row::Reasoning { text, .. }
        | Row::Notice { text, .. }
        | Row::Error { text, .. } => text.len(),
        Row::Process { title, running, .. } => {
            title.len() + running.as_ref().map_or(0, String::len)
        }
    };
    std::mem::size_of::<Row>() + text_bytes
}

struct HarnessShell {
    sidebar_open: bool,
    sidebar_width: f32,
    last_viewport: f32,
    composer: Entity<ComposerInput>,
    workspace_browser: Entity<WorkspaceBrowser>,
    right_sidebar: Entity<SidebarRightView>,
    workspace_snapshot: WorkspaceBrowserSnapshot,
    workspace_dirty: bool,
    toggle_focus: FocusHandle,
    new_session_focus: FocusHandle,
    runtime: Entity<ChatRuntime>,
    runtime_revision: u64,
    transcript_list: ListState,
    transcript_limits: ResidencyLimits,
    sidebar_scroll: ScrollHandle,
    _central_effects: CentralWorkflowEffects,
    central_engine: CentralConversationEngine,
    workflow_panels: HashMap<String, Entity<WorkflowRunPanel>>,
    session_id: SessionId,
    pending_navigations: Rc<RefCell<Vec<SubagentAddress>>>,
    _subscriptions: Vec<Subscription>,
}

impl HarnessShell {
    fn new(window: &mut Window, cx: &mut Context<Self>, runtime: Entity<ChatRuntime>) -> Self {
        let appearance = cx.observe_window_appearance(window, |_, window, cx| {
            let system = Appearance::from_window(window.appearance());
            cx.update_global::<Theme, _>(|theme, _| theme.set_system_appearance(system));
            cx.notify();
        });
        let composer = cx.new(|cx| {
            ComposerInput::new(
                Draft::new(""),
                cx.t(ns::CONVERSATION, "placeholder.hero"),
                cx,
            )
        });
        let composer_focus = composer.read(cx).focus_handle(cx);
        window.focus(&composer_focus);
        let composer_events = cx.subscribe(&composer, |this, input, event, cx| {
            if matches!(event, ComposerInputEvent::Submit { .. }) {
                this.submit_composer(cx);
                input.update(cx, |input, cx| {
                    input.set_draft(Draft::new(""), cx);
                    input.set_placeholder(cx.t(ns::CONVERSATION, "placeholder.default"), cx);
                });
            }
        });
        let workspace_snapshot = WorkspaceBrowserSnapshot {
            empty: true,
            ..WorkspaceBrowserSnapshot::default()
        };
        let workspace_browser =
            cx.new(|cx| WorkspaceBrowser::new(workspace_snapshot.clone(), false, window, cx));
        let mut right_controller = SidebarRightController::new("local-session");
        right_controller.hide();
        let right_sidebar = cx.new(|_| SidebarRightView::new(right_controller));
        let runtime_subscription = cx.observe(&runtime, |_, _, cx| cx.notify());
        let workspace_events = cx.subscribe(&workspace_browser, |this, _, event, cx| {
            match event {
                WorkspaceBrowserEvent::NewSession => this.reset_session(cx),
                WorkspaceBrowserEvent::SetGroupExpanded { key, expanded } => {
                    this.set_workspace_group_expanded(key, *expanded, cx);
                }
                WorkspaceBrowserEvent::OpenSession(session) => {
                    this.select_workspace_session(session, cx);
                }
                WorkspaceBrowserEvent::SearchChanged(query) => {
                    this.workspace_snapshot.searching = false;
                    this.publish_workspace_snapshot(cx);
                    let _ = query;
                }
                WorkspaceBrowserEvent::ArchivedSessionRequested(_)
                | WorkspaceBrowserEvent::AddWorkspace
                | WorkspaceBrowserEvent::ClearSearch => {}
            }
            cx.notify();
        });
        let registry = DefinitionRegistry::new();
        let central_effects = register_central_definitions(&registry)
            .expect("central workflow definitions register once");
        let central_engine = CentralConversationEngine::new(registry);
        Self {
            sidebar_open: f32::from(window.viewport_size().width) >= layout::SIDEBAR_AUTO_COLLAPSE,
            sidebar_width: layout::SIDEBAR_DEFAULT,
            last_viewport: f32::from(window.viewport_size().width),
            composer,
            workspace_browser,
            right_sidebar,
            workspace_snapshot,
            workspace_dirty: false,
            toggle_focus: cx.focus_handle().tab_index(1).tab_stop(true),
            new_session_focus: cx.focus_handle().tab_index(2).tab_stop(true),
            runtime,
            runtime_revision: 0,
            transcript_list: ListState::new(0, ListAlignment::Bottom, px(600.0)),
            transcript_limits: ResidencyLimits::default(),
            sidebar_scroll: ScrollHandle::new(),
            _central_effects: central_effects,
            central_engine,
            workflow_panels: HashMap::new(),
            session_id: SessionId("local".to_owned()),
            pending_navigations: Rc::new(RefCell::new(Vec::new())),
            _subscriptions: vec![
                appearance,
                composer_events,
                workspace_events,
                runtime_subscription,
            ],
        }
    }

    /// Fold durable session events into the central Conversation engine and
    /// synchronize keyed workflow surfaces. Remote session wiring uses this
    /// seam for a contiguous event window.
    pub fn apply_session_events(
        &mut self,
        events: Vec<CentralEvent>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.central_engine.replace_window(events) {
            eprintln!("dsh-gpui: conversation engine rejected window: {error}");
        }
        self.sync_workflow_panels(window, cx);
        cx.notify();
    }

    /// Append one contiguous live tail event to the central engine.
    #[allow(dead_code)]
    pub fn append_session_event(
        &mut self,
        event: CentralEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.central_engine.append(event) {
            Ok(true) => {
                self.sync_workflow_panels(window, cx);
                cx.notify();
            }
            Ok(false) => {}
            Err(error) => {
                eprintln!("dsh-gpui: conversation engine rejected event: {error}");
            }
        }
    }

    fn sync_workflow_panels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let nodes = self.central_engine.view_nodes("chat");
        let mut live = std::collections::HashSet::new();
        for node in &nodes {
            let Some(plan) = dsh_client_central_workflows::WorkflowChatNodePlan::from_node(node)
            else {
                continue;
            };
            live.insert(plan.node_key.clone());
            if let Some(entity) = self.workflow_panels.get(&plan.node_key) {
                let data = plan.data.clone();
                entity.update(cx, |panel, cx| {
                    panel.update_data(data, window, cx);
                });
                continue;
            }
            let parent = self.session_id.clone();
            let navigations = self.pending_navigations.clone();
            let open_session: dsh_client_ui_workflow_run::units::u156c::OpenSession =
                Rc::new(move |address: SubagentAddress| {
                    navigations.borrow_mut().push(address);
                });
            let key = plan.node_key.clone();
            let entity = cx.new(|cx| {
                WorkflowRunPanel::new(key, plan.data.clone(), parent, open_session, window, cx)
            });
            self.workflow_panels.insert(plan.node_key, entity);
        }
        self.workflow_panels.retain(|key, _| live.contains(key));
    }

    /// Drain recorded subagent-navigation intents for the workspace/session
    /// owner once real session navigation is bound.
    #[allow(dead_code)]
    pub fn take_pending_navigations(&self) -> Vec<SubagentAddress> {
        std::mem::take(&mut *self.pending_navigations.borrow_mut())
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

    fn reset_session(&mut self, cx: &mut Context<Self>) {
        self.composer.update(cx, |input, cx| {
            input.set_draft(Draft::new(""), cx);
            input.set_placeholder(cx.t(ns::CONVERSATION, "placeholder.hero"), cx);
        });
    }

    fn publish_workspace_snapshot(&mut self, cx: &mut Context<Self>) {
        self.workspace_dirty = true;
        cx.notify();
    }

    fn set_workspace_group_expanded(&mut self, key: &str, expanded: bool, cx: &mut Context<Self>) {
        for group in &mut self.workspace_snapshot.groups {
            if group.key == key {
                group.expanded = expanded;
            }
        }
        self.publish_workspace_snapshot(cx);
    }

    fn select_workspace_session(&mut self, session: &str, cx: &mut Context<Self>) {
        self.workspace_snapshot.selected_session = Some(session.to_owned());
        self.publish_workspace_snapshot(cx);
    }

    fn new_session(&mut self, _: &NewSession, window: &mut Window, cx: &mut Context<Self>) {
        self.reset_session(cx);
        let focus = self.composer.read(cx).focus_handle(cx);
        window.focus(&focus);
        cx.notify();
    }

    fn submit_composer(&mut self, cx: &mut Context<Self>) {
        let body = self.composer.read(cx).draft().text().trim().to_owned();
        if body.is_empty() {
            return;
        }
        self.runtime
            .update(cx, |runtime, _| runtime.send_text(body));
        cx.notify();
    }

    fn send(&mut self, _: &SendMessage, _: &mut Window, cx: &mut Context<Self>) {
        self.submit_composer(cx);
        self.composer.update(cx, |input, cx| {
            input.set_draft(Draft::new(""), cx);
            input.set_placeholder(cx.t(ns::CONVERSATION, "placeholder.default"), cx);
        });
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
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .px(px(sb::PAINT_INSET))
                        .child(
                            div()
                                .px(px(sb::ROW_PADDING - sb::PAINT_INSET))
                                .pt(px(12.0))
                                .text_size(px(12.0))
                                .line_height(px(20.0))
                                .text_color(p.alias_label_tertiary)
                                .child(truncated(navigation)),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .flex_1()
                                .min_h_0()
                                .child(self.workspace_browser.clone()),
                        ),
                )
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

    fn composer(
        &self,
        hero: bool,
        column: f32,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme();
        let p = theme.palette;
        let token = theme.typography.composer();
        let family = theme.typography.text_family.clone();
        let shadow = theme.elevation_soft(p.alias_border_l2);
        let empty = self.composer.read(cx).draft().text().is_empty();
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
            .text_color(p.alias_label_primary)
            .child(self.composer.clone());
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
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _, window, cx| {
                    let focus = this.composer.read(cx).focus_handle(cx);
                    window.focus(&focus);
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
        let runtime_state = self.runtime.read(cx);
        let snapshot = runtime_state.snapshot();
        let runtime_error = runtime_state.error.clone();
        let workflow_nodes = self.central_engine.view_nodes("chat");
        let blank = snapshot.nodes.is_empty()
            && snapshot.streaming.is_none()
            && workflow_nodes.is_empty()
            && runtime_error.is_none();
        let chat_language = cx
            .try_global::<Catalog>()
            .map_or(Locale::En, |catalog| catalog.locale())
            .code();
        let right_expanded = self.right_sidebar.read(cx).controller.is_expanded();
        let clearance = if self.sidebar_open {
            0.0
        } else {
            leading_chrome_clearance(platform, window.is_fullscreen())
        };
        let title: SharedString = snapshot
            .nodes
            .iter()
            .find_map(|node| match node {
                ConversationNode::User { content, .. } => {
                    Some(SharedString::from(content_text(content)))
                }
                _ => None,
            })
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
            .child(div().flex_1())
            .when(!right_expanded, |h| {
                h.child(
                    icon_button("expand-right-sidebar", "panel-left-outline", 16.0, cx).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.right_sidebar.update(cx, |view, cx| {
                                view.controller.toggle_expanded();
                                cx.notify();
                            });
                            cx.notify();
                        }),
                    ),
                )
            })
            .when(platform.has_custom_titlebar(), |h| {
                h.child(windows_caption_controls(cx))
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
            let mut transcript_rows = Vec::new();
            let mut resident_bytes = 0usize;
            for row in rows(&snapshot, chat_language).into_iter().rev() {
                let row_bytes = row_resident_bytes(&row);
                if transcript_rows.len() >= self.transcript_limits.max_items
                    || resident_bytes + row_bytes > self.transcript_limits.max_bytes
                {
                    break;
                }
                resident_bytes += row_bytes;
                transcript_rows.push(row);
            }
            transcript_rows.reverse();
            if let Some(error) = runtime_error {
                transcript_rows.push(Row::Error { seq: 0, text: error });
            }
            let workflow_rows: Vec<_> = workflow_nodes
                .iter()
                .filter_map(|node| self.workflow_panels.get(&node.key).cloned())
                .collect();
            let chat_row_count = transcript_rows.len();
            let row_count = chat_row_count + workflow_rows.len();
            if self.transcript_list.item_count() != row_count {
                self.transcript_list.reset(row_count);
            }
            let transcript_list = gpui::list(self.transcript_list.clone(), move |index, _, cx| {
                let row = if index < chat_row_count {
                    render_row(&transcript_rows[index], cx)
                } else {
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .child(workflow_rows[index - chat_row_count].clone())
                        .into_any_element()
                };
                div()
                    .flex()
                    .justify_center()
                    .w_full()
                    .pt(px(if index == 0 { 16.0 } else { 8.0 }))
                    .pb(px(if index + 1 == row_count { 16.0 } else { 8.0 }))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .w(px(width))
                            .max_w(relative(1.0))
                            .child(row),
                    )
                    .into_any_element()
            })
            .w_full()
            .h_full();
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_h_0()
                .child(list_scroll_area(
                    &self.transcript_list,
                    Elevation::L1,
                    transcript_list,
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
        if self.workspace_dirty {
            self.workspace_dirty = false;
            let snapshot = self.workspace_snapshot.clone();
            self.workspace_browser.update(cx, |browser, cx| {
                browser.replace_snapshot(snapshot, window, cx);
            });
        }
        let (runtime_revision, central_events) = {
            let runtime = self.runtime.read(cx);
            (runtime.revision, runtime.central_events())
        };
        if runtime_revision != self.runtime_revision {
            if let Err(error) = self.central_engine.replace_window(central_events) {
                eprintln!("dsh-gpui: conversation engine rejected window: {error}");
            }
            self.runtime_revision = runtime_revision;
        }
        self.sync_workflow_panels(window, cx);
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
        let rightbar = {
            let controller = &self.right_sidebar.read(cx).controller;
            if controller.is_expanded() {
                controller.layout.width
            } else {
                0.0
            }
        };
        let columns = layout::compute_columns(viewport, requested, rightbar, collapsed, false);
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
            root = root.child(self.right_sidebar.clone());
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

fn open_main_window(runtime: Entity<ChatRuntime>, cx: &mut App) {
    let platform = Platform::current();
    let title = cx.t(ns::COMMON, "brand.localBuild");
    let options = main_window_options(cx, platform, title);
    cx.open_window(options, |window, cx| {
        cx.new(|cx| HarnessShell::new(window, cx, runtime.clone()))
    })
    .expect("open main window");
    apply_sidebar_vibrancy_material();
}

/// Focus or recreate the primary window, never during quit.
fn focus_primary_window(
    launch: &launch::Launch,
    runtime: Entity<ChatRuntime>,
    cx: &mut App,
) {
    if launch.is_quitting() {
        return;
    }
    match cx.windows().first().copied() {
        Some(window) => {
            let _ = window.update(cx, |_, window, _| window.activate_window());
        }
        None => open_main_window(runtime, cx),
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
    let runtime_slot: Rc<RefCell<Option<Entity<ChatRuntime>>>> = Rc::new(RefCell::new(None));
    let application = Application::new().with_assets(DshAssets::new());
    {
        let launch = launch.clone();
        application.on_open_urls(move |urls| launch.open_urls(urls));
    }
    {
        let launch = launch.clone();
        let runtime_slot = runtime_slot.clone();
        application.on_reopen(move |cx| {
            if cx.windows().is_empty()
                && let Some(runtime) = runtime_slot.borrow().clone()
            {
                focus_primary_window(&launch, runtime, cx);
            }
        });
    }
    application.run(move |cx: &mut App| {
        let runtime = cx.new(|_| ChatRuntime::default());
        *runtime_slot.borrow_mut() = Some(runtime.clone());
        let system = Appearance::from_window(cx.window_appearance());
        dsh_ui_prelude::init(cx, system, Locale::detect());
        cx.bind_keys([
            KeyBinding::new("secondary-b", ToggleSidebar, None),
            KeyBinding::new("secondary-n", NewSession, None),
            KeyBinding::new("tab", FocusNext, None),
            KeyBinding::new("shift-tab", FocusPrevious, None),
            KeyBinding::new("escape", CloseDrawer, None),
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
            let runtime = runtime.clone();
            cx.spawn(async move |cx| {
                while activations.recv().await.is_some() {
                    let launch = launch.clone();
                    let runtime = runtime.clone();
                    if cx
                        .update(|cx| focus_primary_window(&launch, runtime, cx))
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        if let Some(mut states) = backend_states {
            let backend = launch.backend();
            let handle = launch.runtime_handle();
            let runtime = runtime.clone();
            let (created_tx, mut created_rx) = tokio::sync::mpsc::unbounded_channel();
            cx.spawn(async move |cx| {
                let mut connecting = false;
                loop {
                    tokio::select! {
                        state = states.recv() => {
                            let Some(state) = state else { break };
                            eprintln!("dsh-gpui: backend {state:?}");
                            if state == launch::BackendState::Ready && !connecting {
                                connecting = true;
                                let Some(backend) = backend.clone() else { continue };
                                let tx = created_tx.clone();
                                handle.spawn(async move {
                                    let result = async {
                                        let (_, host) = backend.host().ok_or("backend host unavailable")?;
                                        let process = host.process().ok_or("backend process unavailable")?;
                                        let ready = process.ready().await.map_err(|e| e.to_string())?;
                                        let remotes = remote::native_session_remotes(ready.url, ready.authentication_cookie);
                                        let sessions = ClientSessions::new(remotes);
                                        let cwd = std::env::current_dir().ok().map(|p| p.display().to_string());
                                        let id = sessions.create(api::SessionCreateRequest {
                                            workspace_id: None,
                                            cwd,
                                            session_id: None,
                                            agent_preset: None,
                                        }).await.map_err(|e| e.to_string())?;
                                        Ok::<_, String>((sessions, id))
                                    }.await;
                                    let _ = tx.send(result);
                                });
                            }
                        }
                        created = created_rx.recv() => {
                            let Some(result) = created else { break };
                            match result {
                                Ok((sessions, id)) => {
                                    let _ = cx.update(|cx| {
                                        install_session_runtime(runtime.clone(), sessions, id, cx)
                                    });
                                }
                                Err(error) => {
                                    let _ = runtime.update(cx, |runtime, cx| {
                                        runtime.error = Some(error);
                                        cx.notify();
                                    });
                                }
                            }
                        }
                    }
                }
            })
            .detach();
        }
        launch.start_backend();
        open_main_window(runtime.clone(), cx);
        cx.activate(true);
    });
}
