//! Platform-neutral explicit-trigger gesture decisions (`trigger.ts`).

use std::rc::Rc;

use super::types::{ContextMenuTarget, MenuPoint};

/// View rectangle facts used by keyboard gestures and zero-coordinate pointer gestures.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TriggerRect {
    pub left: f64,
    pub bottom: f64,
}

/// Pointer context-menu input after any owner-supplied handler has run.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ContextMenuGesture {
    pub client_x: f64,
    pub client_y: f64,
    pub rect: Option<TriggerRect>,
    pub default_prevented: bool,
}

/// Keyboard input after any owner-supplied handler has run.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct KeyboardGesture {
    pub key: &'static str,
    pub shift: bool,
    pub repeat: bool,
    pub composing: bool,
    pub control: bool,
    pub alt: bool,
    pub meta: bool,
    pub default_prevented: bool,
    pub rect: Option<TriggerRect>,
}

/// Either an immutable object or a deferred business target evaluated when the gesture runs.
#[derive(Clone)]
pub enum TriggerTarget {
    Captured(ContextMenuTarget),
    Deferred(Rc<dyn Fn() -> ContextMenuTarget>),
}

impl TriggerTarget {
    fn capture(&self) -> ContextMenuTarget {
        match self {
            Self::Captured(target) => target.clone(),
            Self::Deferred(target) => target(),
        }
    }
}

/// Effects of an accepted trigger. The native adapter must perform all four in
/// this order: prevent default, stop propagation, focus without scrolling, then open.
#[derive(Clone, Debug, PartialEq)]
pub struct TriggerActivation {
    pub target: ContextMenuTarget,
    pub point: MenuPoint,
    pub prevent_default: bool,
    pub stop_propagation: bool,
    pub focus_prevent_scroll: bool,
}

/// Stable bindings owned by one menu plugin instance.
#[derive(Clone)]
pub struct ContextMenuBindings {
    open: Rc<dyn Fn(ContextMenuTarget, MenuPoint)>,
    active: Rc<dyn Fn() -> bool>,
}

impl ContextMenuBindings {
    pub fn new(
        open: impl Fn(ContextMenuTarget, MenuPoint) + 'static,
        active: impl Fn() -> bool + 'static,
    ) -> Self {
        Self {
            open: Rc::new(open),
            active: Rc::new(active),
        }
    }

    fn show(
        &self,
        target: &TriggerTarget,
        point: MenuPoint,
        default_prevented: bool,
    ) -> Option<TriggerActivation> {
        if default_prevented || !(self.active)() {
            return None;
        }
        Some(TriggerActivation {
            target: target.capture(),
            point,
            prevent_default: true,
            stop_propagation: true,
            focus_prevent_scroll: true,
        })
    }

    /// Open an activation after the native adapter has applied its three event
    /// effects. Keeping this separate preserves the browser ordering: prevent
    /// default, stop propagation, focus without scrolling, then open.
    pub fn activate(&self, activation: &TriggerActivation) {
        (self.open)(activation.target.clone(), activation.point);
    }

    /// Pointer contextmenu activation. Exactly-zero client coordinates mean a
    /// keyboard-originated DOM contextmenu event and use the trigger's bottom-left corner.
    pub fn context_menu(
        &self,
        target: Option<&TriggerTarget>,
        event: ContextMenuGesture,
    ) -> Option<TriggerActivation> {
        let target = target?;
        let point = if event.client_x == 0.0 && event.client_y == 0.0 {
            let rect = event.rect?;
            MenuPoint {
                x: rect.left,
                y: rect.bottom,
            }
        } else {
            MenuPoint {
                x: event.client_x,
                y: event.client_y,
            }
        };
        self.show(target, point, event.default_prevented)
    }

    /// ContextMenu or Shift+F10 keyboard activation. Repeats, composition, and
    /// modified gestures remain native.
    pub fn key_down(
        &self,
        target: Option<&TriggerTarget>,
        event: KeyboardGesture,
    ) -> Option<TriggerActivation> {
        let target = target?;
        if event.default_prevented
            || event.repeat
            || event.composing
            || event.control
            || event.alt
            || event.meta
            || !(event.key == "ContextMenu" || (event.key == "F10" && event.shift))
        {
            return None;
        }
        let rect = event.rect?;
        self.show(
            target,
            MenuPoint {
                x: rect.left,
                y: rect.bottom,
            },
            false,
        )
    }
}

/// Create stable trigger bindings (`createContextMenuBindings`).
pub fn create_context_menu_bindings(
    open: impl Fn(ContextMenuTarget, MenuPoint) + 'static,
    active: impl Fn() -> bool + 'static,
) -> ContextMenuBindings {
    ContextMenuBindings::new(open, active)
}

/// Minimal event-target chain needed by the shared external-trigger rule.
/// Native hit targets do not expose DOM nodes, so adapters describe whether
/// each target/ancestor carries the explicit trigger marker.
#[derive(Clone, Debug, Default)]
pub struct ExternalEventNode {
    pub explicit_trigger: bool,
    pub parent: Option<Rc<ExternalEventNode>>,
}

impl ExternalEventNode {
    pub fn explicit() -> Self {
        Self {
            explicit_trigger: true,
            parent: None,
        }
    }

    pub fn child_of(parent: Rc<ExternalEventNode>) -> Self {
        Self {
            explicit_trigger: false,
            parent: Some(parent),
        }
    }
}

/// Port of `Element.closest('[data-context-menu-trigger]')` over an event target chain.
pub fn is_context_menu_trigger(mut node: Option<&ExternalEventNode>) -> bool {
    while let Some(current) = node {
        if current.explicit_trigger {
            return true;
        }
        node = current.parent.as_deref();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;
    use std::cell::{Cell, RefCell};

    fn target(id: &str) -> ContextMenuTarget {
        ContextMenuTarget::new("session", json!({"id":id}))
    }

    #[test]
    fn captures_deferred_identity_and_uses_bottom_edge_for_keyboard() {
        let opened = Rc::new(RefCell::new(Vec::new()));
        let output = opened.clone();
        let bindings = create_context_menu_bindings(
            move |target, point| output.borrow_mut().push((target, point)),
            || true,
        );
        let selected = Rc::new(RefCell::new("first"));
        let deferred = {
            let selected = selected.clone();
            TriggerTarget::Deferred(Rc::new(move || target(&selected.borrow())))
        };
        *selected.borrow_mut() = "changed";
        let activation = bindings
            .key_down(
                Some(&deferred),
                KeyboardGesture {
                    key: "F10",
                    shift: true,
                    rect: Some(TriggerRect {
                        left: 30.0,
                        bottom: 60.0,
                    }),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(activation.target, target("changed"));
        assert_eq!(activation.point, MenuPoint { x: 30.0, y: 60.0 });
        assert!(opened.borrow().is_empty());
        bindings.activate(&activation);
        assert_eq!(opened.borrow().len(), 1);
    }

    #[test]
    fn honors_prevention_repeats_modifiers_and_zero_pointer_coordinates() {
        let bindings = create_context_menu_bindings(|_, _| {}, || true);
        let captured = TriggerTarget::Captured(target("one"));
        assert!(
            bindings
                .context_menu(
                    Some(&captured),
                    ContextMenuGesture {
                        default_prevented: true,
                        ..Default::default()
                    },
                )
                .is_none()
        );
        assert!(
            bindings
                .key_down(
                    Some(&captured),
                    KeyboardGesture {
                        key: "ContextMenu",
                        repeat: true,
                        ..Default::default()
                    },
                )
                .is_none()
        );
        let activation = bindings
            .context_menu(
                Some(&captured),
                ContextMenuGesture {
                    rect: Some(TriggerRect {
                        left: 3.0,
                        bottom: 8.0,
                    }),
                    ..Default::default()
                },
            )
            .unwrap();
        assert_eq!(activation.point, MenuPoint { x: 3.0, y: 8.0 });
    }

    #[test]
    fn inactive_bindings_leave_gestures_native() {
        let calls = Rc::new(Cell::new(0));
        let count = calls.clone();
        let bindings =
            create_context_menu_bindings(move |_, _| count.set(count.get() + 1), || false);
        let captured = TriggerTarget::Captured(target("one"));
        assert!(
            bindings
                .context_menu(
                    Some(&captured),
                    ContextMenuGesture {
                        client_x: 1.0,
                        client_y: 2.0,
                        ..Default::default()
                    },
                )
                .is_none()
        );
        assert_eq!(calls.get(), 0);
    }
    #[test]
    fn external_trigger_recognition_walks_ancestors() {
        let explicit = Rc::new(ExternalEventNode::explicit());
        let child = ExternalEventNode::child_of(explicit);
        assert!(is_context_menu_trigger(Some(&child)));
        assert!(!is_context_menu_trigger(
            Some(&ExternalEventNode::default())
        ));
        assert!(!is_context_menu_trigger(None));
    }
}
