//! Production Agent-preset facade over the canonical preset registry.
//!
//! The API controller speaks in `AgentFacade` objects while the preset registry
//! owns exact generation retention. This adapter bridges those contracts with
//! immutable core-Agent scope keys and binds scope disposal to the live-Agent
//! lifecycle, so reused blank Sessions and forked children share the registry's
//! single retention ledger rather than a copied preset id.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

use dsh_core::ids::SessionId as CoreSessionId;
use dsh_core_agent::units::u031b::TurnBoundaryProjection;
use dsh_core_agent::{Agent, AgentLifecycleEdge, LiveAgentRegistry};
use dsh_prelude::anyhow::anyhow;
use dsh_prelude::async_trait;
use dsh_prelude::serde_json::Value;
use dsh_preset_agent_preset_registry::units::u103b::remote::AgentPresetAgentResolver;
use dsh_preset_agent_preset_registry::units::u103b::{
    AgentPresetRegistry, AgentPresetSelectionAgent, ExternalPresetScope,
};

use crate::units::u002::agent::{AgentFacade, AgentPresetRegistryFacade};
use crate::units::u002::wire::SessionWireEvent;

#[derive(Default)]
struct TurnBoundary {
    open_turn_start_seq: Option<u64>,
    last_turn: u64,
}

fn turn_boundary(events: &[SessionWireEvent]) -> TurnBoundary {
    let mut boundary = TurnBoundary::default();
    for event in events {
        match event.event_type.as_str() {
            "turn/start" => {
                boundary.open_turn_start_seq = u64::try_from(event.seq).ok();
                if let Some(turn) = event.data.get("turn").and_then(Value::as_u64) {
                    boundary.last_turn = turn;
                }
            }
            "turn/end" => boundary.open_turn_start_seq = None,
            _ => {}
        }
    }
    boundary
}

fn recorded_agent_preset(agent: &Arc<dyn AgentFacade>) -> Option<String> {
    let mut selected = agent.header().agent_preset;
    for event in agent.events() {
        if event.event_type != "agent-preset/selected" {
            continue;
        }
        if let Some(preset) = event.data.get("agentPreset").and_then(Value::as_str) {
            selected = Some(preset.to_owned());
        }
    }
    selected
}

fn remote_message(
    error: dsh_preset_agent_preset_registry::units::u103b::types::AgentPresetRemoteError,
) -> String {
    format!("{}: {}", error.code.as_str(), error.message)
}

/// Live production facade used by `ApiSessionAgentController`.
///
/// Scope owners are keyed by Session id and removed on the core Agent's
/// disposed lifecycle edge. The map is therefore bounded by live Agents rather
/// than by all historical Sessions.
pub struct LiveAgentPresetRegistryFacade {
    presets: Arc<AgentPresetRegistry>,
    scopes: Mutex<HashMap<String, ExternalPresetScope>>,
}

impl LiveAgentPresetRegistryFacade {
    pub fn new(presets: Arc<AgentPresetRegistry>, agents: &LiveAgentRegistry) -> Arc<Self> {
        let facade = Arc::new(Self {
            presets,
            scopes: Mutex::new(HashMap::new()),
        });
        let weak: Weak<Self> = Arc::downgrade(&facade);
        agents.observe_lifecycle(move |agent, edge| {
            if edge != AgentLifecycleEdge::Disposed {
                return;
            }
            let Some(facade) = weak.upgrade() else {
                return;
            };
            let removed = facade
                .scopes
                .lock()
                .expect("agent preset scope map poisoned")
                .remove(agent.id().as_str());
            drop(removed);
        });
        facade
    }

    fn ensure_scope(&self, agent: &Arc<dyn AgentFacade>) -> Result<(), String> {
        let scope_key = agent.preset_scope_key().ok_or_else(|| {
            format!(
                "session \"{}\" has no composable agent-preset execution scope",
                agent.id()
            )
        })?;
        let mut scopes = self.scopes.lock().expect("agent preset scope map poisoned");
        scopes
            .entry(agent.id())
            .or_insert_with(|| self.presets.external_scope(scope_key));
        Ok(())
    }

    /// Bind one not-yet-published execution scope and return its lifetime
    /// owner. The host adopts the owner only after Agent registration commits;
    /// dropping it on failure unwinds the temporary binding.
    pub async fn bind_unpublished_scope(
        &self,
        requested: Option<&str>,
        scope_key: u64,
    ) -> Result<(String, ExternalPresetScope), String> {
        let owner = self.presets.external_scope(scope_key);
        let id = self
            .presets
            .bind_external(requested, scope_key)
            .await
            .map_err(|error| error.to_string())?;
        Ok((id, owner))
    }

    /// Retain a successfully published Agent's scope owner until its disposed
    /// lifecycle edge. Reusing an id replaces the stale owner, which then
    /// unwinds only that older scope.
    pub fn adopt_scope(&self, session_id: &str, owner: ExternalPresetScope) {
        let replaced = self
            .scopes
            .lock()
            .expect("agent preset scope map poisoned")
            .insert(session_id.to_owned(), owner);
        drop(replaced);
    }

    /// Join a child scope to its parent's exact retained revision. This is the
    /// inheritance primitive used by subagent/fork composition owners.
    pub fn compose_child_from_parent(
        &self,
        child_scope_key: u64,
        parent_scope_key: u64,
    ) -> Result<Option<String>, String> {
        self.presets
            .compose_from_external(child_scope_key, parent_scope_key)
            .map_err(|error| error.to_string())
    }

    /// Exact service lookup in the revision inherited by a scope.
    pub fn service_for_scope(
        &self,
        scope_key: u64,
        service: &str,
    ) -> Result<Option<Arc<dyn std::any::Any + Send + Sync>>, String> {
        self.presets
            .service_for_scope(scope_key, service)
            .map_err(|error| error.to_string())
    }
}

#[async_trait]
impl AgentPresetRegistryFacade for LiveAgentPresetRegistryFacade {
    async fn resolve(&self, requested: Option<&str>) -> Result<String, String> {
        let row = self
            .presets
            .resolve(requested)
            .await
            .map_err(|error| error.to_string())?;
        if let Some(broken) = row.broken {
            return Err(format!("Agent preset {} is unavailable: {broken}", row.id));
        }
        Ok(row.id)
    }

    async fn select(&self, agent: &Arc<dyn AgentFacade>, preset: &str) -> Result<(), String> {
        self.ensure_scope(agent)?;
        let scope_key = agent
            .preset_scope_key()
            .ok_or_else(|| "agent has no composable agent-preset execution scope".to_owned())?;
        let boundary = turn_boundary(&agent.events());
        let recorded = recorded_agent_preset(agent);
        let target = agent.clone();
        self.presets
            .select_external(
                &agent.id(),
                scope_key,
                boundary.open_turn_start_seq,
                boundary.last_turn,
                recorded,
                preset,
                move |kind, data| {
                    let target = target.clone();
                    async move {
                        target
                            .append_event(kind, data)
                            .await
                            .map_err(|error| anyhow!(error))
                    }
                },
            )
            .await
            .map(|_| ())
            .map_err(remote_message)
    }

    fn preset_for_session(&self, agent: &Arc<dyn AgentFacade>) -> Option<String> {
        recorded_agent_preset(agent)
    }
}

/// Core-Agent selection surface used by `agentPresets/select`.
struct LiveSelectionAgent {
    agent: Arc<Agent>,
}

#[async_trait]
impl AgentPresetSelectionAgent for LiveSelectionAgent {
    fn session_id(&self) -> String {
        self.agent.id().as_str().to_owned()
    }

    fn scope_key(&self) -> u64 {
        self.agent.scope_key().id()
    }

    fn open_turn_start_seq(&self) -> Option<u64> {
        TurnBoundaryProjection::from_events(&self.agent.events()).open_turn_start_seq
    }

    fn last_turn(&self) -> u64 {
        TurnBoundaryProjection::from_events(&self.agent.events()).last_turn
    }

    fn recorded_agent_preset(&self) -> Option<String> {
        let mut selected = self.agent.header().agent_preset.clone();
        for event in self.agent.events() {
            if event.kind != "agent-preset/selected" {
                continue;
            }
            if let Some(preset) = event.data.get("agentPreset").and_then(Value::as_str) {
                selected = Some(preset.to_owned());
            }
        }
        selected
    }

    async fn append_event(&self, kind: &str, data: Value) -> dsh_prelude::anyhow::Result<()> {
        self.agent
            .append_event(kind, data)
            .map(|_| ())
            .map_err(|error| anyhow!(error.to_string()))
    }
}

/// Production resolver for the registry's `agents` lookup namespace. It only
/// resolves currently live ordinary Agents; cold or disposed identities do not
/// produce a selection authority.
pub struct LiveAgentPresetAgentResolver {
    agents: LiveAgentRegistry,
}

impl LiveAgentPresetAgentResolver {
    pub fn new(agents: LiveAgentRegistry) -> Self {
        Self { agents }
    }
}

#[async_trait]
impl AgentPresetAgentResolver for LiveAgentPresetAgentResolver {
    async fn agent(&self, session_id: &str) -> Option<Arc<dyn AgentPresetSelectionAgent>> {
        self.agents
            .get(&CoreSessionId::from(session_id))
            .map(|agent| {
                Arc::new(LiveSelectionAgent { agent }) as Arc<dyn AgentPresetSelectionAgent>
            })
    }
}

/// Construct the paired production adapter halves in one integration step:
/// the controller facade that binds new/resumed Agents, and the remote lookup
/// resolver used by `agentPresets/select`.
pub fn live_agent_preset_integration(
    presets: Arc<AgentPresetRegistry>,
    agents: &LiveAgentRegistry,
) -> (
    Arc<LiveAgentPresetRegistryFacade>,
    Arc<LiveAgentPresetAgentResolver>,
) {
    (
        LiveAgentPresetRegistryFacade::new(presets, agents),
        Arc::new(LiveAgentPresetAgentResolver::new(agents.clone())),
    )
}

/// Wire the complete production agent-preset seam into a Typert gateway in
/// one step: controller facade construction, exact activation binding through
/// [`LiveAgentHost`](crate::units::u002::live::LiveAgentHost), lookup
/// resolution, and `list`/`read`/`select` endpoint registration.
///
/// The returned facade must also be passed to `LiveAgentHost::with_presets`
/// and `ApiSessionAgentController::new`; retaining it preserves scope cleanup
/// subscriptions for the host lifetime.
pub fn register_live_agent_preset_remote(
    dispatcher: &mut dsh_api_gateway::units::u001::gateway::TypertGatewayDispatcher,
    presets: Arc<AgentPresetRegistry>,
    agents: &LiveAgentRegistry,
) -> Arc<LiveAgentPresetRegistryFacade> {
    let (facade, resolver) = live_agent_preset_integration(presets.clone(), agents);
    dsh_preset_agent_preset_registry::units::u103b::register_remote_methods(
        dispatcher, presets, resolver,
    );
    facade
}
