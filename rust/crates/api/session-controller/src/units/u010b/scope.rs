//! Client scope generations route local events independently of Host Agent residency.
//!
//! Cordis itself is owned by another migration crate. This module implements the
//! exact scope primitive as a narrow native event hub: generation identity is
//! unique even when the same Session id is reopened, scoped dispatch admits
//! untagged listeners plus listeners of the same generation, foreign generations
//! are filtered, and scope-owned registrations dispose with the fiber.

use crate::units::u003::wire::SessionId;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

type ScopeCallback = Arc<dyn Fn(Value) -> Option<Value> + Send + Sync + 'static>;

/// Exact generation identity inherited by a Client scope.
///
/// Two generations of the same Session id are deliberately unequal; replacing a
/// Client Session must not wake listeners retained by the previous generation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScopeIdentity {
    pub session_id: SessionId,
    generation: u64,
}

impl ScopeIdentity {
    pub fn generation(&self) -> u64 {
        self.generation
    }
}

struct ListenerEntry {
    id: u64,
    event: String,
    identity: Option<ScopeIdentity>,
    callback: ScopeCallback,
}

#[derive(Default)]
struct ScopeHub {
    next_listener: u64,
    next_generation: u64,
    listeners: Vec<ListenerEntry>,
}

/// Client context carrying an optional agent-scope tag.
#[derive(Clone)]
pub struct ScopeContext {
    hub: Arc<Mutex<ScopeHub>>,
    identity: Option<ScopeIdentity>,
}

impl ScopeContext {
    /// Create an untagged root context.
    pub fn root() -> Self {
        Self {
            hub: Arc::new(Mutex::new(ScopeHub::default())),
            identity: None,
        }
    }

    /// Register one event listener. The returned closure unsubscribes it.
    pub fn on(&self, event: &str, callback: ScopeCallback) -> impl Fn() + Send + Sync + 'static {
        let id = {
            let mut hub = self.hub.lock().expect("scope hub lock poisoned");
            hub.next_listener += 1;
            let id = hub.next_listener;
            hub.listeners.push(ListenerEntry {
                id,
                event: event.to_owned(),
                identity: self.identity.clone(),
                callback,
            });
            id
        };
        let hub = Arc::clone(&self.hub);
        move || {
            hub.lock()
                .expect("scope hub lock poisoned")
                .listeners
                .retain(|entry| entry.id != id);
        }
    }

    /// Subject-less dispatch: every listener hears it, including tagged scopes.
    pub fn emit(&self, event: &str, payload: Value) {
        self.dispatch(None, event, payload, false);
    }

    /// Dispatch with this context as the routing subject.
    pub fn emit_scoped(&self, event: &str, payload: Value) {
        let subject = self.clone();
        self.dispatch(Some(&subject), event, payload, false);
    }

    /// Subject-less bail dispatch.
    pub fn bail(&self, event: &str, payload: Value) -> Option<Value> {
        self.dispatch(None, event, payload, true)
    }

    /// Bail dispatch with this context as the routing subject; the first
    /// admitted listener returning a value wins.
    pub fn bail_scoped(&self, event: &str, payload: Value) -> Option<Value> {
        let subject = self.clone();
        self.dispatch(Some(&subject), event, payload, true)
    }

    fn dispatch(
        &self,
        subject: Option<&ScopeContext>,
        event: &str,
        payload: Value,
        bail: bool,
    ) -> Option<Value> {
        let listeners = {
            let hub = self.hub.lock().expect("scope hub lock poisoned");
            hub.listeners
                .iter()
                .filter(|entry| entry.event == event)
                .filter(
                    |entry| match subject.and_then(|subject| subject.identity.as_ref()) {
                        None => true,
                        Some(identity) => {
                            entry.identity.is_none() || entry.identity.as_ref() == Some(identity)
                        }
                    },
                )
                .map(|entry| entry.callback.clone())
                .collect::<Vec<_>>()
        };
        let mut answer = None;
        for listener in listeners {
            if let Some(value) = listener(payload.clone()) {
                if bail {
                    return Some(value);
                }
                answer = Some(value);
            }
        }
        answer
    }
}

/// Backing fiber; disposal tears down every scope-owned registration.
pub struct ScopeFiber {
    hub: Arc<Mutex<ScopeHub>>,
    identity: ScopeIdentity,
    disposed: AtomicBool,
}

impl ScopeFiber {
    pub fn dispose(&self) {
        if self.disposed.swap(true, Ordering::SeqCst) {
            return;
        }
        self.hub
            .lock()
            .expect("scope hub lock poisoned")
            .listeners
            .retain(|entry| entry.identity.as_ref() != Some(&self.identity));
    }

    pub fn is_disposed(&self) -> bool {
        self.disposed.load(Ordering::SeqCst)
    }
}

impl Drop for ScopeFiber {
    fn drop(&mut self) {
        self.dispose();
    }
}

/// A minted Agent scope and its disposal boundary.
pub struct AgentScopeHandle {
    pub ctx: ScopeContext,
    pub fiber: ScopeFiber,
}

/// Mint an Agent scope under `ctx`.
pub fn create_scope(ctx: &ScopeContext, key: SessionId) -> AgentScopeHandle {
    let generation = {
        let mut hub = ctx.hub.lock().expect("scope hub lock poisoned");
        hub.next_generation += 1;
        hub.next_generation
    };
    let identity = ScopeIdentity {
        session_id: key,
        generation,
    };
    AgentScopeHandle {
        ctx: ScopeContext {
            hub: Arc::clone(&ctx.hub),
            identity: Some(identity.clone()),
        },
        fiber: ScopeFiber {
            hub: Arc::clone(&ctx.hub),
            identity,
            disposed: AtomicBool::new(false),
        },
    }
}

/// Read the nearest agent tag inherited by a context.
pub fn scope_of(ctx: &ScopeContext) -> Option<SessionId> {
    scope_identity_of(ctx).map(|identity| identity.session_id.clone())
}

/// Read the exact generation identity inherited by a Client Context.
pub fn scope_identity_of(ctx: &ScopeContext) -> Option<&ScopeIdentity> {
    ctx.identity.as_ref()
}

#[cfg(test)]
mod tests {
    use super::{ScopeContext, create_scope, scope_of};
    use crate::units::u003::wire::SessionId;
    use serde_json::json;
    use std::sync::{Arc, Mutex};

    #[test]
    fn routes_same_generation_and_untagged_listeners_but_not_foreign_scopes() {
        let root = ScopeContext::root();
        let a = create_scope(&root, SessionId::from("a"));
        let b = create_scope(&root, SessionId::from("b"));
        let seen = Arc::new(Mutex::new(Vec::new()));
        for (ctx, label) in [(&a.ctx, "a"), (&b.ctx, "b"), (&root, "root")] {
            let seen = Arc::clone(&seen);
            let _registration = ctx.on(
                "probe",
                Arc::new(move |payload| {
                    seen.lock()
                        .unwrap()
                        .push(format!("{label}:{}", payload["from"].as_str().unwrap()));
                    None
                }),
            );
        }
        a.ctx.emit_scoped("probe", json!({"from":"a"}));
        assert_eq!(seen.lock().unwrap().as_slice(), ["a:a", "root:a"]);
    }

    #[test]
    fn same_session_replacement_is_a_distinct_generation_and_disposal_removes_it() {
        let root = ScopeContext::root();
        let old = create_scope(&root, SessionId::from("same"));
        let new = create_scope(&root, SessionId::from("same"));
        assert_eq!(scope_of(&old.ctx), Some(SessionId::from("same")));
        assert_ne!(old.ctx.identity, new.ctx.identity);
        let hits = Arc::new(Mutex::new(Vec::new()));
        for (ctx, label) in [(&old.ctx, "old"), (&new.ctx, "new")] {
            let hits = Arc::clone(&hits);
            let _registration = ctx.on(
                "probe",
                Arc::new(move |_| {
                    hits.lock().unwrap().push(label);
                    None
                }),
            );
        }
        new.ctx.emit_scoped("probe", json!({}));
        assert_eq!(hits.lock().unwrap().as_slice(), ["new"]);
        old.fiber.dispose();
        new.fiber.dispose();
    }

    #[test]
    fn subjectless_root_dispatch_is_unfiltered_and_bail_uses_first_answer() {
        let root = ScopeContext::root();
        let a = create_scope(&root, SessionId::from("a"));
        let hits = Arc::new(Mutex::new(Vec::new()));
        let hit = Arc::clone(&hits);
        let _registration = a.ctx.on(
            "probe",
            Arc::new(move |_| {
                hit.lock().unwrap().push("tagged");
                Some(json!("answer"))
            }),
        );
        root.emit("probe", json!({}));
        assert_eq!(hits.lock().unwrap().as_slice(), ["tagged"]);
        assert_eq!(a.ctx.bail_scoped("probe", json!({})), Some(json!("answer")));
    }
}
