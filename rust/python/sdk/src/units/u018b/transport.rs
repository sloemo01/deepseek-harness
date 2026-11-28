use dsh_prelude::{
    serde::{Deserialize, Serialize, de::DeserializeOwned},
    serde_json::{self, Map, Value, json},
    tokio::{
        self,
        io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader},
        sync::{Mutex as AsyncMutex, mpsc, oneshot},
        task::JoinHandle,
    },
    uuid::Uuid,
};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Debug, thiserror::Error, Clone)]
pub enum SdkError {
    #[error("transport closed: {0}")]
    Closed(String),
    #[error("{method} timed out waiting for DeepSeek Harness runtime{diagnostics}")]
    Timeout { method: String, diagnostics: String },
    #[error("JSON-RPC error {code:?}: {message}")]
    Rpc {
        code: Option<i64>,
        message: String,
        data: Value,
    },
    #[error("invalid SDK frame: {0}")]
    Protocol(String),
}

#[derive(Clone, Debug, Hash, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RequestId {
    Text(String),
    Number(i64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct IncomingRequest {
    pub id: RequestId,
    pub method: String,
    pub payload: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Notification {
    pub method: String,
    pub payload: Map<String, Value>,
}

type Reply = oneshot::Sender<Result<Value, SdkError>>;

struct State {
    closed: Option<SdkError>,
    pending: HashMap<RequestId, Reply>,
    events: Option<(
        mpsc::UnboundedSender<Notification>,
        mpsc::UnboundedSender<IncomingRequest>,
    )>,
    stderr: VecDeque<String>,
}

enum WriteFrame {
    Json(Vec<u8>, oneshot::Sender<Result<(), SdkError>>),
    Close,
}

struct Inner {
    state: Mutex<State>,
    writer: mpsc::Sender<WriteFrame>,
    notifications: AsyncMutex<mpsc::UnboundedReceiver<Notification>>,
    requests: AsyncMutex<mpsc::UnboundedReceiver<IncomingRequest>>,
}

#[derive(Clone)]
pub struct Client(Arc<Inner>);

impl Client {
    pub(super) fn attach(
        input: impl AsyncRead + Send + Unpin + 'static,
        output: impl AsyncWrite + Send + Unpin + 'static,
        stderr: impl AsyncRead + Send + Unpin + 'static,
    ) -> (Self, Vec<JoinHandle<()>>) {
        let (writer, outgoing) = mpsc::channel(32);
        let (notification_tx, notifications) = mpsc::unbounded_channel();
        let (request_tx, requests) = mpsc::unbounded_channel();
        let client = Self(Arc::new(Inner {
            state: Mutex::new(State {
                closed: None,
                pending: HashMap::new(),
                events: Some((notification_tx, request_tx)),
                stderr: VecDeque::new(),
            }),
            writer,
            notifications: AsyncMutex::new(notifications),
            requests: AsyncMutex::new(requests),
        }));
        let tasks = vec![
            tokio::spawn(client.clone().reader(input)),
            tokio::spawn(client.clone().writer(output, outgoing)),
            tokio::spawn(client.clone().stderr(stderr)),
        ];
        (client, tasks)
    }

    pub async fn request<T: DeserializeOwned>(
        &self,
        method: &str,
        params: Option<Map<String, Value>>,
        deadline: Option<Duration>,
    ) -> Result<T, SdkError> {
        let id = RequestId::Text(Uuid::new_v4().to_string());
        let (reply, receiver) = oneshot::channel();
        {
            let mut state = self.0.state.lock().unwrap();
            if let Some(error) = &state.closed {
                return Err(error.clone());
            }
            state.pending.insert(id.clone(), reply);
        }
        let _pending = PendingRequest {
            client: self,
            id: id.clone(),
        };
        let mut frame = call(method, params);
        frame["id"] = json!(id);
        let operation = async {
            self.send(frame).await?;
            let value = receiver.await.map_err(|_| self.closed())??;
            serde_json::from_value(value).map_err(|error| SdkError::Protocol(error.to_string()))
        };
        match deadline {
            Some(deadline) => tokio::time::timeout(deadline, operation)
                .await
                .map_err(|_| SdkError::Timeout {
                    method: method.to_owned(),
                    diagnostics: diagnostics(&self.0.state.lock().unwrap()),
                })?,
            None => operation.await,
        }
    }

    pub async fn notify(
        &self,
        method: &str,
        params: Option<Map<String, Value>>,
    ) -> Result<(), SdkError> {
        self.send(call(method, params)).await
    }

    pub async fn next_notification(&self) -> Result<Notification, SdkError> {
        self.0
            .notifications
            .lock()
            .await
            .recv()
            .await
            .ok_or_else(|| self.closed())
    }

    pub async fn next_request(&self) -> Result<IncomingRequest, SdkError> {
        self.0
            .requests
            .lock()
            .await
            .recv()
            .await
            .ok_or_else(|| self.closed())
    }

    pub async fn respond(&self, id: &RequestId, result: Value) -> Result<(), SdkError> {
        self.send(json!({"jsonrpc": "2.0", "id": id, "result": result}))
            .await
    }

    pub async fn respond_error(
        &self,
        id: &RequestId,
        code: i64,
        message: &str,
        data: Option<Value>,
    ) -> Result<(), SdkError> {
        let mut error = json!({"code": code, "message": message});
        if let Some(data) = data {
            error["data"] = data;
        }
        self.send(json!({"jsonrpc": "2.0", "id": id, "error": error}))
            .await
    }

    async fn send(&self, frame: Value) -> Result<(), SdkError> {
        if let Some(error) = &self.0.state.lock().unwrap().closed {
            return Err(error.clone());
        }
        let mut bytes =
            serde_json::to_vec(&frame).map_err(|err| SdkError::Protocol(err.to_string()))?;
        bytes.push(b'\n');
        let (written, waiter) = oneshot::channel();
        self.0
            .writer
            .send(WriteFrame::Json(bytes, written))
            .await
            .map_err(|_| self.closed())?;
        waiter.await.map_err(|_| self.closed())?
    }

    async fn reader(self, input: impl AsyncRead + Unpin) {
        let mut reader = BufReader::new(input);
        let mut bytes = Vec::new();
        loop {
            match reader.read_until(b'\n', &mut bytes).await {
                Ok(0) => {
                    self.disconnect("DeepSeek Harness runtime closed stdout");
                    return;
                }
                Ok(_) => {
                    if let Ok(frame) = serde_json::from_slice::<Value>(&bytes) {
                        self.receive(frame);
                    }
                    bytes.clear();
                }
                Err(error) => {
                    self.disconnect(&format!("reading DeepSeek Harness stdout failed: {error}"));
                    return;
                }
            }
        }
    }

    fn receive(&self, mut frame: Value) {
        if !frame.is_object() {
            return;
        }
        let id = serde_json::from_value::<RequestId>(frame["id"].take()).ok();
        let method = frame["method"].as_str().map(str::to_owned);
        let mut state = self.0.state.lock().unwrap();
        let Some((notifications, requests)) = &state.events else {
            return;
        };
        let payload = || {
            frame
                .get("params")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default()
        };
        match (id, method) {
            (Some(id), Some(method)) => {
                let _ = requests.send(IncomingRequest {
                    id,
                    method,
                    payload: payload(),
                });
            }
            (None, Some(method)) => {
                let _ = notifications.send(Notification {
                    method,
                    payload: payload(),
                });
            }
            (Some(id), None) => {
                if let Some(reply) = state.pending.remove(&id) {
                    let error = &mut frame["error"];
                    let result = if error.is_object() {
                        Err(SdkError::Rpc {
                            code: error["code"].as_i64(),
                            message: error["message"]
                                .as_str()
                                .unwrap_or("JSON-RPC error")
                                .to_owned(),
                            data: error["data"].take(),
                        })
                    } else {
                        Ok(frame["result"].take())
                    };
                    let _ = reply.send(result);
                }
            }
            (None, None) => {}
        }
    }

    async fn writer(
        self,
        mut output: impl AsyncWrite + Unpin,
        mut outgoing: mpsc::Receiver<WriteFrame>,
    ) {
        while let Some(WriteFrame::Json(bytes, written)) = outgoing.recv().await {
            let result = async {
                output.write_all(&bytes).await?;
                output.flush().await
            }
            .await;
            if let Err(error) = result {
                self.disconnect(&format!("writing DeepSeek Harness stdin failed: {error}"));
                let _ = written.send(Err(self.closed()));
                break;
            }
            let _ = written.send(Ok(()));
        }
        let _ = output.shutdown().await;
    }

    async fn stderr(self, input: impl AsyncRead + Unpin) {
        let mut reader = BufReader::new(input).lines();
        while let Ok(Some(line)) = reader.next_line().await {
            dsh_prelude::tracing::debug!(target: "deepseek_harness::runtime", "{line}");
            let mut state = self.0.state.lock().unwrap();
            if state.stderr.len() == 400 {
                state.stderr.pop_front();
            }
            state.stderr.push_back(line);
        }
    }

    pub(super) async fn close_input(&self) {
        let _ = self.0.writer.send(WriteFrame::Close).await;
    }

    pub(super) fn disconnect(&self, reason: &str) {
        let mut state = self.0.state.lock().unwrap();
        if state.closed.is_none() {
            let error = SdkError::Closed(format!("{reason}{}", diagnostics(&state)));
            state.closed = Some(error.clone());
            state.events.take();
            for (_, reply) in state.pending.drain() {
                let _ = reply.send(Err(error.clone()));
            }
        }
    }

    fn closed(&self) -> SdkError {
        self.0
            .state
            .lock()
            .unwrap()
            .closed
            .clone()
            .unwrap_or_else(|| SdkError::Closed("DeepSeek Harness runtime disconnected".into()))
    }
}

fn call(method: &str, params: Option<Map<String, Value>>) -> Value {
    let mut frame = json!({"jsonrpc": "2.0", "method": method});
    if let Some(params) = params {
        frame["params"] = Value::Object(params);
    }
    frame
}

fn diagnostics(state: &State) -> String {
    if state.stderr.is_empty() {
        String::new()
    } else {
        format!(
            "\nstderr tail:\n{}",
            state
                .stderr
                .iter()
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join("\n")
        )
    }
}

struct PendingRequest<'a> {
    client: &'a Client,
    id: RequestId,
}

impl Drop for PendingRequest<'_> {
    fn drop(&mut self) {
        self.client.0.state.lock().unwrap().pending.remove(&self.id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn replies_notifications_and_incoming_calls_share_stdio_without_consuming_one_another() {
        let (client_side, server_side) = tokio::io::duplex(4096);
        let (input, output) = tokio::io::split(client_side);
        let (server_input, mut server_output) = tokio::io::split(server_side);
        let (client, tasks) = Client::attach(input, output, tokio::io::empty());
        let server = async move {
            let mut lines = BufReader::new(server_input).lines();
            let request: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            let frames = [
                json!({"jsonrpc":"2.0","method":"session.status","params":{"status":"running"}}),
                json!({"jsonrpc":"2.0","id":12,"method":"approval/request"}),
                json!({"jsonrpc":"2.0","id":request["id"],"result": {"messageId":"sample"}}),
            ];
            server_output
                .write_all(b"non-protocol stdout\n")
                .await
                .unwrap();
            for frame in frames {
                server_output
                    .write_all(format!("{frame}\n").as_bytes())
                    .await
                    .unwrap();
            }
            let approval: Value =
                serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
            assert_eq!(
                approval,
                json!({"jsonrpc":"2.0","id":12,"result":{"outcome":"rejected"}})
            );
        };
        let consume = async {
            let receipt: Value = client.request("session/prompt", None, None).await.unwrap();
            assert_eq!(receipt, json!({"messageId":"sample"}));
            assert_eq!(
                client.next_notification().await.unwrap().method,
                "session.status"
            );
            let call = client.next_request().await.unwrap();
            client
                .respond(&call.id, json!({"outcome":"rejected"}))
                .await
                .unwrap();
        };
        tokio::time::timeout(Duration::from_secs(2), async {
            tokio::join!(server, consume)
        })
        .await
        .unwrap();
        assert!(matches!(
            client.next_request().await,
            Err(SdkError::Closed(_))
        ));
        client.close_input().await;
        for task in tasks {
            task.await.unwrap();
        }
    }
}
