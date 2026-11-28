//! Authenticated additive Host transport glue for the native shell.
//!
//! This module implements only the public Remote faces consumed by
//! `dsh-api-session-controller`: unary JSON RPC plus the Session event journal
//! stream. It intentionally does not duplicate Session object behavior.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use dsh_api_session_controller::units::u003::events::SessionEventLikeEntry;
use dsh_api_session_controller::units::u003::remote::SubagentPromptRequest;
use dsh_api_session_controller::units::u003::remote::{
    JournalListener, SessionPageOptions, SessionPrependOptions, StreamFailureListener,
};
use dsh_api_session_controller::units::u003::wire::*;
use dsh_api_session_controller::units::u003::{
    CancelToken, ClientSessions, CommandsNamespace, SessionEventStream, SessionEventStreamFactory,
    SessionJournalChange, SessionNamespace, SessionRemotes, SubagentsNamespace,
};
use dsh_api_terminal_controller::units::u004b::types::{
    TerminalCreateRequest, TerminalEnvironment, TerminalInput, TerminalRetentionFrame,
    TerminalShell, WebTerminalId, WebTerminalInfo,
};
use dsh_api_terminal_controller::units::u004c::remote::{
    RemoteOutput, TERMINAL_STREAM_CHANNEL_FRAMES, TerminalAttachmentStream, TerminalRemote,
};
use dsh_api_workspace_controller::units::u005a::{
    self as workspace_api, WorkspaceFollowSink, WorkspaceRemote,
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

    async fn unary_empty<Response>(&self, endpoint: &str) -> RemoteResult<Response>
    where
        Response: DeserializeOwned,
    {
        self.unary_args(endpoint, json!({})).await
    }

    /// Read one bounded Session history page through the generated `session/events` face.
    pub async fn session_events_page(
        &self,
        request: &SessionPageRequest,
    ) -> RemoteResult<SessionPage> {
        self.unary("session/events", "request", request).await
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

fn workspace_failure(error: RemoteFailure) -> workspace_api::RemoteFailure {
    workspace_api::RemoteFailure {
        code: error.code,
        message: error.message,
        details: error.details,
    }
}

fn workspace_result<T>(result: Result<T, RemoteFailure>) -> workspace_api::RemoteResult<T> {
    match result {
        Ok(value) => workspace_api::RemoteResult::Ok(value),
        Err(error) => workspace_api::RemoteResult::Err(workspace_failure(error)),
    }
}

fn workspace_transport_failure(message: impl Into<String>) -> workspace_api::RemoteFailure {
    workspace_api::RemoteFailure {
        code: "gateway/internal".into(),
        message: message.into(),
        details: json!({}),
    }
}

/// Generated `workspace` Remote namespace implementation over the same
/// authenticated unary transport as the Session namespaces.
pub struct NativeWorkspaceRemote {
    client: HostUnaryClient,
}

impl NativeWorkspaceRemote {
    pub fn new(client: HostUnaryClient) -> Self {
        Self { client }
    }

    async fn call<Request, Response>(
        &self,
        endpoint: &str,
        request: &Request,
    ) -> workspace_api::RemoteResult<Response>
    where
        Request: Serialize + Sync,
        Response: DeserializeOwned,
    {
        workspace_result(self.client.unary(endpoint, "request", request).await)
    }
}

#[async_trait]
impl WorkspaceRemote for NativeWorkspaceRemote {
    async fn create(
        &self,
        input: workspace_api::WorkspaceCreateRequest,
    ) -> workspace_api::RemoteResult<workspace_api::WorkspaceCreateValue> {
        self.call("workspace/create", &input).await
    }

    async fn initialize_default(
        &self,
        signal: Option<workspace_api::CancellationToken>,
    ) -> workspace_api::RemoteResult<Option<workspace_api::WorkspaceValue>> {
        if signal.as_ref().is_some_and(|signal| signal.is_cancelled()) {
            return workspace_api::RemoteResult::Err(workspace_transport_failure(
                "workspace/initializeDefault was cancelled",
            ));
        }
        workspace_result(self.client.unary_empty("workspace/initializeDefault").await)
    }

    async fn rename(
        &self,
        input: workspace_api::WorkspaceRenameRequest,
    ) -> workspace_api::RemoteResult<workspace_api::WorkspaceValue> {
        self.call("workspace/rename", &input).await
    }

    async fn delete(
        &self,
        input: workspace_api::WorkspaceDeleteRequest,
    ) -> workspace_api::RemoteResult<workspace_api::WorkspaceDeleteValue> {
        self.call("workspace/delete", &input).await
    }

    async fn insert_before(
        &self,
        input: workspace_api::WorkspaceInsertBeforeRequest,
    ) -> workspace_api::RemoteResult<workspace_api::WorkspaceOrderValue> {
        self.call("workspace/insertBefore", &input).await
    }

    async fn insert_session_before(
        &self,
        input: workspace_api::WorkspaceInsertSessionBeforeRequest,
    ) -> workspace_api::RemoteResult<workspace_api::WorkspaceValue> {
        self.call("workspace/insertSessionBefore", &input).await
    }

    async fn archive_session(
        &self,
        input: workspace_api::WorkspaceArchiveSessionRequest,
    ) -> workspace_api::RemoteResult<workspace_api::WorkspaceArchiveValue> {
        self.call("workspace/archiveSession", &input).await
    }

    async fn unarchive_session(
        &self,
        input: workspace_api::WorkspaceUnarchiveSessionRequest,
    ) -> workspace_api::RemoteResult<workspace_api::WorkspaceArchiveValue> {
        self.call("workspace/unarchiveSession", &input).await
    }

    async fn pin_session(
        &self,
        input: workspace_api::WorkspacePinSessionRequest,
    ) -> workspace_api::RemoteResult<workspace_api::WorkspacePinValue> {
        self.call("workspace/pinSession", &input).await
    }

    async fn unpin_session(
        &self,
        input: workspace_api::WorkspaceUnpinSessionRequest,
    ) -> workspace_api::RemoteResult<workspace_api::WorkspacePinValue> {
        self.call("workspace/unpinSession", &input).await
    }
}

/// Owns one reconnecting `workspace/follow` stream generation chain. Dropping
/// the control aborts the carrier and therefore the client-state subscription.
pub struct NativeWorkspaceFollowControl {
    stop: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

impl NativeWorkspaceFollowControl {
    pub fn start(client: HostUnaryClient, model: Arc<workspace_api::ClientWorkspaceModel>) -> Self {
        let (stop, stop_rx) = watch::channel(false);
        let task = tokio::spawn(async move {
            let mut carrier_failures = 0u32;
            loop {
                if *stop_rx.borrow() {
                    break;
                }
                match workspace_follow_generation(client.clone(), model.clone()).await {
                    WorkspaceFollowOutcome::Retry(error) => {
                        carrier_failures += 1;
                        if carrier_failures >= 3 {
                            model.handle_stream_failure(error);
                            break;
                        }
                        model.handle_carrier_failure();
                        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                    }
                    WorkspaceFollowOutcome::Terminal(error) => {
                        model.handle_stream_failure(error);
                        break;
                    }
                    WorkspaceFollowOutcome::Stopped => break,
                }
            }
        });
        Self { stop, task }
    }
}

impl Drop for NativeWorkspaceFollowControl {
    fn drop(&mut self) {
        self.stop.send_replace(true);
        self.task.abort();
    }
}

enum WorkspaceFollowOutcome {
    Retry(workspace_api::RemoteFailure),
    Terminal(workspace_api::RemoteFailure),
    Stopped,
}

fn workspace_frame_failure(error: impl std::fmt::Display) -> workspace_api::RemoteFailure {
    workspace_transport_failure(format!("Host transport failed: {error}"))
}

async fn workspace_follow_generation(
    client: HostUnaryClient,
    model: Arc<workspace_api::ClientWorkspaceModel>,
) -> WorkspaceFollowOutcome {
    let result: Result<bool, workspace_api::RemoteFailure> = async {
        let mut url = format!("{}/api/remote.mux", client.base_url().trim_end_matches('/'));
        if let Some(rest) = url.strip_prefix("https://") {
            url = format!("wss://{rest}");
        } else if let Some(rest) = url.strip_prefix("http://") {
            url = format!("ws://{rest}");
        }
        let request = tokio_tungstenite::tungstenite::http::Request::builder()
            .uri(url)
            .header("cookie", client.cookie())
            .header("origin", client.base_url())
            .body(())
            .map_err(workspace_frame_failure)?;
        let (socket, _) = tokio_tungstenite::connect_async(request)
            .await
            .map_err(workspace_frame_failure)?;
        let (mut writer, mut reader) = socket.split();
        let stream_id = uuid::Uuid::new_v4().to_string();
        let open = json!({
            "type": "open",
            "streamId": stream_id,
            "endpoint": "workspace/follow",
            "payload": { "args": {} },
        });
        writer
            .send(Message::Text(open.to_string().into()))
            .await
            .map_err(workspace_frame_failure)?;
        let mut accepted = false;
        while let Some(message) = reader.next().await {
            let message = message.map_err(workspace_frame_failure)?;
            let Message::Text(text) = message else {
                if matches!(message, Message::Close(_)) {
                    break;
                }
                continue;
            };
            let frame: Value = serde_json::from_str(&text).map_err(workspace_frame_failure)?;
            match frame.get("type").and_then(Value::as_str) {
                Some("item") => {
                    let value = frame.get("value").cloned().unwrap_or(Value::Null);
                    let follow_frame: workspace_api::WorkspaceFollowFrame =
                        serde_json::from_value(value).map_err(|error| {
                            workspace_transport_failure(format!("gateway/result-invalid: {error}"))
                        })?;
                    match follow_frame {
                        workspace_api::WorkspaceFollowFrame::Baseline { value } => {
                            if accepted {
                                return Err(workspace_transport_failure(
                                    "Workspace state stream emitted more than one opening snapshot",
                                ));
                            }
                            accepted = true;
                            model.replace_baseline(*value);
                        }
                        workspace_api::WorkspaceFollowFrame::Replace { value } => {
                            model.replace_baseline(*value);
                        }
                        workspace_api::WorkspaceFollowFrame::Upsert { workspace } => {
                            model.upsert_view(*workspace);
                        }
                        workspace_api::WorkspaceFollowFrame::Remove { workspace_id } => {
                            model.remove_view(&workspace_id);
                        }
                        workspace_api::WorkspaceFollowFrame::Order { workspace_ids } => {
                            model.replace_order(workspace_ids);
                        }
                        workspace_api::WorkspaceFollowFrame::Archived {
                            archived_session_ids,
                        } => {
                            model.replace_archived(archived_session_ids);
                        }
                        workspace_api::WorkspaceFollowFrame::Pinned { pinned_session_ids } => {
                            model.replace_pinned(pinned_session_ids);
                        }
                    }
                }
                Some("error") => {
                    let error = frame.get("error").cloned().unwrap_or(Value::Null);
                    return Err(
                        match serde_json::from_value::<workspace_api::RemoteFailure>(error) {
                            Ok(error) => error,
                            Err(_) => workspace_transport_failure("Remote workspace stream failed"),
                        },
                    );
                }
                Some("end") => {
                    return Err(workspace_transport_failure(
                        "Workspace state stream ended without a terminal result",
                    ));
                }
                _ => {}
            }
        }
        Ok(accepted)
    }
    .await;
    match result {
        Ok(_) => WorkspaceFollowOutcome::Retry(workspace_transport_failure(
            "workspace/follow carrier disconnected",
        )),
        Err(error) if error.message.contains("more than one opening snapshot") => {
            WorkspaceFollowOutcome::Terminal(error)
        }
        Err(error) if error.code == "gateway/result-invalid" => {
            WorkspaceFollowOutcome::Terminal(error)
        }
        Err(error) => WorkspaceFollowOutcome::Retry(error),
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
        let (output, receiver) = tokio::sync::mpsc::channel(TERMINAL_STREAM_CHANNEL_FRAMES);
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
    output: tokio::sync::mpsc::Sender<Result<Down, String>>,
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
            .map_err(|error| {
                format!("gateway/carrier-lost: Remote stream connect failed: {error}")
            })?;
        Ok(socket)
    }

    let socket = match connect(&client).await {
        Ok(socket) => socket,
        Err(error) => {
            let _ = output.send(Err(error)).await;
            return;
        }
    };
    let (mut writer, mut reader) = socket.split();
    let stream_id = uuid::Uuid::new_v4().to_string();
    let open = json!({
        "type": "open",
        "streamId": stream_id,
        "endpoint": endpoint,
        "payload": { "args": args },
    });
    if let Err(error) = writer.send(Message::Text(open.to_string().into())).await {
        let _ = output
            .send(Err(format!(
                "gateway/carrier-lost: Remote stream open failed: {error}"
            )))
            .await;
        return;
    }

    let mut uplink_open = true;
    let mut cancelled = false;
    while !cancelled {
        tokio::select! {
            frame = reader.next() => {
                let Some(frame) = frame else {
                    let _ = output.send(Err("gateway/carrier-lost: Remote stream carrier disconnected".into())).await;
                    break;
                };
                let frame = match frame {
                    Ok(frame) => frame,
                    Err(error) => {
                        let _ = output.send(Err(format!("gateway/carrier-lost: Remote stream read failed: {error}"))).await;
                        break;
                    }
                };
                let Message::Text(text) = frame else {
                    if matches!(frame, Message::Close(_)) {
                        let _ = output.send(Err("gateway/carrier-lost: Remote stream carrier disconnected".into())).await;
                        break;
                    }
                    continue;
                };
                let message: Value = match serde_json::from_str(&text) {
                    Ok(message) => message,
                    Err(error) => {
                        let _ = output.send(Err(format!("gateway/result-invalid: Remote stream frame is not JSON: {error}"))).await;
                        break;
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
                                if output.send(Ok(item)).await.is_err() {
                                    cancelled = true;
                                }
                            }
                            Err(error) => {
                                let _ = output.send(Err(format!("gateway/result-invalid: Remote stream item failed to decode: {error}"))).await;
                                break;
                            }
                        }
                    }
                    Some("error") => {
                        let error = message.get("error").cloned().unwrap_or(Value::Null);
                        let code = error.get("code").and_then(Value::as_str).unwrap_or("gateway/internal");
                        let text = error.get("message").and_then(Value::as_str).unwrap_or("Remote stream failed");
                        let _ = output.send(Err(format!("{code}: {text}"))).await;
                        break;
                    }
                    Some("end") => break,
                    _ => {}
                }
            }
            command = uplink.recv(), if uplink_open => {
                match command {
                    Some(command) => {
                        let value = match serde_json::to_value(command) {
                            Ok(value) => value,
                            Err(error) => {
                                let _ = output.send(Err(format!("gateway/input-invalid: Remote uplink item failed to encode: {error}"))).await;
                                break;
                            }
                        };
                        let item = json!({ "type": "item", "streamId": stream_id, "value": value });
                        if let Err(error) = writer.send(Message::Text(item.to_string().into())).await {
                            let _ = output.send(Err(format!("gateway/carrier-lost: Remote uplink write failed: {error}"))).await;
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
    }
    let _ = writer.close().await;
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

/// Ready Host HTTP origin and authentication cookie shared by unary and stream clients.
pub async fn host_ready_endpoint(
    backend: &Arc<dsh_host::supervisor::BackendController<dsh_host::supervisor::ProcessBackend>>,
) -> Result<(String, String), String> {
    let (_, process_backend) = backend
        .host()
        .ok_or_else(|| "desktop backend is not ready".to_owned())?;
    let process = process_backend
        .process()
        .ok_or_else(|| "desktop host process is not ready".to_owned())?;
    let mut ready_receiver = process.ready_receiver();
    let ready = ready_receiver
        .wait_for(Option::is_some)
        .await
        .map_err(|_| "desktop host readiness channel closed".to_owned())?
        .clone()
        .expect("ready receiver settled")
        .map_err(|error| error.to_string())?;
    Ok((ready.url, ready.authentication_cookie))
}

/// One UI-safe account stream fact. State values are already projected down to
/// the oracle desktop shape and never carry credentials or verifier material.
#[derive(Clone, Debug)]
pub enum NativeAccountStreamEvent {
    Update {
        credentials_changed: bool,
        state: Value,
    },
    Failed,
    Expired,
}

/// Bounded, explicitly owned reconnecting account stream. The watch channel in
/// the shell is bounded; this task applies backpressure instead of accumulating
/// frames, and dropping the control aborts the websocket lifetime.
pub struct NativeAccountWatch {
    stop: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

impl NativeAccountWatch {
    pub fn start(
        backend: Arc<dsh_host::supervisor::BackendController<dsh_host::supervisor::ProcessBackend>>,
        events: tokio::sync::mpsc::Sender<NativeAccountStreamEvent>,
    ) -> Self {
        let (stop, mut stop_rx) = watch::channel(false);
        let task = tokio::spawn(async move {
            loop {
                if *stop_rx.borrow() {
                    break;
                }
                let ready = host_ready_endpoint(&backend).await;
                let Ok((base_url, cookie)) = ready else {
                    if wait_or_stop(&mut stop_rx, Duration::from_millis(500)).await {
                        break;
                    }
                    continue;
                };
                let client = HostUnaryClient::new(base_url, cookie);
                match account_watch_generation(client, events.clone(), &mut stop_rx).await {
                    AccountWatchOutcome::Stopped => break,
                    AccountWatchOutcome::Failed => {
                        if events.send(NativeAccountStreamEvent::Failed).await.is_err() {
                            break;
                        }
                        if wait_or_stop(&mut stop_rx, Duration::from_secs(1)).await {
                            break;
                        }
                    }
                }
            }
        });
        Self { stop, task }
    }
}

impl Drop for NativeAccountWatch {
    fn drop(&mut self) {
        self.stop.send_replace(true);
        self.task.abort();
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AccountWatchOutcome {
    Failed,
    Stopped,
}

async fn wait_or_stop(stop: &mut watch::Receiver<bool>, duration: Duration) -> bool {
    tokio::select! {
        _ = tokio::time::sleep(duration) => false,
        changed = stop.changed() => changed.is_err() || *stop.borrow(),
    }
}

fn browser_destination_valid(value: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(value) else {
        return false;
    };
    let loopback = matches!(
        url.host_str(),
        Some("localhost" | "127.0.0.1" | "::1" | "[::1]")
    );
    url.username().is_empty()
        && url.password().is_none()
        && (url.scheme() == "https" || (loopback && url.scheme() == "http"))
}

/// Project the host account view exactly like the Electron desktop adapter:
/// fixed safe fields only, validated browser destinations, no token, verifier,
/// sign-out reason, or server-authored extra field crosses into the shell.
pub fn sanitize_account_view(value: &Value) -> Result<Value, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "desktop account: invalid state".to_owned())?;
    let status = object
        .get("status")
        .and_then(Value::as_str)
        .filter(|status| matches!(*status, "signed-out" | "credential-stored"))
        .ok_or_else(|| "desktop account: invalid state".to_owned())?;
    if !object.contains_key("attempt") {
        return Err("desktop account: invalid state".into());
    }
    let links = object
        .get("links")
        .and_then(Value::as_object)
        .ok_or_else(|| "desktop account: invalid platform links".to_owned())?;
    let usage = links
        .get("usageUrl")
        .and_then(Value::as_str)
        .ok_or_else(|| "desktop account: invalid platform links".to_owned())?;
    let top_up = links
        .get("topUpUrl")
        .and_then(Value::as_str)
        .ok_or_else(|| "desktop account: invalid platform links".to_owned())?;
    if !browser_destination_valid(usage) || !browser_destination_valid(top_up) {
        return Err("desktop account: invalid browser destination".into());
    }
    let attempt_value = object.get("attempt").unwrap_or(&Value::Null);
    let attempt = if attempt_value.is_null() {
        Value::Null
    } else {
        let attempt = attempt_value
            .as_object()
            .ok_or_else(|| "desktop account: invalid attempt".to_owned())?;
        let id = attempt
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| "desktop account: invalid attempt".to_owned())?;
        let phase = attempt
            .get("phase")
            .and_then(Value::as_str)
            .filter(|phase| {
                matches!(
                    *phase,
                    "initializing"
                        | "waiting-browser"
                        | "exchanging"
                        | "committing"
                        | "succeeded"
                        | "cancelled"
                        | "expired"
                        | "failed"
                )
            })
            .ok_or_else(|| "desktop account: invalid attempt".to_owned())?;
        let mut projected = serde_json::Map::new();
        projected.insert("id".into(), json!(id));
        projected.insert("phase".into(), json!(phase));
        if let Some(authorize) = attempt.get("authorizeUrl") {
            let authorize = authorize
                .as_str()
                .ok_or_else(|| "desktop account: invalid attempt".to_owned())?;
            if !browser_destination_valid(authorize) {
                return Err("desktop account: invalid browser destination".into());
            }
            projected.insert("authorizeUrl".into(), json!(authorize));
        }
        if let Some(expires) = attempt.get("expiresAt") {
            if !expires.as_f64().is_some_and(f64::is_finite) {
                return Err("desktop account: invalid attempt".into());
            }
            projected.insert("expiresAt".into(), expires.clone());
        }
        if let Some(code) = attempt.get("errorCode") {
            let code = code
                .as_str()
                .filter(|code| {
                    matches!(
                        *code,
                        "no-response" | "network" | "protocol" | "expired" | "storage"
                    )
                })
                .ok_or_else(|| "desktop account: invalid attempt".to_owned())?;
            projected.insert("errorCode".into(), json!(code));
        }
        Value::Object(projected)
    };
    Ok(json!({
        "status": status,
        "links": { "usageUrl": usage, "topUpUrl": top_up },
        "attempt": attempt,
    }))
}

const ACCOUNT_STREAM_FRAME_BYTES: usize = 65_536;

async fn account_watch_generation(
    client: HostUnaryClient,
    events: tokio::sync::mpsc::Sender<NativeAccountStreamEvent>,
    stop: &mut watch::Receiver<bool>,
) -> AccountWatchOutcome {
    let outcome = account_watch_generation_inner(client, events, stop).await;
    match outcome {
        Ok(()) => AccountWatchOutcome::Stopped,
        Err(()) => AccountWatchOutcome::Failed,
    }
}

async fn account_watch_generation_inner(
    client: HostUnaryClient,
    events: tokio::sync::mpsc::Sender<NativeAccountStreamEvent>,
    stop: &mut watch::Receiver<bool>,
) -> Result<(), ()> {
    let request = tokio_tungstenite::tungstenite::http::Request::builder()
        .uri(mux_url(client.base_url()))
        .header("cookie", client.cookie())
        .header("origin", client.base_url())
        .body(())
        .map_err(|_| ())?;
    let (socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .map_err(|_| ())?;
    let (mut writer, mut reader) = socket.split();
    let account_stream = uuid::Uuid::new_v4().to_string();
    let expiry_stream = uuid::Uuid::new_v4().to_string();
    for (stream_id, endpoint) in [
        (&expiry_stream, "account/watchExpiry"),
        (&account_stream, "account/watch"),
    ] {
        let open = json!({
            "type": "open",
            "streamId": stream_id,
            "endpoint": endpoint,
            "payload": { "args": {} },
        });
        writer
            .send(Message::Text(open.to_string().into()))
            .await
            .map_err(|_| ())?;
    }
    loop {
        let message = tokio::select! {
            frame = reader.next() => frame,
            changed = stop.changed() => {
                if changed.is_err() || *stop.borrow() {
                    for stream_id in [&account_stream, &expiry_stream] {
                        let cancel = json!({ "type": "cancel", "streamId": stream_id });
                        let _ = writer.send(Message::Text(cancel.to_string().into())).await;
                    }
                    let _ = writer.close().await;
                    return Ok(());
                }
                continue;
            }
        };
        let Some(message) = message else {
            return Err(());
        };
        let message = message.map_err(|_| ())?;
        let Message::Text(text) = message else {
            if matches!(message, Message::Close(_)) {
                return Err(());
            }
            continue;
        };
        if text.len() > ACCOUNT_STREAM_FRAME_BYTES {
            return Err(());
        }
        let frame: Value = serde_json::from_str(&text).map_err(|_| ())?;
        let stream_id = frame.get("streamId").and_then(Value::as_str);
        let is_account = stream_id == Some(account_stream.as_str());
        let is_expiry = stream_id == Some(expiry_stream.as_str());
        if !is_account && !is_expiry {
            return Err(());
        }
        match frame.get("type").and_then(Value::as_str) {
            Some("item") if is_expiry => {
                if frame.get("value").and_then(Value::as_str) == Some("session-expired")
                    && events
                        .send(NativeAccountStreamEvent::Expired)
                        .await
                        .is_err()
                {
                    return Ok(());
                }
            }
            Some("item") => {
                let update = frame.get("value").ok_or(())?;
                let kind = update
                    .get("type")
                    .and_then(Value::as_str)
                    .filter(|kind| matches!(*kind, "snapshot" | "credentials-changed"))
                    .ok_or(())?;
                let state =
                    sanitize_account_view(update.get("state").ok_or(())?).map_err(|_| ())?;
                if events
                    .send(NativeAccountStreamEvent::Update {
                        credentials_changed: kind == "credentials-changed",
                        state,
                    })
                    .await
                    .is_err()
                {
                    return Ok(());
                }
            }
            Some("error" | "end") => return Err(()),
            _ => {}
        }
    }
}

#[cfg(test)]
mod account_tests {
    use super::*;

    #[test]
    fn account_projection_drops_secrets_and_rejects_bad_destinations() {
        let safe = json!({
            "status": "signed-out",
            "token": "secret",
            "links": {"usageUrl": "https://platform.deepseek.com/usage", "topUpUrl": "https://platform.deepseek.com/top_up"},
            "attempt": {"id": "a", "phase": "waiting-browser", "authorizeUrl": "https://platform.deepseek.com/dsh/authorize", "codeVerifier": "secret"}
        });
        assert_eq!(
            sanitize_account_view(&safe).unwrap(),
            json!({
                "status": "signed-out",
                "links": {"usageUrl": "https://platform.deepseek.com/usage", "topUpUrl": "https://platform.deepseek.com/top_up"},
                "attempt": {"id": "a", "phase": "waiting-browser", "authorizeUrl": "https://platform.deepseek.com/dsh/authorize"}
            })
        );
        for url in [
            "javascript:alert(1)",
            "file:///tmp/x",
            "https://user:pw@example.com/x",
        ] {
            let mut bad = safe.clone();
            bad["links"]["usageUrl"] = json!(url);
            assert!(sanitize_account_view(&bad).is_err());
        }
    }
}

/// Owns the reconnecting `session/control` stream generation chain feeding
/// Host projection frames into the Client Session state. Each carrier
/// generation reinstalls the client state exactly as the oracle's connection
/// generation does: `handle_connected` realigns sequence spaces before the
/// opening baseline arrives, then frames apply in order. Dropping the control
/// aborts the carrier.
pub struct NativeSessionControl {
    stop: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

impl NativeSessionControl {
    pub fn start(client: HostUnaryClient, sessions: Arc<ClientSessions>) -> Self {
        let (stop, stop_rx) = watch::channel(false);
        let task = tokio::spawn(async move {
            loop {
                if *stop_rx.borrow() {
                    break;
                }
                session_control_generation(client.clone(), sessions.clone()).await;
                if *stop_rx.borrow() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
        });
        Self { stop, task }
    }
}

impl Drop for NativeSessionControl {
    fn drop(&mut self) {
        self.stop.send_replace(true);
        self.task.abort();
    }
}

async fn session_control_generation(client: HostUnaryClient, sessions: Arc<ClientSessions>) {
    let result: RemoteResult<()> = async {
        let mut url = format!("{}/api/remote.mux", client.base_url().trim_end_matches('/'));
        if let Some(rest) = url.strip_prefix("https://") {
            url = format!("wss://{rest}");
        } else if let Some(rest) = url.strip_prefix("http://") {
            url = format!("ws://{rest}");
        }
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
        let open = json!({
            "type": "open",
            "streamId": stream_id,
            "endpoint": "session/control",
            "payload": { "args": {} },
        });
        writer
            .send(Message::Text(open.to_string().into()))
            .await
            .map_err(transport_error)?;
        // The carrier is open: realign every projection sequence space before
        // the generation's opening baseline, mirroring the oracle's
        // connection-generation `handleConnected` ordering.
        sessions.handle_connected();
        let mut baseline = false;
        while let Some(message) = reader.next().await {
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
                    let control_frame: SessionControlFrame = serde_json::from_value(value)
                        .map_err(|error| failure("gateway/result-invalid", error.to_string()))?;
                    match (&control_frame, baseline) {
                        (SessionControlFrame::Baseline { .. }, true) => {
                            return Err(failure(
                                "gateway/result-invalid",
                                "session/control emitted more than one baseline",
                            ));
                        }
                        (SessionControlFrame::Baseline { .. }, false) => baseline = true,
                        (SessionControlFrame::Projection { .. }, false) => {
                            return Err(failure(
                                "gateway/result-invalid",
                                "session/control emitted a projection before its baseline",
                            ));
                        }
                        _ => {}
                    }
                    sessions.handle_control_frame(control_frame);
                }
                Some("error") => {
                    let error = frame.get("error").cloned().unwrap_or(Value::Null);
                    let remote: RemoteFailure =
                        serde_json::from_value(error).unwrap_or_else(|_| {
                            failure("gateway/internal", "Remote control stream failed")
                        });
                    return Err(remote);
                }
                Some("end") => {
                    return Err(failure(
                        "gateway/internal",
                        "session/control stream ended without a terminal result",
                    ));
                }
                _ => {}
            }
        }
        if baseline {
            Ok(())
        } else {
            Err(failure(
                "gateway/internal",
                "session/control disconnected before its baseline",
            ))
        }
    }
    .await;
    if let Err(error) = result {
        eprintln!("dsh-gpui: session control stream generation failed: {error}");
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
