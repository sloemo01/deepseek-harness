//! Browser/client boot-manifest wire types and validation.
//!
//! This is the Rust peer of `packages/client/modules/src/client/manifest.ts`.
//! The wire representation is intentionally JSON-first: malformed input is
//! rejected here before any module, entry, or UI state is allowed to consume it.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use dsh_prelude::futures::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Browser-synced top-level volatile Config values. Keys absent from the map
/// read as `undefined` in the TypeScript contract.
pub type SyncedConfigValues = BTreeMap<String, Value>;

/// One composed client entry pushed by the host.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WebBootEntry {
    pub id: String,
    pub url: String,
    pub rev: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inject: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub immediately: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<SyncedConfigValues>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WebBootBatchPhase {
    Bootstrap,
    Application,
}

impl WebBootBatchPhase {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bootstrap => "bootstrap",
            Self::Application => "application",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WebBootBatch {
    pub phase: WebBootBatchPhase,
    pub url: String,
    pub rev: String,
    pub entries: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebBootRelease {
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WebBootGraph {
    pub rev: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<WebBootRelease>,
    pub entries: Vec<WebBootEntry>,
    pub batches: Vec<WebBootBatch>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BootModuleRow {
    pub id: String,
    pub url: String,
    #[serde(rename = "initialUrl")]
    pub initial_url: String,
    pub rev: String,
    #[serde(default)]
    pub inject: Vec<String>,
    #[serde(default)]
    pub external: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BootPluginRow {
    pub id: String,
    #[serde(default)]
    pub inject: Vec<String>,
    #[serde(default)]
    pub immediately: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub config: Option<SyncedConfigValues>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BootManifest {
    pub rev: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<WebBootRelease>,
    pub modules: Vec<BootModuleRow>,
    pub plugins: Vec<BootPluginRow>,
}

/// Validated `dsh.client` declaration of a package manifest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DshClientManifest {
    pub platform: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inject: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub immediately: Option<bool>,
}

/// Validate an optional string-array wire/manifest member.
pub fn optional_string_array(
    subject: &str,
    field: &str,
    value: Option<&Value>,
) -> Result<Option<Vec<String>>, String> {
    let Some(value) = value else { return Ok(None) };
    let Some(items) = value.as_array() else {
        return Err(format!(
            "client-modules: {subject} {field} must be a string array"
        ));
    };
    if items.iter().any(|item| !item.is_string()) {
        return Err(format!(
            "client-modules: {subject} {field} must be a string array"
        ));
    }
    Ok(Some(
        items
            .iter()
            .map(|item| item.as_str().expect("checked above").to_owned())
            .collect(),
    ))
}

/// Narrow unknown parsed JSON to the `dsh.client` declaration.
pub fn parse_dsh_client(
    pkg_name: &str,
    value: Option<&Value>,
) -> Result<Option<DshClientManifest>, String> {
    let Some(value) = value else { return Ok(None) };
    let Some(decl) = value.as_object() else {
        return Err(format!(
            "client-modules: {pkg_name} has a non-object dsh.client declaration"
        ));
    };
    let platform = decl
        .get("platform")
        .and_then(Value::as_str)
        .ok_or_else(|| {
            format!("client-modules: {pkg_name} dsh.client.platform must be a string")
        })?;
    let inject = optional_string_array(pkg_name, "dsh.client.inject", decl.get("inject"))?;
    let external = optional_string_array(pkg_name, "dsh.client.external", decl.get("external"))?;
    if let Some(immediately) = decl.get("immediately") {
        if !immediately.is_boolean() {
            return Err(format!(
                "client-modules: {pkg_name} dsh.client.immediately must be a boolean"
            ));
        }
    }
    Ok(Some(DshClientManifest {
        platform: platform.to_owned(),
        inject,
        external,
        immediately: decl.get("immediately").and_then(Value::as_bool),
    }))
}

/// The bare package-root specifier, or `None` for a subpath, path, or scheme.
pub fn exact_package_specifier(specifier: &str) -> Option<&str> {
    if let Some(scoped) = specifier.strip_prefix('@') {
        let _scoped_name = scoped;
        let parts = specifier.split('/').collect::<Vec<_>>();
        return (parts.len() == 2 && parts.iter().all(|part| !part.is_empty()))
            .then_some(specifier);
    }
    (!specifier.is_empty() && !specifier.contains('/') && !specifier.contains(':'))
        .then_some(specifier)
}

/// Normalize `<id>/client` onto the bare graph row id.
pub fn strip_client_suffix(spec: &str) -> &str {
    spec.strip_suffix("/client").unwrap_or(spec)
}

fn json_type_error(value: &Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "<unprintable>".to_owned())
}

fn decode_release(value: Option<&Value>) -> Result<Option<WebBootRelease>, String> {
    let Some(value) = value else { return Ok(None) };
    let Some(release) = value.as_object() else {
        return Err(
            "client-modules: boot manifest release must carry a string version and an optional string commit"
                .to_owned(),
        );
    };
    let version = release.get("version").and_then(Value::as_str);
    let commit = release.get("commit");
    if version.is_none() || commit.is_some_and(|commit| !commit.is_string()) {
        return Err(
            "client-modules: boot manifest release must carry a string version and an optional string commit"
                .to_owned(),
        );
    }
    Ok(Some(WebBootRelease {
        version: version.expect("checked above").to_owned(),
        commit: commit.and_then(Value::as_str).map(str::to_owned),
    }))
}

/// Parse `window.__DSH_BOOT__` into the module-table and plugin-composition views.
pub fn parse_boot_manifest(wire: &Value) -> Result<BootManifest, String> {
    let Some(graph) = wire.as_object() else {
        return Err("client-modules: window.__DSH_BOOT__ is missing or not an object".to_owned());
    };
    let rev = graph
        .get("rev")
        .and_then(Value::as_str)
        .ok_or_else(|| "client-modules: boot manifest rev must be a string".to_owned())?;
    let release = decode_release(graph.get("release"))?;
    let Some(entries) = graph.get("entries").and_then(Value::as_array) else {
        return Err("client-modules: boot manifest entries must be an array".to_owned());
    };
    let Some(batches) = graph.get("batches").and_then(Value::as_array) else {
        return Err("client-modules: boot manifest batches must be an array".to_owned());
    };

    let mut module_fields = Vec::new();
    let mut plugins = Vec::new();
    let mut seen_entry_ids = BTreeSet::new();
    for value in entries {
        let Some(row) = value.as_object() else {
            return Err("client-modules: boot manifest entry is not an object".to_owned());
        };
        let where_ = row
            .get("id")
            .and_then(Value::as_str)
            .map(|id| format!("\"{id}\""))
            .unwrap_or_else(|| json_type_error(value));
        let (id, url, entry_rev) = match (
            row.get("id").and_then(Value::as_str),
            row.get("url").and_then(Value::as_str),
            row.get("rev").and_then(Value::as_str),
        ) {
            (Some(id), Some(url), Some(rev)) => (id, url, rev),
            _ => {
                return Err(format!(
                    "client-modules: boot manifest entry {where_} must carry string id/url/rev"
                ));
            }
        };
        if !seen_entry_ids.insert(id.to_owned()) {
            return Err(format!("client-modules: duplicate graph entry \"{id}\""));
        }
        let subject = format!("boot manifest entry {where_}");
        let inject =
            optional_string_array(&subject, "inject", row.get("inject"))?.unwrap_or_default();
        let external =
            optional_string_array(&subject, "external", row.get("external"))?.unwrap_or_default();
        if let Some(immediately) = row.get("immediately") {
            if !immediately.is_boolean() {
                return Err(format!(
                    "client-modules: boot manifest entry {where_} immediately must be a boolean"
                ));
            }
        }
        module_fields.push((
            id.to_owned(),
            url.to_owned(),
            entry_rev.to_owned(),
            inject.clone(),
            external,
        ));
        let config = match row.get("config") {
            None => None,
            Some(config) if config.as_object().is_some() => {
                let mut values = SyncedConfigValues::new();
                for (key, value) in config.as_object().expect("checked above") {
                    values.insert(key.clone(), value.clone());
                }
                Some(values)
            }
            Some(_) => {
                return Err(format!(
                    "client-modules: boot manifest entry {where_} config must be an object"
                ));
            }
        };
        plugins.push(BootPluginRow {
            id: id.to_owned(),
            inject,
            immediately: row
                .get("immediately")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            config,
        });
    }

    let entry_ids = module_fields
        .iter()
        .map(|(id, _, _, _, _)| id.clone())
        .collect::<BTreeSet<_>>();
    let mut initial_urls = BTreeMap::<String, String>::new();
    let mut batch_urls = BTreeSet::<String>::new();
    for value in batches {
        let Some(batch) = value.as_object() else {
            return Err("client-modules: boot manifest batch is not an object".to_owned());
        };
        let phase = match batch.get("phase").and_then(Value::as_str) {
            Some("bootstrap") => WebBootBatchPhase::Bootstrap,
            Some("application") => WebBootBatchPhase::Application,
            other => {
                let received = match batch.get("phase") {
                    None => "undefined".to_owned(),
                    Some(value) if value.is_string() => {
                        serde_json::to_string(value).expect("string serializes")
                    }
                    Some(value) => json_type_error(value),
                };
                return Err(format!(
                    "client-modules: boot manifest batch phase must be \"bootstrap\" or \"application\", received {received}"
                ));
            }
        };
        let (url, batch_rev) = match (
            batch.get("url").and_then(Value::as_str),
            batch.get("rev").and_then(Value::as_str),
        ) {
            (Some(url), Some(rev)) => (url, rev),
            _ => {
                return Err(format!(
                    "client-modules: boot manifest {} batch must carry string url/rev",
                    phase.as_str()
                ));
            }
        };
        if !batch_urls.insert(url.to_owned()) {
            return Err(format!(
                "client-modules: boot manifest carries duplicate batch URL {}",
                serde_json::to_string(url).expect("string serializes")
            ));
        }
        let entries = optional_string_array(
            &format!("boot manifest {} batch", phase.as_str()),
            "entries",
            batch.get("entries"),
        )?;
        let Some(entries) = entries.filter(|entries| !entries.is_empty()) else {
            return Err(format!(
                "client-modules: boot manifest {} batch entries must be a non-empty string array",
                phase.as_str()
            ));
        };
        let _ = batch_rev;
        for id in entries {
            if !entry_ids.contains(&id) {
                return Err(format!(
                    "client-modules: boot manifest {} batch names unknown entry \"{id}\"",
                    phase.as_str()
                ));
            }
            if initial_urls.insert(id.clone(), url.to_owned()).is_some() {
                return Err(format!(
                    "client-modules: boot manifest entry \"{id}\" belongs to more than one batch"
                ));
            }
        }
    }

    let mut modules = Vec::new();
    for (id, url, rev, inject, external) in module_fields {
        let Some(initial_url) = initial_urls.get(&id) else {
            return Err(format!(
                "client-modules: boot manifest entry \"{id}\" belongs to no initial-load batch"
            ));
        };
        modules.push(BootModuleRow {
            id,
            url,
            initial_url: initial_url.clone(),
            rev,
            inject,
            external,
        });
    }
    Ok(BootManifest {
        rev: rev.to_owned(),
        release,
        modules,
        plugins,
    })
}

/// Read just a graph's release; malformed or absent release reads as none.
pub fn read_release(wire: &Value) -> Option<WebBootRelease> {
    wire.as_object()
        .and_then(|graph| graph.get("release"))
        .and_then(|release| decode_release(Some(release)).ok().flatten())
}

/// Native materialized module exports. Rust plugin modules are typed native
/// objects rather than JavaScript `module.exports` values.
pub type ModuleExports = Arc<dyn std::any::Any + Send + Sync>;
pub type ClientModuleMetaFactory = Arc<dyn Fn() -> Value + Send + Sync>;
pub type ClientBundleFactory =
    Arc<dyn Fn(ClientBundleRequire) -> Result<ModuleExports, String> + Send + Sync>;

/// Synchronous require/asynchronous chunk require/asset resolver passed to a factory.
#[derive(Clone)]
pub struct ClientBundleRequire {
    require: Arc<dyn Fn(&str) -> Result<ModuleExports, String> + Send + Sync>,
    asset_resolver: Arc<dyn Fn(&str) -> String + Send + Sync>,
    import_async:
        Arc<dyn Fn(String) -> BoxFuture<'static, Result<ModuleExports, String>> + Send + Sync>,
}

impl ClientBundleRequire {
    pub fn new(
        require: Arc<dyn Fn(&str) -> Result<ModuleExports, String> + Send + Sync>,
        asset_resolver: Arc<dyn Fn(&str) -> String + Send + Sync>,
        import_async: Arc<
            dyn Fn(String) -> BoxFuture<'static, Result<ModuleExports, String>> + Send + Sync,
        >,
    ) -> Self {
        Self {
            require,
            asset_resolver,
            import_async,
        }
    }

    pub fn require(&self, spec: &str) -> Result<ModuleExports, String> {
        (self.require)(spec)
    }

    pub fn asset(&self, reference: &str) -> String {
        (self.asset_resolver)(reference)
    }

    pub fn async_import(
        &self,
        spec: impl Into<String>,
    ) -> BoxFuture<'static, Result<ModuleExports, String>> {
        (self.import_async)(spec.into())
    }
}

/// Registration of one shared browser/native artifact manifest.
#[derive(Clone)]
pub struct ClientBundleRegistration {
    pub id: String,
    pub chunk: Option<String>,
    pub factory: ClientBundleFactory,
    pub meta: Option<ClientModuleMetaFactory>,
}

impl std::fmt::Debug for ClientBundleRegistration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientBundleRegistration")
            .field("id", &self.id)
            .field("chunk", &self.chunk)
            .field("has_meta", &self.meta.is_some())
            .finish_non_exhaustive()
    }
}

/// Inputs passed by the shell when it creates the module system.
pub struct ClientModuleCreateOptions {
    pub boot: Value,
    pub static_modules: Vec<ClientBundleRegistration>,
    pub load_bundle:
        Option<Arc<dyn Fn(String) -> BoxFuture<'static, Result<(), String>> + Send + Sync>>,
    pub resolve_asset: Option<Arc<dyn Fn(&str) -> String + Send + Sync>>,
}

pub struct ClientBootstrapModule {
    pub id: String,
    pub exports: ModuleExports,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoaderTargetMode {
    Queue,
    Live,
}

pub(crate) type LiveRegistrationSink =
    Arc<dyn Fn(ClientBundleRegistration) -> Result<(), String> + Send + Sync>;

struct LoaderTargetInner {
    mode: LoaderTargetMode,
    pending_queue: Vec<ClientBundleRegistration>,
    live: Option<LiveRegistrationSink>,
}

/// Stable shell-global facade: first a queue, then the live module-system sink.
pub struct ClientModuleLoaderTarget {
    inner: std::sync::Mutex<LoaderTargetInner>,
}

impl Default for ClientModuleLoaderTarget {
    fn default() -> Self {
        Self::new()
    }
}

impl ClientModuleLoaderTarget {
    pub fn new() -> Self {
        Self {
            inner: std::sync::Mutex::new(LoaderTargetInner {
                mode: LoaderTargetMode::Queue,
                pending_queue: Vec::new(),
                live: None,
            }),
        }
    }

    pub fn mode(&self) -> LoaderTargetMode {
        self.inner
            .lock()
            .expect("module loader target poisoned")
            .mode
    }

    pub fn load(&self, registration: ClientBundleRegistration) -> Result<(), String> {
        let live = {
            let mut inner = self.inner.lock().expect("module loader target poisoned");
            match inner.mode {
                LoaderTargetMode::Queue => {
                    inner.pending_queue.push(registration);
                    return Ok(());
                }
                LoaderTargetMode::Live => inner.live.clone(),
            }
        };
        let Some(live) = live else {
            return Err(
                "client-modules: module loader target is live without a registration sink"
                    .to_owned(),
            );
        };
        live(registration)
    }

    /// Switch to live mode before draining the queue, matching the HTML facade.
    pub(crate) fn switch_live(
        &self,
        sink: LiveRegistrationSink,
    ) -> Result<Vec<ClientBundleRegistration>, String> {
        let mut inner = self.inner.lock().expect("module loader target poisoned");
        if inner.mode != LoaderTargetMode::Queue {
            return Err(
                "client-modules: window.__ModuleLoader__.create called after module-system boot"
                    .to_owned(),
            );
        }
        inner.mode = LoaderTargetMode::Live;
        inner.live = Some(sink);
        Ok(std::mem::take(&mut inner.pending_queue))
    }
}

#[derive(Clone)]
pub struct ClientModuleRecord {
    pub id: String,
    pub owner_id: String,
    pub exports: ModuleExports,
    pub meta: Option<ClientModuleMetaFactory>,
    pub edges: Arc<std::sync::Mutex<BTreeSet<String>>>,
}

impl std::fmt::Debug for ClientModuleRecord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ClientModuleRecord")
            .field("id", &self.id)
            .field("owner_id", &self.owner_id)
            .field("edges", &self.edges.lock().expect("module edges poisoned"))
            .field("has_meta", &self.meta.is_some())
            .finish_non_exhaustive()
    }
}

/// Construction inputs assembled by the modules bundle's bootstrap export.
pub struct ClientModuleSystemOptions {
    pub manifest: BootManifest,
    pub static_modules: Vec<ClientBundleRegistration>,
    pub registration_target: Arc<ClientModuleLoaderTarget>,
    pub bootstrap_module: ClientBootstrapModule,
    pub load_bundle:
        Option<Arc<dyn Fn(String) -> BoxFuture<'static, Result<(), String>> + Send + Sync>>,
    pub resolve_asset: Option<Arc<dyn Fn(&str) -> String + Send + Sync>>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_boot_manifest_and_normalizes_views() {
        let wire = serde_json::json!({
            "rev": "graph",
            "release": {"version":"1","commit":"abc"},
            "entries": [{
                "id":"pkg","url":"plugins/??pkg/client.js&rev=r","rev":"r",
                "inject":["dep"],"external":["dep/client"],"immediately":true,
                "config":{"theme":"dark"}
            }],
            "batches": [{"phase":"application","url":"plugins/??pkg/client.js&rev=r","rev":"r","entries":["pkg"]}]
        });
        let manifest = parse_boot_manifest(&wire).expect("valid manifest");
        assert_eq!(
            manifest.modules[0].initial_url,
            "plugins/??pkg/client.js&rev=r"
        );
        assert_eq!(manifest.plugins[0].inject, vec!["dep"]);
        assert!(manifest.plugins[0].immediately);
        assert_eq!(
            read_release(&wire).expect("release").commit.as_deref(),
            Some("abc")
        );
    }

    #[test]
    fn rejects_cross_batch_and_malformed_rows_loudly() {
        let wire = serde_json::json!({
            "rev":"graph","entries":[{"id":"pkg","url":"u","rev":"r"}],
            "batches":[
                {"phase":"application","url":"a","rev":"r","entries":["pkg"]},
                {"phase":"application","url":"b","rev":"r","entries":["pkg"]}
            ]
        });
        assert!(
            parse_boot_manifest(&wire)
                .expect_err("duplicate membership")
                .contains("more than one batch")
        );
        assert_eq!(exact_package_specifier("@scope/pkg"), Some("@scope/pkg"));
        assert_eq!(exact_package_specifier("pkg/sub"), None);
        assert_eq!(strip_client_suffix("pkg/client"), "pkg");
    }
}
