//! Native shared ellipsis trigger (`Button.tsx`).

use std::{cell::Cell, rc::Rc};

use dsh_prelude::futures::{StreamExt, channel::mpsc};

use super::{
    store::{SnapshotStore, Subscription as StoreSubscription},
    types::{ContextMenuTarget, MenuPoint},
};

use dsh_ui_prelude::{
    ActiveTheme, FocusRing,
    gpui::{
        self, App, Bounds, Context, Element, ElementId, FocusHandle, GlobalElementId,
        InspectorElementId, IntoElement, LayoutId, MouseButton, Pixels, Render, SharedString, Task,
        Window, div, prelude::*,
    },
    icon, px,
};

/// Activation requested by the explicit menu button.
pub struct ContextMenuButtonToggle {
    pub instance: String,
    pub target: ContextMenuTarget,
    pub point: MenuPoint,
}

struct TooltipLabel(SharedString);

impl Render for TooltipLabel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = cx.theme().palette;
        div()
            .rounded(px(8.0))
            .max_w(px(360.0))
            .px(px(8.0))
            .py(px(4.0))
            .text_size(px(12.0))
            .bg(p.alias_tooltip_bg)
            .text_color(p.alias_tooltip_label)
            .child(self.0.clone())
    }
}

struct Measured<E> {
    element: E,
    layout: Rc<Cell<Option<LayoutId>>>,
}

impl<E: IntoElement> IntoElement for Measured<E> {
    type Element = MeasuredElement<E::Element>;

    fn into_element(self) -> Self::Element {
        MeasuredElement {
            element: self.element.into_element(),
            layout: self.layout,
        }
    }
}

struct MeasuredElement<E> {
    element: E,
    layout: Rc<Cell<Option<LayoutId>>>,
}

impl<E: Element> IntoElement for MeasuredElement<E> {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl<E: Element> Element for MeasuredElement<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = E::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        self.element.id()
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        self.element.source_location()
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let (layout, state) = self.element.request_layout(id, inspector, window, cx);
        self.layout.set(Some(layout));
        (layout, state)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.element
            .prepaint(id, inspector, bounds, layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.element
            .paint(id, inspector, bounds, layout, prepaint, window, cx);
    }
}

/// Shared ellipsis control. It renders nothing while its target kind has no
/// registered contribution; compact form is the 28px ghost toolbar button with
/// a bottom/end label tooltip, while the row form leaves geometry to its caller.
pub struct ContextMenuButton {
    instance: String,
    target: ContextMenuTarget,
    label: SharedString,
    compact: bool,
    expanded: bool,
    available: bool,
    focus: FocusHandle,
    layout: Rc<Cell<Option<LayoutId>>>,
    toggle: Rc<dyn Fn(&str, ContextMenuTarget, MenuPoint, &mut Window, &mut App)>,
    _state_subscriptions: Vec<StoreSubscription>,
    _state_listener: Option<Task<()>>,
}

impl gpui::EventEmitter<ContextMenuButtonToggle> for ContextMenuButton {}

impl ContextMenuButton {
    pub fn new(
        target: ContextMenuTarget,
        label: impl Into<SharedString>,
        compact: bool,
        toggle: impl Fn(&str, ContextMenuTarget, MenuPoint, &mut Window, &mut App) + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            instance: format!("{:?}", cx.entity_id()),
            target,
            label: label.into(),
            compact,
            expanded: false,
            available: false,
            focus: cx.focus_handle(),
            layout: Rc::new(Cell::new(None)),
            toggle: Rc::new(toggle),
            _state_subscriptions: Vec::new(),
            _state_listener: None,
        }
    }

    /// Bind the injected opener and registered-kind snapshots exactly as the
    /// factory component does through framework hooks.
    pub fn bind_state(
        &mut self,
        opener: SnapshotStore<Option<String>>,
        kinds: SnapshotStore<Vec<String>>,
        cx: &mut Context<Self>,
    ) {
        self.expanded = opener.snapshot().as_deref() == Some(self.instance.as_str());
        self.available = kinds
            .snapshot()
            .iter()
            .any(|kind| kind == &self.target.kind);
        cx.notify();
        let (sender, mut receiver) = mpsc::unbounded::<()>();
        let opener_sender = sender.clone();
        self._state_subscriptions = vec![
            opener.subscribe(Rc::new(move || {
                let _ = opener_sender.unbounded_send(());
            })),
            kinds.subscribe(Rc::new(move || {
                let _ = sender.unbounded_send(());
            })),
        ];
        self._state_listener = Some(cx.spawn(async move |entity, cx| {
            while receiver.next().await.is_some() {
                let result = entity.update(cx, |button, cx| {
                    button.expanded =
                        opener.snapshot().as_deref() == Some(button.instance.as_str());
                    button.available = kinds
                        .snapshot()
                        .iter()
                        .any(|kind| kind == &button.target.kind);
                    cx.notify();
                });
                if result.is_err() {
                    break;
                }
            }
        }));
    }

    pub fn instance(&self) -> &str {
        &self.instance
    }

    pub fn set_expanded(&mut self, expanded: bool, cx: &mut Context<Self>) {
        self.expanded = expanded;
        cx.notify();
    }

    pub fn set_available(&mut self, available: bool, cx: &mut Context<Self>) {
        self.available = available;
        cx.notify();
    }

    pub fn expanded(&self) -> bool {
        self.expanded
    }
}

impl Render for ContextMenuButton {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.available {
            return div().into_any_element();
        }
        let _ = window;
        let p = cx.theme().palette;
        let toggle = self.toggle.clone();
        let mut button = div()
            .id("context-menu-button")
            .track_focus(&self.focus)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(p.alias_label_primary)
            .child(
                div()
                    .w(px(16.0))
                    .h(px(16.0))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("ellipsis-outline").size(16.0)),
            );
        if self.compact {
            button = button
                .h(px(28.0))
                .px(px(10.0))
                .rounded(px(8.0))
                .hover(move |style| style.bg(p.alias_interactive_bg_hover))
                .active(move |style| style.bg(p.alias_interactive_bg_active))
                .focus_ring(cx);
        }
        let button = button
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                window.focus(&this.focus);
                let point = this
                    .layout
                    .get()
                    .map(|layout| window.layout_bounds(layout))
                    .map(|bounds| MenuPoint {
                        x: f32::from(bounds.origin.x) as f64,
                        y: f32::from(bounds.origin.y + bounds.size.height) as f64,
                    })
                    .unwrap_or_default();
                let instance = this.instance.clone();
                let target = this.target.clone();
                toggle(&instance, target.clone(), point, window, cx);
                cx.emit(ContextMenuButtonToggle {
                    instance,
                    target,
                    point,
                });
            }))
            .when(self.compact, |button| {
                let label = self.label.clone();
                button.tooltip(move |_, cx| cx.new(|_| TooltipLabel(label.clone())).into())
            });
        Measured {
            element: button,
            layout: self.layout.clone(),
        }
        .into_any_element()
    }
}
