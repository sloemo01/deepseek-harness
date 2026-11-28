//! Client composition behavior independent of the slot-registry integration seam.

use std::sync::Arc;

use super::events::{
    ApprovalRequestId, CordisDynamicPluginId, CordisRunActivity, CordisRunFailure,
    CordisUserRunRequest, DynamicCordisLivePackage, DynamicCordisRenderFailure,
    DynamicCordisRunRequest, SessionId,
};
use super::inventory::{
    CordisActionResult, CordisDynamicPort, CordisInventory, CordisInventoryRow,
    CordisInventorySubscription, InventoryReadFailure, create_cordis_inventory,
};
use super::ordered_map::OrderedMap;
use super::run_card_index::CordisRunCardRegistry;
use super::slots::{
    CordisCardFace, CordisCardHooks, CordisPanelActions, CordisPanelHooks, CordisRunCardFace,
    CordisRunCardHooks, HostObservable,
};

/// Page-lifetime runtime assembled by the browser plugin body.
///
/// This type owns the same inventory and per-session run-card registry as the
/// TypeScript `apply` closure. Event methods implement the exact invalidation
/// rules; the host/slot composition layer only has to forward the corresponding
/// Remote and connection events.
pub struct CordisClientRuntime {
    inventory: CordisInventory,
    port: Arc<dyn CordisDynamicPort>,
    run_cards: CordisRunCardRegistry,
    _reconcile_subscription: CordisInventorySubscription,
}

impl CordisClientRuntime {
    /// Assemble the runtime and subscribe inventory reads to approval reconciliation.
    pub fn new(
        port: Arc<dyn CordisDynamicPort>,
        on_error: impl Fn(&InventoryReadFailure) + Send + Sync + 'static,
        reconcile_approvals: impl Fn(&[CordisInventoryRow]) + Send + Sync + 'static,
    ) -> Self {
        let inventory = create_cordis_inventory(port.clone(), on_error);
        let reconcile = Arc::new(reconcile_approvals);
        let subscription = inventory.subscribe({
            let inventory = inventory.clone();
            Arc::new(move || {
                let snapshot = inventory.snapshot();
                if snapshot.read {
                    reconcile(&snapshot.rows);
                }
            })
        });
        Self {
            inventory,
            port,
            run_cards: CordisRunCardRegistry::default(),
            _reconcile_subscription: subscription,
        }
    }

    pub fn inventory(&self) -> &CordisInventory {
        &self.inventory
    }

    pub fn run_cards(&self) -> &CordisRunCardRegistry {
        &self.run_cards
    }

    /// Build the exact face injected into every Define card registration.
    pub fn card_face(
        &self,
        loaded: Arc<dyn HostObservable<Vec<DynamicCordisLivePackage>>>,
    ) -> CordisCardFace {
        CordisCardFace {
            hooks: CordisCardHooks {
                inventory: Arc::new(self.inventory.clone()),
                loaded,
            },
        }
    }

    /// Build the exact session-scoped face injected into every Run card.
    pub fn run_card_face(
        &self,
        session_id: &SessionId,
        loaded: Arc<dyn HostObservable<Vec<DynamicCordisLivePackage>>>,
        active_runs: Arc<dyn HostObservable<OrderedMap<CordisDynamicPluginId, CordisRunActivity>>>,
    ) -> CordisRunCardFace {
        let store = self.run_cards.for_session(session_id);
        let observer = store.clone();
        CordisRunCardFace {
            hooks: CordisRunCardHooks {
                inventory: Arc::new(self.inventory.clone()),
                loaded,
                run_cards: Arc::new(store),
                active_runs,
            },
            on_observe_run_card: Arc::new(move |pointer| observer.observe(pointer)),
        }
    }

    /// `cordis/dynamic-package` and `cordis/dynamic-retract` both invalidate the
    /// whole registry because their announcements carry no labels.
    pub fn on_package_changed(&self) {
        self.inventory.refresh();
    }

    /// A model-driven request for an unknown plugin means the inventory missed
    /// its definition; requests for listed plugins need no read by themselves.
    pub fn on_request_run(&self, request: &DynamicCordisRunRequest) {
        if !self
            .inventory
            .snapshot()
            .rows
            .iter()
            .any(|row| row.plugin_id == request.plugin_id)
        {
            self.inventory.refresh();
        }
    }

    /// `cordis/request-run-resolved` always invalidates: approval settlement can
    /// create, replace, or remove the active run and the latest diagnostics.
    pub fn on_request_run_resolved(&self) {
        self.inventory.refresh();
    }

    /// A reconnect may be a different host process: discard the prior generation,
    /// then immediately start the fresh read.
    pub fn on_connection_reset(&self) {
        self.inventory.reset();
        self.inventory.refresh();
    }

    /// Reactive facts consumed by the frame-wide panel, with runner-owned maps
    /// supplied by the composition boundary.
    pub fn panel_hooks(
        &self,
        active_runs: Arc<dyn HostObservable<OrderedMap<CordisDynamicPluginId, CordisRunActivity>>>,
        run_errors: Arc<dyn HostObservable<OrderedMap<CordisDynamicPluginId, CordisRunFailure>>>,
        render_failures: Arc<
            dyn HostObservable<OrderedMap<CordisDynamicPluginId, DynamicCordisRenderFailure>>,
        >,
        loaded: Arc<dyn HostObservable<Vec<DynamicCordisLivePackage>>>,
    ) -> CordisPanelHooks {
        CordisPanelHooks {
            inventory: Arc::new(self.inventory.clone()),
            active_runs,
            run_errors,
            render_failures,
            loaded,
        }
    }

    /// Exact panel lifecycle verbs. Approval and user-run execution stay in the
    /// dynamic Client runner; Stop/Remove/Refresh use this unit's inventory port.
    pub fn panel_actions(
        self: &Arc<Self>,
        approve: Arc<
            dyn Fn(
                    ApprovalRequestId,
                    bool,
                )
                    -> dsh_prelude::futures::future::BoxFuture<'static, Result<(), String>>
                + Send
                + Sync,
        >,
        decline: Arc<
            dyn Fn(
                    ApprovalRequestId,
                )
                    -> dsh_prelude::futures::future::BoxFuture<'static, Result<(), String>>
                + Send
                + Sync,
        >,
        run: Arc<
            dyn Fn(
                    CordisUserRunRequest,
                )
                    -> dsh_prelude::futures::future::BoxFuture<'static, Result<(), String>>
                + Send
                + Sync,
        >,
    ) -> Arc<dyn CordisPanelActions> {
        Arc::new(RuntimePanelActions {
            runtime: self.clone(),
            approve,
            decline,
            run,
        })
    }

    /// Stop from the panel, then re-read regardless of the outcome.
    pub async fn stop_from_panel(
        &self,
        session_id: SessionId,
        plugin_id: CordisDynamicPluginId,
    ) -> CordisActionResult {
        let result = self.port.stop(session_id, plugin_id).await;
        self.inventory.refresh();
        result
    }

    /// Remove from the panel. Successful removal is echoed synchronously into
    /// `removed` for historical cards before the authoritative re-read starts.
    pub async fn remove_from_panel(
        &self,
        session_id: SessionId,
        plugin_id: CordisDynamicPluginId,
    ) -> CordisActionResult {
        let result = self.port.remove(session_id, plugin_id.clone()).await;
        if result.is_ok() {
            self.inventory.retire(&plugin_id);
        }
        self.inventory.refresh();
        result
    }

    /// Initial read issued at the end of plugin application.
    pub fn start(&self) {
        self.inventory.refresh();
    }
}

struct RuntimePanelActions {
    runtime: Arc<CordisClientRuntime>,
    approve: Arc<
        dyn Fn(
                ApprovalRequestId,
                bool,
            ) -> dsh_prelude::futures::future::BoxFuture<'static, Result<(), String>>
            + Send
            + Sync,
    >,
    decline: Arc<
        dyn Fn(
                ApprovalRequestId,
            ) -> dsh_prelude::futures::future::BoxFuture<'static, Result<(), String>>
            + Send
            + Sync,
    >,
    run: Arc<
        dyn Fn(
                CordisUserRunRequest,
            ) -> dsh_prelude::futures::future::BoxFuture<'static, Result<(), String>>
            + Send
            + Sync,
    >,
}

#[dsh_prelude::async_trait]
impl CordisPanelActions for RuntimePanelActions {
    async fn approve(
        &self,
        request_id: ApprovalRequestId,
        approve_future_versions: bool,
    ) -> Result<(), String> {
        (self.approve)(request_id, approve_future_versions).await
    }

    async fn decline(&self, request_id: ApprovalRequestId) -> Result<(), String> {
        (self.decline)(request_id).await
    }

    async fn run(&self, request: CordisUserRunRequest) -> Result<(), String> {
        (self.run)(request).await
    }

    async fn stop(
        &self,
        session_id: SessionId,
        plugin_id: CordisDynamicPluginId,
    ) -> CordisActionResult {
        self.runtime.stop_from_panel(session_id, plugin_id).await
    }

    async fn remove(
        &self,
        session_id: SessionId,
        plugin_id: CordisDynamicPluginId,
    ) -> CordisActionResult {
        self.runtime.remove_from_panel(session_id, plugin_id).await
    }

    fn refresh(&self) {
        self.runtime.inventory().refresh();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use dsh_prelude::async_trait;

    use super::*;
    use crate::units::u098a::events::{
        ApprovalRequestId, CordisDynamicRunMode, DynamicCordisInventoryPackage,
        DynamicCordisInventoryRow,
    };

    struct FakePort {
        rows: Mutex<Vec<CordisInventoryRow>>,
        inventory_calls: AtomicUsize,
        remove_ok: bool,
    }

    #[async_trait]
    impl CordisDynamicPort for FakePort {
        async fn stop(
            &self,
            _session_id: SessionId,
            _plugin_id: CordisDynamicPluginId,
        ) -> CordisActionResult {
            CordisActionResult::ok()
        }

        async fn remove(
            &self,
            _session_id: SessionId,
            _plugin_id: CordisDynamicPluginId,
        ) -> CordisActionResult {
            if self.remove_ok {
                CordisActionResult::ok()
            } else {
                CordisActionResult::error("remove failed")
            }
        }

        async fn inventory(&self) -> Result<Vec<CordisInventoryRow>, InventoryReadFailure> {
            self.inventory_calls.fetch_add(1, Ordering::SeqCst);
            Ok(self.rows.lock().expect("rows").clone())
        }
    }

    fn row() -> CordisInventoryRow {
        DynamicCordisInventoryRow {
            plugin_id: "plugin-1".into(),
            agent_id: SessionId::new("session-1"),
            packages: vec![DynamicCordisInventoryPackage {
                package_id: "pkg-1".into(),
                name: "Package".to_owned(),
                purpose: "purpose".to_owned(),
                has_host_half: true,
                has_client_half: false,
            }],
            current_package_id: None,
            next_package_id: None,
            active_run: None,
            latest_run: None,
        }
    }

    fn request(plugin_id: &str) -> DynamicCordisRunRequest {
        DynamicCordisRunRequest {
            request_id: ApprovalRequestId::new("approval-1"),
            agent_id: SessionId::new("session-1"),
            plugin_id: plugin_id.into(),
            package_id: "pkg-1".into(),
            mode: CordisDynamicRunMode::Run,
            name: "Package".to_owned(),
            purpose: "purpose".to_owned(),
            requires_approval: true,
        }
    }

    fn runtime(port: Arc<FakePort>) -> CordisClientRuntime {
        CordisClientRuntime::new(port, |_| {}, |_| {})
    }

    #[dsh_prelude::tokio::test(flavor = "current_thread")]
    async fn unknown_model_run_invalidates_but_known_run_does_not() {
        let port = Arc::new(FakePort {
            rows: Mutex::new(vec![row()]),
            inventory_calls: AtomicUsize::new(0),
            remove_ok: true,
        });
        let runtime = runtime(port.clone());
        runtime.start();
        dsh_prelude::tokio::task::yield_now().await;
        dsh_prelude::tokio::task::yield_now().await;
        let calls = port.inventory_calls.load(Ordering::SeqCst);
        runtime.on_request_run(&request("plugin-1"));
        dsh_prelude::tokio::task::yield_now().await;
        assert_eq!(port.inventory_calls.load(Ordering::SeqCst), calls);
        runtime.on_request_run(&request("missing"));
        dsh_prelude::tokio::task::yield_now().await;
        assert_eq!(port.inventory_calls.load(Ordering::SeqCst), calls + 1);
    }

    #[dsh_prelude::tokio::test(flavor = "current_thread")]
    async fn successful_remove_retires_before_the_authoritative_refresh() {
        let port = Arc::new(FakePort {
            rows: Mutex::new(vec![row()]),
            inventory_calls: AtomicUsize::new(0),
            remove_ok: true,
        });
        let runtime = runtime(port.clone());
        runtime.start();
        dsh_prelude::tokio::task::yield_now().await;
        dsh_prelude::tokio::task::yield_now().await;
        let result = runtime
            .remove_from_panel(SessionId::new("session-1"), "plugin-1".into())
            .await;
        assert!(result.is_ok());
        assert!(
            runtime
                .inventory()
                .snapshot()
                .removed
                .contains(&"plugin-1".into())
        );
    }
}
