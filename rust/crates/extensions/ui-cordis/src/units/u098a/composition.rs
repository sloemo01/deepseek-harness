//! Client composition behavior independent of the slot-registry integration seam.

use std::sync::Arc;

use super::events::{CordisDynamicPluginId, DynamicCordisRunRequest, SessionId};
use super::inventory::{
    CordisActionResult, CordisDynamicPort, CordisInventory, CordisInventoryRow,
    CordisInventorySubscription, InventoryReadFailure, create_cordis_inventory,
};
use super::run_card_index::CordisRunCardRegistry;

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
