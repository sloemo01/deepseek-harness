//! Contained lifecycle notifications for subagents.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex};

use crate::units::u021d::types::{AgentRef, SubagentRunEndInfo, SubagentRunInfo};

/// Lifecycle edge published by the subagent seam.
#[derive(Clone, Debug)]
pub enum SubagentLifecycleEvent {
    Start(SubagentRunInfo, AgentRef),
    End(SubagentRunEndInfo, AgentRef),
    ProviderAdded(String),
    ProviderRemoved(String),
}

impl SubagentLifecycleEvent {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Start(..) => "subagent/start",
            Self::End(..) => "subagent/end",
            Self::ProviderAdded(_) => "subagent/provider-added",
            Self::ProviderRemoved(_) => "subagent/provider-removed",
        }
    }
}

pub type LifecycleListener = Arc<dyn Fn(&SubagentLifecycleEvent) + Send + Sync>;

/// Synchronous native dispatch hub. Scope filtering is performed by the service
/// integration before selecting listeners; this hub preserves the oracle's
/// per-listener containment contract.
#[derive(Default)]
pub struct LifecycleDispatcher {
    listeners: Mutex<Vec<(usize, LifecycleListener)>>,
    next_listener: Mutex<usize>,
}

impl LifecycleDispatcher {
    /// Subscribe and return the exact effect disposer.
    pub fn subscribe(self: &Arc<Self>, listener: LifecycleListener) -> impl FnOnce() + Send {
        let id = {
            let mut next = self
                .next_listener
                .lock()
                .expect("lifecycle id mutex poisoned");
            let id = *next;
            *next += 1;
            id
        };
        self.listeners
            .lock()
            .expect("lifecycle listener mutex poisoned")
            .push((id, listener));
        let dispatcher = self.clone();
        move || {
            dispatcher
                .listeners
                .lock()
                .expect("lifecycle listener mutex poisoned")
                .retain(|(registered, _)| *registered != id);
        }
    }

    pub fn listeners(&self) -> Vec<LifecycleListener> {
        self.listeners
            .lock()
            .expect("lifecycle listener mutex poisoned")
            .iter()
            .map(|(_, listener)| listener.clone())
            .collect()
    }
}

/// Contained lifecycle emitter. A throwing listener is logged and cannot starve
/// peers, mutate the run, or break teardown.
#[derive(Clone)]
pub struct LifecycleEmitter {
    dispatcher: Arc<LifecycleDispatcher>,
}

impl LifecycleEmitter {
    pub fn emit(&self, event: SubagentLifecycleEvent) {
        for listener in self.dispatcher.listeners() {
            if let Err(payload) = catch_unwind(AssertUnwindSafe(|| listener(&event))) {
                let rendered = payload
                    .downcast_ref::<&str>()
                    .map(|value| (*value).to_owned())
                    .or_else(|| payload.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "<unrenderable thrown value>".to_owned());
                dsh_prelude::tracing::warn!(
                    "subagent: {} listener threw: {}",
                    event.name(),
                    rendered
                );
            }
        }
    }
}

/// Build the contained lifecycle emitter this seam publishes every edge through.
pub fn create_lifecycle_emitter(dispatcher: Arc<LifecycleDispatcher>) -> LifecycleEmitter {
    LifecycleEmitter { dispatcher }
}

/// Terminal stop reason of one epoch-owned event suffix.
pub use crate::units::u021c::manager::epoch_stop_reason;

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::units::u021d::types::{SubagentStopReason, subagent_run_id};

    #[test]
    fn listener_panic_is_contained() {
        let dispatcher = Arc::new(LifecycleDispatcher::default());
        let hits = Arc::new(AtomicUsize::new(0));
        let hit = hits.clone();
        dispatcher.subscribe(Arc::new(move |_| panic!("bad listener")));
        dispatcher.subscribe(Arc::new(move |_| {
            hit.fetch_add(1, Ordering::SeqCst);
        }));
        let emitter = create_lifecycle_emitter(dispatcher);
        let root = AgentRef::root("root", "/tmp");
        emitter.emit(SubagentLifecycleEvent::Start(
            SubagentRunInfo {
                run_id: subagent_run_id("run"),
                provider: "test".into(),
                parent_session_id: "root".into(),
                id: "child".into(),
                local: true,
            },
            root,
        ));
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn stop_reason_constants_are_wire_exact() {
        assert_eq!(SubagentStopReason::max_tokens().as_str(), "max-tokens");
    }
}
