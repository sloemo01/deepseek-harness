//! Dynamic Cordis Plugin service: immutable package definitions, one active run per Plugin,
//! human-approved Client activation, and Host/Client invocation.

use serde::Serialize;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;

use super::inspect::CordisInspectRegistryService;
use super::lifecycle::{
    HostActivation, ServiceDirectory, missing_services, startup_failure_details,
};
use super::registry::{
    DynamicCordisDefineReceipt, DynamicCordisDefineRequest, DynamicCordisDefinition,
    DynamicCordisPackageInspection, DynamicCordisPackageSummary, DynamicCordisPendingRequest,
    DynamicCordisPlugin, DynamicCordisPluginInspection, DynamicCordisPluginTarget,
    DynamicCordisReference, DynamicCordisRegistry, DynamicCordisRun,
};
use super::runtime::{
    AgentDirectory, AgentHandle, CancellationToken, EventSink, NoAgents, UserMessage, emit_json,
};
use crate::units::u095c::sandbox::{NodeSandboxActivation, SandboxHalf, precheck_code};
use crate::units::u095c::types::*;

/// Runner configuration with TypeScript defaults applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunnerConfig {
    pub vm_timeout_ms: u64,
    pub client_inspect_timeout_ms: u64,
}

impl Default for RunnerConfig {
    fn default() -> Self {
        Self {
            vm_timeout_ms: 5000,
            client_inspect_timeout_ms: 10_000,
        }
    }
}

impl RunnerConfig {
    pub fn new(
        vm_timeout_ms: Option<u64>,
        client_inspect_timeout_ms: Option<u64>,
    ) -> Result<Self, String> {
        let mut config = Self::default();
        if let Some(value) = vm_timeout_ms {
            if value < 1 {
                return Err("vmTimeoutMs must be at least 1".into());
            }
            config.vm_timeout_ms = value;
        }
        if let Some(value) = client_inspect_timeout_ms {
            if !(1..=2_147_483_647_u64).contains(&value) {
                return Err(
                    "clientInspectTimeoutMs must be an integer from 1 through 2147483647".into(),
                );
            }
            config.client_inspect_timeout_ms = value;
        }
        Ok(config)
    }
}

/// Host-only snapshot consumed by inspect and tool result rendering.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisSnapshotRow {
    pub plugin_id: CordisDynamicPluginId,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_package_id: Option<CordisDynamicPackageId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_package_id: Option<CordisDynamicPackageId>,
    pub packages: Vec<DynamicCordisPackageSummary>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub active_run: Option<DynamicCordisSnapshotRun>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_run: Option<DynamicCordisRunAttempt>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisSnapshotRun {
    pub plugin_run_id: CordisDynamicPluginRunId,
    pub package_id: CordisDynamicPackageId,
    /// Host fiber/activation, available to same-process snapshot readers but never serialized.
    #[serde(skip)]
    pub fiber: Option<Arc<dyn HostActivation>>,
    pub handlers: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub render_failure: Option<DynamicCordisRenderFailure>,
}

impl std::fmt::Debug for DynamicCordisSnapshotRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DynamicCordisSnapshotRun")
            .field("plugin_run_id", &self.plugin_run_id)
            .field("package_id", &self.package_id)
            .field("handlers", &self.handlers)
            .field("render_failure", &self.render_failure)
            .finish_non_exhaustive()
    }
}

/// Errors thrown synchronously by define and exact-read methods.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct DynamicCordisError {
    pub message: String,
}

impl DynamicCordisError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

/// Launcher seam for one sandbox-produced host half.
#[async_trait]
pub trait HostHalfLauncher: Send + Sync {
    async fn start(
        &self,
        plugin_id: &CordisDynamicPluginId,
        host_code: &str,
        vm_timeout_ms: u64,
        available_services: Vec<String>,
    ) -> Result<Arc<dyn HostActivation>, CordisErrorDetails>;
}

struct NodeActivationAdapter {
    activation: Arc<NodeSandboxActivation>,
}

#[async_trait]
impl HostActivation for NodeActivationAdapter {
    fn inject(&self) -> Vec<String> {
        self.activation.metadata.inject.clone()
    }
    fn has_method(&self, method: &str) -> bool {
        self.activation.has_method(method)
    }
    fn methods(&self) -> Vec<String> {
        self.activation.methods()
    }
    async fn invoke(&self, method: &str, args: Value) -> Result<Value, CordisErrorDetails> {
        self.activation
            .invoke(method, args)
            .await
            .map_err(|error| error.details())
    }
    async fn dispose(&self) {
        self.activation.dispose().await;
    }
}

/// Production launcher backed by the versioned Node/vm compatibility sandbox.
pub struct NodeHostHalfLauncher;

#[async_trait]
impl HostHalfLauncher for NodeHostHalfLauncher {
    async fn start(
        &self,
        plugin_id: &CordisDynamicPluginId,
        host_code: &str,
        vm_timeout_ms: u64,
        available_services: Vec<String>,
    ) -> Result<Arc<dyn HostActivation>, CordisErrorDetails> {
        let activation = NodeSandboxActivation::evaluate(
            host_code,
            plugin_id.as_str(),
            vm_timeout_ms,
            available_services,
        )
        .await
        .map_err(|error| startup_failure_details(error.details()))?;
        Ok(Arc::new(NodeActivationAdapter { activation }))
    }
}

#[derive(Clone)]
struct ActivationPlan {
    plugin: DynamicCordisPlugin,
    definition: DynamicCordisDefinition,
    mode: CordisDynamicRunMode,
}

struct PlanError {
    response: DynamicCordisRunResponse,
}

/// Dynamic Plugin registry and Host-half lifecycle service.
pub struct DynamicCordisRunnerService {
    registry: Mutex<DynamicCordisRegistry>,
    pub inspect_registry: CordisInspectRegistryService,
    launcher: Arc<dyn HostHalfLauncher>,
    events: Arc<dyn EventSink>,
    services: Arc<dyn ServiceDirectory>,
    agents: Arc<dyn AgentDirectory>,
    config: RunnerConfig,
    starting: Mutex<HashMap<String, Arc<dsh_prelude::tokio::sync::Mutex<()>>>>,
}

impl DynamicCordisRunnerService {
    pub fn new(
        config: RunnerConfig,
        launcher: Arc<dyn HostHalfLauncher>,
        events: Arc<dyn EventSink>,
        services: Arc<dyn ServiceDirectory>,
        agents: Arc<dyn AgentDirectory>,
        client_available: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Self {
        Self {
            registry: Mutex::new(DynamicCordisRegistry::new()),
            inspect_registry: CordisInspectRegistryService::new(
                config.client_inspect_timeout_ms,
                events.clone(),
                client_available,
            ),
            launcher,
            events,
            services,
            agents,
            config,
            starting: Mutex::new(HashMap::new()),
        }
    }

    pub fn with_defaults(events: Arc<dyn EventSink>, services: Arc<dyn ServiceDirectory>) -> Self {
        Self::new(
            RunnerConfig::default(),
            Arc::new(NodeHostHalfLauncher),
            events,
            services,
            Arc::new(NoAgents),
            Arc::new(|| true),
        )
    }

    fn lock_registry(&self) -> std::sync::MutexGuard<'_, DynamicCordisRegistry> {
        self.registry
            .lock()
            .expect("dynamic cordis registry poisoned")
    }

    /// Define a new Plugin's first Package or append a Package to an existing Plugin.
    pub fn define(
        &self,
        request: DynamicCordisDefineRequest,
    ) -> Result<DynamicCordisDefineReceipt, DynamicCordisError> {
        let name = request.name.trim().to_owned();
        let purpose = request.purpose.trim().to_owned();
        if name.is_empty() {
            return Err(DynamicCordisError::new(
                "cordis_define needs a non-empty `name`",
            ));
        }
        if purpose.is_empty() {
            return Err(DynamicCordisError::new(
                "cordis_define needs a non-empty `purpose`",
            ));
        }
        if request.code.host.is_none() && request.code.client.is_none() {
            return Err(DynamicCordisError::new(
                "cordis_define needs `code.host`, `code.client`, or both",
            ));
        }
        if let Some(host) = &request.code.host {
            precheck_code(host, SandboxHalf::Host)
                .map_err(|error| DynamicCordisError::new(error.to_string()))?;
        }
        if let Some(client) = &request.code.client {
            precheck_code(client, SandboxHalf::Client)
                .map_err(|error| DynamicCordisError::new(error.to_string()))?;
        }

        let mut registry = self.lock_registry();
        let plugin_id = match &request.plugin {
            DynamicCordisPluginTarget::New { id_prefix } => {
                let prefix = id_prefix.trim();
                if !prefix.chars().all(|c| c.is_ascii_lowercase())
                    || !(3..=6).contains(&prefix.len())
                {
                    return Err(DynamicCordisError::new(
                        "cordis_define `plugin.idPrefix` must contain 3–6 lowercase English letters",
                    ));
                }
                let plugin_id = registry.mint_plugin_id(prefix);
                registry.add(DynamicCordisPlugin::new(
                    plugin_id.clone(),
                    request.session_id.clone(),
                ));
                plugin_id
            }
            DynamicCordisPluginTarget::Existing { plugin_id } => {
                let valid = registry
                    .get(plugin_id)
                    .is_some_and(|plugin| plugin.session_id == request.session_id);
                if !valid {
                    return Err(DynamicCordisError::new(missing_plugin_message(plugin_id)));
                }
                plugin_id.clone()
            }
        };
        let package_id = registry.mint_package_id();
        let definition = DynamicCordisDefinition {
            package_id: package_id.clone(),
            name: name.clone(),
            purpose: purpose.clone(),
            host_code: request.code.host,
            client_code: request.code.client,
        };
        let receipt = DynamicCordisDefineReceipt {
            plugin_id: plugin_id.clone(),
            package_id: package_id.clone(),
            name,
            purpose,
            has_host_half: definition.host_code.is_some(),
            has_client_half: definition.client_code.is_some(),
        };
        registry
            .get_mut(&plugin_id)
            .expect("plugin inserted or checked")
            .push_package(definition);
        Ok(receipt)
    }

    fn owned(
        &self,
        agent: &AgentHandle,
        plugin_id: &CordisDynamicPluginId,
    ) -> Option<DynamicCordisPlugin> {
        self.lock_registry()
            .get(plugin_id)
            .filter(|plugin| plugin.session_id == agent.id)
            .cloned()
    }

    /// Remove a Plugin, its active run, and all immutable Packages.
    pub async fn undefine(
        &self,
        agent: &AgentHandle,
        plugin_id: &CordisDynamicPluginId,
    ) -> DynamicCordisUndefineReceipt {
        let Some(plugin) = self.owned(agent, plugin_id) else {
            return DynamicCordisUndefineReceipt::missing(missing_plugin_message(plugin_id));
        };
        let was_running = plugin.run.is_some();
        self.cancel_pending(
            plugin_id,
            &format!("dynamic plugin \"{plugin_id}\" was removed before approval"),
        );
        if was_running {
            self.retract(plugin_id).await;
        }
        self.lock_registry().delete(plugin_id);
        DynamicCordisUndefineReceipt::ok(was_running)
    }

    pub async fn undefine_from_panel(
        &self,
        agent: &AgentHandle,
        plugin_id: &CordisDynamicPluginId,
    ) -> DynamicCordisUndefineReceipt {
        let result = self.undefine(agent, plugin_id).await;
        if result.is_ok() {
            self.inject_user_context(
                agent,
                format!("The user removed Cordis Plugin {plugin_id} and all of its Packages. The Plugin no longer exists."),
            );
        }
        result
    }

    /// Start or update one Package for a model tool call.
    pub async fn run(
        &self,
        agent: &AgentHandle,
        plugin_id: CordisDynamicPluginId,
        package_id: CordisDynamicPackageId,
        mode: CordisDynamicRunMode,
        signal: Option<CancellationToken>,
    ) -> DynamicCordisRunResponse {
        let plan = match self.resolve_plan(agent, &plugin_id, &package_id, mode, false) {
            Ok(plan) => plan,
            Err(error) => return error.response,
        };
        if signal.is_some_and(|signal| signal.is_aborted()) {
            return DynamicCordisRunResponse::err(
                DynamicCordisRunFailureReason::Cancelled,
                format!(
                    "the run request for dynamic plugin \"{plugin_id}\" was cancelled before activation"
                ),
            );
        }
        if self
            .lock_registry()
            .pending_request_for(&plugin_id)
            .is_some()
        {
            return DynamicCordisRunResponse::err(
                DynamicCordisRunFailureReason::TransitionInFlight,
                format!("dynamic plugin \"{plugin_id}\" already has a pending run request"),
            );
        }
        let attempt = self.create_attempt(&plan);
        {
            let mut registry = self.lock_registry();
            if let Some(plugin) = registry.get_mut(&plugin_id) {
                plugin.next_package_id = Some(package_id.clone());
                plugin.latest_run = Some(attempt.clone());
            }
        }
        if plan.definition.client_code.is_none() {
            let started = self
                .activate(plan.clone(), None, false, attempt.clone())
                .await;
            if started.is_ok() {
                return self.run_response(&plan.plugin, &started);
            }
            self.fail_attempt(
                &plugin_id,
                &attempt.plugin_run_id,
                CordisRunPhase::HostLoad,
                &started.error_details(),
            );
            return DynamicCordisRunResponse::err_details(
                DynamicCordisRunFailureReason::HostHalfFailed,
                &started.error_details(),
            );
        }

        let request_id = self.lock_registry().mint_approval_request_id();
        let requires_approval = !plan.plugin.client_version_updates_approved
            && !plan.plugin.approved_client_packages.contains(&package_id);
        {
            let mut registry = self.lock_registry();
            if let Some(plugin) = registry.get_mut(&plugin_id) {
                if let Some(latest) = &mut plugin.latest_run {
                    latest.approval_request_id = Some(request_id.clone());
                    latest.requires_approval = Some(requires_approval);
                    latest.status = if requires_approval {
                        CordisRunStatus::AwaitingApproval
                    } else {
                        CordisRunStatus::StartingHost
                    };
                }
            }
            registry.arm_request(
                request_id.clone(),
                DynamicCordisPendingRequest {
                    agent_id: agent.id.clone(),
                    plugin_id: plugin_id.clone(),
                    package_id: package_id.clone(),
                    plugin_run_id: attempt.plugin_run_id.clone(),
                    mode,
                    requires_approval,
                },
            );
        }
        emit_json(
            self.events.as_ref(),
            "cordis/request-run",
            &DynamicCordisRunRequest {
                request_id: request_id.clone(),
                agent_id: agent.id.clone(),
                plugin_id: plugin_id.clone(),
                package_id: package_id.clone(),
                mode,
                name: plan.definition.name.clone(),
                purpose: plan.definition.purpose.clone(),
                requires_approval,
            },
        );
        DynamicCordisRunResponse::ok(
            if requires_approval {
                DynamicCordisRunSuccessStatus::AwaitingApproval
            } else {
                DynamicCordisRunSuccessStatus::Starting
            },
            plugin_id,
            package_id.clone(),
            attempt.plugin_run_id,
            Vec::new(),
            None,
            plan.plugin.current_package_id,
            Some(package_id),
            mode,
        )
    }

    /// Start Host code for an approved request or a direct panel gesture.
    pub async fn run_host_half(
        &self,
        agent: &AgentHandle,
        plugin_id: CordisDynamicPluginId,
        package_id: CordisDynamicPackageId,
        mode: CordisDynamicRunMode,
        request_id: Option<ApprovalRequestId>,
        approve_future_versions: bool,
    ) -> DynamicCordisHostHalfResult {
        let plan =
            match self.resolve_plan(agent, &plugin_id, &package_id, mode, request_id.is_none()) {
                Ok(plan) => plan,
                Err(error) => {
                    let message = match error.response {
                        DynamicCordisRunResponse::Err { message, .. } => message,
                        _ => unreachable!(),
                    };
                    return DynamicCordisHostHalfResult::err_message(message);
                }
            };
        let mut attempt;
        if let Some(request_id) = request_id.clone() {
            let pending = self.lock_registry().peek_request(&request_id).cloned();
            let Some(pending) = pending.filter(|pending| {
                pending.plugin_id == plugin_id
                    && pending.package_id == package_id
                    && pending.mode == mode
            }) else {
                return DynamicCordisHostHalfResult::err_message(format!(
                    "run request \"{request_id}\" does not authorize {plugin_id}/{package_id}"
                ));
            };
            let Some(latest) = plan.plugin.latest_run.clone() else {
                return DynamicCordisHostHalfResult::err_message(format!(
                    "run request \"{request_id}\" no longer identifies the latest run of {plugin_id}"
                ));
            };
            let expected = if pending.requires_approval {
                CordisRunStatus::AwaitingApproval
            } else {
                CordisRunStatus::StartingHost
            };
            if latest.plugin_run_id != pending.plugin_run_id
                || (latest.status != expected
                    && (pending.requires_approval
                        || latest.status != CordisRunStatus::ClientPending))
            {
                return DynamicCordisHostHalfResult::err_message(format!(
                    "run request \"{request_id}\" no longer identifies the latest run of {plugin_id}"
                ));
            }
            attempt = latest;
            if pending.requires_approval {
                let mut registry = self.lock_registry();
                if let Some(plugin) = registry.get_mut(&plugin_id) {
                    plugin.approved_client_packages.insert(package_id.clone());
                    if approve_future_versions {
                        plugin.client_version_updates_approved = true;
                    }
                }
            }
        } else {
            if let Some(pending) = self.lock_registry().pending_request_for(&plugin_id) {
                return DynamicCordisHostHalfResult::err_message(format!(
                    "dynamic plugin \"{plugin_id}\" has pending run request {pending}"
                ));
            }
            let attached = if plan
                .plugin
                .run
                .as_ref()
                .is_some_and(|run| run.package_id == package_id)
                && plan.plugin.latest_run.as_ref().is_some_and(|latest| {
                    Some(&latest.plugin_run_id)
                        == plan.plugin.run.as_ref().map(|run| &run.plugin_run_id)
                }) {
                plan.plugin.latest_run.clone()
            } else {
                None
            };
            attempt = attached
                .clone()
                .unwrap_or_else(|| self.create_attempt(&plan));
            if attached.is_none() {
                let mut registry = self.lock_registry();
                if let Some(plugin) = registry.get_mut(&plugin_id) {
                    plugin.next_package_id = Some(package_id.clone());
                    plugin.latest_run = Some(attempt.clone());
                }
            }
            if plan.definition.client_code.is_some() {
                let mut registry = self.lock_registry();
                if let Some(plugin) = registry.get_mut(&plugin_id) {
                    plugin.approved_client_packages.insert(package_id.clone());
                }
            }
        }
        let attaching = plan
            .plugin
            .run
            .as_ref()
            .is_some_and(|run| run.plugin_run_id == attempt.plugin_run_id);
        if !attaching {
            attempt.status = CordisRunStatus::StartingHost;
            if attempt.host.status != CordisHalfLifecycle::Absent {
                attempt.host = CordisHalfState::pending();
            }
            self.replace_latest_attempt(&plugin_id, &attempt);
        }
        let started = self
            .activate(plan, request_id, attaching, attempt.clone())
            .await;
        if !started.is_ok() {
            self.fail_attempt(
                &plugin_id,
                &attempt.plugin_run_id,
                CordisRunPhase::HostLoad,
                &started.error_details(),
            );
        }
        started
    }

    /// Fetch Client code for the exact active run.
    pub fn get_client_code(
        &self,
        agent: &AgentHandle,
        plugin_id: &CordisDynamicPluginId,
        plugin_run_id: &CordisDynamicPluginRunId,
    ) -> Result<DynamicCordisClientSource, DynamicCordisError> {
        let Some(plugin) = self.owned(agent, plugin_id) else {
            return Err(DynamicCordisError::new(missing_plugin_message(plugin_id)));
        };
        let Some(run) = plugin
            .run
            .clone()
            .filter(|run| &run.plugin_run_id == plugin_run_id)
        else {
            return Err(DynamicCordisError::new(format!(
                "dynamic plugin \"{plugin_id}\" is not running activation \"{plugin_run_id}\""
            )));
        };
        let definition = plugin.package(&run.package_id);
        let Some(client_code) = definition.and_then(|definition| definition.client_code.clone())
        else {
            return Err(DynamicCordisError::new(format!(
                "package \"{}\" has no Client half",
                run.package_id
            )));
        };
        Ok(DynamicCordisClientSource {
            code: client_code,
            name: definition.expect("package checked").name.clone(),
            plugin_id: plugin_id.clone(),
            package_id: run.package_id,
            plugin_run_id: plugin_run_id.clone(),
        })
    }

    /// Resolve one model-driven Client activation request; first valid answer wins.
    pub async fn resolve_request_run(
        &self,
        request_id: &ApprovalRequestId,
        resolution: DynamicCordisRunResolution,
    ) -> DynamicCordisResolveAck {
        let Some(pending) = self.lock_registry().peek_request(request_id).cloned() else {
            return DynamicCordisResolveAck { accepted: false };
        };
        let plugin = self.lock_registry().get(&pending.plugin_id).cloned();
        match &resolution {
            DynamicCordisRunResolution::Ok { plugin_run_id, .. }
                if plugin
                    .as_ref()
                    .and_then(|p| p.run.as_ref())
                    .is_none_or(|run| &run.plugin_run_id != plugin_run_id) =>
            {
                return DynamicCordisResolveAck { accepted: false };
            }
            DynamicCordisRunResolution::Err {
                plugin_run_id: Some(plugin_run_id),
                ..
            } if plugin
                .as_ref()
                .and_then(|p| p.run.as_ref())
                .is_none_or(|run| &run.plugin_run_id != plugin_run_id) =>
            {
                return DynamicCordisResolveAck { accepted: false };
            }
            _ => {}
        }
        self.lock_registry().claim_request(request_id);
        let settled = self
            .settle_activation(
                &pending.plugin_id,
                resolution.clone(),
                Some(request_id.clone()),
            )
            .await;
        let outcome = if !pending.requires_approval {
            Some(RequestRunOutcome::Completed)
        } else {
            None
        };
        self.announce_resolved(request_id, &resolution, outcome);
        self.steer_run_outcome(&pending, &settled);
        DynamicCordisResolveAck { accepted: true }
    }

    /// Settle a direct panel run after this page loaded or failed its Client half.
    pub async fn settle_user_run(
        &self,
        agent: &AgentHandle,
        plugin_id: CordisDynamicPluginId,
        resolution: DynamicCordisRunResolution,
    ) -> DynamicCordisRunResponse {
        if self.owned(agent, &plugin_id).is_none() {
            return DynamicCordisRunResponse::err(
                DynamicCordisRunFailureReason::PluginMissing,
                missing_plugin_message(&plugin_id),
            );
        }
        let settled = self.settle_activation(&plugin_id, resolution, None).await;
        self.inject_user_run_outcome(agent, &plugin_id, &settled);
        settled
    }

    /// Stop the active run while retaining every Package version.
    pub async fn stop(
        &self,
        agent: &AgentHandle,
        plugin_id: &CordisDynamicPluginId,
    ) -> DynamicCordisStopResponse {
        let Some(plugin) = self.owned(agent, plugin_id) else {
            return DynamicCordisStopResponse::err(
                DynamicCordisStopFailureReason::PluginMissing,
                missing_plugin_message(plugin_id),
            );
        };
        let pending = self.lock_registry().pending_request_for(plugin_id);
        if plugin.run.is_none() && pending.is_none() {
            return DynamicCordisStopResponse::err(
                DynamicCordisStopFailureReason::NotRunning,
                format!("dynamic plugin \"{plugin_id}\" is not running"),
            );
        }
        if pending.is_some() {
            self.cancel_pending(
                plugin_id,
                &format!("dynamic plugin \"{plugin_id}\" was stopped before approval"),
            );
        }
        if plugin.run.is_some() {
            self.retract(plugin_id).await;
        }
        let mut registry = self.lock_registry();
        if let Some(plugin) = registry.get_mut(plugin_id) {
            if let Some(latest) = &mut plugin.latest_run {
                latest.status = CordisRunStatus::Stopped;
                if latest.host.status != CordisHalfLifecycle::Absent {
                    latest.host = CordisHalfState::new(CordisHalfLifecycle::Stopped);
                }
                if latest.client.status != CordisHalfLifecycle::Absent {
                    latest.client = CordisHalfState::new(CordisHalfLifecycle::Stopped);
                }
            }
        }
        DynamicCordisStopResponse::ok()
    }

    pub async fn stop_from_panel(
        &self,
        agent: &AgentHandle,
        plugin_id: &CordisDynamicPluginId,
    ) -> DynamicCordisStopResponse {
        let result = self.stop(agent, plugin_id).await;
        if !result.is_ok() {
            return result;
        }
        let current = self
            .owned(agent, plugin_id)
            .and_then(|plugin| plugin.current_package_id)
            .map_or_else(|| "none".into(), |id| id.to_string());
        self.inject_user_context(
            agent,
            format!("The user stopped Cordis Plugin {plugin_id}. Its Packages remain defined; currentPackageId is {current}."),
        );
        result
    }

    /// Dispose every live Host activation and settle outstanding inspect traffic. This is the
    /// explicit native analogue of disposing the runner's `cordis-dynamic` fiber group.
    pub async fn dispose(&self) {
        let plugin_ids = self
            .lock_registry()
            .all()
            .into_iter()
            .map(|plugin| plugin.plugin_id.clone())
            .collect::<Vec<_>>();
        for plugin_id in plugin_ids {
            self.retract(&plugin_id).await;
        }
        self.inspect_registry.dispose();
    }

    pub fn sync_inspect_manifest(
        &self,
        providers: &[CordisInspectProviderManifest],
    ) -> Result<(), String> {
        self.inspect_registry.sync_client_manifest(providers)
    }

    pub fn resolve_inspect_query(
        &self,
        agent_id: &SessionId,
        request_id: &CordisInspectRequestId,
        resolution: CordisInspectQueryResolution,
    ) -> CordisInspectResolveAck {
        self.inspect_registry
            .resolve_client_query(agent_id, request_id, resolution)
    }

    /// Frame-wide source-free inventory, grouped as one row per stable Plugin.
    pub fn inventory(&self) -> Vec<DynamicCordisInventoryRow> {
        self.lock_registry()
            .all()
            .into_iter()
            .map(|plugin| DynamicCordisInventoryRow {
                plugin_id: plugin.plugin_id.clone(),
                agent_id: plugin.session_id.clone(),
                packages: plugin.packages.iter().map(inventory_package).collect(),
                current_package_id: plugin.current_package_id.clone(),
                next_package_id: plugin.next_package_id.clone(),
                active_run: plugin.run.as_ref().map(active_run),
                latest_run: plugin.latest_run.clone(),
            })
            .collect()
    }

    /// One Session's Host-rich state for inspection and result rendering.
    pub fn snapshot(&self, agent: &AgentHandle) -> Vec<DynamicCordisSnapshotRow> {
        self.lock_registry()
            .of_session(&agent.id)
            .into_iter()
            .map(|plugin| DynamicCordisSnapshotRow {
                plugin_id: plugin.plugin_id.clone(),
                current_package_id: plugin.current_package_id.clone(),
                next_package_id: plugin.next_package_id.clone(),
                packages: plugin.packages.iter().map(package_summary).collect(),
                active_run: plugin.run.as_ref().map(|run| DynamicCordisSnapshotRun {
                    plugin_run_id: run.plugin_run_id.clone(),
                    package_id: run.package_id.clone(),
                    fiber: run.fiber.clone(),
                    handlers: run
                        .fiber
                        .as_ref()
                        .map(|fiber| {
                            let mut handlers = run.handlers.keys().cloned().collect::<Vec<_>>();
                            for method in fiber.methods() {
                                if !handlers.contains(&method) {
                                    handlers.push(method);
                                }
                            }
                            handlers
                        })
                        .unwrap_or_else(|| run.handlers.keys().cloned().collect()),
                    render_failure: run.render_failure.clone(),
                }),
                latest_run: plugin.latest_run.clone(),
            })
            .collect()
    }

    /// Source-free context for an explicit `@pluginId` user gesture.
    pub fn reference(
        &self,
        agent: &AgentHandle,
        plugin_id: &CordisDynamicPluginId,
    ) -> Option<DynamicCordisReference> {
        let plugin = self.owned(agent, plugin_id)?;
        let package_id = plugin
            .next_package_id
            .clone()
            .or_else(|| plugin.current_package_id.clone())
            .or_else(|| {
                plugin
                    .packages
                    .last()
                    .map(|definition| definition.package_id.clone())
            })?;
        let definition = plugin.package(&package_id)?;
        Some(DynamicCordisReference {
            plugin_id: plugin_id.clone(),
            package_id,
            name: definition.name.clone(),
            purpose: definition.purpose.clone(),
            current_package_id: plugin.current_package_id.clone(),
            next_package_id: plugin.next_package_id.clone(),
            active_run: plugin.run.as_ref().map(active_run),
            latest_run: plugin.latest_run.clone(),
        })
    }

    pub fn list_plugins(
        &self,
        agent: &AgentHandle,
    ) -> Result<Vec<DynamicCordisPluginInspection>, DynamicCordisError> {
        let ids = self
            .lock_registry()
            .of_session(&agent.id)
            .into_iter()
            .map(|plugin| plugin.plugin_id.clone())
            .collect::<Vec<_>>();
        ids.into_iter()
            .map(|plugin_id| self.inspect_plugin(agent, &plugin_id))
            .collect()
    }

    pub fn inspect_plugin(
        &self,
        agent: &AgentHandle,
        plugin_id: &CordisDynamicPluginId,
    ) -> Result<DynamicCordisPluginInspection, DynamicCordisError> {
        let Some(plugin) = self.owned(agent, plugin_id) else {
            return Err(DynamicCordisError::new(missing_plugin_message(plugin_id)));
        };
        let Some(reference) = self.reference(agent, plugin_id) else {
            return Err(DynamicCordisError::new(format!(
                "dynamic plugin \"{plugin_id}\" has no package"
            )));
        };
        Ok(DynamicCordisPluginInspection {
            reference,
            packages: plugin.packages.iter().map(package_summary).collect(),
        })
    }

    pub fn inspect_package(
        &self,
        agent: &AgentHandle,
        plugin_id: &CordisDynamicPluginId,
        package_id: &CordisDynamicPackageId,
    ) -> Result<DynamicCordisPackageInspection, DynamicCordisError> {
        let Some(plugin) = self.owned(agent, plugin_id) else {
            return Err(DynamicCordisError::new(missing_plugin_message(plugin_id)));
        };
        let Some(definition) = plugin.package(package_id) else {
            return Err(DynamicCordisError::new(format!(
                "dynamic package \"{package_id}\" does not exist on plugin \"{plugin_id}\""
            )));
        };
        let reference = DynamicCordisReference {
            plugin_id: plugin_id.clone(),
            package_id: package_id.clone(),
            name: definition.name.clone(),
            purpose: definition.purpose.clone(),
            current_package_id: plugin.current_package_id.clone(),
            next_package_id: plugin.next_package_id.clone(),
            active_run: plugin.run.as_ref().map(active_run),
            latest_run: plugin.latest_run.clone(),
        };
        Ok(DynamicCordisPackageInspection {
            reference,
            code: crate::units::u095b::registry::DynamicCordisSourceCode {
                host: definition.host_code.clone(),
                client: definition.client_code.clone(),
            },
        })
    }

    /// Record a post-load render failure for the exact active run.
    pub async fn report_render_failure(
        &self,
        agent: &AgentHandle,
        plugin_id: &CordisDynamicPluginId,
        plugin_run_id: &CordisDynamicPluginRunId,
        failure: DynamicCordisRenderFailure,
    ) {
        let Some(plugin) = self.owned(agent, plugin_id) else {
            return;
        };
        if plugin
            .run
            .as_ref()
            .is_none_or(|run| &run.plugin_run_id != plugin_run_id)
        {
            return;
        }
        let should_steer = plugin
            .run
            .as_ref()
            .is_some_and(|run| run.render_failure.is_none());
        {
            let mut registry = self.lock_registry();
            if let Some(plugin) = registry.get_mut(plugin_id) {
                if let Some(run) = &mut plugin.run {
                    run.render_failure = Some(failure.clone());
                }
                if let Some(attempt) = &mut plugin.latest_run {
                    if &attempt.plugin_run_id == plugin_run_id {
                        let diagnostic = CordisRunDiagnostic {
                            phase: CordisRunPhase::ClientRender,
                            message: failure.message.clone(),
                            stack: failure.stack.clone(),
                            plugin_id: plugin.plugin_id.clone(),
                            package_id: attempt.package_id.clone(),
                            plugin_run_id: attempt.plugin_run_id.clone(),
                        };
                        attempt.error = Some(diagnostic);
                        attempt.client = CordisHalfState {
                            status: CordisHalfLifecycle::Failed,
                            waiting_for: attempt.client.waiting_for.clone(),
                            error: Some(failure.message.clone()),
                        };
                        attempt.status = CordisRunStatus::Failed;
                    }
                }
            }
        }
        if should_steer {
            if let Some(definition) = plugin
                .run
                .as_ref()
                .and_then(|run| plugin.package(&run.package_id))
                .cloned()
            {
                self.steer_render_failure(agent, &plugin, &definition, plugin_run_id, &failure);
            }
        }
    }

    /// Report a Client guard rejection that happened after activation.
    pub async fn report_client_guard_failure(
        &self,
        agent: &AgentHandle,
        plugin_id: &CordisDynamicPluginId,
        plugin_run_id: &CordisDynamicPluginRunId,
        failure: CordisErrorDetails,
    ) {
        let Some(plugin) = self.owned(agent, plugin_id) else {
            return;
        };
        let Some(run) = plugin
            .run
            .clone()
            .filter(|run| &run.plugin_run_id == plugin_run_id)
        else {
            return;
        };
        self.steer_guard_failure(&plugin, &run, "Client", &failure);
    }

    /// Invoke an active Host method while rejecting stale Client runs.
    pub async fn invoke(
        &self,
        plugin_id: &CordisDynamicPluginId,
        plugin_run_id: &CordisDynamicPluginRunId,
        method: &str,
        args: JsonValue,
    ) -> DynamicCordisInvokeResult {
        let Some(plugin) = self.lock_registry().get(plugin_id).cloned() else {
            return DynamicCordisInvokeResult::err(
                DynamicCordisInvokeFailureCode::PluginNotRunning,
                format!("dynamic plugin \"{plugin_id}\" is not running"),
            );
        };
        let Some(run) = plugin.run.clone() else {
            return DynamicCordisInvokeResult::err(
                DynamicCordisInvokeFailureCode::PluginNotRunning,
                format!("dynamic plugin \"{plugin_id}\" is not running"),
            );
        };
        if &run.plugin_run_id != plugin_run_id {
            return DynamicCordisInvokeResult::err(
                DynamicCordisInvokeFailureCode::StaleRun,
                format!("activation \"{plugin_run_id}\" is no longer active"),
            );
        }
        if let Some(handler) = run.handlers.get(method).cloned() {
            return match handler(args).await {
                Ok(value) => DynamicCordisInvokeResult::ok(value),
                Err(failure) => {
                    self.steer_host_handler_failure(&plugin, &run, method, &failure);
                    DynamicCordisInvokeResult::err_details(
                        DynamicCordisInvokeFailureCode::HandlerError,
                        &failure,
                    )
                }
            };
        }
        let Some(fiber) = run.fiber.clone() else {
            return DynamicCordisInvokeResult::err(
                DynamicCordisInvokeFailureCode::MethodNotFound,
                format!("dynamic plugin \"{plugin_id}\" registered no Host method \"{method}\""),
            );
        };
        if !fiber.has_method(method) {
            return DynamicCordisInvokeResult::err(
                DynamicCordisInvokeFailureCode::MethodNotFound,
                format!("dynamic plugin \"{plugin_id}\" registered no Host method \"{method}\""),
            );
        }
        match fiber.invoke(method, args).await {
            Ok(value) => DynamicCordisInvokeResult::ok(value),
            Err(failure) => {
                self.steer_host_handler_failure(&plugin, &run, method, &failure);
                DynamicCordisInvokeResult::err_details(
                    DynamicCordisInvokeFailureCode::HandlerError,
                    &failure,
                )
            }
        }
    }

    fn resolve_plan(
        &self,
        agent: &AgentHandle,
        plugin_id: &CordisDynamicPluginId,
        package_id: &CordisDynamicPackageId,
        mode: CordisDynamicRunMode,
        allow_active_attach: bool,
    ) -> Result<ActivationPlan, PlanError> {
        let Some(plugin) = self.owned(agent, plugin_id) else {
            return Err(PlanError {
                response: DynamicCordisRunResponse::err(
                    DynamicCordisRunFailureReason::PluginMissing,
                    missing_plugin_message(plugin_id),
                ),
            });
        };
        let Some(definition) = plugin.package(package_id).cloned() else {
            return Err(PlanError {
                response: DynamicCordisRunResponse::err(
                    DynamicCordisRunFailureReason::PackageMissing,
                    format!("plugin \"{plugin_id}\" has no package \"{package_id}\""),
                ),
            });
        };
        let current = plugin.current_package_id.clone();
        if mode == CordisDynamicRunMode::Update
            && (current.is_none() || current.as_ref() == Some(package_id))
        {
            return Err(PlanError {
                response: DynamicCordisRunResponse::err(
                    DynamicCordisRunFailureReason::InvalidMode,
                    current.map_or_else(
                        || format!("plugin \"{plugin_id}\" has no successful version yet; start \"{package_id}\" with mode \"run\""),
                        |_current| format!("package \"{package_id}\" is already current; use mode \"run\""),
                    ),
                ),
            });
        }
        if mode == CordisDynamicRunMode::Run
            && current
                .as_ref()
                .is_some_and(|current| current != package_id)
        {
            return Err(PlanError {
                response: DynamicCordisRunResponse::err(
                    DynamicCordisRunFailureReason::InvalidMode,
                    format!(
                        "package \"{package_id}\" differs from current \"{}\"; use mode \"update\"",
                        current.expect("checked")
                    ),
                ),
            });
        }
        if !allow_active_attach
            && self
                .starting
                .lock()
                .expect("starting mutex poisoned")
                .contains_key(plugin_id.as_str())
        {
            return Err(PlanError {
                response: DynamicCordisRunResponse::err(
                    DynamicCordisRunFailureReason::TransitionInFlight,
                    format!("plugin \"{plugin_id}\" is already starting"),
                ),
            });
        }
        Ok(ActivationPlan {
            plugin,
            definition,
            mode,
        })
    }

    async fn activate(
        &self,
        plan: ActivationPlan,
        request_id: Option<ApprovalRequestId>,
        allow_active_attach: bool,
        attempt: DynamicCordisRunAttempt,
    ) -> DynamicCordisHostHalfResult {
        let key = plan.plugin.plugin_id.as_str().to_owned();
        let gate = {
            let mut starting = self.starting.lock().expect("starting mutex poisoned");
            starting
                .entry(key.clone())
                .or_insert_with(|| Arc::new(dsh_prelude::tokio::sync::Mutex::new(())))
                .clone()
        };
        let _guard = gate.lock().await;
        let result = self
            .start_fresh(plan, request_id, allow_active_attach, attempt)
            .await;
        self.starting
            .lock()
            .expect("starting mutex poisoned")
            .remove(&key);
        result
    }

    async fn start_fresh(
        &self,
        plan: ActivationPlan,
        request_id: Option<ApprovalRequestId>,
        allow_active_attach: bool,
        attempt: DynamicCordisRunAttempt,
    ) -> DynamicCordisHostHalfResult {
        let plugin_id = plan.plugin.plugin_id.clone();
        if allow_active_attach {
            let current = self.lock_registry().get(&plugin_id).cloned();
            if let Some(run) = current
                .and_then(|plugin| plugin.run)
                .filter(|run| run.package_id == plan.definition.package_id)
            {
                return DynamicCordisHostHalfResult::ok(
                    plugin_id,
                    plan.definition.package_id,
                    run.plugin_run_id.clone(),
                    self.missing_for(&run),
                    false,
                );
            }
        }
        if self
            .lock_registry()
            .get(&plugin_id)
            .is_some_and(|plugin| plugin.run.is_some())
        {
            self.retract(&plugin_id).await;
        }
        if plan.mode == CordisDynamicRunMode::Update || plan.plugin.current_package_id.is_none() {
            let mut registry = self.lock_registry();
            if let Some(plugin) = registry.get_mut(&plugin_id) {
                plugin.next_package_id = Some(plan.definition.package_id.clone());
            }
        }
        let mut run = DynamicCordisRun::new(
            attempt.plugin_run_id.clone(),
            plan.definition.package_id.clone(),
            request_id,
        );
        if let Some(host_code) = &plan.definition.host_code {
            match self
                .launcher
                .start(
                    &plugin_id,
                    host_code,
                    self.config.vm_timeout_ms,
                    self.services.service_names(),
                )
                .await
            {
                Ok(activation) => run.fiber = Some(activation),
                Err(failure) => {
                    run.drain_handler_disposers();
                    return DynamicCordisHostHalfResult::err(&failure);
                }
            }
        }
        {
            let mut registry = self.lock_registry();
            if let Some(plugin) = registry.get_mut(&plugin_id) {
                plugin.run = Some(run.clone());
            }
        }
        emit_json(
            self.events.as_ref(),
            "cordis/dynamic-package",
            &DynamicCordisPackage {
                plugin_id: plugin_id.clone(),
                package_id: plan.definition.package_id.clone(),
                plugin_run_id: run.plugin_run_id.clone(),
                name: plan.definition.name.clone(),
            },
        );
        let waiting_for = self.missing_for(&run);
        {
            let mut registry = self.lock_registry();
            if let Some(plugin) = registry.get_mut(&plugin_id) {
                if let Some(latest) = &mut plugin.latest_run {
                    if latest.plugin_run_id == attempt.plugin_run_id {
                        latest.host = CordisHalfState {
                            status: if run.fiber.is_none() {
                                CordisHalfLifecycle::Absent
                            } else if waiting_for.is_empty() {
                                CordisHalfLifecycle::Running
                            } else {
                                CordisHalfLifecycle::Waiting
                            },
                            waiting_for: waiting_for.clone(),
                            error: None,
                        };
                        if plan.definition.client_code.is_some() {
                            latest.status = CordisRunStatus::ClientPending;
                            latest.client = CordisHalfState::pending();
                        }
                    }
                }
            }
        }
        if plan.definition.client_code.is_none() {
            self.commit_activation(&plugin_id, &run);
        }
        DynamicCordisHostHalfResult::ok(
            plugin_id,
            plan.definition.package_id,
            run.plugin_run_id,
            waiting_for,
            true,
        )
    }

    async fn settle_activation(
        &self,
        plugin_id: &CordisDynamicPluginId,
        resolution: DynamicCordisRunResolution,
        request_id: Option<ApprovalRequestId>,
    ) -> DynamicCordisRunResponse {
        let Some(plugin) = self.lock_registry().get(plugin_id).cloned() else {
            return DynamicCordisRunResponse::err(
                DynamicCordisRunFailureReason::PluginMissing,
                "the dynamic plugin was removed during activation",
            );
        };
        match resolution.clone() {
            DynamicCordisRunResolution::Err {
                reason: DynamicCordisResolutionFailureReason::Rejected,
                message,
                ..
            } => {
                let message = message.unwrap_or_else(|| "the run request was declined".into());
                if let Some(attempt) = plugin.latest_run.clone() {
                    self.mark_rejected(plugin_id, &attempt, &message);
                }
                DynamicCordisRunResponse::err(DynamicCordisRunFailureReason::Rejected, message)
            }
            DynamicCordisRunResolution::Err {
                reason,
                plugin_run_id,
                started_here,
                message,
                stack,
                ..
            } => {
                let failure = CordisErrorDetails {
                    message: message.clone().unwrap_or_else(|| match reason {
                        DynamicCordisResolutionFailureReason::HostHalfFailed => {
                            "host-half-failed".into()
                        }
                        DynamicCordisResolutionFailureReason::ClientHalfFailed => {
                            "client-half-failed".into()
                        }
                        DynamicCordisResolutionFailureReason::Rejected => "rejected".into(),
                    }),
                    stack: stack.clone(),
                };
                let owns_run = plugin.run.as_ref().is_some_and(|run| {
                    plugin_run_id.as_ref() == Some(&run.plugin_run_id)
                        && (request_id.is_none() || run.started_for_request == request_id)
                        && started_here != Some(false)
                });
                if owns_run {
                    self.retract(plugin_id).await;
                }
                if let Some(attempt) = plugin.latest_run.clone().filter(|attempt| {
                    plugin_run_id.is_none()
                        || plugin_run_id.as_ref() == Some(&attempt.plugin_run_id)
                }) {
                    self.fail_attempt(
                        plugin_id,
                        &attempt.plugin_run_id,
                        if reason == DynamicCordisResolutionFailureReason::HostHalfFailed {
                            CordisRunPhase::HostApply
                        } else {
                            CordisRunPhase::ClientApply
                        },
                        &failure,
                    );
                }
                DynamicCordisRunResponse::err_details(
                    match reason {
                        DynamicCordisResolutionFailureReason::HostHalfFailed => {
                            DynamicCordisRunFailureReason::HostHalfFailed
                        }
                        DynamicCordisResolutionFailureReason::ClientHalfFailed => {
                            DynamicCordisRunFailureReason::ClientHalfFailed
                        }
                        DynamicCordisResolutionFailureReason::Rejected => {
                            DynamicCordisRunFailureReason::Rejected
                        }
                    },
                    &failure,
                )
            }
            DynamicCordisRunResolution::Ok {
                plugin_run_id,
                waiting_for: client_waiting,
                ..
            } => {
                let Some(run) = plugin
                    .run
                    .clone()
                    .filter(|run| run.plugin_run_id == plugin_run_id)
                else {
                    return DynamicCordisRunResponse::err(
                        DynamicCordisRunFailureReason::ClientHalfFailed,
                        format!("activation \"{plugin_run_id}\" is no longer active"),
                    );
                };
                {
                    let mut registry = self.lock_registry();
                    if let Some(plugin) = registry.get_mut(plugin_id) {
                        if let Some(attempt) = &mut plugin.latest_run {
                            if attempt.plugin_run_id == run.plugin_run_id {
                                let waiting = client_waiting.clone().unwrap_or_default();
                                attempt.client = CordisHalfState {
                                    status: if waiting.is_empty() {
                                        CordisHalfLifecycle::Running
                                    } else {
                                        CordisHalfLifecycle::Waiting
                                    },
                                    waiting_for: waiting,
                                    error: None,
                                };
                            }
                        }
                    }
                }
                self.commit_activation(plugin_id, &run);
                let mut response = self.run_response(
                    &plugin,
                    &DynamicCordisHostHalfResult::ok(
                        plugin_id.clone(),
                        run.package_id.clone(),
                        run.plugin_run_id.clone(),
                        self.missing_for(&run),
                        false,
                    ),
                );
                if let (
                    DynamicCordisRunResponse::Ok {
                        client_waiting_for, ..
                    },
                    Some(waiting),
                ) = (&mut response, client_waiting)
                {
                    *client_waiting_for = Some(waiting);
                }
                response
            }
        }
    }

    fn commit_activation(&self, plugin_id: &CordisDynamicPluginId, run: &DynamicCordisRun) {
        let mut registry = self.lock_registry();
        if let Some(plugin) = registry.get_mut(plugin_id) {
            plugin.current_package_id = Some(run.package_id.clone());
            plugin.next_package_id = None;
            if let Some(active) = &mut plugin.run {
                if active.plugin_run_id == run.plugin_run_id {
                    active.started_for_request = None;
                }
            }
            if let Some(attempt) = &mut plugin.latest_run {
                if attempt.plugin_run_id == run.plugin_run_id {
                    attempt.status = if attempt.host.status == CordisHalfLifecycle::Waiting
                        || attempt.client.status == CordisHalfLifecycle::Waiting
                    {
                        CordisRunStatus::Waiting
                    } else {
                        CordisRunStatus::Running
                    };
                    attempt.approval_request_id = None;
                    attempt.requires_approval = None;
                    attempt.error = None;
                }
            }
        }
    }

    fn run_response(
        &self,
        plugin: &DynamicCordisPlugin,
        started: &DynamicCordisHostHalfResult,
    ) -> DynamicCordisRunResponse {
        let DynamicCordisHostHalfResult::Ok {
            package_id,
            plugin_run_id,
            waiting_for,
            ..
        } = started.clone()
        else {
            unreachable!("run_response requires a successful host half")
        };
        DynamicCordisRunResponse::ok(
            DynamicCordisRunSuccessStatus::Running,
            plugin.plugin_id.clone(),
            package_id.clone(),
            plugin_run_id.clone(),
            waiting_for,
            None,
            Some(package_id),
            None,
            self.lock_registry()
                .get(&plugin.plugin_id)
                .and_then(|current| current.latest_run.as_ref())
                .filter(|attempt| attempt.plugin_run_id == plugin_run_id)
                .map_or(CordisDynamicRunMode::Run, |attempt| attempt.mode),
        )
    }

    fn announce_resolved(
        &self,
        request_id: &ApprovalRequestId,
        resolution: &DynamicCordisRunResolution,
        override_outcome: Option<RequestRunOutcome>,
    ) {
        let outcome = override_outcome.unwrap_or_else(|| match resolution {
            DynamicCordisRunResolution::Ok { .. } => RequestRunOutcome::Approved,
            DynamicCordisRunResolution::Err {
                reason: DynamicCordisResolutionFailureReason::Rejected,
                ..
            } => RequestRunOutcome::Rejected,
            DynamicCordisRunResolution::Err { .. } => RequestRunOutcome::Failed,
        });
        emit_json(
            self.events.as_ref(),
            "cordis/request-run-resolved",
            &DynamicCordisRequestResolved {
                request_id: request_id.clone(),
                outcome,
            },
        );
    }

    async fn retract(&self, plugin_id: &CordisDynamicPluginId) {
        let Some((run, definition_name)) = ({
            let mut registry = self.lock_registry();
            registry.get_mut(plugin_id).and_then(|plugin| {
                let run = plugin.run.take()?;
                let name = plugin
                    .package(&run.package_id)
                    .map(|definition| definition.name.clone());
                Some((run, name))
            })
        }) else {
            return;
        };
        run.drain_handler_disposers();
        if let Some(fiber) = &run.fiber {
            fiber.dispose().await;
        }
        let _ = definition_name;
        emit_json(
            self.events.as_ref(),
            "cordis/dynamic-retract",
            &DynamicCordisRetracted {
                plugin_id: plugin_id.clone(),
                package_id: run.package_id,
                plugin_run_id: run.plugin_run_id,
            },
        );
    }

    fn cancel_pending(&self, plugin_id: &CordisDynamicPluginId, message: &str) {
        let Some(request_id) = self.lock_registry().pending_request_for(plugin_id) else {
            return;
        };
        let Some(pending) = self.lock_registry().claim_request(&request_id) else {
            return;
        };
        {
            let mut registry = self.lock_registry();
            if let Some(plugin) = registry.get_mut(plugin_id) {
                if let Some(latest) = &mut plugin.latest_run {
                    if latest.plugin_run_id == pending.plugin_run_id {
                        latest.status = CordisRunStatus::Cancelled;
                        let failure = CordisErrorDetails::message(message);
                        let diagnostic = CordisRunDiagnostic {
                            phase: CordisRunPhase::Approval,
                            message: failure.message.clone(),
                            stack: failure.stack.clone(),
                            plugin_id: plugin.plugin_id.clone(),
                            package_id: latest.package_id.clone(),
                            plugin_run_id: latest.plugin_run_id.clone(),
                        };
                        latest.error = Some(diagnostic);
                        latest.approval_request_id = None;
                        latest.requires_approval = None;
                    }
                }
            }
        }
        self.announce_resolved(
            &request_id,
            &DynamicCordisRunResolution::rejected(None),
            Some(RequestRunOutcome::Cancelled),
        );
    }

    fn create_attempt(&self, plan: &ActivationPlan) -> DynamicCordisRunAttempt {
        DynamicCordisRunAttempt {
            plugin_run_id: self.lock_registry().mint_plugin_run_id(),
            package_id: plan.definition.package_id.clone(),
            mode: plan.mode,
            status: CordisRunStatus::StartingHost,
            approval_request_id: None,
            requires_approval: None,
            host: if plan.definition.host_code.is_none() {
                CordisHalfState::absent()
            } else {
                CordisHalfState::pending()
            },
            client: if plan.definition.client_code.is_none() {
                CordisHalfState::absent()
            } else {
                CordisHalfState::pending()
            },
            error: None,
        }
    }

    fn replace_latest_attempt(
        &self,
        plugin_id: &CordisDynamicPluginId,
        attempt: &DynamicCordisRunAttempt,
    ) {
        let mut registry = self.lock_registry();
        if let Some(plugin) = registry.get_mut(plugin_id) {
            if plugin
                .latest_run
                .as_ref()
                .is_some_and(|latest| latest.plugin_run_id == attempt.plugin_run_id)
            {
                plugin.latest_run = Some(attempt.clone());
            }
        }
    }

    fn mark_rejected(
        &self,
        plugin_id: &CordisDynamicPluginId,
        attempt: &DynamicCordisRunAttempt,
        message: &str,
    ) {
        let mut registry = self.lock_registry();
        if let Some(plugin) = registry.get_mut(plugin_id) {
            if let Some(latest) = &mut plugin.latest_run {
                if latest.plugin_run_id == attempt.plugin_run_id {
                    latest.status = CordisRunStatus::Rejected;
                    let failure = CordisErrorDetails::message(message);
                    let diagnostic = CordisRunDiagnostic {
                        phase: CordisRunPhase::Approval,
                        message: failure.message.clone(),
                        stack: failure.stack.clone(),
                        plugin_id: plugin.plugin_id.clone(),
                        package_id: latest.package_id.clone(),
                        plugin_run_id: latest.plugin_run_id.clone(),
                    };
                    latest.error = Some(diagnostic);
                    latest.client = CordisHalfState::new(CordisHalfLifecycle::Stopped);
                }
            }
        }
    }

    fn fail_attempt(
        &self,
        plugin_id: &CordisDynamicPluginId,
        plugin_run_id: &CordisDynamicPluginRunId,
        phase: CordisRunPhase,
        failure: &CordisErrorDetails,
    ) {
        let mut registry = self.lock_registry();
        if let Some(plugin) = registry.get_mut(plugin_id) {
            if let Some(attempt) = &mut plugin.latest_run {
                if &attempt.plugin_run_id == plugin_run_id {
                    attempt.status = CordisRunStatus::Failed;
                    let diagnostic = CordisRunDiagnostic {
                        phase,
                        message: failure.message.clone(),
                        stack: failure.stack.clone(),
                        plugin_id: plugin.plugin_id.clone(),
                        package_id: attempt.package_id.clone(),
                        plugin_run_id: attempt.plugin_run_id.clone(),
                    };
                    attempt.error = Some(diagnostic);
                    if phase.is_host() {
                        attempt.host = CordisHalfState::failed(failure.message.clone());
                    } else {
                        attempt.client = CordisHalfState {
                            status: CordisHalfLifecycle::Failed,
                            waiting_for: Vec::new(),
                            error: Some(failure.message.clone()),
                        };
                    }
                }
            }
        }
    }

    fn missing_for(&self, run: &DynamicCordisRun) -> Vec<String> {
        run.fiber
            .as_ref()
            .map(|fiber| missing_services(self.services.as_ref(), fiber.as_ref()))
            .unwrap_or_default()
    }

    fn steer_run_outcome(
        &self,
        pending: &DynamicCordisPendingRequest,
        settled: &DynamicCordisRunResponse,
    ) {
        let Some(agent) = self.agents.get(&pending.agent_id) else {
            return;
        };
        let plugin = self.lock_registry().get(&pending.plugin_id).cloned();
        let identity = format!(
            "{}/{} ({})",
            pending.plugin_id, pending.package_id, pending.plugin_run_id
        );
        let text = if settled.is_ok() {
            let current = match settled {
                DynamicCordisRunResponse::Ok {
                    current_package_id, ..
                } => current_package_id
                    .clone()
                    .unwrap_or_else(|| pending.package_id.clone()),
                _ => pending.package_id.clone(),
            };
            format!(
                "Cordis {} {} completed successfully. currentPackageId is {}. Continue using the running Plugin.",
                pending.mode.as_str(),
                identity,
                current
            )
        } else if settled.error_reason() == Some(DynamicCordisRunFailureReason::Rejected) {
            format!(
                "The user rejected Cordis {} {}. Do not request the same activation again unless the user asks.",
                pending.mode.as_str(),
                identity
            )
        } else {
            let returned_status = if pending.requires_approval {
                "awaiting-approval"
            } else {
                "starting"
            };
            format!(
                "Cordis {} {} failed after the runner returned {}: {}\n{}\ncurrentPackageId: {}\nnextPackageId: {}\nReport the failure to the user; the definition can be managed through the Cordis panel.",
                pending.mode.as_str(),
                identity,
                returned_status,
                settled
                    .error_reason()
                    .map(|r| serde_json::to_string(&r)
                        .unwrap_or_default()
                        .trim_matches('"')
                        .to_owned())
                    .unwrap_or_default(),
                format_error_details(&settled.error_details()),
                plugin
                    .as_ref()
                    .and_then(|p| p.current_package_id.clone())
                    .map_or_else(|| "none".into(), |id| id.to_string()),
                plugin
                    .as_ref()
                    .and_then(|p| p.next_package_id.clone())
                    .unwrap_or_else(|| pending.package_id.clone()),
            )
        };
        agent.steer(UserMessage::cordis(text));
    }

    fn steer_render_failure(
        &self,
        agent: &AgentHandle,
        plugin: &DynamicCordisPlugin,
        definition: &DynamicCordisDefinition,
        plugin_run_id: &CordisDynamicPluginRunId,
        failure: &DynamicCordisRenderFailure,
    ) {
        agent.steer(UserMessage::cordis(format!(
            "Cordis Client UI {}/{} ({}) failed while rendering Slot \"{}\" after activation.\n{}\nentryAbdicated: {}\nReport the Client render failure to the user; the definition can be stopped through the Cordis panel.",
            plugin.plugin_id,
            definition.package_id,
            plugin_run_id,
            failure.slot,
            format_error_details(&CordisErrorDetails { message: failure.message.clone(), stack: failure.stack.clone() }),
            failure.abdicated,
        )));
    }

    fn steer_host_handler_failure(
        &self,
        plugin: &DynamicCordisPlugin,
        run: &DynamicCordisRun,
        method: &str,
        failure: &CordisErrorDetails,
    ) {
        let key = format!("Host\0handler\0{method}\0{}", failure.message);
        if !self.claim_runtime_failure(plugin, run, &key) {
            return;
        }
        let Some(agent) = self.agents.get(&plugin.session_id) else {
            return;
        };
        agent.steer(UserMessage::cordis(format!(
            "Cordis Host handler {}/{} ({}) failed when the Client called host.call({:?}).\n{}\nThe Plugin remains running. Report the Host handler failure to the user. If the handler needs a Service, either declare that Service in the returned Plugin inject list or read it with ctx.get(name) and handle undefined.",
            plugin.plugin_id,
            run.package_id,
            run.plugin_run_id,
            method,
            format_error_details(failure),
        )));
    }

    fn steer_guard_failure(
        &self,
        plugin: &DynamicCordisPlugin,
        run: &DynamicCordisRun,
        platform: &str,
        failure: &CordisErrorDetails,
    ) {
        let key = format!("{platform}\0guard\0{}", failure.message);
        if !self.claim_runtime_failure(plugin, run, &key) {
            return;
        }
        let Some(agent) = self.agents.get(&plugin.session_id) else {
            return;
        };
        agent.steer(UserMessage::cordis(format!(
            "Cordis {platform} guard rejected runtime code in {}/{} ({}) after activation.\n{}\nThe Plugin remains running. Report the guard rejection to the user; it can be stopped through the Cordis panel.",
            plugin.plugin_id,
            run.package_id,
            run.plugin_run_id,
            format_error_details(failure),
        )));
    }

    fn claim_runtime_failure(
        &self,
        plugin: &DynamicCordisPlugin,
        run: &DynamicCordisRun,
        key: &str,
    ) -> bool {
        let valid = plugin.latest_run.as_ref().is_some_and(|attempt| {
            attempt.plugin_run_id == run.plugin_run_id
                && matches!(
                    attempt.status,
                    CordisRunStatus::Running | CordisRunStatus::Waiting
                )
        });
        if !valid {
            return false;
        }
        let mut registry = self.lock_registry();
        let Some(plugin) = registry.get_mut(&plugin.plugin_id) else {
            return false;
        };
        let Some(active) = &mut plugin.run else {
            return false;
        };
        if active.plugin_run_id != run.plugin_run_id || active.reported_runtime_errors.contains(key)
        {
            return false;
        }
        active.reported_runtime_errors.insert(key.to_owned());
        true
    }

    fn inject_user_run_outcome(
        &self,
        agent: &AgentHandle,
        plugin_id: &CordisDynamicPluginId,
        settled: &DynamicCordisRunResponse,
    ) {
        let plugin = self.owned(agent, plugin_id);
        let text = if settled.is_ok() {
            if let DynamicCordisRunResponse::Ok {
                package_id,
                plugin_run_id,
                current_package_id,
                ..
            } = settled
            {
                format!(
                    "The user manually ran Cordis Plugin {plugin_id}, Package {package_id}, as {plugin_run_id}. The activation succeeded; currentPackageId is {}.",
                    current_package_id
                        .as_ref()
                        .map_or("none".into(), |id| id.to_string())
                )
            } else {
                unreachable!()
            }
        } else {
            let attempt = plugin.as_ref().and_then(|plugin| plugin.latest_run.clone());
            format!(
                "The user manually ran Cordis Plugin {plugin_id}{}, but it failed: {}\n{}\ncurrentPackageId: {}\nnextPackageId: {}",
                attempt.as_ref().map_or_else(String::new, |attempt| format!(
                    ", Package {}, as {}",
                    attempt.package_id, attempt.plugin_run_id
                )),
                settled
                    .error_reason()
                    .map(|r| serde_json::to_string(&r)
                        .unwrap_or_default()
                        .trim_matches('"')
                        .to_owned())
                    .unwrap_or_default(),
                format_error_details(&settled.error_details()),
                plugin
                    .as_ref()
                    .and_then(|p| p.current_package_id.clone())
                    .map_or_else(|| "none".into(), |id| id.to_string()),
                plugin
                    .as_ref()
                    .and_then(|p| p.next_package_id.clone())
                    .map_or_else(|| "none".into(), |id| id.to_string()),
            )
        };
        self.inject_user_context(agent, text);
    }

    fn inject_user_context(&self, agent: &AgentHandle, text: String) {
        if self.agents.get(&agent.id).is_none() {
            return;
        }
        agent.inject(UserMessage::cordis(text));
    }
}

fn inventory_package(definition: &DynamicCordisDefinition) -> DynamicCordisInventoryPackage {
    DynamicCordisInventoryPackage {
        package_id: definition.package_id.clone(),
        name: definition.name.clone(),
        purpose: definition.purpose.clone(),
        has_host_half: definition.host_code.is_some(),
        has_client_half: definition.client_code.is_some(),
    }
}

fn package_summary(definition: &DynamicCordisDefinition) -> DynamicCordisPackageSummary {
    DynamicCordisPackageSummary {
        package_id: definition.package_id.clone(),
        name: definition.name.clone(),
        purpose: definition.purpose.clone(),
        has_host_half: definition.host_code.is_some(),
        has_client_half: definition.client_code.is_some(),
    }
}

fn active_run(run: &DynamicCordisRun) -> DynamicCordisActiveRun {
    DynamicCordisActiveRun {
        plugin_run_id: run.plugin_run_id.clone(),
        package_id: run.package_id.clone(),
    }
}

pub fn missing_plugin_message(id: &CordisDynamicPluginId) -> String {
    format!(
        "no dynamic plugin \"{id}\" in this process — it may have been removed or lost on DSH restart"
    )
}

pub fn format_error_details(failure: &CordisErrorDetails) -> String {
    let mut text = format!("message: {}", failure.message);
    if let Some(stack) = &failure.stack {
        text.push_str("\nstack:\n");
        text.push_str(stack);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct TestActivation;

    #[async_trait]
    impl HostActivation for TestActivation {
        fn inject(&self) -> Vec<String> {
            Vec::new()
        }
        fn has_method(&self, method: &str) -> bool {
            method == "double"
        }
        fn methods(&self) -> Vec<String> {
            vec!["double".into()]
        }
        async fn invoke(&self, method: &str, args: Value) -> Result<Value, CordisErrorDetails> {
            if method != "double" {
                return Err(CordisErrorDetails::message("missing"));
            }
            Ok(json!(
                args.get("value").and_then(Value::as_i64).unwrap_or(0) * 2
            ))
        }
        async fn dispose(&self) {}
    }

    struct TestLauncher;

    #[async_trait]
    impl HostHalfLauncher for TestLauncher {
        async fn start(
            &self,
            _plugin_id: &CordisDynamicPluginId,
            _host_code: &str,
            _vm_timeout_ms: u64,
            _available_services: Vec<String>,
        ) -> Result<Arc<dyn HostActivation>, CordisErrorDetails> {
            Ok(Arc::new(TestActivation))
        }
    }

    struct EmptyServices;
    impl ServiceDirectory for EmptyServices {
        fn has_service(&self, _name: &str) -> bool {
            false
        }
    }

    fn test_runner() -> (
        DynamicCordisRunnerService,
        Arc<RecordingEventSink>,
        AgentHandle,
    ) {
        let recorder = Arc::new(RecordingEventSink::default());
        let events: Arc<dyn EventSink> = recorder.clone();
        let runner = DynamicCordisRunnerService::new(
            RunnerConfig::default(),
            Arc::new(TestLauncher),
            events,
            Arc::new(EmptyServices),
            Arc::new(NoAgents),
            Arc::new(|| true),
        );
        (runner, recorder, AgentHandle::new("S"))
    }

    fn define_request(host: Option<&str>, client: Option<&str>) -> DynamicCordisDefineRequest {
        DynamicCordisDefineRequest {
            session_id: "S".into(),
            plugin: DynamicCordisPluginTarget::New {
                id_prefix: "probe".into(),
            },
            name: "probe".into(),
            purpose: "exercise dynamic lifecycle".into(),
            code: crate::units::u095b::registry::DynamicCordisSourceCode {
                host: host.map(str::to_owned),
                client: client.map(str::to_owned),
            },
        }
    }

    #[test]
    fn host_only_package_runs_invokes_and_stops() {
        let runtime = dsh_prelude::tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let (runner, events, agent) = test_runner();
            let receipt = runner
                .define(define_request(
                    Some("return { name: 'x', apply(ctx) {} }"),
                    None,
                ))
                .unwrap();
            let response = runner
                .run(
                    &agent,
                    receipt.plugin_id.clone(),
                    receipt.package_id.clone(),
                    CordisDynamicRunMode::Run,
                    None,
                )
                .await;
            let DynamicCordisRunResponse::Ok {
                status,
                plugin_run_id,
                ..
            } = response
            else {
                panic!("host-only package should run")
            };
            assert_eq!(status, DynamicCordisRunSuccessStatus::Running);
            let invoked = runner
                .invoke(
                    &receipt.plugin_id,
                    &plugin_run_id,
                    "double",
                    json!({"value": 21}),
                )
                .await;
            assert!(matches!(
                invoked,
                DynamicCordisInvokeResult::Ok { value, .. } if value == json!(42)
            ));
            assert!(runner.stop(&agent, &receipt.plugin_id).await.is_ok());
            let names = events
                .events()
                .into_iter()
                .map(|(name, _)| name)
                .collect::<Vec<_>>();
            assert!(names.contains(&"cordis/dynamic-package".to_owned()));
            assert!(names.contains(&"cordis/dynamic-retract".to_owned()));
        });
    }

    #[test]
    fn client_package_uses_approval_index_and_first_run_identity() {
        let runtime = dsh_prelude::tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let (runner, _events, agent) = test_runner();
            let receipt = runner
                .define(define_request(
                    None,
                    Some("return { name: 'x', apply(ctx) {} }"),
                ))
                .unwrap();
            let response = runner
                .run(
                    &agent,
                    receipt.plugin_id.clone(),
                    receipt.package_id.clone(),
                    CordisDynamicRunMode::Run,
                    None,
                )
                .await;
            let DynamicCordisRunResponse::Ok {
                status: DynamicCordisRunSuccessStatus::AwaitingApproval,
                plugin_run_id,
                ..
            } = response
            else {
                panic!("client package should wait for approval")
            };
            let request_id = runner.inventory()[0]
                .latest_run
                .as_ref()
                .and_then(|attempt| attempt.approval_request_id.clone())
                .expect("approval request armed");
            let host = runner
                .run_host_half(
                    &agent,
                    receipt.plugin_id.clone(),
                    receipt.package_id.clone(),
                    CordisDynamicRunMode::Run,
                    Some(request_id.clone()),
                    false,
                )
                .await;
            assert!(host.is_ok());
            assert!(matches!(
                runner
                    .resolve_request_run(
                        &request_id,
                        DynamicCordisRunResolution::ok(plugin_run_id, None),
                    )
                    .await,
                DynamicCordisResolveAck { accepted: true }
            ));
            assert_eq!(
                runner.inventory()[0].current_package_id,
                Some(receipt.package_id)
            );
        });
    }
}
