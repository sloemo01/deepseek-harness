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
use dsh_api_terminal_controller::units::u004b::types::{
    TerminalCreateRequest, TerminalEnvironment, TerminalFrame, TerminalInput,
    TerminalRetentionFrame, TerminalShell, WebTerminalId, WebTerminalInfo,
};
use dsh_api_terminal_controller::units::u004c::remote::{
    RemoteOutput, TerminalAttachmentStream, TerminalRemote,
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
        self.unary_args(endpoint, json!({ argument_name: request }))
            .await
    }

    /// Invoke one generated unary endpoint with its exact wire argument object.
    pub async fn unary_args<Response>(&self, endpoint: &str, args: Value) -> RemoteResult<Response>
    where
        Response: DeserializeOwned,
    {
        let rpc_id = uuid::Uuid::new_v4().to_string();
        let body = json!({
            "type": "client-request",
            "rpcId": rpc_id,
            "method": endpoint,
            "payload": { "args": args },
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

/// Authenticated native implementation of the generated terminal namespace.
///
/// Unary methods use the same HTTP RPC transport as the Session namespace.
/// Stream methods use the Gateway's logical-stream protocol on
/// `/api/remote.mux`; each native logical stream owns one socket in this
/// embedding, while preserving the exact open/item/end/cancel wire contract.
pub struct NativeTerminalRemote {
    client: HostUnaryClient,
    runtime: tokio::runtime::Handle,
}

impl NativeTerminalRemote {
    pub fn new(client: HostUnaryClient) -> Self {
        Self {
            client,
            runtime: tokio::runtime::Handle::current(),
        }
    }

    async fn unary<Response>(
        &self,
        endpoint: &str,
        args: Value,
        cancellation: &dsh_api_terminal_controller::units::u004b::signal::CancelToken,
    ) -> Result<Response, String>
    where
        Response: DeserializeOwned,
    {
        cancellation.throw_if_aborted().map_err(|error| error.0)?;
        tokio::select! {
            result = self.client.unary_args(endpoint, args) => result.map_err(remote_failure_text),
            _ = cancellation.cancelled() => Err(cancellation.reason().unwrap_or_else(|| "cancelled".into())),
        }
    }

    fn open_stream<Down, Up>(
        &self,
        endpoint: &str,
        args: Value,
        cancellation: dsh_api_terminal_controller::units::u004b::signal::CancelToken,
        uplink: tokio::sync::mpsc::UnboundedReceiver<Up>,
    ) -> RemoteOutput<Down>
    where
        Down: DeserializeOwned + Send + 'static,
        Up: Serialize + Send + 'static,
    {
        let (output, receiver) = tokio::sync::mpsc::unbounded_channel();
        let client = self.client.clone();
        let endpoint = endpoint.to_owned();
        self.runtime.spawn(async move {
            run_mux_stream(client, endpoint, args, cancellation, uplink, output).await;
        });
        receiver
    }
}

fn remote_failure_text(error: RemoteFailure) -> String {
    format!("{}: {}", error.code, error.message)
}

fn mux_url(base_url: &str) -> String {
    let mut url = format!("{}/api/remote.mux", base_url.trim_end_matches('/'));
    if let Some(rest) = url.strip_prefix("https://") {
        url = format!("wss://{rest}");
    } else if let Some(rest) = url.strip_prefix("http://") {
        url = format!("ws://{rest}");
    }
    url
}

async fn run_mux_stream<Down, Up>(
    client: HostUnaryClient,
    endpoint: String,
    args: Value,
    cancellation: dsh_api_terminal_controller::units::u004b::signal::CancelToken,
    mut uplink: tokio::sync::mpsc::UnboundedReceiver<Up>,
    output: tokio::sync::mpsc::UnboundedSender<Result<Down, String>>,
) where
    Down: DeserializeOwned + Send + 'static,
    Up: Serialize + Send + 'static,
{
    async fn connect(
        client: &HostUnaryClient,
    ) -> Result<
        tokio_tungstenite::WebSocketStream<
            tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
        >,
        String,
    > {
        let request = tokio_tungstenite::tungstenite::http::Request::builder()
            .uri(mux_url(client.base_url()))
            .header("cookie", client.cookie())
            .header("origin", client.base_url())
            .body(())
            .map_err(|error| format!("gateway/internal: Remote stream request failed: {error}"))?;
        let (socket, _) = tokio_tungstenite::connect_async(request)
            .await
            .map_err(|error| format!("gateway/internal: Remote stream connect failed: {error}"))?;
        Ok(socket)
    }

    let mut uplink_open = true;
    let mut generation = 0_u64;
    'physical: loop {
        if cancellation.is_aborted() {
            break;
        }
        let socket = match connect(&client).await {
            Ok(socket) => socket,
            Err(error) => {
                let _ = output.send(Err(format!(
                    "gateway/carrier-lost: Remote stream connect failed: {error}"
                )));
                tokio::select! {
                    _ = tokio::time::sleep(std::time::Duration::from_millis(250)) => {}
                    _ = cancellation.cancelled() => break,
                }
                continue;
            }
        };
        let (mut writer, mut reader) = socket.split();
        generation += 1;
        if generation > 1 {
            // Input belongs to the physical attachment that accepted it.  Anything still
            // waiting here belonged to the lost generation and must never be replayed.
            while uplink.try_recv().is_ok() {}
        }
        let stream_id = uuid::Uuid::new_v4().to_string();
        let open = json!({
            "type": "open",
            "streamId": stream_id,
            "endpoint": endpoint,
            "payload": { "args": args },
        });
        if let Err(error) = writer.send(Message::Text(open.to_string().into())).await {
            let _ = output.send(Err(format!(
                "gateway/carrier-lost: Remote stream open failed: {error}"
            )));
            tokio::select! {
                _ = tokio::time::sleep(std::time::Duration::from_millis(250)) => {}
                _ = cancellation.cancelled() => break 'physical,
            }
            continue;
        }

        let mut carrier_lost = false;
        let mut cancelled = false;
        while !cancelled {
            tokio::select! {
                frame = reader.next() => {
                    let Some(frame) = frame else {
                        carrier_lost = true;
                        break;
                    };
                    let frame = match frame {
                        Ok(frame) => frame,
                        Err(error) => {
                            let _ = output.send(Err(format!("gateway/carrier-lost: Remote stream read failed: {error}")));
                            carrier_lost = true;
                            break;
                        }
                    };
                    let Message::Text(text) = frame else {
                        if matches!(frame, Message::Close(_)) {
                            let _ = output.send(Err("gateway/carrier-lost: Remote stream carrier disconnected".into()));
                            carrier_lost = true;
                        }
                        continue;
                    };
                    let message: Value = match serde_json::from_str(&text) {
                        Ok(message) => message,
                        Err(error) => {
                            let _ = output.send(Err(format!("gateway/result-invalid: Remote stream frame is not JSON: {error}")));
                            break 'physical;
                        }
                    };
                    if message.get("streamId").and_then(Value::as_str) != Some(stream_id.as_str()) {
                        continue;
                    }
                    match message.get("type").and_then(Value::as_str) {
                        Some("item") => {
                            let value = message.get("value").cloned().unwrap_or(Value::Null);
                            match serde_json::from_value::<Down>(value) {
                                Ok(item) => {
                                    if output.send(Ok(item)).is_err() {
                                        cancelled = true;
                                    }
                                }
                                Err(error) => {
                                    let _ = output.send(Err(format!("gateway/result-invalid: Remote stream item failed to decode: {error}")));
                                    break 'physical;
                                }
                            }
                        }
                        Some("error") => {
                            let error = message.get("error").cloned().unwrap_or(Value::Null);
                            let code = error.get("code").and_then(Value::as_str).unwrap_or("gateway/internal");
                            let text = error.get("message").and_then(Value::as_str).unwrap_or("Remote stream failed");
                            let _ = output.send(Err(format!("{code}: {text}")));
                            break 'physical;
                        }
                        Some("end") => break 'physical,
                        _ => {}
                    }
                }
                command = uplink.recv(), if uplink_open => {
                    match command {
                        Some(command) => {
                            let value = match serde_json::to_value(command) {
                                Ok(value) => value,
                                Err(error) => {
                                    let _ = output.send(Err(format!("gateway/input-invalid: Remote uplink item failed to encode: {error}")));
                                    break 'physical;
                                }
                            };
                            let item = json!({ "type": "item", "streamId": stream_id, "value": value });
                            if let Err(error) = writer.send(Message::Text(item.to_string().into())).await {
                                let _ = output.send(Err(format!("gateway/carrier-lost: Remote uplink write failed: {error}")));
                                carrier_lost = true;
                                break;
                            }
                        }
                        None => {
                            uplink_open = false;
                            let end = json!({ "type": "end", "streamId": stream_id });
                            let _ = writer.send(Message::Text(end.to_string().into())).await;
                        }
                    }
                }
                _ = cancellation.cancelled() => {
                    cancelled = true;
                }
            }
        }
        if cancellation.is_aborted() || cancelled {
            let cancel = json!({ "type": "cancel", "streamId": stream_id });
            let _ = writer.send(Message::Text(cancel.to_string().into())).await;
            let _ = writer.close().await;
            break;
        }
        let _ = writer.close().await;
        if !carrier_lost {
            break;
        }
        if output
            .send(Err(
                "gateway/carrier-lost: Remote stream carrier disconnected".into(),
            ))
            .is_err()
        {
            break;
        }
        tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_millis(250)) => {}
            _ = cancellation.cancelled() => break,
        }
    }
}

#[async_trait]
impl TerminalRemote for NativeTerminalRemote {
    async fn environment(
        &self,
        session: &dsh_api_terminal_controller::units::u004b::types::SessionId,
        cancellation: &dsh_api_terminal_controller::units::u004b::signal::CancelToken,
    ) -> Result<TerminalEnvironment, String> {
        self.unary(
            "terminal/environment",
            json!({ "agentId": session }),
            cancellation,
        )
        .await
    }

    async fn shells(
        &self,
        session: &dsh_api_terminal_controller::units::u004b::types::SessionId,
        cancellation: &dsh_api_terminal_controller::units::u004b::signal::CancelToken,
    ) -> Result<Vec<TerminalShell>, String> {
        self.unary(
            "terminal/shells",
            json!({ "agentId": session }),
            cancellation,
        )
        .await
    }

    async fn list(
        &self,
        session: &dsh_api_terminal_controller::units::u004b::types::SessionId,
    ) -> Result<Vec<WebTerminalInfo>, String> {
        self.client
            .unary_args("terminal/list", json!({ "sessionId": session }))
            .await
            .map_err(remote_failure_text)
    }

    async fn create(
        &self,
        session: &dsh_api_terminal_controller::units::u004b::types::SessionId,
        request: TerminalCreateRequest,
        cancellation: &dsh_api_terminal_controller::units::u004b::signal::CancelToken,
    ) -> Result<WebTerminalInfo, String> {
        self.unary(
            "terminal/create",
            json!({ "agentId": session, "request": request }),
            cancellation,
        )
        .await
    }

    fn attach(
        &self,
        session: &dsh_api_terminal_controller::units::u004b::types::SessionId,
        id: &WebTerminalId,
        cancellation: dsh_api_terminal_controller::units::u004b::signal::CancelToken,
    ) -> TerminalAttachmentStream {
        let (input, uplink) = tokio::sync::mpsc::unbounded_channel::<TerminalInput>();
        let output = self.open_stream(
            "terminal/attach",
            json!({ "agentId": session, "id": id }),
            cancellation,
            uplink,
        );
        TerminalAttachmentStream::new(output, input)
    }

    fn retain(
        &self,
        session: &dsh_api_terminal_controller::units::u004b::types::SessionId,
        id: &WebTerminalId,
        cancellation: dsh_api_terminal_controller::units::u004b::signal::CancelToken,
    ) -> RemoteOutput<TerminalRetentionFrame> {
        let (_input, uplink) = tokio::sync::mpsc::unbounded_channel::<Value>();
        self.open_stream(
            "terminal/retain",
            json!({ "sessionId": session, "id": id }),
            cancellation,
            uplink,
        )
    }

    fn watch(
        &self,
        session: &dsh_api_terminal_controller::units::u004b::types::SessionId,
        cancellation: dsh_api_terminal_controller::units::u004b::signal::CancelToken,
    ) -> RemoteOutput<Vec<WebTerminalInfo>> {
        let (_input, uplink) = tokio::sync::mpsc::unbounded_channel::<Value>();
        self.open_stream(
            "terminal/watch",
            json!({ "sessionId": session }),
            cancellation,
            uplink,
        )
    }

    async fn rename(
        &self,
        session: &dsh_api_terminal_controller::units::u004b::types::SessionId,
        id: &WebTerminalId,
        title: &str,
    ) -> Result<(), String> {
        self.client
            .unary_args(
                "terminal/rename",
                json!({ "agentId": session, "id": id, "title": title }),
            )
            .await
            .map_err(remote_failure_text)
    }

    async fn close(
        &self,
        session: &dsh_api_terminal_controller::units::u004b::types::SessionId,
        id: &WebTerminalId,
    ) -> Result<(), String> {
        self.client
            .unary_args("terminal/close", json!({ "agentId": session, "id": id }))
            .await
            .map_err(remote_failure_text)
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
