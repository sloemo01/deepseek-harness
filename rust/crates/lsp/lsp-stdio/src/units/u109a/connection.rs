use super::{FrameDecoder, encode_message};
use dsh_lsp_lsp::units::u111a::{CancellationToken, LspError};
use dsh_subprocess_subprocess::units::u111c::{
    InteractiveChild, InteractiveRead, InteractiveWrite, ManagedProcess,
};
use serde_json::{Value, json};
use std::{
    sync::{
        Arc, Mutex, Weak,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::{Mutex as AsyncMutex, oneshot},
    task::JoinHandle,
    time::timeout,
};

type Reply = oneshot::Sender<Result<Value, LspError>>;

pub(super) struct Connection {
    next: AtomicU64,
    pending: Mutex<Option<(u64, Reply)>>,
    stdin: AsyncMutex<Option<InteractiveWrite>>,
    process: Arc<dyn ManagedProcess>,
    tasks: AsyncMutex<Vec<JoinHandle<()>>>,
    stop: CancellationToken,
    failure: Mutex<Option<LspError>>,
    write_timeout: Duration,
    max_message_bytes: usize,
}

impl Drop for Connection {
    fn drop(&mut self) {
        self.process.terminate();
        self.stop.cancel();
    }
}

impl Connection {
    pub fn new(
        child: InteractiveChild,
        configuration: Value,
        write_timeout: Duration,
        max_message_bytes: usize,
    ) -> Arc<Self> {
        let stop = CancellationToken::new();
        let connection = Arc::new(Self {
            next: AtomicU64::new(1),
            pending: Mutex::new(None),
            stdin: AsyncMutex::new(Some(child.stdin)),
            process: child.process,
            tasks: AsyncMutex::new(Vec::new()),
            stop: stop.clone(),
            failure: Mutex::new(None),
            write_timeout,
            max_message_bytes,
        });
        let reader = tokio::spawn(read(
            child.stdout,
            Arc::downgrade(&connection),
            stop.clone(),
            configuration,
            max_message_bytes,
        ));
        let stderr = tokio::spawn(async move {
            let mut stderr = child.stderr;
            let mut sink = tokio::io::sink();
            tokio::select! {
                () = stop.cancelled() => {},
                _ = tokio::io::copy(&mut stderr, &mut sink) => {},
            }
        });
        connection
            .tasks
            .try_lock()
            .expect("new LSP connection tasks")
            .extend([reader, stderr]);
        connection
    }

    pub fn is_closed(&self) -> bool {
        self.stop.is_cancelled()
    }

    pub fn terminate(&self) {
        self.stop.cancel();
        self.process.terminate();
    }

    fn failure(&self) -> LspError {
        let error = self.failure.lock().expect("LSP connection failure");
        error.as_ref().map_or_else(exited, |error| {
            LspError::new(error.code, error.message.clone())
        })
    }

    fn fail(&self, error: LspError) {
        self.failure
            .lock()
            .expect("LSP connection failure")
            .get_or_insert(error);
        self.stop.cancel();
    }

    async fn send(&self, message: Value) -> Result<(), LspError> {
        let bytes = encode_message(&message);
        let body_len = bytes
            .splitn(2, |byte| *byte == b'\n')
            .nth(1)
            .map_or(0, |rest| rest.len().saturating_sub(2));
        if body_len > self.max_message_bytes {
            return Err(LspError::new(
                "LSP_MESSAGE_TOO_LARGE",
                "LSP request exceeds the message byte limit",
            ));
        }
        let write = async {
            let mut locked = self.stdin.lock().await;
            let stdin = locked.as_mut().ok_or_else(exited)?;
            stdin.write_all(&bytes).await.map_err(|error| {
                LspError::new(
                    "LSP_SERVER_EXITED",
                    format!("language server stopped accepting input: {error}"),
                )
            })?;
            stdin.flush().await.map_err(|error| {
                LspError::new(
                    "LSP_SERVER_EXITED",
                    format!("language server stopped accepting input: {error}"),
                )
            })
        };
        let result = tokio::select! {
            biased;
            () = self.stop.cancelled() => return Err(self.failure()),
            completed = timeout(self.write_timeout, write) => completed.unwrap_or_else(|_| Err(
                LspError::new("LSP_SERVER_EXITED", "language server stdin write timed out"))),
        };
        if let Err(error) = &result {
            self.fail(LspError::new(error.code, error.message.clone()));
        }
        result
    }

    pub async fn notify(&self, method: &str, params: Value) -> Result<(), LspError> {
        self.send(json!({"jsonrpc":"2.0","method":method,"params":params}))
            .await
    }

    pub async fn request(
        &self,
        method: &str,
        params: Value,
        token: &CancellationToken,
        budget: Duration,
        cancel_grace: Duration,
        timeout_code: &'static str,
    ) -> Result<Value, LspError> {
        if token.is_cancelled() {
            return Err(aborted());
        }
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (reply, mut response) = oneshot::channel();
        {
            let mut pending = self.pending.lock().expect("LSP pending response");
            assert!(
                pending.is_none(),
                "LSP requests are serialized by the workspace"
            );
            *pending = Some((id, reply));
        }
        let _pending = Pending(self);
        let expires = tokio::time::Instant::now() + budget;
        let send = self.send(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}));
        let timed_out =
            || LspError::new(timeout_code, format!("language server {method} timed out"));
        let sent = tokio::select! {
            biased;
            () = token.cancelled() => Err(aborted()),
            result = tokio::time::timeout_at(expires, send) => result.unwrap_or_else(|_| Err(timed_out())),
        };
        if let Err(error) = sent {
            self.fail(LspError::new(error.code, error.message.clone()));
            return Err(error);
        }
        let reason = tokio::select! {
            biased;
            () = token.cancelled() => aborted(),
            result = &mut response => return normalize_reply(method, result.unwrap_or_else(|_| Err(self.failure()))),
            () = self.stop.cancelled() => return Err(self.failure()),
            () = tokio::time::sleep_until(expires) => timed_out(),
        };
        let settle = async {
            self.notify("$/cancelRequest", json!({"id":id})).await?;
            let _ = (&mut response).await;
            Ok::<_, LspError>(())
        };
        if !matches!(timeout(cancel_grace, settle).await, Ok(Ok(()))) {
            self.fail(LspError::new(reason.code, reason.message.clone()));
        }
        Err(reason)
    }

    pub async fn finish(&self) -> Result<(), LspError> {
        self.terminate();
        self.stdin.lock().await.take();
        let result = self.process.wait().await.map_err(|error| {
            LspError::new(
                "LSP_SPAWN_FAILED",
                format!("language server process failed: {error}"),
            )
        });
        let mut tasks = self.tasks.lock().await;
        for task in tasks.iter_mut() {
            let _ = task.await;
        }
        tasks.clear();
        result.map(|_| ())
    }

    pub async fn wait(&self) {
        let _ = self.process.wait().await;
    }
}

struct Pending<'a>(&'a Connection);
impl Drop for Pending<'_> {
    fn drop(&mut self) {
        self.0.pending.lock().expect("LSP pending response").take();
    }
}

fn normalize_reply(method: &str, value: Result<Value, LspError>) -> Result<Value, LspError> {
    value.map_err(|error| {
        if error.code == "LSP_SERVER_ERROR" {
            LspError::new(
                error.code,
                format!(
                    "language server rejected {method} with JSON-RPC error{}",
                    error.message
                ),
            )
        } else {
            error
        }
    })
}

async fn read(
    mut stdout: InteractiveRead,
    connection: Weak<Connection>,
    stop: CancellationToken,
    configuration: Value,
    max_message_bytes: usize,
) {
    let mut decoder = FrameDecoder::new(max_message_bytes);
    let mut buffer = [0; 8192];
    let result = async {
        loop {
            let count = stdout.read(&mut buffer).await.map_err(|_| exited())?;
            if count == 0 {
                return Err(exited());
            }
            for message in decoder
                .push(&buffer[..count])
                .map_err(|error| LspError::new(error.code, error.message))?
            {
                let Some(connection) = connection.upgrade() else {
                    return Ok(());
                };
                dispatch(&connection, message, &configuration).await?;
            }
        }
    };
    tokio::select! {
        biased;
        () = stop.cancelled() => {},
        result = result => if let Err(error) = result
            && let Some(connection) = connection.upgrade() { connection.fail(error); },
    }
}

async fn dispatch(
    connection: &Connection,
    message: Value,
    configuration: &Value,
) -> Result<(), LspError> {
    if message["jsonrpc"] != "2.0" {
        return Err(LspError::new(
            "LSP_PROTOCOL_ERROR",
            "language server sent an invalid JSON-RPC envelope",
        ));
    }
    let id = &message["id"];
    if let Some(method) = message["method"].as_str() {
        if id.is_number() || id.is_string() {
            let payload = match method {
                "workspace/configuration" => {
                    let count = message["params"]["items"].as_array().map_or(0, Vec::len);
                    json!({"result":vec![configuration; count]})
                }
                "window/workDoneProgress/create"
                | "client/registerCapability"
                | "client/unregisterCapability" => json!({"result":null}),
                "workspace/applyEdit" => {
                    json!({"error":{"code":-32601,"message":"workspace/applyEdit is not permitted by this host"}})
                }
                _ => {
                    json!({"error":{"code":-32601,"message":format!("unsupported server request: {method}")}})
                }
            };
            let mut response = payload;
            response["jsonrpc"] = json!("2.0");
            response["id"] = id.clone();
            return connection.send(response).await;
        }
        return Ok(());
    }
    if let Some(id) = id.as_u64() {
        let mut pending = connection.pending.lock().expect("LSP pending response");
        if pending
            .as_ref()
            .is_some_and(|(expected, _)| *expected == id)
            && let Some((_, reply)) = pending.take()
        {
            let error = message.get("error");
            let result = match (message.get("result"), error) {
                (Some(result), None) => Ok(result.clone()),
                (None, Some(error)) => {
                    let code = error["code"]
                        .as_i64()
                        .map_or(String::new(), |code| format!(" {code}"));
                    let detail = error["message"].as_str().unwrap_or("unknown error");
                    Err(LspError::new(
                        "LSP_SERVER_ERROR",
                        format!("{code}: {detail}"),
                    ))
                }
                _ => Err(LspError::new(
                    "LSP_PROTOCOL_ERROR",
                    "language server sent an invalid JSON-RPC response",
                )),
            };
            let _ = reply.send(result);
        }
    }
    Ok(())
}

pub(super) fn aborted() -> LspError {
    LspError::new("ABORTED", "tool call aborted")
}
fn exited() -> LspError {
    LspError::new("LSP_SERVER_EXITED", "language server exited")
}
