//! Inspector Worker assembly lifecycle types.
//!
//! The concrete TCP/WebSocket endpoint, Host realm, Network domain, and RPC routers are
//! parallel integration units. This module owns the exact public endpoint shape and the
//! memoized, ordered close transaction used by `worker/server.ts`; integration supplies
//! those already-assembled owners through [`InspectorWorkerCloseSequence`].
//!
//! Required close order from the TypeScript oracle:
//! endpoint, Network domain, Network store, Cordis DOM, realm registry, Client Runtime
//! router, Client source router, Host query session, source registry, query-source
//! subscription, query router, Host source port.

use dsh_prelude::serde::{Deserialize, Serialize};
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;

use crate::units::u046b::control::InspectorWorkerConfig;

/// Live Worker endpoint identity exposed to Host and DevTools clients.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InspectorEndpointInfo {
    pub host: String,
    pub port: u64,
    #[serde(rename = "targetId")]
    pub target_id: String,
}

/// Validated Worker configuration and transferred Host source port.
pub struct InspectorWorkerBoot<Port> {
    pub config: InspectorWorkerConfig,
    pub host_source_port: Port,
}

/// One idempotent asynchronous resource close operation.
pub type WorkerCloseOperation =
    Box<dyn FnOnce() -> Pin<Box<dyn Future<Output = Result<(), String>> + Send>> + Send>;

/// Memoized Worker shutdown transaction. All concurrent callers share the same close
/// operation, matching the cached Promise in the TypeScript implementation.
pub struct InspectorWorkerCloseSequence {
    operations: Mutex<Option<Vec<WorkerCloseOperation>>>,
    completed: dsh_prelude::tokio::sync::OnceCell<Result<(), String>>,
}

impl InspectorWorkerCloseSequence {
    pub fn new(operations: Vec<WorkerCloseOperation>) -> Self {
        Self {
            operations: Mutex::new(Some(operations)),
            completed: dsh_prelude::tokio::sync::OnceCell::new(),
        }
    }

    /// Execute operations sequentially in the exact registered order at most once.
    /// Concurrent callers wait for the same terminal operation rather than returning
    /// before shutdown has actually quiesced.
    pub async fn close(&self) -> Result<(), String> {
        self.completed
            .get_or_init(|| async {
                let operations = self
                    .operations
                    .lock()
                    .expect("worker close state poisoned")
                    .take()
                    .unwrap_or_default();
                for operation in operations {
                    operation().await?;
                }
                Ok(())
            })
            .await
            .clone()
    }

    pub fn started(&self) -> bool {
        self.completed.initialized()
            || self
                .operations
                .lock()
                .expect("worker close state poisoned")
                .is_none()
    }
}

/// Live Worker runtime.
pub struct InspectorWorkerRuntime {
    pub endpoint: InspectorEndpointInfo,
    close_sequence: InspectorWorkerCloseSequence,
}

impl InspectorWorkerRuntime {
    /// Complete one runtime after the cross-lane endpoint assembly has successfully
    /// started. `close_operations` must already be in the TypeScript oracle order
    /// documented in this module.
    pub fn new(
        endpoint: InspectorEndpointInfo,
        close_operations: Vec<WorkerCloseOperation>,
    ) -> Self {
        Self {
            endpoint,
            close_sequence: InspectorWorkerCloseSequence::new(close_operations),
        }
    }

    /// Close every Worker owner. Repeating the call is a no-op, matching the memoized
    /// Promise in the TypeScript implementation.
    pub async fn close(&self) -> Result<(), String> {
        self.close_sequence.close().await
    }
}

/// Cross-lane assembler seam for the concrete Worker composition.
///
/// A complete integration implementation must construct, in order: bounded NetworkStore,
/// NetworkDomain, CordisTreeStore, InspectorSourceRegistry with those two consumers,
/// ClientRuntimeRouter, ClientSourceRouter, InspectorRealmRegistry around HostInspectorRealm,
/// CordisDomBackend, CordisRuntimeTreeReader, InspectorQueryRouter, Host query/source
/// port wiring, and InspectorEndpoint. The returned close operations must use the order
/// documented above. This seam is explicit rather than a hidden default because those
/// concrete owners are outside this migration lane.
pub struct InspectorWorkerAssembly {
    pub endpoint: InspectorEndpointInfo,
    pub close_operations: Vec<WorkerCloseOperation>,
}

/// Finish worker startup from a successfully assembled cross-lane endpoint.
pub fn start_inspector_worker_runtime(assembly: InspectorWorkerAssembly) -> InspectorWorkerRuntime {
    InspectorWorkerRuntime::new(assembly.endpoint, assembly.close_operations)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex as StdMutex};

    #[dsh_prelude::tokio::test]
    async fn close_sequence_is_ordered_and_memoized() {
        let order = Arc::new(StdMutex::new(Vec::new()));
        let mut operations: Vec<WorkerCloseOperation> = Vec::new();
        for value in 0..3 {
            let order = order.clone();
            operations.push(Box::new(move || {
                Box::pin(async move {
                    order.lock().expect("order").push(value);
                    Ok(())
                })
            }));
        }
        let sequence = Arc::new(InspectorWorkerCloseSequence::new(operations));
        let first = {
            let sequence = sequence.clone();
            dsh_prelude::tokio::spawn(async move { sequence.close().await })
        };
        let second = {
            let sequence = sequence.clone();
            dsh_prelude::tokio::spawn(async move { sequence.close().await })
        };
        first.await.expect("first close task").expect("first close");
        second
            .await
            .expect("second close task")
            .expect("second close");
        sequence.close().await.expect("memoized close");
        assert_eq!(*order.lock().expect("order"), vec![0, 1, 2]);
    }
    #[dsh_prelude::tokio::test]
    async fn close_failure_is_memoized_and_stops_the_transaction() {
        let second_ran = Arc::new(StdMutex::new(false));
        let second_flag = second_ran.clone();
        let operations: Vec<WorkerCloseOperation> = vec![
            Box::new(|| Box::pin(async { Err("endpoint failed".to_owned()) })),
            Box::new(move || {
                Box::pin(async move {
                    *second_flag.lock().expect("flag") = true;
                    Ok(())
                })
            }),
        ];
        let sequence = InspectorWorkerCloseSequence::new(operations);
        assert_eq!(
            sequence.close().await.expect_err("close failure"),
            "endpoint failed"
        );
        assert_eq!(
            sequence.close().await.expect_err("memoized failure"),
            "endpoint failed"
        );
        assert!(!*second_ran.lock().expect("flag"));
    }
}
