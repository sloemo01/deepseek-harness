//! Exact JSON wire decoding for plugin-manager Remote payloads.
//!
//! The reducer's protocol types deliberately remain framework-independent Rust
//! values. This module owns the trust boundary that converts the Host's JSON
//! discriminators and camelCase fields into those types; malformed or unknown
//! wire values are transport/result failures rather than silent defaults.

use dsh_prelude::{
    serde::{self, Deserialize},
    serde_json::{self, Value},
};

use super::protocol::*;

fn invalid_error(what: &str) -> TransportError {
    TransportError {
        code: "gateway/result-invalid".into(),
        message: format!("invalid plugin-manager wire payload: {what}"),
    }
}

fn invalid<T>(what: &str) -> Result<T, TransportError> {
    Err(invalid_error(what))
}

fn decode<T: serde::de::DeserializeOwned>(value: Value, what: &str) -> Result<T, TransportError> {
    serde_json::from_value(value).map_err(|error| TransportError {
        code: "gateway/result-invalid".into(),
        message: format!("invalid plugin-manager wire payload: {what}: {error}"),
    })
}

fn error_code(code: &str) -> Result<ErrorCode, TransportError> {
    Ok(match code {
        "management-required" => ErrorCode::ManagementRequired,
        "unaddressable" => ErrorCode::Unaddressable,
        "unknown-plugin" => ErrorCode::UnknownPlugin,
        "invalid-spec" => ErrorCode::InvalidSpec,
        "already-installed" => ErrorCode::AlreadyInstalled,
        "ambiguous-install" => ErrorCode::AmbiguousInstall,
        "not-bundle" => ErrorCode::NotBundle,
        "not-removable" => ErrorCode::NotRemovable,
        "stop-profile" => ErrorCode::StopProfile,
        "bundle-in-use" => ErrorCode::BundleInUse,
        "stale-approval" => ErrorCode::StaleApproval,
        "incompatible-version" => ErrorCode::IncompatibleVersion,
        "unsupported-platform" => ErrorCode::UnsupportedPlatform,
        "unexpected-package" => ErrorCode::UnexpectedPackage,
        "operation-error" => ErrorCode::OperationError,
        _ => return invalid("unknown management error code"),
    })
}

fn read_only(value: &str) -> Result<ReadOnlyReason, TransportError> {
    Ok(match value {
        "management-required" => ReadOnlyReason::ManagementRequired,
        "unaddressable" => ReadOnlyReason::Unaddressable,
        _ => return invalid("unknown read-only reason"),
    })
}

fn restart(value: &str) -> Result<RestartReason, TransportError> {
    Ok(match value {
        "no-hmr" => RestartReason::NoHmr,
        "package-moved" => RestartReason::PackageMoved,
        "host-module" => RestartReason::HostModule,
        "unmanaged-plugin" => RestartReason::UnmanagedPlugin,
        "module-comparison" => RestartReason::ModuleComparison,
        _ => return invalid("unknown restart reason"),
    })
}

fn availability(value: &str) -> Result<Availability, TransportError> {
    Ok(match value {
        "installation" => Availability::Installation,
        "profile" => Availability::Profile,
        "missing" => Availability::Missing,
        _ => return invalid("unknown bundle availability"),
    })
}

fn update_kind(value: &str) -> Result<UpdateKind, TransportError> {
    Ok(match value {
        "registry" => UpdateKind::Registry,
        "git" => UpdateKind::Git,
        _ => return invalid("unknown update kind"),
    })
}

fn fiber_phase(value: &str) -> Result<FiberPhase, TransportError> {
    Ok(match value {
        "pending" => FiberPhase::Pending,
        "disabled" => FiberPhase::Disabled,
        "loading" => FiberPhase::Loading,
        "unloading" => FiberPhase::Unloading,
        "active" => FiberPhase::Active,
        "failed" => FiberPhase::Failed,
        _ => return invalid("unknown fiber phase"),
    })
}

fn application(value: &str) -> Result<Application, TransportError> {
    Ok(match value {
        "applied" => Application::Applied,
        "restart-required" => Application::RestartRequired,
        "overridden" => Application::Overridden,
        "failed" => Application::Failed,
        "cancelled" => Application::Cancelled,
        _ => return invalid("unknown application state"),
    })
}

fn stage(value: &str) -> Result<Stage, TransportError> {
    Ok(match value {
        "install" => Stage::Install,
        "enable" => Stage::Enable,
        "remove" => Stage::Remove,
        _ => return invalid("unknown change stage"),
    })
}

fn failure_kind(value: &str) -> Result<FailureKind, TransportError> {
    Ok(match value {
        "pnpm-missing" => FailureKind::PnpmMissing,
        "timeout" => FailureKind::Timeout,
        "not-found" => FailureKind::NotFound,
        "no-matching-version" => FailureKind::NoMatchingVersion,
        "network" => FailureKind::Network,
        "disk-full" => FailureKind::DiskFull,
        "permission" => FailureKind::Permission,
        "build-blocked" => FailureKind::BuildBlocked,
        "integrity" => FailureKind::Integrity,
        "unknown" => FailureKind::Unknown,
        _ => return invalid("unknown package failure kind"),
    })
}

fn failure_site(value: &str) -> Result<FailureSite, TransportError> {
    Ok(match value {
        "registry" => FailureSite::Registry,
        "spec-host" => FailureSite::SpecHost,
        _ => return invalid("unknown failure site"),
    })
}

fn spec_kind(value: &str) -> Result<SpecKind, TransportError> {
    Ok(match value {
        "registry" => SpecKind::Registry,
        "path" => SpecKind::Path,
        "git" => SpecKind::Git,
        "tarball" => SpecKind::Tarball,
        _ => return invalid("unknown install spec kind"),
    })
}

fn update_step(value: &str) -> Result<UpdateStep, TransportError> {
    Ok(match value {
        "checking" => UpdateStep::Checking,
        "removing" => UpdateStep::Removing,
        "installing" => UpdateStep::Installing,
        "restoring" => UpdateStep::Restoring,
        _ => return invalid("unknown update step"),
    })
}

fn update_result_step(value: &str) -> Result<UpdateResultStep, TransportError> {
    Ok(match value {
        "check" => UpdateResultStep::Check,
        "remove" => UpdateResultStep::Remove,
        "install" => UpdateResultStep::Install,
        _ => return invalid("unknown update result step"),
    })
}

fn progress_phase(value: &str) -> Result<ProgressPhase, TransportError> {
    Ok(match value {
        "installing" => ProgressPhase::Installing,
        "cancelling" => ProgressPhase::Cancelling,
        "applying" => ProgressPhase::Applying,
        _ => return invalid("unknown install progress phase"),
    })
}

fn localized_text(value: &Value) -> Result<LocalizedText, TransportError> {
    if let Some(text) = value.as_str() {
        return Ok(LocalizedText::Literal(text.to_owned()));
    }
    let object = value.as_object().ok_or_else(|| TransportError {
        code: "gateway/result-invalid".into(),
        message: "invalid localized text".into(),
    })?;
    let english = object
        .get("en")
        .and_then(Value::as_str)
        .ok_or_else(|| TransportError {
            code: "gateway/result-invalid".into(),
            message: "localized text lacks its English fallback".into(),
        })?
        .to_owned();
    let mut values = std::collections::BTreeMap::new();
    for (language, text) in object {
        let Some(text) = text.as_str() else {
            return invalid("localized text entry is not a string");
        };
        values.insert(language.clone(), text.to_owned());
    }
    Ok(LocalizedText::Translations { english, values })
}

fn metadata(value: Option<Value>) -> Result<Option<Metadata>, TransportError> {
    let Some(value) = value else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    let object = value.as_object().ok_or_else(|| TransportError {
        code: "gateway/result-invalid".into(),
        message: "metadata is not an object".into(),
    })?;
    Ok(Some(Metadata {
        title: object.get("title").map(localized_text).transpose()?,
        description: object.get("description").map(localized_text).transpose()?,
        icon: object
            .get("icon")
            .and_then(Value::as_str)
            .map(str::to_owned),
        error: object
            .get("error")
            .and_then(Value::as_str)
            .map(str::to_owned),
    }))
}

#[derive(Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
struct WireIncompatible {
    name: String,
    version: String,
    runtime_version: String,
    requirements: serde_json::Map<String, Value>,
}

fn incompatible(wire: WireIncompatible) -> Result<IncompatiblePlugin, TransportError> {
    let mut requirements = Vec::new();
    for (name, range) in wire.requirements {
        let Some(range) = range.as_str() else {
            return invalid("incompatible requirement range is not a string");
        };
        requirements.push((name, range.to_owned()));
    }
    Ok(IncompatiblePlugin {
        name: wire.name,
        version: wire.version,
        runtime_version: wire.runtime_version,
        requirements,
    })
}

#[derive(Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
struct WireManagementError {
    code: String,
    diagnostic: Option<String>,
    #[serde(default)]
    incompatible: Option<Vec<WireIncompatible>>,
}

fn management_error(value: Value) -> Result<ManagementError, TransportError> {
    let wire: WireManagementError = decode(value, "management error")?;
    Ok(ManagementError {
        code: error_code(&wire.code)?,
        diagnostic: wire.diagnostic,
        incompatible: wire
            .incompatible
            .unwrap_or_default()
            .into_iter()
            .map(incompatible)
            .collect::<Result<Vec<_>, _>>()?,
    })
}

fn optional_management_error(
    value: Option<Value>,
) -> Result<Option<ManagementError>, TransportError> {
    value
        .filter(|value| !value.is_null())
        .map(management_error)
        .transpose()
}

#[derive(Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
struct WireInstallTarget {
    spec: String,
    version: String,
}

#[derive(Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
struct WireBundleRow {
    row_id: String,
    module_name: String,
    meta: Option<Value>,
    entry_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
struct WireBundle {
    name: String,
    official: bool,
    availability: String,
    install_target: Option<WireInstallTarget>,
    version: Option<String>,
    description: Option<String>,
    meta: Option<Value>,
    installed: bool,
    listed_by_default: Option<bool>,
    source: Option<String>,
    optional: bool,
    removable: bool,
    update: Option<String>,
    enabled: bool,
    read_only_reason: Option<String>,
    error: Option<Value>,
    rows: Vec<WireBundleRow>,
}

fn bundle(wire: WireBundle) -> Result<Bundle<BundleRow>, TransportError> {
    let rows = wire
        .rows
        .into_iter()
        .map(|row| {
            Ok(BundleRow {
                entry_id: row.entry_id.map(EntryId),
                row_id: row.row_id,
                module_name: row.module_name,
                meta: metadata(row.meta)?,
            })
        })
        .collect::<Result<Vec<_>, TransportError>>()?;
    Ok(Bundle {
        name: wire.name,
        official: wire.official,
        availability: availability(&wire.availability)?,
        install_target: wire.install_target.map(|target| InstallTarget {
            spec: target.spec,
            version: target.version,
        }),
        version: wire.version,
        description: wire.description,
        meta: metadata(wire.meta)?,
        installed: wire.installed,
        listed_by_default: wire.listed_by_default,
        source: wire.source,
        optional: wire.optional,
        removable: wire.removable,
        update: wire.update.as_deref().map(update_kind).transpose()?,
        enabled: wire.enabled,
        read_only_reason: wire
            .read_only_reason
            .as_deref()
            .map(read_only)
            .transpose()?,
        error: optional_management_error(wire.error)?,
        rows,
    })
}

const PACKAGE_LIST_BYTE_BUDGET: usize = 2 * 1024 * 1024;
const PACKAGE_LIST_COUNT_BUDGET: usize = 1024;
const ENTRY_LIST_BYTE_BUDGET: usize = 1024 * 1024;
const ENTRY_LIST_COUNT_BUDGET: usize = 4096;

fn localized_bytes(text: &LocalizedText) -> usize {
    match text {
        LocalizedText::Literal(text) => text.len(),
        LocalizedText::Translations { english, values } => {
            english.len()
                + values
                    .iter()
                    .map(|(language, text)| language.len() + text.len())
                    .sum::<usize>()
        }
    }
}

fn metadata_bytes(meta: Option<&Metadata>) -> usize {
    meta.map_or(0, |meta| {
        meta.title.as_ref().map_or(0, localized_bytes)
            + meta.description.as_ref().map_or(0, localized_bytes)
            + meta.icon.as_ref().map_or(0, String::len)
            + meta.error.as_ref().map_or(0, String::len)
    })
}

fn management_error_bytes(error: Option<&ManagementError>) -> usize {
    error.map_or(0, |error| {
        error.diagnostic.as_ref().map_or(0, String::len)
            + error
                .incompatible
                .iter()
                .map(|item| {
                    item.name.len()
                        + item.version.len()
                        + item.runtime_version.len()
                        + item
                            .requirements
                            .iter()
                            .map(|(name, range)| name.len() + range.len())
                            .sum::<usize>()
                })
                .sum::<usize>()
    })
}

fn packages_within_budget(packages: &[Bundle<BundleRow>]) -> Result<(), TransportError> {
    if packages.len() > PACKAGE_LIST_COUNT_BUDGET {
        return invalid("bundle count exceeds the native memory budget");
    }
    let bytes = packages
        .iter()
        .map(|package| {
            package.name.len()
                + package.version.as_ref().map_or(0, String::len)
                + package.description.as_ref().map_or(0, String::len)
                + package.source.as_ref().map_or(0, String::len)
                + metadata_bytes(package.meta.as_ref())
                + management_error_bytes(package.error.as_ref())
                + package
                    .rows
                    .iter()
                    .map(|row| {
                        row.row_id.len()
                            + row.module_name.len()
                            + row.entry_id.as_ref().map_or(0, |id| id.0.len())
                            + metadata_bytes(row.meta.as_ref())
                    })
                    .sum::<usize>()
        })
        .sum::<usize>();
    if bytes > PACKAGE_LIST_BYTE_BUDGET {
        return invalid("bundle payload exceeds the native memory budget");
    }
    Ok(())
}

fn entries_within_budget(entries: &[PluginEntry]) -> Result<(), TransportError> {
    if entries.len() > ENTRY_LIST_COUNT_BUDGET {
        return invalid("plugin entry count exceeds the native memory budget");
    }
    let bytes = entries
        .iter()
        .map(|entry| entry.entry_id.0.len() + entry.diagnostic.as_ref().map_or(0, String::len))
        .sum::<usize>();
    if bytes > ENTRY_LIST_BYTE_BUDGET {
        return invalid("plugin entry payload exceeds the native memory budget");
    }
    Ok(())
}

/// Decode `pluginManager/listBundles`.
pub fn bundles(value: Value) -> Result<Vec<Bundle<BundleRow>>, TransportError> {
    let wire: Vec<WireBundle> = decode(value, "bundle list")?;
    let packages = wire
        .into_iter()
        .map(bundle)
        .collect::<Result<Vec<_>, _>>()?;
    packages_within_budget(&packages)?;
    Ok(packages)
}

#[derive(Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
struct WirePluginEntry {
    entry_id: String,
    enabled: bool,
    fiber_phase: Option<String>,
    diagnostic: Option<String>,
    read_only_reason: Option<String>,
}

/// Decode `pluginManager/listPlugins`.
pub fn plugins(value: Value) -> Result<Vec<PluginEntry>, TransportError> {
    let wire: Vec<WirePluginEntry> = decode(value, "plugin entry list")?;
    let entries = wire
        .into_iter()
        .map(|entry| {
            Ok(PluginEntry {
                entry_id: EntryId(entry.entry_id),
                enabled: entry.enabled,
                phase: entry.fiber_phase.as_deref().map(fiber_phase).transpose()?,
                diagnostic: entry.diagnostic,
                read_only_reason: entry
                    .read_only_reason
                    .as_deref()
                    .map(read_only)
                    .transpose()?,
            })
        })
        .collect::<Result<Vec<_>, TransportError>>()?;
    entries_within_budget(&entries)?;
    Ok(entries)
}

/// Decode the management gate in `pluginInventory/list`.
pub fn management_available(value: Value) -> Result<bool, TransportError> {
    Ok(value
        .get("managementAvailable")
        .and_then(Value::as_bool)
        .unwrap_or(false))
}

/// Decode `pluginManager/registries`.
pub fn registries(value: Value) -> Result<Registries, TransportError> {
    #[derive(Deserialize)]
    #[serde(crate = "dsh_prelude::serde")]
    #[serde(rename_all = "camelCase")]
    struct WireRegistries {
        registry: Registry,
        #[serde(default)]
        fallback_registries: Vec<String>,
        resolved: Registry,
    }
    let wire: WireRegistries = decode(value, "registries")?;
    Ok(Registries {
        registry: wire.registry,
        fallback_registries: wire.fallback_registries,
        resolved: wire.resolved,
    })
}

/// Decode `pluginRegistryProbe/fastest`.
pub fn fastest(value: Value) -> Result<Registry, TransportError> {
    if value.is_null() {
        return Ok(None);
    }
    value
        .as_str()
        .map(|text| Some(text.to_owned()))
        .ok_or_else(|| TransportError {
            code: "gateway/result-invalid".into(),
            message: "fastest registry is neither a string nor null".into(),
        })
}

/// Decode `pluginManager/inspect`.
pub fn inspection(value: Value) -> Result<Inspection, TransportError> {
    let status = value.get("status").and_then(Value::as_str).unwrap_or("");
    match status {
        "accepted" => {
            #[derive(Deserialize)]
            #[serde(crate = "dsh_prelude::serde")]
            #[serde(rename_all = "camelCase")]
            struct WireAccepted {
                kind: String,
                name: Option<String>,
                version: Option<String>,
                description: Option<String>,
                bundle: Option<bool>,
                registry: Registry,
                host: Option<String>,
            }
            let wire: WireAccepted = decode(value, "accepted inspection")?;
            Ok(Ok(AcceptedSpec {
                kind: spec_kind(&wire.kind)?,
                name: wire.name,
                version: wire.version,
                description: wire.description,
                bundle: wire.bundle,
                registry: wire.registry,
                host: wire.host,
            }))
        }
        "refused" => {
            #[derive(Deserialize)]
            #[serde(crate = "dsh_prelude::serde")]
            struct WireRefused {
                problem: String,
                reason: String,
                registries: Option<Vec<Registry>>,
            }
            let wire: WireRefused = decode(value, "refused inspection")?;
            Ok(Err(InputError {
                problem: wire.problem,
                reason: wire.reason,
                registries: wire.registries,
            }))
        }
        _ => invalid("unknown inspection status"),
    }
}

#[derive(Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
struct WirePackageResult {
    exit_code: i32,
    output: String,
    truncated: bool,
    log_path: String,
    kind: Option<String>,
}

#[derive(Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
struct WireChangeResult {
    application: String,
    restart_reason: Option<String>,
    stage: String,
    enabled: Option<bool>,
    error: Option<Value>,
    package_result: Option<WirePackageResult>,
    bundle: Option<String>,
    version: Option<String>,
    #[serde(default)]
    pending_builds: Option<Vec<String>>,
    #[serde(default)]
    approved_builds: Option<Vec<String>>,
    registries: Option<Vec<Registry>>,
    failed_at: Option<String>,
}

fn change_result(value: Value) -> Result<ChangeResult, TransportError> {
    let wire: WireChangeResult = decode(value, "change result")?;
    Ok(ChangeResult {
        application: application(&wire.application)?,
        restart_reason: wire.restart_reason.as_deref().map(restart).transpose()?,
        stage: stage(&wire.stage)?,
        enabled: wire.enabled,
        error: optional_management_error(wire.error)?,
        package_result: wire
            .package_result
            .map(|result| {
                Ok(PackageResult {
                    exit_code: result.exit_code,
                    output: result.output,
                    truncated: result.truncated,
                    log_path: result.log_path,
                    kind: result.kind.as_deref().map(failure_kind).transpose()?,
                })
            })
            .transpose()?,
        bundle: wire.bundle,
        version: wire.version,
        pending_builds: wire.pending_builds.unwrap_or_default(),
        approved_builds: wire.approved_builds.unwrap_or_default(),
        registries: wire.registries,
        failed_at: wire.failed_at.as_deref().map(failure_site).transpose()?,
    })
}

/// Decode a `ChangeResult` endpoint response.
pub fn change(value: Value) -> Result<ChangeResult, TransportError> {
    change_result(value)
}

/// Decode `pluginManager/waitForInstall`; null means no active/known result.
pub fn optional_change(value: Value) -> Result<Option<ChangeResult>, TransportError> {
    if value.is_null() {
        Ok(None)
    } else {
        change_result(value).map(Some)
    }
}

/// Decode `pluginManager/cancelInstall`.
pub fn cancellation(value: Value) -> Result<Cancellation, TransportError> {
    match value.get("status").and_then(Value::as_str) {
        Some("cancelled") => Ok(Cancellation::Cancelled),
        Some("too-late") => Ok(Cancellation::TooLate),
        Some("not-running") => Ok(Cancellation::NotRunning),
        _ => invalid("unknown cancellation status"),
    }
}

#[derive(Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
struct WireAttempt {
    registry: Registry,
    problem: Option<String>,
    reason: Option<String>,
}

fn attempt(wire: WireAttempt) -> RegistryAttempt {
    RegistryAttempt {
        registry: wire.registry,
        problem: wire.problem,
        reason: wire.reason,
    }
}

#[derive(Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
struct WireVersion {
    version: String,
    published_at: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    prerelease: bool,
    deprecated: Option<String>,
    bundle: bool,
    incompatible: Option<WireIncompatible>,
}

fn version(wire: WireVersion) -> Result<PluginVersion, TransportError> {
    Ok(PluginVersion {
        version: wire.version,
        published_at: wire.published_at,
        tags: wire.tags,
        prerelease: wire.prerelease,
        deprecated: wire.deprecated,
        bundle: wire.bundle,
        incompatible: wire.incompatible.map(incompatible).transpose()?,
    })
}

/// Decode `pluginManager/listVersions`.
pub fn versions(value: Value) -> Result<VersionList, TransportError> {
    match value.get("status").and_then(Value::as_str) {
        Some("listed") => {
            #[derive(Deserialize)]
            #[serde(crate = "dsh_prelude::serde")]
            #[serde(rename_all = "camelCase")]
            struct WireListed {
                installed: String,
                registry: Registry,
                #[serde(default)]
                attempts: Vec<WireAttempt>,
                #[serde(default)]
                versions: Vec<WireVersion>,
                omitted: usize,
            }
            let wire: WireListed = decode(value, "listed versions")?;
            Ok(VersionList::Listed {
                installed: wire.installed,
                registry: wire.registry,
                attempts: wire.attempts.into_iter().map(attempt).collect(),
                versions: wire
                    .versions
                    .into_iter()
                    .map(version)
                    .collect::<Result<Vec<_>, _>>()?,
                omitted: wire.omitted,
            })
        }
        Some("refused") => {
            #[derive(Deserialize)]
            #[serde(crate = "dsh_prelude::serde")]
            struct WireRefused {
                problem: String,
                reason: String,
                #[serde(default)]
                attempts: Vec<WireAttempt>,
            }
            let wire: WireRefused = decode(value, "refused versions")?;
            Ok(VersionList::Refused {
                problem: wire.problem,
                reason: wire.reason,
                attempts: wire.attempts.into_iter().map(attempt).collect(),
            })
        }
        _ => invalid("unknown version list status"),
    }
}

/// Decode `pluginManager/updateBundle`.
pub fn update_result(value: Value) -> Result<UpdateResult, TransportError> {
    #[derive(Deserialize)]
    #[serde(crate = "dsh_prelude::serde")]
    struct WireUpdateResult {
        from: String,
        to: String,
        step: String,
        result: Value,
        restore: Option<Value>,
    }
    let wire: WireUpdateResult = decode(value.clone(), "update result")?;
    Ok(UpdateResult {
        from: wire.from,
        to: wire.to,
        step: update_result_step(&wire.step)?,
        result: change_result(wire.result)?,
        restore: wire.restore.map(change_result).transpose()?,
    })
}

/// Decode one `plugin-manager/install-state` event argument.
pub fn install_progress(value: Value) -> Result<InstallProgress, TransportError> {
    #[derive(Deserialize)]
    #[serde(crate = "dsh_prelude::serde")]
    #[serde(rename_all = "camelCase")]
    struct WireAttemptProgress {
        registry: Registry,
        index: usize,
        total: usize,
    }
    #[derive(Deserialize)]
    #[serde(crate = "dsh_prelude::serde")]
    #[serde(rename_all = "camelCase")]
    struct WireProgress {
        request_id: String,
        phase: String,
        attempt: Option<WireAttemptProgress>,
    }
    let wire: WireProgress = decode(value, "install progress")?;
    Ok(InstallProgress {
        request_id: RequestId(wire.request_id),
        phase: progress_phase(&wire.phase)?,
        attempt: wire.attempt.map(|attempt| InstallAttempt {
            registry: attempt.registry,
            index: attempt.index,
            total: attempt.total,
        }),
    })
}

/// Decode one `plugin-manager/install-log` event argument.
pub fn install_log(value: Value) -> Result<LogChunk, TransportError> {
    let object = value
        .as_object()
        .ok_or_else(|| invalid_error("install log chunk is not an object"))?;
    let required = |name: &str| -> Result<String, TransportError> {
        object
            .get(name)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| invalid_error("install log chunk is missing a string field"))
    };
    let argv = object
        .get("argv")
        .and_then(Value::as_array)
        .ok_or_else(|| invalid_error("install log argv is not an array"))?
        .iter()
        .map(|value| {
            value
                .as_str()
                .map(str::to_owned)
                .ok_or_else(|| invalid_error("install log argv item is not a string"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let exit_code = if object.contains_key("exitCode") {
        let value = object.get("exitCode").expect("presence checked");
        Some(if value.is_null() {
            None
        } else if let Some(code) = value.as_i64() {
            i32::try_from(code)
                .map(Some)
                .map_err(|_| invalid_error("install log exit code is outside i32"))?
        } else {
            return invalid("install log exit code is not an integer");
        })
    } else {
        None
    };
    Ok(LogChunk {
        request_id: object
            .get("requestId")
            .and_then(Value::as_str)
            .map(|id| RequestId(id.to_owned())),
        job_id: required("jobId")?,
        argv,
        cwd: required("cwd")?,
        text: required("text")?,
        exit_code,
    })
}

/// Decode one `plugin-manager/update-state` event argument.
pub fn update_progress(value: Value) -> Result<(RequestId, UpdateStep), TransportError> {
    #[derive(Deserialize)]
    #[serde(crate = "dsh_prelude::serde")]
    #[serde(rename_all = "camelCase")]
    struct WireUpdateProgress {
        request_id: String,
        step: String,
    }
    let wire: WireUpdateProgress = decode(value, "update progress")?;
    Ok((RequestId(wire.request_id), update_step(&wire.step)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    #[test]
    fn decodes_camel_case_bundle_and_entry() {
        let bundles = bundles(json!([{
            "name":"pkg","official":true,"availability":"installation","installTarget":{"spec":"pkg","version":"1.0.0"},"version":"1.0.0","description":"desc","meta":{"title":{"en":"Package","zh":"包"}},"installed":true,"listedByDefault":true,"optional":false,"removable":false,"enabled":true,"rows":[{"rowId":"row","moduleName":"mod","entryId":"entry"}]
        }]))
        .expect("bundle wire");
        assert_eq!(bundles[0].rows[0].entry_id, Some(EntryId("entry".into())));
        let entries = plugins(json!([{"entryId":"entry","enabled":true,"fiberPhase":"active"}]))
            .expect("entry wire");
        assert_eq!(entries[0].phase, Some(FiberPhase::Active));
    }

    #[test]
    fn distinguishes_running_and_statusless_log_exit() {
        let running =
            install_log(json!({"jobId":"j","argv":[],"cwd":"/","text":"x"})).expect("running log");
        assert_eq!(running.exit_code, None);
        let statusless =
            install_log(json!({"jobId":"j","argv":[],"cwd":"/","text":"x","exitCode":null}))
                .expect("statusless log");
        assert_eq!(statusless.exit_code, Some(None));
    }

    #[test]
    fn package_and_entry_count_budgets_are_enforced() {
        let package = json!({"name":"pkg","official":true,"availability":"installation","installed":false,"optional":false,"removable":true,"enabled":false,"rows":[]});
        let error = bundles(Value::Array(vec![package; PACKAGE_LIST_COUNT_BUDGET + 1]))
            .expect_err("package count must be bounded");
        assert!(error.message.contains("count"));
        let entry = json!({"entryId":"entry","enabled":true});
        let error = plugins(Value::Array(vec![entry; ENTRY_LIST_COUNT_BUDGET + 1]))
            .expect_err("entry count must be bounded");
        assert!(error.message.contains("count"));
    }

    #[test]
    fn package_and_entry_byte_budgets_are_enforced() {
        let large = "x".repeat(PACKAGE_LIST_BYTE_BUDGET + 1);
        let package = json!({"name":"pkg","official":true,"availability":"installation","installed":false,"optional":false,"removable":true,"enabled":false,"rows":[],"description":large});
        let error =
            bundles(Value::Array(vec![package])).expect_err("package bytes must be bounded");
        assert!(error.message.contains("payload"));
        let large = "x".repeat(ENTRY_LIST_BYTE_BUDGET + 1);
        let entry = json!({"entryId":"entry","enabled":true,"diagnostic":large});
        let error = plugins(Value::Array(vec![entry])).expect_err("entry bytes must be bounded");
        assert!(error.message.contains("payload"));
    }
}
