//! Test-scoped lazy client boot fixture.
//!
//! Vitest itself is TypeScript test infrastructure and is not embedded in the
//! native product. This module preserves the fixture contract in Rust: one
//! lazy client per test, repeated `start` sharing one pending boot, closure
//! rejecting later starts, and teardown awaiting/disposing the booted client.

use std::sync::{Arc, Mutex};

use super::remote_default_responses::{RemoteTable, remote_default_responses};
use super::roster::AssemblyPlan;
use super::test_client::{TestClient, TestClientOptions};

struct StartState {
    pending: Option<Arc<tokio::sync::Mutex<Option<TestClient>>>>,
    started: bool,
    closed: bool,
    error: Option<String>,
}

/// Per-test controls; configure the response table before awaiting `start()`.
pub struct ClientTestFixtures {
    /// Fresh response table with the assembly defaults already loaded.
    pub table: RemoteTable,
    plan: AssemblyPlan,
    options: TestClientOptions,
    state: Arc<Mutex<StartState>>,
}

impl ClientTestFixtures {
    /// Await the one client owned by this test. Repeated calls share the boot
    /// outcome; after fixture closure the exact oracle failure is returned.
    pub async fn start(&self) -> Result<Arc<tokio::sync::Mutex<Option<TestClient>>>, String> {
        {
            let state = self.state.lock().expect("client fixture poisoned");
            if state.closed {
                return Err(
                    "client-test-runtime: start() called after its test fixture closed".into(),
                );
            }
            if let Some(error) = &state.error {
                return Err(error.clone());
            }
            if let Some(pending) = &state.pending {
                return Ok(Arc::clone(pending));
            }
        }

        let boot = TestClient::start(self.plan.clone(), self.options.clone()).await;
        let mut state = self.state.lock().expect("client fixture poisoned");
        state.started = true;
        match boot {
            Ok(client) => {
                let pending = Arc::new(tokio::sync::Mutex::new(Some(client)));
                state.pending = Some(Arc::clone(&pending));
                Ok(pending)
            }
            Err(error) => {
                state.error = Some(error.clone());
                Err(error)
            }
        }
    }

    /// Close the fixture and dispose the client when one booted. Startup
    /// failures belong to the caller and are not rethrown here, matching the
    /// Vitest fixture's teardown semantics.
    pub async fn cleanup(&self) {
        let pending = {
            let mut state = self.state.lock().expect("client fixture poisoned");
            state.closed = true;
            state.pending.take()
        };
        if let Some(pending) = pending
            && let Some(client) = pending.lock().await.take()
        {
            client.dispose().await;
        }
    }
}

/// Construct the native per-test fixture. The response table is exposed so a
/// suite can script overrides before its first `start()` exactly as it would
/// configure the fresh `RemoteMock` in the TypeScript fixture.
pub fn create_client_test(plan: AssemblyPlan, options: TestClientOptions) -> ClientTestFixtures {
    ClientTestFixtures {
        table: remote_default_responses(),
        plan,
        options,
        state: Arc::new(Mutex::new(StartState {
            pending: None,
            started: false,
            closed: false,
            error: None,
        })),
    }
}
