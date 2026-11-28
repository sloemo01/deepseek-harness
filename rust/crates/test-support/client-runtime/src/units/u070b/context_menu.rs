//! Gesture bindings for direct component fixtures.
//!
//! This is the platform-neutral half of the production context-menu trigger
//! adapter. A GPUI adapter supplies pointer/keyboard events and the trigger
//! rectangle; the decision order and coordinates are identical to the oracle.

use std::sync::Arc;

/// Pointer position in CSS pixels; keyboard gestures use the trigger's bottom edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MenuPoint {
    pub x: f64,
    pub y: f64,
}

/// Open callback receiving the captured target and viewport position.
pub type OpenMenu<Target> = Arc<dyn Fn(Target, MenuPoint) + Send + Sync + 'static>;

/// Existing handlers may prevent menu activation.
pub type MenuEventHandler = Arc<dyn Fn(&mut MenuGestureEvent) + Send + Sync + 'static>;

/// Platform-neutral event facts consumed by the binding logic.
pub struct MenuGestureEvent {
    pub default_prevented: bool,
    pub repeat: bool,
    pub composing: bool,
    pub ctrl_key: bool,
    pub alt_key: bool,
    pub meta_key: bool,
    pub key: Option<String>,
    pub shift_key: bool,
    pub client_x: f64,
    pub client_y: f64,
    /// Trigger rectangle used for keyboard gestures and zero-coordinate pointer gestures.
    pub trigger_left: f64,
    pub trigger_bottom: f64,
    /// Whether focus was requested with `preventScroll`.
    pub focused_prevent_scroll: bool,
    pub propagation_stopped: bool,
}

impl Default for MenuGestureEvent {
    fn default() -> Self {
        Self {
            default_prevented: false,
            repeat: false,
            composing: false,
            ctrl_key: false,
            alt_key: false,
            meta_key: false,
            key: None,
            shift_key: false,
            client_x: 0.0,
            client_y: 0.0,
            trigger_left: 0.0,
            trigger_bottom: 0.0,
            focused_prevent_scroll: false,
            propagation_stopped: false,
        }
    }
}

impl MenuGestureEvent {
    pub fn prevent_default(&mut self) {
        self.default_prevented = true;
    }

    pub fn stop_propagation(&mut self) {
        self.propagation_stopped = true;
    }

    pub fn focus_prevent_scroll(&mut self) {
        self.focused_prevent_scroll = true;
    }
}

/// Target captured when the gesture runs: either already materialized or deferred.
#[derive(Clone)]
pub enum MenuTarget<Target> {
    Value(Target),
    Deferred(Arc<dyn Fn() -> Target + Send + Sync + 'static>),
}

impl<Target: Clone> MenuTarget<Target> {
    fn capture(&self) -> Target {
        match self {
            Self::Value(value) => value.clone(),
            Self::Deferred(read) => read(),
        }
    }
}

/// Existing trigger props merged into a binding.
#[derive(Clone, Default)]
pub struct ContextMenuTriggerProps {
    pub tab_index: Option<i32>,
    pub on_context_menu: Option<MenuEventHandler>,
    pub on_key_down: Option<MenuEventHandler>,
}

/// Stable trigger-prop bindings produced by `createContextMenuBindings`.
pub struct ContextMenuBindings<Target> {
    open: OpenMenu<Target>,
    active: Arc<dyn Fn() -> bool + Send + Sync + 'static>,
}

impl<Target> Clone for ContextMenuBindings<Target> {
    fn clone(&self) -> Self {
        Self {
            open: Arc::clone(&self.open),
            active: Arc::clone(&self.active),
        }
    }
}

impl<Target: Clone + Send + Sync + 'static> ContextMenuBindings<Target> {
    /// Bind an object or deferred business target to one element. An absent
    /// target retains native behavior and returns `handlers` unchanged.
    pub fn get_trigger_props(
        &self,
        target: Option<MenuTarget<Target>>,
        handlers: ContextMenuTriggerProps,
    ) -> ContextMenuTriggerBinding {
        let Some(target) = target else {
            return ContextMenuTriggerBinding {
                tab_index: handlers.tab_index,
                on_context_menu: handlers.on_context_menu,
                on_key_down: handlers.on_key_down,
            };
        };
        let open = Arc::clone(&self.open);
        let active = Arc::clone(&self.active);
        let show = Arc::new(move |event: &mut MenuGestureEvent, x: f64, y: f64| {
            if event.default_prevented || !active() {
                return;
            }
            let captured = target.capture();
            event.prevent_default();
            event.stop_propagation();
            event.focus_prevent_scroll();
            open(captured, MenuPoint { x, y });
        });

        let prior_context = handlers.on_context_menu.clone();
        let show_context = Arc::clone(&show);
        let on_context_menu: MenuEventHandler = Arc::new(move |event| {
            if let Some(prior) = &prior_context {
                prior(event);
            }
            let keyboard_position = event.client_x == 0.0 && event.client_y == 0.0;
            let x = if keyboard_position {
                event.trigger_left
            } else {
                event.client_x
            };
            let y = if keyboard_position {
                event.trigger_bottom
            } else {
                event.client_y
            };
            show_context(event, x, y);
        });

        let prior_key = handlers.on_key_down.clone();
        let on_key_down: MenuEventHandler = Arc::new(move |event| {
            if let Some(prior) = &prior_key {
                prior(event);
            }
            let recognized = event.key.as_deref() == Some("ContextMenu")
                || (event.key.as_deref() == Some("F10") && event.shift_key);
            if event.default_prevented
                || event.repeat
                || event.composing
                || event.ctrl_key
                || event.alt_key
                || event.meta_key
                || !recognized
            {
                return;
            }
            let x = event.trigger_left;
            let y = event.trigger_bottom;
            show(event, x, y);
        });

        ContextMenuTriggerBinding {
            tab_index: handlers.tab_index.or(Some(0)),
            on_context_menu: Some(on_context_menu),
            on_key_down: Some(on_key_down),
        }
    }
}

/// Combined pointer and keyboard handlers plus keyboard focus stop.
pub struct ContextMenuTriggerBinding {
    pub tab_index: Option<i32>,
    pub on_context_menu: Option<MenuEventHandler>,
    pub on_key_down: Option<MenuEventHandler>,
}

/// Create stable bindings for a menu plugin instance.
pub fn create_context_menu_bindings<Target: Clone + Send + Sync + 'static>(
    open: OpenMenu<Target>,
    active: Arc<dyn Fn() -> bool + Send + Sync + 'static>,
) -> ContextMenuBindings<Target> {
    ContextMenuBindings { open, active }
}

/// Supply the global hook to a component mounted outside the slot renderer.
/// The default activation throws through a panic message identical to the
/// oracle's unstubbed activation error.
pub fn context_menu_hook<Target: Clone + Send + Sync + 'static>(
    open: Option<OpenMenu<Target>>,
) -> impl Fn() -> ContextMenuBindings<Target> {
    let open = open
        .unwrap_or_else(|| Arc::new(|_: Target, _: MenuPoint| panic!("Unexpected context menu")));
    move || create_context_menu_bindings(Arc::clone(&open), Arc::new(|| true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[test]
    fn keyboard_shift_f10_uses_bottom_left_and_captures_deferred_target() {
        let opened = Arc::new(Mutex::new(Vec::new()));
        let opened_clone = opened.clone();
        let bindings = create_context_menu_bindings(
            Arc::new(move |target: String, point| {
                opened_clone.lock().unwrap().push((target, point))
            }),
            Arc::new(|| true),
        );
        let target = MenuTarget::Deferred(Arc::new(|| "deferred".to_string()));
        let props = bindings.get_trigger_props(Some(target), ContextMenuTriggerProps::default());
        assert_eq!(props.tab_index, Some(0));
        let mut event = MenuGestureEvent {
            key: Some("F10".into()),
            shift_key: true,
            trigger_left: 4.0,
            trigger_bottom: 9.0,
            ..Default::default()
        };
        props.on_key_down.unwrap()(&mut event);
        assert!(event.default_prevented);
        assert!(event.propagation_stopped);
        assert!(event.focused_prevent_scroll);
        assert_eq!(
            opened.lock().unwrap().as_slice(),
            &[("deferred".to_string(), MenuPoint { x: 4.0, y: 9.0 })]
        );
    }
}
