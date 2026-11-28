//! Agent activation, composition, blank-Session reuse, and initial model routing.

use crate::units::u002::error::RemoteError;
use crate::units::u002::wire::{
    ModelSelection, SessionId, SessionOrigin, SessionProjectionBaseline, SessionWireEvent,
    SessionWireHeader,
};
use dsh_prelude::async_trait;
use dsh_prelude::serde_json::Value;
use dsh_prelude::tokio::sync::{Mutex, OwnedMutexGuard};
use dsh_prelude::uuid::Uuid;
use std::collections::HashMap;
use std::error::Error;
use std::fmt::{Display, Formatter};
use std::future::Future;
use std::sync::Arc;

/// Cold Session identity absent from persistence.
#[derive(Debug, Clone)]
pub struct ApiSessionNotFound(pub String);

impl Display for ApiSessionNotFound {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "session \"{}\" not found", self.0)
    }
}
impl Error for ApiSessionNotFound {}

/// Session identity whose lifecycle belongs to subagent routing.
#[derive(Debug, Clone)]
pub struct ApiSessionSubagentOwnership {
    pub session_id: SessionId,
}

impl Display for ApiSessionSubagentOwnership {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "session \"{}\" is a subagent session; use subagent delivery",
            self.session_id
        )
    }
}
impl Error for ApiSessionSubagentOwnership {}

/// Explicit-id creation attempted to adopt a Session under another cwd.
#[derive(Debug, Clone)]
pub struct ApiSessionCwdConflict {
    pub session_id: SessionId,
    pub requested_cwd: String,
    pub existing_cwd: Option<String>,
}

impl Display for ApiSessionCwdConflict {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match &self.existing_cwd {
            None => write!(
                formatter,
                "session \"{}\" records no cwd and cannot be adopted for \"{}\"",
                self.session_id, self.requested_cwd
            ),
            Some(existing) => write!(
                formatter,
                "session \"{}\" belongs to \"{}\", not \"{}\"",
                self.session_id, existing, self.requested_cwd
            ),
        }
    }
}
impl Error for ApiSessionCwdConflict {}

/// Reuse named an Agent preset while the deployment composes no preset roster.
#[derive(Debug, Clone)]
pub struct ApiSessionPresetConflict {
    pub session_id: SessionId,
    pub requested_preset: String,
}

impl Display for ApiSessionPresetConflict {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "the deployment composes no agent preset roster, so session \"{}\" cannot run preset \"{}\"",
            self.session_id, self.requested_preset
        )
    }
}
impl Error for ApiSessionPresetConflict {}

/// A reused blank Session started a turn before this Host acquired its writer.
#[derive(Debug, Clone)]
pub struct ApiSessionStartedSinceObserved;
impl Display for ApiSessionStartedSinceObserved {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "session started since it was observed")
    }
}
impl Error for ApiSessionStartedSinceObserved {}

/// Test whether generic Session routing must leave an identity to subagent routing.
pub fn has_api_session_subagent_owner(header: &SessionWireHeader) -> bool {
    header.origin == Some(SessionOrigin::Subagent)
}

/// Build the stable caller-facing subagent ownership rejection.
pub fn api_session_subagent_ownership_error(session_id: &str) -> RemoteError {
    RemoteError::new(
        "session/agent-busy",
        format!("session \"{session_id}\" is owned by subagent routing"),
        dsh_prelude::serde_json::json!({ "reason": "use subagent delivery for this child session" }),
    )
}

/// Exact observation of one Session used for cold activation decisions.
#[derive(Debug, Clone)]
pub struct SessionObservation {
    pub header: SessionWireHeader,
    pub events: Vec<SessionWireEvent>,
    pub cursor: i64,
    pub inherited_event_count: usize,
    pub persisted_event_count: Option<usize>,
    pub projections: Option<SessionProjectionBaseline>,
    pub source: ObservationSource,
}

/// Whether an observation came from an already live Session or a passive read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObservationSource {
    Live,
    Cold,
}

/// Query failure categories activation must preserve.
#[derive(Debug, Clone)]
pub enum ObserveFailure {
    NotFound(String),
    Internal(String),
}

/// Live Agent surface required by activation. The owning Agent unit adapts its
/// native object to this narrow contract; this controller never executes model
/// or tool behavior itself.
#[async_trait]
pub trait AgentFacade: Send + Sync {
    fn id(&self) -> SessionId;
    fn header(&self) -> SessionWireHeader;
    fn events(&self) -> Vec<SessionWireEvent>;
    fn inherited_event_count(&self) -> usize;
    fn status(&self) -> String;
    /// Immutable execution-scope key used by exact agent-preset revision
    /// inheritance. Facades over the production core Agent override it; test
    /// and foreign facades may have no composable scope.
    fn preset_scope_key(&self) -> Option<u64> {
        None
    }
    async fn append_event(&self, event_type: &str, data: Value) -> Result<(), String>;
}

/// Agent creation/resume request handed to the owning Agent service.
#[derive(Debug, Clone)]
pub struct AgentCompositionRequest {
    pub session_id: SessionId,
    pub cwd: Option<String>,
    pub seed_events: Option<Vec<SessionWireEvent>>,
    pub parent_source: Option<(SessionId, usize)>,
    pub inherited_event_count: Option<usize>,
    pub agent_preset: Option<String>,
    pub model: ModelSelection,
    pub is_seeded: bool,
}

/// Failure published by the Agent service while claiming a writer.
#[derive(Debug, Clone)]
pub enum AgentServiceFailure {
    NotFound(String),
    AlreadyOwned(String),
    StartedSinceObserved,
    Internal(String),
}

impl Display for AgentServiceFailure {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound(message) | Self::AlreadyOwned(message) | Self::Internal(message) => {
                formatter.write_str(message)
            }
            Self::StartedSinceObserved => {
                formatter.write_str("session started since it was observed")
            }
        }
    }
}

/// Preset roster seam used before Agent publication.
#[async_trait]
pub trait AgentPresetRegistryFacade: Send + Sync {
    /// Resolve a requested or default preset id.
    async fn resolve(&self, requested: Option<&str>) -> Result<String, String>;
    /// Select a new preset on a live blank Agent.
    async fn select(&self, agent: &Arc<dyn AgentFacade>, preset: &str) -> Result<(), String>;
    /// Read the current preset recorded in Session projections.
    fn preset_for_session(&self, agent: &Arc<dyn AgentFacade>) -> Option<String>;
}

/// Host seam consumed by Agent activation.
#[async_trait]
pub trait AgentHostFacade: Send + Sync {
    fn live_agent(&self, session_id: &str) -> Option<Arc<dyn AgentFacade>>;
    fn attached_header(&self, session_id: &str) -> Option<SessionWireHeader>;
    async fn observe_session(&self, session_id: &str)
    -> Result<SessionObservation, ObserveFailure>;
    async fn create_agent(
        &self,
        request: AgentCompositionRequest,
    ) -> Result<Arc<dyn AgentFacade>, AgentServiceFailure>;
    async fn resume_agent(
        &self,
        request: AgentCompositionRequest,
    ) -> Result<Arc<dyn AgentFacade>, AgentServiceFailure>;
    fn current_default_model(&self) -> ModelSelection;
    /// Blankness predicate: no open turn and no completed turn.
    fn is_blank(&self, agent: &Arc<dyn AgentFacade>) -> bool;
    async fn canonical_path(&self, path: &str) -> Result<String, String>;
}

/// Placement and Agent preset for one Session created for a new conversation.
pub struct ApiSessionCreateRequest<F>
where
    F: Fn(&str) -> bool + Send + Sync,
{
    pub session_id: Option<SessionId>,
    pub cwd: String,
    pub agent_preset: Option<String>,
    pub reusable: F,
}

/// The Session one creation request created or reused.
pub struct ApiSessionCreated {
    pub agent: Arc<dyn AgentFacade>,
    pub agent_preset: Option<String>,
}

/// Resolved preset and pre-publication Agent setup for one create or resume.
#[derive(Debug, Clone)]
pub struct ApiSessionComposition {
    pub agent_preset: Option<String>,
}

/// Owns every operation that may create, resume, or configure a Web Agent.
pub struct ApiSessionAgentController {
    host: Arc<dyn AgentHostFacade>,
    presets: Option<Arc<dyn AgentPresetRegistryFacade>>,
    claims: Mutex<HashMap<SessionId, Arc<Mutex<()>>>>,
    image_admission_locks: Mutex<HashMap<SessionId, Arc<Mutex<()>>>>,
}

impl ApiSessionAgentController {
    /// Create an activation controller. `presets` is absent in deployments
    /// that compose no Agent preset roster.
    pub fn new(
        host: Arc<dyn AgentHostFacade>,
        presets: Option<Arc<dyn AgentPresetRegistryFacade>>,
    ) -> Self {
        Self {
            host,
            presets,
            claims: Mutex::new(HashMap::new()),
            image_admission_locks: Mutex::new(HashMap::new()),
        }
    }

    /// Resolve or resume one ordinary Session, deduplicating concurrent resumes
    /// by serializing the per-Session claim. Waiters therefore observe the same
    /// externally visible ownership and conflict behavior without double writers.
    pub async fn resolve_agent(
        &self,
        session_id: &str,
    ) -> Result<Arc<dyn AgentFacade>, RemoteError> {
        if let Some(result) = self.live_agent_result(session_id) {
            return result;
        }
        if self
            .host
            .attached_header(session_id)
            .is_some_and(|header| has_api_session_subagent_owner(&header))
        {
            return Err(api_session_subagent_ownership_error(session_id));
        }
        let lock = self.claim_lock(session_id).await;
        let _guard = lock.lock().await;
        if let Some(result) = self.live_agent_result(session_id) {
            return result;
        }
        match self.resume(session_id, None).await {
            Ok(agent) => {
                if let Some(result) = self.live_agent_result(session_id) {
                    result
                } else {
                    Ok(agent)
                }
            }
            Err(error) => Err(self.map_resume_error(session_id, error)),
        }
    }

    /// Resolve one ordinary Session from an already retained exact observation.
    pub async fn resolve_observed_agent(
        &self,
        observation: SessionObservation,
    ) -> Result<Arc<dyn AgentFacade>, RemoteError> {
        let session_id = observation.header.id.clone();
        if let Some(result) = self.live_agent_result(&session_id) {
            return result;
        }
        let lock = self.claim_lock(&session_id).await;
        let _guard = lock.lock().await;
        match self.resume(&session_id, Some(observation)).await {
            Ok(agent) => Ok(agent),
            Err(error) => Err(self.map_resume_error(&session_id, error)),
        }
    }

    /// Create a Session for a new conversation, reusing the named blank Session
    /// while it is still reusable.
    pub async fn create_session<F>(
        &self,
        request: ApiSessionCreateRequest<F>,
    ) -> Result<ApiSessionCreated, ActivationFailure>
    where
        F: Fn(&str) -> bool + Send + Sync,
    {
        let Some(named) = request.session_id.clone() else {
            let composition = self.compose_agent(request.agent_preset.as_deref()).await?;
            let agent = self.create_minted(&request.cwd, composition).await?;
            return Ok(self.created(agent));
        };
        let lock = self.claim_lock(&named).await;
        let _guard = lock.lock().await;
        let agent = self.claim(&named, &request).await?;
        Ok(self.created(agent))
    }

    /// Read the current Agent preset from the Session projection.
    pub fn preset_for_session(&self, agent: &Arc<dyn AgentFacade>) -> Option<String> {
        self.presets
            .as_ref()
            .and_then(|presets| presets.preset_for_session(agent))
    }

    /// Serialize image admission and model selection for one Agent.
    pub async fn serialize_image_admission<Fut, T>(
        &self,
        agent_id: &str,
        operation: impl FnOnce() -> Fut + Send,
    ) -> T
    where
        Fut: Future<Output = T> + Send,
    {
        let lock = {
            let mut locks = self.image_admission_locks.lock().await;
            locks
                .entry(agent_id.to_owned())
                .or_insert_with(|| Arc::new(Mutex::new(())))
                .clone()
        };
        let _guard = lock.lock().await;
        operation().await
    }

    /// Create one forked Session from an already-built exact event seed.
    ///
    /// Integration point: the Agent service owns writer publication, seed
    /// validation, parent-source metadata, and inheritance accounting. This
    /// controller supplies the exact facts and never rewrites them.
    pub async fn create_seeded_agent(
        &self,
        session_id: SessionId,
        cwd: Option<String>,
        seed_events: Vec<SessionWireEvent>,
        parent_source: (SessionId, usize),
        inherited_event_count: usize,
        composition: ApiSessionComposition,
    ) -> Result<Arc<dyn AgentFacade>, AgentServiceFailure> {
        self.host
            .create_agent(AgentCompositionRequest {
                session_id,
                cwd,
                seed_events: Some(seed_events),
                parent_source: Some(parent_source),
                inherited_event_count: Some(inherited_event_count),
                agent_preset: composition.agent_preset,
                model: self.host.current_default_model(),
                is_seeded: true,
            })
            .await
    }

    /// Resolve the preset id and pre-publication Agent setup for a create or resume.
    pub async fn compose_agent(
        &self,
        preset_id: Option<&str>,
    ) -> Result<ApiSessionComposition, ActivationFailure> {
        let Some(presets) = &self.presets else {
            return Ok(ApiSessionComposition { agent_preset: None });
        };
        let resolved = presets
            .resolve(preset_id)
            .await
            .map_err(ActivationFailure::PresetResolution)?;
        Ok(ApiSessionComposition {
            agent_preset: Some(resolved),
        })
    }

    /// Read the current Agent preset from an all-projections observation.
    pub fn preset_for_observation(
        &self,
        observation: &SessionObservation,
    ) -> Result<Option<String>, ActivationFailure> {
        let Some(projections) = &observation.projections else {
            return Err(ActivationFailure::Internal(
                "api-session: Agent activation requires a projected Session observation".to_owned(),
            ));
        };
        Ok(projections
            .values
            .get("agentPreset")
            .and_then(Value::as_str)
            .map(str::to_owned))
    }

    fn live_agent_result(
        &self,
        session_id: &str,
    ) -> Option<Result<Arc<dyn AgentFacade>, RemoteError>> {
        let agent = self.host.live_agent(session_id)?;
        if has_api_session_subagent_owner(&agent.header()) {
            Some(Err(api_session_subagent_ownership_error(session_id)))
        } else {
            Some(Ok(agent))
        }
    }

    async fn resume(
        &self,
        session_id: &str,
        supplied: Option<SessionObservation>,
    ) -> Result<Arc<dyn AgentFacade>, AgentServiceFailure> {
        let observation = match supplied {
            Some(observation) => observation,
            None => self
                .host
                .observe_session(session_id)
                .await
                .map_err(|error| match error {
                    ObserveFailure::NotFound(message) => AgentServiceFailure::NotFound(message),
                    ObserveFailure::Internal(message) => AgentServiceFailure::Internal(message),
                })?,
        };
        if observation.header.id != session_id || observation.header.cwd.is_none() {
            return Err(AgentServiceFailure::NotFound(format!(
                "session \"{session_id}\" not found"
            )));
        }
        if has_api_session_subagent_owner(&observation.header) {
            return Err(AgentServiceFailure::Internal(format!(
                "subagent-owned:{session_id}"
            )));
        }
        let preset = match self.preset_for_observation(&observation) {
            Ok(preset) => preset,
            Err(error) => return Err(AgentServiceFailure::Internal(error.to_string())),
        };
        if self
            .host
            .attached_header(session_id)
            .is_some_and(|header| has_api_session_subagent_owner(&header))
        {
            return Err(AgentServiceFailure::Internal(format!(
                "subagent-owned:{session_id}"
            )));
        }
        self.host
            .resume_agent(AgentCompositionRequest {
                session_id: session_id.to_owned(),
                cwd: observation.header.cwd.clone(),
                seed_events: None,
                parent_source: None,
                inherited_event_count: None,
                agent_preset: preset,
                model: self.host.current_default_model(),
                is_seeded: observation.header.is_seeded,
            })
            .await
    }

    async fn claim<F>(
        &self,
        session_id: &str,
        request: &ApiSessionCreateRequest<F>,
    ) -> Result<Arc<dyn AgentFacade>, ActivationFailure>
    where
        F: Fn(&str) -> bool + Send + Sync,
    {
        if self
            .host
            .attached_header(session_id)
            .is_some_and(|header| has_api_session_subagent_owner(&header))
        {
            return Err(ActivationFailure::SubagentOwnership(
                ApiSessionSubagentOwnership {
                    session_id: session_id.to_owned(),
                },
            ));
        }
        if let Some(live) = self.host.live_agent(session_id) {
            if !self
                .names_directory(live.header().cwd.as_deref(), &request.cwd)
                .await
                .map_err(ActivationFailure::Internal)?
            {
                return Err(ActivationFailure::CwdConflict(ApiSessionCwdConflict {
                    session_id: live.id(),
                    requested_cwd: request.cwd.clone(),
                    existing_cwd: live.header().cwd.clone(),
                }));
            }
            let composition = self.compose_agent(request.agent_preset.as_deref()).await?;
            if let Some(agent) = self.reuse_live(live, request, &composition).await? {
                return Ok(agent);
            }
            return self
                .create_minted(&request.cwd, composition)
                .await
                .map_err(Into::into);
        }
        let observation = match self.host.observe_session(session_id).await {
            Ok(observation) => Some(observation),
            Err(ObserveFailure::NotFound(_)) => None,
            Err(ObserveFailure::Internal(message)) => {
                return Err(ActivationFailure::Internal(message));
            }
        };
        let Some(observation) = observation else {
            let composition = self.compose_agent(request.agent_preset.as_deref()).await?;
            return self
                .create_agent(session_id.to_owned(), &request.cwd, composition)
                .await
                .map_err(Into::into);
        };
        if has_api_session_subagent_owner(&observation.header) {
            return Err(ActivationFailure::SubagentOwnership(
                ApiSessionSubagentOwnership {
                    session_id: session_id.to_owned(),
                },
            ));
        }
        if !self
            .names_directory(observation.header.cwd.as_deref(), &request.cwd)
            .await
            .map_err(ActivationFailure::Internal)?
        {
            return Err(ActivationFailure::CwdConflict(ApiSessionCwdConflict {
                session_id: session_id.to_owned(),
                requested_cwd: request.cwd.clone(),
                existing_cwd: observation.header.cwd.clone(),
            }));
        }
        let reusable = (request.reusable)(session_id)
            && !observation
                .events
                .iter()
                .any(|event| event.event_type == "turn/start");
        let composition = self.compose_agent(request.agent_preset.as_deref()).await?;
        if !reusable {
            return self
                .create_minted(&request.cwd, composition)
                .await
                .map_err(Into::into);
        }
        self.assert_preset_applicable(session_id, request.agent_preset.as_deref())?;
        match self
            .host
            .resume_agent(AgentCompositionRequest {
                session_id: session_id.to_owned(),
                cwd: observation.header.cwd.clone(),
                seed_events: None,
                parent_source: None,
                inherited_event_count: None,
                agent_preset: composition.agent_preset.clone(),
                model: self.host.current_default_model(),
                is_seeded: observation.header.is_seeded,
            })
            .await
        {
            Ok(agent) => {
                if !self.host.is_blank(&agent) {
                    return self
                        .create_minted(&request.cwd, composition)
                        .await
                        .map_err(Into::into);
                }
                if let Some(target) = &composition.agent_preset {
                    if self.preset_for_session(&agent).as_deref() != Some(target) {
                        agent
                            .append_event(
                                "agent-preset/selected",
                                dsh_prelude::serde_json::json!({ "agentPreset": target }),
                            )
                            .await
                            .map_err(ActivationFailure::Internal)?;
                    }
                }
                Ok(agent)
            }
            Err(AgentServiceFailure::StartedSinceObserved) => self
                .create_minted(&request.cwd, composition)
                .await
                .map_err(Into::into),
            Err(AgentServiceFailure::AlreadyOwned(_)) => {
                if self.host.live_agent(session_id).is_none() {
                    self.create_minted(&request.cwd, composition)
                        .await
                        .map_err(Into::into)
                } else {
                    Box::pin(self.claim(session_id, request)).await
                }
            }
            Err(error) => Err(ActivationFailure::AgentService(error)),
        }
    }

    async fn reuse_live<F>(
        &self,
        live: Arc<dyn AgentFacade>,
        request: &ApiSessionCreateRequest<F>,
        composition: &ApiSessionComposition,
    ) -> Result<Option<Arc<dyn AgentFacade>>, ActivationFailure>
    where
        F: Fn(&str) -> bool + Send + Sync,
    {
        if !(request.reusable)(&live.id()) || !self.host.is_blank(&live) {
            return Ok(None);
        }
        self.assert_preset_applicable(&live.id(), request.agent_preset.as_deref())?;
        let current = self.preset_for_session(&live);
        let target = composition.agent_preset.clone();
        let Some(presets) = &self.presets else {
            return Ok(Some(live));
        };
        let Some(target) = target else {
            return Ok(Some(live));
        };
        if Some(target.as_str()) == current.as_deref() {
            return Ok(Some(live));
        }
        match presets.select(&live, &target).await {
            Ok(()) => Ok(Some(live)),
            Err(message) if message.contains("agent-preset/locked") => Ok(None),
            Err(message) => Err(ActivationFailure::Internal(message)),
        }
    }

    fn assert_preset_applicable(
        &self,
        session_id: &str,
        requested: Option<&str>,
    ) -> Result<(), ActivationFailure> {
        if requested.is_none() || self.presets.is_some() {
            return Ok(());
        }
        Err(ActivationFailure::PresetConflict(
            ApiSessionPresetConflict {
                session_id: session_id.to_owned(),
                requested_preset: requested.expect("checked").to_owned(),
            },
        ))
    }

    fn created(&self, agent: Arc<dyn AgentFacade>) -> ApiSessionCreated {
        let agent_preset = self.preset_for_session(&agent);
        ApiSessionCreated {
            agent,
            agent_preset,
        }
    }

    async fn create_minted(
        &self,
        cwd: &str,
        composition: ApiSessionComposition,
    ) -> Result<Arc<dyn AgentFacade>, AgentServiceFailure> {
        self.create_agent(format!("session-{}", Uuid::new_v4()), cwd, composition)
            .await
    }

    async fn create_agent(
        &self,
        session_id: SessionId,
        cwd: &str,
        composition: ApiSessionComposition,
    ) -> Result<Arc<dyn AgentFacade>, AgentServiceFailure> {
        dsh_prelude::tokio::fs::create_dir_all(cwd)
            .await
            .map_err(|error| {
                AgentServiceFailure::Internal(format!(
                    "failed to ensure project directory \"{cwd}\": {error}"
                ))
            })?;
        let canonical = self
            .host
            .canonical_path(cwd)
            .await
            .map_err(AgentServiceFailure::Internal)?;
        self.host
            .create_agent(AgentCompositionRequest {
                session_id,
                cwd: Some(canonical),
                seed_events: None,
                parent_source: None,
                inherited_event_count: None,
                agent_preset: composition.agent_preset,
                model: self.host.current_default_model(),
                is_seeded: false,
            })
            .await
    }

    async fn names_directory(
        &self,
        recorded: Option<&str>,
        requested: &str,
    ) -> Result<bool, String> {
        if recorded == Some(requested) {
            return Ok(true);
        }
        let Some(recorded) = recorded else {
            return Ok(false);
        };
        Ok(recorded == self.host.canonical_path(requested).await?)
    }

    async fn claim_lock(&self, session_id: &str) -> Arc<Mutex<()>> {
        let mut claims = self.claims.lock().await;
        claims
            .entry(session_id.to_owned())
            .or_insert_with(|| Arc::new(Mutex::new(())))
            .clone()
    }

    fn map_resume_error(&self, session_id: &str, error: AgentServiceFailure) -> RemoteError {
        match error {
            AgentServiceFailure::NotFound(message) => RemoteError::new(
                "session/not-found",
                message,
                dsh_prelude::serde_json::json!({ "sessionId": session_id }),
            ),
            AgentServiceFailure::AlreadyOwned(message) => RemoteError::new(
                "session/writer-held",
                message,
                dsh_prelude::serde_json::json!({ "sessionId": session_id }),
            ),
            AgentServiceFailure::StartedSinceObserved => RemoteError::internal(format!(
                "resume failed for session \"{session_id}\": session started since observed"
            )),
            AgentServiceFailure::Internal(message)
                if message == format!("subagent-owned:{session_id}") =>
            {
                api_session_subagent_ownership_error(session_id)
            }
            AgentServiceFailure::Internal(message) => RemoteError::internal(format!(
                "resume failed for session \"{session_id}\": {message}"
            )),
        }
    }
}

/// Activation failure union preserving the oracle's distinct creation errors.
#[derive(Debug)]
pub enum ActivationFailure {
    CwdConflict(ApiSessionCwdConflict),
    PresetConflict(ApiSessionPresetConflict),
    SubagentOwnership(ApiSessionSubagentOwnership),
    PresetResolution(String),
    AgentService(AgentServiceFailure),
    Internal(String),
}

impl Display for ActivationFailure {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::CwdConflict(error) => error.fmt(formatter),
            Self::PresetConflict(error) => error.fmt(formatter),
            Self::SubagentOwnership(error) => error.fmt(formatter),
            Self::PresetResolution(message) | Self::Internal(message) => {
                formatter.write_str(message)
            }
            Self::AgentService(error) => write!(formatter, "{error}"),
        }
    }
}
impl Error for ActivationFailure {}

impl From<AgentServiceFailure> for ActivationFailure {
    fn from(error: AgentServiceFailure) -> Self {
        Self::AgentService(error)
    }
}

/// Map creation failures to the stable Remote errors exposed by `session.create`.
pub fn reject_creation(error: ActivationFailure) -> RemoteError {
    match error {
        ActivationFailure::PresetConflict(error) => RemoteError::new(
            "agent-preset/conflict",
            error.to_string(),
            dsh_prelude::serde_json::json!({
                "sessionId": error.session_id,
                "requestedPreset": error.requested_preset,
            }),
        ),
        ActivationFailure::CwdConflict(error) => {
            let mut details = dsh_prelude::serde_json::json!({
                "sessionId": error.session_id,
                "requestedCwd": error.requested_cwd,
            });
            if let Some(existing) = error.existing_cwd.clone() {
                details["existingCwd"] = Value::String(existing);
            }
            RemoteError::new("session/conflict", error.to_string(), details)
        }
        ActivationFailure::SubagentOwnership(error) => {
            api_session_subagent_ownership_error(&error.session_id)
        }
        other => RemoteError::internal(format!("failed to create session: {other}")),
    }
}

/// Owned guard documentation helper for integration tests.
pub type ClaimGuard = OwnedMutexGuard<()>;
