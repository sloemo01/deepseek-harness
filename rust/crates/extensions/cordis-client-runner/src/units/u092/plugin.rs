//! Client runner plugin assembly helpers and Remote transport folding.
//!
//! The native composition lane owns service publication and event subscription;
//! this module implements the exact payload folding, teaching diagnostics, and
//! runner face wiring owned by `cordis-client-runner`.

use crate::units::u092::{
    orchestrator::{CordisRunHostSeam, CordisRunOrchestrator, CordisUserRunRequest},
    runtime::DynamicCordisPackageRunner,
    wire::{
        ApprovalRequestId, CordisDynamicPackageId, CordisDynamicPluginId, CordisDynamicPluginRunId,
        CordisDynamicRunMode, CordisErrorDetails, DynamicCordisClientSource,
        DynamicCordisHostHalfResult, DynamicCordisInvokeErrorCode, DynamicCordisInvokeResult,
        DynamicCordisResolveAck, DynamicCordisRunResolution, DynamicCordisRunResponse, SessionId,
    },
};
use async_trait::async_trait;
use serde_json::Value;
use std::sync::Arc;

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
        failure: crate::units::u092::wire::DynamicCordisRenderFailure,
    ) -> Result<RemoteAnswer<Value>, String>;

    async fn report_client_guard_failure(
        &self,
        agent_id: SessionId,
        plugin_id: CordisDynamicPluginId,
        plugin_run_id: CordisDynamicPluginRunId,
        failure: CordisErrorDetails,
    ) -> Result<RemoteAnswer<Value>, String>;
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
impl crate::units::u092::runtime::DynamicHostInvoker for RemoteDynamicHostInvoker {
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
            } => {
                let mut failure = invoke_failure(&plugin_id, &method, code, &message);
                if let Some(host_stack) = stack {
                    failure = format!("{failure}\nHost stack:\n{host_stack}");
                }
                Err(CordisErrorDetails {
                    message: failure,
                    stack: None,
                })
            }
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
        rows: &[crate::units::u092::wire::DynamicCordisInventoryRow],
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

    /// Immutable rows for live Client halves on this page.
    pub fn snapshot(&self) -> Arc<Vec<crate::units::u092::runtime::DynamicCordisLivePackage>> {
        self.runner.snapshot()
    }

    /// Whether this page loaded a definition's browser half.
    pub fn is_loaded(&self, plugin_id: &CordisDynamicPluginId) -> bool {
        self.runner.is_loaded(plugin_id)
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
