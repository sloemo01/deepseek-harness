//! Entry resolution and service-driven activation on the canonical Rust Cordis runtime.

use dsh_cordis::{
    Context, Plugin, Runtime,
    js_bridge::{EvalScope, JsBridge, JsBridgePlugin, JsBridgeProvider, JsPluginSpec},
};
use dsh_prelude::{
    anyhow::{Result, anyhow, bail, ensure},
    async_trait,
    serde_json::{Value, json},
};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, OnceLock, RwLock},
};

pub trait NativeFactory: Send + Sync {
    fn required_services(&self) -> &[String];
    /// Declarative containers can defer interpolation to their child activations.
    fn defers_config_interpolation(&self) -> bool {
        false
    }
    fn create(&self, config: Value) -> Result<Arc<dyn Plugin>>;
}

/// Authorization and resolution of an explicitly supported legacy JS specifier.
/// The resolver supplies a package-specific base when needed.
pub trait LegacyResolver: Send + Sync {
    fn resolve(&self, id: &str, name: &str) -> Result<Option<LegacyModule>>;
}

#[derive(Debug, Clone)]
pub struct LegacyModule {
    pub specifier: String,
    pub base_url: Option<String>,
}

#[derive(Clone, Default)]
pub struct Registry {
    native: HashMap<String, Arc<dyn NativeFactory>>,
    legacy: Option<Arc<dyn LegacyResolver>>,
}

impl Registry {
    pub fn register(
        &mut self,
        name: impl Into<String>,
        factory: Arc<dyn NativeFactory>,
    ) -> Result<()> {
        let name = name.into();
        use std::collections::hash_map::Entry;
        match self.native.entry(name) {
            Entry::Vacant(slot) => {
                slot.insert(factory);
                Ok(())
            }
            Entry::Occupied(slot) => bail!("native plugin {} is already registered", slot.key()),
        }
    }

    pub fn set_legacy_resolver(&mut self, resolver: Arc<dyn LegacyResolver>) {
        self.legacy = Some(resolver);
    }

    /// Provide a shipped factory while retaining a factory explicitly installed by the launcher.
    pub fn register_default(&mut self, name: impl Into<String>, factory: Arc<dyn NativeFactory>) {
        self.native.entry(name.into()).or_insert(factory);
    }

    pub fn has_native(&self, name: &str) -> bool {
        self.native.contains_key(name)
    }

    /// Number of registered native factories. This is inventory metadata only;
    /// factories themselves remain owned by this registry.
    pub fn native_factory_count(&self) -> usize {
        self.native.len()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Diagnostic {
    pub id: String,
    pub name: String,
    pub message: String,
}

#[derive(Debug)]
pub struct StartupError(pub Vec<Diagnostic>);

impl std::fmt::Display for StartupError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "required profile entries failed")?;
        for issue in &self.0 {
            write!(out, " [{}: {}]", issue.id, issue.message)?;
        }
        Ok(())
    }
}

impl std::error::Error for StartupError {}

#[derive(Debug, Clone, Eq, PartialEq)]
pub enum ActivationKind {
    Native,
    Group,
    Legacy { specifier: String },
}

/// One successfully mounted composition row. The vec is bounded by the
/// composed profile entry count and is disposed with `Booted`.
#[derive(Debug, Clone, Eq, PartialEq)]
pub struct ActivationRecord {
    pub id: String,
    pub name: String,
    pub kind: ActivationKind,
}

pub struct Booted {
    pub runtime: Runtime,
    pub active: Vec<String>,
    pub activations: Vec<ActivationRecord>,
    pub warnings: Vec<Diagnostic>,
}

/// Serializable activation snapshot for one composed loader row.
///
/// This is the native service surface behind the oracle's `loader` key. The
/// loader owns this state directly, so `fiberLive` changes with activation
/// rather than being a static copy of the profile composition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoaderEntrySnapshot {
    /// Qualified loader id; nested rows use the oracle `parent:child` form.
    pub id: String,
    /// Tree-local id addressed by profile patches.
    pub patch_id: String,
    pub name: String,
    pub is_tree: bool,
    pub fiber_live: bool,
    pub disabled: bool,
}

/// Live loader service published under the oracle `loader` key.
///
/// Cloning is cheap and shares the same bounded entry table. The table is
/// replaced wholesale when activation starts and individual rows are updated
/// as their fibers mount or are disabled.
#[derive(Clone, Default)]
pub struct LoaderService {
    entries: Arc<RwLock<Vec<LoaderEntrySnapshot>>>,
}

impl LoaderService {
    fn install(entries: Vec<LoaderEntrySnapshot>) -> Self {
        Self {
            entries: Arc::new(RwLock::new(entries)),
        }
    }

    pub fn entries(&self) -> Vec<LoaderEntrySnapshot> {
        self.entries
            .read()
            .expect("loader entries poisoned")
            .clone()
    }

    fn update(&self, id: &str, update: impl FnOnce(&mut LoaderEntrySnapshot)) {
        if let Some(entry) = self
            .entries
            .write()
            .expect("loader entries poisoned")
            .iter_mut()
            .find(|entry| entry.patch_id == id)
        {
            update(entry);
        }
    }

    pub fn mark_fiber_live(&self, id: &str) {
        self.update(id, |entry| entry.fiber_live = true);
    }

    pub fn mark_disabled(&self, id: &str) {
        self.update(id, |entry| entry.disabled = true);
    }
}

struct LoaderServiceProvider {
    service: LoaderService,
}

#[async_trait]
impl Plugin for LoaderServiceProvider {
    fn name(&self) -> &'static str {
        "loader"
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        ctx.provide("loader", Arc::new(self.service.clone()))?;
        Ok(())
    }
}

fn flatten_loader_entries(rows: &[Row]) -> Vec<LoaderEntrySnapshot> {
    fn visit(row: &Row, parent: Option<&str>, entries: &mut Vec<LoaderEntrySnapshot>) {
        let id = parent.map_or_else(|| row.id.clone(), |parent| format!("{parent}:{}", row.id));
        entries.push(LoaderEntrySnapshot {
            id: id.clone(),
            patch_id: row.id.clone(),
            name: row.name.clone(),
            is_tree: row.children.is_some(),
            fiber_live: false,
            disabled: false,
        });
        if let Some(children) = &row.children {
            for child in children {
                visit(child, Some(&id), entries);
            }
        }
    }
    let mut entries = Vec::new();
    for row in rows {
        visit(row, None, &mut entries);
    }
    entries
}

struct ScopeReader(OnceLock<Context>);

#[async_trait]
impl Plugin for ScopeReader {
    fn name(&self) -> &'static str {
        "cordis-loader-scope"
    }

    async fn apply(&self, ctx: &Context) -> Result<()> {
        self.0
            .set(ctx.clone())
            .map_err(|_| anyhow!("loader scope already mounted"))
    }
}

#[derive(Debug)]
struct Row {
    id: String,
    name: String,
    disabled: Option<Value>,
    config: Value,
    inject: Vec<String>,
    children: Option<Vec<Row>>,
}

impl Row {
    fn parse(value: Value) -> Result<Self> {
        let issues = dsh_cordis::js_bridge::validate_entry_options(&value, false);
        if let Some(issue) = issues.first() {
            bail!(
                "invalid loader entry {:?} {}: {}",
                value["id"],
                issue.path.join("."),
                issue.message
            );
        }
        let id = value["id"]
            .as_str()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| anyhow!("loader entry requires id after composition"))?
            .to_owned();
        let name = value["name"].as_str().expect("validated name").to_owned();
        let inject = match &value["inject"] {
            Value::Array(names) => names
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
            Value::Object(names) => names
                .iter()
                .filter(|(_, declaration)| {
                    declaration.as_bool() == Some(true) || declaration["required"] == true
                })
                .map(|(name, _)| name.to_owned())
                .collect(),
            _ => Vec::new(),
        };
        let children = if value["group"] == true {
            let rows = value["config"].as_array().expect("validated group config");
            Some(
                rows.iter()
                    .cloned()
                    .map(Self::parse)
                    .collect::<Result<_>>()?,
            )
        } else {
            None
        };
        Ok(Self {
            id,
            name,
            disabled: value.get("disabled").cloned(),
            config: value.get("config").cloned().unwrap_or_else(|| json!({})),
            inject,
            children,
        })
    }

    fn diagnostic(&self, message: impl Into<String>) -> Diagnostic {
        Diagnostic {
            id: self.id.clone(),
            name: self.name.clone(),
            message: message.into(),
        }
    }

    fn validate_ids(&self, ids: &mut HashSet<String>) -> Result<()> {
        ensure!(
            ids.insert(self.id.clone()),
            "duplicate loader entry id {:?}",
            self.id
        );
        if let Some(children) = &self.children {
            for child in children {
                child.validate_ids(ids)?;
            }
        }
        Ok(())
    }
}

enum Resolved {
    Native(Arc<dyn NativeFactory>),
    Legacy(LegacyModule, Vec<String>),
    Group,
}

impl Resolved {
    fn services(&self) -> &[String] {
        match self {
            Self::Native(factory) => factory.required_services(),
            Self::Legacy(_, inject) => inject,
            Self::Group => &[],
        }
    }
}

struct Pending {
    row: Row,
    resolved: Option<Resolved>,
}

impl From<Row> for Pending {
    fn from(row: Row) -> Self {
        Self {
            row,
            resolved: None,
        }
    }
}

async fn resolve(row: &Row, registry: &Registry, bridge: &dyn JsBridge) -> Result<Resolved> {
    if row.children.is_some() {
        return Ok(Resolved::Group);
    }
    if let Some(factory) = registry.native.get(&row.name) {
        return Ok(Resolved::Native(factory.clone()));
    }
    let module = match &registry.legacy {
        Some(resolver) => resolver.resolve(&row.id, &row.name)?,
        None => None,
    }
    .ok_or_else(|| anyhow!("no native or admitted legacy plugin for {:?}", row.name))?;
    let metadata = bridge
        .inspect_plugin(&module.specifier, module.base_url.as_deref())
        .await?;
    Ok(Resolved::Legacy(module, metadata.declared_inject))
}

/// Mount providers before waiting consumers. Required failures unwind the runtime.
/// Optional failures are returned as diagnostics once no further activation can progress.
pub async fn activate(
    entries: Vec<Value>,
    registry: &Registry,
    bridge: Arc<dyn JsBridge>,
    base_scope: EvalScope,
    required_ids: &[String],
) -> Result<Booted> {
    activate_with(entries, registry, bridge, base_scope, required_ids, &[]).await
}

/// Mount application-owned providers before resolving any profile entry.
pub async fn activate_with(
    entries: Vec<Value>,
    registry: &Registry,
    bridge: Arc<dyn JsBridge>,
    base_scope: EvalScope,
    required_ids: &[String],
    providers: &[&dyn Plugin],
) -> Result<Booted> {
    let rows: Vec<Row> = entries.into_iter().map(Row::parse).collect::<Result<_>>()?;
    let mut ids = HashSet::new();
    for row in &rows {
        row.validate_ids(&mut ids)?;
    }
    let row_ids = ids.clone();
    let mut runtime = Runtime::new();
    let provider = JsBridgeProvider::new(bridge.clone());
    let reader = ScopeReader(OnceLock::new());
    runtime.mount(&reader).await?;
    let loader_service = LoaderService::install(flatten_loader_entries(&rows));
    let loader_provider = LoaderServiceProvider {
        service: loader_service.clone(),
    };
    if let Err(error) = runtime.mount(&loader_provider).await {
        runtime.shutdown().await;
        return Err(error);
    }
    if let Err(error) = runtime.mount(&provider).await {
        runtime.shutdown().await;
        return Err(error);
    }
    for provider in providers {
        if let Err(error) = runtime.mount(*provider).await {
            runtime.shutdown().await;
            return Err(error);
        }
    }
    let context = reader.0.get().expect("mounted loader scope");
    let facade = provider.facade();
    let mut pending: Vec<Pending> = rows.into_iter().map(Into::into).collect();
    let mut active = Vec::new();
    let mut activations = Vec::new();
    let mut disabled_ids = HashSet::new();
    let mut warnings = Vec::new();
    loop {
        let mut progress = false;
        let mut waiting = Vec::new();
        for Pending { mut row, resolved } in pending {
            let mut scope = base_scope.clone();
            scope.merge_context(context);
            match facade.resolve_disabled(row.disabled.as_ref(), &scope).await {
                Ok(true) => {
                    loader_service.mark_disabled(&row.id);
                    disabled_ids.insert(row.id.clone());
                    continue;
                }
                Ok(false) => {}
                Err(error) => {
                    warnings.push(row.diagnostic(error.to_string()));
                    continue;
                }
            }
            let resolved = match resolved {
                Some(resolved) => resolved,
                None => match resolve(&row, registry, bridge.as_ref()).await {
                    Ok(resolved) => resolved,
                    Err(error) => {
                        warnings.push(row.diagnostic(format!("{error:#}")));
                        continue;
                    }
                },
            };
            if row
                .inject
                .iter()
                .chain(resolved.services())
                .any(|service| !runtime.has(service))
            {
                waiting.push(Pending {
                    row,
                    resolved: Some(resolved),
                });
                continue;
            }
            let (result, kind) = match resolved {
                Resolved::Group => {
                    waiting.extend(
                        row.children
                            .take()
                            .expect("group row")
                            .into_iter()
                            .map(Pending::from),
                    );
                    (Ok(()), ActivationKind::Group)
                }
                Resolved::Native(factory) => {
                    let config = if factory.defers_config_interpolation() {
                        Ok(row.config.clone())
                    } else {
                        facade.interpolate_value(&row.config, &scope).await
                    };
                    let result = match config
                        .map_err(Into::into)
                        .and_then(|config| factory.create(config))
                    {
                        Ok(plugin) => runtime.mount(plugin.as_ref()).await,
                        Err(error) => Err(error.into()),
                    };
                    (result, ActivationKind::Native)
                }
                Resolved::Legacy(module, _) => {
                    let specifier = module.specifier.clone();
                    let mut spec = JsPluginSpec::new(&row.id, module.specifier)
                        .with_config(row.config.clone())
                        .with_inject(row.inject.clone());
                    spec.base_url = module.base_url;
                    (
                        runtime
                            .mount(&JsBridgePlugin::new(spec).with_scope(scope))
                            .await,
                        ActivationKind::Legacy { specifier },
                    )
                }
            };
            match result {
                Ok(()) => {
                    progress = true;
                    loader_service.mark_fiber_live(&row.id);
                    activations.push(ActivationRecord {
                        id: row.id.clone(),
                        name: row.name.clone(),
                        kind,
                    });
                    active.push(row.id);
                }
                Err(error) => warnings.push(row.diagnostic(format!("{error:#}"))),
            }
        }
        if !progress {
            for item in waiting {
                let Row { inject, .. } = &item.row;
                let resolved = item.resolved.expect("waiting entry resolved");
                let missing: Vec<_> = inject
                    .iter()
                    .chain(resolved.services())
                    .filter(|key| !runtime.has(key))
                    .map(String::as_str)
                    .collect();
                warnings.push(
                    item.row
                        .diagnostic(format!("missing required services: {}", missing.join(", "))),
                );
            }
            break;
        }
        pending = waiting;
    }

    let failed = required_ids
        .iter()
        .filter(|id| row_ids.contains(*id) && !disabled_ids.contains(*id) && !active.contains(id))
        .map(|id| {
            warnings
                .iter()
                .find(|warning| &warning.id == id)
                .cloned()
                .unwrap_or_else(|| Diagnostic {
                    id: id.clone(),
                    name: String::new(),
                    message: "required entry did not activate".into(),
                })
        })
        .collect::<Vec<_>>();
    if !failed.is_empty() {
        runtime.shutdown().await;
        return Err(StartupError(failed).into());
    }
    Ok(Booted {
        runtime,
        active,
        activations,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_cordis::js_bridge::DisabledJsBridge;
    use dsh_prelude::tokio::{self};

    struct Provider;

    #[async_trait]
    impl Plugin for Provider {
        fn name(&self) -> &'static str {
            "provider"
        }
        async fn apply(&self, ctx: &Context) -> Result<()> {
            ctx.provide("data", Arc::new(21_u32))?;
            Ok(())
        }
    }

    struct Factory;

    impl NativeFactory for Factory {
        fn required_services(&self) -> &[String] {
            &[]
        }
        fn create(&self, _: Value) -> Result<Arc<dyn Plugin>> {
            Ok(Arc::new(Provider))
        }
    }

    #[tokio::test]
    async fn absent_required_entries_are_ignored() {
        let boot = activate(
            vec![],
            &Registry::default(),
            Arc::new(DisabledJsBridge::default()),
            EvalScope::default(),
            &["agent-loop".into()],
        )
        .await
        .unwrap();
        assert!(boot.active.is_empty());
    }

    #[tokio::test]
    async fn disabled_required_entries_are_ignored_without_resolution() {
        let boot = activate(
            vec![json!({"id":"agent-loop", "name":"absent", "disabled":true})],
            &Registry::default(),
            Arc::new(DisabledJsBridge::default()),
            EvalScope::default(),
            &["agent-loop".into()],
        )
        .await
        .unwrap();
        assert!(boot.active.is_empty());
    }

    #[tokio::test]
    async fn an_earlier_entry_waits_for_a_group_provider() {
        let mut registry = Registry::default();
        registry.register("provide", Arc::new(Factory)).unwrap();
        let rows = vec![
            json!({"id":"use", "name":"group", "group":true, "config":[], "inject":["data"]}),
            json!({"id":"provide", "name":"provide"}),
            json!({"id":"optional", "name":"absent"}),
        ];
        let boot = activate(
            rows,
            &registry,
            Arc::new(DisabledJsBridge::default()),
            EvalScope::default(),
            &["use".into()],
        )
        .await
        .unwrap();
        assert_eq!(boot.active, ["provide", "use"]);
        assert_eq!(boot.activations[0].kind, ActivationKind::Native);
        assert_eq!(boot.activations[1].kind, ActivationKind::Group);
        assert_eq!(boot.warnings[0].id, "optional");
        boot.runtime.shutdown().await;
    }
}
