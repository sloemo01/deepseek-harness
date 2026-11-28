//! Adapter from the identity-bearing live core [`Agent`] to the MCP tool
//! runtime's narrow agent facade.
//!
//! The oracle reads the executing agent itself at tool time:
//! `agent.session.requestHeader()?.config` supplies the recorded route fields
//! first, and `agent.options` supplies each fallback independently. This
//! adapter performs no merging or caching, so image admission observes exactly
//! the same values at exactly the same commit point.

use std::sync::Arc;

use dsh_core_agent::Agent;
use serde_json::Value;

use super::tool_runtime::{AgentFacade, ModelRoute, ScopeKey};

/// Live-agent implementation of the MCP [`AgentFacade`].
#[derive(Clone)]
pub struct McpLiveAgent {
    agent: Arc<Agent>,
}

impl McpLiveAgent {
    /// Adapt one exact live agent object. The returned facade keeps the same
    /// `Arc`, so disposal, session appends, and options updates are observed
    /// through the live object rather than a snapshot.
    pub fn new(agent: Arc<Agent>) -> Self {
        Self { agent }
    }

    /// The exact live agent behind this facade.
    pub fn agent(&self) -> Arc<Agent> {
        self.agent.clone()
    }

    /// Erase the adapter for tool-runtime consumers.
    pub fn into_facade(self) -> Arc<dyn AgentFacade> {
        Arc::new(self)
    }
}

impl From<Arc<Agent>> for McpLiveAgent {
    fn from(agent: Arc<Agent>) -> Self {
        Self::new(agent)
    }
}

fn string_field(value: Option<&Value>, field: &str) -> Option<String> {
    value
        .and_then(|value| value.get(field))
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
}

impl AgentFacade for McpLiveAgent {
    fn identity(&self) -> ScopeKey {
        self.agent.scope_key()
    }

    fn routed_model(&self) -> ModelRoute {
        let config = self.agent.request_header_config();
        ModelRoute {
            provider: string_field(config.as_ref(), "provider"),
            model: string_field(config.as_ref(), "model"),
        }
    }

    fn configured_model(&self) -> ModelRoute {
        let options = self.agent.options();
        ModelRoute {
            provider: options.provider,
            model: options.model,
        }
    }
}

#[cfg(test)]
mod tests {
    use dsh_core::ids::SessionId;
    use dsh_core::session_header::SessionHeader;
    use dsh_core_agent::units::u031b::AgentOptions;
    use dsh_core_session::units::u023a::{LiveSession, SessionEventInput};
    use serde_json::json;

    use super::*;

    fn input(kind: &str, data: Value) -> SessionEventInput {
        SessionEventInput {
            kind: kind.to_owned(),
            data,
            surface_op: None,
            source_event_seqs: None,
            ignorable: None,
            time: None,
        }
    }

    #[test]
    fn exposes_scope_identity_and_exact_route_layers() {
        let session = LiveSession::new(
            SessionHeader::new(SessionId::from("session-1"), 0),
            Vec::new(),
        )
        .expect("session");
        session
            .append(input(
                "request/header",
                json!({
                    "header": {
                        "config": { "provider": "routed-provider", "model": "routed-model" }
                    },
                    "reason": "test"
                }),
            ))
            .expect("request header");
        let agent = Agent::compose(
            session,
            AgentOptions {
                provider: Some("configured-provider".into()),
                model: Some("configured-model".into()),
                ..AgentOptions::default()
            },
        )
        .expect("agent");
        let scope = agent.scope_key();
        let facade = McpLiveAgent::new(agent);

        assert_eq!(facade.identity(), scope);
        assert_eq!(
            facade.routed_model(),
            ModelRoute {
                provider: Some("routed-provider".into()),
                model: Some("routed-model".into()),
            }
        );
        assert_eq!(
            facade.configured_model(),
            ModelRoute {
                provider: Some("configured-provider".into()),
                model: Some("configured-model".into()),
            }
        );
    }

    #[test]
    fn absent_recorded_route_exposes_absent_fields_not_fallbacks() {
        let session = LiveSession::new(
            SessionHeader::new(SessionId::from("session-2"), 0),
            Vec::new(),
        )
        .expect("session");
        let agent = Agent::compose(session, AgentOptions::default()).expect("agent");
        let facade = McpLiveAgent::new(agent);

        assert_eq!(facade.routed_model(), ModelRoute::default());
        assert_eq!(facade.configured_model(), ModelRoute::default());
    }
}
