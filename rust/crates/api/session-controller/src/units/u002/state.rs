//! Passive Session state reads and quiescence waits.

use crate::units::u002::error::{RemoteError, RemoteResult};
use crate::units::u002::lifecycle::CancellationToken;
use crate::units::u002::wire::{
    DEFAULT_MAX_MESSAGES, SessionPendingInput, SessionQueuedItem, SessionState, SessionWaitOutput,
    SessionWaitReason, SessionWaitValue,
};
use dsh_prelude::async_trait;
use dsh_prelude::serde_json::Value;
use dsh_prelude::tokio::time::{sleep, timeout};
use std::time::Duration;

/// Default Session wait deadline.
pub const DEFAULT_WAIT_TIMEOUT_MS: u64 = 30_000;
/// Maximum timer delay accepted by the JavaScript oracle (`2^31 - 1`).
pub const MAX_TIMER_DELAY_MS: u64 = 2_147_483_647;

/// Choose the next wait action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WaitAction {
    InputRequired,
    Continue,
    Idle,
    CheckIdle,
}

/// State-machine decision extracted directly from the oracle.
pub fn compute_wait_action(state: &SessionState) -> WaitAction {
    if !state.pending_input.is_empty() {
        WaitAction::InputRequired
    } else if state.running {
        WaitAction::Continue
    } else if !state.active {
        WaitAction::Idle
    } else {
        WaitAction::CheckIdle
    }
}

/// Validate wait bounds before starting any read.
pub fn validate_wait_bounds(
    timeout_ms: Option<u64>,
    after_seq: Option<i64>,
    max_messages: Option<usize>,
) -> RemoteResult<(u64, i64, usize)> {
    let timeout_ms = timeout_ms.unwrap_or(DEFAULT_WAIT_TIMEOUT_MS);
    let after_seq = after_seq.unwrap_or(-1);
    let max_messages = max_messages.unwrap_or(DEFAULT_MAX_MESSAGES);
    if after_seq < -1 {
        return Err(RemoteError::bad_request(
            "afterSeq must be an integer greater than or equal to -1",
        ));
    }
    if max_messages == 0 {
        return Err(RemoteError::bad_request(
            "maxMessages must be a positive safe integer",
        ));
    }
    if timeout_ms == 0 || timeout_ms > MAX_TIMER_DELAY_MS {
        return Err(RemoteError::bad_request(
            "timeoutMs must be a positive supported timer delay",
        ));
    }
    Ok((timeout_ms, after_seq, max_messages))
}

/// Convert Agent inbox messages to their passive queue wire form.
///
/// `next_turn` items are queued. `next_step` items are steering when authored
/// by a user and context otherwise. `rpc_id` is carried only for user RPC input.
pub fn queue_items(
    next_turn: impl IntoIterator<Item = QueueMessage>,
    next_step: impl IntoIterator<Item = QueueMessage>,
) -> Vec<SessionQueuedItem> {
    fn item(
        message: QueueMessage,
        placement: crate::units::u002::wire::QueuePlacement,
    ) -> SessionQueuedItem {
        SessionQueuedItem {
            id: message.id,
            placement,
            rpc_id: if message.user_authored {
                message.rpc_id
            } else {
                None
            },
            content: message.content,
        }
    }
    let mut items: Vec<_> = next_turn
        .into_iter()
        .map(|message| item(message, crate::units::u002::wire::QueuePlacement::Queued))
        .collect();
    items.extend(next_step.into_iter().map(|message| {
        let placement = if message.user_authored {
            crate::units::u002::wire::QueuePlacement::Steering
        } else {
            crate::units::u002::wire::QueuePlacement::Context
        };
        item(message, placement)
    }));
    items
}

/// Minimal message facts needed for queue projection.
#[derive(Debug, Clone, PartialEq)]
pub struct QueueMessage {
    pub id: String,
    pub user_authored: bool,
    pub rpc_id: Option<String>,
    pub content: Vec<Value>,
}

/// Narrow runtime seam for passive state operations.
///
/// Integration point: the Agent/Session-query units implement this facade. It
/// must preserve the oracle's live-over-cold read redirection: if a Session
/// attaches during a cold read, the next sample comes from the live Agent.
#[async_trait]
pub trait SessionStateRuntime: Send + Sync {
    /// Read one complete passive state.
    async fn read_state(
        &self,
        session_id: &str,
        cancel: &CancellationToken,
    ) -> RemoteResult<SessionState>;
    /// Wait until the live Agent reaches quiescence or any Session/Agent
    /// invalidation occurs. Returning early is safe because the caller rechecks
    /// identity and state; sleeping forever is not.
    async fn wait_for_idle_or_state_change(
        &self,
        session_id: &str,
        cancel: &CancellationToken,
    ) -> RemoteResult<()>;
    /// Read newest-first committed assistant output through a stopping cursor.
    async fn assistant_output(
        &self,
        session_id: &str,
        after_seq: i64,
        through_seq: i64,
        max_messages: usize,
        cancel: &CancellationToken,
    ) -> RemoteResult<SessionWaitOutput>;
}

/// Reads and waits without activating or cancelling Session execution.
pub struct StateController<R> {
    runtime: R,
}

impl<R: SessionStateRuntime> StateController<R> {
    /// Create a controller over the integrated runtime seam.
    pub fn new(runtime: R) -> Self {
        Self { runtime }
    }

    /// Read passive execution and pending-input state.
    pub async fn state(
        &self,
        session_id: &str,
        cancel: &CancellationToken,
    ) -> RemoteResult<SessionState> {
        self.runtime.read_state(session_id, cancel).await
    }

    /// Wait for quiescence, pending input, or the deadline without cancelling execution.
    pub async fn wait(
        &self,
        session_id: &str,
        timeout_ms: Option<u64>,
        after_seq: Option<i64>,
        max_messages: Option<usize>,
        cancel: &CancellationToken,
    ) -> RemoteResult<SessionWaitValue> {
        let (timeout_ms, after_seq, max_messages) =
            validate_wait_bounds(timeout_ms, after_seq, max_messages)?;
        let deadline = Duration::from_millis(timeout_ms);
        let started = std::time::Instant::now();
        let mut current_state: Option<SessionState> = None;
        let mut reason = SessionWaitReason::Timeout;
        loop {
            cancel.check()?;
            if started.elapsed() >= deadline {
                break;
            }
            let remaining = deadline.saturating_sub(started.elapsed());
            let read = timeout(remaining, self.runtime.read_state(session_id, cancel)).await;
            let state = match read {
                Ok(Ok(state)) => state,
                Ok(Err(error)) => return Err(error),
                Err(_) => break,
            };
            current_state = Some(state.clone());
            match compute_wait_action(&state) {
                WaitAction::InputRequired => {
                    reason = SessionWaitReason::InputRequired;
                    break;
                }
                WaitAction::Idle => {
                    reason = SessionWaitReason::Idle;
                    break;
                }
                WaitAction::Continue => {
                    // The oracle refreshes pending remote input on a one-second
                    // interval even when no durable event invalidates the listener.
                    let refresh =
                        Duration::from_secs(1).min(deadline.saturating_sub(started.elapsed()));
                    if refresh.is_zero() {
                        break;
                    }
                    sleep(refresh).await;
                }
                WaitAction::CheckIdle => {
                    let remaining = deadline.saturating_sub(started.elapsed());
                    if remaining.is_zero() {
                        break;
                    }
                    match timeout(
                        remaining,
                        self.runtime
                            .wait_for_idle_or_state_change(session_id, cancel),
                    )
                    .await
                    {
                        Ok(Ok(())) => {
                            reason = SessionWaitReason::Idle;
                            break;
                        }
                        Ok(Err(error)) => return Err(error),
                        Err(_) => break,
                    }
                }
            }
        }
        cancel.check()?;
        let Some(state) = current_state else {
            return Err(RemoteError::new(
                "session/wait-timeout",
                "No Session state arrived before the wait deadline",
                dsh_prelude::serde_json::json!({}),
            ));
        };
        let output = self
            .runtime
            .assistant_output(session_id, after_seq, state.cursor, max_messages, cancel)
            .await?;
        Ok(SessionWaitValue {
            reason,
            state,
            output,
        })
    }
}

/// Classify one pending Remote event exactly as the Host state endpoint does.
pub fn pending_input_kind(event_name: &str) -> SessionPendingInput {
    match event_name {
        "approval/request" => SessionPendingInput::Approval,
        "user-questions/request" => SessionPendingInput::Question,
        _ => SessionPendingInput::Other,
    }
}
