//! Host-side live tool-result retention (`src/index.ts`).
//!
//! Values produced by tools are live-only: they are keyed first by call id,
//! rekeyed to the durable result event seq when that event commits, evicted by
//! count in insertion order, and disappear with the exact live session
//! instance. The Cordis/session registry is outside this migration unit, so
//! the registry edge is represented by explicit live-session handles; the
//! retention, notification, eviction, and watch behavior is implemented here.

use std::collections::{HashMap, VecDeque};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::task::{Context as TaskContext, Poll};

use dsh_prelude::futures::Stream;
use dsh_prelude::serde_json::Value as JsonValue;
use dsh_prelude::tokio::sync::mpsc;

use crate::units::u132a::{SessionToolResultRequest, SessionToolResultValue};

/// Count limit for each live Session's transient tool results.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SessionToolResultsConfig {
    /// Maximum retained results per Session, including values awaiting a
    /// result event. The TypeScript default is 1000 and the minimum is 1.
    pub max_results_per_session: usize,
}

impl Default for SessionToolResultsConfig {
    fn default() -> Self {
        Self {
            max_results_per_session: 1000,
        }
    }
}

/// Key used while a value is transient: tool call id first, durable result
/// event seq after the result event commits.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum LiveResultKey {
    Call(String),
    Seq(u64),
}

/// Exact live session instance identity. Reusing a session id after disposal
/// never revives values from the previous instance.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct LiveSessionHandle {
    id: String,
    instance: u64,
}

impl LiveSessionHandle {
    pub fn id(&self) -> &str {
        &self.id
    }
}

type ResultListener = Arc<dyn Fn(Option<u64>) + Send + Sync + 'static>;

#[derive(Default)]
struct LiveResults {
    values: HashMap<LiveResultKey, JsonValue>,
    insertion_order: VecDeque<LiveResultKey>,
    listeners: HashMap<u64, ResultListener>,
    next_listener: u64,
}

impl LiveResults {
    fn set(&mut self, key: LiveResultKey, value: JsonValue) {
        if !self.values.contains_key(&key) {
            self.insertion_order.push_back(key.clone());
        }
        self.values.insert(key, value);
    }

    fn remove(&mut self, key: &LiveResultKey) -> Option<JsonValue> {
        let removed = self.values.remove(key);
        if removed.is_some() {
            self.insertion_order.retain(|entry| entry != key);
        }
        removed
    }

    fn add_listener(&mut self, listener: ResultListener) -> u64 {
        self.next_listener += 1;
        let id = self.next_listener;
        self.listeners.insert(id, listener);
        id
    }
}

#[derive(Default)]
struct ResultsInner {
    /// session id -> exact live instance
    live_sessions: HashMap<String, u64>,
    /// exact live instance -> retained live values
    results: HashMap<u64, LiveResults>,
    disposed: bool,
}

/// Read-only live inspection service. It intentionally knows nothing about
/// durable Session history.
pub struct SessionToolResults {
    config: SessionToolResultsConfig,
    inner: RwLock<ResultsInner>,
    next_instance: AtomicU64,
}

impl SessionToolResults {
    pub fn new(config: SessionToolResultsConfig) -> Arc<Self> {
        let max_results_per_session = config.max_results_per_session.max(1);
        Arc::new(Self {
            config: SessionToolResultsConfig {
                max_results_per_session,
            },
            inner: RwLock::new(ResultsInner::default()),
            next_instance: AtomicU64::new(1),
        })
    }

    /// Adapter hook for the session registry: mark one exact instance live.
    pub fn register_session(&self, session_id: impl Into<String>) -> LiveSessionHandle {
        let id = session_id.into();
        let instance = self.next_instance.fetch_add(1, Ordering::SeqCst);
        self.inner
            .write()
            .expect("tool results poisoned")
            .live_sessions
            .insert(id.clone(), instance);
        LiveSessionHandle { id, instance }
    }

    fn live_instance(&self, session_id: &str) -> Option<u64> {
        self.inner
            .read()
            .expect("tool results poisoned")
            .live_sessions
            .get(session_id)
            .copied()
    }

    fn handle_is_live(&self, handle: &LiveSessionHandle) -> bool {
        self.live_instance(&handle.id) == Some(handle.instance)
    }

    /// Retain one successful tool value under its call id. Error results are
    /// durable in Session history and are never retained by this live service.
    pub fn record_tool_result(
        &self,
        session: &LiveSessionHandle,
        call_id: impl Into<String>,
        value: JsonValue,
        is_error: bool,
    ) -> bool {
        if is_error || !self.handle_is_live(session) {
            return false;
        }
        let mut evicted_seq = None;
        {
            let mut inner = self.inner.write().expect("tool results poisoned");
            if inner.disposed {
                return false;
            }
            let state = inner.results.entry(session.instance).or_default();
            state.set(LiveResultKey::Call(call_id.into()), value);
            if state.values.len() > self.config.max_results_per_session {
                if let Some(oldest) = state.insertion_order.pop_front() {
                    state.values.remove(&oldest);
                    if let LiveResultKey::Seq(seq) = oldest {
                        evicted_seq = Some(seq);
                    }
                }
            }
        }
        if let Some(seq) = evicted_seq {
            self.notify_instance(session.instance, Some(seq));
        }
        true
    }

    /// Rekey a retained transient value when its durable result event commits.
    pub fn apply_result_event(
        &self,
        session: &LiveSessionHandle,
        call_id: LiveResultKey,
        result_seq: u64,
    ) -> bool {
        if !self.handle_is_live(session) {
            return false;
        }
        let moved = {
            let mut inner = self.inner.write().expect("tool results poisoned");
            if inner.disposed {
                return false;
            }
            let Some(state) = inner.results.get_mut(&session.instance) else {
                return false;
            };
            let Some(value) = state.remove(&call_id) else {
                return false;
            };
            state.set(LiveResultKey::Seq(result_seq), value);
            true
        };
        if moved {
            self.notify_instance(session.instance, Some(result_seq));
        }
        moved
    }

    /// Dispose one exact live session instance and clear every retained value.
    pub fn dispose_session(&self, session: &LiveSessionHandle) -> bool {
        let listeners = {
            let mut inner = self.inner.write().expect("tool results poisoned");
            if inner.live_sessions.get(&session.id) != Some(&session.instance) {
                return false;
            }
            inner.live_sessions.remove(&session.id);
            inner
                .results
                .remove(&session.instance)
                .map(|mut state| {
                    state.values.clear();
                    state.listeners.values().cloned().collect::<Vec<_>>()
                })
                .unwrap_or_default()
        };
        for listener in listeners {
            listener(None);
        }
        true
    }

    /// Dispose the service lifetime: all values and followers are released.
    pub fn dispose(&self) {
        let listeners = {
            let mut inner = self.inner.write().expect("tool results poisoned");
            inner.disposed = true;
            inner.live_sessions.clear();
            let states = std::mem::take(&mut inner.results);
            states
                .into_values()
                .flat_map(|mut state| {
                    state.values.clear();
                    state.listeners.values().cloned().collect::<Vec<_>>()
                })
                .collect::<Vec<_>>()
        };
        for listener in listeners {
            listener(None);
        }
    }

    fn notify_instance(&self, instance: u64, seq: Option<u64>) {
        let listeners = self
            .inner
            .read()
            .expect("tool results poisoned")
            .results
            .get(&instance)
            .map(|state| state.listeners.values().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        for listener in listeners {
            listener(seq);
        }
    }

    fn current_value(&self, session_id: &str, seq: u64) -> SessionToolResultValue {
        let inner = self.inner.read().expect("tool results poisoned");
        let value = inner
            .live_sessions
            .get(session_id)
            .and_then(|instance| inner.results.get(instance))
            .and_then(|state| state.values.get(&LiveResultKey::Seq(seq)));
        match value {
            Some(value) => SessionToolResultValue::Available(value.clone()),
            None => SessionToolResultValue::Unavailable,
        }
    }

    /// Observe one committed result without loading a Session or reading its
    /// history. The first item is the current availability; subsequent items
    /// are produced only when the watched seq may have changed.
    pub fn watch(self: &Arc<Self>, request: SessionToolResultRequest) -> ToolResultWatch {
        let (sender, receiver) = mpsc::unbounded_channel();
        let watched_seq = request.seq;
        let registration = {
            let mut inner = self.inner.write().expect("tool results poisoned");
            inner
                .live_sessions
                .get(&request.session_id)
                .copied()
                .and_then(|instance| {
                    let state = inner.results.entry(instance).or_default();
                    let sender = sender.clone();
                    let listener: ResultListener = Arc::new(move |seq| {
                        if seq.is_none() || seq == Some(watched_seq) {
                            let _send_or_closed = sender.send(seq);
                        }
                    });
                    let listener_id = state.add_listener(listener);
                    Some((instance, listener_id))
                })
        };
        let keep_cold_open = registration.is_none().then_some(sender);
        ToolResultWatch {
            service: Arc::clone(self),
            session_id: request.session_id,
            seq: request.seq,
            registration,
            receiver,
            keep_cold_open,
            pending_initial: true,
            done: false,
        }
    }
}

/// Native AsyncIterable counterpart for one live-result watch.
pub struct ToolResultWatch {
    service: Arc<SessionToolResults>,
    session_id: String,
    seq: u64,
    registration: Option<(u64, u64)>,
    receiver: mpsc::UnboundedReceiver<Option<u64>>,
    /// A cold watch has no live listener to keep its channel open; retaining
    /// this sender reproduces the oracle's indefinitely pending watch rather
    /// than fabricating an end-of-stream.
    keep_cold_open: Option<mpsc::UnboundedSender<Option<u64>>>,
    pending_initial: bool,
    done: bool,
}

impl Stream for ToolResultWatch {
    type Item = SessionToolResultValue;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Option<Self::Item>> {
        if self.done {
            return Poll::Ready(None);
        }
        if self.pending_initial {
            self.pending_initial = false;
            return Poll::Ready(Some(self.service.current_value(&self.session_id, self.seq)));
        }
        loop {
            match self.receiver.poll_recv(cx) {
                Poll::Ready(Some(marker)) => {
                    if marker.is_none() || marker == Some(self.seq) {
                        return Poll::Ready(Some(
                            self.service.current_value(&self.session_id, self.seq),
                        ));
                    }
                }
                Poll::Ready(None) => {
                    self.done = true;
                    return Poll::Ready(None);
                }
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

impl Drop for ToolResultWatch {
    fn drop(&mut self) {
        if let Some((instance, listener)) = self.registration.take() {
            if let Some(state) = self
                .service
                .inner
                .write()
                .expect("tool results poisoned")
                .results
                .get_mut(&instance)
            {
                state.listeners.remove(&listener);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn values_rekey_and_dispose_with_the_exact_instance() {
        let service = SessionToolResults::new(SessionToolResultsConfig {
            max_results_per_session: 2,
        });
        let session = service.register_session("s");
        assert!(service.record_tool_result(&session, "call", json!(null), false));
        assert!(service.apply_result_event(&session, LiveResultKey::Call("call".into()), 7));
        match service.current_value("s", 7) {
            SessionToolResultValue::Available(value) => assert_eq!(value, json!(null)),
            SessionToolResultValue::Unavailable => panic!("result must be available"),
        }
        assert!(service.dispose_session(&session));
        assert!(matches!(
            service.current_value("s", 7),
            SessionToolResultValue::Unavailable
        ));
    }

    #[test]
    fn insertion_order_eviction_removes_the_oldest_value() {
        let service = SessionToolResults::new(SessionToolResultsConfig {
            max_results_per_session: 1,
        });
        let session = service.register_session("s");
        service.record_tool_result(&session, "a", json!(1), false);
        service.apply_result_event(&session, LiveResultKey::Call("a".into()), 1);
        service.record_tool_result(&session, "b", json!(2), false);
        assert!(matches!(
            service.current_value("s", 1),
            SessionToolResultValue::Unavailable
        ));
    }
}
