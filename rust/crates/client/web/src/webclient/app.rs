//! Browser composition root for the first useful Rust/WASM product surface.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use dsh_client_ui_core::composer::{
    AttachmentUploadState, BrowserSubmitMachine as SubmitMachine,
    BrowserSubmitOutcome as SubmitOutcome, ComposerAttachment, ComposerDraft, parse_command_line,
};
use dsh_client_ui_core::conversation::{
    SessionFollowFrame, SessionSummary, TranscriptProjection, TranscriptRow,
};
use dsh_client_ui_core::workspace::{WorkspaceFollowFrame, WorkspaceProjection, WorkspaceView};
use dsh_client_ui_leptos::composer::ComposerPanel;
use dsh_client_ui_leptos::conversation::ConversationTranscript;
use dsh_client_ui_leptos::workspace::WorkspaceNavigator;
use gloo_net::http::Request;
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use serde_json::{Value, json};
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::{AbortController, CloseEvent, ErrorEvent, MessageEvent, WebSocket, XmlHttpRequest};

const RECONNECT_DELAY_MS: u32 = 700;
const FILE_UPLOAD_PATH: &str = "/api/session/uploadFileBinary";

fn mint_id(prefix: &str) -> String {
    let random = (js_sys::Math::random() * f64::from(u32::MAX)) as u32;
    let time = js_sys::Date::now() as u64;
    format!("{prefix}-{time:x}-{random:x}")
}

fn percent_encode(value: &str) -> String {
    let mut output = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            output.push(char::from(byte));
        } else {
            output.push_str(&format!("%{byte:02X}"));
        }
    }
    output
}

fn window() -> Option<web_sys::Window> {
    web_sys::window()
}

fn websocket_url() -> Result<String, String> {
    let window = window().ok_or("browser window is unavailable")?;
    let location = window.location();
    let protocol = location
        .protocol()
        .map_err(|_| "location protocol is unavailable")?;
    let host = location
        .host()
        .map_err(|_| "location host is unavailable")?;
    let scheme = if protocol == "https:" { "wss:" } else { "ws:" };
    Ok(format!("{scheme}//{host}/api/remote.mux"))
}

/// Canonical Typert unary `/api/<endpoint>` call. The payload argument is the
/// generated method argument map, nested under `args` exactly as Typert emits.
async fn unary(endpoint: &str, args: Value) -> Result<Value, String> {
    unary_with_signal(endpoint, args, None).await
}

async fn unary_with_signal(
    endpoint: &str,
    args: Value,
    signal: Option<&web_sys::AbortSignal>,
) -> Result<Value, String> {
    let rpc_id = mint_id("rpc");
    let envelope = json!({
        "type": "client-request",
        "rpcId": rpc_id,
        "method": endpoint,
        "payload": { "args": args },
    });
    let response = Request::post(&format!("/api/{endpoint}"))
        .header("content-type", "application/json")
        .abort_signal(signal)
        .body(envelope.to_string())
        .map_err(|error| format!("unable to encode {endpoint}: {error}"))?
        .send()
        .await
        .map_err(|error| format!("transport failure for {endpoint}: {error}"))?;
    if !response.ok() {
        return Err(format!(
            "transport failure for {endpoint}: HTTP {}",
            response.status()
        ));
    }
    let body: Value = response
        .json()
        .await
        .map_err(|error| format!("invalid JSON response for {endpoint}: {error}"))?;
    if body.get("type").and_then(Value::as_str) != Some("server-response") {
        return Err(format!("invalid response envelope for {endpoint}"));
    }
    if body.get("rpcId").and_then(Value::as_str) != Some(rpc_id.as_str()) {
        return Err(format!("rpcId mismatch for {endpoint}"));
    }
    let result = body
        .get("result")
        .ok_or_else(|| format!("missing result for {endpoint}"))?;
    if result.get("ok").and_then(Value::as_bool) == Some(true) {
        Ok(result.get("value").cloned().unwrap_or(Value::Null))
    } else {
        let error = result.get("error").cloned().unwrap_or(Value::Null);
        let code = error
            .get("code")
            .and_then(Value::as_str)
            .unwrap_or("remote/error");
        let message = error
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("Remote call failed");
        Err(format!("{code}: {message}"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StreamTerminal {
    End,
    Error,
    Closed,
}

struct StreamHandlers {
    item: Rc<dyn Fn(Value)>,
    terminal: Rc<dyn Fn(StreamTerminal)>,
}

/// One canonical `/api/remote.mux` carrier. Workspace and session follows are
/// logical streams multiplexed on this socket; reconnecting replaces the whole
/// carrier and then re-opens their baselines rather than replaying items.
struct RemoteMux {
    socket: WebSocket,
    handlers: Rc<RefCell<HashMap<String, StreamHandlers>>>,
    pending: Rc<RefCell<Vec<String>>>,
    _open: Closure<dyn FnMut()>,
    _message: Closure<dyn FnMut(MessageEvent)>,
    _close: Closure<dyn FnMut(CloseEvent)>,
    _error: Closure<dyn FnMut(ErrorEvent)>,
}

impl RemoteMux {
    fn connect() -> Result<Rc<Self>, String> {
        let socket = WebSocket::new(&websocket_url()?).map_err(|error| {
            error
                .as_string()
                .unwrap_or_else(|| "unable to open Remote mux".into())
        })?;
        let handlers = Rc::new(RefCell::new(HashMap::<String, StreamHandlers>::new()));
        let pending = Rc::new(RefCell::new(Vec::<String>::new()));
        let terminal_notified = Rc::new(Cell::new(false));

        let open_socket = socket.clone();
        let open_pending = pending.clone();
        let open = Closure::wrap(Box::new(move || {
            for frame in open_pending.borrow_mut().drain(..) {
                let _ = open_socket.send_with_str(&frame);
            }
        }) as Box<dyn FnMut()>);
        socket.set_onopen(Some(open.as_ref().unchecked_ref()));

        let message_handlers = handlers.clone();
        let message = Closure::wrap(Box::new(move |event: MessageEvent| {
            let Some(text) = event.data().as_string() else {
                return;
            };
            let Ok(frame) = serde_json::from_str::<Value>(&text) else {
                return;
            };
            let Some(stream_id) = frame.get("streamId").and_then(Value::as_str) else {
                return;
            };
            let handler = message_handlers
                .borrow()
                .get(stream_id)
                .map(|handler| (handler.item.clone(), handler.terminal.clone()));
            let Some((on_item, on_terminal)) = handler else {
                return;
            };
            match frame.get("type").and_then(Value::as_str) {
                Some("item") => on_item(frame.get("value").cloned().unwrap_or(Value::Null)),
                Some("end") => {
                    message_handlers.borrow_mut().remove(stream_id);
                    on_terminal(StreamTerminal::End);
                }
                Some("error") => {
                    message_handlers.borrow_mut().remove(stream_id);
                    on_terminal(StreamTerminal::Error);
                }
                _ => {}
            }
        }) as Box<dyn FnMut(MessageEvent)>);
        socket.set_onmessage(Some(message.as_ref().unchecked_ref()));

        let close_handlers = handlers.clone();
        let close_notified = terminal_notified.clone();
        let close = Closure::wrap(Box::new(move |_: CloseEvent| {
            if close_notified.replace(true) {
                return;
            }
            let handlers = close_handlers
                .borrow_mut()
                .drain()
                .map(|(_, handler)| handler.terminal)
                .collect::<Vec<_>>();
            for terminal in handlers {
                terminal(StreamTerminal::Closed);
            }
        }) as Box<dyn FnMut(CloseEvent)>);
        socket.set_onclose(Some(close.as_ref().unchecked_ref()));

        let error_handlers = handlers.clone();
        let error_notified = terminal_notified.clone();
        let error = Closure::wrap(Box::new(move |_: ErrorEvent| {
            if error_notified.replace(true) {
                return;
            }
            let handlers = error_handlers
                .borrow_mut()
                .drain()
                .map(|(_, handler)| handler.terminal)
                .collect::<Vec<_>>();
            for terminal in handlers {
                terminal(StreamTerminal::Error);
            }
        }) as Box<dyn FnMut(ErrorEvent)>);
        socket.set_onerror(Some(error.as_ref().unchecked_ref()));

        Ok(Rc::new(Self {
            socket,
            handlers,
            pending,
            _open: open,
            _message: message,
            _close: close,
            _error: error,
        }))
    }

    fn open_stream(
        self: &Rc<Self>,
        endpoint: &str,
        args: Value,
        on_item: Rc<dyn Fn(Value)>,
        on_terminal: Rc<dyn Fn(StreamTerminal)>,
    ) -> String {
        let stream_id = mint_id("stream");
        self.handlers.borrow_mut().insert(
            stream_id.clone(),
            StreamHandlers {
                item: on_item,
                terminal: on_terminal,
            },
        );
        let frame = json!({
            "type":"open",
            "streamId":stream_id,
            "endpoint":endpoint,
            "payload":{"args":args},
        })
        .to_string();
        if self.socket.ready_state() == WebSocket::OPEN {
            let _ = self.socket.send_with_str(&frame);
        } else {
            self.pending.borrow_mut().push(frame);
        }
        stream_id
    }

    fn close_stream(&self, stream_id: &str) {
        if self.handlers.borrow_mut().remove(stream_id).is_some()
            && self.socket.ready_state() == WebSocket::OPEN
        {
            let cancel = json!({"type":"cancel","streamId":stream_id}).to_string();
            let _ = self.socket.send_with_str(&cancel);
        }
    }
}

impl Drop for RemoteMux {
    fn drop(&mut self) {
        if self.socket.ready_state() <= WebSocket::OPEN {
            let _ = self.socket.close();
        }
    }
}

struct UploadTransaction {
    xhr: XmlHttpRequest,
    _progress: Closure<dyn FnMut(web_sys::ProgressEvent)>,
    _load: Closure<dyn FnMut(web_sys::Event)>,
}

#[derive(Clone)]
struct AppStore {
    workspaces: RwSignal<Vec<WorkspaceView>>,
    sessions: RwSignal<Vec<SessionSummary>>,
    archived_session_ids: RwSignal<Vec<String>>,
    pinned_session_ids: RwSignal<Vec<String>>,
    selected_workspace: RwSignal<Option<String>>,
    selected_session: RwSignal<Option<String>>,
    rows: RwSignal<Vec<TranscriptRow>>,
    composer_text: RwSignal<String>,
    attachments: RwSignal<Vec<ComposerAttachment>>,
    busy: RwSignal<bool>,
    status: RwSignal<String>,
    error: RwSignal<Option<String>>,
    submit_machine: RwSignal<SubmitMachine>,
    workspace_projection: Rc<RefCell<WorkspaceProjection>>,
    transcript_projection: Rc<RefCell<TranscriptProjection>>,
    mux: Rc<RefCell<Option<Rc<RemoteMux>>>>,
    workspace_stream_id: Rc<RefCell<Option<String>>>,
    session_stream_id: Rc<RefCell<Option<String>>>,
    workspace_generation: Rc<Cell<u64>>,
    session_generation: Rc<Cell<u64>>,
    reconnect_nonce: RwSignal<u64>,
    uploads: Rc<RefCell<HashMap<String, UploadTransaction>>>,
    upload_files: Rc<RefCell<HashMap<String, web_sys::File>>>,
    command_abort: Rc<RefCell<Option<AbortController>>>,
}

impl AppStore {
    fn new() -> Self {
        Self {
            workspaces: RwSignal::new(Vec::new()),
            sessions: RwSignal::new(Vec::new()),
            archived_session_ids: RwSignal::new(Vec::new()),
            pinned_session_ids: RwSignal::new(Vec::new()),
            selected_workspace: RwSignal::new(None),
            selected_session: RwSignal::new(None),
            rows: RwSignal::new(Vec::new()),
            composer_text: RwSignal::new(String::new()),
            attachments: RwSignal::new(Vec::new()),
            busy: RwSignal::new(false),
            status: RwSignal::new("Connecting".into()),
            error: RwSignal::new(None),
            submit_machine: RwSignal::new(SubmitMachine::default()),
            workspace_projection: Rc::new(RefCell::new(WorkspaceProjection::default())),
            transcript_projection: Rc::new(RefCell::new(TranscriptProjection::default())),
            mux: Rc::new(RefCell::new(None)),
            workspace_stream_id: Rc::new(RefCell::new(None)),
            session_stream_id: Rc::new(RefCell::new(None)),
            workspace_generation: Rc::new(Cell::new(0)),
            session_generation: Rc::new(Cell::new(0)),
            reconnect_nonce: RwSignal::new(0),
            uploads: Rc::new(RefCell::new(HashMap::new())),
            upload_files: Rc::new(RefCell::new(HashMap::new())),
            command_abort: Rc::new(RefCell::new(None)),
        }
    }

    fn draft(&self) -> ComposerDraft {
        ComposerDraft {
            text: self.composer_text.get_untracked(),
            attachments: self.attachments.get_untracked(),
        }
    }

    fn set_error(&self, message: impl Into<String>) {
        self.error.set(Some(message.into()));
    }

    fn clear_error(&self) {
        self.error.set(None);
    }
}

fn publish_workspace_projection(store: &AppStore) {
    let projection = store.workspace_projection.borrow();
    store.workspaces.set(projection.items.clone());
    store
        .archived_session_ids
        .set(projection.archived_session_ids.clone());
    store
        .pinned_session_ids
        .set(projection.pinned_session_ids.clone());
    if store.selected_workspace.get_untracked().is_none()
        && let Some(first) = projection.items.first()
    {
        store
            .selected_workspace
            .set(Some(first.workspace_id.clone()));
    }
}

fn connect_workspace_stream(store: AppStore) {
    store
        .workspace_generation
        .set(store.workspace_generation.get() + 1);
    let generation = store.workspace_generation.get();
    let mux = match RemoteMux::connect() {
        Ok(mux) => mux,
        Err(error) => {
            store.status.set("Reconnecting".into());
            store.set_error(error);
            store.reconnect_nonce.update(|nonce| *nonce += 1);
            return;
        }
    };
    store.mux.replace(Some(mux.clone()));
    store.workspace_stream_id.replace(None);
    store.session_stream_id.replace(None);
    let item_store = store.clone();
    let terminal_store = store.clone();
    let on_item =
        Rc::new(
            move |value: Value| match serde_json::from_value::<WorkspaceFollowFrame>(value) {
                Ok(frame) => {
                    item_store.workspace_projection.borrow_mut().apply(frame);
                    publish_workspace_projection(&item_store);
                    item_store.status.set("Connected".into());
                }
                Err(error) => item_store.set_error(format!("invalid workspace frame: {error}")),
            },
        );
    let on_terminal = Rc::new(move |_: StreamTerminal| {
        if terminal_store.workspace_generation.get() == generation {
            terminal_store.status.set("Reconnecting".into());
            terminal_store.reconnect_nonce.update(|nonce| *nonce += 1);
        }
    });
    let stream_id = mux.open_stream("workspace/follow", json!({}), on_item, on_terminal);
    store.workspace_stream_id.replace(Some(stream_id));
    if let Some(session_id) = store.selected_session.get_untracked() {
        connect_session_stream(store, session_id);
    }
}

fn connect_session_stream(store: AppStore, session_id: String) {
    store
        .session_generation
        .set(store.session_generation.get() + 1);
    let generation = store.session_generation.get();
    if let Some(mux) = store.mux.borrow().as_ref().cloned()
        && let Some(old_id) = store.session_stream_id.replace(None)
    {
        mux.close_stream(&old_id);
    }
    store.transcript_projection.borrow_mut().rows.clear();
    store.rows.set(Vec::new());
    let args = json!({
        "request": {
            "address": { "kind":"session", "sessionId": session_id },
            "activate": true,
            "assistantStream": true,
            "maxMessages": 50,
        }
    });
    let item_store = store.clone();
    let terminal_store = store.clone();
    let on_item =
        Rc::new(
            move |value: Value| match serde_json::from_value::<SessionFollowFrame>(value) {
                Ok(frame) => {
                    if let SessionFollowFrame::Event { event } = &frame {
                        match event.event_type.as_str() {
                            "turn/start" => item_store.busy.set(true),
                            "turn/end" => {
                                item_store.busy.set(false);
                                item_store
                                    .submit_machine
                                    .update(|machine| machine.finish(SubmitOutcome::Finished));
                            }
                            _ => {}
                        }
                    }
                    item_store
                        .transcript_projection
                        .borrow_mut()
                        .apply_frame(frame);
                    let rows = item_store.transcript_projection.borrow().rows.clone();
                    item_store.rows.set(rows);
                    item_store.status.set("Connected".into());
                }
                Err(error) => item_store.set_error(format!("invalid session frame: {error}")),
            },
        );
    let on_terminal = Rc::new(move |terminal: StreamTerminal| {
        if terminal_store.session_generation.get() != generation {
            return;
        }
        if terminal == StreamTerminal::Error {
            terminal_store.set_error("Session stream failed");
        }
        terminal_store.status.set("Reconnecting".into());
        terminal_store.reconnect_nonce.update(|nonce| *nonce += 1);
    });
    let mux = match store.mux.borrow().as_ref().cloned() {
        Some(mux) => mux,
        None => match RemoteMux::connect() {
            Ok(mux) => {
                store.mux.replace(Some(mux.clone()));
                mux
            }
            Err(error) => {
                store.status.set("Reconnecting".into());
                store.set_error(error);
                store.reconnect_nonce.update(|nonce| *nonce += 1);
                return;
            }
        },
    };
    let stream_id = mux.open_stream("session/follow", args, on_item, on_terminal);
    store.session_stream_id.replace(Some(stream_id));
}

async fn refresh_sessions(store: AppStore) {
    match unary("session/list", json!({"_request":{}})).await {
        Ok(value) => match serde_json::from_value::<Vec<SessionSummary>>(
            value.get("items").cloned().unwrap_or(Value::Null),
        ) {
            Ok(items) => store.sessions.set(items),
            Err(error) => store.set_error(format!("invalid session list: {error}")),
        },
        Err(error) => store.set_error(error),
    }
}

fn update_attachment(store: &AppStore, attachment: ComposerAttachment) {
    store.attachments.update(|attachments| {
        if let Some(existing) = attachments
            .iter_mut()
            .find(|existing| existing.id == attachment.id)
        {
            *existing = attachment;
        }
    });
}

fn upload_file(store: AppStore, session_id: String, file: web_sys::File) {
    let id = mint_id("attachment");
    let name = file.name();
    let media_type = file.type_();
    let size = file.size() as u64;
    let mut attachment = ComposerAttachment {
        id: id.clone(),
        name: name.clone(),
        media_type: (!media_type.is_empty()).then_some(media_type.clone()),
        size,
        state: AttachmentUploadState::Uploading { loaded: 0 },
        receipt_id: None,
    };
    store
        .attachments
        .update(|attachments| attachments.push(attachment.clone()));
    store
        .upload_files
        .borrow_mut()
        .insert(id.clone(), file.clone());

    let mut query = format!(
        "sessionId={}&name={}",
        percent_encode(&session_id),
        percent_encode(&name)
    );
    if media_type.starts_with("image/") {
        query.push_str(&format!("&mediaType={}", percent_encode(&media_type)));
    }
    let url = format!("{FILE_UPLOAD_PATH}?{query}");
    let xhr = match XmlHttpRequest::new() {
        Ok(xhr) => xhr,
        Err(_) => {
            attachment.state = AttachmentUploadState::Failed {
                message: "XHR unavailable".into(),
            };
            update_attachment(&store, attachment);
            return;
        }
    };
    if xhr.open_with_async("POST", &url, true).is_err()
        || xhr
            .set_request_header("content-type", "application/octet-stream")
            .is_err()
    {
        attachment.state = AttachmentUploadState::Failed {
            message: "unable to open upload".into(),
        };
        update_attachment(&store, attachment);
        return;
    }

    let progress_store = store.clone();
    let progress_id = id.clone();
    let onprogress = Closure::wrap(Box::new(move |event: web_sys::ProgressEvent| {
        progress_store.attachments.update(|attachments| {
            if let Some(existing) = attachments.iter_mut().find(|item| item.id == progress_id) {
                existing.state = AttachmentUploadState::Uploading {
                    loaded: event.loaded() as u64,
                };
            }
        });
    }) as Box<dyn FnMut(web_sys::ProgressEvent)>);
    if let Ok(upload) = xhr.upload() {
        upload.set_onprogress(Some(onprogress.as_ref().unchecked_ref()));
    }
    let load_store = store.clone();
    let load_id = id.clone();
    let load_xhr = xhr.clone();
    let onload = Closure::wrap(Box::new(move |_: web_sys::Event| {
        let text = load_xhr.response_text().ok().flatten().unwrap_or_default();
        load_store.uploads.borrow_mut().remove(&load_id);
        load_store.attachments.update(|attachments| {
            let Some(existing) = attachments.iter_mut().find(|item| item.id == load_id) else {
                return;
            };
            if matches!(existing.state, AttachmentUploadState::Cancelled) {
                return;
            }
            if load_xhr.status().unwrap_or(0) != 200 {
                existing.state = AttachmentUploadState::Failed {
                    message: format!("HTTP {}", load_xhr.status().unwrap_or(0)),
                };
                return;
            }
            let parsed = serde_json::from_str::<Value>(&text);
            let receipt = parsed
                .as_ref()
                .ok()
                .filter(|body| body.get("ok").and_then(Value::as_bool) == Some(true))
                .and_then(|body| body.pointer("/value/receiptId"))
                .and_then(Value::as_str)
                .map(str::to_owned);
            if let Some(receipt) = receipt {
                existing.receipt_id = Some(receipt);
                existing.state = AttachmentUploadState::Ready;
            } else {
                let message = parsed
                    .as_ref()
                    .ok()
                    .and_then(|body| body.pointer("/error/message").and_then(Value::as_str))
                    .unwrap_or("upload failed")
                    .to_owned();
                existing.state = AttachmentUploadState::Failed { message };
            }
        });
    }) as Box<dyn FnMut(web_sys::Event)>);
    xhr.set_onload(Some(onload.as_ref().unchecked_ref()));
    store.uploads.borrow_mut().insert(
        id.clone(),
        UploadTransaction {
            xhr: xhr.clone(),
            _progress: onprogress,
            _load: onload,
        },
    );
    if xhr.send_with_opt_blob(Some(&file)).is_err() {
        store.uploads.borrow_mut().remove(&id);
        attachment.state = AttachmentUploadState::Failed {
            message: "unable to send upload".into(),
        };
        update_attachment(&store, attachment);
    }
}

fn clear_submitted_attachment_files(store: &AppStore) {
    store.attachments.update(|attachments| {
        let submitted = attachments
            .iter()
            .filter(|attachment| attachment.is_ready())
            .map(|attachment| attachment.id.clone())
            .collect::<Vec<_>>();
        attachments.retain(|attachment| !attachment.is_ready());
        let mut files = store.upload_files.borrow_mut();
        for id in submitted {
            files.remove(&id);
        }
    });
}

fn submit_prompt(store: AppStore) {
    let Some(session_id) = store.selected_session.get_untracked() else {
        store.set_error("Select a session before sending");
        return;
    };
    let draft = store.draft();
    if draft.has_inflight_attachment() {
        store.set_error("Wait for attachments to finish uploading");
        return;
    }
    let can_submit = store
        .submit_machine
        .with_untracked(|machine| machine.can_submit(&draft));
    if !can_submit {
        return;
    }
    let request_id = mint_id("request");
    store.submit_machine.update(|machine| {
        machine.begin(request_id.clone());
    });
    store.clear_error();
    let mut content = Vec::new();
    if !draft.text.trim().is_empty() {
        content.push(json!({"type":"text","text":draft.text}));
    }
    for attachment in draft
        .attachments
        .iter()
        .filter(|attachment| attachment.is_ready())
    {
        if let Some(receipt_id) = &attachment.receipt_id {
            content.push(json!({"type":"file","receiptId":receipt_id}));
        }
    }
    let command_line = parse_command_line(&draft.text).map(|_| draft.text.clone());
    let prompt_store = store.clone();
    leptos::task::spawn_local(async move {
        if let Some(line) = command_line {
            let submitted_attachments = draft
                .attachments
                .iter()
                .filter(|attachment| attachment.is_ready())
                .filter_map(|attachment| {
                    attachment
                        .receipt_id
                        .as_ref()
                        .map(|receipt_id| json!({"type":"file","receiptId":receipt_id}))
                })
                .collect::<Vec<_>>();
            let controller = AbortController::new().ok();
            if let Some(controller) = &controller {
                prompt_store.command_abort.replace(Some(controller.clone()));
            }
            let signal = controller.as_ref().map(AbortController::signal);
            let result = unary_with_signal(
                "commands/execute",
                json!({
                    "agentId": session_id,
                    "line": line,
                    "submittedAttachments": submitted_attachments,
                }),
                signal.as_ref(),
            )
            .await;
            prompt_store.command_abort.replace(None);
            match result {
                Ok(value) if !value.is_null() => {
                    let outcome = value.pointer("/result/kind").and_then(Value::as_str);
                    if outcome == Some("error") {
                        let message = value
                            .pointer("/result/text")
                            .and_then(Value::as_str)
                            .unwrap_or("command failed")
                            .to_owned();
                        prompt_store.set_error(&message);
                        prompt_store
                            .submit_machine
                            .update(|machine| machine.finish(SubmitOutcome::Rejected(message)));
                    } else {
                        prompt_store
                            .submit_machine
                            .update(|machine| machine.finish(SubmitOutcome::Finished));
                        prompt_store.composer_text.set(String::new());
                        prompt_store.attachments.update(|attachments| {
                            attachments.retain(|attachment| !attachment.is_ready())
                        });
                    }
                }
                Ok(_) => {
                    let message = format!("unknown or malformed command: {line}");
                    prompt_store.set_error(&message);
                    prompt_store
                        .submit_machine
                        .update(|machine| machine.finish(SubmitOutcome::Rejected(message)));
                }
                Err(error) => {
                    prompt_store.set_error(&error);
                    prompt_store
                        .submit_machine
                        .update(|machine| machine.finish(SubmitOutcome::Rejected(error)));
                }
            }
            return;
        }

        let result = unary(
            "session/prompt",
            json!({
                "request": {
                    "requestId": request_id,
                    "sessionId": session_id,
                    "mode": "queue",
                    "content": content,
                }
            }),
        )
        .await;
        match result {
            Ok(value) if value.get("accepted").and_then(Value::as_bool) == Some(true) => {
                prompt_store
                    .submit_machine
                    .update(|machine| machine.finish(SubmitOutcome::Accepted));
                prompt_store.busy.set(true);
                prompt_store.composer_text.set(String::new());
                clear_submitted_attachment_files(&prompt_store);
            }
            Ok(_) => {
                prompt_store.set_error("prompt was not accepted");
                prompt_store.submit_machine.update(|machine| {
                    machine.finish(SubmitOutcome::Rejected("prompt was not accepted".into()));
                });
            }
            Err(error) => {
                prompt_store.set_error(&error);
                prompt_store
                    .submit_machine
                    .update(|machine| machine.finish(SubmitOutcome::Rejected(error)));
            }
        }
    });
}

fn cancel_turn(store: AppStore) {
    if let Some(controller) = store.command_abort.borrow_mut().take() {
        controller.abort();
        store
            .submit_machine
            .update(|machine| machine.finish(SubmitOutcome::Cancelled));
        return;
    }
    let Some(session_id) = store.selected_session.get_untracked() else {
        return;
    };
    leptos::task::spawn_local(async move {
        match unary(
            "session/cancel",
            json!({"request":{"sessionId":session_id}}),
        )
        .await
        {
            Ok(_) => {
                store.busy.set(false);
                store
                    .submit_machine
                    .update(|machine| machine.finish(SubmitOutcome::Cancelled));
            }
            Err(error) => store.set_error(error),
        }
    });
}

fn prompt_and_rename_session(store: AppStore, session_id: String) {
    let Some(window) = window() else { return };
    let Ok(Some(title)) = window.prompt_with_message("Session title") else {
        return;
    };
    if title.trim().is_empty() {
        return;
    }
    leptos::task::spawn_local(async move {
        match unary(
            "session/rename",
            json!({"request":{"sessionId":session_id,"title":title}}),
        )
        .await
        {
            Ok(_) => refresh_sessions(store).await,
            Err(error) => store.set_error(error),
        }
    });
}

fn prompt_and_rename_workspace(store: AppStore, workspace_id: String) {
    let Some(window) = window() else { return };
    let Ok(Some(title)) = window.prompt_with_message("Workspace title") else {
        return;
    };
    if title.trim().is_empty() {
        return;
    }
    leptos::task::spawn_local(async move {
        match unary(
            "workspace/rename",
            json!({"request":{"workspaceId":workspace_id,"title":title}}),
        )
        .await
        {
            Ok(value) => {
                if let Ok(workspace) = serde_json::from_value::<WorkspaceView>(
                    value.get("workspace").cloned().unwrap_or(Value::Null),
                ) {
                    store.workspace_projection.borrow_mut().upsert(workspace);
                    publish_workspace_projection(&store);
                }
            }
            Err(error) => store.set_error(error),
        }
    });
}

fn shell_styles() -> &'static str {
    "
    :root{color-scheme:light dark;font-family:Inter,ui-sans-serif,system-ui,sans-serif;background:#f6f7f9;color:#17191d}
    body{margin:0}.dsh-app{display:grid;grid-template-columns:300px 1fr;height:100vh;background:#f6f7f9}
    .dsh-workspace-nav{border-right:1px solid #d9dde3;background:#fff;padding:12px;overflow:auto}
    .dsh-nav-heading{display:flex;align-items:center;justify-content:space-between}.dsh-nav-heading h2{font-size:13px;text-transform:uppercase;color:#68707c}
    button{border:1px solid #ccd2db;border-radius:7px;background:#fff;color:inherit;padding:6px 9px;cursor:pointer}button:hover{background:#eef2f7}
    input,textarea{border:1px solid #cbd2dc;border-radius:8px;background:#fff;color:inherit;padding:8px;font:inherit;box-sizing:border-box}
    .dsh-workspace-create{display:grid;grid-template-columns:1fr auto;gap:6px;margin-bottom:8px}.dsh-workspace-list,.dsh-session-list,.dsh-attachments{list-style:none;margin:0;padding:0}
    .dsh-workspace-row{display:grid;grid-template-columns:1fr auto;gap:4px;margin-bottom:5px}.dsh-workspace-row>button:first-child{text-align:left;display:flex;flex-direction:column;gap:2px}.dsh-workspace-row small{color:#68707c;overflow:hidden;text-overflow:ellipsis}
    .dsh-selected>*:first-child,.dsh-selected{border-color:#4078d4}.dsh-session-row{padding:4px 0;border-bottom:1px solid #edf0f4}.dsh-session-main{display:block;width:100%;border:0;text-align:left}.dsh-session-title{display:block;font-weight:600}.dsh-session-meta{font-size:12px;color:#68707c}.dsh-session-actions{display:flex;gap:4px}.dsh-session-actions button{font-size:11px;padding:3px 5px}
    .dsh-conversation-column{display:grid;grid-template-rows:auto 1fr auto;min-width:0;height:100vh}.dsh-topbar{display:flex;align-items:center;gap:10px;padding:10px 16px;border-bottom:1px solid #d9dde3;background:#fff}.dsh-status{font-size:12px;color:#596474}.dsh-error{color:#9c2634;font-size:13px}.dsh-initializing{margin:auto;color:#68707c}
    .dsh-transcript{overflow-y:auto;padding:22px min(5vw,48px);scroll-behavior:smooth}.dsh-empty-transcript{margin:20vh auto;color:#68707c}.dsh-transcript-window-control{text-align:center;margin-bottom:12px}.dsh-row{max-width:840px;margin:0 auto 14px;padding:12px 14px;border-radius:12px;box-shadow:0 1px 2px #0001;content-visibility:auto;contain-intrinsic-size:120px}.dsh-row header{display:flex;gap:8px;font-size:12px;color:#68707c;margin-bottom:5px}.dsh-row-user{background:#dceafe;margin-left:max(8vw,80px)}.dsh-row-assistant{background:#fff}.dsh-row-reasoning{background:#f0eefc;color:#474168}.dsh-row-process{background:#edf6ef;color:#28543a;font-size:13px}.dsh-row-notice{background:transparent;color:#68707c;text-align:center;padding:4px}.dsh-row-error{background:#f8e2e5;color:#84232f}
    .dsh-markdown p{white-space:pre-wrap;line-height:1.45;margin:0 0 .7em}.dsh-markdown p:last-child{margin-bottom:0}.dsh-md-code{white-space:pre-wrap;background:#20242a;color:#edf2f7;border-radius:8px;padding:10px;overflow:auto}
    .dsh-composer{border-top:1px solid #d9dde3;background:#fff;padding:12px min(5vw,48px) 16px}.dsh-composer textarea{display:block;width:100%;resize:vertical;min-height:76px}.dsh-composer-actions{display:flex;align-items:center;gap:10px;margin-top:8px}.dsh-primary{background:#245fce;border-color:#245fce;color:white;margin-left:auto}.dsh-danger{background:#b4232f;border-color:#b4232f;color:white;margin-left:auto}.dsh-composer-hint{font-size:12px;color:#68707c}.dsh-visually-hidden{position:absolute;width:1px;height:1px;opacity:0;pointer-events:none}
    .dsh-attachments,.dsh-reference-chips{display:flex;flex-wrap:wrap;gap:6px;margin:0 0 8px;padding:0;list-style:none}.dsh-reference-chips li{border:1px solid #b9c9e6;border-radius:999px;padding:3px 8px;background:#edf4ff;color:#24538f;font-size:12px}.dsh-command-claim{display:flex;align-items:center;gap:8px;margin-bottom:8px;color:#5d4a13;font-size:12px}.dsh-command-chip{border-radius:999px;background:#fff0bf;padding:4px 8px;font-weight:700;color:#5d4a13}.dsh-attachment{display:flex;align-items:center;gap:6px;border:1px solid #ccd2db;border-radius:999px;padding:4px 7px;background:#f4f6f9;font-size:12px}.dsh-attachment-state{color:#68707c}
    @media (max-width:760px){.dsh-app{grid-template-columns:1fr}.dsh-workspace-nav{max-height:36vh;border-right:0;border-bottom:1px solid #d9dde3}.dsh-conversation-column{height:64vh}.dsh-row-user{margin-left:24px}}
    @media (prefers-color-scheme:dark){:root{background:#111318;color:#e8ebef}.dsh-app{background:#111318}.dsh-workspace-nav,.dsh-topbar,.dsh-composer{background:#191c21;border-color:#343941}button,input,textarea{background:#20242a;color:inherit;border-color:#454c57}.dsh-row-assistant{background:#20242a}.dsh-row-user{background:#173a68}.dsh-row-reasoning{background:#272543;color:#c9c3ed}.dsh-row-process{background:#183326;color:#aad8bb}.dsh-attachment{background:#242932;border-color:#454c57}}
    "
}

fn install_styles() {
    let Some(document) = window().and_then(|window| window.document()) else {
        return;
    };
    let Some(head) = document.head() else { return };
    if document.get_element_by_id("dsh-rust-web-styles").is_some() {
        return;
    }
    let Ok(style) = document.create_element("style") else {
        return;
    };
    style.set_id("dsh-rust-web-styles");
    style.set_text_content(Some(shell_styles()));
    let _ = head.append_child(&style);
}

#[component]
pub fn BrowserApp() -> impl IntoView {
    install_styles();
    let store = AppStore::new();

    let boot_store = store.clone();
    leptos::task::spawn_local(async move {
        let _ = unary("workspace/initializeDefault", json!({})).await;
        refresh_sessions(boot_store.clone()).await;
        connect_workspace_stream(boot_store);
    });

    let selection_store = store.clone();
    let previous_selection = Rc::new(RefCell::new(None::<String>));
    Effect::new(move |_| {
        let selected = selection_store.selected_session.get();
        let mut previous = previous_selection.borrow_mut();
        if selected != *previous {
            *previous = selected.clone();
            drop(previous);
            if let Some(session_id) = selected {
                connect_session_stream(selection_store.clone(), session_id);
            }
        }
    });

    let reconnect_store = store.clone();
    Effect::new(move |_| {
        if reconnect_store.reconnect_nonce.get() == 0 {
            return;
        }
        let workspace_generation = reconnect_store.workspace_generation.get();
        let store = reconnect_store.clone();
        leptos::task::spawn_local(async move {
            TimeoutFuture::new(RECONNECT_DELAY_MS).await;
            if store.status.get_untracked() == "Reconnecting"
                && store.workspace_generation.get() == workspace_generation
            {
                connect_workspace_stream(store);
            }
        });
    });

    let rows = store.rows.read_only();
    let attachments = store.attachments.read_only();
    let busy = store.busy.read_only();
    let composer_text = store.composer_text;

    let workspace_store = store.clone();
    let new_workspace = UnsyncCallback::new(move |path: String| {
        let store = workspace_store.clone();
        leptos::task::spawn_local(async move {
            match unary("workspace/create", json!({"request":{"path":path}})).await {
                Ok(value) => {
                    if let Ok(workspace) = serde_json::from_value::<WorkspaceView>(
                        value.get("workspace").cloned().unwrap_or(Value::Null),
                    ) {
                        let id = workspace.workspace_id.clone();
                        store.workspace_projection.borrow_mut().upsert(workspace);
                        publish_workspace_projection(&store);
                        store.selected_workspace.set(Some(id));
                    }
                }
                Err(error) => store.set_error(error),
            }
        });
    });

    let rename_workspace_store = store.clone();
    let rename_workspace = UnsyncCallback::new(move |workspace_id: String| {
        prompt_and_rename_workspace(rename_workspace_store.clone(), workspace_id);
    });

    let new_session_store = store.clone();
    let new_session = UnsyncCallback::new(move |()| {
        let Some(workspace_id) = new_session_store.selected_workspace.get_untracked() else {
            new_session_store.set_error("Select a workspace first");
            return;
        };
        let store = new_session_store.clone();
        leptos::task::spawn_local(async move {
            match unary(
                "session/create",
                json!({"request":{"workspaceId":workspace_id}}),
            )
            .await
            {
                Ok(value) => {
                    if let Some(session_id) = value.get("sessionId").and_then(Value::as_str) {
                        store.selected_session.set(Some(session_id.to_owned()));
                        refresh_sessions(store.clone()).await;
                    }
                }
                Err(error) => store.set_error(error),
            }
        });
    });

    let rename_session_store = store.clone();
    let rename_session = UnsyncCallback::new(move |session_id: String| {
        prompt_and_rename_session(rename_session_store.clone(), session_id);
    });

    let archive_store = store.clone();
    let archive_session = UnsyncCallback::new(move |session_id: String| {
        let archived = archive_store
            .archived_session_ids
            .with_untracked(|ids| ids.contains(&session_id));
        let endpoint = if archived {
            "workspace/unarchiveSession"
        } else {
            "workspace/archiveSession"
        };
        let store = archive_store.clone();
        leptos::task::spawn_local(async move {
            match unary(endpoint, json!({"request":{"sessionId":session_id}})).await {
                Ok(value) => {
                    if let Ok(ids) = serde_json::from_value::<Vec<String>>(
                        value
                            .get("archivedSessionIds")
                            .cloned()
                            .unwrap_or(Value::Null),
                    ) {
                        store.archived_session_ids.set(ids.clone());
                        store.workspace_projection.borrow_mut().archived_session_ids = ids;
                    }
                }
                Err(error) => store.set_error(error),
            }
        });
    });

    let pin_store = store.clone();
    let pin_session = UnsyncCallback::new(move |session_id: String| {
        let pinned = pin_store
            .pinned_session_ids
            .with_untracked(|ids| ids.contains(&session_id));
        let endpoint = if pinned {
            "workspace/unpinSession"
        } else {
            "workspace/pinSession"
        };
        let store = pin_store.clone();
        leptos::task::spawn_local(async move {
            match unary(endpoint, json!({"request":{"sessionId":session_id}})).await {
                Ok(value) => {
                    if let Ok(ids) = serde_json::from_value::<Vec<String>>(
                        value
                            .get("pinnedSessionIds")
                            .cloned()
                            .unwrap_or(Value::Null),
                    ) {
                        store.pinned_session_ids.set(ids.clone());
                        store.workspace_projection.borrow_mut().pinned_session_ids = ids;
                    }
                }
                Err(error) => store.set_error(error),
            }
        });
    });

    let submit_store = store.clone();
    let on_submit = UnsyncCallback::new(move |()| submit_prompt(submit_store.clone()));
    let cancel_store = store.clone();
    let on_cancel = UnsyncCallback::new(move |()| cancel_turn(cancel_store.clone()));

    let files_store = store.clone();
    let on_files = UnsyncCallback::new(move |files: Vec<web_sys::File>| {
        let Some(session_id) = files_store.selected_session.get_untracked() else {
            files_store.set_error("Select or create a session before attaching files");
            return;
        };
        for file in files {
            upload_file(files_store.clone(), session_id.clone(), file);
        }
    });

    let remove_store = store.clone();
    let on_remove_attachment = UnsyncCallback::new(move |id: String| {
        if let Some(transaction) = remove_store.uploads.borrow_mut().remove(&id) {
            let _ = transaction.xhr.abort();
        }
        remove_store.upload_files.borrow_mut().remove(&id);
        remove_store.attachments.update(|attachments| {
            if let Some(attachment) = attachments
                .iter_mut()
                .find(|attachment| attachment.id == id)
            {
                if attachment.receipt_id.is_none() {
                    attachment.state = AttachmentUploadState::Cancelled;
                } else {
                    attachment.state = AttachmentUploadState::Cancelled;
                }
            }
        });
    });

    let retry_store = store.clone();
    let on_retry_attachment = UnsyncCallback::new(move |id: String| {
        let Some(session_id) = retry_store.selected_session.get_untracked() else {
            retry_store.set_error("Select a session before retrying the upload");
            return;
        };
        let file = retry_store.upload_files.borrow().get(&id).cloned();
        let Some(file) = file else {
            retry_store.set_error("The original browser file is no longer available");
            return;
        };
        if let Some(transaction) = retry_store.uploads.borrow_mut().remove(&id) {
            let _ = transaction.xhr.abort();
        }
        retry_store
            .attachments
            .update(|attachments| attachments.retain(|attachment| attachment.id != id));
        retry_store.upload_files.borrow_mut().remove(&id);
        upload_file(retry_store.clone(), session_id, file);
    });

    view! {
        <main class="dsh-app">
            <WorkspaceNavigator
                workspaces=store.workspaces.read_only()
                sessions=store.sessions.read_only()
                archived_session_ids=store.archived_session_ids.read_only()
                pinned_session_ids=store.pinned_session_ids.read_only()
                selected_workspace=store.selected_workspace
                selected_session=store.selected_session
                on_create_workspace=new_workspace
                on_rename_workspace=rename_workspace
                on_new_session=new_session
                on_rename_session=rename_session
                on_archive_session=archive_session
                on_pin_session=pin_session
            />
            <section class="dsh-conversation-column">
                <header class="dsh-topbar">
                    <strong>"DeepSeek Harness"</strong>
                    <span class="dsh-status">{move || store.status.get()}</span>
                    {move || store.error.get().map(|error| view! { <span class="dsh-error">{error}</span> })}
                </header>
                <Show
                    when=move || store.selected_session.get().is_some()
                    fallback=move || view! {
                        <div class="dsh-initializing">"Choose a workspace and create or select a session."</div>
                    }
                >
                    <ConversationTranscript rows=rows/>
                </Show>
                <ComposerPanel
                    text=composer_text
                    attachments=attachments
                    busy=busy
                    on_submit=on_submit
                    on_cancel=on_cancel
                    on_files=on_files
                    on_remove_attachment=on_remove_attachment
                    on_retry_attachment=on_retry_attachment
                />
            </section>
        </main>
    }
}
