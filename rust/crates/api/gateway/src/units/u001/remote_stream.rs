//! Reconnecting lifecycle for one single-consumer Remote stream.
//!
//! This module ports the retry and acceptance semantics of
//! `client/remote-stream.ts` to native Rust. The physical opener is supplied by
//! the carrier; this supervisor owns generation cancellation, restart revision,
//! carrier-loss retry pacing, and terminal failure conversion.

use crate::units::u001::error::RemoteFailure;
use crate::units::u001::types::CancelToken;
use async_trait::async_trait;
use futures::channel::mpsc::{self, UnboundedReceiver, UnboundedSender};
use futures::stream::BoxStream;
use futures::{SinkExt, Stream, StreamExt};
use std::fmt;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

/// Error code produced only by the local physical carrier and retried by the supervisor.
pub const REMOTE_STREAM_CARRIER_CODE: &str = "gateway/carrier-lost";

/// Whether a failure is a retryable carrier loss.
pub fn is_remote_stream_carrier_failure(error: &RemoteFailure) -> bool {
    error.code == REMOTE_STREAM_CARRIER_CODE
}

/// Construct a retryable physical carrier failure.
pub fn remote_stream_carrier_error(message: impl Into<String>) -> RemoteFailure {
    RemoteFailure::new(REMOTE_STREAM_CARRIER_CODE, message)
}

struct SharedControl {
    revision: AtomicU64,
    generation_cancel: Mutex<Option<CancelToken>>,
}

/// One item annotated with the physical generation that delivered it.
pub struct RemoteStreamItem<T> {
    /// Monotone physical generation number within this logical stream.
    pub generation: u64,
    /// Decoded item yielded by the generated Remote method.
    pub value: T,
    /// Cancellation lifetime of the generation that delivered this item.
    pub signal: CancelToken,
    accepted: Arc<AtomicBool>,
    control: Arc<SharedControl>,
    revision: u64,
}

impl<T> RemoteStreamItem<T> {
    /// Mark this generation's opening baseline or cursor as accepted. Calls for
    /// a superseded generation are inert, as in the TypeScript implementation.
    pub fn accept(&self) {
        if self.control.revision.load(Ordering::SeqCst) == self.revision {
            self.accepted.store(true, Ordering::SeqCst);
        }
    }

    /// Capture the acceptance capability before moving the wrapped value.
    pub fn acceptor(&self) -> impl Fn() + Send + Sync + 'static {
        let accepted = Arc::clone(&self.accepted);
        let control = Arc::clone(&self.control);
        let revision = self.revision;
        move || {
            if control.revision.load(Ordering::SeqCst) == revision {
                accepted.store(true, Ordering::SeqCst);
            }
        }
    }
}

impl<T: fmt::Debug> fmt::Debug for RemoteStreamItem<T> {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output
            .debug_struct("RemoteStreamItem")
            .field("generation", &self.generation)
            .field("value", &self.value)
            .finish_non_exhaustive()
    }
}

/// Physical stream opener supplied by the carrier or in-process transport.
pub type RemoteStreamOpen<T> =
    Arc<dyn Fn(CancelToken) -> BoxStream<'static, Result<T, RemoteFailure>> + Send + Sync>;

/// Connection generation facade used only for retry pacing. Integration is
/// owned by `dsh-client-connection`; the Gateway must not duplicate connection
/// state or policy beyond this narrow observation point.
#[async_trait]
pub trait ConnectionGenerationFacade: Send + Sync {
    /// Whether a connected generation currently exists.
    fn connected(&self) -> bool;
    /// Wait until a connected generation exists or cancellation occurs.
    async fn wait_connected(&self, signal: CancelToken) -> Result<(), RemoteFailure>;
}

/// Domain-owned operations used by [`RemoteStream`].
pub struct RemoteStreamOptions<T> {
    /// Diagnostic owner name used in cancellation failures.
    pub name: String,
    /// Open one physical generation of the logical stream.
    pub open: RemoteStreamOpen<T>,
    /// Classify a normal generation end after or before its opening item was accepted.
    pub ended: Arc<dyn Fn(bool) -> RemoteFailure + Send + Sync>,
    /// Observe a retryable carrier loss before the supervisor waits or reopens.
    pub carrier_failed: Option<Arc<dyn Fn(RemoteFailure) + Send + Sync>>,
}

enum SupervisorMessage<T> {
    Item(RemoteStreamItem<T>),
    Failed(RemoteFailure),
}

/// Clonable control surface for a running logical stream. The receiver remains
/// single-consumer while lifecycle operations stay available to owners.
#[derive(Clone)]
pub struct RemoteStreamControl {
    lifetime: CancelToken,
    control: Arc<SharedControl>,
}

impl RemoteStreamControl {
    /// Cancellation lifetime shared by the stream and sibling page requests.
    pub fn signal(&self) -> CancelToken {
        self.lifetime.clone()
    }

    /// Clonable lifecycle control retained after the receiver moves into a consumer.
    pub fn control(&self) -> RemoteStreamControl {
        RemoteStreamControl {
            lifetime: self.lifetime.clone(),
            control: Arc::clone(&self.control),
        }
    }

    /// Interrupt the current generation and immediately request a replacement.
    pub fn restart(&self) {
        if self.lifetime.is_cancelled() {
            return;
        }
        self.control.revision.fetch_add(1, Ordering::SeqCst);
        if let Ok(slot) = self.control.generation_cancel.lock() {
            if let Some(token) = slot.as_ref() {
                token.cancel("generation restarted");
            }
        }
    }

    /// Cancel the logical stream without waiting for its consumer task.
    pub fn cancel(&self) {
        self.lifetime.cancel("remote stream disposed");
        if let Ok(slot) = self.control.generation_cancel.lock() {
            if let Some(token) = slot.as_ref() {
                token.cancel("remote stream disposed");
            }
        }
    }
}

/// Reconnecting single-consumer logical stream.
pub struct RemoteStream<T> {
    lifetime: CancelToken,
    control: Arc<SharedControl>,
    receiver: UnboundedReceiver<SupervisorMessage<T>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl<T> fmt::Debug for RemoteStream<T> {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output.debug_struct("RemoteStream").finish_non_exhaustive()
    }
}

impl<T> RemoteStream<T>
where
    T: Send + 'static,
{
    /// Construct and start the supervisor. The stream remains single-consumer;
    /// cloning is intentionally impossible, matching the TypeScript `taken` rule.
    pub fn new(
        connection: Arc<dyn ConnectionGenerationFacade>,
        options: RemoteStreamOptions<T>,
    ) -> Self {
        let lifetime = CancelToken::new();
        let control = Arc::new(SharedControl {
            revision: AtomicU64::new(0),
            generation_cancel: Mutex::new(None),
        });
        let (sender, receiver) = mpsc::unbounded();
        let task = tokio::spawn(supervise(
            lifetime.clone(),
            Arc::clone(&control),
            connection,
            options,
            sender,
        ));
        Self {
            lifetime,
            control,
            receiver,
            task: Some(task),
        }
    }

    /// Cancellation lifetime shared by the stream and sibling page requests.
    pub fn signal(&self) -> CancelToken {
        self.lifetime.clone()
    }

    /// Clonable lifecycle control retained after the receiver moves into a consumer.
    pub fn control(&self) -> RemoteStreamControl {
        RemoteStreamControl {
            lifetime: self.lifetime.clone(),
            control: Arc::clone(&self.control),
        }
    }

    /// Interrupt the current generation and immediately request a replacement.
    pub fn restart(&self) {
        self.control().restart()
    }

    /// Permanently stop this stream and wait for its supervisor to quiesce.
    pub async fn dispose(mut self) {
        self.cancel_now();
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }

    fn cancel_now(&self) {
        self.lifetime.cancel("remote stream disposed");
        if let Ok(slot) = self.control.generation_cancel.lock() {
            if let Some(token) = slot.as_ref() {
                token.cancel("remote stream disposed");
            }
        }
    }
}

impl<T> Drop for RemoteStream<T> {
    fn drop(&mut self) {
        self.lifetime.cancel("remote stream disposed");
        if let Ok(slot) = self.control.generation_cancel.lock() {
            if let Some(token) = slot.as_ref() {
                token.cancel("remote stream disposed");
            }
        }
    }
}

impl<T> Stream for RemoteStream<T> {
    type Item = Result<RemoteStreamItem<T>, RemoteFailure>;

    fn poll_next(mut self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        match Pin::new(&mut self.receiver).poll_next(context) {
            Poll::Ready(Some(SupervisorMessage::Item(item))) => Poll::Ready(Some(Ok(item))),
            Poll::Ready(Some(SupervisorMessage::Failed(error))) => Poll::Ready(Some(Err(error))),
            Poll::Ready(None) => Poll::Ready(None),
            Poll::Pending => Poll::Pending,
        }
    }
}

enum GenerationOutcome {
    Reopen,
    Terminal(RemoteFailure),
    Superseded,
}

async fn supervise<T>(
    lifetime: CancelToken,
    control: Arc<SharedControl>,
    connection: Arc<dyn ConnectionGenerationFacade>,
    options: RemoteStreamOptions<T>,
    mut sender: UnboundedSender<SupervisorMessage<T>>,
) where
    T: Send + 'static,
{
    let mut attempt = 0_u32;
    let mut generation = 0_u64;
    let mut observed_revision = control.revision.load(Ordering::SeqCst);
    'outer: while !lifetime.is_cancelled() {
        let current = control.revision.load(Ordering::SeqCst);
        if observed_revision != current {
            observed_revision = current;
            attempt = 0;
        }
        let revision = current;
        let generation_cancel = CancelToken::new();
        if let Ok(mut slot) = control.generation_cancel.lock() {
            *slot = Some(generation_cancel.clone());
        }
        generation += 1;
        let generation_id = generation;
        let accepted = Arc::new(AtomicBool::new(false));
        let mut source = (options.open)(generation_cancel.clone());

        let outcome = 'generation: loop {
            let next = tokio::select! {
                _ = lifetime.wait() => {
                    break 'generation GenerationOutcome::Superseded;
                }
                _ = generation_cancel.wait() => {
                    break 'generation GenerationOutcome::Superseded;
                }
                item = source.next() => item,
            };
            let superseded =
                lifetime.is_cancelled() || revision != control.revision.load(Ordering::SeqCst);
            match next {
                Some(Ok(value)) => {
                    if superseded {
                        break 'generation GenerationOutcome::Superseded;
                    }
                    let item = RemoteStreamItem {
                        generation: generation_id,
                        value,
                        signal: generation_cancel.clone(),
                        accepted: Arc::clone(&accepted),
                        control: Arc::clone(&control),
                        revision,
                    };
                    if sender.send(SupervisorMessage::Item(item)).await.is_err() {
                        lifetime.cancel("consumer closed");
                        break 'generation GenerationOutcome::Superseded;
                    }
                    if accepted.load(Ordering::SeqCst) {
                        attempt = 0;
                    }
                }
                Some(Err(error)) => {
                    if superseded {
                        break 'generation GenerationOutcome::Superseded;
                    }
                    if !is_remote_stream_carrier_failure(&error) {
                        break 'generation GenerationOutcome::Terminal(error);
                    }
                    if let Some(observer) = &options.carrier_failed {
                        observer(error.clone());
                    }
                    attempt += 1;
                    match wait_for_retry(&*connection, error, attempt, generation_cancel.clone())
                        .await
                    {
                        Ok(()) => break 'generation GenerationOutcome::Reopen,
                        Err(error) => break 'generation GenerationOutcome::Terminal(error),
                    }
                }
                None => {
                    if superseded {
                        break 'generation GenerationOutcome::Superseded;
                    }
                    let error = (options.ended)(accepted.load(Ordering::SeqCst));
                    if !is_remote_stream_carrier_failure(&error) {
                        break 'generation GenerationOutcome::Terminal(error);
                    }
                    if let Some(observer) = &options.carrier_failed {
                        observer(error.clone());
                    }
                    attempt += 1;
                    match wait_for_retry(&*connection, error, attempt, generation_cancel.clone())
                        .await
                    {
                        Ok(()) => break 'generation GenerationOutcome::Reopen,
                        Err(error) => break 'generation GenerationOutcome::Terminal(error),
                    }
                }
            }
        };

        generation_cancel.cancel("generation ended");
        match outcome {
            GenerationOutcome::Reopen | GenerationOutcome::Superseded => continue,
            GenerationOutcome::Terminal(error) => {
                let _ = sender.send(SupervisorMessage::Failed(error)).await;
                break 'outer;
            }
        }
    }
    if let Ok(mut slot) = control.generation_cancel.lock() {
        *slot = None;
    }
}

/// Retry pacing exactly as the Connection-backed TypeScript implementation:
/// while connected, only the first carrier loss retries immediately; while
/// disconnected, wait for the next generation. Later consecutive failures are terminal.
pub async fn wait_for_retry(
    connection: &dyn ConnectionGenerationFacade,
    error: RemoteFailure,
    attempt: u32,
    signal: CancelToken,
) -> Result<(), RemoteFailure> {
    if signal.is_cancelled() {
        return Err(RemoteFailure::new(
            "gateway/cancelled",
            "Remote stream retry aborted",
        ));
    }
    if connection.connected() {
        if attempt == 1 {
            return Ok(());
        }
        return Err(error);
    }
    connection.wait_connected(signal).await
}
