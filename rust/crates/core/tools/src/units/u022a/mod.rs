//! JSON Schema primitives and the canonical tool-registration adapter.
//!
//! The registry adapter binds authored [`ToolDefinition`] values to the staged
//! execution pipeline implemented in sibling unit `u022b`. It owns scoped
//! registration visibility, duplicate/reserved-name validation, disposal, and
//! admission snapshots; it deliberately does not define a second tool wire or
//! execution vocabulary.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use dsh_core_agent::Agent;
use dsh_core_scope::units::u041a::ScopeKey;

use super::u022b::{
    HarnessError, RUN_CODE_NAME, ResolvedToolSet, ScheduledToolDispatch, ScheduledToolPreparation,
    ToolDefinition, ToolExecutionInput, ToolExecutionPipeline, ToolExecutionResult,
    ToolExecutionSource, ToolResultObserver, ToolSchema,
};

pub mod json_schema;

pub use json_schema::{
    JsonSchemaError, UNSUPPORTED_SCHEMA, assert_object_json_schema, assert_supported_json_schema,
    validate_json_schema_value,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct RegistrationKey {
    scope: Option<ScopeKey>,
    name: String,
}

#[derive(Default)]
struct RegistryState {
    entries: HashMap<RegistrationKey, Arc<ToolDefinition>>,
    order: Vec<RegistrationKey>,
}

impl RegistryState {
    fn insert(
        &mut self,
        key: RegistrationKey,
        definition: Arc<ToolDefinition>,
    ) -> Result<(), HarnessError> {
        if self.entries.contains_key(&key) {
            let message = if key.scope.is_some() {
                format!("tool \"{}\" is already registered in this scope", key.name)
            } else {
                format!(
                    "tool \"{}\" is already registered (for a per-agent variant, register through that agent's `agent.ctx` instead)",
                    key.name
                )
            };
            return Err(HarnessError::type_error(message));
        }
        self.order.push(key.clone());
        self.entries.insert(key, definition);
        Ok(())
    }

    fn remove(&mut self, key: &RegistrationKey, definition: &Arc<ToolDefinition>) -> bool {
        let Some(existing) = self.entries.get(key) else {
            return false;
        };
        if !Arc::ptr_eq(existing, definition) {
            return false;
        }
        self.entries.remove(key);
        self.order.retain(|candidate| candidate != key);
        true
    }

    fn get(&self, name: &str, scope: Option<ScopeKey>) -> Option<Arc<ToolDefinition>> {
        if let Some(scope) = scope {
            let scoped = RegistrationKey {
                scope: Some(scope),
                name: name.to_owned(),
            };
            if let Some(definition) = self.entries.get(&scoped) {
                return Some(definition.clone());
            }
        }
        self.entries
            .get(&RegistrationKey {
                scope: None,
                name: name.to_owned(),
            })
            .cloned()
    }

    fn visible(&self, scope: Option<ScopeKey>) -> Vec<Arc<ToolDefinition>> {
        let mut visible = HashMap::<String, Arc<ToolDefinition>>::new();
        let mut order = Vec::<String>::new();
        for key in &self.order {
            if key.scope.is_none()
                && let Some(definition) = self.entries.get(key)
            {
                if !visible.contains_key(&key.name) {
                    order.push(key.name.clone());
                }
                visible.insert(key.name.clone(), definition.clone());
            }
        }
        if scope.is_some() {
            for key in &self.order {
                if key.scope == scope
                    && let Some(definition) = self.entries.get(key)
                {
                    if !visible.contains_key(&key.name) {
                        order.push(key.name.clone());
                    }
                    visible.insert(key.name.clone(), definition.clone());
                }
            }
        }
        order
            .into_iter()
            .filter_map(|name| visible.get(&name).cloned())
            .collect()
    }
}

fn validate_registration(definition: &ToolDefinition) -> Result<(), HarnessError> {
    if definition.name == RUN_CODE_NAME {
        return Err(HarnessError::type_error(format!(
            "tool name \"{RUN_CODE_NAME}\" is reserved for the PTC mode presentation transport and cannot be registered or shadowed"
        )));
    }
    if let Some(timeout_ms) = definition.timeout_ms
        && (!timeout_ms.is_finite() || timeout_ms <= 0.0)
    {
        return Err(HarnessError::type_error(format!(
            "tool \"{}\" timeoutMs must be a positive finite number",
            definition.name
        )));
    }
    assert_supported_json_schema(&definition.output.schema).map_err(|error| HarnessError {
        message: error.to_string(),
        code: Some(UNSUPPORTED_SCHEMA.to_owned()),
        name: Some("JsonSchemaError".to_owned()),
        reason: None,
    })?;
    Ok(())
}

/// Exact owner of one registration. Dropping the value unregisters the tool;
/// explicit [`ToolRegistration::dispose`] is available when the caller needs
/// the commit point before drop order.
pub struct ToolRegistration {
    state: Arc<RwLock<RegistryState>>,
    key: RegistrationKey,
    definition: Arc<ToolDefinition>,
    active: Arc<AtomicBool>,
}

impl ToolRegistration {
    /// The immutable definition this registration installed.
    pub fn definition(&self) -> Arc<ToolDefinition> {
        self.definition.clone()
    }

    pub fn dispose(&mut self) {
        if self.active.swap(false, Ordering::SeqCst) {
            self.state
                .write()
                .expect("tool registry lock poisoned")
                .remove(&self.key, &self.definition);
        }
    }
}

impl Drop for ToolRegistration {
    fn drop(&mut self) {
        self.dispose();
    }
}

impl std::fmt::Debug for ToolRegistration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolRegistration")
            .field("name", &self.key.name)
            .field("scope", &self.key.scope)
            .finish()
    }
}

struct RegistryExecutionSource {
    state: Arc<RwLock<RegistryState>>,
}

impl ToolExecutionSource for RegistryExecutionSource {
    fn get(
        &self,
        name: &str,
        agent: Option<&Agent>,
        tool_set: Option<&ResolvedToolSet>,
    ) -> Option<Arc<ToolDefinition>> {
        let scope = agent.map(Agent::scope_key);
        if let Some(tool_set) = tool_set {
            return tool_set.get_for(name, scope.as_ref());
        }
        self.state
            .read()
            .expect("tool registry lock poisoned")
            .get(name, scope)
    }
}

/// Canonical registry adapter consumed by tool plugins.
///
/// Global registrations are visible everywhere. A scoped registration shadows
/// a global registration of the same name only for that exact scope; admission
/// snapshots remain owned by the scope they were resolved for and become
/// inert after [`ResolvedToolSet::dispose`].
pub struct ToolRegistry {
    state: Arc<RwLock<RegistryState>>,
    result_observers: Arc<std::sync::Mutex<Vec<Arc<dyn ToolResultObserver>>>>,
}

impl Default for ToolRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ToolRegistry {
    pub fn new() -> Self {
        Self {
            state: Arc::new(RwLock::new(RegistryState::default())),
            result_observers: Arc::new(std::sync::Mutex::new(Vec::new())),
        }
    }

    /// Observe every authoritative final result from pipelines constructed by
    /// this registry. Observer registration is an effect of the registry, just
    /// as tool registration is.
    pub fn add_result_observer(&self, observer: Arc<dyn ToolResultObserver>) {
        self.result_observers
            .lock()
            .expect("tool registry observers poisoned")
            .push(observer);
    }

    /// Register one canonical definition globally.
    pub fn register(
        &self,
        definition: Arc<ToolDefinition>,
    ) -> Result<ToolRegistration, HarnessError> {
        self.register_inner(None, definition)
    }

    /// Register one canonical definition for one exact execution scope.
    pub fn register_scoped(
        &self,
        scope: ScopeKey,
        definition: Arc<ToolDefinition>,
    ) -> Result<ToolRegistration, HarnessError> {
        self.register_inner(Some(scope), definition)
    }

    fn register_inner(
        &self,
        scope: Option<ScopeKey>,
        definition: Arc<ToolDefinition>,
    ) -> Result<ToolRegistration, HarnessError> {
        validate_registration(&definition)?;
        let key = RegistrationKey {
            scope,
            name: definition.name.clone(),
        };
        self.state
            .write()
            .expect("tool registry lock poisoned")
            .insert(key.clone(), definition.clone())?;
        Ok(ToolRegistration {
            state: self.state.clone(),
            key,
            definition,
            active: Arc::new(AtomicBool::new(true)),
        })
    }

    /// Read the currently visible definition for one exact scope.
    pub fn get(&self, name: &str, scope: Option<ScopeKey>) -> Option<Arc<ToolDefinition>> {
        self.state
            .read()
            .expect("tool registry lock poisoned")
            .get(name, scope)
    }

    /// The visible definitions for one exact scope, with scoped shadowing applied.
    pub fn definitions(&self, scope: Option<ScopeKey>) -> Vec<Arc<ToolDefinition>> {
        self.state
            .read()
            .expect("tool registry lock poisoned")
            .visible(scope)
    }

    /// Model-facing schemas for the visible definitions, already stripped of
    /// execution callbacks and execution-only metadata by [`ToolDefinition::schema`].
    pub fn schemas(&self, scope: Option<ScopeKey>) -> Vec<ToolSchema> {
        self.definitions(scope)
            .iter()
            .map(|definition| definition.schema())
            .collect()
    }

    /// Capture admission for one exact scope. The snapshot is closed with the
    /// owning step or batch through [`ResolvedToolSet::dispose`].
    pub fn resolve(&self, scope: Option<ScopeKey>) -> ResolvedToolSet {
        ResolvedToolSet::for_owner(self.definitions(scope), scope)
    }

    /// Capture admission for the agent's exact execution scope.
    pub fn resolve_for_agent(&self, agent: &Agent) -> ResolvedToolSet {
        self.resolve(Some(agent.scope_key()))
    }

    /// Construct the canonical staged pipeline bound to this registry's live
    /// execution source. Policy listeners and guards are intentionally owned
    /// by the returned pipeline value.
    pub fn execution_pipeline(&self) -> ToolExecutionPipeline {
        let pipeline = ToolExecutionPipeline::with_source(
            ResolvedToolSet::empty(),
            Arc::new(RegistryExecutionSource {
                state: self.state.clone(),
            }),
        );
        for observer in self
            .result_observers
            .lock()
            .expect("tool registry observers poisoned")
            .iter()
        {
            pipeline.add_result_observer(observer.clone());
        }
        pipeline
    }

    /// Execute one input through a fresh policy-empty canonical pipeline.
    /// Hosts that install pre/execute/post listeners or guards should create
    /// one [`Self::execution_pipeline`] and drive the same three stages.
    pub async fn execute_input(&self, input: ToolExecutionInput) -> ToolExecutionResult {
        let pipeline = self.execution_pipeline();
        match pipeline.prepare(input).await {
            ScheduledToolPreparation::Dispatch { exec } => {
                let outcome = pipeline.dispatch(exec.clone()).await;
                pipeline.complete(exec, outcome).await
            }
            ScheduledToolPreparation::PostResult { exec, result } => {
                pipeline
                    .complete(exec, ScheduledToolDispatch::PostResult { result })
                    .await
            }
            ScheduledToolPreparation::FinalResult { exec, result } => {
                pipeline
                    .complete(exec, ScheduledToolDispatch::FinalResult { result })
                    .await
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u022b::{ContentBlock, DefineToolOptions, ToolSignal, define_tool};
    use dsh_core::events::SESSION_FORMAT_VERSION;
    use dsh_core::ids::SessionId;
    use dsh_core::session_header::SessionHeader;
    use dsh_core_agent::units::u031b::AgentOptions;
    use dsh_core_session::units::u023a::LiveSession;
    use dsh_prelude::serde_json::{Value, json};

    fn echo_definition() -> Arc<ToolDefinition> {
        Arc::new(
            define_tool(DefineToolOptions {
                name: "echo".into(),
                description: "Echo text".into(),
                parameters: json!({
                    "text": { "type": "string", "required": true }
                }),
                output_schema: json!({ "type": "string" }),
                render: Arc::new(|_args, value| {
                    Ok(vec![ContentBlock::Text {
                        text: value.as_str().expect("validated string").to_owned(),
                    }])
                }),
                presentation_meta: None,
                defer_loading: None,
                timeout_ms: None,
                is_concurrency_safe: None,
                execute: Arc::new(|args, _exec| {
                    Box::pin(async move { Ok(args.get("text").cloned().expect("validated text")) })
                }),
                project_content: None,
                finalize_content: None,
                present_call: None,
                present_result: None,
            })
            .expect("echo definition"),
        )
    }

    fn agent(id: &str) -> Arc<Agent> {
        let header = SessionHeader {
            version: SESSION_FORMAT_VERSION,
            id: SessionId::from(id),
            created_at: 1_700_000_000_000,
            is_seeded: false,
            cwd: Some("/tmp".into()),
            parent_session: None,
            origin: None,
            delegation_depth: Some(0),
            agent_preset: None,
        };
        let session = LiveSession::new(header, vec![]).expect("live session");
        Agent::compose(session, AgentOptions::default()).expect("agent")
    }

    #[test]
    fn registration_validates_reserved_names_and_disposes_exact_owner() {
        let registry = ToolRegistry::new();
        let echo = echo_definition();
        let registration = registry.register(echo.clone()).expect("register echo");
        let duplicate = registry.register(echo).expect_err("duplicate rejected");
        assert_eq!(
            duplicate.message,
            "tool \"echo\" is already registered (for a per-agent variant, register through that agent's `agent.ctx` instead)"
        );
        assert!(registry.get("echo", None).is_some());
        drop(registration);
        assert!(registry.get("echo", None).is_none());
    }

    #[test]
    fn schema_projection_uses_the_canonical_llm_wire_shape() {
        let registry = ToolRegistry::new();
        let _registration = registry.register(echo_definition()).expect("register");
        let schemas = registry.schemas(None);
        assert_eq!(schemas.len(), 1);
        assert_eq!(
            dsh_prelude::serde_json::to_value(&schemas[0]).expect("serialize schema"),
            json!({
                "name": "echo",
                "description": "Echo text",
                "parameters": {
                    "type": "object",
                    "properties": { "text": { "type": "string" } },
                    "required": ["text"]
                }
            })
        );
    }

    #[dsh_prelude::tokio::test]
    async fn registered_tool_executes_through_real_agent_scoped_pipeline() {
        let registry = ToolRegistry::new();
        let _registration = registry.register(echo_definition()).expect("register");
        let agent = agent("tool-contract-agent");
        let admission = registry.resolve_for_agent(&agent);
        let pipeline = registry.execution_pipeline();
        let mut input = ToolExecutionInput::root(
            "call-1",
            "echo",
            json!({ "text": "hello" }),
            ToolSignal::new(),
        );
        input.agent = Some(agent);
        input.tool_set = Some(admission);

        let result = pipeline.prepare(input).await;
        let ScheduledToolPreparation::Dispatch { exec } = result else {
            panic!("expected dispatch")
        };
        let outcome = pipeline.dispatch(exec.clone()).await;
        let result = pipeline.complete(exec, outcome).await;

        assert!(!result.is_error);
        assert_eq!(result.value, Some(Value::String("hello".into())));
        assert_eq!(
            dsh_prelude::serde_json::to_value(&result.content).expect("serialize content"),
            json!([{ "type": "text", "text": "hello" }])
        );
    }
}
