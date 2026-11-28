//! Live-session integration for the title service.
//!
//! The oracle consumes core `Session` values directly. Native integration
//! keeps that ownership exact by deriving every read from the live agent's
//! session at call time; no event projection is cached in the adapter.
//! `LiveTitleSessionStore` uses live-agent object identity for the store
//! liveness comparison that JavaScript expresses with `!==`.

use std::sync::Arc;

use dsh_core::events::EventEnvelope;
use dsh_core::ids::SessionId;
use dsh_core::session_header::SessionOrigin;
use dsh_core_agent::{Agent, LiveAgentRegistry};
use dsh_prelude::serde_json::Value;

use super::{
    SessionTitleError, SessionTitleEventData, SessionTitleModelIdentity, TitleEvent, TitleSession,
    TitleSessionStore,
};

fn text_content(content: Option<&Value>) -> String {
    content
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
        .filter_map(|block| block.get("text").and_then(Value::as_str))
        .collect::<Vec<_>>()
        .join("\n")
}

fn route_from_config(config: &Value) -> Option<SessionTitleModelIdentity> {
    Some(SessionTitleModelIdentity {
        provider: config.get("provider").and_then(Value::as_str)?.to_owned(),
        model: config.get("model").and_then(Value::as_str)?.to_owned(),
    })
}

/// Reduce one full session-log envelope into the title domain's event shape.
///
/// This is the integration reducer the service contract names: text blocks of
/// `user/message` join with `'\n'` and non-text blocks contribute neither text
/// nor separators; `request/header` exposes only its route pair; unrelated
/// events retain ordering as `Other`. A malformed `session/title` payload also
/// reduces to `Other`: the oracle's static type cannot represent such a value,
/// and fabricating a title from it would be less faithful than ignoring it as
/// a title event.
pub fn title_event_of(event: &EventEnvelope) -> TitleEvent {
    let seq = event.seq.get();
    match event.kind.as_str() {
        "user/message" => TitleEvent::UserMessage {
            seq,
            source_kind: event
                .data
                .get("source")
                .and_then(|source| source.get("kind"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            text: text_content(event.data.get("content")),
        },
        "session/title" => {
            match dsh_prelude::serde_json::from_value::<SessionTitleEventData>(event.data.clone()) {
                Ok(data) => TitleEvent::Title {
                    seq,
                    time: event.time as f64,
                    data,
                },
                Err(_) => TitleEvent::Other { seq },
            }
        }
        "request/header" => event
            .data
            .get("header")
            .and_then(|header| header.get("config"))
            .and_then(route_from_config)
            .map(|route| TitleEvent::RequestHeader {
                seq,
                provider: route.provider,
                model: route.model,
            })
            .unwrap_or(TitleEvent::Other { seq }),
        _ => TitleEvent::Other { seq },
    }
}

/// Reduce a complete ordered session-log snapshot.
pub fn title_events_of(events: &[EventEnvelope]) -> Vec<TitleEvent> {
    events.iter().map(title_event_of).collect()
}

/// Live-agent-backed [`TitleSession`].
#[derive(Clone)]
pub struct LiveTitleSession {
    agent: Arc<Agent>,
}

impl LiveTitleSession {
    /// Adapt the session owned by one exact live agent.
    pub fn new(agent: Arc<Agent>) -> Self {
        Self { agent }
    }

    /// The exact live agent whose session is being titled.
    pub fn agent(&self) -> Arc<Agent> {
        self.agent.clone()
    }

    /// Erase the adapter for service consumers.
    pub fn into_facade(self) -> Arc<dyn TitleSession> {
        Arc::new(self)
    }
}

impl From<Arc<Agent>> for LiveTitleSession {
    fn from(agent: Arc<Agent>) -> Self {
        Self::new(agent)
    }
}

impl TitleSession for LiveTitleSession {
    fn id(&self) -> String {
        self.agent.id().to_string()
    }

    fn object_identity(&self) -> usize {
        Arc::as_ptr(&self.agent) as usize
    }

    fn events(&self) -> Vec<TitleEvent> {
        title_events_of(&self.agent.events())
    }

    fn append_title(&self, data: SessionTitleEventData) -> Result<(), SessionTitleError> {
        let data = dsh_prelude::serde_json::to_value(data)
            .map_err(|error| SessionTitleError(error.to_string()))?;
        self.agent
            .append_event("session/title", data)
            .map(|_| ())
            .map_err(|error| SessionTitleError(error.to_string()))
    }

    fn is_seeded(&self) -> bool {
        self.agent.header().is_seeded
    }

    fn origin(&self) -> Option<String> {
        match self.agent.header().origin {
            Some(SessionOrigin::Subagent) => Some("subagent".to_owned()),
            None => None,
        }
    }

    fn request_route(&self) -> Option<SessionTitleModelIdentity> {
        self.agent
            .request_header_config()
            .as_ref()
            .and_then(route_from_config)
    }
}

/// Exact live-object liveness check over [`LiveAgentRegistry`].
#[derive(Clone, Default)]
pub struct LiveTitleSessionStore {
    registry: LiveAgentRegistry,
}

impl LiveTitleSessionStore {
    /// Adapt one live-agent registry.
    pub fn new(registry: LiveAgentRegistry) -> Self {
        Self { registry }
    }

    /// The registry behind this store facade.
    pub fn registry(&self) -> LiveAgentRegistry {
        self.registry.clone()
    }
}

impl TitleSessionStore for LiveTitleSessionStore {
    fn is_live(&self, session: &Arc<dyn TitleSession>) -> bool {
        let id = SessionId::from(session.id());
        self.registry
            .get(&id)
            .is_some_and(|agent| Arc::as_ptr(&agent) as usize == session.object_identity())
    }
}

#[cfg(test)]
mod tests {
    use dsh_core::session_header::SessionHeader;
    use dsh_core_agent::units::u031b::AgentOptions;
    use dsh_core_session::units::u023a::LiveSession;
    use dsh_prelude::serde_json::json;

    use super::*;
    use crate::units::u037c::{SessionTitleSource, fold_session_title};

    fn activate(registry: &LiveAgentRegistry, id: &str) -> Arc<Agent> {
        let session = LiveSession::new(SessionHeader::new(SessionId::from(id), 0), Vec::new())
            .expect("session");
        registry
            .activate(session, AgentOptions::default())
            .expect("agent")
    }

    #[test]
    fn reducer_extracts_user_text_title_and_route_events() {
        let registry = LiveAgentRegistry::new();
        let agent = activate(&registry, "title-events");
        agent
            .append_surface_event(
                "user/message",
                json!({
                    "id":"m1",
                    "role":"user",
                    "source":{"kind":"user"},
                    "content":[
                        {"type":"text","text":"first"},
                        {"type":"image","attachment":"ignored"},
                        {"type":"text","text":"second"}
                    ]
                }),
                json!("append"),
                None,
            )
            .expect("user message");
        agent
            .append_event(
                "request/header",
                json!({"header":{"config":{"provider":"p","model":"m"}},"reason":"test"}),
            )
            .expect("request header");
        let session = LiveTitleSession::new(agent);
        let events = session.events();

        assert_eq!(
            events[0],
            TitleEvent::UserMessage {
                seq: 0,
                source_kind: "user".into(),
                text: "first\nsecond".into(),
            }
        );
        assert_eq!(
            events[1],
            TitleEvent::RequestHeader {
                seq: 1,
                provider: "p".into(),
                model: "m".into(),
            }
        );
        assert_eq!(
            session.request_route(),
            Some(SessionTitleModelIdentity {
                provider: "p".into(),
                model: "m".into(),
            })
        );
    }

    #[test]
    fn append_title_commits_exact_payload_and_fold_reads_it() {
        let registry = LiveAgentRegistry::new();
        let agent = activate(&registry, "title-append");
        let session = LiveTitleSession::new(agent);
        session
            .append_title(SessionTitleEventData {
                title: "A title".into(),
                message_seqs: vec![2, 3],
                source: SessionTitleSource::Fallback,
            })
            .expect("append");

        let snapshot = fold_session_title(&session.events()).expect("title");
        assert_eq!(snapshot.title, "A title");
        assert_eq!(snapshot.message_seqs, vec![2, 3]);
        assert_eq!(snapshot.source, SessionTitleSource::Fallback);
    }

    #[test]
    fn store_requires_the_exact_live_agent_object() {
        let registry = LiveAgentRegistry::new();
        let agent = activate(&registry, "title-live");
        let session: Arc<dyn TitleSession> = LiveTitleSession::new(agent.clone()).into_facade();
        let store = LiveTitleSessionStore::new(registry.clone());

        assert!(store.is_live(&session));
        registry.dispose(&agent.id());
        assert!(!store.is_live(&session));
    }
}
