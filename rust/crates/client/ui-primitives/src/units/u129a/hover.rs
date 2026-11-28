//! Native hover-card state machine, group coordination, and GPUI presentation.
//!
//! Browser CSS anchor positioning has no direct GPUI layout primitive. The exact
//! collision arithmetic lives in [`super::geometry`]; this view uses GPUI's anchored
//! deferred layer for the common compact case while exposing the full state machine
//! and measured placement inputs to hosts that need preview/media positioning.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::Duration,
};

use dsh_ui_prelude::{
    ActiveTheme, FocusRing, div,
    gpui::{
        self, Animation, AnimationExt, AnyElement, App, Bounds, ClipboardItem, Context, Display,
        Element, ElementId, Entity, FocusHandle, GlobalElementId, InspectorElementId, IntoElement,
        LayoutId, MouseButton, Pixels, Position, Render, Style, Timer, WeakEntity, Window, point,
        prelude::*, relative, size,
    },
    metrics::radius,
    px,
};

use super::geometry::{
    COPY_FEEDBACK_MS, POINTER_GRACE_MS, PREVIEW_FADE_MS, PREVIEW_MAX_HEIGHT, Rect, Viewport,
    compact_position, inline_position, preview_position,
};
use super::styles::shadow_lv3;

/// Fixed compact-card width from `HoverCard.module.css`.
pub const COMPACT_CARD_WIDTH: f32 = 244.0;

/// Card presentation variants from `HoverCard.tsx`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HoverCardVariant {
    /// Compact card beside the anchor; browser CSS uses anchor positioning fallbacks.
    #[default]
    Compact,
    /// Wide preview above/below the anchor with a 100ms opacity transition.
    Preview,
    /// Inline media preview; hover region connects anchor and preview across the gap.
    Inline,
}

/// Open/close phase. A closing preview remains visible and group-owning for the fade.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HoverPhase {
    #[default]
    Closed,
    Open,
    Closing,
}

/// Pointer categories relevant to the web hover contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoverPointerType {
    Mouse,
    Pen,
    Touch,
}

/// What the dwell logic decided after a pointer entered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoverOpenDecision {
    Suppressed,
    Immediate,
    Delayed(u64),
    AlreadyOpen,
}

/// Complete interaction state of one hover card. Timers are owned by the host/view,
/// while all transition decisions and edge cases are implemented here.
#[derive(Clone, Debug)]
pub struct HoverCardModel {
    pub phase: HoverPhase,
    pub variant: HoverCardVariant,
    pub open_delay_ms: u64,
    pub disabled: bool,
    pub grouped: bool,
    pub fit_content: bool,
    copied: bool,
    copying: bool,
    copy_height: Option<f32>,
    copy_epoch: u64,
}

impl Default for HoverCardModel {
    fn default() -> Self {
        Self {
            phase: HoverPhase::Closed,
            variant: HoverCardVariant::Compact,
            open_delay_ms: 500,
            disabled: false,
            grouped: false,
            fit_content: false,
            copied: false,
            copying: false,
            copy_height: None,
            copy_epoch: 0,
        }
    }
}

impl HoverCardModel {
    pub fn open(&self) -> bool {
        self.phase != HoverPhase::Closed
    }

    pub fn closing(&self) -> bool {
        self.phase == HoverPhase::Closing
    }

    /// Pointer entry. Touch never opens; mouse requires a hover-capable device.
    /// Returning inside an open/closing card restores the open phase without dwell.
    pub fn pointer_enter(
        &mut self,
        pointer_type: HoverPointerType,
        any_hover: bool,
        group_warm: bool,
    ) -> HoverOpenDecision {
        if self.disabled || pointer_type == HoverPointerType::Touch {
            return HoverOpenDecision::Suppressed;
        }
        if pointer_type == HoverPointerType::Mouse && !any_hover {
            return HoverOpenDecision::Suppressed;
        }
        if self.open() {
            self.phase = HoverPhase::Open;
            return HoverOpenDecision::AlreadyOpen;
        }
        if self.grouped && group_warm {
            self.phase = HoverPhase::Open;
            HoverOpenDecision::Immediate
        } else {
            HoverOpenDecision::Delayed(self.open_delay_ms)
        }
    }

    /// Open-timer completion is ignored after a later cancellation/replacement.
    pub fn finish_open(&mut self) {
        if !self.disabled {
            self.phase = HoverPhase::Open;
        }
    }

    /// Leaving a closed card is a no-op; only an open card arms pointer grace.
    pub fn pointer_leave(&mut self) -> bool {
        self.open()
    }

    /// Keyboard focus opens only inline/media cards and only for visible focus.
    pub fn focus_visible(&mut self) -> bool {
        if self.variant == HoverCardVariant::Inline && !self.disabled {
            self.phase = HoverPhase::Open;
            true
        } else {
            false
        }
    }

    /// Blur outside an inline card follows pointer-down/click dismissal.
    pub fn blur_outside(&mut self) -> bool {
        if self.variant == HoverCardVariant::Inline {
            self.close();
            true
        } else {
            false
        }
    }

    /// Close according to variant: previews fade; compact and inline cards disappear now.
    pub fn close(&mut self) {
        self.copy_epoch = self.copy_epoch.wrapping_add(1);
        self.clear_copy_feedback();
        self.phase = match (self.variant, self.phase) {
            (HoverCardVariant::Preview, HoverPhase::Open | HoverPhase::Closing) => {
                HoverPhase::Closing
            }
            (_, HoverPhase::Closed) => HoverPhase::Closed,
            _ => HoverPhase::Closed,
        };
    }

    /// Escape dismisses only preview/inline cards; compact cards do not listen.
    pub fn escape(&mut self) -> bool {
        if !self.open() || self.variant == HoverCardVariant::Compact {
            return false;
        }
        self.close();
        true
    }

    /// The fade timer completing a preview close.
    pub fn fade_finished(&mut self) {
        if self.phase == HoverPhase::Closing {
            self.phase = HoverPhase::Closed;
        }
    }

    /// Immediate removal used by hidden/inert anchors and group replacement.
    pub fn dismiss_immediately(&mut self) {
        self.copy_epoch = self.copy_epoch.wrapping_add(1);
        self.clear_copy_feedback();
        self.phase = HoverPhase::Closed;
    }

    /// Owner disabling mid-hover starts the same close path as pointer dismissal.
    pub fn set_disabled(&mut self, disabled: bool) {
        self.disabled = disabled;
        if disabled {
            self.close();
        }
    }

    /// Begin copy unless success or a write is already active.
    pub fn begin_copy(&mut self) -> Option<u64> {
        if self.copied || self.copying {
            return None;
        }
        self.copying = true;
        Some(self.copy_epoch)
    }

    /// Finish a copy attempt. Only an accepted, still-current write produces feedback.
    pub fn finish_copy(&mut self, epoch: u64, accepted: bool, card_height: Option<f32>) -> bool {
        self.copying = false;
        if !accepted || epoch != self.copy_epoch || !self.open() {
            return false;
        }
        self.copy_height = card_height.filter(|height| *height > 0.0);
        self.copied = true;
        true
    }

    pub fn clear_copy_feedback(&mut self) {
        self.copied = false;
        self.copy_height = None;
    }

    pub fn copied(&self) -> bool {
        self.copied
    }

    pub fn copy_feedback_min_height(&self) -> Option<f32> {
        self.copy_height
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GroupPointer {
    Outside,
    List,
    Card,
}

#[derive(Default)]
struct GroupInner {
    pointer: GroupPointer,
    warm: bool,
    active_owner: Option<usize>,
    entities: HashMap<usize, WeakEntity<HoverCardView>>,
}

impl Default for GroupPointer {
    fn default() -> Self {
        Self::Outside
    }
}

/// Private coordination shared only by opted-in cards inside one mounted group.
///
/// The native object mirrors `HoverCardGroup.tsx`. Element containment is necessarily
/// host-specific in GPUI, so pointer enter/leave calls supply the already-resolved
/// `over_card` / transition facts while owner replacement and warm-dwell state stay here.
#[derive(Clone, Default)]
pub struct HoverCardGroup {
    inner: Rc<RefCell<GroupInner>>,
}

impl HoverCardGroup {
    pub fn is_warm(&self) -> bool {
        self.inner.borrow().warm
    }

    pub fn enter(&self, over_card: bool) {
        let mut inner = self.inner.borrow_mut();
        inner.pointer = if over_card {
            GroupPointer::Card
        } else {
            GroupPointer::List
        };
        if over_card {
            inner.warm = true;
        }
    }

    pub fn leave(&self) {
        let mut inner = self.inner.borrow_mut();
        inner.pointer = GroupPointer::Outside;
        if inner.active_owner.is_none() {
            inner.warm = false;
        }
    }

    /// Register the visible card. Returns the replaced owner; the caller must dismiss it.
    ///
    /// This owner-only form is useful to hosts that coordinate dismissal themselves.
    pub fn shown(&self, owner: usize) -> Option<usize> {
        let mut inner = self.inner.borrow_mut();
        if inner.pointer == GroupPointer::Card {
            inner.pointer = GroupPointer::Outside;
            inner.warm = false;
        }
        if inner.pointer == GroupPointer::List {
            inner.warm = true;
        }
        let previous = inner.active_owner;
        inner.active_owner = Some(owner);
        previous.filter(|previous| *previous != owner)
    }

    /// Register a GPUI card entity and return the replaced card, ready to dismiss.
    pub fn shown_entity(
        &self,
        owner: usize,
        entity: &Entity<HoverCardView>,
    ) -> Option<WeakEntity<HoverCardView>> {
        let previous = self.shown(owner);
        let mut inner = self.inner.borrow_mut();
        inner.entities.insert(owner, entity.downgrade());
        previous.and_then(|owner| inner.entities.get(&owner).cloned())
    }

    pub fn release(&self, owner: usize) {
        let mut inner = self.inner.borrow_mut();
        inner.entities.remove(&owner);
        if inner.active_owner != Some(owner) {
            return;
        }
        inner.active_owner = None;
        if inner.pointer != GroupPointer::List {
            inner.pointer = GroupPointer::Outside;
            inner.warm = false;
        }
    }
}

/// Transparently measure an element's laid-out bounds without adding layout or paint structure.
struct MeasuredElement {
    child: AnyElement,
    bounds: Rc<Cell<Option<(f32, f32)>>>,
}

impl MeasuredElement {
    fn new(child: impl IntoElement, bounds: Rc<Cell<Option<(f32, f32)>>>) -> Self {
        Self {
            child: child.into_any_element(),
            bounds,
        }
    }
}

impl IntoElement for MeasuredElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for MeasuredElement {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.bounds.set(Some((
            f32::from(bounds.size.width),
            f32::from(bounds.size.height),
        )));
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

/// Anchored hover card with the browser collision arithmetic evaluated exactly.
///
/// GPUI's stock anchored element flips around one point, which cannot represent
/// CSS `position-try-fallbacks` such as the low-side and held candidates. This
/// element measures its child during prepaint, treats the zero-layout wrapper's
/// full bounds as the anchor rectangle, evaluates [`compact_position`], and then
/// repaints the child at that viewport coordinate.
struct ExactHoverAnchored {
    child: AnyElement,
    variant: HoverCardVariant,
    fit_content: bool,
}

impl ExactHoverAnchored {
    fn new(child: impl IntoElement, variant: HoverCardVariant, fit_content: bool) -> Self {
        Self {
            child: child.into_any_element(),
            variant,
            fit_content,
        }
    }
}

impl IntoElement for ExactHoverAnchored {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for ExactHoverAnchored {
    type RequestLayoutState = LayoutId;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let child = self.child.request_layout(window, cx);
        let style = Style {
            position: Position::Absolute,
            display: Display::Flex,
            size: size(relative(1.0).into(), relative(1.0).into()),
            ..Style::default()
        };
        (window.request_layout(style, [child], cx), child)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        child_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let child_bounds = window.layout_bounds(*child_layout);
        let size = child_bounds.size;
        let viewport_size = window.viewport_size();
        let anchor = Rect::new(
            f32::from(bounds.origin.x),
            f32::from(bounds.origin.y),
            f32::from(bounds.origin.x + bounds.size.width),
            f32::from(bounds.origin.y + bounds.size.height),
        );
        let viewport = Viewport {
            width: f32::from(viewport_size.width),
            height: f32::from(viewport_size.height),
        };
        let frame_clearance = window.client_inset().map(f32::from);
        let fullscreen = window.is_fullscreen();
        let (left, top) = match self.variant {
            HoverCardVariant::Compact => {
                let position = compact_position(
                    anchor,
                    f32::from(size.width),
                    f32::from(size.height),
                    viewport,
                );
                (position.left, position.top)
            }
            HoverCardVariant::Inline => {
                let position = inline_position(
                    anchor,
                    f32::from(size.height),
                    f32::from(size.height),
                    f32::from(size.width),
                    self.fit_content,
                    viewport,
                    frame_clearance,
                    fullscreen,
                );
                (position.left, position.top)
            }
            HoverCardVariant::Preview => {
                let position = preview_position(
                    anchor,
                    None,
                    f32::from(size.height),
                    viewport,
                    frame_clearance,
                    fullscreen,
                );
                // The card is a flex child with the stylesheet's 24px horizontal
                // inset, so the parent compensates for that internal margin.
                (position.left - super::geometry::PREVIEW_INSET, position.top)
            }
        };
        let desired = point(px(left), px(top));
        let offset = desired - bounds.origin;
        let offset = point(offset.x.round(), offset.y.round());
        window.with_element_offset(offset, |window| {
            self.child.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        _: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

/// Factory for anchor/card content. A factory is invoked on each render, so captured
/// external state is projected fresh without trying to clone GPUI elements.
pub type HoverElementFactory = Rc<dyn Fn() -> AnyElement>;

/// GPUI hover card. The compact variant is fully self-contained; preview/inline
/// hosts can use [`super::geometry::preview_position`] and
/// [`super::geometry::inline_position`] when they need DOM-exact measured placement.
pub struct HoverCardView {
    anchor: HoverElementFactory,
    content: HoverElementFactory,
    pub model: HoverCardModel,
    group: Option<HoverCardGroup>,
    owner: usize,
    copy_text: Option<String>,
    copy_label: Option<String>,
    copied_label: Option<String>,
    open_generation: u64,
    close_generation: u64,
    fade_generation: u64,
    copy_generation: u64,
    focus_handle: Option<FocusHandle>,
    card_size: Rc<Cell<Option<(f32, f32)>>>,
}

impl HoverCardView {
    pub fn new(anchor: HoverElementFactory, content: HoverElementFactory) -> Self {
        static NEXT_OWNER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
        Self {
            anchor,
            content,
            model: HoverCardModel::default(),
            group: None,
            owner: NEXT_OWNER.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            copy_text: None,
            copy_label: None,
            copied_label: None,
            open_generation: 0,
            close_generation: 0,
            fade_generation: 0,
            copy_generation: 0,
            focus_handle: None,
            card_size: Rc::new(Cell::new(None)),
        }
    }

    pub fn variant(mut self, variant: HoverCardVariant) -> Self {
        self.model.variant = variant;
        self
    }

    pub fn preview(mut self) -> Self {
        self.model.variant = HoverCardVariant::Preview;
        self
    }

    pub fn inline(mut self, fit_content: bool) -> Self {
        self.model.variant = HoverCardVariant::Inline;
        self.model.fit_content = fit_content;
        self
    }

    pub fn open_delay_ms(mut self, delay: u64) -> Self {
        self.model.open_delay_ms = delay;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.model.disabled = disabled;
        self
    }

    pub fn grouped(mut self, group: HoverCardGroup) -> Self {
        self.model.grouped = true;
        self.group = Some(group);
        self
    }

    pub fn copyable(
        mut self,
        text: impl Into<String>,
        copy_label: impl Into<String>,
        copied_label: impl Into<String>,
    ) -> Self {
        self.copy_text = Some(text.into());
        self.copy_label = Some(copy_label.into());
        self.copied_label = Some(copied_label.into());
        self
    }

    fn cancel_open(&mut self) {
        self.open_generation = self.open_generation.wrapping_add(1);
    }

    fn cancel_close(&mut self) {
        self.close_generation = self.close_generation.wrapping_add(1);
    }

    fn schedule_open(&mut self, delay: u64, cx: &mut Context<Self>) {
        self.cancel_open();
        self.open_generation = self.open_generation.wrapping_add(1);
        let generation = self.open_generation;
        if delay == 0 {
            self.model.finish_open();
            cx.notify();
            return;
        }
        cx.spawn(async move |view, cx| {
            Timer::after(Duration::from_millis(delay)).await;
            let _ = view.update(cx, |this, cx| {
                if this.open_generation == generation {
                    this.model.finish_open();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn schedule_close(&mut self, cx: &mut Context<Self>) {
        self.cancel_close();
        self.close_generation = self.close_generation.wrapping_add(1);
        let generation = self.close_generation;
        cx.spawn(async move |view, cx| {
            Timer::after(Duration::from_millis(POINTER_GRACE_MS)).await;
            let _ = view.update(cx, |this, cx| {
                if this.close_generation == generation {
                    this.close(cx);
                }
            });
        })
        .detach();
    }

    fn release_group(&self) {
        if let Some(group) = self.group.as_ref() {
            group.release(self.owner);
        }
    }

    fn schedule_fade_finish(&mut self, cx: &mut Context<Self>) {
        self.fade_generation = self.fade_generation.wrapping_add(1);
        let generation = self.fade_generation;
        cx.spawn(async move |view, cx| {
            Timer::after(Duration::from_millis(PREVIEW_FADE_MS)).await;
            let _ = view.update(cx, |this, cx| {
                if this.fade_generation == generation {
                    this.model.fade_finished();
                    this.release_group();
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Close through the variant-aware path and schedule the preview fade settlement.
    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.cancel_open();
        self.cancel_close();
        self.model.close();
        if self.model.closing() {
            self.schedule_fade_finish(cx);
        } else {
            self.release_group();
        }
        cx.notify();
    }

    /// Immediate removal for group replacement or an anchor that became hidden/inert.
    pub fn dismiss_immediately(&mut self, cx: &mut Context<Self>) {
        self.cancel_open();
        self.cancel_close();
        self.fade_generation = self.fade_generation.wrapping_add(1);
        self.model.dismiss_immediately();
        self.release_group();
        cx.notify();
    }

    fn hover_enter(&mut self, cx: &mut Context<Self>) {
        self.cancel_close();
        let warm = self.group.as_ref().is_some_and(HoverCardGroup::is_warm);
        match self
            .model
            .pointer_enter(HoverPointerType::Mouse, true, warm)
        {
            HoverOpenDecision::Suppressed => {}
            HoverOpenDecision::AlreadyOpen => cx.notify(),
            HoverOpenDecision::Immediate => self.schedule_open(0, cx),
            HoverOpenDecision::Delayed(delay) => self.schedule_open(delay, cx),
        }
    }

    fn hover_leave(&mut self, cx: &mut Context<Self>) {
        self.cancel_open();
        if self.model.pointer_leave() {
            self.schedule_close(cx);
        }
    }

    /// Escape dismissal is scoped exactly as in the web component.
    pub fn escape(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.model.open() || self.model.variant == HoverCardVariant::Compact {
            return false;
        }
        self.close(cx);
        true
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let Some(text) = self.copy_text.clone() else {
            return;
        };
        let Some(epoch) = self.model.begin_copy() else {
            return;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        // GPUI clipboard writes are synchronous and do not expose the web clipboard
        // permission result; reaching this point is the native accepted-write path.
        self.model
            .finish_copy(epoch, true, self.model.copy_feedback_min_height());
        self.copy_generation = self.copy_generation.wrapping_add(1);
        let generation = self.copy_generation;
        cx.spawn(async move |view, cx| {
            Timer::after(Duration::from_millis(COPY_FEEDBACK_MS)).await;
            let _ = view.update(cx, |this, cx| {
                if this.copy_generation == generation {
                    this.model.clear_copy_feedback();
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for HoverCardView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        let model = self.model.clone();
        let open = model.open();
        let copyable = self.copy_text.is_some();
        let anchor = (self.anchor)();
        let content = if model.copied() {
            div()
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(14.0))
                .line_height(px(20.0))
                .text_color(p.alias_hovercard_label_primary)
                .child(self.copied_label.clone().unwrap_or_default())
                .into_any_element()
        } else {
            (self.content)()
        };

        let owner = self.owner;
        if open {
            if let Some(group) = self.group.clone() {
                let entity = cx.entity();
                if let Some(previous) = group.shown_entity(owner, &entity) {
                    let _ = previous.update(cx, |other, cx| other.dismiss_immediately(cx));
                }
            }
        }
        if copyable && self.focus_handle.is_none() {
            self.focus_handle = Some(cx.focus_handle());
        }
        let focus_handle = self.focus_handle.clone();
        let mut root = div()
            .id(("hover-card", owner))
            .relative()
            .child(anchor)
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if *hovered {
                    this.hover_enter(cx);
                } else {
                    this.hover_leave(cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.close(cx)),
            )
            .on_click(cx.listener(|this, _, _, cx| this.close(cx)))
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                if event.keystroke.key == "escape" && this.escape(cx) {
                    cx.stop_propagation();
                }
            }));

        if open {
            let mut card = div()
                .id(("hover-card-popover", owner))
                .occlude()
                .rounded(px(radius::LG))
                .bg(match model.variant {
                    HoverCardVariant::Compact => p.alias_hovercard_bg,
                    HoverCardVariant::Preview => p.alias_bg_layer_1,
                    HoverCardVariant::Inline => p.specific_menu,
                })
                .text_color(match model.variant {
                    HoverCardVariant::Compact => p.alias_hovercard_label_primary,
                    _ => p.alias_label_primary,
                })
                .shadow(match model.variant {
                    HoverCardVariant::Compact => shadow_lv3(),
                    _ => cx.theme().elevation_panel(p.alias_border_l1),
                })
                .child(content);
            card = match model.variant {
                HoverCardVariant::Compact => {
                    card.w(px(COMPACT_CARD_WIDTH)).px(px(16.0)).py(px(12.0))
                }
                HoverCardVariant::Preview => {
                    let max_width = (f32::from(window.viewport_size().width)
                        - super::geometry::VIEWPORT_MARGIN * 2.0)
                        .max(0.0);
                    card.flex()
                        .flex_col()
                        .flex_1()
                        .mx(px(super::geometry::PREVIEW_INSET))
                        .max_w(px(max_width))
                        .overflow_hidden()
                        .max_h(px(PREVIEW_MAX_HEIGHT))
                }
                HoverCardVariant::Inline => {
                    let sized = card.overflow_scroll().p(px(8.0));
                    let max_width = super::geometry::INLINE_PREVIEW_WIDTH
                        .min(
                            f32::from(window.viewport_size().width)
                                - super::geometry::VIEWPORT_MARGIN * 2.0,
                        )
                        .max(0.0);
                    if model.fit_content {
                        sized.max_w(px(max_width))
                    } else {
                        sized.w(px(max_width))
                    }
                }
            };
            if let Some(height) = model.copy_feedback_min_height() {
                card = card.min_h(px(height));
            }
            // Portal content is a logical child for hit-testing, but its clicks and
            // text selection must never activate or dismiss the anchor. Copyable
            // cards use the same click for copying and still stop anchor propagation.
            card = card.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
            if copyable {
                let focus = focus_handle
                    .clone()
                    .expect("copy focus handle")
                    .tab_stop(true);
                card = card
                    .track_focus(&focus)
                    .focus_ring(cx)
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.copy(cx);
                    }))
                    .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                        if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                            cx.stop_propagation();
                            this.copy(cx);
                        }
                    }));
            } else {
                card = card.on_click(|_, _, cx| cx.stop_propagation());
            }
            let card_element = if model.variant == HoverCardVariant::Preview {
                let closing = model.closing();
                let base_id: ElementId = ("hover-preview", owner).into();
                let animation_id: ElementId =
                    (base_id, if closing { "close" } else { "open" }).into();
                card.with_animation(
                    animation_id,
                    Animation::new(Duration::from_millis(PREVIEW_FADE_MS)),
                    move |card, delta| card.opacity(if closing { 1.0 - delta } else { delta }),
                )
                .into_any_element()
            } else {
                card.into_any_element()
            };
            let card_element =
                MeasuredElement::new(card_element, self.card_size.clone()).into_any_element();
            root = root.child(
                div().absolute().inset_0().child(
                    gpui::deferred(ExactHoverAnchored::new(
                        card_element,
                        model.variant,
                        model.fit_content,
                    ))
                    .with_priority(2),
                ),
            );
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_entry_suppression_and_dwell_match_web_rules() {
        let mut model = HoverCardModel::default();
        assert_eq!(
            model.pointer_enter(HoverPointerType::Touch, true, false),
            HoverOpenDecision::Suppressed
        );
        assert_eq!(
            model.pointer_enter(HoverPointerType::Mouse, false, false),
            HoverOpenDecision::Suppressed
        );
        assert_eq!(
            model.pointer_enter(HoverPointerType::Mouse, true, false),
            HoverOpenDecision::Delayed(500)
        );
        model.finish_open();
        assert_eq!(
            model.pointer_enter(HoverPointerType::Mouse, true, false),
            HoverOpenDecision::AlreadyOpen
        );
    }

    #[test]
    fn warm_group_opens_immediately_and_replacement_is_reported() {
        let group = HoverCardGroup::default();
        group.enter(false);
        assert_eq!(group.shown(1), None);
        assert!(group.is_warm());
        let mut model = HoverCardModel {
            grouped: true,
            ..HoverCardModel::default()
        };
        assert_eq!(
            model.pointer_enter(HoverPointerType::Mouse, true, group.is_warm()),
            HoverOpenDecision::Immediate
        );
        assert_eq!(group.shown(2), Some(1));
        group.release(2);
        assert!(group.is_warm());
        group.leave();
        assert!(!group.is_warm());
    }

    #[test]
    fn preview_fades_and_compact_closes_immediately() {
        let mut preview = HoverCardModel {
            phase: HoverPhase::Open,
            variant: HoverCardVariant::Preview,
            ..HoverCardModel::default()
        };
        preview.close();
        assert_eq!(preview.phase, HoverPhase::Closing);
        preview.fade_finished();
        assert_eq!(preview.phase, HoverPhase::Closed);

        let mut compact = HoverCardModel {
            phase: HoverPhase::Open,
            ..HoverCardModel::default()
        };
        compact.close();
        assert_eq!(compact.phase, HoverPhase::Closed);
    }

    #[test]
    fn escape_only_dismisses_preview_and_inline_cards() {
        let mut compact = HoverCardModel {
            phase: HoverPhase::Open,
            ..HoverCardModel::default()
        };
        assert!(!compact.escape());
        assert!(compact.open());
        compact.variant = HoverCardVariant::Inline;
        assert!(compact.escape());
        assert!(!compact.open());
    }

    #[test]
    fn copy_feedback_requires_current_successful_write() {
        let mut model = HoverCardModel {
            phase: HoverPhase::Open,
            ..HoverCardModel::default()
        };
        let epoch = model.begin_copy().unwrap();
        assert!(model.finish_copy(epoch, true, Some(42.0)));
        assert!(model.copied());
        assert_eq!(model.copy_feedback_min_height(), Some(42.0));
        assert!(model.begin_copy().is_none());
        model.dismiss_immediately();
        assert!(!model.copied());
    }
}
