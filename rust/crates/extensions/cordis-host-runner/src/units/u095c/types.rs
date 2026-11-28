//! Client-safe wire vocabulary of the dynamic Cordis plugin runner.
//!
//! This is the Rust representation of `packages/extensions/cordis-host-runner/src/types.ts`.
//! Field names and omission behavior deliberately match the TypeScript remote transport:
//! absent JavaScript `undefined` properties are omitted, while present nullable data keeps
//! its JSON shape.

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value;
use std::fmt;

/// Session identity used by the session crate. It remains a string on every wire.
pub type SessionId = String;
/// Lossless JSON value used by the TypeScript wire contract.
pub type JsonValue = Value;

macro_rules! branded_id {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub struct $name(String);

        impl $name {
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }
            pub fn as_str(&self) -> &str {
                &self.0
            }
            pub fn into_inner(self) -> String {
                self.0
            }
        }

        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }
        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(&self.0)
            }
        }
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                String::deserialize(deserializer).map(Self)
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

fn expect_true<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    let value = bool::deserialize(deserializer)?;
    if value {
        Ok(true)
    } else {
        Err(serde::de::Error::custom("expected `ok: true`"))
    }
}

fn expect_false<'de, D: Deserializer<'de>>(deserializer: D) -> Result<bool, D::Error> {
    let value = bool::deserialize(deserializer)?;
    if value {
        Err(serde::de::Error::custom("expected `ok: false`"))
    } else {
        Ok(false)
    }
}

/// Runtime plane that owns an inspect provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CordisInspectPlatform {
    Host,
    Client,
}

impl CordisInspectPlatform {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Host => "Host",
            Self::Client => "Client",
        }
    }
}

/// One model-callable read-only query exposed by an inspect provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisInspectMethodManifest {
    pub name: String,
    pub description: String,
    pub input_schema: JsonValue,
    pub output_schema: JsonValue,
}

/// Serializable directory entry for one inspect provider.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisInspectProviderManifest {
    pub id: String,
    pub description: String,
    pub methods: Vec<CordisInspectMethodManifest>,
}

/// Provider directory row returned by `cordis_inspect`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisInspectProviderView {
    pub platform: CordisInspectPlatform,
    pub id: String,
    pub description: String,
    pub methods: Vec<CordisInspectMethodManifest>,
}

impl CordisInspectProviderView {
    pub fn new(platform: CordisInspectPlatform, manifest: CordisInspectProviderManifest) -> Self {
        Self {
            platform,
            id: manifest.id,
            description: manifest.description,
            methods: manifest.methods,
        }
    }

    pub fn manifest(&self) -> CordisInspectProviderManifest {
        CordisInspectProviderManifest {
            id: self.id.clone(),
            description: self.description.clone(),
            methods: self.methods.clone(),
        }
    }
}

/// Host broadcast requesting one live Client inspect result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisInspectQueryRequest {
    pub request_id: CordisInspectRequestId,
    pub agent_id: SessionId,
    pub provider: String,
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<JsonValue>,
}

/// Reason a Client inspect provider refused or failed a query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CordisInspectFailureReason {
    ProviderMissing,
    MethodMissing,
    InvalidInput,
    ProviderError,
    Cancelled,
}

/// Result sent from a Client provider to the waiting Host query.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CordisInspectQueryResolution {
    Ok {
        #[serde(deserialize_with = "expect_true")]
        ok: bool,
        data: JsonValue,
    },
    Err {
        #[serde(deserialize_with = "expect_false")]
        ok: bool,
        reason: CordisInspectFailureReason,
        message: String,
    },
}

impl CordisInspectQueryResolution {
    pub fn ok(data: JsonValue) -> Self {
        Self::Ok { ok: true, data }
    }

    pub fn err(reason: CordisInspectFailureReason, message: impl Into<String>) -> Self {
        Self::Err {
            ok: false,
            reason,
            message: message.into(),
        }
    }

    pub const fn is_ok(&self) -> bool {
        matches!(self, Self::Ok { .. })
    }
}

/// Notification that a Client inspect request can no longer be answered.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisInspectQueryResolved {
    pub request_id: CordisInspectRequestId,
}

/// Whether a Client answer claimed the still-pending query.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct CordisInspectResolveAck {
    pub accepted: bool,
}

/// Whether a package starts the current version or replaces it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CordisDynamicRunMode {
    Run,
    Update,
}

impl CordisDynamicRunMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Run => "run",
            Self::Update => "update",
        }
    }
}

/// How a model-driven Client activation request left the pending state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
    pub fn message(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            stack: None,
        }
    }
}

/// Persisted state of the latest activation attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CordisRunStatus {
    AwaitingApproval,
    StartingHost,
    ClientPending,
    Running,
    Waiting,
    Rejected,
    Failed,
    Cancelled,
    Stopped,
}

/// Lifecycle state of one platform half.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CordisHalfLifecycle {
    Absent,
    Pending,
    Stopped,
    Running,
    Waiting,
    Failed,
}

/// One platform half within an activation attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisHalfState {
    pub status: CordisHalfLifecycle,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting_for: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl CordisHalfState {
    pub fn new(status: CordisHalfLifecycle) -> Self {
        Self {
            status,
            waiting_for: Vec::new(),
            error: None,
        }
    }
    pub fn absent() -> Self {
        Self::new(CordisHalfLifecycle::Absent)
    }
    pub fn pending() -> Self {
        Self::new(CordisHalfLifecycle::Pending)
    }
    pub fn failed(message: impl Into<String>) -> Self {
        Self {
            status: CordisHalfLifecycle::Failed,
            waiting_for: Vec::new(),
            error: Some(message.into()),
        }
    }
}

/// Stage that produced a structured activation failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CordisRunPhase {
    Approval,
    HostLoad,
    HostApply,
    ClientLoad,
    ClientApply,
    ClientRender,
}

impl CordisRunPhase {
    pub const fn is_host(self) -> bool {
        matches!(self, Self::HostLoad | Self::HostApply)
    }
}

/// Structured failure associated with an exact activation attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisRunDiagnostic {
    pub phase: CordisRunPhase,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<String>,
    pub plugin_id: CordisDynamicPluginId,
    pub package_id: CordisDynamicPackageId,
    pub plugin_run_id: CordisDynamicPluginRunId,
}

/// Latest activation attempt retained independently from the physical run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisRunAttempt {
    pub plugin_run_id: CordisDynamicPluginRunId,
    pub package_id: CordisDynamicPackageId,
    pub mode: CordisDynamicRunMode,
    pub status: CordisRunStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval_request_id: Option<ApprovalRequestId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires_approval: Option<bool>,
    pub host: CordisHalfState,
    pub client: CordisHalfState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<CordisRunDiagnostic>,
}

impl DynamicCordisRunAttempt {
    pub fn clone_wire(&self) -> Self {
        self.clone()
    }
}

/// One running package announced to browser pages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisPackage {
    pub plugin_id: CordisDynamicPluginId,
    pub package_id: CordisDynamicPackageId,
    pub plugin_run_id: CordisDynamicPluginRunId,
    pub name: String,
}

/// One pending model-driven Client activation forwarded to browser pages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisRunRequest {
    pub request_id: ApprovalRequestId,
    pub agent_id: SessionId,
    pub plugin_id: CordisDynamicPluginId,
    pub package_id: CordisDynamicPackageId,
    pub mode: CordisDynamicRunMode,
    pub name: String,
    pub purpose: String,
    pub requires_approval: bool,
}

/// One settled model-driven Client activation request broadcast to all pages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisRequestResolved {
    pub request_id: ApprovalRequestId,
    pub outcome: RequestRunOutcome,
}

/// One activation withdrawn from every page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisRetracted {
    pub plugin_id: CordisDynamicPluginId,
    pub package_id: CordisDynamicPackageId,
    pub plugin_run_id: CordisDynamicPluginRunId,
}

/// Package metadata exposed by the inventory without source code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisInventoryPackage {
    pub package_id: CordisDynamicPackageId,
    pub name: String,
    pub purpose: String,
    pub has_host_half: bool,
    pub has_client_half: bool,
}

/// Public identity of the currently active run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisActiveRun {
    pub plugin_run_id: CordisDynamicPluginRunId,
    pub package_id: CordisDynamicPackageId,
}

/// One stable plugin row in the frame-wide inventory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisInventoryRow {
    pub plugin_id: CordisDynamicPluginId,
    pub agent_id: SessionId,
    pub packages: Vec<DynamicCordisInventoryPackage>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_package_id: Option<CordisDynamicPackageId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_package_id: Option<CordisDynamicPackageId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_run: Option<DynamicCordisActiveRun>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_run: Option<DynamicCordisRunAttempt>,
}

/// Answer to removing a plugin and all of its package versions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DynamicCordisUndefineReceipt {
    #[serde(rename_all = "camelCase")]
    Ok {
        #[serde(deserialize_with = "expect_true")]
        ok: bool,
        was_running: bool,
    },
    #[serde(rename_all = "camelCase")]
    Err {
        #[serde(deserialize_with = "expect_false")]
        ok: bool,
        reason: UndefineFailureReason,
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UndefineFailureReason {
    PluginMissing,
}

impl DynamicCordisUndefineReceipt {
    pub fn ok(was_running: bool) -> Self {
        Self::Ok {
            ok: true,
            was_running,
        }
    }
    pub fn missing(message: impl Into<String>) -> Self {
        Self::Err {
            ok: false,
            reason: UndefineFailureReason::PluginMissing,
            message: message.into(),
        }
    }
    pub const fn is_ok(&self) -> bool {
        matches!(self, Self::Ok { .. })
    }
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

/// Success state of a run response.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DynamicCordisRunSuccessStatus {
    AwaitingApproval,
    Starting,
    Running,
}

/// Reason activation or activation control was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DynamicCordisRunFailureReason {
    PluginMissing,
    PackageMissing,
    InvalidMode,
    TransitionInFlight,
    HostHalfFailed,
    ClientHalfFailed,
    Rejected,
    Cancelled,
    NotRunning,
}

/// Result shared by model-driven and panel-driven activation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DynamicCordisRunResponse {
    #[serde(rename_all = "camelCase")]
    Ok {
        #[serde(deserialize_with = "expect_true")]
        ok: bool,
        status: DynamicCordisRunSuccessStatus,
        plugin_id: CordisDynamicPluginId,
        package_id: CordisDynamicPackageId,
        plugin_run_id: CordisDynamicPluginRunId,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        waiting_for: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        client_waiting_for: Option<Vec<String>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current_package_id: Option<CordisDynamicPackageId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next_package_id: Option<CordisDynamicPackageId>,
        mode: CordisDynamicRunMode,
    },
    #[serde(rename_all = "camelCase")]
    Err {
        #[serde(deserialize_with = "expect_false")]
        ok: bool,
        reason: DynamicCordisRunFailureReason,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stack: Option<String>,
    },
}

impl DynamicCordisRunResponse {
    #[allow(clippy::too_many_arguments)]
    pub fn ok(
        status: DynamicCordisRunSuccessStatus,
        plugin_id: CordisDynamicPluginId,
        package_id: CordisDynamicPackageId,
        plugin_run_id: CordisDynamicPluginRunId,
        waiting_for: Vec<String>,
        client_waiting_for: Option<Vec<String>>,
        current_package_id: Option<CordisDynamicPackageId>,
        next_package_id: Option<CordisDynamicPackageId>,
        mode: CordisDynamicRunMode,
    ) -> Self {
        Self::Ok {
            ok: true,
            status,
            plugin_id,
            package_id,
            plugin_run_id,
            waiting_for,
            client_waiting_for,
            current_package_id,
            next_package_id,
            mode,
        }
    }

    pub fn err(reason: DynamicCordisRunFailureReason, message: impl Into<String>) -> Self {
        Self::Err {
            ok: false,
            reason,
            message: message.into(),
            stack: None,
        }
    }

    pub fn err_details(
        reason: DynamicCordisRunFailureReason,
        details: &CordisErrorDetails,
    ) -> Self {
        Self::Err {
            ok: false,
            reason,
            message: details.message.clone(),
            stack: details.stack.clone(),
        }
    }

    pub const fn is_ok(&self) -> bool {
        matches!(self, Self::Ok { .. })
    }

    pub fn error_reason(&self) -> Option<DynamicCordisRunFailureReason> {
        match self {
            Self::Err { reason, .. } => Some(*reason),
            Self::Ok { .. } => None,
        }
    }

    pub fn error_details(&self) -> CordisErrorDetails {
        match self {
            Self::Err { message, stack, .. } => CordisErrorDetails {
                message: message.clone(),
                stack: stack.clone(),
            },
            Self::Ok { .. } => CordisErrorDetails::message(""),
        }
    }
}

/// Result of stopping a Plugin without deleting its Packages.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DynamicCordisStopResponse {
    #[serde(rename_all = "camelCase")]
    Ok {
        #[serde(deserialize_with = "expect_true")]
        ok: bool,
    },
    #[serde(rename_all = "camelCase")]
    Err {
        #[serde(deserialize_with = "expect_false")]
        ok: bool,
        reason: DynamicCordisStopFailureReason,
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DynamicCordisStopFailureReason {
    PluginMissing,
    NotRunning,
}

impl DynamicCordisStopResponse {
    pub fn ok() -> Self {
        Self::Ok { ok: true }
    }
    pub fn err(reason: DynamicCordisStopFailureReason, message: impl Into<String>) -> Self {
        Self::Err {
            ok: false,
            reason,
            message: message.into(),
        }
    }
    pub const fn is_ok(&self) -> bool {
        matches!(self, Self::Ok { .. })
    }
}

/// Result of bringing up the Host half before loading the Client half.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DynamicCordisHostHalfResult {
    #[serde(rename_all = "camelCase")]
    Ok {
        #[serde(deserialize_with = "expect_true")]
        ok: bool,
        plugin_id: CordisDynamicPluginId,
        package_id: CordisDynamicPackageId,
        plugin_run_id: CordisDynamicPluginRunId,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        waiting_for: Vec<String>,
        started_here: bool,
    },
    #[serde(rename_all = "camelCase")]
    Err {
        #[serde(deserialize_with = "expect_false")]
        ok: bool,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stack: Option<String>,
    },
}

impl DynamicCordisHostHalfResult {
    pub fn ok(
        plugin_id: CordisDynamicPluginId,
        package_id: CordisDynamicPackageId,
        plugin_run_id: CordisDynamicPluginRunId,
        waiting_for: Vec<String>,
        started_here: bool,
    ) -> Self {
        Self::Ok {
            ok: true,
            plugin_id,
            package_id,
            plugin_run_id,
            waiting_for,
            started_here,
        }
    }

    pub fn err(details: &CordisErrorDetails) -> Self {
        Self::Err {
            ok: false,
            message: details.message.clone(),
            stack: details.stack.clone(),
        }
    }

    pub fn err_message(message: impl Into<String>) -> Self {
        Self::Err {
            ok: false,
            message: message.into(),
            stack: None,
        }
    }

    pub const fn is_ok(&self) -> bool {
        matches!(self, Self::Ok { .. })
    }

    pub fn error_details(&self) -> CordisErrorDetails {
        match self {
            Self::Err { message, stack, .. } => CordisErrorDetails {
                message: message.clone(),
                stack: stack.clone(),
            },
            Self::Ok { .. } => CordisErrorDetails::message(""),
        }
    }
}

/// Client-half source for one exact activation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisClientSource {
    pub code: String,
    pub name: String,
    pub plugin_id: CordisDynamicPluginId,
    pub package_id: CordisDynamicPackageId,
    pub plugin_run_id: CordisDynamicPluginRunId,
}

/// Failure reason supplied by a browser activation resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DynamicCordisResolutionFailureReason {
    Rejected,
    HostHalfFailed,
    ClientHalfFailed,
}

/// Browser verdict used for both approved tool runs and panel runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DynamicCordisRunResolution {
    #[serde(rename_all = "camelCase")]
    Ok {
        #[serde(deserialize_with = "expect_true")]
        ok: bool,
        plugin_run_id: CordisDynamicPluginRunId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        waiting_for: Option<Vec<String>>,
    },
    #[serde(rename_all = "camelCase")]
    Err {
        #[serde(deserialize_with = "expect_false")]
        ok: bool,
        reason: DynamicCordisResolutionFailureReason,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        plugin_run_id: Option<CordisDynamicPluginRunId>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        started_here: Option<bool>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        message: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stack: Option<String>,
    },
}

impl DynamicCordisRunResolution {
    pub fn ok(plugin_run_id: CordisDynamicPluginRunId, waiting_for: Option<Vec<String>>) -> Self {
        Self::Ok {
            ok: true,
            plugin_run_id,
            waiting_for,
        }
    }
    pub fn rejected(message: Option<String>) -> Self {
        Self::Err {
            ok: false,
            reason: DynamicCordisResolutionFailureReason::Rejected,
            plugin_run_id: None,
            started_here: None,
            message,
            stack: None,
        }
    }
    pub const fn is_ok(&self) -> bool {
        matches!(self, Self::Ok { .. })
    }
}

/// Whether a Client activation resolution reached the still-pending request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct DynamicCordisResolveAck {
    pub accepted: bool,
}

/// Failure code produced while routing one Client call to the active Host half.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DynamicCordisInvokeFailureCode {
    PluginNotRunning,
    StaleRun,
    MethodNotFound,
    HandlerError,
}

/// Result of routing one Client call to the active Host half.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DynamicCordisInvokeResult {
    #[serde(rename_all = "camelCase")]
    Ok {
        #[serde(deserialize_with = "expect_true")]
        ok: bool,
        value: JsonValue,
    },
    #[serde(rename_all = "camelCase")]
    Err {
        #[serde(deserialize_with = "expect_false")]
        ok: bool,
        code: DynamicCordisInvokeFailureCode,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stack: Option<String>,
    },
}

impl DynamicCordisInvokeResult {
    pub fn ok(value: JsonValue) -> Self {
        Self::Ok { ok: true, value }
    }
    pub fn err(code: DynamicCordisInvokeFailureCode, message: impl Into<String>) -> Self {
        Self::Err {
            ok: false,
            code,
            message: message.into(),
            stack: None,
        }
    }
    pub fn err_details(code: DynamicCordisInvokeFailureCode, details: &CordisErrorDetails) -> Self {
        Self::Err {
            ok: false,
            code,
            message: details.message.clone(),
            stack: details.stack.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn ids_and_unions_round_trip_the_ts_wire_shape() {
        let response = DynamicCordisRunResponse::ok(
            DynamicCordisRunSuccessStatus::Running,
            "dyn-1".into(),
            "pkg-1".into(),
            "run-1".into(),
            vec![],
            None,
            Some("pkg-1".into()),
            None,
            CordisDynamicRunMode::Run,
        );
        assert_eq!(
            serde_json::to_value(&response).unwrap(),
            json!({
                "ok": true,
                "status": "running",
                "pluginId": "dyn-1",
                "packageId": "pkg-1",
                "pluginRunId": "run-1",
                "currentPackageId": "pkg-1",
                "mode": "run"
            })
        );
        let decoded: DynamicCordisRunResolution =
            serde_json::from_value(json!({"ok":false,"reason":"rejected","message":"no"})).unwrap();
        assert!(!decoded.is_ok());
    }
}
