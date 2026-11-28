use dsh_subprocess_subprocess::units::u111c::{merge_child_env, scrubbed_parent_env};
use futures::{SinkExt, StreamExt};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{
    Arc, Mutex, Weak,
    atomic::{AtomicU64, Ordering},
};
use std::time::Duration;
use thiserror::Error;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::process::{Child, Command};
use tokio::sync::{Mutex as AsyncMutex, oneshot, watch};
use tokio::task::JoinHandle;
use tokio_util::codec::{FramedRead, FramedWrite, LinesCodec};
use tokio_util::sync::CancellationToken;

const PROTOCOL_VERSIONS: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const FRAME_LIMIT: usize = 16 * 1024 * 1024;
const MAX_LIST_PAGES: usize = 100;
type Supervisor = JoinHandle<std::io::Result<()>>;

#[derive(Clone, Debug, Error)]
#[error("{message}")]
pub struct McpError {
    pub code: &'static str,
    pub message: String,
}

impl McpError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    fn request(operation: &str, detail: impl std::fmt::Display) -> Self {
        Self::new(
            "MCP_REQUEST_FAILED",
            format!("MCP {operation} failed: {detail}"),
        )
    }

    fn aborted() -> Self {
        Self::new("ABORTED", "tool call aborted")
    }
}

pub struct StdioSpec {
    pub command: OsString,
    pub args: Vec<OsString>,
    pub env: BTreeMap<OsString, OsString>,
    pub cwd: PathBuf,
}

#[derive(Clone, Copy)]
pub struct ClientOptions {
    pub startup_timeout: Duration,
    pub request_timeout: Duration,
    pub close_timeout: Duration,
    pub max_instruction_bytes: usize,
}

impl Default for ClientOptions {
    fn default() -> Self {
        Self {
            startup_timeout: Duration::from_secs(60),
            request_timeout: Duration::from_secs(60),
            close_timeout: Duration::from_secs(5),
            max_instruction_bytes: 32_768,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolDefinition {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub input_schema: Map<String, Value>,
    pub output_schema: Option<Map<String, Value>>,
    execution: Option<Execution>,
}

impl ToolDefinition {
    pub fn requires_task(&self) -> bool {
        self.execution
            .as_ref()
            .and_then(|execution| execution.task_support.as_deref())
            == Some("required")
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Execution {
    task_support: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Listing {
    tools: Vec<ToolDefinition>,
    next_cursor: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Initialized {
    protocol_version: String,
    capabilities: Map<String, Value>,
    server_info: ServerInfo,
    instructions: Option<String>,
}

#[derive(Deserialize)]
struct ServerInfo {
    name: String,
    version: String,
}

type Output = FramedWrite<Box<dyn AsyncWrite + Unpin + Send>, LinesCodec>;
type Response = oneshot::Sender<Result<Value, McpError>>;

struct Wire {
    next_id: AtomicU64,
    pending: Mutex<BTreeMap<u64, Response>>,
    output: AsyncMutex<Option<Output>>,
    stop: CancellationToken,
    changed: watch::Sender<u64>,
    timeout: Duration,
}

impl Drop for Wire {
    fn drop(&mut self) {
        self.stop.cancel();
    }
}

struct Pending<'a> {
    wire: &'a Wire,
    id: u64,
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.wire
            .pending
            .lock()
            .expect("MCP pending requests")
            .remove(&self.id);
    }
}

impl Wire {
    async fn send(&self, message: Value, deadline: Duration) -> Result<(), McpError> {
        let send = async {
            let mut locked = self.output.lock().await;
            let output = locked.as_mut().ok_or_else(closed)?;
            output.send(message.to_string()).await.map_err(|_| closed())
        };
        let result = tokio::time::timeout(deadline, send).await;
        match result {
            Ok(Ok(())) => Ok(()),
            _ => {
                self.stop.cancel();
                Err(closed())
            }
        }
    }

    async fn request(
        &self,
        method: &str,
        operation: &str,
        params: Option<Value>,
        token: &CancellationToken,
    ) -> Result<Value, McpError> {
        if token.is_cancelled() {
            return Err(McpError::aborted());
        }
        if self.stop.is_cancelled() {
            return Err(McpError::new(
                "MCP_SERVER_UNAVAILABLE",
                "MCP server is disconnected",
            ));
        }
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, mut receiver) = oneshot::channel();
        self.pending
            .lock()
            .expect("MCP pending requests")
            .insert(id, sender);
        let _pending = Pending { wire: self, id };
        let mut message = json!({"jsonrpc":"2.0","id":id,"method":method});
        if let Some(params) = params {
            message["params"] = params;
        }
        self.send(message, self.timeout).await?;
        let (error, reason) = tokio::select! {
            biased;
            () = token.cancelled() => (McpError::aborted(), "tool call aborted"),
            () = self.stop.cancelled() => return Err(closed()),
            result = tokio::time::timeout(self.timeout, &mut receiver) => match result {
                Ok(Ok(value)) => return value.map_err(|error| {
                    if error.code == "MCP_REQUEST_FAILED" { McpError::request(operation, error.message) } else { error }
                }),
                Ok(Err(_)) => return Err(closed()),
                Err(_) => (McpError::new("MCP_TIMEOUT", format!("MCP {operation} failed: request timed out")), "request timed out"),
            },
        };
        let _ = self
            .send(
                json!({"jsonrpc":"2.0","method":"notifications/cancelled",
            "params":{"requestId":id,"reason":reason}}),
                self.timeout.min(Duration::from_secs(1)),
            )
            .await;
        Err(error)
    }
}

#[derive(Clone)]
pub struct Client {
    wire: Arc<Wire>,
    process: Arc<AsyncMutex<Option<Supervisor>>>,
    initialized: Arc<Initialized>,
    options: ClientOptions,
}

impl Client {
    pub async fn spawn(
        spec: StdioSpec,
        options: ClientOptions,
        cancellation: &CancellationToken,
    ) -> Result<Self, McpError> {
        if cancellation.is_cancelled() {
            return Err(McpError::aborted());
        }
        let env = merge_child_env(
            scrubbed_parent_env(),
            spec.env.into_iter().map(|(key, value)| (key, Some(value))),
        );
        let mut child = Command::new(spec.command)
            .args(spec.args)
            .current_dir(spec.cwd)
            .env_clear()
            .envs(env)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(|error| McpError::request("initialize", error.kind()))?;
        let input = child.stdout.take().expect("piped stdout");
        let output = child.stdin.take().expect("piped stdin");
        Self::open(input, output, Some(child), options, cancellation).await
    }

    pub async fn connect(
        input: impl AsyncRead + Unpin + Send + 'static,
        output: impl AsyncWrite + Unpin + Send + 'static,
        options: ClientOptions,
        cancellation: &CancellationToken,
    ) -> Result<Self, McpError> {
        Self::open(input, output, None, options, cancellation).await
    }

    async fn open(
        input: impl AsyncRead + Unpin + Send + 'static,
        output: impl AsyncWrite + Unpin + Send + 'static,
        child: Option<Child>,
        options: ClientOptions,
        cancellation: &CancellationToken,
    ) -> Result<Self, McpError> {
        let stop = CancellationToken::new();
        let (changed, _) = watch::channel(0);
        let wire = Arc::new(Wire {
            next_id: AtomicU64::new(0),
            pending: Mutex::new(BTreeMap::new()),
            output: AsyncMutex::new(Some(FramedWrite::new(Box::new(output), LinesCodec::new()))),
            stop: stop.clone(),
            changed,
            timeout: options.request_timeout,
        });
        let mut task = tokio::spawn(supervise(
            input,
            Arc::downgrade(&wire),
            stop,
            child,
            options.close_timeout,
        ));
        let handshake = async {
            let value = wire
                .request(
                    "initialize",
                    "initialize",
                    Some(json!({
                        "protocolVersion":PROTOCOL_VERSIONS[0],"capabilities":{},
                        "clientInfo":{"name":"dsh-mcp-client","version":"0.0.1"}
                    })),
                    cancellation,
                )
                .await?;
            let initialized: Initialized = serde_json::from_value(value)
                .map_err(|error| McpError::request("initialize", error))?;
            if !PROTOCOL_VERSIONS.contains(&initialized.protocol_version.as_str()) {
                return Err(McpError::request(
                    "initialize",
                    "server negotiated an unsupported protocol version",
                ));
            }
            if initialized
                .instructions
                .as_ref()
                .is_some_and(|text| text.len() > options.max_instruction_bytes)
            {
                return Err(McpError::new(
                    "MCP_INSTRUCTIONS_TOO_LARGE",
                    "MCP server instructions exceeded the configured byte limit",
                ));
            }
            wire.send(
                json!({"jsonrpc":"2.0", "method":"notifications/initialized"}),
                options.request_timeout,
            )
            .await?;
            Ok(initialized)
        };
        let result = tokio::select! {
            biased;
            () = cancellation.cancelled() => Err(McpError::aborted()),
            result = tokio::time::timeout(options.startup_timeout, handshake) => result.unwrap_or_else(|_| {
                Err(McpError::new("MCP_TIMEOUT", "MCP initialize timed out"))
            }),
        };
        match result {
            Ok(initialized) => Ok(Self {
                wire,
                process: Arc::new(AsyncMutex::new(Some(task))),
                initialized: Arc::new(initialized),
                options,
            }),
            Err(error) => {
                wire.stop.cancel();
                let _ = finish(&wire, &mut task, options.close_timeout).await;
                Err(error)
            }
        }
    }

    pub fn server_info(&self) -> (&str, &str) {
        (
            &self.initialized.server_info.name,
            &self.initialized.server_info.version,
        )
    }

    pub fn instructions(&self) -> Option<&str> {
        self.initialized.instructions.as_deref()
    }
    pub fn tool_changes(&self) -> watch::Receiver<u64> {
        self.wire.changed.subscribe()
    }
    pub fn is_closed(&self) -> bool {
        self.wire.stop.is_cancelled()
    }
    pub async fn closed(&self) {
        self.wire.stop.cancelled().await;
    }
    pub fn same_connection(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.wire, &other.wire)
    }

    pub async fn list_tools(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<Vec<ToolDefinition>, McpError> {
        if !self.initialized.capabilities.contains_key("tools") {
            return Ok(Vec::new());
        }
        let mut tools = Vec::new();
        let mut cursors = BTreeSet::new();
        let mut cursor = None;
        for _ in 0..MAX_LIST_PAGES {
            let value = self
                .wire
                .request(
                    "tools/list",
                    "tools/list",
                    cursor.take().map(|cursor| json!({"cursor":cursor})),
                    cancellation,
                )
                .await?;
            let page: Listing = serde_json::from_value(value).map_err(|error| {
                McpError::new(
                    "MCP_INVALID_RESULT",
                    format!("MCP tools/list failed: {error}"),
                )
            })?;
            tools.extend(page.tools);
            let Some(next) = page.next_cursor else {
                return Ok(tools);
            };
            if !cursors.insert(next.clone()) {
                return Err(McpError::request(
                    "tools/list",
                    "server returned a repeated pagination cursor",
                ));
            }
            cursor = Some(next);
        }
        Err(McpError::request(
            "tools/list",
            "server exceeded the pagination limit",
        ))
    }

    pub async fn call_tool(
        &self,
        name: &str,
        arguments: Map<String, Value>,
        cancellation: &CancellationToken,
    ) -> Result<Value, McpError> {
        self.wire
            .request(
                "tools/call",
                &format!("tool \"{name}\""),
                Some(json!({"name":name,"arguments":arguments})),
                cancellation,
            )
            .await
    }

    pub async fn close(&self) -> Result<(), McpError> {
        let mut task = self.process.lock().await;
        self.wire.stop.cancel();
        let result = match task.as_mut() {
            Some(task) => finish(&self.wire, task, self.options.close_timeout).await,
            None => Ok(()),
        };
        task.take();
        result
    }
}

async fn finish(wire: &Wire, task: &mut Supervisor, timeout: Duration) -> Result<(), McpError> {
    let finish = async {
        wire.output.lock().await.take();
        (&mut *task).await
    };
    match tokio::time::timeout(timeout, finish).await {
        Ok(Ok(Ok(()))) => Ok(()),
        Ok(_) => Err(McpError::new(
            "MCP_CONNECTION_CLOSED",
            "MCP transport cleanup failed",
        )),
        Err(_) => {
            task.abort();
            let _ = task.await;
            Err(McpError::new(
                "MCP_TIMEOUT",
                "MCP transport cleanup timed out",
            ))
        }
    }
}

async fn supervise(
    input: impl AsyncRead + Unpin,
    wire: Weak<Wire>,
    stop: CancellationToken,
    mut child: Option<Child>,
    cleanup: Duration,
) -> std::io::Result<()> {
    let mut frames = FramedRead::new(input, LinesCodec::new_with_max_length(FRAME_LIMIT));
    loop {
        tokio::select! {
            biased;
            () = stop.cancelled() => break,
            frame = frames.next() => {
                let Some(Ok(line)) = frame else { break; };
                let Ok(message) = serde_json::from_str::<Value>(&line) else { break; };
                if message.get("jsonrpc").and_then(Value::as_str) != Some("2.0") { break; }
                let Some(wire) = wire.upgrade() else { break; };
                if !dispatch(&wire, message).await { break; }
            }
            _ = async { child.as_mut().expect("child branch enabled").wait().await }, if child.is_some() => {
                child.take();
                break;
            }
        }
    }
    stop.cancel();
    if let Some(wire) = wire.upgrade() {
        wire.pending.lock().expect("MCP pending requests").clear();
        wire.output.lock().await.take();
    }
    if let Some(mut child) = child
        && tokio::time::timeout(cleanup / 2, child.wait())
            .await
            .is_err()
    {
        child.kill().await?;
    }
    Ok(())
}

async fn dispatch(wire: &Wire, message: Value) -> bool {
    if let Some(method) = message.get("method").and_then(Value::as_str) {
        if let Some(id) = message
            .get("id")
            .filter(|id| id.is_string() || id.is_number())
        {
            let reply = if method == "ping" {
                json!({"jsonrpc":"2.0","id":id,"result":{}})
            } else {
                json!({"jsonrpc":"2.0","id":id,"error":{"code":-32601,"message":"Method not found"}})
            };
            return wire
                .send(reply, wire.timeout.min(Duration::from_secs(1)))
                .await
                .is_ok();
        }
        if method == "notifications/tools/list_changed" {
            wire.changed
                .send_modify(|version| *version = version.wrapping_add(1));
        }
    } else if let Some(id) = message.get("id").and_then(Value::as_u64)
        && let Some(sender) = wire
            .pending
            .lock()
            .expect("MCP pending requests")
            .remove(&id)
    {
        let result = match (message.get("result"), message.get("error")) {
            (Some(result), None) => Ok(result.clone()),
            (None, Some(error))
                if error.get("code").is_some_and(Value::is_i64)
                    && error.get("message").is_some_and(Value::is_string) =>
            {
                Err(McpError::new(
                    "MCP_REQUEST_FAILED",
                    format!(
                        "JSON-RPC error {}: {}",
                        error["code"],
                        error["message"].as_str().unwrap_or_default()
                    ),
                ))
            }
            _ => Err(McpError::new(
                "MCP_INVALID_RESULT",
                "MCP server returned an invalid JSON-RPC response",
            )),
        };
        let _ = sender.send(result);
    }
    true
}

fn closed() -> McpError {
    McpError::new("MCP_CONNECTION_CLOSED", "MCP connection closed")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    async fn next(lines: &mut (impl AsyncRead + Unpin)) -> Value {
        let mut line = String::new();
        let bytes = BufReader::with_capacity(1, lines)
            .read_line(&mut line)
            .await
            .unwrap();
        assert_ne!(bytes, 0);
        serde_json::from_str(&line).unwrap()
    }

    async fn send(output: &mut (impl AsyncWrite + Unpin), message: Value) {
        output
            .write_all(format!("{message}\n").as_bytes())
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn newline_handshake_pagination_calls_notifications_and_cancellation() {
        tokio::time::timeout(Duration::from_secs(5), async {
            let (server, client) = tokio::io::duplex(8192);
            let (mut server_in, mut server_out) = tokio::io::split(server);
            let (client_in, client_out) = tokio::io::split(client);
            let cancel_call = CancellationToken::new();
            let server = async {
                let hello = next(&mut server_in).await;
                assert_eq!(hello["method"], "initialize");
                assert_eq!(hello["params"]["clientInfo"]["name"], "dsh-mcp-client");
                send(&mut server_out, json!({"jsonrpc":"2.0","id":hello["id"],"result":{
                    "protocolVersion":"2024-11-05", "capabilities":{"tools":{}},
                    "serverInfo":{"name":"fixture","version":"1"}
                }})).await;
                assert_eq!(next(&mut server_in).await["method"], "notifications/initialized");
                let list = next(&mut server_in).await;
                assert_eq!(list["method"], "tools/list");
                send(&mut server_out, json!({"jsonrpc":"2.0","id":list["id"],
                    "result":{"tools":[{"name":"echo","inputSchema":{"type":"object"}}],"nextCursor":"page2"}})).await;
                let list = next(&mut server_in).await;
                assert_eq!(list["params"]["cursor"], "page2");
                send(&mut server_out, json!({"jsonrpc":"2.0","id":list["id"],"result":{"tools":[]}})).await;
                send(&mut server_out, json!({"jsonrpc":"2.0","method":"notifications/tools/list_changed"})).await;
                let call = next(&mut server_in).await;
                assert_eq!(call["params"]["name"], "echo");
                send(&mut server_out, json!({"jsonrpc":"2.0","id":call["id"],"result":{"content":[]}})).await;
                let call = next(&mut server_in).await;
                send(&mut server_out, json!({"jsonrpc":"2.0","id":call["id"],"error":{"code":-32602,"message":"bad argument"}})).await;
                let call = next(&mut server_in).await;
                cancel_call.cancel();
                let notification = next(&mut server_in).await;
                assert_eq!(notification["method"], "notifications/cancelled");
                assert_eq!(notification["params"]["requestId"], call["id"]);
            };
            let work = async {
                let token = CancellationToken::new();
                let client = Client::connect(client_in, client_out, ClientOptions::default(), &token).await.unwrap();
                let mut notifications = client.tool_changes();
                assert_eq!(client.server_info(), ("fixture", "1"));
                assert_eq!(client.instructions(), None);
                assert_eq!(client.list_tools(&token).await.unwrap()[0].name, "echo");
                notifications.changed().await.unwrap();
                assert_eq!(client.call_tool("echo", Map::new(), &token).await.unwrap(), json!({"content":[]}));
                let error = client.call_tool("echo", Map::new(), &token).await.unwrap_err();
                assert_eq!(error.code, "MCP_REQUEST_FAILED");
                assert_eq!(error.message, "MCP tool \"echo\" failed: JSON-RPC error -32602: bad argument");
                assert_eq!(client.call_tool("echo", Map::new(), &cancel_call).await.unwrap_err().code, "ABORTED");
                client.close().await.unwrap();
            };
            tokio::join!(server, work);
        }).await.unwrap();
    }
}
