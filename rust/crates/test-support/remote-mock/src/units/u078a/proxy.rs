//! Lazy namespace access for native Remote mocks.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

/// Method-selection callback receiving `<namespace>/<method>`.
pub type RemoteProxyMethod<M> = Arc<dyn Fn(String) -> M + Send + Sync + 'static>;

/// Runtime shape of the TypeScript remote proxy at Rust's static boundary.
///
/// Namespace objects are created lazily and method selection is performed on
/// every method access, so a mode change can return that endpoint's other mock.
/// Accessed names remain enumerable for `RemoteMock::endpoints` parity.
pub struct CreatedRemoteProxy<M> {
    method: RemoteProxyMethod<M>,
    accessed: Mutex<HashMap<String, HashSet<String>>>,
}

impl<M> CreatedRemoteProxy<M> {
    /// Access one method, recording its namespace/method for enumeration.
    pub fn method(&self, namespace: &str, method: &str) -> M {
        self.accessed
            .lock()
            .expect("remote proxy access mutex poisoned")
            .entry(namespace.to_string())
            .or_default()
            .insert(method.to_string());
        (self.method)(format!("{namespace}/{method}"))
    }

    /// Access a lazy namespace facade.
    pub fn namespace<'a>(&'a self, namespace: &'a str) -> CreatedRemoteNamespace<'a, M> {
        CreatedRemoteNamespace {
            proxy: self,
            namespace,
        }
    }

    /// Accessed endpoint names, sorted like the source enumeration's use in `endpoints()`.
    pub fn endpoints(&self) -> Vec<String> {
        let accessed = self
            .accessed
            .lock()
            .expect("remote proxy access mutex poisoned");
        let mut endpoints = accessed
            .iter()
            .flat_map(|(namespace, methods)| {
                methods
                    .iter()
                    .map(move |method| format!("{namespace}/{method}"))
            })
            .collect::<Vec<_>>();
        endpoints.sort();
        endpoints
    }
}

/// Namespace facade returned by [`CreatedRemoteProxy::namespace`].
pub struct CreatedRemoteNamespace<'a, M> {
    proxy: &'a CreatedRemoteProxy<M>,
    namespace: &'a str,
}

impl<M> CreatedRemoteNamespace<'_, M> {
    pub fn method(&self, method: &str) -> M {
        self.proxy.method(self.namespace, method)
    }
}

/// Cache accessed namespaces and expose the current native mock for each method.
pub fn create_remote_proxy<M>(
    method: impl Fn(String) -> M + Send + Sync + 'static,
) -> CreatedRemoteProxy<M> {
    CreatedRemoteProxy {
        method: Arc::new(method),
        accessed: Mutex::new(HashMap::new()),
    }
}
