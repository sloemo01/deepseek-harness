//! In-process module arrival: statically linked native modules are registered
//! as pre-arrived factories so no whole-client test ever fetches a bundle.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, OnceLock, RwLock};

use dsh_prelude::async_trait;
use dsh_prelude::serde_json::Value as JsonValue;

use super::context::TestContext;
use super::roster::{
    AssemblyPlan, ClientPluginModule, ClientRosterRow, PluginInject, WebBootGraph,
};

/// The bootstrap row: always this process's static namespace, never a dynamic
/// import or a `provide` replacement.
pub const MODULES_PACKAGE: &str = "@deepseek-ai/dsh-client-modules";

/// Insertion-ordered package-name → module table, mirroring JavaScript `Map`.
#[derive(Clone, Default)]
pub struct ClientModuleTable {
    entries: Vec<(String, Arc<dyn ClientPluginModule>)>,
}

impl ClientModuleTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, name: impl Into<String>, module: Arc<dyn ClientPluginModule>) {
        let name = name.into();
        if let Some((_, existing)) = self.entries.iter_mut().find(|(key, _)| *key == name) {
            *existing = module;
        } else {
            self.entries.push((name, module));
        }
    }

    pub fn insert_at(
        &mut self,
        index: usize,
        name: impl Into<String>,
        module: Arc<dyn ClientPluginModule>,
    ) {
        let name = name.into();
        if self.contains_key(&name) {
            self.insert(name, module);
            return;
        }
        self.entries
            .insert(index.min(self.entries.len()), (name, module));
    }

    pub fn get(&self, name: &str) -> Option<Arc<dyn ClientPluginModule>> {
        self.entries
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, module)| module.clone())
    }

    pub fn contains_key(&self, name: &str) -> bool {
        self.entries.iter().any(|(key, _)| key == name)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, Arc<dyn ClientPluginModule>)> {
        self.entries
            .iter()
            .map(|(name, module)| (name.as_str(), module.clone()))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn as_btree(&self) -> BTreeMap<String, Arc<dyn ClientPluginModule>> {
        self.entries
            .iter()
            .map(|(name, module)| (name.clone(), module.clone()))
            .collect()
    }
}

/// Static bootstrap namespace. Its lifecycle contribution is completed by the
/// client-modules integration owner; the assembly still treats it as the one
/// row that can neither be dynamically imported nor replaced.
struct BootstrapModules;

#[async_trait]
impl ClientPluginModule for BootstrapModules {
    async fn apply(&self, _ctx: &TestContext, _config: Option<JsonValue>) -> Result<(), String> {
        Ok(())
    }
}

fn bootstrap_module() -> Arc<dyn ClientPluginModule> {
    Arc::new(BootstrapModules)
}

fn registry() -> &'static RwLock<BTreeMap<String, Arc<dyn ClientPluginModule>>> {
    static REGISTRY: OnceLock<RwLock<BTreeMap<String, Arc<dyn ClientPluginModule>>>> =
        OnceLock::new();
    REGISTRY.get_or_init(|| RwLock::new(BTreeMap::new()))
}

/// Register a statically linked `/client` module under its package name.
///
/// This is the native equivalent of TypeScript's package-resolution dynamic
/// import. Production feature crates register through their integration glue;
/// tests may register focused fakes directly.
pub fn register_static_client_module(
    name: impl Into<String>,
    module: Arc<dyn ClientPluginModule>,
) -> Option<Arc<dyn ClientPluginModule>> {
    registry()
        .write()
        .expect("static client module registry poisoned")
        .insert(name.into(), module)
}

/// Remove one statically registered module and return it when present.
pub fn unregister_static_client_module(name: &str) -> Option<Arc<dyn ClientPluginModule>> {
    registry()
        .write()
        .expect("static client module registry poisoned")
        .remove(name)
}

/// Resolve each roster row to its plugin module: `plan.provide[name]` when
/// present, otherwise a statically registered `/client` module. The bootstrap
/// row is the built-in bootstrap namespace.
pub async fn load_plugin_modules(plan: &AssemblyPlan) -> Result<ClientModuleTable, String> {
    let mut modules = ClientModuleTable::new();
    for row in plan.roster.rows() {
        let provided = plan.provide.get(&row.name).cloned();
        if row.name == MODULES_PACKAGE {
            if provided.is_some() {
                return Err(format!(
                    "client-test-runtime: {MODULES_PACKAGE} is the bootstrap module and cannot be provided"
                ));
            }
            modules.insert(row.name.clone(), bootstrap_module());
            continue;
        }
        let module = match provided {
            Some(module) => module,
            None => registry()
                .read()
                .expect("static client module registry poisoned")
                .get(&row.name)
                .cloned()
                .ok_or_else(|| {
                    format!(
                        "client-test-runtime: cannot import {}/client: native module is not statically registered",
                        row.name
                    )
                })?,
        };
        modules.insert(row.name.clone(), module);
    }
    Ok(modules)
}

/// Parsed plugin view of a boot row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BootPluginRow {
    pub id: String,
    pub inject: Vec<String>,
    pub immediately: bool,
}

/// Parsed boot manifest needed by the in-process module system.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InProcessBootManifest {
    pub rev: String,
    pub plugins: Vec<BootPluginRow>,
    pub initial_urls: HashMap<String, String>,
}

/// Validate the portions of the production boot manifest contract consumed by
/// this assembly: duplicate ids, batch coverage, non-empty batch rows, and
/// batch-owned initial URLs.
pub fn parse_in_process_boot_manifest(
    graph: &WebBootGraph,
) -> Result<InProcessBootManifest, String> {
    let mut seen = HashSet::new();
    let mut plugins = Vec::new();
    for entry in &graph.entries {
        if !seen.insert(entry.id.clone()) {
            return Err(format!(
                "client-modules: duplicate graph entry {:?}",
                entry.id
            ));
        }
        plugins.push(BootPluginRow {
            id: entry.id.clone(),
            inject: entry.inject.clone(),
            immediately: entry.immediately,
        });
    }
    if graph.batches.is_empty() {
        return Err(format!(
            "client-modules: boot graph entry {:?} belongs to no initial-load batch",
            graph
                .entries
                .first()
                .map(|entry| entry.id.as_str())
                .unwrap_or("")
        ));
    }
    let mut initial_urls = HashMap::new();
    for batch in &graph.batches {
        if batch.entries.is_empty() {
            return Err(
                "client-modules: boot batch entries must be a non-empty string array".to_owned(),
            );
        }
        for id in &batch.entries {
            if !seen.contains(id) {
                return Err(format!(
                    "client-modules: boot batch references unknown graph entry {id:?}"
                ));
            }
            if initial_urls.insert(id.clone(), batch.url.clone()).is_some() {
                return Err(format!(
                    "client-modules: boot graph entry {id:?} belongs to multiple initial-load batches"
                ));
            }
        }
    }
    for entry in &graph.entries {
        if !initial_urls.contains_key(&entry.id) {
            return Err(format!(
                "client-modules: boot graph entry {:?} belongs to no initial-load batch",
                entry.id
            ));
        }
    }
    Ok(InProcessBootManifest {
        rev: graph.rev.clone(),
        plugins,
        initial_urls,
    })
}

fn strip_client_suffix(specifier: &str) -> &str {
    specifier.strip_suffix("/client").unwrap_or(specifier)
}

/// Production-shaped module loader over queued in-process factories. Missing
/// factories reject through the same bundle URLs the network loader would have
/// used; this loader never performs those fetches.
pub struct InProcessModuleSystem {
    graph: WebBootGraph,
    manifest: InProcessBootManifest,
    modules: ClientModuleTable,
    load_cache: RwLock<HashMap<String, Arc<dyn ClientPluginModule>>>,
}

impl InProcessModuleSystem {
    pub fn manifest(&self) -> &InProcessBootManifest {
        &self.manifest
    }

    pub fn graph(&self) -> &WebBootGraph {
        &self.graph
    }

    pub fn load_cache_contains(&self, id: &str) -> bool {
        self.load_cache
            .read()
            .expect("module load cache poisoned")
            .contains_key(strip_client_suffix(id))
    }

    /// Import one module. Package-root and `<package>/client` spellings share
    /// one normalized row, exactly as the browser module system does.
    pub async fn import(&self, specifier: &str) -> Result<Arc<dyn ClientPluginModule>, String> {
        let id = strip_client_suffix(specifier);
        if let Some(module) = self
            .load_cache
            .read()
            .expect("module load cache poisoned")
            .get(id)
            .cloned()
        {
            return Ok(module);
        }
        if let Some(module) = self.modules.get(id) {
            self.load_cache
                .write()
                .expect("module load cache poisoned")
                .insert(id.to_owned(), module.clone());
            return Ok(module);
        }
        if let Some(row) = self.graph.entries.iter().find(|entry| entry.id == id) {
            return Err(format!(
                "client-test-runtime: in-process modules never load bundles ({})",
                row.url
            ));
        }
        Err(format!("client-modules: cannot resolve {specifier}"))
    }

    /// Prefetch registers factories. Because every supplied factory is already
    /// in process this does not materialize or populate the load cache.
    pub async fn prefetch(&self, specifier: &str) -> Result<(), String> {
        let id = strip_client_suffix(specifier);
        if self.modules.contains_key(id) {
            return Ok(());
        }
        let Some(row) = self.graph.entries.iter().find(|entry| entry.id == id) else {
            return Err(format!("client-modules: cannot resolve {specifier}"));
        };
        let initial = self
            .manifest
            .initial_urls
            .get(id)
            .cloned()
            .unwrap_or_else(|| row.url.clone());
        if initial == row.url {
            Err(format!(
                "client-test-runtime: in-process modules never load bundles ({})",
                row.url
            ))
        } else {
            Err(format!(
                "client-test-runtime: in-process modules never load bundles ({}); client-test-runtime: in-process modules never load bundles ({})",
                initial, row.url
            ))
        }
    }
}

/// Build the production-shaped module system over pre-arrived factories. The
/// bootstrap row is inherent and is never queued as a fetched bundle.
pub fn create_in_process_modules(
    graph: WebBootGraph,
    modules: ClientModuleTable,
) -> Result<InProcessModuleSystem, String> {
    let manifest = parse_in_process_boot_manifest(&graph)?;
    Ok(InProcessModuleSystem {
        graph,
        manifest,
        modules,
        load_cache: RwLock::new(HashMap::new()),
    })
}

/// Convenience for tests constructing one raw graph without going through a roster.
pub fn graph_for_rows(rows: &[ClientRosterRow], batch_url: &str) -> WebBootGraph {
    let mut graph = super::roster::graph_from_roster(rows);
    if let Some(batch) = graph.batches.first_mut() {
        batch.url = batch_url.to_owned();
    }
    graph
}

/// Extract the injected service names of all modules, preserving module order.
pub fn injected_names(modules: &ClientModuleTable) -> Vec<String> {
    let mut result = Vec::new();
    for (_, module) in modules.iter() {
        match module.inject() {
            PluginInject::None => {}
            PluginInject::List(names) => result.extend(names),
            PluginInject::Map(names) => {
                result.extend(names.into_iter().map(|entry| entry.name));
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }
    use crate::units::u070c::roster::{ClientRoster, graph_from_roster};

    struct Empty;
    #[async_trait]
    impl ClientPluginModule for Empty {
        async fn apply(
            &self,
            _ctx: &TestContext,
            _config: Option<JsonValue>,
        ) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn imports_factories_without_populating_cache_on_prefetch() {
        block_on(async {
            let rows = vec![
                ClientRosterRow::new(MODULES_PACKAGE),
                ClientRosterRow::new("@x/a"),
            ];
            let graph = graph_from_roster(&rows);
            let mut table = ClientModuleTable::new();
            table.insert(MODULES_PACKAGE, bootstrap_module());
            table.insert("@x/a", Arc::new(Empty));
            let system = create_in_process_modules(graph, table).unwrap();
            system.prefetch("@x/a").await.unwrap();
            assert!(!system.load_cache_contains("@x/a"));
            system.import("@x/a/client").await.unwrap();
            assert!(system.load_cache_contains("@x/a"));
        })
    }

    #[test]
    fn missing_factories_reject_with_bundle_urls() {
        block_on(async {
            let rows = vec![ClientRosterRow::new("ghost")];
            let graph = graph_for_rows(&rows, "plugins/all.js");
            let system = create_in_process_modules(graph, ClientModuleTable::new()).unwrap();
            let error = system
                .prefetch("ghost")
                .await
                .err()
                .expect("expected an error");
            assert!(error.contains("plugins/all.js"));
            assert!(error.contains("plugins/ghost/client.js"));
            assert!(
                system
                    .import("ghost")
                    .await
                    .err()
                    .expect("expected an error")
                    .contains("in-process modules never load bundles")
            );
        })
    }

    #[test]
    fn bootstrap_cannot_be_provided() {
        block_on(async {
            let roster = ClientRoster::of(vec![ClientRosterRow::new(MODULES_PACKAGE)]).unwrap();
            let plan = AssemblyPlan::new(roster).provide(MODULES_PACKAGE, Arc::new(Empty));
            assert!(
                load_plugin_modules(&plan)
                    .await
                    .err()
                    .expect("expected an error")
                    .contains("bootstrap module")
            );
        })
    }
}
