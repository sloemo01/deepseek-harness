//! Buffered Client observation publication across reconnecting WebSockets.
//!
//! Port of `client/bridge/publisher.ts`. The browser `WebSocket` and `setTimeout`
//! dependencies are narrow facades ([`PublisherSocket`], [`FlushScheduler`]) so the
//! exact buffering, acceptance, and backpressure state machine stays platform-neutral
//! and testable; the integrator binds native transport and timer implementations.

use std::sync::{Arc, Mutex};

use dsh_prelude::serde_json::Value;

use crate::units::u046a::protocol::InspectorSourceDescriptor;
use crate::units::u047a::buffer::{InspectorSourceBuffer, InspectorSourceBufferOptions};

/// Open ready-state of the WebSocket transport generation.
pub const SOCKET_OPEN: u16 = 1;

/// Narrow transport seam mirroring the browser WebSocket surface the publisher uses.
pub trait PublisherSocket: Send + Sync {
    /// Browser-compatible ready state; only [`SOCKET_OPEN`] accepts writes.
    fn ready_state(&self) -> u16;

    /// Bytes accepted by the transport but not yet written to the wire.
    fn buffered_amount(&self) -> usize;

    /// Queue one serialized frame for transmission.
    fn send(&self, frame: String);
}

/// Narrow timer seam mirroring the 25ms flush re-scheduling of the browser event loop.
pub trait FlushScheduler: Send + Sync {
    /// Schedule one delayed flush; must replace any previously scheduled flush.
    fn schedule(&self, delay_ms: u64, callback: Box<dyn FnOnce() + Send>);

    /// Cancel a previously scheduled flush, if any.
    fn cancel(&self);
}

struct ActivePublication {
    socket: Arc<dyn PublisherSocket>,
    source: InspectorSourceDescriptor,
    accepted: bool,
}

struct PublisherState {
    records: InspectorSourceBuffer,
    max_buffered_bytes: usize,
    active: Option<ActivePublication>,
    flush_scheduled: bool,
    closed: bool,
    scheduler: Arc<dyn FlushScheduler>,
}

impl PublisherState {
    fn flush(&mut self, shared: &Arc<Mutex<PublisherState>>) {
        let Some(active) = &self.active else {
            return;
        };
        if !active.accepted || active.socket.ready_state() != SOCKET_OPEN {
            return;
        }
        if active.socket.buffered_amount() > self.max_buffered_bytes {
            self.schedule_flush(shared);
            return;
        }
        while self.records.has_pending()
            && active.socket.buffered_amount() <= self.max_buffered_bytes
        {
            let frame = self
                .records
                .take_batch(&active.source.source_id, &active.source.generation);
            let Some(frame) = frame else {
                break;
            };
            active.socket.send(
                dsh_prelude::serde_json::to_string(&frame)
                    .expect("validated append frames serialize"),
            );
        }
        if self.records.has_pending() {
            self.schedule_flush(shared);
        }
    }

    fn schedule_flush(&mut self, shared: &Arc<Mutex<PublisherState>>) {
        if self.flush_scheduled || self.closed {
            return;
        }
        self.flush_scheduled = true;
        // The timer re-enters the publisher exactly like the browser event loop:
        // a weak reference keeps publication lifetime owned by the publisher.
        let weak = Arc::downgrade(shared);
        let scheduler = Arc::clone(&self.scheduler);
        scheduler.schedule(
            25,
            Box::new(move || {
                let Some(shared) = weak.upgrade() else {
                    return;
                };
                let mut state = shared.lock().expect("publisher lock poisoned");
                state.flush_scheduled = false;
                let shared = Arc::clone(&shared);
                drop(state);
                flush_shared(&shared);
            }),
        );
    }
}

fn flush_shared(shared: &Arc<Mutex<PublisherState>>) {
    // Flush borrows the state across transport callbacks; socket implementations
    // must not re-enter the publisher synchronously, mirroring the single-threaded
    // browser contract where send() never re-enters script.
    let mut state = shared.lock().expect("publisher lock poisoned");
    let cloned = Arc::clone(shared);
    state.flush(&cloned);
}

/// Non-blocking Client publisher whose bounded state survives transport reconnects.
///
/// All operations take shared references; interior synchronization mirrors the
/// atomicity of the single-threaded browser event loop the protocol was designed
/// for. Timer callbacks re-enter through weak references so closing the publisher
/// truly ends delayed writes.
pub struct ClientBridgePublisher {
    state: Arc<Mutex<PublisherState>>,
}

impl ClientBridgePublisher {
    pub fn new(
        options: InspectorSourceBufferOptions,
        max_buffered_bytes: usize,
        scheduler: Arc<dyn FlushScheduler>,
    ) -> Self {
        Self {
            state: Arc::new(Mutex::new(PublisherState {
                records: InspectorSourceBuffer::new(options),
                max_buffered_bytes,
                active: None,
                flush_scheduled: false,
                closed: false,
                scheduler,
            })),
        }
    }

    fn flush(&self) {
        flush_shared(&self.state);
    }

    pub fn publish(&self, topic: &str, payload: Value, monotonic_ms: f64) -> Result<(), String> {
        {
            let mut state = self.state.lock().expect("publisher lock poisoned");
            if state.closed {
                return Ok(());
            }
            state.records.publish(topic, payload, monotonic_ms)?;
        }
        self.flush();
        Ok(())
    }

    pub fn set_state(&self, topic: &str, payload: Value, monotonic_ms: f64) -> Result<(), String> {
        {
            let mut state = self.state.lock().expect("publisher lock poisoned");
            if state.closed {
                return Err("inspector: Client source is closed".to_owned());
            }
            state.records.set_state(topic, payload, monotonic_ms)?;
        }
        self.flush();
        Ok(())
    }

    /// Install one unopened transport generation.
    pub fn connect(&self, socket: Arc<dyn PublisherSocket>, source: InspectorSourceDescriptor) {
        self.state.lock().expect("publisher lock poisoned").active = Some(ActivePublication {
            socket,
            source,
            accepted: false,
        });
    }

    /// Send retained state and queued observations after Worker acceptance.
    pub fn accept(&self, socket: &Arc<dyn PublisherSocket>) {
        {
            let mut state = self.state.lock().expect("publisher lock poisoned");
            let Some(active) = &mut state.active else {
                return;
            };
            if !Arc::ptr_eq(&active.socket, socket) {
                return;
            }
            active.accepted = true;
        }
        self.replace(socket);
        self.flush();
    }

    /// Resend retained state for the active generation.
    pub fn replace(&self, socket: &Arc<dyn PublisherSocket>) {
        let mut state = self.state.lock().expect("publisher lock poisoned");
        let Some(active) = &state.active else {
            return;
        };
        if !Arc::ptr_eq(&active.socket, socket) || socket.ready_state() != SOCKET_OPEN {
            return;
        }
        let source = active.source.clone();
        let socket = Arc::clone(&active.socket);
        let frame = state
            .records
            .replacement(&source.source_id, &source.generation);
        socket.send(
            dsh_prelude::serde_json::to_string(&frame)
                .expect("validated replacement frames serialize"),
        );
    }

    /// Forget one closed transport while retaining buffered state for reconnect.
    pub fn disconnect(&self, socket: &Arc<dyn PublisherSocket>) {
        let mut state = self.state.lock().expect("publisher lock poisoned");
        if state
            .active
            .as_ref()
            .is_some_and(|active| Arc::ptr_eq(&active.socket, socket))
        {
            state.active = None;
        }
    }

    /// Stop delayed writes and reject later publication.
    pub fn close(&self) {
        let mut state = self.state.lock().expect("publisher lock poisoned");
        if state.closed {
            return;
        }
        state.closed = true;
        state.active = None;
        if state.flush_scheduled {
            state.scheduler.cancel();
            state.flush_scheduled = false;
        }
    }

    /// Whether at least one observation is waiting for transport.
    pub fn has_pending(&self) -> bool {
        self.state
            .lock()
            .expect("publisher lock poisoned")
            .records
            .has_pending()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;
    use std::sync::Mutex as StdMutex;

    struct MockSocket {
        ready_state: StdMutex<u16>,
        buffered: StdMutex<usize>,
        sent: StdMutex<Vec<String>>,
    }

    impl MockSocket {
        fn open() -> Arc<Self> {
            Arc::new(Self {
                ready_state: StdMutex::new(SOCKET_OPEN),
                buffered: StdMutex::new(0),
                sent: StdMutex::new(Vec::new()),
            })
        }
    }

    impl PublisherSocket for MockSocket {
        fn ready_state(&self) -> u16 {
            *self.ready_state.lock().unwrap()
        }

        fn buffered_amount(&self) -> usize {
            *self.buffered.lock().unwrap()
        }

        fn send(&self, frame: String) {
            self.sent.lock().unwrap().push(frame);
        }
    }

    struct MockScheduler {
        scheduled: StdMutex<Vec<(u64, Box<dyn FnOnce() + Send>)>>,
    }

    impl MockScheduler {
        fn fire(&self) {
            let callbacks: Vec<Box<dyn FnOnce() + Send>> = self
                .scheduled
                .lock()
                .unwrap()
                .drain(..)
                .map(|(_, callback)| callback)
                .collect();
            for callback in callbacks {
                callback();
            }
        }
    }

    impl FlushScheduler for MockScheduler {
        fn schedule(&self, delay_ms: u64, callback: Box<dyn FnOnce() + Send>) {
            self.scheduled.lock().unwrap().push((delay_ms, callback));
        }

        fn cancel(&self) {
            self.scheduled.lock().unwrap().clear();
        }
    }

    fn options() -> InspectorSourceBufferOptions {
        InspectorSourceBufferOptions {
            topics: vec!["*".to_owned()],
            max_queued_records: 16,
            max_queued_bytes: 65_536,
            max_records_per_frame: 4,
            max_frame_bytes: 16_384,
        }
    }

    fn descriptor() -> InspectorSourceDescriptor {
        use crate::units::u046a::cordis::CordisRuntimeSourceKind;
        use crate::units::u046a::ids::{InspectorSourceGeneration, InspectorSourceId};
        InspectorSourceDescriptor {
            source_id: InspectorSourceId::new("client-1").unwrap(),
            generation: InspectorSourceGeneration::new("gen-1").unwrap(),
            kind: CordisRuntimeSourceKind::Client,
            label: "Client".to_owned(),
            time_origin_ms: 0.0,
            capabilities: vec![],
        }
    }

    fn publisher() -> (ClientBridgePublisher, Arc<MockScheduler>) {
        let scheduler = Arc::new(MockScheduler {
            scheduled: StdMutex::new(Vec::new()),
        });
        (
            ClientBridgePublisher::new(options(), 1024, scheduler.clone()),
            scheduler,
        )
    }

    #[test]
    fn buffers_until_acceptance_then_flushes() {
        let (publisher, _) = publisher();
        let socket = MockSocket::open();
        let dyn_socket: Arc<dyn PublisherSocket> = socket.clone();
        publisher.connect(dyn_socket.clone(), descriptor());
        publisher.publish("events", json!(1), 1.0).unwrap();
        // Not accepted yet: nothing is written.
        assert!(socket.sent.lock().unwrap().is_empty());
        publisher.accept(&dyn_socket);
        // Acceptance writes the replacement frame followed by queued appends.
        let sent = socket.sent.lock().unwrap();
        assert!(sent.len() >= 2);
        assert!(sent[0].contains("source/replace"));
        assert!(sent[1].contains("source/append"));
    }

    #[test]
    fn replace_resends_retained_state() {
        let (publisher, _) = publisher();
        let socket = MockSocket::open();
        let dyn_socket: Arc<dyn PublisherSocket> = socket.clone();
        publisher.connect(dyn_socket.clone(), descriptor());
        publisher.accept(&dyn_socket);
        publisher.set_state("state", json!({"a": 1}), 1.0).unwrap();
        let before = socket.sent.lock().unwrap().len();
        publisher.replace(&dyn_socket);
        let sent = socket.sent.lock().unwrap();
        assert_eq!(sent.len(), before + 1);
        assert!(sent.last().unwrap().contains("source/replace"));
    }

    #[test]
    fn backpressure_defers_writes_with_a_scheduled_flush() {
        let (publisher, scheduler) = publisher();
        let socket = MockSocket::open();
        let dyn_socket: Arc<dyn PublisherSocket> = socket.clone();
        publisher.connect(dyn_socket.clone(), descriptor());
        publisher.accept(&dyn_socket);
        *socket.buffered.lock().unwrap() = 2048;
        publisher.publish("events", json!(1), 1.0).unwrap();
        assert!(publisher.has_pending());
        assert_eq!(scheduler.scheduled.lock().unwrap().len(), 1);
        // Once the drain completes, the scheduled flush writes the pending records.
        *socket.buffered.lock().unwrap() = 0;
        scheduler.fire();
        assert!(!publisher.has_pending());
    }

    #[test]
    fn disconnect_retains_state_for_reconnect() {
        let (publisher, _) = publisher();
        let socket = MockSocket::open();
        let dyn_socket: Arc<dyn PublisherSocket> = socket.clone();
        publisher.connect(dyn_socket.clone(), descriptor());
        publisher.accept(&dyn_socket);
        publisher.set_state("state", json!(1), 1.0).unwrap();
        publisher.disconnect(&dyn_socket);
        assert!(
            socket
                .sent
                .lock()
                .unwrap()
                .iter()
                .all(|frame| !frame.is_empty())
        );
        // Publishing while disconnected must not panic and stays buffered.
        publisher.publish("events", json!(2), 2.0).unwrap();
        assert!(publisher.has_pending());
    }

    #[test]
    fn closed_publisher_rejects_state_and_cancels_flush() {
        let (publisher, scheduler) = publisher();
        let socket = MockSocket::open();
        let dyn_socket: Arc<dyn PublisherSocket> = socket.clone();
        publisher.connect(dyn_socket.clone(), descriptor());
        publisher.accept(&dyn_socket);
        *socket.buffered.lock().unwrap() = 9999;
        publisher.publish("events", json!(1), 1.0).unwrap();
        publisher.close();
        assert!(scheduler.scheduled.lock().unwrap().is_empty());
        assert_eq!(
            publisher.set_state("state", json!(1), 1.0).unwrap_err(),
            "inspector: Client source is closed"
        );
        // Publishing after close is silently ignored.
        publisher.publish("events", json!(2), 2.0).unwrap();
    }
}
