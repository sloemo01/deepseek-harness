//! Bounded single-consumer uplink queues used by multiplexed streams.
//!
//! The queue accounts complete encoded frames, not just application payloads,
//! matching the TypeScript carrier. Overflow and an item after half-close are
//! protocol violations that fail the logical stream rather than dropping data.

use crate::units::u001::error::RemoteFailure;
use crate::units::u001::types::CancelToken;
use dsh_prelude::serde_json::Value;
use std::collections::VecDeque;
use std::fmt;
use std::sync::{Arc, Mutex};
use tokio::sync::Notify;

#[derive(Debug)]
struct Entry {
    value: Option<Value>,
    bytes: usize,
}

#[derive(Debug)]
struct State {
    queue: VecDeque<Entry>,
    bytes: usize,
    ended: bool,
    closed: bool,
    taken: bool,
    failure: Option<RemoteFailure>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            queue: VecDeque::new(),
            bytes: 0,
            ended: false,
            closed: false,
            taken: false,
            failure: None,
        }
    }
}

/// Bounded single-consumer uplink queue of one logical stream.
#[derive(Clone)]
pub struct UplinkInbox {
    state: Arc<Mutex<State>>,
    notify: Arc<Notify>,
    max_bytes: usize,
    endpoint: String,
    on_violation: Arc<dyn Fn(RemoteFailure) + Send + Sync>,
    cancellation: CancelToken,
}

impl fmt::Debug for UplinkInbox {
    fn fmt(&self, output: &mut fmt::Formatter<'_>) -> fmt::Result {
        output
            .debug_struct("UplinkInbox")
            .field("max_bytes", &self.max_bytes)
            .field("endpoint", &self.endpoint)
            .finish_non_exhaustive()
    }
}

impl UplinkInbox {
    /// Construct an empty bounded inbox.
    pub fn new(
        max_bytes: usize,
        endpoint: impl Into<String>,
        cancellation: CancelToken,
        on_violation: impl Fn(RemoteFailure) + Send + Sync + 'static,
    ) -> Self {
        Self {
            state: Arc::new(Mutex::new(State::default())),
            notify: Arc::new(Notify::new()),
            max_bytes,
            endpoint: endpoint.into(),
            on_violation: Arc::new(on_violation),
            cancellation,
        }
    }

    /// Push one decoded item and the byte length of its complete encoded frame.
    pub fn push(&self, value: Option<Value>, frame_bytes: usize) {
        let violation = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            if state.failure.is_some() || state.closed {
                return;
            }
            if state.ended {
                let error = uplink_violation(
                    "gateway/protocol",
                    "api gateway: Remote stream uplink item after end".to_owned(),
                    &self.endpoint,
                );
                state.failure = Some(error.clone());
                state.queue.clear();
                state.bytes = 0;
                Some(error)
            } else if state.bytes + frame_bytes > self.max_bytes {
                let error = uplink_violation(
                    "gateway/uplink-overflow",
                    format!(
                        "api gateway: Remote stream uplink exceeded {} buffered bytes",
                        self.max_bytes
                    ),
                    &self.endpoint,
                );
                state.failure = Some(error.clone());
                state.queue.clear();
                state.bytes = 0;
                Some(error)
            } else {
                state.queue.push_back(Entry {
                    value,
                    bytes: frame_bytes,
                });
                state.bytes += frame_bytes;
                None
            }
        };
        self.notify.notify_one();
        if let Some(error) = violation {
            (self.on_violation)(error);
        }
    }

    /// Client half-close; idempotent.
    pub fn end(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.ended = true;
        }
        self.notify.notify_one();
    }

    /// Fail the queue with a boundary violation and notify the logical-stream
    /// owner. This is the same terminal path used for overflow and item-after-end;
    /// codec failures use it so the downlink receives the exact Remote failure.
    pub fn violate(&self, error: RemoteFailure) {
        let should_notify = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            if state.failure.is_none() {
                state.failure = Some(error.clone());
                state.queue.clear();
                state.bytes = 0;
                true
            } else {
                false
            }
        };
        self.notify.notify_one();
        if should_notify {
            (self.on_violation)(error);
        }
    }

    /// End the consumer's next read with `error`; idempotent and drops buffered items.
    pub fn fail(&self, error: RemoteFailure) {
        if let Ok(mut state) = self.state.lock() {
            if state.failure.is_none() {
                state.failure = Some(error);
            }
            state.queue.clear();
            state.bytes = 0;
        }
        self.notify.notify_one();
    }

    /// Consumer stopped reading: later items are dropped and a pending read ends.
    pub fn close(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.closed = true;
            state.queue.clear();
            state.bytes = 0;
        }
        self.notify.notify_one();
    }

    /// Mark the single consumer as taken. Returns false on a second consumer.
    pub fn take(&self) -> bool {
        let Ok(mut state) = self.state.lock() else {
            return false;
        };
        if state.taken {
            return false;
        }
        state.taken = true;
        true
    }

    /// Take the next queued item, waiting for one. Ends after `end` or `close`,
    /// and fails after overflow/protocol violations or logical-stream cancellation.
    pub async fn next(&self) -> Result<Option<Option<Value>>, RemoteFailure> {
        loop {
            if self.cancellation.is_cancelled() {
                return Err(RemoteFailure::new(
                    "gateway/cancelled",
                    format!("Remote invocation {:?} was aborted", self.endpoint),
                ));
            }
            enum Step {
                Item(Option<Value>),
                End,
                Fail(RemoteFailure),
                Wait,
            }
            let step = {
                let Ok(mut state) = self.state.lock() else {
                    return Err(RemoteFailure::new(
                        "gateway/internal",
                        "api gateway: uplink state poisoned",
                    ));
                };
                if state.closed {
                    Step::End
                } else if let Some(entry) = state.queue.pop_front() {
                    state.bytes = state.bytes.saturating_sub(entry.bytes);
                    Step::Item(entry.value)
                } else if let Some(error) = &state.failure {
                    Step::Fail(error.clone())
                } else if state.ended {
                    Step::End
                } else {
                    Step::Wait
                }
            };
            match step {
                Step::Item(value) => return Ok(Some(value)),
                Step::End => return Ok(None),
                Step::Fail(error) => return Err(error),
                Step::Wait => {
                    tokio::select! {
                        _ = self.notify.notified() => {}
                        _ = self.cancellation.wait() => {}
                    }
                }
            }
        }
    }
}

impl Drop for UplinkInbox {
    fn drop(&mut self) {
        // Dropping the final handle closes the queue. Clones share state, so
        // count strong references excluding this handle.
        if Arc::strong_count(&self.state) == 1 {
            self.close();
        }
    }
}

fn uplink_violation(code: &str, message: String, endpoint: &str) -> RemoteFailure {
    let mut details = dsh_prelude::serde_json::Map::new();
    details.insert(
        "endpoint".to_owned(),
        dsh_prelude::serde_json::Value::String(endpoint.to_owned()),
    );
    RemoteFailure::with_details(code, message, details)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn bounded_inbox_preserves_order_and_half_close() {
        let token = CancelToken::new();
        let inbox = UplinkInbox::new(100, "test/stream", token, |_| {});
        inbox.push(Some(dsh_prelude::serde_json::json!(1)), 10);
        inbox.push(None, 10);
        inbox.end();
        assert_eq!(
            inbox.next().await.unwrap(),
            Some(Some(dsh_prelude::serde_json::json!(1)))
        );
        assert_eq!(inbox.next().await.unwrap(), Some(None));
        assert_eq!(inbox.next().await.unwrap(), None);
    }
}
