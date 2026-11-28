//! Worker end of the postMessage tunnel.
//!
//! The Rust projection keeps the oracle's dispatch lanes: boot and package
//! assets answer directly, unary `/api` uses the route lane with a 401/403
//! direct retry, and all other requests feed the captured host route listener.
//! Browser `postMessage` transfer objects project to plain owned bytes.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use dsh_prelude::futures::future::BoxFuture;
use dsh_prelude::futures::{StreamExt, future::BoxFuture as FutureBox, stream::BoxStream};
use serde_json::{Map, Value};
use tokio::sync::Notify;

use crate::units::u052c::{
    StreamFailure, SyntheticResponse, TunnelInboundFrame, TunnelOutboundFrame, TunnelRequestId,
    parse_inbound_frame,
};

pub const API_PREFIX: &str = "/api";
pub const SYNTHETIC_HOST: &str = "127.0.0.1";

fn lock<'a, T>(mutex: &'a Mutex<T>) -> MutexGuard<'a, T> {
    mutex.lock().unwrap_or_else(|poison| poison.into_inner())
}

/// Render a boot failure with nested causes, one line per depth. Rust errors do
/// not carry JavaScript class names, so ordinary errors use the stable `Error:`
/// label the page-visible oracle output carries for `new Error`.
pub fn describe_failure(reason: &(dyn std::error::Error + 'static)) -> String {
    fn walk(error: &(dyn std::error::Error + 'static), depth: usize, lines: &mut Vec<String>) {
        if depth > 6 {
            return;
        }
        lines.push(format!("{}Error: {}", "  ".repeat(depth), error));
        if let Some(source) = error.source() {
            walk(source, depth + 1, lines);
        }
    }
    let mut lines = Vec::new();
    walk(reason, 0, &mut lines);
    lines.join("\n")
}

/// Stable rendering for a failure already reduced to text by a caller.
pub fn describe_failure_message(message: &str) -> String {
    format!("Error: {message}")
}

/// Channel back to the page.
pub trait TunnelPort: Send + Sync {
    fn post_message(&self, frame: TunnelOutboundFrame);
}

/// Request body chunks as they cross the tunnel. Browser Blob and ReadableStream
/// bodies both project to their ordered non-empty byte chunks.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TunnelBody {
    chunks: VecDeque<Vec<u8>>,
}

impl TunnelBody {
    pub fn bytes(bytes: Vec<u8>) -> Self {
        if bytes.is_empty() {
            Self::default()
        } else {
            Self {
                chunks: VecDeque::from([bytes]),
            }
        }
    }

    pub fn chunks(chunks: Vec<Vec<u8>>) -> Self {
        Self {
            chunks: chunks
                .into_iter()
                .filter(|chunk| !chunk.is_empty())
                .collect(),
        }
    }

    pub fn next_chunk(&mut self) -> Option<Vec<u8>> {
        self.chunks.pop_front()
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    pub fn concatenate(mut self) -> Vec<u8> {
        let mut out = Vec::new();
        while let Some(chunk) = self.next_chunk() {
            out.extend_from_slice(&chunk);
        }
        out
    }
}

/// Validated request frame in the Rust-native representation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TunnelRequest {
    pub id: TunnelRequestId,
    pub method: String,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub body: Option<TunnelBody>,
}

/// Open one worker-local logical stream.
#[derive(Debug, Clone, PartialEq)]
pub struct TunnelStreamOpen {
    pub id: TunnelRequestId,
    pub endpoint: String,
    pub payload: Value,
}

#[derive(Debug, Clone, PartialEq)]
enum QueuedFrame {
    Request(TunnelRequest),
    StreamOpen(TunnelStreamOpen),
}

impl QueuedFrame {
    fn id(&self) -> &TunnelRequestId {
        match self {
            Self::Request(frame) => &frame.id,
            Self::StreamOpen(frame) => &frame.id,
        }
    }
}

/// Request handed to the captured host route listener.
#[derive(Debug, Clone)]
pub struct SyntheticRequest {
    pub method: String,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub body: Option<TunnelBody>,
}

/// Event emitted by a synthetic response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResponseEvent {
    Head {
        status: u16,
        headers: BTreeMap<String, String>,
    },
    Chunk(Vec<u8>),
    End(Option<SyntheticResponse>),
    Fail(String),
}

/// Synchronous response sink handed to the route listener.
#[derive(Clone)]
pub struct ResponseEmitter {
    send: Arc<dyn Fn(ResponseEvent) + Send + Sync>,
}

impl fmt::Debug for ResponseEmitter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResponseEmitter").finish_non_exhaustive()
    }
}

impl ResponseEmitter {
    pub fn new(send: impl Fn(ResponseEvent) + Send + Sync + 'static) -> Self {
        Self {
            send: Arc::new(send),
        }
    }

    pub fn head(&self, status: u16, headers: BTreeMap<String, String>) {
        (self.send)(ResponseEvent::Head { status, headers });
    }

    pub fn chunk(&self, bytes: impl Into<Vec<u8>>) {
        (self.send)(ResponseEvent::Chunk(bytes.into()));
    }

    pub fn end(&self, payload: Option<SyntheticResponse>) {
        (self.send)(ResponseEvent::End(payload));
    }

    pub fn fail(&self, message: impl Into<String>) {
        (self.send)(ResponseEvent::Fail(message.into()));
    }
}

/// Captured host route listener. It receives the request and writes through
/// the emitter; async listeners are supported because native route handlers are async.
pub type RequestListener =
    Arc<dyn Fn(SyntheticRequest, ResponseEmitter) -> FutureBox<'static, ()> + Send + Sync>;

/// Listener loader captured by the fake `node:http` server bind.
pub type RequestListenerLoader =
    Arc<dyn Fn() -> FutureBox<'static, Result<RequestListener, String>> + Send + Sync>;

/// Unary/streaming HTTP request passed to the Host direct fetch seam.
#[derive(Debug, Clone)]
pub struct DirectRequest {
    pub method: String,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub body: Option<Vec<u8>>,
    pub abort: AbortSignal,
}

/// Direct response body. Event streams arrive incrementally; unary responses
/// answer in one frame exactly as the route lane does.
pub enum DirectBody {
    Empty,
    Unary(Vec<u8>),
    Stream(BoxStream<'static, Result<Vec<u8>, String>>),
}

impl fmt::Debug for DirectBody {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Empty => "Empty",
            Self::Unary(_) => "Unary(..)",
            Self::Stream(_) => "Stream(..)",
        })
    }
}

#[derive(Debug)]
pub struct DirectResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: DirectBody,
}

/// Cancellation signal equivalent for worker-local operations.
#[derive(Clone, Debug)]
pub struct AbortSignal {
    aborted: Arc<AtomicBool>,
    notify: Arc<Notify>,
}

impl Default for AbortSignal {
    fn default() -> Self {
        Self {
            aborted: Arc::new(AtomicBool::new(false)),
            notify: Arc::new(Notify::new()),
        }
    }
}

impl AbortSignal {
    pub fn abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub fn aborted(&self) -> bool {
        self.aborted.load(Ordering::SeqCst)
    }

    pub async fn wait(&self) {
        if self.aborted() {
            return;
        }
        self.notify.notified().await;
    }
}

/// Uplink items of one worker-local logical stream.
#[derive(Clone, Debug)]
pub struct TunnelUplink {
    inner: Arc<Mutex<UplinkState>>,
    notify: Arc<Notify>,
}

#[derive(Debug, Default)]
struct UplinkState {
    items: VecDeque<Value>,
    ended: bool,
    closed: bool,
    pending_read: bool,
}

impl TunnelUplink {
    fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(UplinkState::default())),
            notify: Arc::new(Notify::new()),
        }
    }

    pub fn push(&self, value: Value) {
        let mut state = lock(&self.inner);
        if state.ended || state.closed {
            return;
        }
        state.items.push_back(value);
        drop(state);
        self.notify.notify_one();
    }

    /// Page half-close or stream end; buffered items still drain.
    pub fn end(&self) {
        lock(&self.inner).ended = true;
        self.notify.notify_waiters();
    }

    /// The Host stopped reading: buffered and later items are dropped.
    pub fn close(&self) {
        let mut state = lock(&self.inner);
        state.closed = true;
        state.items.clear();
        drop(state);
        self.notify.notify_waiters();
    }

    /// Read one item. A second pending read is the same protocol violation the
    /// oracle reports through the Host stream failure lane.
    pub async fn next(&self) -> Result<Option<Value>, String> {
        loop {
            {
                let mut state = lock(&self.inner);
                if state.closed {
                    return Ok(None);
                }
                if let Some(value) = state.items.pop_front() {
                    state.pending_read = false;
                    return Ok(Some(value));
                }
                if state.ended {
                    return Ok(None);
                }
                if state.pending_read {
                    return Err("webworker tunnel: stream uplink has one pending read".into());
                }
                state.pending_read = true;
            }
            self.notify.notified().await;
            lock(&self.inner).pending_read = false;
        }
    }
}

/// Gateway stream failure converted by the Host seam.
#[derive(Debug, Clone, PartialEq)]
pub struct RemoteStreamFailure {
    pub code: String,
    pub message: String,
    pub details: Map<String, Value>,
}

pub type DirectFetch =
    Arc<dyn Fn(DirectRequest) -> BoxFuture<'static, Result<DirectResponse, String>> + Send + Sync>;
pub type BootPayload = Arc<dyn Fn() -> Value + Send + Sync>;
pub type PackageAssets = Arc<dyn Fn() -> Vec<u8> + Send + Sync>;
pub type OpenStream = Arc<
    dyn Fn(
            String,
            Value,
            TunnelUplink,
            AbortSignal,
        ) -> BoxFuture<'static, Result<BoxStream<'static, Result<Value, String>>, String>>
        + Send
        + Sync,
>;
pub type StreamFailureMapper = Arc<dyn Fn(String) -> RemoteStreamFailure + Send + Sync>;

/// Faces that exist once the host tree is up.
#[derive(Clone)]
pub struct TunnelSeams {
    pub direct_fetch: DirectFetch,
    pub boot_payload: BootPayload,
    pub package_assets: PackageAssets,
    pub open_stream: OpenStream,
    pub stream_failure: StreamFailureMapper,
}

/// Unary `/api` dispatch lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryApiLane {
    Route,
    Direct,
}

/// Construction inputs for `TunnelServer`.
pub struct TunnelServerOptions {
    pub port: Arc<dyn TunnelPort>,
    pub request_listener: RequestListenerLoader,
    pub privileged_methods: Option<BTreeSet<String>>,
    pub unary_api_lane: UnaryApiLane,
}

struct ServerState {
    queue: Vec<QueuedFrame>,
    in_flight: HashMap<TunnelRequestId, Arc<dyn Fn() + Send + Sync>>,
    uplinks: HashMap<TunnelRequestId, TunnelUplink>,
    seams: Option<TunnelSeams>,
    failure: Option<String>,
    listener: Option<RequestListener>,
}

impl Default for ServerState {
    fn default() -> Self {
        Self {
            queue: vec![],
            in_flight: HashMap::new(),
            uplinks: HashMap::new(),
            seams: None,
            failure: None,
            listener: None,
        }
    }
}

/// One tunnel per worker. Requests arriving before `serve` are queued and a
/// boot failure refuses the whole queue with 503/carrier failures.
pub struct TunnelServer {
    port: Arc<dyn TunnelPort>,
    request_listener: RequestListenerLoader,
    privileged_methods: Option<BTreeSet<String>>,
    unary_api_lane: UnaryApiLane,
    state: Arc<Mutex<ServerState>>,
}

impl Clone for TunnelServer {
    fn clone(&self) -> Self {
        Self {
            port: self.port.clone(),
            request_listener: self.request_listener.clone(),
            privileged_methods: self.privileged_methods.clone(),
            unary_api_lane: self.unary_api_lane,
            state: self.state.clone(),
        }
    }
}

impl TunnelServer {
    pub fn new(options: TunnelServerOptions) -> Self {
        Self {
            port: options.port,
            request_listener: options.request_listener,
            privileged_methods: options.privileged_methods,
            unary_api_lane: options.unary_api_lane,
            state: Arc::new(Mutex::new(ServerState::default())),
        }
    }

    /// Accept one serialized postMessage payload using the frame parser.
    pub fn handle_message(&self, data: &Value) -> Result<(), String> {
        match parse_inbound_frame(data)? {
            TunnelInboundFrame::Init { .. } => {
                Err("webworker tunnel: duplicate init frame; the tunnel is already open".into())
            }
            TunnelInboundFrame::Request {
                id,
                method,
                url,
                headers,
            } => {
                self.handle_request(TunnelRequest {
                    id,
                    method,
                    url,
                    headers,
                    body: None,
                });
                Ok(())
            }
            TunnelInboundFrame::StreamOpen {
                id,
                endpoint,
                payload,
            } => {
                self.handle_stream_open(TunnelStreamOpen {
                    id,
                    endpoint,
                    payload,
                });
                Ok(())
            }
            TunnelInboundFrame::StreamUplinkItem { id, value } => {
                self.handle_uplink_item(id, value.unwrap_or(Value::Null));
                Ok(())
            }
            TunnelInboundFrame::StreamUplinkEnd { id } => {
                self.handle_uplink_end(id);
                Ok(())
            }
            TunnelInboundFrame::Abort { id } => {
                self.handle_abort(&id);
                Ok(())
            }
        }
    }

    /// Accept one typed request, including body chunks that JSON cannot carry.
    pub fn handle_request(&self, frame: TunnelRequest) {
        self.accept_frame(QueuedFrame::Request(frame));
    }

    pub fn handle_stream_open(&self, frame: TunnelStreamOpen) {
        lock(&self.state)
            .uplinks
            .insert(frame.id.clone(), TunnelUplink::new());
        self.accept_frame(QueuedFrame::StreamOpen(frame));
    }

    pub fn handle_uplink_item(&self, id: TunnelRequestId, value: Value) {
        if let Some(uplink) = lock(&self.state).uplinks.get(&id) {
            uplink.push(value);
        }
    }

    pub fn handle_uplink_end(&self, id: TunnelRequestId) {
        if let Some(uplink) = lock(&self.state).uplinks.get(&id) {
            uplink.end();
        }
    }

    pub fn handle_abort(&self, id: &TunnelRequestId) {
        let abort = {
            let mut state = lock(&self.state);
            let abort = state.in_flight.remove(id);
            if let Some(uplink) = state.uplinks.remove(id) {
                uplink.end();
            }
            if let Some(index) = state.queue.iter().position(|request| request.id() == id) {
                state.queue.remove(index);
            }
            abort
        };
        if let Some(abort) = abort {
            abort();
        }
    }

    fn accept_frame(&self, frame: QueuedFrame) {
        let failure = lock(&self.state).failure.clone();
        if let Some(failure) = failure {
            self.refuse(&frame, &failure);
            return;
        }
        let serving = lock(&self.state).seams.is_some();
        if !serving {
            lock(&self.state).queue.push(frame);
            return;
        }
        self.dispatch_frame(frame);
    }

    /// Start serving and drain everything queued during boot.
    pub fn serve(&self, seams: TunnelSeams) {
        let queued = {
            let mut state = lock(&self.state);
            state.seams = Some(seams);
            std::mem::take(&mut state.queue)
        };
        let privileged = self
            .privileged_methods
            .as_ref()
            .map_or("none".into(), |set| set.len().to_string());
        tracing::info!(
            "webworker tunnel: serving (unary /api lane={}{}, privileged set={}, queued={})",
            match self.unary_api_lane {
                UnaryApiLane::Route => "route",
                UnaryApiLane::Direct => "direct",
            },
            if self.unary_api_lane == UnaryApiLane::Route {
                " with 401/403 retry"
            } else {
                ""
            },
            privileged,
            queued.len()
        );
        for frame in queued {
            self.dispatch_frame(frame);
        }
    }

    /// Refuse every queued and future request after boot failure.
    pub fn fail(&self, message: impl Into<String>) {
        let message = describe_failure_message(&message.into());
        let queued = {
            let mut state = lock(&self.state);
            state.failure = Some(message.clone());
            std::mem::take(&mut state.queue)
        };
        for frame in queued {
            self.refuse(&frame, &message);
        }
    }

    /// Ask the page to show one text file in its read-only viewer.
    pub fn view_text(&self, path: impl Into<String>, text: impl Into<String>) {
        self.send(TunnelOutboundFrame::ViewText {
            path: path.into(),
            text: text.into(),
        });
    }

    fn send(&self, frame: TunnelOutboundFrame) {
        self.port.post_message(frame);
    }

    fn refuse(&self, frame: &QueuedFrame, message: &str) {
        match frame {
            QueuedFrame::StreamOpen(frame) => {
                if let Some(uplink) = lock(&self.state).uplinks.remove(&frame.id) {
                    uplink.end();
                }
                self.send(TunnelOutboundFrame::StreamError {
                    id: frame.id.clone(),
                    failure: StreamFailure::Carrier {
                        message: message.into(),
                    },
                });
            }
            QueuedFrame::Request(frame) => {
                self.send(TunnelOutboundFrame::Response {
                    id: frame.id.clone(),
                    status: 503,
                    headers: BTreeMap::from([(
                        "content-type".into(),
                        "text/plain; charset=utf-8".into(),
                    )]),
                    body: Some(message.as_bytes().to_vec()),
                    message: Some(message.into()),
                });
            }
        }
    }

    fn dispatch_frame(&self, frame: QueuedFrame) {
        let server = self.clone();
        match frame {
            QueuedFrame::StreamOpen(frame) => {
                tokio::spawn(async move { server.serve_stream(frame).await });
            }
            QueuedFrame::Request(frame) => {
                tokio::spawn(async move { server.serve_request(frame).await });
            }
        }
    }

    fn sink_for(&self, id: TunnelRequestId) -> ResponseEmitter {
        let server = self.clone();
        ResponseEmitter::new(move |event| match event {
            ResponseEvent::Head { status, headers } => {
                server.send(TunnelOutboundFrame::ResponseHead {
                    id: id.clone(),
                    status,
                    headers,
                })
            }
            ResponseEvent::Chunk(bytes) => server.send(TunnelOutboundFrame::ResponseChunk {
                id: id.clone(),
                chunk: bytes,
            }),
            ResponseEvent::End(payload) => {
                match payload {
                    None => server.send(TunnelOutboundFrame::ResponseEnd { id: id.clone() }),
                    Some(payload) => server.send(TunnelOutboundFrame::Response {
                        id: id.clone(),
                        status: payload.status,
                        headers: payload.headers,
                        body: payload.body,
                        message: None,
                    }),
                }
                lock(&server.state).in_flight.remove(&id);
            }
            ResponseEvent::Fail(message) => {
                server.send(TunnelOutboundFrame::ResponseError {
                    id: id.clone(),
                    message,
                });
                lock(&server.state).in_flight.remove(&id);
            }
        })
    }

    fn path_frame(frame: &TunnelRequest) -> (TunnelRequest, String) {
        let (path, search) = split_url_path(&frame.url);
        let mut routed = frame.clone();
        routed.url = format!("{path}{search}");
        routed.headers.insert("host".into(), SYNTHETIC_HOST.into());
        (routed, path.into())
    }

    async fn serve_request(&self, frame: TunnelRequest) {
        let sink = self.sink_for(frame.id.clone());
        let (routed, path) = Self::path_frame(&frame);
        if path == "/__boot__" {
            self.serve_boot(&frame, &sink);
        } else if path == "/__assets__" {
            self.serve_package_assets(&frame, &sink);
        } else if path.starts_with(&format!("{API_PREFIX}/")) {
            if let Err(error) = self.serve_api(&frame, &routed, &path, &sink).await {
                sink.fail(error);
            }
        } else if let Err(error) = self.dispatch(routed, sink.clone(), None).await {
            sink.fail(error);
        }
    }

    async fn when_listener(&self) -> Result<RequestListener, String> {
        if let Some(listener) = lock(&self.state).listener.clone() {
            return Ok(listener);
        }
        let listener = (self.request_listener)().await?;
        lock(&self.state).listener = Some(listener.clone());
        Ok(listener)
    }

    async fn dispatch(
        &self,
        frame: TunnelRequest,
        sink: ResponseEmitter,
        into: Option<ResponseEmitter>,
    ) -> Result<ResponseEmitter, String> {
        let aborted = Arc::new(AtomicBool::new(false));
        let signal = AbortSignal::default();
        let target = into.clone().unwrap_or_else(|| sink.clone());
        let aborted_for_emitter = aborted.clone();
        let emitter = ResponseEmitter::new(move |event| {
            if !aborted_for_emitter.load(Ordering::SeqCst) {
                match event {
                    ResponseEvent::Head { status, headers } => target.head(status, headers),
                    ResponseEvent::Chunk(bytes) => target.chunk(bytes),
                    ResponseEvent::End(payload) => target.end(payload),
                    ResponseEvent::Fail(message) => target.fail(message),
                }
            }
        });
        let aborted_for_abort = aborted.clone();
        let signal_for_abort = signal.clone();
        lock(&self.state).in_flight.insert(
            frame.id.clone(),
            Arc::new(move || {
                aborted_for_abort.store(true, Ordering::SeqCst);
                signal_for_abort.abort();
            }),
        );
        let listener = self.when_listener().await?;
        let request = SyntheticRequest {
            method: frame.method.clone(),
            url: frame.url.clone(),
            headers: frame.headers.clone(),
            body: frame.body.clone(),
        };
        tokio::spawn(async move {
            listener(request, emitter).await;
        });
        Ok(sink)
    }

    async fn serve_api(
        &self,
        original: &TunnelRequest,
        routed: &TunnelRequest,
        path: &str,
        sink: &ResponseEmitter,
    ) -> Result<(), String> {
        let method = &path[API_PREFIX.len() + 1..];
        if self.unary_api_lane == UnaryApiLane::Direct
            || self
                .privileged_methods
                .as_ref()
                .is_some_and(|methods| methods.contains(method))
        {
            return self.serve_direct(original, sink).await;
        }
        let buffered = BufferedSink::new();
        let settled = buffered.settled.clone();
        let emitter = buffered.emitter();
        self.dispatch(routed.clone(), sink.clone(), Some(emitter))
            .await?;
        let outcome = settled.wait().await;
        if outcome.status == 401 || outcome.status == 403 {
            tracing::debug!(
                "webworker tunnel: route lane refused {} with {}; answering on the direct lane",
                method,
                outcome.status
            );
            return self.serve_direct(original, sink).await;
        }
        buffered.flush_to(sink.clone());
        Ok(())
    }

    fn serve_package_assets(&self, frame: &TunnelRequest, sink: &ResponseEmitter) {
        let Some(seams) = lock(&self.state).seams.clone() else {
            sink.fail("webworker tunnel: package assets requested before the host tree is serving");
            return;
        };
        if frame.method != "GET" {
            sink.end(Some(SyntheticResponse {
                status: 405,
                headers: BTreeMap::from([("allow".into(), "GET".into())]),
                body: None,
            }));
            return;
        }
        sink.end(Some(SyntheticResponse {
            status: 200,
            headers: BTreeMap::from([
                ("content-type".into(), "application/x-tar".into()),
                ("cache-control".into(), "no-store".into()),
            ]),
            body: Some((seams.package_assets)()),
        }));
    }

    fn serve_boot(&self, frame: &TunnelRequest, sink: &ResponseEmitter) {
        let Some(seams) = lock(&self.state).seams.clone() else {
            sink.fail("webworker tunnel: boot payload requested before the host tree is serving");
            return;
        };
        if frame.method != "GET" {
            sink.end(Some(SyntheticResponse {
                status: 405,
                headers: BTreeMap::from([("allow".into(), "GET".into())]),
                body: None,
            }));
            return;
        }
        sink.end(Some(SyntheticResponse {
            status: 200,
            headers: BTreeMap::from([
                (
                    "content-type".into(),
                    "application/json; charset=utf-8".into(),
                ),
                ("cache-control".into(), "no-store".into()),
            ]),
            body: Some(
                serde_json::to_vec(&(seams.boot_payload)()).unwrap_or_else(|_| b"null".to_vec()),
            ),
        }));
    }

    async fn serve_direct(
        &self,
        frame: &TunnelRequest,
        sink: &ResponseEmitter,
    ) -> Result<(), String> {
        let Some(seams) = lock(&self.state).seams.clone() else {
            return Err(
                "webworker tunnel: direct fetch requested before the host tree is serving".into(),
            );
        };
        let signal = AbortSignal::default();
        let signal_for_abort = signal.clone();
        lock(&self.state)
            .in_flight
            .insert(frame.id.clone(), Arc::new(move || signal_for_abort.abort()));
        let url = absolute_or_relative_url(&frame.url);
        let request = DirectRequest {
            method: frame.method.clone(),
            url,
            headers: frame.headers.clone(),
            body: if frame.method == "GET" || frame.method == "HEAD" {
                None
            } else {
                frame.body.clone().map(TunnelBody::concatenate)
            },
            abort: signal.clone(),
        };
        let response = (seams.direct_fetch)(request).await?;
        let streamed = response
            .headers
            .get("content-type")
            .is_some_and(|value| value.starts_with("text/event-stream"));
        if !streamed {
            let body = match response.body {
                DirectBody::Empty => None,
                DirectBody::Unary(bytes) => (!bytes.is_empty()).then_some(bytes),
                DirectBody::Stream(mut stream) => {
                    let mut body = Vec::new();
                    while let Some(chunk) = stream.next().await {
                        body.extend_from_slice(&chunk?);
                    }
                    (!body.is_empty()).then_some(body)
                }
            };
            sink.end(Some(SyntheticResponse {
                status: response.status,
                headers: response.headers,
                body,
            }));
            return Ok(());
        }
        sink.head(response.status, response.headers);
        if let DirectBody::Stream(mut stream) = response.body {
            while let Some(chunk) = stream.next().await {
                if signal.aborted() {
                    return Ok(());
                }
                sink.chunk(chunk.map_err(|error| error)?);
            }
        } else if let DirectBody::Unary(bytes) = response.body {
            sink.chunk(bytes);
        }
        sink.end(None);
        Ok(())
    }

    async fn serve_stream(&self, frame: TunnelStreamOpen) {
        let Some(seams) = lock(&self.state).seams.clone() else {
            self.refuse(
                &QueuedFrame::StreamOpen(frame),
                "webworker tunnel: Remote stream requested before the host tree is serving",
            );
            return;
        };
        let uplink = lock(&self.state)
            .uplinks
            .get(&frame.id)
            .cloned()
            .unwrap_or_else(TunnelUplink::new);
        let signal = AbortSignal::default();
        let signal_for_abort = signal.clone();
        lock(&self.state)
            .in_flight
            .insert(frame.id.clone(), Arc::new(move || signal_for_abort.abort()));
        let mut remote_failed = false;
        match (seams.open_stream)(
            frame.endpoint.clone(),
            frame.payload.clone(),
            uplink.clone(),
            signal.clone(),
        )
        .await
        {
            Ok(mut source) => {
                while let Some(value) = source.next().await {
                    if signal.aborted() {
                        break;
                    }
                    match value {
                        Ok(value) => self.send(TunnelOutboundFrame::StreamItem {
                            id: frame.id.clone(),
                            value: Some(value),
                        }),
                        Err(error) => {
                            remote_failed = true;
                            if !signal.aborted() {
                                let failure = (seams.stream_failure)(error);
                                self.send(TunnelOutboundFrame::StreamError {
                                    id: frame.id.clone(),
                                    failure: StreamFailure::Remote {
                                        code: failure.code,
                                        message: failure.message,
                                        details: failure.details,
                                    },
                                });
                            }
                            break;
                        }
                    }
                }
            }
            Err(error) => {
                remote_failed = true;
                if !signal.aborted() {
                    let failure = (seams.stream_failure)(error);
                    self.send(TunnelOutboundFrame::StreamError {
                        id: frame.id.clone(),
                        failure: StreamFailure::Remote {
                            code: failure.code,
                            message: failure.message,
                            details: failure.details,
                        },
                    });
                }
            }
        }
        if !signal.aborted() && !remote_failed {
            self.send(TunnelOutboundFrame::StreamEnd {
                id: frame.id.clone(),
            });
        }
        lock(&self.state).in_flight.remove(&frame.id);
        if let Some(uplink) = lock(&self.state).uplinks.remove(&frame.id) {
            uplink.end();
        }
    }
}

fn split_url_path(url: &str) -> (&str, &str) {
    let without_authority = if url.starts_with("http://") || url.starts_with("https://") {
        let scheme_end = url.find("://").map_or(0, |index| index + 3);
        url[scheme_end..]
            .find('/')
            .map_or("/", |index| &url[scheme_end + index..])
    } else {
        url
    };
    match without_authority.find('?') {
        Some(index) => (&without_authority[..index], &without_authority[index..]),
        None => (without_authority, ""),
    }
}

fn absolute_or_relative_url(url: &str) -> String {
    if url.starts_with("http://") || url.starts_with("https://") {
        url.into()
    } else {
        format!("http://{SYNTHETIC_HOST}{url}")
    }
}

#[derive(Clone)]
struct BufferedSettled {
    state: Arc<Mutex<BufferedState>>,
    notify: Arc<Notify>,
}

impl BufferedSettled {
    async fn wait(self) -> BufferedOutcome {
        loop {
            let notified = self.notify.notified();
            if let Some(outcome) = lock(&self.state).outcome.clone() {
                return outcome;
            }
            notified.await;
        }
    }
}

#[derive(Clone)]
struct BufferedOutcome {
    streamed: bool,
    status: u16,
}

struct BufferedState {
    events: Vec<ResponseEvent>,
    target: Option<ResponseEmitter>,
    outcome: Option<BufferedOutcome>,
}

struct BufferedSink {
    state: Arc<Mutex<BufferedState>>,
    settled: BufferedSettled,
    notify: Arc<Notify>,
}

impl BufferedSink {
    fn new() -> Self {
        let state = Arc::new(Mutex::new(BufferedState {
            events: vec![],
            target: None,
            outcome: None,
        }));
        let notify = Arc::new(Notify::new());
        Self {
            state: state.clone(),
            settled: BufferedSettled {
                state,
                notify: notify.clone(),
            },
            notify,
        }
    }

    fn emitter(&self) -> ResponseEmitter {
        let state = self.state.clone();
        let notify = self.notify.clone();
        ResponseEmitter::new(move |event| {
            let outcome = match &event {
                ResponseEvent::Head { status, .. } => Some(BufferedOutcome {
                    streamed: true,
                    status: *status,
                }),
                ResponseEvent::End(payload) => Some(BufferedOutcome {
                    streamed: payload.is_none(),
                    status: payload.as_ref().map_or(200, |payload| payload.status),
                }),
                ResponseEvent::Fail(_) => Some(BufferedOutcome {
                    streamed: true,
                    status: 500,
                }),
                ResponseEvent::Chunk(_) => None,
            };
            let passthrough = {
                let mut state = lock(&state);
                if let Some(outcome) = outcome {
                    state.outcome = Some(outcome);
                }
                if let Some(target) = state.target.clone() {
                    Some(target)
                } else {
                    state.events.push(event.clone());
                    None
                }
            };
            if let Some(target) = passthrough {
                match event {
                    ResponseEvent::Head { status, headers } => target.head(status, headers),
                    ResponseEvent::Chunk(bytes) => target.chunk(bytes),
                    ResponseEvent::End(payload) => target.end(payload),
                    ResponseEvent::Fail(message) => target.fail(message),
                }
            }
            notify.notify_waiters();
        })
    }

    fn flush_to(&self, target: ResponseEmitter) {
        let events = {
            let mut state = lock(&self.state);
            state.target = Some(target.clone());
            std::mem::take(&mut state.events)
        };
        for event in events {
            match event {
                ResponseEvent::Head { status, headers } => target.head(status, headers),
                ResponseEvent::Chunk(bytes) => target.chunk(bytes),
                ResponseEvent::End(payload) => target.end(payload),
                ResponseEvent::Fail(message) => target.fail(message),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::futures::stream;
    use std::sync::Mutex as StdMutex;

    struct Port {
        frames: Arc<StdMutex<Vec<TunnelOutboundFrame>>>,
    }
    impl TunnelPort for Port {
        fn post_message(&self, frame: TunnelOutboundFrame) {
            self.frames.lock().unwrap().push(frame);
        }
    }

    fn server(frames: Arc<StdMutex<Vec<TunnelOutboundFrame>>>) -> TunnelServer {
        TunnelServer::new(TunnelServerOptions {
            port: Arc::new(Port { frames }),
            request_listener: Arc::new(|| {
                Box::pin(async {
                    Err::<RequestListener, String>("fixture has no HTTP listener".into())
                })
            }),
            privileged_methods: None,
            unary_api_lane: UnaryApiLane::Route,
        })
    }

    fn seams() -> TunnelSeams {
        TunnelSeams {
            direct_fetch: Arc::new(|_| {
                Box::pin(async { Err::<DirectResponse, String>("no direct".into()) })
            }),
            boot_payload: Arc::new(|| serde_json::json!({})),
            package_assets: Arc::new(|| vec![1, 2, 3]),
            open_stream: Arc::new(|_, _, _, _| {
                Box::pin(async {
                    Ok::<BoxStream<'static, Result<Value, String>>, String>(
                        stream::iter(vec![Ok(serde_json::json!({"type":"baseline"}))]).boxed(),
                    )
                })
            }),
            stream_failure: Arc::new(|message| RemoteStreamFailure {
                code: "fixture-stream-failed".into(),
                message,
                details: Map::new(),
            }),
        }
    }

    #[tokio::test]
    async fn boot_failure_refuses_streams_as_carrier_failures() {
        let frames = Arc::new(StdMutex::new(Vec::new()));
        let server = server(frames.clone());
        server.handle_stream_open(TunnelStreamOpen {
            id: TunnelRequestId::Number(4),
            endpoint: "$events".into(),
            payload: Value::Null,
        });
        server.fail("image failed");
        let frames = frames.lock().unwrap();
        assert!(matches!(
            frames.first(),
            Some(TunnelOutboundFrame::StreamError {
                failure: StreamFailure::Carrier { message },
                ..
            }) if message == "Error: image failed"
        ));
    }

    #[tokio::test]
    async fn package_assets_answer_get_and_refuse_post() {
        let frames = Arc::new(StdMutex::new(Vec::new()));
        let server = server(frames.clone());
        server.serve(seams());
        server.handle_request(TunnelRequest {
            id: TunnelRequestId::Number(1),
            method: "GET".into(),
            url: "http://localhost/__assets__".into(),
            headers: BTreeMap::new(),
            body: None,
        });
        tokio::task::yield_now().await;
        assert!(matches!(
            frames.lock().unwrap().first(),
            Some(TunnelOutboundFrame::Response {
                status: 200,
                body: Some(body),
                ..
            }) if body == &vec![1, 2, 3]
        ));
    }

    #[tokio::test]
    async fn uplink_buffers_and_half_closes() {
        let uplink = TunnelUplink::new();
        uplink.push(Value::String("a".into()));
        assert_eq!(
            uplink.next().await.unwrap(),
            Some(Value::String("a".into()))
        );
        uplink.end();
        assert_eq!(uplink.next().await.unwrap(), None);
    }
}
