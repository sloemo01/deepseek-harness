//! Adapter from the live Agent runtime (`dsh-core-agent`) to the fork-enforcement
//! [`AgentLookup`] facade.
//!
//! Oracle contract (`host/fork-enforcement.ts`): the registry publishes a live child as
//! `LiveAgent extends Agent { ctx, session }` — the agent loop's own handle carrying the exact
//! scoped context it registered into and the session whose workspace it was granted.
//! `installHostForkEnforcement` reads `agents.get(childSessionId)` and installs into exactly
//! that pair, so a lookup must never invent a context the agent was not composed with.
//!
//! Contract decisions for the native port:
//!
//! * **Object identity is preserved.** [`LiveAgentRegistry`] returns the same `Arc<Agent>` for
//!   every lookup of one live agent, so consumers that need the oracle's `===` use
//!   `Arc::ptr_eq` on the result of [`LiveRegistryAgentLookup::live_agent`]. The [`LiveAgent`]
//!   projection this adapter hands the installer is rebuilt per call exactly like the oracle
//!   reading fields off one live object; identity lives in the `Arc<Agent>`, not the projection.
//! * **The enforcement context is pair-constructed, not looked up.** Rust has no Cordis scoped
//!   contexts, so nothing on the `Agent` object itself answers `waterfall` or `tools/pre-execute`.
//!   The host integration supplies an [`EnforcementContextFactory`] that is invoked with the very
//!   `Arc<Agent>` the registry holds, which makes the oracle's pairing requirement structural:
//!   a context can only be produced for the agent it is constructed from. A factory that cannot
//!   pair a context with this agent returns `None` and the lookup misses, matching the oracle's
//!   absent-child refusal path (no installation, child stays refused).
//! * **`session.header.cwd` passes through unset.** The oracle installer treats an absent `cwd`
//!   as a no-installation outcome; this adapter never fabricates one.

use std::sync::Arc;

use dsh_core::ids::SessionId;
use dsh_core_agent::live::{Agent, LiveAgentRegistry};

use super::fork_enforcement::{AgentLookup, EnforcementContext, LiveAgent, SessionInfo};

/// Host integration seam pairing one live agent with its exact enforcement context.
///
/// Invoked with the identical `Arc<Agent>` allocation the registry holds. Implementations are
/// expected to return the same `Arc<dyn EnforcementContext>` for repeated queries of one agent
/// while its installation is live; returning `None` is the fail-closed miss.
pub type EnforcementContextFactory =
    Arc<dyn Fn(&Arc<Agent>) -> Option<Arc<dyn EnforcementContext>> + Send + Sync>;

/// [`AgentLookup`] backed by the process's live agent registry.
///
/// Every `get` re-resolves through the registry, so a disposed child stops being found exactly
/// when the registry unpublishes it — the oracle's behavior when the agent's scope is disposed
/// and the registry no longer hands out its handle.
pub struct LiveRegistryAgentLookup {
    registry: LiveAgentRegistry,
    context_factory: EnforcementContextFactory,
}

impl LiveRegistryAgentLookup {
    /// Build the adapter over one registry. Clone the registry handle freely: clones share the
    /// same object-identity-preserving store.
    pub fn new(registry: LiveAgentRegistry, context_factory: EnforcementContextFactory) -> Self {
        Self {
            registry,
            context_factory,
        }
    }

    /// The identity-bearing live agent itself, for consumers that compare with `Arc::ptr_eq`
    /// or drive the agent directly. This is the same `Arc` every lookup of one live agent returns.
    pub fn live_agent(&self, id: &str) -> Option<Arc<Agent>> {
        self.registry.get(&SessionId::from(id))
    }
}

impl AgentLookup for LiveRegistryAgentLookup {
    fn get(&self, id: &str) -> Option<LiveAgent> {
        let agent = self.live_agent(id)?;
        // Pair construction: the factory sees the exact registered object, so a context it
        // returns can only belong to this agent.
        let context = (self.context_factory)(&agent)?;
        let header = agent.header();
        Some(LiveAgent {
            context,
            session: SessionInfo {
                id: header.id.to_string(),
                cwd: header.cwd,
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_core::session_header::SessionHeader;
    use dsh_core_agent::live::Agent;
    use dsh_core_agent::units::u031b::AgentOptions;
    use dsh_core_session::units::u023a::LiveSession;

    use crate::units::u065b::fork_enforcement::{FsTarget, ToolExecution, ToolRegistry};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct StubContext {
        scope: Option<String>,
    }

    #[async_trait::async_trait]
    impl EnforcementContext for StubContext {
        fn tools(&self) -> Arc<dyn ToolRegistry> {
            unimplemented!("tests never reach the tool registry")
        }
        fn scope_key(&self) -> Option<String> {
            self.scope.clone()
        }
        async fn waterfall(
            &self,
            _event: &str,
            _target: &FsTarget,
            _execution: &ToolExecution,
        ) -> Option<serde_json::Value> {
            None
        }
        fn emit_fs_observed(
            &self,
            _target: &FsTarget,
            _version: serde_json::Value,
            _execution: &ToolExecution,
        ) {
        }
        fn on_tools_pre_execute(
            &self,
            _listener: crate::units::u065b::fork_enforcement::ToolExecutionListener,
        ) -> Option<crate::units::u065b::fork_enforcement::RegistrationDisposer> {
            None
        }
        fn on_tools_result(
            &self,
            _listener: crate::units::u065b::fork_enforcement::ToolResultListener,
        ) -> Option<crate::units::u065b::fork_enforcement::RegistrationDisposer> {
            None
        }
    }

    fn compose_agent(registry: &LiveAgentRegistry, id: &str, cwd: Option<&str>) -> Arc<Agent> {
        let mut header = SessionHeader::new(SessionId::from(id), 1);
        header.cwd = cwd.map(str::to_owned);
        let session = LiveSession::new(header, vec![]).expect("fresh session");
        registry
            .activate(session, AgentOptions::default())
            .expect("activation")
    }

    #[test]
    fn lookup_pairs_the_registered_agent_with_its_context() {
        let registry = LiveAgentRegistry::new();
        let agent = compose_agent(&registry, "child-1", Some("/workspace"));
        let seen = Arc::new(AtomicUsize::new(0));
        let seen_factory = seen.clone();
        let agent_in_factory = agent.clone();
        let lookup = LiveRegistryAgentLookup::new(
            registry.clone(),
            Arc::new(move |queried: &Arc<Agent>| {
                // The factory is handed the very object the registry holds.
                assert!(Arc::ptr_eq(queried, &agent_in_factory));
                seen_factory.fetch_add(1, Ordering::SeqCst);
                Some(Arc::new(StubContext {
                    scope: Some("scope-1".into()),
                }))
            }),
        );
        let live = lookup.get("child-1").expect("registered child is found");
        assert_eq!(live.session.id, "child-1");
        assert_eq!(live.session.cwd.as_deref(), Some("/workspace"));
        assert_eq!(live.context.scope_key().as_deref(), Some("scope-1"));
        assert!(Arc::ptr_eq(&lookup.live_agent("child-1").unwrap(), &agent));
    }

    #[test]
    fn lookup_misses_unknown_and_unpairable_agents() {
        let registry = LiveAgentRegistry::new();
        compose_agent(&registry, "child-2", None);
        let lookup = LiveRegistryAgentLookup::new(registry, Arc::new(|_| None));
        assert!(lookup.get("missing").is_none());
        // A factory that cannot pair this agent is the oracle's absent-child miss, never a
        // fabricated context.
        assert!(lookup.get("child-2").is_none());
    }

    #[test]
    fn disposed_agents_stop_being_found() {
        let registry = LiveAgentRegistry::new();
        compose_agent(&registry, "child-3", Some("/ws"));
        let lookup = LiveRegistryAgentLookup::new(
            registry.clone(),
            Arc::new(|_| {
                Some(Arc::new(StubContext {
                    scope: Some("s".into()),
                }))
            }),
        );
        assert!(lookup.get("child-3").is_some());
        registry.dispose(&SessionId::from("child-3"));
        assert!(lookup.get("child-3").is_none());
    }

    #[test]
    fn cwd_absence_passes_through_unset() {
        let registry = LiveAgentRegistry::new();
        compose_agent(&registry, "child-4", None);
        let lookup = LiveRegistryAgentLookup::new(
            registry,
            Arc::new(|_| {
                Some(Arc::new(StubContext {
                    scope: Some("s".into()),
                }))
            }),
        );
        let live = lookup
            .get("child-4")
            .expect("child without cwd is still found");
        // The installer, not this adapter, refuses the installation for a missing cwd.
        assert_eq!(live.session.cwd, None);
    }
}
