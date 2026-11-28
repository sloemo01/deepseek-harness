//! Subagent activation manager: startup admission, capacity, messaging,
//! settlement, interruption, and exact-activation disposal.
//!
//! The Agent/Session implementation plugs in through [`LocalAgentRuntime`].
//! All ownership, ordering, authorization, result, and teardown rules in the
//! oracle manager are implemented here rather than inside that adapter.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use dsh_prelude::async_trait;
use dsh_prelude::futures;
use dsh_prelude::futures::future::{BoxFuture, FutureExt};
use dsh_prelude::serde_json::{self, Value};
use dsh_prelude::tokio::{
    self,
    sync::{Mutex, Notify},
};
use dsh_prelude::uuid;

use super::names::{
    ROOT_AGENT_NAME, SiblingNameReservations, agent_address, join_agent_path, parent_agent_path,
};
use crate::units::u021d::projection::SubagentDescriptorData;
use crate::units::u021d::structured::StructuredCapture;
use crate::units::u021d::types::{
    AgentRef, AgentStatus, CancellationToken, ContentBlock, ContinuableCreateRequest,
    ContinuableCreateSpec, MessageId, ObjectJsonSchema, ResolvedSubagentStartRequest, SessionEvent,
    SessionId, SubagentActivation, SubagentActivationSpec, SubagentCapacity, SubagentError,
    SubagentErrorCode, SubagentInterruptAuthority, SubagentMemberNames, SubagentResult,
    SubagentResultDelivery, SubagentRun, SubagentRunEndInfo, SubagentRunInfo, SubagentRunResult,
    SubagentStopReason, subagent_run_id,
};

/// Inbox destination for child delivery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubagentDelivery {
    Queue,
    Steer,
}

/// Process-local capacity shared by every member of a subagent tree.
#[derive(Debug)]
pub struct ActivationPool {
    slots: AtomicUsize,
}

impl Default for ActivationPool {
    fn default() -> Self {
        Self {
            slots: AtomicUsize::new(0),
        }
    }
}

impl ActivationPool {
    pub fn size(&self) -> usize {
        self.slots.load(Ordering::SeqCst)
    }

    /// Reserve before reconstruction; release is idempotent and also happens on drop.
    pub fn reserve(self: &Arc<Self>, capacity: usize) -> SubagentResult<ActivationSlot> {
        loop {
            let size = self.slots.load(Ordering::SeqCst);
            if size >= capacity {
                return Err(SubagentError::new(
                    format!(
                        "subagent limit reached (active child limit: {capacity}); wait for an existing child to finish or complete this work with the current agents"
                    ),
                    SubagentErrorCode::ActivationLimitReached,
                ));
            }
            if self
                .slots
                .compare_exchange(size, size + 1, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                return Ok(ActivationSlot {
                    pool: self.clone(),
                    released: AtomicBool::new(false),
                });
            }
        }
    }
}

/// One held activation slot.
#[derive(Debug)]
pub struct ActivationSlot {
    pool: Arc<ActivationPool>,
    released: AtomicBool,
}

impl ActivationSlot {
    pub fn release(&self) {
        if !self.released.swap(true, Ordering::SeqCst) {
            self.pool.slots.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

impl Drop for ActivationSlot {
    fn drop(&mut self) {
        if !self.released.swap(true, Ordering::SeqCst) {
            self.pool.slots.fetch_sub(1, Ordering::SeqCst);
        }
    }
}

/// Serialize each durable child's delivery, release, and disposal.
#[derive(Default)]
pub struct ChildLock {
    locks: Mutex<HashMap<SessionId, Arc<Mutex<()>>>>,
}

impl ChildLock {
    pub async fn run<T, F>(&self, child_id: &str, operation: F) -> T
    where
        F: Future<Output = T>,
    {
        let lock = {
            let mut locks = self.locks.lock().await;
            locks.entry(child_id.to_owned()).or_default().clone()
        };
        let _guard = lock.lock().await;
        operation.await
    }
}

use std::future::Future;

/// Cloneable one-shot result cell used for activation results and close transactions.
pub struct ResultCell<T: Clone + Send + Sync + 'static> {
    sender: tokio::sync::watch::Sender<Option<T>>,
    receiver: tokio::sync::watch::Receiver<Option<T>>,
}

impl<T: Clone + Send + Sync + 'static> Default for ResultCell<T> {
    fn default() -> Self {
        let (sender, receiver) = tokio::sync::watch::channel(None);
        Self { sender, receiver }
    }
}

impl<T: Clone + Send + Sync + 'static> ResultCell<T> {
    pub fn set(&self, value: T) -> bool {
        if self.receiver.borrow().is_some() {
            return false;
        }
        self.sender.send_replace(Some(value));
        true
    }

    pub async fn set_async(&self, value: T) -> bool {
        self.set(value)
    }

    pub async fn wait(&self) -> T {
        let mut receiver = self.receiver.clone();
        loop {
            if let Some(value) = receiver.borrow().clone() {
                return value;
            }
            if receiver.changed().await.is_err() {
                // The sender is owned by this cell, so this is unreachable while
                // the cell is alive; keep a non-panicking fallback for teardown.
                tokio::task::yield_now().await;
            }
        }
    }
}

/// Canonical selection of a child's final assistant output.
#[derive(Default)]
pub struct AssistantOutputFold {
    message: Option<Vec<ContentBlock>>,
    partial: Vec<String>,
}

fn join_assistant_stream_text(stream: &Value) -> String {
    let mut parts = String::new();
    let Some(records) = stream.as_array() else {
        return parts;
    };
    for record in records {
        match record.get("type").and_then(Value::as_str) {
            Some("text-chunks") => {
                if let Some(texts) = record.get("texts").and_then(Value::as_array) {
                    for text in texts.iter().filter_map(Value::as_str) {
                        parts.push_str(text);
                    }
                }
            }
            Some("chunk") => {
                let chunk = record.get("chunk");
                if chunk
                    .and_then(|chunk| chunk.get("type"))
                    .and_then(Value::as_str)
                    == Some("text-delta")
                {
                    if let Some(text) = chunk
                        .and_then(|chunk| chunk.get("text"))
                        .and_then(Value::as_str)
                    {
                        parts.push_str(text);
                    }
                }
            }
            _ => {}
        }
    }
    parts
}

impl AssistantOutputFold {
    pub fn push(&mut self, event: &SessionEvent) {
        if event.kind == "assistant/message" {
            if let Some(content) = event
                .data
                .pointer("/message/content")
                .and_then(Value::as_array)
                .filter(|content| !content.is_empty())
            {
                self.message = Some(content.clone());
            }
        }
        if event.kind == "assistant/message" || event.kind == "assistant/attempt" {
            self.push_text(&join_assistant_stream_text(
                &event.data.get("stream").cloned().unwrap_or(Value::Null),
            ));
        }
    }

    pub fn push_text(&mut self, text: &str) {
        if !text.is_empty() {
            self.partial.push(text.to_owned());
        }
    }

    pub fn collect(&self) -> Option<Vec<ContentBlock>> {
        if let Some(message) = &self.message {
            return Some(message.clone());
        }
        let text = self.partial.concat();
        if text.is_empty() {
            None
        } else {
            Some(vec![serde_json::json!({"type":"text","text":text})])
        }
    }
}

/// Apply the selection rule to one complete child-owned event suffix.
pub fn final_assistant_output(events: &[SessionEvent]) -> Option<Vec<ContentBlock>> {
    let mut fold = AssistantOutputFold::default();
    for event in events {
        fold.push(event);
    }
    fold.collect()
}

/// Fold consumed-work accounting from the oracle Agent package.
fn fold_consumed_work(events: &[SessionEvent]) -> (Option<SessionEvent>, bool) {
    let mut stepped = HashSet::new();
    let mut claimed = HashSet::new();
    let mut open = None::<u64>;
    let mut end = None::<SessionEvent>;
    let mut dropped_unrun = false;
    for event in events {
        match event.kind.as_str() {
            "turn/start" => open = event.data.get("turn").and_then(Value::as_u64),
            "step/start" => {
                if let Some(turn) = event.data.get("turn").and_then(Value::as_u64) {
                    stepped.insert(turn);
                }
            }
            "agent/inbox/spliced" => {
                if event.data.get("removedCount").is_none() {
                    continue;
                }
                let inserted_len = event
                    .data
                    .get("inserted")
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len);
                if event.data.get("outcome").and_then(Value::as_str) == Some("canceled") {
                    dropped_unrun |= inserted_len == 0;
                } else if let Some(turn) = open {
                    claimed.insert(turn);
                }
            }
            "turn/end" => {
                let Some(turn) = event.data.get("turn").and_then(Value::as_u64) else {
                    continue;
                };
                open = None;
                let reason = event
                    .data
                    .pointer("/reason/kind")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let accounts_for_claim = reason != "completed";
                if stepped.remove(&turn) || (claimed.remove(&turn) && accounts_for_claim) {
                    end = Some(event.clone());
                    dropped_unrun = false;
                }
            }
            _ => {}
        }
    }
    (end, dropped_unrun)
}

/// Terminal stop reason of one epoch-owned event suffix.
pub fn epoch_stop_reason(events: &[SessionEvent]) -> SubagentStopReason {
    let (end, dropped_unrun) = fold_consumed_work(events);
    match end
        .as_ref()
        .and_then(|event| event.data.pointer("/reason/kind"))
        .and_then(Value::as_str)
    {
        Some("max-tokens") => SubagentStopReason::max_tokens(),
        Some("aborted") | Some("interrupted") => SubagentStopReason::aborted(),
        Some("error") => SubagentStopReason::error(),
        Some("blocked") => SubagentStopReason::refusal(),
        None | Some("completed") => {
            if dropped_unrun {
                SubagentStopReason::aborted()
            } else {
                SubagentStopReason::completed()
            }
        }
        Some(_) => SubagentStopReason::error(),
    }
}

/// Local Agent handle supplied by the Agent runtime integration.
#[async_trait]
pub trait LocalChildHandle: Send + Sync {
    fn agent(&self) -> AgentRef;
    async fn dispose(&self) -> SubagentResult<()>;
    async fn when_idle(&self);
    fn cancel(&self, keep_inbox: bool);
    fn followup(&self, content: Vec<ContentBlock>, source: Value) -> MessageId;
    fn steer(&self, content: Vec<ContentBlock>, source: Value) -> MessageId;
    fn inbox_next_turn_len(&self) -> usize;
    fn inbox_next_step_len(&self) -> usize;
    fn snapshot_events_from(&self, offset: usize) -> Vec<SessionEvent>;
}

/// Creation parameters for a fresh local child.
#[derive(Clone, Debug)]
pub struct LocalChildCreate {
    pub child_id: SessionId,
    pub cwd: String,
    pub parent: AgentRef,
    pub seed: Option<Vec<SessionEvent>>,
    pub inherited_event_count: usize,
    pub agent_options: Option<Value>,
    pub agent_preset: Option<String>,
    pub output_schema: Option<ObjectJsonSchema>,
    pub descriptor: Value,
    pub signal: CancellationToken,
}

/// Agent-runtime integration seam used by the manager.
#[async_trait]
pub trait LocalAgentRuntime: Send + Sync {
    async fn create(&self, request: LocalChildCreate) -> SubagentResult<Arc<dyn LocalChildHandle>>;
    async fn resume(
        &self,
        _child_id: SessionId,
        _agent_options: Option<Value>,
        _signal: CancellationToken,
    ) -> SubagentResult<Arc<dyn LocalChildHandle>> {
        Err(SubagentError::new(
            "continuable subagents require the agent runtime",
            SubagentErrorCode::ContinuationUnavailable,
        ))
    }
}

/// Lifecycle publication owned by the service layer.
pub trait ManagerLifecycleSink: Send + Sync {
    fn emit_start(&self, info: SubagentRunInfo, root: AgentRef);
    fn emit_end(&self, info: SubagentRunEndInfo, root: AgentRef);
}

/// Parent catalog admission owned by the Session projection/persistence integration.
pub trait ManagerCatalog: Send + Sync {
    fn committed_names(&self, parent: &AgentRef) -> HashSet<String>;
    fn commit_continuable_child(
        &self,
        parent: &AgentRef,
        child_id: &SessionId,
        label: &str,
        name: &str,
    ) -> SubagentResult<()>;
    fn commit_external_child(
        &self,
        parent: &AgentRef,
        child_id: &SessionId,
        label: &str,
        name: &str,
    ) -> SubagentResult<()>;
}

/// Delivery of a terminal settlement notice to the durable direct parent.
pub trait SettlementNotifier: Send + Sync {
    fn notify(
        &self,
        parent: &AgentRef,
        child_id: &SessionId,
        child_name: &str,
        result: &SubagentRunResult,
        local: bool,
        omit_closing_text: bool,
        closing: bool,
    );
}

struct NoopLifecycle;
impl ManagerLifecycleSink for NoopLifecycle {
    fn emit_start(&self, _info: SubagentRunInfo, _root: AgentRef) {}
    fn emit_end(&self, _info: SubagentRunEndInfo, _root: AgentRef) {}
}

struct NoopCatalog;
impl ManagerCatalog for NoopCatalog {
    fn committed_names(&self, _parent: &AgentRef) -> HashSet<String> {
        HashSet::new()
    }
    fn commit_continuable_child(
        &self,
        _parent: &AgentRef,
        _child_id: &SessionId,
        _label: &str,
        _name: &str,
    ) -> SubagentResult<()> {
        Ok(())
    }
    fn commit_external_child(
        &self,
        _parent: &AgentRef,
        _child_id: &SessionId,
        _label: &str,
        _name: &str,
    ) -> SubagentResult<()> {
        Ok(())
    }
}

struct NoopNotifier;
impl SettlementNotifier for NoopNotifier {
    fn notify(
        &self,
        _parent: &AgentRef,
        _child_id: &SessionId,
        _child_name: &str,
        _result: &SubagentRunResult,
        _local: bool,
        _omit_closing_text: bool,
        _closing: bool,
    ) {
    }
}

enum ActivationResource {
    Local {
        handle: Arc<dyn LocalChildHandle>,
        output_start: usize,
        structured: Option<Arc<Mutex<StructuredCapture>>>,
        failure_at: Mutex<Option<usize>>,
        omit_closing_text: AtomicBool,
    },
    External {
        run: Arc<dyn SubagentRun>,
        controller: CancellationToken,
    },
}

/// One managed execution period with its provider-specific resources.
pub struct Activation {
    slot: ActivationSlot,
    pub child_id: SessionId,
    pub run_id: String,
    pub provider: String,
    pub root: AgentRef,
    pub ancestors: Vec<SessionId>,
    pub path: Option<String>,
    pub delivery: SubagentResultDelivery,
    result: Arc<ResultCell<SubagentResult<SubagentRunResult>>>,
    closing: Mutex<Option<SharedClose>>,
    accepted: AtomicBool,
    resource: ActivationResource,
}

type SharedClose = futures::future::Shared<BoxFuture<'static, SubagentResult<()>>>;

impl Activation {
    pub fn is_local(&self) -> bool {
        matches!(self.resource, ActivationResource::Local { .. })
    }

    fn local_handle(&self) -> SubagentResult<Arc<dyn LocalChildHandle>> {
        match &self.resource {
            ActivationResource::Local { handle, .. } => Ok(handle.clone()),
            ActivationResource::External { .. } => Err(SubagentError::new(
                format!(
                    "subagent \"{}\" does not accept follow-up input",
                    self.child_id
                ),
                SubagentErrorCode::NotContinuable,
            )),
        }
    }

    fn run_info(&self) -> SubagentRunInfo {
        SubagentRunInfo {
            run_id: self.run_id.clone(),
            provider: self.provider.clone(),
            parent_session_id: self.ancestors.last().cloned().unwrap_or_default(),
            id: self.child_id.clone(),
            local: self.is_local(),
        }
    }

    fn result_future(
        &self,
    ) -> futures::future::Shared<BoxFuture<'static, SubagentResult<SubagentRunResult>>> {
        let result = self.result.clone();
        let future: BoxFuture<'static, SubagentResult<SubagentRunResult>> =
            Box::pin(async move { result.wait().await });
        future.shared()
    }
}

/// Inputs supplied by the service layer at manager construction.
pub struct SubagentManagerParts {
    pub lifecycle: Arc<dyn ManagerLifecycleSink>,
    pub catalog: Arc<dyn ManagerCatalog>,
    pub notifier: Arc<dyn SettlementNotifier>,
    pub local_runtime: Option<Arc<dyn LocalAgentRuntime>>,
    pub max_active_subagents: Arc<dyn Fn() -> usize + Send + Sync>,
}

impl Default for SubagentManagerParts {
    fn default() -> Self {
        Self {
            lifecycle: Arc::new(NoopLifecycle),
            catalog: Arc::new(NoopCatalog),
            notifier: Arc::new(NoopNotifier),
            local_runtime: None,
            max_active_subagents: Arc::new(|| 8),
        }
    }
}

/// Owns subagent requests and the resources of every live activation.
pub struct SubagentManager {
    resident: Mutex<HashMap<SessionId, Arc<Activation>>>,
    root_pools: Mutex<HashMap<SessionId, Arc<ActivationPool>>>,
    live_agents: Mutex<HashMap<SessionId, AgentRef>>,
    closing_roots: Mutex<HashSet<SessionId>>,
    materializations: Mutex<HashMap<usize, (SessionId, CancellationToken, Arc<Notify>)>>,
    next_materialization: AtomicUsize,
    locks: ChildLock,
    names: SiblingNameReservations<AgentRef>,
    draining: AtomicBool,
    lifecycle: Arc<dyn ManagerLifecycleSink>,
    catalog: Arc<dyn ManagerCatalog>,
    notifier: Arc<dyn SettlementNotifier>,
    local_runtime: Option<Arc<dyn LocalAgentRuntime>>,
    max_active_subagents: Arc<dyn Fn() -> usize + Send + Sync>,
}

impl SubagentManager {
    pub fn new(parts: SubagentManagerParts) -> Arc<Self> {
        Arc::new(Self {
            resident: Mutex::new(HashMap::new()),
            root_pools: Mutex::new(HashMap::new()),
            live_agents: Mutex::new(HashMap::new()),
            closing_roots: Mutex::new(HashSet::new()),
            materializations: Mutex::new(HashMap::new()),
            next_materialization: AtomicUsize::new(0),
            locks: ChildLock::default(),
            names: SiblingNameReservations::new(),
            draining: AtomicBool::new(false),
            lifecycle: parts.lifecycle,
            catalog: parts.catalog,
            notifier: parts.notifier,
            local_runtime: parts.local_runtime,
            max_active_subagents: parts.max_active_subagents,
        })
    }

    /// Integration-facing exact live Agent registry admission.
    pub async fn register_live_agent(&self, agent: AgentRef) {
        self.live_agents
            .lock()
            .await
            .insert(agent.id().clone(), agent);
    }

    pub async fn unregister_live_agent(&self, agent: &AgentRef) {
        let mut live = self.live_agents.lock().await;
        if live
            .get(agent.id())
            .is_some_and(|current| current.same_agent(agent))
        {
            live.remove(agent.id());
        }
        drop(live);
        self.closing_roots.lock().await.remove(agent.id());
    }

    async fn exact_live(&self, agent: &AgentRef) -> bool {
        self.live_agents
            .lock()
            .await
            .get(agent.id())
            .is_some_and(|current| current.same_agent(agent))
    }

    /// Resolve the live subagent tree root from runtime ownership.
    pub async fn root_of(&self, caller: &AgentRef) -> SubagentResult<AgentRef> {
        if !self.exact_live(caller).await {
            return Err(SubagentError::new(
                "subagent tree access requires the exact live caller",
                SubagentErrorCode::Unauthorized,
            ));
        }
        if let Some(activation) = self.resident.lock().await.get(caller.id()).cloned() {
            if let ActivationResource::Local { handle, .. } = &activation.resource {
                if handle.agent().same_agent(caller) && self.exact_live(&activation.root).await {
                    return Ok(activation.root.clone());
                }
            }
            return Err(SubagentError::new(
                "agent has no active runtime owner",
                SubagentErrorCode::Unauthorized,
            ));
        }
        if caller.parent_session_id().is_some() {
            return Err(SubagentError::new(
                "agent has no active runtime owner",
                SubagentErrorCode::Unauthorized,
            ));
        }
        Ok(caller.clone())
    }

    async fn ancestry_for_child(
        &self,
        creator: &AgentRef,
    ) -> SubagentResult<(AgentRef, Vec<SessionId>)> {
        let root = self.root_of(creator).await?;
        let mut ancestors = self
            .resident
            .lock()
            .await
            .get(creator.id())
            .map(|activation| activation.ancestors.clone())
            .unwrap_or_default();
        ancestors.push(creator.id().clone());
        Ok((root, ancestors))
    }

    async fn path_of(&self, member: &AgentRef, root: &AgentRef) -> Option<String> {
        if member.same_agent(root) {
            return Some(String::new());
        }
        self.resident
            .lock()
            .await
            .get(member.id())
            .and_then(|activation| activation.path.clone())
    }

    /// Report the model-facing names of a live member and its direct creator.
    pub async fn names_of(&self, agent: &AgentRef) -> SubagentResult<SubagentMemberNames> {
        let root = self.root_of(agent).await?;
        if root.same_agent(agent) {
            return Ok(SubagentMemberNames {
                self_name: ROOT_AGENT_NAME.to_owned(),
                parent: None,
            });
        }
        let resident = self.resident.lock().await;
        let activation = resident.get(agent.id()).ok_or_else(|| {
            SubagentError::new(
                "agent has no active runtime owner",
                SubagentErrorCode::Unauthorized,
            )
        })?;
        let parent_id = activation.ancestors.last().cloned().unwrap_or_default();
        let parent_path = if activation.path.is_none() {
            if parent_id == *root.id() {
                Some(String::new())
            } else {
                resident
                    .get(&parent_id)
                    .and_then(|parent| parent.path.clone())
            }
        } else {
            activation.path.as_deref().map(parent_agent_path)
        };
        Ok(SubagentMemberNames {
            self_name: agent_address(activation.path.as_deref(), agent.id()),
            parent: Some(agent_address(parent_path.as_deref(), &parent_id)),
        })
    }

    async fn closing_teardown_for(&self, agent: &AgentRef) -> SubagentResult<Option<String>> {
        if self.draining.load(Ordering::SeqCst) {
            return Ok(Some("manager".to_owned()));
        }
        let root = self.root_of(agent).await?;
        Ok(if self.closing_roots.lock().await.contains(root.id()) {
            Some(root.id().clone())
        } else {
            None
        })
    }

    async fn assert_admitting(&self, agent: &AgentRef) -> SubagentResult<()> {
        if let Some(closing) = self.closing_teardown_for(agent).await? {
            return Err(SubagentError::new(
                if closing == "manager" {
                    "subagents are draining; the operation was not admitted".to_owned()
                } else {
                    format!(
                        "subagent tree \"{closing}\" is draining; the operation was not admitted"
                    )
                },
                SubagentErrorCode::Draining,
            ));
        }
        let activation_is_closing = match self.resident.lock().await.get(agent.id()).cloned() {
            Some(activation) => activation.closing.lock().await.is_some(),
            None => false,
        };
        if activation_is_closing {
            return Err(SubagentError::new(
                format!("subagent \"{}\" is closing", agent.id()),
                SubagentErrorCode::ActivationClosing,
            ));
        }
        Ok(())
    }

    async fn root_pool(&self, root: &AgentRef) -> Arc<ActivationPool> {
        self.root_pools
            .lock()
            .await
            .entry(root.id().clone())
            .or_default()
            .clone()
    }

    /// Observe the shared capacity of a live tree member.
    pub async fn capacity_of(&self, caller: &AgentRef) -> SubagentResult<SubagentCapacity> {
        let root = self.root_of(caller).await?;
        let pool = self.root_pools.lock().await.get(root.id()).cloned();
        Ok(SubagentCapacity {
            running: pool.map_or(0, |pool| pool.size()),
            limit: (self.max_active_subagents)(),
        })
    }

    async fn assert_child_id_available(&self, child_id: &SessionId) -> SubagentResult<()> {
        if self.resident.lock().await.contains_key(child_id)
            || self.live_agents.lock().await.contains_key(child_id)
        {
            return Err(SubagentError::new(
                format!("subagent \"{child_id}\" already exists"),
                SubagentErrorCode::DuplicateChild,
            ));
        }
        Ok(())
    }

    fn resolve_directory(
        cwd: Option<&str>,
        parent: &AgentRef,
        signal: &CancellationToken,
    ) -> SubagentResult<String> {
        let path = match cwd {
            Some(cwd) if Path::new(cwd).is_absolute() => PathBuf::from(cwd),
            Some(cwd) => Path::new(parent.cwd()).join(cwd),
            None => PathBuf::from(parent.cwd()),
        };
        signal.throw_if_cancelled()?;
        Ok(path.to_string_lossy().into_owned())
    }

    async fn track_startup<T, F>(
        self: &Arc<Self>,
        root: &AgentRef,
        signal: CancellationToken,
        operation: F,
    ) -> SubagentResult<T>
    where
        F: Future<Output = SubagentResult<T>>,
    {
        self.assert_admitting(root).await?;
        signal.throw_if_cancelled()?;
        let id = self.next_materialization.fetch_add(1, Ordering::SeqCst);
        let controller = CancellationToken::new();
        let notify = Arc::new(Notify::new());
        self.materializations
            .lock()
            .await
            .insert(id, (root.id().clone(), controller.clone(), notify.clone()));
        let result = operation.await;
        self.materializations.lock().await.remove(&id);
        notify.notify_waiters();
        if result.is_err() && signal.is_cancelled() {
            self.assert_admitting(root).await?;
        }
        result
    }

    /// Start an external backend under activation ownership.
    pub async fn start_external<F, Fut>(
        self: &Arc<Self>,
        spec: SubagentActivationSpec,
        start: F,
    ) -> SubagentResult<SubagentActivation>
    where
        F: FnOnce(ResolvedSubagentStartRequest) -> Fut + Send + 'static,
        Fut: Future<Output = SubagentResult<Arc<dyn SubagentRun>>> + Send,
    {
        self.assert_admitting(&spec.parent).await?;
        let (root, ancestors) = self.ancestry_for_child(&spec.parent).await?;
        if spec.delivery == SubagentResultDelivery::Caller && spec.name.is_some() {
            return Err(SubagentError::new(
                "agent names require a cataloged child; caller-delivered external runs are not cataloged",
                SubagentErrorCode::UnsupportedCapability,
            ));
        }
        let committed = self.catalog.committed_names(&spec.parent);
        let reservation = if spec.delivery == SubagentResultDelivery::Parent {
            Some(
                self.names
                    .reserve(&spec.parent, &committed, spec.name.as_deref())?,
            )
        } else {
            None
        };
        let parent_path = self.path_of(&spec.parent, &root).await;
        let path = join_agent_path(
            parent_path.as_deref(),
            reservation.as_ref().map(|item| item.name()),
        );
        let result = self
            .track_startup(&root, spec.signal.clone(), async {
                let cwd = Self::resolve_directory(spec.cwd.as_deref(), &spec.parent, &spec.signal)?;
                let activation = self
                    .materialize_external(
                        &spec,
                        root.clone(),
                        ancestors.clone(),
                        path.clone(),
                        cwd.clone(),
                        start,
                    )
                    .await;
                let activation = match activation {
                    Ok(activation) => activation,
                    Err(error) => return Err(error),
                };
                self.assert_admitting(&spec.parent).await?;
                spec.signal.throw_if_cancelled()?;
                if let Some(reservation) = &reservation {
                    self.catalog.commit_external_child(
                        &spec.parent,
                        &activation.child_id,
                        &spec.label,
                        reservation.name(),
                    )?;
                }
                self.accept_activation(activation.clone());
                Ok(self.activation_receipt(&activation))
            })
            .await;
        if let Some(reservation) = reservation {
            reservation.release();
        }
        result
    }

    async fn materialize_external<F, Fut>(
        self: &Arc<Self>,
        spec: &SubagentActivationSpec,
        root: AgentRef,
        ancestors: Vec<SessionId>,
        path: Option<String>,
        cwd: String,
        start: F,
    ) -> SubagentResult<Arc<Activation>>
    where
        F: FnOnce(ResolvedSubagentStartRequest) -> Fut + Send + 'static,
        Fut: Future<Output = SubagentResult<Arc<dyn SubagentRun>>> + Send,
    {
        self.assert_admitting(&root).await?;
        spec.signal.throw_if_cancelled()?;
        let pool = self.root_pool(&root).await;
        let slot = pool.reserve((self.max_active_subagents)())?;
        let controller = CancellationToken::new();
        let controller_for_listener = controller.clone();
        let registration = spec
            .signal
            .on_cancel(Arc::new(move || controller_for_listener.cancel()));
        let request = ResolvedSubagentStartRequest {
            cwd,
            agent_preset: spec.agent_preset.clone(),
            label: Some(spec.label.clone()),
            prompt: spec.prompt.clone(),
            parent: spec.parent.clone(),
            signal: controller.clone(),
            agent_options: spec.agent_options.clone(),
            output_schema: spec.output_schema.clone(),
            max_depth: spec.max_depth,
        };
        let run = start(request).await;
        registration.remove();
        let run = match run {
            Ok(run) => run,
            Err(error) => {
                slot.release();
                return Err(error);
            }
        };
        if let Err(error) = self.assert_child_id_available(&run.id()).await {
            let _ = run.dispose().await;
            slot.release();
            return Err(error);
        }
        let child_id = run.id();
        let activation = Arc::new(Activation {
            slot,
            child_id: child_id.clone(),
            run_id: subagent_run_id(uuid::Uuid::new_v4().to_string()),
            provider: spec.provider.clone(),
            root,
            ancestors,
            path,
            delivery: spec.delivery,
            result: Arc::new(ResultCell::default()),
            closing: Mutex::new(None),
            accepted: AtomicBool::new(false),
            resource: ActivationResource::External { run, controller },
        });
        self.resident
            .lock()
            .await
            .insert(child_id, activation.clone());
        self.lifecycle
            .emit_start(activation.run_info(), activation.root.clone());
        Ok(activation)
    }

    /// Start one continuable background child through the local runtime seam.
    pub async fn start_local<F, Fut>(
        self: &Arc<Self>,
        spec: SubagentActivationSpec,
        prepare: F,
    ) -> SubagentResult<SubagentActivation>
    where
        F: FnOnce(ContinuableCreateRequest) -> Fut + Send + 'static,
        Fut: Future<Output = SubagentResult<ContinuableCreateSpec>> + Send,
    {
        self.assert_admitting(&spec.parent).await?;
        let runtime = self.local_runtime.clone().ok_or_else(|| {
            SubagentError::new(
                "continuable subagents require the agents service",
                SubagentErrorCode::ContinuationUnavailable,
            )
        })?;
        let (root, ancestors) = self.ancestry_for_child(&spec.parent).await?;
        let committed = self.catalog.committed_names(&spec.parent);
        let reservation = self
            .names
            .reserve(&spec.parent, &committed, spec.name.as_deref())?;
        let parent_path = self.path_of(&spec.parent, &root).await;
        let path = join_agent_path(parent_path.as_deref(), Some(reservation.name()));
        let result = self
            .track_startup(&root, spec.signal.clone(), async {
                let child_id = spec
                    .child_id
                    .clone()
                    .unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
                self.assert_child_id_available(&child_id).await?;
                let cwd = Self::resolve_directory(spec.cwd.as_deref(), &spec.parent, &spec.signal)?;
                let prepared = prepare(ContinuableCreateRequest {
                    cwd: cwd.clone(),
                    session_id: child_id.clone(),
                    parent: spec.parent.clone(),
                    signal: spec.signal.clone(),
                })
                .await?;
                spec.signal.throw_if_cancelled()?;
                self.assert_admitting(&spec.parent).await?;
                self.locks
                    .run(&child_id, async {
                        self.assert_child_id_available(&child_id).await?;
                        let descriptor = serde_json::json!({
                            "version": 3,
                            "mode": "continuable",
                            "provider": spec.provider.clone(),
                            "label": spec.label.clone(),
                        });
                        let activation = self
                            .materialize_local(
                                runtime.clone(),
                                LocalChildCreate {
                                    child_id: child_id.clone(),
                                    cwd,
                                    parent: spec.parent.clone(),
                                    inherited_event_count: prepared
                                        .seed
                                        .as_ref()
                                        .map_or(0, Vec::len),
                                    seed: prepared.seed,
                                    agent_options: spec.agent_options.clone(),
                                    agent_preset: spec.agent_preset.clone(),
                                    output_schema: spec.output_schema.clone(),
                                    descriptor,
                                    signal: spec.signal.clone(),
                                },
                                spec.provider.clone(),
                                root.clone(),
                                ancestors.clone(),
                                path.clone(),
                                spec.delivery,
                            )
                            .await?;
                        let handle = activation.local_handle()?;
                        let source = serde_json::json!({"kind":"agent","agentId":spec.parent.id()});
                        let message_id = handle.followup(spec.prompt.clone(), source);
                        self.catalog.commit_continuable_child(
                            &spec.parent,
                            &child_id,
                            &spec.label,
                            reservation.name(),
                        )?;
                        self.accept_activation(activation.clone());
                        let mut receipt = self.activation_receipt(&activation);
                        receipt.message_id = Some(message_id);
                        Ok(receipt)
                    })
                    .await
            })
            .await;
        reservation.release();
        result
    }

    async fn materialize_local(
        self: &Arc<Self>,
        runtime: Arc<dyn LocalAgentRuntime>,
        create: LocalChildCreate,
        provider: String,
        root: AgentRef,
        ancestors: Vec<SessionId>,
        path: Option<String>,
        delivery: SubagentResultDelivery,
    ) -> SubagentResult<Arc<Activation>> {
        self.assert_admitting(&root).await?;
        create.signal.throw_if_cancelled()?;
        let pool = self.root_pool(&root).await;
        let slot = pool.reserve((self.max_active_subagents)())?;
        let handle = match runtime.create(create.clone()).await {
            Ok(handle) => handle,
            Err(error) => {
                slot.release();
                return Err(error);
            }
        };
        let child_id = create.child_id.clone();
        let output_start = 0usize;
        let structured = create
            .output_schema
            .as_ref()
            .map(|_| Arc::new(Mutex::new(StructuredCapture::new())));
        let activation = Arc::new(Activation {
            slot,
            child_id: child_id.clone(),
            run_id: subagent_run_id(uuid::Uuid::new_v4().to_string()),
            provider,
            root,
            ancestors,
            path,
            delivery,
            result: Arc::new(ResultCell::default()),
            closing: Mutex::new(None),
            accepted: AtomicBool::new(false),
            resource: ActivationResource::Local {
                handle,
                output_start,
                structured,
                failure_at: Mutex::new(None),
                omit_closing_text: AtomicBool::new(false),
            },
        });
        self.resident
            .lock()
            .await
            .insert(child_id, activation.clone());
        self.lifecycle
            .emit_start(activation.run_info(), activation.root.clone());
        Ok(activation)
    }

    fn accept_activation(self: &Arc<Self>, activation: Arc<Activation>) {
        activation.accepted.store(true, Ordering::SeqCst);
        match &activation.resource {
            ActivationResource::External { run, .. } => {
                let manager = self.clone();
                let activation = activation.clone();
                let run = run.clone();
                tokio::spawn(async move {
                    let _ = run.result().await;
                    if let Err(error) = manager.close_activation(activation.clone(), false).await {
                        manager.report_teardown_failure(&activation, &error);
                    }
                });
            }
            ActivationResource::Local { handle, .. } => {
                let manager = self.clone();
                let activation = activation.clone();
                let handle = handle.clone();
                tokio::spawn(async move {
                    loop {
                        handle.when_idle().await;
                        if activation.closing.lock().await.is_some() {
                            return;
                        }
                        let ready = manager
                            .locks
                            .run(&activation.child_id, async {
                                handle.inbox_next_turn_len() == 0
                                    && handle.inbox_next_step_len() == 0
                            })
                            .await;
                        if !ready {
                            tokio::task::yield_now().await;
                            continue;
                        }
                        if let Err(error) =
                            manager.close_activation(activation.clone(), false).await
                        {
                            manager.report_teardown_failure(&activation, &error);
                        }
                        return;
                    }
                });
            }
        }
    }

    /// Public exact-activation receipt with manager-owned disposal.
    pub fn activation_receipt(
        self: &Arc<Self>,
        activation: &Arc<Activation>,
    ) -> SubagentActivation {
        let result = activation.result_future();
        let manager = self.clone();
        let activation_for_dispose = activation.clone();
        let dispose = Arc::new(move || -> BoxFuture<'static, SubagentResult<()>> {
            let manager = manager.clone();
            let activation = activation_for_dispose.clone();
            Box::pin(async move { manager.close_activation(activation, true).await })
        });
        SubagentActivation::new(
            activation.child_id.clone(),
            agent_address(activation.path.as_deref(), &activation.child_id),
            None,
            result,
            dispose,
        )
    }

    async fn close_activation(
        self: &Arc<Self>,
        activation: Arc<Activation>,
        stop: bool,
    ) -> SubagentResult<()> {
        let activation_for_close = activation.clone();
        let manager = self.clone();
        let future: BoxFuture<'static, SubagentResult<()>> =
            Box::pin(async move { manager.finish_disposal(activation_for_close, stop).await });
        let shared = future.shared();
        let mut slot = activation.closing.lock().await;
        if let Some(existing) = slot.clone() {
            drop(slot);
            return existing.await;
        }
        *slot = Some(shared.clone());
        drop(slot);
        shared.await
    }

    fn report_teardown_failure(&self, activation: &Activation, error: &SubagentError) {
        dsh_prelude::tracing::warn!(
            "subagent \"{}\" activation teardown failed: {}",
            activation.child_id,
            error.message
        );
    }

    async fn capture_local_result(
        &self,
        activation: &Activation,
        handle: &Arc<dyn LocalChildHandle>,
        output_start: usize,
        structured: &Option<Arc<Mutex<StructuredCapture>>>,
        failure_at: Option<usize>,
    ) -> SubagentRunResult {
        let events = handle.snapshot_events_from(output_start);
        let output = final_assistant_output(&events).unwrap_or_default();
        let mut stop_reason = if failure_at.is_none() {
            epoch_stop_reason(&events)
        } else {
            SubagentStopReason::error()
        };
        let mut structured_value = None;
        if let Some(capture) = structured {
            if let Some(value) = capture.lock().await.captured().cloned() {
                structured_value = Some(value);
            } else if stop_reason.as_str() == SubagentStopReason::COMPLETED {
                stop_reason = SubagentStopReason::error();
            }
        }
        SubagentRunResult {
            output,
            structured: structured_value,
            diagnostic: None,
            stop_reason,
        }
    }

    /// Stop and release one instance without affecting its creation descendants.
    async fn finish_disposal(
        self: &Arc<Self>,
        activation: Arc<Activation>,
        stop: bool,
    ) -> SubagentResult<()> {
        let child_id = activation.child_id.clone();
        let mut failures = Vec::<SubagentError>::new();
        let mut result = SubagentRunResult {
            output: vec![],
            structured: None,
            diagnostic: None,
            stop_reason: SubagentStopReason::error(),
        };
        let mut result_failure = None::<SubagentError>;
        match &activation.resource {
            ActivationResource::External { run, controller } => {
                if stop {
                    controller.cancel();
                }
                match run.result().await {
                    Ok(captured) => result = captured,
                    Err(error) => {
                        result_failure = Some(error.clone());
                        failures.push(SubagentError::new(
                            format!(
                                "subagent \"{child_id}\" activation teardown failed: {}",
                                error.message
                            ),
                            SubagentErrorCode::ActivationTeardownFailed,
                        ));
                    }
                }
                if let Err(error) = run.dispose().await {
                    failures.push(SubagentError::new(
                        format!(
                            "subagent \"{child_id}\" activation handle disposal failed: {}",
                            error.message
                        ),
                        SubagentErrorCode::ActivationTeardownFailed,
                    ));
                }
            }
            ActivationResource::Local {
                handle,
                output_start,
                structured,
                failure_at,
                ..
            } => {
                if stop {
                    handle.cancel(false);
                    handle.when_idle().await;
                }
                result = self
                    .capture_local_result(
                        &activation,
                        handle,
                        *output_start,
                        structured,
                        failure_at.lock().await.clone(),
                    )
                    .await;
                if let Err(error) = handle.dispose().await {
                    failures.push(SubagentError::new(
                        format!(
                            "subagent \"{child_id}\" activation handle disposal failed: {}",
                            error.message
                        ),
                        SubagentErrorCode::ActivationTeardownFailed,
                    ));
                }
            }
        }

        let failure = if failures.len() == 1 {
            Some(failures.remove(0))
        } else if failures.len() > 1 {
            Some(SubagentError::new(
                format!(
                    "subagent \"{child_id}\" activation teardown failed at {} boundaries: {}",
                    failures.len(),
                    failures
                        .iter()
                        .map(|item| item.message.as_str())
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
                SubagentErrorCode::ActivationTeardownFailed,
            ))
        } else {
            None
        };
        if failure.is_some() && result.stop_reason.as_str() == SubagentStopReason::COMPLETED {
            if let ActivationResource::Local { handle, .. } = &activation.resource {
                if handle.inbox_next_step_len() > 0 || handle.inbox_next_turn_len() > 0 {
                    result.stop_reason = SubagentStopReason::error();
                }
            }
        }
        self.resident.lock().await.remove(&child_id);
        activation.slot.release();
        let terminal = if failure.is_none() {
            result.clone()
        } else {
            SubagentRunResult {
                output: vec![],
                structured: None,
                diagnostic: None,
                stop_reason: SubagentStopReason::error(),
            }
        };
        self.notify_settlement(&activation, &result).await;
        self.lifecycle.emit_end(
            SubagentRunEndInfo {
                info: activation.run_info(),
                stop_reason: terminal.stop_reason.clone(),
                last_assistant_message: if terminal.output.is_empty() {
                    None
                } else {
                    Some(terminal.output.clone())
                },
            },
            activation.root.clone(),
        );
        if let Some(error) = result_failure {
            activation.result.set_async(Err(error)).await;
        } else {
            activation.result.set_async(Ok(result)).await;
        }
        if let Some(failure) = failure {
            Err(failure)
        } else {
            Ok(())
        }
    }

    /// Deliver the captured execution result to the durable direct parent after cleanup.
    async fn notify_settlement(&self, activation: &Activation, terminal: &SubagentRunResult) {
        if !activation.accepted.load(Ordering::SeqCst)
            || activation.delivery == SubagentResultDelivery::Caller
        {
            return;
        }
        let Some(parent_id) = activation.ancestors.last() else {
            return;
        };
        let Some(parent) = self.live_agents.lock().await.get(parent_id).cloned() else {
            return;
        };
        let Ok(root) = self.root_of(&parent).await else {
            return;
        };
        if !root.same_agent(&activation.root) {
            return;
        }
        let closing = self
            .closing_teardown_for(&parent)
            .await
            .ok()
            .flatten()
            .is_some();
        let (local, omit) = match &activation.resource {
            ActivationResource::Local {
                omit_closing_text, ..
            } => (true, omit_closing_text.load(Ordering::SeqCst)),
            ActivationResource::External { .. } => (false, false),
        };
        self.notifier.notify(
            &parent,
            &activation.child_id,
            &agent_address(activation.path.as_deref(), &activation.child_id),
            terminal,
            local,
            omit,
            closing,
        );
    }

    /// Whether `agent` is the exact live object registered for its id.
    pub async fn exact_live_agent(&self, agent: &AgentRef) -> bool {
        self.exact_live(agent).await
    }

    /// Deliver one host-authored prompt through the target's live subagent tree root.
    ///
    /// Cold restoration is driven by `LocalAgentRuntime::resume` once Session
    /// query/persistence integration supplies the ancestry and descriptor facts;
    /// live resident delivery follows the complete admission state machine here.
    pub async fn deliver_prompt(
        self: &Arc<Self>,
        child_id: &SessionId,
        content: Vec<ContentBlock>,
        delivery: SubagentDelivery,
        signal: CancellationToken,
    ) -> SubagentResult<MessageId> {
        signal.throw_if_cancelled()?;
        let mut root = self
            .resident
            .lock()
            .await
            .get(child_id)
            .map(|activation| activation.root.clone());
        if root.is_none() {
            // A live root itself can be addressed directly.
            if let Some(agent) = self.live_agents.lock().await.get(child_id).cloned() {
                if self
                    .root_of(&agent)
                    .await
                    .ok()
                    .is_some_and(|resolved| resolved.same_agent(&agent))
                {
                    root = Some(agent);
                }
            }
        }
        let Some(root) = root else {
            return Err(SubagentError::new(
                format!(
                    "subagent \"{child_id}\" has no supported continuation state and cannot be resumed; choose a different target"
                ),
                SubagentErrorCode::NotResumable,
            ));
        };
        loop {
            self.assert_admitting(&root).await?;
            signal.throw_if_cancelled()?;
            let outcome = self
                .locks
                .run(child_id, async {
                    if child_id == root.id() {
                        self.assert_admitting(&root).await?;
                        return Ok(Some(if delivery == SubagentDelivery::Steer {
                            root.steer()
                        } else {
                            root.followup()
                        }));
                    }
                    let Some(activation) = self.resident.lock().await.get(child_id).cloned() else {
                        return Err(SubagentError::new(
                            format!("subagent \"{child_id}\" has no supported continuation state and cannot be resumed; choose a different target"),
                            SubagentErrorCode::NotResumable,
                        ));
                    };
                    if !activation.root.same_agent(&root) {
                        return Err(SubagentError::new(
                            "target belongs to another subagent tree",
                            SubagentErrorCode::Unauthorized,
                        ));
                    }
                    if activation.closing.lock().await.is_some() {
                        return Ok(None);
                    }
                    let handle = activation.local_handle()?;
                    if let ActivationResource::Local { structured: Some(capture), .. } = &activation.resource {
                        if !capture.lock().await.accepts_input() {
                            return Err(SubagentError::new(
                                "subagent is submitting or has submitted its structured result; the message was not accepted",
                                SubagentErrorCode::InputClosed,
                            ));
                        }
                    }
                    let source = serde_json::json!({"kind":"user"});
                    self.assert_admitting(&root).await?;
                    Ok(Some(if delivery == SubagentDelivery::Steer {
                        handle.steer(content.clone(), source)
                    } else {
                        handle.followup(content.clone(), source)
                    }))
                })
                .await?;
            if let Some(message_id) = outcome {
                return Ok(message_id);
            }
            tokio::task::yield_now().await;
        }
    }

    /// Interrupt one live continuable child's current turn under supplied authority.
    pub async fn interrupt(
        self: &Arc<Self>,
        target_session_id: &SessionId,
        authority: SubagentInterruptAuthority,
    ) -> SubagentResult<()> {
        if let SubagentInterruptAuthority::Ancestor { agent } = &authority {
            if !self.exact_live(agent).await {
                return Err(SubagentError::new(
                    format!(
                        "interrupting \"{target_session_id}\" requires the exact live ancestor agent"
                    ),
                    SubagentErrorCode::Unauthorized,
                ));
            }
            if agent.id() == target_session_id {
                return Err(SubagentError::new(
                    format!("agent \"{}\" cannot interrupt itself", agent.id()),
                    SubagentErrorCode::Unauthorized,
                ));
            }
        }
        let Some(activation) = self.resident.lock().await.get(target_session_id).cloned() else {
            return Ok(());
        };
        if let SubagentInterruptAuthority::Ancestor { agent } = &authority {
            let root = self.root_of(agent).await?;
            if !root.same_agent(&activation.root) || !activation.ancestors.contains(agent.id()) {
                return Err(SubagentError::new(
                    format!(
                        "subagent \"{target_session_id}\" is not a live descendant of agent \"{}\"",
                        agent.id()
                    ),
                    SubagentErrorCode::Unauthorized,
                ));
            }
        }
        if activation.closing.lock().await.is_some() {
            return Ok(());
        }
        match &activation.resource {
            ActivationResource::Local { handle, .. } => handle.cancel(true),
            ActivationResource::External { controller, .. } => {
                controller.cancel();
                let manager = self.clone();
                let activation = activation.clone();
                tokio::spawn(async move {
                    let _ = manager.close_activation(activation, true).await;
                });
            }
        }
        Ok(())
    }

    /// Deliver one message to a live resident local member or the root.
    pub async fn send_message(
        self: &Arc<Self>,
        sender: &AgentRef,
        target_id: &SessionId,
        content: Vec<ContentBlock>,
        signal: CancellationToken,
    ) -> SubagentResult<MessageId> {
        signal.throw_if_cancelled()?;
        let root = self.root_of(sender).await?;
        if sender.id() == target_id {
            return Err(SubagentError::new(
                "send_message requires another agent in the subagent tree",
                SubagentErrorCode::Unauthorized,
            ));
        }
        self.assert_admitting(sender).await?;
        loop {
            self.assert_admitting(&root).await?;
            signal.throw_if_cancelled()?;
            let outcome = self
                .locks
                .run(target_id, async {
                    if target_id == root.id() {
                        let message_id = if matches!(root.status(), AgentStatus::Idle) {
                            root.followup()
                        } else {
                            root.steer()
                        };
                        return Ok(Some(message_id));
                    }
                    let Some(activation) = self.resident.lock().await.get(target_id).cloned() else {
                        return Err(SubagentError::new(
                            format!("subagent \"{target_id}\" has no supported continuation state and cannot be resumed; choose a different target"),
                            SubagentErrorCode::NotResumable,
                        ));
                    };
                    if !activation.root.same_agent(&root) {
                        return Err(SubagentError::new(
                            "target belongs to another subagent tree",
                            SubagentErrorCode::Unauthorized,
                        ));
                    }
                    if activation.closing.lock().await.is_some() {
                        return Ok(None);
                    }
                    let handle = activation.local_handle()?;
                    if let ActivationResource::Local { structured: Some(capture), .. } = &activation.resource {
                        if !capture.lock().await.accepts_input() {
                            return Err(SubagentError::new(
                                "subagent is submitting or has submitted its structured result; the message was not accepted",
                                SubagentErrorCode::InputClosed,
                            ));
                        }
                    }
                    let source = serde_json::json!({"kind":"agent","agentId":sender.id()});
                    self.assert_admitting(sender).await?;
                    let message_id = handle.steer(content.clone(), source);
                    let sender_activation = self.resident.lock().await.get(sender.id()).cloned();
                    if let Some(sender_activation) = sender_activation {
                        if let ActivationResource::Local { omit_closing_text, .. } = &sender_activation.resource {
                            if sender_activation.ancestors.last() == Some(target_id) {
                                omit_closing_text.store(true, Ordering::SeqCst);
                            }
                        }
                    }
                    Ok(Some(message_id))
                })
                .await?;
            if let Some(message_id) = outcome {
                return Ok(message_id);
            }
            tokio::task::yield_now().await;
        }
    }

    /// Close admission and dispose every activation in the selected roots.
    pub async fn drain_descendants(self: &Arc<Self>, parents: &[AgentRef]) -> SubagentResult<()> {
        let mut roots = HashSet::new();
        for root in parents {
            if self.exact_live(root).await
                && self
                    .root_of(root)
                    .await
                    .ok()
                    .is_some_and(|resolved| resolved.same_agent(root))
            {
                roots.insert(root.id().clone());
            }
        }
        self.closing_roots.lock().await.extend(roots.clone());
        let pending = {
            let materializations = self.materializations.lock().await;
            materializations
                .values()
                .filter(|(root, _, _)| roots.contains(root))
                .map(|(_, token, _)| token.clone())
                .collect::<Vec<_>>()
        };
        for token in pending {
            token.cancel();
        }
        let targets = self
            .resident
            .lock()
            .await
            .values()
            .filter(|activation| roots.contains(activation.root.id()))
            .cloned()
            .collect::<Vec<_>>();
        self.dispose_roots(targets, "scoped activation(s)").await
    }

    /// Close admission and stop all activations owned by this manager.
    pub async fn drain(self: &Arc<Self>) -> SubagentResult<()> {
        self.draining.store(true, Ordering::SeqCst);
        let controllers = self
            .materializations
            .lock()
            .await
            .values()
            .map(|(_, controller, _)| controller.clone())
            .collect::<Vec<_>>();
        for controller in controllers {
            controller.cancel();
        }
        let targets = self
            .resident
            .lock()
            .await
            .values()
            .cloned()
            .collect::<Vec<_>>();
        self.dispose_roots(targets, "activation(s)").await
    }

    async fn dispose_roots(
        self: &Arc<Self>,
        roots: Vec<Arc<Activation>>,
        subject: &str,
    ) -> SubagentResult<()> {
        let mut failures = Vec::new();
        for activation in roots {
            if let Err(error) = self.close_activation(activation, true).await {
                failures.push(error.message);
            }
        }
        if failures.is_empty() {
            Ok(())
        } else {
            Err(SubagentError::new(
                format!(
                    "subagent teardown failed for {} {}: {}",
                    failures.len(),
                    subject,
                    failures.join("; ")
                ),
                SubagentErrorCode::ActivationTeardownFailed,
            ))
        }
    }

    /// Join progressing subagent tree work for its root. Idle parked input stays resident.
    pub async fn wait_for_tree_work(&self, root: &AgentRef) -> SubagentResult<bool> {
        if !self.root_of(root).await?.same_agent(root) {
            return Ok(false);
        }
        let children = self
            .resident
            .lock()
            .await
            .values()
            .filter(|activation| activation.root.same_agent(root))
            .cloned()
            .collect::<Vec<_>>();
        let mut observed = false;
        for activation in children {
            if let ActivationResource::Local { handle, .. } = &activation.resource {
                if handle.agent().status() != AgentStatus::Idle {
                    observed = true;
                    handle.when_idle().await;
                }
            } else if let ActivationResource::External { run, .. } = &activation.resource {
                observed = true;
                let _ = run.result().await;
            }
        }
        Ok(observed)
    }
}

/// Render only the safe outer message from execution or teardown failures.
pub fn failure_message(error: &SubagentError) -> String {
    error.message.clone()
}

/// Interpret a descriptor payload owned by local restoration.
pub fn continuable_descriptor_provider(descriptor: &SubagentDescriptorData) -> Option<&str> {
    match descriptor {
        SubagentDescriptorData::Continuable { provider, .. } => Some(provider),
        SubagentDescriptorData::OneShot { .. } => None,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn pool_limit_and_idempotent_release() {
        let pool = Arc::new(ActivationPool::default());
        let slot = pool.reserve(1).unwrap();
        assert_eq!(pool.size(), 1);
        assert_eq!(
            pool.reserve(1).unwrap_err().code,
            "ACTIVATION_LIMIT_REACHED"
        );
        slot.release();
        slot.release();
        assert_eq!(pool.size(), 0);
    }

    #[test]
    fn output_prefers_last_non_empty_assistant_message() {
        let events = vec![
            SessionEvent::new(
                1,
                0,
                "assistant/message",
                json!({"message":{"content":[]},"stream":[]}),
            ),
            SessionEvent::new(
                2,
                0,
                "assistant/message",
                json!({"message":{"content":[{"type":"text","text":"answer"}]},"stream":[]}),
            ),
            SessionEvent::new(
                3,
                0,
                "assistant/message",
                json!({"message":{"content":[]},"stream":[]}),
            ),
        ];
        assert_eq!(
            final_assistant_output(&events),
            Some(vec![json!({"type":"text","text":"answer"})])
        );
    }

    #[test]
    fn output_falls_back_to_joined_stream_text() {
        let events = vec![SessionEvent::new(
            1,
            0,
            "assistant/attempt",
            json!({"stream":[{"type":"text-chunks","texts":["a","b"]}]}),
        )];
        assert_eq!(
            final_assistant_output(&events),
            Some(vec![json!({"type":"text","text":"ab"})])
        );
    }

    #[test]
    fn consumed_work_reasons_match_contract() {
        let error = vec![
            SessionEvent::new(1, 0, "turn/start", json!({"turn":1})),
            SessionEvent::new(2, 0, "step/start", json!({"turn":1})),
            SessionEvent::new(
                3,
                0,
                "turn/end",
                json!({"turn":1,"reason":{"kind":"error"}}),
            ),
        ];
        assert_eq!(epoch_stop_reason(&error).as_str(), "error");
        assert_eq!(epoch_stop_reason(&[]).as_str(), "completed");
    }

    #[test]
    fn dropped_unrun_input_is_aborted() {
        let events = vec![SessionEvent::new(
            1,
            0,
            "agent/inbox/spliced",
            json!({"removedCount":1,"inserted":[],"outcome":"canceled"}),
        )];
        assert_eq!(epoch_stop_reason(&events).as_str(), "aborted");
    }
}
