//! Goal mutation verbs. Each call reads the current projected CAS ref at call time.

use std::rc::Rc;

use dsh_prelude::{
    futures::{FutureExt, future::LocalBoxFuture},
    serde_json::Value,
};

use super::GoalRef;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteError {
    pub code: String,
    pub message: String,
}

/// Settled outcome of one goal mutation. The strip renders only failures; the
/// success payload remains available verbatim for the Remote adapter.
#[derive(Clone, Debug, PartialEq)]
pub enum ActionOutcome {
    Success(Value),
    Failure(RemoteError),
}

impl ActionOutcome {
    pub fn no_current_goal() -> Self {
        Self::Failure(RemoteError {
            code: "no-current-goal".into(),
            message: "no current goal to mutate".into(),
        })
    }

    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Success(_))
    }

    /// Inline alert text used by GoalBar: `<message> (<code>)`.
    pub fn failure_text(&self) -> Option<String> {
        match self {
            Self::Success(_) => None,
            Self::Failure(error) => Some(format!("{} ({})", error.message, error.code)),
        }
    }
}

/// Session projection plus the currently mounted Goal Remote namespace.
pub trait GoalMutationHost {
    fn current_ref(&self) -> Option<GoalRef>;
    fn edit(&self, reference: GoalRef, objective: String)
    -> LocalBoxFuture<'static, ActionOutcome>;
    fn pause(&self, reference: GoalRef) -> LocalBoxFuture<'static, ActionOutcome>;
    fn resume(&self, reference: GoalRef) -> LocalBoxFuture<'static, ActionOutcome>;
    fn clear(&self, reference: GoalRef) -> LocalBoxFuture<'static, ActionOutcome>;
}

/// Injected mutation face. There is no staleness fence around `current_ref`:
/// the Remote compare-and-set operation is the guard, exactly as in the plugin.
#[derive(Clone)]
pub struct GoalActions {
    host: Rc<dyn GoalMutationHost>,
}

impl GoalActions {
    pub fn new(host: Rc<dyn GoalMutationHost>) -> Self {
        Self { host }
    }

    fn call(
        &self,
        verb: impl FnOnce(Rc<dyn GoalMutationHost>, GoalRef) -> LocalBoxFuture<'static, ActionOutcome>
        + 'static,
    ) -> LocalBoxFuture<'static, ActionOutcome> {
        let host = self.host.clone();
        async move {
            let Some(reference) = host.current_ref() else {
                return ActionOutcome::no_current_goal();
            };
            verb(host, reference).await
        }
        .boxed_local()
    }

    pub fn edit(&self, objective: impl Into<String>) -> LocalBoxFuture<'static, ActionOutcome> {
        let objective = objective.into();
        self.call(move |host, reference| host.edit(reference, objective))
    }

    pub fn pause(&self) -> LocalBoxFuture<'static, ActionOutcome> {
        self.call(|host, reference| host.pause(reference))
    }

    pub fn resume(&self) -> LocalBoxFuture<'static, ActionOutcome> {
        self.call(|host, reference| host.resume(reference))
    }

    pub fn clear(&self) -> LocalBoxFuture<'static, ActionOutcome> {
        self.call(|host, reference| host.clear(reference))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::futures::executor::LocalPool;
    use std::cell::RefCell;

    struct Host {
        reference: RefCell<Option<GoalRef>>,
        calls: RefCell<Vec<(String, GoalRef)>>,
    }

    impl Host {
        fn result() -> ActionOutcome {
            ActionOutcome::Success(Value::Null)
        }
    }

    impl GoalMutationHost for Host {
        fn current_ref(&self) -> Option<GoalRef> {
            self.reference.borrow().clone()
        }
        fn edit(&self, reference: GoalRef, _: String) -> LocalBoxFuture<'static, ActionOutcome> {
            self.calls.borrow_mut().push(("edit".into(), reference));
            async { Host::result() }.boxed_local()
        }
        fn pause(&self, reference: GoalRef) -> LocalBoxFuture<'static, ActionOutcome> {
            self.calls.borrow_mut().push(("pause".into(), reference));
            async { Host::result() }.boxed_local()
        }
        fn resume(&self, reference: GoalRef) -> LocalBoxFuture<'static, ActionOutcome> {
            self.calls.borrow_mut().push(("resume".into(), reference));
            async { Host::result() }.boxed_local()
        }
        fn clear(&self, reference: GoalRef) -> LocalBoxFuture<'static, ActionOutcome> {
            self.calls.borrow_mut().push(("clear".into(), reference));
            async { Host::result() }.boxed_local()
        }
    }

    #[test]
    fn verbs_read_the_current_cas_ref_at_call_time() {
        let mut pool = LocalPool::new();
        let host = Rc::new(Host {
            reference: RefCell::new(Some(GoalRef {
                id: "g-1".into(),
                revision: 5,
            })),
            calls: RefCell::new(vec![]),
        });
        let actions = GoalActions::new(host.clone());
        assert!(pool.run_until(actions.edit("next")).is_ok());
        assert_eq!(host.calls.borrow()[0].1.revision, 5);
        host.reference.borrow_mut().as_mut().unwrap().revision = 6;
        assert!(pool.run_until(actions.pause()).is_ok());
        assert_eq!(host.calls.borrow()[1].1.revision, 6);
    }

    #[test]
    fn missing_projection_short_circuits_without_touching_the_wire() {
        let mut pool = LocalPool::new();
        let host = Rc::new(Host {
            reference: RefCell::new(None),
            calls: RefCell::new(vec![]),
        });
        let actions = GoalActions::new(host.clone());
        let result = pool.run_until(actions.clear());
        assert_eq!(
            result.failure_text().as_deref(),
            Some("no current goal to mutate (no-current-goal)")
        );
        assert!(host.calls.borrow().is_empty());
    }
}
