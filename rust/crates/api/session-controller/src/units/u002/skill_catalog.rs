//! Session-addressed, cold-readable user skill catalog.
//!
//! The catalog never activates a cold Agent. It reads one projected Session
//! observation, resolves live working-directory truth when an Agent already
//! exists, then reads either that Agent's preset-scoped skill registry or the
//! host-global registry. Only user-invocable skills cross the Remote boundary.

use crate::units::u002::agent::{ObserveFailure, SessionObservation};
use crate::units::u002::error::{RemoteError, RemoteResult};
use crate::units::u002::lifecycle::CancellationToken;
use crate::units::u002::wire::{SkillEntry, SkillListRequest, SkillListValue};
use dsh_prelude::async_trait;
use dsh_prelude::serde_json::Value;
use std::sync::Arc;

/// One discovered skill before user-invocability filtering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredSkill {
    pub path: Option<String>,
    pub name: String,
    pub description: String,
    pub when_to_use: Option<String>,
    pub model_invocable: bool,
    pub user_invocable: bool,
}

/// Opaque scope key owned by the Agent preset registry.
pub type ScopeKey = String;

/// A held preset scope. Dropping the implementation releases the lease.
pub trait ScopeLease: Send {
    fn key(&self) -> ScopeKey;
}

/// Skill registry seam consumed by this controller.
#[async_trait]
pub trait SkillRegistryFacade: Send + Sync {
    /// List resolved skills for one cwd and optional viewing scope. The
    /// registry owns provider lookup, cancellation, layering, and body laziness.
    async fn list(
        &self,
        cwd: &str,
        scope: Option<&ScopeKey>,
        cancel: CancellationToken,
    ) -> Result<Vec<DiscoveredSkill>, String>;
}

/// Agent preset seam needed for scoped skill visibility.
#[async_trait]
pub trait AgentPresetSkillFacade: Send + Sync {
    /// Skill registry private to a live Agent's preset, when one exists.
    fn service_for_skills(&self, agent_id: &str) -> Option<Arc<dyn SkillRegistryFacade>>;
    /// Acquire a standing preset scope without creating an Agent. Failure is
    /// deliberately collapsed by the caller into global-scope fallback.
    async fn acquire_scope(
        &self,
        agent_preset: Option<&str>,
    ) -> Result<Box<dyn ScopeLease>, String>;
}

/// Host facts needed by the skill catalog.
#[async_trait]
pub trait SkillHostFacade: Send + Sync {
    /// Read one projected immutable Session cut without activating an Agent.
    async fn observe_projected_session(
        &self,
        session_id: &str,
        cancel: CancellationToken,
    ) -> Result<SessionObservation, ObserveFailure>;
    /// Whether the exact Session currently owns a live Agent.
    fn live_agent_exists(&self, session_id: &str) -> bool;
    /// Resolve the live Agent's current working directory. This belongs to the
    /// working-directory service and may perform cancellable filesystem work.
    async fn ensure_live_working_directory(
        &self,
        session_id: &str,
        cancel: CancellationToken,
    ) -> Result<String, String>;
    /// Deployment fallback when neither projection nor header carries a cwd.
    fn default_working_directory(&self) -> String;
}

/// Host service backing the generated `skills` Remote namespace.
pub struct SessionSkillCatalog {
    host: Arc<dyn SkillHostFacade>,
    global_skills: Option<Arc<dyn SkillRegistryFacade>>,
    presets: Option<Arc<dyn AgentPresetSkillFacade>>,
}

impl SessionSkillCatalog {
    pub fn new(
        host: Arc<dyn SkillHostFacade>,
        global_skills: Option<Arc<dyn SkillRegistryFacade>>,
        presets: Option<Arc<dyn AgentPresetSkillFacade>>,
    ) -> Self {
        Self {
            host,
            global_skills,
            presets,
        }
    }

    /// List the user-invocable skills visible to one Session composition.
    pub async fn list(
        &self,
        request: SkillListRequest,
        cancel: CancellationToken,
    ) -> RemoteResult<SkillListValue> {
        let session_id = request.session_id.as_str();
        let observation = self
            .host
            .observe_projected_session(session_id, cancel.clone())
            .await
            .map_err(|error| match error {
                ObserveFailure::NotFound(_) => RemoteError::session_not_found(session_id),
                ObserveFailure::Internal(message) => RemoteError::internal(format!(
                    "session \"{session_id}\" could not be inspected: {message}"
                )),
            })?;
        let Some(projections) = observation.projections else {
            return Err(RemoteError::internal(format!(
                "session \"{session_id}\" could not be inspected: skill catalog requires a projected Session observation"
            )));
        };
        let mut cwd = projections
            .values
            .get("workingDirectory")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| observation.header.cwd.clone())
            .unwrap_or_else(|| self.host.default_working_directory());
        let agent_preset = projections
            .values
            .get("agentPreset")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let live = self.host.live_agent_exists(session_id);
        if live {
            cwd = self
                .host
                .ensure_live_working_directory(session_id, cancel.clone())
                .await
                .map_err(|message| {
                    RemoteError::internal(format!(
                        "session \"{session_id}\" could not be inspected: {message}"
                    ))
                })?;
        }

        let scoped = if live {
            self.presets
                .as_ref()
                .and_then(|presets| presets.service_for_skills(session_id))
        } else {
            None
        };
        let registry = scoped.or_else(|| self.global_skills.clone()).ok_or_else(|| RemoteError::internal(
            "skill registry is absent: neither this session's agent preset nor the host composition mounts @deepseek-ai/dsh-skill"
        ))?;

        let lease = if live {
            None
        } else if let Some(presets) = &self.presets {
            presets.acquire_scope(agent_preset.as_deref()).await.ok()
        } else {
            None
        };
        let scope_key = lease.as_ref().map(|lease| lease.key());
        let skills = registry
            .list(&cwd, scope_key.as_ref(), cancel)
            .await
            .map_err(|message| RemoteError::internal(format!("skill listing failed: {message}")))?;
        Ok(SkillListValue {
            skills: skills
                .into_iter()
                .filter(|skill| skill.user_invocable)
                .map(|skill| SkillEntry {
                    path: skill.path,
                    name: skill.name,
                    description: skill.description,
                    when_to_use: skill.when_to_use,
                    model_invocable: skill.model_invocable,
                })
                .collect(),
        })
    }
}
