//! Remote default responses and namespace-proxy behavior for whole-client tests.

use std::collections::{BTreeMap, BTreeSet};
use std::pin::Pin;
use std::sync::Arc;

use dsh_prelude::async_trait;
use dsh_prelude::serde_json::{Value as JsonValue, json};

use super::context::TestContext;
use super::roster::{ClientPluginModule, PluginInject};
use super::test_client::SharedTestConnection;
use super::workspaces::AbortSignal;

/// The assembly row the proxies stand in for; generated clients are statically
/// linked in the native product rather than mounted as one replacement row.
pub const REMOTES_PACKAGE: &str = "@deepseek-ai/dsh-api-remotes";
pub const REMOTE_ACCESS_PACKAGE: &str = "@deepseek-ai/dsh-api-remote-access";

const PREFIX: &str = "remote.";
const SELF_MOUNTED_NAMESPACES: &[(&str, &str)] = &[
    ("pluginEvents", "@deepseek-ai/dsh-client-hmr"),
    (
        "remoteConnection",
        "@deepseek-ai/dsh-client-remote-connection",
    ),
];

/// One scripted stream frame.
#[derive(Clone, Debug, PartialEq)]
pub enum RemoteStreamFrame {
    Value(JsonValue),
    Failure(String),
}

/// Script data carried by a remote table. `open_ended` mirrors `openStream`:
/// after its initial items the stream remains open instead of completing.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteStreamScript {
    pub frames: Vec<RemoteStreamFrame>,
    pub open_ended: bool,
}

/// Serializable test-side equivalent of `RemoteTable`: unary endpoint rules,
/// stream endpoints declared without scripts, and scripted stream openings.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RemoteTableData {
    pub unary: BTreeMap<String, JsonValue>,
    pub streams: BTreeSet<String>,
    pub stream: BTreeMap<String, RemoteStreamScript>,
}

fn ok(value: JsonValue) -> JsonValue {
    json!({ "ok": true, "value": value })
}

fn remote_failure(code: &str, message: &str) -> JsonValue {
    json!({
        "ok": false,
        "error": {
            "code": code,
            "message": message,
            "details": {},
        }
    })
}

fn open_stream(values: impl IntoIterator<Item = JsonValue>) -> RemoteStreamScript {
    RemoteStreamScript {
        frames: values.into_iter().map(RemoteStreamFrame::Value).collect(),
        open_ended: true,
    }
}

/// Default responses of the boot-time Remote endpoints. A spec loads this
/// table first and layers its own table on top. Endpoint omission is
/// deliberate: boot never touches absent endpoints, so a new call fails loud.
pub fn remote_default_responses() -> RemoteTableData {
    let unary = BTreeMap::from([
        ("session/list".to_owned(), ok(json!({ "items": [] }))),
        (
            "workspace/initializeDefault".to_owned(),
            ok(JsonValue::Null),
        ),
        (
            "settings/describe".to_owned(),
            ok(json!({ "writable": true, "hasDocument": false, "namespaces": [] })),
        ),
        (
            "remoteConnection/status".to_owned(),
            ok(json!({
                "url": "http://localhost:3000/",
                "availability": "unreachable-host",
                "loginUrlAllowed": true,
                "ticket": "none",
                "pollIntervalMs": 1000,
            })),
        ),
        (
            "remoteConnection/loginUrl".to_owned(),
            remote_failure(
                "remote-connection/token-unavailable",
                "Token login is not enabled for this Host.",
            ),
        ),
        (
            "session/modelCatalog".to_owned(),
            ok(json!({
                "default": { "provider": "deepseek-official", "model": "deepseek-v4-flash" },
                "routableProviders": [],
                "groups": [],
                "failures": [],
            })),
        ),
        ("agentPresets/list".to_owned(), ok(json!({ "presets": [] }))),
        (
            "dynamicCordisRunner/syncInspectManifest".to_owned(),
            ok(JsonValue::Null),
        ),
        ("dynamicCordisRunner/inventory".to_owned(), ok(json!([]))),
        ("credentials/describe".to_owned(), ok(json!({}))),
        (
            "web/listProviders".to_owned(),
            ok(json!({ "search": [], "fetch": [] })),
        ),
        (
            "permissionPresets/catalog".to_owned(),
            ok(json!({ "options": [] })),
        ),
        ("account/getProfile".to_owned(), ok(JsonValue::Null)),
        ("account/getBalance".to_owned(), ok(JsonValue::Null)),
        ("account/getNotifications".to_owned(), ok(JsonValue::Null)),
        (
            "account/getNotificationContent".to_owned(),
            ok(JsonValue::Null),
        ),
        (
            "account/reportNotificationEvent".to_owned(),
            ok(json!(true)),
        ),
    ]);
    let stream = BTreeMap::from([
        (
            "sessionStatus/follow".to_owned(),
            open_stream([json!({ "type": "baseline", "items": [] })]),
        ),
        (
            "session/control".to_owned(),
            open_stream([json!({ "type": "baseline", "value": { "projections": {} } })]),
        ),
        (
            "account/watch".to_owned(),
            open_stream([json!({
                "type": "snapshot",
                "state": {
                    "status": "signed-out",
                    "attempt": null,
                    "links": {
                        "usageUrl": "https://platform.deepseek.com/usage",
                        "topUpUrl": "https://platform.deepseek.com/top_up",
                    },
                },
            })]),
        ),
        (
            "workspace/follow".to_owned(),
            open_stream([json!({
                "type": "baseline",
                "value": { "items": [], "archivedSessionIds": [], "pinnedSessionIds": [] },
            })]),
        ),
        (
            "remoteAccess/follow".to_owned(),
            open_stream([json!({ "type": "baseline", "owner": true })]),
        ),
        ("terminal/watch".to_owned(), open_stream([json!([])])),
        (
            "connectorAccounts/watch".to_owned(),
            open_stream([json!({ "accounts": [] })]),
        ),
        ("pluginEvents/follow".to_owned(), open_stream([])),
    ]);
    RemoteTableData {
        unary,
        streams: BTreeSet::from(["session/follow".to_owned()]),
        stream,
    }
}

/// Endpoint mode known to a mock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RemoteEndpointMode {
    Unary,
    Stream,
}

/// The narrow fact and response surface `remoteNamespacesOf` and the test
/// connection carrier need from a `RemoteMock`. Catalog-only integrations may
/// leave the response methods at their loud misses; `RemoteTableData` supplies
/// the complete in-process table implementation.
pub trait RemoteEndpointCatalog: Send + Sync {
    fn endpoints(&self) -> Vec<String>;
    fn mode_of(&self, endpoint: &str) -> Option<RemoteEndpointMode>;

    /// Answer one positional unary endpoint. The answer is the complete Remote
    /// result envelope, unchanged as in the oracle proxy.
    fn unary_response(&self, endpoint: &str, _args: &[JsonValue]) -> Result<JsonValue, String> {
        Err(format!("remote-mock: unmatched unary {endpoint}"))
    }

    /// Open one positional stream endpoint.
    fn stream_response(
        &self,
        endpoint: &str,
        _args: &[JsonValue],
    ) -> Result<RemoteItemStream, String> {
        Err(format!("remote-mock: unmatched stream {endpoint}"))
    }

    /// Unmatched request rows used in readiness diagnostics.
    fn unmatched_summary(&self) -> Vec<String> {
        Vec::new()
    }

    /// Stream rows used in readiness diagnostics.
    fn streams_summary(&self) -> Vec<String> {
        Vec::new()
    }
}

/// Shared mutable endpoint table used by the native fixture owner. Specs edit
/// this table before boot or while it runs; catalog reads and carrier responses
/// observe the same current rules rather than a disconnected copy.
pub struct SharedRemoteTable {
    data: std::sync::RwLock<RemoteTableData>,
}

impl SharedRemoteTable {
    pub fn new(data: RemoteTableData) -> Self {
        Self {
            data: std::sync::RwLock::new(data),
        }
    }

    pub fn snapshot(&self) -> RemoteTableData {
        self.data.read().expect("remote table poisoned").clone()
    }

    pub fn set_unary(&self, endpoint: impl Into<String>, value: JsonValue) {
        self.data
            .write()
            .expect("remote table poisoned")
            .unary
            .insert(endpoint.into(), value);
    }

    pub fn declare_stream(&self, endpoint: impl Into<String>) {
        self.data
            .write()
            .expect("remote table poisoned")
            .streams
            .insert(endpoint.into());
    }

    pub fn set_stream(&self, endpoint: impl Into<String>, script: RemoteStreamScript) {
        self.data
            .write()
            .expect("remote table poisoned")
            .stream
            .insert(endpoint.into(), script);
    }

    /// Layer another table over the current rules, matching the oracle's
    /// load-table-first-then-spec-overrides composition.
    pub fn load(&self, overlay: RemoteTableData) {
        let mut data = self.data.write().expect("remote table poisoned");
        data.unary.extend(overlay.unary);
        data.streams.extend(overlay.streams);
        data.stream.extend(overlay.stream);
    }
}

impl Default for SharedRemoteTable {
    fn default() -> Self {
        Self::new(remote_default_responses())
    }
}

impl RemoteEndpointCatalog for SharedRemoteTable {
    fn endpoints(&self) -> Vec<String> {
        self.snapshot().endpoints()
    }

    fn mode_of(&self, endpoint: &str) -> Option<RemoteEndpointMode> {
        self.data
            .read()
            .expect("remote table poisoned")
            .mode_of(endpoint)
    }

    fn unary_response(&self, endpoint: &str, args: &[JsonValue]) -> Result<JsonValue, String> {
        self.data
            .read()
            .expect("remote table poisoned")
            .unary_response(endpoint, args)
    }

    fn stream_response(
        &self,
        endpoint: &str,
        args: &[JsonValue],
    ) -> Result<RemoteItemStream, String> {
        self.data
            .read()
            .expect("remote table poisoned")
            .stream_response(endpoint, args)
    }
}

impl RemoteEndpointCatalog for RemoteTableData {
    fn endpoints(&self) -> Vec<String> {
        self.unary
            .keys()
            .chain(self.streams.iter())
            .chain(self.stream.keys())
            .cloned()
            .collect()
    }

    fn mode_of(&self, endpoint: &str) -> Option<RemoteEndpointMode> {
        if self.streams.contains(endpoint) || self.stream.contains_key(endpoint) {
            Some(RemoteEndpointMode::Stream)
        } else if self.unary.contains_key(endpoint) {
            Some(RemoteEndpointMode::Unary)
        } else {
            None
        }
    }

    fn unary_response(&self, endpoint: &str, _args: &[JsonValue]) -> Result<JsonValue, String> {
        self.unary
            .get(endpoint)
            .cloned()
            .ok_or_else(|| format!("remote-mock: unmatched unary {endpoint}"))
    }

    fn stream_response(
        &self,
        endpoint: &str,
        _args: &[JsonValue],
    ) -> Result<RemoteItemStream, String> {
        let Some(script) = self.stream.get(endpoint) else {
            return Err(format!("remote-mock: unmatched stream {endpoint}"));
        };
        Ok(scripted_stream(script))
    }
}

/// Namespaces to provide: every `remote.<ns>` a roster module injects, plus the
/// namespace of every endpoint the mock has a rule for, except namespaces a
/// roster package mounts itself. Names are sorted exactly like the oracle.
pub fn remote_namespaces_of(
    plan_modules: &BTreeMap<String, Arc<dyn ClientPluginModule>>,
    mock: &dyn RemoteEndpointCatalog,
) -> Vec<String> {
    let mut names = BTreeSet::new();
    for module in plan_modules.values() {
        for service in module.inject().names() {
            if let Some(namespace) = service.strip_prefix(PREFIX) {
                names.insert(namespace.to_owned());
            }
        }
    }
    for endpoint in mock.endpoints() {
        if endpoint.starts_with('$') {
            continue;
        }
        if let Some(slash) = endpoint.find('/') {
            if slash > 0 {
                names.insert(endpoint[..slash].to_owned());
            }
        }
    }
    for (namespace, owner) in SELF_MOUNTED_NAMESPACES {
        if plan_modules.contains_key(*owner) {
            names.remove(*namespace);
        }
    }
    names.into_iter().collect()
}

/// Boxed item stream returned by an in-process carrier.
pub type RemoteItemStream =
    Pin<Box<dyn dsh_prelude::futures::Stream<Item = Result<JsonValue, String>> + Send>>;

/// Narrow positional-RPC carrier consumed by namespace proxies. Production
/// connection crates integrate by publishing `SharedConnectionCarrier`.
#[async_trait]
pub trait ConnectionCarrier: Send + Sync {
    async fn call(
        &self,
        endpoint: &str,
        args: Vec<JsonValue>,
        signal: Option<AbortSignal>,
    ) -> Result<JsonValue, String>;

    async fn open(
        &self,
        endpoint: &str,
        args: Vec<JsonValue>,
        signal: Option<AbortSignal>,
    ) -> Result<RemoteItemStream, String>;
}

/// Adapt any endpoint catalog into the positional carrier the test connection
/// publishes. Catalog-only implementations fail unmatched endpoints loudly;
/// `RemoteTableData` answers its complete unary and scripted-stream table.
pub struct CatalogConnectionCarrier {
    catalog: Arc<dyn RemoteEndpointCatalog>,
}

impl CatalogConnectionCarrier {
    pub fn new(catalog: Arc<dyn RemoteEndpointCatalog>) -> Self {
        Self { catalog }
    }
}

#[async_trait]
impl ConnectionCarrier for CatalogConnectionCarrier {
    async fn call(
        &self,
        endpoint: &str,
        args: Vec<JsonValue>,
        signal: Option<AbortSignal>,
    ) -> Result<JsonValue, String> {
        if signal.as_ref().is_some_and(AbortSignal::aborted) {
            return Err("operation aborted".to_owned());
        }
        self.catalog.unary_response(endpoint, &args)
    }

    async fn open(
        &self,
        endpoint: &str,
        args: Vec<JsonValue>,
        signal: Option<AbortSignal>,
    ) -> Result<RemoteItemStream, String> {
        if signal.as_ref().is_some_and(AbortSignal::aborted) {
            return Err("operation aborted".to_owned());
        }
        self.catalog.stream_response(endpoint, &args)
    }
}

/// Object-safe service wrapper retained for native connection integrations
/// that expose only the carrier half rather than the complete test connection.
pub struct SharedConnectionCarrier(pub Arc<dyn ConnectionCarrier>);

fn scripted_stream(script: &RemoteStreamScript) -> RemoteItemStream {
    use dsh_prelude::futures::StreamExt;
    use dsh_prelude::futures::channel::mpsc::unbounded;

    let (sender, receiver) = unbounded();
    for frame in &script.frames {
        let item = match frame {
            RemoteStreamFrame::Value(value) => Ok(value.clone()),
            RemoteStreamFrame::Failure(error) => Err(error.clone()),
        };
        let _ = sender.unbounded_send(item);
    }
    let held = if script.open_ended {
        Some(sender)
    } else {
        drop(sender);
        None
    };
    Box::pin(dsh_prelude::futures::stream::unfold(
        (receiver, held),
        |(mut receiver, held)| async move { receiver.next().await.map(|item| (item, (receiver, held))) },
    ))
}

/// Fold a carrier failure the way generated clients fold unary carrier throws.
pub fn carrier_failure(endpoint: &str, cause: &str) -> JsonValue {
    remote_failure(
        "gateway/internal",
        &format!("client api: {endpoint} failed: {cause}"),
    )
}

/// Fold a carrier failure observed after the caller's signal aborted.
pub fn cancelled_failure(endpoint: &str, _cause: &str) -> JsonValue {
    remote_failure(
        "gateway/cancelled",
        &format!("client api: Remote invocation \"{endpoint}\" was aborted"),
    )
}

/// Result of one dynamic namespace method invocation.
pub enum ProxyInvocation {
    Unary(JsonValue),
    Stream(RemoteItemStream),
}

/// One namespace proxy. Rust exposes explicit method invocation rather than a
/// dynamic JavaScript property proxy; routing, positional argument capture,
/// stream selection, cancellation, and failure folding mirror that proxy.
pub struct NamespaceProxy {
    namespace: String,
    connection: Arc<dyn ConnectionCarrier>,
    mock: Arc<dyn RemoteEndpointCatalog>,
}

impl NamespaceProxy {
    pub fn new(
        namespace: impl Into<String>,
        connection: Arc<dyn ConnectionCarrier>,
        mock: Arc<dyn RemoteEndpointCatalog>,
    ) -> Self {
        Self {
            namespace: namespace.into(),
            connection,
            mock,
        }
    }

    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    pub async fn invoke(
        &self,
        method: &str,
        args: Vec<JsonValue>,
        signal: Option<AbortSignal>,
    ) -> Result<ProxyInvocation, String> {
        let endpoint = format!("{}/{}", self.namespace, method);
        if self.mock.mode_of(&endpoint) == Some(RemoteEndpointMode::Stream) {
            return self
                .connection
                .open(&endpoint, args, signal)
                .await
                .map(ProxyInvocation::Stream);
        }
        match self.connection.call(&endpoint, args, signal.clone()).await {
            Ok(value) => Ok(ProxyInvocation::Unary(value)),
            Err(error) if signal.as_ref().is_some_and(AbortSignal::aborted) => {
                Ok(ProxyInvocation::Unary(cancelled_failure(&endpoint, &error)))
            }
            Err(error) => Ok(ProxyInvocation::Unary(carrier_failure(&endpoint, &error))),
        }
    }
}

/// Registry behind `ctx.remote`: namespaces are intentionally contract-free
/// and method availability remains endpoint/mock-owned, as in the oracle.
#[derive(Default)]
pub struct RemoteProxyRegistry {
    namespaces: BTreeMap<String, Arc<NamespaceProxy>>,
}

impl RemoteProxyRegistry {
    pub fn namespace(&self, namespace: &str) -> Option<Arc<NamespaceProxy>> {
        self.namespaces.get(namespace).cloned()
    }

    pub fn namespaces(&self) -> Vec<&str> {
        self.namespaces.keys().map(String::as_str).collect()
    }

    fn insert(&mut self, proxy: Arc<NamespaceProxy>) {
        self.namespaces.insert(proxy.namespace().to_owned(), proxy);
    }
}

/// Plugin providing the namespace proxies. In native composition the carrier
/// is the already-mounted connection service rather than a JavaScript-shaped
/// `ConnectionHandle` object.
pub struct RemoteProxiesPlugin {
    namespaces: Vec<String>,
    mock: Arc<dyn RemoteEndpointCatalog>,
}

impl RemoteProxiesPlugin {
    pub fn new(namespaces: Vec<String>, mock: Arc<dyn RemoteEndpointCatalog>) -> Self {
        Self { namespaces, mock }
    }
}

#[async_trait]
impl ClientPluginModule for RemoteProxiesPlugin {
    fn inject(&self) -> PluginInject {
        PluginInject::List(vec!["connection".to_owned()])
    }

    async fn apply(&self, ctx: &TestContext, _config: Option<JsonValue>) -> Result<(), String> {
        let connection = ctx
            .get::<SharedTestConnection>("connection")
            .ok_or_else(|| {
                "client-test-runtime: the roster provides no `connection` service".to_owned()
            })?
            .carrier();
        let mut registry = RemoteProxyRegistry::default();
        for namespace in &self.namespaces {
            let proxy = Arc::new(NamespaceProxy::new(
                namespace.clone(),
                connection.clone(),
                self.mock.clone(),
            ));
            ctx.provide_dynamic(format!("{PREFIX}{namespace}"), proxy.clone())?;
            registry.insert(proxy);
        }
        ctx.provide_dynamic("remote", Arc::new(registry))?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    struct Injected(PluginInject);
    #[async_trait]
    impl ClientPluginModule for Injected {
        fn inject(&self) -> PluginInject {
            self.0.clone()
        }
        async fn apply(
            &self,
            _ctx: &TestContext,
            _config: Option<JsonValue>,
        ) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn namespaces_collect_injects_and_endpoint_prefixes() {
        let modules: BTreeMap<String, Arc<dyn ClientPluginModule>> = BTreeMap::from([
            (
                "a".to_owned(),
                Arc::new(Injected(PluginInject::List(vec!["remote.settings".into()]))) as Arc<_>,
            ),
            (
                "b".to_owned(),
                Arc::new(Injected(PluginInject::Map(vec![
                    crate::units::u070c::roster::InjectRequirement::required("remote.session"),
                ]))) as Arc<_>,
            ),
        ]);
        let mut table = RemoteTableData::default();
        table.unary.insert("goals/create".into(), json!(null));
        table.stream.insert(
            "workspace/follow".into(),
            RemoteStreamScript {
                frames: vec![],
                open_ended: true,
            },
        );
        assert_eq!(
            remote_namespaces_of(&modules, &table),
            ["goals", "session", "settings", "workspace"]
        );
    }

    #[test]
    fn defaults_cover_boot_endpoints() {
        let table = remote_default_responses();
        assert!(table.unary.contains_key("session/list"));
        assert!(table.unary.contains_key("remoteConnection/loginUrl"));
        assert!(table.stream.contains_key("workspace/follow"));
        assert!(table.stream["pluginEvents/follow"].open_ended);
    }
}
