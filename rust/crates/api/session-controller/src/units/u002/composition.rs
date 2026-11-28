//! Native composition root for the production Session command path.
//!
//! This module wires the pieces this crate already owns into one assembled
//! object graph: the identity-preserving [`LiveAgentHost`] (with the
//! production turn composer installed on every facade), the claiming
//! [`ApiSessionAgentController`], the business [`SessionCommandController`],
//! and the [`CommandPortAdapter`] exposing that controller through the
//! client-facing `u003` host port surface. The desktop Host and the web
//! backend composition both instantiate this root; neither needs to know how
//! the command plane is assembled.
//!
//! The `u002` command plane and the `u003` client/host plane currently carry
//! two structurally identical wire vocabularies ported from the same oracle
//! `types.ts`. Until the planes are unified, the adapter converts at exactly
//! one boundary by round-tripping through the shared JSON wire shape. Both
//! sides are field-for-field ports of the same contract, so the conversion is
//! lossless; payloads stay bounded by the request sizes the wire already
//! admits and nothing is retained after the call.

use std::sync::Arc;

use dsh_fs_fs::FileSystem;
use dsh_prelude::async_trait;
use dsh_prelude::serde::Serialize;
use dsh_prelude::serde::de::DeserializeOwned;
use dsh_prelude::serde_json::{Value, json};

use crate::units::u002::agent::{AgentPresetRegistryFacade, ApiSessionAgentController};
use crate::units::u002::catalog::LlmRegistryFacade;
use crate::units::u002::commands::{
    AgentDefaultModelFacade, AttachmentFacade, CommandAgentResolver, CommandLogger,
    CommandProjectionFacade, FileUploadFacade, ForkSeedFacade, ForkSessionQueryFacade,
    LlmCommandFacade, SessionCommandController, SessionTitleFacade, WorkspaceRegistryFacade,
};
use crate::units::u002::composer::TurnCompositionServices;
use crate::units::u002::error::{RemoteError, RemoteResult};
use crate::units::u002::live::{DefaultModelProvider, LiveAgentHost, MaterializedSessionProvider};
use crate::units::u003::host::{PromptSource, PromptSourceKind, SessionCommandPort};
use crate::units::u003::wire as u3;
use crate::units::u003::wire::RemoteFailure as HostFailure;

/// Convert one `u002` command-plane failure into the structurally identical
/// `u003` host-plane failure.
fn host_failure(error: RemoteError) -> HostFailure {
    HostFailure::new(error.code, error.message, error.details)
}

fn internal_failure(message: impl std::fmt::Display) -> HostFailure {
    HostFailure::internal(format!("wire plane conversion failed: {message}"))
}

/// Round-trip one request value through the shared JSON wire shape into the
/// command plane. Both planes port the same oracle contract field-for-field,
/// so a shape mismatch is an integration defect and fails loudly.
fn convert_in<In: Serialize, Out: DeserializeOwned>(value: &In) -> Result<Out, HostFailure> {
    let json = dsh_prelude::serde_json::to_value(value).map_err(internal_failure)?;
    dsh_prelude::serde_json::from_value(json).map_err(internal_failure)
}

/// Round-trip one command-plane result back into the host plane.
fn convert_out<In: Serialize, Out: DeserializeOwned>(
    result: RemoteResult<In>,
) -> Result<Out, HostFailure> {
    let value = result.map_err(host_failure)?;
    let json = dsh_prelude::serde_json::to_value(&value).map_err(internal_failure)?;
    dsh_prelude::serde_json::from_value(json).map_err(internal_failure)
}

/// Serialize the normalized host prompt source into the durable message-source
/// shape the oracle records on accepted user messages: `kind`/`rpcId` always,
/// `clientTimeZone` and `principal` only when present. See
/// `packages/api/session-controller/src/index.ts` (`MessageSource`).
fn prompt_source_value(source: &PromptSource) -> Value {
    let mut value = json!({
        "kind": match source.kind {
            PromptSourceKind::Retry => "retry",
            PromptSourceKind::User => "user",
        },
        "rpcId": source.rpc_id,
    });
    if let Some(object) = value.as_object_mut() {
        if let Some(client_time_zone) = &source.client_time_zone {
            object.insert(
                "clientTimeZone".into(),
                Value::String(client_time_zone.clone()),
            );
        }
        if let Some(principal) = &source.principal {
            object.insert("principal".into(), Value::String(principal.clone()));
        }
    }
    value
}

/// Host-facing command port over the production command controller. One
/// adapter instance serves the generated `session` Remote namespace; all
/// behavior lives in the controller.
pub struct CommandPortAdapter {
    controller: Arc<SessionCommandController>,
}

impl CommandPortAdapter {
    pub fn new(controller: Arc<SessionCommandController>) -> Self {
        Self { controller }
    }

    /// The assembled controller behind this port.
    pub fn controller(&self) -> Arc<SessionCommandController> {
        self.controller.clone()
    }
}

#[async_trait]
impl SessionCommandPort for CommandPortAdapter {
    async fn create(
        &self,
        request: u3::SessionCreateRequest,
    ) -> Result<u3::SessionCreateValue, HostFailure> {
        convert_out(self.controller.create(convert_in(&request)?).await)
    }

    async fn select_model(
        &self,
        request: u3::SessionSelectModelRequest,
    ) -> Result<u3::SessionSelectModelValue, HostFailure> {
        convert_out(self.controller.select_model(convert_in(&request)?).await)
    }

    async fn rename(
        &self,
        request: u3::SessionRenameRequest,
    ) -> Result<u3::SessionRenameValue, HostFailure> {
        convert_out(self.controller.rename(convert_in(&request)?).await)
    }

    async fn fork(
        &self,
        request: u3::SessionForkRequest,
    ) -> Result<u3::SessionForkValue, HostFailure> {
        convert_out(self.controller.fork(convert_in(&request)?).await)
    }

    async fn prompt(
        &self,
        request: u3::SessionPromptRequest,
        source: PromptSource,
    ) -> Result<u3::SessionPromptValue, HostFailure> {
        let inner = convert_in(&request)?;
        convert_out(
            self.controller
                .prompt(inner, prompt_source_value(&source))
                .await,
        )
    }

    async fn attachment(
        &self,
        request: u3::SessionAttachmentRequest,
    ) -> Result<u3::SessionAttachmentValue, HostFailure> {
        convert_out(self.controller.attachment(convert_in(&request)?).await)
    }

    async fn update_queue(
        &self,
        request: u3::SessionUpdateQueueRequest,
    ) -> Result<u3::SessionUpdateQueueValue, HostFailure> {
        convert_out(self.controller.update_queue(convert_in(&request)?).await)
    }

    fn cancel(
        &self,
        request: u3::SessionCancelRequest,
    ) -> Result<u3::SessionCancelValue, HostFailure> {
        convert_out(self.controller.cancel(convert_in(&request)?))
    }
}

/// Command-facade resolver that routes cold activation through the claiming
/// `ApiSessionAgentController` — preserving its per-Session resume
/// serialization — and then exposes the canonical identity-cached command
/// facade for the same live object.
pub struct ClaimingCommandResolver {
    agents: Arc<ApiSessionAgentController>,
    host: LiveAgentHost,
}

#[async_trait]
impl CommandAgentResolver for ClaimingCommandResolver {
    fn live_agent(
        &self,
        session_id: &str,
    ) -> Option<Arc<dyn crate::units::u002::commands::CommandAgentFacade>> {
        CommandAgentResolver::live_agent(&self.host, session_id)
    }

    async fn resolve_agent(
        &self,
        session_id: &str,
    ) -> Result<Arc<dyn crate::units::u002::commands::CommandAgentFacade>, RemoteError> {
        self.agents.resolve_agent(session_id).await?;
        CommandAgentResolver::live_agent(&self.host, session_id)
            .ok_or_else(|| RemoteError::session_not_found(session_id))
    }
}

/// Production services the composition root cannot own because neighboring
/// migration lanes own their implementations. Every input is a real
/// integration seam; this root assembles but never simulates them.
pub struct NativeSessionServices {
    pub materialized: Arc<dyn MaterializedSessionProvider>,
    pub default_model_provider: Arc<dyn DefaultModelProvider>,
    pub fs: Option<Arc<dyn FileSystem>>,
    pub turn_composition: TurnCompositionServices,
    pub presets: Option<Arc<dyn AgentPresetRegistryFacade>>,
    pub workspaces: Arc<dyn WorkspaceRegistryFacade>,
    pub llm: Arc<dyn LlmRegistryFacade>,
    pub llm_commands: Arc<dyn LlmCommandFacade>,
    pub default_model: Arc<dyn AgentDefaultModelFacade>,
    pub logger: Arc<dyn CommandLogger>,
    pub titles: Option<Arc<dyn SessionTitleFacade>>,
    pub attachments: Arc<dyn AttachmentFacade>,
    pub file_uploads: Arc<dyn FileUploadFacade>,
    pub projections: Arc<dyn CommandProjectionFacade>,
    pub fork_query: Arc<dyn ForkSessionQueryFacade>,
    pub fork_seed: Arc<dyn ForkSeedFacade>,
    pub default_cwd: String,
}

/// The fully wired native Session command plane. `command_port` installs
/// directly into `HostSessionPorts.commands`; `host` additionally exposes the
/// live registry/store for the history, state, and listener planes.
pub struct NativeSessionComposition {
    pub host: LiveAgentHost,
    pub agents: Arc<ApiSessionAgentController>,
    pub commands: Arc<SessionCommandController>,
    pub command_port: Arc<CommandPortAdapter>,
}

impl NativeSessionComposition {
    /// Assemble the production command path end to end. Every facade the host
    /// creates carries the production turn composer, so prompts admitted
    /// through the port drive real composed turns.
    pub fn compose(services: NativeSessionServices) -> Self {
        let host = LiveAgentHost::new(
            dsh_core_agent::LiveAgentRegistry::new(),
            services.materialized,
            services.default_model_provider,
            services.fs,
        )
        .with_turn_composition(services.turn_composition);
        let agents = Arc::new(ApiSessionAgentController::new(
            Arc::new(host.clone()),
            services.presets,
        ));
        let resolver = Arc::new(ClaimingCommandResolver {
            agents: agents.clone(),
            host: host.clone(),
        });
        let commands = Arc::new(SessionCommandController::new(
            agents.clone(),
            resolver,
            services.workspaces,
            services.llm,
            services.llm_commands,
            services.default_model,
            services.logger,
            services.titles,
            services.attachments,
            services.file_uploads,
            services.projections,
            services.fork_query,
            services.fork_seed,
            services.default_cwd,
        ));
        let command_port = Arc::new(CommandPortAdapter::new(commands.clone()));
        Self {
            host,
            agents,
            commands,
            command_port,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u002::agent::{ObserveFailure, SessionObservation};
    use crate::units::u002::catalog::{LlmModelListEntry, LlmProviderInfo, LlmResolvedModel};
    use crate::units::u002::commands::{
        AttachmentFailure, CommandAgentFacade, CommandInboxSnapshot, ForkSeedFacade,
        PromptUploadBinding, StoredImage, WorkspaceFacade,
    };
    use crate::units::u002::live::{MaterializedSessionMap, StaticDefaultModel};
    use crate::units::u002::wire::{ModelSelection, SessionWireEvent, SessionWireHeader};
    use crate::units::u003::host::SessionCommandPort;
    use crate::units::u003::wire::PromptMode;
    use dsh_core_agent_loop::{
        Cancellation, Failure, FinishReason, ModelAdapter, ModelRequest, ModelRoute, ModelStream,
        PreparedModel, StreamChunk, TokenUsage,
    };
    use dsh_core_tools::units::u022a::ToolRegistry;
    use dsh_prelude::futures::{StreamExt, stream};
    use std::time::{Duration, Instant};

    fn model() -> ModelSelection {
        ModelSelection {
            provider: "fixture".into(),
            model: "fixture-model".into(),
            reasoning_effort: None,
        }
    }

    struct ScriptedModel;

    struct ScriptedPrepared {
        route: ModelRoute,
    }

    #[async_trait]
    impl ModelAdapter for ScriptedModel {
        async fn prepare(
            &self,
            route: &ModelRoute,
            _signal: &Cancellation,
        ) -> Result<Box<dyn PreparedModel>, Failure> {
            Ok(Box::new(ScriptedPrepared {
                route: route.clone(),
            }))
        }
    }

    impl PreparedModel for ScriptedPrepared {
        fn route(&self) -> &ModelRoute {
            &self.route
        }

        fn stream(
            self: Box<Self>,
            _request: ModelRequest,
            _signal: Cancellation,
        ) -> Result<ModelStream, Failure> {
            let chunks = vec![
                Ok(StreamChunk::TextDelta {
                    index: 0,
                    text: "composed reply".into(),
                }),
                Ok(StreamChunk::Usage {
                    usage: TokenUsage {
                        input_tokens: 1,
                        output_tokens: 1,
                        total_tokens: Some(2),
                        cache_read_tokens: None,
                        cache_write_tokens: None,
                        reasoning_tokens: None,
                    },
                }),
                Ok(StreamChunk::Finish {
                    reason: FinishReason::Stop,
                    replay_state: None,
                }),
            ];
            Ok(stream::iter(chunks).boxed())
        }
    }

    struct NoWorkspaces;

    impl WorkspaceRegistryFacade for NoWorkspaces {
        fn get(&self, _workspace_id: &str) -> Option<Arc<dyn WorkspaceFacade>> {
            None
        }
        fn list(&self) -> Vec<Arc<dyn WorkspaceFacade>> {
            Vec::new()
        }
        fn archived_session_ids(&self) -> Vec<String> {
            Vec::new()
        }
    }

    struct FixtureLlm;

    #[async_trait]
    impl LlmRegistryFacade for FixtureLlm {
        fn list_providers(&self) -> Vec<LlmProviderInfo> {
            Vec::new()
        }
        async fn list_models(&self, _provider: &str) -> Result<Vec<LlmModelListEntry>, String> {
            Ok(Vec::new())
        }
        async fn resolve_model_info(
            &self,
            _provider: &str,
            _model: &str,
        ) -> Result<LlmResolvedModel, String> {
            Err("fixture catalog carries no models".into())
        }
    }

    struct NoLlmCommands;

    #[async_trait]
    impl LlmCommandFacade for NoLlmCommands {
        async fn resolve_call_config(&self, _selection: &ModelSelection) -> Result<(), String> {
            Ok(())
        }
    }

    struct NoDefaultModelSave;

    #[async_trait]
    impl AgentDefaultModelFacade for NoDefaultModelSave {
        async fn save_selection(&self, _selection: ModelSelection) -> Result<(), String> {
            Ok(())
        }
    }

    struct StderrLogger;

    impl CommandLogger for StderrLogger {
        fn warn(&self, message: &str) {
            eprintln!("composition test warning: {message}");
        }
    }

    struct NoAttachments;

    #[async_trait]
    impl AttachmentFacade for NoAttachments {
        async fn admit_prompt_content(
            &self,
            content: Vec<Value>,
        ) -> Result<Vec<Value>, AttachmentFailure> {
            Ok(content)
        }
        async fn read_image(&self, _reference: Value) -> Result<StoredImage, AttachmentFailure> {
            Err(AttachmentFailure {
                code: "attachment/not-found".into(),
                message: "fixture stores no images".into(),
            })
        }
    }

    struct NoUploads;

    struct NoBinding;
    impl PromptUploadBinding for NoBinding {
        fn commit(self: Box<Self>) {}
    }

    impl FileUploadFacade for NoUploads {
        fn resolve(&self, _agent_id: &str, _receipt_id: &str) -> Option<Value> {
            None
        }
        fn bind_prompt(
            &self,
            _agent_id: &str,
            _receipt_ids: Vec<String>,
            _request_id: &str,
        ) -> Box<dyn PromptUploadBinding> {
            Box::new(NoBinding)
        }
        fn retire_prompt(&self, _agent_id: &str, _request_id: &str) {}
    }

    struct NoProjections;

    impl CommandProjectionFacade for NoProjections {
        fn continuation_ending(&self, _session_id: &str) -> Option<Option<i64>> {
            None
        }
        fn projection_value(&self, _session_id: &str, _key: &str) -> Option<Value> {
            None
        }
    }

    struct NoForkQuery;

    #[async_trait]
    impl ForkSessionQueryFacade for NoForkQuery {
        async fn observe_session(
            &self,
            session_id: &str,
        ) -> Result<SessionObservation, ObserveFailure> {
            Err(ObserveFailure::NotFound(format!(
                "session \"{session_id}\" not found"
            )))
        }
        async fn trace_ancestors(
            &self,
            _session_id: &str,
        ) -> Result<Vec<SessionWireHeader>, String> {
            Ok(Vec::new())
        }
    }

    struct NoForkSeed;

    impl ForkSeedFacade for NoForkSeed {
        fn build_fork_seed(
            &self,
            _events: &[SessionWireEvent],
            _boundary: i64,
        ) -> Vec<SessionWireEvent> {
            Vec::new()
        }
    }

    fn composition() -> NativeSessionComposition {
        NativeSessionComposition::compose(NativeSessionServices {
            materialized: Arc::new(MaterializedSessionMap::new()),
            default_model_provider: Arc::new(StaticDefaultModel(model())),
            fs: None,
            turn_composition: TurnCompositionServices::new(
                Arc::new(ScriptedModel),
                Arc::new(ToolRegistry::new()),
            ),
            presets: None,
            workspaces: Arc::new(NoWorkspaces),
            llm: Arc::new(FixtureLlm),
            llm_commands: Arc::new(NoLlmCommands),
            default_model: Arc::new(NoDefaultModelSave),
            logger: Arc::new(StderrLogger),
            titles: None,
            attachments: Arc::new(NoAttachments),
            file_uploads: Arc::new(NoUploads),
            projections: Arc::new(NoProjections),
            fork_query: Arc::new(NoForkQuery),
            fork_seed: Arc::new(NoForkSeed),
            default_cwd: "/tmp".into(),
        })
    }

    fn prompt_source() -> PromptSource {
        PromptSource {
            kind: PromptSourceKind::User,
            rpc_id: "rpc-1".into(),
            client_time_zone: Some("UTC".into()),
            principal: None,
        }
    }

    #[test]
    fn prompt_source_serializes_oracle_message_source_shape() {
        let value = prompt_source_value(&prompt_source());
        assert_eq!(
            value,
            json!({ "kind": "user", "rpcId": "rpc-1", "clientTimeZone": "UTC" })
        );
        let retry = prompt_source_value(&PromptSource {
            kind: PromptSourceKind::Retry,
            rpc_id: "rpc-2".into(),
            client_time_zone: None,
            principal: Some("principal".into()),
        });
        assert_eq!(
            retry,
            json!({ "kind": "retry", "rpcId": "rpc-2", "principal": "principal" })
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn host_port_prompt_drives_real_composed_turn() {
        let composition = composition();
        let port: Arc<dyn SessionCommandPort> = composition.command_port.clone();
        let created = port
            .create(u3::SessionCreateRequest {
                workspace_id: None,
                cwd: Some("/tmp".into()),
                session_id: Some("wired-session".into()),
                agent_preset: None,
            })
            .await
            .expect("create through host port");
        assert_eq!(created.session_id.as_str(), "wired-session");

        let accepted = port
            .prompt(
                u3::SessionPromptRequest {
                    request_id: "rpc-1".into(),
                    session_id: "wired-session".into(),
                    mode: PromptMode::Queue,
                    content: vec![u3::PromptContentPart::Text {
                        text: "hello".into(),
                    }],
                    client_time_zone: Some("UTC".into()),
                },
                prompt_source(),
            )
            .await
            .expect("prompt admitted through host port");
        assert!(accepted.accepted);

        let agent = composition
            .host
            .live_registry()
            .get(&dsh_core::ids::SessionId::from("wired-session"))
            .expect("live agent registered");
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut settled = false;
        while Instant::now() < deadline {
            if agent.events().iter().any(|event| event.kind == "turn/end") {
                settled = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(settled, "composed turn did not settle");
        let kinds = agent
            .events()
            .into_iter()
            .map(|event| event.kind)
            .collect::<Vec<_>>();
        let kinds = kinds.iter().map(String::as_str).collect::<Vec<_>>();
        assert!(
            kinds.contains(&"assistant/message"),
            "assistant output missing from {kinds:?}"
        );
        assert!(
            kinds.contains(&"user/message"),
            "prompt missing from {kinds:?}"
        );

        // The exact facade object identity contract holds across the resolver.
        let facade = CommandAgentResolver::live_agent(&composition.host, "wired-session")
            .expect("command facade for live agent");
        let snapshot = CommandAgentFacade::inbox_snapshot(&*facade);
        assert_eq!(snapshot, CommandInboxSnapshot::default());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn duplicate_prompt_request_id_is_idempotent_across_wire_planes() {
        let composition = composition();
        let port: Arc<dyn SessionCommandPort> = composition.command_port.clone();
        port.create(u3::SessionCreateRequest {
            workspace_id: None,
            cwd: Some("/tmp".into()),
            session_id: Some("dedupe-session".into()),
            agent_preset: None,
        })
        .await
        .expect("create");
        let request = u3::SessionPromptRequest {
            request_id: "rpc-dedupe".into(),
            session_id: "dedupe-session".into(),
            mode: PromptMode::Queue,
            content: vec![u3::PromptContentPart::Text { text: "hi".into() }],
            client_time_zone: None,
        };
        let first = port
            .prompt(request.clone(), prompt_source())
            .await
            .expect("first prompt");
        let second = port
            .prompt(request, prompt_source())
            .await
            .expect("duplicate prompt is idempotent");
        assert!(first.accepted && second.accepted);
    }
}
