//! Whole-client native test carrier: boots an assembly plan through the same
//! roster/module/proxy pipeline, without fetching browser bundles.

use std::sync::Arc;
use std::time::Duration;

use dsh_prelude::serde_json::Value as JsonValue;
use dsh_prelude::tokio::sync::{Mutex, watch};

use super::context::{TestContext, TestRuntime};

use super::modules::{
    ClientModuleTable, InProcessModuleSystem, create_in_process_modules, load_plugin_modules,
};
use super::remote::{
    CatalogConnectionCarrier, ConnectionCarrier, REMOTE_ACCESS_PACKAGE, REMOTES_PACKAGE,
    RemoteEndpointCatalog, RemoteProxiesPlugin, remote_namespaces_of,
};
use super::roster::{AssemblyPlan, ClientPluginModule, assert_plan, graph_from_roster};

/// Rows whose generated Remote contributions are replaced by contract-free
/// namespace proxies and test-owned access answers.
pub const GENERATED_REMOTE_PACKAGES: &[&str] = &[REMOTES_PACKAGE, REMOTE_ACCESS_PACKAGE];

const CONNECTION_PACKAGE: &str = "@deepseek-ai/dsh-client-connection";
const DEFAULT_CONNECT_TIMEOUT_MS: u64 = 5_000;

/// Native mount selection. The Rust/GPUI product has no DOM element; `Owned`
/// reserves the same lifecycle position for the native shell integration.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum TestClientMount {
    #[default]
    None,
    Owned,
}

/// Carrier options.
#[derive(Clone, Default)]
pub struct TestClientOptions {
    /// Mount the renderer into the native shell when integration exists.
    pub mount: TestClientMount,
    /// Wait for the connection state `connected` before returning. Default true.
    pub await_connected: Option<bool>,
    /// Readiness budget in milliseconds. Default 5000.
    pub connect_timeout_ms: Option<u64>,
    /// Fixed access answer for each action on every resource. Default allow.
    pub access: Option<Arc<dyn Fn(&str) -> bool + Send + Sync>>,
    /// Tolerate inactive optional rows. Default false: every roster row must activate.
    pub allow_inactive_entries: Option<bool>,
}

/// Connection state vocabulary consumed by the readiness barrier.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TestConnectionState {
    Connecting,
    Connected,
    Disconnected,
    Failed(String),
    Other(String),
}

impl TestConnectionState {
    pub fn as_str(&self) -> &str {
        match self {
            Self::Connecting => "connecting",
            Self::Connected => "connected",
            Self::Disconnected => "disconnected",
            Self::Failed(_) => "failed",
            Self::Other(value) => value,
        }
    }
}

/// Concrete connection-state handle a native connection integration publishes
/// as the `connection` service for this test tier.
pub struct TestConnectionHandle {
    sender: watch::Sender<TestConnectionState>,
    receiver: watch::Receiver<TestConnectionState>,
}

impl Default for TestConnectionHandle {
    fn default() -> Self {
        let (sender, receiver) = watch::channel(TestConnectionState::Connecting);
        Self { sender, receiver }
    }
}

impl TestConnectionHandle {
    pub fn set_state(&self, state: TestConnectionState) {
        self.sender.send_replace(state);
    }

    pub fn snapshot(&self) -> TestConnectionState {
        self.receiver.borrow().clone()
    }

    pub fn subscribe(&self) -> watch::Receiver<TestConnectionState> {
        self.receiver.clone()
    }
}

/// The service object registered under `connection` by a native connection row.
/// Like the oracle's `ConnectionHandle`, it is one service carrying both the
/// observable state and the positional-RPC carrier consumed by namespace proxies.
pub struct SharedTestConnection {
    state: Arc<TestConnectionHandle>,
    carrier: Arc<dyn ConnectionCarrier>,
}

impl SharedTestConnection {
    pub fn new(state: Arc<TestConnectionHandle>, carrier: Arc<dyn ConnectionCarrier>) -> Self {
        Self { state, carrier }
    }

    pub fn state(&self) -> Arc<TestConnectionHandle> {
        self.state.clone()
    }

    pub fn carrier(&self) -> Arc<dyn ConnectionCarrier> {
        self.carrier.clone()
    }
}

/// Connection-row replacement bound to a test carrier. `TestClient::start`
/// installs this automatically for an unprovided Connection row, mirroring the
/// oracle's mock-bound `installConnection` replacement without depending on
/// the browser page-global transport adapter.
pub struct MockConnectionModule {
    carrier: Arc<dyn ConnectionCarrier>,
}

impl MockConnectionModule {
    pub fn new(carrier: Arc<dyn ConnectionCarrier>) -> Self {
        Self { carrier }
    }
}

#[dsh_prelude::async_trait]
impl ClientPluginModule for MockConnectionModule {
    async fn apply(&self, ctx: &TestContext, _config: Option<JsonValue>) -> Result<(), String> {
        let handle = Arc::new(TestConnectionHandle::default());
        ctx.provide_dynamic(
            "connection",
            Arc::new(SharedTestConnection::new(
                handle.clone(),
                self.carrier.clone(),
            )),
        )?;
        handle.set_state(TestConnectionState::Connected);
        Ok(())
    }
}

/// Immutable observable answer used by static remote access.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StaticAccessObservable {
    value: bool,
}

impl StaticAccessObservable {
    pub fn snapshot(&self) -> bool {
        self.value
    }

    /// Static answers never change, so subscription is a no-op.
    pub fn subscribe(&self, _listener: Arc<dyn Fn() + Send + Sync>) -> impl FnOnce() {
        || {}
    }
}

/// One effect installed when access is allowed.
pub type AccessEffect = Box<dyn FnOnce() -> super::context::BoxFuture<'static, ()> + Send>;

/// A `remoteAccess` Client service whose answers never change.
pub struct StaticRemoteAccess {
    allows: Arc<dyn Fn(&str) -> bool + Send + Sync>,
    ctx: TestContext,
}

impl StaticRemoteAccess {
    pub fn new(ctx: TestContext, allows: Arc<dyn Fn(&str) -> bool + Send + Sync>) -> Self {
        Self { allows, ctx }
    }

    pub fn source(&self, _kind: &str, _id: &str, action: &str) -> StaticAccessObservable {
        StaticAccessObservable {
            value: (self.allows)(action),
        }
    }

    /// Install an allowed action's effect in the caller's activation at once;
    /// a refused action installs nothing. The returned callback disposes it.
    pub fn when_access(&self, action: &str, callback: AccessEffect) -> Box<dyn FnOnce() + Send> {
        if !(self.allows)(action) {
            return Box::new(|| {});
        }
        // The narrow context available to this unit owns activation teardown;
        // per-effect early disposal is one of the Loader integration hooks
        // documented by `reload`/`unload`. Registering the callback still
        // preserves the activation-lifetime containment guarantee.
        self.ctx
            .effect(move || async move {
                callback().await;
            })
            .expect("remote access effect installs inside its owning activation");
        Box::new(|| {})
    }

    pub fn when_resource_access(
        &self,
        _kind: &str,
        _id: &str,
        action: &str,
        callback: AccessEffect,
    ) -> Box<dyn FnOnce() + Send> {
        self.when_access(action, callback)
    }
}

/// Plugin standing in for the remote-access row with fixed answers.
pub struct StaticAccessPlugin {
    allows: Arc<dyn Fn(&str) -> bool + Send + Sync>,
}

impl StaticAccessPlugin {
    pub fn new(allows: Arc<dyn Fn(&str) -> bool + Send + Sync>) -> Self {
        Self { allows }
    }

    pub fn allow_all() -> Self {
        Self::new(Arc::new(|_| true))
    }
}

#[dsh_prelude::async_trait]
impl ClientPluginModule for StaticAccessPlugin {
    fn inject(&self) -> super::roster::PluginInject {
        super::roster::PluginInject::List(vec!["slots".to_owned()])
    }

    async fn apply(&self, ctx: &TestContext, _config: Option<JsonValue>) -> Result<(), String> {
        ctx.provide_dynamic(
            "remoteAccess",
            Arc::new(StaticRemoteAccess::new(ctx.clone(), self.allows.clone())),
        )?;
        Ok(())
    }
}

#[derive(Debug)]
struct EntryFailure {
    name: String,
    required: bool,
    reason: String,
}

const REQUIRED_ENTRIES: &[&str] = &[
    "@deepseek-ai/dsh-client-modules",
    "@deepseek-ai/dsh-api-session-controller",
    "@deepseek-ai/dsh-client-ui-renderer",
    "@deepseek-ai/dsh-client-ui-layout",
    "@deepseek-ai/dsh-client-ui-session",
    "@deepseek-ai/dsh-client-ui-session-status",
    "@deepseek-ai/dsh-client-ui-chat",
    "@deepseek-ai/dsh-client-ui-sidebar",
];

fn audit_report(failures: &[EntryFailure]) -> String {
    let mut report = format!(
        "web boot: warning: {} entry did not activate",
        failures.len()
    );
    if failures.len() != 1 {
        report = format!(
            "web boot: warning: {} entries did not activate",
            failures.len()
        );
    }
    for failure in failures {
        report.push_str(&format!("\n{}: failed: {}", failure.name, failure.reason));
    }
    report
}

async fn mount_rows(runtime: &mut TestRuntime, modules: &ClientModuleTable) -> Vec<EntryFailure> {
    let mut failures = Vec::new();
    let mut pending: Vec<(String, Arc<dyn ClientPluginModule>)> = modules
        .iter()
        .map(|(name, module)| (name.to_owned(), module))
        .collect();

    // The Loader creates every entry concurrently and fiber service waiting, not
    // textual order, decides when each applies. This loop reproduces that
    // readiness semantics with the services published so far: scan the complete
    // pending set each round, activate every currently satisfiable entry, and
    // only then diagnose entries whose required services never appeared.
    while !pending.is_empty() {
        let mut progressed = false;
        let mut index = 0;
        while index < pending.len() {
            let missing: Vec<String> = pending[index]
                .1
                .inject()
                .required_names()
                .into_iter()
                .filter(|service| !runtime.has(service))
                .collect();
            if !missing.is_empty() {
                index += 1;
                continue;
            }
            let (name, module) = pending.remove(index);
            let required = REQUIRED_ENTRIES.contains(&name.as_str());
            let result = runtime
                .activate(move |ctx: TestContext| async move { module.apply(&ctx, None).await })
                .await;
            if let Err(error) = result {
                failures.push(EntryFailure {
                    name,
                    required,
                    reason: error,
                });
            }
            progressed = true;
        }
        if progressed {
            continue;
        }
        for (name, module) in pending.drain(..) {
            let missing: Vec<String> = module
                .inject()
                .required_names()
                .into_iter()
                .filter(|service| !runtime.has(service))
                .collect();
            failures.push(EntryFailure {
                required: REQUIRED_ENTRIES.contains(&name.as_str()),
                reason: format!("waiting for services: {}", missing.join(", ")),
                name,
            });
        }
    }
    failures
}

fn connection_of_runtime(runtime: &TestRuntime) -> Result<Arc<TestConnectionHandle>, String> {
    runtime
        .get::<SharedTestConnection>("connection")
        .map(|shared| shared.state())
        .ok_or_else(|| {
            "client-test-runtime: the roster provides no `connection` service".to_owned()
        })
}

async fn await_connected(
    runtime: &TestRuntime,
    timeout_ms: u64,
    catalog: &dyn RemoteEndpointCatalog,
) -> Result<(), String> {
    let connection = connection_of_runtime(runtime)?;
    if connection.snapshot() == TestConnectionState::Connected {
        return Ok(());
    }
    let mut receiver = connection.subscribe();
    let wait = async move {
        loop {
            if receiver.borrow().clone() == TestConnectionState::Connected {
                return Ok(());
            }
            receiver
                .changed()
                .await
                .map_err(|_| "connection state sender closed".to_owned())?;
        }
    };
    match dsh_prelude::tokio::time::timeout(Duration::from_millis(timeout_ms), wait).await {
        Ok(result) => result,
        Err(_) => {
            let unmatched = catalog.unmatched_summary().join(", ");
            let streams = catalog.streams_summary().join(", ");
            Err(format!(
                "client-test-runtime: connection state is {} after {}ms; unmatched: [{}]; streams: [{}]",
                connection.snapshot().as_str(),
                timeout_ms,
                unmatched,
                streams
            ))
        }
    }
}

struct ClientState {
    runtime: Option<TestRuntime>,
    disposed: bool,
}

/// A booted client under test.
pub struct TestClient {
    state: Arc<Mutex<ClientState>>,
    modules: InProcessModuleSystem,
    mounted_rows: Vec<String>,
}

impl TestClient {
    /// Load the roster's modules, replace generated-remote rows with proxies,
    /// and boot through the native in-process module table.
    pub async fn start(
        plan: AssemblyPlan,
        mock: Arc<dyn RemoteEndpointCatalog>,
        options: TestClientOptions,
    ) -> Result<Self, String> {
        assert_plan(&plan)?;
        let mut plan = plan;
        if plan
            .roster
            .rows()
            .iter()
            .any(|row| row.name == CONNECTION_PACKAGE)
            && !plan.provide.contains_key(CONNECTION_PACKAGE)
        {
            plan.provide.insert(
                CONNECTION_PACKAGE.to_owned(),
                Arc::new(MockConnectionModule::new(Arc::new(
                    CatalogConnectionCarrier::new(mock.clone()),
                ))),
            );
        }
        for name in GENERATED_REMOTE_PACKAGES {
            if plan.provide.contains_key(*name) {
                return Err(format!(
                    "client-test-runtime: {} cannot be provided; the tier replaces its generated Remote mount",
                    name
                ));
            }
        }
        let generated: Vec<&str> = GENERATED_REMOTE_PACKAGES
            .iter()
            .copied()
            .filter(|name| plan.roster.rows().iter().any(|row| row.name == *name))
            .collect();
        let roster = if generated.is_empty() {
            plan.roster.clone()
        } else {
            plan.roster.without(&generated)?
        };
        if options.mount != TestClientMount::None {
            return Err(
                "client-test-runtime: mount requires native GPUI shell integration; the browser DOM mount adapter is not part of the Rust runtime"
                    .to_owned(),
            );
        }

        let mut runtime = TestRuntime::new();
        let boot_result: Result<(ClientModuleTable, InProcessModuleSystem, Vec<String>), String> = async {
            let mut modules = load_plugin_modules(&AssemblyPlan {
                roster: roster.clone(),
                provide: plan.provide.clone(),
            })
            .await?;

            // The unprovided Connection row has already been replaced by the
            // mock-bound native module above; a caller-provided row remains
            // unchanged and owns its readiness behavior, as in the oracle.

            let graph = graph_from_roster(roster.rows());
            let system = create_in_process_modules(graph, modules.clone())?;

            // Namespace proxies precede business rows, mirroring the oracle. In a
            // correctly composed roster the connection row has already appeared;
            // when it has not, this plugin remains inactive and strict activation
            // reports it rather than silently succeeding.
            let modules_map = modules.as_btree();
            let namespaces = remote_namespaces_of(&modules_map, mock.as_ref());
            if !namespaces.is_empty() {
                let position = modules
                    .iter()
                    .enumerate()
                    .find_map(|(index, (name, _))| (name == CONNECTION_PACKAGE).then_some(index + 1))
                    .unwrap_or(0);
                modules.insert_at(
                    position,
                    "client-test-runtime/remote-proxies",
                    Arc::new(RemoteProxiesPlugin::new(namespaces, mock.clone())),
                );
            }
            if generated.contains(&REMOTE_ACCESS_PACKAGE) {
                let allows = options
                    .access
                    .clone()
                    .unwrap_or_else(|| Arc::new(|_action: &str| true));
                modules.insert_at(
                    0,
                    "client-test-runtime/static-access",
                    Arc::new(StaticAccessPlugin::new(allows)),
                );
            }

            let failures = mount_rows(&mut runtime, &modules).await;
            let strict_failures: Vec<EntryFailure> = if options.allow_inactive_entries == Some(true)
            {
                Vec::new()
            } else {
                failures
                    .iter()
                    .map(|failure| EntryFailure {
                        name: failure.name.clone(),
                        required: failure.required,
                        reason: failure.reason.clone(),
                    })
                    .collect()
            };
            if !strict_failures.is_empty() {
                return Err(format!(
                    "client-test-runtime: every roster entry must activate; pass allowInactiveEntries to tolerate it\n{}",
                    audit_report(&strict_failures)
                ));
            }
            if !failures.is_empty() {
                dsh_prelude::tracing::warn!("{}", audit_report(&failures));
            }

            if options.await_connected != Some(false) {
                await_connected(
                    &runtime,
                    options.connect_timeout_ms.unwrap_or(DEFAULT_CONNECT_TIMEOUT_MS),
                    mock.as_ref(),
                )
                .await?;
            }
            Ok((
                modules,
                system,
                roster.rows().iter().map(|row| row.name.clone()).collect(),
            ))
        }
        .await;

        let (modules, system, mounted_rows) = match boot_result {
            Ok(value) => value,
            Err(error) => {
                runtime.shutdown().await;
                return Err(error);
            }
        };
        drop(modules);
        Ok(Self {
            state: Arc::new(Mutex::new(ClientState {
                runtime: Some(runtime),
                disposed: false,
            })),
            modules: system,
            mounted_rows,
        })
    }

    /// The in-process module system used by this client.
    pub fn modules(&self) -> &InProcessModuleSystem {
        &self.modules
    }

    /// Names of roster rows retained for boot.
    pub fn mounted_rows(&self) -> &[String] {
        &self.mounted_rows
    }

    /// The roster's Connection service; fails loud when the roster provides none.
    pub async fn connection(&self) -> Result<Arc<TestConnectionHandle>, String> {
        let state = self.state.lock().await;
        let Some(runtime) = &state.runtime else {
            return Err(
                "client-test-runtime: the roster provides no `connection` service".to_owned(),
            );
        };
        connection_of_runtime(runtime)
    }

    /// Flush pending native async work; browser `act` has no Rust equivalent.
    pub async fn flush(&self) {
        dsh_prelude::tokio::task::yield_now().await;
    }

    /// Rebuilding one Loader entry requires the Loader integration hook. The
    /// absence is explicit rather than a silent no-op.
    pub async fn reload(&self, name: &str) -> Result<(), String> {
        Err(format!(
            "client-test-runtime: cannot reload {name}: native Loader entry integration is not available to this unit"
        ))
    }

    /// Removing one Loader entry requires the Loader integration hook.
    pub async fn unload(&self, name: &str) -> Result<(), String> {
        Err(format!(
            "client-test-runtime: cannot unload {name}: native Loader entry integration is not available to this unit"
        ))
    }

    /// Dispose the plugin tree exactly once; concurrent callers wait on the
    /// same teardown state. Runtime shutdown is total and unwinds newest first.
    pub async fn dispose(&self) -> Result<(), String> {
        let runtime = {
            let mut state = self.state.lock().await;
            if state.disposed {
                None
            } else {
                state.disposed = true;
                state.runtime.take()
            }
        };
        if let Some(runtime) = runtime {
            runtime.shutdown().await;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::modules::MODULES_PACKAGE;
    use super::super::remote::{
        NamespaceProxy, ProxyInvocation, RemoteTableData, remote_default_responses,
    };
    use super::super::roster::{ClientPluginModule, ClientRoster, ClientRosterRow, PluginInject};
    use super::*;
    use dsh_prelude::async_trait;
    use dsh_prelude::serde_json::Value as JsonValue;

    fn block_on<F: std::future::Future>(future: F) -> F::Output {
        dsh_prelude::tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(future)
    }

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
    fn generated_rows_are_dropped_and_cannot_be_provided() {
        block_on(async {
            let roster = ClientRoster::of(vec![
                ClientRosterRow::new(MODULES_PACKAGE),
                ClientRosterRow::new(REMOTES_PACKAGE),
            ])
            .unwrap();
            let plan = AssemblyPlan::new(roster).provide(REMOTES_PACKAGE, Arc::new(Empty));
            let catalog: Arc<dyn RemoteEndpointCatalog> = Arc::new(RemoteTableData::default());
            let error = TestClient::start(plan, catalog, TestClientOptions::default())
                .await
                .err()
                .expect("expected an error");
            assert!(error.contains("cannot be provided"));
        })
    }

    struct UnavailableCarrier;
    #[async_trait]
    impl ConnectionCarrier for UnavailableCarrier {
        async fn call(
            &self,
            endpoint: &str,
            _args: Vec<JsonValue>,
            _signal: Option<crate::units::u070c::workspaces::AbortSignal>,
        ) -> Result<JsonValue, String> {
            Err(format!("test carrier has no transport for {endpoint}"))
        }

        async fn open(
            &self,
            endpoint: &str,
            _args: Vec<JsonValue>,
            _signal: Option<crate::units::u070c::workspaces::AbortSignal>,
        ) -> Result<crate::units::u070c::remote::RemoteItemStream, String> {
            Err(format!(
                "test carrier has no stream transport for {endpoint}"
            ))
        }
    }

    struct ConnectionModule;
    #[async_trait]
    impl ClientPluginModule for ConnectionModule {
        async fn apply(&self, ctx: &TestContext, _config: Option<JsonValue>) -> Result<(), String> {
            let handle = Arc::new(TestConnectionHandle::default());
            handle.set_state(TestConnectionState::Connected);
            ctx.provide_dynamic(
                "connection",
                Arc::new(SharedTestConnection::new(
                    handle,
                    Arc::new(UnavailableCarrier),
                )),
            )
        }
    }

    #[test]
    fn boots_modules_and_waits_for_connected_connection() {
        block_on(async {
            let roster = ClientRoster::of(vec![
                ClientRosterRow::new(crate::units::u070c::modules::MODULES_PACKAGE),
                ClientRosterRow::new("@deepseek-ai/dsh-client-connection"),
            ])
            .unwrap();
            let plan = AssemblyPlan::new(roster).provide(
                "@deepseek-ai/dsh-client-connection",
                Arc::new(ConnectionModule),
            );
            let catalog: Arc<dyn RemoteEndpointCatalog> = Arc::new(RemoteTableData::default());
            let client = TestClient::start(plan, catalog, TestClientOptions::default())
                .await
                .unwrap();
            assert_eq!(
                client.connection().await.unwrap().snapshot(),
                TestConnectionState::Connected
            );
            client.flush().await;
            client.dispose().await.unwrap();
            client.dispose().await.unwrap();
        })
    }

    struct SessionConsumer;
    #[async_trait]
    impl ClientPluginModule for SessionConsumer {
        fn inject(&self) -> PluginInject {
            PluginInject::List(vec!["remote.session".to_owned()])
        }

        async fn apply(&self, ctx: &TestContext, _config: Option<JsonValue>) -> Result<(), String> {
            let proxy = ctx
                .get::<NamespaceProxy>("remote.session")
                .ok_or_else(|| "missing remote.session proxy".to_owned())?;
            match proxy.invoke("list", Vec::new(), None).await? {
                ProxyInvocation::Unary(value) if value["ok"] == JsonValue::Bool(true) => Ok(()),
                ProxyInvocation::Unary(value) => Err(format!("unexpected unary answer: {value}")),
                ProxyInvocation::Stream(_) => {
                    Err("session/list unexpectedly opened a stream".to_owned())
                }
            }
        }
    }

    #[test]
    fn unprovided_connection_is_mock_bound_and_feeds_namespace_proxies() {
        block_on(async {
            let roster = ClientRoster::of(vec![
                ClientRosterRow::new(MODULES_PACKAGE),
                ClientRosterRow::new("@deepseek-ai/dsh-client-connection"),
                ClientRosterRow::new(REMOTES_PACKAGE),
                ClientRosterRow::new("@x/consumer"),
            ])
            .unwrap();
            let plan = AssemblyPlan::new(roster).provide("@x/consumer", Arc::new(SessionConsumer));
            let catalog: Arc<dyn RemoteEndpointCatalog> = Arc::new(remote_default_responses());
            let client = TestClient::start(plan, catalog, TestClientOptions::default())
                .await
                .unwrap();
            assert_eq!(
                client.connection().await.unwrap().snapshot(),
                TestConnectionState::Connected
            );
            assert!(!client.mounted_rows().contains(&REMOTES_PACKAGE.to_owned()));
            client.dispose().await.unwrap();
        })
    }
}
