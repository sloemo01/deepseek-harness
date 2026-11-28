//! Workspace-backed Session creation transaction over the live Agent runtime.
//!
//! Native port of `packages/experimental/webhook/src/session.ts`
//! (`createWebhookSession`): create, attach, title, configure, and prompt one
//! ordinary root Session with detach/dispose rollback. The live Agent object
//! (`dsh-core-agent`) is the create/resume primitive; the cross-lane product
//! services (workspace registry, permission presets, agent presets, session
//! titles, default model) stay behind narrow documented facades.
//!
//! Contract decisions and the residual transaction gap, exactly:
//!
//! * **Publication atomicity.** The oracle's `ctx.agents.create` runs a setup
//!   callback against an unpublished agent and publishes only when setup
//!   commits. The native primitive is [`LiveAgentRegistry::activate`], whose
//!   compose-then-register is atomic: the agent object exists in the registry
//!   fully formed or not at all. Everything the oracle's `setup` callback did
//!   that has a native equivalent — recording `cwd` and `agentPreset` in the
//!   session header meta — is fixed at header construction, before activation.
//! * **Residual gap: preset mounting.** The oracle's setup mounts the agent
//!   preset's plugin scoped-world into the unpublished agent's context. Rust
//!   has no plugin scoped-worlds, so the mount step has no native equivalent:
//!   the preset is validated through [`WebhookAgentPresets::resolve`] in the
//!   oracle's exact order and recorded in the header, but no per-preset
//!   service wiring runs inside the transaction. The same applies to
//!   `acquireScope`, whose disposal scope has no native counterpart.
//! * **Residual gap: mid-transaction abortion.** The oracle threads one
//!   `AbortSignal` through publication and checks it between every phase.
//!   This crate's fire-and-forget runtime already gates cancellation between
//!   rule phases and before factory entry; the transaction itself runs to a
//!   commit-or-rollback conclusion once started, so a delivery disposed
//!   mid-transaction rolls back rather than half-publishing — the same
//!   observable guarantee, without mid-phase abort points.
//! * **Rollback ordering is the oracle's.** Any failure after activation
//!   detaches the workspace session first (when attached), then disposes the
//!   agent through the registry; rollback failures are logged and never
//!   replace the operation's original failure.
//! * **Prompt admission ends webhook ownership.** A successful
//!   `agent.followup` is the commit point: the agent remains live in the
//!   registry and follows normal Session behavior exactly as the oracle's
//!   lifecycle-owned agent does.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use dsh_core::ids::SessionId;
use dsh_core::session_header::SessionHeader;
use dsh_core_agent::live::{Agent, LiveAgentRegistry, UserMessage};
use dsh_core_agent::units::u031b::AgentOptions;
use dsh_core_session::units::u023a::LiveSession;
use dsh_prelude::serde_json::json;
use dsh_prelude::uuid::Uuid;

use super::{
    ValidatedSessionRequest, VerifiedWebhookDelivery, WebhookLogger, WebhookRuleId,
    WebhookSessionFactory, message_source, session_id_for,
};

/// One created Web Workspace as the workspace registry hands it to the transaction.
#[dsh_prelude::async_trait]
pub trait WebhookWorkspace: Send + Sync {
    /// Canonical workspace path recorded as the session's `cwd`.
    fn path(&self) -> String;
    /// `workspace.attachSession(sessionId)`.
    async fn attach_session(&self, session_id: &SessionId) -> Result<(), String>;
    /// `workspace.detachSession(sessionId)` — also the rollback operation.
    async fn detach_session(&self, session_id: &SessionId) -> Result<(), String>;
}

/// `ctx.workspaceRegistry` — creation of the Web Workspace the session runs in.
#[dsh_prelude::async_trait]
pub trait WebhookWorkspaceRegistry: Send + Sync {
    /// Resolve or create one workspace for an existing local directory.
    async fn create(&self, path: &str) -> Result<Arc<dyn WebhookWorkspace>, String>;
}

/// `ctx.permissionPresets` — validate the preset before anything exists, apply
/// it after attachment, exactly the oracle's ordering.
pub trait WebhookPermissionPresets: Send + Sync {
    /// `resolve(name)` — loud failure for an unknown preset; checked first.
    fn resolve(&self, name: &str) -> Result<(), String>;
    /// `set(session, name)` — apply the preset to the live session.
    fn set(&self, session: &LiveSession, name: &str) -> Result<(), String>;
}

/// `ctx.agentPresets.resolve` — validate the preset and return its canonical id.
///
/// The oracle's `mount`/`acquireScope` steps have no native equivalent (see the
/// module documentation); validation and header recording are preserved.
#[dsh_prelude::async_trait]
pub trait WebhookAgentPresets: Send + Sync {
    /// Resolve a preset name to its canonical id or fail loudly.
    async fn resolve(&self, name: &str) -> Result<String, String>;
}

/// `ctx.sessionTitle` — rename the live session.
pub trait WebhookSessionTitles: Send + Sync {
    /// `rename(session, title)`.
    fn rename(&self, session: &LiveSession, title: &str);
}

/// `ctx.agentDefaultModel.currentSelection()` — the complete current default
/// route used when a rule omits an explicit model.
pub trait WebhookDefaultModel: Send + Sync {
    /// Detached current default selection; `None` means no default is
    /// configured and the agent composes with no route fallback.
    fn current_selection(&self) -> Option<AgentOptions>;
}

/// The live-agent implementation of the webhook session factory seam.
///
/// Activation through [`LiveAgentRegistry::activate`] is the transaction's
/// create-and-publish step: compose validates the fresh session and options
/// before the object exists, and registration is atomic, so a failure anywhere
/// in composition publishes nothing.
pub struct LiveWebhookSessionFactory {
    registry: LiveAgentRegistry,
    workspaces: Arc<dyn WebhookWorkspaceRegistry>,
    permission_presets: Arc<dyn WebhookPermissionPresets>,
    agent_presets: Arc<dyn WebhookAgentPresets>,
    titles: Arc<dyn WebhookSessionTitles>,
    default_model: Arc<dyn WebhookDefaultModel>,
    logger: Arc<dyn WebhookLogger>,
}

impl LiveWebhookSessionFactory {
    /// Wire the factory against the live registry and the cross-lane services.
    pub fn new(
        registry: LiveAgentRegistry,
        workspaces: Arc<dyn WebhookWorkspaceRegistry>,
        permission_presets: Arc<dyn WebhookPermissionPresets>,
        agent_presets: Arc<dyn WebhookAgentPresets>,
        titles: Arc<dyn WebhookSessionTitles>,
        default_model: Arc<dyn WebhookDefaultModel>,
        logger: Arc<dyn WebhookLogger>,
    ) -> Self {
        Self {
            registry,
            workspaces,
            permission_presets,
            agent_presets,
            titles,
            default_model,
            logger,
        }
    }

    /// The registry this factory publishes into, for integration inspection.
    pub fn registry(&self) -> &LiveAgentRegistry {
        &self.registry
    }
}

fn now_epoch_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

impl LiveWebhookSessionFactory {
    async fn rollback_detach(&self, workspace: &Arc<dyn WebhookWorkspace>, session_id: &SessionId) {
        if let Err(error) = workspace.detach_session(session_id).await {
            self.logger.warn(&format!(
                "webhook: Workspace detach for Session \"{session_id}\" rollback failed: {error}"
            ));
        }
    }
}

#[dsh_prelude::async_trait]
impl WebhookSessionFactory for LiveWebhookSessionFactory {
    async fn create_session(
        &self,
        delivery: &VerifiedWebhookDelivery,
        rule_id: &WebhookRuleId,
        request: ValidatedSessionRequest,
    ) -> Result<(), String> {
        // Oracle ordering: permission preset resolution is the first fallible
        // step and fails before anything exists.
        self.permission_presets
            .resolve(&request.permission_preset)?;
        let preset_id = self.agent_presets.resolve(&request.agent_preset).await?;

        let workspace = self.workspaces.create(&request.workspace_path).await?;

        let session_id = SessionId::from(session_id_for(&Uuid::new_v4().to_string()));
        let mut header = SessionHeader::new(session_id.clone(), now_epoch_millis());
        header.cwd = Some(workspace.path());
        header.agent_preset = Some(preset_id);
        let session = LiveSession::new(header, vec![])
            .map_err(|error| format!("webhook session composition failed: {error}"))?;

        let options = match &request.model {
            Some(model) => AgentOptions {
                provider: Some(model.provider.clone()),
                model: Some(model.model.clone()),
                reasoning_effort: None,
                max_tokens: model.max_tokens.map(|tokens| tokens as u64),
            },
            None => self.default_model.current_selection().unwrap_or_default(),
        };

        // Atomic compose-and-publish: a validation failure here has published
        // nothing, so no rollback applies.
        let agent = self
            .registry
            .activate(session, options)
            .map_err(|error| format!("webhook agent activation failed: {error}"))?;

        let mut attached = false;
        let result: Result<(), String> = async {
            workspace.attach_session(&session_id).await?;
            attached = true;
            self.permission_presets
                .set(&agent.session(), &request.permission_preset)?;
            self.titles.rename(&agent.session(), &request.title);
            let message = UserMessage::from_value(json!({
                "id": Uuid::new_v4().to_string(),
                "role": "user",
                "content": [{ "type": "text", "text": request.prompt.clone() }],
                "source": message_source(delivery, rule_id),
            }))
            .map_err(|error| format!("webhook prompt message failed validation: {error}"))?;
            // Prompt admission is the commit point; beyond it webhook ownership ends.
            agent
                .followup(message)
                .map_err(|error| format!("webhook prompt admission failed: {error}"))?;
            Ok(())
        }
        .await;

        if let Err(error) = result {
            if attached {
                self.rollback_detach(&workspace, &session_id).await;
            }
            // Agent disposal is infallible in the native runtime; an absent
            // registration means the rollback target never published.
            if self.registry.dispose(&session_id).is_none() {
                self.logger.warn(&format!(
                    "webhook: Agent disposal for Session \"{session_id}\" rollback failed: agent is not registered"
                ));
            }
            return Err(error);
        }
        Ok(())
    }
}

/// Build a factory-tested agent registry pair for integration consumers.
pub fn compose_factory_registry() -> LiveAgentRegistry {
    LiveAgentRegistry::new()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    use crate::units::u070a::{WebhookDeliveryId, WebhookSourceId};

    fn delivery() -> VerifiedWebhookDelivery {
        VerifiedWebhookDelivery {
            kind: "github".into(),
            source: WebhookSourceId::new("primary-github"),
            delivery_id: WebhookDeliveryId::new("del-1"),
            event: json!({"action": "opened"}),
            received_at: 1_700_000_000_000,
        }
    }

    fn request() -> ValidatedSessionRequest {
        ValidatedSessionRequest {
            workspace_path: "/tmp/ws".into(),
            title: "T".into(),
            prompt: "P".into(),
            agent_preset: "default".into(),
            permission_preset: "default".into(),
            model: None,
        }
    }

    struct MemoryWorkspace {
        path: String,
        attached: Mutex<Vec<SessionId>>,
        detach_calls: Mutex<Vec<SessionId>>,
        fail_attach: bool,
    }

    #[dsh_prelude::async_trait]
    impl WebhookWorkspace for MemoryWorkspace {
        fn path(&self) -> String {
            self.path.clone()
        }
        async fn attach_session(&self, session_id: &SessionId) -> Result<(), String> {
            if self.fail_attach {
                return Err("attach refused".into());
            }
            self.attached.lock().expect("lock").push(session_id.clone());
            Ok(())
        }
        async fn detach_session(&self, session_id: &SessionId) -> Result<(), String> {
            self.detach_calls
                .lock()
                .expect("lock")
                .push(session_id.clone());
            self.attached
                .lock()
                .expect("lock")
                .retain(|id| id != session_id);
            Ok(())
        }
    }

    struct MemoryWorkspaces {
        workspace: Arc<MemoryWorkspace>,
    }

    #[dsh_prelude::async_trait]
    impl WebhookWorkspaceRegistry for MemoryWorkspaces {
        async fn create(&self, _path: &str) -> Result<Arc<dyn WebhookWorkspace>, String> {
            Ok(self.workspace.clone())
        }
    }

    struct StrictPermissionPresets {
        fail_set: bool,
    }

    impl WebhookPermissionPresets for StrictPermissionPresets {
        fn resolve(&self, name: &str) -> Result<(), String> {
            if name == "default" {
                Ok(())
            } else {
                Err(format!("unknown permission preset {name}"))
            }
        }
        fn set(&self, _session: &LiveSession, _name: &str) -> Result<(), String> {
            if self.fail_set {
                Err("set failed".into())
            } else {
                Ok(())
            }
        }
    }

    struct StrictAgentPresets;

    #[dsh_prelude::async_trait]
    impl WebhookAgentPresets for StrictAgentPresets {
        async fn resolve(&self, name: &str) -> Result<String, String> {
            if name == "default" {
                Ok("default".into())
            } else {
                Err(format!("unknown agent preset {name}"))
            }
        }
    }

    struct RecordingTitles {
        renamed: Mutex<Vec<String>>,
    }

    impl WebhookSessionTitles for RecordingTitles {
        fn rename(&self, _session: &LiveSession, title: &str) {
            self.renamed.lock().expect("lock").push(title.to_string());
        }
    }

    struct FixedDefaultModel;

    impl WebhookDefaultModel for FixedDefaultModel {
        fn current_selection(&self) -> Option<AgentOptions> {
            Some(AgentOptions {
                provider: Some("deepseek".into()),
                model: Some("deepseek-chat".into()),
                reasoning_effort: None,
                max_tokens: None,
            })
        }
    }

    struct MemoryLogger {
        warnings: Mutex<Vec<String>>,
    }

    impl WebhookLogger for MemoryLogger {
        fn debug(&self, _message: &str) {}
        fn warn(&self, message: &str) {
            self.warnings
                .lock()
                .expect("lock")
                .push(message.to_string());
        }
    }

    struct Harness {
        factory: LiveWebhookSessionFactory,
        workspace: Arc<MemoryWorkspace>,
        titles: Arc<RecordingTitles>,
        logger: Arc<MemoryLogger>,
    }

    fn harness(fail_attach: bool, fail_set: bool) -> Harness {
        let workspace = Arc::new(MemoryWorkspace {
            path: "/tmp/ws".into(),
            attached: Mutex::new(vec![]),
            detach_calls: Mutex::new(vec![]),
            fail_attach,
        });
        let titles = Arc::new(RecordingTitles {
            renamed: Mutex::new(vec![]),
        });
        let logger = Arc::new(MemoryLogger {
            warnings: Mutex::new(vec![]),
        });
        let factory = LiveWebhookSessionFactory::new(
            LiveAgentRegistry::new(),
            Arc::new(MemoryWorkspaces {
                workspace: workspace.clone(),
            }),
            Arc::new(StrictPermissionPresets { fail_set }),
            Arc::new(StrictAgentPresets),
            titles.clone(),
            Arc::new(FixedDefaultModel),
            logger.clone(),
        );
        Harness {
            factory,
            workspace,
            titles,
            logger,
        }
    }

    #[dsh_prelude::tokio::test]
    async fn happy_path_creates_attaches_titles_and_prompts() {
        let harness = harness(false, false);
        harness
            .factory
            .create_session(&delivery(), &WebhookRuleId::new("r1"), request())
            .await
            .expect("happy path");
        let agents = harness.factory.registry().list();
        assert_eq!(agents.len(), 1);
        let agent = &agents[0];
        assert!(agent.id().to_string().starts_with("webhook-"));
        assert_eq!(agent.header().cwd.as_deref(), Some("/tmp/ws"));
        assert_eq!(agent.header().agent_preset.as_deref(), Some("default"));
        assert_eq!(agent.options().provider.as_deref(), Some("deepseek"));
        // Prompt admission is durable in the inbox.
        let inbox = agent.inbox_state();
        assert_eq!(inbox.next_turn.len(), 1);
        let source = &inbox.next_turn[0].as_value()["source"];
        assert_eq!(source["kind"], "webhook");
        assert_eq!(source["provider"], "github");
        assert_eq!(source["ruleId"], "r1");
        assert_eq!(source["form"], "notice");
        assert_eq!(harness.titles.renamed.lock().expect("lock").len(), 1);
        assert_eq!(harness.workspace.attached.lock().expect("lock").len(), 1);
    }

    #[dsh_prelude::tokio::test]
    async fn attach_failure_rolls_back_agent_without_detach() {
        let harness = harness(true, false);
        let error = harness
            .factory
            .create_session(&delivery(), &WebhookRuleId::new("r1"), request())
            .await
            .expect_err("attach refused");
        assert!(error.contains("attach refused"));
        // Rollback disposed the agent and never detached what never attached.
        assert!(harness.factory.registry().list().is_empty());
        assert!(
            harness
                .workspace
                .detach_calls
                .lock()
                .expect("lock")
                .is_empty()
        );
    }

    #[dsh_prelude::tokio::test]
    async fn configure_failure_detaches_then_disposes() {
        let harness = harness(false, true);
        let error = harness
            .factory
            .create_session(&delivery(), &WebhookRuleId::new("r1"), request())
            .await
            .expect_err("set failed");
        assert!(error.contains("set failed"));
        assert!(harness.factory.registry().list().is_empty());
        // Attachment happened, so rollback detached exactly that session.
        assert_eq!(
            harness.workspace.detach_calls.lock().expect("lock").len(),
            1
        );
        // The title step never ran: the failure preceded it in oracle order.
        assert!(harness.titles.renamed.lock().expect("lock").is_empty());
    }

    #[dsh_prelude::tokio::test]
    async fn unknown_presets_fail_before_anything_exists() {
        let harness = harness(false, false);
        let mut bad = request();
        bad.permission_preset = "nope".into();
        let error = harness
            .factory
            .create_session(&delivery(), &WebhookRuleId::new("r1"), bad)
            .await
            .expect_err("unknown permission preset");
        assert!(error.contains("unknown permission preset"));
        let mut bad = request();
        bad.agent_preset = "nope".into();
        assert!(
            harness
                .factory
                .create_session(&delivery(), &WebhookRuleId::new("r1"), bad)
                .await
                .is_err()
        );
        assert!(harness.factory.registry().list().is_empty());
        assert!(harness.workspace.attached.lock().expect("lock").is_empty());
    }

    #[dsh_prelude::tokio::test]
    async fn explicit_model_overrides_the_default_route() {
        let harness = harness(false, false);
        let mut explicit = request();
        explicit.model = Some(crate::units::u070a::WebhookModelSelection {
            provider: "other".into(),
            model: "m-x".into(),
            max_tokens: Some(4096),
        });
        harness
            .factory
            .create_session(&delivery(), &WebhookRuleId::new("r1"), explicit)
            .await
            .expect("explicit model");
        let agents = harness.factory.registry().list();
        assert_eq!(agents[0].options().provider.as_deref(), Some("other"));
        assert_eq!(agents[0].options().max_tokens, Some(4096));
    }
}
