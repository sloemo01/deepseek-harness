//! Per-DevTools-connection bridge to the Host main thread's real V8 inspector target.
//!
//! `node:inspector` itself is a cross-lane/native-runtime integration point. This unit
//! implements the exact lazy-connect, failure-stickiness, context-name rewrite,
//! subscription fanout, and serialized notification-projection semantics around a narrow
//! native-session facade.

use dsh_prelude::serde_json::{Map, Value};
use std::collections::HashMap;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::Pin;
use std::sync::{Arc, Mutex, Weak};

use crate::units::u047b::realm::{BackendDisposer, NativeProtocolNotification};

/// Notification emitted by the native inspector session.
pub type HostInspectorNotification = NativeProtocolNotification;

type BoxedHostFuture<T> = Pin<Box<dyn Future<Output = Result<T, String>> + Send>>;

/// Narrow native `node:inspector` session seam. Implementations must preserve Node's
/// request callback and notification ordering at their own boundary.
pub trait NativeInspectorSession: Send + Sync {
    fn connect_to_main_thread(&self) -> Result<(), String>;
    fn disconnect(&self) -> Result<(), String>;
    fn post(
        &self,
        method: &str,
        params: Option<Map<String, Value>>,
    ) -> BoxedHostFuture<Map<String, Value>>;
    fn set_notification_listener(
        &self,
        listener: Box<dyn Fn(HostInspectorNotification) + Send + Sync>,
    ) -> BackendDisposer;
}

struct ListenerTable<Event> {
    next: u64,
    order: Vec<u64>,
    listeners: HashMap<u64, Arc<dyn Fn(Event) + Send + Sync>>,
}

impl<Event> Default for ListenerTable<Event> {
    fn default() -> Self {
        Self {
            next: 1,
            order: Vec::new(),
            listeners: HashMap::new(),
        }
    }
}

impl<Event> ListenerTable<Event> {
    fn subscribe(&mut self, listener: Arc<dyn Fn(Event) + Send + Sync>) -> u64 {
        let id = self.next;
        self.next += 1;
        self.order.push(id);
        self.listeners.insert(id, listener);
        id
    }

    fn snapshot(&self) -> Vec<Arc<dyn Fn(Event) + Send + Sync>> {
        self.order
            .iter()
            .filter_map(|id| self.listeners.get(id).cloned())
            .collect()
    }
}

/// Connection-local carrier for requests and notifications from the Host V8 inspector.
pub struct HostInspectorSession {
    session: Arc<dyn NativeInspectorSession>,
    context_name: String,
    listeners: Arc<Mutex<ListenerTable<HostInspectorNotification>>>,
    connected: Mutex<bool>,
    failure: Mutex<Option<String>>,
    native_subscription: Mutex<Option<BackendDisposer>>,
}

impl HostInspectorSession {
    pub fn new(
        context_name: impl Into<String>,
        session: Arc<dyn NativeInspectorSession>,
    ) -> Arc<Self> {
        let host = Arc::new(Self {
            session,
            context_name: context_name.into(),
            listeners: Arc::new(Mutex::new(ListenerTable::default())),
            connected: Mutex::new(false),
            failure: Mutex::new(None),
            native_subscription: Mutex::new(None),
        });
        let weak: Weak<Self> = Arc::downgrade(&host);
        let subscription = host
            .session
            .set_notification_listener(Box::new(move |message| {
                let Some(host) = weak.upgrade() else {
                    return;
                };
                let rewritten = host.rewrite_context_name(&message);
                for listener in host
                    .listeners
                    .lock()
                    .expect("host notification listeners poisoned")
                    .snapshot()
                {
                    let rewritten = rewritten.clone();
                    let _ = catch_unwind(AssertUnwindSafe(|| listener(rewritten)));
                }
            }));
        *host
            .native_subscription
            .lock()
            .expect("host native subscription slot poisoned") = Some(subscription);
        host
    }

    /// Subscribe to native inspector notifications.
    pub fn subscribe(
        &self,
        listener: Arc<dyn Fn(HostInspectorNotification) + Send + Sync>,
    ) -> BackendDisposer {
        let id = self
            .listeners
            .lock()
            .expect("host notification listeners poisoned")
            .subscribe(listener);
        let listeners = self.listeners.clone();
        Box::new(move || {
            let mut table = listeners
                .lock()
                .expect("host notification listeners poisoned");
            table.listeners.remove(&id);
            table.order.retain(|candidate| *candidate != id);
        })
    }

    /// Execute one Host V8 request for a Worker-owned composite Runtime operation.
    pub async fn request(
        &self,
        method: &str,
        params: Map<String, Value>,
    ) -> Result<Map<String, Value>, String> {
        if let Some(failure) = self.connect() {
            return Err(failure);
        }
        self.session.post(method, Some(params)).await
    }

    /// Disconnect this DevTools client's V8 session.
    pub fn close(&self) {
        self.listeners
            .lock()
            .expect("host notification listeners poisoned")
            .listeners
            .clear();
        self.listeners
            .lock()
            .expect("host notification listeners poisoned")
            .order
            .clear();
        if let Some(dispose) = self
            .native_subscription
            .lock()
            .expect("host native subscription slot poisoned")
            .take()
        {
            dispose();
        }
        if !*self.connected.lock().expect("host connect state poisoned")
            || self
                .failure
                .lock()
                .expect("host failure state poisoned")
                .is_some()
        {
            return;
        }
        *self.connected.lock().expect("host connect state poisoned") = false;
        let _ = self.session.disconnect();
    }

    fn connect(&self) -> Option<String> {
        if *self.connected.lock().expect("host connect state poisoned") {
            return self
                .failure
                .lock()
                .expect("host failure state poisoned")
                .clone();
        }
        *self.connected.lock().expect("host connect state poisoned") = true;
        if let Err(error) = self.session.connect_to_main_thread() {
            let failure = format!("Host V8 inspector is unavailable: {error}");
            *self.failure.lock().expect("host failure state poisoned") = Some(failure.clone());
            return Some(failure);
        }
        None
    }

    /// Rewrite the default Host execution context's display name without exposing other
    /// frames to the Worker-owned product context name.
    pub fn rewrite_context_name(
        &self,
        message: &HostInspectorNotification,
    ) -> HostInspectorNotification {
        if message.method != "Runtime.executionContextCreated" {
            return message.clone();
        }
        let Some(params) = &message.params else {
            return message.clone();
        };
        let Some(context) = params.get("context").and_then(Value::as_object) else {
            return message.clone();
        };
        let is_default = context
            .get("auxData")
            .and_then(Value::as_object)
            .and_then(|aux| aux.get("isDefault"))
            .and_then(Value::as_bool)
            == Some(true);
        if !is_default {
            return message.clone();
        }
        let mut rewritten_context = context.clone();
        rewritten_context.insert("name".to_owned(), Value::String(self.context_name.clone()));
        let mut rewritten_params = params.clone();
        rewritten_params.insert("context".to_owned(), Value::Object(rewritten_context));
        HostInspectorNotification {
            method: message.method.clone(),
            params: Some(rewritten_params),
        }
    }
}

pub type NotificationProjection<Event> = Arc<
    dyn Fn(HostInspectorNotification) -> Pin<Box<dyn Future<Output = Option<Event>> + Send>>
        + Send
        + Sync,
>;

/// Serializes accepted native notifications and isolates sibling consumers.
pub struct HostNotificationChannel<Event: Send + 'static> {
    listeners: Arc<Mutex<ListenerTable<Arc<Event>>>>,
    unsubscribe: Mutex<Option<BackendDisposer>>,
    worker: Mutex<Option<dsh_prelude::tokio::task::JoinHandle<()>>>,
}

impl<Event: Send + 'static> HostNotificationChannel<Event> {
    pub fn new(
        target: Arc<HostInspectorSession>,
        accepts: impl Fn(&HostInspectorNotification) -> bool + Send + Sync + 'static,
        project: NotificationProjection<Event>,
    ) -> Arc<Self> {
        let (sender, mut receiver) = dsh_prelude::tokio::sync::mpsc::unbounded_channel();
        let listeners = Arc::new(Mutex::new(ListenerTable::default()));
        let channel = Arc::new(Self {
            listeners,
            unsubscribe: Mutex::new(None),
            worker: Mutex::new(None),
        });
        let worker_listeners = channel.listeners.clone();
        let worker = dsh_prelude::tokio::spawn(async move {
            while let Some(message) = receiver.recv().await {
                use dsh_prelude::futures::FutureExt;
                let projected = AssertUnwindSafe(project(message)).catch_unwind().await;
                let Ok(Some(event)) = projected else {
                    // Malformed optional native notifications do not interrupt request handling.
                    continue;
                };
                let event = Arc::new(event);
                for listener in worker_listeners
                    .lock()
                    .expect("projected notification listeners poisoned")
                    .snapshot()
                {
                    let event = event.clone();
                    let _ = catch_unwind(AssertUnwindSafe(|| listener(event)));
                }
            }
        });
        let accepts = Arc::new(accepts);
        let sender_clone = sender.clone();
        let unsubscribe = target.subscribe(Arc::new(move |message| {
            if accepts(&message) {
                let _ = sender_clone.send(message);
            }
        }));
        *channel
            .worker
            .lock()
            .expect("notification worker slot poisoned") = Some(worker);
        *channel
            .unsubscribe
            .lock()
            .expect("notification unsubscribe slot poisoned") = Some(unsubscribe);
        channel
    }

    /// Subscribe to projected native notifications.
    pub fn subscribe(&self, listener: Arc<dyn Fn(Arc<Event>) + Send + Sync>) -> BackendDisposer {
        let id = self
            .listeners
            .lock()
            .expect("projected notification listeners poisoned")
            .subscribe(listener);
        let listeners = self.listeners.clone();
        Box::new(move || {
            let mut table = listeners
                .lock()
                .expect("projected notification listeners poisoned");
            table.listeners.remove(&id);
            table.order.retain(|candidate| *candidate != id);
        })
    }

    /// Release the native notification subscription and all consumers.
    pub fn close(&self) {
        if let Some(unsubscribe) = self
            .unsubscribe
            .lock()
            .expect("notification unsubscribe slot poisoned")
            .take()
        {
            unsubscribe();
        }
        self.listeners
            .lock()
            .expect("projected notification listeners poisoned")
            .listeners
            .clear();
        // Dropping the join handle detaches the worker. The channel can still drain
        // already-accepted projections before its sender disappears, matching the
        // TypeScript promise chain, while no new listener observes them after close.
        let _detached_worker = self
            .worker
            .lock()
            .expect("notification worker slot poisoned")
            .take();
    }
}

/// Render an unknown native error with JavaScript `Error.message`/`String` semantics.
pub fn render_error(error: &(dyn std::error::Error + 'static)) -> String {
    error.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    struct NoNative;

    impl NativeInspectorSession for NoNative {
        fn connect_to_main_thread(&self) -> Result<(), String> {
            Err("closed".to_owned())
        }

        fn disconnect(&self) -> Result<(), String> {
            Ok(())
        }

        fn post(
            &self,
            _method: &str,
            _params: Option<Map<String, Value>>,
        ) -> BoxedHostFuture<Map<String, Value>> {
            Box::pin(async { Ok(Map::new()) })
        }

        fn set_notification_listener(
            &self,
            _listener: Box<dyn Fn(HostInspectorNotification) + Send + Sync>,
        ) -> BackendDisposer {
            Box::new(|| {})
        }
    }

    #[test]
    fn rewrites_only_default_context_names() {
        let host = HostInspectorSession::new("Host", Arc::new(NoNative));
        let message = HostInspectorNotification {
            method: "Runtime.executionContextCreated".to_owned(),
            params: Some(
                json!({"context": {"id": 1, "name": "", "auxData": {"isDefault": true}}})
                    .as_object()
                    .expect("object")
                    .clone(),
            ),
        };
        let rewritten = host.rewrite_context_name(&message);
        assert_eq!(
            rewritten
                .params
                .as_ref()
                .and_then(|params| params.get("context"))
                .and_then(|context| context.get("name")),
            Some(&Value::String("Host".to_owned()))
        );
    }

    #[dsh_prelude::tokio::test]
    async fn lazy_connection_failure_is_sticky() {
        let host = HostInspectorSession::new("Host", Arc::new(NoNative));
        assert_eq!(
            host.request("Runtime.enable", Map::new())
                .await
                .expect_err("unavailable"),
            "Host V8 inspector is unavailable: closed"
        );
    }
}
