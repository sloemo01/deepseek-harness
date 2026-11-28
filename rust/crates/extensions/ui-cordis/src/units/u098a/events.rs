//! Client-safe dynamic Cordis wire vocabulary.
//!
//! The TypeScript branded types are strings on the wire. These transparent
//! newtypes preserve that representation while keeping cross-boundary values
//! distinct inside Rust.

use serde::{Deserialize, Serialize};

macro_rules! branded_string {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(
            Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
        )]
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
    };
}

branded_string!(
    CordisDynamicPluginId,
    "Stable identity of one dynamic plugin instance."
);
branded_string!(
    CordisDynamicPackageId,
    "Identity of one immutable package version belonging to a dynamic plugin."
);
branded_string!(
    CordisDynamicPluginRunId,
    "Identity of one successful activation attempt."
);
branded_string!(ApprovalRequestId, "Identity of one human approval request.");
branded_string!(SessionId, "Identity of one Harness session.");

/// Whether a package starts the current version or replaces it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CordisDynamicRunMode {
    Run,
    Update,
}

/// How a model-driven Client activation request left the pending state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RequestRunOutcome {
    Approved,
    Completed,
    Rejected,
    Cancelled,
    Failed,
}

/// Lifecycle state of one platform half within an activation attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CordisHalfStatus {
    Absent,
    Pending,
    Stopped,
    Running,
    Waiting,
    Failed,
}

/// Persisted state of the latest activation attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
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

/// Activation stage that produced a diagnostic.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
    pub fn as_wire_str(self) -> &'static str {
        match self {
            Self::Approval => "approval",
            Self::HostLoad => "host-load",
            Self::HostApply => "host-apply",
            Self::ClientLoad => "client-load",
            Self::ClientApply => "client-apply",
            Self::ClientRender => "client-render",
        }
    }
}

/// One platform half within an activation attempt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisHalfState {
    pub status: CordisHalfStatus,
    #[serde(default)]
    pub waiting_for: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Structured failure associated with an exact activation attempt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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

/// One running package announced to browser pages.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisPackage {
    pub plugin_id: CordisDynamicPluginId,
    pub package_id: CordisDynamicPackageId,
    pub plugin_run_id: CordisDynamicPluginRunId,
    pub name: String,
}

/// One pending model-driven Client activation forwarded to browser pages.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisRequestResolved {
    pub request_id: ApprovalRequestId,
    pub outcome: RequestRunOutcome,
}

/// One activation withdrawn from every page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisRetracted {
    pub plugin_id: CordisDynamicPluginId,
    pub package_id: CordisDynamicPackageId,
    pub plugin_run_id: CordisDynamicPluginRunId,
}

/// Package metadata exposed by the inventory without source code.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisInventoryPackage {
    pub package_id: CordisDynamicPackageId,
    pub name: String,
    pub purpose: String,
    pub has_host_half: bool,
    pub has_client_half: bool,
}

/// Physical activation row nested inside the inventory row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisActiveRun {
    pub plugin_run_id: CordisDynamicPluginRunId,
    pub package_id: CordisDynamicPackageId,
}

/// One stable plugin row in the frame-wide inventory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisInventoryRow {
    pub plugin_id: CordisDynamicPluginId,
    pub agent_id: SessionId,
    #[serde(default)]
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

/// Client-side live package activation facts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisLivePackage {
    pub plugin_id: CordisDynamicPluginId,
    pub package_id: CordisDynamicPackageId,
    pub plugin_run_id: CordisDynamicPluginRunId,
    pub name: String,
    #[serde(default)]
    pub slots: Vec<String>,
    #[serde(default)]
    pub style_count: usize,
}

/// Panel-side activation activity. The source runner exposes additional
/// orchestrating fields; the variants here preserve the visible phase machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "kebab-case")]
pub enum CordisRunActivity {
    AwaitingApproval {
        #[serde(rename = "requestId")]
        request_id: ApprovalRequestId,
        #[serde(rename = "agentId")]
        agent_id: SessionId,
        #[serde(rename = "packageId")]
        package_id: CordisDynamicPackageId,
        mode: CordisDynamicRunMode,
        name: String,
        purpose: String,
    },
    Orchestrating {
        #[serde(rename = "agentId")]
        agent_id: SessionId,
        #[serde(rename = "packageId")]
        package_id: CordisDynamicPackageId,
        mode: CordisDynamicRunMode,
    },
}

impl CordisRunActivity {
    pub fn agent_id(&self) -> &SessionId {
        match self {
            Self::AwaitingApproval { agent_id, .. } | Self::Orchestrating { agent_id, .. } => {
                agent_id
            }
        }
    }

    pub fn is_awaiting_approval(&self) -> bool {
        matches!(self, Self::AwaitingApproval { .. })
    }
}

/// Which half or settlement stage failed in this page's latest activation attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CordisRunFailureReason {
    HostHalfFailed,
    ClientHalfFailed,
}

impl CordisRunFailureReason {
    pub fn as_wire_str(self) -> &'static str {
        match self {
            Self::HostHalfFailed => "host-half-failed",
            Self::ClientHalfFailed => "client-half-failed",
        }
    }
}

/// Failure of a user- or model-initiated activation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisRunFailure {
    /// Package the attempt targeted.
    pub package_id: CordisDynamicPackageId,
    /// Which half or settlement stage failed.
    pub reason: CordisRunFailureReason,
    /// Actionable failure text.
    pub message: String,
    /// Original failure stack when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<String>,
}

/// Render failure observed after a Client half loaded.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisRenderFailure {
    pub slot: String,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stack: Option<String>,
    pub abdicated: bool,
}

/// A user-initiated panel run request.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisUserRunRequest {
    pub agent_id: SessionId,
    pub plugin_id: CordisDynamicPluginId,
    pub package_id: CordisDynamicPackageId,
    pub mode: CordisDynamicRunMode,
    pub has_client_half: bool,
}

/// Reason stopping a Plugin did not complete.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DynamicCordisStopReason {
    PluginMissing,
    NotRunning,
}

/// Result of stopping a Plugin without deleting its Packages.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DynamicCordisStopResponse {
    Ok {
        ok: bool,
    },
    Err {
        ok: bool,
        reason: DynamicCordisStopReason,
        message: String,
    },
}

impl DynamicCordisStopResponse {
    pub fn ok() -> Self {
        Self::Ok { ok: true }
    }

    pub fn error(reason: DynamicCordisStopReason, message: impl Into<String>) -> Self {
        Self::Err {
            ok: false,
            reason,
            message: message.into(),
        }
    }
}

impl Serialize for DynamicCordisStopResponse {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeMap;
        match self {
            Self::Ok { .. } => {
                let mut map = serializer.serialize_map(Some(1))?;
                map.serialize_entry("ok", &true)?;
                map.end()
            }
            Self::Err {
                reason, message, ..
            } => {
                let mut map = serializer.serialize_map(Some(3))?;
                map.serialize_entry("ok", &false)?;
                map.serialize_entry("reason", reason)?;
                map.serialize_entry("message", message)?;
                map.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for DynamicCordisStopResponse {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        let ok = value
            .get("ok")
            .and_then(serde_json::Value::as_bool)
            .ok_or_else(|| serde::de::Error::custom("missing boolean ok"))?;
        if ok {
            return Ok(Self::Ok { ok: true });
        }
        let reason = value
            .get("reason")
            .cloned()
            .map(DynamicCordisStopReason::deserialize)
            .transpose()
            .map_err(serde::de::Error::custom)?
            .ok_or_else(|| serde::de::Error::custom("missing stop failure reason"))?;
        let message = value
            .get("message")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| serde::de::Error::custom("missing stop failure message"))?;
        Ok(Self::Err {
            ok: false,
            reason,
            message: message.to_owned(),
        })
    }
}

/// Reason removing a Plugin failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DynamicCordisUndefineReason {
    PluginMissing,
}

/// Answer to removing a plugin and all of its package versions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DynamicCordisUndefineReceipt {
    Ok {
        ok: bool,
        was_running: bool,
    },
    Err {
        ok: bool,
        reason: DynamicCordisUndefineReason,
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

    pub fn error(reason: DynamicCordisUndefineReason, message: impl Into<String>) -> Self {
        Self::Err {
            ok: false,
            reason,
            message: message.into(),
        }
    }
}

impl Serialize for DynamicCordisUndefineReceipt {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeMap;
        match self {
            Self::Ok { was_running, .. } => {
                let mut map = serializer.serialize_map(Some(2))?;
                map.serialize_entry("ok", &true)?;
                map.serialize_entry("wasRunning", was_running)?;
                map.end()
            }
            Self::Err {
                reason, message, ..
            } => {
                let mut map = serializer.serialize_map(Some(3))?;
                map.serialize_entry("ok", &false)?;
                map.serialize_entry("reason", reason)?;
                map.serialize_entry("message", message)?;
                map.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for DynamicCordisUndefineReceipt {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        let ok = value
            .get("ok")
            .and_then(serde_json::Value::as_bool)
            .ok_or_else(|| serde::de::Error::custom("missing boolean ok"))?;
        if ok {
            return Ok(Self::Ok {
                ok: true,
                was_running: value
                    .get("wasRunning")
                    .and_then(serde_json::Value::as_bool)
                    .ok_or_else(|| serde::de::Error::custom("missing wasRunning"))?,
            });
        }
        let reason = value
            .get("reason")
            .cloned()
            .map(DynamicCordisUndefineReason::deserialize)
            .transpose()
            .map_err(serde::de::Error::custom)?
            .ok_or_else(|| serde::de::Error::custom("missing undefine failure reason"))?;
        let message = value
            .get("message")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| serde::de::Error::custom("missing undefine failure message"))?;
        Ok(Self::Err {
            ok: false,
            reason,
            message: message.to_owned(),
        })
    }
}
