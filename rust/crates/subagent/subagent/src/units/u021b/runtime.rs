//! Service Definition for the subagent capability seam: provider registry plus
//! capability-validating managed activation API.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json;

use super::lifecycle::{LifecycleEmitter, SubagentLifecycleEvent};
use super::list_children::{
    SubagentCatalogQuery, SubagentDescendantListEntry, list_descendants, resolve_agent_path,
};
use crate::units::u021c::manager::{SubagentDelivery, SubagentManager};
use crate::units::u021c::names::ROOT_AGENT_NAME;
use crate::units::u021d::types::{
    AgentRef, CancellationToken, ContentBlock, MessageId, SessionId, SubagentActivation,
    SubagentActivationSpec, SubagentCapabilities, SubagentCapacity, SubagentError,
    SubagentErrorCode, SubagentInterruptAuthority, SubagentMemberNames, SubagentProvider,
    SubagentResult, SubagentSendMessageOptions,
};

/// Host configuration for continuable subagent capacity.
pub struct SubagentRuntimeConfig {
    pub max_active_subagents: Arc<dyn Fn() -> usize + Send + Sync>,
    pub max_depth: Arc<dyn Fn() -> u64 + Send + Sync>,
}

impl Default for SubagentRuntimeConfig {
    fn default() -> Self {
        Self {
            max_active_subagents: Arc::new(|| 8),
            max_depth: Arc::new(|| 1),
        }
    }
}

/// Validate a runtime delegation depth (`assertSubagentMaxDepth`).
pub fn assert_subagent_max_depth(depth: Option<u64>) -> SubagentResult<()> {
    const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;
    if depth.is_some_and(|depth| depth > MAX_SAFE_INTEGER) {
        return Err(SubagentError::new(
            "subagent maxDepth must be a non-negative safe integer",
            SubagentErrorCode::InvalidDepth,
        ));
    }
    Ok(())
}

/// One human message addressed to a continuable subagent.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct SubagentPromptRequest {
    pub request_id: String,
    pub child_session_id: SessionId,
    pub delivery: String,
    pub content: Vec<ContentBlock>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub client_time_zone: Option<String>,
}

/// Inbox identity returned once the continuation accepts one human message.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
#[serde(rename_all = "camelCase")]
pub struct SubagentPromptReceipt {
    pub message_id: MessageId,
}

/// Uniform acknowledgement that one interrupt request was admitted.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct SubagentInterruptReceipt {
    pub accepted: bool,
}

/// Attachment/image admission hook supplied by the attachment-store integration.
#[async_trait]
pub trait PromptContentAdmission: Send + Sync {
    async fn admit_prompt_content(
        &self,
        content: Vec<ContentBlock>,
    ) -> SubagentResult<Vec<ContentBlock>>;
}

/// Named provider registry with managed activations, durable discovery, and local child messaging.
pub struct SubagentRuntime {
    providers: Mutex<HashMap<String, Arc<dyn SubagentProvider>>>,
    manager: Option<Arc<SubagentManager>>,
    config: SubagentRuntimeConfig,
    lifecycle: LifecycleEmitter,
    catalog_query: Option<Arc<dyn SubagentCatalogQuery>>,
    prompt_admission: Option<Arc<dyn PromptContentAdmission>>,
}

impl SubagentRuntime {
    pub fn new(
        manager: Option<Arc<SubagentManager>>,
        config: SubagentRuntimeConfig,
        lifecycle: LifecycleEmitter,
        catalog_query: Option<Arc<dyn SubagentCatalogQuery>>,
        prompt_admission: Option<Arc<dyn PromptContentAdmission>>,
    ) -> Arc<Self> {
        Arc::new(Self {
            providers: Mutex::new(HashMap::new()),
            manager,
            config,
            lifecycle,
            catalog_query,
            prompt_admission,
        })
    }

    /// Current concurrency limit shared by all descendants in each subagent tree.
    pub fn max_active_subagents(&self) -> usize {
        (self.config.max_active_subagents)()
    }

    /// Resolve a delegation tool's depth policy against the current user setting.
    pub fn resolve_max_depth(
        &self,
        configured: Option<u64>,
        provider_managed: bool,
    ) -> SubagentResult<Option<u64>> {
        if provider_managed {
            return Ok(None);
        }
        if configured.is_some() {
            return Ok(configured);
        }
        let depth = (self.config.max_depth)();
        assert_subagent_max_depth(Some(depth))?;
        Ok(Some(depth))
    }

    fn require_manager(&self) -> SubagentResult<Arc<SubagentManager>> {
        self.manager.clone().ok_or_else(|| {
            SubagentError::new(
                "continuable subagents require the agents service",
                SubagentErrorCode::ContinuationUnavailable,
            )
        })
    }

    fn expect_provider(&self, name: &str) -> SubagentResult<Arc<dyn SubagentProvider>> {
        self.providers
            .lock()
            .expect("provider registry mutex poisoned")
            .get(name)
            .cloned()
            .ok_or_else(|| {
                SubagentError::new(
                    format!("no subagent provider registered for \"{name}\""),
                    SubagentErrorCode::NoProvider,
                )
            })
    }

    fn assert_provider_current(&self, provider: &Arc<dyn SubagentProvider>) -> SubagentResult<()> {
        let current = self
            .providers
            .lock()
            .expect("provider registry mutex poisoned")
            .get(provider.name())
            .cloned();
        if current.is_none_or(|current| !Arc::ptr_eq(&current, provider)) {
            return Err(SubagentError::new(
                format!(
                    "subagent provider \"{}\" changed during startup; retry the delegation",
                    provider.name()
                ),
                SubagentErrorCode::ProviderChanged,
            ));
        }
        Ok(())
    }

    fn assert_capabilities(
        &self,
        provider: &dyn SubagentProvider,
        spec: &SubagentActivationSpec,
    ) -> SubagentResult<()> {
        let capabilities = provider.capabilities();
        if spec.agent_preset.is_some()
            && (!capabilities.agent_preset || provider.inherits_parent_context())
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
                spec.agent_options.is_some(),
                capabilities.agent_options,
                "agentOptions",
            ),
            (
                spec.output_schema.is_some(),
                capabilities.output_schema,
                "outputSchema",
            ),
            (
                spec.max_depth.is_some(),
                capabilities.depth_limit,
                "depthLimit",
            ),
        ];
        for (requested, supported, capability) in needs {
            if requested && !supported {
                return Err(SubagentError::new(
                    format!(
                        "subagent provider \"{}\" does not support the \"{capability}\" capability",
                        provider.name()
                    ),
                    SubagentErrorCode::UnsupportedCapability,
                ));
            }
        }
        Ok(())
    }

    /// Establish a managed child with backend-specific execution capabilities.
    pub async fn start_activation(
        self: &Arc<Self>,
        spec: SubagentActivationSpec,
    ) -> SubagentResult<SubagentActivation> {
        let provider = self.expect_provider(&spec.provider)?;
        if spec.child_id.is_some() && !provider.supports_local() {
            return Err(SubagentError::new(
                "reserved child ids require a local backend",
                SubagentErrorCode::UnsupportedCapability,
            ));
        }
        assert_subagent_max_depth(spec.max_depth)?;
        self.assert_capabilities(provider.as_ref(), &spec)?;
        let manager = self.require_manager()?;
        if !manager.exact_live_agent(&spec.parent).await {
            return Err(SubagentError::new(
                "subagent creation requires the exact live parent agent",
                SubagentErrorCode::Unauthorized,
            ));
        }
        if let Some(schema) = &spec.output_schema {
            if schema.get("type").and_then(serde_json::Value::as_str) != Some("object") {
                return Err(SubagentError::new(
                    "subagent outputSchema must be an object-rooted JSON Schema",
                    SubagentErrorCode::UnsupportedCapability,
                ));
            }
        }
        if provider.supports_local() {
            let provider_for_prepare = provider.clone();
            let runtime = self.clone();
            return manager
                .start_local(spec, move |request| async move {
                    runtime.assert_provider_current(&provider_for_prepare)?;
                    provider_for_prepare.prepare_continuable(request).await
                })
                .await;
        }
        let provider_for_start = provider.clone();
        let runtime = self.clone();
        manager
            .start_external(spec, move |request| async move {
                runtime.assert_provider_current(&provider_for_start)?;
                provider_for_start.start(request).await
            })
            .await
    }

    /// Resolve the root shared by an Agent and its other agents in its subagent tree.
    pub async fn root_of(&self, caller: &AgentRef) -> SubagentResult<AgentRef> {
        self.require_manager()?.root_of(caller).await
    }

    /// Observe the shared concurrency capacity of the caller's subagent tree.
    pub async fn capacity_of(&self, caller: &AgentRef) -> SubagentResult<SubagentCapacity> {
        self.require_manager()?.capacity_of(caller).await
    }

    /// Report the model-facing names of a live tree member and its direct creator.
    pub async fn names_of(&self, agent: &AgentRef) -> SubagentResult<SubagentMemberNames> {
        self.require_manager()?.names_of(agent).await
    }

    /// Resolve a model-supplied agent reference within the caller's tree.
    pub async fn resolve_name(
        &self,
        caller: &AgentRef,
        name: &str,
        signal: &CancellationToken,
    ) -> SubagentResult<SessionId> {
        let root = self.root_of(caller).await?;
        if name == ROOT_AGENT_NAME {
            return Ok(root.id().clone());
        }
        let query = self.catalog_query.clone().ok_or_else(|| {
            SubagentError::new(
                "listing subagents requires the sessionQuery service (load @deepseek-ai/dsh-session-query)",
                SubagentErrorCode::SubagentControlQueryUnavailable,
            )
        })?;
        if let Some(resolved) = resolve_agent_path(query.as_ref(), root.id(), name, signal).await? {
            return Ok(resolved);
        }
        if name.contains('/') {
            return Err(SubagentError::new(
                format!(
                    "agent name {} was not found in this subagent tree; use list_agents to see the names",
                    serde_json::to_string(name).unwrap_or_else(|_| name.to_owned())
                ),
                SubagentErrorCode::AgentNameNotFound,
            ));
        }
        Ok(name.to_owned())
    }

    /// Join progressing subagent tree work for its root.
    pub async fn wait_for_tree_work(&self, root: &AgentRef) -> SubagentResult<bool> {
        match &self.manager {
            Some(manager) => manager.wait_for_tree_work(root).await,
            None => Ok(false),
        }
    }

    /// Steer one model-authored message to another member of the same subagent tree.
    pub async fn send_message(
        self: &Arc<Self>,
        sender: &AgentRef,
        target_id: &SessionId,
        content: Vec<ContentBlock>,
        options: SubagentSendMessageOptions,
    ) -> SubagentResult<MessageId> {
        self.require_manager()?
            .send_message(sender, target_id, content, options.signal)
            .await
    }

    /// Interrupt one live child's current execution.
    pub async fn interrupt(
        &self,
        target_session_id: &SessionId,
        authority: SubagentInterruptAuthority,
    ) -> SubagentResult<()> {
        match &self.manager {
            Some(manager) => manager.interrupt(target_session_id, authority).await,
            None => Ok(()),
        }
    }

    /// Close admission and stop all instances in the selected subagent trees.
    pub async fn drain_descendants(self: &Arc<Self>, parents: &[AgentRef]) -> SubagentResult<()> {
        match &self.manager {
            Some(manager) => manager.drain_descendants(parents).await,
            None => Ok(()),
        }
    }

    /// Recursively list reachable parent catalogs in stable pre-order.
    pub async fn list_descendants(
        &self,
        root_session_id: &SessionId,
        signal: Option<&CancellationToken>,
    ) -> SubagentResult<Vec<SubagentDescendantListEntry>> {
        let query = self.catalog_query.clone().ok_or_else(|| {
            SubagentError::new(
                "listing subagents requires the sessionQuery service (load @deepseek-ai/dsh-session-query)",
                SubagentErrorCode::SubagentControlQueryUnavailable,
            )
        })?;
        list_descendants(query.as_ref(), root_session_id, signal).await
    }

    /// Deliver one browser-authored message to a continuable child.
    pub async fn prompt(
        &self,
        request: SubagentPromptRequest,
        signal: CancellationToken,
    ) -> SubagentResult<SubagentPromptReceipt> {
        if let Some(zone) = &request.client_time_zone {
            if !valid_client_time_zone(zone) {
                return Err(SubagentError::new(
                    "clientTimeZone must be UTC or a valid IANA Area/Location name",
                    SubagentErrorCode::Unauthorized,
                ));
            }
        }
        let all_text = request
            .content
            .iter()
            .all(|part| part.get("type").and_then(serde_json::Value::as_str) == Some("text"));
        let content = if all_text {
            request.content
        } else {
            let admission = self.prompt_admission.clone().ok_or_else(|| {
                SubagentError::new(
                    "subagent image prompt requires an attachment store",
                    SubagentErrorCode::ContinuationUnavailable,
                )
            })?;
            admission.admit_prompt_content(request.content).await?
        };
        let delivery = match request.delivery.as_str() {
            "queue" => SubagentDelivery::Queue,
            "steer" => SubagentDelivery::Steer,
            _ => {
                return Err(SubagentError::new(
                    "subagent prompt delivery must be queue or steer",
                    SubagentErrorCode::Unauthorized,
                ));
            }
        };
        let message_id = self
            .require_manager()?
            .deliver_prompt(&request.child_session_id, content, delivery, signal)
            .await?;
        Ok(SubagentPromptReceipt { message_id })
    }

    /// Remote face of user interruption.
    pub async fn interrupt_by_user(
        &self,
        child_session_id: &SessionId,
    ) -> SubagentInterruptReceipt {
        if self.manager.is_some() {
            let _ = self
                .interrupt(child_session_id, SubagentInterruptAuthority::User)
                .await;
        }
        SubagentInterruptReceipt { accepted: true }
    }

    /// Register a provider under its name. Disposal is exact and HMR safe.
    pub fn register_provider(
        self: &Arc<Self>,
        provider: Arc<dyn SubagentProvider>,
    ) -> SubagentResult<impl FnOnce() + Send> {
        let name = provider.name().to_owned();
        if !provider.supports_start() && !provider.supports_local() {
            return Err(SubagentError::new(
                format!("subagent provider \"{name}\" must implement start or prepareContinuable"),
                SubagentErrorCode::UnsupportedCapability,
            ));
        }
        {
            let mut providers = self
                .providers
                .lock()
                .expect("provider registry mutex poisoned");
            if providers.contains_key(&name) {
                return Err(SubagentError::new(
                    format!("a subagent provider named \"{name}\" is already registered"),
                    SubagentErrorCode::DuplicateProvider,
                ));
            }
            providers.insert(name.clone(), provider);
        }
        self.lifecycle
            .emit(SubagentLifecycleEvent::ProviderAdded(name.clone()));
        let runtime = self.clone();
        let removed = AtomicBool::new(false);
        Ok(move || {
            if removed.swap(true, Ordering::SeqCst) {
                return;
            }
            runtime
                .providers
                .lock()
                .expect("provider registry mutex poisoned")
                .remove(&name);
            runtime
                .lifecycle
                .emit(SubagentLifecycleEvent::ProviderRemoved(name));
        })
    }

    /// Look up a provider by name.
    pub fn get_provider(&self, name: &str) -> Option<Arc<dyn SubagentProvider>> {
        self.providers
            .lock()
            .expect("provider registry mutex poisoned")
            .get(name)
            .cloned()
    }
}

/// Browser zone validation without depending on a timezone database crate:
/// UTC or an IANA-shaped Area/Location name. The canonicalization integration
/// verifies exact database membership when the time crate lands.
fn valid_client_time_zone(value: &str) -> bool {
    if value == "UTC" {
        return true;
    }
    let mut parts = value.split('/');
    let (Some(area), Some(location)) = (parts.next(), parts.next()) else {
        return false;
    };
    if parts.next().is_some_and(|rest| rest.is_empty()) {
        return false;
    }
    !area.is_empty()
        && !location.is_empty()
        && value
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '/' | '_' | '-' | '+' | '.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_validation_accepts_safe_integer_range() {
        assert!(assert_subagent_max_depth(None).is_ok());
        assert!(assert_subagent_max_depth(Some(0)).is_ok());
        assert!(assert_subagent_max_depth(Some(9_007_199_254_740_991)).is_ok());
        assert_eq!(
            assert_subagent_max_depth(Some(9_007_199_254_740_992))
                .unwrap_err()
                .code,
            "INVALID_DEPTH"
        );
    }

    #[test]
    fn timezone_shape_matches_iana_contract() {
        assert!(valid_client_time_zone("UTC"));
        assert!(valid_client_time_zone("America/New_York"));
        assert!(!valid_client_time_zone("not-a-zone"));
        assert!(!valid_client_time_zone("/New_York"));
    }
}
