//! Embeddable Rust Host and its launch lifecycle.
//!
//! The `server` feature carries the HTTP Host. The lifecycle modules are
//! server-independent so the desktop shell can supervise a Host child without
//! linking the server implementation.

pub mod authentication;
pub mod control;
pub mod desktop_runtime;
pub mod flow;
pub mod instance;
pub mod lifecycle;
pub mod shutdown;
pub mod supervisor;

#[cfg(feature = "server")]
pub mod rpc;

pub use lifecycle::{Generation, Lifecycle, NeverReady, Phase};

#[cfg(feature = "server")]
pub use server::*;

#[cfg(feature = "server")]
mod server {
    use crate::{lifecycle::Lifecycle, rpc};
    use axum::{Json, Router, extract::State, routing::get};
    use dsh_prelude::serde_json::{Value, json};
    use std::{future::Future, io, net::SocketAddr, sync::Arc};

    #[derive(Debug, Clone)]
    pub struct HostOptions {
        pub bind: SocketAddr,
    }

    impl Default for HostOptions {
        fn default() -> Self {
            // packages/bundle/web-app/cordis.patch.yml
            Self {
                bind: SocketAddr::from(([127, 0, 0, 1], 3080)),
            }
        }
    }

    impl HostOptions {
        /// Owned ephemeral loopback listener used by the desktop Host child.
        /// See `apps/desktop-host/src/index.ts`.
        pub fn desktop() -> Self {
            Self {
                bind: SocketAddr::from(([127, 0, 0, 1], 0)),
            }
        }
    }

    struct BoundHost<'a>(&'a Lifecycle);

    impl Drop for BoundHost<'_> {
        fn drop(&mut self) {
            self.0.mark_stopped();
        }
    }

    pub struct HostState {
        pub(crate) remote: rpc::RpcRouter,
        pub(crate) lifecycle: Lifecycle,
    }

    impl HostState {
        pub fn new(remote: rpc::RpcRouter) -> Self {
            Self {
                remote,
                lifecycle: Lifecycle::default(),
            }
        }

        pub fn lifecycle(&self) -> &Lifecycle {
            &self.lifecycle
        }

        pub fn is_ready(&self) -> bool {
            self.lifecycle.is_ready()
        }

        /// The RPC admission policy, so a launcher can verify its own credential
        /// is accepted before announcing readiness.
        pub fn admission(&self) -> Option<&Arc<dyn rpc::Admission>> {
            self.remote.admission()
        }
    }

    impl Default for HostState {
        fn default() -> Self {
            Self::new(rpc::RpcRouter::default())
        }
    }

    pub fn router(state: Arc<HostState>) -> Router {
        Router::new()
            .route("/health", get(health))
            .route("/api/remote.mux", get(rpc::handle_remote_mux))
            .route("/api/{*endpoint}", axum::routing::any(rpc::handle))
            .with_state(state)
    }

    async fn health(State(state): State<Arc<HostState>>) -> Json<Value> {
        Json(json!({ "ok": true, "booted": state.is_ready() }))
    }

    pub async fn serve(options: HostOptions, state: Arc<HostState>) -> io::Result<()> {
        serve_until(options, state, std::future::pending()).await
    }

    /// Publish readiness only after binding; stop new RPCs and notify in-flight
    /// handlers before waiting for HTTP drain. See `apps/cli/src/profile-boot.ts`.
    pub async fn serve_until(
        options: HostOptions,
        state: Arc<HostState>,
        shutdown: impl Future<Output = ()> + Send + 'static,
    ) -> io::Result<()> {
        if options.bind.ip().is_unspecified() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "wildcard bind address is not supported",
            ));
        }
        if state.lifecycle.phase() != crate::Phase::Starting {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Host has already been started",
            ));
        }
        let mut shutdown = Box::pin(shutdown);
        let listener = tokio::select! {
            biased;
            _ = &mut shutdown => {
                state.lifecycle.mark_stopped();
                return Ok(());
            }
            listener = tokio::net::TcpListener::bind(options.bind) => match listener {
                Ok(listener) => listener,
                Err(error) => {
                    state.lifecycle.mark_stopped();
                    return Err(error);
                }
            },
        };
        let address = listener.local_addr()?;
        if !state.lifecycle.mark_ready(address) {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Host has already been started",
            ));
        }
        let _bound = BoundHost(&state.lifecycle);
        tracing::info!(bind = %address, "dsh host ready");
        let stopping = state.clone();
        axum::serve(listener, router(state.clone()))
            .with_graceful_shutdown(async move {
                shutdown.await;
                stopping.lifecycle.mark_stopping();
            })
            .await
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::Phase;
        use tokio::sync::oneshot;

        #[tokio::test]
        async fn readiness_is_published_after_bind_and_cleared_at_shutdown() {
            let state = Arc::new(HostState::default());
            assert!(!state.is_ready());
            let (stop, shutdown) = oneshot::channel::<()>();
            let host = tokio::spawn(serve_until(
                HostOptions::desktop(),
                state.clone(),
                async move {
                    let _ = shutdown.await;
                },
            ));
            let address =
                tokio::time::timeout(std::time::Duration::from_secs(5), state.lifecycle().ready())
                    .await
                    .unwrap()
                    .unwrap();
            assert_ne!(address.port(), 0);
            assert!(state.is_ready());
            stop.send(()).unwrap();
            host.await.unwrap().unwrap();
            assert!(!state.is_ready());
            assert_eq!(state.lifecycle().phase(), Phase::Stopped);
        }

        #[tokio::test]
        async fn cancellation_before_bind_never_reports_ready() {
            let state = Arc::new(HostState::default());
            serve_until(HostOptions::desktop(), state.clone(), async {})
                .await
                .unwrap();
            assert_eq!(state.lifecycle().ready().await, Err(crate::NeverReady));
            let again = serve_until(HostOptions::desktop(), state, async {}).await;
            assert_eq!(again.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        }
    }
}
