//! Test-scoped remote table and lazy client boot, the native analogue of the
//! Vitest fixture owner. Rust tests compose this fixture explicitly rather than
//! extending a JavaScript test runner type.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use dsh_prelude::futures::FutureExt;
use dsh_prelude::futures::future::Shared;
use dsh_prelude::tokio::sync::Mutex;

use super::remote::{RemoteEndpointCatalog, SharedRemoteTable};
use super::roster::AssemblyPlan;
use super::test_client::{TestClient, TestClientOptions};

type StartResult = Result<Arc<TestClient>, String>;
type StartFuture = Shared<Pin<Box<dyn Future<Output = StartResult> + Send>>>;

struct FixtureState {
    pending: Option<StartFuture>,
    closed: bool,
}

/// Per-test controls: a fresh default-response table plus a lazy client that
/// repeated `start()` calls share and fixture close automatically disposes.
pub struct ClientFixture {
    plan: AssemblyPlan,
    options: TestClientOptions,
    catalog: Arc<dyn RemoteEndpointCatalog>,
    table: Option<Arc<SharedRemoteTable>>,
    state: Mutex<FixtureState>,
}

impl ClientFixture {
    /// Create a fixture with the assembly's default responses already loaded.
    pub fn new(plan: AssemblyPlan, options: TestClientOptions) -> Self {
        let table = Arc::new(SharedRemoteTable::default());
        Self {
            plan,
            options,
            catalog: table.clone(),
            table: Some(table),
            state: Mutex::new(FixtureState {
                pending: None,
                closed: false,
            }),
        }
    }

    /// Create a fixture over a spec-supplied catalog/mock integration.
    pub fn with_catalog(
        plan: AssemblyPlan,
        options: TestClientOptions,
        catalog: Arc<dyn RemoteEndpointCatalog>,
    ) -> Self {
        Self {
            plan,
            options,
            catalog,
            table: None,
            state: Mutex::new(FixtureState {
                pending: None,
                closed: false,
            }),
        }
    }

    /// Shared response table loaded into the fixture when it uses the native
    /// default table. Edits are visible to namespace decisions and carrier calls.
    pub fn table(&self) -> Option<Arc<SharedRemoteTable>> {
        self.table.clone()
    }

    /// Endpoint catalog backing namespace proxy decisions.
    pub fn catalog(&self) -> Arc<dyn RemoteEndpointCatalog> {
        self.catalog.clone()
    }

    /// Await the one client owned by this fixture. Repeated calls share one
    /// startup future, including concurrent calls. After close the call rejects.
    pub async fn start(&self) -> StartResult {
        let pending = {
            let mut state = self.state.lock().await;
            if state.closed {
                return Err(
                    "client-test-runtime: start() called after its test fixture closed".to_owned(),
                );
            }
            if state.pending.is_none() {
                let plan = self.plan.clone();
                let options = self.options.clone();
                let catalog = self.catalog.clone();
                let future: StartFuture = async move {
                    TestClient::start(plan, catalog, options)
                        .await
                        .map(Arc::new)
                }
                .boxed()
                .shared();
                state.pending = Some(future);
            }
            state.pending.as_ref().expect("just installed").clone()
        };
        pending.await
    }

    /// Close the fixture. Cleanup waits for startup but does not rethrow its
    /// rejection; a successfully started client is disposed exactly once.
    pub async fn close(&self) -> Result<(), String> {
        let pending = {
            let mut state = self.state.lock().await;
            state.closed = true;
            state.pending.clone()
        };
        if let Some(pending) = pending {
            if let Ok(client) = pending.await {
                client.dispose().await?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }
    use crate::units::u070c::roster::{ClientRoster, ClientRosterRow};

    #[test]
    fn unused_fixture_does_not_boot() {
        block_on(async {
            let roster = ClientRoster::of(vec![ClientRosterRow::new("x")]).unwrap();
            let fixture =
                ClientFixture::new(AssemblyPlan::new(roster), TestClientOptions::default());
            assert!(fixture.state.lock().await.pending.is_none());
            fixture.close().await.unwrap();
            let error = fixture.start().await.err().expect("expected an error");
            assert!(error.contains("after its test fixture closed"));
        })
    }
}
