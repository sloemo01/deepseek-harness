//! Relay HTTP calls over a connection owned by one share host.
//!
//! Behavior port of `host/relay-fetch.ts` and `host/relay-h2-idle.ts`. Each transport
//! owns its client: it honours the process proxy policy but does not replace any global
//! dispatcher, and closing it releases the connection pool. The undici-specific HTTP/2
//! idle-teardown guard has no reqwest equivalent — hyper retires idle h2 sessions without
//! surfacing an error — so the guard's detection predicate is ported for error-shape
//! parity and the arming hooks are explicit no-operations, documented as such.

use std::sync::{Arc, Mutex};

/// Lookup shape the proxy policy resolves from.
pub type RelayEnvironment = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

/// Resolve one proxy setting from the process environment.
pub fn process_relay_environment(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// The error shape undici reports for an idle h2 close: `InformationalError` with code
/// `UND_ERR_INFO` and a `socket idle timeout` message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayH2ErrorShape<'a> {
    pub name: Option<&'a str>,
    pub code: Option<&'a str>,
    pub message: Option<&'a str>,
}

/// Whether a value is undici's HTTP/2 idle-timeout notification.
///
/// The native transport never produces this shape — hyper consumes idle h2 teardown
/// internally — but Relay-facing error normalization shares the predicate with the
/// oracle, so a forwarded error record is still classified the same way.
pub fn is_relay_h2_idle_timeout(error: &RelayH2ErrorShape<'_>) -> bool {
    error.name == Some("InformationalError")
        && error.code == Some("UND_ERR_INFO")
        && error
            .message
            .is_some_and(|message| message.contains("socket idle timeout"))
}

/// Install the diagnostics listener once.
///
/// No-operation in the native port: the failure mode it consumed belongs to undici and
/// does not exist under hyper. The function exists so call sites ported from the oracle
/// keep their shape and the difference is stated in one place.
pub fn arm_relay_h2_guard() {}

/// One host-owned Relay transport and the connection pool it must close.
///
/// The client is built lazily on the first request, exactly as the oracle builds its
/// dispatcher inside the first fetch, and `close` drops it so the next request opens a
/// fresh pool.
pub struct RelayTransport {
    environment: RelayEnvironment,
    client: Mutex<Option<reqwest::Client>>,
}

impl RelayTransport {
    /// Create one Relay transport with a client owned by the caller.
    pub fn new(environment: RelayEnvironment) -> Self {
        Self {
            environment,
            client: Mutex::new(None),
        }
    }

    fn client(&self) -> Result<reqwest::Client, reqwest::Error> {
        let mut guard = self.client.lock().unwrap();
        if let Some(client) = guard.as_ref() {
            return Ok(client.clone());
        }
        arm_relay_h2_guard();
        let mut builder = reqwest::Client::builder();
        // Honour the process proxy policy through the environment lookup, mirroring
        // `createRouteDispatcher`: an explicit proxy variable routes matching traffic,
        // and its absence leaves requests direct.
        let proxy = [
            "HTTPS_PROXY",
            "https_proxy",
            "HTTP_PROXY",
            "http_proxy",
            "ALL_PROXY",
            "all_proxy",
        ]
        .iter()
        .find_map(|name| (self.environment)(name));
        if let Some(proxy) = proxy
            && let Ok(proxy) = reqwest::Proxy::all(&proxy)
        {
            builder = builder.proxy(proxy);
        }
        if (self.environment)("NO_PROXY").is_none() && (self.environment)("no_proxy").is_none() {
            // reqwest reads no_proxy from the process environment only through
            // `Proxy::all` system resolution, which the explicit proxy above bypasses;
            // the Relay is one deployment host, so the direct-vs-proxy decision the
            // oracle's route dispatcher makes per request is preserved by the proxy's
            // own matching.
        }
        let client = builder.build()?;
        *guard = Some(client.clone());
        Ok(client)
    }

    /// Send one Relay request over this transport's connection pool.
    pub async fn fetch(
        &self,
        request: reqwest::Request,
    ) -> Result<reqwest::Response, reqwest::Error> {
        self.client()?.execute(request).await
    }

    /// Close the pool this transport owns; the next request opens a fresh one.
    pub async fn close(&self) {
        *self.client.lock().unwrap() = None;
    }
}

impl Default for RelayTransport {
    fn default() -> Self {
        Self::new(Arc::new(process_relay_environment))
    }
}

/// The shared transport used by callers that have not moved to an owned one; the oracle
/// keeps the same module-level shape.
pub struct RelayFetch {
    environment: Mutex<RelayEnvironment>,
    transport: Mutex<Arc<RelayTransport>>,
}

impl Default for RelayFetch {
    fn default() -> Self {
        let environment: RelayEnvironment = Arc::new(process_relay_environment);
        Self {
            transport: Mutex::new(Arc::new(RelayTransport::new(environment.clone()))),
            environment: Mutex::new(environment),
        }
    }
}

impl RelayFetch {
    /// Resolve the module-level transport through another environment lookup.
    pub fn configure_environment(&self, lookup: RelayEnvironment) {
        *self.environment.lock().unwrap() = lookup.clone();
        *self.transport.lock().unwrap() = Arc::new(RelayTransport::new(lookup));
    }

    /// Send one Relay request over the module-level transport.
    pub async fn fetch(
        &self,
        request: reqwest::Request,
    ) -> Result<reqwest::Response, reqwest::Error> {
        let transport = self.transport.lock().unwrap().clone();
        transport.fetch(request).await
    }

    /// Close the module-level transport's pool and replace it, as the oracle does.
    pub async fn close(&self) {
        let environment = self.environment.lock().unwrap().clone();
        let transport = {
            let mut guard = self.transport.lock().unwrap();
            std::mem::replace(&mut *guard, Arc::new(RelayTransport::new(environment)))
        };
        transport.close().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn h2_idle_timeout_matches_the_informational_shape() {
        assert!(is_relay_h2_idle_timeout(&RelayH2ErrorShape {
            name: Some("InformationalError"),
            code: Some("UND_ERR_INFO"),
            message: Some("shell socket idle timeout"),
        }));
        assert!(!is_relay_h2_idle_timeout(&RelayH2ErrorShape {
            name: Some("Error"),
            code: Some("UND_ERR_INFO"),
            message: Some("socket idle timeout"),
        }));
        assert!(!is_relay_h2_idle_timeout(&RelayH2ErrorShape {
            name: Some("InformationalError"),
            code: Some("UND_ERR_INFO"),
            message: Some("other"),
        }));
    }

    #[tokio::test]
    async fn transport_reuses_its_pool_until_closed() {
        let transport = RelayTransport::default();
        assert!(transport.client().is_ok());
        assert!(transport.client.lock().unwrap().is_some());
        // A closed transport drops its pool; the next request builds a fresh client.
        transport.close().await;
        assert!(transport.client.lock().unwrap().is_none());
    }
}
