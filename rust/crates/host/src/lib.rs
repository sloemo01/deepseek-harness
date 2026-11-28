//! Embeddable Rust Host and its readiness and shutdown lifecycle.

use axum::{Json, Router, extract::State, routing::get};
use dsh_prelude::serde_json::{Value, json};
use std::{future::Future, io, net::SocketAddr, sync::Arc};
use tokio::sync::watch;

pub mod rpc;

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Starting,
    Ready,
    Stopping,
    Stopped,
}

struct BoundHost(watch::Sender<Phase>);

impl Drop for BoundHost {
    fn drop(&mut self) {
        self.0.send_replace(Phase::Stopped);
    }
}

pub struct HostState {
    remote: rpc::RpcRouter,
    phase: watch::Sender<Phase>,
}

impl HostState {
    pub fn new(remote: rpc::RpcRouter) -> Self {
        Self {
            remote,
            phase: watch::channel(Phase::Starting).0,
        }
    }

    pub fn is_ready(&self) -> bool {
        *self.phase.borrow() == Phase::Ready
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
    let mut shutdown = Box::pin(shutdown);
    let listener = tokio::select! {
        biased;
        _ = &mut shutdown => return Ok(()),
        listener = tokio::net::TcpListener::bind(options.bind) => listener?,
    };
    let address = listener.local_addr()?;
    if !state.phase.send_if_modified(|phase| {
        if *phase != Phase::Starting {
            return false;
        }
        *phase = Phase::Ready;
        true
    }) {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Host has already been started",
        ));
    }
    let phase = state.phase.clone();
    let _bound = BoundHost(phase.clone());
    tracing::info!(bind = %address, "dsh host ready");
    axum::serve(listener, router(state))
        .with_graceful_shutdown(async move {
            shutdown.await;
            phase.send_replace(Phase::Stopping);
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::oneshot;

    #[tokio::test]
    async fn readiness_is_published_after_bind_and_cleared_at_shutdown() {
        let state = Arc::new(HostState::default());
        let mut phase = state.phase.subscribe();
        assert!(!state.is_ready());
        let (stop, shutdown) = oneshot::channel::<()>();
        let host = tokio::spawn(serve_until(
            HostOptions {
                bind: SocketAddr::from(([127, 0, 0, 1], 0)),
            },
            state.clone(),
            async move {
                let _ = shutdown.await;
            },
        ));
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            phase.wait_for(|phase| *phase == Phase::Ready),
        )
        .await
        .unwrap()
        .unwrap();
        assert!(state.is_ready());
        stop.send(()).unwrap();
        host.await.unwrap().unwrap();
        assert!(!state.is_ready());
        assert!(matches!(*phase.borrow(), Phase::Stopped));
    }
}
