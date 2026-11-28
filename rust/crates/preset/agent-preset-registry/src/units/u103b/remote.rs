//! Typert/Remote endpoint adapters for the production agent-preset registry.

use std::sync::Arc;

use dsh_api_gateway::units::u001::error::RemoteFailure;
use dsh_api_gateway::units::u001::gateway::{
    GatewayInvocation, LookupProvider, RegisteredRemoteMethod, RemoteMethodHandler,
};
use dsh_api_gateway::units::u001::types::{
    InvocationDescriptor, InvocationParameterDescriptor, InvocationParameterSource,
    InvocationReceiver, TypertCodec,
};
use dsh_prelude::{
    async_trait,
    serde_json::{Value, json},
};

use crate::units::u103b::types::AgentPresetRemoteError;
use crate::units::u103b::{AgentPresetSelectionAgent, Registry};

/// Resolver seam supplied by the production agent/session owner. Gateway
/// lookup resolution intentionally remains an identity validation step; this
/// resolver is the typed same-process Agent boundary.
#[async_trait]
pub trait AgentPresetAgentResolver: Send + Sync {
    async fn agent(&self, session_id: &str) -> Option<Arc<dyn AgentPresetSelectionAgent>>;
}

/// Lookup provider for the `agents` lookup namespace. It validates the wire
/// identity and returns the canonical session id as JSON. The typed agent
/// object never crosses the wire or the type-erased gateway boundary.
#[derive(Debug, Default)]
pub struct AgentPresetAgentLookup;

#[async_trait]
impl LookupProvider for AgentPresetAgentLookup {
    fn key(&self) -> &str {
        "agents"
    }
    fn wire(&self) -> &str {
        "agent"
    }
    fn wire_type_symbol(&self) -> Option<&str> {
        None
    }

    async fn resolve(&self, identity: Value) -> Result<Option<Value>, RemoteFailure> {
        Ok(identity
            .as_str()
            .filter(|value| !value.is_empty())
            .map(|value| Value::String(value.to_owned())))
    }
}

fn direct_descriptor(
    method: &str,
    parameters: Vec<InvocationParameterDescriptor>,
) -> InvocationDescriptor {
    InvocationDescriptor {
        id: format!("agentPresets/{method}"),
        service: "agentPresets".to_owned(),
        namespace: "agentPresets".to_owned(),
        method: method.to_owned(),
        implementation: None,
        mode: None,
        invocation: InvocationReceiver::Direct,
        parameters,
        uplink: None,
        cancellation: false,
        result: TypertCodec::SrcJson,
        scope: None,
    }
}

fn json_parameter(name: &str) -> InvocationParameterDescriptor {
    InvocationParameterDescriptor {
        name: name.to_owned(),
        wire: name.to_owned(),
        source: InvocationParameterSource::Json,
        lookup: None,
        codec: TypertCodec::SrcJson,
        accepts_undefined: false,
    }
}

fn remote_failure(error: AgentPresetRemoteError) -> RemoteFailure {
    let details = error.details.as_object().cloned().unwrap_or_default();
    RemoteFailure::with_details(error.code.as_str(), error.message, details)
}

struct ListHandler(Arc<Registry>);

#[async_trait]
impl RemoteMethodHandler for ListHandler {
    async fn invoke(
        &self,
        _args: Vec<Value>,
        _invocation: Arc<GatewayInvocation>,
    ) -> Result<Value, RemoteFailure> {
        dsh_prelude::serde_json::to_value(self.0.remote_export_list().await)
            .map_err(|error| RemoteFailure::new("agent-preset/invalid", error.to_string()))
    }
}

struct ReadHandler(Arc<Registry>);

#[async_trait]
impl RemoteMethodHandler for ReadHandler {
    async fn invoke(
        &self,
        args: Vec<Value>,
        _invocation: Arc<GatewayInvocation>,
    ) -> Result<Value, RemoteFailure> {
        let id = args.first().and_then(Value::as_str).ok_or_else(|| {
            RemoteFailure::new(
                "gateway/input-invalid",
                "agentPresets/read requires an agentPreset string",
            )
        })?;
        let document = self.0.remote_read_result(id).map_err(remote_failure)?;
        dsh_prelude::serde_json::to_value(document)
            .map_err(|error| RemoteFailure::new("agent-preset/invalid", error.to_string()))
    }
}

struct SelectHandler {
    registry: Arc<Registry>,
    agents: Arc<dyn AgentPresetAgentResolver>,
}

#[async_trait]
impl RemoteMethodHandler for SelectHandler {
    async fn invoke(
        &self,
        args: Vec<Value>,
        _invocation: Arc<GatewayInvocation>,
    ) -> Result<Value, RemoteFailure> {
        let session_id = args.first().and_then(Value::as_str).ok_or_else(|| {
            RemoteFailure::new(
                "gateway/input-invalid",
                "agentPresets/select requires an agent lookup identity",
            )
        })?;
        let requested = args.get(1).and_then(Value::as_str).ok_or_else(|| {
            RemoteFailure::new(
                "gateway/input-invalid",
                "agentPresets/select requires an agentPreset string",
            )
        })?;
        let agent = self.agents.agent(session_id).await.ok_or_else(|| {
            RemoteFailure::with_details(
                "gateway/lookup-not-found",
                "lookup provider \"agents\" did not resolve the requested identity",
                json!({"field":"agent"})
                    .as_object()
                    .cloned()
                    .unwrap_or_default(),
            )
        })?;
        let selected = self
            .registry
            .select_external(
                &agent.session_id(),
                agent.scope_key(),
                agent.open_turn_start_seq(),
                agent.last_turn(),
                agent.recorded_agent_preset(),
                requested,
                |kind, data| async move { agent.append_event(kind, data).await },
            )
            .await
            .map_err(remote_failure)?;
        Ok(Value::String(selected))
    }
}

/// Exact unary endpoint registrations owned by `AgentPresetRegistry`:
/// `list`, `read`, and blank-session `select`.
pub fn registered_remote_methods(
    registry: Arc<Registry>,
    agents: Arc<dyn AgentPresetAgentResolver>,
) -> Vec<RegisteredRemoteMethod> {
    let mut select = direct_descriptor(
        "select",
        vec![
            InvocationParameterDescriptor {
                name: "agent".to_owned(),
                wire: "agent".to_owned(),
                source: InvocationParameterSource::Lookup,
                lookup: Some("agents".to_owned()),
                codec: TypertCodec::SrcJson,
                accepts_undefined: false,
            },
            json_parameter("agentPreset"),
        ],
    );
    select.scope = None;
    vec![
        RegisteredRemoteMethod {
            descriptor: direct_descriptor("list", Vec::new()),
            resources: Vec::new(),
            handler: Arc::new(ListHandler(registry.clone())),
        },
        RegisteredRemoteMethod {
            descriptor: direct_descriptor("read", vec![json_parameter("agentPreset")]),
            resources: Vec::new(),
            handler: Arc::new(ReadHandler(registry.clone())),
        },
        RegisteredRemoteMethod {
            descriptor: select,
            resources: Vec::new(),
            handler: Arc::new(SelectHandler { registry, agents }),
        },
    ]
}

/// Register the endpoints and their lookup provider in one integration step.
pub fn register_remote_methods(
    dispatcher: &mut dsh_api_gateway::units::u001::gateway::TypertGatewayDispatcher,
    registry: Arc<Registry>,
    agents: Arc<dyn AgentPresetAgentResolver>,
) {
    dispatcher
        .providers
        .register_lookup(Arc::new(AgentPresetAgentLookup));
    for method in registered_remote_methods(registry, agents) {
        dispatcher.register(method);
    }
}
