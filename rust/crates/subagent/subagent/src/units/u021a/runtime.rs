//! Service-definition runtime: named provider registry, capability validation,
//! depth policy, and lifecycle publication primitives.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use crate::units::u021a::depth::assert_subagent_max_depth;
use crate::units::u021a::error::{SubagentError, SubagentErrorCode};
use crate::units::u021a::manager::SubagentManager;
use crate::units::u021a::names::ROOT_AGENT_NAME;
use crate::units::u021a::types::{
    Agent, SubagentActivation, SubagentActivationSpec, SubagentCapabilities, SubagentCapacity,
    SubagentInterruptAuthority, SubagentMemberNames, SubagentProvider, SubagentSendMessageOptions,
    SubagentStartRequest,
};
use dsh_core::ids::SessionId;
use dsh_llm_llm::units::u085a::types::{ContentBlock, MessageId};

/// Host configuration for continuable subagent capacity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    /// Maximum live children sharing uninterrupted continuable parent links; default 8.
    pub max_active_subagents: u64,
    /// Default delegation depth for tools without an explicit limit; default 1.
    pub max_depth: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            max_active_subagents: 8,
            max_depth: 1,
        }
    }
}

type ProviderMap = Arc<Mutex<HashMap<String, Arc<dyn SubagentProvider>>>>;
type LifecycleCallback = Arc<dyn Fn(SubagentLifecycleEvent) + Send + Sync>;

/// Lifecycle edge published by the runtime.
#[derive(Debug, Clone, PartialEq)]
pub enum SubagentLifecycleEvent {
    ProviderAdded(String),
    ProviderRemoved(String),
    Start(crate::units::u021a::types::SubagentRunInfo),
    End(crate::units::u021a::types::SubagentRunEndInfo),
}

/// Contained lifecycle dispatcher: every listener is invoked independently and
/// panic/exception propagation is contained at this boundary.
#[derive(Clone, Default)]
pub struct LifecycleEmitter {
    listeners: Arc<Mutex<Vec<LifecycleCallback>>>,
}

impl LifecycleEmitter {
    pub fn listen(&self, callback: LifecycleCallback) -> impl FnOnce() {
        self.listeners
            .lock()
            .expect("lifecycle listeners poisoned")
            .push(Arc::clone(&callback));
        let listeners = Arc::downgrade(&self.listeners);
        move || {
            if let Some(listeners) = listeners.upgrade() {
                listeners
                    .lock()
                    .expect("lifecycle listeners poisoned")
                    .retain(|existing| !Arc::ptr_eq(existing, &callback));
            }
        }
    }

    pub fn emit(&self, event: SubagentLifecycleEvent) {
        let listeners = self
            .listeners
            .lock()
            .expect("lifecycle listeners poisoned")
            .clone();
        for listener in listeners {
            let _ =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| listener(event.clone())));
        }
    }
}

/// Named provider registry with capability-validating startup admission.
pub struct SubagentRuntime {
    config: Config,
    providers: ProviderMap,
    lifecycle: LifecycleEmitter,
    manager: Mutex<Option<Arc<SubagentManager>>>,
}

impl Default for SubagentRuntime {
    fn default() -> Self {
        Self::new(Config::default())
    }
}

impl SubagentRuntime {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            providers: Arc::new(Mutex::new(HashMap::new())),
            lifecycle: LifecycleEmitter::default(),
            manager: Mutex::new(None),
        }
    }

    pub fn lifecycle(&self) -> LifecycleEmitter {
        self.lifecycle.clone()
    }

    pub fn max_active_subagents(&self) -> u64 {
        self.config.max_active_subagents
    }

    /// Resolve a delegation tool's depth policy against the current user setting.
    pub fn resolve_max_depth(
        &self,
        configured: Option<ResolvedDepthConfig>,
    ) -> Result<Option<u64>, String> {
        match configured {
            Some(ResolvedDepthConfig::ProviderManaged) => Ok(None),
            Some(ResolvedDepthConfig::Limit(depth)) => {
                assert_subagent_max_depth(Some(depth))?;
                Ok(Some(depth))
            }
            None => {
                assert_subagent_max_depth(Some(self.config.max_depth))?;
                Ok(Some(self.config.max_depth))
            }
        }
    }

    /// Register a provider under its name. The returned disposer removes exactly
    /// this registration when it is still current and emits provider-removed.
    pub fn register_provider(
        &self,
        provider: Arc<dyn SubagentProvider>,
    ) -> Result<impl FnOnce(), SubagentError> {
        let name = provider.name().to_owned();
        if !provider.supports_start() && !provider.supports_prepare_continuable() {
            return Err(SubagentError::new(
                format!("subagent provider \"{name}\" must implement start or prepareContinuable"),
                SubagentErrorCode::UnsupportedCapability,
            ));
        }
        {
            let mut providers = self.providers.lock().expect("provider registry poisoned");
            if providers.contains_key(&name) {
                return Err(SubagentError::new(
                    format!("a subagent provider named \"{name}\" is already registered"),
                    SubagentErrorCode::DuplicateProvider,
                ));
            }
            providers.insert(name.clone(), Arc::clone(&provider));
        }
        self.lifecycle
            .emit(SubagentLifecycleEvent::ProviderAdded(name.clone()));
        let providers = Arc::downgrade(&self.providers);
        let lifecycle = self.lifecycle.clone();
        let removal_provider = Arc::clone(&provider);
        Ok(move || {
            let Some(providers) = providers.upgrade() else {
                return;
            };
            let removed = {
                let mut guard = providers.lock().expect("provider registry poisoned");
                if guard
                    .get(&name)
                    .is_some_and(|current| Arc::ptr_eq(current, &removal_provider))
                {
                    guard.remove(&name);
                    true
                } else {
                    false
                }
            };
            if removed {
                lifecycle.emit(SubagentLifecycleEvent::ProviderRemoved(name));
            }
        })
    }

    /// Look up a provider by name.
    pub fn get_provider(&self, name: &str) -> Option<Arc<dyn SubagentProvider>> {
        self.providers
            .lock()
            .expect("provider registry poisoned")
            .get(name)
            .cloned()
    }

    /// A pending start must use the exact provider whose capabilities were checked.
    pub fn assert_provider_current(
        &self,
        provider: &Arc<dyn SubagentProvider>,
    ) -> Result<(), SubagentError> {
        let current = self.get_provider(provider.name());
        if current.is_some_and(|current| Arc::ptr_eq(&current, provider)) {
            Ok(())
        } else {
            Err(SubagentError::new(
                format!(
                    "subagent provider \"{}\" changed during startup; retry the delegation",
                    provider.name()
                ),
                SubagentErrorCode::ProviderChanged,
            ))
        }
    }

    /// Look up a provider for dispatch or fail loud.
    pub fn expect_provider(&self, name: &str) -> Result<Arc<dyn SubagentProvider>, SubagentError> {
        self.get_provider(name).ok_or_else(|| {
            SubagentError::new(
                format!("no subagent provider registered for \"{name}\""),
                SubagentErrorCode::NoProvider,
            )
        })
    }

    /// Reject the first requested capability that the provider lacks, in source order.
    pub fn assert_capabilities(
        &self,
        provider: &dyn SubagentProvider,
        request: &SubagentStartRequest,
    ) -> Result<(), SubagentError> {
        if request.agent_preset.is_some()
            && (!provider.capabilities().agent_preset || provider.inherits_parent_context())
        {
            return Err(SubagentError::new(
                format!(
                    "subagent provider \"{}\" does not support independent agent preset selection",
                    provider.name()
                ),
                SubagentErrorCode::UnsupportedCapability,
            ));
        }
        let needs = [
            (
                request.agent_options.is_some(),
                "agentOptions",
                provider.capabilities().agent_options,
            ),
            (
                request.output_schema.is_some(),
                "outputSchema",
                provider.capabilities().output_schema,
            ),
            (
                request.max_depth.is_some(),
                "depthLimit",
                provider.capabilities().depth_limit,
            ),
        ];
        for (when, cap, supported) in needs {
            if when && !supported {
                return Err(SubagentError::new(
                    format!(
                        "subagent provider \"{}\" does not support the \"{cap}\" capability",
                        provider.name()
                    ),
                    SubagentErrorCode::UnsupportedCapability,
                ));
            }
        }
        Ok(())
    }

    /// Attach the composed activation manager. This is the integration edge the
    /// Cordis service performs after the Agent service becomes available.
    pub fn attach_manager(&self, manager: Arc<SubagentManager>) {
        *self.manager.lock().expect("subagent manager poisoned") = Some(manager);
    }

    /// Resolve the activation manager or fail loud, matching the service's
    /// continuation-unavailable boundary before Agents are injected.
    pub fn require_manager(&self) -> Result<Arc<SubagentManager>, SubagentError> {
        self.manager
            .lock()
            .expect("subagent manager poisoned")
            .clone()
            .ok_or_else(|| {
                SubagentError::new(
                    "continuable subagents require the agents service",
                    SubagentErrorCode::ContinuationUnavailable,
                )
            })
    }

    /// Establish a managed child with backend-specific execution capabilities.
    pub async fn start_activation(
        &self,
        spec: SubagentActivationSpec,
    ) -> Result<Arc<dyn SubagentActivation>, SubagentError> {
        let provider = self.expect_provider(&spec.provider)?;
        if spec.child_id.is_some() && !provider.supports_prepare_continuable() {
            return Err(SubagentError::new(
                "reserved child ids require a local backend",
                SubagentErrorCode::UnsupportedCapability,
            ));
        }
        assert_subagent_max_depth(spec.max_depth)
            .map_err(|message| SubagentError::new(message, SubagentErrorCode::InvalidDepth))?;
        let capability_request = SubagentStartRequest {
            cwd: spec.cwd.clone(),
            agent_preset: spec.agent_preset.clone(),
            label: Some(spec.label.clone()),
            prompt: spec.prompt.clone(),
            parent: spec.parent.clone(),
            signal: spec.signal.clone(),
            agent_options: spec.agent_options.clone(),
            output_schema: spec.output_schema.clone(),
            max_depth: spec.max_depth,
        };
        self.assert_capabilities(provider.as_ref(), &capability_request)?;
        let manager = self.require_manager()?;
        self.assert_provider_current(&provider)?;
        if provider.supports_prepare_continuable() {
            manager.start_local(spec, provider).await
        } else {
            manager.start_external(spec, provider).await
        }
    }

    /// Resolve the root shared by an Agent and its other agents in its subagent tree.
    pub fn root_of(&self, caller: &Agent) -> Result<Agent, SubagentError> {
        self.require_manager()?.root_of(caller)
    }

    /// Observe the shared concurrency capacity of the caller's subagent tree.
    pub fn capacity_of(&self, caller: &Agent) -> Result<SubagentCapacity, SubagentError> {
        self.require_manager()?.capacity_of(caller)
    }

    /// Report model-facing names of a live tree member and its direct creator.
    pub fn names_of(&self, agent: &Agent) -> Result<SubagentMemberNames, SubagentError> {
        self.require_manager()?.names_of(agent)
    }

    /// Resolve `lead`, a slash-separated catalog path, or a single-token Session id.
    pub async fn resolve_name(
        &self,
        caller: &Agent,
        name: &str,
        signal: crate::units::u021a::cancellation::AbortSignal,
    ) -> Result<SessionId, SubagentError> {
        let manager = self.require_manager()?;
        let root = manager.root_of(caller)?;
        if name == ROOT_AGENT_NAME {
            return Ok(root.id);
        }
        if let Some(resolved) = manager.resolve_agent_path(&root, name, signal).await? {
            return Ok(resolved);
        }
        if name.contains('/') {
            return Err(SubagentError::new(
                format!(
                    "agent name {} was not found in this subagent tree; use list_agents to see the names",
                    dsh_prelude::serde_json::to_string(name).unwrap_or_else(|_| "\"\"".to_owned())
                ),
                SubagentErrorCode::AgentNameNotFound,
            ));
        }
        Ok(SessionId::from(name))
    }

    /// Steer one model-authored message to another member of the same subagent tree.
    pub async fn send_message(
        &self,
        sender: Agent,
        target_id: SessionId,
        content: Vec<ContentBlock>,
        options: SubagentSendMessageOptions,
    ) -> Result<MessageId, SubagentError> {
        self.require_manager()?
            .send_message(sender, target_id, content, options)
            .await
    }

    /// Interrupt one live child under trusted user or exact ancestor authority.
    pub fn interrupt(
        &self,
        target_session_id: SessionId,
        authority: SubagentInterruptAuthority,
    ) -> Result<(), SubagentError> {
        match self
            .manager
            .lock()
            .expect("subagent manager poisoned")
            .clone()
        {
            Some(manager) => manager.interrupt(&target_session_id, authority),
            None => Ok(()),
        }
    }

    /// Close admission and stop all instances in the selected subagent trees.
    pub async fn drain_descendants(&self, parents: &[Agent]) -> Result<(), SubagentError> {
        match self
            .manager
            .lock()
            .expect("subagent manager poisoned")
            .clone()
        {
            Some(manager) => manager.drain_descendants(parents).await,
            None => Ok(()),
        }
    }
}

/// Tool depth configuration: explicit numeric limit or provider-managed external delegation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolvedDepthConfig {
    ProviderManaged,
    Limit(u64),
}

/// Capability names in wire/source spelling.
pub const CAPABILITY_NAMES: [&str; 4] =
    ["agentOptions", "agentPreset", "outputSchema", "depthLimit"];

#[allow(dead_code)]
fn assert_provider_object_safe(_: &dyn SubagentProvider) {}

#[allow(dead_code)]
fn capabilities_are_copy(capabilities: SubagentCapabilities) -> SubagentCapabilities {
    capabilities
}
