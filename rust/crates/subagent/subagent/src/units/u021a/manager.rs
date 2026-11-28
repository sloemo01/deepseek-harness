//! Activation manager: startup admission, capacity, interruption, delivery,
//! cold resume, settlement, and disposal state machines.
//!
//! The manager is platform-neutral. Cordis/Agent/Session operations cross the
//! explicit [`ManagerAdapter`] and [`ManagedAgentHandle`] seams, preserving the
//! TypeScript manager's ownership rules without embedding a second runtime.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use dsh_core::events::EventEnvelope;
use dsh_core::ids::{SessionId, SessionLogOffset};
use dsh_core::session_header::SessionHeader;
use dsh_llm_llm::units::u085a::types::{ContentBlock, MessageId};
use dsh_prelude::async_trait;
use dsh_prelude::serde_json::{Value, json};
use dsh_prelude::tokio::sync::watch;
use dsh_prelude::uuid::Uuid;

use crate::units::u021a::activation::{ActivationPool, ActivationSlot};
use crate::units::u021a::cancellation::{AbortController, AbortSignal};
use crate::units::u021a::catalog::{
    catalog_names, establish_catalog_child_data, establish_external_catalog_child_data,
};
use crate::units::u021a::child_agent::{
    ChildSessionMeta, DelegatedPolicyOverrides, child_session_meta, delegated_policy_event_data,
    resolve_child_agent_options, resolve_child_depth,
};
use crate::units::u021a::continuation_messages::{
    create_agent_message, create_settlement_message, with_result_delivery_guidance,
};
use crate::units::u021a::control_types::SubagentDelivery;
use crate::units::u021a::descriptor::{
    SubagentDescriptorData, ToolRestriction, fold_subagent_descriptor, snapshot_subagent_descriptor,
};
use crate::units::u021a::error::{SubagentError, SubagentErrorCode};
use crate::units::u021a::names::{
    ROOT_AGENT_NAME, SiblingNameReservations, agent_address, join_agent_path, parent_agent_path,
};
use crate::units::u021a::projection_types::SubagentCatalogEntry;
use crate::units::u021a::runtime::SubagentLifecycleEvent;
use crate::units::u021a::structured::StructuredAttachment;
use crate::units::u021a::types::{
    ActivationDelivery, Agent, AgentOptions, ContinuableCreateRequest, ContinuableCreateSpec,
    ObjectJsonSchema, ResolvedSubagentStartRequest, SubagentActivation, SubagentActivationSpec,
    SubagentCapacity, SubagentInterruptAuthority, SubagentMemberNames, SubagentProvider,
    SubagentResult, SubagentRun, SubagentRunEndInfo, SubagentRunId, SubagentRunInfo,
    SubagentSendMessageOptions, SubagentStartRequest, SubagentStopReason,
};

/// Render only the safe outer message from execution or teardown failures.
pub fn failure_message(error: &SubagentError) -> String {
    error.message.clone()
}

/// Model-visible durable user message transported inside the manager. `source`
/// is the exact merge-extensible source record serialized without loss.
#[derive(Debug, Clone, PartialEq)]
pub struct RuntimeUserMessage {
    pub id: MessageId,
    pub role: String,
    pub content: Vec<ContentBlock>,
    pub source: Value,
}

impl RuntimeUserMessage {
    pub fn new(content: Vec<ContentBlock>, source: Value) -> Self {
        Self {
            id: Uuid::new_v4().to_string(),
            role: "user".to_owned(),
            content,
            source,
        }
    }
}

/// Live Agent operations required by the TypeScript manager.
#[async_trait]
pub trait ManagedAgentHandle: Send + Sync {
    fn agent(&self) -> Agent;
    fn status_is_idle(&self) -> bool;
    /// `(nextTurn.len, nextStep.len)`.
    fn inbox_lengths(&self) -> (usize, usize);
    fn followup(&self, message: RuntimeUserMessage) -> Result<(), SubagentError>;
    fn steer(&self, message: RuntimeUserMessage) -> Result<(), SubagentError>;
    fn inject(&self, message: RuntimeUserMessage) -> Result<(), SubagentError>;
    fn cancel(&self, kind: CancelKind, keep_inbox: bool) -> Result<(), SubagentError>;
    async fn when_idle(&self);
    /// Resolve when inbox, turn, error, or Session-event state relevant to settlement changes.
    async fn wait_for_activity(&self);
    async fn dispose(&self) -> Result<(), SubagentError>;
    async fn flush(&self) -> Result<(), SubagentError>;
    fn snapshot_events(&self, start: SessionLogOffset) -> Vec<EventEnvelope>;
    fn current_log_offset(&self) -> SessionLogOffset;
    /// Latest failure offset not superseded by a committed turn ending.
    fn unresolved_failure_at(&self) -> Option<SessionLogOffset>;
    fn append_event(&self, kind: &str, data: Value) -> Result<(), SubagentError>;
    /// Try to enter the idle maintenance critical section. Returning false is
    /// the source's `runMaintenance` ownership refusal, not an error.
    async fn try_run_maintenance(&self) -> bool;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CancelKind {
    User,
    Parent,
}

/// Durable observation used by cold resume and ancestry verification.
#[derive(Debug, Clone)]
pub struct SessionObservationData {
    pub header: SessionHeader,
    pub events: Vec<EventEnvelope>,
    pub inherited_event_count: SessionLogOffset,
    pub subagent_catalog: Option<Vec<SubagentCatalogEntry>>,
    pub agent_preset: Option<Option<String>>,
}

/// Inputs the adapter needs to create a session-backed child. Composition and
/// policy ordering are fixed by the manager; the adapter performs the actual
/// Cordis registrations and event appends inside the child creation window.
#[derive(Debug, Clone)]
pub struct CreateChildRequest {
    pub child_id: SessionId,
    pub parent: Agent,
    pub cwd: String,
    pub seed: Option<Vec<EventEnvelope>>,
    pub inherited_event_count: SessionLogOffset,
    pub meta: ChildSessionMeta,
    pub agent_options: AgentOptions,
    pub descriptor: SubagentDescriptorData,
    pub delegated_policies: DelegatedPolicyOverrides,
    pub agent_preset: Option<String>,
    pub output_schema: Option<ObjectJsonSchema>,
    pub signal: AbortSignal,
}

/// Inputs for cold resume. Descriptor fields have already been validated from
/// the child's own log; no parent policy is recaptured.
#[derive(Debug, Clone)]
pub struct ResumeChildRequest {
    pub child_id: SessionId,
    pub agent_options: AgentOptions,
    pub agent_preset: Option<String>,
    pub persona: Option<String>,
    pub tool_filter: Option<ToolRestriction>,
    pub signal: AbortSignal,
}

/// Integration seam supplied by the composed Agent/Session runtime.
#[async_trait]
pub trait ManagerAdapter: Send + Sync {
    /// Capture the parent's current delegation-policy facts. The composed adapter
    /// reads permission-preset, sandbox-policy, and approval services opportunistically.
    fn capture_delegated_policies(&self, _parent: &Agent) -> DelegatedPolicyOverrides {
        DelegatedPolicyOverrides::default()
    }
    /// Latest request-header route owned by the parent, when one exists.
    fn delegation_request_config(
        &self,
        _parent: &Agent,
    ) -> Option<crate::units::u021a::child_agent::DelegationRequestConfig> {
        None
    }
    /// Exact object identity check for a live Agent, not merely id equality.
    fn is_exact_live_agent(&self, agent: &Agent) -> bool;
    fn live_agent(&self, id: &SessionId) -> Option<Arc<dyn ManagedAgentHandle>>;
    fn session_exists(&self, id: &SessionId) -> bool;
    fn catalog_of(&self, parent: &Agent) -> Vec<SubagentCatalogEntry>;
    fn append_parent_catalog(&self, parent: &Agent, data: Value) -> Result<(), SubagentError>;
    async fn ensure_working_directory(
        &self,
        parent: &Agent,
        cwd: Option<&str>,
        signal: &AbortSignal,
    ) -> Result<String, SubagentError>;
    async fn create_child(
        &self,
        request: CreateChildRequest,
    ) -> Result<Arc<dyn ManagedAgentHandle>, SubagentError>;
    async fn resume_child(
        &self,
        request: ResumeChildRequest,
    ) -> Result<Arc<dyn ManagedAgentHandle>, SubagentError>;
    async fn observe_session(
        &self,
        child_id: &SessionId,
        signal: &AbortSignal,
    ) -> Result<SessionObservationData, SubagentError>;
    async fn persisted_exists(
        &self,
        child_id: &SessionId,
        signal: &AbortSignal,
    ) -> Result<bool, SubagentError>;
    async fn model_accepts_images(
        &self,
        agent: &Agent,
        signal: &AbortSignal,
    ) -> Result<bool, SubagentError>;
    /// Whether the parent can still receive settlement notices in its active fiber.
    fn parent_notice_available(&self, handle: &Arc<dyn ManagedAgentHandle>) -> bool;
}

/// Inputs shared by model steering and human prompt delivery.
#[derive(Clone)]
pub struct ChildDeliveryOptions {
    pub delivery: SubagentDelivery,
    pub source: Value,
    pub signal: AbortSignal,
    /// Recheck the original caller immediately before final inbox admission.
    pub authorize: Option<Arc<dyn Fn() -> Result<(), SubagentError> + Send + Sync>>,
    /// Record successful inbox admission synchronously after acceptance.
    pub on_accepted: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl ChildDeliveryOptions {
    pub fn new(delivery: SubagentDelivery, source: Value, signal: AbortSignal) -> Self {
        Self {
            delivery,
            source,
            signal,
            authorize: None,
            on_accepted: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettlementState {
    Closed,
    Retry,
    Wait,
    Ready,
}

enum ActivationResource {
    Local {
        handle: Arc<dyn ManagedAgentHandle>,
        output_start: SessionLogOffset,
        structured: Option<StructuredAttachment>,
        omit_closing_text: AtomicBool,
    },
    External {
        run: Arc<dyn SubagentRun>,
        controller: AbortController,
    },
}

impl std::fmt::Debug for ActivationResource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Local { .. } => f.write_str("Local"),
            Self::External { .. } => f.write_str("External"),
        }
    }
}

/// One managed execution epoch. Interior state mirrors the TypeScript mutable
/// activation while exposing atomic admission and closure edges.
pub struct ManagedActivation {
    pub child_id: SessionId,
    pub run_id: SubagentRunId,
    pub provider: String,
    pub root: Agent,
    pub ancestors: Vec<SessionId>,
    pub path: Option<String>,
    pub delivery: ActivationDelivery,
    resource: ActivationResource,
    accepted: AtomicBool,
    closing: AtomicBool,
    close_tx: watch::Sender<Option<Result<(), SubagentError>>>,
    close_rx: watch::Receiver<Option<Result<(), SubagentError>>>,
    result_tx: watch::Sender<Option<Result<SubagentResult, SubagentError>>>,
    result_rx: watch::Receiver<Option<Result<SubagentResult, SubagentError>>>,
    release_slot: Mutex<Option<ActivationSlot>>,
    generation: u64,
}

impl ManagedActivation {
    fn is_local(&self) -> bool {
        matches!(self.resource, ActivationResource::Local { .. })
    }

    fn local_handle(&self) -> Option<Arc<dyn ManagedAgentHandle>> {
        match &self.resource {
            ActivationResource::Local { handle, .. } => Some(Arc::clone(handle)),
            ActivationResource::External { .. } => None,
        }
    }

    fn external_parts(&self) -> Option<(Arc<dyn SubagentRun>, AbortSignal)> {
        match &self.resource {
            ActivationResource::External { run, controller } => {
                Some((Arc::clone(run), controller.signal()))
            }
            ActivationResource::Local { .. } => None,
        }
    }

    fn accepted(&self) -> bool {
        self.accepted.load(Ordering::SeqCst)
    }

    fn closing(&self) -> bool {
        self.closing.load(Ordering::SeqCst)
    }

    async fn result(&self) -> Result<SubagentResult, SubagentError> {
        let mut rx = self.result_rx.clone();
        loop {
            if let Some(result) = rx.borrow_and_update().clone() {
                return result;
            }
            if rx.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    }

    async fn close_result(&self) -> Result<(), SubagentError> {
        let mut rx = self.close_rx.clone();
        loop {
            if let Some(result) = rx.borrow_and_update().clone() {
                return result;
            }
            if rx.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
        }
    }

    fn release_capacity(&self) {
        if let Some(slot) = self
            .release_slot
            .lock()
            .expect("activation slot poisoned")
            .take()
        {
            slot.release();
        }
    }
}

/// Public receipt bound to one exact activation rather than a future same-id instance.
pub struct ManagedActivationReceipt {
    activation: Arc<ManagedActivation>,
    manager: Weak<SubagentManager>,
    message_id: Option<MessageId>,
}

impl crate::units::u021a::types::SubagentActivation for ManagedActivationReceipt {
    fn child_id(&self) -> SessionId {
        self.activation.child_id.clone()
    }

    fn name(&self) -> String {
        agent_address(
            self.activation.path.as_deref(),
            self.activation.child_id.as_str(),
        )
    }

    fn message_id(&self) -> Option<MessageId> {
        self.message_id.clone()
    }

    fn result(&self) -> crate::units::u021a::types::BoxedSubagentResultFuture {
        let activation = Arc::clone(&self.activation);
        Box::pin(async move { activation.result().await })
    }

    fn dispose(&self) -> crate::units::u021a::types::BoxedUnitFuture {
        let activation = Arc::clone(&self.activation);
        let manager = self.manager.upgrade();
        Box::pin(async move {
            match manager {
                Some(manager) => manager.dispose_activation(activation, true).await,
                None => Err(SubagentError::new(
                    "subagent activation manager is unavailable",
                    SubagentErrorCode::ContinuationUnavailable,
                )),
            }
        })
    }
}

struct Materialization {
    root_id: SessionId,
    controller: AbortController,
    done_tx: watch::Sender<bool>,
}

/// Own subagent requests and the resources of every live activation.
pub struct SubagentManager {
    adapter: Arc<dyn ManagerAdapter>,
    lifecycle: crate::units::u021a::runtime::LifecycleEmitter,
    max_active_subagents: Arc<dyn Fn() -> u64 + Send + Sync>,
    resident: Mutex<HashMap<SessionId, Arc<ManagedActivation>>>,
    root_pools: Mutex<HashMap<SessionId, ActivationPool>>,
    materializations: Mutex<HashMap<u64, Arc<Materialization>>>,
    closing_roots: Mutex<HashSet<SessionId>>,
    names: SiblingNameReservations<SessionId>,
    draining: AtomicBool,
    next_materialization: AtomicU64,
}

impl SubagentManager {
    pub fn new(
        adapter: Arc<dyn ManagerAdapter>,
        lifecycle: crate::units::u021a::runtime::LifecycleEmitter,
        max_active_subagents: Arc<dyn Fn() -> u64 + Send + Sync>,
    ) -> Arc<Self> {
        Arc::new(Self {
            adapter,
            lifecycle,
            max_active_subagents,
            resident: Mutex::new(HashMap::new()),
            root_pools: Mutex::new(HashMap::new()),
            materializations: Mutex::new(HashMap::new()),
            closing_roots: Mutex::new(HashSet::new()),
            names: SiblingNameReservations::default(),
            draining: AtomicBool::new(false),
            next_materialization: AtomicU64::new(1),
        })
    }

    fn root_pool(&self, root: &Agent) -> ActivationPool {
        let mut pools = self.root_pools.lock().expect("root pools poisoned");
        pools.entry(root.id.clone()).or_default().clone()
    }

    /// Resolve the live subagent tree root from runtime ownership.
    pub fn root_of(&self, caller: &Agent) -> Result<Agent, SubagentError> {
        if !self.adapter.is_exact_live_agent(caller) {
            return Err(SubagentError::new(
                "subagent tree access requires the exact live caller",
                SubagentErrorCode::Unauthorized,
            ));
        }
        if let Some(activation) = self
            .resident
            .lock()
            .expect("resident map poisoned")
            .get(&caller.id)
            .cloned()
            && activation.local_handle().is_some()
        {
            if self.adapter.is_exact_live_agent(&activation.root) {
                return Ok(activation.root.clone());
            }
            return Err(SubagentError::new(
                "agent has no active runtime owner",
                SubagentErrorCode::Unauthorized,
            ));
        }
        if caller.session_header.origin.is_some() {
            return Err(SubagentError::new(
                "agent has no active runtime owner",
                SubagentErrorCode::Unauthorized,
            ));
        }
        Ok(caller.clone())
    }

    /// Capture creation ancestry separately from the root that owns the new instance.
    fn ancestry_for_child(
        &self,
        creator: &Agent,
    ) -> Result<(Agent, Vec<SessionId>), SubagentError> {
        let root = self.root_of(creator)?;
        let ancestors = self
            .resident
            .lock()
            .expect("resident map poisoned")
            .get(&creator.id)
            .map(|activation| activation.ancestors.clone())
            .unwrap_or_default();
        let mut chain = ancestors;
        chain.push(creator.id.clone());
        Ok((root, chain))
    }

    fn path_of(&self, member: &Agent, root: &Agent) -> Option<String> {
        if member.id == root.id {
            return Some(String::new());
        }
        self.resident
            .lock()
            .expect("resident map poisoned")
            .get(&member.id)
            .and_then(|activation| activation.path.clone())
    }

    /// Report the model-facing names of a live member and its direct creator.
    pub fn names_of(&self, agent: &Agent) -> Result<SubagentMemberNames, SubagentError> {
        let root = self.root_of(agent)?;
        if root.id == agent.id {
            return Ok(SubagentMemberNames {
                self_name: ROOT_AGENT_NAME.to_owned(),
                parent: None,
            });
        }
        let activation = self
            .resident
            .lock()
            .expect("resident map poisoned")
            .get(&agent.id)
            .cloned()
            .ok_or_else(|| {
                SubagentError::new(
                    "agent has no active runtime owner",
                    SubagentErrorCode::Unauthorized,
                )
            })?;
        let parent_id = activation.ancestors.last().cloned().ok_or_else(|| {
            SubagentError::new(
                "agent has no active runtime owner",
                SubagentErrorCode::Unauthorized,
            )
        })?;
        let parent_path = if activation.path.is_none() {
            if parent_id == root.id {
                Some(String::new())
            } else {
                self.resident
                    .lock()
                    .expect("resident map poisoned")
                    .get(&parent_id)
                    .and_then(|parent| parent.path.clone())
            }
        } else {
            activation
                .path
                .as_deref()
                .map(parent_agent_path)
                .map(str::to_owned)
        };
        Ok(SubagentMemberNames {
            self_name: agent_address(activation.path.as_deref(), agent.id.as_str()),
            parent: Some(agent_address(parent_path.as_deref(), parent_id.as_str())),
        })
    }

    /// Observe shared tree capacity without reserving it.
    pub fn capacity_of(&self, caller: &Agent) -> Result<SubagentCapacity, SubagentError> {
        let root = self.root_of(caller)?;
        let running = self
            .root_pools
            .lock()
            .expect("root pools poisoned")
            .get(&root.id)
            .map(ActivationPool::size)
            .unwrap_or_default() as u64;
        Ok(SubagentCapacity {
            running,
            limit: (self.max_active_subagents)(),
        })
    }

    fn closing_teardown_for(&self, agent: &Agent) -> Result<Option<SessionId>, SubagentError> {
        if self.draining.load(Ordering::SeqCst) {
            return Ok(Some(agent.id.clone()));
        }
        let root = self.root_of(agent)?;
        Ok(self
            .closing_roots
            .lock()
            .expect("closing roots poisoned")
            .contains(&root.id)
            .then_some(root.id))
    }

    /// Reject new work from closing members or subagent trees.
    pub fn assert_admitting(&self, agent: &Agent) -> Result<(), SubagentError> {
        if self.draining.load(Ordering::SeqCst) {
            return Err(SubagentError::new(
                "subagents are draining; the operation was not admitted",
                SubagentErrorCode::Draining,
            ));
        }
        let root = self.root_of(agent)?;
        if self
            .closing_roots
            .lock()
            .expect("closing roots poisoned")
            .contains(&root.id)
        {
            return Err(SubagentError::new(
                format!(
                    "subagent tree \"{}\" is draining; the operation was not admitted",
                    root.id
                ),
                SubagentErrorCode::Draining,
            ));
        }
        if self
            .resident
            .lock()
            .expect("resident map poisoned")
            .get(&agent.id)
            .is_some_and(|activation| activation.closing())
        {
            return Err(SubagentError::new(
                format!("subagent \"{}\" is closing", agent.id),
                SubagentErrorCode::ActivationClosing,
            ));
        }
        Ok(())
    }

    /// Reject one child identity already owned by a live Agent or Session.
    fn assert_child_id_available(&self, child_id: &SessionId) -> Result<(), SubagentError> {
        if self
            .resident
            .lock()
            .expect("resident map poisoned")
            .contains_key(child_id)
            || self.adapter.live_agent(child_id).is_some()
            || self.adapter.session_exists(child_id)
        {
            return Err(SubagentError::new(
                format!("subagent \"{child_id}\" already exists"),
                SubagentErrorCode::DuplicateChild,
            ));
        }
        Ok(())
    }

    fn reserve_name(
        &self,
        parent: &Agent,
        requested: Option<&str>,
    ) -> Result<crate::units::u021a::names::SiblingNameReservation<SessionId>, SubagentError> {
        self.names.reserve(
            parent.id.clone(),
            &catalog_names(&self.adapter.catalog_of(parent)),
            requested,
        )
    }

    fn track_startup(
        self: &Arc<Self>,
        root: &Agent,
    ) -> Result<(u64, AbortSignal, watch::Receiver<bool>), SubagentError> {
        self.assert_admitting(root)?;
        let id = self.next_materialization.fetch_add(1, Ordering::SeqCst);
        let (controller, signal) = AbortController::new();
        let (done_tx, done_rx) = watch::channel(false);
        self.materializations
            .lock()
            .expect("materializations poisoned")
            .insert(
                id,
                Arc::new(Materialization {
                    root_id: root.id.clone(),
                    controller,
                    done_tx,
                }),
            );
        Ok((id, signal, done_rx))
    }

    fn finish_startup(&self, id: u64) {
        if let Some(materialization) = self
            .materializations
            .lock()
            .expect("materializations poisoned")
            .remove(&id)
        {
            let _ = materialization.done_tx.send(true);
        }
    }

    async fn resolve_directory(
        &self,
        parent: &Agent,
        cwd: Option<&str>,
        signal: &AbortSignal,
    ) -> Result<String, SubagentError> {
        if signal.aborted() {
            return Err(SubagentError::new(
                "subagent startup was cancelled",
                SubagentErrorCode::Cancelled,
            ));
        }
        self.adapter
            .ensure_working_directory(parent, cwd, signal)
            .await
    }

    /// Start an external backend under activation ownership.
    pub async fn start_external(
        self: &Arc<Self>,
        spec: SubagentActivationSpec,
        provider: Arc<dyn SubagentProvider>,
    ) -> Result<Arc<dyn SubagentActivation>, SubagentError> {
        let parent = spec.parent.clone();
        self.assert_admitting(&parent)?;
        let (root, ancestors) = self.ancestry_for_child(&parent)?;
        if spec.delivery == ActivationDelivery::Caller && spec.name.is_some() {
            return Err(SubagentError::new(
                "agent names require a cataloged child; caller-delivered external runs are not cataloged",
                SubagentErrorCode::UnsupportedCapability,
            ));
        }
        let reservation = if spec.delivery == ActivationDelivery::Parent {
            Some(self.reserve_name(&parent, spec.name.as_deref())?)
        } else {
            None
        };
        let parent_path = self.path_of(&parent, &root);
        let reserved_name = reservation.as_ref().map(|item| item.name().to_owned());
        let path = join_agent_path(parent_path.as_deref(), reserved_name.as_deref());
        let startup = self.track_startup(&root);
        if startup.is_err()
            && let Some(reservation) = &reservation
        {
            reservation.release();
        }
        let (startup_id, startup_signal, _) = startup?;
        let result = self
            .start_external_tracked(
                spec,
                provider,
                root,
                ancestors,
                path,
                reserved_name,
                startup_signal,
                startup_id,
            )
            .await;
        if let Some(reservation) = &reservation {
            reservation.release();
        }
        self.finish_startup(startup_id);
        result
    }

    async fn start_external_tracked(
        self: &Arc<Self>,
        spec: SubagentActivationSpec,
        provider: Arc<dyn SubagentProvider>,
        root: Agent,
        ancestors: Vec<SessionId>,
        path: Option<String>,
        reserved_name: Option<String>,
        startup_signal: AbortSignal,
        _startup_id: u64,
    ) -> Result<Arc<dyn SubagentActivation>, SubagentError> {
        let parent = spec.parent.clone();
        let cwd = self
            .resolve_directory(&parent, spec.cwd.as_deref(), &startup_signal)
            .await?;
        let slot = self
            .root_pool(&root)
            .reserve((self.max_active_subagents)())?;
        let request = ResolvedSubagentStartRequest {
            cwd,
            inner: SubagentStartRequest {
                cwd: spec.cwd.clone(),
                agent_preset: spec.agent_preset.clone(),
                label: Some(spec.label.clone()),
                prompt: spec.prompt.clone(),
                parent: parent.clone(),
                signal: startup_signal.clone(),
                agent_options: spec.agent_options.clone(),
                output_schema: spec.output_schema.clone(),
                max_depth: spec.max_depth,
            },
        };
        let (controller, controller_signal) = AbortController::new();
        let startup_cancel_signal = startup_signal.clone();
        let cancellation_forwarder = controller.clone();
        dsh_prelude::tokio::spawn(async move {
            startup_cancel_signal.aborted_future().await;
            cancellation_forwarder.abort();
        });
        let mut request = request;
        request.inner.signal = controller_signal;
        let run = match provider.start(request).await {
            Ok(run) => run,
            Err(error) => {
                drop(slot);
                return Err(error);
            }
        };
        let run: Arc<dyn SubagentRun> = run.into();
        if let Err(error) = self.assert_child_id_available(&run.id()) {
            let _ = run.dispose().await;
            drop(slot);
            return Err(error);
        }
        let activation = self.publish_activation(
            root,
            ancestors,
            path.clone(),
            spec.provider.clone(),
            spec.delivery,
            ActivationResource::External { run, controller },
            slot,
        );
        if let Err(error) = self.assert_admitting(&parent) {
            let _ = self.dispose_activation(Arc::clone(&activation), true).await;
            return Err(error);
        }
        if startup_signal.aborted() {
            let _ = self.dispose_activation(Arc::clone(&activation), true).await;
            return Err(SubagentError::new(
                "subagent startup was cancelled",
                SubagentErrorCode::Cancelled,
            ));
        }
        if spec.delivery == ActivationDelivery::Parent {
            let label = spec.label.clone();
            let data = establish_external_catalog_child_data(
                activation.child_id.clone(),
                dsh_prelude::chrono::Utc::now().timestamp_millis().max(0) as u64,
                label,
                reserved_name.clone().unwrap_or_default(),
            );
            self.adapter.append_parent_catalog(&parent, data)?;
        }
        self.accept(activation.clone());
        Ok(Arc::new(ManagedActivationReceipt {
            activation,
            manager: Arc::downgrade(self),
            message_id: None,
        }))
    }

    fn publish_activation(
        &self,
        root: Agent,
        ancestors: Vec<SessionId>,
        path: Option<String>,
        provider: String,
        delivery: ActivationDelivery,
        resource: ActivationResource,
        slot: ActivationSlot,
    ) -> Arc<ManagedActivation> {
        let child_id = match &resource {
            ActivationResource::Local { handle, .. } => handle.agent().id,
            ActivationResource::External { run, .. } => run.id(),
        };
        let (close_tx, close_rx) = watch::channel(None);
        let (result_tx, result_rx) = watch::channel(None);
        let activation = Arc::new(ManagedActivation {
            child_id,
            run_id: SubagentRunId::new(Uuid::new_v4().to_string()),
            provider,
            root,
            ancestors,
            path,
            delivery,
            resource,
            accepted: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            close_tx,
            close_rx,
            result_tx,
            result_rx,
            release_slot: Mutex::new(Some(slot)),
            generation: 0,
        });
        self.resident
            .lock()
            .expect("resident map poisoned")
            .insert(activation.child_id.clone(), Arc::clone(&activation));
        self.lifecycle
            .emit(SubagentLifecycleEvent::Start(SubagentRunInfo {
                run_id: activation.run_id.clone(),
                provider: activation.provider.clone(),
                parent_session_id: activation
                    .ancestors
                    .last()
                    .cloned()
                    .unwrap_or_else(|| activation.root.id.clone()),
                id: activation.child_id.clone(),
                local: activation.is_local(),
            }));
        activation
    }

    /// Record acceptance and begin settlement observation before returning the receipt.
    pub fn accept(self: &Arc<Self>, activation: Arc<ManagedActivation>) {
        activation.accepted.store(true, Ordering::SeqCst);
        let manager = Arc::clone(self);
        dsh_prelude::tokio::spawn(async move {
            match &activation.resource {
                ActivationResource::External { run, .. } => {
                    let result = run.result().await;
                    let _ = result;
                    if !activation.closing() {
                        let _ = manager.dispose_activation(activation, false).await;
                    }
                }
                ActivationResource::Local { .. } => {
                    manager.watch_local_settlement(activation).await;
                }
            }
        });
    }

    async fn watch_local_settlement(self: &Arc<Self>, activation: Arc<ManagedActivation>) {
        let Some(handle) = activation.local_handle() else {
            return;
        };
        loop {
            handle.when_idle().await;
            if activation.closing() {
                return;
            }
            let readiness = self.settlement_state(&activation);
            match readiness {
                SettlementState::Closed => return,
                SettlementState::Retry => continue,
                SettlementState::Wait => handle.wait_for_activity().await,
                SettlementState::Ready => {
                    let _ = handle.flush().await;
                    if !handle.try_run_maintenance().await {
                        handle.wait_for_activity().await;
                        continue;
                    }
                    if !activation.closing() {
                        if let Err(error) =
                            self.finish_disposal(Arc::clone(&activation), false).await
                        {
                            // Settlement owns the report: teardown failure must not starve peers.
                            self.lifecycle
                                .emit(SubagentLifecycleEvent::End(SubagentRunEndInfo {
                                    info: self.run_info(&activation),
                                    stop_reason: SubagentStopReason::Error,
                                    last_assistant_message: None,
                                }));
                            let _ = error;
                        }
                    }
                    return;
                }
            }
        }
    }

    fn settlement_state(&self, activation: &Arc<ManagedActivation>) -> SettlementState {
        if activation.closing() {
            return SettlementState::Closed;
        }
        let Some(handle) = activation.local_handle() else {
            return SettlementState::Closed;
        };
        let (next_turn, next_step) = handle.inbox_lengths();
        if handle.unresolved_failure_at().is_none() && (next_turn > 0 || next_step > 0) {
            SettlementState::Wait
        } else {
            SettlementState::Ready
        }
    }

    /// Stop and release one activation. Concurrent callers share the same close transaction.
    pub async fn dispose_activation(
        self: &Arc<Self>,
        activation: Arc<ManagedActivation>,
        stop: bool,
    ) -> Result<(), SubagentError> {
        if activation.closing.swap(true, Ordering::SeqCst) {
            return activation.close_result().await;
        }
        let manager = Arc::clone(self);
        let closing_activation = Arc::clone(&activation);
        dsh_prelude::tokio::spawn(async move {
            let result = manager
                .finish_disposal(closing_activation.clone(), stop)
                .await;
            let _ = closing_activation.close_tx.send(Some(result));
        });
        activation.close_result().await
    }

    /// Stop and release one instance without affecting its creation descendants.
    async fn finish_disposal(
        &self,
        activation: Arc<ManagedActivation>,
        stop: bool,
    ) -> Result<(), SubagentError> {
        let mut failures = Vec::new();
        let mut result = SubagentResult {
            output: Vec::new(),
            structured: None,
            diagnostic: None,
            stop_reason: SubagentStopReason::Error,
        };
        let mut result_failure: Option<SubagentError> = None;

        match &activation.resource {
            ActivationResource::External { run, controller } => {
                if stop {
                    controller.abort();
                }
                match run.result().await {
                    Ok(captured) => result = captured,
                    Err(error) => {
                        result_failure = Some(error.clone());
                        failures.push(SubagentError::with_cause(
                            format!(
                                "subagent \"{}\" activation teardown failed: {}",
                                activation.child_id, error.message
                            ),
                            SubagentErrorCode::ActivationTeardownFailed,
                            error.message,
                        ));
                    }
                }
                if let Err(error) = run.dispose().await {
                    failures.push(SubagentError::with_cause(
                        format!(
                            "subagent \"{}\" activation handle disposal failed: {}",
                            activation.child_id, error.message
                        ),
                        SubagentErrorCode::ActivationTeardownFailed,
                        error.message,
                    ));
                }
            }
            ActivationResource::Local {
                handle,
                output_start,
                structured,
                ..
            } => {
                if stop {
                    let _ = handle.cancel(CancelKind::Parent, false);
                    handle.when_idle().await;
                    let _ = handle.flush().await;
                }
                let events = handle.snapshot_events(*output_start);
                let local = crate::units::u021a::activation::LocalActivationState {
                    base: crate::units::u021a::activation::ActivationBase {
                        child_id: activation.child_id.clone(),
                        run_id: activation.run_id.clone(),
                        provider: activation.provider.clone(),
                        root: activation.root.clone(),
                        ancestors: activation.ancestors.clone(),
                        path: activation.path.clone(),
                        delivery: activation.delivery,
                        accepted: activation.accepted(),
                    },
                    agent: handle.agent(),
                    output_start: *output_start,
                    structured: structured.clone(),
                    failure_at: handle.unresolved_failure_at(),
                    omit_closing_text: false,
                };
                result = crate::units::u021a::activation::capture_local_result(&local, &events);
                if let Err(error) = handle.dispose().await {
                    failures.push(SubagentError::with_cause(
                        format!(
                            "subagent \"{}\" activation handle disposal failed: {}",
                            activation.child_id, error.message
                        ),
                        SubagentErrorCode::ActivationTeardownFailed,
                        error.message,
                    ));
                }
            }
        }

        self.resident
            .lock()
            .expect("resident map poisoned")
            .remove(&activation.child_id);
        activation.release_capacity();
        let teardown_failed = !failures.is_empty();
        let terminal = if teardown_failed {
            SubagentResult {
                output: Vec::new(),
                structured: None,
                diagnostic: None,
                stop_reason: SubagentStopReason::Error,
            }
        } else {
            result.clone()
        };
        self.notify_settlement(&activation, &result);
        self.lifecycle
            .emit(SubagentLifecycleEvent::End(SubagentRunEndInfo {
                info: self.run_info(&activation),
                stop_reason: terminal.stop_reason.clone(),
                last_assistant_message: (!terminal.output.is_empty())
                    .then(|| terminal.output.clone()),
            }));
        let _ = activation.result_tx.send(Some(match result_failure {
            None => Ok(result),
            Some(error) => Err(error),
        }));
        if failures.len() == 1 {
            Err(failures.remove(0))
        } else if failures.len() > 1 {
            Err(SubagentError::new(
                format!(
                    "subagent \"{}\" activation teardown failed at {} boundaries: {}",
                    activation.child_id,
                    failures.len(),
                    failures
                        .iter()
                        .map(|failure| failure.message.clone())
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
                SubagentErrorCode::ActivationTeardownFailed,
            ))
        } else {
            Ok(())
        }
    }

    fn run_info(&self, activation: &Arc<ManagedActivation>) -> SubagentRunInfo {
        SubagentRunInfo {
            run_id: activation.run_id.clone(),
            provider: activation.provider.clone(),
            parent_session_id: activation
                .ancestors
                .last()
                .cloned()
                .unwrap_or_else(|| activation.root.id.clone()),
            id: activation.child_id.clone(),
            local: activation.is_local(),
        }
    }

    /// Deliver the captured execution result to the durable direct parent after cleanup.
    fn notify_settlement(&self, activation: &Arc<ManagedActivation>, terminal: &SubagentResult) {
        if !activation.accepted() || activation.delivery == ActivationDelivery::Caller {
            return;
        }
        let Some(parent_id) = activation.ancestors.last() else {
            return;
        };
        let Some(parent) = self.adapter.live_agent(parent_id) else {
            return;
        };
        if !self.adapter.parent_notice_available(&parent) {
            return;
        }
        let continuable = activation.is_local();
        let omit = match &activation.resource {
            ActivationResource::Local {
                omit_closing_text, ..
            } => omit_closing_text.load(Ordering::SeqCst),
            ActivationResource::External { .. } => false,
        };
        let message = create_settlement_message(
            activation.child_id.clone(),
            &agent_address(activation.path.as_deref(), activation.child_id.as_str()),
            terminal,
            continuable,
            omit,
        );
        let runtime_message = RuntimeUserMessage::new(
            message.content,
            dsh_prelude::serde_json::to_value(&message.source).unwrap_or(Value::Null),
        );
        let delivery = if parent.status_is_idle() {
            SubagentDelivery::Queue
        } else {
            SubagentDelivery::Steer
        };
        let _ = match delivery {
            SubagentDelivery::Queue => parent.followup(runtime_message),
            SubagentDelivery::Steer => parent.steer(runtime_message),
        };
    }

    /// Interrupt one live child's current execution under trusted user or exact ancestor authority.
    pub fn interrupt(
        &self,
        target_session_id: &SessionId,
        authority: SubagentInterruptAuthority,
    ) -> Result<(), SubagentError> {
        if let SubagentInterruptAuthority::Ancestor { agent } = &authority {
            if !self.adapter.is_exact_live_agent(agent) {
                return Err(SubagentError::new(
                    format!(
                        "interrupting \"{target_session_id}\" requires the exact live ancestor agent"
                    ),
                    SubagentErrorCode::Unauthorized,
                ));
            }
            if agent.id == *target_session_id {
                return Err(SubagentError::new(
                    format!("agent \"{}\" cannot interrupt itself", agent.id),
                    SubagentErrorCode::Unauthorized,
                ));
            }
        }
        let Some(activation) = self
            .resident
            .lock()
            .expect("resident map poisoned")
            .get(target_session_id)
            .cloned()
        else {
            return Ok(());
        };
        if let SubagentInterruptAuthority::Ancestor { agent } = &authority {
            let root = self.root_of(agent)?;
            if root.id != activation.root.id || !activation.ancestors.contains(&agent.id) {
                return Err(SubagentError::new(
                    format!(
                        "subagent \"{target_session_id}\" is not a live descendant of agent \"{}\"",
                        agent.id
                    ),
                    SubagentErrorCode::Unauthorized,
                ));
            }
        }
        if activation.closing() {
            return Ok(());
        }
        let kind = match authority {
            SubagentInterruptAuthority::User => CancelKind::User,
            SubagentInterruptAuthority::Ancestor { .. } => CancelKind::Parent,
        };
        match &activation.resource {
            ActivationResource::Local { handle, .. } => handle.cancel(kind, true),
            ActivationResource::External { controller, .. } => {
                controller.abort();
                Ok(())
            }
        }
    }

    /// Close admission and stop all instances in every tree, awaiting admitted startup and cleanup.
    pub async fn drain(self: &Arc<Self>) -> Result<(), SubagentError> {
        self.draining.store(true, Ordering::SeqCst);
        for materialization in self
            .materializations
            .lock()
            .expect("materializations poisoned")
            .values()
        {
            materialization.controller.abort();
        }
        let activations: Vec<_> = self
            .resident
            .lock()
            .expect("resident map poisoned")
            .values()
            .cloned()
            .collect();
        self.dispose_roots(activations, "activation(s)").await
    }

    /// Stop every member of the selected subagent trees; ordinary members do not close a tree.
    pub async fn drain_descendants(
        self: &Arc<Self>,
        parents: &[Agent],
    ) -> Result<(), SubagentError> {
        let mut roots = HashSet::new();
        for root in parents {
            if self.adapter.is_exact_live_agent(root)
                && self
                    .root_of(root)
                    .is_ok_and(|resolved| resolved.id == root.id)
            {
                roots.insert(root.id.clone());
            }
        }
        self.closing_roots
            .lock()
            .expect("closing roots poisoned")
            .extend(roots.iter().cloned());
        for materialization in self
            .materializations
            .lock()
            .expect("materializations poisoned")
            .values()
        {
            if roots.contains(&materialization.root_id) {
                materialization.controller.abort();
            }
        }
        let targets = self
            .resident
            .lock()
            .expect("resident map poisoned")
            .values()
            .filter(|activation| roots.contains(&activation.root.id))
            .cloned()
            .collect();
        self.dispose_roots(targets, "scoped activation(s)").await
    }

    async fn dispose_roots(
        self: &Arc<Self>,
        activations: Vec<Arc<ManagedActivation>>,
        failure_subject: &str,
    ) -> Result<(), SubagentError> {
        let mut failures = Vec::new();
        for activation in activations {
            if let Err(error) = self.dispose_activation(activation, true).await {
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
                    failure_subject,
                    failures.join("; ")
                ),
                SubagentErrorCode::ActivationTeardownFailed,
            ))
        }
    }

    /// Deliver model-authored content to another member of the same tree.
    pub async fn send_message(
        self: &Arc<Self>,
        sender: Agent,
        target_id: SessionId,
        content: Vec<ContentBlock>,
        options: SubagentSendMessageOptions,
    ) -> Result<MessageId, SubagentError> {
        if options.signal.aborted() {
            return Err(SubagentError::new(
                "subagent message was cancelled",
                SubagentErrorCode::Cancelled,
            ));
        }
        let root = self.root_of(&sender)?;
        if sender.id == target_id {
            return Err(SubagentError::new(
                "send_message requires another agent in the subagent tree",
                SubagentErrorCode::Unauthorized,
            ));
        }
        self.assert_admitting(&sender)?;
        let sender_name =
            agent_address(self.path_of(&sender, &root).as_deref(), sender.id.as_str());
        let message = create_agent_message(sender.id.clone(), &sender_name, content);
        let source = dsh_prelude::serde_json::to_value(&message.source).unwrap_or(Value::Null);
        let sender_activation = self
            .resident
            .lock()
            .expect("resident map poisoned")
            .get(&sender.id)
            .cloned();
        let target_for_omit = target_id.clone();
        self.deliver_to_member(
            root,
            target_id,
            message.content,
            ChildDeliveryOptions {
                delivery: SubagentDelivery::Steer,
                source,
                signal: options.signal,
                authorize: Some(Arc::new(move || Ok(()))),
                on_accepted: Some(Arc::new(move || {
                    if let Some(activation) = &sender_activation
                        && activation.ancestors.last() == Some(&target_for_omit)
                        && let ActivationResource::Local {
                            omit_closing_text, ..
                        } = &activation.resource
                    {
                        omit_closing_text.store(true, Ordering::SeqCst);
                    }
                })),
            },
        )
        .await
    }

    /// Deliver one host-authored prompt through the target's live tree root.
    pub async fn deliver_prompt(
        self: &Arc<Self>,
        child_id: SessionId,
        content: Vec<ContentBlock>,
        options: ChildDeliveryOptions,
    ) -> Result<MessageId, SubagentError> {
        if options.signal.aborted() {
            return Err(SubagentError::new(
                "subagent prompt was cancelled",
                SubagentErrorCode::Cancelled,
            ));
        }
        let root = self
            .resident
            .lock()
            .expect("resident map poisoned")
            .get(&child_id)
            .map(|activation| activation.root.clone());
        let root = match root {
            Some(root) => root,
            None => {
                let observation = self
                    .observe_continuation(&child_id, &options.signal)
                    .await?;
                self.resolve_creation_ancestry(&observation, None, &options.signal)
                    .await?
                    .0
            }
        };
        self.deliver_to_member(root, child_id, content, options)
            .await
    }

    async fn observe_continuation(
        &self,
        child_id: &SessionId,
        signal: &AbortSignal,
    ) -> Result<SessionObservationData, SubagentError> {
        match self.adapter.observe_session(child_id, signal).await {
            Ok(observation) => Ok(observation),
            Err(error) => {
                if signal.aborted() {
                    Err(SubagentError::new(
                        "subagent continuation was cancelled",
                        SubagentErrorCode::Cancelled,
                    ))
                } else {
                    Err(SubagentError::with_cause(
                        format!("subagent \"{child_id}\" is unavailable"),
                        SubagentErrorCode::NotResumable,
                        error.message,
                    ))
                }
            }
        }
    }

    /// Resolve verified creation ancestry from catalog facts without activating ancestors.
    async fn resolve_creation_ancestry(
        &self,
        source: &SessionObservationData,
        expected_root: Option<&Agent>,
        signal: &AbortSignal,
    ) -> Result<(Agent, Vec<SessionId>, Option<String>), SubagentError> {
        if signal.aborted() {
            return Err(SubagentError::new(
                "subagent continuation was cancelled",
                SubagentErrorCode::Cancelled,
            ));
        }
        let mut ancestors = Vec::<SessionId>::new();
        let mut names = Vec::<Option<String>>::new();
        let mut seen = HashSet::from([source.header.id.clone()]);
        let mut current = source.clone();
        loop {
            let Some(parent_id) = current.header.parent_session.clone() else {
                break;
            };
            if current.header.origin != Some(dsh_core::session_header::SessionOrigin::Subagent) {
                break;
            }
            if seen.contains(&parent_id) {
                return Err(SubagentError::new(
                    "cyclic subagent creation ancestry",
                    SubagentErrorCode::Unauthorized,
                ));
            }
            seen.insert(parent_id.clone());
            let parent = self.observe_continuation(&parent_id, signal).await?;
            let catalog = parent.subagent_catalog.clone().unwrap_or_default();
            let Some(entry) = catalog
                .iter()
                .find(|entry| entry.id() == &current.header.id)
            else {
                return Err(SubagentError::new(
                    "subagent is absent from its creator catalog",
                    SubagentErrorCode::Unauthorized,
                ));
            };
            ancestors.insert(0, parent_id.clone());
            names.insert(0, entry.name().map(ToOwned::to_owned));
            if let Some(root) = expected_root
                && parent_id == root.id
            {
                let path = path_from_names(&names);
                return Ok((root.clone(), ancestors, path));
            }
            current = parent;
        }
        if expected_root.is_none() && !ancestors.is_empty() {
            let root_id = current.header.id.clone();
            let Some(root_handle) = self.adapter.live_agent(&root_id) else {
                return Err(SubagentError::new(
                    "subagent tree root is not live",
                    SubagentErrorCode::ContinuationUnavailable,
                ));
            };
            let root = root_handle.agent();
            if self.root_of(&root)?.id != root.id {
                return Err(SubagentError::new(
                    "subagent tree root is not live",
                    SubagentErrorCode::ContinuationUnavailable,
                ));
            }
            let path = path_from_names(&names);
            return Ok((root, ancestors, path));
        }
        Err(SubagentError::new(
            format!(
                "agent \"{}\" is not a member of this subagent tree",
                source.header.id
            ),
            SubagentErrorCode::Unauthorized,
        ))
    }

    /// Serialize target restoration and inbox admission; closure is retried after it settles.
    async fn deliver_to_member(
        self: &Arc<Self>,
        root: Agent,
        child_id: SessionId,
        content: Vec<ContentBlock>,
        options: ChildDeliveryOptions,
    ) -> Result<MessageId, SubagentError> {
        loop {
            self.assert_admitting(&root)?;
            if options.signal.aborted() {
                return Err(SubagentError::new(
                    "subagent delivery was cancelled",
                    SubagentErrorCode::Cancelled,
                ));
            }
            if child_id == root.id {
                let Some(handle) = self.adapter.live_agent(&root.id) else {
                    return Err(SubagentError::new(
                        "subagent tree root is not live",
                        SubagentErrorCode::ContinuationUnavailable,
                    ));
                };
                self.assert_image_capable(&handle.agent(), &content, &options.signal)
                    .await?;
                if let Some(authorize) = &options.authorize {
                    authorize()?;
                }
                self.assert_admitting(&root)?;
                let message = RuntimeUserMessage::new(content.clone(), options.source.clone());
                let id = message.id.clone();
                match options.delivery {
                    SubagentDelivery::Queue => handle.followup(message)?,
                    SubagentDelivery::Steer => handle.steer(message)?,
                }
                if let Some(on_accepted) = &options.on_accepted {
                    on_accepted();
                }
                return Ok(id);
            }
            let activation = self
                .resident
                .lock()
                .expect("resident map poisoned")
                .get(&child_id)
                .cloned();
            let activation = match activation {
                Some(activation) => activation,
                None => {
                    self.restore_target(&root, &child_id, &options.signal)
                        .await?
                }
            };
            if activation.root.id != root.id {
                return Err(SubagentError::new(
                    "target belongs to another subagent tree",
                    SubagentErrorCode::Unauthorized,
                ));
            }
            if activation.closing() {
                let _ = activation.close_result().await;
                continue;
            }
            let Some(handle) = activation.local_handle() else {
                return Err(SubagentError::new(
                    format!("subagent \"{child_id}\" does not accept follow-up input"),
                    SubagentErrorCode::NotContinuable,
                ));
            };
            self.assert_image_capable(&handle.agent(), &content, &options.signal)
                .await?;
            let message_id = self.submit_admitted(&activation, content.clone(), &options, &root)?;
            if !activation.accepted() {
                self.accept(activation);
            }
            return Ok(message_id);
        }
    }

    /// Reconstruct only the target under its live tree root.
    async fn restore_target(
        self: &Arc<Self>,
        root: &Agent,
        child_id: &SessionId,
        signal: &AbortSignal,
    ) -> Result<Arc<ManagedActivation>, SubagentError> {
        let source = self.observe_continuation(child_id, signal).await?;
        self.assert_admitting(root)?;
        let own_start = source.inherited_event_count.get() as usize;
        let own_events = if own_start <= source.events.len() {
            &source.events[own_start..]
        } else {
            &[]
        };
        let descriptor = match fold_subagent_descriptor(own_events) {
            Ok(descriptor) => descriptor,
            Err(error) => {
                return Err(SubagentError::with_cause(
                    format!(
                        "subagent \"{child_id}\" has a corrupt continuation descriptor and cannot be resumed; choose a different target"
                    ),
                    SubagentErrorCode::NotResumable,
                    error,
                ));
            }
        };
        let Some(SubagentDescriptorData::Continuable(descriptor)) = descriptor else {
            return Err(SubagentError::new(
                format!(
                    "subagent \"{child_id}\" has no supported continuation state and cannot be resumed; choose a different target"
                ),
                SubagentErrorCode::NotResumable,
            ));
        };
        let (resolved_root, ancestors, path) = self
            .resolve_creation_ancestry(&source, Some(root), signal)
            .await?;
        let slot = self
            .root_pool(&resolved_root)
            .reserve((self.max_active_subagents)())?;
        let agent_options = AgentOptions {
            provider: descriptor.agent_provider.clone(),
            model: descriptor.agent_model.clone(),
            reasoning_effort: descriptor.agent_reasoning_effort.clone(),
            ..AgentOptions::default()
        };
        let agent_preset = source
            .agent_preset
            .clone()
            .unwrap_or_else(|| source.header.agent_preset.clone());
        let handle = match self
            .adapter
            .resume_child(ResumeChildRequest {
                child_id: child_id.clone(),
                agent_options,
                agent_preset,
                persona: descriptor.persona.clone(),
                tool_filter: descriptor.tool_filter.clone(),
                signal: signal.clone(),
            })
            .await
        {
            Ok(handle) => handle,
            Err(error) => {
                drop(slot);
                if signal.aborted() {
                    return Err(SubagentError::new(
                        "subagent continuation was cancelled",
                        SubagentErrorCode::Cancelled,
                    ));
                }
                return Err(error);
            }
        };
        let output_start = handle.current_log_offset();
        Ok(self.publish_activation(
            resolved_root,
            ancestors,
            path,
            descriptor.provider.clone(),
            ActivationDelivery::Parent,
            ActivationResource::Local {
                handle,
                output_start,
                structured: None,
                omit_closing_text: AtomicBool::new(false),
            },
            slot,
        ))
    }

    fn submit_admitted(
        &self,
        activation: &Arc<ManagedActivation>,
        content: Vec<ContentBlock>,
        options: &ChildDeliveryOptions,
        parent: &Agent,
    ) -> Result<MessageId, SubagentError> {
        let message = RuntimeUserMessage::new(content, options.source.clone());
        let message_id = message.id.clone();
        if options.signal.aborted() {
            return Err(SubagentError::new(
                "subagent delivery was cancelled",
                SubagentErrorCode::Cancelled,
            ));
        }
        if let Some(authorize) = &options.authorize {
            authorize()?;
        }
        self.assert_admitting(parent)?;
        self.deliver(activation, message, options.delivery)?;
        if let Some(on_accepted) = &options.on_accepted {
            on_accepted();
        }
        Ok(message_id)
    }

    /// Admit local input synchronously before teardown can begin.
    fn deliver(
        &self,
        activation: &Arc<ManagedActivation>,
        message: RuntimeUserMessage,
        delivery: SubagentDelivery,
    ) -> Result<(), SubagentError> {
        if activation.closing() {
            return Err(SubagentError::new(
                "subagent activation is being disposed; the message was not accepted",
                SubagentErrorCode::ActivationClosing,
            ));
        }
        let ActivationResource::Local {
            handle, structured, ..
        } = &activation.resource
        else {
            return Err(SubagentError::new(
                format!(
                    "subagent \"{}\" does not accept follow-up input",
                    activation.child_id
                ),
                SubagentErrorCode::NotContinuable,
            ));
        };
        if structured
            .as_ref()
            .is_some_and(|item| !item.accepts_input())
        {
            return Err(SubagentError::new(
                "subagent is submitting or has submitted its structured result; the message was not accepted",
                SubagentErrorCode::InputClosed,
            ));
        }
        match delivery {
            SubagentDelivery::Steer => handle.steer(message),
            SubagentDelivery::Queue => handle.followup(message),
        }
    }

    async fn assert_image_capable(
        &self,
        agent: &Agent,
        content: &[ContentBlock],
        signal: &AbortSignal,
    ) -> Result<(), SubagentError> {
        if !content.iter().any(ContentBlock::is_image) {
            return Ok(());
        }
        if !self.adapter.model_accepts_images(agent, signal).await? {
            return Err(SubagentError::new(
                format!(
                    "Model \"{}\" does not support image input.",
                    agent.options.model.clone().unwrap_or_default()
                ),
                SubagentErrorCode::ModelDoesNotSupportImages,
            ));
        }
        Ok(())
    }

    /// Resolve a slash-separated agent path through catalog observations along the path.
    pub async fn resolve_agent_path(
        &self,
        root: &Agent,
        name: &str,
        signal: AbortSignal,
    ) -> Result<Option<SessionId>, SubagentError> {
        if name == ROOT_AGENT_NAME {
            return Ok(Some(root.id.clone()));
        }
        let adapter = Arc::clone(&self.adapter);
        let read_signal = signal.clone();
        crate::units::u021a::list_children::resolve_agent_path_with(
            root.id.clone(),
            name,
            move |session_id| {
                let adapter = Arc::clone(&adapter);
                let read_signal = read_signal.clone();
                async move {
                    adapter
                        .observe_session(&session_id, &read_signal)
                        .await
                        .map(|observation| observation.subagent_catalog.unwrap_or_default())
                        .map_err(
                            |error| crate::units::u021a::list_children::CatalogReadError {
                                message: error.message,
                                code: Some(error.code.as_str().to_owned()),
                            },
                        )
                }
            },
        )
        .await
        .map_err(|error| {
            SubagentError::new(
                error.message,
                SubagentErrorCode::SubagentControlQueryUnavailable,
            )
        })
    }

    /// Start one continuable background child and resolve at initial inbox acceptance.
    pub async fn start_local(
        self: &Arc<Self>,
        spec: SubagentActivationSpec,
        provider: Arc<dyn SubagentProvider>,
    ) -> Result<Arc<dyn SubagentActivation>, SubagentError> {
        let parent = spec.parent.clone();
        self.assert_admitting(&parent)?;
        let (root, ancestors) = self.ancestry_for_child(&parent)?;
        let reservation = self.reserve_name(&parent, spec.name.as_deref())?;
        let parent_path = self.path_of(&parent, &root);
        let path = join_agent_path(parent_path.as_deref(), Some(reservation.name()));
        let startup = self.track_startup(&root);
        if startup.is_err() {
            reservation.release();
        }
        let (startup_id, startup_signal, _) = startup?;
        let result = self
            .start_local_tracked(
                spec,
                provider,
                root,
                ancestors,
                path,
                reservation.name().to_owned(),
                startup_signal,
            )
            .await;
        reservation.release();
        self.finish_startup(startup_id);
        result
    }

    async fn start_local_tracked(
        self: &Arc<Self>,
        spec: SubagentActivationSpec,
        provider: Arc<dyn SubagentProvider>,
        root: Agent,
        ancestors: Vec<SessionId>,
        path: Option<String>,
        reserved_name: String,
        startup_signal: AbortSignal,
    ) -> Result<Arc<dyn SubagentActivation>, SubagentError> {
        let parent = spec.parent.clone();
        if spec.delivery == ActivationDelivery::Parent {
            // Continuable children always need persistence for durable resume.
            // The adapter reports it as part of session creation; this explicit
            // check preserves the source's fail-loud boundary for reserved ids.
            if let Some(child_id) = &spec.child_id {
                if self
                    .adapter
                    .persisted_exists(child_id, &startup_signal)
                    .await?
                {
                    return Err(SubagentError::new(
                        format!("subagent \"{child_id}\" already exists"),
                        SubagentErrorCode::DuplicateChild,
                    ));
                }
            }
        }
        let child_id = spec
            .child_id
            .clone()
            .unwrap_or_else(|| SessionId::from(Uuid::new_v4().to_string()));
        self.assert_child_id_available(&child_id)?;
        let child_depth = resolve_child_depth(&parent, spec.max_depth)?;
        let agent_options =
            resolve_child_agent_options(&parent, None, spec.agent_options.as_ref(), child_depth);
        let descriptor_input =
            crate::units::u021a::descriptor::ContinuableSubagentDescriptorInput {
                mode: "continuable".to_owned(),
                provider: spec.provider.clone(),
                label: spec.label.clone(),
                agent_provider: agent_options.provider.clone(),
                agent_model: agent_options.model.clone(),
                agent_reasoning_effort: agent_options.reasoning_effort.clone(),
                persona: None,
                tool_filter: None,
            };
        let descriptor = snapshot_subagent_descriptor(descriptor_input)
            .map(SubagentDescriptorData::Continuable)
            .map_err(|error| SubagentError::new(error, SubagentErrorCode::UnsupportedCapability))?;
        let delegated_policies = self.adapter.capture_delegated_policies(&parent);
        let cwd = self
            .resolve_directory(&parent, spec.cwd.as_deref(), &startup_signal)
            .await?;
        let prepared: ContinuableCreateSpec = provider
            .prepare_continuable(ContinuableCreateRequest {
                cwd: cwd.clone(),
                session_id: child_id.clone(),
                parent: parent.clone(),
                signal: startup_signal.clone(),
            })
            .await?;
        if startup_signal.aborted() {
            return Err(SubagentError::new(
                "subagent startup was cancelled",
                SubagentErrorCode::Cancelled,
            ));
        }
        self.assert_admitting(&parent)?;
        let inherited_event_count =
            SessionLogOffset::try_from(prepared.seed.as_ref().map_or(0usize, Vec::len) as u64)
                .map_err(|_| {
                    SubagentError::new(
                        "invalid inherited event count",
                        SubagentErrorCode::InvalidDepth,
                    )
                })?;
        let meta = child_session_meta(
            &parent,
            child_depth,
            prepared.seed.is_some(),
            spec.agent_preset.clone(),
            None,
        );
        let slot = self
            .root_pool(&root)
            .reserve((self.max_active_subagents)())?;
        let create = CreateChildRequest {
            child_id: child_id.clone(),
            parent: parent.clone(),
            cwd,
            seed: prepared.seed,
            inherited_event_count,
            meta,
            agent_options,
            descriptor: descriptor.clone(),
            delegated_policies,
            agent_preset: spec.agent_preset.clone(),
            output_schema: spec.output_schema.clone(),
            signal: startup_signal.clone(),
        };
        let handle = match self.adapter.create_child(create).await {
            Ok(handle) => handle,
            Err(error) => {
                drop(slot);
                return Err(error);
            }
        };
        let output_start = handle.current_log_offset();
        let activation = self.publish_activation(
            root.clone(),
            ancestors,
            path,
            spec.provider.clone(),
            spec.delivery,
            ActivationResource::Local {
                handle: Arc::clone(&handle),
                output_start,
                structured: spec
                    .output_schema
                    .as_ref()
                    .map(|_| StructuredAttachment::new()),
                omit_closing_text: AtomicBool::new(false),
            },
            slot,
        );
        let sender_name =
            agent_address(self.path_of(&parent, &root).as_deref(), parent.id.as_str());
        let message = create_agent_message(parent.id.clone(), &sender_name, spec.prompt.clone());
        let content = if spec.delivery == ActivationDelivery::Caller {
            message.content.clone()
        } else {
            with_result_delivery_guidance(message.content.clone())
        };
        let source = dsh_prelude::serde_json::to_value(&message.source).unwrap_or(Value::Null);
        let authorize_parent = parent.clone();
        let manager_self = Arc::downgrade(self);
        let options = ChildDeliveryOptions {
            delivery: SubagentDelivery::Queue,
            source,
            signal: startup_signal.clone(),
            authorize: Some(Arc::new(move || {
                let Some(manager) = manager_self.upgrade() else {
                    return Err(SubagentError::new(
                        "subagent manager is unavailable",
                        SubagentErrorCode::ContinuationUnavailable,
                    ));
                };
                manager.assert_admitting(&authorize_parent)
            })),
            on_accepted: None,
        };
        let message_id = match self.submit_admitted(&activation, content, &options, &parent) {
            Ok(message_id) => message_id,
            Err(error) => {
                let _ = self.dispose_activation(Arc::clone(&activation), true).await;
                return Err(error);
            }
        };
        if spec.delivery == ActivationDelivery::Parent
            && let SubagentDescriptorData::Continuable(descriptor_data) = &descriptor
        {
            let catalog_data = establish_catalog_child_data(
                child_id,
                handle.agent().session_header.created_at,
                descriptor_data.label.clone(),
                reserved_name,
            );
            if let Err(error) = self.adapter.append_parent_catalog(&parent, catalog_data) {
                let _ = self.dispose_activation(Arc::clone(&activation), true).await;
                return Err(error);
            }
        }
        self.accept(Arc::clone(&activation));
        Ok(Arc::new(ManagedActivationReceipt {
            activation,
            manager: Arc::downgrade(self),
            message_id: Some(message_id),
        }))
    }
}

fn path_from_names(names: &[Option<String>]) -> Option<String> {
    let mut path = Some(String::new());
    for name in names {
        path = join_agent_path(path.as_deref(), name.as_deref());
        if path.is_none() {
            return None;
        }
    }
    path
}

/// Event payloads a create-child adapter must append, in source order, after the descriptor.
pub fn fresh_child_policy_events(
    overrides: &DelegatedPolicyOverrides,
) -> Vec<(&'static str, Value)> {
    delegated_policy_event_data(overrides)
}

/// JSON descriptor append payload used by adapters inside the creation window.
pub fn descriptor_append_payload(descriptor: &SubagentDescriptorData) -> Value {
    match descriptor {
        SubagentDescriptorData::OneShot(data) => json!({
            "version": data.version,
            "mode": data.mode,
            "provider": data.provider,
            "label": data.label,
        }),
        SubagentDescriptorData::Continuable(data) => {
            let mut value = json!({
                "version": data.version,
                "mode": data.mode,
                "provider": data.provider,
                "label": data.label,
            });
            if let Some(provider) = &data.agent_provider {
                value["agentProvider"] = json!(provider);
            }
            if let Some(model) = &data.agent_model {
                value["agentModel"] = json!(model);
            }
            if let Some(effort) = &data.agent_reasoning_effort {
                value["agentReasoningEffort"] = json!(effort);
            }
            if let Some(persona) = &data.persona {
                value["persona"] = json!(persona);
            }
            if let Some(filter) = &data.tool_filter {
                value["toolFilter"] = json!(filter);
            }
            value
        }
    }
}
