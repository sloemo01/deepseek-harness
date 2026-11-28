//! Adapters from the native live Agent object to file upload's narrow seams.
//!
//! Object identity is deliberately preserved twice: the underlying
//! [`LiveAgentRegistry`] returns one `Arc<Agent>` allocation for a live entry,
//! and this module's facade cache returns one `Arc<LiveAgentFacade>` allocation
//! for that same allocation. `FileUploads::stage` can therefore use
//! `Arc::ptr_eq` with the same meaning as the oracle's `ctx.agents.get(id) !== agent`
//! check.
//!
//! [`LiveAgentResolver`] activates only already-materialized [`LiveSession`]s.
//! Reading a durable log from session persistence is owned by the missing
//! session-persistence lane; this module does not imitate that load. Once that
//! lane materializes a `LiveSession`, `LiveAgentRegistry::activate` is the exact
//! compose-and-register primitive used here, including loud invalid-inbox-history
//! failure.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock, Weak};

use async_trait::async_trait;
use dsh_core::ids::SessionId as CoreSessionId;
use dsh_core_agent::units::u031b::AgentOptions;
use dsh_core_agent::{Agent, AgentError, LiveAgentRegistry};
use dsh_core_session::units::u023a::LiveSession;
use serde_json::json;

use crate::units::u167a::error::{RemoteError, detail_object};
use crate::units::u167a::host::{AgentFacade, AgentRegistryFacade, AgentResolver, HostUploadError};
use crate::units::u167a::types::SessionId;

/// File-upload facade over the identity-bearing live Agent object.
pub struct LiveAgentFacade {
    agent: Arc<Agent>,
}

impl LiveAgentFacade {
    fn new(agent: Arc<Agent>) -> Self {
        Self { agent }
    }

    /// The exact underlying live Agent object.
    pub fn agent(&self) -> Arc<Agent> {
        self.agent.clone()
    }
}

impl AgentFacade for LiveAgentFacade {
    fn session_id(&self) -> SessionId {
        SessionId::new(self.agent.id().as_str())
    }

    fn session_key(&self) -> crate::units::u167a::host::SessionKey {
        crate::units::u167a::host::SessionKey(format!(
            "live-session:{}",
            self.agent.session().object_id()
        ))
    }

    fn is_subagent(&self) -> bool {
        self.agent.is_subagent()
    }
}

#[derive(Default)]
struct FacadeCache {
    by_agent: Mutex<HashMap<usize, Weak<LiveAgentFacade>>>,
}

impl FacadeCache {
    fn facade_for(&self, agent: Arc<Agent>) -> Arc<LiveAgentFacade> {
        let key = Arc::as_ptr(&agent) as *const () as usize;
        let mut cache = self.by_agent.lock().expect("agent facade cache poisoned");
        if let Some(existing) = cache.get(&key).and_then(Weak::upgrade) {
            return existing;
        }
        let facade = Arc::new(LiveAgentFacade::new(agent));
        cache.insert(key, Arc::downgrade(&facade));
        facade
    }
}

/// Identity-preserving registry adapter consumed by [`crate::units::u167a::host::FileUploads`].
#[derive(Clone)]
pub struct LiveAgentRegistryFacade {
    registry: LiveAgentRegistry,
    cache: Arc<FacadeCache>,
}

impl Default for LiveAgentRegistryFacade {
    fn default() -> Self {
        Self::new(LiveAgentRegistry::new())
    }
}

impl LiveAgentRegistryFacade {
    pub fn new(registry: LiveAgentRegistry) -> Self {
        Self {
            registry,
            cache: Arc::new(FacadeCache::default()),
        }
    }

    /// The underlying live-agent registry.
    pub fn live_registry(&self) -> LiveAgentRegistry {
        self.registry.clone()
    }

    /// Wrap one exact live Agent through the canonical facade cache.
    pub fn facade_for(&self, agent: Arc<Agent>) -> Arc<LiveAgentFacade> {
        self.cache.facade_for(agent)
    }

    /// Compose and register one Agent over an already-materialized Session.
    pub fn activate(
        &self,
        session: LiveSession,
        options: AgentOptions,
    ) -> Result<Arc<LiveAgentFacade>, AgentError> {
        let agent = self.registry.activate(session, options)?;
        Ok(self.facade_for(agent))
    }
}

impl AgentRegistryFacade for LiveAgentRegistryFacade {
    fn get(&self, session_id: &SessionId) -> Option<Arc<dyn AgentFacade>> {
        let id = CoreSessionId::from(session_id.as_str());
        self.registry
            .get(&id)
            .map(|agent| self.facade_for(agent) as Arc<dyn AgentFacade>)
    }
}

/// Source of already-materialized live Sessions.
///
/// This is not a persistence interface: implementors return a `LiveSession`
/// that already exists in memory. Durable decode, writer acquisition, repair,
/// and ownership are explicitly outside this adapter.
pub trait MaterializedSessionProvider: Send + Sync {
    fn materialized_session(&self, session_id: &CoreSessionId) -> Option<LiveSession>;
}

/// In-memory materialized-session index useful for process-local composition
/// and tests. Persistence integration can implement the same narrow provider
/// after it has performed the real load.
#[derive(Default)]
pub struct MaterializedSessionMap {
    sessions: RwLock<HashMap<CoreSessionId, LiveSession>>,
}

impl MaterializedSessionMap {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&self, session: LiveSession) -> Option<LiveSession> {
        self.sessions
            .write()
            .expect("materialized session map poisoned")
            .insert(session.id(), session)
    }

    pub fn remove(&self, session_id: &CoreSessionId) -> Option<LiveSession> {
        self.sessions
            .write()
            .expect("materialized session map poisoned")
            .remove(session_id)
    }
}

impl MaterializedSessionProvider for MaterializedSessionMap {
    fn materialized_session(&self, session_id: &CoreSessionId) -> Option<LiveSession> {
        self.sessions
            .read()
            .expect("materialized session map poisoned")
            .get(session_id)
            .cloned()
    }
}

/// Cold-session resolver over already-materialized Sessions.
///
/// Activation is atomic compose+register in [`LiveAgentRegistry`]. Persistence
/// load is a residual cross-lane gap, not a behavior this resolver approximates.
pub struct LiveAgentResolver {
    registry: LiveAgentRegistryFacade,
    sessions: Arc<dyn MaterializedSessionProvider>,
    options: AgentOptions,
}

impl LiveAgentResolver {
    pub fn new(
        registry: LiveAgentRegistryFacade,
        sessions: Arc<dyn MaterializedSessionProvider>,
        options: AgentOptions,
    ) -> Self {
        Self {
            registry,
            sessions,
            options,
        }
    }

    fn not_found(session_id: &SessionId) -> HostUploadError {
        RemoteError::new(
            "session/not-found",
            format!("session \"{session_id}\" not found"),
            detail_object(json!({ "sessionId": session_id.as_str() })),
        )
        .into()
    }
}

#[async_trait]
impl AgentResolver for LiveAgentResolver {
    async fn resolve(
        &self,
        session_id: SessionId,
    ) -> Result<Arc<dyn AgentFacade>, HostUploadError> {
        if let Some(live) = self.registry.get(&session_id) {
            return Ok(live);
        }
        let core_id = CoreSessionId::from(session_id.as_str());
        let Some(session) = self.sessions.materialized_session(&core_id) else {
            return Err(Self::not_found(&session_id));
        };
        match self.registry.activate(session, self.options.clone()) {
            Ok(agent) => Ok(agent),
            Err(AgentError::AlreadyRegistered(_)) => {
                // A concurrent activation won after this resolver's first live check.
                // Return that exact published object rather than fabricating a second receiver.
                self.registry.get(&session_id).ok_or_else(|| {
                    HostUploadError::exception(format!(
                        "agent \"{core_id}\" registration disappeared during file-upload activation"
                    ))
                })
            }
            Err(error) => Err(HostUploadError::exception(format!(
                "failed to activate session \"{core_id}\" for file upload: {error}"
            ))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::events::SESSION_FORMAT_VERSION;
    use dsh_core::session_header::SessionHeader;
    use dsh_core_session::units::u023a::SessionEventInput;
    use serde_json::json;

    fn header(id: &str) -> SessionHeader {
        SessionHeader {
            version: SESSION_FORMAT_VERSION,
            id: CoreSessionId::from(id),
            created_at: 1,
            is_seeded: false,
            cwd: Some("/tmp".into()),
            parent_session: None,
            origin: None,
            delegation_depth: None,
            agent_preset: None,
        }
    }

    fn session(id: &str) -> LiveSession {
        LiveSession::new(header(id), vec![]).unwrap()
    }

    fn resolver_harness() -> (
        LiveAgentRegistryFacade,
        Arc<MaterializedSessionMap>,
        LiveAgentResolver,
    ) {
        let registry = LiveAgentRegistryFacade::default();
        let sessions = Arc::new(MaterializedSessionMap::new());
        let resolver =
            LiveAgentResolver::new(registry.clone(), sessions.clone(), AgentOptions::default());
        (registry, sessions, resolver)
    }

    #[test]
    fn registry_adapter_preserves_agent_facade_object_identity() {
        let registry = LiveAgentRegistryFacade::default();
        let activated = registry
            .activate(session("identity"), AgentOptions::default())
            .unwrap();
        let first = AgentRegistryFacade::get(&registry, &SessionId::from("identity")).unwrap();
        let second = AgentRegistryFacade::get(&registry, &SessionId::from("identity")).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        let activated: Arc<dyn AgentFacade> = activated;
        assert!(Arc::ptr_eq(&first, &activated));
    }

    #[test]
    fn session_key_is_exact_session_object_identity_not_durable_id() {
        let registry = LiveAgentRegistryFacade::default();
        let first_session = session("same-id");
        let second_session = session("same-id");
        let first_agent = Agent::compose(first_session.clone(), AgentOptions::default()).unwrap();
        let second_agent = Agent::compose(second_session, AgentOptions::default()).unwrap();
        let first = registry.facade_for(first_agent);
        let second = registry.facade_for(second_agent);
        assert_eq!(first.session_key(), {
            let clone_key_facade = registry.facade_for(first.agent().clone());
            clone_key_facade.session_key()
        });
        assert_ne!(first.session_key(), second.session_key());
        assert_eq!(first_session.object_id(), first_session.clone().object_id());
    }

    #[tokio::test]
    async fn resolver_activates_materialized_cold_session_once() {
        let (registry, sessions, resolver) = resolver_harness();
        let session = session("cold");
        let warm = Agent::compose(session.clone(), AgentOptions::default()).unwrap();
        warm.inject_user_message("pending", "user").unwrap();
        drop(warm);
        sessions.insert(session);

        let first = resolver.resolve(SessionId::from("cold")).await.unwrap();
        let second = resolver.resolve(SessionId::from("cold")).await.unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        let live = registry
            .live_registry()
            .get(&CoreSessionId::from("cold"))
            .unwrap();
        assert_eq!(live.inbox_state().next_step.len(), 1);
    }

    #[tokio::test]
    async fn resolver_reports_missing_materialized_session_as_not_found() {
        let (_registry, _sessions, resolver) = resolver_harness();
        let error = match resolver.resolve(SessionId::from("missing")).await {
            Err(error) => error,
            Ok(_) => panic!("missing session unexpectedly resolved"),
        };
        let remote = error.remote_error().unwrap();
        assert_eq!(remote.code, "session/not-found");
        assert!(remote.message.contains("session \"missing\" not found"));
    }

    #[tokio::test]
    async fn invalid_inbox_history_fails_activation_without_registering() {
        let (registry, sessions, resolver) = resolver_harness();
        let session = session("invalid-inbox");
        session
            .append(SessionEventInput {
                kind: "agent/inbox/spliced".into(),
                data: json!({ "target": "next-turn", "start": 2, "inserted": [] }),
                surface_op: None,
                source_event_seqs: None,
                ignorable: None,
                time: None,
            })
            .unwrap();
        sessions.insert(session);

        let error = match resolver.resolve(SessionId::from("invalid-inbox")).await {
            Err(error) => error,
            Ok(_) => panic!("invalid inbox history unexpectedly resolved"),
        };
        assert!(error.remote_error().is_none());
        assert!(error.to_string().contains("invalid persisted inbox splice"));
        assert!(AgentRegistryFacade::get(&registry, &SessionId::from("invalid-inbox")).is_none());
    }

    #[test]
    fn facade_exposes_subagent_origin() {
        let mut subagent_header = header("child");
        subagent_header.origin = Some(dsh_core::session_header::SessionOrigin::Subagent);
        let session = LiveSession::new(subagent_header, vec![]).unwrap();
        let registry = LiveAgentRegistryFacade::default();
        let facade = registry.activate(session, AgentOptions::default()).unwrap();
        assert!(facade.is_subagent());
    }

    struct AcceptingAttachments;

    #[async_trait]
    impl crate::units::u167a::host::AttachmentFacade for AcceptingAttachments {
        fn image_limits(&self) -> crate::units::u167a::types::ImageAttachmentLimits {
            crate::units::u167a::types::ImageAttachmentLimits {
                max_image_bytes: 1,
                max_images_per_message: 1,
                max_message_image_bytes: 1,
                max_image_pixels: 1,
                max_image_dimension: 1,
                media_types: vec![],
            }
        }

        async fn admit_encoded_file(
            &self,
            _data: String,
            name: Option<String>,
        ) -> Result<
            crate::units::u167a::types::FileAttachmentRef,
            crate::units::u167a::error::StoreFailure,
        > {
            Ok(crate::units::u167a::types::FileAttachmentRef {
                attachment_id: crate::units::u167a::types::AttachmentId::new("sha256:test"),
                name: name.unwrap_or_else(|| "file".into()),
                bytes: 1,
            })
        }

        async fn save_file_stream(
            &self,
            _request: crate::units::u167a::host::SaveFileStreamAttachment,
        ) -> Result<
            crate::units::u167a::types::FileAttachmentRef,
            crate::units::u167a::error::StoreFailure,
        > {
            unreachable!("encoded upload does not use stream storage")
        }

        async fn save_images(
            &self,
            _inputs: Vec<crate::units::u167a::types::SaveImageAttachment>,
        ) -> Result<
            Vec<crate::units::u167a::types::ImageAttachmentRef>,
            crate::units::u167a::error::StoreFailure,
        > {
            unreachable!("encoded upload does not use image storage")
        }
    }

    #[tokio::test]
    async fn file_upload_stage_accepts_canonical_facade_and_rejects_foreign_wrapper() {
        let registry = LiveAgentRegistryFacade::default();
        let canonical = registry
            .activate(session("staged"), AgentOptions::default())
            .unwrap();
        let uploads = crate::units::u167a::host::FileUploads::new(
            Arc::new(AcceptingAttachments),
            Arc::new(registry.clone()),
        );
        let canonical_dyn: Arc<dyn AgentFacade> = canonical.clone();
        let uploaded = uploads
            .upload(
                canonical_dyn.clone(),
                crate::units::u167a::types::EncodedFileUploadRequest {
                    data: "YQ==".into(),
                    name: Some("a.txt".into()),
                },
                None,
            )
            .await
            .unwrap();
        assert!(
            uploads
                .resolve(&canonical_dyn, &uploaded.receipt_id)
                .is_some()
        );

        let foreign_cache = LiveAgentRegistryFacade::new(registry.live_registry());
        let foreign: Arc<dyn AgentFacade> = foreign_cache.facade_for(canonical.agent());
        let error = uploads
            .upload(
                foreign,
                crate::units::u167a::types::EncodedFileUploadRequest {
                    data: "YQ==".into(),
                    name: None,
                },
                None,
            )
            .await;
        let error = match error {
            Err(error) => error,
            Ok(_) => panic!("foreign facade wrapper unexpectedly staged"),
        };
        let remote = error.remote_error().unwrap();
        assert_eq!(remote.code, "session/not-found");
        assert!(
            remote
                .message
                .contains("was disposed before its file upload completed")
        );
    }
}
