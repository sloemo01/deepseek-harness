//! Whole-client test assembly over the native Cordis runtime.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use dsh_cordis::{Context, Plugin, Runtime};
use dsh_prelude::async_trait;
use serde_json::Value;

use super::super::access::{allow_all_access_plugin, static_access_plugin};
use super::super::fixtures::{BoxFuture, immediate_stabilizer};
use super::super::remote::TestRemote;
use super::super::sessions::TestSessions;
use super::super::workspaces::TestWorkspaces;
use super::modules::{MODULES_PACKAGE, StaticModuleImporter, load_plugin_modules};
use super::roster::{
    AssemblyPlan, ClientPluginModule, ClientRoster, ClientRosterRow, InjectSpec, assert_plan,
    graph_from_roster,
};

const REMOTES_PACKAGE: &str = "@deepseek-ai/dsh-api-remotes";
const REMOTE_ACCESS_PACKAGE: &str = "@deepseek-ai/dsh-api-remote-access";
const GENERATED_REMOTE_PACKAGES: &[&str] = &[REMOTES_PACKAGE, REMOTE_ACCESS_PACKAGE];

/// Narrow connection-state observation face consumed by readiness waiting.
pub trait ConnectionStateFace: Send + Sync {
    fn state(&self) -> &str;
}

/// Carrier options, mirroring the oracle. `mount` is a logical native mount
/// request rather than a browser element.
#[derive(Clone)]
pub struct TestClientOptions {
    pub mount: bool,
    pub await_connected: bool,
    pub connect_timeout_ms: u64,
    pub access: Option<Arc<dyn Fn(&str) -> bool + Send + Sync + 'static>>,
    pub allow_inactive_entries: bool,
}

impl Default for TestClientOptions {
    fn default() -> Self {
        Self {
            mount: false,
            await_connected: true,
            connect_timeout_ms: 5_000,
            access: None,
            allow_inactive_entries: false,
        }
    }
}

struct Bootstrap {
    remote: Arc<TestRemote>,
    sessions: Arc<TestSessions>,
    workspaces: Arc<TestWorkspaces>,
}

#[async_trait]
impl Plugin for Bootstrap {
    fn name(&self) -> &'static str {
        "client-test-runtime/bootstrap"
    }

    async fn apply(&self, ctx: &Context) -> dsh_prelude::anyhow::Result<()> {
        ctx.provide_dynamic("remote", Arc::clone(&self.remote))?;
        ctx.provide_dynamic("sessions", Arc::clone(&self.sessions))?;
        ctx.provide_dynamic("workspaces", Arc::clone(&self.workspaces))?;
        Ok(())
    }
}

struct ModulePlugin {
    name: String,
    apply: super::roster::ApplyPlugin,
    config: Option<Value>,
}

#[async_trait]
impl Plugin for ModulePlugin {
    fn name(&self) -> &'static str {
        Box::leak(self.name.clone().into_boxed_str())
    }

    async fn apply(&self, ctx: &Context) -> dsh_prelude::anyhow::Result<()> {
        (self.apply)(ctx.clone(), self.config.clone())
            .await
            .map_err(dsh_prelude::anyhow::Error::msg)
    }
}

/// A booted whole client under test.
pub struct TestClient {
    pub runtime: Runtime,
    pub roster: ClientRoster,
    pub modules: HashMap<String, ClientPluginModule>,
    pub remote: Arc<TestRemote>,
    pub sessions: Arc<TestSessions>,
    pub workspaces: Arc<TestWorkspaces>,
    pub mounted: Vec<String>,
    pub container: Option<MountPoint>,
}

impl TestClient {
    /// Load modules, replace generated Remote rows with native test seams,
    /// mount rows in dependency-aware browser phases, and optionally wait for
    /// a connection service's connected state.
    pub async fn start(plan: AssemblyPlan, options: TestClientOptions) -> Result<Self, String> {
        assert_plan(&plan)?;
        for name in GENERATED_REMOTE_PACKAGES {
            if plan.provide.contains_key(*name) {
                return Err(format!(
                    "client-test-runtime: {name} cannot be provided; the tier replaces its generated Remote mount"
                ));
            }
        }
        let generated = GENERATED_REMOTE_PACKAGES
            .iter()
            .copied()
            .filter(|name| plan.roster.rows().iter().any(|row| row.name == *name))
            .collect::<Vec<_>>();
        let roster = if generated.is_empty() {
            plan.roster.clone()
        } else {
            plan.roster.without(&generated)?
        };
        let effective_plan = AssemblyPlan {
            roster: roster.clone(),
            provide: plan.provide.clone(),
        };
        let graph = graph_from_roster(roster.rows());
        let importer = StaticModuleImporter {
            modules: effective_plan.provide.clone(),
        };
        let modules = load_plugin_modules(&effective_plan, &importer).await?;
        let remote = TestRemote::new(None, HashMap::new())?;
        let sessions = Arc::new(TestSessions::new(immediate_stabilizer()));
        let workspaces = Arc::new(TestWorkspaces::new(immediate_stabilizer()));
        let mut runtime = Runtime::new();
        runtime
            .mount(&Bootstrap {
                remote: Arc::clone(&remote),
                sessions: Arc::clone(&sessions),
                workspaces: Arc::clone(&workspaces),
            })
            .await
            .map_err(|error| error.to_string())?;
        if generated.contains(&REMOTE_ACCESS_PACKAGE) {
            if let Some(access) = options.access.clone() {
                runtime
                    .mount(&static_access_plugin(move |action| access(action)))
                    .await
                    .map_err(|error| error.to_string())?;
            } else {
                runtime
                    .mount(&allow_all_access_plugin())
                    .await
                    .map_err(|error| error.to_string())?;
            }
        }

        let order = activation_order(roster.rows(), &modules)?;
        let mut mounted = Vec::new();
        for name in order {
            if name == MODULES_PACKAGE {
                mounted.push(name);
                continue;
            }
            let Some(module) = modules.get(&name) else {
                continue;
            };
            validate_module_inject(&runtime, &name, module)?;
            if let Some(apply) = &module.apply {
                let plugin = ModulePlugin {
                    name: name.clone(),
                    apply: Arc::clone(apply),
                    config: module.config.clone(),
                };
                runtime.mount(&plugin).await.map_err(|error| {
                    format!("client-test-runtime: failed to mount {name}: {error}")
                })?;
            }
            mounted.push(name);
        }
        drop(graph);

        let container = options.mount.then_some(MountPoint::OwnedLogical);
        if options.await_connected {
            await_connected(&runtime, options.connect_timeout_ms).await?;
        }

        Ok(Self {
            runtime,
            roster,
            modules,
            remote,
            sessions,
            workspaces,
            mounted,
            container,
        })
    }

    /// Backward-compatible convenience using default oracle options.
    pub async fn create(plan: AssemblyPlan) -> Result<Self, String> {
        Self::start(plan, TestClientOptions::default()).await
    }

    /// Flush pending microtasks. Native stabilizers execute synchronously, so
    /// yielding once preserves async ordering without inventing a browser act API.
    pub async fn flush(&self) {
        tokio::task::yield_now().await;
    }

    /// Native selective reload seam. The isolated Cordis runtime currently owns
    /// fibers only as a whole, so this fails loudly rather than pretending a
    /// per-entry loader exists.
    pub async fn reload(&self, name: &str) -> Result<(), String> {
        if !self.mounted.iter().any(|mounted| mounted == name) {
            return Err(format!(
                "client-test-runtime: no Loader entry named {name}; entries: {}",
                self.mounted.join(", ")
            ));
        }
        Err(
            "client-test-runtime: selective Loader reload requires the client-modules integration hook"
                .into(),
        )
    }

    /// Native selective unload seam; fails loudly for the same ownership reason.
    pub async fn unload(&self, name: &str) -> Result<(), String> {
        if !self.mounted.iter().any(|mounted| mounted == name) {
            return Err(format!(
                "client-test-runtime: no Loader entry named {name}; entries: {}",
                self.mounted.join(", ")
            ));
        }
        Err(
            "client-test-runtime: selective Loader unload requires the client-modules integration hook"
                .into(),
        )
    }

    /// Shut down all activations newest-first through Cordis.
    pub async fn dispose(self) {
        self.runtime.shutdown().await;
    }
}

fn activation_order(
    rows: &[ClientRosterRow],
    modules: &HashMap<String, ClientPluginModule>,
) -> Result<Vec<String>, String> {
    let row_names = rows
        .iter()
        .map(|row| row.name.clone())
        .collect::<HashSet<_>>();
    let mut sorted = Vec::new();
    for phase in [true, false] {
        let mut pending = rows
            .iter()
            .filter(|row| row.immediately == phase)
            .map(|row| row.name.clone())
            .collect::<Vec<_>>();
        let mut visiting = HashSet::new();
        while let Some(name) = pending.first().cloned() {
            visit_activation(
                &name,
                rows,
                modules,
                &row_names,
                &mut pending,
                &mut visiting,
                &mut sorted,
            )?;
        }
    }
    Ok(sorted)
}

fn package_dependency(inject: &str) -> Option<&str> {
    match inject {
        "profile" => Some("@deepseek-ai/dsh-api-profile"),
        "models" => Some("@deepseek-ai/dsh-client-models"),
        _ if !inject.contains('.') => Some(inject),
        _ => None,
    }
}

fn visit_activation(
    name: &str,
    rows: &[ClientRosterRow],
    modules: &HashMap<String, ClientPluginModule>,
    row_names: &HashSet<String>,
    pending: &mut Vec<String>,
    visiting: &mut HashSet<String>,
    sorted: &mut Vec<String>,
) -> Result<(), String> {
    if sorted.contains(&name.to_string()) {
        pending.retain(|pending_name| pending_name != name);
        return Ok(());
    }
    if !visiting.insert(name.to_string()) {
        return Err(format!(
            "client-test-runtime: circular client plugin dependency involving {name}"
        ));
    }
    let module_inject = modules
        .get(name)
        .map(|module| module.inject.names())
        .unwrap_or_default();
    for dependency in module_inject
        .iter()
        .filter_map(|inject| package_dependency(inject))
    {
        if row_names.contains(dependency) && dependency != name {
            visit_activation(
                dependency, rows, modules, row_names, pending, visiting, sorted,
            )?;
        }
    }
    visiting.remove(name);
    if !sorted.contains(&name.to_string()) {
        sorted.push(name.to_string());
    }
    pending.retain(|pending_name| pending_name != name);
    let _ = rows;
    Ok(())
}

fn validate_module_inject(
    runtime: &Runtime,
    name: &str,
    module: &ClientPluginModule,
) -> Result<(), String> {
    for service in module.inject.names() {
        if !runtime.has(&service) {
            return Err(format!(
                "client-test-runtime: {name} injects {service}, which no active client plugin provides"
            ));
        }
    }
    Ok(())
}

/// Convenience factory mirroring the TypeScript export.
pub async fn create_test_client(
    plan: AssemblyPlan,
    options: TestClientOptions,
) -> Result<TestClient, String> {
    TestClient::start(plan, options).await
}

/// Helper for tests that need a roster without importing the bundle machinery.
pub fn roster_of(rows: Vec<ClientRosterRow>) -> Result<ClientRoster, String> {
    ClientRoster::of(rows)
}

/// Box future alias for asynchronous plugin bodies supplied by integration lanes.
pub type PluginApplyFuture = BoxFuture<'static, Result<(), String>>;

impl From<Vec<String>> for InjectSpec {
    fn from(names: Vec<String>) -> Self {
        Self::List(names)
    }
}

/// The Error-equivalent message a thrown value stands for in native diagnostics.
pub fn message_of(error: &(dyn std::error::Error + 'static)) -> String {
    error.to_string()
}

/// Native equivalent of the oracle's mount-point resolution. Since no DOM is
/// embedded, `true` creates only an owned logical mount marker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MountPoint {
    None,
    OwnedLogical,
    External,
}

pub fn resolve_mount_point(mount: Option<bool>) -> MountPoint {
    match mount {
        None | Some(false) => MountPoint::None,
        Some(true) => MountPoint::OwnedLogical,
    }
}

/// Run one asynchronous mutation through the deterministic flush boundary.
pub async fn settle<F>(mutation: impl FnOnce() -> F) -> F::Output
where
    F: std::future::Future,
{
    mutation().await
}

async fn await_connected(runtime: &Runtime, timeout_ms: u64) -> Result<(), String> {
    let Some(connection) = runtime.get_str::<Arc<dyn ConnectionStateFace>>("connection") else {
        return Err("client-test-runtime: the roster provides no `connection` service".into());
    };
    if connection.state() == "connected" {
        return Ok(());
    }
    // The native seam is synchronous. Production connection integration owns
    // observable waiting; without that hook the exact externally visible result
    // is a readiness failure carrying the current state and timeout budget.
    Err(format!(
        "client-test-runtime: connection state is {} after {timeout_ms}ms; unmatched: []; streams: []",
        connection.state()
    ))
}
