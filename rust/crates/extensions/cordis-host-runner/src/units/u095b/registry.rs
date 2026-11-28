//! Process-local dynamic Plugin registry and its opaque identity mints.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use super::lifecycle::HostActivation;
use crate::units::u095c::types::{
    ApprovalRequestId, CordisDynamicPackageId, CordisDynamicPluginId, CordisDynamicPluginRunId,
    CordisDynamicRunMode, DynamicCordisActiveRun, DynamicCordisRenderFailure,
    DynamicCordisRunAttempt, SessionId,
};

/// Boxed asynchronous Host method exposed to this package's Client half.
pub type DynamicCordisHandler = Arc<
    dyn Fn(
            Value,
        ) -> Pin<
            Box<
                dyn Future<Output = Result<Value, crate::units::u095c::types::CordisErrorDetails>>
                    + Send,
            >,
        > + Send
        + Sync,
>;

/// One live activation and everything its teardown owns.
pub struct DynamicCordisRun {
    pub plugin_run_id: CordisDynamicPluginRunId,
    pub package_id: CordisDynamicPackageId,
    /// Host activation, absent for Client-only packages.
    pub fiber: Option<Arc<dyn HostActivation>>,
    /// Active Host methods. JavaScript-hosted methods are represented by the activation;
    /// native adapters may install closures here directly.
    pub handlers: BTreeMap<String, DynamicCordisHandler>,
    /// Method registration cleanup, drained exactly once by teardown.
    pub handler_disposers: Arc<Mutex<Vec<Box<dyn FnOnce() + Send>>>>,
    /// Runtime failures already sent to the owning Agent during this activation.
    pub reported_runtime_errors: BTreeSet<String>,
    /// Last render failure observed for this version's current run.
    pub render_failure: Option<DynamicCordisRenderFailure>,
    /// Approval whose transition started this run, when model-driven.
    pub started_for_request: Option<ApprovalRequestId>,
}

impl Clone for DynamicCordisRun {
    fn clone(&self) -> Self {
        Self {
            plugin_run_id: self.plugin_run_id.clone(),
            package_id: self.package_id.clone(),
            fiber: self.fiber.clone(),
            handlers: self.handlers.clone(),
            handler_disposers: self.handler_disposers.clone(),
            reported_runtime_errors: self.reported_runtime_errors.clone(),
            render_failure: self.render_failure.clone(),
            started_for_request: self.started_for_request.clone(),
        }
    }
}

impl std::fmt::Debug for DynamicCordisRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DynamicCordisRun")
            .field("plugin_run_id", &self.plugin_run_id)
            .field("package_id", &self.package_id)
            .field("handlers", &self.handlers.keys().collect::<Vec<_>>())
            .field("reported_runtime_errors", &self.reported_runtime_errors)
            .field("render_failure", &self.render_failure)
            .field("started_for_request", &self.started_for_request)
            .finish_non_exhaustive()
    }
}

impl DynamicCordisRun {
    pub fn new(
        plugin_run_id: CordisDynamicPluginRunId,
        package_id: CordisDynamicPackageId,
        started_for_request: Option<ApprovalRequestId>,
    ) -> Self {
        Self {
            plugin_run_id,
            package_id,
            fiber: None,
            handlers: BTreeMap::new(),
            handler_disposers: Arc::new(Mutex::new(Vec::new())),
            reported_runtime_errors: BTreeSet::new(),
            render_failure: None,
            started_for_request,
        }
    }

    pub fn drain_handler_disposers(&self) {
        let disposers = self
            .handler_disposers
            .lock()
            .expect("handler disposers poisoned")
            .drain(..)
            .collect::<Vec<_>>();
        for dispose in disposers {
            dispose();
        }
    }
}

/// One immutable package version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicCordisDefinition {
    pub package_id: CordisDynamicPackageId,
    pub name: String,
    pub purpose: String,
    pub host_code: Option<String>,
    pub client_code: Option<String>,
}

/// Stable plugin instance containing immutable package versions.
#[derive(Debug, Clone)]
pub struct DynamicCordisPlugin {
    pub plugin_id: CordisDynamicPluginId,
    pub session_id: SessionId,
    /// Versions in define order.
    pub packages: Vec<DynamicCordisDefinition>,
    /// Client-bearing Packages individually authorized by the user.
    pub approved_client_packages: BTreeSet<CordisDynamicPackageId>,
    /// Whether one user decision authorized future Package versions of this Plugin.
    pub client_version_updates_approved: bool,
    /// Last successfully activated version.
    pub current_package_id: Option<CordisDynamicPackageId>,
    /// Failed or in-progress target version.
    pub next_package_id: Option<CordisDynamicPackageId>,
    /// Current activation.
    pub run: Option<DynamicCordisRun>,
    /// Latest activation attempt, including approval and asynchronous failure state.
    pub latest_run: Option<DynamicCordisRunAttempt>,
}

impl DynamicCordisPlugin {
    pub fn new(plugin_id: CordisDynamicPluginId, session_id: SessionId) -> Self {
        Self {
            plugin_id,
            session_id,
            packages: Vec::new(),
            approved_client_packages: BTreeSet::new(),
            client_version_updates_approved: false,
            current_package_id: None,
            next_package_id: None,
            run: None,
            latest_run: None,
        }
    }

    pub fn package(&self, package_id: &CordisDynamicPackageId) -> Option<&DynamicCordisDefinition> {
        self.packages
            .iter()
            .find(|definition| &definition.package_id == package_id)
    }

    pub fn push_package(&mut self, definition: DynamicCordisDefinition) {
        self.packages.push(definition);
    }
}

/// One suspended model-driven activation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicCordisPendingRequest {
    pub agent_id: SessionId,
    pub plugin_id: CordisDynamicPluginId,
    pub package_id: CordisDynamicPackageId,
    pub plugin_run_id: CordisDynamicPluginRunId,
    pub mode: CordisDynamicRunMode,
    pub requires_approval: bool,
}

/// Plugin selection in a define request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum DynamicCordisPluginTarget {
    New {
        #[serde(rename = "idPrefix")]
        id_prefix: String,
    },
    Existing {
        #[serde(rename = "pluginId")]
        plugin_id: CordisDynamicPluginId,
    },
}

/// Source halves accepted by define.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicCordisSourceCode {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<String>,
}

/// Request accepted by `define`; it never crosses the Remote transport.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicCordisDefineRequest {
    pub session_id: SessionId,
    pub plugin: DynamicCordisPluginTarget,
    pub name: String,
    pub purpose: String,
    pub code: DynamicCordisSourceCode,
}

/// Successful `define` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisDefineReceipt {
    pub plugin_id: CordisDynamicPluginId,
    pub package_id: CordisDynamicPackageId,
    pub name: String,
    pub purpose: String,
    pub has_host_half: bool,
    pub has_client_half: bool,
}

/// Source-free modification context for an explicit `@pluginId` reference.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisReference {
    pub plugin_id: CordisDynamicPluginId,
    pub package_id: CordisDynamicPackageId,
    pub name: String,
    pub purpose: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_package_id: Option<CordisDynamicPackageId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_package_id: Option<CordisDynamicPackageId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_run: Option<DynamicCordisActiveRun>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_run: Option<DynamicCordisRunAttempt>,
}

/// Source-free immutable package summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisPackageSummary {
    pub package_id: CordisDynamicPackageId,
    pub name: String,
    pub purpose: String,
    pub has_host_half: bool,
    pub has_client_half: bool,
}

/// Source-free Plugin summary returned by layered self inspection.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisPluginInspection {
    #[serde(flatten)]
    pub reference: DynamicCordisReference,
    pub packages: Vec<DynamicCordisPackageSummary>,
}

/// Exact immutable Package metadata and source returned by explicit inspection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisPackageInspection {
    #[serde(flatten)]
    pub reference: DynamicCordisReference,
    pub code: DynamicCordisSourceCode,
}

/// Registry, identity mints, and pending approval index.
#[derive(Debug, Default)]
pub struct DynamicCordisRegistry {
    plugins: Vec<DynamicCordisPlugin>,
    pending_requests: Vec<(ApprovalRequestId, DynamicCordisPendingRequest)>,
    next_plugin: u64,
    next_package: u64,
    next_run: u64,
    next_approval: u64,
}

impl DynamicCordisRegistry {
    pub fn new() -> Self {
        Self {
            plugins: Vec::new(),
            pending_requests: Vec::new(),
            next_plugin: 1,
            next_package: 1,
            next_run: 1,
            next_approval: 1,
        }
    }

    /// Mint a semantic plugin ID without reusing a prior suffix.
    pub fn mint_plugin_id(&mut self, prefix: &str) -> CordisDynamicPluginId {
        loop {
            let id = CordisDynamicPluginId::new(format!("{prefix}-{}", self.next_plugin));
            self.next_plugin += 1;
            if self.plugins.iter().all(|plugin| plugin.plugin_id != id) {
                return id;
            }
        }
    }

    pub fn mint_package_id(&mut self) -> CordisDynamicPackageId {
        let id = CordisDynamicPackageId::new(format!("pkg-{}", self.next_package));
        self.next_package += 1;
        id
    }

    pub fn mint_plugin_run_id(&mut self) -> CordisDynamicPluginRunId {
        let id = CordisDynamicPluginRunId::new(format!("run-{}", self.next_run));
        self.next_run += 1;
        id
    }

    pub fn mint_approval_request_id(&mut self) -> ApprovalRequestId {
        let id = ApprovalRequestId::new(format!("approval-{}", self.next_approval));
        self.next_approval += 1;
        id
    }

    pub fn add(&mut self, plugin: DynamicCordisPlugin) {
        if let Some(index) = self
            .plugins
            .iter()
            .position(|candidate| candidate.plugin_id == plugin.plugin_id)
        {
            self.plugins[index] = plugin;
        } else {
            self.plugins.push(plugin);
        }
    }

    pub fn get(&self, id: &CordisDynamicPluginId) -> Option<&DynamicCordisPlugin> {
        self.plugins.iter().find(|plugin| &plugin.plugin_id == id)
    }

    pub fn get_mut(&mut self, id: &CordisDynamicPluginId) -> Option<&mut DynamicCordisPlugin> {
        self.plugins
            .iter_mut()
            .find(|plugin| &plugin.plugin_id == id)
    }

    pub fn delete(&mut self, id: &CordisDynamicPluginId) -> bool {
        let Some(index) = self
            .plugins
            .iter()
            .position(|plugin| &plugin.plugin_id == id)
        else {
            return false;
        };
        self.plugins.remove(index);
        true
    }

    /// All plugins in creation order.
    pub fn all(&self) -> Vec<&DynamicCordisPlugin> {
        self.plugins.iter().collect()
    }

    /// One session's plugins in creation order.
    pub fn of_session(&self, session_id: &str) -> Vec<&DynamicCordisPlugin> {
        self.plugins
            .iter()
            .filter(|plugin| plugin.session_id == session_id)
            .collect()
    }

    pub fn arm_request(&mut self, id: ApprovalRequestId, pending: DynamicCordisPendingRequest) {
        self.disarm_request(&id);
        self.pending_requests.push((id, pending));
    }

    pub fn peek_request(&self, id: &ApprovalRequestId) -> Option<&DynamicCordisPendingRequest> {
        self.pending_requests
            .iter()
            .find(|(request_id, _)| request_id == id)
            .map(|(_, pending)| pending)
    }

    pub fn claim_request(&mut self, id: &ApprovalRequestId) -> Option<DynamicCordisPendingRequest> {
        let index = self
            .pending_requests
            .iter()
            .position(|(request_id, _)| request_id == id)?;
        Some(self.pending_requests.remove(index).1)
    }

    pub fn disarm_request(&mut self, id: &ApprovalRequestId) {
        self.pending_requests
            .retain(|(request_id, _)| request_id != id);
    }

    pub fn pending_request_for(
        &self,
        plugin_id: &CordisDynamicPluginId,
    ) -> Option<ApprovalRequestId> {
        self.pending_requests
            .iter()
            .find(|(_, pending)| &pending.plugin_id == plugin_id)
            .map(|(request_id, _)| request_id.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_mints_match_the_typescript_prefixes_and_do_not_reuse_suffixes() {
        let mut registry = DynamicCordisRegistry::new();
        assert_eq!(registry.mint_plugin_id("dyn").as_str(), "dyn-1");
        assert_eq!(registry.mint_package_id().as_str(), "pkg-1");
        assert_eq!(registry.mint_plugin_run_id().as_str(), "run-1");
        assert_eq!(registry.mint_approval_request_id().as_str(), "approval-1");
    }

    #[test]
    fn pending_requests_are_first_answer_wins() {
        let mut registry = DynamicCordisRegistry::new();
        let id = ApprovalRequestId::new("approval-1");
        let pending = DynamicCordisPendingRequest {
            agent_id: "S".into(),
            plugin_id: "dyn-1".into(),
            package_id: "pkg-1".into(),
            plugin_run_id: "run-1".into(),
            mode: CordisDynamicRunMode::Run,
            requires_approval: true,
        };
        registry.arm_request(id.clone(), pending.clone());
        assert_eq!(registry.peek_request(&id), Some(&pending));
        assert_eq!(registry.claim_request(&id), Some(pending));
        assert_eq!(registry.claim_request(&id), None);
    }
}
