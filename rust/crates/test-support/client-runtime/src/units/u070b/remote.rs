//! Test-owned Remote face: subscriptions, explicit event driving, and reconnecting streams.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use dsh_api_gateway::units::u001::error::RemoteFailure;
use dsh_api_gateway::units::u001::remote_stream::{
    ConnectionGenerationFacade, RemoteStream, RemoteStreamOptions,
};
use dsh_api_gateway::units::u001::types::CancelToken;
use dsh_cordis::Context;
use dsh_prelude::async_trait;
use serde_json::Value;

use super::core::Subscription;

type EventListener = Arc<dyn Fn(Vec<Value>) + Send + Sync + 'static>;

/// Fixed Host facts mirrored from production `ctx.remote.$host`.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteHostFacts {
    pub home: Option<String>,
    pub is_loopback: bool,
}

impl Default for RemoteHostFacts {
    fn default() -> Self {
        Self {
            home: None,
            is_loopback: true,
        }
    }
}

struct AlwaysConnected;

#[async_trait]
impl ConnectionGenerationFacade for AlwaysConnected {
    fn connected(&self) -> bool {
        true
    }

    async fn wait_connected(&self, _signal: CancelToken) -> Result<(), RemoteFailure> {
        Ok(())
    }
}

struct Inner {
    subscriptions: Mutex<HashMap<String, HashMap<usize, EventListener>>>,
    next_listener: Mutex<usize>,
    namespaces: Mutex<HashMap<String, Arc<Value>>>,
}

/// Remote service test double for the forwarded-event path.
#[derive(Clone)]
pub struct TestRemote {
    inner: Arc<Inner>,
    /// Plain mutable-scriptable host facts. Mutation is synchronized through
    /// the object lock rather than being reactive, matching the oracle field.
    pub host: Arc<Mutex<RemoteHostFacts>>,
}

impl std::fmt::Debug for TestRemote {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output.debug_struct("TestRemote").finish_non_exhaustive()
    }
}

impl TestRemote {
    /// Construct the double. When a Cordis context is supplied, register it as
    /// `remote` plus one service per scripted namespace.
    pub fn new(
        ctx: Option<&Context>,
        namespaces: HashMap<String, Arc<Value>>,
    ) -> Result<Arc<Self>, String> {
        let remote = Arc::new(Self {
            inner: Arc::new(Inner {
                subscriptions: Mutex::new(HashMap::new()),
                next_listener: Mutex::new(0),
                namespaces: Mutex::new(HashMap::new()),
            }),
            host: Arc::new(Mutex::new(RemoteHostFacts::default())),
        });
        remote.validate_namespaces(namespaces.keys().map(String::as_str))?;
        if let Some(ctx) = ctx {
            ctx.provide_dynamic("remote", Arc::clone(&remote))
                .map_err(|error| error.to_string())?;
        }
        remote.provide_namespaces(ctx, namespaces)?;
        Ok(remote)
    }

    /// Names of members a scripted namespace must not shadow.
    fn reserved_names() -> &'static [&'static str] {
        &[
            "host",
            "$host",
            "emit",
            "$on",
            "$stream",
            "$mount",
            "provideNamespaces",
            "provide_namespaces",
            "subscriptions",
            "connection",
        ]
    }

    fn validate_namespaces<'a>(&self, names: impl Iterator<Item = &'a str>) -> Result<(), String> {
        for name in names {
            if Self::reserved_names().contains(&name) {
                return Err(format!(
                    "TestRemote: scripted namespace \"{name}\" would shadow the double's own member"
                ));
            }
        }
        Ok(())
    }

    /// Add scripted namespace faces and optionally provide `remote.<name>` services.
    pub fn provide_namespaces(
        &self,
        ctx: Option<&Context>,
        namespaces: HashMap<String, Arc<Value>>,
    ) -> Result<(), String> {
        self.validate_namespaces(namespaces.keys().map(String::as_str))?;
        for (name, face) in namespaces {
            self.inner
                .namespaces
                .lock()
                .expect("remote namespaces poisoned")
                .insert(name.clone(), Arc::clone(&face));
            if let Some(ctx) = ctx {
                ctx.provide_dynamic(format!("remote.{name}"), face)
                    .map_err(|error| error.to_string())?;
            }
        }
        Ok(())
    }

    /// Read one scripted namespace face.
    pub fn namespace(&self, name: &str) -> Option<Arc<Value>> {
        self.inner
            .namespaces
            .lock()
            .expect("remote namespaces poisoned")
            .get(name)
            .cloned()
    }

    /// Deliver one forwarded host event to its subscribers verbatim. A panicking
    /// listener intentionally propagates the panic in native tests, matching
    /// the double's documented lack of listener containment.
    pub fn emit(&self, event: &str, args: Vec<Value>) {
        let listeners = self
            .inner
            .subscriptions
            .lock()
            .expect("remote subscriptions poisoned")
            .get(event)
            .map(|listeners| listeners.values().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        for listener in listeners {
            listener(args.clone());
        }
    }

    /// Subscribe to one forwarded host event.
    pub fn on(&self, event: &str, listener: EventListener) -> Subscription {
        let id = {
            let mut next = self
                .inner
                .next_listener
                .lock()
                .expect("remote listener ids poisoned");
            let id = *next;
            *next += 1;
            self.inner
                .subscriptions
                .lock()
                .expect("remote subscriptions poisoned")
                .entry(event.to_string())
                .or_default()
                .insert(id, listener);
            id
        };
        let inner = Arc::downgrade(&self.inner);
        let event = event.to_string();
        Subscription::new(move || {
            if let Some(inner) = inner.upgrade()
                && let Ok(mut subscriptions) = inner.subscriptions.lock()
                && let Some(listeners) = subscriptions.get_mut(&event)
            {
                listeners.remove(&id);
            }
        })
    }

    /// TypeScript-compatible method spelling.
    pub fn dollar_on(&self, event: &str, listener: EventListener) -> Subscription {
        self.on(event, listener)
    }

    /// Open one production reconnecting `RemoteStream` over the double's
    /// always-available Host generation.
    pub fn stream<T>(&self, options: RemoteStreamOptions<T>) -> RemoteStream<T>
    where
        T: Send + 'static,
    {
        RemoteStream::new(Arc::new(AlwaysConnected), options)
    }

    /// Generated-namespace mount, unsupported by this double.
    pub async fn mount(&self) -> Result<Subscription, String> {
        Err("TestRemote: $mount needs the real Client Remote service".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Mutex as StdMutex;

    #[test]
    fn subscriptions_receive_verbatim_args_and_dispose() {
        let remote = TestRemote::new(None, HashMap::new()).unwrap();
        let calls = Arc::new(StdMutex::new(Vec::new()));
        let calls_listener = Arc::clone(&calls);
        let subscription = remote.on(
            "event",
            Arc::new(move |args| {
                calls_listener.lock().unwrap().push(args);
            }),
        );
        remote.emit("event", vec![json!(1), json!("x")]);
        assert_eq!(
            calls.lock().unwrap().as_slice(),
            &[vec![json!(1), json!("x")]]
        );
        drop(subscription);
        remote.emit("event", vec![json!(2)]);
        assert_eq!(calls.lock().unwrap().len(), 1);
    }

    #[test]
    fn reserved_namespace_fails_loud() {
        assert!(
            TestRemote::new(
                None,
                HashMap::from([("$mount".into(), Arc::new(json!({})))])
            )
            .unwrap_err()
            .contains("would shadow")
        );
    }
}
