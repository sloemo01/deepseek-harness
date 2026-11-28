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
use dsh_api_workspace_controller::units::u005a as workspace_api;
use dsh_api_workspace_controller::units::u005a::WorkspaceFollowSink;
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

    async fn unary_args<Response>(&self, endpoint: &str, args: Value) -> RemoteResult<Response>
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
        let request = serde_json::to_value(request)
            .map_err(|error| failure("gateway/result-invalid", error.to_string()))?;
        self.unary_args(endpoint, json!({ argument_name: request }))
            .await
    }

    async fn unary_noargs<Response>(&self, endpoint: &str) -> RemoteResult<Response>
    where
        Response: DeserializeOwned,
    {
        self.unary_args(endpoint, json!({})).await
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

fn workspace_result<T>(result: RemoteResult<T>) -> workspace_api::RemoteResult<T> {
    match result {
        Ok(value) => workspace_api::RemoteResult::Ok(value),
        Err(error) => workspace_api::RemoteResult::Err(workspace_failure(error)),
    }
}

fn workspace_internal(message: impl Into<String>) -> workspace_api::RemoteFailure {
    workspace_api::RemoteFailure {
        code: "gateway/internal".into(),
        message: message.into(),
        details: json!({}),
    }
}

/// Generated `workspace` Remote namespace backed by the authenticated Host unary transport.
pub struct NativeWorkspaceNamespace {
    client: HostUnaryClient,
}

impl NativeWorkspaceNamespace {
    pub fn new(client: HostUnaryClient) -> Self {
        Self { client }
    }

    pub fn client(&self) -> HostUnaryClient {
        self.client.clone()
    }
}

#[async_trait]
impl workspace_api::WorkspaceRemote for NativeWorkspaceNamespace {
    async fn create(
        &self,
        input: workspace_api::WorkspaceCreateRequest,
    ) -> workspace_api::RemoteResult<workspace_api::WorkspaceCreateValue> {
        workspace_result(
            self.client
                .unary("workspace/create", "request", &input)
                .await,
        )
    }

    async fn initialize_default(
        &self,
        signal: Option<workspace_api::CancellationToken>,
    ) -> workspace_api::RemoteResult<Option<workspace_api::WorkspaceValue>> {
        if signal.is_some_and(|signal| signal.is_cancelled()) {
            return workspace_api::RemoteResult::Err(workspace_api::RemoteFailure {
                code: "gateway/cancelled".into(),
                message: "workspace initialization was cancelled".into(),
                details: json!({}),
            });
        }
        workspace_result(
            self.client
                .unary_noargs("workspace/initializeDefault")
                .await,
        )
    }

    async fn rename(
        &self,
        input: workspace_api::WorkspaceRenameRequest,
    ) -> workspace_api::RemoteResult<workspace_api::WorkspaceValue> {
        workspace_result(
            self.client
                .unary("workspace/rename", "request", &input)
                .await,
        )
    }

    async fn delete(
        &self,
        input: workspace_api::WorkspaceDeleteRequest,
    ) -> workspace_api::RemoteResult<workspace_api::WorkspaceDeleteValue> {
        workspace_result(
            self.client
                .unary("workspace/delete", "request", &input)
                .await,
        )
    }

    async fn insert_before(
        &self,
        input: workspace_api::WorkspaceInsertBeforeRequest,
    ) -> workspace_api::RemoteResult<workspace_api::WorkspaceOrderValue> {
        workspace_result(
            self.client
                .unary("workspace/insertBefore", "request", &input)
                .await,
        )
    }

    async fn insert_session_before(
        &self,
        input: workspace_api::WorkspaceInsertSessionBeforeRequest,
    ) -> workspace_api::RemoteResult<workspace_api::WorkspaceValue> {
        workspace_result(
            self.client
                .unary("workspace/insertSessionBefore", "request", &input)
                .await,
        )
    }

    async fn archive_session(
        &self,
        input: workspace_api::WorkspaceArchiveSessionRequest,
    ) -> workspace_api::RemoteResult<workspace_api::WorkspaceArchiveValue> {
        workspace_result(
            self.client
                .unary("workspace/archiveSession", "request", &input)
                .await,
        )
    }

    async fn unarchive_session(
        &self,
        input: workspace_api::WorkspaceUnarchiveSessionRequest,
    ) -> workspace_api::RemoteResult<workspace_api::WorkspaceArchiveValue> {
        workspace_result(
            self.client
                .unary("workspace/unarchiveSession", "request", &input)
                .await,
        )
    }

    async fn pin_session(
        &self,
        input: workspace_api::WorkspacePinSessionRequest,
    ) -> workspace_api::RemoteResult<workspace_api::WorkspacePinValue> {
        workspace_result(
            self.client
                .unary("workspace/pinSession", "request", &input)
                .await,
        )
    }

    async fn unpin_session(
        &self,
        input: workspace_api::WorkspaceUnpinSessionRequest,
    ) -> workspace_api::RemoteResult<workspace_api::WorkspacePinValue> {
        workspace_result(
            self.client
                .unary("workspace/unpinSession", "request", &input)
                .await,
        )
    }
}

/// Generated `directoryPicker` namespace face used by the native add-workspace flow.
#[derive(Clone)]
pub struct NativeDirectoryPickerNamespace {
    client: HostUnaryClient,
}

impl NativeDirectoryPickerNamespace {
    pub fn new(client: HostUnaryClient) -> Self {
        Self { client }
    }

    pub async fn pick(&self) -> RemoteResult<Option<String>> {
        self.client.unary_noargs("directoryPicker/pick").await
    }

    pub async fn list(&self, path: Option<&str>) -> RemoteResult<workspace_api::DirectoryListing> {
        let args = match path {
            Some(path) => json!({ "path": path }),
            None => json!({}),
        };
        self.client.unary_args("directoryPicker/list", args).await
    }

    pub async fn create_directory(&self, path: &str, name: &str) -> RemoteResult<String> {
        self.client
            .unary_args(
                "directoryPicker/createDirectory",
                json!({ "path": path, "name": name }),
            )
            .await
    }
}

fn websocket_url(base_url: &str) -> String {
    let mut url = format!("{}/api/remote.mux", base_url.trim_end_matches('/'));
    if let Some(rest) = url.strip_prefix("https://") {
        url = format!("wss://{rest}");
    } else if let Some(rest) = url.strip_prefix("http://") {
        url = format!("ws://{rest}");
    }
    url
}

fn accept_workspace_frame(
    model: &workspace_api::ClientWorkspaceModel,
    frame: workspace_api::WorkspaceFollowFrame,
    baseline_seen: bool,
) -> Result<bool, workspace_api::RemoteFailure> {
    use workspace_api::WorkspaceFollowFrame as Frame;
    match frame {
        Frame::Baseline { value } => {
            if baseline_seen {
                return Err(workspace_internal(
                    "Workspace state stream emitted more than one opening snapshot",
                ));
            }
            model.replace_baseline(*value);
            Ok(true)
        }
        Frame::Replace { value } => {
            if !baseline_seen {
                return Err(workspace_internal(
                    "Workspace state stream emitted an update before its opening snapshot",
                ));
            }
            model.replace_baseline(*value);
            Ok(true)
        }
        Frame::Upsert { workspace } => {
            if !baseline_seen {
                return Err(workspace_internal(
                    "Workspace state stream emitted an update before its opening snapshot",
                ));
            }
            model.upsert_view(*workspace);
            Ok(true)
        }
        Frame::Remove { workspace_id } => {
            if !baseline_seen {
                return Err(workspace_internal(
                    "Workspace state stream emitted an update before its opening snapshot",
                ));
            }
            model.remove_view(&workspace_id);
            Ok(true)
        }
        Frame::Order { workspace_ids } => {
            if !baseline_seen {
                return Err(workspace_internal(
                    "Workspace state stream emitted an update before its opening snapshot",
                ));
            }
            model.replace_order(workspace_ids);
            Ok(true)
        }
        Frame::Archived {
            archived_session_ids,
        } => {
            if !baseline_seen {
                return Err(workspace_internal(
                    "Workspace state stream emitted an update before its opening snapshot",
                ));
            }
            model.replace_archived(archived_session_ids);
            Ok(true)
        }
        Frame::Pinned { pinned_session_ids } => {
            if !baseline_seen {
                return Err(workspace_internal(
                    "Workspace state stream emitted an update before its opening snapshot",
                ));
            }
            model.replace_pinned(pinned_session_ids);
            Ok(true)
        }
    }
}

async fn workspace_follow_generation(
    client: HostUnaryClient,
    model: Arc<workspace_api::ClientWorkspaceModel>,
    mut stop: watch::Receiver<bool>,
) -> Result<(), workspace_api::RemoteFailure> {
    let request = tokio_tungstenite::tungstenite::http::Request::builder()
        .uri(websocket_url(client.base_url()))
        .header("cookie", client.cookie())
        .header("origin", client.base_url())
        .body(())
        .map_err(|error| workspace_internal(format!("Host transport failed: {error}")))?;
    let (socket, _) = tokio_tungstenite::connect_async(request)
        .await
        .map_err(|error| workspace_internal(format!("Host transport failed: {error}")))?;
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
        .map_err(|error| workspace_internal(format!("Host transport failed: {error}")))?;
    let mut baseline_seen = false;
    while let Some(message) = reader.next().await {
        if *stop.borrow() {
            return Ok(());
        }
        let message = message
            .map_err(|error| workspace_internal(format!("Host transport failed: {error}")))?;
        let Message::Text(text) = message else {
            if matches!(message, Message::Close(_)) {
                break;
            }
            continue;
        };
        let frame: Value = serde_json::from_str(&text)
            .map_err(|error| workspace_internal(format!("Host transport failed: {error}")))?;
        match frame.get("type").and_then(Value::as_str) {
            Some("item") => {
                let value = frame.get("value").cloned().unwrap_or(Value::Null);
                let follow_frame: workspace_api::WorkspaceFollowFrame =
                    serde_json::from_value(value).map_err(|error| {
                        workspace_internal(format!("gateway/result-invalid: {error}"))
                    })?;
                match accept_workspace_frame(&model, follow_frame, baseline_seen) {
                    Ok(accepted) => baseline_seen = accepted,
                    Err(error) => return Err(error),
                }
            }
            Some("error") => {
                let error = frame.get("error").cloned().unwrap_or(Value::Null);
                let remote: workspace_api::RemoteFailure = serde_json::from_value(error)
                    .unwrap_or_else(|_| workspace_internal("Workspace state stream failed"));
                return Err(remote);
            }
            Some("end") => break,
            _ => {}
        }
    }
    Err(workspace_internal(
        "Workspace state stream ended without a terminal result",
    ))
}

/// Owned Workspace follow stream. Carrier loss reconnects a new generation;
/// protocol/business failures are terminal and remain in the model snapshot.
pub struct NativeWorkspaceFollow {
    stop: watch::Sender<bool>,
    task: tokio::task::JoinHandle<()>,
}

impl NativeWorkspaceFollow {
    pub fn start(client: HostUnaryClient, model: Arc<workspace_api::ClientWorkspaceModel>) -> Self {
        let (stop, _) = watch::channel(false);
        let stop_task = stop.clone();
        let task = tokio::spawn(async move {
            loop {
                if *stop_task.borrow() {
                    break;
                }
                let result = workspace_follow_generation(
                    client.clone(),
                    model.clone(),
                    stop_task.subscribe(),
                )
                .await;
                if *stop_task.borrow() {
                    break;
                }
                match result {
                    Ok(()) => break,
                    Err(error) if error.code == "gateway/internal" => {
                        model.handle_carrier_failure();
                        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                    }
                    Err(error) => {
                        model.handle_stream_failure(error);
                        break;
                    }
                }
            }
        });
        Self { stop, task }
    }

    pub async fn dispose(self) {
        self.stop.send_replace(true);
        self.task.abort();
    }
}

/// Complete native Remote faces for one authenticated Host generation.
pub struct NativeRemoteBundle {
    pub sessions: SessionRemotes,
    pub workspace: Arc<NativeWorkspaceNamespace>,
    pub directory_picker: NativeDirectoryPickerNamespace,
}

pub fn native_remote_bundle(
    base_url: impl Into<String>,
    cookie: impl Into<String>,
) -> NativeRemoteBundle {
    let client = HostUnaryClient::new(base_url, cookie);
    NativeRemoteBundle {
        sessions: SessionRemotes {
            session: Arc::new(NativeSessionNamespace::new(client.clone())),
            subagents: Arc::new(NativeSubagentsNamespace {
                client: client.clone(),
            }),
            commands: Arc::new(NativeCommandsNamespace {
                client: client.clone(),
            }),
            event_streams: Arc::new(NativeSessionEventStreamFactory::new(client.clone())),
        },
        workspace: Arc::new(NativeWorkspaceNamespace::new(client.clone())),
        directory_picker: NativeDirectoryPickerNamespace::new(client),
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
