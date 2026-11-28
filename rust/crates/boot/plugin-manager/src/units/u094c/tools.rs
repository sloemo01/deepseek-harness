//! Agent-facing `plugin_manager` tool contract helpers.
//!
//! Cordis tool registration is an integration hook owned by the application
//! composition layer. This unit implements the complete action validation,
//! pagination projection, secret-free serialization shape, and outcome-specific
//! `nextStep` behavior so the registration shim can remain mechanical.

use super::types::{
    ChangeApplication, ChangeResult, ManagementErrorCode, PluginInstallFailureKind, RestartReason,
};
use serde_json::{Map, Value};

pub const TOOL_NAME: &str = "plugin_manager";
pub const TOOL_INJECT: [&str; 3] = ["tools", "pluginManager", "sandboxPolicy"];

pub const TOOL_DESCRIPTION: &str = "List plugins or bundles in the current profile, enable or disable them, install a bundle, or remove an installed bundle. Every action requires danger-full-access permission or approval for this call. Approval does not change the session permission mode. Changes affect every session in this profile. List first to obtain exact identifiers. Package installation can execute allowed build scripts. The application field of a change result is authoritative: applied means the change is in effect and needs no restart; any other value carries nextStep, which says what to do or tell the user. Unmet DSH version requirements (engines.dsh, else DSH peer dependencies) block installation and activation. Version exemptions risk crashes and data loss: warn the user and obtain explicit permission for the exact plugin and runtime versions before granting one.";

/// What the model does next for each refusal the manager reports.
pub fn error_step(code: ManagementErrorCode) -> &'static str {
    match code {
        ManagementErrorCode::ManagementRequired => {
            "This entry belongs to plugin management itself and cannot be changed."
        }
        ManagementErrorCode::Unaddressable => {
            "This entry has no unique profile patch target; tell the user to edit the profile patch file directly."
        }
        ManagementErrorCode::UnknownPlugin => "Call list_plugins and retry with an exact entryId.",
        ManagementErrorCode::InvalidSpec => {
            "Retry with an npm package name, a git URL, a tarball URL, or an absolute local directory."
        }
        ManagementErrorCode::AlreadyInstalled => {
            "The package is already installed. To reload its files after an in-place change, call set_plugin with enabled true on its entry from list_plugins; to install another version, call remove_bundle first, then install_bundle again."
        }
        ManagementErrorCode::AmbiguousInstall => {
            "The dependency change named no single package; call list_bundles to see what was installed."
        }
        ManagementErrorCode::NotBundle => {
            "The package declares no dsh.bundle and cannot be managed as a plugin; install a DSH plugin bundle instead."
        }
        ManagementErrorCode::NotRemovable => {
            "Call list_bundles; only bundles marked removable can be removed."
        }
        ManagementErrorCode::StopProfile => {
            "This profile runs without HMR; tell the user to stop DSH and run `dsh plugin --profile <profile> remove <bundle>`."
        }
        ManagementErrorCode::BundleInUse => {
            "Call list_plugins, disable the entries from other layers that still use this bundle, then retry."
        }
        ManagementErrorCode::StaleApproval => {
            "Call install_bundle again without approvedBuilds to read the current pendingBuilds."
        }
        ManagementErrorCode::IncompatibleVersion => {
            "Install a version compatible with the running DSH. A version exemption needs the user's explicit acceptance of crash and data-loss risk."
        }
        ManagementErrorCode::UnsupportedPlatform => {
            "This bundle cannot run on the current Host platform; ask the user to use a supported Host."
        }
        ManagementErrorCode::UnexpectedPackage => {
            "The source installed another package or version than requested and was rolled back; report this to the user."
        }
        ManagementErrorCode::OperationError => {
            "Report the diagnostic to the user; retry only after its cause is addressed."
        }
    }
}

/// What the model does next for each package-manager failure.
pub fn failure_step(kind: PluginInstallFailureKind) -> Option<&'static str> {
    match kind {
        PluginInstallFailureKind::PnpmMissing => {
            Some("pnpm is not available to DSH; tell the user to install pnpm.")
        }
        PluginInstallFailureKind::Timeout => Some("Retry, or retry with another registry."),
        PluginInstallFailureKind::NotFound => {
            Some("Check the package name and version with the user, then retry.")
        }
        PluginInstallFailureKind::NoMatchingVersion => Some("Retry with a published version."),
        PluginInstallFailureKind::Network => Some("Retry later or pass another registry."),
        PluginInstallFailureKind::DiskFull => Some("Tell the user to free disk space, then retry."),
        PluginInstallFailureKind::Permission => Some(
            "Tell the user DSH cannot write the profile directory; retry after they fix its permissions.",
        ),
        PluginInstallFailureKind::BuildBlocked => Some(
            "Ask the user whether to allow the install scripts of the packages in pendingBuilds; if they approve, retry with approvedBuilds.",
        ),
        PluginInstallFailureKind::Integrity | PluginInstallFailureKind::Unknown => None,
    }
}

/// Why a change waits for a restart, as the model tells the user.
pub fn restart_step(reason: RestartReason) -> &'static str {
    match reason {
        RestartReason::NoHmr => "this profile applies changes only at startup",
        RestartReason::PackageMoved => {
            "an installed package now resolves to another directory, or the change replaces a package the DSH installation provides; remove a package before installing it from another location"
        }
        RestartReason::HostModule => "the change reaches modules DSH itself loaded",
        RestartReason::UnmanagedPlugin => {
            "the change reaches a plugin running outside the plugin list"
        }
        RestartReason::ModuleComparison => "DSH could not compare loaded plugins with their files",
    }
}

/// The model-facing result of a change: the manager result plus the next step
/// its outcome calls for. The serialized shape is the TypeScript shape:
/// `nextStep` is absent only when the change is plainly applied.
pub fn with_next_step(result: &ChangeResult) -> Value {
    let mut value = serde_json::to_value(result).unwrap_or(Value::Null);
    let next = match result.application {
        ChangeApplication::Applied => None,
        ChangeApplication::Cancelled => Some("The installation was cancelled and its files restored; nothing changed.".to_owned()),
        ChangeApplication::Overridden => Some("Saved, but a higher-priority layer such as the agent preset overrides it; tell the user it is not in effect.".to_owned()),
        ChangeApplication::RestartRequired => {
            let reason = result.restart_reason.map(|reason| format!(": {}", restart_step(reason))).unwrap_or_default();
            Some(format!("Tell the user to restart DSH to apply this change{reason}."))
        }
        ChangeApplication::Failed => {
            let code = result.error.as_ref().map(|error| error.code).unwrap_or(ManagementErrorCode::OperationError);
            let kind = (code == ManagementErrorCode::OperationError)
                .then(|| result.package_result.as_ref().and_then(|package| package.kind))
                .flatten();
            Some(kind.and_then(failure_step).unwrap_or_else(|| error_step(code)).to_owned())
        }
    };
    if let (Some(next), Value::Object(object)) = (next, &mut value) {
        object.insert("nextStep".into(), Value::String(next));
    }
    value
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolArgsError(pub Vec<String>);

impl std::fmt::Display for ToolArgsError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0.join("; "))
    }
}
impl std::error::Error for ToolArgsError {}

/// Validate and normalize list pagination exactly as the tool schema executor does.
pub fn pagination(
    offset: Option<Value>,
    limit: Option<Value>,
) -> Result<(usize, usize), ToolArgsError> {
    fn integer(value: Option<Value>, default: usize) -> Result<Option<usize>, ()> {
        match value {
            None | Some(Value::Null) => Ok(Some(default)),
            Some(Value::Number(number)) => number
                .as_u64()
                .filter(|value| *value <= usize::MAX as u64)
                .map(|value| Some(value as usize))
                .ok_or(()),
            _ => Err(()),
        }
    }
    let offset = integer(offset, 0)
        .map_err(|_| {
            ToolArgsError(vec![
                "offset must be a non-negative integer and limit must be an integer from 1 to 100"
                    .into(),
            ])
        })?
        .unwrap();
    let limit = integer(limit, 25)
        .map_err(|_| {
            ToolArgsError(vec![
                "offset must be a non-negative integer and limit must be an integer from 1 to 100"
                    .into(),
            ])
        })?
        .unwrap();
    if limit < 1 || limit > 100 {
        return Err(ToolArgsError(vec![
            "offset must be a non-negative integer and limit must be an integer from 1 to 100"
                .into(),
        ]));
    }
    Ok((offset, limit))
}

fn strip_key(mut row: Map<String, Value>, key: &str) -> Map<String, Value> {
    row.remove(key);
    row
}

/// Project one page of list rows into the model-visible output. Plugin metadata
/// and GUI-only bundle fields are intentionally not model context.
pub fn list_page(rows: Vec<Value>, offset: usize, limit: usize) -> Value {
    let total = rows.len();
    let entries: Vec<Value> = rows
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|row| match row {
            Value::Object(mut object) => {
                object = strip_key(object, "meta");
                if object.contains_key("rows") {
                    object = strip_key(object, "update");
                    object = strip_key(object, "listedByDefault");
                    if let Some(Value::Array(items)) = object.get_mut("rows") {
                        for item in items {
                            if let Value::Object(row_object) = item {
                                row_object.remove("meta");
                            }
                        }
                    }
                }
                Value::Object(object)
            }
            row => row,
        })
        .collect();
    let next_offset = if offset + entries.len() < total {
        Value::from(offset + entries.len())
    } else {
        Value::Null
    };
    serde_json::json!({"entries": entries, "total": total, "nextOffset": next_offset})
}

/// Tool JSON schema parameters, represented as data for the Cordis integration shim.
pub fn parameters_schema() -> Value {
    serde_json::json!({
        "action": {"type":"string","required":true,"enum":["list_plugins","list_bundles","set_plugin","set_bundle","install_bundle","remove_bundle","list_version_exemptions","set_version_exemption"],"description":"Management operation."},
        "target": {"type":"string","description":"Plugin entry id, bundle package name, or installation spec, according to action. For an Official catalog entry, pass list_bundles installTarget.spec to install_bundle."},
        "enabled": {"type":"boolean","description":"Required for set operations; defaults to true for installation. For set_version_exemption, true grants and false revokes."},
        "runtimeVersion": {"type":"string","description":"For set_version_exemption: exact DSH version from list_version_exemptions. Target must be the manifest package-name@version, not an alias or version range."},
        "acceptRisk": {"type":"boolean","description":"For granting an exemption: true only after warning the user about possible crashes and data loss and receiving explicit permission for this exact plugin/runtime pair. General installation permission is not enough."},
        "approvedBuilds": {"type":"array","items":{"type":"string"},"description":"For install_bundle: pass names from pendingBuilds only after the user explicitly approves running their install scripts in the conversation. This grants persistent permission for this profile."},
        "registry": {"type":"string","description":"For install_bundle: the npm registry URL asked first, when the user names one; otherwise the configured registry is asked, and its configured fallbacks while a registry is unreachable."},
        "offset": {"type":"number","description":"Zero-based list offset; defaults to 0."},
        "limit": {"type":"number","description":"List page size, from 1 to 100; defaults to 25."}
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u094c::types::ChangeStage;

    #[test]
    fn restart_result_carries_reason_copy() {
        let result = ChangeResult::initial(ChangeStage::Enable, "x", false);
        let value = with_next_step(&result);
        assert_eq!(
            value["nextStep"],
            "Tell the user to restart DSH to apply this change: this profile applies changes only at startup."
        );
    }

    #[test]
    fn pagination_enforces_bounds() {
        assert_eq!(pagination(None, None).unwrap(), (0, 25));
        assert!(pagination(Some(serde_json::json!(-1)), None).is_err());
        assert!(pagination(None, Some(serde_json::json!(101))).is_err());
    }
}

/// Execute one validated `plugin_manager` call against the native manager.
///
/// Sandbox escalation and Cordis registration remain host integration seams;
/// this function assumes that approval has already been granted, exactly as the
/// TypeScript executor does after `approveEscalation` returns.
pub async fn execute_plugin_manager_tool(
    manager: &crate::units::u094b::manager::PluginManager,
    args: &Value,
) -> Result<Value, ToolArgsError> {
    let object = args.as_object().cloned().unwrap_or_default();
    let action = object.get("action").and_then(Value::as_str).unwrap_or("");
    let target = object.get("target").and_then(Value::as_str);
    let enabled = object.get("enabled").and_then(Value::as_bool);
    match action {
        "list_version_exemptions" => Ok(manager.list_version_exemptions()),
        "set_version_exemption" => {
            let runtime_version = object.get("runtimeVersion").and_then(Value::as_str);
            let (Some(target), Some(runtime_version), Some(enabled)) =
                (target, runtime_version, enabled)
            else {
                return Err(ToolArgsError(vec![
                    "target package-name@version, runtimeVersion, and enabled are required".into(),
                ]));
            };
            let accept_risk = object.get("acceptRisk").and_then(Value::as_bool);
            manager
                .set_version_exemption(target, runtime_version, enabled, accept_risk)
                .await
                .map(|result| with_next_step(&result))
                .map_err(|error| ToolArgsError(vec![error]))
        }
        "list_plugins" | "list_bundles" => {
            let (offset, limit) =
                pagination(object.get("offset").cloned(), object.get("limit").cloned())?;
            let rows: Vec<Value> = if action == "list_plugins" {
                manager
                    .list_plugins()
                    .map_err(|error| ToolArgsError(vec![error]))?
                    .into_iter()
                    .map(|row| serde_json::to_value(row).unwrap_or(Value::Null))
                    .collect()
            } else {
                manager
                    .list_bundles()
                    .map_err(|error| ToolArgsError(vec![error]))?
                    .into_iter()
                    .map(|row| serde_json::to_value(row).unwrap_or(Value::Null))
                    .collect()
            };
            Ok(list_page(rows, offset, limit))
        }
        "set_plugin" | "set_bundle" => {
            let (Some(target), Some(enabled)) = (target, enabled) else {
                return Err(ToolArgsError(vec![
                    "target and enabled are required".into(),
                ]));
            };
            let result = if action == "set_plugin" {
                manager.set_plugin_enabled(target, enabled).await
            } else {
                manager.set_bundle_enabled(target, enabled).await
            };
            result
                .map(|result| with_next_step(&result))
                .map_err(|error| ToolArgsError(vec![error]))
        }
        "install_bundle" => {
            let Some(target) = target else {
                return Err(ToolArgsError(vec![
                    "target package spec is required".into(),
                ]));
            };
            let approved_builds =
                object
                    .get("approvedBuilds")
                    .and_then(Value::as_array)
                    .map(|rows| {
                        rows.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect::<Vec<_>>()
                    });
            let registry = object
                .get("registry")
                .and_then(Value::as_str)
                .map(|registry| Some(registry.to_owned()));
            manager
                .install_bundle(
                    target,
                    Some(crate::units::u094c::types::InstallBundleOptions {
                        enabled,
                        save_exact: None,
                        request_id: None,
                        approved_builds,
                        registry,
                        expected: None,
                    }),
                )
                .await
                .map(|result| with_next_step(&result))
                .map_err(|error| ToolArgsError(vec![error]))
        }
        "remove_bundle" => {
            let Some(target) = target else {
                return Err(ToolArgsError(vec!["target bundle name is required".into()]));
            };
            manager
                .remove_bundle(target)
                .await
                .map(|result| with_next_step(&result))
                .map_err(|error| ToolArgsError(vec![error]))
        }
        _ => Err(ToolArgsError(vec![format!("unknown action: {action}")])),
    }
}

/// Sandboxed execution and user approval are one operation-local authorization
/// decision. Production composition injects the adapter that resolves the real
/// `sandboxPolicy` and, when escalation is needed, the real `approval` service.
/// The manager tool itself never stores approval state.
#[dsh_prelude::async_trait]
pub trait PluginManagerAuthorization: Send + Sync {
    async fn authorize(
        &self,
        args: &Value,
        exec: &dsh_core_tools::units::u022b::ToolRunContext,
    ) -> Result<(), dsh_core_tools::units::u022b::HarnessError>;
}

/// Concrete Cordis service wrapper for the authorization trait object.
pub struct PluginManagerAuthorizationService(pub std::sync::Arc<dyn PluginManagerAuthorization>);

pub const PLUGIN_MANAGER_AUTHORIZATION_SERVICE: &str = "pluginManagerAuthorization";

fn authorization_unavailable() -> dsh_core_tools::units::u022b::HarnessError {
    dsh_core_tools::units::u022b::HarnessError::named(
        "ApprovalError",
        "plugin management requires danger-full-access or an available user approval answerer",
        "APPROVAL_UNAVAILABLE",
    )
}

/// Build the exact canonical `plugin_manager` model tool. Model output remains
/// the oracle's JSON string; pagination and redaction happen before encoding.
pub fn plugin_manager_tool_definition(
    manager: std::sync::Arc<crate::units::u094b::manager::PluginManager>,
    authorization: Option<std::sync::Arc<dyn PluginManagerAuthorization>>,
) -> Result<dsh_core_tools::units::u022b::ToolDefinition, dsh_core_tools::units::u022b::HarnessError>
{
    use dsh_core_tools::units::u022b::presentation::{GenericCallView, ToolCallView};
    use dsh_core_tools::units::u022b::{
        ContentBlock, DefineToolOptions, HarnessError, ToolCallKind, define_tool,
    };
    define_tool(DefineToolOptions {
        name: TOOL_NAME.into(),
        description: TOOL_DESCRIPTION.into(),
        parameters: parameters_schema(),
        output_schema: serde_json::json!({"type":"string"}),
        render: std::sync::Arc::new(|_, value| {
            Ok(vec![ContentBlock::Text {
                text: value
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| value.to_string()),
            }])
        }),
        presentation_meta: None,
        defer_loading: None,
        timeout_ms: None,
        is_concurrency_safe: Some(std::sync::Arc::new(|args| {
            args.get("action")
                .and_then(Value::as_str)
                .is_some_and(|action| action.starts_with("list_"))
        })),
        execute: std::sync::Arc::new(move |args, exec| {
            let manager = manager.clone();
            let authorization = authorization.clone();
            Box::pin(async move {
                if exec.signal().aborted() {
                    return Err(exec.signal().reason().unwrap_or_else(|| {
                        HarnessError::abort("tool call was aborted", "ABORTED")
                    }));
                }
                let Some(authorization) = authorization else {
                    return Err(authorization_unavailable());
                };
                authorization.authorize(&args, &exec).await?;
                if exec.signal().aborted() {
                    return Err(exec.signal().reason().unwrap_or_else(|| {
                        HarnessError::abort("tool call was aborted", "ABORTED")
                    }));
                }
                let value = execute_plugin_manager_tool(manager.as_ref(), &args)
                    .await
                    .map_err(|error| {
                        HarnessError::named("ToolArgsError", error.to_string(), "TOOL_ARGS_ERROR")
                    })?;
                serde_json::to_string(&value)
                    .map(Value::String)
                    .map_err(|error| {
                        HarnessError::harness(
                            error.to_string(),
                            "PLUGIN_MANAGER_RESULT_SERIALIZATION_FAILED",
                        )
                    })
            })
        }),
        project_content: None,
        finalize_content: None,
        present_call: Some(std::sync::Arc::new(|args| {
            let action = args.get("action").and_then(Value::as_str).unwrap_or("");
            Some(ToolCallView::Generic(GenericCallView {
                title: "Manage profile plugins".into(),
                kind: Some(if action.starts_with("list_") {
                    ToolCallKind::Read
                } else {
                    ToolCallKind::Other
                }),
                raw_input: Some(args.clone()),
                ..GenericCallView::default()
            }))
        })),
        present_result: None,
    })
}

/// Function-plugin form of the oracle `@deepseek-ai/dsh-plugin-manager/tools`
/// entry. Registration is a reversible activation effect.
pub struct PluginManagerToolPlugin;

#[dsh_prelude::async_trait]
impl dsh_cordis::Plugin for PluginManagerToolPlugin {
    fn name(&self) -> &'static str {
        "tool-plugin-manager"
    }

    async fn apply(&self, ctx: &dsh_cordis::Context) -> dsh_prelude::anyhow::Result<()> {
        let tools = ctx
            .get::<dsh_core_tools::units::u022a::ToolRegistry>("tools")
            .ok_or_else(|| {
                dsh_prelude::anyhow::anyhow!("tool-plugin-manager requires the `tools` service")
            })?;
        let manager = ctx
            .get::<crate::units::u094b::manager::PluginManager>(
                crate::units::u094b::manager::PLUGIN_MANAGER_SERVICE_KEY,
            )
            .ok_or_else(|| {
                dsh_prelude::anyhow::anyhow!(
                    "tool-plugin-manager requires the `pluginManager` service"
                )
            })?;
        let authorization = ctx
            .get::<PluginManagerAuthorizationService>(PLUGIN_MANAGER_AUTHORIZATION_SERVICE)
            .map(|service| service.0.clone());
        let definition = plugin_manager_tool_definition(manager, authorization)
            .map_err(|error| dsh_prelude::anyhow::anyhow!(error.to_string()))?;
        let mut registration = tools
            .register(std::sync::Arc::new(definition))
            .map_err(|error| dsh_prelude::anyhow::anyhow!(error.to_string()))?;
        ctx.effect(move || async move {
            registration.dispose();
        })?;
        Ok(())
    }
}

/// Native Loader factory for `@deepseek-ai/dsh-plugin-manager/tools`.
pub struct PluginManagerToolNativeFactory {
    required: Vec<String>,
}

impl Default for PluginManagerToolNativeFactory {
    fn default() -> Self {
        Self {
            required: vec![
                "tools".into(),
                "pluginManager".into(),
                "sandboxPolicy".into(),
            ],
        }
    }
}

impl dsh_vendor_loader::units::u101b::NativeFactory for PluginManagerToolNativeFactory {
    fn required_services(&self) -> &[String] {
        &self.required
    }

    fn create(
        &self,
        _: Value,
    ) -> dsh_prelude::anyhow::Result<std::sync::Arc<dyn dsh_cordis::Plugin>> {
        Ok(std::sync::Arc::new(PluginManagerToolPlugin))
    }
}
