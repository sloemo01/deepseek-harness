//! Host-half dynamic Cordis plugin runner.
//!
//! This unit owns the process-local dynamic package inventory, approval-indexed
//! activation state, guarded host-half lifecycle decisions, and inspect-provider
//! routing. Sandboxed JavaScript evaluation itself is deliberately narrow: source
//! is validated and packaged here, while execution is handed to the host's
//! versioned Cordis bridge facade by the caller.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub type CordisDynamicPluginId = String;
pub type CordisDynamicPackageId = String;
pub type CordisDynamicPluginRunId = String;
pub type ApprovalRequestId = String;
pub type CordisInspectRequestId = String;
pub type SessionId = String;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CordisInspectPlatform {
    Host,
    Client,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisInspectMethodManifest {
    pub name: String,
    pub description: String,
    pub input_schema: Value,
    pub output_schema: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisInspectProviderManifest {
    pub id: String,
    pub description: String,
    pub methods: Vec<CordisInspectMethodManifest>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisInspectProviderView {
    #[serde(flatten)]
    pub manifest: CordisInspectProviderManifest,
    pub platform: CordisInspectPlatform,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisInspectQueryRequest {
    pub request_id: CordisInspectRequestId,
    pub agent_id: SessionId,
    pub provider: String,
    pub method: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "ok", rename_all = "camelCase")]
pub enum CordisInspectQueryResolution {
    #[serde(rename = "true")]
    Ok { data: Value },
    #[serde(rename = "false")]
    Err {
        reason: CordisInspectFailureReason,
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CordisInspectFailureReason {
    ProviderMissing,
    MethodMissing,
    InvalidInput,
    ProviderError,
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CordisDynamicRunMode {
    Run,
    Update,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum RequestRunOutcome {
    Approved,
    Completed,
    Rejected,
    Cancelled,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CordisHalfLifecycle {
    Absent,
    Pending,
    Stopped,
    Running,
    Waiting,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CordisHalfState {
    pub status: CordisHalfLifecycle,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub waiting_for: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl CordisHalfState {
    pub fn absent() -> Self {
        Self {
            status: CordisHalfLifecycle::Absent,
            waiting_for: Vec::new(),
            error: None,
        }
    }
    pub fn pending() -> Self {
        Self {
            status: CordisHalfLifecycle::Pending,
            waiting_for: Vec::new(),
            error: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CordisRunPhase {
    Approval,
    HostLoad,
    HostApply,
    ClientLoad,
    ClientApply,
    ClientRender,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq)]
pub struct DynamicCordisDefinition {
    pub package_id: CordisDynamicPackageId,
    pub name: String,
    pub purpose: String,
    pub host_code: Option<String>,
    pub client_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DynamicCordisRun {
    pub plugin_run_id: CordisDynamicPluginRunId,
    pub package_id: CordisDynamicPackageId,
    pub handlers: BTreeMap<String, String>,
    pub handler_disposers: usize,
    pub reported_runtime_errors: BTreeSet<String>,
    pub started_for_request: Option<ApprovalRequestId>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DynamicCordisPlugin {
    pub plugin_id: CordisDynamicPluginId,
    pub session_id: SessionId,
    pub packages: BTreeMap<CordisDynamicPackageId, DynamicCordisDefinition>,
    pub approved_client_packages: BTreeSet<CordisDynamicPackageId>,
    pub client_version_updates_approved: bool,
    pub current_package_id: Option<CordisDynamicPackageId>,
    pub next_package_id: Option<CordisDynamicPackageId>,
    pub run: Option<DynamicCordisRun>,
    pub latest_run: Option<DynamicCordisRunAttempt>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DynamicCordisPendingRequest {
    pub agent_id: SessionId,
    pub plugin_id: CordisDynamicPluginId,
    pub package_id: CordisDynamicPackageId,
    pub plugin_run_id: CordisDynamicPluginRunId,
    pub mode: CordisDynamicRunMode,
    pub requires_approval: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum DynamicCordisPluginTarget {
    New { id_prefix: String },
    Existing { plugin_id: CordisDynamicPluginId },
}

#[derive(Debug, Clone, PartialEq)]
pub struct DynamicCordisDefineRequest {
    pub session_id: SessionId,
    pub plugin: DynamicCordisPluginTarget,
    pub name: String,
    pub purpose: String,
    pub host_code: Option<String>,
    pub client_code: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DynamicCordisDefineReceipt {
    pub plugin_id: CordisDynamicPluginId,
    pub package_id: CordisDynamicPackageId,
    pub name: String,
    pub purpose: String,
    pub has_host_half: bool,
    pub has_client_half: bool,
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum DynamicCordisError {
    #[error("dynamic plugin id prefix must be 2-32 lowercase letters, digits, or hyphens")]
    InvalidPrefix,
    #[error("a dynamic package needs host code, client code, or both")]
    EmptyPackage,
    #[error("unknown dynamic plugin `{0}`")]
    UnknownPlugin(String),
    #[error("unknown dynamic package `{0}`")]
    UnknownPackage(String),
    #[error("a plugin cannot be moved between sessions")]
    WrongSession,
    #[error("unknown approval request `{0}`")]
    UnknownApproval(String),
    #[error("dynamic host source rejected by sandbox validation: {0}")]
    Sandbox(String),
}

#[derive(Debug, Default)]
pub struct DynamicCordisRegistry {
    plugins: HashMap<CordisDynamicPluginId, DynamicCordisPlugin>,
    pending_requests: HashMap<ApprovalRequestId, DynamicCordisPendingRequest>,
    next_plugin: u64,
    next_package: u64,
    next_run: u64,
    next_approval: u64,
}

impl DynamicCordisRegistry {
    pub fn mint_plugin_id(&mut self, prefix: &str) -> CordisDynamicPluginId {
        loop {
            self.next_plugin += 1;
            let id = format!("{prefix}-{}", self.next_plugin);
            if !self.plugins.contains_key(&id) {
                return id;
            }
        }
    }
    pub fn mint_package_id(&mut self) -> CordisDynamicPackageId {
        self.next_package += 1;
        format!("pkg-{}", self.next_package)
    }
    pub fn mint_plugin_run_id(&mut self) -> CordisDynamicPluginRunId {
        self.next_run += 1;
        format!("run-{}", self.next_run)
    }
    pub fn mint_approval_id(&mut self) -> ApprovalRequestId {
        self.next_approval += 1;
        format!("approval-{}", self.next_approval)
    }

    pub fn define(
        &mut self,
        request: DynamicCordisDefineRequest,
    ) -> Result<DynamicCordisDefineReceipt, DynamicCordisError> {
        if request.host_code.is_none() && request.client_code.is_none() {
            return Err(DynamicCordisError::EmptyPackage);
        }
        for source in [request.host_code.as_deref(), request.client_code.as_deref()]
            .into_iter()
            .flatten()
        {
            validate_dynamic_source(source)?;
        }
        let plugin_id = match request.plugin {
            DynamicCordisPluginTarget::New { id_prefix } => {
                validate_prefix(&id_prefix)?;
                let plugin_id = self.mint_plugin_id(&id_prefix);
                self.plugins.insert(
                    plugin_id.clone(),
                    DynamicCordisPlugin {
                        plugin_id: plugin_id.clone(),
                        session_id: request.session_id.clone(),
                        packages: BTreeMap::new(),
                        approved_client_packages: BTreeSet::new(),
                        client_version_updates_approved: false,
                        current_package_id: None,
                        next_package_id: None,
                        run: None,
                        latest_run: None,
                    },
                );
                plugin_id
            }
            DynamicCordisPluginTarget::Existing { plugin_id } => {
                let plugin = self
                    .plugins
                    .get(&plugin_id)
                    .ok_or_else(|| DynamicCordisError::UnknownPlugin(plugin_id.clone()))?;
                if plugin.session_id != request.session_id {
                    return Err(DynamicCordisError::WrongSession);
                }
                plugin_id
            }
        };
        let package_id = self.mint_package_id();
        let definition = DynamicCordisDefinition {
            package_id: package_id.clone(),
            name: request.name.clone(),
            purpose: request.purpose.clone(),
            host_code: request.host_code,
            client_code: request.client_code,
        };
        let receipt = DynamicCordisDefineReceipt {
            plugin_id: plugin_id.clone(),
            package_id: package_id.clone(),
            name: request.name,
            purpose: request.purpose,
            has_host_half: definition.host_code.is_some(),
            has_client_half: definition.client_code.is_some(),
        };
        self.plugins
            .get_mut(&plugin_id)
            .expect("plugin inserted or checked")
            .packages
            .insert(package_id, definition);
        Ok(receipt)
    }

    pub fn plugin(&self, id: &str) -> Option<&DynamicCordisPlugin> {
        self.plugins.get(id)
    }
    pub fn plugin_mut(&mut self, id: &str) -> Option<&mut DynamicCordisPlugin> {
        self.plugins.get_mut(id)
    }
    pub fn plugins(&self) -> impl Iterator<Item = &DynamicCordisPlugin> {
        self.plugins.values()
    }

    /// Create one pending activation and its immutable attempt row.
    pub fn begin_request(
        &mut self,
        plugin_id: &str,
        package_id: &str,
        mode: CordisDynamicRunMode,
    ) -> Result<(ApprovalRequestId, DynamicCordisRunAttempt), DynamicCordisError> {
        let approval = self.mint_approval_id();
        let run = self.mint_plugin_run_id();
        let plugin = self
            .plugins
            .get_mut(plugin_id)
            .ok_or_else(|| DynamicCordisError::UnknownPlugin(plugin_id.into()))?;
        let package = plugin
            .packages
            .get(package_id)
            .ok_or_else(|| DynamicCordisError::UnknownPackage(package_id.into()))?;
        let requires_approval = package.client_code.is_some()
            && !plugin.client_version_updates_approved
            && !plugin.approved_client_packages.contains(package_id);
        let attempt = DynamicCordisRunAttempt {
            plugin_run_id: run.clone(),
            package_id: package_id.into(),
            mode,
            status: if requires_approval {
                CordisRunStatus::AwaitingApproval
            } else {
                CordisRunStatus::StartingHost
            },
            approval_request_id: Some(approval.clone()),
            requires_approval: Some(requires_approval),
            host: if package.host_code.is_some() {
                CordisHalfState::pending()
            } else {
                CordisHalfState::absent()
            },
            client: if package.client_code.is_some() {
                CordisHalfState::pending()
            } else {
                CordisHalfState::absent()
            },
            error: None,
        };
        plugin.next_package_id = Some(package_id.into());
        plugin.latest_run = Some(attempt.clone());
        self.pending_requests.insert(
            approval.clone(),
            DynamicCordisPendingRequest {
                agent_id: plugin.session_id.clone(),
                plugin_id: plugin_id.into(),
                package_id: package_id.into(),
                plugin_run_id: run,
                mode,
                requires_approval,
            },
        );
        Ok((approval, attempt))
    }

    pub fn pending_request(&self, approval: &str) -> Option<&DynamicCordisPendingRequest> {
        self.pending_requests.get(approval)
    }

    /// Resolve approval state. Rejection is terminal and recorded before the request leaves the index.
    pub fn resolve_approval(
        &mut self,
        approval: &str,
        approved: bool,
    ) -> Result<DynamicCordisPendingRequest, DynamicCordisError> {
        let pending = self
            .pending_requests
            .remove(approval)
            .ok_or_else(|| DynamicCordisError::UnknownApproval(approval.into()))?;
        if let Some(plugin) = self.plugins.get_mut(&pending.plugin_id) {
            if approved {
                plugin
                    .approved_client_packages
                    .insert(pending.package_id.clone());
                if let Some(attempt) = &mut plugin.latest_run {
                    if attempt.plugin_run_id == pending.plugin_run_id {
                        attempt.status = CordisRunStatus::StartingHost;
                    }
                }
            } else if let Some(attempt) = &mut plugin.latest_run {
                if attempt.plugin_run_id == pending.plugin_run_id {
                    attempt.status = CordisRunStatus::Rejected;
                    attempt.error = Some(CordisRunDiagnostic {
                        phase: CordisRunPhase::Approval,
                        message: "the user rejected this dynamic package".into(),
                        stack: None,
                        plugin_id: pending.plugin_id.clone(),
                        package_id: pending.package_id.clone(),
                        plugin_run_id: pending.plugin_run_id.clone(),
                    });
                }
            }
        }
        Ok(pending)
    }

    /// Mark an activation as physically running and record it as the plugin's current version.
    pub fn commit_run(
        &mut self,
        plugin_id: &str,
        package_id: &str,
        run_id: &str,
    ) -> Result<(), DynamicCordisError> {
        let plugin = self
            .plugins
            .get_mut(plugin_id)
            .ok_or_else(|| DynamicCordisError::UnknownPlugin(plugin_id.into()))?;
        if !plugin.packages.contains_key(package_id) {
            return Err(DynamicCordisError::UnknownPackage(package_id.into()));
        }
        plugin.current_package_id = Some(package_id.into());
        plugin.next_package_id = None;
        plugin.run = Some(DynamicCordisRun {
            plugin_run_id: run_id.into(),
            package_id: package_id.into(),
            handlers: BTreeMap::new(),
            handler_disposers: 0,
            reported_runtime_errors: BTreeSet::new(),
            started_for_request: None,
        });
        if let Some(attempt) = &mut plugin.latest_run {
            if attempt.plugin_run_id == run_id {
                attempt.status = CordisRunStatus::Running;
                if attempt.host.status != CordisHalfLifecycle::Absent {
                    attempt.host.status = CordisHalfLifecycle::Running;
                }
                if attempt.client.status != CordisHalfLifecycle::Absent {
                    attempt.client.status = CordisHalfLifecycle::Running;
                }
                attempt.error = None;
            }
        }
        Ok(())
    }

    /// Withdraw an exact run; stale withdrawals for a replaced run are ignored.
    pub fn stop_run(&mut self, plugin_id: &str, run_id: &str) -> bool {
        let Some(plugin) = self.plugins.get_mut(plugin_id) else {
            return false;
        };
        if plugin
            .run
            .as_ref()
            .is_none_or(|run| run.plugin_run_id != run_id)
        {
            return false;
        }
        plugin.run = None;
        if let Some(attempt) = &mut plugin.latest_run {
            if attempt.plugin_run_id == run_id {
                attempt.status = CordisRunStatus::Stopped;
                if attempt.host.status != CordisHalfLifecycle::Absent {
                    attempt.host.status = CordisHalfLifecycle::Stopped;
                }
                if attempt.client.status != CordisHalfLifecycle::Absent {
                    attempt.client.status = CordisHalfLifecycle::Stopped;
                }
            }
        }
        true
    }
}

fn validate_prefix(prefix: &str) -> Result<(), DynamicCordisError> {
    let valid = (2..=32).contains(&prefix.len())
        && prefix
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !prefix.starts_with('-')
        && !prefix.ends_with('-');
    if valid {
        Ok(())
    } else {
        Err(DynamicCordisError::InvalidPrefix)
    }
}

/// Static source containment enforced before a host or client half reaches the JS bridge.
/// The bridge remains responsible for actual module isolation; this rejects inputs that can
/// never be represented safely by the narrow compatibility surface.
pub fn validate_dynamic_source(source: &str) -> Result<(), DynamicCordisError> {
    if source.is_empty() || source.len() > 512 * 1024 || source.contains('\0') {
        return Err(DynamicCordisError::Sandbox(
            "source must be non-empty UTF-8 text of at most 512 KiB without NUL bytes".into(),
        ));
    }
    if source.contains("import(")
        || source.contains("require(")
        || source.contains("process.")
        || source.contains("globalThis.")
    {
        return Err(DynamicCordisError::Sandbox(
            "dynamic source must not use dynamic imports, require, process, or globalThis".into(),
        ));
    }
    Ok(())
}

/// Services missing from a settled host fiber, in declaration order.
pub fn missing_services<'a>(
    available: &BTreeSet<&str>,
    declared: impl IntoIterator<Item = &'a str>,
) -> Vec<String> {
    declared
        .into_iter()
        .filter(|service| !available.contains(service))
        .map(str::to_owned)
        .collect()
}

/// Translate a startup collision into the user-actionable replacement diagnostic.
pub fn host_startup_error(message: &str) -> String {
    if message.contains("already registered") {
        format!(
            "{message} — to REPLACE something an earlier dynamic package registered, first stop that package through its runner or the Cordis panel before running the new version."
        )
    } else {
        message.into()
    }
}

#[derive(Debug, Default)]
pub struct CordisInspectRegistry {
    providers: HashMap<CordisInspectPlatform, HashMap<String, CordisInspectProviderManifest>>,
}

impl CordisInspectRegistry {
    pub fn register(
        &mut self,
        platform: CordisInspectPlatform,
        provider: CordisInspectProviderManifest,
    ) -> Option<CordisInspectProviderManifest> {
        self.providers
            .entry(platform)
            .or_default()
            .insert(provider.id.clone(), provider)
    }
    pub fn unregister(&mut self, platform: CordisInspectPlatform, id: &str) -> bool {
        self.providers
            .get_mut(&platform)
            .is_some_and(|providers| providers.remove(id).is_some())
    }
    pub fn directory(&self) -> Vec<CordisInspectProviderView> {
        let mut rows = Vec::new();
        for (platform, providers) in &self.providers {
            for provider in providers.values() {
                rows.push(CordisInspectProviderView {
                    manifest: provider.clone(),
                    platform: *platform,
                });
            }
        }
        rows.sort_by(|a, b| a.manifest.id.cmp(&b.manifest.id));
        rows
    }
    pub fn validate_query(
        &self,
        platform: CordisInspectPlatform,
        provider: &str,
        method: &str,
    ) -> CordisInspectQueryResolution {
        let Some(provider) = self
            .providers
            .get(&platform)
            .and_then(|providers| providers.get(provider))
        else {
            return CordisInspectQueryResolution::Err {
                reason: CordisInspectFailureReason::ProviderMissing,
                message: format!("inspect provider `{provider}` is not registered"),
            };
        };
        if provider.methods.iter().any(|row| row.name == method) {
            CordisInspectQueryResolution::Ok { data: Value::Null }
        } else {
            CordisInspectQueryResolution::Err {
                reason: CordisInspectFailureReason::MethodMissing,
                message: format!(
                    "inspect method `{method}` is not registered on provider `{}`",
                    provider.id
                ),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request() -> DynamicCordisDefineRequest {
        DynamicCordisDefineRequest {
            session_id: "s".into(),
            plugin: DynamicCordisPluginTarget::New {
                id_prefix: "clock".into(),
            },
            name: "Clock".into(),
            purpose: "show time".into(),
            host_code: Some("export function apply(ctx) {}".into()),
            client_code: None,
        }
    }

    #[test]
    fn define_mints_immutable_versions_and_rejects_bad_source() {
        let mut registry = DynamicCordisRegistry::default();
        let first = registry.define(request()).unwrap();
        assert_eq!(first.plugin_id, "clock-1");
        assert_eq!(first.package_id, "pkg-1");
        let mut second_req = request();
        second_req.plugin = DynamicCordisPluginTarget::Existing {
            plugin_id: first.plugin_id.clone(),
        };
        let second = registry.define(second_req).unwrap();
        assert_eq!(second.package_id, "pkg-2");
        assert!(
            registry
                .define(DynamicCordisDefineRequest {
                    host_code: Some("require('fs')".into()),
                    ..request()
                })
                .is_err()
        );
    }

    #[test]
    fn approval_and_commit_update_attempt_state() {
        let mut registry = DynamicCordisRegistry::default();
        let mut req = request();
        req.client_code = Some("export function apply(ctx) {}".into());
        let receipt = registry.define(req).unwrap();
        let (approval, attempt) = registry
            .begin_request(
                &receipt.plugin_id,
                &receipt.package_id,
                CordisDynamicRunMode::Run,
            )
            .unwrap();
        assert_eq!(attempt.status, CordisRunStatus::AwaitingApproval);
        registry.resolve_approval(&approval, true).unwrap();
        registry
            .commit_run(
                &receipt.plugin_id,
                &receipt.package_id,
                &attempt.plugin_run_id,
            )
            .unwrap();
        let plugin = registry.plugin(&receipt.plugin_id).unwrap();
        assert_eq!(
            plugin.current_package_id.as_deref(),
            Some(receipt.package_id.as_str())
        );
        assert_eq!(
            plugin.latest_run.as_ref().unwrap().status,
            CordisRunStatus::Running
        );
        assert!(registry.stop_run(&receipt.plugin_id, &attempt.plugin_run_id));
        assert!(!registry.stop_run(&receipt.plugin_id, &attempt.plugin_run_id));
    }

    #[test]
    fn inspect_registry_reports_missing_rows() {
        let mut registry = CordisInspectRegistry::default();
        assert!(matches!(
            registry.validate_query(CordisInspectPlatform::Host, "x", "m"),
            CordisInspectQueryResolution::Err {
                reason: CordisInspectFailureReason::ProviderMissing,
                ..
            }
        ));
        registry.register(
            CordisInspectPlatform::Host,
            CordisInspectProviderManifest {
                id: "x".into(),
                description: "d".into(),
                methods: vec![CordisInspectMethodManifest {
                    name: "m".into(),
                    description: "d".into(),
                    input_schema: Value::Null,
                    output_schema: Value::Null,
                }],
            },
        );
        assert!(matches!(
            registry.validate_query(CordisInspectPlatform::Host, "x", "m"),
            CordisInspectQueryResolution::Ok { .. }
        ));
    }
}
