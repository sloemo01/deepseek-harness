//! Frame-wide Cordis inventory cache with reconnect-safe single-flight reads.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, Weak};

use dsh_prelude::async_trait;
use serde::{Deserialize, Serialize};

use super::events::{CordisDynamicPluginId, DynamicCordisInventoryRow, SessionId};

/// One stable Plugin row as the panel receives it.
pub type CordisInventoryRow = DynamicCordisInventoryRow;

/// Result of a panel lifecycle gesture.
///
/// This union is exactly `{ ok: true } | { ok: false, message }` on the wire.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CordisActionResult {
    Ok,
    Err { message: String },
}

impl Serialize for CordisActionResult {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(match self {
            Self::Ok => 1,
            Self::Err { .. } => 2,
        }))?;
        map.serialize_entry("ok", &self.is_ok())?;
        if let Self::Err { message } = self {
            map.serialize_entry("message", message)?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for CordisActionResult {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct Wire {
            ok: bool,
            message: Option<String>,
        }
        let wire = Wire::deserialize(deserializer)?;
        if wire.ok {
            Ok(Self::Ok)
        } else {
            Ok(Self::Err {
                message: wire.message.unwrap_or_default(),
            })
        }
    }
}

impl CordisActionResult {
    pub fn ok() -> Self {
        Self::Ok
    }

    pub fn error(message: impl Into<String>) -> Self {
        Self::Err {
            message: message.into(),
        }
    }

    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Ok)
    }
}

/// Failure of the frame-wide inventory read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InventoryReadFailure {
    message: Option<String>,
}

impl InventoryReadFailure {
    pub fn message(message: impl Into<String>) -> Self {
        Self {
            message: Some(message.into()),
        }
    }

    pub fn foreign() -> Self {
        Self { message: None }
    }

    /// Text shown in the panel. A foreign non-Error rejection deliberately does
    /// not invent a transport-specific message.
    pub fn display_message(&self) -> String {
        self.message
            .clone()
            .unwrap_or_else(|| "reading the cordis inventory failed".to_owned())
    }
}

impl std::fmt::Display for InventoryReadFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.display_message())
    }
}

impl std::error::Error for InventoryReadFailure {}

/// RPC seam kept outside the native presentation surface.
#[async_trait]
pub trait CordisDynamicPort: Send + Sync {
    /// Stop one Plugin while retaining its immutable Packages.
    async fn stop(
        &self,
        session_id: SessionId,
        plugin_id: CordisDynamicPluginId,
    ) -> CordisActionResult;
    /// Stop and remove one Plugin together with every Package.
    async fn remove(
        &self,
        session_id: SessionId,
        plugin_id: CordisDynamicPluginId,
    ) -> CordisActionResult;
    /// Read the frame-wide Plugin inventory.
    async fn inventory(&self) -> Result<Vec<CordisInventoryRow>, InventoryReadFailure>;
}

/// What the panel reads: the rows, and whether the first read has happened.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisInventorySnapshot {
    pub rows: Vec<CordisInventoryRow>,
    /// Plugins explicitly removed through this page, retained for historical cards.
    #[serde(default)]
    pub removed: BTreeSet<CordisDynamicPluginId>,
    /// False until a read settles; unread is not the same as empty.
    pub read: bool,
    /// Last read failure, retained alongside the last good rows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

type Listener = Arc<dyn Fn() + Send + Sync>;
type ErrorReporter = Arc<dyn Fn(&InventoryReadFailure) + Send + Sync>;

struct InventoryState {
    snapshot: CordisInventorySnapshot,
    listeners: Vec<(usize, Listener)>,
    next_listener: usize,
    in_flight: bool,
    generation: u64,
}

impl Default for InventoryState {
    fn default() -> Self {
        Self {
            snapshot: CordisInventorySnapshot::default(),
            listeners: Vec::new(),
            next_listener: 0,
            in_flight: false,
            generation: 0,
        }
    }
}

/// Inventory source: an observable of the rows plus the read trigger.
#[derive(Clone)]
pub struct CordisInventory {
    port: Arc<dyn CordisDynamicPort>,
    on_error: ErrorReporter,
    state: Arc<Mutex<InventoryState>>,
}

impl CordisInventory {
    pub fn new(
        port: Arc<dyn CordisDynamicPort>,
        on_error: impl Fn(&InventoryReadFailure) + Send + Sync + 'static,
    ) -> Self {
        Self {
            port,
            on_error: Arc::new(on_error),
            state: Arc::new(Mutex::new(InventoryState::default())),
        }
    }

    pub fn snapshot(&self) -> CordisInventorySnapshot {
        self.state
            .lock()
            .expect("cordis inventory poisoned")
            .snapshot
            .clone()
    }

    /// Subscribe to publication. Dropping the guard unsubscribes.
    pub fn subscribe(&self, listener: Listener) -> CordisInventorySubscription {
        let mut state = self.state.lock().expect("cordis inventory poisoned");
        let id = state.next_listener;
        state.next_listener += 1;
        state.listeners.push((id, listener));
        CordisInventorySubscription {
            state: Arc::downgrade(&self.state),
            id,
        }
    }

    fn publish(&self, next: CordisInventorySnapshot) {
        let listeners = {
            let mut state = self.state.lock().expect("cordis inventory poisoned");
            state.snapshot = next;
            state
                .listeners
                .iter()
                .map(|(_, listener)| listener.clone())
                .collect::<Vec<_>>()
        };
        for listener in listeners {
            listener();
        }
    }

    /// Read the registry unless a read is already in flight.
    ///
    /// Completion is asynchronous and generation-checked: a reset caused by a
    /// reconnect discards both stale success and stale failure before the fresh
    /// connection's read is allowed to publish.
    pub fn refresh(&self) {
        let issued = {
            let mut state = self.state.lock().expect("cordis inventory poisoned");
            if state.in_flight {
                return;
            }
            state.in_flight = true;
            state.generation
        };
        let port = self.port.clone();
        let state = self.state.clone();
        let on_error = self.on_error.clone();
        dsh_prelude::tokio::spawn(async move {
            let answer = port.inventory().await;
            let mut failure = None;
            let listeners = {
                let mut locked = state.lock().expect("cordis inventory poisoned");
                if locked.generation != issued {
                    Vec::new()
                } else {
                    locked.in_flight = false;
                    match answer {
                        Ok(rows) => {
                            let mut removed = locked.snapshot.removed.clone();
                            let live = rows
                                .iter()
                                .map(|row| row.plugin_id.clone())
                                .collect::<BTreeSet<_>>();
                            for previous in &locked.snapshot.rows {
                                if !live.contains(&previous.plugin_id) {
                                    removed.insert(previous.plugin_id.clone());
                                }
                            }
                            locked.snapshot = CordisInventorySnapshot {
                                rows,
                                removed,
                                read: true,
                                error: None,
                            };
                        }
                        Err(error) => {
                            let message = error.display_message();
                            locked.snapshot = CordisInventorySnapshot {
                                rows: locked.snapshot.rows.clone(),
                                removed: locked.snapshot.removed.clone(),
                                read: locked.snapshot.read,
                                error: Some(message),
                            };
                            failure = Some(error);
                        }
                    }
                    locked
                        .listeners
                        .iter()
                        .map(|(_, listener)| listener.clone())
                        .collect::<Vec<_>>()
                }
            };
            // Preserve the source ordering (report before publication) without
            // invoking user code while the store mutex is held.
            if let Some(error) = failure {
                on_error(&error);
            }
            for listener in listeners {
                listener();
            }
        });
    }

    /// Record an explicit remove and drop the live row immediately.
    pub fn retire(&self, plugin_id: &CordisDynamicPluginId) {
        let mut next = self.snapshot();
        next.removed.insert(plugin_id.clone());
        next.rows.retain(|row| &row.plugin_id != plugin_id);
        self.publish(next);
    }

    /// Drop what was read; the next refresh starts from nothing because a
    /// reconnect may be a different host process.
    pub fn reset(&self) {
        let next = {
            let mut state = self.state.lock().expect("cordis inventory poisoned");
            state.generation += 1;
            state.in_flight = false;
            state.snapshot = CordisInventorySnapshot {
                rows: Vec::new(),
                removed: state.snapshot.removed.clone(),
                read: false,
                error: None,
            };
            state.snapshot.clone()
        };
        self.publish(next);
    }
}

/// Ownership of one inventory subscription.
pub struct CordisInventorySubscription {
    state: Weak<Mutex<InventoryState>>,
    id: usize,
}

impl Drop for CordisInventorySubscription {
    fn drop(&mut self) {
        if let Some(state) = self.state.upgrade() {
            state
                .lock()
                .expect("cordis inventory poisoned")
                .listeners
                .retain(|(id, _)| *id != self.id);
        }
    }
}

/// Create the inventory source.
pub fn create_cordis_inventory(
    port: Arc<dyn CordisDynamicPort>,
    on_error: impl Fn(&InventoryReadFailure) + Send + Sync + 'static,
) -> CordisInventory {
    CordisInventory::new(port, on_error)
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use dsh_prelude::tokio::sync::{Mutex as AsyncMutex, oneshot};

    use super::*;
    use crate::units::u098a::events::DynamicCordisInventoryPackage;

    struct ControlledPort {
        starts:
            AsyncMutex<Vec<oneshot::Sender<Result<Vec<CordisInventoryRow>, InventoryReadFailure>>>>,
        reads: AtomicUsize,
    }

    impl ControlledPort {
        fn new() -> Self {
            Self {
                starts: AsyncMutex::new(Vec::new()),
                reads: AtomicUsize::new(0),
            }
        }
    }

    #[async_trait]
    impl CordisDynamicPort for ControlledPort {
        async fn stop(&self, _: SessionId, _: CordisDynamicPluginId) -> CordisActionResult {
            CordisActionResult::error("unused")
        }

        async fn remove(&self, _: SessionId, _: CordisDynamicPluginId) -> CordisActionResult {
            CordisActionResult::error("unused")
        }

        async fn inventory(&self) -> Result<Vec<CordisInventoryRow>, InventoryReadFailure> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            let (tx, rx) = oneshot::channel();
            self.starts.lock().await.push(tx);
            rx.await
                .unwrap_or_else(|_| Err(InventoryReadFailure::foreign()))
        }
    }

    fn row() -> CordisInventoryRow {
        CordisInventoryRow {
            plugin_id: "dyn-1".into(),
            agent_id: SessionId::new("sess-1"),
            packages: vec![DynamicCordisInventoryPackage {
                package_id: "pkg-1".into(),
                name: "clock".to_owned(),
                purpose: "顶栏时钟".to_owned(),
                has_host_half: true,
                has_client_half: false,
            }],
            current_package_id: None,
            next_package_id: None,
            active_run: None,
            latest_run: None,
        }
    }

    #[dsh_prelude::tokio::test]
    async fn reads_are_single_flight_and_publish_rows() {
        let port = Arc::new(ControlledPort::new());
        let inventory = create_cordis_inventory(port.clone(), |_| {});
        assert!(!inventory.snapshot().read);
        inventory.refresh();
        inventory.refresh();
        inventory.refresh();
        dsh_prelude::tokio::task::yield_now().await;
        assert_eq!(port.reads.load(Ordering::SeqCst), 1);
        let tx = port.starts.lock().await.remove(0);
        tx.send(Ok(vec![row()])).unwrap();
        for _ in 0..20 {
            if inventory.snapshot().read {
                break;
            }
            dsh_prelude::tokio::task::yield_now().await;
        }
        assert!(inventory.snapshot().read);
        assert_eq!(inventory.snapshot().rows.len(), 1);
        inventory.refresh();
        dsh_prelude::tokio::task::yield_now().await;
        assert_eq!(port.reads.load(Ordering::SeqCst), 2);
    }

    #[dsh_prelude::tokio::test]
    async fn reset_discards_a_stale_read() {
        let port = Arc::new(ControlledPort::new());
        let inventory = create_cordis_inventory(port.clone(), |_| {});
        inventory.refresh();
        inventory.reset();
        inventory.refresh();
        dsh_prelude::tokio::task::yield_now().await;
        assert_eq!(port.reads.load(Ordering::SeqCst), 2);
        let stale = port.starts.lock().await.remove(0);
        stale.send(Ok(vec![row()])).unwrap();
        dsh_prelude::tokio::task::yield_now().await;
        assert!(!inventory.snapshot().read);
        assert!(inventory.snapshot().rows.is_empty());
    }
    #[dsh_prelude::tokio::test]
    async fn failed_read_keeps_prior_rows_and_reports_message() {
        let port = Arc::new(ControlledPort::new());
        let errors = Arc::new(AtomicUsize::new(0));
        let inventory = create_cordis_inventory(port.clone(), {
            let errors = errors.clone();
            move |_| {
                errors.fetch_add(1, Ordering::SeqCst);
            }
        });
        inventory.refresh();
        dsh_prelude::tokio::task::yield_now().await;
        port.starts
            .lock()
            .await
            .remove(0)
            .send(Ok(vec![row()]))
            .unwrap();
        for _ in 0..20 {
            if inventory.snapshot().read {
                break;
            }
            dsh_prelude::tokio::task::yield_now().await;
        }
        inventory.refresh();
        dsh_prelude::tokio::task::yield_now().await;
        port.starts
            .lock()
            .await
            .remove(0)
            .send(Err(InventoryReadFailure::message("socket closed")))
            .unwrap();
        for _ in 0..20 {
            if inventory.snapshot().error.is_some() {
                break;
            }
            dsh_prelude::tokio::task::yield_now().await;
        }
        let snapshot = inventory.snapshot();
        assert_eq!(snapshot.rows.len(), 1);
        assert!(snapshot.read);
        assert_eq!(snapshot.error.as_deref(), Some("socket closed"));
        assert_eq!(errors.load(Ordering::SeqCst), 1);
    }

    #[dsh_prelude::tokio::test]
    async fn reset_swallows_a_stale_failure() {
        let port = Arc::new(ControlledPort::new());
        let errors = Arc::new(AtomicUsize::new(0));
        let inventory = create_cordis_inventory(port.clone(), {
            let errors = errors.clone();
            move |_| {
                errors.fetch_add(1, Ordering::SeqCst);
            }
        });
        inventory.refresh();
        dsh_prelude::tokio::task::yield_now().await;
        inventory.reset();
        port.starts
            .lock()
            .await
            .remove(0)
            .send(Err(InventoryReadFailure::message("socket closed")))
            .unwrap();
        dsh_prelude::tokio::task::yield_now().await;
        assert_eq!(errors.load(Ordering::SeqCst), 0);
        assert!(!inventory.snapshot().read);
        assert!(inventory.snapshot().error.is_none());
    }

    #[test]
    fn foreign_failure_uses_exact_generic_message() {
        assert_eq!(
            InventoryReadFailure::foreign().display_message(),
            "reading the cordis inventory failed"
        );
    }
}
