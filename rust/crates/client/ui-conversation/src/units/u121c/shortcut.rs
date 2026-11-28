//! Platform-neutral Escape shortcut gate and double-press orchestration.
//!
//! GPUI key-event adapters translate event and hit-test facts into
//! [`EscapeKeyEvent`]/[`EscapeTargetFacts`]. The ordering and invalidation rules
//! are oracle behavior and deliberately contain no browser concepts.

use std::sync::Arc;
use std::time::Duration;

use super::stop::{StopSequence, StopTarget};

/// Normalized keyboard facts consulted before conversation hit testing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EscapeKeyEvent {
    pub repeat: bool,
    pub composing: bool,
    pub default_prevented: bool,
    pub alt: bool,
    pub ctrl: bool,
    pub meta: bool,
    pub shift: bool,
}

impl EscapeKeyEvent {
    pub fn acceptable(&self) -> bool {
        !self.repeat
            && !self.composing
            && !self.default_prevented
            && !self.alt
            && !self.ctrl
            && !self.meta
            && !self.shift
    }
}

/// Hit-test facts at the key target. Native adapters evaluate the nearest
/// conversation-session element and its region element.
#[derive(Clone, Debug, Default)]
pub struct EscapeTargetFacts {
    pub in_modal: bool,
    pub in_terminal: bool,
    pub null_target: bool,
    pub inert: bool,
    pub in_approval_surface: bool,
    pub in_iframe_or_xterm: bool,
    pub session_id: Option<String>,
    pub region: Option<usize>,
}

impl EscapeTargetFacts {
    pub fn coordinates(&self) -> Option<(String, usize)> {
        if self.in_modal
            || self.in_terminal
            || self.null_target
            || self.inert
            || self.in_approval_surface
            || self.in_iframe_or_xterm
        {
            None
        } else {
            Some((self.session_id.clone()?, self.region?))
        }
    }
}

/// Session facts read only after the key and hit-test gates pass.
pub trait EscapeSessionBinding: Send + Sync {
    fn running(&self, session_id: &str) -> bool;
    fn removed(&self, session_id: &str) -> bool;
    fn current_turn(&self, session_id: &str) -> Option<u64>;
    fn subagent_continuable(&self, session_id: &str) -> bool;
    fn has_pending_interaction(&self, session_id: &str) -> bool;
}

pub struct EscapeShortcut {
    sequence: StopSequence,
    binding: Arc<dyn EscapeSessionBinding>,
}

impl EscapeShortcut {
    pub fn new(interval: Duration, binding: Arc<dyn EscapeSessionBinding>) -> Self {
        let interval_ms = interval.as_millis() as u64;
        Self {
            sequence: StopSequence::new(Arc::new(move || interval_ms), Arc::new(|| {})),
            binding,
        }
    }

    /// Handle one Escape keydown. Returns true when the native adapter must
    /// consume input. Cancellation is requested only on a same-identity second
    /// press inside the inclusive interval.
    pub fn keydown(
        &mut self,
        key: EscapeKeyEvent,
        target: &EscapeTargetFacts,
        cancel: Arc<dyn Fn() + Send + Sync>,
    ) -> bool {
        if !key.acceptable() {
            return false;
        }
        let Some((session_id, region)) = target.coordinates() else {
            return false;
        };
        if !self.binding.running(&session_id)
            || self.binding.removed(&session_id)
            || !self.binding.subagent_continuable(&session_id)
            || self.binding.has_pending_interaction(&session_id)
        {
            self.sequence.reset();
            return false;
        }
        let Some(turn) = self.binding.current_turn(&session_id) else {
            self.sequence.reset();
            return false;
        };
        let target = StopTarget {
            session_id,
            turn,
            generation: 0,
            region,
            cancel,
        };
        // Consume every valid first/second Escape in an active conversation,
        // not merely the cancelling second press.
        let _ = self.sequence.press(target);
        true
    }

    /// Session/binding invalidation observed between the two presses.
    pub fn invalidate(&mut self) {
        self.sequence.reset();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;

    struct Binding;
    impl EscapeSessionBinding for Binding {
        fn running(&self, _: &str) -> bool {
            true
        }
        fn removed(&self, _: &str) -> bool {
            false
        }
        fn current_turn(&self, _: &str) -> Option<u64> {
            Some(9)
        }
        fn subagent_continuable(&self, _: &str) -> bool {
            true
        }
        fn has_pending_interaction(&self, _: &str) -> bool {
            false
        }
    }

    #[test]
    fn gates_modifier_and_nonconversation_events() {
        let mut shortcut = EscapeShortcut::new(Duration::from_millis(800), Arc::new(Binding));
        let hits = Arc::new(Mutex::new(0usize));
        let cancel_hits = Arc::clone(&hits);
        let cancel = Arc::new(move || *cancel_hits.lock().unwrap() += 1);
        let facts = EscapeTargetFacts {
            session_id: Some("s".into()),
            region: Some(0),
            ..EscapeTargetFacts::default()
        };
        let key = EscapeKeyEvent {
            shift: true,
            ..EscapeKeyEvent::default()
        };
        assert!(!shortcut.keydown(key, &facts, cancel.clone()));
        assert!(shortcut.keydown(EscapeKeyEvent::default(), &facts, cancel.clone()));
        assert!(shortcut.keydown(EscapeKeyEvent::default(), &facts, cancel));
        assert_eq!(*hits.lock().unwrap(), 1);
    }
}
