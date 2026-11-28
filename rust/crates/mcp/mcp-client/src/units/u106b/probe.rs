//! One-shot MCP server probe: connect, inspect identity, list bounded tool
//! pages, and close without registering tools or reserving the server name.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde_json::Value;
use tokio_util::sync::CancellationToken;

use super::super::u106a::{
    Config, StdioJsonRpc, StdioMcpConnection, StreamableHttpMcpConnection, StreamableHttpTransport,
};
use super::diagnostic::{McpLocalError, McpLocalErrorCode, describe_message, redact_secrets};
use super::templates::{assert_template_syntax, credential_refs_in, resolve_template_string};
use super::transport::build_child_env;
use super::types::{McpCloseResult, McpProbeResult, McpProbeStage, McpServerInfo};

pub const DEFAULT_PROBE_TIMEOUT_MS: u64 = 10_000;
pub const PROBE_MAX_PAGES: usize = 16;
pub const PROBE_MAX_TOOL_NAMES: usize = 512;
const PROTOCOL_VERSION: &str = "2025-11-25";

/// Options for one probe call.
#[derive(Clone)]
pub struct McpProbeOptions {
    pub timeout_ms: Option<u64>,
    pub max_pages: Option<usize>,
    pub max_tool_names: Option<usize>,
    /// Rust cancellation replacement for the oracle's `AbortSignal`.
    pub signal: Option<CancellationToken>,
}

impl Default for McpProbeOptions {
    fn default() -> Self {
        Self {
            timeout_ms: None,
            max_pages: None,
            max_tool_names: None,
            signal: None,
        }
    }
}

pub struct ResolvedProbeOptions {
    timeout_ms: u64,
    max_pages: usize,
    max_tool_names: usize,
    signal: Option<CancellationToken>,
}

/// Validate options before any transport work, with the oracle's exact messages.
pub fn resolve_probe_options(options: &McpProbeOptions) -> Result<ResolvedProbeOptions, String> {
    let timeout_ms = options.timeout_ms.unwrap_or(DEFAULT_PROBE_TIMEOUT_MS);
    let max_pages = options.max_pages.unwrap_or(PROBE_MAX_PAGES);
    let max_tool_names = options.max_tool_names.unwrap_or(PROBE_MAX_TOOL_NAMES);
    if timeout_ms == 0 {
        return Err("probeServer: timeoutMs must be a positive finite number".into());
    }
    if max_pages < 1 {
        return Err("probeServer: maxPages must be a positive safe integer".into());
    }
    if max_tool_names < 1 {
        return Err("probeServer: maxToolNames must be a positive safe integer".into());
    }
    Ok(ResolvedProbeOptions {
        timeout_ms,
        max_pages,
        max_tool_names,
        signal: options.signal.clone(),
    })
}

/// Credential-reference resolver facade used by template expansion.
#[async_trait]
pub trait ProbeCredentialResolver: Send + Sync {
    async fn resolve(&self, reference: &str) -> Result<Option<String>, String>;
}

/// Runtime template resolution and secret redaction for one probe.
pub struct McpTemplateBinding {
    config: Config,
    resolver: Option<Arc<dyn ProbeCredentialResolver>>,
    secrets: Mutex<Vec<String>>,
    /// Enabled references from raw configuration, including unconfigured ones.
    pub refs: std::collections::BTreeSet<String>,
}

impl McpTemplateBinding {
    pub fn new(
        config: Config,
        resolver: Option<Arc<dyn ProbeCredentialResolver>>,
    ) -> Result<Self, McpLocalError> {
        let expand = match &config {
            Config::Stdio(config) => config.expand_templates,
            Config::StreamableHttp(config) => config.expand_templates,
        };
        let mut refs = std::collections::BTreeSet::new();
        if expand {
            for (value, _) in templated_fields(&config) {
                for reference in credential_refs_in(value) {
                    refs.insert(reference.to_owned());
                }
                if let Err(message) =
                    assert_template_syntax(value, &format!("mcp-client({})", config.server_name()))
                {
                    return Err(McpLocalError::new(message, McpLocalErrorCode::OAuthFailed));
                }
            }
            if !refs.is_empty() && resolver.is_none() {
                return Err(McpLocalError::new(
                    "MCP credential templates require a credentials provider",
                    McpLocalErrorCode::CredentialsUnavailable,
                ));
            }
        }
        Ok(Self {
            config,
            resolver,
            secrets: Mutex::new(Vec::new()),
            refs,
        })
    }

    /// Retain a secret obtained outside template resolution, including URL-encoded form.
    pub fn remember(&self, value: Option<&str>) {
        let Some(value) = value.filter(|value| !value.is_empty()) else {
            return;
        };
        let mut secrets = self.secrets.lock().expect("MCP template secrets poisoned");
        secrets.push(value.to_owned());
        secrets.push(url::form_urlencoded::byte_serialize(value.as_bytes()).collect::<String>());
    }

    pub fn redacting(&self) -> bool {
        let expand = match &self.config {
            Config::Stdio(config) => config.expand_templates,
            Config::StreamableHttp(config) => config.expand_templates,
        };
        expand || matches!(&self.config, Config::StreamableHttp(config) if config.oauth.is_some())
    }

    pub fn redact(&self, text: &str) -> String {
        let secrets = self.secrets.lock().expect("MCP template secrets poisoned");
        redact_secrets(text, secrets.iter().map(String::as_str))
    }

    pub fn diagnostic(&self, error: &str, operation: &str) -> String {
        if !self.redacting() {
            return error.to_owned();
        }
        format!(
            "mcp-client({}): {operation}: {}",
            self.config.server_name(),
            self.redact(error)
        )
    }

    /// Resolve transport strings without changing the raw configuration.
    pub async fn resolve(&self, signal: &CancellationToken) -> Result<Config, McpLocalError> {
        if signal.is_cancelled() {
            return Err(McpLocalError::new(
                "probe aborted",
                McpLocalErrorCode::ConnectionClosed,
            ));
        }
        let expand = match &self.config {
            Config::Stdio(config) => config.expand_templates,
            Config::StreamableHttp(config) => config.expand_templates,
        };
        if !expand {
            return Ok(self.config.clone());
        }
        let resolver = self.resolver.clone().ok_or_else(|| {
            McpLocalError::new(
                "MCP credential templates require a credentials provider",
                McpLocalErrorCode::CredentialsUnavailable,
            )
        })?;
        let secrets = Arc::new(Mutex::new(Vec::new()));
        let credential = {
            let resolver = resolver.clone();
            let secrets = secrets.clone();
            move |reference: String| {
                let resolver = resolver.clone();
                let secrets = secrets.clone();
                let future: futures::future::BoxFuture<'static, Option<String>> =
                    Box::pin(async move {
                        let resolved = resolver.resolve(&reference).await.ok().flatten()?;
                        if !resolved.is_empty() {
                            let mut guard = secrets.lock().expect("MCP template secrets poisoned");
                            guard.push(resolved.clone());
                            guard.push(
                                url::form_urlencoded::byte_serialize(resolved.as_bytes()).collect(),
                            );
                        }
                        Some(resolved)
                    });
                future
            }
        };
        let resolve_one = |value: &str, path: String| {
            let credential = credential.clone();
            let value = value.to_owned();
            async move { resolve_template_string(&value, &path, &credential).await }
        };
        let resolved = match self.config.clone() {
            Config::Stdio(mut config) => {
                config.command = resolve_one(&config.command, "command".into()).await?;
                let mut args = Vec::new();
                for (index, arg) in config.args.iter().enumerate() {
                    args.push(resolve_one(arg, format!("args[{index}]")).await?);
                }
                config.args = args;
                let mut env = BTreeMap::new();
                for (key, value) in &config.env {
                    env.insert(key.clone(), resolve_one(value, format!("env.{key}")).await?);
                }
                config.env = env;
                config.cwd = resolve_one(&config.cwd, "cwd".into()).await?;
                Config::Stdio(config)
            }
            Config::StreamableHttp(mut config) => {
                config.url = resolve_one(&config.url, "url".into()).await?;
                let mut headers = BTreeMap::new();
                for (key, value) in &config.headers {
                    headers.insert(
                        key.clone(),
                        resolve_one(value, format!("headers.{key}")).await?,
                    );
                }
                config.headers = headers;
                Config::StreamableHttp(config)
            }
        };
        if signal.is_cancelled() {
            return Err(McpLocalError::new(
                "probe aborted",
                McpLocalErrorCode::ConnectionClosed,
            ));
        }
        *self.secrets.lock().expect("MCP template secrets poisoned") = secrets
            .lock()
            .expect("MCP template secrets poisoned")
            .clone();
        Ok(resolved)
    }
}

/// Transport strings that may carry credential templates, with configuration paths.
pub fn templated_fields(config: &Config) -> Vec<(&str, String)> {
    match config {
        Config::Stdio(config) => {
            let mut fields = vec![(config.command.as_str(), "command".to_owned())];
            for (index, arg) in config.args.iter().enumerate() {
                fields.push((arg.as_str(), format!("args[{index}]")));
            }
            for (key, value) in &config.env {
                fields.push((value.as_str(), format!("env.{key}")));
            }
            fields.push((config.cwd.as_str(), "cwd".to_owned()));
            fields
        }
        Config::StreamableHttp(config) => {
            let mut fields = vec![(config.url.as_str(), "url".to_owned())];
            for (key, value) in &config.headers {
                fields.push((value.as_str(), format!("headers.{key}")));
            }
            fields
        }
    }
}

/// One live probe connection. Connector implementations own exact transport close.
#[async_trait]
pub trait ProbeConnection: Send {
    fn server_info(&self) -> Option<McpServerInfo>;
    fn offers_tools(&self) -> bool;
    async fn list_tools_page(
        &self,
        cursor: Option<&str>,
        timeout: Duration,
        signal: &CancellationToken,
    ) -> Result<ProbeToolPage, String>;
    /// `Ok(confirmed)` distinguishes confirmed transport closure. `Err` is cleanup failure.
    async fn close(self: Box<Self>, timeout: Duration) -> Result<bool, String>;
}

pub struct ProbeToolPage {
    pub tool_names: Vec<String>,
    pub next_cursor: Option<String>,
}

/// Connector seam matching construction plus initialize of one probe client.
#[async_trait]
pub trait ProbeConnector: Send + Sync {
    async fn connect(
        &self,
        config: &Config,
        timeout: Duration,
        signal: &CancellationToken,
    ) -> Result<Box<dyn ProbeConnection>, String>;
}

async fn bounded<T>(
    future: impl std::future::Future<Output = Result<T, String>>,
    timeout: Duration,
) -> Result<T, String> {
    match tokio::time::timeout(timeout, future).await {
        Ok(result) => result,
        Err(_) => Err("MCP operation timed out".into()),
    }
}

/// Probe a server through an explicit connector. This function owns the exact
/// option validation, stage classification, pagination caps, result shape, and
/// cleanup attribution of `probe.ts`.
pub async fn probe_server_with_connector(
    config: Config,
    options: McpProbeOptions,
    resolver: Option<Arc<dyn ProbeCredentialResolver>>,
    connector: Arc<dyn ProbeConnector>,
) -> Result<McpProbeResult, String> {
    let spec = resolve_probe_options(&options)?;
    let started = Instant::now();
    let remaining = || {
        spec.timeout_ms
            .saturating_sub(started.elapsed().as_millis() as u64)
            .max(1)
    };
    let duration = || started.elapsed().as_millis() as u64;
    let signal = spec.signal.clone().unwrap_or_default();
    let binding =
        McpTemplateBinding::new(config.clone(), resolver).map_err(|error| error.message)?;
    let mut stage = McpProbeStage::Connect;
    let mut close_result = McpCloseResult::confirmed();
    let mut connection: Option<Box<dyn ProbeConnection>> = None;
    let outcome: Result<(Option<McpServerInfo>, Vec<String>, bool), String> = async {
        if signal.is_cancelled() {
            return Err("probe aborted".into());
        }
        let resolved = bounded(
            async {
                binding
                    .resolve(&signal)
                    .await
                    .map_err(|error| error.message)
            },
            Duration::from_millis(remaining()),
        )
        .await?;
        let connected = connector
            .connect(&resolved, Duration::from_millis(remaining()), &signal)
            .await?;
        let server_info = connected.server_info();
        stage = McpProbeStage::List;
        let mut tool_names = Vec::new();
        let mut truncated = false;
        let mut cursor = None;
        if connected.offers_tools() {
            for page in 0..spec.max_pages {
                if signal.is_cancelled() {
                    return Err("probe aborted".into());
                }
                let response = connected
                    .list_tools_page(
                        cursor.as_deref(),
                        Duration::from_millis(remaining()),
                        &signal,
                    )
                    .await?;
                for name in response.tool_names {
                    if tool_names.len() >= spec.max_tool_names {
                        truncated = true;
                        break;
                    }
                    tool_names.push(name);
                }
                cursor = response.next_cursor;
                if cursor.is_none() || truncated {
                    break;
                }
                if page == spec.max_pages - 1 {
                    truncated = true;
                }
            }
        }
        connection = Some(connected);
        Ok((server_info, tool_names, truncated))
    }
    .await;
    if let Some(connection) = connection {
        let close_timeout = match &config {
            Config::Stdio(config) => config.close_timeout_ms,
            Config::StreamableHttp(config) => config.close_timeout_ms,
        };
        close_result = match connection.close(Duration::from_millis(close_timeout)).await {
            Ok(confirmed) => McpCloseResult {
                close_confirmed: confirmed,
                cleanup_error: None,
            },
            Err(error) => McpCloseResult {
                close_confirmed: true,
                cleanup_error: Some(binding.diagnostic(&error, "cleanup")),
            },
        };
    }
    Ok(match outcome {
        Ok((server_info, tool_names, truncated)) => {
            McpProbeResult::success(server_info, tool_names, truncated, duration(), close_result)
        }
        Err(error) => McpProbeResult::failure(
            stage,
            if signal.is_cancelled() {
                "probe aborted".into()
            } else {
                binding.diagnostic(
                    &describe_message(error),
                    match stage {
                        McpProbeStage::Connect => "connect",
                        McpProbeStage::List => "list",
                    },
                )
            },
            duration(),
            close_result,
        ),
    })
}

struct StdioProbeConnection {
    connection: StdioMcpConnection,
    server_info: Option<McpServerInfo>,
    offers_tools: bool,
}

#[async_trait]
impl ProbeConnection for StdioProbeConnection {
    fn server_info(&self) -> Option<McpServerInfo> {
        self.server_info.clone()
    }
    fn offers_tools(&self) -> bool {
        self.offers_tools
    }
    async fn list_tools_page(
        &self,
        cursor: Option<&str>,
        _timeout: Duration,
        _signal: &CancellationToken,
    ) -> Result<ProbeToolPage, String> {
        let value = self
            .connection
            .list_tools(cursor)
            .await
            .map_err(|error| error.to_string())?;
        Ok(ProbeToolPage {
            tool_names: value
                .get("tools")
                .and_then(Value::as_array)
                .map(|tools| {
                    tools
                        .iter()
                        .filter_map(|tool| {
                            tool.get("name").and_then(Value::as_str).map(str::to_owned)
                        })
                        .collect()
                })
                .unwrap_or_default(),
            next_cursor: value
                .get("nextCursor")
                .and_then(Value::as_str)
                .map(str::to_owned),
        })
    }
    async fn close(self: Box<Self>, timeout: Duration) -> Result<bool, String> {
        bounded(
            async move {
                self.connection.close().await;
                Ok::<bool, String>(true)
            },
            timeout,
        )
        .await
    }
}

struct HttpProbeConnection {
    connection: StreamableHttpMcpConnection,
    server_info: Option<McpServerInfo>,
    offers_tools: bool,
}

#[async_trait]
impl ProbeConnection for HttpProbeConnection {
    fn server_info(&self) -> Option<McpServerInfo> {
        self.server_info.clone()
    }
    fn offers_tools(&self) -> bool {
        self.offers_tools
    }
    async fn list_tools_page(
        &self,
        cursor: Option<&str>,
        _timeout: Duration,
        _signal: &CancellationToken,
    ) -> Result<ProbeToolPage, String> {
        let value = self
            .connection
            .list_tools(cursor)
            .await
            .map_err(|error| error.to_string())?;
        Ok(ProbeToolPage {
            tool_names: value
                .get("tools")
                .and_then(Value::as_array)
                .map(|tools| {
                    tools
                        .iter()
                        .filter_map(|tool| {
                            tool.get("name").and_then(Value::as_str).map(str::to_owned)
                        })
                        .collect()
                })
                .unwrap_or_default(),
            next_cursor: value
                .get("nextCursor")
                .and_then(Value::as_str)
                .map(str::to_owned),
        })
    }
    async fn close(self: Box<Self>, timeout: Duration) -> Result<bool, String> {
        bounded(
            async move {
                self.connection.close().await;
                Ok::<bool, String>(true)
            },
            timeout,
        )
        .await
    }
}

/// Native connector over the workspace's stdio and Streamable HTTP transport primitives.
pub struct NativeProbeConnector;

#[async_trait]
impl ProbeConnector for NativeProbeConnector {
    async fn connect(
        &self,
        config: &Config,
        timeout: Duration,
        signal: &CancellationToken,
    ) -> Result<Box<dyn ProbeConnection>, String> {
        if signal.is_cancelled() {
            return Err("probe aborted".into());
        }
        match config {
            Config::Stdio(config) => {
                let env = build_child_env(&config.env)
                    .into_iter()
                    .filter_map(|(key, value)| {
                        Some((key.into_string().ok()?, value.into_string().ok()?))
                    })
                    .collect::<BTreeMap<_, _>>();
                let rpc = StdioJsonRpc::spawn(
                    &config.command,
                    &config.args,
                    &env,
                    (!config.cwd.is_empty())
                        .then(|| PathBuf::from(&config.cwd))
                        .as_deref(),
                )
                .await
                .map_err(|error| error.to_string())?;
                let connection = StdioMcpConnection::new(
                    rpc,
                    Duration::from_millis(config.tool_call_timeout_ms),
                );
                let initialized = bounded(
                    async {
                        connection
                            .initialize("dsh-mcp-probe", "0.0.1", PROTOCOL_VERSION)
                            .await
                            .map_err(|error| error.to_string())
                    },
                    timeout,
                )
                .await?;
                Ok(Box::new(StdioProbeConnection {
                    offers_tools: initialized
                        .get("capabilities")
                        .and_then(|capabilities| capabilities.get("tools"))
                        .is_some(),
                    server_info: initialized.get("serverInfo").and_then(|info| {
                        Some(McpServerInfo {
                            name: info.get("name").and_then(Value::as_str)?.to_owned(),
                            version: info.get("version").and_then(Value::as_str)?.to_owned(),
                        })
                    }),
                    connection,
                }))
            }
            Config::StreamableHttp(config) => {
                let transport =
                    StreamableHttpTransport::new(config.url.clone(), config.headers.clone());
                let connection = StreamableHttpMcpConnection::new(
                    transport,
                    Duration::from_millis(config.tool_call_timeout_ms),
                );
                let initialized = bounded(
                    async {
                        connection
                            .initialize("dsh-mcp-probe", "0.0.1", PROTOCOL_VERSION)
                            .await
                            .map_err(|error| error.to_string())
                    },
                    timeout,
                )
                .await?;
                Ok(Box::new(HttpProbeConnection {
                    offers_tools: initialized
                        .get("capabilities")
                        .and_then(|capabilities| capabilities.get("tools"))
                        .is_some(),
                    server_info: initialized.get("serverInfo").and_then(|info| {
                        Some(McpServerInfo {
                            name: info.get("name").and_then(Value::as_str)?.to_owned(),
                            version: info.get("version").and_then(Value::as_str)?.to_owned(),
                        })
                    }),
                    connection,
                }))
            }
        }
    }
}

/// Probe through the native connector with optional credential-template resolution.
pub async fn probe_server(
    config: Config,
    options: McpProbeOptions,
    resolver: Option<Arc<dyn ProbeCredentialResolver>>,
) -> Result<McpProbeResult, String> {
    probe_server_with_connector(config, options, resolver, Arc::new(NativeProbeConnector)).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_options_fail_before_transport() {
        assert!(
            resolve_probe_options(&McpProbeOptions {
                timeout_ms: Some(0),
                ..Default::default()
            })
            .is_err()
        );
        assert!(
            resolve_probe_options(&McpProbeOptions {
                max_pages: Some(0),
                ..Default::default()
            })
            .is_err()
        );
        assert!(
            resolve_probe_options(&McpProbeOptions {
                max_tool_names: Some(0),
                ..Default::default()
            })
            .is_err()
        );
    }
}
