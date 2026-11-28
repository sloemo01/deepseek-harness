//! Host server scaffold for the Rust backend.
//!
//! The production migration must preserve the existing HTTP, Remote RPC, and
//! `/api/remote.mux` stream contracts. This scaffold only establishes the
//! server shape and an embeddable router.

use axum::{
    Json, Router,
    extract::State,
    response::IntoResponse,
    routing::{get, post},
};
use dsh_prelude::serde_json::{Value, json};
use std::{net::SocketAddr, sync::Arc};

#[derive(Debug, Clone)]
pub struct HostOptions {
    pub bind: SocketAddr,
}

impl Default for HostOptions {
    fn default() -> Self {
        Self {
            bind: SocketAddr::from(([127, 0, 0, 1], 3080)),
        }
    }
}

#[derive(Default)]
pub struct HostState {
    pub booted: std::sync::atomic::AtomicBool,
}

pub fn router(state: Arc<HostState>) -> Router {
    Router::new()
        .route("/health", get(health))
        .route("/api/remote", post(remote_call))
        .with_state(state)
}

async fn health(State(state): State<Arc<HostState>>) -> impl IntoResponse {
    Json(json!({
        "ok": true,
        "booted": state.booted.load(std::sync::atomic::Ordering::SeqCst),
    }))
}

async fn remote_call(Json(payload): Json<Value>) -> impl IntoResponse {
    Json(json!({
        "error": {
            "code": "not-implemented",
            "message": "Rust remote RPC migration has not implemented this method",
        },
        "request": payload,
    }))
}

pub async fn serve(options: HostOptions, state: Arc<HostState>) -> std::io::Result<()> {
    let listener = tokio::net::TcpListener::bind(options.bind).await?;
    axum::serve(listener, router(state)).await
}
