//! Page-side run orchestration for model approvals and direct panel gestures.
//!
//! Host activation always precedes Client loading. Plugin-keyed state is the
//! single home of open approvals and in-flight transitions, so surfaces can be
//! remounted without losing either.

use crate::units::u096c::wire::{
    ApprovalRequestId, CordisDynamicPackageId, CordisDynamicPluginId, CordisDynamicPluginRunId,
    CordisDynamicRunMode, CordisErrorDetails, CordisRunStatus, DynamicCordisClientSource,
    DynamicCordisHostHalfResult, DynamicCordisInventoryRow, DynamicCordisResolutionReason,
    DynamicCordisResolveAck, DynamicCordisRunResolution, DynamicCordisRunResponse, SessionId,
};
use async_trait::async_trait;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

/// Which stage of a Client load failed, as the page classified it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DynamicCordisLoadErrorCause {
    Evaluate,
    ModuleImport,
    Activate,
}

impl DynamicCordisLoadErrorCause {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Evaluate => "evaluate",
            Self::ModuleImport => "module-import",
            Self::Activate => "activate",
        }
    }
}

/// One package's browser half as the host handed it over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicCordisClientHalf {
    pub plugin_id: CordisDynamicPluginId,
    pub package_id: CordisDynamicPackageId,
    pub plugin_run_id: CordisDynamicPluginRunId,
    pub agent_id: SessionId,
    pub name: String,
    pub code: String,
}

/// What this page ended up with after one load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DynamicCordisLoadResult {
    Ok {
        plugin_run_id: CordisDynamicPluginRunId,
        waiting_for: Option<Vec<String>>,
    },
    Err {
        cause: DynamicCordisLoadErrorCause,
        details: CordisErrorDetails,
        /// Engine/debug error payload retained page-side but not sent as JSON.
        error: Option<String>,
    },
}

/// Client loader consumed by orchestration.
#[async_trait]
pub trait DynamicClientHalfLoader: Send + Sync {
    /// Load one browser half into this page and answer what happened.
    async fn load(
        &self,
        half: DynamicCordisClientHalf,
    ) -> Result<DynamicCordisLoadResult, CordisErrorDetails>;
}

/// Host operations consumed after transport folding.
#[async_trait]
pub trait CordisRunHostSeam: Send + Sync {
    /// Start a new Host activation or attach this page to an existing one.
    async fn run_host_half(
        &self,
        agent_id: SessionId,
        plugin_id: CordisDynamicPluginId,
        package_id: CordisDynamicPackageId,
        mode: CordisDynamicRunMode,
        request_id: Option<ApprovalRequestId>,
        approve_future_versions: bool,
    ) -> Result<DynamicCordisHostHalfResult, CordisErrorDetails>;

    /// Fetch Client source for one exact active run.
    async fn get_client_code(
        &self,
        agent_id: SessionId,
        plugin_id: CordisDynamicPluginId,
        plugin_run_id: CordisDynamicPluginRunId,
    ) -> Result<DynamicCordisClientSource, CordisErrorDetails>;

    /// Settle a model-driven approval.
    async fn resolve_request_run(
        &self,
        request_id: ApprovalRequestId,
        resolution: DynamicCordisRunResolution,
    ) -> Result<DynamicCordisResolveAck, String>;

    /// Settle a direct panel activation after this page handles its Client half.
    async fn settle_user_run(
        &self,
        agent_id: SessionId,
        plugin_id: CordisDynamicPluginId,
        resolution: DynamicCordisRunResolution,
    ) -> Result<DynamicCordisRunResponse, String>;
}

/// One Plugin's in-flight approval or activation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CordisRunActivity {
    AwaitingApproval {
        request_id: ApprovalRequestId,
        agent_id: SessionId,
        package_id: CordisDynamicPackageId,
        mode: CordisDynamicRunMode,
        name: String,
        purpose: String,
    },
    Orchestrating {
        agent_id: SessionId,
        package_id: CordisDynamicPackageId,
        mode: CordisDynamicRunMode,
    },
}

impl CordisRunActivity {
    pub fn phase(&self) -> &'static str {
        match self {
            Self::AwaitingApproval { .. } => "awaiting-approval",
            Self::Orchestrating { .. } => "orchestrating",
        }
    }
}

/// Why this page's latest activation attempt failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CordisRunFailure {
    pub package_id: CordisDynamicPackageId,
    pub reason: CordisRunFailureReason,
    pub message: String,
    pub stack: Option<String>,
}

/// Which half or settlement stage failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CordisRunFailureReason {
    HostHalfFailed,
    ClientHalfFailed,
}

/// Forwarded approval request fields used by this page.
pub type CordisRunRequest = crate::units::u096c::wire::DynamicCordisRunRequest;

/// Direct panel activation request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CordisUserRunRequest {
    pub agent_id: SessionId,
    pub plugin_id: CordisDynamicPluginId,
    pub package_id: CordisDynamicPackageId,
    pub mode: CordisDynamicRunMode,
    /// Host-only Packages finish without a Client load or settlement call.
    pub has_client_half: bool,
}

#[derive(Debug, Clone)]
struct RunPlan {
    agent_id: SessionId,
    plugin_id: CordisDynamicPluginId,
    package_id: CordisDynamicPackageId,
    mode: CordisDynamicRunMode,
    has_client_half: bool,
    request_id: Option<ApprovalRequestId>,
    approve_future_versions: bool,
}

impl From<CordisUserRunRequest> for RunPlan {
    fn from(value: CordisUserRunRequest) -> Self {
        Self {
            agent_id: value.agent_id,
            plugin_id: value.plugin_id,
            package_id: value.package_id,
            mode: value.mode,
            has_client_half: value.has_client_half,
            request_id: None,
            approve_future_versions: false,
        }
    }
}

type Listener = Arc<dyn Fn() + Send + Sync>;

struct OrchestratorState {
    requests: HashMap<ApprovalRequestId, CordisRunRequest>,
    activity: HashMap<CordisDynamicPluginId, CordisRunActivity>,
    failures: HashMap<CordisDynamicPluginId, CordisRunFailure>,
    in_flight:
        HashMap<CordisDynamicPluginId, tokio::sync::watch::Receiver<Option<Result<(), String>>>>,
    listeners: Vec<(usize, Listener)>,
    activity_cache: Option<Arc<HashMap<CordisDynamicPluginId, CordisRunActivity>>>,
    failure_cache: Option<Arc<HashMap<CordisDynamicPluginId, CordisRunFailure>>>,
}

/// Drives Host → Client activation and publishes Plugin-keyed activity.
pub struct CordisRunOrchestrator {
    runner: Arc<dyn DynamicClientHalfLoader>,
    host: Arc<dyn CordisRunHostSeam>,
    state: Mutex<OrchestratorState>,
    next_listener: std::sync::atomic::AtomicUsize,
}

impl CordisRunOrchestrator {
    /// Construct one page's orchestrator.
    pub fn new(
        runner: Arc<dyn DynamicClientHalfLoader>,
        host: Arc<dyn CordisRunHostSeam>,
    ) -> Arc<Self> {
        Arc::new(Self {
            runner,
            host,
            state: Mutex::new(OrchestratorState {
                requests: HashMap::new(),
                activity: HashMap::new(),
                failures: HashMap::new(),
                in_flight: HashMap::new(),
                listeners: Vec::new(),
                activity_cache: None,
                failure_cache: None,
            }),
            next_listener: std::sync::atomic::AtomicUsize::new(1),
        })
    }

    /// Observe activity and failure mutations. The returned disposer removes
    /// exactly this subscription and is idempotent at page teardown.
    pub fn subscribe(self: &Arc<Self>, listener: Listener) -> impl FnMut() + Send + 'static {
        let token = self
            .next_listener
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.state
            .lock()
            .expect("orchestrator poisoned")
            .listeners
            .push((token, listener));
        let weak = Arc::downgrade(self);
        let mut disposed = false;
        move || {
            if disposed {
                return;
            }
            disposed = true;
            if let Some(this) = weak.upgrade() {
                this.state
                    .lock()
                    .expect("orchestrator poisoned")
                    .listeners
                    .retain(|(id, _)| *id != token);
            }
        }
    }

    fn notify_listeners(&self) {
        let listeners = {
            let mut state = self.state.lock().expect("orchestrator poisoned");
            state.activity_cache = None;
            state.failure_cache = None;
            state
                .listeners
                .iter()
                .map(|(_, listener)| listener.clone())
                .collect::<Vec<_>>()
        };
        for listener in listeners {
            listener();
        }
    }

    /// Open approvals and current activation attempts, keyed by stable Plugin ID.
    pub fn active_runs(&self) -> Arc<HashMap<CordisDynamicPluginId, CordisRunActivity>> {
        let mut state = self.state.lock().expect("orchestrator poisoned");
        if let Some(cache) = &state.activity_cache {
            return cache.clone();
        }
        let cache = Arc::new(state.activity.clone());
        state.activity_cache = Some(cache.clone());
        cache
    }

    /// Latest page-side activation failure for each Plugin.
    pub fn last_run_errors(&self) -> Arc<HashMap<CordisDynamicPluginId, CordisRunFailure>> {
        let mut state = self.state.lock().expect("orchestrator poisoned");
        if let Some(cache) = &state.failure_cache {
            return cache.clone();
        }
        let cache = Arc::new(state.failures.clone());
        state.failure_cache = Some(cache.clone());
        cache
    }

    /// Register a Client activation request, starting it immediately when authorized.
    pub fn open(self: &Arc<Self>, request: CordisRunRequest) {
        {
            self.state
                .lock()
                .expect("orchestrator poisoned")
                .requests
                .insert(request.request_id.clone(), request.clone());
        }
        if !request.requires_approval {
            let this = Arc::clone(self);
            let plan = RunPlan {
                agent_id: request.agent_id,
                plugin_id: request.plugin_id,
                package_id: request.package_id,
                mode: request.mode,
                has_client_half: true,
                request_id: Some(request.request_id),
                approve_future_versions: false,
            };
            tokio::spawn(async move {
                if let Err(error) = this.orchestrate(plan).await {
                    tracing::error!(
                        "[cordis-client-runner] automatic activation failed: {}",
                        error
                    );
                }
            });
            return;
        }
        {
            let mut state = self.state.lock().expect("orchestrator poisoned");
            if !matches!(
                state.activity.get(&request.plugin_id),
                Some(CordisRunActivity::Orchestrating { .. })
            ) {
                state.activity.insert(
                    request.plugin_id.clone(),
                    CordisRunActivity::AwaitingApproval {
                        request_id: request.request_id.clone(),
                        agent_id: request.agent_id.clone(),
                        package_id: request.package_id.clone(),
                        mode: request.mode,
                        name: request.name.clone(),
                        purpose: request.purpose.clone(),
                    },
                );
            }
        }
        self.notify_listeners();
    }

    /// Rebuild pending approvals and automatic activations from authoritative inventory.
    pub fn reconcile_approvals(self: &Arc<Self>, rows: &[DynamicCordisInventoryRow]) {
        let mut expected = HashMap::new();
        for row in rows {
            let Some(attempt) = &row.latest_run else {
                continue;
            };
            let Some(request_id) = &attempt.approval_request_id else {
                continue;
            };
            if !matches!(
                attempt.status,
                CordisRunStatus::AwaitingApproval
                    | CordisRunStatus::StartingHost
                    | CordisRunStatus::ClientPending
            ) {
                continue;
            }
            let Some(package) = row
                .packages
                .iter()
                .find(|candidate| candidate.package_id == attempt.package_id)
            else {
                continue;
            };
            expected.insert(
                request_id.clone(),
                CordisRunRequest {
                    request_id: request_id.clone(),
                    agent_id: row.agent_id.clone(),
                    plugin_id: row.plugin_id.clone(),
                    package_id: attempt.package_id.clone(),
                    mode: attempt.mode,
                    name: package.name.clone(),
                    purpose: package.purpose.clone(),
                    requires_approval: attempt
                        .requires_approval
                        .unwrap_or(matches!(attempt.status, CordisRunStatus::AwaitingApproval)),
                },
            );
        }

        let mut automatic = Vec::new();
        let mut changed = false;
        {
            let mut state = self.state.lock().expect("orchestrator poisoned");
            let existing: Vec<(ApprovalRequestId, CordisRunRequest)> = state
                .requests
                .iter()
                .map(|(id, request)| (id.clone(), request.clone()))
                .collect();
            for (request_id, request) in existing {
                if expected.contains_key(&request_id) {
                    continue;
                }
                state.requests.remove(&request_id);
                let remove_activity = matches!(
                    state.activity.get(&request.plugin_id),
                    Some(CordisRunActivity::AwaitingApproval { request_id: current, .. })
                        if *current == request_id
                );
                if remove_activity {
                    state.activity.remove(&request.plugin_id);
                }
                changed = true;
            }
            for (request_id, request) in expected {
                let previous = state.requests.get(&request_id).cloned();
                let current = state.activity.get(&request.plugin_id).cloned();
                if !request.requires_approval
                    && matches!(current, Some(CordisRunActivity::Orchestrating { .. }))
                {
                    continue;
                }
                if request.requires_approval
                    && same_request(previous.as_ref(), &request)
                    && matches!(
                        current,
                        Some(CordisRunActivity::AwaitingApproval { request_id: ref current_id, .. })
                            if *current_id == request_id
                    )
                {
                    continue;
                }
                if !request.requires_approval {
                    automatic.push(request);
                    changed = true;
                    continue;
                }
                state.requests.insert(request_id.clone(), request.clone());
                if !matches!(
                    state.activity.get(&request.plugin_id),
                    Some(CordisRunActivity::Orchestrating { .. })
                ) {
                    state.activity.insert(
                        request.plugin_id.clone(),
                        CordisRunActivity::AwaitingApproval {
                            request_id,
                            agent_id: request.agent_id.clone(),
                            package_id: request.package_id.clone(),
                            mode: request.mode,
                            name: request.name.clone(),
                            purpose: request.purpose.clone(),
                        },
                    );
                }
                changed = true;
            }
        }
        for request in automatic {
            self.open(request);
        }
        if changed {
            self.notify_listeners();
        }
    }

    /// Close an approval settled by another page or by cancellation.
    pub fn close(&self, request_id: &ApprovalRequestId) {
        let removed = {
            let mut state = self.state.lock().expect("orchestrator poisoned");
            let Some(request) = state.requests.remove(request_id) else {
                return;
            };
            if matches!(
                state.activity.get(&request.plugin_id),
                Some(CordisRunActivity::AwaitingApproval { request_id: current, .. })
                    if current == request_id
            ) {
                state.activity.remove(&request.plugin_id);
            }
            true
        };
        if removed {
            self.notify_listeners();
        }
    }

    /// Approve and execute one still-open model request.
    pub async fn approve(
        self: &Arc<Self>,
        request_id: ApprovalRequestId,
        approve_future_versions: bool,
    ) -> Result<(), String> {
        let request = {
            self.state
                .lock()
                .expect("orchestrator poisoned")
                .requests
                .get(&request_id)
                .cloned()
        };
        let Some(request) = request else {
            return Ok(());
        };
        if !request.requires_approval {
            return Ok(());
        }
        self.orchestrate(RunPlan {
            agent_id: request.agent_id,
            plugin_id: request.plugin_id,
            package_id: request.package_id,
            mode: request.mode,
            has_client_half: true,
            request_id: Some(request_id),
            approve_future_versions,
        })
        .await
    }

    /// Reject one still-open model request without executing either half.
    pub async fn decline(&self, request_id: ApprovalRequestId) -> Result<(), String> {
        let request = {
            let mut state = self.state.lock().expect("orchestrator poisoned");
            let Some(request) = state.requests.get(&request_id).cloned() else {
                return Ok(());
            };
            if !request.requires_approval {
                return Ok(());
            }
            if !matches!(
                state.activity.get(&request.plugin_id),
                Some(CordisRunActivity::AwaitingApproval { request_id: current, .. })
                    if *current == request_id
            ) {
                return Ok(());
            }
            state.requests.remove(&request_id);
            state.activity.remove(&request.plugin_id);
            request
        };
        self.notify_listeners();
        drop(request);
        self.answer(request_id.clone(), DynamicCordisRunResolution::rejected())
            .await;
        Ok(())
    }

    /// Execute a direct panel run; the user gesture itself authorizes it.
    pub async fn start_user_run(
        self: &Arc<Self>,
        request: CordisUserRunRequest,
    ) -> Result<(), String> {
        self.orchestrate(request.into()).await
    }

    async fn orchestrate(self: &Arc<Self>, plan: RunPlan) -> Result<(), String> {
        let wait = {
            let state = self.state.lock().expect("orchestrator poisoned");
            state.in_flight.get(&plan.plugin_id).cloned()
        };
        if let Some(mut wait) = wait {
            let _ = wait.wait_for(Option::is_some).await;
            return wait.borrow().clone().unwrap_or(Ok(()));
        }

        let (sender, receiver) = tokio::sync::watch::channel(None);
        let duplicate;
        {
            let mut state = self.state.lock().expect("orchestrator poisoned");
            if let Some(existing) = state.in_flight.get(&plan.plugin_id).cloned() {
                duplicate = Some(existing);
            } else {
                duplicate = None;
                state.in_flight.insert(plan.plugin_id.clone(), receiver);
                state.activity.insert(
                    plan.plugin_id.clone(),
                    CordisRunActivity::Orchestrating {
                        agent_id: plan.agent_id.clone(),
                        package_id: plan.package_id.clone(),
                        mode: plan.mode,
                    },
                );
                state.failures.remove(&plan.plugin_id);
                if let Some(request_id) = &plan.request_id {
                    state.requests.remove(request_id);
                }
            }
        }
        if let Some(mut existing) = duplicate {
            let _ = existing.wait_for(Option::is_some).await;
            return existing.borrow().clone().unwrap_or(Ok(()));
        }
        self.notify_listeners();

        let this = Arc::clone(self);
        let drive_plan = plan.clone();
        let result = this.drive(drive_plan).await;
        {
            let mut state = self.state.lock().expect("orchestrator poisoned");
            state.in_flight.remove(&plan.plugin_id);
            state.activity.remove(&plan.plugin_id);
        }
        let _ = sender.send(Some(result.clone()));
        self.notify_listeners();
        result
    }

    async fn drive(self: &Arc<Self>, plan: RunPlan) -> Result<(), String> {
        let started = self.start_host(&plan).await;
        if !started_is_ok(&started) {
            let failure = host_failure_details(&started);
            self.fail(
                &plan,
                CordisRunFailureReason::HostHalfFailed,
                failure.clone(),
            );
            if let Some(request_id) = &plan.request_id {
                self.answer(
                    request_id.clone(),
                    DynamicCordisRunResolution::Err {
                        ok: false,
                        reason: DynamicCordisResolutionReason::HostHalfFailed,
                        plugin_run_id: None,
                        started_here: None,
                        message: Some(failure.message),
                        stack: failure.stack,
                    },
                )
                .await;
            }
            return Ok(());
        }
        let DynamicCordisHostHalfResult::Ok {
            plugin_run_id,
            started_here,
            ..
        } = started
        else {
            unreachable!("checked ok branch")
        };
        if !plan.has_client_half {
            return Ok(());
        }

        let source = match self
            .host
            .get_client_code(
                plan.agent_id.clone(),
                plan.plugin_id.clone(),
                plugin_run_id.clone(),
            )
            .await
        {
            Ok(source) => source,
            Err(details) => {
                self.finish_client_failure(&plan, plugin_run_id, started_here, details, None)
                    .await;
                return Ok(());
            }
        };
        let loaded = match self
            .runner
            .load(DynamicCordisClientHalf {
                plugin_id: source.plugin_id,
                package_id: source.package_id,
                plugin_run_id: source.plugin_run_id,
                agent_id: plan.agent_id.clone(),
                name: source.name,
                code: source.code,
            })
            .await
        {
            Ok(loaded) => loaded,
            Err(details) => DynamicCordisLoadResult::Err {
                cause: DynamicCordisLoadErrorCause::Evaluate,
                details,
                error: None,
            },
        };
        if let DynamicCordisLoadResult::Err {
            cause,
            details,
            error,
        } = loaded
        {
            self.finish_client_failure(
                &plan,
                plugin_run_id,
                started_here,
                CordisErrorDetails {
                    message: format!("{}: {}", cause.as_str(), details.message),
                    stack: details.stack,
                },
                error,
            )
            .await;
            return Ok(());
        }
        let DynamicCordisLoadResult::Ok {
            plugin_run_id: loaded_run,
            waiting_for,
        } = loaded
        else {
            unreachable!("checked error branch")
        };
        let resolution = DynamicCordisRunResolution::Ok {
            ok: true,
            plugin_run_id: loaded_run,
            waiting_for,
        };
        if let Some(request_id) = &plan.request_id {
            self.answer(request_id.clone(), resolution).await;
        } else {
            self.settle_direct(&plan, resolution).await;
        }
        Ok(())
    }

    async fn start_host(&self, plan: &RunPlan) -> DynamicCordisHostHalfResult {
        match self
            .host
            .run_host_half(
                plan.agent_id.clone(),
                plan.plugin_id.clone(),
                plan.package_id.clone(),
                plan.mode,
                plan.request_id.clone(),
                plan.approve_future_versions,
            )
            .await
        {
            Ok(result) => result,
            Err(details) => DynamicCordisHostHalfResult::error(details),
        }
    }

    async fn finish_client_failure(
        &self,
        plan: &RunPlan,
        plugin_run_id: CordisDynamicPluginRunId,
        started_here: bool,
        failure: CordisErrorDetails,
        original_error: Option<String>,
    ) {
        tracing::error!(
            "[cordis-client-runner] Client activation {}/{} ({}) failed: {}",
            plan.plugin_id,
            plan.package_id,
            plugin_run_id,
            original_error.as_deref().unwrap_or(&failure.message)
        );
        self.fail(
            plan,
            CordisRunFailureReason::ClientHalfFailed,
            failure.clone(),
        );
        let resolution = DynamicCordisRunResolution::Err {
            ok: false,
            reason: DynamicCordisResolutionReason::ClientHalfFailed,
            plugin_run_id: Some(plugin_run_id),
            started_here: Some(started_here),
            message: Some(failure.message),
            stack: failure.stack,
        };
        if let Some(request_id) = &plan.request_id {
            self.answer(request_id.clone(), resolution).await;
        } else {
            self.settle_direct(plan, resolution).await;
        }
    }

    async fn settle_direct(&self, plan: &RunPlan, resolution: DynamicCordisRunResolution) {
        match self
            .host
            .settle_user_run(plan.agent_id.clone(), plan.plugin_id.clone(), resolution)
            .await
        {
            Ok(DynamicCordisRunResponse::Err { message, stack, .. }) => self.fail(
                plan,
                CordisRunFailureReason::ClientHalfFailed,
                CordisErrorDetails { message, stack },
            ),
            Ok(DynamicCordisRunResponse::Ok(_)) => {}
            Err(message) => self.fail(
                plan,
                CordisRunFailureReason::ClientHalfFailed,
                CordisErrorDetails::new(message),
            ),
        }
    }

    async fn answer(&self, request_id: ApprovalRequestId, resolution: DynamicCordisRunResolution) {
        if let Err(error) = self
            .host
            .resolve_request_run(request_id.clone(), resolution)
            .await
        {
            tracing::error!(
                "[cordis-client-runner] answering run request {} failed: {}",
                request_id,
                error
            );
        }
    }

    fn fail(&self, plan: &RunPlan, reason: CordisRunFailureReason, failure: CordisErrorDetails) {
        {
            self.state
                .lock()
                .expect("orchestrator poisoned")
                .failures
                .insert(
                    plan.plugin_id.clone(),
                    CordisRunFailure {
                        package_id: plan.package_id.clone(),
                        reason,
                        message: failure.message,
                        stack: failure.stack,
                    },
                );
        }
        self.notify_listeners();
    }
}

fn started_is_ok(result: &DynamicCordisHostHalfResult) -> bool {
    matches!(result, DynamicCordisHostHalfResult::Ok { .. })
}

fn host_failure_details(result: &DynamicCordisHostHalfResult) -> CordisErrorDetails {
    match result {
        DynamicCordisHostHalfResult::Err { message, stack, .. } => CordisErrorDetails {
            message: message.clone(),
            stack: stack.clone(),
        },
        DynamicCordisHostHalfResult::Ok { .. } => {
            CordisErrorDetails::new("host activation unexpectedly succeeded")
        }
    }
}

fn same_request(left: Option<&CordisRunRequest>, right: &CordisRunRequest) -> bool {
    let Some(left) = left else {
        return false;
    };
    left.request_id == right.request_id
        && left.agent_id == right.agent_id
        && left.plugin_id == right.plugin_id
        && left.package_id == right.package_id
        && left.mode == right.mode
        && left.name == right.name
        && left.purpose == right.purpose
        && left.requires_approval == right.requires_approval
}
