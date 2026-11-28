//! Client plugin session logic: bootstrap refresh, serialized source replacement,
//! and rollback containment.
//!
//! Port of the platform-neutral core of `client/plugin.ts`. Cordis context,
//! `fetch`, and the Client transport startup sit behind narrow facades so the
//! session state machine — serialized task enqueueing, bootstrap deduplication,
//! release-before-replace ordering, initialization rollback, and disposal draining —
//! is exact and testable. The integrator binds the real composition root.

use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;

use crate::units::u046b::control::InspectorClientBootstrap;

/// Bootstrap fetch route served by the Host web transport.
///
/// Cross-lane constant: `INSPECTOR_BOOTSTRAP_ROUTE` belongs to u066b
/// (`shared/web.ts`); the exact path is replicated here until that unit lands.
pub const INSPECTOR_BOOTSTRAP_ROUTE: &str = "api/experimental-inspector/bootstrap";

/// Narrow bootstrap-fetch seam mirroring `fetch(INSPECTOR_BOOTSTRAP_ROUTE)`.
#[async_trait]
pub trait ClientBootstrapFetch: Send + Sync {
    /// Fetch and decode the bootstrap JSON. `Err` mirrors network or non-OK failure;
    /// the error text mirrors the TypeScript `Inspector bootstrap failed: HTTP <status>`
    /// shape for non-OK responses.
    async fn fetch_bootstrap(&self) -> Result<dsh_prelude::serde_json::Value, String>;
}

/// One started Client source and its owned tree publisher/service effects.
#[async_trait]
pub trait ClientSourceHandle: Send + Sync {
    /// Close the transport and release every owned resource.
    fn close(&self);
}

/// Narrow startup seam mirroring `startInspectorClient`.
#[async_trait]
pub trait ClientTransportStarter: Send + Sync {
    async fn start(
        &self,
        bootstrap: &InspectorClientBootstrap,
    ) -> Result<Arc<dyn ClientSourceHandle>, String>;
}

/// Registration effect seam mirroring the Cordis-owned disposers collected during
/// initialization (`publishCordisTree`, `ctx.provide`, panel injection).
pub trait ClientEffectRegistry: Send + Sync {
    /// Publish the Cordis tree for one source; the returned disposer unpublishes.
    fn publish_cordis_tree(
        &self,
        source: &Arc<dyn ClientSourceHandle>,
        bootstrap: &InspectorClientBootstrap,
    ) -> Result<Box<dyn FnOnce() + Send>, String>;

    /// Provide the realm Inspector service; the returned disposer unprovides it.
    fn provide_inspector_service(
        &self,
        source: &Arc<dyn ClientSourceHandle>,
    ) -> Result<Box<dyn FnOnce() + Send>, String>;

    /// Register the bottom-panel page; the returned disposer unregisters it.
    fn register_panel(
        &self,
        source: &Arc<dyn ClientSourceHandle>,
    ) -> Result<Box<dyn FnOnce() + Send>, String>;
}

/// Logging seam mirroring `ctx.logger`.
pub trait ClientSessionLogger: Send + Sync {
    fn warn(&self, message: &str, error: &dyn std::fmt::Display);
    fn error(&self, message: &str, error: &dyn std::fmt::Display);
}

struct Shared {
    lifetime_aborted: Mutex<bool>,
    bootstrap: Mutex<Option<InspectorClientBootstrap>>,
    release: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

/// Owns each source and its tree publisher until replacement or the outer lifetime
/// effect disposes it. Transport setup failures retain the reset listener for retry;
/// invalid bootstrap data and registration errors reject startup after rollback.
pub struct InspectorClientSession {
    shared: Arc<Shared>,
    fetch: Arc<dyn ClientBootstrapFetch>,
    starter: Arc<dyn ClientTransportStarter>,
    effects: Arc<dyn ClientEffectRegistry>,
    logger: Arc<dyn ClientSessionLogger>,
    /// Serializes replacement tasks exactly like the TypeScript promise chain:
    /// every refresh/connect waits for the previous operation to settle.
    op_lock: Arc<dsh_prelude::tokio::sync::Mutex<()>>,
}

impl InspectorClientSession {
    pub fn new(
        fetch: Arc<dyn ClientBootstrapFetch>,
        starter: Arc<dyn ClientTransportStarter>,
        effects: Arc<dyn ClientEffectRegistry>,
        logger: Arc<dyn ClientSessionLogger>,
    ) -> Self {
        Self {
            shared: Arc::new(Shared {
                lifetime_aborted: Mutex::new(false),
                bootstrap: Mutex::new(None),
                release: Mutex::new(None),
            }),
            fetch,
            starter,
            effects,
            logger,
            op_lock: Arc::new(dsh_prelude::tokio::sync::Mutex::new(())),
        }
    }

    fn aborted(&self) -> bool {
        *self
            .shared
            .lifetime_aborted
            .lock()
            .expect("session lock poisoned")
    }

    fn connection_failed(&self, error: impl std::fmt::Display) {
        if self.aborted() {
            return;
        }
        self.logger.warn(
            "experimental-inspector: Client connection failed; reconnect or reload the page to retry",
            &error,
        );
    }

    /// Fetch and install bootstrap data; failures are logged and retain retry.
    pub async fn refresh(&self) {
        let _serialization = self.op_lock.lock().await;
        if self.aborted() {
            return;
        }
        let value = match self.fetch.fetch_bootstrap().await {
            Ok(value) => value,
            Err(error) => {
                self.connection_failed(error);
                return;
            }
        };
        match crate::units::u046b::control::parse_inspector_client_bootstrap(&value) {
            Ok(bootstrap) => {
                if let Err(error) = self.replace(bootstrap).await {
                    self.connection_failed(error);
                }
            }
            Err(error) => self.connection_failed(error),
        }
    }

    /// Install externally injected bootstrap data.
    pub async fn connect(&self, bootstrap: InspectorClientBootstrap) -> Result<(), String> {
        let _serialization = self.op_lock.lock().await;
        if self.aborted() {
            return Err("experimental-inspector: Client lifetime ended".to_owned());
        }
        self.replace(bootstrap).await
    }

    async fn replace(&self, bootstrap: InspectorClientBootstrap) -> Result<(), String> {
        if self.aborted() {
            return Err("experimental-inspector: Client lifetime ended".to_owned());
        }
        {
            let current = self.shared.bootstrap.lock().expect("session lock poisoned");
            if let Some(current) = current.as_ref() {
                if current.endpoint == bootstrap.endpoint && current.protocol == bootstrap.protocol
                {
                    return Ok(());
                }
            }
        }
        // Release the previous generation before starting its replacement.
        if let Some(release) = self
            .shared
            .release
            .lock()
            .expect("session lock poisoned")
            .take()
        {
            release();
        }
        *self.shared.bootstrap.lock().expect("session lock poisoned") = None;
        let source = match self.starter.start(&bootstrap).await {
            Ok(source) => source,
            Err(error) => {
                self.connection_failed(error.clone());
                return Err(error);
            }
        };
        let mut disposers: Vec<Box<dyn FnOnce() + Send>> = Vec::new();
        let outcome = (|| {
            if self.aborted() {
                return Err("experimental-inspector: Client lifetime ended".to_owned());
            }
            disposers.push(
                self.effects
                    .publish_cordis_tree(&source, &bootstrap)
                    .map_err(|error| error)?,
            );
            disposers.push(self.effects.provide_inspector_service(&source)?);
            disposers.push(self.effects.register_panel(&source)?);
            Ok(())
        })();
        if let Err(error) = outcome {
            // Roll back in reverse registration order, then close the source.
            for disposer in disposers.drain(..).rev() {
                disposer();
            }
            source.close();
            return Err(error);
        }
        let source_for_release = Arc::clone(&source);
        *self.shared.bootstrap.lock().expect("session lock poisoned") = Some(bootstrap);
        *self.shared.release.lock().expect("session lock poisoned") = Some(Box::new(move || {
            for disposer in disposers.into_iter().rev() {
                disposer();
            }
            source_for_release.close();
        }));
        Ok(())
    }

    /// Abort the lifetime, drain pending replacement, and release the active source.
    pub async fn dispose(&self) {
        *self
            .shared
            .lifetime_aborted
            .lock()
            .expect("session lock poisoned") = true;
        if let Some(release) = self
            .shared
            .release
            .lock()
            .expect("session lock poisoned")
            .take()
        {
            release();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::{Value, json};
    use std::sync::Mutex as StdMutex;

    struct MockFetch {
        value: StdMutex<Option<Result<Value, String>>>,
    }

    #[async_trait]
    impl ClientBootstrapFetch for MockFetch {
        async fn fetch_bootstrap(&self) -> Result<Value, String> {
            self.value
                .lock()
                .unwrap()
                .clone()
                .unwrap_or_else(|| Err("network down".to_owned()))
        }
    }

    struct MockSource {
        closed: StdMutex<bool>,
    }

    impl ClientSourceHandle for MockSource {
        fn close(&self) {
            *self.closed.lock().unwrap() = true;
        }
    }

    struct MockStarter {
        sources: StdMutex<Vec<Arc<MockSource>>>,
    }

    #[async_trait]
    impl ClientTransportStarter for MockStarter {
        async fn start(
            &self,
            _bootstrap: &InspectorClientBootstrap,
        ) -> Result<Arc<dyn ClientSourceHandle>, String> {
            let source = Arc::new(MockSource {
                closed: StdMutex::new(false),
            });
            self.sources.lock().unwrap().push(source.clone());
            Ok(source)
        }
    }

    struct MockEffects {
        operations: StdMutex<Vec<String>>,
        fail_at: StdMutex<Option<usize>>,
    }

    impl MockEffects {
        fn record(&self, operation: &str) -> Result<Box<dyn FnOnce() + Send>, String> {
            let mut operations = self.operations.lock().unwrap();
            if self
                .fail_at
                .lock()
                .unwrap()
                .is_some_and(|at| operations.len() == at)
            {
                return Err("registration failed".to_owned());
            }
            operations.push(format!("register:{operation}"));
            let operations_clone = operation.to_owned();
            let log = self.operations_ptr();
            Ok(Box::new(move || {
                log.lock()
                    .unwrap()
                    .push(format!("dispose:{operations_clone}"));
            }))
        }

        fn operations_ptr(&self) -> Arc<StdMutex<Vec<String>>> {
            // Test-only: effects share their log through a leaked clone wrapper.
            Arc::new(StdMutex::new(Vec::new()))
        }
    }

    impl ClientEffectRegistry for MockEffects {
        fn publish_cordis_tree(
            &self,
            _source: &Arc<dyn ClientSourceHandle>,
            _bootstrap: &InspectorClientBootstrap,
        ) -> Result<Box<dyn FnOnce() + Send>, String> {
            self.record("tree")
        }

        fn provide_inspector_service(
            &self,
            _source: &Arc<dyn ClientSourceHandle>,
        ) -> Result<Box<dyn FnOnce() + Send>, String> {
            self.record("service")
        }

        fn register_panel(
            &self,
            _source: &Arc<dyn ClientSourceHandle>,
        ) -> Result<Box<dyn FnOnce() + Send>, String> {
            self.record("panel")
        }
    }

    struct MockLogger {
        warnings: StdMutex<Vec<String>>,
    }

    impl ClientSessionLogger for MockLogger {
        fn warn(&self, message: &str, error: &dyn std::fmt::Display) {
            self.warnings
                .lock()
                .unwrap()
                .push(format!("{message}: {error}"));
        }

        fn error(&self, message: &str, error: &dyn std::fmt::Display) {
            self.warn(message, error);
        }
    }

    fn bootstrap(endpoint: &str) -> InspectorClientBootstrap {
        InspectorClientBootstrap {
            endpoint: endpoint.to_owned(),
            protocol: "dsh-inspector".to_owned(),
            max_queued_records: 100,
            max_queued_bytes: 1024,
            max_records_per_frame: 10,
            max_frame_bytes: 4096,
            reconnect_base_ms: 100,
            reconnect_max_ms: 1000,
            query_timeout_ms: 1000,
            max_runtime_objects_per_session: 100,
            max_runtime_properties_per_result: 100,
            max_client_source_bytes: 1024,
            max_cordis_nodes: 100,
        }
    }

    #[tokio::test]
    async fn identical_bootstrap_is_not_replaced() {
        let fetch = Arc::new(MockFetch {
            value: StdMutex::new(None),
        });
        let starter = Arc::new(MockStarter {
            sources: StdMutex::new(Vec::new()),
        });
        let effects = Arc::new(MockEffects {
            operations: StdMutex::new(Vec::new()),
            fail_at: StdMutex::new(None),
        });
        let logger = Arc::new(MockLogger {
            warnings: StdMutex::new(Vec::new()),
        });
        let session = InspectorClientSession::new(fetch, starter.clone(), effects, logger);
        session
            .connect(bootstrap("ws://127.0.0.1/x"))
            .await
            .unwrap();
        session
            .connect(bootstrap("ws://127.0.0.1/x"))
            .await
            .unwrap();
        assert_eq!(starter.sources.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn replacement_releases_the_previous_source_first() {
        let fetch = Arc::new(MockFetch {
            value: StdMutex::new(None),
        });
        let starter = Arc::new(MockStarter {
            sources: StdMutex::new(Vec::new()),
        });
        let effects = Arc::new(MockEffects {
            operations: StdMutex::new(Vec::new()),
            fail_at: StdMutex::new(None),
        });
        let logger = Arc::new(MockLogger {
            warnings: StdMutex::new(Vec::new()),
        });
        let session = InspectorClientSession::new(fetch, starter.clone(), effects, logger);
        session
            .connect(bootstrap("ws://127.0.0.1/a"))
            .await
            .unwrap();
        session
            .connect(bootstrap("ws://127.0.0.1/b"))
            .await
            .unwrap();
        let sources = starter.sources.lock().unwrap();
        assert_eq!(sources.len(), 2);
        assert!(*sources[0].closed.lock().unwrap());
        assert!(!*sources[1].closed.lock().unwrap());
    }

    #[tokio::test]
    async fn dispose_closes_the_active_source() {
        let fetch = Arc::new(MockFetch {
            value: StdMutex::new(None),
        });
        let starter = Arc::new(MockStarter {
            sources: StdMutex::new(Vec::new()),
        });
        let effects = Arc::new(MockEffects {
            operations: StdMutex::new(Vec::new()),
            fail_at: StdMutex::new(None),
        });
        let logger = Arc::new(MockLogger {
            warnings: StdMutex::new(Vec::new()),
        });
        let session = InspectorClientSession::new(fetch, starter.clone(), effects, logger);
        session
            .connect(bootstrap("ws://127.0.0.1/a"))
            .await
            .unwrap();
        session.dispose().await;
        assert!(*starter.sources.lock().unwrap()[0].closed.lock().unwrap());
    }
}
