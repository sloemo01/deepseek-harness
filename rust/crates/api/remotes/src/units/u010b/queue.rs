//! Pull-driven queue bridging synchronous Host listeners to the Gateway stream.

use dsh_api_gateway::units::u001::host_events::{
    TypertRemoteEventDispatch, TypertRemoteEventFrame,
};
use dsh_api_gateway::units::u001::protocol::RemoteEventRejection;
use dsh_api_gateway::units::u001::types::CancelToken;
use futures::StreamExt;
use futures::stream::{self, BoxStream};
use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context as TaskContext, Poll};
use tokio::sync::Notify;

/// One queue owned by one registered event-source generation.
///
/// This mirrors `RemoteEventQueue` in the oracle: pushes after end fail, end
/// drains and rejects only undelivered waterfall invocations, and notifications
/// buffered behind that point are discarded rather than replayed.
#[derive(Debug)]
pub struct RemoteEventQueue {
    state: Mutex<QueueState>,
    notify: Notify,
}

#[derive(Debug, Default)]
struct QueueState {
    buffer: VecDeque<TypertRemoteEventDispatch>,
    done: bool,
}

impl Default for RemoteEventQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl RemoteEventQueue {
    /// Create a live queue.
    pub fn new() -> Self {
        Self {
            state: Mutex::new(QueueState::default()),
            notify: Notify::new(),
        }
    }

    /// Buffer one dispatch. Returns `false` after the source ended.
    pub fn push(&self, dispatch: TypertRemoteEventDispatch) -> bool {
        {
            let Ok(mut state) = self.state.lock() else {
                return false;
            };
            if state.done {
                return false;
            }
            state.buffer.push_back(dispatch);
        }
        // `notify_one` stores a permit when the single consumer is not yet
        // awaiting, so a push between the consumer's empty check and `.await`
        // cannot be missed.
        self.notify.notify_one();
        true
    }

    /// Buffer one notification.
    pub fn push_frame(&self, frame: TypertRemoteEventFrame) -> bool {
        self.push(TypertRemoteEventDispatch::Frame(frame))
    }

    /// End the source and reject every not-yet-yielded waterfall continuation.
    pub fn end(&self, rejection: RemoteEventRejection) {
        let drained = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            if state.done {
                return;
            }
            state.done = true;
            std::mem::take(&mut state.buffer)
        };
        for dispatch in drained {
            if let TypertRemoteEventDispatch::Invocation(mut invocation) = dispatch {
                invocation.continuation.reject(rejection.clone());
            }
        }
        self.notify.notify_one();
    }

    /// Whether the source has ended.
    pub fn is_done(&self) -> bool {
        self.state.lock().map(|state| state.done).unwrap_or(true)
    }

    fn pop(&self) -> Option<TypertRemoteEventDispatch> {
        self.state
            .lock()
            .ok()
            .and_then(|mut state| state.buffer.pop_front())
    }

    async fn next_dispatch(
        self: &Arc<Self>,
        signal: &CancelToken,
    ) -> Option<TypertRemoteEventDispatch> {
        loop {
            if self.is_done() || signal.is_cancelled() {
                return None;
            }
            if let Some(dispatch) = self.pop() {
                return Some(dispatch);
            }
            let notified = self.notify.notified();
            tokio::select! {
                () = signal.wait() => return None,
                () = notified => {}
            }
        }
    }
}

fn end_rejection(signal: &CancelToken) -> RemoteEventRejection {
    let message = if signal.is_cancelled() {
        signal
            .reason()
            .unwrap_or_else(|| "operation cancelled".to_owned())
    } else {
        "api-remotes: forwarded Remote event source ended".to_owned()
    };
    RemoteEventRejection {
        name: "Error".to_owned(),
        message,
        code: None,
        details: None,
    }
}

/// Stream returned to the Gateway for one source generation. Dropping the
/// stream is a native generator return: it ends pending queued waterfalls and
/// removes the Host listeners exactly once.
pub struct RemoteEventStream {
    inner: BoxStream<
        'static,
        Result<TypertRemoteEventDispatch, dsh_api_gateway::units::u001::error::RemoteFailure>,
    >,
    queue: Arc<RemoteEventQueue>,
    signal: CancelToken,
    cleanup: Option<Box<dyn FnOnce() + Send>>,
}

impl std::fmt::Debug for RemoteEventStream {
    fn fmt(&self, output: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        output
            .debug_struct("RemoteEventStream")
            .finish_non_exhaustive()
    }
}

impl RemoteEventStream {
    /// Create the pull stream and attach its cleanup owner.
    pub fn new(
        queue: Arc<RemoteEventQueue>,
        signal: CancelToken,
        cleanup: impl FnOnce() + Send + 'static,
    ) -> Self {
        let stream_queue = queue.clone();
        let stream_signal = signal.clone();
        let inner = stream::unfold(
            (stream_queue, stream_signal),
            |(queue, signal)| async move {
                queue
                    .next_dispatch(&signal)
                    .await
                    .map(|dispatch| (Ok(dispatch), (queue, signal)))
            },
        )
        .boxed();
        Self {
            inner,
            queue,
            signal,
            cleanup: Some(Box::new(cleanup)),
        }
    }

    fn finish(&mut self) {
        if self.cleanup.is_none() {
            return;
        }
        self.queue.end(end_rejection(&self.signal));
        if let Some(cleanup) = self.cleanup.take() {
            cleanup();
        }
    }
}

impl futures::Stream for RemoteEventStream {
    type Item =
        Result<TypertRemoteEventDispatch, dsh_api_gateway::units::u001::error::RemoteFailure>;

    fn poll_next(
        mut self: Pin<&mut Self>,
        context: &mut TaskContext<'_>,
    ) -> Poll<Option<Self::Item>> {
        let this = self.as_mut().get_mut();
        let result = Pin::new(&mut this.inner).poll_next(context);
        if matches!(result, Poll::Ready(None)) {
            this.finish();
        }
        result
    }
}

impl Drop for RemoteEventStream {
    fn drop(&mut self) {
        self.finish();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_api_gateway::units::u001::host_events::{
        RemoteEventContinuation, TypertRemoteEventInvocation,
    };
    use serde_json::Map;

    #[tokio::test]
    async fn end_rejects_buffered_invocations_and_closes_the_queue() {
        let queue = RemoteEventQueue::new();
        let (continuation, receiver) = RemoteEventContinuation::channel();
        assert!(queue.push(TypertRemoteEventDispatch::Invocation(
            TypertRemoteEventInvocation {
                event: "approval/request".to_owned(),
                request: Map::new(),
                agent_id: "agent-1".to_owned(),
                signal: None,
                context_released: CancelToken::new(),
                continuation,
            },
        )));
        queue.end(RemoteEventRejection {
            name: "Error".to_owned(),
            message: "ended".to_owned(),
            code: None,
            details: None,
        });
        let rejection = receiver.await.unwrap().unwrap_err();
        assert_eq!(rejection.message, "ended");
        assert!(!queue.push_frame(TypertRemoteEventFrame {
            event: "commands/change".to_owned(),
            args: Vec::new(),
            resources: None,
        }));
    }
}
