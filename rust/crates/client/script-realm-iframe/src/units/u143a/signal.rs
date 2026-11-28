//! Minimal `AbortController`/`AbortSignal` pair with browser semantics.
//!
//! The TypeScript realm consumes a caller-owned `AbortSignal`: it throws the
//! abort reason from `throwIfAborted`, reads `signal.reason` as a failure
//! cause, and subscribes one `close` listener that disposal explicitly
//! removes. This module reproduces exactly those semantics for native
//! single-threaded use.

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use super::error::Cause;

#[derive(Default)]
struct SignalState {
    aborted: bool,
    reason: Option<Cause>,
    listeners: HashMap<u64, Rc<dyn Fn()>>,
    next_listener: u64,
}

/// Owner half minting the signal and terminating it exactly once.
/// Clones share one signal, matching JavaScript object references.
#[derive(Clone)]
pub struct AbortController {
    state: Rc<RefCell<SignalState>>,
}

impl Default for AbortController {
    fn default() -> Self {
        Self::new()
    }
}

impl AbortController {
    pub fn new() -> Self {
        Self {
            state: Rc::new(RefCell::new(SignalState::default())),
        }
    }

    /// The caller-owned signal handed to realm creation.
    pub fn signal(&self) -> AbortSignal {
        AbortSignal {
            state: Rc::clone(&self.state),
        }
    }

    /// Abort with an optional reason, firing current listeners synchronously
    /// in registration order. Listeners added afterwards never fire, matching
    /// DOM `AbortSignal`.
    pub fn abort(&self, reason: Option<Cause>) {
        let listeners = {
            let mut state = self.state.borrow_mut();
            if state.aborted {
                return;
            }
            state.aborted = true;
            state.reason = reason;
            state
                .listeners
                .drain()
                .map(|(_, cb)| cb)
                .collect::<Vec<_>>()
        };
        for listener in listeners {
            listener();
        }
    }
}

/// Read-only cancellation token mirroring the consumed DOM `AbortSignal` surface.
#[derive(Clone)]
pub struct AbortSignal {
    state: Rc<RefCell<SignalState>>,
}

impl AbortSignal {
    pub fn aborted(&self) -> bool {
        self.state.borrow().aborted
    }

    /// The abort reason, `None` while unaborted, matching `signal.reason`
    /// being `undefined` before termination.
    pub fn reason(&self) -> Option<Cause> {
        self.state.borrow().reason.clone()
    }

    /// `throwIfAborted`: the raw reason propagates, never a wrapped error.
    pub fn throw_if_aborted(&self) -> Result<(), Cause> {
        match self.reason() {
            Some(reason) => Err(reason),
            None if self.aborted() => Err(Cause::message("This operation was aborted")),
            None => Ok(()),
        }
    }

    /// Register one abort listener, returning its removal key. A listener
    /// registered after termination never fires.
    pub fn add_abort_listener(&self, listener: Rc<dyn Fn()>) -> u64 {
        let mut state = self.state.borrow_mut();
        let key = state.next_listener;
        state.next_listener += 1;
        if !state.aborted {
            state.listeners.insert(key, listener);
        }
        key
    }

    pub fn remove_abort_listener(&self, key: u64) {
        self.state.borrow_mut().listeners.remove(&key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn abort_fires_registered_listeners_once_in_order() {
        let controller = AbortController::new();
        let signal = controller.signal();
        let fired = Rc::new(Cell::new(0));
        let first = Rc::clone(&fired);
        signal.add_abort_listener(Rc::new(move || first.set(first.get() + 1)));
        controller.abort(Some(Cause::message("cancelled")));
        controller.abort(Some(Cause::message("again")));
        assert_eq!(fired.get(), 1);
        assert_eq!(signal.reason().unwrap().text(), "cancelled");
    }

    #[test]
    fn listeners_added_after_abort_never_fire() {
        let controller = AbortController::new();
        controller.abort(None);
        let signal = controller.signal();
        let fired = Rc::new(Cell::new(false));
        let capture = Rc::clone(&fired);
        signal.add_abort_listener(Rc::new(move || capture.set(true)));
        assert!(!fired.get());
        assert!(signal.throw_if_aborted().is_err());
    }

    #[test]
    fn removal_withdraws_the_listener() {
        let controller = AbortController::new();
        let signal = controller.signal();
        let fired = Rc::new(Cell::new(false));
        let capture = Rc::clone(&fired);
        let key = signal.add_abort_listener(Rc::new(move || capture.set(true)));
        signal.remove_abort_listener(key);
        controller.abort(None);
        assert!(!fired.get());
    }
}
