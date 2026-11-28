//! Native plugin assembly contract for the goal surface.

/// Slot and registration facts owned by the oracle plugin.
pub const LOCALE_NAMESPACE: &str = "goal";
pub const INPUT_DOCK_SLOT: &str = "conversation.input.dock";
pub const INPUT_DOCK_ID: &str = "goal";
pub const INPUT_DOCK_ORDER: i32 = 10;
pub const CHAT_NODE_SLOT: &str = "conversation.chat.node";
pub const COMMAND_INPUT_KEY: &str = "command-input";
pub const USER_TEXT_NODE_SLOT: &str = "conversation.user.text.node";
pub const COMMAND_NODE_KEY: &str = "command";
pub const COMMAND_NODE_PRIORITY: i32 = 100;

/// Adapters install each contribution in the native plugin scope and return
/// its disposer. The trait deliberately exposes registration facts rather than
/// a second slot system; implementation remains in the existing host registry.
pub trait GoalRegistry {
    fn dictionaries(&mut self) -> Box<dyn FnOnce()>;
    fn command_input_definition(&mut self) -> Box<dyn FnOnce()>;
    fn command_reference_rule(&mut self) -> Box<dyn FnOnce()>;
    fn command_reference_renderer(&mut self) -> Box<dyn FnOnce()>;
    fn command_input_renderer(&mut self) -> Box<dyn FnOnce()>;
    fn goal_dock(&mut self) -> Box<dyn FnOnce()>;
}

/// Installation lifetime. Dropping it removes every contribution in reverse
/// registration order, matching fiber teardown.
#[must_use]
pub struct Registration {
    disposers: Vec<Box<dyn FnOnce()>>,
}

impl Drop for Registration {
    fn drop(&mut self) {
        while let Some(dispose) = self.disposers.pop() {
            dispose();
        }
    }
}

/// Install the browser-half goal surface. The Node host half is intentionally inert.
pub fn register(registry: &mut impl GoalRegistry) -> Registration {
    let disposers = vec![
        registry.command_input_definition(),
        registry.command_reference_rule(),
        registry.dictionaries(),
        registry.command_reference_renderer(),
        registry.command_input_renderer(),
        registry.goal_dock(),
    ];
    Registration { disposers }
}

/// Host plugin body — no host-side behavior for this surface plugin.
pub fn apply_host() {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{cell::RefCell, rc::Rc};

    struct Registry {
        order: Rc<RefCell<Vec<&'static str>>>,
    }

    impl GoalRegistry for Registry {
        fn dictionaries(&mut self) -> Box<dyn FnOnce()> {
            self.order.borrow_mut().push("dictionaries");
            Box::new(|| {})
        }
        fn command_input_definition(&mut self) -> Box<dyn FnOnce()> {
            self.order.borrow_mut().push("definition");
            Box::new(|| {})
        }
        fn command_reference_rule(&mut self) -> Box<dyn FnOnce()> {
            self.order.borrow_mut().push("rule");
            Box::new(|| {})
        }
        fn command_reference_renderer(&mut self) -> Box<dyn FnOnce()> {
            self.order.borrow_mut().push("reference");
            Box::new(|| {})
        }
        fn command_input_renderer(&mut self) -> Box<dyn FnOnce()> {
            self.order.borrow_mut().push("input");
            Box::new(|| {})
        }
        fn goal_dock(&mut self) -> Box<dyn FnOnce()> {
            self.order.borrow_mut().push("dock");
            Box::new(|| {})
        }
    }

    #[test]
    fn registers_every_surface_contribution() {
        let order = Rc::new(RefCell::new(vec![]));
        let mut registry = Registry {
            order: order.clone(),
        };
        let registration = register(&mut registry);
        assert_eq!(
            order.borrow().as_slice(),
            [
                "definition",
                "rule",
                "dictionaries",
                "reference",
                "input",
                "dock"
            ]
        );
        drop(registration);
        apply_host();
    }
}
