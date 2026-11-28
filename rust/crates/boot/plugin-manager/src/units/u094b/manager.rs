//! Native profile plugin manager facade.
//!
//! This type owns the same profile files and pnpm operations as the TypeScript
//! manager. Live Cordis loader inventory, HMR application, approval UI, remote
//! events, and the Official bundle catalog are injected integration seams rather
//! than hidden global state; their absence is represented honestly as restart-
//! required/static inventory behavior.

use crate::units::u094a::{approve_builds, record_pending_builds};
use crate::units::u094b::install_spec::{ParsedInstallSpec, dependency_spec, parse_install_spec};
use crate::units::u094b::official_install_target::official_bundle_install_target;
use crate::units::u094c::operations::{
    OperationCancellation, PackageOperationContext, PackageOperationOptions, PackageViewOptions,
    anchor_path_spec, direct_dependencies, read_profile_registry, registry_arguments,
    run_plugin_command, view_profile_package,
};
use crate::units::u094c::patch::{PluginPatchContext, bundle_patch_rows, write_plugin_enabled};
use crate::units::u094c::registry::{
    RegistryFailureAttribution, attribute_failure, normalize_registry, registry_plan,
};
use crate::units::u094c::types::*;
use crate::units::u094c::versions::{
    VERSION_FIELDS, VERSION_LIST_FIELDS, newer_versions, version_facts,
};
use dsh_boot_app_boot::units::u093a::{
    PATCH_FILENAME, assert_bundle_platform, bundle_patch_paths, compose_entries,
    evaluate_plugin_compatibility, load_optional_patches, read_profile_compatibility,
    read_profile_manifest, read_profile_version_exemptions, resolve_bundle_dir,
    set_profile_version_exemption, write_profile_bundles,
};
use dsh_cordis::events::{EVENT_PLANE_SERVICE_KEY, EventPlane};
use dsh_cordis::{Context as CordisContext, Plugin};
use dsh_prelude::async_trait;
use dsh_util_atomic_write::{FileLockOptions, with_file_lock};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pub const NPMMIRROR_REGISTRY: &str = "https://registry.npmmirror.com";

/// Static metadata for an Official catalog entry, injected by the application
/// because the catalog itself belongs to the official-bundles package.
#[derive(Debug, Clone, PartialEq)]
pub struct OfficialCatalogEntry {
    pub package_name: String,
    pub meta: Option<PluginLocalizedMeta>,
    pub platforms: Option<Value>,
}

/// Immutable manager configuration with the TypeScript defaults already applied.
#[derive(Debug, Clone)]
pub struct PluginManagerConfig {
    pub profile: String,
    pub profile_dir: PathBuf,
    pub install_anchor: PathBuf,
    pub cwd: PathBuf,
    pub home: Option<PathBuf>,
    pub pnpm_command: String,
    pub output_bytes: usize,
    pub lock_wait_ms: u64,
    pub inspect_timeout_ms: u64,
    pub idle_timeout_ms: u64,
    pub fallback_registries: Vec<String>,
    pub registry: RegistryValue,
    pub version_list_limit: usize,
    pub runtime_version: String,
    /// Whether the host HMR service is present. Without it every successful
    /// persistent change is restart-required, matching startup-only profiles.
    pub hmr: bool,
    pub optional_bundles: BTreeSet<String>,
    pub protected_plugins: BTreeSet<String>,
    pub official_catalog: Vec<OfficialCatalogEntry>,
}

impl PluginManagerConfig {
    pub fn new(profile: impl Into<String>, profile_dir: PathBuf, install_anchor: PathBuf) -> Self {
        Self {
            profile: profile.into(),
            profile_dir,
            install_anchor,
            cwd: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            home: None,
            pnpm_command: "pnpm".into(),
            output_bytes: 16_384,
            lock_wait_ms: 120_000,
            inspect_timeout_ms: 20_000,
            idle_timeout_ms: 600_000,
            fallback_registries: vec![NPMMIRROR_REGISTRY.into()],
            registry: None,
            version_list_limit: 20,
            runtime_version: "0.0.0".into(),
            hmr: false,
            optional_bundles: BTreeSet::new(),
            protected_plugins: BTreeSet::new(),
            official_catalog: Vec::new(),
        }
    }
}

struct InstallControl {
    cancellation: OperationCancellation,
    applying: bool,
    result: Arc<Mutex<Option<ChangeResult>>>,
}

fn leaf_rows(rows: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    fn visit(row: &Value, out: &mut Vec<Value>) {
        out.push(row.clone());
        if row.get("group").and_then(Value::as_bool) == Some(true) {
            if let Some(children) = row.get("config").and_then(Value::as_array) {
                for child in children {
                    visit(child, out);
                }
            }
        }
    }
    for row in rows {
        visit(row, &mut out);
    }
    out
}

/// Native profile plugin manager.
pub struct PluginManager {
    config: PluginManagerConfig,
    events: Arc<dyn PluginManagerEventSink>,
    installs: Arc<Mutex<HashMap<PluginInstallRequestId, InstallControl>>>,
    installed_from: Arc<Mutex<HashMap<String, RegistryValue>>>,
    inventory: Arc<Mutex<Vec<PluginInfo>>>,
}

impl PluginManager {
    pub fn new(config: PluginManagerConfig) -> Self {
        Self {
            config,
            events: Arc::new(NullPluginManagerEvents),
            installs: Arc::new(Mutex::new(HashMap::new())),
            installed_from: Arc::new(Mutex::new(HashMap::new())),
            inventory: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn config(&self) -> &PluginManagerConfig {
        &self.config
    }

    /// Install the event sink before the service is published. Construction-time
    /// injection keeps event publication free of a hidden global owner.
    pub fn with_events(mut self, events: Arc<dyn PluginManagerEventSink>) -> Self {
        self.events = events;
        self
    }

    pub fn emit_event(&self, event: &'static str, payload: Value) {
        self.events.emit(event, payload);
    }

    fn emit_changed(&self, result: &ChangeResult, reason: PluginChangeReason) {
        if result.changed {
            self.emit_event(
                PLUGIN_MANAGER_CHANGED_EVENT,
                serde_json::json!({"reason": reason}),
            );
        }
    }

    /// Install/update the live inventory snapshot supplied by the host plugin
    /// inventory integration. This is data input, not a mutable authority.
    pub fn set_inventory_snapshot(&self, entries: Vec<PluginInfo>) {
        if let Ok(mut inventory) = self.inventory.lock() {
            *inventory = entries;
        }
    }

    fn operation_context(&self) -> PackageOperationContext {
        PackageOperationContext {
            profile: self.config.profile.clone(),
            dir: Some(self.config.profile_dir.clone()),
            install_anchor: self.config.install_anchor.clone(),
            cwd: self.config.cwd.clone(),
            home: self.config.home.clone(),
        }
    }

    fn operation_options(&self) -> PackageOperationOptions {
        PackageOperationOptions {
            command: Some(self.config.pnpm_command.clone()),
            output_bytes: self.config.output_bytes,
            lock_wait_ms: Some(self.config.lock_wait_ms),
            idle_timeout_ms: Some(self.config.idle_timeout_ms),
            lookup_timeout_ms: Some(self.config.inspect_timeout_ms),
            runtime_version: self.config.runtime_version.clone(),
            ..PackageOperationOptions::default()
        }
    }

    fn success_result(
        &self,
        stage: ChangeStage,
        target: impl Into<String>,
        enabled: Option<bool>,
    ) -> ChangeResult {
        let mut result = ChangeResult::initial(stage, target, self.config.hmr);
        result.changed = true;
        result.enabled = enabled;
        result
    }

    fn failed_result(
        &self,
        stage: ChangeStage,
        target: impl Into<String>,
        error: ManagementError,
    ) -> ChangeResult {
        let mut result = ChangeResult::initial(stage, target, self.config.hmr);
        result.application = ChangeApplication::Failed;
        result.restart_reason = None;
        result.error = Some(error);
        result
    }

    async fn locked<T, Fut>(&self, operation: impl FnOnce() -> Fut) -> Result<T, String>
    where
        Fut: std::future::Future<Output = Result<T, String>>,
    {
        with_file_lock(
            self.config.profile_dir.join("package.json"),
            operation,
            FileLockOptions {
                wait_ms: Some(self.config.lock_wait_ms),
            },
        )
        .await
        .map_err(|error| error.to_string())
    }

    /// Read granted exact-version exemptions and non-fatal record warnings.
    pub fn list_version_exemptions(&self) -> Value {
        let compatibility = read_profile_compatibility(&self.config.profile_dir);
        serde_json::json!({
            "runtimeVersion": self.config.runtime_version,
            "exemptions": compatibility.exemptions,
            "warnings": compatibility.warnings,
        })
    }

    /// Grant or revoke one exact plugin/runtime exemption.
    pub async fn set_version_exemption(
        &self,
        package_version: &str,
        runtime_version: &str,
        enabled: bool,
        accept_risk: Option<bool>,
    ) -> Result<ChangeResult, String> {
        let this = self;
        self.locked(|| async {
            if let Err(error) = set_profile_version_exemption(
                &this.config.profile_dir,
                package_version,
                runtime_version,
                enabled,
                accept_risk.unwrap_or(false),
                &this.config.runtime_version,
            ) {
                return Ok(this.failed_result(
                    ChangeStage::Enable,
                    package_version,
                    ManagementError::operation(error),
                ));
            }
            Ok(this.success_result(ChangeStage::Enable, package_version, Some(enabled)))
        })
        .await
    }

    fn selected_and_dependencies(&self) -> Result<(Vec<String>, BTreeMap<String, String>), String> {
        let manifest = read_profile_manifest("dsh", &self.config.profile_dir)?;
        Ok((manifest.bundles(), direct_dependencies(&manifest)))
    }

    fn profile_patch_context(&self) -> PluginPatchContext {
        PluginPatchContext {
            install_anchor: self.config.install_anchor.clone(),
            dir: self.config.profile_dir.clone(),
            patch_path: self.config.profile_dir.join(PATCH_FILENAME),
        }
    }

    fn composed_profile_rows(&self) -> Result<Vec<Value>, String> {
        let patches = load_optional_patches("dsh", &self.config.profile_dir.join(PATCH_FILENAME))?
            .unwrap_or_default();
        let mut rows: Vec<Value> = bundle_patch_rows(&self.profile_patch_context())?
            .into_iter()
            .flatten()
            .collect();
        rows.extend(patches);
        Ok(leaf_rows(&compose_entries(&[rows])))
    }

    /// Read current plugins. Without a host inventory snapshot this returns the
    /// injected empty inventory rather than inventing live module state.
    pub fn list_plugins(&self) -> Result<Vec<PluginInfo>, String> {
        let rows = self.composed_profile_rows()?;
        let inventory = self
            .inventory
            .lock()
            .map(|rows| rows.clone())
            .unwrap_or_default();
        Ok(inventory
            .into_iter()
            .map(|mut entry| {
                let runtime_id = entry
                    .entry_id
                    .rsplit(':')
                    .next()
                    .unwrap_or(entry.entry_id.as_str());
                let candidates: Vec<&Value> = rows
                    .iter()
                    .filter(|row| row.get("id").and_then(Value::as_str) == Some(runtime_id))
                    .collect();
                if self.config.protected_plugins.contains(&entry.module_name) {
                    entry.read_only_reason = Some(ReadOnlyReason::ManagementRequired);
                    entry.patch_id = None;
                } else if candidates.len() != 1
                    || candidates[0].get("name").and_then(Value::as_str)
                        != Some(entry.module_name.as_str())
                {
                    entry.read_only_reason = Some(ReadOnlyReason::Unaddressable);
                    entry.patch_id = None;
                } else {
                    entry.patch_id = candidates[0]
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                    entry.read_only_reason = None;
                }
                entry
            })
            .collect())
    }

    fn declared_rows(
        &self,
        package_dir: &Path,
        manifest: &dsh_boot_app_boot::units::u093a::ProfileManifest,
    ) -> Result<Vec<BundleRowInfo>, String> {
        let Some(bundle) = manifest.bundle().cloned() else {
            return Ok(Vec::new());
        };
        let mut overlays = Vec::new();
        for file in bundle_patch_paths(package_dir, &bundle)? {
            if let Some(rows) = load_optional_patches("dsh", &file)? {
                overlays.push(rows);
            }
        }
        let rows = leaf_rows(&compose_entries(&overlays));
        Ok(rows
            .into_iter()
            .filter_map(|row| {
                let id = row.get("id").and_then(Value::as_str)?.to_owned();
                let module_name = row
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                (!module_name.is_empty()).then_some(BundleRowInfo {
                    row_id: id,
                    module_name,
                    meta: None,
                    entry_id: None,
                })
            })
            .collect())
    }

    /// Read installed, installation-provided, and injected Official catalog bundles.
    pub fn list_bundles(&self) -> Result<Vec<BundleInfo>, String> {
        let manifest = read_profile_manifest("dsh", &self.config.profile_dir)?;
        let selected = manifest.bundles();
        let recorded = direct_dependencies(&manifest);
        let installation: Value = serde_json::from_str(
            &fs::read_to_string(&self.config.install_anchor).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        let installation_dependencies = installation
            .get("dependencies")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let catalog: BTreeMap<String, OfficialCatalogEntry> = self
            .config
            .official_catalog
            .iter()
            .map(|entry| (entry.package_name.clone(), entry.clone()))
            .collect();
        let mut names = BTreeSet::new();
        names.extend(selected.iter().cloned());
        names.extend(recorded.keys().cloned());
        names.extend(installation_dependencies.keys().cloned());
        names.extend(catalog.keys().cloned());
        let exemptions = read_profile_version_exemptions(&self.config.profile_dir);
        let mut bundles = Vec::new();
        for name in names {
            let installed = recorded.contains_key(&name);
            let optional = self.config.optional_bundles.contains(&name);
            let enabled = selected.contains(&name);
            let shipped = installation_dependencies.contains_key(&name);
            let offered = catalog.get(&name);
            let official = optional || offered.is_some();
            let owned = installed && !shipped;
            let removable = owned || (enabled && !installed && !shipped);
            let mut error = None;
            let mut install_target = None;
            let mut listed_by_default = None;
            let mut availability = BundleAvailability::Missing;
            let mut version = None;
            let mut description = None;
            let mut rows = Vec::new();
            let mut meta = offered.and_then(|entry| entry.meta.clone());
            if let Some(entry) = offered {
                match official_bundle_install_target(
                    &name,
                    &self.config.install_anchor,
                    &self.config.runtime_version,
                ) {
                    Ok(target) => install_target = Some(target),
                    Err(target_error) => error = Some(ManagementError::operation(target_error)),
                }
                if !installed && !shipped {
                    if let Err(platform) = assert_bundle_platform(
                        entry.platforms.as_ref(),
                        crate::units::u094c::run_tree::node_platform(),
                    ) {
                        error = Some(ManagementError {
                            code: ManagementErrorCode::UnsupportedPlatform,
                            diagnostic: Some(platform),
                            incompatible: None,
                        });
                        listed_by_default = Some(false);
                    }
                }
            }
            let package_dir = resolve_bundle_dir(
                "dsh",
                &name,
                &self.config.install_anchor,
                &self.config.profile_dir,
            )
            .ok();
            if let Some(package_dir) = package_dir.clone() {
                if let Ok(info) = read_profile_manifest("dsh", &package_dir) {
                    availability = if shipped {
                        BundleAvailability::Installation
                    } else {
                        BundleAvailability::Profile
                    };
                    if info.bundle().is_some() {
                        version = info.version.clone();
                        description = info
                            .extra
                            .get("description")
                            .and_then(Value::as_str)
                            .filter(|text| !text.is_empty())
                            .map(str::to_owned);
                        if let Some(listed) = info
                            .bundle()
                            .and_then(|bundle| bundle.get("listedByDefault"))
                            .and_then(Value::as_bool)
                        {
                            listed_by_default = Some(listed);
                        }
                        match evaluate_plugin_compatibility(
                            &serde_json::to_value(&info).unwrap_or(Value::Null),
                            &exemptions,
                            &self.config.runtime_version,
                        ) {
                            Ok(Some(issue)) if !issue.exempted => {
                                error = Some(ManagementError {
                                    code: ManagementErrorCode::IncompatibleVersion,
                                    diagnostic: None,
                                    incompatible: Some(vec![IncompatiblePlugin {
                                        name: issue.name,
                                        version: issue.version,
                                        runtime_version: issue.runtime_version,
                                        requirements: issue.requirements,
                                    }]),
                                });
                            }
                            Ok(_) => {}
                            Err(problem) => error = Some(ManagementError::operation(problem)),
                        }
                        if let Err(platform) = assert_bundle_platform(
                            info.bundle().and_then(|bundle| bundle.get("platforms")),
                            crate::units::u094c::run_tree::node_platform(),
                        ) {
                            error = Some(ManagementError {
                                code: ManagementErrorCode::UnsupportedPlatform,
                                diagnostic: Some(platform),
                                incompatible: None,
                            });
                            listed_by_default = Some(false);
                        }
                        rows = self.declared_rows(&package_dir, &info).unwrap_or_default();
                    } else if enabled || offered.is_some() {
                        error =
                            error.or(Some(ManagementError::new(ManagementErrorCode::NotBundle)));
                    }
                }
            } else if enabled || offered.is_some() {
                error = error.or(Some(ManagementError::new(ManagementErrorCode::NotBundle)));
            }
            if !(enabled || installed || optional || offered.is_some() || shipped) {
                continue;
            }
            let read_only = if rows
                .iter()
                .any(|row| self.config.protected_plugins.contains(&row.module_name))
            {
                Some(ReadOnlyReason::ManagementRequired)
            } else {
                None
            };
            let source = owned.then(|| {
                dependency_spec(
                    &name,
                    &recorded[&name],
                    &self.config.profile_dir,
                    version.as_deref().map(|_| name.as_str()),
                )
            });
            let update = source.as_ref().and_then(|source| {
                parse_install_spec(source).ok().map(|parsed| match parsed {
                    ParsedInstallSpec::Git { .. } => BundleUpdateKind::Git,
                    _ => BundleUpdateKind::Registry,
                })
            });
            bundles.push(BundleInfo {
                name,
                official,
                availability,
                install_target,
                version,
                meta: meta.take(),
                description,
                listed_by_default,
                enabled,
                installed,
                source,
                optional,
                removable: removable && read_only.is_none(),
                update,
                read_only_reason: read_only,
                error,
                rows,
                overrides: Vec::new(),
            });
        }
        Ok(bundles)
    }

    /// Read the configured first registry, fallbacks, and the one pnpm itself resolves.
    pub async fn registries(&self) -> Result<PluginRegistries, String> {
        Ok(PluginRegistries {
            registry: self.config.registry.clone(),
            fallback_registries: self.config.fallback_registries.clone(),
            resolved: read_profile_registry(
                &self.config.profile_dir,
                Some(self.config.pnpm_command.as_str()),
                &[],
                &BTreeMap::new(),
                self.config.inspect_timeout_ms,
            )
            .await?,
        })
    }

    /// Read what a spec names before installing it.
    pub async fn inspect(
        &self,
        spec: &str,
        options: Option<InspectOptions>,
    ) -> PluginSpecInspection {
        let parsed = match parse_install_spec(spec) {
            Ok(parsed) => parsed,
            Err(error) => {
                return PluginSpecInspection::refused(
                    PluginInspectProblem::InvalidSpec,
                    error.reason,
                );
            }
        };
        let Ok((selected, dependencies)) = self.selected_and_dependencies() else {
            return PluginSpecInspection::refused(
                PluginInspectProblem::Unknown,
                "the profile manifest cannot be read",
            );
        };
        let installation_dependencies = fs::read_to_string(&self.config.install_anchor)
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .and_then(|value| {
                value
                    .get("dependencies")
                    .and_then(Value::as_object)
                    .cloned()
            })
            .unwrap_or_default();
        let known: BTreeSet<String> = selected
            .into_iter()
            .chain(dependencies.keys().cloned())
            .chain(installation_dependencies.keys().cloned())
            .collect();
        let configured = PluginRegistries {
            registry: self.config.registry.clone(),
            fallback_registries: self.config.fallback_registries.clone(),
            resolved: None,
        };
        let requested = options.and_then(|options| options.registry);
        let plan = registry_plan(requested.as_ref(), &configured)
            .unwrap_or_else(|_| vec![configured.registry.clone()]);
        let registry = plan.first().cloned().unwrap_or(None);
        match parsed {
            ParsedInstallSpec::Git { host, .. } => PluginSpecInspection::Accepted {
                kind: InstallSpecKind::Git,
                name: None,
                version: None,
                description: None,
                bundle: None,
                registry,
                host: Some(host),
            },
            ParsedInstallSpec::Tarball { path, host, .. } => {
                if path
                    .as_ref()
                    .is_some_and(|path| !PathBuf::from(path).exists())
                {
                    return PluginSpecInspection::refused(
                        PluginInspectProblem::NotAPackage,
                        "the tarball does not exist",
                    );
                }
                PluginSpecInspection::Accepted {
                    kind: InstallSpecKind::Tarball,
                    name: None,
                    version: None,
                    description: None,
                    bundle: None,
                    registry,
                    host,
                }
            }
            ParsedInstallSpec::Path { path, .. } => {
                if !PathBuf::from(&path).exists() {
                    return PluginSpecInspection::refused(
                        PluginInspectProblem::NotAPackage,
                        "the path does not exist",
                    );
                }
                let text = match fs::read_to_string(PathBuf::from(&path).join("package.json")) {
                    Ok(text) => text,
                    Err(error) => {
                        return PluginSpecInspection::refused(
                            PluginInspectProblem::NotAPackage,
                            format!("no readable package.json at the path: {error}"),
                        );
                    }
                };
                let value: Value = match serde_json::from_str(&text) {
                    Ok(value) => value,
                    Err(error) => {
                        return PluginSpecInspection::refused(
                            PluginInspectProblem::NotAPackage,
                            format!("no readable package.json at the path: {error}"),
                        );
                    }
                };
                let name = value.get("name").and_then(Value::as_str).map(str::to_owned);
                let Some(name) = name else {
                    return PluginSpecInspection::refused(
                        PluginInspectProblem::NotAPackage,
                        "the package.json names no package",
                    );
                };
                if known.contains(&name) {
                    return PluginSpecInspection::refused(
                        PluginInspectProblem::AlreadyInstalled,
                        format!("{name} is already installed"),
                    );
                }
                let bundle = value.pointer("/dsh/bundle").is_some();
                if !bundle {
                    return PluginSpecInspection::refused(
                        PluginInspectProblem::NotABundle,
                        format!("{name} declares no dsh.bundle"),
                    );
                }
                PluginSpecInspection::Accepted {
                    kind: InstallSpecKind::Path,
                    name: Some(name),
                    version: value
                        .get("version")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    description: value
                        .get("description")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    bundle: Some(true),
                    registry,
                    host: None,
                }
            }
            ParsedInstallSpec::Registry { spec, name, .. } => {
                if known.contains(&name) {
                    return PluginSpecInspection::refused(
                        PluginInspectProblem::AlreadyInstalled,
                        format!("{name} is already installed"),
                    );
                }
                let fields: Vec<String> = ["name", "version", "description", "dsh"]
                    .iter()
                    .map(|s| s.to_string())
                    .collect();
                let mut attempts = Vec::new();
                for registry in plan.clone() {
                    let answer = view_profile_package(
                        &self.config.profile_dir,
                        &spec,
                        &PackageViewOptions {
                            command: Some(self.config.pnpm_command.clone()),
                            args: vec![],
                            env: BTreeMap::new(),
                            cancellation: None,
                            timeout_ms: self.config.inspect_timeout_ms,
                            registry: Some(registry.clone()),
                            fields: fields.clone(),
                        },
                    )
                    .await;
                    let Ok(answer) = answer else { continue };
                    if answer.exit_code == Some(0) {
                        if let Ok(value) = serde_json::from_str::<Value>(&answer.stdout) {
                            let value = match value {
                                Value::Array(mut rows) => rows.pop().unwrap_or(Value::Null),
                                value => value,
                            };
                            let facts = version_facts(
                                &value,
                                &name,
                                value.get("version").and_then(Value::as_str).unwrap_or(""),
                            );
                            if !facts.bundle {
                                return PluginSpecInspection::Refused {
                                    problem: PluginInspectProblem::NotABundle,
                                    reason: format!("{name} declares no dsh.bundle"),
                                    registries: Some(plan),
                                };
                            }
                            let answer_name = value
                                .get("name")
                                .and_then(Value::as_str)
                                .unwrap_or(&name)
                                .to_owned();
                            let answer_version = value
                                .get("version")
                                .and_then(Value::as_str)
                                .map(str::to_owned);
                            let answer_description = value
                                .get("description")
                                .and_then(Value::as_str)
                                .map(str::to_owned);
                            return PluginSpecInspection::Accepted {
                                kind: InstallSpecKind::Registry,
                                name: Some(answer_name),
                                version: answer_version,
                                description: answer_description,
                                bundle: Some(true),
                                registry,
                                host: None,
                            };
                        }
                    }
                    attempts.push(registry);
                }
                PluginSpecInspection::Refused {
                    problem: PluginInspectProblem::NotFound,
                    reason: format!("no registry names {spec}"),
                    registries: Some(attempts),
                }
            }
        }
    }

    /// Run a persistent bundle/profile enablement change.
    pub async fn set_bundle_enabled(
        &self,
        name: &str,
        enabled: bool,
    ) -> Result<ChangeResult, String> {
        self.locked(|| async {
            let mut manifest = match read_profile_manifest("dsh", &self.config.profile_dir) {
                Ok(manifest) => manifest,
                Err(error) => {
                    return Ok(self.failed_result(
                        ChangeStage::Enable,
                        name,
                        ManagementError::operation(error),
                    ));
                }
            };
            let mut bundles = manifest.bundles();
            let present = bundles.iter().position(|bundle| bundle == name);
            match (enabled, present) {
                (true, Some(_)) | (false, None) => {
                    let mut result =
                        ChangeResult::initial(ChangeStage::Enable, name, self.config.hmr);
                    result.enabled = Some(enabled);
                    return Ok(result);
                }
                (true, None) => bundles.push(name.to_owned()),
                (false, Some(index)) => {
                    bundles.remove(index);
                }
                _ => unreachable!(),
            }
            manifest = manifest.with_bundles(&bundles);
            if let Err(error) = write_profile_bundles(&self.config.profile_dir, &manifest, &bundles)
            {
                return Ok(self.failed_result(
                    ChangeStage::Enable,
                    name,
                    ManagementError::operation(error),
                ));
            }
            let result = self.success_result(ChangeStage::Enable, name, Some(enabled));
            self.emit_changed(&result, PluginChangeReason::Bundle);
            Ok(result)
        })
        .await
    }

    /// Write one plugin enablement override through the comment-preserving patch editor.
    pub async fn set_plugin_enabled(
        &self,
        entry_id: &str,
        enabled: bool,
    ) -> Result<ChangeResult, String> {
        let inventory = self.list_plugins().unwrap_or_default();
        let Some(entry) = inventory.iter().find(|entry| entry.entry_id == entry_id) else {
            return Ok(self.failed_result(
                ChangeStage::Enable,
                entry_id,
                ManagementError::new(ManagementErrorCode::UnknownPlugin),
            ));
        };
        if entry.read_only_reason == Some(ReadOnlyReason::ManagementRequired) {
            return Ok(self.failed_result(
                ChangeStage::Enable,
                entry_id,
                ManagementError::new(ManagementErrorCode::ManagementRequired),
            ));
        }
        let Some(patch_id) = entry.patch_id.clone() else {
            return Ok(self.failed_result(
                ChangeStage::Enable,
                entry_id,
                ManagementError::new(ManagementErrorCode::Unaddressable),
            ));
        };
        self.locked(|| async {
            match write_plugin_enabled(
                &self.profile_patch_context(),
                &patch_id,
                &entry.module_name,
                enabled,
            )
            .await
            {
                Ok(changed) => {
                    let mut result =
                        self.success_result(ChangeStage::Enable, entry_id, Some(enabled));
                    result.changed = changed;
                    self.emit_changed(&result, PluginChangeReason::Plugin);
                    Ok(result)
                }
                Err(error) => Ok(self.failed_result(
                    ChangeStage::Enable,
                    entry_id,
                    ManagementError::operation(error),
                )),
            }
        })
        .await
    }

    /// Install a bundle through pnpm, including cancellation bookkeeping and result classification.
    pub async fn install_bundle(
        &self,
        spec: &str,
        options: Option<InstallBundleOptions>,
    ) -> Result<ChangeResult, String> {
        let options = options.unwrap_or_default();
        if spec.trim().is_empty() || spec.starts_with('-') || parse_install_spec(spec).is_err() {
            return Ok(self.failed_result(
                ChangeStage::Install,
                spec,
                ManagementError::new(ManagementErrorCode::InvalidSpec),
            ));
        }
        let request_id = options.request_id.clone();
        let cancellation = OperationCancellation::default();
        let result_slot = Arc::new(Mutex::new(None::<ChangeResult>));
        if let Some(id) = &request_id {
            self.emit_event(
                PLUGIN_MANAGER_INSTALL_STATE_EVENT,
                serde_json::json!({"requestId": id, "phase": "installing"}),
            );
            if let Ok(mut installs) = self.installs.lock() {
                installs.insert(
                    id.clone(),
                    InstallControl {
                        cancellation: cancellation.clone(),
                        applying: false,
                        result: result_slot.clone(),
                    },
                );
            }
        }
        let cleanup = request_id.clone();
        let this = self;
        let outcome = async move {
            if let Some(approved) = options.approved_builds.clone() {
                if let Err(error) = approve_builds(&this.config.profile_dir, &approved) {
                    return Ok(this.failed_result(
                        ChangeStage::Install,
                        spec,
                        ManagementError::operation(error),
                    ));
                }
            }
            let mut package_options = this.operation_options();
            package_options.cancellation = Some(cancellation.clone());
            package_options.expected = options.expected.clone();
            let configured = PluginRegistries {
                registry: this.config.registry.clone(),
                fallback_registries: this.config.fallback_registries.clone(),
                resolved: None,
            };
            let plan = registry_plan(options.registry.as_ref(), &configured)
                .unwrap_or_else(|_| vec![this.config.registry.clone()]);
            let parsed_for_failure = parse_install_spec(spec).ok();
            let mut registries_asked = Vec::new();
            let mut used_registry = None;
            let mut failed_at = None;
            let mut run = None;
            for registry in plan {
                if cancellation.is_cancelled() {
                    break;
                }
                let mut args = vec!["add".into(), anchor_path_spec(spec, &this.config.cwd)];
                if options.save_exact == Some(true) {
                    args.push("--save-exact".into());
                }
                args.extend(registry_arguments(&registry));
                registries_asked.push(registry.clone());
                let attempt =
                    run_plugin_command(&this.operation_context(), &args, &package_options).await;
                let attribution = attempt.as_ref().ok().and_then(|package| {
                    package.kind.and_then(|kind| {
                        parsed_for_failure
                            .as_ref()
                            .map(|parsed| attribute_failure(kind, &package.output, parsed))
                    })
                });
                let registry_failed = attribution == Some(RegistryFailureAttribution::Registry);
                let finished = attempt.as_ref().ok().is_some_and(|package| {
                    package.exit_code == 0 && package.timed_out != Some(true)
                        || package.incompatible.is_some()
                        || package.unmet.is_some()
                }) || cancellation.is_cancelled();
                used_registry = Some(registry);
                if !finished {
                    failed_at = match attribution {
                        Some(RegistryFailureAttribution::Registry) => {
                            Some(FailureLocation::Registry)
                        }
                        Some(RegistryFailureAttribution::SpecHost) => {
                            Some(FailureLocation::SpecHost)
                        }
                        _ => None,
                    };
                }
                run = Some(attempt);
                if finished || !registry_failed {
                    break;
                }
            }
            let run = run.unwrap_or_else(|| Err("no registry was asked".into()));
            match run {
                Ok(package) if package.exit_code == 0 && package.timed_out != Some(true) => {
                    let manifest = read_profile_manifest("dsh", &this.config.profile_dir)?;
                    let dependencies = direct_dependencies(&manifest);
                    let parsed_name =
                        parse_install_spec(spec)
                            .ok()
                            .and_then(|parsed| match parsed {
                                ParsedInstallSpec::Registry { name, .. } => Some(name),
                                ParsedInstallSpec::Path { path, .. } => {
                                    fs::read_to_string(PathBuf::from(path).join("package.json"))
                                        .ok()
                                        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
                                        .and_then(|value| {
                                            value
                                                .get("name")
                                                .and_then(Value::as_str)
                                                .map(str::to_owned)
                                        })
                                }
                                _ => None,
                            });
                    let name = options
                        .expected
                        .as_ref()
                        .map(|expected| expected.name.clone())
                        .or(parsed_name)
                        .or_else(|| dependencies.keys().last().cloned());
                    let Some(name) = name else {
                        return Ok(this.failed_result(
                            ChangeStage::Install,
                            spec,
                            ManagementError::new(ManagementErrorCode::AmbiguousInstall),
                        ));
                    };
                    if options.enabled != Some(false) {
                        let selected = this.set_bundle_enabled(&name, true).await?;
                        if selected.application == ChangeApplication::Failed {
                            return Ok(selected);
                        }
                    }
                    let mut result = this.success_result(
                        ChangeStage::Enable,
                        name.clone(),
                        Some(options.enabled != Some(false)),
                    );
                    result.registries = Some(registries_asked.clone());
                    result.package_result = Some(package);
                    result.bundle = Some(name.clone());
                    if let Some(package_dir) = resolve_bundle_dir(
                        "dsh",
                        &name,
                        &this.config.install_anchor,
                        &this.config.profile_dir,
                    )
                    .ok()
                    {
                        if let Ok(manifest) = read_profile_manifest("dsh", &package_dir) {
                            result.version = manifest.version;
                        }
                    }
                    if let Ok(mut installed) = this.installed_from.lock() {
                        installed.insert(name, used_registry.clone().unwrap_or(None));
                    }
                    Ok(result)
                }
                Ok(package) => {
                    let cancelled = cancellation.is_cancelled();
                    let mut result = if cancelled {
                        let mut result =
                            ChangeResult::initial(ChangeStage::Install, spec, this.config.hmr);
                        result.application = ChangeApplication::Cancelled;
                        result.restart_reason = None;
                        result
                    } else {
                        let code = match package.unmet {
                            Some(PackageUnmet::NotBundle) => ManagementErrorCode::NotBundle,
                            Some(PackageUnmet::UnexpectedPackage) => {
                                ManagementErrorCode::UnexpectedPackage
                            }
                            None if package.incompatible.is_some() => {
                                ManagementErrorCode::IncompatibleVersion
                            }
                            None => ManagementErrorCode::OperationError,
                        };
                        let mut error = ManagementError::new(code);
                        error.diagnostic = Some(package.output.clone());
                        error.incompatible = package.incompatible.clone();
                        this.failed_result(ChangeStage::Install, spec, error)
                    };
                    result.pending_builds =
                        record_pending_builds(&this.config.profile_dir, &package.output)
                            .ok()
                            .filter(|builds| !builds.is_empty());
                    result.approved_builds = options.approved_builds.clone();
                    result.registries = Some(registries_asked.clone());
                    result.failed_at = failed_at;
                    result.package_result = Some(package);
                    Ok(result)
                }
                Err(error) => Ok(this.failed_result(
                    ChangeStage::Install,
                    spec,
                    ManagementError::operation(error),
                )),
            }
        }
        .await;
        if let Ok(result) = &outcome {
            if let Ok(mut slot) = result_slot.lock() {
                *slot = Some(result.clone());
            }
        }
        if let Some(id) = cleanup {
            if let Ok(mut installs) = self.installs.lock() {
                installs.remove(&id);
            }
        }
        if let Ok(result) = &outcome {
            self.emit_changed(result, PluginChangeReason::Install);
        }
        outcome
    }

    /// Wait for an active installation this process owns. Completed results are
    /// not retained after the operation is removed from the active map.
    pub async fn wait_for_install(&self, request_id: &str) -> Option<ChangeResult> {
        loop {
            let state = self.installs.lock().ok().and_then(|installs| {
                installs
                    .get(request_id)
                    .map(|control| control.result.lock().ok().and_then(|result| result.clone()))
            });
            match state {
                Some(Some(result)) => return Some(result),
                Some(None) => {
                    dsh_prelude::tokio::time::sleep(std::time::Duration::from_millis(20)).await;
                }
                None => return None,
            }
        }
    }

    /// Stop an active installation this process owns.
    pub fn cancel_install(&self, request_id: &str) -> PluginInstallCancellation {
        let control = self.installs.lock().ok().and_then(|installs| {
            installs
                .get(request_id)
                .map(|control| (control.cancellation.clone(), control.applying))
        });
        let Some((cancellation, applying)) = control else {
            return PluginInstallCancellation::NotRunning;
        };
        if applying {
            return PluginInstallCancellation::TooLate;
        };
        self.emit_event(
            PLUGIN_MANAGER_INSTALL_STATE_EVENT,
            serde_json::json!({"requestId": request_id, "phase": "cancelling"}),
        );
        cancellation.cancel();
        PluginInstallCancellation::Cancelled
    }

    /// Cooperatively stop every process-owned package operation. Activation
    /// teardown calls this before services are removed; operations themselves
    /// retain bounded output and remove their active map entries when they settle.
    pub fn cancel_all_installs(&self) {
        if let Ok(installs) = self.installs.lock() {
            for control in installs.values() {
                control.cancellation.cancel();
            }
        }
    }

    /// Unselect and remove a profile-owned bundle dependency.
    pub async fn remove_bundle(&self, name: &str) -> Result<ChangeResult, String> {
        let bundles = self.list_bundles()?;
        let Some(bundle) = bundles.iter().find(|bundle| bundle.name == name) else {
            return Ok(self.failed_result(
                ChangeStage::Remove,
                name,
                ManagementError::new(ManagementErrorCode::NotRemovable),
            ));
        };
        if !bundle.removable {
            return Ok(self.failed_result(
                ChangeStage::Remove,
                name,
                ManagementError::new(ManagementErrorCode::NotRemovable),
            ));
        }
        if bundle.enabled {
            let change = self.set_bundle_enabled(name, false).await?;
            if change.application == ChangeApplication::Failed {
                return Ok(change);
            }
        }
        if !bundle.installed {
            return Ok(self.success_result(ChangeStage::Remove, name, None));
        }
        let mut package_options = self.operation_options();
        package_options.activate_new_bundles = Some(false);
        let registry = self
            .installed_from
            .lock()
            .ok()
            .and_then(|installed| installed.get(name).cloned())
            .unwrap_or_else(|| self.config.registry.clone());
        let mut args = vec!["remove".into(), name.to_owned()];
        if let Some(registry) = registry {
            args.push(format!("--config.registry={registry}"));
        }
        match run_plugin_command(&self.operation_context(), &args, &package_options).await {
            Ok(package) if package.exit_code == 0 && package.timed_out != Some(true) => {
                if let Ok(mut installed) = self.installed_from.lock() {
                    installed.remove(name);
                }
                let mut result = self.success_result(ChangeStage::Remove, name, None);
                result.package_result = Some(package);
                self.emit_changed(&result, PluginChangeReason::Remove);
                Ok(result)
            }
            Ok(package) => {
                let mut error = ManagementError::new(ManagementErrorCode::OperationError);
                error.diagnostic = Some(package.output.clone());
                let mut result = self.failed_result(ChangeStage::Remove, name, error);
                result.package_result = Some(package);
                Ok(result)
            }
            Err(error) => Ok(self.failed_result(
                ChangeStage::Remove,
                name,
                ManagementError::operation(error),
            )),
        }
    }

    /// List newer versions of an installed registry bundle.
    pub async fn list_versions(
        &self,
        name: &str,
        options: Option<ListVersionsOptions>,
    ) -> PluginVersionList {
        let bundles = match self.list_bundles() {
            Ok(bundles) => bundles,
            Err(error) => {
                return PluginVersionList::Refused {
                    problem: VersionListProblem::Unknown,
                    reason: error,
                    attempts: vec![],
                };
            }
        };
        let Some(bundle) = bundles.into_iter().find(|bundle| bundle.name == name) else {
            return PluginVersionList::Refused {
                problem: VersionListProblem::NotUpdatable,
                reason: format!("{name} is not an installed updatable bundle"),
                attempts: vec![],
            };
        };
        if bundle.update == Some(BundleUpdateKind::Git) {
            return PluginVersionList::Refused {
                problem: VersionListProblem::NotUpdatable,
                reason: format!("{name} is installed from Git, which lists no versions"),
                attempts: vec![],
            };
        }
        let Some(installed) = bundle.version else {
            return PluginVersionList::Refused {
                problem: VersionListProblem::NotUpdatable,
                reason: format!("{name} is not installed"),
                attempts: vec![],
            };
        };
        let configured = PluginRegistries {
            registry: self.config.registry.clone(),
            fallback_registries: self.config.fallback_registries.clone(),
            resolved: None,
        };
        let requested = options.and_then(|options| options.registry);
        let plan = registry_plan(requested.as_ref(), &configured)
            .unwrap_or_else(|_| vec![configured.registry.clone()]);
        let mut attempts = Vec::new();
        for registry in plan {
            let answer = view_profile_package(
                &self.config.profile_dir,
                name,
                &PackageViewOptions {
                    command: Some(self.config.pnpm_command.clone()),
                    args: vec![],
                    env: BTreeMap::new(),
                    cancellation: None,
                    timeout_ms: self.config.inspect_timeout_ms,
                    registry: Some(registry.clone()),
                    fields: VERSION_LIST_FIELDS
                        .iter()
                        .map(|field| field.to_string())
                        .collect(),
                },
            )
            .await;
            let Ok(answer) = answer else { continue };
            if answer.exit_code != Some(0) {
                attempts.push(RegistryAttempt {
                    registry,
                    problem: Some(RegistryAttemptProblem::NotFound),
                    reason: Some(answer.stderr),
                });
                continue;
            }
            let Ok(value) = serde_json::from_str::<Value>(&answer.stdout) else {
                return PluginVersionList::Refused {
                    problem: VersionListProblem::Unknown,
                    reason: "pnpm view answered no package".into(),
                    attempts,
                };
            };
            let newer = match newer_versions(&value, &installed) {
                Ok(newer) => newer,
                Err(reason) => {
                    return PluginVersionList::Refused {
                        problem: VersionListProblem::Unknown,
                        reason,
                        attempts,
                    };
                }
            };
            let total_newer = newer.len();
            let listed: Vec<_> = newer
                .into_iter()
                .take(self.config.version_list_limit)
                .collect();
            let omitted = total_newer.saturating_sub(listed.len());
            let exemptions = read_profile_version_exemptions(&self.config.profile_dir);
            let mut versions = Vec::new();
            for published in &listed {
                let spec = format!("{name}@{}", published.version);
                let detail = view_profile_package(
                    &self.config.profile_dir,
                    &spec,
                    &PackageViewOptions {
                        command: Some(self.config.pnpm_command.clone()),
                        args: vec![],
                        env: BTreeMap::new(),
                        cancellation: None,
                        timeout_ms: self.config.inspect_timeout_ms,
                        registry: Some(registry.clone()),
                        fields: VERSION_FIELDS
                            .iter()
                            .map(|field| field.to_string())
                            .collect(),
                    },
                )
                .await;
                let Ok(detail) = detail else { break };
                let Ok(answer) = serde_json::from_str::<Value>(&detail.stdout) else {
                    break;
                };
                let facts = version_facts(&answer, name, &published.version);
                let incompatible = evaluate_plugin_compatibility(
                    &facts.manifest,
                    &exemptions,
                    &self.config.runtime_version,
                )
                .ok()
                .flatten()
                .filter(|issue| !issue.exempted)
                .map(|issue| IncompatiblePlugin {
                    name: issue.name,
                    version: issue.version,
                    runtime_version: issue.runtime_version,
                    requirements: issue.requirements,
                });
                versions.push(PluginVersion {
                    version: published.version.clone(),
                    published_at: published.published_at.clone(),
                    tags: published.tags.clone(),
                    prerelease: published.prerelease,
                    deprecated: facts.deprecated,
                    bundle: facts.bundle,
                    incompatible,
                });
            }
            return PluginVersionList::Listed {
                installed,
                registry,
                attempts,
                versions,
                omitted,
            };
        }
        PluginVersionList::Refused {
            problem: VersionListProblem::Network,
            reason: format!("no registry could list {name}"),
            attempts,
        }
    }
    /// Replace an installed bundle with a newer version. Registry targets are
    /// checked before installation; Git targets must pin the same repository
    /// directory as the installed copy. HMR-capable hosts remove first so the
    /// old plugins stop, then restore the previous copy on failure.
    pub async fn update_bundle(
        &self,
        name: &str,
        version: &str,
        options: Option<UpdateBundleOptions>,
    ) -> PluginUpdateResult {
        let failed = |step: PluginUpdateResultStep, error: ManagementError, from: String| {
            let mut result = ChangeResult::initial(ChangeStage::Install, name, self.config.hmr);
            result.application = ChangeApplication::Failed;
            result.restart_reason = None;
            result.error = Some(error);
            PluginUpdateResult {
                from,
                to: version.to_owned(),
                step,
                result,
                restore: None,
            }
        };
        let bundles = match self.list_bundles() {
            Ok(bundles) => bundles,
            Err(error) => {
                return failed(
                    PluginUpdateResultStep::Check,
                    ManagementError::operation(error),
                    String::new(),
                );
            }
        };
        let Some(bundle) = bundles.into_iter().find(|bundle| bundle.name == name) else {
            return failed(
                PluginUpdateResultStep::Check,
                ManagementError::new(ManagementErrorCode::InvalidSpec),
                String::new(),
            );
        };
        let from = bundle.version.clone().unwrap_or_default();
        let valid = semver::Version::parse(version).ok();
        let installed = semver::Version::parse(&from).ok();
        if valid.is_none() || installed.is_none() || valid.as_ref() <= installed.as_ref() {
            return failed(
                PluginUpdateResultStep::Check,
                ManagementError {
                    code: ManagementErrorCode::InvalidSpec,
                    diagnostic: Some(format!(
                        "{version} is not a version newer than the installed {from}"
                    )),
                    incompatible: None,
                },
                from,
            );
        }
        let options = options.unwrap_or_default();
        let (spec, save_exact) = if bundle.update == Some(BundleUpdateKind::Git) {
            let origin = bundle
                .source
                .as_deref()
                .and_then(crate::units::u094b::install_spec::pinned_git_origin);
            let pinned = options
                .spec
                .as_deref()
                .and_then(crate::units::u094b::install_spec::pinned_git_origin);
            let Some(spec) = options.spec.clone() else {
                return failed(
                    PluginUpdateResultStep::Check,
                    ManagementError {
                        code: ManagementErrorCode::InvalidSpec,
                        diagnostic: Some(format!(
                            "{name} is installed from Git and updates only to a Git spec pinned to a full commit"
                        )),
                        incompatible: None,
                    },
                    from,
                );
            };
            if pinned.is_none() || origin.as_deref() != pinned.as_deref() {
                return failed(
                    PluginUpdateResultStep::Check,
                    ManagementError {
                        code: ManagementErrorCode::InvalidSpec,
                        diagnostic: Some(format!(
                            "{spec} is not in the repository directory {name} is installed from, {}",
                            origin.unwrap_or_default()
                        )),
                        incompatible: None,
                    },
                    from,
                );
            }
            (spec, false)
        } else {
            if options.spec.is_some() {
                return failed(
                    PluginUpdateResultStep::Check,
                    ManagementError {
                        code: ManagementErrorCode::InvalidSpec,
                        diagnostic: Some(format!(
                            "{name} is installed from a registry and updates only to {name}@{version}"
                        )),
                        incompatible: None,
                    },
                    from,
                );
            }
            (format!("{name}@{version}"), true)
        };
        let install_target = || {
            self.install_bundle(
                &spec,
                Some(InstallBundleOptions {
                    enabled: Some(bundle.enabled),
                    save_exact: Some(save_exact),
                    request_id: options.request_id.clone(),
                    approved_builds: None,
                    registry: options.registry.clone(),
                    expected: Some(ExpectedPackage {
                        name: name.to_owned(),
                        version: version.to_owned(),
                    }),
                }),
            )
        };
        if !self.config.hmr {
            return match install_target().await {
                Ok(result) => PluginUpdateResult {
                    from,
                    to: version.to_owned(),
                    step: PluginUpdateResultStep::Install,
                    result,
                    restore: None,
                },
                Err(error) => failed(
                    PluginUpdateResultStep::Install,
                    ManagementError::operation(error),
                    from,
                ),
            };
        }
        let removal = match self.remove_bundle(name).await {
            Ok(result) => result,
            Err(error) => {
                return failed(
                    PluginUpdateResultStep::Remove,
                    ManagementError::operation(error),
                    from,
                );
            }
        };
        if matches!(
            removal.application,
            ChangeApplication::Failed | ChangeApplication::Cancelled
        ) {
            return PluginUpdateResult {
                from,
                to: version.to_owned(),
                step: PluginUpdateResultStep::Remove,
                result: removal,
                restore: None,
            };
        }
        let result = match install_target().await {
            Ok(result) => result,
            Err(error) => {
                return failed(
                    PluginUpdateResultStep::Install,
                    ManagementError::operation(error),
                    from,
                );
            }
        };
        if !matches!(
            result.application,
            ChangeApplication::Failed | ChangeApplication::Cancelled
        ) {
            return PluginUpdateResult {
                from,
                to: version.to_owned(),
                step: PluginUpdateResultStep::Install,
                result,
                restore: None,
            };
        }
        let previous = bundle
            .source
            .clone()
            .unwrap_or_else(|| format!("{name}@{from}"));
        let restore = self
            .install_bundle(
                &previous,
                Some(InstallBundleOptions {
                    enabled: Some(bundle.enabled),
                    save_exact: Some(save_exact),
                    request_id: None,
                    approved_builds: None,
                    registry: options.registry.clone(),
                    expected: None,
                }),
            )
            .await
            .unwrap_or_else(|error| {
                self.failed_result(
                    ChangeStage::Install,
                    previous.clone(),
                    ManagementError::operation(error),
                )
            });
        PluginUpdateResult {
            from,
            to: version.to_owned(),
            step: PluginUpdateResultStep::Install,
            result,
            restore: Some(Box::new(restore)),
        }
    }

    /// Read a bundle's localized long description. Local locale-specific
    /// markdown wins over README; absent documents report `none`. Network npm
    /// file sources for not-yet-installed catalog entries are integration-owned.
    pub fn read_bundle_detail(&self, name: &str, language: &str) -> Result<BundleDetail, String> {
        let bundles = self.list_bundles()?;
        if !bundles.iter().any(|bundle| bundle.name == name) {
            return Err(format!("No such bundle: {name}"));
        }
        let package_dir = resolve_bundle_dir(
            "dsh",
            name,
            &self.config.install_anchor,
            &self.config.profile_dir,
        )?;
        let locale = language.to_ascii_lowercase();
        let mut candidates = Vec::new();
        if !locale.is_empty() {
            candidates.push((format!("README.{locale}.md"), BundleDetailOrigin::Locale));
            if let Some(short) = locale.split('-').next() {
                if short != locale {
                    candidates.push((format!("README.{short}.md"), BundleDetailOrigin::Locale));
                }
            }
        }
        candidates.push(("README.md".to_owned(), BundleDetailOrigin::Readme));
        for (file, origin) in candidates {
            let path = package_dir.join(&file);
            if let Ok(markdown) = fs::read_to_string(&path) {
                return Ok(BundleDetail::Found {
                    origin,
                    path: path.display().to_string(),
                    markdown,
                });
            }
        }
        Ok(BundleDetail::None)
    }
}

/// Exact forwarded Host event names owned by the plugin manager.
pub const PLUGIN_MANAGER_CHANGED_EVENT: &str = "plugin-manager/changed";
pub const PLUGIN_MANAGER_INSTALL_LOG_EVENT: &str = "plugin-manager/install-log";
pub const PLUGIN_MANAGER_INSTALL_STATE_EVENT: &str = "plugin-manager/install-state";
pub const PLUGIN_MANAGER_UPDATE_STATE_EVENT: &str = "plugin-manager/update-state";
pub const PLUGIN_MANAGER_SERVICE_KEY: &str = "pluginManager";
pub const PROFILE_CONTEXT_SERVICE_KEY: &str = "profileContext";

/// Event publication seam. Implementations are owned by the Cordis remote/event
/// plane; the manager itself keeps no subscriber list and therefore no
/// unbounded subscriber or replay growth.
pub trait PluginManagerEventSink: Send + Sync {
    fn emit(&self, event: &'static str, payload: Value);
}

pub struct NullPluginManagerEvents;

impl PluginManagerEventSink for NullPluginManagerEvents {
    fn emit(&self, _: &'static str, _: Value) {}
}

/// Native event-plane adapter. Payloads are serialized values because the
/// wire allowlist, not this business service, owns their transport typing.
pub struct CordisPluginManagerEvents {
    plane: Arc<EventPlane>,
}

impl CordisPluginManagerEvents {
    pub fn new(plane: Arc<EventPlane>) -> Self {
        Self { plane }
    }
}

impl PluginManagerEventSink for CordisPluginManagerEvents {
    fn emit(&self, event: &'static str, payload: Value) {
        // Listener failures are deliberately non-fatal for the management
        // operation, matching fire-and-forget `ctx.emit` publication.
        let _ = self.plane.event::<Value>(event).emit(&payload);
    }
}

/// Profile facts the oracle reads from `profileContext`. The composition root
/// owns construction; the manager never rediscoveres a different profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginManagerProfileContext {
    pub name: String,
    pub dir: PathBuf,
    pub install_anchor: PathBuf,
    pub started_bundles: Vec<String>,
}

/// Live inventory facade supplied by the host plugin-inventory service. The
/// manager reads a snapshot for every list call rather than retaining a second
/// authority.
pub trait PluginInventoryFacade: Send + Sync {
    fn plugin_inventory(&self) -> Vec<PluginInfo>;
}

/// HMR facade seam. The concrete native implementation is `dsh_boot_hmr::Hmr`;
/// this narrow interface lets production construction prove presence while test
/// or embedding owners supply the exact runtime they own.
#[async_trait]
pub trait PluginHmrFacade: Send + Sync {
    async fn reconcile_profile(
        &self,
        required: &[String],
    ) -> Result<(Vec<String>, Option<RestartReason>), String>;
}

#[async_trait]
impl PluginHmrFacade for dsh_boot_hmr::units::u100a::Hmr {
    async fn reconcile_profile(
        &self,
        required: &[String],
    ) -> Result<(Vec<String>, Option<RestartReason>), String> {
        let result = dsh_boot_hmr::units::u100a::Hmr::reconcile_profile(self, required)
            .await
            .map_err(|error| error.to_string())?;
        let restart = result
            .restart_reason
            .map(|reason| match reason {
                dsh_boot_hmr::units::u100a::RestartReason::PackageMoved => {
                    RestartReason::PackageMoved
                }
                dsh_boot_hmr::units::u100a::RestartReason::ModuleComparison => {
                    RestartReason::ModuleComparison
                }
            })
            .or_else(|| {
                result.pending.first().map(|pending| match pending.reason {
                    dsh_boot_hmr::units::u100a::PendingReason::HostModule => {
                        RestartReason::HostModule
                    }
                    dsh_boot_hmr::units::u100a::PendingReason::UnmanagedPlugin => {
                        RestartReason::UnmanagedPlugin
                    }
                    dsh_boot_hmr::units::u100a::PendingReason::ModuleComparison => {
                        RestartReason::ModuleComparison
                    }
                })
            });
        Ok((result.warnings, restart))
    }
}

/// Official catalog facade. Entries are value snapshots at construction time;
/// detail payloads stay in their owning files/CDN reads rather than being
/// eagerly copied into the manager.
pub trait OfficialCatalogFacade: Send + Sync {
    fn entries(&self) -> Vec<OfficialCatalogEntry>;
    fn optional_bundles(&self) -> BTreeSet<String>;
    fn protected_plugins(&self) -> BTreeSet<String>;
}

pub struct RustOfficialCatalog;

impl OfficialCatalogFacade for RustOfficialCatalog {
    fn entries(&self) -> Vec<OfficialCatalogEntry> {
        dsh_util_official_bundles::units::u072b::official_on_demand_catalog()
            .into_iter()
            .map(|entry| OfficialCatalogEntry {
                package_name: entry.package_name.to_owned(),
                meta: Some(serde_json::json!({
                    "title": entry.title,
                    "description": entry.description,
                    "icon": entry.icon,
                })),
                platforms: entry
                    .platforms
                    .map(|platforms| serde_json::json!(platforms)),
            })
            .collect()
    }

    fn optional_bundles(&self) -> BTreeSet<String> {
        dsh_util_official_bundles::units::u072b::ON_DEMAND_BUNDLES
            .iter()
            .map(|name| (*name).to_owned())
            .collect()
    }

    fn protected_plugins(&self) -> BTreeSet<String> {
        dsh_util_official_bundles::units::u072b::PROTECTED_PLUGINS
            .iter()
            .map(|name| (*name).to_owned())
            .collect()
    }
}

/// Validated service configuration after oracle defaults are applied.
#[derive(Debug, Clone)]
pub struct PluginManagerServiceConfig {
    pub pnpm_command: String,
    pub output_bytes: usize,
    pub lock_wait_ms: u64,
    pub inspect_timeout_ms: u64,
    pub idle_timeout_ms: u64,
    pub registry: RegistryValue,
    pub fallback_registries: Vec<String>,
    pub version_list_limit: usize,
    pub runtime_version: String,
}

impl Default for PluginManagerServiceConfig {
    fn default() -> Self {
        Self {
            pnpm_command: "pnpm".into(),
            output_bytes: 16_384,
            lock_wait_ms: 120_000,
            inspect_timeout_ms: 20_000,
            idle_timeout_ms: 600_000,
            registry: None,
            fallback_registries: vec![NPMMIRROR_REGISTRY.into()],
            version_list_limit: 20,
            runtime_version: "0.0.0".into(),
        }
    }
}

impl PluginManagerServiceConfig {
    pub fn from_value(value: &Value) -> Result<Self, String> {
        let mut config = Self::default();
        let Some(object) = value.as_object() else {
            if value.is_null() {
                return Ok(config);
            }
            return Err("plugin-manager config must be an object".into());
        };
        fn integer(
            object: &serde_json::Map<String, Value>,
            key: &str,
            target: &mut u64,
            minimum: u64,
        ) -> Result<(), String> {
            if let Some(value) = object.get(key) {
                let number = value
                    .as_u64()
                    .ok_or_else(|| format!("plugin-manager {key} must be an integer"))?;
                if number < minimum {
                    return Err(format!("plugin-manager {key} must be at least {minimum}"));
                }
                *target = number;
            }
            Ok(())
        }
        if let Some(value) = object.get("pnpmCommand") {
            config.pnpm_command = value
                .as_str()
                .filter(|value| !value.is_empty())
                .ok_or_else(|| "plugin-manager pnpmCommand must be a non-empty string".to_owned())?
                .to_owned();
        }
        integer(object, "lockWaitMs", &mut config.lock_wait_ms, 0)?;
        integer(
            object,
            "inspectTimeoutMs",
            &mut config.inspect_timeout_ms,
            1_000,
        )?;
        integer(object, "idleTimeoutMs", &mut config.idle_timeout_ms, 1_000)?;
        let mut output = config.output_bytes as u64;
        integer(object, "outputBytes", &mut output, 1)?;
        config.output_bytes = usize::try_from(output)
            .map_err(|_| "plugin-manager outputBytes is too large".to_owned())?;
        let mut versions = config.version_list_limit as u64;
        integer(object, "versionListLimit", &mut versions, 1)?;
        config.version_list_limit = usize::try_from(versions)
            .map_err(|_| "plugin-manager versionListLimit is too large".to_owned())?;
        if let Some(value) = object.get("registry") {
            if value.is_null() {
                config.registry = None;
            } else {
                let url = value
                    .as_str()
                    .filter(|url| url.starts_with("http://") || url.starts_with("https://"))
                    .ok_or_else(|| "plugin-manager registry must be an http(s) URL".to_owned())?;
                config.registry = Some(normalize_registry(url)?);
            }
        }
        if let Some(value) = object.get("fallbackRegistries") {
            let rows = value
                .as_array()
                .ok_or_else(|| "plugin-manager fallbackRegistries must be an array".to_owned())?;
            config.fallback_registries = rows
                .iter()
                .map(|row| {
                    let url = row
                        .as_str()
                        .filter(|url| url.starts_with("http://") || url.starts_with("https://"))
                        .ok_or_else(|| {
                            "plugin-manager fallbackRegistries entries must be http(s) URLs"
                                .to_owned()
                        })?;
                    normalize_registry(url)
                })
                .collect::<Result<Vec<_>, String>>()?;
        }
        Ok(config)
    }

    /// Construct the immutable manager config from the authoritative profile
    /// context and facades. No mutable runtime state is copied into the config.
    pub fn manager_config(
        &self,
        profile: &PluginManagerProfileContext,
        hmr: bool,
        catalog: &dyn OfficialCatalogFacade,
    ) -> PluginManagerConfig {
        let mut config = PluginManagerConfig::new(
            profile.name.clone(),
            profile.dir.clone(),
            profile.install_anchor.clone(),
        );
        config.pnpm_command = self.pnpm_command.clone();
        config.output_bytes = self.output_bytes;
        config.lock_wait_ms = self.lock_wait_ms;
        config.inspect_timeout_ms = self.inspect_timeout_ms;
        config.idle_timeout_ms = self.idle_timeout_ms;
        config.registry = self.registry.clone();
        config.fallback_registries = self.fallback_registries.clone();
        config.version_list_limit = self.version_list_limit;
        config.runtime_version = self.runtime_version.clone();
        config.hmr = hmr;
        config.optional_bundles = catalog.optional_bundles();
        config.protected_plugins = catalog.protected_plugins();
        config.official_catalog = catalog.entries();
        config
    }
}

/// Production Cordis service plugin. It publishes the manager as
/// `pluginManager`, wires the event plane, refreshes inventory from the live
/// facade on every list call through a lightweight adapter, and owns disposal
/// of package-operation state through the manager value itself.
pub struct PluginManagerPlugin {
    config: PluginManagerServiceConfig,
    catalog: Arc<dyn OfficialCatalogFacade>,
}

impl PluginManagerPlugin {
    pub fn new(
        config: PluginManagerServiceConfig,
        catalog: Arc<dyn OfficialCatalogFacade>,
    ) -> Self {
        Self { config, catalog }
    }

    pub fn production(config: PluginManagerServiceConfig) -> Self {
        Self::new(config, Arc::new(RustOfficialCatalog))
    }
}

#[async_trait]
impl Plugin for PluginManagerPlugin {
    fn name(&self) -> &'static str {
        "plugin-manager"
    }

    async fn apply(&self, ctx: &CordisContext) -> dsh_prelude::anyhow::Result<()> {
        let profile = ctx
            .get::<PluginManagerProfileContext>(PROFILE_CONTEXT_SERVICE_KEY)
            .ok_or_else(|| {
                dsh_prelude::anyhow::anyhow!("plugin-manager requires the `profileContext` service")
            })?;
        let hmr =
            ctx.get::<dsh_boot_hmr::units::u100a::Hmr>(dsh_boot_hmr::units::u100a::HMR_SERVICE);
        let events: Arc<dyn PluginManagerEventSink> = ctx
            .get::<EventPlane>(EVENT_PLANE_SERVICE_KEY)
            .map(|plane| {
                Arc::new(CordisPluginManagerEvents::new(plane)) as Arc<dyn PluginManagerEventSink>
            })
            .unwrap_or_else(|| Arc::new(NullPluginManagerEvents));
        let manager = PluginManager::new(self.config.manager_config(
            &profile,
            hmr.is_some(),
            self.catalog.as_ref(),
        ))
        .with_events(events);
        if let Some(inventory) = ctx.get::<Arc<dyn PluginInventoryFacade>>("pluginInventory") {
            manager.set_inventory_snapshot(inventory.plugin_inventory());
        }
        let manager = Arc::new(manager);
        ctx.provide(PLUGIN_MANAGER_SERVICE_KEY, manager.clone())?;
        ctx.effect(move || async move {
            manager.cancel_all_installs();
        })?;
        Ok(())
    }
}

/// Structured failure returned by the transport-neutral Remote namespace.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PluginManagerRemoteFailure {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub details: serde_json::Map<String, Value>,
}

impl PluginManagerRemoteFailure {
    pub fn invalid(method: &str, message: impl Into<String>) -> Self {
        Self {
            code: "plugin-manager/arguments-invalid".into(),
            message: format!("{method}: {}", message.into()),
            details: Default::default(),
        }
    }
    pub fn operation(method: &str, message: impl Into<String>) -> Self {
        Self {
            code: "plugin-manager/operation-error".into(),
            message: format!("{method}: {}", message.into()),
            details: Default::default(),
        }
    }
}

fn arg<'a>(
    args: &'a Value,
    method: &str,
    key: &str,
) -> Result<&'a Value, PluginManagerRemoteFailure> {
    args.get(key)
        .ok_or_else(|| PluginManagerRemoteFailure::invalid(method, format!("missing `{key}`")))
}
fn string_arg(args: &Value, method: &str, key: &str) -> Result<String, PluginManagerRemoteFailure> {
    arg(args, method, key)?
        .as_str()
        .map(str::to_owned)
        .ok_or_else(|| {
            PluginManagerRemoteFailure::invalid(method, format!("`{key}` must be a string"))
        })
}
fn bool_arg(args: &Value, method: &str, key: &str) -> Result<bool, PluginManagerRemoteFailure> {
    arg(args, method, key)?.as_bool().ok_or_else(|| {
        PluginManagerRemoteFailure::invalid(method, format!("`{key}` must be a boolean"))
    })
}
fn optional_object(args: &Value) -> Option<Value> {
    args.get("options")
        .cloned()
        .filter(|value| !value.is_null())
}
fn decode<T: for<'de> Deserialize<'de>>(
    value: Value,
    method: &str,
    key: &str,
) -> Result<T, PluginManagerRemoteFailure> {
    serde_json::from_value(value).map_err(|error| {
        PluginManagerRemoteFailure::invalid(method, format!("invalid `{key}`: {error}"))
    })
}

/// Exact unary Remote namespace of the oracle service. This adapter is transport
/// neutral: Host gateway composition invokes it with the already decoded named
/// argument object, while tests can exercise every method without a web server.
pub struct PluginManagerRemoteNamespace {
    manager: Arc<PluginManager>,
}

impl PluginManagerRemoteNamespace {
    pub const METHODS: [&'static str; 15] = [
        "readBundleDetail",
        "listVersionExemptions",
        "setVersionExemption",
        "listPlugins",
        "listBundles",
        "registries",
        "inspect",
        "listVersions",
        "updateBundle",
        "setPluginEnabled",
        "setBundleEnabled",
        "installBundle",
        "waitForInstall",
        "cancelInstall",
        "removeBundle",
    ];

    pub fn new(manager: Arc<PluginManager>) -> Self {
        Self { manager }
    }

    pub async fn invoke(
        &self,
        method: &str,
        args: Value,
    ) -> Result<Value, PluginManagerRemoteFailure> {
        let manager = self.manager.clone();
        let value = match method {
            "readBundleDetail" => {
                let name = string_arg(&args, method, "name")?;
                let language = string_arg(&args, method, "language")?;
                serde_json::to_value(
                    manager
                        .read_bundle_detail(&name, &language)
                        .map_err(|e| PluginManagerRemoteFailure::operation(method, e))?,
                )
                .unwrap_or(Value::Null)
            }
            "listVersionExemptions" => manager.list_version_exemptions(),
            "setVersionExemption" => {
                let package = string_arg(&args, method, "packageVersion")?;
                let runtime = string_arg(&args, method, "runtimeVersion")?;
                let enabled = bool_arg(&args, method, "enabled")?;
                let accept = args.get("acceptRisk").and_then(Value::as_bool);
                serde_json::to_value(
                    manager
                        .set_version_exemption(&package, &runtime, enabled, accept)
                        .await
                        .map_err(|e| PluginManagerRemoteFailure::operation(method, e))?,
                )
                .unwrap_or(Value::Null)
            }
            "listPlugins" => serde_json::to_value(
                manager
                    .list_plugins()
                    .map_err(|e| PluginManagerRemoteFailure::operation(method, e))?,
            )
            .unwrap_or(Value::Null),
            "listBundles" => serde_json::to_value(
                manager
                    .list_bundles()
                    .map_err(|e| PluginManagerRemoteFailure::operation(method, e))?,
            )
            .unwrap_or(Value::Null),
            "registries" => serde_json::to_value(
                manager
                    .registries()
                    .await
                    .map_err(|e| PluginManagerRemoteFailure::operation(method, e))?,
            )
            .unwrap_or(Value::Null),
            "inspect" => {
                let spec = string_arg(&args, method, "spec")?;
                let options = optional_object(&args)
                    .map(|value| decode::<InspectOptions>(value, method, "options"))
                    .transpose()?;
                serde_json::to_value(manager.inspect(&spec, options).await).unwrap_or(Value::Null)
            }
            "listVersions" => {
                let name = string_arg(&args, method, "name")?;
                let options = optional_object(&args)
                    .map(|value| decode::<ListVersionsOptions>(value, method, "options"))
                    .transpose()?;
                serde_json::to_value(manager.list_versions(&name, options).await)
                    .unwrap_or(Value::Null)
            }
            "updateBundle" => {
                let name = string_arg(&args, method, "name")?;
                let version = string_arg(&args, method, "version")?;
                let options = optional_object(&args)
                    .map(|value| decode::<UpdateBundleOptions>(value, method, "options"))
                    .transpose()?;
                serde_json::to_value(manager.update_bundle(&name, &version, options).await)
                    .unwrap_or(Value::Null)
            }
            "setPluginEnabled" => {
                let id = string_arg(&args, method, "id")?;
                let enabled = bool_arg(&args, method, "enabled")?;
                serde_json::to_value(
                    manager
                        .set_plugin_enabled(&id, enabled)
                        .await
                        .map_err(|e| PluginManagerRemoteFailure::operation(method, e))?,
                )
                .unwrap_or(Value::Null)
            }
            "setBundleEnabled" => {
                let name = string_arg(&args, method, "name")?;
                let enabled = bool_arg(&args, method, "enabled")?;
                serde_json::to_value(
                    manager
                        .set_bundle_enabled(&name, enabled)
                        .await
                        .map_err(|e| PluginManagerRemoteFailure::operation(method, e))?,
                )
                .unwrap_or(Value::Null)
            }
            "installBundle" => {
                let spec = string_arg(&args, method, "spec")?;
                let options = optional_object(&args)
                    .map(|value| decode::<InstallBundleOptions>(value, method, "options"))
                    .transpose()?;
                serde_json::to_value(
                    manager
                        .install_bundle(&spec, options)
                        .await
                        .map_err(|e| PluginManagerRemoteFailure::operation(method, e))?,
                )
                .unwrap_or(Value::Null)
            }
            "waitForInstall" => {
                let id = string_arg(&args, method, "requestId")?;
                serde_json::to_value(manager.wait_for_install(&id).await).unwrap_or(Value::Null)
            }
            "cancelInstall" => {
                let id = string_arg(&args, method, "requestId")?;
                serde_json::to_value(manager.cancel_install(&id)).unwrap_or(Value::Null)
            }
            "removeBundle" => {
                let name = string_arg(&args, method, "name")?;
                serde_json::to_value(
                    manager
                        .remove_bundle(&name)
                        .await
                        .map_err(|e| PluginManagerRemoteFailure::operation(method, e))?,
                )
                .unwrap_or(Value::Null)
            }
            _ => {
                return Err(PluginManagerRemoteFailure {
                    code: "plugin-manager/method-unavailable".into(),
                    message: format!("no such pluginManager Remote method: {method}"),
                    details: Default::default(),
                });
            }
        };
        Ok(value)
    }
}

/// Startup provider for the concrete profile service consumed by the manager.
/// The launch process owns discovery; this plugin only publishes the facts.
pub struct PluginManagerProfileContextProvider {
    pub context: PluginManagerProfileContext,
}

#[async_trait]
impl Plugin for PluginManagerProfileContextProvider {
    fn name(&self) -> &'static str {
        "plugin-manager-profile-context"
    }

    async fn apply(&self, ctx: &CordisContext) -> dsh_prelude::anyhow::Result<()> {
        ctx.provide(PROFILE_CONTEXT_SERVICE_KEY, Arc::new(self.context.clone()))?;
        Ok(())
    }
}

/// Native Loader factory for `@deepseek-ai/dsh-plugin-manager`.
pub struct PluginManagerNativeFactory {
    required: Vec<String>,
}

impl Default for PluginManagerNativeFactory {
    fn default() -> Self {
        Self {
            required: vec!["profileContext".into()],
        }
    }
}

impl dsh_vendor_loader::units::u101b::NativeFactory for PluginManagerNativeFactory {
    fn required_services(&self) -> &[String] {
        &self.required
    }

    fn create(&self, config: Value) -> dsh_prelude::anyhow::Result<Arc<dyn Plugin>> {
        let config = PluginManagerServiceConfig::from_value(&config)
            .map_err(|message| dsh_prelude::anyhow::anyhow!(message))?;
        Ok(Arc::new(PluginManagerPlugin::production(config)))
    }
}
