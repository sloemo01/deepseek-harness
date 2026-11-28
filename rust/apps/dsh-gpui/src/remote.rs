//! Authenticated additive Host transport glue for the native shell.
//!
//! This module implements only the public Remote faces consumed by
//! `dsh-api-session-controller`: unary JSON RPC plus the Session event journal
//! stream. It intentionally does not duplicate Session object behavior.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use dsh_api_session_controller::units::u003::events::SessionEventLikeEntry;
use dsh_api_session_controller::units::u003::remote::SubagentPromptRequest;
use dsh_api_session_controller::units::u003::remote::{
    JournalListener, SessionPageOptions, SessionPrependOptions, StreamFailureListener,
};
use dsh_api_session_controller::units::u003::wire::*;
use dsh_api_session_controller::units::u003::{
    CancelToken, CommandsNamespace, SessionEventStream, SessionEventStreamFactory,
    SessionJournalChange, SessionNamespace, SessionRemotes, SubagentsNamespace,
};
use futures::{SinkExt, StreamExt};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use tokio::sync::{oneshot, watch};
use tokio_tungstenite::tungstenite::Message;

fn failure(code: &str, message: impl Into<String>) -> RemoteFailure {
    RemoteFailure::new(code, message, json!({}))
}

fn transport_error(error: impl std::fmt::Display) -> RemoteFailure {
    failure(
        "gateway/internal",
        format!("Host transport failed: {error}"),
    )
}

/// Authenticated unary caller bound to one owned Host generation.
#[derive(Clone)]
pub struct HostUnaryClient {
    base_url: String,
    cookie: String,
    client: reqwest::Client,
}

impl HostUnaryClient {
    pub fn new(base_url: impl Into<String>, cookie: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            cookie: cookie.into(),
            client: reqwest::Client::new(),
        }
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn cookie(&self) -> &str {
        &self.cookie
    }

    async fn unary<Request, Response>(
        &self,
        endpoint: &str,
        argument_name: &str,
        request: &Request,
    ) -> RemoteResult<Response>
    where
        Request: Serialize + Sync,
        Response: DeserializeOwned,
    {
        let rpc_id = uuid::Uuid::new_v4().to_string();
        let body = json!({
            "type": "client-request",
            "rpcId": rpc_id,
            "method": endpoint,
            "payload": { "args": { argument_name: request } },
        });
        let url = format!("{}/api/{endpoint}", self.base_url.trim_end_matches('/'));
        let response = self
            .client
            .post(url)
            .header(reqwest::header::COOKIE, &self.cookie)
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .json(&body)
            .send()
            .await
            .map_err(transport_error)?;
        if !response.status().is_success() {
            return Err(failure(
                "gateway/internal",
                format!(
                    "Host unary {endpoint} failed with HTTP {}",
                    response.status()
                ),
            ));
        }
        let envelope: Value = response.json().await.map_err(transport_error)?;
        if envelope.get("type").and_then(Value::as_str) != Some("server-response") {
            return Err(failure(
                "gateway/internal",
                format!("Host unary {endpoint} returned a non-RPC envelope"),
            ));
        }
        if envelope.get("rpcId").and_then(Value::as_str) != Some(rpc_id.as_str()) {
            return Err(failure(
                "gateway/internal",
                format!("Host unary {endpoint} returned mismatched rpcId"),
            ));
        }
        let result = envelope.get("result").cloned().unwrap_or(Value::Null);
        match result.get("ok").and_then(Value::as_bool) {
            Some(true) => {
                serde_json::from_value(result.get("value").cloned().unwrap_or(Value::Null))
                    .map_err(|error| failure("gateway/result-invalid", error.to_string()))
            }
            Some(false) => {
                serde_json::from_value(result.get("error").cloned().unwrap_or(Value::Null))
                    .map_err(|error| failure("gateway/internal", error.to_string()))
            }
            _ => Err(failure(
                "gateway/internal",
                format!("Host unary {endpoint} returned an invalid result"),
            )),
        }
    }
}

pub struct NativeSessionNamespace {
    client: HostUnaryClient,
}

impl NativeSessionNamespace {
    pub fn new(client: HostUnaryClient) -> Self {
        Self { client }
    }

    async fn call<Request, Response>(
        &self,
        endpoint: &str,
        request: &Request,
        signal: Option<CancelToken>,
    ) -> RemoteResult<Response>
    where
        Request: Serialize + Sync,
        Response: DeserializeOwned,
    {
        if let Some(signal) = signal {
            signal.throw_if_cancelled()?;
        }
        self.client.unary(endpoint, "request", request).await
    }
}

#[async_trait]
impl SessionNamespace for NativeSessionNamespace {
    async fn prompt(
        &self,
        request: SessionPromptRequest,
        signal: Option<CancelToken>,
    ) -> RemoteResult<SessionPromptValue> {
        self.call("session/prompt", &request, signal).await
    }

    async fn attachment(
        &self,
        request: SessionAttachmentRequest,
    ) -> RemoteResult<SessionAttachmentValue> {
        self.call("session/attachment", &request, None).await
    }

    async fn update_queue(
        &self,
        request: SessionUpdateQueueRequest,
    ) -> RemoteResult<SessionUpdateQueueValue> {
        self.call("session/updateQueue", &request, None).await
    }

    async fn cancel(&self, request: SessionCancelRequest) -> RemoteResult<SessionCancelValue> {
        self.call("session/cancel", &request, None).await
    }

    async fn rename(&self, request: SessionRenameRequest) -> RemoteResult<SessionRenameValue> {
        self.call("session/rename", &request, None).await
    }

    async fn list(&self, request: SessionListRequest) -> RemoteResult<SessionListValue> {
        self.client
            .unary("session/list", "_request", &request)
            .await
    }

    async fn search(
        &self,
        request: SessionSearchRequest,
        signal: Option<CancelToken>,
    ) -> RemoteResult<SessionSearchValue> {
        self.call("session/search", &request, signal).await
    }

    async fn create(&self, request: SessionCreateRequest) -> RemoteResult<SessionCreateValue> {
        self.call("session/create", &request, None).await
    }

    async fn fork(&self, request: SessionForkRequest) -> RemoteResult<SessionForkValue> {
        self.call("session/fork", &request, None).await
    }

    async fn projections(
        &self,
        request: SessionProjectionsRequest,
        signal: Option<CancelToken>,
    ) -> RemoteResult<Option<SessionProjectionsValue>> {
        self.call("session/projections", &request, signal).await
    }
}

pub struct NativeSubagentsNamespace {
    client: HostUnaryClient,
}

#[async_trait]
impl SubagentsNamespace for NativeSubagentsNamespace {
    async fn prompt(
        &self,
        request: SubagentPromptRequest,
        signal: Option<CancelToken>,
    ) -> RemoteResult<()> {
        if let Some(signal) = signal {
            signal.throw_if_cancelled()?;
        }
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct WireSubagentPrompt<'a> {
            request_id: &'a SessionRequestId,
            child_session_id: &'a SessionId,
            delivery: PromptMode,
            content: &'a [PromptContentPart],
            #[serde(skip_serializing_if = "Option::is_none")]
            client_time_zone: Option<&'a str>,
        }
        let wire = WireSubagentPrompt {
            request_id: &request.request_id,
            child_session_id: &request.child_session_id,
            delivery: request.delivery,
            content: &request.content,
            client_time_zone: request.client_time_zone.as_deref(),
        };
        let _: Value = self
            .client
            .unary("subagents/prompt", "request", &wire)
            .await?;
        Ok(())
    }

    async fn interrupt_by_user(&self, child_session_id: SessionId) -> RemoteResult<()> {
        let _: Value = self
            .client
            .unary(
                "subagents/interruptByUser",
                "childSessionId",
                &child_session_id,
            )
            .await?;
        Ok(())
    }
}

pub struct NativeCommandsNamespace {
    client: HostUnaryClient,
}

#[async_trait]
impl CommandsNamespace for NativeCommandsNamespace {
    async fn execute(
        &self,
        session_id: SessionId,
        line: String,
        args: Vec<Value>,
    ) -> RemoteResult<Option<Value>> {
        #[derive(Serialize)]
        struct CommandRequest {
            #[serde(rename = "agentId")]
            agent_id: SessionId,
            line: String,
            #[serde(rename = "submittedAttachments")]
            submitted_attachments: Vec<Value>,
        }
        #[derive(serde::Deserialize)]
        struct Positional {
            #[serde(rename = "agentId")]
            agent_id: SessionId,
            line: String,
            #[serde(rename = "submittedAttachments")]
            submitted_attachments: Vec<Value>,
        }
        // The generated positional wire object names each argument directly; it
        // is not nested beneath a `request` key.  A tiny local wrapper keeps the
        // generic unary helper object-shaped without changing the wire contract.
        let rpc_id = uuid::Uuid::new_v4().to_string();
        let endpoint = "commands/execute";
        let body = json!({
            "type": "client-request",
            "rpcId": rpc_id,
            "method": endpoint,
            "payload": { "args": {
                "agentId": session_id,
                "line": line,
                "submittedAttachments": args,
            } },
        });
        let url = format!(
            "{}/api/{endpoint}",
            self.client.base_url().trim_end_matches('/')
        );
        let response = self
            .client
            .client
            .post(url)
            .header(reqwest::header::COOKIE, self.client.cookie())
            .header(reqwest::header::CONTENT_TYPE, "application/json")
            .json(&body)
            .send()
            .await
            .map_err(transport_error)?;
        let envelope: Value = response.json().await.map_err(transport_error)?;
        let result = envelope.get("result").cloned().unwrap_or(Value::Null);
        match result.get("ok").and_then(Value::as_bool) {
            Some(true) => Ok(result
                .get("value")
                .cloned()
                .filter(|value| !value.is_null())),
            Some(false) => {
                serde_json::from_value(result.get("error").cloned().unwrap_or(Value::Null))
                    .map_err(|error| failure("gateway/internal", error.to_string()))
            }
            _ => Err(failure(
                "gateway/internal",
                "commands/execute returned an invalid result",
            )),
        }
    }
}

/// One event-stream generation. It owns exactly one logical Remote stream and
/// publishes the Session journal changes consumed by the object layer.
pub struct NativeSessionEventStream {
    client: HostUnaryClient,
    address: SessionAddress,
    publish: JournalListener,
    failed: StreamFailureListener,
    options: Mutex<Option<SessionPageOptions>>,
    stop: watch::Sender<bool>,
    task: Mutex<Option<tokio::task::JoinHandle<()>>>,
}

impl NativeSessionEventStream {
    fn new(
        client: HostUnaryClient,
        address: SessionAddress,
        publish: JournalListener,
        failed: StreamFailureListener,
    ) -> Arc<Self> {
        let (stop, _) = watch::channel(false);
        Arc::new(Self {
            client,
            address,
            publish,
            failed,
            options: Mutex::new(None),
            stop,
            task: Mutex::new(None),
        })
    }

    fn websocket_url(&self) -> String {
        let mut url = format!(
            "{}/api/remote.mux",
            self.client.base_url().trim_end_matches('/')
        );
        if let Some(rest) = url.strip_prefix("https://") {
            url = format!("wss://{rest}");
        } else if let Some(rest) = url.strip_prefix("http://") {
            url = format!("ws://{rest}");
        }
        url
    }

    async fn read_page(&self, options: SessionPrependOptions) -> RemoteResult<()> {
        let request = SessionPageRequest {
            address: self.address.clone(),
            through_seq: None,
            before_seq: Some(options.before_seq),
            max_messages: Some(options.max_messages),
            turn_window: Some(options.turn_window),
        };
        let page: SessionPage = self
            .client
            .unary("session/events", "request", &request)
            .await?;
        let entries = page
            .records
            .into_iter()
            .map(|record| SessionEventLikeEntry::Event(record.event))
            .collect();
        (self.publish)(SessionJournalChange::Prepend {
            entries,
            has_more: page.has_more,
        });
        Ok(())
    }

    async fn follow(
        client: HostUnaryClient,
        address: SessionAddress,
        options: SessionPageOptions,
        publish: JournalListener,
        mut stop: watch::Receiver<bool>,
        ready: oneshot::Sender<RemoteResult<()>>,
    ) {
        let mut ready = Some(ready);
        macro_rules! finish_ready {
            ($value:expr) => {
                if let Some(ready) = ready.take() {
                    let _ = ready.send($value);
                }
            };
        }
        let result: RemoteResult<()> = async {
            let url = {
                let mut url = format!("{}/api/remote.mux", client.base_url().trim_end_matches('/'));
                if let Some(rest) = url.strip_prefix("https://") {
                    url = format!("wss://{rest}");
                } else if let Some(rest) = url.strip_prefix("http://") {
                    url = format!("ws://{rest}");
                }
                url
            };
            let request = tokio_tungstenite::tungstenite::http::Request::builder()
                .uri(url)
                .header("cookie", client.cookie())
                .header("origin", client.base_url())
                .body(())
                .map_err(transport_error)?;
            let (socket, _) = tokio_tungstenite::connect_async(request)
                .await
                .map_err(transport_error)?;
            let (mut writer, mut reader) = socket.split();
            let stream_id = uuid::Uuid::new_v4().to_string();
            let follow = SessionFollowRequest {
                address,
                activate: Some(true),
                assistant_stream: Some(true),
                max_messages: Some(options.max_messages),
                turn_window: Some(options.turn_window),
            };
            let open = json!({
                "type": "open",
                "streamId": stream_id,
                "endpoint": "session/follow",
                "payload": { "args": { "request": follow } },
            });
            writer
                .send(Message::Text(open.to_string().into()))
                .await
                .map_err(transport_error)?;
            while let Some(message) = reader.next().await {
                if *stop.borrow() {
                    break;
                }
                let message = message.map_err(transport_error)?;
                let Message::Text(text) = message else {
                    if matches!(message, Message::Close(_)) {
                        break;
                    }
                    continue;
                };
                let frame: Value = serde_json::from_str(&text).map_err(transport_error)?;
                match frame.get("type").and_then(Value::as_str) {
                    Some("item") => {
                        let value = frame.get("value").cloned().unwrap_or(Value::Null);
                        let follow_frame: SessionFollowFrame = serde_json::from_value(value)
                            .map_err(|error| {
                                failure("gateway/result-invalid", error.to_string())
                            })?;
                        match follow_frame {
                            SessionFollowFrame::Snapshot {
                                records,
                                has_more,
                                projections,
                                assistant_stream,
                                ..
                            } => {
                                let entries = records
                                    .into_iter()
                                    .map(|record| SessionEventLikeEntry::Event(record.event))
                                    .collect();
                                publish(SessionJournalChange::Replace {
                                    entries,
                                    has_more,
                                    projections: Some(projections),
                                    assistant_stream,
                                });
                                finish_ready!(Ok(()));
                            }
                            SessionFollowFrame::Event { event } => {
                                publish(SessionJournalChange::Append { entry: event });
                            }
                            SessionFollowFrame::AssistantStream { frame } => {
                                publish(SessionJournalChange::AssistantStream { frame });
                            }
                        }
                    }
                    Some("error") => {
                        let error = frame.get("error").cloned().unwrap_or(Value::Null);
                        let remote: RemoteFailure =
                            serde_json::from_value(error).unwrap_or_else(|_| {
                                failure("gateway/internal", "Remote stream failed")
                            });
                        finish_ready!(Err(remote.clone()));
                        return Err(remote);
                    }
                    Some("end") => {
                        let error = failure(
                            "gateway/internal",
                            "session/follow ended without a terminal result",
                        );
                        finish_ready!(Err(error.clone()));
                        return Err(error);
                    }
                    _ => {}
                }
            }
            let error = failure("gateway/internal", "session/follow carrier disconnected");
            finish_ready!(Err(error.clone()));
            Err(error)
        }
        .await;
        if let Err(error) = result {
            finish_ready!(Err(error));
        }
    }
}

#[async_trait]
impl SessionEventStream for NativeSessionEventStream {
    async fn open(&self, options: SessionPageOptions) -> RemoteResult<()> {
        if let Ok(mut slot) = self.options.lock() {
            *slot = Some(options.clone());
        }
        let (ready, wait) = oneshot::channel();
        let task = tokio::spawn(Self::follow(
            self.client.clone(),
            self.address.clone(),
            options,
            self.publish.clone(),
            self.stop.subscribe(),
            ready,
        ));
        if let Ok(mut slot) = self.task.lock() {
            *slot = Some(task);
        }
        wait.await
            .map_err(|_| failure("gateway/internal", "session/follow startup was dropped"))?
    }

    async fn prepend(&self, options: SessionPrependOptions) -> RemoteResult<()> {
        self.read_page(options).await
    }

    fn buffer_older(&self, _entries: Vec<SessionEventLikeEntry>, _first_seq: i64, _has_more: bool) {
        // The generic object layer can always reread pages through `prepend` in
        // this first native integration. Keeping no shadow buffer preserves the
        // wire source of truth rather than risking stale duplicated entries.
    }

    fn restart(&self) {
        let options = self.options.lock().ok().and_then(|slot| slot.clone());
        let Some(options) = options else { return };
        self.stop.send_replace(true);
        let (stop, _) = watch::channel(false);
        // `stop` is immutable in the struct because close semantics are owned
        // by dispose; a restarted generation replaces the task but shares the
        // original lifetime. The next iteration of Host supervision owns full
        // reconnect generation replacement.
        let _ = stop;
        let (ready, wait) = oneshot::channel();
        let task = tokio::spawn(Self::follow(
            self.client.clone(),
            self.address.clone(),
            options,
            self.publish.clone(),
            self.stop.subscribe(),
            ready,
        ));
        if let Ok(mut slot) = self.task.lock() {
            *slot = Some(task);
        }
        tokio::spawn(async move {
            if let Ok(Err(error)) = wait.await {
                let _ = error;
            }
        });
    }

    async fn dispose(&self) {
        self.stop.send_replace(true);
        let task = self.task.lock().ok().and_then(|mut slot| slot.take());
        if let Some(task) = task {
            task.abort();
        }
    }
}

pub struct NativeSessionEventStreamFactory {
    client: HostUnaryClient,
}

impl NativeSessionEventStreamFactory {
    pub fn new(client: HostUnaryClient) -> Self {
        Self { client }
    }
}

impl SessionEventStreamFactory for NativeSessionEventStreamFactory {
    fn create(
        &self,
        address: SessionAddress,
        publish: JournalListener,
        failed: StreamFailureListener,
    ) -> Arc<dyn SessionEventStream> {
        NativeSessionEventStream::new(self.client.clone(), address, publish, failed)
    }
}

/// Complete generated Remote facade bundle for one authenticated Host.
pub fn native_session_remotes(
    base_url: impl Into<String>,
    cookie: impl Into<String>,
) -> SessionRemotes {
    let client = HostUnaryClient::new(base_url, cookie);
    SessionRemotes {
        session: Arc::new(NativeSessionNamespace::new(client.clone())),
        subagents: Arc::new(NativeSubagentsNamespace {
            client: client.clone(),
        }),
        commands: Arc::new(NativeCommandsNamespace {
            client: client.clone(),
        }),
        event_streams: Arc::new(NativeSessionEventStreamFactory::new(client)),
    }
}
