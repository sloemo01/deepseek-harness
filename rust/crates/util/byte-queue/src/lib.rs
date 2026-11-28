//! Byte-accounted asynchronous queues for process and stream ownership.
//!
//! `tokio::mpsc` bounds message count, while Harness protocol frames carry
//! caller-controlled payloads. This queue applies the resource bound to the
//! complete queued byte count and makes producers wait before enqueueing.

use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use tokio::sync::{Notify, mpsc};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteQueueError {
    /// One item can never fit in the queue, even when it is empty.
    Oversized { bytes: usize, capacity: usize },
    /// The receiving owner stopped consuming.
    Closed,
}

impl std::fmt::Display for ByteQueueError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Oversized { bytes, capacity } => write!(
                f,
                "queued item of {bytes} bytes exceeds the {capacity}-byte queue budget"
            ),
            Self::Closed => f.write_str("byte-bounded queue is closed"),
        }
    }
}

impl std::error::Error for ByteQueueError {}

struct SharedState {
    queued_bytes: Mutex<usize>,
    capacity: usize,
    drained: Notify,
    closed: AtomicBool,
}

impl SharedState {
    fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.drained.notify_waiters();
    }

    fn settle(&self, bytes: usize) {
        {
            let mut queued = self.queued_bytes.lock().unwrap();
            *queued = queued.saturating_sub(bytes);
        }
        self.drained.notify_waiters();
    }
}

/// Sending half of a byte-bounded FIFO queue.
pub struct ByteBoundedSender<T> {
    inner: mpsc::UnboundedSender<(T, usize)>,
    state: Arc<SharedState>,
}

impl<T> Clone for ByteBoundedSender<T> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            state: self.state.clone(),
        }
    }
}

impl<T> ByteBoundedSender<T> {
    /// Reserve `bytes`, wait while the queue is above budget, then enqueue.
    /// Bytes remain reserved until the receiver reports them settled.
    pub async fn send(&self, item: T, bytes: usize) -> Result<(), ByteQueueError> {
        if bytes > self.state.capacity {
            return Err(ByteQueueError::Oversized {
                bytes,
                capacity: self.state.capacity,
            });
        }
        loop {
            if self.state.closed.load(Ordering::SeqCst) {
                return Err(ByteQueueError::Closed);
            }
            let notified = self.state.drained.notified();
            tokio::pin!(notified);
            {
                let mut queued = self.state.queued_bytes.lock().unwrap();
                if *queued + bytes <= self.state.capacity {
                    *queued += bytes;
                    break;
                }
                // Register before dropping the budget lock so a concurrent
                // settle cannot be missed between the capacity check and await.
                notified.as_mut().enable();
            }
            notified.await;
        }
        if self.inner.send((item, bytes)).is_err() {
            self.state.settle(bytes);
            self.state.close();
            return Err(ByteQueueError::Closed);
        }
        Ok(())
    }

    pub fn queued_bytes(&self) -> usize {
        *self.state.queued_bytes.lock().unwrap()
    }

    pub fn close(&self) {
        self.state.close();
    }
}

/// Receiving half. The consumer settles each item only after its bytes have
/// left process memory (for example after a socket write completes).
pub struct ByteBoundedReceiver<T> {
    inner: mpsc::UnboundedReceiver<(T, usize)>,
    state: Arc<SharedState>,
}

impl<T> ByteBoundedReceiver<T> {
    pub async fn recv(&mut self) -> Option<(T, usize)> {
        self.inner.recv().await
    }

    pub fn settle(&self, bytes: usize) {
        self.state.settle(bytes);
    }

    pub fn close(&self) {
        self.state.close();
    }
}

impl<T> Drop for ByteBoundedReceiver<T> {
    fn drop(&mut self) {
        self.state.close();
    }
}

pub fn byte_bounded_channel<T>(capacity: usize) -> (ByteBoundedSender<T>, ByteBoundedReceiver<T>) {
    let (inner, receiver) = mpsc::unbounded_channel();
    let state = Arc::new(SharedState {
        queued_bytes: Mutex::new(0),
        capacity,
        drained: Notify::new(),
        closed: AtomicBool::new(false),
    });
    (
        ByteBoundedSender {
            inner,
            state: state.clone(),
        },
        ByteBoundedReceiver {
            inner: receiver,
            state,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn producer_waits_until_bytes_are_settled() {
        let (sender, mut receiver) = byte_bounded_channel::<Vec<u8>>(8);
        sender.send(vec![0; 6], 6).await.unwrap();
        let blocked = {
            let sender = sender.clone();
            tokio::spawn(async move { sender.send(vec![1; 4], 4).await })
        };
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(!blocked.is_finished());
        let (_, bytes) = receiver.recv().await.unwrap();
        receiver.settle(bytes);
        blocked.await.unwrap().unwrap();
        assert_eq!(sender.queued_bytes(), 4);
    }

    #[tokio::test]
    async fn oversized_and_closed_sends_fail_without_reserving_bytes() {
        let (sender, receiver) = byte_bounded_channel::<Vec<u8>>(4);
        assert_eq!(
            sender.send(vec![0; 5], 5).await,
            Err(ByteQueueError::Oversized {
                bytes: 5,
                capacity: 4
            })
        );
        drop(receiver);
        assert_eq!(
            sender.send(Vec::new(), 0).await,
            Err(ByteQueueError::Closed)
        );
        assert_eq!(sender.queued_bytes(), 0);
    }
}
