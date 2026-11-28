//! Client runner plugin assembly helpers and Remote transport folding.
//!
//! The native composition lane owns service publication and event subscription;
//! this module implements the exact payload folding, teaching diagnostics, and
//! runner face wiring owned by `cordis-client-runner`.

use crate::units::u096c::orchestrator::{
    CordisRunHostSeam, CordisRunOrchestrator, CordisUserRunRequest,
};
use crate::units::u096c::runtime::DynamicCordisPackageRunner;
use crate::units::u096c::wire::{
    ApprovalRequestId, CordisDynamicPackageId, CordisDynamicPluginId, CordisDynamicPluginRunId,
    CordisDynamicRunMode, CordisErrorDetails, CordisInspectProviderManifest,
    CordisInspectQueryRequest, CordisInspectQueryResolution, CordisInspectQueryResolved,
    CordisInspectRequestId, CordisInspectResolveAck, DynamicCordisClientSource,
    DynamicCordisHostHalfResult, DynamicCordisInventoryRow, DynamicCordisInvokeErrorCode,
    DynamicCordisInvokeResult, DynamicCordisRequestResolved, DynamicCordisResolveAck,
    DynamicCordisRetracted, DynamicCordisRunRequest, DynamicCordisRunResolution,
    DynamicCordisRunResponse, DynamicCordisStopResponse, DynamicCordisUndefineReceipt, SessionId,
};
use async_trait::async_trait;
use serde_json::Value;
use std::sync::Arc;

/// Stable Cordis plugin name exported by the TypeScript client entry.
pub const NAME: &str = "cordis-client-runner";

/// Required services declared by the TypeScript client entry, in declaration order.
pub const INJECT: [&str; 5] = [
    "loader",
    "modules",
    "slots",
    "remote",
    "remote.dynamicCordisRunner",
];

/// Teaching text for a routing failure the infrastructure itself reports.
pub fn invoke_failure(
    plugin_id: &CordisDynamicPluginId,
    method: &str,
    code: DynamicCordisInvokeErrorCode,
    message: &str,
) -> String {
    let where_ = format!("host.call(\"{method}\") on {plugin_id}");
    match code {
        DynamicCordisInvokeErrorCode::PluginNotRunning => {
            format!("{where_} found no active Host half — the Plugin is stopped or was removed.")
        }
        DynamicCordisInvokeErrorCode::StaleRun => {
            format!("{where_} belongs to an activation that has already been replaced.")
        }
        DynamicCordisInvokeErrorCode::MethodNotFound => format!(
            "{where_} is not registered: the host half must declare it with harness.handle(\"{method}\", fn)."
        ),
        DynamicCordisInvokeErrorCode::HandlerError => {
            format!("{where_} failed inside the host handler: {message}")
        }
    }
}

/// Teaching text for a `host.call` the wire itself refused.
pub fn wire_failure(plugin_id: &CordisDynamicPluginId, method: &str, error: &str) -> String {
    format!(
        "host.call(\"{method}\") on {plugin_id} did not complete: {error}\nBoth directions carry JSON only: pass plain JSON data as the argument — or omit it, and the handler receives null — and answer from harness.handle(\"{method}\", fn) with JSON (`return null` when there is nothing to report)."
    )
}

/// Transport-carrier failure used by the remote facade.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteCarrierError {
    pub code: String,
    pub message: String,
}

impl std::fmt::Display for RemoteCarrierError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

/// Result shape after the generated Remote codec.
pub type RemoteAnswer<T> = Result<T, RemoteCarrierError>;

/// Exact `remote.dynamicCordisRunner` namespace consumed by this package.
#[async_trait]
pub trait DynamicCordisRunnerRemote: Send + Sync {
    async fn invoke(
        &self,
        plugin_id: CordisDynamicPluginId,
        plugin_run_id: CordisDynamicPluginRunId,
        method: String,
        args: Value,
    ) -> Result<RemoteAnswer<DynamicCordisInvokeResult>, String>;

    async fn run_host_half(
        &self,
        agent_id: SessionId,
        plugin_id: CordisDynamicPluginId,
        package_id: CordisDynamicPackageId,
        mode: CordisDynamicRunMode,
        request_id: Option<ApprovalRequestId>,
        approve_future_versions: bool,
    ) -> Result<RemoteAnswer<DynamicCordisHostHalfResult>, String>;

    async fn get_client_code(
        &self,
        agent_id: SessionId,
        plugin_id: CordisDynamicPluginId,
        plugin_run_id: CordisDynamicPluginRunId,
    ) -> Result<RemoteAnswer<DynamicCordisClientSource>, String>;

    async fn resolve_request_run(
        &self,
        request_id: ApprovalRequestId,
        resolution: DynamicCordisRunResolution,
    ) -> Result<RemoteAnswer<DynamicCordisResolveAck>, String>;

    async fn settle_user_run(
        &self,
        agent_id: SessionId,
        plugin_id: CordisDynamicPluginId,
        resolution: DynamicCordisRunResolution,
    ) -> Result<RemoteAnswer<DynamicCordisRunResponse>, String>;

    async fn report_render_failure(
        &self,
        agent_id: SessionId,
        plugin_id: CordisDynamicPluginId,
        plugin_run_id: CordisDynamicPluginRunId,
        failure: crate::units::u096c::wire::DynamicCordisRenderFailure,
    ) -> Result<RemoteAnswer<Value>, String>;

    async fn report_client_guard_failure(
        &self,
        agent_id: SessionId,
        plugin_id: CordisDynamicPluginId,
        plugin_run_id: CordisDynamicPluginRunId,
        failure: CordisErrorDetails,
    ) -> Result<RemoteAnswer<Value>, String>;

    async fn sync_inspect_manifest(
        &self,
        providers: Vec<CordisInspectProviderManifest>,
    ) -> Result<RemoteAnswer<Value>, String>;

    async fn resolve_inspect_query(
        &self,
        agent_id: SessionId,
        request_id: CordisInspectRequestId,
        resolution: CordisInspectQueryResolution,
    ) -> Result<RemoteAnswer<CordisInspectResolveAck>, String>;

    async fn inventory(&self) -> Result<RemoteAnswer<Vec<DynamicCordisInventoryRow>>, String>;

    async fn stop_from_panel(
        &self,
        agent_id: SessionId,
        plugin_id: CordisDynamicPluginId,
    ) -> Result<RemoteAnswer<DynamicCordisStopResponse>, String>;

    async fn undefine_from_panel(
        &self,
        agent_id: SessionId,
        plugin_id: CordisDynamicPluginId,
    ) -> Result<RemoteAnswer<DynamicCordisUndefineReceipt>, String>;
}

/// Inspect registry Host backed by the generated `dynamicCordisRunner` remote namespace.
pub struct RemoteInspectHost {
    remote: Arc<dyn DynamicCordisRunnerRemote>,
}

impl RemoteInspectHost {
    pub fn new(remote: Arc<dyn DynamicCordisRunnerRemote>) -> Self {
        Self { remote }
    }
}

#[async_trait]
impl crate::units::u096c::inspect_registry::ClientCordisInspectHost for RemoteInspectHost {
    async fn sync(&self, providers: Vec<CordisInspectProviderManifest>) -> Result<(), String> {
        match self.remote.sync_inspect_manifest(providers).await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(error)) => Err(carrier_failure(error)),
            Err(error) => Err(error),
        }
    }

    async fn resolve(
        &self,
        session_id: SessionId,
        request_id: CordisInspectRequestId,
        resolution: CordisInspectQueryResolution,
    ) -> Result<(), String> {
        match self
            .remote
            .resolve_inspect_query(session_id, request_id, resolution)
            .await
        {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(error)) => Err(carrier_failure(error)),
            Err(error) => Err(error),
        }
    }
}

/// Folded host operations implementing the orchestrator seam exactly as the
/// TypeScript plugin entry does.
pub struct RemoteCordisRunHost {
    remote: Arc<dyn DynamicCordisRunnerRemote>,
}

impl RemoteCordisRunHost {
    pub fn new(remote: Arc<dyn DynamicCordisRunnerRemote>) -> Self {
        Self { remote }
    }
}

fn carrier_failure(error: RemoteCarrierError) -> String {
    format!("{}: {}", error.code, error.message)
}

#[async_trait]
impl CordisRunHostSeam for RemoteCordisRunHost {
    async fn run_host_half(
        &self,
        agent_id: SessionId,
        plugin_id: CordisDynamicPluginId,
        package_id: CordisDynamicPackageId,
        mode: CordisDynamicRunMode,
        request_id: Option<ApprovalRequestId>,
        approve_future_versions: bool,
    ) -> Result<DynamicCordisHostHalfResult, CordisErrorDetails> {
        match self
            .remote
            .run_host_half(
                agent_id,
                plugin_id,
                package_id,
                mode,
                request_id,
                approve_future_versions,
            )
            .await
        {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => Ok(DynamicCordisHostHalfResult::Err {
                ok: false,
                message: carrier_failure(error),
                stack: None,
            }),
            Err(error) => Err(CordisErrorDetails::new(error)),
        }
    }

    async fn get_client_code(
        &self,
        agent_id: SessionId,
        plugin_id: CordisDynamicPluginId,
        plugin_run_id: CordisDynamicPluginRunId,
    ) -> Result<DynamicCordisClientSource, CordisErrorDetails> {
        match self
            .remote
            .get_client_code(agent_id, plugin_id, plugin_run_id)
            .await
        {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => Err(CordisErrorDetails::new(carrier_failure(error))),
            Err(error) => Err(CordisErrorDetails::new(error)),
        }
    }

    async fn resolve_request_run(
        &self,
        request_id: ApprovalRequestId,
        resolution: DynamicCordisRunResolution,
    ) -> Result<DynamicCordisResolveAck, String> {
        match self
            .remote
            .resolve_request_run(request_id, resolution)
            .await
        {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => Err(carrier_failure(error)),
            Err(error) => Err(error),
        }
    }

    async fn settle_user_run(
        &self,
        agent_id: SessionId,
        plugin_id: CordisDynamicPluginId,
        resolution: DynamicCordisRunResolution,
    ) -> Result<DynamicCordisRunResponse, String> {
        match self
            .remote
            .settle_user_run(agent_id, plugin_id, resolution)
            .await
        {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => Err(carrier_failure(error)),
            Err(error) => Err(error),
        }
    }
}

/// Host invoker that adds the two layers of model-facing teaching exactly at
/// the point where call identity is still known.
pub struct RemoteDynamicHostInvoker {
    remote: Arc<dyn DynamicCordisRunnerRemote>,
}

impl RemoteDynamicHostInvoker {
    pub fn new(remote: Arc<dyn DynamicCordisRunnerRemote>) -> Self {
        Self { remote }
    }
}

#[async_trait]
impl crate::units::u096c::runtime::DynamicHostInvoker for RemoteDynamicHostInvoker {
    async fn invoke(
        &self,
        plugin_id: CordisDynamicPluginId,
        plugin_run_id: CordisDynamicPluginRunId,
        method: String,
        args: Value,
    ) -> Result<Value, CordisErrorDetails> {
        let answered = self
            .remote
            .invoke(plugin_id.clone(), plugin_run_id, method.clone(), args)
            .await
            .map_err(|error| CordisErrorDetails::new(wire_failure(&plugin_id, &method, &error)))?;
        let value = match answered {
            Ok(value) => value,
            Err(error) => {
                return Err(CordisErrorDetails::new(wire_failure(
                    &plugin_id,
                    &method,
                    &carrier_failure(error),
                )));
            }
        };
        match value {
            DynamicCordisInvokeResult::Ok { value, .. } => Ok(value),
            DynamicCordisInvokeResult::Err {
                code,
                message,
                stack,
                ..
            } => Err(CordisErrorDetails {
                message: invoke_failure(&plugin_id, &method, code, &message),
                stack,
            }),
        }
    }
}

/// Public surface read and called by run panels.
pub struct CordisRunnerFace {
    orchestrator: Arc<CordisRunOrchestrator>,
    runner: Arc<DynamicCordisPackageRunner>,
}

impl CordisRunnerFace {
    pub fn new(
        orchestrator: Arc<CordisRunOrchestrator>,
        runner: Arc<DynamicCordisPackageRunner>,
    ) -> Self {
        Self {
            orchestrator,
            runner,
        }
    }

    pub fn orchestrator(&self) -> &Arc<CordisRunOrchestrator> {
        &self.orchestrator
    }

    pub fn runner(&self) -> &Arc<DynamicCordisPackageRunner> {
        &self.runner
    }

    /// Restore pending approvals after reconnect or a missed event.
    pub fn reconcile_approvals(
        self: &Arc<Self>,
        rows: &[crate::units::u096c::wire::DynamicCordisInventoryRow],
    ) {
        self.orchestrator.reconcile_approvals(rows);
    }

    /// Answer one run request with "run it" and drive both halves.
    pub async fn approve(
        self: &Arc<Self>,
        request_id: ApprovalRequestId,
        approve_future_versions: bool,
    ) -> Result<(), String> {
        self.orchestrator
            .approve(request_id, approve_future_versions)
            .await
    }

    /// Answer one run request with "do not run it".
    pub async fn decline(&self, request_id: ApprovalRequestId) -> Result<(), String> {
        self.orchestrator.decline(request_id).await
    }

    /// Run a definition here at the user's own request.
    pub async fn start_user_run(&self, request: CordisUserRunRequest) -> Result<(), String> {
        self.orchestrator.start_user_run(request).await
    }

    /// Current activity keyed by plugin id, including open approvals.
    pub fn active_runs(
        &self,
    ) -> Arc<
        std::collections::HashMap<
            CordisDynamicPluginId,
            crate::units::u096c::orchestrator::CordisRunActivity,
        >,
    > {
        self.orchestrator.active_runs()
    }

    /// Last settled failure keyed by plugin id.
    pub fn last_run_errors(
        &self,
    ) -> Arc<
        std::collections::HashMap<
            CordisDynamicPluginId,
            crate::units::u096c::orchestrator::CordisRunFailure,
        >,
    > {
        self.orchestrator.last_run_errors()
    }

    /// Render crashes reported by supervised slot components.
    pub fn render_failures(
        &self,
    ) -> Arc<
        std::collections::HashMap<
            CordisDynamicPluginId,
            crate::units::u096c::wire::DynamicCordisRenderFailure,
        >,
    > {
        self.runner.render_failures()
    }

    /// Subscribe to live package inventory and render-failure changes.
    pub fn subscribe(
        self: &Arc<Self>,
        listener: Arc<dyn Fn() + Send + Sync>,
    ) -> impl FnOnce() + Send + 'static {
        self.runner.subscribe(listener)
    }

    /// Immutable rows for live Client halves on this page.
    pub fn snapshot(&self) -> Arc<Vec<crate::units::u096c::runtime::DynamicCordisLivePackage>> {
        self.runner.snapshot()
    }

    /// Whether this page loaded a definition's browser half.
    pub fn is_loaded(&self, plugin_id: &CordisDynamicPluginId) -> bool {
        self.runner.is_loaded(plugin_id)
    }
}

/// Strongly typed forwarding seam for the Host events consumed by this plugin.
/// Implementations are the native protocol/runtime adapter; this type never
/// owns transport policy.
pub trait DynamicCordisRunnerEvents: Send + Sync {
    fn on_request_run(
        &self,
        listener: Arc<dyn Fn(DynamicCordisRunRequest) + Send + Sync>,
    ) -> Result<Box<dyn FnOnce() + Send>, String>;

    fn on_request_run_resolved(
        &self,
        listener: Arc<dyn Fn(DynamicCordisRequestResolved) + Send + Sync>,
    ) -> Result<Box<dyn FnOnce() + Send>, String>;

    fn on_dynamic_retract(
        &self,
        listener: Arc<dyn Fn(DynamicCordisRetracted) + Send + Sync>,
    ) -> Result<Box<dyn FnOnce() + Send>, String>;

    fn on_inspect_query(
        &self,
        listener: Arc<dyn Fn(CordisInspectQueryRequest) + Send + Sync>,
    ) -> Result<Box<dyn FnOnce() + Send>, String>;

    fn on_inspect_query_resolved(
        &self,
        listener: Arc<dyn Fn(CordisInspectQueryResolved) + Send + Sync>,
    ) -> Result<Box<dyn FnOnce() + Send>, String>;
}

/// Complete Client runner assembly built exactly in the order of the
/// TypeScript `apply` body. Service registration itself remains in the native
/// composition lane, but every object here is the final behavior owner.
pub struct CordisClientRunnerAssembly {
    pub inspect: Arc<crate::units::u096c::inspect_registry::ClientCordisInspectRegistry>,
    pub runner: Arc<DynamicCordisPackageRunner>,
    pub orchestrator: Arc<CordisRunOrchestrator>,
    pub face: Arc<CordisRunnerFace>,
    provider_disposers: Vec<Box<dyn FnOnce() + Send>>,
    event_disposers: Vec<Box<dyn FnOnce() + Send>>,
}

impl CordisClientRunnerAssembly {
    /// Register first-party inspect providers, build the orchestrator and face,
    /// and connect all forwarded host events.
    pub fn new(
        remote: Arc<dyn DynamicCordisRunnerRemote>,
        events: &dyn DynamicCordisRunnerEvents,
        runner: Arc<DynamicCordisPackageRunner>,
        inspect_deps: crate::units::u096c::providers::ClientInspectProviderDeps,
    ) -> Result<Self, String> {
        let inspect = Arc::new(
            crate::units::u096c::inspect_registry::ClientCordisInspectRegistry::new(Arc::new(
                RemoteInspectHost::new(Arc::clone(&remote)),
            )),
        );
        let mut provider_disposers = Vec::new();
        for provider in crate::units::u096c::providers::client_inspect_providers(inspect_deps) {
            provider_disposers
                .push(Box::new(inspect.register(provider)?) as Box<dyn FnOnce() + Send>);
        }
        inspect.publish();

        let host = Arc::new(RemoteCordisRunHost::new(Arc::clone(&remote)));
        let loader: Arc<dyn crate::units::u096c::orchestrator::DynamicClientHalfLoader> = Arc::new(
            crate::units::u096c::runtime::PackageRunnerLoader::new(Arc::clone(&runner)),
        );
        let orchestrator = CordisRunOrchestrator::new(loader, host);
        let face = Arc::new(CordisRunnerFace::new(
            Arc::clone(&orchestrator),
            Arc::clone(&runner),
        ));

        let mut event_disposers = Vec::new();
        {
            let orchestrator = Arc::clone(&orchestrator);
            event_disposers.push(events.on_request_run(Arc::new(move |request| {
                orchestrator.open(request);
            }))?);
        }
        {
            let orchestrator = Arc::clone(&orchestrator);
            event_disposers.push(events.on_request_run_resolved(Arc::new(move |resolved| {
                orchestrator.close(&resolved.request_id);
            }))?);
        }
        {
            let runner = Arc::clone(&runner);
            event_disposers.push(events.on_dynamic_retract(Arc::new(move |retracted| {
                runner.retract(retracted.plugin_id, retracted.plugin_run_id);
            }))?);
        }
        {
            let inspect = Arc::clone(&inspect);
            event_disposers.push(events.on_inspect_query(Arc::new(move |request| {
                let inspect = Arc::clone(&inspect);
                tokio::spawn(async move {
                    let _ = inspect.query(request).await;
                });
            }))?);
        }
        {
            let inspect = Arc::clone(&inspect);
            event_disposers.push(events.on_inspect_query_resolved(Arc::new(move |resolved| {
                inspect.close(&resolved.request_id);
            }))?);
        }

        Ok(Self {
            inspect,
            runner,
            orchestrator,
            face,
            provider_disposers,
            event_disposers,
        })
    }

    /// Republish the inspect manifest after a connection reset.
    pub fn connection_reset(&self) {
        self.inspect.publish();
    }

    /// Dispose in reverse contribution order. Async runner disposal is awaited;
    /// registration and event removals remain synchronous exactly like Cordis effects.
    pub async fn dispose(mut self) {
        for disposer in self.event_disposers.drain(..).rev() {
            disposer();
        }
        for disposer in self.provider_disposers.drain(..).rev() {
            disposer();
        }
        self.runner.dispose().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invoke_teaching_matches_codes() {
        let id = CordisDynamicPluginId::new("p");
        assert!(
            invoke_failure(
                &id,
                "m",
                DynamicCordisInvokeErrorCode::PluginNotRunning,
                "x"
            )
            .contains("found no active Host half")
        );
        assert!(
            invoke_failure(&id, "m", DynamicCordisInvokeErrorCode::StaleRun, "x")
                .contains("already been replaced")
        );
        assert!(
            invoke_failure(&id, "m", DynamicCordisInvokeErrorCode::MethodNotFound, "x")
                .contains("harness.handle(\"m\", fn)")
        );
        assert!(
            invoke_failure(&id, "m", DynamicCordisInvokeErrorCode::HandlerError, "boom")
                .ends_with("boom")
        );
    }

    #[test]
    fn wire_teaching_names_json_contract() {
        let text = wire_failure(&CordisDynamicPluginId::new("p"), "m", "bad field");
        assert!(text.contains("did not complete: bad field"));
        assert!(text.contains("Both directions carry JSON only"));
    }
}
