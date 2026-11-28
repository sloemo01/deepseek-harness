//! In-process module arrival for whole-client tests.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;

use super::roster::{AssemblyPlan, ClientPluginModule, WebBootGraph};

/// The bootstrap row: always this process's static namespace, never a dynamic import or replacement.
pub const MODULES_PACKAGE: &str = "@deepseek-ai/dsh-client-modules";

/// Dynamic module importer seam. Native Rust cannot import TypeScript package
/// namespaces; integrators supply package modules through this explicit hook
/// while tests can seed static/in-memory implementations.
pub trait ClientModuleImporter: Send + Sync {
    fn import_client(
        &self,
        name: &str,
    ) -> super::super::fixtures::BoxFuture<'static, Result<ClientPluginModule, String>>;
}

/// Resolve each roster row to its plugin module using the plan's replacements.
/// `MODULES_PACKAGE` cannot be provided and receives the bootstrap marker.
pub async fn load_plugin_modules(
    plan: &AssemblyPlan,
    importer: &dyn ClientModuleImporter,
) -> Result<HashMap<String, ClientPluginModule>, String> {
    let mut modules = HashMap::new();
    for row in plan.roster.rows() {
        let provided = plan.provide.get(&row.name).cloned();
        if row.name == MODULES_PACKAGE {
            if provided.is_some() {
                return Err(format!(
                    "client-test-runtime: {MODULES_PACKAGE} is the bootstrap module and cannot be provided"
                ));
            }
            modules.insert(row.name.clone(), ClientPluginModule::inert());
            continue;
        }
        let module = match provided {
            Some(module) => module,
            None => importer.import_client(&row.name).await.map_err(|error| {
                if error.starts_with("client-test-runtime: cannot import") {
                    error
                } else {
                    format!(
                        "client-test-runtime: cannot import {}/client: {error}",
                        row.name
                    )
                }
            })?,
        };
        modules.insert(row.name.clone(), module);
    }
    Ok(modules)
}

/// Queued in-process factory table.
#[derive(Clone)]
pub struct InProcessModules {
    pub graph: WebBootGraph,
    pub modules: HashMap<String, ClientPluginModule>,
    pub pending_order: Vec<String>,
}

impl InProcessModules {
    pub fn factory(&self, id: &str) -> Option<ClientPluginModule> {
        self.modules.get(id).cloned()
    }

    /// Missing factories reject without fetching, matching the oracle's
    /// loadBundle behavior. The URL is retained in the diagnostic.
    pub fn load_bundle_error(url: &str) -> String {
        format!("client-test-runtime: in-process modules never load bundles ({url})")
    }
}

/// Build the production-equivalent module table over queued factories. The
/// bootstrap row is already present and therefore not queued.
pub fn create_in_process_modules(
    graph: WebBootGraph,
    modules: HashMap<String, ClientPluginModule>,
) -> InProcessModules {
    let pending_order = modules
        .keys()
        .filter(|id| id.as_str() != MODULES_PACKAGE)
        .cloned()
        .collect();
    InProcessModules {
        graph,
        modules,
        pending_order,
    }
}

/// Importer backed by an in-memory table; useful for native unit tests and
/// for integration layers that resolve package modules ahead of time.
pub struct StaticModuleImporter {
    pub modules: HashMap<String, ClientPluginModule>,
}

impl ClientModuleImporter for StaticModuleImporter {
    fn import_client(
        &self,
        name: &str,
    ) -> super::super::fixtures::BoxFuture<'static, Result<ClientPluginModule, String>> {
        let module = self.modules.get(name).cloned();
        let name = name.to_string();
        Box::pin(async move {
            module.ok_or_else(|| {
                format!("client-test-runtime: cannot import {name}/client: module is not seeded")
            })
        })
    }
}

/// JSON manifest export used by browser-shell integration when it serializes
/// the in-process module table.
pub fn module_manifest_json(loader: &InProcessModules) -> Value {
    serde_json::json!({
        "rev": loader.graph.rev,
        "entries": loader.graph.entries.iter().map(|entry| serde_json::json!({
            "id": entry.id,
            "url": entry.url,
            "rev": entry.rev,
            "inject": entry.inject,
            "immediately": entry.immediately,
        })).collect::<Vec<_>>(),
        "batches": loader.graph.batches.iter().map(|batch| serde_json::json!({
            "phase": batch.phase,
            "url": batch.url,
            "rev": batch.rev,
            "entries": batch.entries,
        })).collect::<Vec<_>>(),
    })
}

/// Marker used when the static bootstrap module needs an apply hook in an
/// integration assembly. It is inert because Client Modules owns only module
/// loading machinery already represented by [`InProcessModules`].
pub fn bootstrap_module() -> ClientPluginModule {
    ClientPluginModule::inert()
}

/// Shared immutable module map type matching the oracle's ReadonlyMap.
pub type LoadedPluginModules = Arc<HashMap<String, ClientPluginModule>>;
