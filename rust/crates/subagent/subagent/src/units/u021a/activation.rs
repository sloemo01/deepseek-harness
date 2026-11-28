//! Execution-period capacity slots, child serialization, and local output capture.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use dsh_core::events::EventEnvelope;
use dsh_core::ids::{SessionId, SessionLogOffset};
use dsh_prelude::tokio::sync::Mutex as AsyncMutex;

use crate::units::u021a::assistant_output::final_assistant_output;
use crate::units::u021a::error::{SubagentError, SubagentErrorCode};
use crate::units::u021a::lifecycle::epoch_stop_reason;
use crate::units::u021a::structured::StructuredAttachment;
use crate::units::u021a::types::{ActivationDelivery, Agent, SubagentResult, SubagentRunId};

/// Process-local capacity shared by every member of a subagent tree.
#[derive(Clone, Default)]
pub struct ActivationPool {
    slots: Arc<Mutex<HashSet<u64>>>,
    next_slot: Arc<AtomicU64>,
}

/// Idempotent reserved-slot release.
pub struct ActivationSlot {
    pool: Arc<Mutex<HashSet<u64>>>,
    slot: u64,
    released: std::sync::atomic::AtomicBool,
}

impl ActivationSlot {
    pub fn release(&self) {
        if self.released.swap(true, Ordering::SeqCst) {
            return;
        }
        self.pool
            .lock()
            .expect("activation pool poisoned")
            .remove(&self.slot);
    }
}

impl Drop for ActivationSlot {
    fn drop(&mut self) {
        self.release();
    }
}

impl ActivationPool {
    pub fn new() -> Self {
        Self::default()
    }

    /// Slots reserved by starting, resident, or stopping children.
    pub fn size(&self) -> usize {
        self.slots.lock().expect("activation pool poisoned").len()
    }

    /// Reserve before reconstruction; release also tolerates unpublished rollback.
    pub fn reserve(&self, capacity: u64) -> Result<ActivationSlot, SubagentError> {
        let mut slots = self.slots.lock().expect("activation pool poisoned");
        if slots.len() as u64 >= capacity {
            return Err(SubagentError::new(
                format!(
                    "subagent limit reached (active child limit: {capacity}); wait for an existing child to finish or complete this work with the current agents"
                ),
                SubagentErrorCode::ActivationLimitReached,
            ));
        }
        let slot = self.next_slot.fetch_add(1, Ordering::SeqCst);
        slots.insert(slot);
        drop(slots);
        Ok(ActivationSlot {
            pool: Arc::clone(&self.slots),
            slot,
            released: std::sync::atomic::AtomicBool::new(false),
        })
    }
}

/// Bookkeeping shared by one residency epoch for a local child or external execution.
#[derive(Debug, Clone)]
pub struct ActivationBase {
    pub child_id: SessionId,
    pub run_id: SubagentRunId,
    pub provider: String,
    pub root: Agent,
    pub ancestors: Vec<SessionId>,
    pub path: Option<String>,
    pub delivery: ActivationDelivery,
    pub accepted: bool,
}

/// Local residency state needed by result capture.
#[derive(Debug, Clone)]
pub struct LocalActivationState {
    pub base: ActivationBase,
    /// Exact live child Agent retained by this local residency epoch.
    pub agent: Agent,
    pub output_start: SessionLogOffset,
    pub structured: Option<StructuredAttachment>,
    /// Latest live failure not superseded by a later committed turn ending.
    pub failure_at: Option<SessionLogOffset>,
    pub omit_closing_text: bool,
}

/// External execution state marker. The owned run remains behind the provider trait
/// in the manager because heterogeneous handles are not cloneable.
#[derive(Debug, Clone)]
pub struct ExternalActivationState {
    pub base: ActivationBase,
}

/// One managed execution period.
#[derive(Debug, Clone)]
pub enum Activation {
    Local(LocalActivationState),
    External(ExternalActivationState),
}

impl Activation {
    pub fn base(&self) -> &ActivationBase {
        match self {
            Self::Local(local) => &local.base,
            Self::External(external) => &external.base,
        }
    }

    /// Read the live Agent retained by local execution, absent for an external run.
    pub fn agent(&self) -> Option<&Agent> {
        match self {
            Self::Local(local) => Some(&local.agent),
            Self::External(_) => None,
        }
    }

    /// Require local residency before accepting further input.
    pub fn require_local(&self) -> Result<&LocalActivationState, SubagentError> {
        match self {
            Self::Local(local) => Ok(local),
            Self::External(_) => Err(SubagentError::new(
                format!(
                    "subagent \"{}\" does not accept follow-up input",
                    self.base().child_id
                ),
                SubagentErrorCode::NotContinuable,
            )),
        }
    }
}

/// Capture local output and retain failures without a later committed turn ending.
pub fn capture_local_result(
    activation: &LocalActivationState,
    events: &[EventEnvelope],
) -> SubagentResult {
    let output = final_assistant_output(events).unwrap_or_default();
    let stop_reason = if activation.failure_at.is_none() {
        epoch_stop_reason(events)
    } else {
        crate::units::u021a::types::SubagentStopReason::Error
    };
    if let Some(structured) = &activation.structured {
        if let Some(value) = structured.captured() {
            return SubagentResult {
                output,
                structured: Some(value),
                diagnostic: None,
                stop_reason,
            };
        }
        if stop_reason == crate::units::u021a::types::SubagentStopReason::Completed {
            return SubagentResult {
                output,
                structured: None,
                diagnostic: None,
                stop_reason: crate::units::u021a::types::SubagentStopReason::Error,
            };
        }
    }
    SubagentResult {
        output,
        structured: None,
        diagnostic: None,
        stop_reason,
    }
}

/// Serialize each durable child's delivery, release, and disposal.
#[derive(Clone, Default)]
pub struct ChildLock {
    locks: Arc<Mutex<HashMap<SessionId, Arc<AsyncMutex<()>>>>>,
}

impl ChildLock {
    pub fn new() -> Self {
        Self::default()
    }

    /// Run `operation` after every previously queued operation for `childId`.
    pub async fn run<T, F, Fut>(&self, child_id: &SessionId, operation: F) -> T
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = T>,
    {
        let lock = {
            let mut locks = self.locks.lock().expect("child lock map poisoned");
            locks.entry(child_id.clone()).or_default().clone()
        };
        let _guard = lock.lock().await;
        operation().await
    }
}
