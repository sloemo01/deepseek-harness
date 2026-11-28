//! Passive per-Session stream buffering and coalesced state invalidation.

use crate::units::u002::error::{RemoteError, RemoteResult};
use crate::units::u002::wire::SessionWireEvent;
use dsh_prelude::tokio::sync::Notify;
use std::any::Any;
use std::collections::VecDeque;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Raw history notification buffered before an opening cut is known.
#[derive(Debug, Clone)]
pub enum EventItem {
    /// One newly committed event.
    Event { event: Box<SessionWireEvent> },
    /// A Session writer became visible and may expose already committed events.
    Created {
        snapshot_events: Arc<Vec<SessionWireEvent>>,
        first_live_seq: i64,
        end: i64,
    },
}

/// Select the uncovered events represented by one notification.
///
/// `next` is the next required sequence. A gap is a hard internal protocol
/// failure because passive subscriptions must never silently skip durable Seq.
pub fn event_item(
    item: &EventItem,
    next: Option<i64>,
) -> RemoteResult<(Vec<SessionWireEvent>, Option<i64>)> {
    match item {
        EventItem::Event { event } => {
            if let Some(next) = next {
                if event.seq < next {
                    return Ok((Vec::new(), Some(next)));
                }
                if event.seq != next {
                    return Err(RemoteError::internal(format!(
                        "session event stream skipped seq {next}"
                    )));
                }
            }
            Ok((vec![(**event).clone()], Some(event.seq + 1)))
        }
        EventItem::Created {
            snapshot_events,
            first_live_seq,
            end,
        } => {
            let start = next.unwrap_or(*first_live_seq);
            if start >= *end {
                return Ok((Vec::new(), next));
            }
            let mut events = Vec::new();
            let mut expected = next;
            for event in snapshot_events
                .iter()
                .filter(|event| event.seq >= start && event.seq < *end)
            {
                if let Some(required) = expected {
                    if event.seq != required {
                        return Err(RemoteError::internal(format!(
                            "session event stream skipped seq {required}"
                        )));
                    }
                }
                expected = Some(event.seq + 1);
                events.push(event.clone());
            }
            Ok((events, expected))
        }
    }
}

struct BufferState<T> {
    inputs: VecDeque<Box<dyn Any + Send>>,
    transform_ids: VecDeque<usize>,
    outputs: VecDeque<T>,
    closed: bool,
    consumed: bool,
    failure: Option<RemoteError>,
    cleanup: Vec<Box<dyn FnOnce() + Send>>,
}

type Transform<T> = Arc<dyn Fn(Box<dyn Any + Send>) -> Vec<T> + Send + Sync>;

struct BufferCore<T> {
    state: Mutex<BufferState<T>>,
    transforms: Mutex<Vec<Transform<T>>>,
    notify: Notify,
}

/// Owns buffering, callback failure containment, and registration cleanup for
/// one consumer. Values are transformed lazily when dequeued, preserving the
/// oracle's prepend/append ordering across independent producers.
pub struct ListenerBuffer<T> {
    core: Arc<BufferCore<T>>,
}

impl<T> Default for ListenerBuffer<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> ListenerBuffer<T> {
    /// Create an open buffer.
    pub fn new() -> Self {
        Self {
            core: Arc::new(BufferCore {
                state: Mutex::new(BufferState {
                    inputs: VecDeque::new(),
                    transform_ids: VecDeque::new(),
                    outputs: VecDeque::new(),
                    closed: false,
                    consumed: false,
                    failure: None,
                    cleanup: Vec::new(),
                }),
                transforms: Mutex::new(Vec::new()),
                notify: Notify::new(),
            }),
        }
    }

    /// Register cleanup, or run it immediately when already closed.
    pub fn own(&self, cleanup: impl FnOnce() + Send + 'static) {
        self.own_boxed(Box::new(cleanup));
    }

    /// Register cleanup with an immediately callable form. This mirrors `own`
    /// but is split so Rust ownership can run cleanup exactly once when the
    /// buffer is already closed.
    pub fn own_boxed(&self, cleanup: Box<dyn FnOnce() + Send>) {
        let mut state = self.core.state.lock().expect("listener buffer poisoned");
        if state.closed {
            drop(state);
            cleanup();
        } else {
            state.cleanup.push(cleanup);
        }
    }

    /// Contain producer failure and wake the consumer with that failure.
    pub fn capture(&self, action: impl FnOnce() -> RemoteResult<()>) {
        if self.is_closed() {
            return;
        }
        if let Err(error) = action() {
            self.core
                .state
                .lock()
                .expect("listener buffer poisoned")
                .failure = Some(error);
            self.dispose();
        }
    }

    /// Register a dequeue transform and obtain its write-only input.
    pub fn create_input<Input, F>(&self, transform: F) -> ListenerBufferInput<Input, T>
    where
        Input: Send + 'static,
        F: Fn(Input) -> Vec<T> + Send + Sync + 'static,
    {
        if self.is_closed() {
            panic!("Cannot register a transform on a closed listener buffer");
        }
        let mut transforms = self
            .core
            .transforms
            .lock()
            .expect("listener transforms poisoned");
        let transform_id = transforms.len();
        transforms.push(Arc::new(move |value| {
            let value = value
                .downcast::<Input>()
                .expect("listener input type mismatch");
            transform(*value)
        }));
        ListenerBufferInput {
            core: Arc::clone(&self.core),
            transform_id,
            _input: PhantomData,
        }
    }

    /// Consume one transformed output value, waiting for producers. The buffer
    /// is single-consumer; a second consumer is an internal protocol failure.
    pub async fn next(&self) -> RemoteResult<Option<T>> {
        {
            let mut state = self.core.state.lock().expect("listener buffer poisoned");
            if state.consumed
                && state.outputs.is_empty()
                && state.inputs.is_empty()
                && !state.closed
            {
                return Err(RemoteError::internal(
                    "Session listener already has a consumer",
                ));
            }
            state.consumed = true;
        }
        loop {
            enum Step<T> {
                Fail(RemoteError),
                End,
                Yield(T),
                Wait,
            }
            let step = {
                let mut state = self.core.state.lock().expect("listener buffer poisoned");
                if let Some(output) = state.outputs.pop_front() {
                    Step::Yield(output)
                } else if let Some(error) = state.failure.clone() {
                    Step::Fail(error)
                } else if state.closed {
                    Step::End
                } else if state.transform_ids.is_empty() {
                    Step::Wait
                } else {
                    let transform_id = state.transform_ids.pop_front().expect("checked nonempty");
                    let input = state
                        .inputs
                        .pop_front()
                        .expect("input paired with transform id");
                    let transform = {
                        let transforms = self
                            .core
                            .transforms
                            .lock()
                            .expect("listener transforms poisoned");
                        transforms.get(transform_id).cloned()
                    };
                    drop(state);
                    match transform {
                        None => Step::End,
                        Some(transform) => {
                            let mut outputs = transform(input).into_iter();
                            match outputs.next() {
                                None => Step::Wait,
                                Some(first) => {
                                    let rest: Vec<_> = outputs.collect();
                                    if !rest.is_empty() {
                                        let mut state = self
                                            .core
                                            .state
                                            .lock()
                                            .expect("listener buffer poisoned");
                                        state.outputs.extend(rest);
                                    }
                                    Step::Yield(first)
                                }
                            }
                        }
                    }
                }
            };
            match step {
                Step::Fail(error) => return Err(error),
                Step::End => return Ok(None),
                Step::Yield(item) => return Ok(Some(item)),
                Step::Wait => {
                    self.core.notify.notified().await;
                }
            }
        }
    }

    /// Whether disposal ended this buffer.
    pub fn is_closed(&self) -> bool {
        self.core
            .state
            .lock()
            .expect("listener buffer poisoned")
            .closed
    }

    /// Close the buffer, drop queued input, wake consumers, and run cleanup in
    /// reverse registration order.
    pub fn dispose(&self) {
        let cleanup = {
            let mut state = self.core.state.lock().expect("listener buffer poisoned");
            if state.closed {
                return;
            }
            state.closed = true;
            state.inputs.clear();
            state.transform_ids.clear();
            state.outputs.clear();
            state.cleanup.drain(..).rev().collect::<Vec<_>>()
        };
        self.core
            .transforms
            .lock()
            .expect("listener transforms poisoned")
            .clear();
        self.core.notify.notify_waiters();
        for cleanup in cleanup {
            cleanup();
        }
    }
}

/// Write-only input sharing a ListenerBuffer's storage and lifetime.
pub struct ListenerBufferInput<Input, T> {
    core: Arc<BufferCore<T>>,
    transform_id: usize,
    _input: PhantomData<fn(Input)>,
}

impl<Input: Send + 'static, T> ListenerBufferInput<Input, T> {
    /// Append one input value.
    pub fn append(&self, item: Input) {
        let mut state = self.core.state.lock().expect("listener buffer poisoned");
        if state.closed {
            return;
        }
        state.inputs.push_back(Box::new(item));
        state.transform_ids.push_back(self.transform_id);
        drop(state);
        self.core.notify.notify_one();
    }

    /// Prepend one input value.
    pub fn prepend(&self, item: Input) {
        let mut state = self.core.state.lock().expect("listener buffer poisoned");
        if state.closed {
            return;
        }
        state.inputs.push_front(Box::new(item));
        state.transform_ids.push_front(self.transform_id);
        drop(state);
        self.core.notify.notify_one();
    }
}

/// Coalesces Session/Agent invalidations with listener-local revisions.
pub struct StateListenerRevisions {
    target: String,
    revision: AtomicU64,
    closed: AtomicBool,
    notify: Notify,
}

impl StateListenerRevisions {
    /// Create a revision tracker for one Session id.
    pub fn new(target: impl Into<String>) -> Self {
        Self {
            target: target.into(),
            revision: AtomicU64::new(0),
            closed: AtomicBool::new(false),
            notify: Notify::new(),
        }
    }

    /// Record one lifecycle invalidation when it names this target.
    pub fn notify_session(&self, session_id: &str) {
        if session_id != self.target || self.closed.load(Ordering::SeqCst) {
            return;
        }
        self.revision.fetch_add(1, Ordering::SeqCst);
        self.notify.notify_one();
    }

    /// Force one periodic refresh revision.
    pub fn refresh(&self) {
        if !self.closed.load(Ordering::SeqCst) {
            self.revision.fetch_add(1, Ordering::SeqCst);
            self.notify.notify_one();
        }
    }

    /// Current revision.
    pub fn revision(&self) -> u64 {
        self.revision.load(Ordering::SeqCst)
    }

    /// Whether a completed read still represents the latest invalidation.
    pub fn is_current(&self, revision: u64) -> bool {
        !self.closed.load(Ordering::SeqCst) && revision == self.revision()
    }

    /// Wait for the next invalidation or disposal.
    pub async fn wait(&self) {
        self.notify.notified().await;
    }

    /// Dispose the listener and wake any waiters.
    pub fn dispose(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }
}
