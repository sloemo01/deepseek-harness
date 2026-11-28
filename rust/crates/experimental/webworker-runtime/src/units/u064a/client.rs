//! Page half of the postMessage tunnel, ported from
//! `packages/experimental/webworker-runtime/src/client/client.ts`.
//!
//! It turns fetch-shaped calls into `req` frames and rebuilds responses from
//! the worker's `res` / `res-head`+`res-chunk`+`res-end` frames, so every
//! consumer speaks plain HTTP. In the native port the worker is an in-process
//! endpoint and frames cross a channel rather than `postMessage`; the frame
//! protocol, correlation, streaming, refusal, and cancellation semantics are
//! preserved exactly.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use futures::channel::{mpsc, oneshot};

use super::frames::{
    TunnelInboundFrame, TunnelOutboundFrame, TunnelRequestId, TunnelStreamFailure,
};

/// Statuses the worker only produces when the host refused the exchange rather
/// than answered it; a route's own 4xx is the tree talking and stays silent.
const REFUSAL_STATUS: u16 = 500;

/// Statuses whose response must carry a null body.
fn null_body_status(status: u16) -> bool {
    matches!(status, 101 | 204 | 205 | 304)
}

/// The posting half of the tunnel's transport: how a frame reaches the worker.
pub trait FramePoster {
    fn post(&mut self, frame: TunnelInboundFrame);
}

/// A cancellable signal, mirroring the oracle's `AbortSignal` face.
pub trait CancelSignal {
    fn aborted(&self) -> bool;
}

/// The error a fetch-shaped caller surfaces when its signal fires.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TunnelAbortError;

impl std::fmt::Display for TunnelAbortError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("The operation was aborted.")
    }
}
impl std::error::Error for TunnelAbortError {}

/// Error carrying stream semantics across independently bundled client code.
#[derive(Debug, Clone)]
pub struct TunnelLogicalStreamError {
    pub message: String,
    pub failure: TunnelStreamFailureMarker,
}

/// The marker the oracle exposes as `dshRemoteStreamFailure`.
#[derive(Debug, Clone, PartialEq)]
pub enum TunnelStreamFailureMarker {
    Remote {
        code: String,
        details: serde_json::Value,
    },
    Carrier,
}

impl std::fmt::Display for TunnelLogicalStreamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for TunnelLogicalStreamError {}

impl TunnelLogicalStreamError {
    pub fn from_frame(failure: &TunnelStreamFailure) -> Self {
        match failure {
            TunnelStreamFailure::Remote {
                code,
                message,
                details,
            } => Self {
                message: message.clone(),
                failure: TunnelStreamFailureMarker::Remote {
                    code: code.clone(),
                    details: details.clone(),
                },
            },
            TunnelStreamFailure::Carrier { message } => Self {
                message: message.clone(),
                failure: TunnelStreamFailureMarker::Carrier,
            },
        }
    }
}

/// A reconstructed unary or streaming response.
pub struct TunnelResponse {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: TunnelResponseBody,
}

pub enum TunnelResponseBody {
    /// Complete body bytes; empty for null-body statuses and message-only refusals.
    Unary(Vec<u8>),
    /// Chunks arrive as the worker posts them; the receiver ends at `res-end`
    /// and yields one error item for `res-err`.
    Stream(mpsc::UnboundedReceiver<Result<Vec<u8>, TunnelStreamError>>),
}

/// Failure of a response stream after its head.
#[derive(Debug, Clone)]
pub struct TunnelStreamError(pub String);

impl std::fmt::Display for TunnelStreamError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for TunnelStreamError {}

/// What the tunnel does with a worker refusal report; the oracle writes the
/// page console, the native port hands the line to the integrator's logger.
pub trait RefusalReporter {
    fn warn(&self, line: &str);
}

struct LogRefusalReporter;
impl RefusalReporter for LogRefusalReporter {
    fn warn(&self, line: &str) {
        eprintln!("{line}");
    }
}

/// Receiver for the worker's unsolicited `view-text` frame; the oracle opens
/// the page's text viewer, the native port hands the payload up.
pub trait TextViewerSink {
    fn show_text(&self, path: &str, text: &str);
}

enum PendingUnary {
    Waiting(oneshot::Sender<Result<TunnelResponse, TunnelStreamError>>),
}

/// One decoded value off a logical Remote stream.
pub type LogicalStreamItem = Result<Option<serde_json::Value>, TunnelLogicalStreamError>;

struct LogicalStream {
    inbox: mpsc::UnboundedSender<LogicalStreamItem>,
}

/// The page half of the tunnel: one fetch-shaped face over the frame channel.
pub struct WorkerTunnel {
    poster: RefCell<Box<dyn FramePoster>>,
    next_id: RefCell<TunnelRequestId>,
    unary: RefCell<HashMap<TunnelRequestId, PendingUnary>>,
    body_streams: RefCell<
        HashMap<TunnelRequestId, mpsc::UnboundedSender<Result<Vec<u8>, TunnelStreamError>>>,
    >,
    logical_streams: RefCell<HashMap<TunnelRequestId, LogicalStream>>,
    /// In-flight request descriptions, so a refusal names what was refused.
    in_flight: RefCell<HashMap<TunnelRequestId, String>>,
    reporter: RefCell<Rc<dyn RefusalReporter>>,
    viewer: RefCell<Option<Rc<dyn TextViewerSink>>>,
}

impl WorkerTunnel {
    /// Attach to a transport endpoint.
    pub fn new(poster: Box<dyn FramePoster>) -> Rc<Self> {
        Rc::new(Self {
            poster: RefCell::new(poster),
            next_id: RefCell::new(1),
            unary: RefCell::new(HashMap::new()),
            body_streams: RefCell::new(HashMap::new()),
            logical_streams: RefCell::new(HashMap::new()),
            in_flight: RefCell::new(HashMap::new()),
            reporter: RefCell::new(Rc::new(LogRefusalReporter)),
            viewer: RefCell::new(None),
        })
    }

    pub fn set_reporter(&self, reporter: Rc<dyn RefusalReporter>) {
        *self.reporter.borrow_mut() = reporter;
    }

    pub fn set_text_viewer(&self, viewer: Rc<dyn TextViewerSink>) {
        *self.viewer.borrow_mut() = Some(viewer);
    }

    fn post(&self, frame: TunnelInboundFrame) {
        self.poster.borrow_mut().post(frame);
    }

    fn allocate_id(&self) -> TunnelRequestId {
        let mut next = self.next_id.borrow_mut();
        let id = *next;
        *next += 1;
        id
    }

    /// Open the tunnel: the worker assembles its host from this frame.
    pub fn init(&self, image: &str, overlays: &[String]) {
        self.post(TunnelInboundFrame::Init {
            image: image.to_string(),
            overlays: overlays.to_vec(),
        });
    }

    /// Fetch-shaped entry: one request frame, one response (streamed when the
    /// worker streams). The oracle's abort-signal racing is represented by
    /// [`WorkerTunnel::abort`], which a cancellation integration calls.
    pub async fn fetch(
        self: &Rc<Self>,
        method: &str,
        url: &str,
        headers: BTreeMap<String, String>,
        body: Option<Vec<u8>>,
    ) -> Result<TunnelResponse, TunnelStreamError> {
        let id = self.allocate_id();
        let (sender, receiver) = oneshot::channel();
        self.unary
            .borrow_mut()
            .insert(id, PendingUnary::Waiting(sender));
        self.in_flight
            .borrow_mut()
            .insert(id, format!("{method} {url}"));
        self.post(TunnelInboundFrame::Request {
            id,
            method: method.to_string(),
            url: url.to_string(),
            headers,
            body,
        });
        match receiver.await {
            Ok(result) => result,
            Err(_cancelled) => Err(TunnelStreamError(
                "web-preview tunnel: worker failed: response channel dropped".to_string(),
            )),
        }
    }

    /// Tear down one request the page abandoned: the maps forget it, the
    /// worker is told, and a live body stream errors for its reader.
    pub fn abort(&self, id: TunnelRequestId) {
        self.unary.borrow_mut().remove(&id);
        let controller = self.body_streams.borrow_mut().remove(&id);
        self.in_flight.borrow_mut().remove(&id);
        self.abort_worker_operation(id);
        if let Some(controller) = controller {
            let _settled = controller.unbounded_send(Err(TunnelStreamError(
                "The operation was aborted.".to_string(),
            )));
        }
    }

    /// Best-effort cancellation: a failed worker cannot receive the frame anyway.
    fn abort_worker_operation(&self, id: TunnelRequestId) {
        self.post(TunnelInboundFrame::Abort { id });
    }

    /// Report a refusal on the page console, where the acceptance run keeps it.
    fn warn_refusal(&self, id: TunnelRequestId, outcome: &str) {
        let description = self
            .in_flight
            .borrow()
            .get(&id)
            .cloned()
            .unwrap_or_else(|| "(unknown request)".to_string());
        self.reporter.borrow().warn(&format!(
            "web-preview tunnel: request {id} {description} → {outcome}"
        ));
    }

    /// Read the pre-cordis boot payload (the injection table).
    pub async fn boot_payload(self: &Rc<Self>) -> Result<serde_json::Value, TunnelStreamError> {
        let response = self
            .fetch("GET", "/__boot__", BTreeMap::new(), None)
            .await?;
        if !(200..300).contains(&response.status) {
            let text = match &response.body {
                TunnelResponseBody::Unary(bytes) => String::from_utf8_lossy(bytes).to_string(),
                TunnelResponseBody::Stream(_) => String::new(),
            };
            return Err(TunnelStreamError(format!(
                "web-preview tunnel: boot payload failed with HTTP {}: {text}",
                response.status
            )));
        }
        match response.body {
            TunnelResponseBody::Unary(bytes) => {
                serde_json::from_slice(&bytes).map_err(|error| TunnelStreamError(error.to_string()))
            }
            TunnelResponseBody::Stream(_) => Err(TunnelStreamError(
                "web-preview tunnel: boot payload arrived streamed".to_string(),
            )),
        }
    }

    /// Open one decoded Gateway Remote stream over the worker-local carrier.
    /// The receiver yields decoded values; `None` marks completion, mirroring
    /// the oracle generator's return.
    pub fn open(
        self: &Rc<Self>,
        endpoint: &str,
        payload: serde_json::Value,
    ) -> mpsc::UnboundedReceiver<LogicalStreamItem> {
        let id = self.allocate_id();
        let (sender, receiver) = mpsc::unbounded();
        self.logical_streams
            .borrow_mut()
            .insert(id, LogicalStream { inbox: sender });
        self.in_flight
            .borrow_mut()
            .insert(id, format!("STREAM {endpoint}"));
        self.post(TunnelInboundFrame::StreamOpen {
            id,
            endpoint: endpoint.to_string(),
            payload,
        });
        receiver
    }

    /// Post one uplink item for an open logical stream.
    pub fn send_uplink_item(&self, id: TunnelRequestId, value: serde_json::Value) {
        self.post(TunnelInboundFrame::StreamUplinkItem {
            id,
            value: Some(value),
        });
    }

    /// Half-close one logical stream's uplink.
    pub fn end_uplink(&self, id: TunnelRequestId) {
        self.post(TunnelInboundFrame::StreamUplinkEnd { id });
    }

    /// Tear down everything the worker's failure takes with it.
    pub fn worker_failed(&self, message: &str) {
        let reason = TunnelStreamError(format!("web-preview tunnel: worker failed: {message}"));
        let ids: Vec<TunnelRequestId> = self.in_flight.borrow().keys().copied().collect();
        for id in ids {
            self.warn_refusal(id, &format!("worker failed: {message}"));
        }
        self.in_flight.borrow_mut().clear();
        let pending: Vec<PendingUnary> = self.unary.borrow_mut().drain().map(|(_, p)| p).collect();
        for pending in pending {
            let PendingUnary::Waiting(sender) = pending;
            let _settled = sender.send(Err(TunnelStreamError(format!(
                "web-preview tunnel: worker failed: {message}"
            ))));
        }
        let _ = reason;
        let controllers: Vec<mpsc::UnboundedSender<Result<Vec<u8>, TunnelStreamError>>> = self
            .body_streams
            .borrow_mut()
            .drain()
            .map(|(_, c)| c)
            .collect();
        for controller in controllers {
            let _settled = controller.unbounded_send(Err(TunnelStreamError(format!(
                "web-preview tunnel: worker failed: {message}"
            ))));
        }
        let streams: Vec<LogicalStream> = self
            .logical_streams
            .borrow_mut()
            .drain()
            .map(|(_, s)| s)
            .collect();
        for stream in streams {
            let failure = TunnelLogicalStreamError {
                message: format!("web-preview tunnel: worker failed: {message}"),
                failure: TunnelStreamFailureMarker::Carrier,
            };
            let _settled = stream.inbox.unbounded_send(Err(failure));
        }
    }

    /// Consume one frame the worker posted.
    pub fn receive(&self, frame: TunnelOutboundFrame) {
        match frame {
            TunnelOutboundFrame::Response {
                id,
                status,
                headers,
                body,
                message,
            } => {
                let pending = self.unary.borrow_mut().remove(&id);
                let Some(PendingUnary::Waiting(sender)) = pending else {
                    return;
                };
                if status >= REFUSAL_STATUS {
                    let detail = match &message {
                        Some(message) => format!("HTTP {status}: {message}"),
                        None => format!("HTTP {status}"),
                    };
                    self.warn_refusal(id, &detail);
                }
                self.in_flight.borrow_mut().remove(&id);
                let bytes = if null_body_status(status) {
                    Vec::new()
                } else if let Some(bytes) = body {
                    bytes
                } else if let Some(message) = message {
                    message.into_bytes()
                } else {
                    Vec::new()
                };
                let _settled = sender.send(Ok(TunnelResponse {
                    status,
                    headers,
                    body: TunnelResponseBody::Unary(bytes),
                }));
            }
            TunnelOutboundFrame::ResponseHead {
                id,
                status,
                headers,
            } => {
                let pending = self.unary.borrow_mut().remove(&id);
                let Some(PendingUnary::Waiting(sender)) = pending else {
                    return;
                };
                let (controller, receiver) = mpsc::unbounded();
                self.body_streams.borrow_mut().insert(id, controller);
                let _settled = sender.send(Ok(TunnelResponse {
                    status,
                    headers,
                    body: TunnelResponseBody::Stream(receiver),
                }));
            }
            TunnelOutboundFrame::ResponseChunk { id, chunk } => {
                if let Some(controller) = self.body_streams.borrow().get(&id) {
                    let _settled = controller.unbounded_send(Ok(chunk));
                }
            }
            TunnelOutboundFrame::ResponseEnd { id } => {
                let Some(controller) = self.body_streams.borrow_mut().remove(&id) else {
                    return;
                };
                self.in_flight.borrow_mut().remove(&id);
                // Dropping the sender ends the receiver's stream.
                drop(controller);
            }
            TunnelOutboundFrame::ResponseError { id, message } => {
                let reason = TunnelStreamError(format!("web-preview tunnel: {message}"));
                self.warn_refusal(id, &format!("res-err: {message}"));
                let pending = self.unary.borrow_mut().remove(&id);
                self.in_flight.borrow_mut().remove(&id);
                if let Some(PendingUnary::Waiting(sender)) = pending {
                    let _settled = sender.send(Err(reason));
                    return;
                }
                let Some(controller) = self.body_streams.borrow_mut().remove(&id) else {
                    return;
                };
                let _settled = controller.unbounded_send(Err(reason));
            }
            TunnelOutboundFrame::ViewText { path, text } => {
                if let Some(viewer) = self.viewer.borrow().as_ref() {
                    viewer.show_text(&path, &text);
                }
            }
            TunnelOutboundFrame::StreamItem { id, value } => {
                if let Some(stream) = self.logical_streams.borrow().get(&id) {
                    let _settled = stream.inbox.unbounded_send(Ok(value));
                }
            }
            TunnelOutboundFrame::StreamEnd { id } => {
                if let Some(stream) = self.logical_streams.borrow_mut().remove(&id) {
                    self.in_flight.borrow_mut().remove(&id);
                    let _settled = stream.inbox.unbounded_send(Ok(None));
                }
            }
            TunnelOutboundFrame::StreamError { id, failure } => {
                if let Some(stream) = self.logical_streams.borrow_mut().remove(&id) {
                    self.in_flight.borrow_mut().remove(&id);
                    let error = TunnelLogicalStreamError::from_frame(&failure);
                    let _settled = stream.inbox.unbounded_send(Err(error));
                }
            }
        }
    }
}
