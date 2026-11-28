use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    error::Error,
    fmt,
    future::Future,
    pin::Pin,
    rc::{Rc, Weak},
};

use dsh_ui_prelude::{
    Locale,
    gpui::{AnyElement, App},
};

use super::{ActionCardFields, ActionCardId, ActionCardProposal, ActionCardResult, Decision};

/// Props of the frame's folded text, reusable by kind bodies for their own long fields.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoldedTextProps {
    pub text: String,
    pub expand_label: String,
    pub collapse_label: String,
}

/// Future returned by a Host action. `None` is the exact browser contract for an
/// unsuccessful remote envelope or a lost reply, not a Host refusal.
pub type ActFuture = Pin<Box<dyn Future<Output = Option<ActionCardResult>>>>;

/// Session-scoped action dispatch before the frame binds one card id.
pub type SessionAct = Rc<dyn Fn(&ActionCardId, &str, Option<ActionCardFields>) -> ActFuture>;

/// Card-bound action dispatch supplied to a body. `verb` is `dismiss` or one of
/// the kind's Host verbs; `payload` is validated by that kind's Host owner.
pub type Act = Rc<dyn Fn(&str, Option<ActionCardFields>) -> ActFuture>;

/// Factory for the frame-owned folded text component. Bodies call it once per long
/// field so each instance owns independent expansion state.
pub type Folded = Rc<dyn Fn(FoldedTextProps, &mut App) -> AnyElement>;

/// Everything the shared frame supplies to one kind body. `summary` and `fallback`
/// are already frame-rendered; a body that rejects malformed details returns
/// `fallback`, exactly like the browser bodies. `locale` is the active app locale and
/// `body_locale` is the namespace the body registered, which the native locale adapter
/// uses instead of a JavaScript translator closure.
pub struct BodyFrame<'a> {
    pub proposal: &'a ActionCardProposal,
    pub decision: Option<Decision>,
    pub session_id: &'a str,
    pub locale: Locale,
    pub body_locale: &'a str,
    pub summary: AnyElement,
    pub fallback: AnyElement,
    pub folded: Folded,
    pub act: Act,
}

/// Render a kind body inside the shared frame.
pub type Body = Rc<dyn for<'a> Fn(BodyFrame<'a>, &mut App) -> AnyElement>;

/// Browser/native half of one action kind.
pub struct BodyDescriptor {
    pub action: String,
    pub locale: String,
    pub body: Body,
}

/// A registered body with its locale namespace type erased, mirroring the TypeScript registry.
#[derive(Clone)]
pub struct RegisteredBody {
    pub locale: String,
    pub render: Body,
}

/// Insertion-ordered snapshot of registered bodies. A snapshot object remains unchanged
/// after a later registration publishes a replacement.
pub struct BodyMap(Vec<(String, RegisteredBody)>);

impl Clone for BodyMap {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl Default for BodyMap {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl BodyMap {
    pub fn get(&self, action: &str) -> Option<&RegisteredBody> {
        self.0
            .iter()
            .find(|(candidate, _)| candidate == action)
            .map(|(_, body)| body)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|(action, _)| action.as_str())
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &RegisteredBody)> {
        self.0.iter().map(|(action, body)| (action.as_str(), body))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DuplicateBody {
    pub action: String,
}

impl fmt::Display for DuplicateBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "action-cards: a body for \"{}\" is already registered",
            self.action
        )
    }
}

impl Error for DuplicateBody {}

/// Releases one listener registration on drop.
#[must_use = "dropping this handle immediately unsubscribes the listener"]
pub struct Subscription(Option<Box<dyn FnOnce()>>);

impl Subscription {
    fn new(unsubscribe: impl FnOnce() + 'static) -> Self {
        Self(Some(Box::new(unsubscribe)))
    }
}

impl Drop for Subscription {
    fn drop(&mut self) {
        if let Some(unsubscribe) = self.0.take() {
            unsubscribe();
        }
    }
}

type Listener = Rc<dyn Fn()>;

struct State {
    snapshot: Rc<BodyMap>,
    listeners: BTreeMap<u64, Listener>,
    next_listener: Cell<u64>,
}

impl State {
    fn notify_listeners(&self) -> Vec<Listener> {
        self.listeners.values().cloned().collect()
    }
}

/// Card bodies by action kind. Clones are handles to the same plugin-owned registry.
pub struct Bodies(Rc<RefCell<State>>);

impl Clone for Bodies {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl Default for Bodies {
    fn default() -> Self {
        Self(Rc::new(RefCell::new(State {
            snapshot: Rc::new(BodyMap::default()),
            listeners: BTreeMap::new(),
            next_listener: Cell::new(0),
        })))
    }
}

impl Bodies {
    /// Register one kind until the returned handle is dropped. Duplicate actions are
    /// loud misconfiguration, matching the browser registry's thrown error.
    pub fn register(&self, descriptor: BodyDescriptor) -> Result<BodyRegistration, DuplicateBody> {
        let action = descriptor.action;
        let listeners = {
            let mut state = self.0.borrow_mut();
            if state.snapshot.get(&action).is_some() {
                return Err(DuplicateBody { action });
            }
            let mut next = (*state.snapshot).clone();
            next.0.push((
                action.clone(),
                RegisteredBody {
                    locale: descriptor.locale,
                    render: descriptor.body,
                },
            ));
            state.snapshot = Rc::new(next);
            state.notify_listeners()
        };
        for listener in listeners {
            listener();
        }
        Ok(BodyRegistration {
            registry: Rc::downgrade(&self.0),
            action,
        })
    }

    /// Current insertion-ordered body snapshot.
    pub fn snapshot(&self) -> Rc<BodyMap> {
        self.0.borrow().snapshot.clone()
    }

    /// Subscribe to registration changes. The listener is not invoked for the
    /// snapshot already present at subscription time.
    pub fn subscribe(&self, listener: Listener) -> Subscription {
        let id = {
            let state = self.0.borrow();
            let id = state.next_listener.get();
            state.next_listener.set(id + 1);
            id
        };
        self.0.borrow_mut().listeners.insert(id, listener);
        let registry = Rc::downgrade(&self.0);
        Subscription::new(move || {
            if let Some(registry) = registry.upgrade() {
                registry.borrow_mut().listeners.remove(&id);
            }
        })
    }

    pub(crate) fn registered(&self, action: &str) -> Option<RegisteredBody> {
        self.0.borrow().snapshot.get(action).cloned()
    }
}

/// Effect-lifetime registration. Dropping it removes exactly the contribution that
/// created it and publishes one replacement snapshot.
#[must_use = "dropping this handle immediately unregisters the action body"]
pub struct BodyRegistration {
    registry: Weak<RefCell<State>>,
    action: String,
}

impl BodyRegistration {
    /// Consume the registration explicitly. Drop has the same effect; both are idempotent
    /// because consuming the handle makes a second call impossible.
    pub fn dispose(self) {}
}

impl Drop for BodyRegistration {
    fn drop(&mut self) {
        let Some(registry) = self.registry.upgrade() else {
            return;
        };
        let listeners = {
            let mut state = registry.borrow_mut();
            let mut next = (*state.snapshot).clone();
            let before = next.0.len();
            next.0.retain(|(action, _)| action != &self.action);
            if next.0.len() == before {
                Vec::new()
            } else {
                state.snapshot = Rc::new(next);
                state.notify_listeners()
            }
        };
        for listener in listeners {
            listener();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn registration_publishes_insertion_order_and_disposal_to_subscribers() {
        let bodies = Bodies::default();
        let body: Body = Rc::new(|_, _| unreachable!("test body is never rendered"));
        let calls = Rc::new(Cell::new(0));
        let observer = calls.clone();
        let subscription = bodies.subscribe(Rc::new(move || observer.set(observer.get() + 1)));
        let initial = bodies.snapshot();

        let first = bodies
            .register(BodyDescriptor {
                action: "z-first".into(),
                locale: "first".into(),
                body: body.clone(),
            })
            .unwrap();
        let second = bodies
            .register(BodyDescriptor {
                action: "a-second".into(),
                locale: "second".into(),
                body: body.clone(),
            })
            .unwrap();
        let snapshot = bodies.snapshot();
        assert_eq!(snapshot.keys().collect::<Vec<_>>(), ["z-first", "a-second"]);
        assert!(!Rc::ptr_eq(&initial, &snapshot));
        assert_eq!(calls.get(), 2);

        let duplicate = bodies.register(BodyDescriptor {
            action: "z-first".into(),
            locale: "other".into(),
            body: body.clone(),
        });
        match duplicate {
            Err(error) => assert_eq!(
                error.to_string(),
                "action-cards: a body for \"z-first\" is already registered"
            ),
            Ok(_) => panic!("duplicate body registration unexpectedly succeeded"),
        }
        assert_eq!(calls.get(), 2);

        first.dispose();
        assert_eq!(bodies.snapshot().keys().collect::<Vec<_>>(), ["a-second"]);
        assert_eq!(calls.get(), 3);
        drop(second);
        assert!(bodies.snapshot().is_empty());
        assert_eq!(calls.get(), 4);
        drop(subscription);
        let release = bodies
            .register(BodyDescriptor {
                action: "late".into(),
                locale: "late".into(),
                body,
            })
            .unwrap();
        assert_eq!(calls.get(), 4);
        drop(release);
    }
}
