//! Stream scripts and the pushable, abort-aware stream a script drives.

use std::any::Any;
use std::collections::VecDeque;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll, Waker};

use dsh_prelude::futures::{FutureExt, Stream, future::poll_fn};
use dsh_prelude::tokio::sync::{Notify, oneshot};

use super::log::{LoggedStreamState, StreamRecord};
use super::value::{AbortController, AbortSignal, DynamicValue, MockError, is_remote_uplink_item};

/// Unified dynamically typed stream item. Errors represent iterator rejection.
pub type StreamItem = Result<DynamicValue, MockError>;
/// Boxed native stream representation used at the dynamic test boundary.
pub type BoxedStream = Pin<Box<dyn Stream<Item = StreamItem> + Send + 'static>>;
/// Future returned by a stream script.
pub type ScriptFuture = Pin<Box<dyn Future<Output = Result<(), MockError>> + Send + 'static>>;
/// How a stream endpoint answers an open.
pub type StreamScript = Arc<dyn Fn(Vec<DynamicValue>, MockStream) -> ScriptFuture + Send + Sync>;

/// Lift a Rust closure into a type-erased stream script.
pub fn stream_script<F, Fut>(script: F) -> StreamScript
where
    F: Fn(Vec<DynamicValue>, MockStream) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<(), MockError>> + Send + 'static,
{
    Arc::new(move |args, stream| Box::pin(script(args, stream)))
}

/// Script yielding `items`, then ending.
pub fn frames(items: Vec<DynamicValue>) -> StreamScript {
    stream_script(move |_args, stream| {
        let items = items.clone();
        async move {
            for item in items {
                stream.push(item);
            }
            stream.end();
            Ok(())
        }
    })
}

/// Script yielding `initial`, then staying open for `push` through the open-stream controls.
pub fn open_stream(initial: Vec<DynamicValue>) -> StreamScript {
    stream_script(move |_args, stream| {
        let initial = initial.clone();
        async move {
            for item in initial {
                stream.push(item);
            }
            Ok(())
        }
    })
}

/// A clonable shared wrapper around a native dynamically typed stream.
#[derive(Clone)]
pub struct SharedStream {
    inner: Arc<Mutex<BoxedStream>>,
}

impl SharedStream {
    pub fn new(stream: BoxedStream) -> Self {
        Self {
            inner: Arc::new(Mutex::new(stream)),
        }
    }
}

impl Stream for SharedStream {
    type Item = StreamItem;

    fn poll_next(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let mut stream = self.inner.lock().expect("shared stream mutex poisoned");
        stream.as_mut().poll_next(context)
    }
}

/// Type a fake stream method's result as the handle a generated Client method returns.
/// Its uplink members are intentionally inert.
#[derive(Clone)]
pub struct RemoteStreamHandle {
    source: SharedStream,
}

impl RemoteStreamHandle {
    pub fn new(source: BoxedStream) -> Self {
        Self {
            source: SharedStream::new(source),
        }
    }

    pub fn send(&self, _item: DynamicValue) {}

    pub fn end(&self) {}

    pub fn dispose(&self) {}
}

/// Create an inert-uplink fake stream handle from a source stream.
pub fn stream_handle<S>(source: S) -> RemoteStreamHandle
where
    S: Stream<Item = StreamItem> + Send + 'static,
{
    RemoteStreamHandle::new(Box::pin(source))
}

/// Lift a function returning a stream into a function returning inert handles.
///
/// TypeScript generated methods are variadic; at Rust's dynamic boundary their
/// positional arguments are represented as one vector.
pub fn stream_method<F, S>(method: F) -> impl Fn(Vec<DynamicValue>) -> RemoteStreamHandle
where
    F: Fn(Vec<DynamicValue>) -> S + Send + Sync + 'static,
    S: Stream<Item = StreamItem> + Send + 'static,
{
    move |args| stream_handle(method(args))
}

impl Stream for RemoteStreamHandle {
    type Item = StreamItem;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Pin::new(&mut self.source).poll_next(context)
    }
}

#[derive(Clone, Debug)]
enum Delivery {
    Item(DynamicValue),
    End,
    Fail(MockError),
    Cancelled,
}

#[derive(Clone, Copy, Debug)]
enum Settled {
    End,
    Fail,
}

struct MockStreamState {
    queue: VecDeque<DynamicValue>,
    delivery: Option<Delivery>,
    settled: Option<(Settled, Option<MockError>)>,
    record: StreamRecord,
    waiting: Option<Waker>,
    drain_waiters: Vec<oneshot::Sender<()>>,
}

impl MockStreamState {
    fn is_drained(&self) -> bool {
        self.queue.is_empty()
            && (self.waiting.is_some() || self.record.state() != LoggedStreamState::Open)
    }

    fn take_drain_waiters_if_drained(&mut self) -> Vec<oneshot::Sender<()>> {
        if self.is_drained() {
            std::mem::take(&mut self.drain_waiters)
        } else {
            Vec::new()
        }
    }
}

struct MockStreamCore {
    state: Mutex<MockStreamState>,
    release: Mutex<Option<Box<dyn Fn() + Send + Sync>>>,
    source_listener_active: AtomicBool,
    source_listener_release: Notify,
}

impl MockStreamCore {
    fn release_once(&self) {
        let release = self
            .release
            .lock()
            .expect("stream release mutex poisoned")
            .take();
        if let Some(release) = release {
            release();
        }
    }

    fn wake_drained(&self, waiters: Vec<oneshot::Sender<()>>) {
        for waiter in waiters {
            let _ = waiter.send(());
        }
    }
}

/// The script-facing stream handle contract. In Rust the concrete shared handle is the implementation.
pub type StreamHandle = MockStream;

/// Test-side control over one open stream, shared with its consumer face.
#[derive(Clone)]
pub struct MockStream {
    core: Arc<MockStreamCore>,
    cancellation: AbortController,
    signal: AbortSignal,
    /// Uplink items for the script: carrier-supplied, or fed by the returned handle.
    pub uplink: UplinkReader,
}

impl MockStream {
    pub(crate) fn new(
        record: StreamRecord,
        source_signal: AbortSignal,
        uplink: UplinkReader,
        release: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let cancellation = AbortController::new();
        let signal = cancellation.signal();
        let stream = Self {
            core: Arc::new(MockStreamCore {
                state: Mutex::new(MockStreamState {
                    queue: VecDeque::new(),
                    delivery: None,
                    settled: None,
                    record,
                    waiting: None,
                    drain_waiters: Vec::new(),
                }),
                release: Mutex::new(Some(Box::new(release))),
                source_listener_active: AtomicBool::new(true),
                source_listener_release: Notify::new(),
            }),
            cancellation,
            signal,
            uplink,
        };

        if source_signal.aborted() {
            stream.cancel(Some(source_signal.reason()));
        } else if let Ok(runtime) = dsh_prelude::tokio::runtime::Handle::try_current() {
            let listening = stream.clone();
            let mut source = source_signal;
            runtime.spawn(async move {
                loop {
                    if !listening.core.source_listener_active.load(Ordering::SeqCst) {
                        return;
                    }
                    dsh_prelude::tokio::select! {
                        _ = source.cancelled() => {
                            if listening.core.source_listener_active.load(Ordering::SeqCst) {
                                listening.cancel(Some(source.reason()));
                            }
                            return;
                        }
                        _ = listening.core.source_listener_release.notified() => {}
                    }
                }
            });
        }
        stream
    }

    /// Cancellation signal exposed to scripts. It aborts on caller cancellation or early consumer return.
    pub fn signal(&self) -> AbortSignal {
        self.signal.clone()
    }

    /// Items pushed but not yet pulled by the consumer.
    pub fn queued(&self) -> usize {
        self.core
            .state
            .lock()
            .expect("stream state mutex poisoned")
            .queue
            .len()
    }

    pub(crate) fn record_args(&self) -> Vec<DynamicValue> {
        self.core
            .state
            .lock()
            .expect("stream state mutex poisoned")
            .record
            .args()
    }

    pub(crate) fn endpoint(&self) -> String {
        self.core
            .state
            .lock()
            .expect("stream state mutex poisoned")
            .record
            .endpoint()
    }

    pub(crate) fn state(&self) -> LoggedStreamState {
        self.core
            .state
            .lock()
            .expect("stream state mutex poisoned")
            .record
            .state()
    }

    /// Queue one item for the consumer, or complete its pending read directly.
    pub fn push(&self, item: DynamicValue) {
        let mut waker = None;
        {
            let mut state = self.core.state.lock().expect("stream state mutex poisoned");
            if state.record.state() != LoggedStreamState::Open {
                return;
            }
            state.record.increment_pushed();
            if let Some(waiting) = state.waiting.take() {
                state.delivery = Some(Delivery::Item(item));
                waker = Some(waiting);
            } else {
                state.queue.push_back(item);
            }
        }
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    /// End the stream after queued items drain.
    pub fn end(&self) {
        self.settle(Settled::End, None, LoggedStreamState::Ended);
    }

    /// Fail the consumer's next read after queued items drain.
    pub fn fail(&self, error: MockError) {
        self.settle(Settled::Fail, Some(error), LoggedStreamState::Failed);
    }

    /// The consumer left: cancel the stream and drop what it left.
    pub fn dispose(&self) {
        self.cancel(Some(DynamicValue::Error(Arc::new(MockError::new(
            format!("remote-mock: {} stream disposed", self.endpoint()),
        )))));
    }

    /// Start a script on this stream. Like a JavaScript async function, its
    /// initial synchronous prefix is executed before `open` returns; a pending
    /// remainder is then driven by Tokio.
    pub fn run(&self, script: StreamScript, args: Vec<DynamicValue>) {
        let stream = self.clone();
        let mut future = AssertUnwindSafe(script(args, stream)).catch_unwind();
        let initial = {
            let waker = dsh_prelude::futures::task::noop_waker_ref();
            let mut context = Context::from_waker(waker);
            Pin::new(&mut future).poll(&mut context)
        };
        match initial {
            Poll::Ready(Err(panic)) => {
                self.fail(panic_error(panic));
                return;
            }
            Poll::Ready(Ok(Err(error))) => {
                self.fail(error);
                return;
            }
            Poll::Ready(Ok(Ok(()))) => return,
            Poll::Pending => {}
        }
        let owner = self.clone();
        if let Ok(runtime) = dsh_prelude::tokio::runtime::Handle::try_current() {
            runtime.spawn(async move {
                match future.await {
                    Ok(Ok(())) => {}
                    Ok(Err(error)) => owner.fail(error),
                    Err(panic) => owner.fail(panic_error(panic)),
                }
            });
        } else {
            owner.fail(MockError::new(
                "remote-mock: stream scripts require a Tokio runtime",
            ));
        }
    }

    /// Pull one downlink item using the same state machine as the `Stream` implementation.
    /// Unlike `StreamExt::next`, this takes `&self`, so migrated tests can exercise
    /// the source's concurrent-second-read error without unsafe aliasing.
    pub async fn next_item(&self) -> Option<StreamItem> {
        let mut stream = self.clone();
        poll_fn(move |context| Pin::new(&mut stream).poll_next(context)).await
    }

    /// Resolve once the consumer has pulled every queued item and waits for the
    /// next one, or once a settled/cancelled stream has nothing left to pull.
    pub async fn drained(&self) {
        loop {
            let receiver = {
                let mut state = self.core.state.lock().expect("stream state mutex poisoned");
                if state.is_drained() {
                    return;
                }
                let (sender, receiver) = oneshot::channel();
                state.drain_waiters.push(sender);
                receiver
            };
            let _ = receiver.await;
        }
    }

    fn settle(&self, settled: Settled, error: Option<MockError>, record_state: LoggedStreamState) {
        let mut waiting = None;
        let drain_waiters;
        let should_release;
        {
            let mut state = self.core.state.lock().expect("stream state mutex poisoned");
            if state.record.state() != LoggedStreamState::Open {
                return;
            }
            self.core
                .source_listener_active
                .store(false, Ordering::SeqCst);
            self.core.source_listener_release.notify_waiters();
            state.record.set_state(record_state);
            state.settled = Some((settled, error.clone()));
            if let Some(waker) = state.waiting.take() {
                state.delivery = Some(match settled {
                    Settled::End => Delivery::End,
                    Settled::Fail => Delivery::Fail(
                        error
                            .clone()
                            .unwrap_or_else(|| MockError::new("stream failed")),
                    ),
                });
                waiting = Some(waker);
            }
            drain_waiters = state.take_drain_waiters_if_drained();
            should_release = true;
        }
        if should_release {
            self.core.release_once();
        }
        if let Some(waker) = waiting {
            waker.wake();
        }
        self.core.wake_drained(drain_waiters);
    }

    fn cancel(&self, reason: Option<DynamicValue>) {
        let mut waiting = None;
        let drain_waiters;
        let was_open;
        {
            let mut state = self.core.state.lock().expect("stream state mutex poisoned");
            was_open = state.record.state() == LoggedStreamState::Open;
            if was_open {
                self.core
                    .source_listener_active
                    .store(false, Ordering::SeqCst);
                self.core.source_listener_release.notify_waiters();
                state.record.set_state(LoggedStreamState::Cancelled);
                if let Some(waker) = state.waiting.take() {
                    state.delivery = Some(Delivery::Cancelled);
                    waiting = Some(waker);
                }
            }
            state.queue.clear();
            drain_waiters = state.take_drain_waiters_if_drained();
        }
        if was_open {
            if let Some(reason) = reason {
                self.cancellation.abort(reason);
            } else {
                self.cancellation.abort(DynamicValue::Undefined);
            }
            self.core.release_once();
        }
        if let Some(waker) = waiting {
            waker.wake();
        }
        self.core.wake_drained(drain_waiters);
    }
}

impl Stream for MockStream {
    type Item = StreamItem;

    fn poll_next(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let mut state = self.core.state.lock().expect("stream state mutex poisoned");
        if let Some(delivery) = state.delivery.take() {
            let waiters = state.take_drain_waiters_if_drained();
            drop(state);
            self.core.wake_drained(waiters);
            return Poll::Ready(match delivery {
                Delivery::Item(item) => Some(Ok(item)),
                Delivery::End | Delivery::Cancelled => None,
                Delivery::Fail(error) => Some(Err(error)),
            });
        }
        if let Some(item) = state.queue.pop_front() {
            let waiters = state.take_drain_waiters_if_drained();
            drop(state);
            self.core.wake_drained(waiters);
            return Poll::Ready(Some(Ok(item)));
        }
        if let Some((settled, error)) = &state.settled {
            return Poll::Ready(match settled {
                Settled::End => None,
                Settled::Fail => Some(Err(error
                    .clone()
                    .unwrap_or_else(|| MockError::new("stream failed")))),
            });
        }
        if state.record.state() == LoggedStreamState::Cancelled {
            return Poll::Ready(None);
        }
        if state.waiting.is_some() {
            let endpoint = state.record.endpoint();
            return Poll::Ready(Some(Err(MockError::new(format!(
                "remote-mock: {endpoint} stream has one consumer"
            )))));
        }
        state.waiting = Some(context.waker().clone());
        let waiters = state.take_drain_waiters_if_drained();
        drop(state);
        self.core.wake_drained(waiters);
        Poll::Pending
    }
}

fn panic_error(panic: Box<dyn Any + Send>) -> MockError {
    let message = if let Some(message) = panic.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = panic.downcast_ref::<String>() {
        message.clone()
    } else {
        "stream script panicked".to_string()
    };
    MockError::new(message)
}

/// State backing the uplink owned by a direct handle.
struct HandleUplinkState {
    items: VecDeque<DynamicValue>,
    delivery: Option<DynamicValue>,
    done: bool,
    waiter: Option<Waker>,
}

/// The uplink a direct handle owns: `send` pushes, `end` half-closes, and
/// `close` ends it and drops unread items.
#[derive(Clone)]
pub struct HandleUplink {
    state: Arc<Mutex<HandleUplinkState>>,
}

impl HandleUplink {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(HandleUplinkState {
                items: VecDeque::new(),
                delivery: None,
                done: false,
                waiter: None,
            })),
        }
    }

    /// Queue one uplink item, or complete the read waiting for it.
    pub fn push(&self, item: DynamicValue) -> Result<(), MockError> {
        let mut wake = None;
        {
            let mut state = self.state.lock().expect("uplink mutex poisoned");
            if state.done {
                return Err(MockError::new("remote-mock: uplink was ended"));
            }
            if let Some(waiter) = state.waiter.take() {
                state.delivery = Some(item);
                wake = Some(waiter);
            } else {
                state.items.push_back(item);
            }
        }
        if let Some(wake) = wake {
            wake.wake();
        }
        Ok(())
    }

    /// Half-close the uplink. Repeated calls are no-ops.
    pub fn end(&self) {
        let wake = {
            let mut state = self.state.lock().expect("uplink mutex poisoned");
            if state.done {
                None
            } else {
                state.done = true;
                state.waiter.take()
            }
        };
        if let Some(wake) = wake {
            wake.wake();
        }
    }

    /// End the uplink and drop unread queued items.
    pub fn close(&self) {
        {
            let mut state = self.state.lock().expect("uplink mutex poisoned");
            state.items.clear();
        }
        self.end();
    }
}

impl Default for HandleUplink {
    fn default() -> Self {
        Self::new()
    }
}

impl Stream for HandleUplink {
    type Item = StreamItem;

    fn poll_next(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let mut state = self.state.lock().expect("uplink mutex poisoned");
        if let Some(item) = state.delivery.take() {
            return Poll::Ready(Some(Ok(item)));
        }
        if let Some(item) = state.items.pop_front() {
            return Poll::Ready(Some(Ok(item)));
        }
        if state.done {
            return Poll::Ready(None);
        }
        state.waiter = Some(context.waker().clone());
        Poll::Pending
    }
}

/// Read face of either an owned direct-handle uplink or a carrier-supplied uplink.
#[derive(Clone)]
pub struct UplinkReader {
    kind: UplinkKind,
}

#[derive(Clone)]
enum UplinkKind {
    Owned(HandleUplink),
    Carrier(SharedStream),
}

impl UplinkReader {
    pub fn owned(uplink: HandleUplink) -> Self {
        Self {
            kind: UplinkKind::Owned(uplink),
        }
    }

    pub fn carrier(stream: BoxedStream) -> Self {
        Self {
            kind: UplinkKind::Carrier(SharedStream::new(stream)),
        }
    }
}

impl UplinkReader {
    /// Iterate as JavaScript `for await` does: leaving the iteration before it
    /// completes invokes the owned iterator's `return`, which closes the uplink.
    pub fn iterate(&self) -> UplinkIteration {
        UplinkIteration {
            reader: self.clone(),
            completed: false,
        }
    }
}

/// Borrowing-style uplink iteration guard. Dropping it early closes an owned uplink;
/// normal completion does not. Carrier uplinks remain owned by their carrier.
pub struct UplinkIteration {
    reader: UplinkReader,
    completed: bool,
}

impl Stream for UplinkIteration {
    type Item = StreamItem;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let poll = Pin::new(&mut self.reader).poll_next(context);
        if matches!(poll, Poll::Ready(None)) {
            self.completed = true;
        }
        poll
    }
}

impl Drop for UplinkIteration {
    fn drop(&mut self) {
        if !self.completed {
            if let UplinkKind::Owned(uplink) = &self.reader.kind {
                uplink.close();
            }
        }
    }
}

impl Stream for UplinkReader {
    type Item = StreamItem;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match &mut self.kind {
            UplinkKind::Owned(uplink) => Pin::new(uplink).poll_next(context),
            UplinkKind::Carrier(stream) => Pin::new(stream).poll_next(context),
        }
    }
}

/// The handle a direct stream call returns: downlink iteration plus uplink controls.
pub struct MockClientStream {
    stream: MockStream,
    uplink: Option<HandleUplink>,
    disposed: AtomicBool,
}

impl MockClientStream {
    pub(crate) fn new(stream: MockStream, uplink: Option<HandleUplink>) -> Self {
        Self {
            stream,
            uplink,
            disposed: AtomicBool::new(false),
        }
    }

    /// Queue one uplink item after applying the real handle's lossless JSON check.
    pub fn send(&self, item: DynamicValue) -> Result<(), MockError> {
        let Some(uplink) = &self.uplink else {
            return Err(MockError::new(format!(
                "remote-mock: {} uplink belongs to the carrier that opened the stream",
                self.stream.endpoint()
            )));
        };
        if !is_remote_uplink_item(&item) {
            return Err(MockError::new(format!(
                "remote-mock: {} uplink item is not a lossless JSON value",
                self.stream.endpoint()
            )));
        }
        uplink.push(item)
    }

    /// Pull one downlink item; concurrent calls preserve the one-consumer error.
    pub async fn next_item(&self) -> Option<StreamItem> {
        self.stream.next_item().await
    }

    /// Half-close the owned uplink. Carrier-owned uplinks make this an inert no-op.
    pub fn end(&self) {
        if let Some(uplink) = &self.uplink {
            uplink.end();
        }
    }

    /// Cancel the stream as an early consumer return does.
    pub fn dispose(&self) {
        self.disposed.store(true, Ordering::SeqCst);
        self.stream.dispose();
    }

    pub(crate) fn controlled_stream(&self) -> MockStream {
        self.stream.clone()
    }
}

impl Stream for MockClientStream {
    type Item = StreamItem;

    fn poll_next(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        Pin::new(&mut self.get_mut().stream).poll_next(context)
    }
}

impl Drop for MockClientStream {
    fn drop(&mut self) {
        if !self.disposed.load(Ordering::SeqCst) {
            self.stream.dispose();
        }
    }
}

/// Either a controlled script stream or a native stream returned by an override.
impl std::fmt::Debug for ClientStream {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Controlled(_) => formatter.write_str("Controlled"),
            Self::Passive(_) => formatter.write_str("Passive"),
        }
    }
}

pub enum ClientStream {
    Controlled(MockClientStream),
    Passive(RemoteStreamHandle),
}

impl ClientStream {
    pub fn send(&self, item: DynamicValue) -> Result<(), MockError> {
        match self {
            Self::Controlled(stream) => stream.send(item),
            Self::Passive(handle) => {
                handle.send(item);
                Ok(())
            }
        }
    }

    pub fn end(&self) {
        match self {
            Self::Controlled(stream) => stream.end(),
            Self::Passive(handle) => handle.end(),
        }
    }

    /// Pull one downlink item through either a controlled or native stream.
    pub async fn next_item(&self) -> Option<StreamItem> {
        match self {
            Self::Controlled(stream) => stream.next_item().await,
            Self::Passive(handle) => {
                let mut stream = handle.clone();
                poll_fn(move |context| Pin::new(&mut stream).poll_next(context)).await
            }
        }
    }

    pub fn dispose(&self) {
        match self {
            Self::Controlled(stream) => stream.dispose(),
            Self::Passive(handle) => handle.dispose(),
        }
    }

    pub fn controlled_stream(&self) -> Option<MockStream> {
        match self {
            Self::Controlled(stream) => Some(stream.controlled_stream()),
            Self::Passive(_) => None,
        }
    }
}

impl ClientStream {
    /// Iterate with JavaScript `for await` early-return semantics: dropping the
    /// iteration before completion disposes the stream; normal completion does not.
    pub fn iterate(&mut self) -> ClientStreamIteration<'_> {
        ClientStreamIteration {
            stream: self,
            completed: false,
        }
    }
}

/// Downlink iteration guard implementing early consumer return for Rust loops.
pub struct ClientStreamIteration<'a> {
    stream: &'a mut ClientStream,
    completed: bool,
}

impl Stream for ClientStreamIteration<'_> {
    type Item = StreamItem;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        let poll = Pin::new(&mut *self.stream).poll_next(context);
        if matches!(poll, Poll::Ready(None)) {
            self.completed = true;
        }
        poll
    }
}

impl Drop for ClientStreamIteration<'_> {
    fn drop(&mut self) {
        if !self.completed {
            self.stream.dispose();
        }
    }
}

impl Stream for ClientStream {
    type Item = StreamItem;

    fn poll_next(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match &mut self.get_mut() {
            ClientStream::Controlled(stream) => Pin::new(stream).poll_next(context),
            ClientStream::Passive(stream) => Pin::new(stream).poll_next(context),
        }
    }
}
