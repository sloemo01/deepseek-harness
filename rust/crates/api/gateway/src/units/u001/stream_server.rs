//! Host WebSocket owner for multiplexed Typert Remote streams.
//!
//! The server accepts an already upgraded `tokio-tungstenite` WebSocket. HTTP
//! admission, authentication, and upgrade routing are owned by the host
//! webserver migration unit; this module owns the exact logical-stream mux:
//! duplicate-id rejection, bounded uplink inboxes, production-order downlink
//! writes, connection-wide backlog pressure, cancellation isolation, and heartbeats.

use crate::units::u001::error::RemoteFailure;
use crate::units::u001::protocol::{
    RemoteStreamClientMessage, RemoteStreamServerMessage, parse_remote_stream_client_message,
    remote_stream_server_message_to_value,
};
use crate::units::u001::types::{CancelToken, PeerScope, RemoteUplinkWindow};
use crate::units::u001::uplink::UplinkInbox;
use async_trait::async_trait;
use futures::stream::BoxStream;
use futures::{SinkExt, StreamExt};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::ToSocketAddrs;
use tokio::sync::{Notify, mpsc};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

const MAX_MISSED_HEARTBEATS: u32 = 2;

/// Carrier options for the mux.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemoteStreamMuxServerOptions {
    /// Interval between WebSocket Ping control frames.
    pub heartbeat_interval_ms: u64,
    /// Buffered uplink frame bytes one logical stream may hold before it fails.
    pub stream_inbox_bytes: usize,
    /// Queued, unwritten downlink bytes before streams pause reading their sources.
    pub stream_outbox_bytes: usize,
    /// Whether compression is enabled at the HTTP upgrade layer.
    pub compression: bool,
}

impl Default for RemoteStreamMuxServerOptions {
    fn default() -> Self {
        Self {
            heartbeat_interval_ms: 2_000,
            stream_inbox_bytes: 262_144,
            stream_outbox_bytes: 1_048_576,
            compression: true,
        }
    }
}

/// Open one validated Remote stream for a decoded wire request on behalf of one Peer.
#[async_trait]
pub trait RemoteStreamOpener: Send + Sync {
    /// Open the logical stream. The uplink is already bounded and the control
    /// token is the logical-stream cancellation lifetime.
    async fn open(
        &self,
        endpoint: String,
        payload: serde_json::Value,
        uplink: UplinkInbox,
        peer: PeerScope,
        control: CancelToken,
        window: RemoteUplinkWindow,
    ) -> Result<BoxStream<'static, Result<Option<serde_json::Value>, RemoteFailure>>, RemoteFailure>;
}

/// Connect and serve one WebSocket using the tokio-tungstenite client helper.
/// Production Host integration normally passes an already accepted/upgraded
/// stream to [`serve_remote_stream_mux`]; this convenience is for native tests.
pub async fn connect_and_serve_remote_stream_mux<A: ToSocketAddrs>(
    _addr: A,
) -> Result<(), RemoteFailure> {
    Err(RemoteFailure::new(
        "gateway/internal",
        "api gateway: server-side mux requires an upgraded WebSocket supplied by the Host webserver",
    ))
}

struct ActiveStream {
    cancel: CancelToken,
    inbox: UplinkInbox,
    done: tokio::task::JoinHandle<()>,
}

struct Outgoing {
    message: Message,
    bytes: usize,
    ack: tokio::sync::oneshot::Sender<Result<(), String>>,
}

/// Connection-wide ordered outbox. Frames enter the writer queue in the order
/// their logical streams produce them; byte accounting pauses producers only
/// when the complete connection backlog exceeds its configured bound.
struct Outbox {
    sender: mpsc::UnboundedSender<Outgoing>,
    queued_bytes: Arc<Mutex<usize>>,
    drained: Arc<Notify>,
    limit: usize,
}

/// Peer-activity projection used by the heartbeat timer.
#[derive(Debug, Default)]
struct Activity {
    missed: AtomicUsize,
}

impl Activity {
    fn reset(&self) {
        self.missed.store(0, Ordering::SeqCst);
    }

    fn missed(&self) -> usize {
        self.missed.load(Ordering::SeqCst)
    }

    fn increment(&self) {
        self.missed.fetch_add(1, Ordering::SeqCst);
    }
}

impl Outbox {
    fn queued(&self) -> usize {
        self.queued_bytes.lock().map(|bytes| *bytes).unwrap_or(0)
    }

    async fn send(&self, message: RemoteStreamServerMessage) -> Result<(), RemoteFailure> {
        let value = remote_stream_server_message_to_value(&message);
        let text = serde_json::to_string(&value).map_err(|_| {
            RemoteFailure::new(
                "gateway/internal",
                "api gateway: Remote stream item is not JSON serializable",
            )
        })?;
        let bytes = text.len();
        if let Ok(mut queued) = self.queued_bytes.lock() {
            *queued += bytes;
        }
        let (ack, receipt) = tokio::sync::oneshot::channel();
        if self
            .sender
            .send(Outgoing {
                message: Message::Text(text.into()),
                bytes,
                ack,
            })
            .is_err()
        {
            if let Ok(mut queued) = self.queued_bytes.lock() {
                *queued = queued.saturating_sub(bytes);
            }
            return Err(RemoteFailure::new(
                "gateway/internal",
                "api gateway: Remote stream socket is closed",
            ));
        }
        match receipt.await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(RemoteFailure::new("gateway/internal", error)),
            Err(_) => Err(RemoteFailure::new(
                "gateway/internal",
                "api gateway: Remote stream socket is closed",
            )),
        }
    }

    async fn backlog_drained(&self, cancellation: CancelToken) {
        while self.queued() > self.limit && !cancellation.is_cancelled() {
            tokio::select! {
                _ = self.drained.notified() => {}
                _ = cancellation.wait() => {}
            }
        }
    }

    fn settle(&self, bytes: usize) {
        let current = {
            let Ok(mut queued) = self.queued_bytes.lock() else {
                return;
            };
            *queued = queued.saturating_sub(bytes);
            *queued
        };
        if current <= self.limit {
            self.drained.notify_waiters();
        }
    }

    fn queue_control(&self, message: Message) {
        let (ack, _) = tokio::sync::oneshot::channel();
        let _ = self.sender.send(Outgoing {
            message,
            bytes: 0,
            ack,
        });
    }
}

fn queue_close(outbox: &Outbox, close_sent: &Mutex<bool>, code: CloseCode, reason: &'static str) {
    let Ok(mut sent) = close_sent.lock() else {
        return;
    };
    if *sent {
        return;
    }
    *sent = true;
    outbox.queue_control(Message::Close(Some(CloseFrame {
        code,
        reason: reason.into(),
    })));
}

/// Serve one upgraded WebSocket until it closes. Every logical stream opened on
/// it speaks for the Peer fixed at upgrade time.
pub async fn serve_remote_stream_mux<S>(
    socket: WebSocketStream<S>,
    opener: Arc<dyn RemoteStreamOpener>,
    peer: PeerScope,
    options: RemoteStreamMuxServerOptions,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    serve_remote_stream_mux_framed(socket, opener, peer, options).await
}

/// Serve one already upgraded framed WebSocket carrier. This is the same
/// canonical mux as [`serve_remote_stream_mux`], generalized so host adapters
/// (notably Axum) can supply their upgraded frame stream without owning a
/// second protocol implementation.
pub async fn serve_remote_stream_mux_framed<S, E>(
    socket: S,
    opener: Arc<dyn RemoteStreamOpener>,
    peer: PeerScope,
    options: RemoteStreamMuxServerOptions,
) where
    S: futures::Stream<Item = Result<Message, E>>
        + futures::Sink<Message, Error = E>
        + Send
        + 'static,
    E: std::fmt::Display,
{
    let (mut writer, mut reader) = socket.split();
    let (outgoing_tx, mut outgoing_rx) = mpsc::unbounded_channel::<Outgoing>();
    let outbox = Arc::new(Outbox {
        sender: outgoing_tx,
        queued_bytes: Arc::new(Mutex::new(0)),
        drained: Arc::new(Notify::new()),
        limit: options.stream_outbox_bytes,
    });
    let activity = Arc::new(Activity::default());
    let writer_outbox = Arc::clone(&outbox);
    let writer_activity = Arc::clone(&activity);
    let mut writer_task = tokio::spawn(async move {
        while let Some(outgoing) = outgoing_rx.recv().await {
            let result = writer.send(outgoing.message).await;
            writer_outbox.settle(outgoing.bytes);
            let wire = match result {
                Ok(()) => Ok(()),
                Err(error) => Err(error.to_string()),
            };
            if wire.is_ok() {
                // tokio-tungstenite does not expose the pre/post write buffer
                // transition that `ws` uses to classify peer activity. Counting
                // every completed write is conservative for liveness but exact
                // for the compressed/buffered cases the original rule protects.
                writer_activity.reset();
            }
            let failed = wire.is_err();
            let _ = outgoing.ack.send(wire);
            if failed {
                break;
            }
        }
    });

    let active: Arc<Mutex<HashMap<String, ActiveStream>>> = Arc::new(Mutex::new(HashMap::new()));
    let close_sent = Arc::new(Mutex::new(false));
    let terminate = CancelToken::new();
    let heartbeat_cancel = CancelToken::new();
    let heartbeat_writer = outbox.sender.clone();
    let heartbeat_token = heartbeat_cancel.clone();
    let heartbeat_activity = Arc::clone(&activity);
    let heartbeat_terminate = terminate.clone();
    let heartbeat_interval = std::time::Duration::from_millis(options.heartbeat_interval_ms);
    let heartbeat = tokio::spawn(async move {
        loop {
            let elapsed = tokio::time::sleep(heartbeat_interval);
            tokio::pin!(elapsed);
            let fired = tokio::select! {
                _ = heartbeat_token.wait() => false,
                _ = &mut elapsed => true,
            };
            if !fired {
                break;
            }
            if heartbeat_activity.missed() >= MAX_MISSED_HEARTBEATS as usize {
                heartbeat_terminate.cancel("Remote stream peer heartbeat expired");
                break;
            }
            heartbeat_activity.increment();
            let (ack, _) = tokio::sync::oneshot::channel();
            if heartbeat_writer
                .send(Outgoing {
                    message: Message::Ping(Vec::new().into()),
                    bytes: 0,
                    ack,
                })
                .is_err()
            {
                heartbeat_terminate.cancel("Remote stream heartbeat writer closed");
                break;
            }
        }
    });

    let watcher_stop = CancelToken::new();
    let peer_signal = peer.signal.clone();
    let peer_watcher_stop = watcher_stop.clone();
    let peer_close_outbox = Arc::clone(&outbox);
    let peer_close_sent = Arc::clone(&close_sent);
    let peer_watch = tokio::spawn(async move {
        tokio::select! {
            _ = peer_signal.wait() => {
                queue_close(&peer_close_outbox, &peer_close_sent, CloseCode::Away, "peer left");
            }
            _ = peer_watcher_stop.wait() => {}
        }
    });

    loop {
        let received = tokio::select! {
            _ = terminate.wait() => None,
            message = reader.next() => message,
        };
        let Some(message) = received else {
            break;
        };
        match message {
            Ok(message) => {
                activity.reset();
                match message {
                    Message::Text(text) => {
                        let text_string = text.to_string();
                        let frame_bytes = text_string.len();
                        let parsed = parse_remote_stream_client_message(&text_string);
                        let Ok(message) = parsed else {
                            queue_close(
                                &outbox,
                                &close_sent,
                                CloseCode::Policy,
                                "invalid Remote stream request",
                            );
                            break;
                        };
                        match message {
                            RemoteStreamClientMessage::Open {
                                stream_id,
                                endpoint,
                                payload,
                            } => {
                                let duplicate = active
                                    .lock()
                                    .map(|streams| streams.contains_key(&stream_id))
                                    .unwrap_or(false);
                                if duplicate {
                                    queue_close(
                                        &outbox,
                                        &close_sent,
                                        CloseCode::Policy,
                                        "invalid Remote stream request",
                                    );
                                    break;
                                }
                                open_stream(
                                    Arc::clone(&active),
                                    stream_id,
                                    endpoint,
                                    payload,
                                    frame_bytes,
                                    Arc::clone(&opener),
                                    peer.clone(),
                                    Arc::clone(&outbox),
                                    options,
                                );
                            }
                            RemoteStreamClientMessage::Item {
                                stream_id,
                                value,
                                has_value: _,
                            } => {
                                if let Some(stream) = active.lock().ok().and_then(|streams| {
                                    streams.get(&stream_id).map(|stream| stream.inbox.clone())
                                }) {
                                    stream.push(value, frame_bytes);
                                }
                            }
                            RemoteStreamClientMessage::End { stream_id } => {
                                if let Some(stream) = active.lock().ok().and_then(|streams| {
                                    streams.get(&stream_id).map(|stream| stream.inbox.clone())
                                }) {
                                    stream.end();
                                }
                            }
                            RemoteStreamClientMessage::Cancel { stream_id } => {
                                if let Some((cancel, inbox)) =
                                    active.lock().ok().and_then(|streams| {
                                        streams.get(&stream_id).map(|stream| {
                                            (stream.cancel.clone(), stream.inbox.clone())
                                        })
                                    })
                                {
                                    cancel.cancel("Remote stream cancelled");
                                    inbox.fail(RemoteFailure::new(
                                        "gateway/cancelled",
                                        "Remote stream cancelled",
                                    ));
                                }
                            }
                        }
                    }
                    Message::Binary(_) => {
                        queue_close(
                            &outbox,
                            &close_sent,
                            CloseCode::Unsupported,
                            "text messages required",
                        );
                        break;
                    }
                    Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
                    Message::Close(_) => break,
                }
            }
            Err(_) => break,
        }
    }

    heartbeat_cancel.cancel("socket closed");
    let _ = heartbeat.await;
    watcher_stop.cancel("socket closed");
    let _ = peer_watch.await;
    let active_streams = active
        .lock()
        .map(|mut streams| {
            streams
                .drain()
                .map(|(_, stream)| stream)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    for stream in &active_streams {
        stream.cancel.cancel("Remote stream socket closed");
        stream.inbox.fail(RemoteFailure::new(
            "gateway/cancelled",
            "Remote stream socket closed",
        ));
        stream.done.abort();
    }
    for stream in active_streams {
        let _ = stream.done.await;
    }
    drop(outbox);
    // Give an already queued close frame a bounded opportunity to flush, then
    // terminate the carrier. A stalled TCP peer must not pin service disposal.
    let writer_finished =
        tokio::time::timeout(std::time::Duration::from_millis(1_000), &mut writer_task).await;
    if writer_finished.is_err() {
        writer_task.abort();
        let _ = writer_task.await;
    }
}

fn open_stream(
    active: Arc<Mutex<HashMap<String, ActiveStream>>>,
    stream_id: String,
    endpoint: String,
    payload: serde_json::Value,
    open_frame_bytes: usize,
    opener: Arc<dyn RemoteStreamOpener>,
    peer: PeerScope,
    outbox: Arc<Outbox>,
    options: RemoteStreamMuxServerOptions,
) {
    let cancel = CancelToken::new();
    let violation = Arc::new(Mutex::new(None::<RemoteFailure>));
    let violation_callback = Arc::clone(&violation);
    let cancel_for_violation = cancel.clone();
    let inbox = UplinkInbox::new(
        options.stream_inbox_bytes,
        endpoint.clone(),
        cancel.clone(),
        move |error| {
            if let Ok(mut slot) = violation_callback.lock() {
                *slot = Some(error);
            }
            cancel_for_violation.cancel("uplink violation");
        },
    );
    let pump_cancel = cancel.clone();
    let pump_inbox = inbox.clone();
    let pump_outbox = Arc::clone(&outbox);
    let pump_stream_id = stream_id.clone();
    let pump_endpoint = endpoint.clone();
    let pump_violation = Arc::clone(&violation);
    let removal_active = Arc::clone(&active);
    let removal_stream_id = stream_id.clone();
    let (start_sender, start_receiver) = tokio::sync::oneshot::channel::<()>();
    let done = tokio::spawn(async move {
        // The active table must contain the stream before its opener can start:
        // items sent immediately after `open` are owned by this generation and a
        // completed pump must never race the insertion it later removes.
        let _ = start_receiver.await;
        pump_stream(
            pump_stream_id,
            pump_endpoint,
            payload,
            pump_inbox,
            pump_cancel,
            pump_violation,
            opener,
            peer,
            pump_outbox,
            options,
            open_frame_bytes,
        )
        .await;
        if let Ok(mut streams) = removal_active.lock() {
            streams.remove(&removal_stream_id);
        }
    });
    if let Ok(mut streams) = active.lock() {
        streams.insert(
            stream_id,
            ActiveStream {
                cancel,
                inbox,
                done,
            },
        );
    }
    let _ = start_sender.send(());
}

#[allow(clippy::too_many_arguments)]
async fn pump_stream(
    stream_id: String,
    endpoint: String,
    payload: serde_json::Value,
    inbox: UplinkInbox,
    cancel: CancelToken,
    violation: Arc<Mutex<Option<RemoteFailure>>>,
    opener: Arc<dyn RemoteStreamOpener>,
    peer: PeerScope,
    outbox: Arc<Outbox>,
    options: RemoteStreamMuxServerOptions,
    open_frame_bytes: usize,
) {
    let frame_overhead = serde_json::to_string(&serde_json::json!({
        "type": "item", "streamId": stream_id, "value": null,
    }))
    .map(|frame| frame.len() - "null".len())
    .unwrap_or(0);
    let window = RemoteUplinkWindow {
        max_bytes: options.stream_inbox_bytes,
        frame_overhead_bytes: frame_overhead,
    };
    let _admission_frame_bytes = open_frame_bytes;
    let opened = opener
        .open(
            endpoint,
            payload,
            inbox.clone(),
            peer,
            cancel.clone(),
            window,
        )
        .await;
    let mut source = match opened {
        Ok(source) => source,
        Err(error) => {
            let _ = outbox
                .send(RemoteStreamServerMessage::Error { stream_id, error })
                .await;
            return;
        }
    };
    let mut terminal: Option<Result<(), RemoteFailure>> = None;
    while let Some(item) = source.next().await {
        match item {
            Ok(value) => {
                let send = outbox
                    .send(RemoteStreamServerMessage::Item {
                        stream_id: stream_id.clone(),
                        has_value: value.is_some(),
                        value,
                    })
                    .await;
                if let Err(error) = send {
                    terminal = Some(Err(error));
                    break;
                }
                outbox.backlog_drained(cancel.clone()).await;
                if cancel.is_cancelled() {
                    break;
                }
            }
            Err(error) => {
                terminal = Some(Err(error));
                break;
            }
        }
    }
    inbox.fail(RemoteFailure::new(
        "gateway/cancelled",
        "Remote stream ended",
    ));
    if cancel.is_cancelled() {
        if let Some(error) = violation.lock().ok().and_then(|slot| slot.clone()) {
            let _ = outbox
                .send(RemoteStreamServerMessage::Error { stream_id, error })
                .await;
        }
        return;
    }
    match terminal.unwrap_or(Ok(())) {
        Ok(()) => {
            if outbox
                .send(RemoteStreamServerMessage::End {
                    stream_id: stream_id.clone(),
                })
                .await
                .is_err()
            {
                let _ = outbox
                    .send(RemoteStreamServerMessage::Error {
                        stream_id,
                        error: RemoteFailure::new(
                            "gateway/internal",
                            "api gateway: Remote stream socket is closed",
                        ),
                    })
                    .await;
            }
        }
        Err(error) => {
            let _ = outbox
                .send(RemoteStreamServerMessage::Error { stream_id, error })
                .await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u001::types::PeerScope;
    use futures::channel::mpsc as futures_mpsc;
    use futures::{Sink, Stream, stream};
    use std::pin::Pin;
    use std::task::{Context, Poll};
    use tokio::time::{Duration, timeout};

    struct MockSocket {
        incoming: futures_mpsc::UnboundedReceiver<Result<Message, String>>,
        outgoing: futures_mpsc::UnboundedSender<Message>,
    }

    impl Stream for MockSocket {
        type Item = Result<Message, String>;

        fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            Pin::new(&mut self.incoming).poll_next(cx)
        }
    }

    impl Sink<Message> for MockSocket {
        type Error = String;

        fn poll_ready(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
        ) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn start_send(self: Pin<&mut Self>, item: Message) -> Result<(), Self::Error> {
            self.outgoing
                .unbounded_send(item)
                .map_err(|error| error.to_string())
        }

        fn poll_flush(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
        ) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn poll_close(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
        ) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }
    }

    struct PendingOpener;

    #[async_trait]
    impl RemoteStreamOpener for PendingOpener {
        async fn open(
            &self,
            _endpoint: String,
            _payload: dsh_prelude::serde_json::Value,
            _uplink: UplinkInbox,
            _peer: PeerScope,
            control: CancelToken,
            _window: RemoteUplinkWindow,
        ) -> Result<
            BoxStream<'static, Result<Option<dsh_prelude::serde_json::Value>, RemoteFailure>>,
            RemoteFailure,
        > {
            Ok(stream::once(async move {
                control.wait().await;
                Ok(None)
            })
            .boxed())
        }
    }

    struct NeverFlushSocket {
        incoming: futures_mpsc::UnboundedReceiver<Result<Message, String>>,
    }

    impl Stream for NeverFlushSocket {
        type Item = Result<Message, String>;

        fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
            Pin::new(&mut self.incoming).poll_next(cx)
        }
    }

    impl Sink<Message> for NeverFlushSocket {
        type Error = String;

        fn poll_ready(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
        ) -> Poll<Result<(), Self::Error>> {
            Poll::Ready(Ok(()))
        }

        fn start_send(self: Pin<&mut Self>, _item: Message) -> Result<(), Self::Error> {
            Ok(())
        }

        fn poll_flush(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
        ) -> Poll<Result<(), Self::Error>> {
            Poll::Pending
        }

        fn poll_close(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
        ) -> Poll<Result<(), Self::Error>> {
            Poll::Pending
        }
    }

    struct BurstOpener {
        yielded: Arc<AtomicUsize>,
    }

    #[async_trait]
    impl RemoteStreamOpener for BurstOpener {
        async fn open(
            &self,
            _endpoint: String,
            _payload: dsh_prelude::serde_json::Value,
            _uplink: UplinkInbox,
            _peer: PeerScope,
            _control: CancelToken,
            _window: RemoteUplinkWindow,
        ) -> Result<
            BoxStream<'static, Result<Option<dsh_prelude::serde_json::Value>, RemoteFailure>>,
            RemoteFailure,
        > {
            let yielded = self.yielded.clone();
            Ok(stream::iter(0..20)
                .map(move |_| {
                    yielded.fetch_add(1, Ordering::SeqCst);
                    Ok(Some(dsh_prelude::serde_json::Value::String(
                        "x".repeat(128),
                    )))
                })
                .boxed())
        }
    }

    fn socket() -> (
        MockSocket,
        futures_mpsc::UnboundedSender<Result<Message, String>>,
        futures_mpsc::UnboundedReceiver<Message>,
    ) {
        let (input, incoming) = futures_mpsc::unbounded();
        let (outgoing, output) = futures_mpsc::unbounded();
        (MockSocket { incoming, outgoing }, input, output)
    }

    fn text(value: dsh_prelude::serde_json::Value) -> Message {
        Message::Text(dsh_prelude::serde_json::to_string(&value).unwrap().into())
    }

    fn open(id: &str) -> Message {
        text(dsh_prelude::serde_json::json!({
            "type": "open",
            "streamId": id,
            "endpoint": "test/stream",
            "payload": {"args": {}}
        }))
    }

    async fn close_frame(output: &mut futures_mpsc::UnboundedReceiver<Message>) -> CloseFrame {
        loop {
            let message = timeout(Duration::from_secs(1), output.next())
                .await
                .expect("close output")
                .expect("output open");
            if let Message::Close(Some(frame)) = message {
                return frame;
            }
        }
    }

    fn options() -> RemoteStreamMuxServerOptions {
        RemoteStreamMuxServerOptions {
            heartbeat_interval_ms: 60_000,
            stream_inbox_bytes: 1024,
            stream_outbox_bytes: 4096,
            compression: false,
        }
    }

    #[tokio::test]
    async fn duplicate_stream_id_closes_policy_violation() {
        let (socket, input, mut output) = socket();
        let peer = PeerScope::owner();
        let server = tokio::spawn(serve_remote_stream_mux_framed(
            socket,
            Arc::new(PendingOpener),
            peer,
            options(),
        ));
        input.unbounded_send(Ok(open("same"))).unwrap();
        input.unbounded_send(Ok(open("same"))).unwrap();
        let close = close_frame(&mut output).await;
        assert_eq!(close.code, CloseCode::Policy);
        assert_eq!(close.reason.as_str(), "invalid Remote stream request");
        drop(input);
        let _ = timeout(Duration::from_secs(1), server).await;
    }

    #[tokio::test]
    async fn binary_frame_closes_unsupported_data() {
        let (socket, input, mut output) = socket();
        let peer = PeerScope::owner();
        let server = tokio::spawn(serve_remote_stream_mux_framed(
            socket,
            Arc::new(PendingOpener),
            peer,
            options(),
        ));
        input
            .unbounded_send(Ok(Message::Binary(dsh_prelude::bytes::Bytes::from_static(
                b"x",
            ))))
            .unwrap();
        let close = close_frame(&mut output).await;
        assert_eq!(close.code, CloseCode::Unsupported);
        assert_eq!(close.reason.as_str(), "text messages required");
        drop(input);
        let _ = timeout(Duration::from_secs(1), server).await;
    }

    #[tokio::test]
    async fn peer_disposal_closes_going_away_peer_left() {
        let (socket, _input, mut output) = socket();
        let peer = PeerScope::owner();
        let signal = peer.signal.clone();
        let server = tokio::spawn(serve_remote_stream_mux_framed(
            socket,
            Arc::new(PendingOpener),
            peer,
            options(),
        ));
        signal.cancel("test disposal");
        let close = close_frame(&mut output).await;
        assert_eq!(close.code, CloseCode::Away);
        assert_eq!(close.reason.as_str(), "peer left");
        let _ = timeout(Duration::from_secs(1), server).await;
    }

    #[tokio::test]
    async fn slow_consumer_backpressures_logical_stream_production() {
        let (_input, incoming) = futures_mpsc::unbounded();
        let socket = NeverFlushSocket { incoming };
        let yielded = Arc::new(AtomicUsize::new(0));
        let peer = PeerScope::owner();
        let server = tokio::spawn(serve_remote_stream_mux_framed(
            socket,
            Arc::new(BurstOpener {
                yielded: yielded.clone(),
            }),
            peer,
            RemoteStreamMuxServerOptions {
                heartbeat_interval_ms: 60_000,
                stream_inbox_bytes: 1024,
                stream_outbox_bytes: 180,
                compression: false,
            },
        ));
        _input.unbounded_send(Ok(open("burst"))).unwrap();
        tokio::time::sleep(Duration::from_millis(80)).await;
        let yielded = yielded.load(Ordering::SeqCst);
        assert!(
            yielded < 20,
            "slow consumer did not apply backlog pressure: {yielded} items produced"
        );
        server.abort();
        let _ = server.await;
    }

    #[tokio::test]
    async fn cancel_isolates_one_logical_stream() {
        let (socket, input, mut output) = socket();
        let peer = PeerScope::owner();
        let server = tokio::spawn(serve_remote_stream_mux_framed(
            socket,
            Arc::new(PendingOpener),
            peer,
            options(),
        ));
        input.unbounded_send(Ok(open("cancelled"))).unwrap();
        input.unbounded_send(Ok(open("kept"))).unwrap();
        input
            .unbounded_send(Ok(text(dsh_prelude::serde_json::json!({
                "type": "cancel",
                "streamId": "cancelled"
            }))))
            .unwrap();
        tokio::time::sleep(Duration::from_millis(20)).await;
        // The cancelled stream has completed and left the active table. Opening
        // its id again is therefore a new stream, while the untouched sibling is
        // still active and still owns its duplicate-id policy close.
        input.unbounded_send(Ok(open("cancelled"))).unwrap();
        input.unbounded_send(Ok(open("kept"))).unwrap();
        let close = close_frame(&mut output).await;
        assert_eq!(close.code, CloseCode::Policy);
        assert_eq!(close.reason.as_str(), "invalid Remote stream request");
        drop(input);
        let _ = timeout(Duration::from_secs(1), server).await;
    }
}
