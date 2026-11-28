//! ClientModuleSystem — native state tables plus arrival/materialization machinery.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, Weak};

use dsh_prelude::async_trait;
use dsh_prelude::futures::FutureExt;
use dsh_prelude::futures::future::{BoxFuture, Shared};

use super::entries::{ClientEntries, EntryModulePort, ModuleIndex};
use super::main_realm::{MainScriptRealm, ScriptRequest};
use super::manifest::{
    BootManifest, BootModuleRow, ClientBundleRegistration, ClientBundleRequire, ClientModuleRecord,
    ClientModuleSystemOptions, ModuleExports, strip_client_suffix,
};
use super::notify::notify_subscribers;

pub fn describe_error(error: impl std::fmt::Display) -> String {
    error.to_string()
}

fn encode_uri_component(input: &str) -> String {
    let mut encoded = String::new();
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric()
            || matches!(
                byte,
                b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
            )
        {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

/// Replace the rev query while preserving absolute, protocol-relative, or path-relative form.
pub fn at_revision(url: &str, rev: &str) -> Result<String, String> {
    let mut start = None;
    for (index, _) in url.match_indices("rev=") {
        if index > 0 && matches!(url.as_bytes()[index - 1], b'?' | b'&') {
            start = Some(index);
            break;
        }
    }
    let Some(rev_start) = start else {
        return Err(format!("client-modules: bundle URL {url} has no revision"));
    };
    let value_start = rev_start + 4;
    let value_end = url[value_start..]
        .find(|ch| ch == '&' || ch == '#')
        .map(|offset| value_start + offset)
        .unwrap_or(url.len());
    Ok(format!(
        "{}{}{}",
        &url[..value_start],
        encode_uri_component(rev),
        &url[value_end..]
    ))
}

fn valid_client_chunk(file_name: &str) -> bool {
    let Some(rest) = file_name.strip_prefix("client.") else {
        return false;
    };
    let Some(stem) = rest.strip_suffix(".js") else {
        return false;
    };
    let mut chars = stem.chars();
    chars
        .next()
        .is_some_and(|first| first.is_ascii_alphanumeric())
        && stem
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '_' | '-'))
}

fn chunk_id(owner_id: &str, file_name: &str) -> String {
    format!("{owner_id}/{file_name}")
}

/// Resolve a sibling chunk against the package's one-resource URL and current revision.
pub fn chunk_url(row: &BootModuleRow, file_name: &str, rev: &str) -> Result<String, String> {
    let url = at_revision(&row.url, rev)?;
    let marker = "/??";
    let Some(resource_at) = url.find(marker) else {
        return Err(format!(
            "client-modules: cannot resolve chunk {} from bundle URL {url}",
            serde_json::to_string(file_name).expect("string serializes")
        ));
    };
    let resource_start = resource_at + marker.len();
    let Some(revision_start) = url[resource_start..]
        .find("&rev=")
        .map(|at| resource_start + at)
    else {
        return Err(format!(
            "client-modules: cannot resolve chunk {} from bundle URL {url}",
            serde_json::to_string(file_name).expect("string serializes")
        ));
    };
    let resource = &url[resource_start..revision_start];
    if resource != format!("{}/client.js", row.id) {
        return Err(format!(
            "client-modules: cannot resolve chunk {} from bundle URL {url}",
            serde_json::to_string(file_name).expect("string serializes")
        ));
    }
    Ok(format!(
        "{}/{}/{}?{}",
        &url[..resource_at],
        row.id,
        file_name,
        &url[revision_start + 1..]
    ))
}

#[derive(Clone)]
struct RegisteredFactory {
    manifest: ClientBundleRegistration,
    factory: super::manifest::ClientBundleFactory,
    rev: Option<String>,
}

type SharedArrival = Shared<BoxFuture<'static, Result<(), String>>>;

struct SystemState {
    manifest: BootManifest,
    load_cache: BTreeMap<String, ClientModuleRecord>,
    replaced: BTreeMap<String, Vec<ClientModuleRecord>>,
    factories: BTreeMap<String, RegisteredFactory>,
    bootstrap_ids: BTreeSet<String>,
    static_ids: BTreeSet<String>,
    pending_arrival: BTreeMap<String, SharedArrival>,
    generations: BTreeMap<String, u64>,
    reload_targets: BTreeMap<String, (String, String)>,
    materializing: BTreeSet<String>,
    graph_rows: BTreeMap<String, BootModuleRow>,
    import_errors: BTreeMap<String, String>,
    failed_bundle_urls: BTreeSet<String>,
    executed_bundle_urls: BTreeSet<String>,
}

impl SystemState {
    fn new(manifest: BootManifest) -> Self {
        Self {
            graph_rows: manifest
                .modules
                .iter()
                .cloned()
                .map(|row| (row.id.clone(), row))
                .collect(),
            manifest,
            load_cache: BTreeMap::new(),
            replaced: BTreeMap::new(),
            factories: BTreeMap::new(),
            bootstrap_ids: BTreeSet::new(),
            static_ids: BTreeSet::new(),
            pending_arrival: BTreeMap::new(),
            generations: BTreeMap::new(),
            reload_targets: BTreeMap::new(),
            materializing: BTreeSet::new(),
            import_errors: BTreeMap::new(),
            failed_bundle_urls: BTreeSet::new(),
            executed_bundle_urls: BTreeSet::new(),
        }
    }
}

type Listener = Arc<dyn Fn() + Send + Sync>;

/// Bridge through which `ClientEntries` reaches its owning module table without
/// creating a strong reference cycle.
struct EntryModuleBridge {
    system: Weak<ClientModuleSystem>,
}

impl EntryModuleBridge {
    fn system(&self) -> Result<Arc<ClientModuleSystem>, String> {
        self.system
            .upgrade()
            .ok_or_else(|| "client-modules: module system is no longer alive".to_owned())
    }
}

#[async_trait]
impl EntryModulePort for EntryModuleBridge {
    fn manifest(&self) -> BootManifest {
        self.system()
            .map(|system| system.manifest())
            .unwrap_or_else(|_| BootManifest {
                rev: String::new(),
                release: None,
                modules: Vec::new(),
                plugins: Vec::new(),
            })
    }

    async fn prefetch(&self, id: &str) -> Result<(), String> {
        self.system()?.prefetch(id).await
    }

    async fn import(&self, id: &str) -> Result<(), String> {
        self.system()?.import(id).await.map(|_| ())
    }

    fn invalidate(&self, id: &str, rev: Option<&str>) -> Result<(), String> {
        self.system()?.invalidate(id, rev)
    }
}

impl ModuleIndex for EntryModuleBridge {
    fn update(&self, manifest: BootManifest, managed: Vec<String>) -> Result<(), String> {
        self.system()?.update_manifest(manifest, managed)
    }

    fn invalidate_for_replacement(&self, id: &str, rev: &str) -> Result<(), String> {
        self.system()?.drop_package(id, Some(rev), true)
    }

    fn release_replaced(&self, id: &str) {
        if let Ok(system) = self.system() {
            system.release_replaced(id);
        }
    }

    fn prune(&self, roots: Vec<String>) {
        if let Ok(system) = self.system() {
            system.prune(roots);
        }
    }
}

/// The native client module system.
pub struct ClientModuleSystem {
    state: Mutex<SystemState>,
    module_listeners: Arc<Mutex<Vec<Listener>>>,
    pub entries: ClientEntries,
    pub main_realm: Arc<MainScriptRealm>,
    resolve_asset: Arc<dyn Fn(&str) -> String + Send + Sync>,
}

impl ClientModuleSystem {
    pub const VERSION: &'static str = "client";

    /// Build the module system over parsed boot rows and switch the registration
    /// facade to live mode before draining queued registrations.
    pub fn new(options: ClientModuleSystemOptions) -> Result<Arc<Self>, String> {
        let registration_target = Arc::clone(&options.registration_target);
        let bootstrap_id = strip_client_suffix(&options.bootstrap_module.id).to_owned();
        let system = Arc::new_cyclic(|weak| {
            let bridge = Arc::new(EntryModuleBridge {
                system: weak.clone(),
            });
            let entries = ClientEntries::new(bridge.clone(), bridge);
            let mut state = SystemState::new(options.manifest.clone());
            state.bootstrap_ids.insert(bootstrap_id.clone());
            state.load_cache.insert(
                bootstrap_id.clone(),
                ClientModuleRecord {
                    id: bootstrap_id.clone(),
                    owner_id: bootstrap_id.clone(),
                    exports: Arc::clone(&options.bootstrap_module.exports),
                    meta: None,
                    edges: Arc::new(Mutex::new(BTreeSet::new())),
                },
            );
            for registration in &options.static_modules {
                state.static_ids.insert(registration.id.clone());
            }
            Self {
                state: Mutex::new(state),
                module_listeners: Arc::new(Mutex::new(Vec::new())),
                entries,
                main_realm: Arc::new(MainScriptRealm::new(options.load_bundle.clone())),
                resolve_asset: options
                    .resolve_asset
                    .clone()
                    .unwrap_or_else(|| Arc::new(|reference| reference.to_owned())),
            }
        });

        let weak = Arc::downgrade(&system);
        let pending = registration_target.switch_live(Arc::new(move |registration| {
            weak.upgrade()
                .ok_or_else(|| "client-modules: module system is no longer alive".to_owned())?
                .register(registration)
        }))?;
        for registration in options.static_modules {
            if registration.id == bootstrap_id && registration.chunk.is_none() {
                continue;
            }
            registration_target.load(registration)?;
        }
        for registration in pending {
            registration_target.load(registration)?;
        }
        Ok(system)
    }

    pub fn version(&self) -> &'static str {
        Self::VERSION
    }

    pub fn manifest(&self) -> BootManifest {
        self.state
            .lock()
            .expect("module system poisoned")
            .manifest
            .clone()
    }

    pub fn subscribe_modules(&self, listener: impl Fn() + Send + Sync + 'static) -> impl FnOnce() {
        let listener: Listener = Arc::new(listener);
        self.module_listeners
            .lock()
            .expect("module listeners poisoned")
            .push(Arc::clone(&listener));
        let listeners = Arc::clone(&self.module_listeners);
        move || {
            listeners
                .lock()
                .expect("module listeners poisoned")
                .retain(|candidate| !Arc::ptr_eq(candidate, &listener));
        }
    }

    /// Records whose code can still be running: replaced records first, then
    /// materialized records in registry order.
    pub fn active_records(&self) -> Vec<ClientModuleRecord> {
        let state = self.state.lock().expect("module system poisoned");
        state
            .replaced
            .values()
            .flatten()
            .cloned()
            .chain(state.load_cache.values().cloned())
            .collect()
    }

    pub fn load_cache(&self) -> BTreeMap<String, ClientModuleRecord> {
        self.state
            .lock()
            .expect("module system poisoned")
            .load_cache
            .clone()
    }

    pub fn resolve_asset(&self, reference: &str) -> String {
        (self.resolve_asset)(reference)
    }

    pub async fn dispose(&self) {
        self.main_realm.dispose().await;
    }

    fn publish_modules(&self) {
        notify_subscribers(
            &self
                .module_listeners
                .lock()
                .expect("module listeners poisoned")
                .clone(),
            "modules",
        );
    }

    fn resolve_module_id_with(state: &SystemState, specifier: &str) -> String {
        if state.static_ids.contains(specifier)
            || state.factories.contains_key(specifier)
            || state.load_cache.contains_key(specifier)
        {
            specifier.to_owned()
        } else {
            strip_client_suffix(specifier).to_owned()
        }
    }

    pub fn resolve_module_id(&self, specifier: &str) -> String {
        Self::resolve_module_id_with(
            &self.state.lock().expect("module system poisoned"),
            specifier,
        )
    }

    /// Register one bundle factory, rejecting duplicate execution.
    pub fn register(&self, registration: ClientBundleRegistration) -> Result<(), String> {
        let owner_id = registration.id.clone();
        if let Some(chunk) = &registration.chunk {
            if !valid_client_chunk(chunk) {
                return Err(format!(
                    "client-modules: invalid package-local chunk {}",
                    serde_json::to_string(chunk).expect("string serializes")
                ));
            }
        }
        let id = registration
            .chunk
            .as_ref()
            .map_or_else(|| owner_id.clone(), |chunk| chunk_id(&owner_id, chunk));
        let mut state = self.state.lock().expect("module system poisoned");
        if state.load_cache.contains_key(&id) || state.factories.contains_key(&id) {
            let registration_name = registration
                .chunk
                .as_ref()
                .map_or(registration.id.clone(), |_| id.clone());
            return Err(format!(
                "client-modules: duplicate factory registration for \"{registration_name}\" (bundle executed twice without invalidate?)"
            ));
        }
        let rev = state
            .reload_targets
            .get(&owner_id)
            .map(|(_, rev)| rev.clone())
            .or_else(|| state.graph_rows.get(&owner_id).map(|row| row.rev.clone()));
        state.factories.insert(
            id,
            RegisteredFactory {
                factory: Arc::clone(&registration.factory),
                manifest: registration,
                rev,
            },
        );
        Ok(())
    }

    fn load_shared(self: &Arc<Self>, url: &str) -> SharedArrival {
        if let Some(shared) = self
            .state
            .lock()
            .expect("module system poisoned")
            .pending_arrival
            .get(url)
        {
            return shared.clone();
        }
        let realm = Arc::clone(&self.main_realm);
        let weak = Arc::downgrade(self);
        let url_owned = url.to_owned();
        let future = {
            let url_for_execution = url_owned.clone();
            async move {
                let result = realm
                    .execute(ScriptRequest {
                        url: url_for_execution.clone(),
                    })
                    .await;
                if result.is_ok() {
                    if let Some(system) = weak.upgrade() {
                        system
                            .state
                            .lock()
                            .expect("module system poisoned")
                            .executed_bundle_urls
                            .insert(url_for_execution);
                    }
                }
                result
            }
        }
        .boxed()
        .shared();
        self.state
            .lock()
            .expect("module system poisoned")
            .pending_arrival
            .insert(url_owned, future.clone());
        future
    }

    async fn finish_arrival(&self, url: &str, shared: SharedArrival) -> Result<(), String> {
        let result = shared.await;
        self.state
            .lock()
            .expect("module system poisoned")
            .pending_arrival
            .remove(url);
        result
    }

    async fn attempt_arrival(
        self: &Arc<Self>,
        url: &str,
        id: &str,
        failures: &mut Vec<String>,
    ) -> ArrivalAttempt {
        let shared = self.load_shared(url);
        if let Err(error) = self.finish_arrival(url, shared).await {
            failures.push(format!("{url}: {error}"));
            return ArrivalAttempt::TransportFailed;
        }
        if self
            .state
            .lock()
            .expect("module system poisoned")
            .factories
            .contains_key(id)
        {
            return ArrivalAttempt::Registered;
        }
        failures.push(format!(
            "{url}: loaded without registering \"{id}\" via __ModuleLoader__.load"
        ));
        ArrivalAttempt::NotRegistered
    }

    async fn arrive(self: &Arc<Self>, row: BootModuleRow) -> Result<(), String> {
        let id = row.id.clone();
        {
            let state = self.state.lock().expect("module system poisoned");
            if state.load_cache.contains_key(&id) || state.factories.contains_key(&id) {
                return Ok(());
            }
        }
        let reload = self
            .state
            .lock()
            .expect("module system poisoned")
            .reload_targets
            .get(&id)
            .cloned();
        let preferred = reload
            .as_ref()
            .map(|(url, _)| url.clone())
            .unwrap_or_else(|| row.initial_url.clone());
        let fallback = (reload.is_none() && row.url != preferred).then(|| row.url.clone());
        let mut failures = Vec::new();
        let mut outcome = ArrivalAttempt::TransportFailed;
        if self
            .state
            .lock()
            .expect("module system poisoned")
            .failed_bundle_urls
            .contains(&preferred)
        {
            failures.push(format!(
                "{preferred}: skipped after an earlier failure of this bundle"
            ));
        } else if fallback.is_some()
            && self
                .state
                .lock()
                .expect("module system poisoned")
                .executed_bundle_urls
                .contains(&preferred)
        {
            failures.push(format!(
                "{preferred}: already executed without registering \"{id}\""
            ));
            outcome = ArrivalAttempt::NotRegistered;
            self.state
                .lock()
                .expect("module system poisoned")
                .failed_bundle_urls
                .insert(preferred.clone());
        } else {
            outcome = self.attempt_arrival(&preferred, &id, &mut failures).await;
            if outcome == ArrivalAttempt::TransportFailed {
                outcome = self.attempt_arrival(&preferred, &id, &mut failures).await;
            }
            if outcome != ArrivalAttempt::Registered && fallback.is_some() {
                self.state
                    .lock()
                    .expect("module system poisoned")
                    .failed_bundle_urls
                    .insert(preferred.clone());
            }
        }
        if outcome != ArrivalAttempt::Registered {
            if let Some(fallback_url) = fallback {
                outcome = self
                    .attempt_arrival(&fallback_url, &id, &mut failures)
                    .await;
            }
        }
        if outcome != ArrivalAttempt::Registered {
            return Err(format!(
                "client-modules: could not load \"{id}\": {}",
                failures.join("; ")
            ));
        }
        if reload.is_some() {
            let mut state = self.state.lock().expect("module system poisoned");
            if state.reload_targets.get(&id) == reload.as_ref() {
                state.reload_targets.remove(&id);
            }
        }
        Ok(())
    }

    fn materialize(self: &Arc<Self>, id: &str) -> Result<ClientModuleRecord, String> {
        if let Some(existing) = self
            .state
            .lock()
            .expect("module system poisoned")
            .load_cache
            .get(id)
            .cloned()
        {
            return Ok(existing);
        }
        let registered = {
            let mut state = self.state.lock().expect("module system poisoned");
            let Some(registered) = state.factories.get(id).cloned() else {
                return Err(format!(
                    "client-modules: no registered factory for \"{id}\""
                ));
            };
            if state.materializing.contains(id) {
                return Err(format!(
                    "client-modules: require cycle through \"{id}\" (factory-form CJS cannot deliver partial exports)"
                ));
            }
            state.materializing.insert(id.to_owned());
            RegisteredFactory {
                manifest: registered.manifest.clone(),
                factory: Arc::clone(&registered.factory),
                rev: registered.rev.clone(),
            }
        };
        let edges = Arc::new(Mutex::new(BTreeSet::new()));
        let require = self.make_require(
            registered.manifest.id.clone(),
            Arc::clone(&edges),
            id.to_owned(),
        );
        let result = (registered.factory)(require);
        self.state
            .lock()
            .expect("module system poisoned")
            .materializing
            .remove(id);
        let exports = result?;
        let record = ClientModuleRecord {
            id: id.to_owned(),
            owner_id: registered.manifest.id,
            exports,
            meta: registered.manifest.meta,
            edges,
        };
        self.state
            .lock()
            .expect("module system poisoned")
            .load_cache
            .insert(id.to_owned(), record.clone());
        self.publish_modules();
        Ok(record)
    }

    fn make_require(
        self: &Arc<Self>,
        owner_id: String,
        edges: Arc<Mutex<BTreeSet<String>>>,
        record_id: String,
    ) -> ClientBundleRequire {
        let system_for_require = Arc::downgrade(self);
        let edges_for_require = Arc::clone(&edges);
        let record_for_publish = record_id.clone();
        let require = Arc::new(move |spec: &str| {
            let system = system_for_require
                .upgrade()
                .ok_or_else(|| "client-modules: module system is no longer alive".to_owned())?;
            let exports = system.resolve_sync(spec)?;
            record_edge(&edges_for_require, spec, || {
                let publish = system
                    .state
                    .lock()
                    .expect("module system poisoned")
                    .load_cache
                    .get(&record_for_publish)
                    .is_some_and(|record| Arc::ptr_eq(&record.edges, &edges_for_require));
                if publish {
                    system.publish_modules();
                }
            });
            Ok(exports)
        });
        let asset = Arc::clone(&self.resolve_asset);
        let asset_resolver = Arc::new(move |reference: &str| asset(reference));
        let system_for_async = Arc::downgrade(self);
        let edges_for_async = Arc::clone(&edges);
        let import_async = Arc::new(move |spec: String| {
            let system = match system_for_async.upgrade() {
                Some(system) => system,
                None => {
                    return Box::pin(async {
                        Err("client-modules: module system is no longer alive".to_owned())
                    })
                        as BoxFuture<'static, Result<ModuleExports, String>>;
                }
            };
            let edges = Arc::clone(&edges_for_async);
            let owner_id = owner_id.clone();
            Box::pin(async move {
                if !spec.starts_with("./") {
                    let exports = system.import(&spec).await?;
                    record_edge(&edges, &spec, || system.publish_modules());
                    return Ok(exports);
                }
                let file_name = spec[2..].to_owned();
                if !valid_client_chunk(&file_name) {
                    return Err(format!(
                        "client-modules: invalid relative chunk request {}",
                        serde_json::to_string(&spec).expect("string serializes")
                    ));
                }
                let exports = system.import_chunk(&owner_id, &file_name).await?;
                record_edge(&edges, &spec, || {});
                Ok(exports)
            }) as BoxFuture<'static, Result<ModuleExports, String>>
        });
        ClientBundleRequire::new(require, asset_resolver, import_async)
    }

    fn resolve_sync(self: &Arc<Self>, spec: &str) -> Result<ModuleExports, String> {
        let id = self.resolve_module_id(spec);
        if let Some(record) = self
            .state
            .lock()
            .expect("module system poisoned")
            .load_cache
            .get(&id)
            .cloned()
        {
            return Ok(record.exports);
        }
        if self
            .state
            .lock()
            .expect("module system poisoned")
            .factories
            .contains_key(&id)
        {
            return Ok(self.materialize(&id)?.exports);
        }
        Err(format!(
            "client-modules: require(\"{spec}\") missed the module table — not a materialized module, and no registered package factory (a build-time externals drift, or a dynamic dependency that did not arrive)"
        ))
    }

    fn import_chunk(
        self: &Arc<Self>,
        owner_id: &str,
        file_name: &str,
    ) -> BoxFuture<'static, Result<ModuleExports, String>> {
        let system = Arc::clone(self);
        let owner_id = owner_id.to_owned();
        let file_name = file_name.to_owned();
        Box::pin(async move {
            let id = chunk_id(&owner_id, &file_name);
            if let Some(existing) = system
                .state
                .lock()
                .expect("module system poisoned")
                .load_cache
                .get(&id)
                .cloned()
            {
                return Ok(existing.exports);
            }
            if !system
                .state
                .lock()
                .expect("module system poisoned")
                .factories
                .contains_key(&id)
            {
                let (generation, row, revision) = {
                    let state = system.state.lock().expect("module system poisoned");
                    let generation = state.generations.get(&owner_id).copied().unwrap_or(0);
                    let Some(row) = state.graph_rows.get(&owner_id).cloned() else {
                        return Err(format!(
                            "client-modules: chunk owner \"{owner_id}\" is not a boot graph entry"
                        ));
                    };
                    let revision = state
                        .factories
                        .get(&owner_id)
                        .and_then(|factory| factory.rev.clone())
                        .or_else(|| {
                            state
                                .reload_targets
                                .get(&owner_id)
                                .map(|(_, rev)| rev.clone())
                        })
                        .unwrap_or_else(|| row.rev.clone());
                    (generation, row, revision)
                };
                let url = chunk_url(&row, &file_name, &revision)?;
                let shared = system.load_shared(&url);
                system.finish_arrival(&url, shared).await?;
                let current_generation = system
                    .state
                    .lock()
                    .expect("module system poisoned")
                    .generations
                    .get(&owner_id)
                    .copied()
                    .unwrap_or(0);
                if current_generation != generation {
                    let removed = {
                        let mut state = system.state.lock().expect("module system poisoned");
                        state.factories.remove(&id);
                        state.load_cache.remove(&id).is_some()
                    };
                    if removed {
                        system.publish_modules();
                    }
                    return system.import_chunk(&owner_id, &file_name).await;
                }
                if !system
                    .state
                    .lock()
                    .expect("module system poisoned")
                    .factories
                    .contains_key(&id)
                {
                    return Err(format!(
                        "client-modules: bundle {url} loaded without registering \"{id}\" via __ModuleLoader__.load"
                    ));
                }
            }
            Ok(system.materialize(&id)?.exports)
        })
    }

    /// Import/materialize one module through the lazy-CJS branch order.
    pub fn import<'a>(
        self: &'a Arc<Self>,
        specifier: &'a str,
    ) -> BoxFuture<'a, Result<ModuleExports, String>> {
        Box::pin(async move {
            let id = self.resolve_module_id(specifier);
            if let Some(existing) = self
                .state
                .lock()
                .expect("module system poisoned")
                .load_cache
                .get(&id)
                .cloned()
            {
                return Ok(existing.exports);
            }
            let row = self
                .state
                .lock()
                .expect("module system poisoned")
                .graph_rows
                .get(&id)
                .cloned();
            let Some(row) = row else {
                if self
                    .state
                    .lock()
                    .expect("module system poisoned")
                    .factories
                    .contains_key(&id)
                {
                    return Ok(self.materialize(&id)?.exports);
                }
                return Err(format!(
                    "client-modules: cannot resolve \"{specifier}\" — not a materialized module, and not a row in the boot graph (the runtime mirror of the bundle purity gate)"
                ));
            };
            self.recording_import_error(id.clone(), async {
                arrive_graph_row(
                    Arc::clone(self),
                    row,
                    Vec::new(),
                    Arc::new(Mutex::new(BTreeSet::new())),
                )
                .await?;
                Ok(self.materialize(&id)?.exports)
            })
            .await
        })
    }

    pub fn prefetch<'a>(self: &'a Arc<Self>, id: &'a str) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async move {
            let normalized = self.resolve_module_id(id);
            if self
                .state
                .lock()
                .expect("module system poisoned")
                .load_cache
                .contains_key(&normalized)
            {
                return Ok(());
            }
            let row = self
                .state
                .lock()
                .expect("module system poisoned")
                .graph_rows
                .get(&normalized)
                .cloned();
            if row.is_none()
                && self
                    .state
                    .lock()
                    .expect("module system poisoned")
                    .factories
                    .contains_key(&normalized)
            {
                return Ok(());
            }
            let Some(row) = row else {
                return Err(format!(
                    "client-modules: prefetch(\"{id}\") — not a graph entry"
                ));
            };
            self.recording_import_error(normalized.clone(), async {
                arrive_graph_row(
                    Arc::clone(self),
                    row,
                    Vec::new(),
                    Arc::new(Mutex::new(BTreeSet::new())),
                )
                .await
            })
            .await
        })
    }

    async fn recording_import_error<T>(
        &self,
        id: String,
        operation: impl std::future::Future<Output = Result<T, String>>,
    ) -> Result<T, String> {
        match operation.await {
            Ok(result) => {
                self.state
                    .lock()
                    .expect("module system poisoned")
                    .import_errors
                    .remove(&id);
                Ok(result)
            }
            Err(error) => {
                self.state
                    .lock()
                    .expect("module system poisoned")
                    .import_errors
                    .insert(id.clone(), error.clone());
                Err(error)
            }
        }
    }

    pub fn import_error(&self, id: &str) -> Option<String> {
        self.state
            .lock()
            .expect("module system poisoned")
            .import_errors
            .get(strip_client_suffix(id))
            .cloned()
    }

    fn update_manifest(&self, manifest: BootManifest, managed: Vec<String>) -> Result<(), String> {
        {
            let state = self.state.lock().expect("module system poisoned");
            for id in &state.bootstrap_ids {
                if state.manifest.modules.iter().any(|row| &row.id == id)
                    && !manifest.modules.iter().any(|row| &row.id == id)
                {
                    // The TypeScript implementation throws before changing any table.
                    return Err(format!(
                        "client-modules: removing bootstrap module {id} requires a page reload"
                    ));
                }
            }
        }
        let owned = managed.into_iter().collect::<BTreeSet<_>>();
        let mut invalidations = Vec::new();
        {
            let mut state = self.state.lock().expect("module system poisoned");
            for row in &manifest.modules {
                state.graph_rows.insert(
                    row.id.clone(),
                    BootModuleRow {
                        initial_url: row.url.clone(),
                        ..row.clone()
                    },
                );
                let cached_revision = state
                    .factories
                    .get(&row.id)
                    .and_then(|factory| factory.rev.clone())
                    .or_else(|| {
                        state
                            .reload_targets
                            .get(&row.id)
                            .map(|(_, rev)| rev.clone())
                    });
                if !owned.contains(&row.id)
                    && cached_revision.is_some_and(|cached| cached != row.rev)
                {
                    invalidations.push((row.id.clone(), row.rev.clone()));
                }
            }
            state.manifest = manifest;
        }
        for (id, rev) in invalidations {
            let _ = self.invalidate(&id, Some(&rev));
        }
        Ok(())
    }

    fn prune(&self, roots: Vec<String>) {
        let mut invalidations = Vec::new();
        {
            let mut state = self.state.lock().expect("module system poisoned");
            let mut retained = state.bootstrap_ids.clone();
            fn visit(state: &SystemState, retained: &mut BTreeSet<String>, specifier: &str) {
                let id = ClientModuleSystem::resolve_module_id_with(state, specifier);
                if !retained.insert(id.clone()) {
                    return;
                }
                let row = state.graph_rows.get(&id);
                let mut observed = Vec::new();
                if let Some(record) = state.load_cache.get(&id) {
                    observed.extend(
                        record
                            .edges
                            .lock()
                            .expect("module edges poisoned")
                            .iter()
                            .cloned(),
                    );
                }
                if let Some(records) = state.replaced.get(&id) {
                    for record in records {
                        observed.extend(
                            record
                                .edges
                                .lock()
                                .expect("module edges poisoned")
                                .iter()
                                .cloned(),
                        );
                    }
                }
                for request in row
                    .map(|row| {
                        row.external
                            .iter()
                            .chain(row.inject.iter())
                            .cloned()
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
                    .into_iter()
                    .chain(observed)
                {
                    visit(state, retained, &request);
                }
            }
            let static_ids = state.static_ids.iter().cloned().collect::<Vec<_>>();
            for id in static_ids {
                visit(&state, &mut retained, &id);
            }
            let manifest_ids = state
                .manifest
                .modules
                .iter()
                .map(|row| row.id.clone())
                .collect::<Vec<_>>();
            for id in manifest_ids {
                visit(&state, &mut retained, &id);
            }
            for id in roots {
                visit(&state, &mut retained, &id);
            }
            for id in state.graph_rows.keys().cloned().collect::<Vec<_>>() {
                if retained.contains(&id) {
                    continue;
                }
                state.graph_rows.remove(&id);
                invalidations.push(id);
            }
        }
        for id in invalidations {
            let _ = self.invalidate(&id, None);
        }
    }

    pub fn invalidate(&self, id: &str, rev: Option<&str>) -> Result<(), String> {
        self.drop_package(id, rev, false)
    }

    fn release_replaced(&self, id: &str) {
        let normalized = self.resolve_module_id(id);
        if self
            .state
            .lock()
            .expect("module system poisoned")
            .replaced
            .remove(&normalized)
            .is_some()
        {
            self.publish_modules();
        }
    }

    /// Reset one package's code. With `retain`, materialized records stay
    /// active until release because the old runtime is still running.
    fn drop_package(&self, id: &str, rev: Option<&str>, retain: bool) -> Result<(), String> {
        let normalized = self.resolve_module_id(id);
        {
            let state = self.state.lock().expect("module system poisoned");
            if state.bootstrap_ids.contains(&normalized) {
                return Err(format!(
                    "client-modules: replacing bootstrap module {normalized} requires a page reload"
                ));
            }
            if state.static_ids.contains(&normalized) {
                return Ok(());
            }
        }
        let mut removed = Vec::new();
        let mut replaced_had_entries = false;
        {
            let mut state = self.state.lock().expect("module system poisoned");
            state.import_errors.remove(&normalized);
            *state.generations.entry(normalized.clone()).or_insert(0) += 1;
            if let Some(row) = state.graph_rows.get(&normalized).cloned() {
                let revision = rev.map(str::to_owned).unwrap_or_else(|| row.rev.clone());
                let url = at_revision(&row.url, &revision)?;
                state
                    .reload_targets
                    .insert(normalized.clone(), (url, revision));
            } else {
                state.reload_targets.remove(&normalized);
            }
            let prefix = format!("{normalized}/client.");
            let factory_keys = state
                .factories
                .keys()
                .filter(|key| key.as_str() == normalized.as_str() || key.starts_with(&prefix))
                .cloned()
                .collect::<Vec<_>>();
            for key in factory_keys {
                state.factories.remove(&key);
            }
            let cache_keys = state
                .load_cache
                .keys()
                .filter(|key| key.as_str() == normalized.as_str() || key.starts_with(&prefix))
                .cloned()
                .collect::<Vec<_>>();
            for key in cache_keys {
                if let Some(record) = state.load_cache.remove(&key) {
                    removed.push(record);
                }
            }
            if retain {
                if !removed.is_empty() {
                    state
                        .replaced
                        .entry(normalized.clone())
                        .or_default()
                        .extend(removed);
                }
                return Ok(());
            }
            replaced_had_entries = state.replaced.remove(&normalized).is_some();
        }
        if replaced_had_entries || !removed.is_empty() {
            self.publish_modules();
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ArrivalAttempt {
    Registered,
    TransportFailed,
    NotRegistered,
}

fn record_edge(edges: &Arc<Mutex<BTreeSet<String>>>, spec: &str, on_edges_changed: impl FnOnce()) {
    let inserted = {
        let mut edges = edges.lock().expect("module edges poisoned");
        if edges.contains(spec) {
            false
        } else {
            edges.insert(spec.to_owned());
            true
        }
    };
    if inserted && !spec.starts_with("./") {
        on_edges_changed();
    }
}

fn arrive_graph_row(
    system: Arc<ClientModuleSystem>,
    row: BootModuleRow,
    open: Vec<String>,
    visited: Arc<Mutex<BTreeSet<String>>>,
) -> BoxFuture<'static, Result<(), String>> {
    Box::pin(async move {
        if let Some(cycle_start) = open.iter().position(|id| id == &row.id) {
            let mut cycle = open[cycle_start..].to_vec();
            cycle.push(row.id.clone());
            return Err(format!(
                "client-modules: module arrival cycle {} (the host must reject this graph before serving it)",
                cycle.join(" -> ")
            ));
        }
        if !visited
            .lock()
            .expect("module arrival visited poisoned")
            .insert(row.id.clone())
        {
            return Ok(());
        }
        let mut next = open.clone();
        next.push(row.id.clone());
        for request in row.external.clone() {
            let id = system.resolve_module_id(&request);
            let (cached, registered_non_graph, dependency) = {
                let state = system.state.lock().expect("module system poisoned");
                (
                    state.load_cache.contains_key(&id),
                    state.factories.contains_key(&id) && !state.graph_rows.contains_key(&id),
                    state.graph_rows.get(&id).cloned(),
                )
            };
            if cached || registered_non_graph {
                continue;
            }
            if let Some(dependency) = dependency {
                arrive_dependency(
                    Arc::clone(&system),
                    row.id.clone(),
                    dependency,
                    next.clone(),
                    Arc::clone(&visited),
                )
                .await?;
            }
        }
        for package_name in row.inject.clone() {
            let dependency = system
                .state
                .lock()
                .expect("module system poisoned")
                .graph_rows
                .get(&package_name)
                .cloned();
            if let Some(dependency) = dependency {
                arrive_dependency(
                    Arc::clone(&system),
                    row.id.clone(),
                    dependency,
                    Vec::new(),
                    Arc::clone(&visited),
                )
                .await?;
            }
        }
        system.arrive(row).await
    })
}

fn arrive_dependency(
    system: Arc<ClientModuleSystem>,
    consumer_id: String,
    dependency: BootModuleRow,
    open: Vec<String>,
    visited: Arc<Mutex<BTreeSet<String>>>,
) -> BoxFuture<'static, Result<(), String>> {
    Box::pin(async move {
        let dependency_id = dependency.id.clone();
        match arrive_graph_row(system, dependency, open, visited).await {
            Ok(()) => Ok(()),
            Err(error) => Err(format!(
                "client-modules: \"{consumer_id}\" not loaded because dependency \"{dependency_id}\" failed: {error}"
            )),
        }
    })
}
