//! `remote.<ns>` service proxies for the whole-client tier.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use dsh_api_gateway::units::u001::error::RemoteFailure;
use dsh_cordis::Context;
use futures::stream::BoxStream;
use serde_json::Value;

use super::roster::{ClientPluginModule, InjectSpec};

/// The assembly row the proxies stand in for.
pub const REMOTES_PACKAGE: &str = "@deepseek-ai/dsh-api-remotes";
const PREFIX: &str = "remote.";

/// Namespaces mounted by roster packages themselves rather than by generated remotes.
pub fn self_mounted_namespaces() -> HashMap<&'static str, &'static str> {
    HashMap::from([
        ("pluginEvents", "@deepseek-ai/dsh-client-hmr"),
        (
            "remoteConnection",
            "@deepseek-ai/dsh-client-remote-connection",
        ),
    ])
}

/// Endpoint-mode oracle supplied by the remote mock.
pub trait RemoteMockEndpoints: Send + Sync {
    fn endpoints(&self) -> Vec<String>;
    fn mode_of(&self, endpoint: &str) -> EndpointMode;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndpointMode {
    Unary,
    Stream,
    Missing,
}

/// Namespaces to provide: injected `remote.<ns>` faces plus namespaces of
/// endpoints the mock has rules for, except self-mounted namespaces.
pub fn remote_namespaces_of(
    modules: &HashMap<String, ClientPluginModule>,
    mock: &dyn RemoteMockEndpoints,
) -> Vec<String> {
    let mut names = HashSet::new();
    for module in modules.values() {
        for service in module.inject.names() {
            if let Some(namespace) = service.strip_prefix(PREFIX) {
                names.insert(namespace.to_string());
            }
        }
    }
    for endpoint in mock.endpoints() {
        let slash = endpoint.find('/');
        if slash.is_some_and(|slash| slash > 0) && !endpoint.starts_with('$') {
            names.insert(endpoint[..slash.unwrap()].to_string());
        }
    }
    for (namespace, owner) in self_mounted_namespaces() {
        if modules.contains_key(owner) {
            names.remove(namespace);
        }
    }
    let mut names = names.into_iter().collect::<Vec<_>>();
    names.sort();
    names
}

/// In-process connection carrier consumed by namespace proxies.
#[async_trait::async_trait]
pub trait NamespaceConnection: Send + Sync {
    async fn call(
        &self,
        channel: &str,
        endpoint: &str,
        payload: Value,
        signal: Option<super::super::core::AbortSignal>,
    ) -> Result<Value, RemoteFailure>;

    fn open(
        &self,
        channel: &str,
        endpoint: &str,
        payload: Value,
        signal: super::super::core::AbortSignal,
    ) -> Result<BoxStream<'static, Result<Value, RemoteFailure>>, String>;
}

/// Contract-free proxy object for one remote namespace. Unlike JavaScript's
/// property Proxy, Rust exposes an explicit `call`/`open_stream` method pair;
/// endpoint composition, positional args, cancellation folding, and stream
/// selection preserve the oracle behavior.
pub struct RemoteNamespaceProxy {
    namespace: String,
    connection: Arc<dyn NamespaceConnection>,
    mock: Arc<dyn RemoteMockEndpoints>,
}

impl RemoteNamespaceProxy {
    pub fn new(
        namespace: impl Into<String>,
        connection: Arc<dyn NamespaceConnection>,
        mock: Arc<dyn RemoteMockEndpoints>,
    ) -> Self {
        Self {
            namespace: namespace.into(),
            connection,
            mock,
        }
    }

    pub async fn call(
        &self,
        method: &str,
        args: Vec<Value>,
        signal: Option<super::super::core::AbortSignal>,
    ) -> Result<Value, RemoteFailure> {
        let endpoint = format!("{}/{method}", self.namespace);
        match self
            .connection
            .call("/api", &endpoint, json_args(args), signal.clone())
            .await
        {
            Ok(value) => Ok(value),
            Err(error) if signal.as_ref().is_some_and(|signal| signal.aborted()) => {
                Err(RemoteFailure::new(
                    "gateway/cancelled",
                    format!("{endpoint}: {}", error.message),
                ))
            }
            Err(error) => Err(RemoteFailure::new(
                "gateway/internal",
                format!("{endpoint}: {}", error.message),
            )),
        }
    }

    pub fn open_stream(
        &self,
        method: &str,
        args: Vec<Value>,
        signal: Option<super::super::core::AbortSignal>,
    ) -> Result<BoxStream<'static, Result<Value, RemoteFailure>>, String> {
        let endpoint = format!("{}/{method}", self.namespace);
        if self.mock.mode_of(&endpoint) != EndpointMode::Stream {
            return Err(format!(
                "client-test-runtime: {endpoint} is not scripted as a stream"
            ));
        }
        self.connection.open(
            "/api",
            &endpoint,
            json_args(args),
            signal.unwrap_or_default(),
        )
    }

    /// Dispatch exactly as the JavaScript property Proxy does: a stream when
    /// the mock registered a stream script, unary otherwise.
    pub async fn invoke(
        &self,
        method: &str,
        args: Vec<Value>,
        signal: Option<super::super::core::AbortSignal>,
    ) -> Result<NamespaceInvocation, RemoteFailure> {
        let endpoint = format!("{}/{method}", self.namespace);
        if self.mock.mode_of(&endpoint) == EndpointMode::Stream {
            match self.open_stream(method, args, signal) {
                Ok(stream) => Ok(NamespaceInvocation::Stream(stream)),
                Err(message) => Err(RemoteFailure::new("gateway/internal", message)),
            }
        } else {
            self.call(method, args, signal)
                .await
                .map(NamespaceInvocation::Unary)
        }
    }
}

pub enum NamespaceInvocation {
    Unary(Value),
    Stream(BoxStream<'static, Result<Value, RemoteFailure>>),
}

fn json_args(args: Vec<Value>) -> Value {
    serde_json::json!({ "args": args })
}

/// Plugin providing namespace proxies before Loader rows activate.
pub fn remote_proxies_plugin_apply(
    ctx: &Context,
    namespaces: &[String],
    connection: Arc<dyn NamespaceConnection>,
    mock: Arc<dyn RemoteMockEndpoints>,
) -> Result<(), String> {
    for namespace in namespaces {
        ctx.provide_dynamic(
            format!("{PREFIX}{namespace}"),
            Arc::new(RemoteNamespaceProxy::new(
                namespace.clone(),
                Arc::clone(&connection),
                Arc::clone(&mock),
            )),
        )
        .map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// Module-shaped proxy provider, mirroring the oracle's plugin object.
pub fn remote_proxies_plugin(
    namespaces: Vec<String>,
    connection: Arc<dyn NamespaceConnection>,
    mock: Arc<dyn RemoteMockEndpoints>,
) -> ClientPluginModule {
    ClientPluginModule {
        inject: InjectSpec::List(vec!["connection".into()]),
        config: None,
        apply: Some(Arc::new(move |ctx, _config| {
            let namespaces = namespaces.clone();
            let connection = Arc::clone(&connection);
            let mock = Arc::clone(&mock);
            Box::pin(
                async move { remote_proxies_plugin_apply(&ctx, &namespaces, connection, mock) },
            )
        })),
    }
}

/// Normalize every inject shape to service names.
pub fn inject_names(inject: &InjectSpec) -> Vec<String> {
    inject.names()
}

/// Construct one namespace proxy object. JavaScript exposes this as a dynamic
/// property Proxy; Rust uses the explicit invoke/open methods on the returned value.
pub fn namespace_proxy(
    namespace: impl Into<String>,
    connection: Arc<dyn NamespaceConnection>,
    mock: Arc<dyn RemoteMockEndpoints>,
) -> RemoteNamespaceProxy {
    RemoteNamespaceProxy::new(namespace, connection, mock)
}
