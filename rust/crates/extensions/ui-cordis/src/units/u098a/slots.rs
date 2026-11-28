//! Injected faces and the Package-owned `tool.view.cordis` slot vocabulary.

use std::collections::HashMap;
use std::sync::Arc;

use dsh_prelude::async_trait;
use serde::{Deserialize, Serialize};

use super::events::{
    ApprovalRequestId, CordisDynamicPackageId, CordisDynamicPluginId, CordisDynamicPluginRunId,
    CordisRunActivity, CordisRunFailure, CordisUserRunRequest, DynamicCordisLivePackage,
    DynamicCordisRenderFailure, SessionId,
};
use super::inventory::{CordisActionResult, CordisInventory, CordisInventorySnapshot};
use super::run_card_index::{CordisRunCardPointer, CordisRunCardStore};

/// Slot name shared by dynamic Package business-view registrations and Run cards.
pub const TOOL_VIEW_CORDIS_SLOT: &str = "tool.view.cordis";
/// Dynamic Client registrations use this key before the guard binds identity.
pub const SELF_ENTRY_KEY: &str = "self";

/// Owner currency delivered to a dynamic Package's business view.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisToolViewOwnerProps {
    pub plugin_id: CordisDynamicPluginId,
    pub package_id: CordisDynamicPackageId,
    pub plugin_run_id: CordisDynamicPluginRunId,
}

/// Static description of the keyed session-scoped child slot. The actual slot
/// registry is owned by `dsh-client-ui-slots`; this value is the exact contract
/// consumed at that integration boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CordisToolViewSlotDeclaration {
    pub name: &'static str,
    pub kind: &'static str,
    pub scope: &'static str,
}

pub const CORDIS_TOOL_VIEW_SLOT: CordisToolViewSlotDeclaration = CordisToolViewSlotDeclaration {
    name: TOOL_VIEW_CORDIS_SLOT,
    kind: "keyed",
    scope: "session",
};

/// Cancellation handle returned by an observable subscription.
pub type Unsubscribe = Box<dyn FnOnce() + Send>;

/// Bare observable contract used by the slot renderer before it binds framework hooks.
pub trait HostObservable<T>: Send + Sync {
    fn snapshot(&self) -> T;
    fn subscribe(&self, listener: Arc<dyn Fn() + Send + Sync>) -> Unsubscribe;
}

impl HostObservable<CordisInventorySnapshot> for CordisInventory {
    fn snapshot(&self) -> CordisInventorySnapshot {
        CordisInventory::snapshot(self)
    }

    fn subscribe(&self, listener: Arc<dyn Fn() + Send + Sync>) -> Unsubscribe {
        let subscription = CordisInventory::subscribe(self, listener);
        Box::new(move || drop(subscription))
    }
}

impl HostObservable<HashMap<String, CordisRunCardPointer>> for CordisRunCardStore {
    fn snapshot(&self) -> HashMap<String, CordisRunCardPointer> {
        CordisRunCardStore::snapshot(self)
    }

    fn subscribe(&self, listener: Arc<dyn Fn() + Send + Sync>) -> Unsubscribe {
        let subscription = CordisRunCardStore::subscribe(self, listener);
        Box::new(move || drop(subscription))
    }
}

/// Live facts used by the read-only Define card.
pub struct CordisCardFace {
    pub inventory: Arc<dyn HostObservable<CordisInventorySnapshot>>,
    pub loaded: Arc<dyn HostObservable<Vec<DynamicCordisLivePackage>>>,
}

/// Live facts used by the Run card and its business-view ownership index.
pub struct CordisRunCardFace {
    pub inventory: Arc<dyn HostObservable<CordisInventorySnapshot>>,
    pub loaded: Arc<dyn HostObservable<Vec<DynamicCordisLivePackage>>>,
    pub run_cards: Arc<dyn HostObservable<HashMap<String, CordisRunCardPointer>>>,
    pub active_runs: Arc<dyn HostObservable<HashMap<CordisDynamicPluginId, CordisRunActivity>>>,
    pub on_observe_run_card: Arc<dyn Fn(CordisRunCardPointer) + Send + Sync>,
}

/// Frame-wide panel state and lifecycle verbs.
#[async_trait]
pub trait CordisPanelFace: Send + Sync {
    async fn approve(&self, request_id: ApprovalRequestId, approve_future_versions: bool);
    async fn decline(&self, request_id: ApprovalRequestId);
    async fn run(&self, request: CordisUserRunRequest);
    async fn stop(
        &self,
        session_id: SessionId,
        plugin_id: CordisDynamicPluginId,
    ) -> CordisActionResult;
    async fn remove(
        &self,
        session_id: SessionId,
        plugin_id: CordisDynamicPluginId,
    ) -> CordisActionResult;
    fn refresh(&self);
}

/// Reactive facts consumed by the frame-wide panel.
pub struct CordisPanelHooks {
    pub inventory: Arc<dyn HostObservable<CordisInventorySnapshot>>,
    pub active_runs: Arc<dyn HostObservable<HashMap<CordisDynamicPluginId, CordisRunActivity>>>,
    pub run_errors: Arc<dyn HostObservable<HashMap<CordisDynamicPluginId, CordisRunFailure>>>,
    pub render_failures:
        Arc<dyn HostObservable<HashMap<CordisDynamicPluginId, DynamicCordisRenderFailure>>>,
    pub loaded: Arc<dyn HostObservable<Vec<DynamicCordisLivePackage>>>,
}
