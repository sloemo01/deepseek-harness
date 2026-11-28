//! Native GPUI shell for DeepSeek Harness: AppFrame columns, sidebar, conversation and composer.

mod launch;
mod remote;

use dsh_api_session_controller::units::u003::{
    self as api, BeginSubmissionInput, ClientSessions, PromptMode, SessionReference, SessionTarget,
};
use dsh_client_ui_conversation::units::u117a::assembler::{
    ConversationAssembler, ConversationSnapshot, Event,
};
use dsh_client_ui_conversation::units::u117a::records::{
    AssistantBlock, ConversationNode, content_text,
};
use dsh_ui_prelude::components::{icon_button, scroll_area, truncated};
use dsh_ui_prelude::gpui::{
    self, App, Application, Context, FocusHandle, FontWeight, KeyBinding, KeyDownEvent,
    MouseButton, ScrollHandle, SharedString, Subscription, Window, actions, div, linear_color_stop,
    linear_gradient, prelude::*, px, relative,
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
        Quit
    ]
);

#[derive(Default)]
struct ChatRuntime {
    assembler: ConversationAssembler,
    entries: Vec<api::SessionEventLikeEntry>,
    session: Option<std::sync::Arc<api::Session>>,
    reference: Option<SessionReference>,
    error: Option<String>,
    attached: bool,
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
    runtime_entity: gpui::Entity<ChatRuntime>,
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

struct HarnessShell {
    sidebar_open: bool,
    sidebar_width: f32,
    last_viewport: f32,
    composer_focus: FocusHandle,
    toggle_focus: FocusHandle,
    new_session_focus: FocusHandle,
    draft: String,
    runtime: gpui::Entity<ChatRuntime>,
    transcript_scroll: ScrollHandle,
    sidebar_scroll: ScrollHandle,
    _subscriptions: Vec<Subscription>,
}

impl HarnessShell {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        runtime: gpui::Entity<ChatRuntime>,
    ) -> Self {
        let appearance = cx.observe_window_appearance(window, |_, window, cx| {
            let system = Appearance::from_window(window.appearance());
            cx.update_global::<Theme, _>(|theme, _| theme.set_system_appearance(system));
            cx.notify();
        });
        let composer_focus = cx.focus_handle().tab_index(3).tab_stop(true);
        window.focus(&composer_focus);
        let runtime_subscription = cx.observe(&runtime, |_, _, cx| cx.notify());
        Self {
            sidebar_open: f32::from(window.viewport_size().width) >= layout::SIDEBAR_AUTO_COLLAPSE,
            sidebar_width: layout::SIDEBAR_DEFAULT,
            last_viewport: f32::from(window.viewport_size().width),
            composer_focus,
            toggle_focus: cx.focus_handle().tab_index(1).tab_stop(true),
            new_session_focus: cx.focus_handle().tab_index(2).tab_stop(true),
            draft: String::new(),
            runtime: runtime.clone(),
            transcript_scroll: ScrollHandle::new(),
            sidebar_scroll: ScrollHandle::new(),
            _subscriptions: vec![appearance, runtime_subscription],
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
        self.draft.clear();
        window.focus(&self.composer_focus);
        cx.notify();
    }

    fn send(&mut self, _: &SendMessage, _: &mut Window, cx: &mut Context<Self>) {
        let body = self.draft.trim().to_string();
        if body.is_empty() {
            return;
        }
        self.runtime
            .update(cx, |runtime, _| runtime.send_text(body));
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
        let snapshot = self.runtime.read(cx).snapshot();
        let blank =
            snapshot.nodes.is_empty() && !self.draft.is_empty() || snapshot.nodes.is_empty();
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
                .children(snapshot.nodes.iter().filter_map(|node| {
                    let (user, text) = match node {
                        ConversationNode::User { content, .. }
                        | ConversationNode::Steering { content, .. } => {
                            (true, content_text(content))
                        }
                        ConversationNode::Assistant { blocks, .. } => (
                            false,
                            blocks
                                .iter()
                                .filter_map(|block| match block {
                                    AssistantBlock::Text(text) => Some(text.as_str()),
                                    AssistantBlock::Reasoning(text) => Some(text.as_str()),
                                    _ => None,
                                })
                                .collect::<Vec<_>>()
                                .join("\n"),
                        ),
                        ConversationNode::Tool { block, .. } => {
                            (false, format!("Tool: {}", block.name))
                        }
                        ConversationNode::TurnError { message, .. } => {
                            (false, format!("Error: {message}"))
                        }
                        ConversationNode::ModelRetry { .. } => {
                            (false, "Retrying model request".into())
                        }
                        _ => return None,
                    };
                    if text.trim().is_empty() {
                        return None;
                    }
                    let row = div().flex().w(px(width)).max_w(relative(1.0));
                    let text = Self::text(base)
                        .text_color(p.alias_label_primary)
                        .child(SharedString::from(text));
                    Some(if user {
                        row.justify_end().child(
                            text.max_w(relative(0.8))
                                .px(px(12.0))
                                .py(px(8.0))
                                .rounded(px(radius::MD))
                                .bg(p.specific_bubble),
                        )
                    } else {
                        row.child(text)
                    })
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

fn open_main_window(runtime: gpui::Entity<ChatRuntime>, cx: &mut App) {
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
fn focus_primary_window(launch: &launch::Launch, runtime: gpui::Entity<ChatRuntime>, cx: &mut App) {
    if launch.is_quitting() {
        return;
    }
    match cx.windows().first().copied() {
        Some(window) => {
            let _ = window.update(cx, |_, window, _| window.activate_window());
        }
        None => {}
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
    application.run(move |cx: &mut App| {
        let runtime = cx.new(|_| ChatRuntime::default());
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
                    if cx.update(|cx| focus_primary_window(&launch, runtime.clone(), cx)).is_err() {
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
                                    let _ = cx.update(|cx| install_session_runtime(runtime.clone(), sessions, id, cx));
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
