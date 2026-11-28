//! Newline-delimited JSON-RPC stdio transport used by local MCP servers.
//!
//! MCP stdio carries one complete JSON-RPC message per line. The transport
//! owns the child process, consumes both stdout and stderr continuously so a
//! chatty server cannot deadlock on a full pipe, correlates responses by id,
//! closes every outstanding request at process EOF, and keeps a bounded stderr
//! tail for actionable transport failures.

use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, Command};
use tokio::sync::{Mutex, oneshot};
use tokio::task::JoinHandle;

const STDERR_TAIL_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct JsonRpcErrorResponse {
    pub code: i64,
    pub message: String,
    pub data: Option<Value>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum JsonRpcFailure {
    Transport(String),
    Server(JsonRpcErrorResponse),
    MissingResponse,
    Closed,
    Timeout { timeout_ms: u64 },
}

impl std::fmt::Display for JsonRpcFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Transport(message) => write!(f, "{message}"),
            Self::Server(error) => write!(f, "MCP server error {}: {}", error.code, error.message),
            Self::MissingResponse => write!(f, "MCP response had no result or error"),
            Self::Closed => write!(f, "MCP stdio transport closed"),
            Self::Timeout { timeout_ms } => write!(f, "MCP request timed out after {timeout_ms} ms"),
        }
    }
}

impl std::error::Error for JsonRpcFailure {}

struct SharedState {
    pending: Mutex<HashMap<u64, oneshot::Sender<Result<Value, JsonRpcFailure>>>>,
    stderr_tail: Mutex<Vec<u8>>,
}

pub struct StdioJsonRpc {
    child: Child,
    stdin: Arc<Mutex<ChildStdin>>,
    next_id: AtomicU64,
    shared: Arc<SharedState>,
    reader_task: JoinHandle<()>,
    stderr_task: JoinHandle<()>,
}

impl StdioJsonRpc {
    /// Spawn a stdio MCP server. The supplied environment is authoritative;
    /// callers pass the canonical scrubbed parent environment plus the
    /// server-specific entries.
    pub async fn spawn(
        command: impl AsRef<Path>,
        args: &[String],
        env: &BTreeMap<String, String>,
        cwd: Option<&Path>,
    ) -> io::Result<Self> {
        let mut process = Command::new(command.as_ref());
        process
            .args(args)
            .env_clear()
            .envs(env)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        if let Some(cwd) = cwd {
            process.current_dir(cwd);
        }
        let mut child = process.spawn()?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("child stdin was not piped"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| io::Error::other("child stdout was not piped"))?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| io::Error::other("child stderr was not piped"))?;
        let shared = Arc::new(SharedState {
            pending: Mutex::new(HashMap::new()),
            stderr_tail: Mutex::new(Vec::new()),
        });
        let reader_shared = shared.clone();
        let reader_task = tokio::spawn(async move {
            let mut lines = BufReader::new(stdout).lines();
            loop {
                match lines.next_line().await {
                    Ok(Some(line)) if !line.trim().is_empty() => {
                        Self::handle_stdout_line(&reader_shared, &line).await;
                    }
                    Ok(Some(_)) => {}
                    Ok(None) | Err(_) => break,
                }
            }
            let mut pending = reader_shared.pending.lock().await;
            for (_, sender) in pending.drain() {
                let _ = sender.send(Err(JsonRpcFailure::Closed));
            }
        });
        let stderr_shared = shared.clone();
        let stderr_task = tokio::spawn(async move {
            let mut stderr = stderr;
            let mut chunk = [0u8; 8192];
            loop {
                match stderr.read(&mut chunk).await {
                    Ok(0) | Err(_) => break,
                    Ok(count) => {
                        let mut tail = stderr_shared.stderr_tail.lock().await;
                        tail.extend_from_slice(&chunk[..count]);
                        if tail.len() > STDERR_TAIL_BYTES {
                            let excess = tail.len() - STDERR_TAIL_BYTES;
                            tail.drain(..excess);
                        }
                    }
                }
            }
        });
        Ok(Self {
            child,
            stdin: Arc::new(Mutex::new(stdin)),
            next_id: AtomicU64::new(1),
            shared,
            reader_task,
            stderr_task,
        })
    }

    async fn handle_stdout_line(shared: &Arc<SharedState>, line: &str) {
        let Ok(message) = serde_json::from_str::<Value>(line) else {
            return;
        };
        let Some(id) = message.get("id").and_then(Value::as_u64) else {
            return;
        };
        let sender = shared.pending.lock().await.remove(&id);
        let Some(sender) = sender else {
            return;
        };
        let result = if let Some(error) = message.get("error") {
            Err(JsonRpcFailure::Server(JsonRpcErrorResponse {
                code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
                message: error
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("MCP server error")
                    .to_owned(),
                data: error.get("data").cloned(),
            }))
        } else if let Some(result) = message.get("result") {
            Ok(result.clone())
        } else {
            Err(JsonRpcFailure::MissingResponse)
        };
        let _ = sender.send(result);
    }

    async fn send_request(
        &self,
        method: &str,
        params: Option<Value>,
    ) -> Result<(u64, oneshot::Receiver<Result<Value, JsonRpcFailure>>), JsonRpcFailure> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (sender, receiver) = oneshot::channel();
        self.shared.pending.lock().await.insert(id, sender);
        let message = match params {
            Some(params) => json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}),
            None => json!({"jsonrpc":"2.0","id":id,"method":method}),
        };
        let mut line = serde_json::to_string(&message)
            .map_err(|error| JsonRpcFailure::Transport(error.to_string()))?;
        line.push('\n');
        let mut stdin = self.stdin.lock().await;
        if let Err(error) = stdin.write_all(line.as_bytes()).await {
            self.shared.pending.lock().await.remove(&id);
            return Err(JsonRpcFailure::Transport(format!(
                "could not write to MCP server stdin: {error}"
            )));
        }
        if let Err(error) = stdin.flush().await {
            self.shared.pending.lock().await.remove(&id);
            return Err(JsonRpcFailure::Transport(format!(
                "could not flush MCP server stdin: {error}"
            )));
        }
        drop(stdin);
        Ok((id, receiver))
    }

    /// Send one JSON-RPC request and await its correlated response.
    pub async fn request(
        &self,
        method: &str,
        params: Option<Value>,
    ) -> Result<Value, JsonRpcFailure> {
        let (_id, receiver) = self.send_request(method, params).await?;
        receiver.await.unwrap_or(Err(JsonRpcFailure::Closed))
    }

    /// Request with a hard per-call timeout. A timed-out id is unregistered so
    /// a late response is ignored rather than corrupting a later caller.
    pub async fn request_with_timeout(
        &self,
        method: &str,
        params: Option<Value>,
        timeout: Duration,
    ) -> Result<Value, JsonRpcFailure> {
        let (id, receiver) = self.send_request(method, params).await?;
        match tokio::time::timeout(timeout, receiver).await {
            Ok(result) => result.unwrap_or(Err(JsonRpcFailure::Closed)),
            Err(_) => {
                self.shared.pending.lock().await.remove(&id);
                Err(JsonRpcFailure::Timeout {
                    timeout_ms: timeout.as_millis() as u64,
                })
            }
        }
    }

    /// Bounded stderr tail observed while the server ran.
    pub async fn stderr_tail(&self) -> String {
        String::from_utf8_lossy(&self.shared.stderr_tail.lock().await).into_owned()
    }

    /// Close the transport by terminating the child and awaiting pipe quiescence.
    pub async fn close(mut self) {
        let _ = self.child.start_kill();
        let _ = self.child.wait().await;
        self.reader_task.abort();
        self.stderr_task.abort();
    }
}

/// High-level MCP methods over one stdio transport.
pub struct StdioMcpConnection {
    rpc: StdioJsonRpc,
    tool_timeout: Duration,
}

impl StdioMcpConnection {
    pub fn new(rpc: StdioJsonRpc, tool_timeout: Duration) -> Self {
        Self { rpc, tool_timeout }
    }

    /// Perform the MCP initialize handshake and return the server result.
    pub async fn initialize(
        &self,
        client_name: &str,
        client_version: &str,
        protocol_version: &str,
    ) -> Result<Value, JsonRpcFailure> {
        self.rpc
            .request(
                "initialize",
                Some(json!({
                    "protocolVersion": protocol_version,
                    "capabilities": {},
                    "clientInfo": {"name": client_name, "version": client_version},
                })),
            )
            .await
    }

    /// Fetch one or every `tools/list` page. Cursor values are opaque and are
    /// forwarded unchanged.
    pub async fn list_tools(&self, cursor: Option<&str>) -> Result<Value, JsonRpcFailure> {
        self.rpc
            .request(
                "tools/list",
                cursor.map(|cursor| json!({"cursor": cursor})),
            )
            .await
    }

    /// Call a raw server-local tool name with exact JSON arguments.
    pub async fn call_tool(
        &self,
        raw_name: &str,
        arguments: Value,
        timeout: Option<Duration>,
    ) -> Result<Value, JsonRpcFailure> {
        self.rpc
            .request_with_timeout(
                "tools/call",
                Some(json!({"name": raw_name, "arguments": arguments})),
                timeout.unwrap_or(self.tool_timeout),
            )
            .await
    }

    pub async fn stderr_tail(&self) -> String {
        self.rpc.stderr_tail().await
    }

    pub async fn close(self) {
        self.rpc.close().await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    async fn spawn_python(script: &str) -> StdioJsonRpc {
        StdioJsonRpc::spawn(
            "python3",
            &["-u".to_owned(), "-c".to_owned(), script.to_owned()],
            &BTreeMap::new(),
            None,
        )
        .await
        .unwrap()
    }

    #[tokio::test]
    async fn response_is_correlated_by_id() {
        let rpc = spawn_python(
            "import sys,json\nfor line in sys.stdin:\n m=json.loads(line); print(json.dumps({'jsonrpc':'2.0','id':m['id'],'result':{'echo':m['method']}}),flush=True)",
        )
        .await;
        let result = rpc.request("tools/list", None).await.unwrap();
        assert_eq!(result["echo"], "tools/list");
        rpc.close().await;
    }

    #[tokio::test]
    async fn server_error_preserves_code_message_and_data() {
        let rpc = spawn_python(
            "import sys,json\nfor line in sys.stdin:\n m=json.loads(line); print(json.dumps({'jsonrpc':'2.0','id':m['id'],'error':{'code':-32001,'message':'bad','data':{'x':1}}}),flush=True)",
        )
        .await;
        let error = rpc.request("tools/call", None).await.unwrap_err();
        assert_eq!(
            error,
            JsonRpcFailure::Server(JsonRpcErrorResponse {
                code: -32001,
                message: "bad".into(),
                data: Some(json!({"x":1})),
            })
        );
        rpc.close().await;
    }
}
