//! Process-wide proxy installation and native Rust route dispatchers.
//!
//! Node's `fetch` resolves a process-global undici dispatcher; Rust has no
//! equivalent ambient transport. This port therefore keeps the same process-wide
//! policy/environment state machine and hands callers the exact dispatcher that
//! state selected. `RouteDispatcher` is the native transport object carried by
//! a proxied route or returned for caller-owned transport choices.

use std::collections::BTreeMap;
use std::error::Error;
use std::fmt::{Display, Formatter};
use std::sync::{LazyLock, Mutex, MutexGuard};

use dsh_prelude::serde::{Deserialize, Serialize};
use reqwest::Url;

use super::policy::{
    EnvLookup, POLICY_ENV_NAMES, PROXY_ENV_NAMES, ProxyPolicy, ProxySource, is_supported_proxy_url,
    proxy_for_url, resolve_proxy_policy,
};

/// The process-wide installation record, protected as one state so a route can
/// never read a policy belonging to a different dispatcher.
#[derive(Default)]
struct ProcessProxyState {
    active: Option<ProxyPolicy>,
    inherited_proxy_env: Option<BTreeMap<String, Option<String>>>,
    installed: Option<RouteDispatcher>,
}

static PROCESS_PROXY_STATE: LazyLock<Mutex<ProcessProxyState>> =
    LazyLock::new(|| Mutex::new(ProcessProxyState::default()));

/// Serialize this module's process-environment write batches against one
/// another. Reads remain ordinary `std::env` reads, matching the process-wide
/// contract the TypeScript package exposes.
static ENVIRONMENT_WRITE_LOCK: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

fn environment_write_lock() -> MutexGuard<'static, ()> {
    ENVIRONMENT_WRITE_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn process_proxy_state() -> MutexGuard<'static, ProcessProxyState> {
    PROCESS_PROXY_STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Optional dispatcher transport choices shared by global installation and
/// per-request construction.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DispatcherOptions {
    /// Whether the dispatcher may negotiate HTTP/2. `None` keeps the transport
    /// default, which permits HTTP/2 in both undici and reqwest; `Some(false)`
    /// pins every connection this client makes to HTTP/1.1.
    #[serde(rename = "allowH2", skip_serializing_if = "Option::is_none", default)]
    pub allow_h2: Option<bool>,
}

/// Error building a native route dispatcher.
#[derive(Debug)]
pub struct ProxyError {
    message: String,
}

impl ProxyError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl Display for ProxyError {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl Error for ProxyError {}

impl From<reqwest::Error> for ProxyError {
    fn from(error: reqwest::Error) -> Self {
        Self::new(format!("failed to build the proxy dispatcher: {error}"))
    }
}

/// A native HTTP dispatcher implementing the resolved proxy policy.
///
/// The wrapped `reqwest::Client` owns reqwest's connection pooling. Cloning
/// this value shares that client, just as undici callers shared the installed
/// dispatcher. Consuming it drops the caller's last handle; requests already
/// in flight are allowed to finish before their connections are torn down.
#[derive(Clone)]
pub struct RouteDispatcher {
    client: reqwest::Client,
}

impl RouteDispatcher {
    /// Borrow the native client for issuing requests.
    pub fn client(&self) -> &reqwest::Client {
        &self.client
    }

    /// Consume this wrapper and return the native client.
    pub fn into_client(self) -> reqwest::Client {
        self.client
    }

    /// Close the caller-owned dispatcher lifecycle.
    ///
    /// Reqwest releases connection pools by ownership rather than exposing a
    /// close operation, so consuming this handle is the native equivalent: when
    /// the last clone is dropped its idle connections are released, while work
    /// already in flight is allowed to finish.
    pub async fn close(self) {}
}

impl std::fmt::Debug for RouteDispatcher {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("RouteDispatcher")
            .finish_non_exhaustive()
    }
}

/// How this process must send one request.
#[derive(Clone, Debug)]
pub enum ProxyRoute {
    /// Send through this proxy using the dispatcher the decision was made with.
    Proxied {
        proxy: String,
        dispatcher: RouteDispatcher,
    },
    /// Send directly.
    Direct,
}

impl ProxyRoute {
    /// Whether this route uses a proxy, matching the TypeScript discriminant.
    pub fn proxied(&self) -> bool {
        matches!(self, Self::Proxied { .. })
    }
}

/// Decide how to send one request and hand back the transport that decision
/// assumed. Without an installed policy the route is always direct.
pub fn proxy_route_for(url: &Url) -> ProxyRoute {
    let state = process_proxy_state();
    let (Some(policy), Some(dispatcher)) = (&state.active, &state.installed) else {
        return ProxyRoute::Direct;
    };
    match proxy_for_url(policy, url) {
        Some(proxy) => ProxyRoute::Proxied {
            proxy,
            dispatcher: dispatcher.clone(),
        },
        None => ProxyRoute::Direct,
    }
}

/// Read every proxy name this package publishes as the process environment
/// currently holds it.
fn snapshot_proxy_env() -> BTreeMap<String, Option<String>> {
    let mut snapshot = BTreeMap::new();
    for names in [
        POLICY_ENV_NAMES.http_proxy,
        POLICY_ENV_NAMES.https_proxy,
        POLICY_ENV_NAMES.no_proxy,
    ] {
        for name in names {
            snapshot.insert(
                name.to_string(),
                std::env::var_os(name).map(|value| value.to_string_lossy().into_owned()),
            );
        }
    }
    snapshot
}

fn write_environment(name: &str, value: Option<&str>) {
    match value {
        // Environment mutation is process-global on every supported platform.
        // The original library's contract is expressly to publish and restore
        // this process-wide state. Writes made by this module are serialized
        // against one another; as with the Node library, no in-process component
        // may concurrently mutate or read these names while installation or
        // disposal is applying a batch.
        Some(value) => unsafe { std::env::set_var(name, value) },
        None => unsafe { std::env::remove_var(name) },
    }
}

/// One environment write batch and the values needed to reverse it.
struct EnvWriteUndo {
    previous: BTreeMap<String, Option<String>>,
}

impl EnvWriteUndo {
    fn restore(self) {
        let _lock = environment_write_lock();
        for (name, value) in self.previous {
            write_environment(&name, value.as_deref());
        }
    }
}

/// Set every proxy name to the value `values` holds for it, removing a name
/// whose value is `None`. The snapshot is taken before the first write so a
/// case-folded platform cannot read back a value written by this same batch.
fn write_proxy_env(values: &BTreeMap<String, Option<String>>) -> EnvWriteUndo {
    let _lock = environment_write_lock();
    let previous = snapshot_proxy_env();
    for name in previous.keys() {
        write_environment(name, values.get(name).and_then(Option::as_deref));
    }
    EnvWriteUndo { previous }
}

/// Undo for a policy publication, including the outer install's record of the
/// user's own exported environment.
struct PolicyEnvUndo {
    write_undo: EnvWriteUndo,
    previous_inherited: Option<BTreeMap<String, Option<String>>>,
}

impl PolicyEnvUndo {
    fn restore(self) {
        self.write_undo.restore();
        process_proxy_state().inherited_proxy_env = self.previous_inherited;
    }
}

/// Publish a policy through the proxy environment variables, in both casings,
/// so consumers that read an environment see the resolved answer.
fn apply_policy_env(policy: &ProxyPolicy) -> PolicyEnvUndo {
    let previous_inherited = process_proxy_state().inherited_proxy_env.clone();
    process_proxy_state().inherited_proxy_env = previous_inherited
        .clone()
        .or_else(|| Some(snapshot_proxy_env()));

    let mut published = BTreeMap::new();
    for (field, names) in [
        (policy.http_proxy.as_ref(), POLICY_ENV_NAMES.http_proxy),
        (policy.https_proxy.as_ref(), POLICY_ENV_NAMES.https_proxy),
        (Some(&policy.no_proxy), POLICY_ENV_NAMES.no_proxy),
    ] {
        for name in names {
            published.insert(name.to_string(), field.cloned());
        }
    }
    let write_undo = write_proxy_env(&published);
    PolicyEnvUndo {
        write_undo,
        previous_inherited,
    }
}

fn builder_with_h2_options(options: DispatcherOptions) -> reqwest::ClientBuilder {
    let builder = reqwest::Client::builder();
    if options.allow_h2 == Some(false) {
        builder.http1_only()
    } else {
        builder
    }
}

fn create_direct_dispatcher(options: DispatcherOptions) -> Result<RouteDispatcher, ProxyError> {
    let client = builder_with_h2_options(options).no_proxy().build()?;
    Ok(RouteDispatcher { client })
}

/// Build a dispatcher for one policy. Reqwest invokes the custom interceptor
/// per request URL, and that interceptor is the same [`proxy_for_url`] matcher
/// exposed by this package, so route inspection and actual transport cannot
/// parse the bypass list twice and drift apart.
fn create_policy_dispatcher(
    policy: &ProxyPolicy,
    options: DispatcherOptions,
) -> Result<RouteDispatcher, ProxyError> {
    let routed_policy = policy.clone();
    let proxy = reqwest::Proxy::custom(move |url| proxy_for_url(&routed_policy, url));
    let client = builder_with_h2_options(options).proxy(proxy).build()?;
    Ok(RouteDispatcher { client })
}

/// Which restoration shape a guard owns.
enum InstallationUndo {
    /// A direct policy mounted while nothing was installed.
    DirectOnly,
    /// A direct policy mounted over an existing installation.
    DirectOverriding { environment: Option<EnvWriteUndo> },
    /// A proxying installation.
    Proxied { environment: PolicyEnvUndo },
}

/// A live proxy installation. Consuming it with [`ProxyInstallation::dispose`]
/// restores the previous policy, dispatcher record, and environment.
///
/// There is intentionally no `Drop` restoration: the TypeScript disposer also
/// runs only when invoked. Dropping the guard without disposal leaves the
/// install active, making the lifecycle explicit rather than surprising.
pub struct ProxyInstallation {
    previous_policy: Option<ProxyPolicy>,
    previous_installed: Option<RouteDispatcher>,
    undo: InstallationUndo,
    owned_dispatcher: Option<RouteDispatcher>,
}

impl std::fmt::Debug for ProxyInstallation {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProxyInstallation")
            .field("previous_policy", &self.previous_policy)
            .finish_non_exhaustive()
    }
}

impl ProxyInstallation {
    /// Restore the previous installation state. The native dispatcher is
    /// released rather than destroyed, so a request already dispatched through
    /// a cloned route can finish, matching undici's close-not-destroy lifecycle.
    pub async fn dispose(self) {
        let restore_installed = !matches!(self.undo, InstallationUndo::DirectOnly);
        let undo = self.undo;
        let environment = match undo {
            InstallationUndo::DirectOnly => None,
            InstallationUndo::DirectOverriding { environment } => {
                environment.map(EnvironmentUndo::Write)
            }
            InstallationUndo::Proxied { environment } => Some(EnvironmentUndo::Policy(environment)),
        };
        {
            let mut state = process_proxy_state();
            state.active = self.previous_policy;
            if restore_installed {
                state.installed = self.previous_installed;
            }
        }
        if let Some(environment) = environment {
            environment.restore();
        }
        drop(self.owned_dispatcher);
    }
}

enum EnvironmentUndo {
    Write(EnvWriteUndo),
    Policy(PolicyEnvUndo),
}

impl EnvironmentUndo {
    fn restore(self) {
        match self {
            Self::Write(undo) => undo.restore(),
            Self::Policy(undo) => undo.restore(),
        }
    }
}

/// Route this process's outbound HTTP through `policy`.
async fn install_global_proxy(
    policy: ProxyPolicy,
    options: DispatcherOptions,
) -> Result<ProxyInstallation, ProxyError> {
    let previous_policy = process_proxy_state().active.clone();
    if policy.source == ProxySource::None {
        if previous_policy.is_none() {
            process_proxy_state().active = Some(policy);
            return Ok(ProxyInstallation {
                previous_policy,
                previous_installed: None,
                undo: InstallationUndo::DirectOnly,
                owned_dispatcher: None,
            });
        }

        let previous_installed = process_proxy_state().installed.clone();
        let environment = process_proxy_state()
            .inherited_proxy_env
            .clone()
            .map(|inherited| write_proxy_env(&inherited));
        let direct = match create_direct_dispatcher(options) {
            Ok(direct) => direct,
            Err(error) => {
                if let Some(environment) = environment {
                    environment.restore();
                }
                return Err(error);
            }
        };
        process_proxy_state().active = Some(policy);
        process_proxy_state().installed = None;
        return Ok(ProxyInstallation {
            previous_policy,
            previous_installed,
            undo: InstallationUndo::DirectOverriding { environment },
            owned_dispatcher: Some(direct),
        });
    }

    let environment = apply_policy_env(&policy);
    let previous_installed = process_proxy_state().installed.clone();
    let agent = match create_policy_dispatcher(&policy, options) {
        Ok(agent) => agent,
        Err(error) => {
            environment.restore();
            return Err(error);
        }
    };
    {
        let mut state = process_proxy_state();
        state.active = Some(policy);
        state.installed = Some(agent.clone());
    }
    Ok(ProxyInstallation {
        previous_policy,
        previous_installed,
        undo: InstallationUndo::Proxied { environment },
        owned_dispatcher: Some(agent),
    })
}

/// The proxy environment a spawned child needs.
///
/// Values the user exported are preserved in the casing they wrote; schemes
/// they left unnamed receive this process's resolved value. `None` means the
/// child must have that inherited name removed. The bypass list is always the
/// resolved list, and `NODE_USE_ENV_PROXY` is withheld whenever a child value
/// is one this package would refuse.
pub fn proxy_environment_for_child() -> BTreeMap<String, Option<String>> {
    let state = process_proxy_state();
    let (Some(policy), Some(inherited)) = (&state.active, &state.inherited_proxy_env) else {
        return BTreeMap::new();
    };
    if policy.source == ProxySource::None {
        return BTreeMap::new();
    }

    let mut overlay = BTreeMap::new();
    overlay.insert("NODE_USE_ENV_PROXY".to_string(), Some("1".to_string()));
    for (resolved, names, may_be_user_named) in [
        (
            policy.http_proxy.as_ref(),
            POLICY_ENV_NAMES.http_proxy,
            true,
        ),
        (
            policy.https_proxy.as_ref(),
            POLICY_ENV_NAMES.https_proxy,
            true,
        ),
        (Some(&policy.no_proxy), POLICY_ENV_NAMES.no_proxy, false),
    ] {
        let named = may_be_user_named && names.iter().any(|name| inherited[*name].is_some());
        for name in names {
            let value = if named {
                inherited[name].clone()
            } else {
                resolved.cloned()
            };
            overlay.insert(name.to_string(), value);
        }
    }

    let mut parsed_by_node = POLICY_ENV_NAMES
        .http_proxy
        .into_iter()
        .chain(POLICY_ENV_NAMES.https_proxy);
    if parsed_by_node.any(|name| {
        overlay
            .get(name)
            .and_then(Option::as_deref)
            .is_some_and(|value| !is_supported_proxy_url(value))
    }) {
        overlay.remove("NODE_USE_ENV_PROXY");
    }
    overlay
}

/// Resolve this process's proxy policy from `env`, report every rejected
/// candidate in resolution order, and install the resulting policy.
pub async fn install_proxy_from_environment<E, R>(
    env: &E,
    mut report: R,
    options: DispatcherOptions,
) -> Result<ProxyInstallation, ProxyError>
where
    E: EnvLookup + ?Sized,
    R: FnMut(String),
{
    let resolution = resolve_proxy_policy(env);
    for diagnostic in &resolution.diagnostics {
        report(diagnostic.message.clone());
    }
    install_global_proxy(resolution.policy, options).await
}

/// Build a caller-owned dispatcher routing by the environment's resolved
/// policy. The caller owns the returned client handle and releases it after
/// its last request finishes.
pub async fn create_route_dispatcher<E: EnvLookup + ?Sized>(
    env: &E,
    options: DispatcherOptions,
) -> Result<RouteDispatcher, ProxyError> {
    let resolution = resolve_proxy_policy(env);
    if resolution.policy.source == ProxySource::None {
        create_direct_dispatcher(options)
    } else {
        create_policy_dispatcher(&resolution.policy, options)
    }
}

/// The environment overlay that removes every proxy name from a spawned child.
pub fn cleared_proxy_env() -> BTreeMap<String, Option<String>> {
    PROXY_ENV_NAMES
        .into_iter()
        .map(|name| (name.to_string(), None))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::tokio::io::{AsyncReadExt, AsyncWriteExt};
    use dsh_prelude::tokio::net::TcpListener;
    use std::sync::Arc;

    static INSTALL_TEST_LOCK: LazyLock<dsh_prelude::tokio::sync::Mutex<()>> =
        LazyLock::new(|| dsh_prelude::tokio::sync::Mutex::new(()));

    struct ProxyEnvRestore {
        previous: Vec<(String, Option<String>)>,
    }

    impl Drop for ProxyEnvRestore {
        fn drop(&mut self) {
            for (name, value) in &self.previous {
                // Same process-environment contract as the implementation under test.
                match value {
                    Some(value) => unsafe { std::env::set_var(name, value) },
                    None => unsafe { std::env::remove_var(name) },
                }
            }
        }
    }

    async fn clean_proxy_environment() -> (
        dsh_prelude::tokio::sync::MutexGuard<'static, ()>,
        ProxyEnvRestore,
    ) {
        let lock = INSTALL_TEST_LOCK.lock().await;
        let previous: Vec<(String, Option<String>)> = PROXY_ENV_NAMES
            .iter()
            .map(|name| ((*name).to_string(), std::env::var(name).ok()))
            .collect();
        for name in PROXY_ENV_NAMES {
            unsafe { std::env::remove_var(name) };
        }
        (lock, ProxyEnvRestore { previous })
    }

    fn env(values: &[(&str, &str)]) -> BTreeMap<String, String> {
        values
            .iter()
            .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
            .collect()
    }

    fn test_url(value: &str) -> Url {
        Url::parse(value).expect("test URL")
    }

    async fn install(lookup: &BTreeMap<String, String>) -> (ProxyInstallation, Vec<String>) {
        let mut reported = Vec::new();
        let installation = install_proxy_from_environment(
            lookup,
            |message| reported.push(message),
            DispatcherOptions::default(),
        )
        .await
        .expect("install proxy policy");
        (installation, reported)
    }

    async fn start_recording_proxy() -> (
        String,
        Arc<Mutex<Vec<String>>>,
        dsh_prelude::tokio::task::JoinHandle<()>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind recording proxy");
        let address = listener.local_addr().expect("proxy address");
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_in_task = Arc::clone(&seen);
        let server = dsh_prelude::tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept proxied request");
            let mut bytes = Vec::new();
            let mut chunk = [0_u8; 4096];
            while !bytes.windows(4).any(|window| window == b"\r\n\r\n") {
                let count = socket.read(&mut chunk).await.expect("read request");
                if count == 0 {
                    break;
                }
                bytes.extend_from_slice(&chunk[..count]);
                if bytes.len() > 64 * 1024 {
                    panic!("unterminated test request head");
                }
            }
            let request = String::from_utf8_lossy(&bytes);
            let first_line = request.lines().next().unwrap_or_default().to_string();
            seen_in_task
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(first_line);
            socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\ncontent-type: text/plain\r\ncontent-length: 9\r\nconnection: close\r\n\r\nVIA-PROXY",
                )
                .await
                .expect("write proxy response");
        });
        (format!("http://{address}"), seen, server)
    }

    async fn start_paused_proxy() -> (
        String,
        Arc<dsh_prelude::tokio::sync::Notify>,
        Arc<dsh_prelude::tokio::sync::Notify>,
        dsh_prelude::tokio::task::JoinHandle<()>,
    ) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind paused proxy");
        let address = listener.local_addr().expect("proxy address");
        let request_read = Arc::new(dsh_prelude::tokio::sync::Notify::new());
        let respond = Arc::new(dsh_prelude::tokio::sync::Notify::new());
        let request_read_in_task = Arc::clone(&request_read);
        let respond_in_task = Arc::clone(&respond);
        let server = dsh_prelude::tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept proxied request");
            let mut bytes = Vec::new();
            let mut chunk = [0_u8; 4096];
            while !bytes.windows(4).any(|window| window == b"\r\n\r\n") {
                let count = socket.read(&mut chunk).await.expect("read request");
                if count == 0 {
                    break;
                }
                bytes.extend_from_slice(&chunk[..count]);
            }
            request_read_in_task.notify_one();
            respond_in_task.notified().await;
            socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\ncontent-length: 9\r\nconnection: close\r\n\r\nVIA-PROXY",
                )
                .await
                .expect("write paused proxy response");
        });
        (format!("http://{address}"), request_read, respond, server)
    }

    #[dsh_prelude::tokio::test]
    async fn routes_requests_through_the_installed_policy_and_restores_state() {
        let (_lock, _restore_env) = clean_proxy_environment().await;
        let (proxy_url, seen, server) = start_recording_proxy().await;
        let lookup = env(&[("HTTP_PROXY", &proxy_url), ("HTTPS_PROXY", &proxy_url)]);
        let (installation, reported) = install(&lookup).await;
        assert_eq!(reported, Vec::<String>::new());

        assert_eq!(
            std::env::var("http_proxy").as_deref(),
            Ok(proxy_url.as_str())
        );
        assert_eq!(
            std::env::var("HTTP_PROXY").as_deref(),
            Ok(proxy_url.as_str())
        );
        assert_eq!(
            std::env::var("no_proxy").as_deref(),
            Ok("localhost,127.0.0.1,::1,[::1]")
        );

        let target = test_url("http://origin.test/probe");
        let ProxyRoute::Proxied { proxy, dispatcher } = proxy_route_for(&target) else {
            panic!("target must route through the installed proxy");
        };
        assert_eq!(proxy, proxy_url);
        let body = dispatcher
            .client()
            .get(target.clone())
            .send()
            .await
            .expect("proxied response")
            .text()
            .await
            .expect("proxied body");
        assert_eq!(body, "VIA-PROXY");
        assert_eq!(
            seen.lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_slice(),
            [format!("GET http://origin.test/probe HTTP/1.1")]
        );

        // The same installed dispatcher still bypasses loopback: this request
        // reaches the local server directly, which observes origin-form rather
        // than the absolute-form target a proxy receives.
        let (direct_origin, direct_seen, direct_server) = start_recording_proxy().await;
        let direct_target = test_url(&format!("{direct_origin}/probe"));
        assert!(matches!(
            proxy_route_for(&direct_target),
            ProxyRoute::Direct
        ));
        let direct_body = dispatcher
            .client()
            .get(direct_target.clone())
            .send()
            .await
            .expect("direct response")
            .text()
            .await
            .expect("direct body");
        assert_eq!(direct_body, "VIA-PROXY");
        assert_eq!(
            direct_seen
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_slice(),
            ["GET /probe HTTP/1.1"]
        );

        installation.dispose().await;
        assert!(matches!(proxy_route_for(&target), ProxyRoute::Direct));
        assert!(std::env::var("HTTP_PROXY").is_err());
        assert!(std::env::var("http_proxy").is_err());
        server.await.expect("proxy server task");
        direct_server.await.expect("direct server task");
    }

    #[dsh_prelude::tokio::test]
    async fn https_requests_open_a_connect_tunnel_through_the_installed_policy() {
        let (_lock, _restore_env) = clean_proxy_environment().await;
        let (proxy_url, seen, server) = start_recording_proxy().await;
        let lookup = env(&[("HTTPS_PROXY", &proxy_url)]);
        let (installation, _) = install(&lookup).await;
        let target = test_url("https://origin.test/probe");
        let ProxyRoute::Proxied { dispatcher, .. } = proxy_route_for(&target) else {
            panic!("https target must route through the installed proxy");
        };
        // The fake proxy closes instead of completing TLS. The assertion is on
        // the wire-level CONNECT request emitted before that failure.
        assert!(dispatcher.client().get(target).send().await.is_err());
        assert_eq!(
            seen.lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_slice(),
            ["CONNECT origin.test:443 HTTP/1.1"]
        );
        installation.dispose().await;
        server.await.expect("proxy server task");
    }

    #[dsh_prelude::tokio::test]
    async fn disposal_releases_the_dispatcher_without_aborting_an_in_flight_request() {
        let (_lock, _restore_env) = clean_proxy_environment().await;
        let (proxy_url, request_read, respond, server) = start_paused_proxy().await;
        let lookup = env(&[("HTTP_PROXY", &proxy_url), ("HTTPS_PROXY", &proxy_url)]);
        let (installation, _) = install(&lookup).await;
        let target = test_url("http://origin.test/probe");
        let ProxyRoute::Proxied { dispatcher, .. } = proxy_route_for(&target) else {
            panic!("target must route through the installed proxy");
        };
        let in_flight = dsh_prelude::tokio::spawn(async move {
            dispatcher
                .client()
                .get(target)
                .send()
                .await
                .expect("in-flight response")
                .text()
                .await
                .expect("in-flight body")
        });
        request_read.notified().await;
        installation.dispose().await;
        respond.notify_one();
        assert_eq!(in_flight.await.expect("join request"), "VIA-PROXY");
        server.await.expect("proxy server task");
    }

    #[dsh_prelude::tokio::test]
    async fn reports_a_refused_value_and_keeps_that_scheme_direct() {
        let (_lock, _restore_env) = clean_proxy_environment().await;
        let lookup = env(&[
            ("HTTP_PROXY", "http://127.0.0.1:9"),
            ("HTTPS_PROXY", "socks5://127.0.0.1:1080"),
        ]);
        let (installation, reported) = install(&lookup).await;
        assert_eq!(reported.len(), 1);
        assert!(reported[0].contains("HTTPS_PROXY"));
        assert!(reported[0].contains("SOCKS"));
        assert!(!reported[0].contains("1080"));
        assert_eq!(
            std::env::var("HTTPS_PROXY"),
            Err(std::env::VarError::NotPresent)
        );
        assert_eq!(
            std::env::var("https_proxy"),
            Err(std::env::VarError::NotPresent)
        );
        installation.dispose().await;
    }

    #[dsh_prelude::tokio::test]
    async fn child_environment_preserves_user_values_and_withholds_node_flag_for_refused_values() {
        let (_lock, _restore_env) = clean_proxy_environment().await;
        unsafe {
            std::env::set_var("HTTP_PROXY", "http://user-proxy.example:8080");
            std::env::set_var("https_proxy", "socks5://127.0.0.1:1080");
        }
        let lookup = env(&[
            ("HTTP_PROXY", "http://user-proxy.example:8080"),
            ("https_proxy", "socks5://127.0.0.1:1080"),
            ("NO_PROXY", "example.com"),
        ]);
        let (installation, _) = install(&lookup).await;
        let child = proxy_environment_for_child();
        assert_eq!(
            child.get("HTTP_PROXY").and_then(Option::as_deref),
            Some("http://user-proxy.example:8080")
        );
        assert_eq!(
            child.get("https_proxy").and_then(Option::as_deref),
            Some("socks5://127.0.0.1:1080")
        );
        assert_eq!(child.get("http_proxy"), Some(&None));
        assert_eq!(child.get("HTTPS_PROXY"), Some(&None));
        assert_eq!(
            child.get("no_proxy").and_then(Option::as_deref),
            Some("example.com,localhost,127.0.0.1,::1,[::1]")
        );
        assert_eq!(
            child.get("NO_PROXY").and_then(Option::as_deref),
            Some("example.com,localhost,127.0.0.1,::1,[::1]")
        );
        assert!(!child.contains_key("NODE_USE_ENV_PROXY"));
        installation.dispose().await;
    }

    #[dsh_prelude::tokio::test]
    async fn child_environment_fills_schemes_supplied_only_by_all_proxy() {
        let (_lock, _restore_env) = clean_proxy_environment().await;
        unsafe { std::env::set_var("ALL_PROXY", "http://all-proxy.example:8080") };
        let lookup = env(&[("ALL_PROXY", "http://all-proxy.example:8080")]);
        let (installation, _) = install(&lookup).await;
        let child = proxy_environment_for_child();
        for name in ["http_proxy", "HTTP_PROXY", "https_proxy", "HTTPS_PROXY"] {
            assert_eq!(
                child.get(name).and_then(Option::as_deref),
                Some("http://all-proxy.example:8080"),
                "{name}"
            );
        }
        assert_eq!(
            child.get("NODE_USE_ENV_PROXY").and_then(Option::as_deref),
            Some("1")
        );
        installation.dispose().await;
    }

    #[dsh_prelude::tokio::test]
    async fn nested_installations_keep_the_outermost_user_environment_record() {
        let (_lock, _restore_env) = clean_proxy_environment().await;
        unsafe { std::env::set_var("HTTP_PROXY", "http://outer-user.example:8080") };
        let outer_lookup = env(&[
            ("HTTP_PROXY", "http://outer-user.example:8080"),
            ("HTTPS_PROXY", "http://outer-policy.example:8080"),
        ]);
        let (outer, _) = install(&outer_lookup).await;
        let inner_lookup = env(&[
            ("HTTP_PROXY", "http://inner.example:8080"),
            ("HTTPS_PROXY", "http://inner.example:8080"),
        ]);
        let (inner, _) = install(&inner_lookup).await;

        let child = proxy_environment_for_child();
        assert_eq!(
            child.get("https_proxy").and_then(Option::as_deref),
            Some("http://inner.example:8080")
        );
        assert_eq!(
            child.get("HTTPS_PROXY").and_then(Option::as_deref),
            Some("http://inner.example:8080")
        );
        assert_eq!(
            child.get("HTTP_PROXY").and_then(Option::as_deref),
            Some("http://outer-user.example:8080")
        );
        inner.dispose().await;

        let child = proxy_environment_for_child();
        assert_eq!(
            child.get("https_proxy").and_then(Option::as_deref),
            Some("http://outer-policy.example:8080")
        );
        assert_eq!(
            child.get("HTTP_PROXY").and_then(Option::as_deref),
            Some("http://outer-user.example:8080")
        );
        outer.dispose().await;
    }

    #[dsh_prelude::tokio::test]
    async fn direct_overlay_restores_user_environment_then_reapplies_outer_policy() {
        let (_lock, _restore_env) = clean_proxy_environment().await;
        unsafe {
            std::env::set_var("HTTP_PROXY", "http://user-proxy.example:8080");
            std::env::set_var("https_proxy", "socks5://127.0.0.1:1080");
        }
        let outer_lookup = env(&[
            ("HTTP_PROXY", "http://user-proxy.example:8080"),
            ("https_proxy", "socks5://127.0.0.1:1080"),
        ]);
        let (outer, _) = install(&outer_lookup).await;
        assert_eq!(
            std::env::var("HTTPS_PROXY"),
            Err(std::env::VarError::NotPresent)
        );
        assert_eq!(
            std::env::var("https_proxy"),
            Err(std::env::VarError::NotPresent)
        );

        let empty = env(&[]);
        let (off, _) = install(&empty).await;
        assert_eq!(
            std::env::var("HTTP_PROXY").as_deref(),
            Ok("http://user-proxy.example:8080")
        );
        assert_eq!(
            std::env::var("https_proxy").as_deref(),
            Ok("socks5://127.0.0.1:1080")
        );
        assert!(proxy_environment_for_child().is_empty());
        assert!(matches!(
            proxy_route_for(&test_url("http://origin.test/")),
            ProxyRoute::Direct
        ));
        off.dispose().await;

        assert_eq!(
            std::env::var("HTTPS_PROXY"),
            Err(std::env::VarError::NotPresent)
        );
        assert_eq!(
            std::env::var("https_proxy"),
            Err(std::env::VarError::NotPresent)
        );
        assert_eq!(
            std::env::var("HTTP_PROXY").as_deref(),
            Ok("http://user-proxy.example:8080")
        );
        outer.dispose().await;
    }

    #[dsh_prelude::tokio::test]
    async fn disposal_restores_every_environment_name_from_one_pre_write_snapshot() {
        let (_lock, _restore_env) = clean_proxy_environment().await;
        unsafe {
            std::env::set_var("http_proxy", "http://before-lower.example");
            std::env::set_var("HTTP_PROXY", "http://before-upper.example");
        }
        let lookup = env(&[
            ("HTTP_PROXY", "http://127.0.0.1:9"),
            ("HTTPS_PROXY", "http://127.0.0.1:9"),
        ]);
        let (installation, _) = install(&lookup).await;
        assert_eq!(
            std::env::var("HTTP_PROXY").as_deref(),
            Ok("http://127.0.0.1:9")
        );
        installation.dispose().await;
        assert_eq!(
            std::env::var("http_proxy").as_deref(),
            Ok("http://before-lower.example")
        );
        assert_eq!(
            std::env::var("HTTP_PROXY").as_deref(),
            Ok("http://before-upper.example")
        );
    }

    #[dsh_prelude::tokio::test]
    async fn empty_policy_installs_no_environment_or_dispatcher_when_nothing_was_active() {
        let (_lock, _restore_env) = clean_proxy_environment().await;
        unsafe { std::env::set_var("HTTP_PROXY", "http://untouched.example") };
        let empty = env(&[]);
        let (installation, reported) = install(&empty).await;
        assert_eq!(reported, Vec::<String>::new());
        assert_eq!(
            std::env::var("HTTP_PROXY").as_deref(),
            Ok("http://untouched.example")
        );
        assert!(matches!(
            proxy_route_for(&test_url("http://origin.test/")),
            ProxyRoute::Direct
        ));
        assert!(proxy_environment_for_child().is_empty());
        installation.dispose().await;
        assert_eq!(
            std::env::var("HTTP_PROXY").as_deref(),
            Ok("http://untouched.example")
        );
    }

    #[dsh_prelude::tokio::test]
    async fn create_route_dispatcher_routes_by_the_same_matcher_without_installing() {
        let (_lock, _restore_env) = clean_proxy_environment().await;
        let (proxy_url, seen, server) = start_recording_proxy().await;
        let lookup = env(&[("HTTP_PROXY", &proxy_url), ("HTTPS_PROXY", &proxy_url)]);
        let dispatcher = create_route_dispatcher(&lookup, DispatcherOptions::default())
            .await
            .expect("route dispatcher");
        assert!(matches!(
            proxy_route_for(&test_url("http://origin.test/probe")),
            ProxyRoute::Direct
        ));
        let body = dispatcher
            .client()
            .get("http://origin.test/probe")
            .send()
            .await
            .expect("proxied response")
            .text()
            .await
            .expect("proxied body");
        assert_eq!(body, "VIA-PROXY");
        assert_eq!(
            seen.lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .as_slice(),
            [format!("GET http://origin.test/probe HTTP/1.1")]
        );
        dispatcher.close().await;
        server.await.expect("proxy server task");
    }

    #[test]
    fn cleared_proxy_env_names_every_proxy_variable_for_removal() {
        let cleared = cleared_proxy_env();
        assert_eq!(cleared.len(), PROXY_ENV_NAMES.len());
        for name in PROXY_ENV_NAMES {
            assert_eq!(cleared.get(name), Some(&None), "{name}");
        }
    }
}
