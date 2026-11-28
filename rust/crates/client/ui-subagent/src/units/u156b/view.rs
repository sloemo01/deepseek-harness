//! Native GPUI presentation adapters for sidebar chats and Session drop targets.

use std::rc::Rc;
use std::time::Duration;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{
    self, Animation, AnimationExt, AnyElement, App, Context, FontWeight, Render, SharedString,
    Transformation, Window, div, px, size, svg,
};
use dsh_ui_prelude::icons::{IconWeight, icon_asset_path};
use dsh_ui_prelude::locale::Catalog;
use dsh_ui_prelude::metrics::{motion, radius};
use dsh_ui_prelude::{ActiveTheme, Locale};

use super::conversation::{ConversationSlotInput, ConversationSlotPlan, conversation_slot_plan};
use super::locales::SubagentCopy;
use super::wire::{PaneId, SessionDrag, SessionDragPayload, SessionDropTarget, SessionId};

/// Open the dragged Session's Conversation in the on-screen Session's right Sidebar.
pub type OpenAside = Rc<dyn Fn(SessionId, Option<PaneId>, &mut Window, &mut App)>;

/// Native overlay view corresponding to the browser `shell.overlay` SessionDropZone.
///
/// The composition layer republishes tracked drag state with [`SessionDropZoneView::set_drag`].
pub struct SessionDropZoneView {
    drag: Option<SessionDrag>,
    over: Option<String>,
    drag_generation: u64,
    open_aside: OpenAside,
    reduced_motion: bool,
}

impl SessionDropZoneView {
    pub fn new(open_aside: OpenAside) -> Self {
        Self {
            drag: None,
            over: None,
            drag_generation: 0,
            open_aside,
            reduced_motion: false,
        }
    }

    /// Publish the tracked drag. Target-local hover state follows React's key
    /// semantics: it survives target-list republishing while the same key remains
    /// mounted, and disappears when the whole drag unmounts or that key leaves.
    pub fn set_drag(&mut self, drag: Option<SessionDrag>, cx: &mut Context<Self>) {
        if self.drag == drag {
            return;
        }
        let was_unmounted = self.drag.is_none();
        if drag.is_none() {
            self.over = None;
        }
        if was_unmounted && drag.is_some() {
            self.drag_generation = self.drag_generation.wrapping_add(1);
        }
        if let (Some(next), Some(over)) = (&drag, self.over.clone()) {
            let still_mounted = next
                .targets
                .iter()
                .any(|target| Self::key(next, target) == over);
            if !still_mounted {
                self.over = None;
            }
        }
        self.drag = drag;
        cx.notify();
    }

    pub fn drag(&self) -> Option<&SessionDrag> {
        self.drag.as_ref()
    }

    pub fn set_reduced_motion(&mut self, reduced_motion: bool, cx: &mut Context<Self>) {
        self.reduced_motion = reduced_motion;
        cx.notify();
    }

    fn key(drag: &SessionDrag, target: &SessionDropTarget) -> String {
        format!(
            "{}:{}",
            drag.session_id,
            target.pane_id.as_deref().unwrap_or("")
        )
    }

    fn target_element(
        &self,
        drag: &SessionDrag,
        target: &SessionDropTarget,
        copy: SubagentCopy,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let palette = cx.theme().palette;
        let quiet = drag.targets.len() > 1;
        let key = Self::key(drag, target);
        let active = self.over.as_deref() == Some(key.as_str());

        let mut zone = div()
            .id(SharedString::from(format!("session-drop-zone-{key}")))
            .absolute()
            .left(px(target.left as f32))
            .top(px(target.top as f32))
            .w(px(target.width as f32))
            .h(px(target.height as f32))
            .flex()
            .p(px(8.0));

        let over_key = key.clone();
        zone = zone.on_drag_move(cx.listener(
            move |view, event: &gpui::DragMoveEvent<SessionDragPayload>, _, cx| {
                if event.bounds.contains(&event.event.position) {
                    cx.stop_propagation();
                    if view.over.as_deref() != Some(over_key.as_str()) {
                        view.over = Some(over_key.clone());
                        cx.notify();
                    }
                } else if view.over.as_deref() == Some(over_key.as_str()) {
                    view.over = None;
                    cx.notify();
                }
            },
        ));

        let pane = target.pane_id.clone();
        let open_aside = self.open_aside.clone();
        zone = zone.on_drop(
            cx.listener(move |view, payload: &SessionDragPayload, window, cx| {
                cx.stop_propagation();
                view.over = None;
                (open_aside)(payload.session_id.clone(), pane.clone(), window, cx);
                cx.notify();
            }),
        );

        let inactive_text = palette.alias_label_tertiary;
        let active_text = palette.alias_label_secondary;
        let text = if active { active_text } else { inactive_text };
        let border = if active {
            palette.alias_brand_primary_new_colorprimary_new_color
        } else {
            palette.alias_border_l2
        };
        let base = palette.alias_bg_base;

        let mut card = div()
            .relative()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .items_center()
            .justify_center()
            .min_w_0()
            .p(px(12.0))
            .overflow_hidden()
            .text_color(text)
            .border(px(1.5))
            .border_dashed()
            .border_color(border)
            .rounded(px(radius::LG))
            .bg(gpui::Hsla::from(base).opacity(0.72));

        if quiet && !active {
            card = card.invisible();
        }
        if active {
            card = card.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(radius::LG))
                    .bg(
                        gpui::Hsla::from(palette.alias_brand_primary_new_colorprimary_new_color)
                            .opacity(0.08),
                    ),
            );
        }

        // The left sidebar's panel icon, mirrored, as on the right Sidebar's expand button.
        let icon = svg()
            .path(icon_asset_path("panel-left-outline", IconWeight::Regular))
            .flex_none()
            .size(px(20.0))
            .text_color(text)
            .with_transformation(Transformation::scale(size(-1.0, 1.0)));
        let label = div()
            .max_w_full()
            .overflow_hidden()
            .text_size(px(13.0))
            .font_weight(FontWeight::MEDIUM)
            .line_height(px(18.2))
            .whitespace_nowrap()
            .child(copy.t("open.sidebar"));
        card = card.child(icon).child(label);

        if self.reduced_motion {
            zone.child(card).into_any_element()
        } else {
            let animation_id = SharedString::from(format!(
                "session-drop-zone-in-{}-{key}",
                self.drag_generation
            ));
            zone.child(
                card.with_animation(
                    animation_id,
                    Animation::new(Duration::from_millis(140))
                        .with_easing(|t| motion::cubic_bezier((0.0, 0.0, 0.58, 1.0), t)),
                    |card, delta| card.opacity(delta),
                ),
            )
            .into_any_element()
        }
    }
}

impl Render for SessionDropZoneView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let locale = cx
            .try_global::<Catalog>()
            .map_or(Locale::En, |catalog| catalog.locale());
        let copy = SubagentCopy::new(locale);
        let mut root = div().relative().size_full();
        if let Some(drag) = self.drag.clone() {
            for target in &drag.targets {
                let element = self.target_element(&drag, target, copy, cx);
                // CSS z-index 72: above the narrow-window drawer (71) and mask (70), below menus/toasts.
                root = root.child(gpui::deferred(element).with_priority(72));
            }
        }
        root
    }
}

/// Renderer callback standing in for the framework-owned Conversation slot/factory.
pub type ConversationRenderer =
    Rc<dyn Fn(ConversationSlotPlan, &mut Window, &mut App) -> AnyElement>;

/// Native adapter for `ConversationSlotPanel`. The composition layer supplies
/// live facts and the `conversation.content` factory renderer; this view owns
/// only oracle derivation and repaints.
pub struct ConversationSlotPanelView {
    input: ConversationSlotInput,
    render_content: ConversationRenderer,
}

impl ConversationSlotPanelView {
    pub fn new(input: ConversationSlotInput, render_content: ConversationRenderer) -> Self {
        Self {
            input,
            render_content,
        }
    }

    pub fn set_input(&mut self, input: ConversationSlotInput, cx: &mut Context<Self>) {
        if self.input != input {
            self.input = input;
            cx.notify();
        }
    }

    pub fn plan(&self) -> ConversationSlotPlan {
        conversation_slot_plan(self.input)
    }
}

impl Render for ConversationSlotPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let plan = self.plan();
        (self.render_content.clone())(plan, window, cx)
    }
}

/// Renderer callback for the child-Session Conversation slot.
pub type SidebarConversationRenderer = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

/// Native adapter for `SidebarChatTab`. `SessionProvider` has no visual box in
/// the oracle, so the only structure is `.root` plus the slot child when the
/// resource is live.
pub struct SidebarChatTabView {
    resource_live: bool,
    render_conversation: Option<SidebarConversationRenderer>,
}

impl SidebarChatTabView {
    pub fn new() -> Self {
        Self {
            resource_live: false,
            render_conversation: None,
        }
    }

    /// Bind the current resource lifetime and Conversation renderer. Passing
    /// `None` matches `resource.value === undefined`, which renders nothing.
    pub fn set_conversation(
        &mut self,
        render_conversation: Option<SidebarConversationRenderer>,
        cx: &mut Context<Self>,
    ) {
        self.resource_live = render_conversation.is_some();
        self.render_conversation = render_conversation;
        cx.notify();
    }
}

impl Default for SidebarChatTabView {
    fn default() -> Self {
        Self::new()
    }
}

impl Render for SidebarChatTabView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div().flex().w_full().h_full().min_w_0().min_h_0();
        if self.resource_live
            && let Some(render) = self.render_conversation.clone()
        {
            root = root.child(render(window, cx));
        }
        root
    }
}

/// `FixedChatConversationView` is structurally transparent: it renders exactly
/// the `conversation.session` slot child with `{ view: 'chat' }` selected.
pub fn fixed_chat_conversation_view(conversation_session: AnyElement) -> AnyElement {
    conversation_session
}
