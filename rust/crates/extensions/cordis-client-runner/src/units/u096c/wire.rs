//! Client-safe wire vocabulary of the dynamic Cordis plugin runner.
//!
//! Field names and variant shapes mirror `cordis-host-runner/src/types.ts`; the
//! Remote transport lane can serialize these types directly without a second
//! protocol mapping.

use serde::{Deserialize, Serialize};
use serde_json::Value;

macro_rules! branded_id {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }
    };
}

branded_id!(
    CordisDynamicPluginId,
    "Stable identity of one dynamic plugin instance."
);
branded_id!(
    CordisDynamicPackageId,
    "Identity of one immutable package version belonging to a dynamic plugin."
);
branded_id!(
    CordisDynamicPluginRunId,
    "Identity of one successful activation attempt."
);
branded_id!(ApprovalRequestId, "Identity of one human approval request.");
branded_id!(
    CordisInspectRequestId,
    "Identity of one cross-page inspect query."
);
branded_id!(SessionId, "Identity of one Harness session.");

/// Runtime plane that owns an inspect provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CordisInspectPlatform {
    Host,
    Client,
}

/// One model-callable read-only query exposed by an inspect provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CordisInspectMethodManifest {
    pub name: String,
    pub description: String,
    #[serde(rename = "inputSchema")]
    pub input_schema: Value,
    #[serde(rename = "outputSchema")]
    pub output_schema: Value,
}

/// Serializable directory entry for one inspect provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CordisInspectProviderManifest {
    pub id: String,
    pub description: String,
    pub methods: Vec<CordisInspectMethodManifest>,
}

/// Provider directory row returned by `cordis_inspect`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CordisInspectProviderView {
    pub id: String,
    pub description: String,
    pub methods: Vec<CordisInspectMethodManifest>,
    pub platform: CordisInspectPlatform,
}

/// Host broadcast requesting one live Client inspect result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CordisInspectQueryRequest {
    #[serde(rename = "requestId")]
    pub request_id: CordisInspectRequestId,
    #[serde(rename = "agentId")]
    pub agent_id: SessionId,
    pub provider: String,
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Value>,
}

/// Why a Client inspect query failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CordisInspectFailureReason {
    #[serde(rename = "provider-missing")]
    ProviderMissing,
    #[serde(rename = "method-missing")]
    MethodMissing,
    #[serde(rename = "invalid-input")]
    InvalidInput,
    #[serde(rename = "provider-error")]
    ProviderError,
    #[serde(rename = "cancelled")]
    Cancelled,
}

/// Result sent from a Client provider to the waiting Host query.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CordisInspectQueryResolution {
    Ok {
        ok: bool,
        data: Value,
    },
    Err {
        ok: bool,
        reason: CordisInspectFailureReason,
        message: String,
    },
}

impl CordisInspectQueryResolution {
    pub fn ok(data: Value) -> Self {
        Self::Ok { ok: true, data }
    }

    pub fn error(reason: CordisInspectFailureReason, message: impl Into<String>) -> Self {
        Self::Err {
            ok: false,
            reason,
            message: message.into(),
        }
    }

    pub fn is_ok(&self) -> bool {
        matches!(self, Self::Ok { .. })
    }
}

/// Notification that a Client inspect request can no longer be answered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CordisInspectQueryResolved {
    #[serde(rename = "requestId")]
    pub request_id: CordisInspectRequestId,
}

/// Whether a Client answer claimed the still-pending query.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CordisInspectResolveAck {
    pub accepted: bool,
}

/// Whether a package starts the current version or replaces it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CordisDynamicRunMode {
    Run,
    Update,
}

/// How a model-driven Client activation request left the pending state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RequestRunOutcome {
    Approved,
    Completed,
    Rejected,
    Cancelled,
    Failed,
}

/// Error fields preserved across the Host/Client transport.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CordisErrorDetails {
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<String>,
}

impl CordisErrorDetails {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            stack: None,
        }
    }
}

/// Persisted state of the latest activation attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CordisRunStatus {
    #[serde(rename = "awaiting-approval")]
    AwaitingApproval,
    #[serde(rename = "starting-host")]
    StartingHost,
    #[serde(rename = "client-pending")]
    ClientPending,
    #[serde(rename = "running")]
    Running,
    #[serde(rename = "waiting")]
    Waiting,
    #[serde(rename = "rejected")]
    Rejected,
    #[serde(rename = "failed")]
    Failed,
    #[serde(rename = "cancelled")]
    Cancelled,
    #[serde(rename = "stopped")]
    Stopped,
}

/// One platform half within an activation attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CordisHalfState {
    pub status: CordisHalfStatus,
    #[serde(rename = "waitingFor")]
    pub waiting_for: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Lifecycle state of one platform half.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CordisHalfStatus {
    Absent,
    Pending,
    Stopped,
    Running,
    Waiting,
    Failed,
}

/// Stage associated with an exact activation attempt failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CordisRunDiagnosticPhase {
    #[serde(rename = "approval")]
    Approval,
    #[serde(rename = "host-load")]
    HostLoad,
    #[serde(rename = "host-apply")]
    HostApply,
    #[serde(rename = "client-load")]
    ClientLoad,
    #[serde(rename = "client-apply")]
    ClientApply,
    #[serde(rename = "client-render")]
    ClientRender,
}

/// Structured failure associated with an exact activation attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CordisRunDiagnostic {
    pub phase: CordisRunDiagnosticPhase,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<String>,
    #[serde(rename = "pluginId")]
    pub plugin_id: CordisDynamicPluginId,
    #[serde(rename = "packageId")]
    pub package_id: CordisDynamicPackageId,
    #[serde(rename = "pluginRunId")]
    pub plugin_run_id: CordisDynamicPluginRunId,
}

/// Latest activation attempt retained independently from the physical run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DynamicCordisRunAttempt {
    #[serde(rename = "pluginRunId")]
    pub plugin_run_id: CordisDynamicPluginRunId,
    #[serde(rename = "packageId")]
    pub package_id: CordisDynamicPackageId,
    pub mode: CordisDynamicRunMode,
    pub status: CordisRunStatus,
    #[serde(
        rename = "approvalRequestId",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub approval_request_id: Option<ApprovalRequestId>,
    #[serde(
        rename = "requiresApproval",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub requires_approval: Option<bool>,
    pub host: CordisHalfState,
    pub client: CordisHalfState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<CordisRunDiagnostic>,
}

/// One running package announced to browser pages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicCordisPackage {
    #[serde(rename = "pluginId")]
    pub plugin_id: CordisDynamicPluginId,
    #[serde(rename = "packageId")]
    pub package_id: CordisDynamicPackageId,
    #[serde(rename = "pluginRunId")]
    pub plugin_run_id: CordisDynamicPluginRunId,
    pub name: String,
}

/// One pending model-driven Client activation forwarded to pages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicCordisRunRequest {
    #[serde(rename = "requestId")]
    pub request_id: ApprovalRequestId,
    #[serde(rename = "agentId")]
    pub agent_id: SessionId,
    #[serde(rename = "pluginId")]
    pub plugin_id: CordisDynamicPluginId,
    #[serde(rename = "packageId")]
    pub package_id: CordisDynamicPackageId,
    pub mode: CordisDynamicRunMode,
    pub name: String,
    pub purpose: String,
    #[serde(rename = "requiresApproval")]
    pub requires_approval: bool,
}

/// One settled model-driven Client activation request broadcast to all pages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicCordisRequestResolved {
    #[serde(rename = "requestId")]
    pub request_id: ApprovalRequestId,
    pub outcome: RequestRunOutcome,
}

/// One activation withdrawn from every page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicCordisRetracted {
    #[serde(rename = "pluginId")]
    pub plugin_id: CordisDynamicPluginId,
    #[serde(rename = "packageId")]
    pub package_id: CordisDynamicPackageId,
    #[serde(rename = "pluginRunId")]
    pub plugin_run_id: CordisDynamicPluginRunId,
}

/// Package metadata exposed by inventory without source code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicCordisInventoryPackage {
    #[serde(rename = "packageId")]
    pub package_id: CordisDynamicPackageId,
    pub name: String,
    pub purpose: String,
    #[serde(rename = "hasHostHalf")]
    pub has_host_half: bool,
    #[serde(rename = "hasClientHalf")]
    pub has_client_half: bool,
}

/// Current activation identity inside an inventory row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicCordisActiveRun {
    #[serde(rename = "pluginRunId")]
    pub plugin_run_id: CordisDynamicPluginRunId,
    #[serde(rename = "packageId")]
    pub package_id: CordisDynamicPackageId,
}

/// One stable plugin row in the frame-wide inventory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DynamicCordisInventoryRow {
    #[serde(rename = "pluginId")]
    pub plugin_id: CordisDynamicPluginId,
    #[serde(rename = "agentId")]
    pub agent_id: SessionId,
    pub packages: Vec<DynamicCordisInventoryPackage>,
    #[serde(
        rename = "currentPackageId",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub current_package_id: Option<CordisDynamicPackageId>,
    #[serde(
        rename = "nextPackageId",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub next_package_id: Option<CordisDynamicPackageId>,
    #[serde(rename = "activeRun", default, skip_serializing_if = "Option::is_none")]
    pub active_run: Option<DynamicCordisActiveRun>,
    #[serde(rename = "latestRun", default, skip_serializing_if = "Option::is_none")]
    pub latest_run: Option<DynamicCordisRunAttempt>,
}

/// One render failure observed after a Client half loaded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicCordisRenderFailure {
    pub slot: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<String>,
    pub abdicated: bool,
}

/// Successful run response payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DynamicCordisRunOkResponse {
    pub ok: bool,
    pub status: DynamicCordisRunResponseStatus,
    #[serde(rename = "pluginId")]
    pub plugin_id: CordisDynamicPluginId,
    #[serde(rename = "packageId")]
    pub package_id: CordisDynamicPackageId,
    #[serde(rename = "pluginRunId")]
    pub plugin_run_id: CordisDynamicPluginRunId,
    #[serde(rename = "waitingFor")]
    pub waiting_for: Vec<String>,
    #[serde(
        rename = "clientWaitingFor",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub client_waiting_for: Option<Vec<String>>,
    #[serde(
        rename = "currentPackageId",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub current_package_id: Option<CordisDynamicPackageId>,
    #[serde(
        rename = "nextPackageId",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub next_package_id: Option<CordisDynamicPackageId>,
    pub mode: CordisDynamicRunMode,
}

/// Completion status in a successful run response.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DynamicCordisRunResponseStatus {
    #[serde(rename = "awaiting-approval")]
    AwaitingApproval,
    #[serde(rename = "starting")]
    Starting,
    #[serde(rename = "running")]
    Running,
}

/// Machine-readable run failure reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DynamicCordisRunFailureReason {
    #[serde(rename = "plugin-missing")]
    PluginMissing,
    #[serde(rename = "package-missing")]
    PackageMissing,
    #[serde(rename = "invalid-mode")]
    InvalidMode,
    #[serde(rename = "transition-in-flight")]
    TransitionInFlight,
    #[serde(rename = "host-half-failed")]
    HostHalfFailed,
    #[serde(rename = "client-half-failed")]
    ClientHalfFailed,
    #[serde(rename = "rejected")]
    Rejected,
    #[serde(rename = "cancelled")]
    Cancelled,
    #[serde(rename = "not-running")]
    NotRunning,
}

/// Result shared by model-driven and panel-driven activation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DynamicCordisRunResponse {
    Ok(DynamicCordisRunOkResponse),
    Err {
        ok: bool,
        reason: DynamicCordisRunFailureReason,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stack: Option<String>,
    },
}

/// Result of stopping a Plugin without deleting its Packages.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DynamicCordisStopResponse {
    Ok {
        ok: bool,
    },
    Err {
        ok: bool,
        reason: DynamicCordisStopFailureReason,
        message: String,
    },
}

impl DynamicCordisStopResponse {
    pub fn ok() -> Self {
        Self::Ok { ok: true }
    }

    pub fn error(reason: DynamicCordisStopFailureReason, message: impl Into<String>) -> Self {
        Self::Err {
            ok: false,
            reason,
            message: message.into(),
        }
    }
}

/// Machine-readable stop failure reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DynamicCordisStopFailureReason {
    #[serde(rename = "plugin-missing")]
    PluginMissing,
    #[serde(rename = "not-running")]
    NotRunning,
}

/// Answer to removing a plugin and all of its package versions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DynamicCordisUndefineReceipt {
    Ok {
        ok: bool,
        #[serde(rename = "wasRunning")]
        was_running: bool,
    },
    Err {
        ok: bool,
        reason: DynamicCordisUndefineFailureReason,
        message: String,
    },
}

impl DynamicCordisUndefineReceipt {
    pub fn ok(was_running: bool) -> Self {
        Self::Ok {
            ok: true,
            was_running,
        }
    }

    pub fn plugin_missing(message: impl Into<String>) -> Self {
        Self::Err {
            ok: false,
            reason: DynamicCordisUndefineFailureReason::PluginMissing,
            message: message.into(),
        }
    }
}

/// Machine-readable undefine failure reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DynamicCordisUndefineFailureReason {
    #[serde(rename = "plugin-missing")]
    PluginMissing,
}

/// Result of bringing up the Host half before loading the Client half.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DynamicCordisHostHalfResult {
    Ok {
        ok: bool,
        #[serde(rename = "pluginId")]
        plugin_id: CordisDynamicPluginId,
        #[serde(rename = "packageId")]
        package_id: CordisDynamicPackageId,
        #[serde(rename = "pluginRunId")]
        plugin_run_id: CordisDynamicPluginRunId,
        #[serde(rename = "waitingFor")]
        waiting_for: Vec<String>,
        #[serde(rename = "startedHere")]
        started_here: bool,
    },
    Err {
        ok: bool,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stack: Option<String>,
    },
}

impl DynamicCordisHostHalfResult {
    pub fn error(details: CordisErrorDetails) -> Self {
        Self::Err {
            ok: false,
            message: details.message,
            stack: details.stack,
        }
    }
}

/// Client-half source for one exact activation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicCordisClientSource {
    pub code: String,
    pub name: String,
    #[serde(rename = "pluginId")]
    pub plugin_id: CordisDynamicPluginId,
    #[serde(rename = "packageId")]
    pub package_id: CordisDynamicPackageId,
    #[serde(rename = "pluginRunId")]
    pub plugin_run_id: CordisDynamicPluginRunId,
}

/// Reason in a browser activation verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DynamicCordisResolutionReason {
    #[serde(rename = "rejected")]
    Rejected,
    #[serde(rename = "host-half-failed")]
    HostHalfFailed,
    #[serde(rename = "client-half-failed")]
    ClientHalfFailed,
}

/// Browser verdict used for both approved tool runs and panel runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DynamicCordisRunResolution {
    Ok {
        ok: bool,
        #[serde(rename = "pluginRunId")]
        plugin_run_id: CordisDynamicPluginRunId,
        #[serde(
            rename = "waitingFor",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        waiting_for: Option<Vec<String>>,
    },
    Err {
        ok: bool,
        reason: DynamicCordisResolutionReason,
        #[serde(
            rename = "pluginRunId",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        plugin_run_id: Option<CordisDynamicPluginRunId>,
        #[serde(
            rename = "startedHere",
            default,
            skip_serializing_if = "Option::is_none"
        )]
        started_here: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stack: Option<String>,
    },
}

impl DynamicCordisRunResolution {
    pub fn rejected() -> Self {
        Self::Err {
            ok: false,
            reason: DynamicCordisResolutionReason::Rejected,
            plugin_run_id: None,
            started_here: None,
            message: None,
            stack: None,
        }
    }
}

/// Whether a Client activation resolution reached the still-pending request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicCordisResolveAck {
    pub accepted: bool,
}

/// Result of routing one Client call to the active Host half.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DynamicCordisInvokeResult {
    Ok {
        ok: bool,
        value: Value,
    },
    Err {
        ok: bool,
        code: DynamicCordisInvokeErrorCode,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stack: Option<String>,
    },
}

/// Host-half invocation routing failure code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DynamicCordisInvokeErrorCode {
    #[serde(rename = "plugin-not-running")]
    PluginNotRunning,
    #[serde(rename = "stale-run")]
    StaleRun,
    #[serde(rename = "method-not-found")]
    MethodNotFound,
    #[serde(rename = "handler-error")]
    HandlerError,
}
