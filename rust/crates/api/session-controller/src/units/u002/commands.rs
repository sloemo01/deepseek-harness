//! Session business commands delegated by the Remote service.
//!
//! The controller keeps activation policy explicit per command. Agent,
//! attachment, upload, workspace, title, projection, LLM, and fork-seed
//! behavior remains behind narrow facades owned by their respective Rust
//! units; this module owns admission order, validation, retry recovery, and
//! the exact Remote failure vocabulary.

use crate::units::u002::agent::{
    ApiSessionAgentController, ApiSessionCreateRequest, ObserveFailure, SessionObservation,
    api_session_subagent_ownership_error, has_api_session_subagent_owner, reject_creation,
};
use crate::units::u002::catalog::model_available;
use crate::units::u002::error::{RemoteError, RemoteResult};
use crate::units::u002::history::latest_completed_prefix_boundary;
use crate::units::u002::wire::{
    ModelSelection, PromptContentPart, PromptMode, QueueAction, SessionAttachmentRequest,
    SessionAttachmentValue, SessionCancelRequest, SessionCancelValue, SessionCreateRequest,
    SessionCreateValue, SessionForkRequest, SessionForkValue, SessionPromptRequest,
    SessionPromptValue, SessionRenameRequest, SessionRenameValue, SessionSelectModelRequest,
    SessionSelectModelValue, SessionUpdateQueueRequest, SessionUpdateQueueValue, SessionWireEvent,
    SessionWireHeader,
};
use dsh_prelude::async_trait;
use dsh_prelude::serde_json::{Value, json};
use dsh_prelude::uuid::Uuid;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;

/// Whether prompt content carries non-whitespace text or an attachment.
pub fn has_prompt_content(content: &[PromptContentPart]) -> bool {
    content
        .iter()
        .any(|part| !matches!(part, PromptContentPart::Text { text } if text.trim().is_empty()))
}

/// One pending inbox message as opaque role/content/source data plus identity.
#[derive(Debug, Clone, PartialEq)]
pub struct CommandQueuedMessage {
    pub id: String,
    pub raw: Value,
}

/// Point-in-time pending inbox membership.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CommandInboxSnapshot {
    pub next_turn: Vec<CommandQueuedMessage>,
    pub next_step: Vec<CommandQueuedMessage>,
}

/// Live Agent surface needed by commands. The Agent owner adapts its native
/// object; synchronous methods mirror the oracle's synchronous inbox and
/// cancellation operations.
pub trait CommandAgentFacade: Send + Sync {
    fn id(&self) -> String;
    fn header(&self) -> SessionWireHeader;
    fn status(&self) -> String;
    fn session_events(&self) -> Vec<SessionWireEvent>;
    fn inherited_event_count(&self) -> usize;
    fn current_model(&self) -> Option<ModelSelection>;
    fn select_model(&self, selection: &ModelSelection) -> Result<(), String>;
    fn inbox_snapshot(&self) -> CommandInboxSnapshot;
    /// Run one synchronous mutation under the Agent's maintenance exclusion.
    /// The callback is the complete admission/mutation operation.
    fn run_maintenance(
        &self,
        operation: &mut dyn FnMut() -> RemoteResult<SessionPromptValue>,
    ) -> RemoteResult<SessionPromptValue>;
    fn followup(&self, message: Value) -> Result<(), String>;
    fn steer(&self, message: Value) -> Result<(), String>;
    fn replace_inbox(&self, item_id: &str, content: Vec<Value>) -> Result<(), String>;
    fn remove_inbox(&self, item_id: &str) -> Result<(), String>;
    fn cancel_user_keep_inbox(&self) -> Result<(), String>;
}

/// Agent lookup/resume seam. Production adapters delegate cold activation to
/// `ApiSessionAgentController` and then expose the same concrete Agent through
/// `CommandAgentFacade`.
#[async_trait]
pub trait CommandAgentResolver: Send + Sync {
    fn live_agent(&self, session_id: &str) -> Option<Arc<dyn CommandAgentFacade>>;
    async fn resolve_agent(
        &self,
        session_id: &str,
    ) -> Result<Arc<dyn CommandAgentFacade>, RemoteError>;
}

/// Workspace record seam.
#[async_trait]
pub trait WorkspaceFacade: Send + Sync {
    fn id(&self) -> String;
    fn path(&self) -> String;
    fn session_ids(&self) -> Vec<String>;
    async fn attach_session(&self, session_id: &str) -> Result<(), String>;
}

/// Workspace registry seam used for placement, archive exclusion, and fork inheritance.
pub trait WorkspaceRegistryFacade: Send + Sync {
    fn get(&self, workspace_id: &str) -> Option<Arc<dyn WorkspaceFacade>>;
    fn list(&self) -> Vec<Arc<dyn WorkspaceFacade>>;
    fn archived_session_ids(&self) -> Vec<String>;
}

/// Exact LLM operations beyond catalog enumeration.
#[async_trait]
pub trait LlmCommandFacade: Send + Sync {
    async fn resolve_call_config(&self, selection: &ModelSelection) -> Result<(), String>;
}

/// Default-model persistence seam. Saving is intentionally backgrounded by
/// `select_model`; failures only log and never retract Session selection.
#[async_trait]
pub trait AgentDefaultModelFacade: Send + Sync {
    async fn save_selection(&self, selection: ModelSelection) -> Result<(), String>;
}

/// Host warning sink.
pub trait CommandLogger: Send + Sync {
    fn warn(&self, message: &str);
}

/// Session-title failure categories stable at the Remote boundary.
#[derive(Debug, Clone)]
pub enum TitleFailure {
    Invalid(String),
    Internal(String),
}

/// Session title service seam.
pub trait SessionTitleFacade: Send + Sync {
    fn rename(&self, session_id: &str, title: &str) -> Result<(String, i64), TitleFailure>;
}

/// Attachment failure carrying the durable attachment error code.
#[derive(Debug, Clone)]
pub struct AttachmentFailure {
    pub code: String,
    pub message: String,
}

/// Stored image bytes and their verified reference.
#[derive(Debug, Clone)]
pub struct StoredImage {
    pub reference: Value,
    pub bytes: Vec<u8>,
}

/// Durable attachment admission/read seam.
#[async_trait]
pub trait AttachmentFacade: Send + Sync {
    async fn admit_prompt_content(
        &self,
        content: Vec<Value>,
    ) -> Result<Vec<Value>, AttachmentFailure>;
    async fn read_image(&self, reference: Value) -> Result<StoredImage, AttachmentFailure>;
}

/// RAII binding for staged upload receipts. Dropping without `commit` must
/// release the binding; committing leaves receipts attached to the message.
pub trait PromptUploadBinding: Send {
    fn commit(self: Box<Self>);
}

/// Staged upload seam scoped to one Agent.
pub trait FileUploadFacade: Send + Sync {
    fn resolve(&self, agent_id: &str, receipt_id: &str) -> Option<Value>;
    fn bind_prompt(
        &self,
        agent_id: &str,
        receipt_ids: Vec<String>,
        request_id: &str,
    ) -> Box<dyn PromptUploadBinding>;
    fn retire_prompt(&self, agent_id: &str, request_id: &str);
}

/// Projection seam command admission needs.
pub trait CommandProjectionFacade: Send + Sync {
    /// Outer `None` means the projection service/value is unavailable; inner
    /// `None` is the wire-null continuation ending.
    fn continuation_ending(&self, session_id: &str) -> Option<Option<i64>>;
    fn projection_value(&self, session_id: &str, key: &str) -> Option<Value>;
}

/// Session-query seam for fork source and workspace lineage.
#[async_trait]
pub trait ForkSessionQueryFacade: Send + Sync {
    async fn observe_session(&self, session_id: &str)
    -> Result<SessionObservation, ObserveFailure>;
    async fn trace_ancestors(&self, session_id: &str) -> Result<Vec<SessionWireHeader>, String>;
}

/// Session-core fork seed builder seam. The implementation must be the exact
/// Rust port of `packages/core/session/src/fork.ts`; this controller does not
/// approximate open-turn closing or inheritance metadata locally.
pub trait ForkSeedFacade: Send + Sync {
    fn build_fork_seed(&self, events: &[SessionWireEvent], boundary: i64) -> Vec<SessionWireEvent>;
}

/// Dependencies shared by Session commands.
pub struct SessionCommandRuntime {
    pub agents: Arc<CommandAgentResolverObject>,
    pub workspaces: Arc<dyn WorkspaceRegistryFacade>,
    pub llm: Arc<dyn crate::units::u002::catalog::LlmRegistryFacade>,
    pub llm_commands: Arc<dyn LlmCommandFacade>,
    pub default_model: Arc<dyn AgentDefaultModelFacade>,
    pub logger: Arc<dyn CommandLogger>,
    pub titles: Option<Arc<dyn SessionTitleFacade>>,
    pub attachments: Arc<dyn AttachmentFacade>,
    pub file_uploads: Arc<dyn FileUploadFacade>,
    pub projections: Arc<dyn CommandProjectionFacade>,
    pub fork_query: Arc<dyn ForkSessionQueryFacade>,
    pub fork_seed: Arc<dyn ForkSeedFacade>,
}

/// Object type alias keeps the public runtime struct readable.
pub type CommandAgentResolverObject = dyn CommandAgentResolver;

/// Implements Session business commands delegated by the Remote service.
pub struct SessionCommandController {
    agents: Arc<ApiSessionAgentController>,
    resolver: Arc<dyn CommandAgentResolver>,
    workspaces: Arc<dyn WorkspaceRegistryFacade>,
    llm: Arc<dyn crate::units::u002::catalog::LlmRegistryFacade>,
    llm_commands: Arc<dyn LlmCommandFacade>,
    default_model: Arc<dyn AgentDefaultModelFacade>,
    logger: Arc<dyn CommandLogger>,
    titles: Option<Arc<dyn SessionTitleFacade>>,
    attachments: Arc<dyn AttachmentFacade>,
    file_uploads: Arc<dyn FileUploadFacade>,
    projections: Arc<dyn CommandProjectionFacade>,
    fork_query: Arc<dyn ForkSessionQueryFacade>,
    fork_seed: Arc<dyn ForkSeedFacade>,
    default_cwd: String,
    prompt_receipts: std::sync::Mutex<HashMap<String, (usize, HashSet<String>, HashSet<String>)>>,
}

impl SessionCommandController {
    /// Construct the command controller. `agents` remains the sole owner of
    /// create/resume/compose activation; `resolver` is the integration adapter
    /// exposing the resulting concrete Agents to command operations.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        agents: Arc<ApiSessionAgentController>,
        resolver: Arc<dyn CommandAgentResolver>,
        workspaces: Arc<dyn WorkspaceRegistryFacade>,
        llm: Arc<dyn crate::units::u002::catalog::LlmRegistryFacade>,
        llm_commands: Arc<dyn LlmCommandFacade>,
        default_model: Arc<dyn AgentDefaultModelFacade>,
        logger: Arc<dyn CommandLogger>,
        titles: Option<Arc<dyn SessionTitleFacade>>,
        attachments: Arc<dyn AttachmentFacade>,
        file_uploads: Arc<dyn FileUploadFacade>,
        projections: Arc<dyn CommandProjectionFacade>,
        fork_query: Arc<dyn ForkSessionQueryFacade>,
        fork_seed: Arc<dyn ForkSeedFacade>,
        default_cwd: String,
    ) -> Self {
        Self {
            agents,
            resolver,
            workspaces,
            llm,
            llm_commands,
            default_model,
            logger,
            titles,
            attachments,
            file_uploads,
            projections,
            fork_query,
            fork_seed,
            default_cwd,
            prompt_receipts: std::sync::Mutex::new(HashMap::new()),
        }
    }

    /// Create one ordinary Session, reusing the named blank Session while it
    /// is unarchived and a member of the requested Workspace.
    pub async fn create(&self, request: SessionCreateRequest) -> RemoteResult<SessionCreateValue> {
        if request.workspace_id.is_some() && request.cwd.is_some() {
            return Err(RemoteError::bad_request(
                "session.create accepts workspaceId or cwd, not both",
            ));
        }
        let workspace = match &request.workspace_id {
            Some(workspace_id) => Some(self.workspaces.get(workspace_id).ok_or_else(|| {
                RemoteError::new(
                    "workspace/not-found",
                    format!("workspace \"{workspace_id}\" not found"),
                    json!({ "workspaceId": workspace_id }),
                )
            })?),
            None => None,
        };
        let cwd = workspace
            .as_ref()
            .map(|workspace| workspace.path())
            .or(request.cwd.clone())
            .unwrap_or_else(|| self.default_cwd.clone());
        let registry = self.workspaces.clone();
        let workspace_for_reuse = workspace.clone();
        let reusable = move |session_id: &str| {
            !registry
                .archived_session_ids()
                .iter()
                .any(|id| id == session_id)
                && workspace_for_reuse.as_ref().is_none_or(|workspace| {
                    workspace.session_ids().iter().any(|id| id == session_id)
                })
        };
        let created = self
            .agents
            .create_session(ApiSessionCreateRequest {
                session_id: request.session_id.clone(),
                cwd,
                agent_preset: request.agent_preset.clone(),
                reusable,
            })
            .await
            .map_err(reject_creation)?;
        let session_id = created.agent.id();
        if let Some(workspace) = workspace {
            workspace.attach_session(&session_id).await.map_err(|error| RemoteError::new(
                "session/workspace-attach-failed",
                format!(
                    "session \"{session_id}\" was created but could not attach to workspace \"{}\": {error}",
                    workspace.id()
                ),
                json!({ "sessionId": session_id, "workspaceId": workspace.id() }),
            ))?;
        }
        Ok(SessionCreateValue {
            session_id,
            agent_preset: created.agent_preset,
        })
    }

    /// Validate and record one Session model selection; save the default in the background.
    pub async fn select_model(
        &self,
        request: SessionSelectModelRequest,
    ) -> RemoteResult<SessionSelectModelValue> {
        let agent = self.resolve_agent(&request.session_id).await?;
        let selected = ModelSelection {
            provider: request.provider.clone(),
            model: request.model.clone(),
            reasoning_effort: request.reasoning_effort.clone(),
        };
        let result = self
            .agents
            .serialize_image_admission(&agent.id(), || async {
                if !model_available(&*self.llm, &selected).await? {
                    return Err(RemoteError::new(
                        "session/model-unavailable",
                        "Select an available model before sending a message.",
                        json!({ "provider": selected.provider, "model": selected.model }),
                    ));
                }
                self.llm_commands
                    .resolve_call_config(&selected)
                    .await
                    .map_err(|message| {
                        RemoteError::new(
                            "session/model-unavailable",
                            message,
                            json!({ "provider": selected.provider, "model": selected.model }),
                        )
                    })?;
                agent.select_model(&selected).map_err(|message| {
                    RemoteError::new(
                        "session/model-unavailable",
                        message,
                        json!({ "provider": selected.provider, "model": selected.model }),
                    )
                })?;
                Ok::<ModelSelection, RemoteError>(selected.clone())
            })
            .await;
        let selected = result?;
        let default_model = self.default_model.clone();
        let logger = self.logger.clone();
        let background = selected.clone();
        dsh_prelude::tokio::spawn(async move {
            if let Err(error) = default_model.save_selection(background).await {
                logger.warn(&format!(
                    "session-controller: model selection changed for the Session but the default was not saved: {error}"
                ));
            }
        });
        Ok(SessionSelectModelValue { selected })
    }

    /// Normalize and append a user-owned Session title.
    pub async fn rename(&self, request: SessionRenameRequest) -> RemoteResult<SessionRenameValue> {
        let agent = self.resolve_agent(&request.session_id).await?;
        let Some(titles) = &self.titles else {
            return Err(RemoteError::internal(
                "renaming is unavailable: this deployment mounts no session-title service",
            ));
        };
        match titles.rename(&agent.id(), &request.title) {
            Ok((title, seq)) => Ok(SessionRenameValue { title, seq }),
            Err(TitleFailure::Invalid(message)) => Err(RemoteError::new(
                "session/title-invalid",
                message,
                json!({ "sessionId": request.session_id }),
            )),
            Err(TitleFailure::Internal(message)) => Err(RemoteError::internal(format!(
                "failed to rename session \"{}\": {message}",
                request.session_id
            ))),
        }
    }

    /// Create a new ordinary Session from an exact event prefix.
    pub async fn fork(&self, request: SessionForkRequest) -> RemoteResult<SessionForkValue> {
        if let Some(at_seq) = request.at_seq {
            if !(0..=MAX_SAFE_INTEGER).contains(&at_seq) {
                return Err(RemoteError::bad_request(
                    "atSeq must be a non-negative safe integer",
                ));
            }
        }
        let source = self
            .fork_query
            .observe_session(&request.session_id)
            .await
            .map_err(|error| match error {
                ObserveFailure::NotFound(_) => RemoteError::session_not_found(&request.session_id),
                ObserveFailure::Internal(message) => RemoteError::internal(format!(
                    "fork source unavailable for session \"{}\": {message}",
                    request.session_id
                )),
            })?;
        let boundary = match request.at_seq {
            Some(seq) => Some(seq),
            None => latest_completed_prefix_boundary(&source.events),
        };
        let valid = boundary.is_some_and(|boundary| {
            usize::try_from(boundary)
                .ok()
                .and_then(|index| source.events.get(index))
                .is_some_and(|event| event.seq == boundary)
        });
        if !valid {
            let last = source
                .events
                .last()
                .map(|event| event.seq.to_string())
                .unwrap_or_else(|| "none".to_owned());
            let message = if request.at_seq.is_none() {
                format!(
                    "session \"{}\" has no completed turn to fork from",
                    request.session_id
                )
            } else {
                format!(
                    "event {} does not exist in session \"{}\" (last seq: {last})",
                    request.at_seq.expect("checked"),
                    request.session_id
                )
            };
            return Err(RemoteError::new(
                "session/fork-unavailable",
                message,
                json!({ "sessionId": request.session_id }),
            ));
        }
        let boundary = boundary.expect("validated");
        let seed = self.fork_seed.build_fork_seed(&source.events, boundary);
        let end_seq = usize::try_from(boundary + 1).unwrap_or(usize::MAX).min(
            source
                .persisted_event_count
                .unwrap_or(usize::try_from(boundary + 1).unwrap_or(usize::MAX)),
        );
        let workspace = self
            .fork_workspace(&source.header)
            .await
            .map_err(|message| {
                RemoteError::internal(format!(
                    "failed to resolve fork workspace for session \"{}\": {message}",
                    request.session_id
                ))
            })?;
        let child_id = format!("session-{}", Uuid::new_v4());
        let preset = self
            .agents
            .preset_for_observation(&source)
            .map_err(|error| {
                RemoteError::internal(format!(
                    "failed to fork session \"{}\": {error}",
                    request.session_id
                ))
            })?;
        let composition = self
            .agents
            .compose_agent(preset.as_deref())
            .await
            .map_err(|error| {
                RemoteError::internal(format!(
                    "failed to fork session \"{}\": {error}",
                    request.session_id
                ))
            })?;
        self.agents
            .create_seeded_agent(
                child_id.clone(),
                source.header.cwd.clone(),
                seed,
                (request.session_id.clone(), end_seq),
                usize::try_from(boundary + 1).unwrap_or(usize::MAX),
                composition,
            )
            .await
            .map_err(|error| {
                RemoteError::internal(format!(
                    "failed to fork session \"{}\": {error}",
                    request.session_id
                ))
            })?;
        if let Some(workspace) = workspace {
            workspace.attach_session(&child_id).await.map_err(|error| RemoteError::new(
                "session/workspace-attach-failed",
                format!(
                    "session \"{child_id}\" was forked but could not attach to workspace \"{}\": {error}",
                    workspace.id()
                ),
                json!({ "sessionId": child_id, "workspaceId": workspace.id() }),
            ))?;
        }
        Ok(SessionForkValue {
            session_id: child_id,
        })
    }

    /// Admit one prompt after Agent and attachment validation.
    pub async fn prompt(
        &self,
        request: SessionPromptRequest,
        source: Value,
    ) -> RemoteResult<SessionPromptValue> {
        let agent = self.resolve_agent(&request.session_id).await?;
        if self.has_prompt_request(&*agent, &request.request_id) {
            return Ok(SessionPromptValue { accepted: true });
        }
        if request.content.is_empty() {
            let continuation = self.projections.continuation_ending(&agent.id());
            let message = create_user_message(Vec::new(), source);
            let mut operation = || {
                let inbox = agent.inbox_snapshot();
                if request.mode != PromptMode::Queue
                    || continuation != Some(None)
                    || !inbox.next_turn.is_empty()
                    || inbox
                        .next_step
                        .iter()
                        .any(|message| message_source_kind(&message.raw) == Some("user"))
                {
                    return Err(RemoteError::new(
                        "session/agent-busy",
                        "generation continuation is unavailable",
                        json!({ "reason": "NO_CONTINUABLE_FAILURE_OR_PENDING_INPUT" }),
                    ));
                }
                agent.followup(message.clone()).map_err(|reason| {
                    RemoteError::new(
                        "session/agent-busy",
                        "generation continuation was not accepted",
                        json!({ "reason": reason }),
                    )
                })?;
                Ok(SessionPromptValue { accepted: true })
            };
            return agent.run_maintenance(&mut operation);
        }

        let admission = resolve_prompt_file_receipts(&request.content, |receipt_id| {
            self.file_uploads.resolve(&agent.id(), receipt_id)
        })?;
        let has_image = admission
            .content
            .iter()
            .any(|part| part.get("type").and_then(Value::as_str) == Some("image"));
        let admit = || async {
            if self.has_prompt_request(&*agent, &request.request_id) {
                return Ok(SessionPromptValue { accepted: true });
            }
            if has_image {
                if let Some(current) = agent.current_model() {
                    let model = self
                        .llm
                        .resolve_model_info(&current.provider, &current.model)
                        .await
                        .map_err(|message| {
                            RemoteError::new(
                                "session/agent-busy",
                                "prompt rejected",
                                json!({ "reason": message }),
                            )
                        })?;
                    if model.input_modalities.as_ref().is_some_and(|modalities| {
                        !modalities.iter().any(|modality| modality == "image")
                    }) {
                        return Err(RemoteError::new(
                            "session/attachment-invalid",
                            format!("Model \"{}\" does not support image input.", current.model),
                            json!({ "reason": "MODEL_DOES_NOT_SUPPORT_IMAGES" }),
                        ));
                    }
                }
            }
            let content = self
                .attachments
                .admit_prompt_content(admission.content.clone())
                .await
                .map_err(|error| {
                    RemoteError::new(
                        "session/attachment-invalid",
                        error.message,
                        json!({ "reason": error.code }),
                    )
                })?;
            if self.has_prompt_request(&*agent, &request.request_id) {
                return Ok(SessionPromptValue { accepted: true });
            }
            if self.resolver.live_agent(&agent.id()).is_none() {
                return Err(RemoteError::new(
                    "session/not-found",
                    format!(
                        "session \"{}\" was disposed during prompt admission",
                        agent.id()
                    ),
                    json!({ "sessionId": agent.id() }),
                ));
            }
            let message = create_user_message(content, source.clone());
            let binding = self.file_uploads.bind_prompt(
                &agent.id(),
                admission.receipt_ids.clone(),
                &request.request_id,
            );
            let delivery = if request.mode == PromptMode::Steer {
                agent.steer(message)
            } else {
                agent.followup(message)
            };
            match delivery {
                Ok(()) => {
                    binding.commit();
                    Ok(SessionPromptValue { accepted: true })
                }
                Err(reason) => {
                    drop(binding);
                    if self.has_prompt_request(&*agent, &request.request_id) {
                        Ok(SessionPromptValue { accepted: true })
                    } else {
                        Err(RemoteError::new(
                            "session/agent-busy",
                            "prompt rejected",
                            json!({ "reason": reason }),
                        ))
                    }
                }
            }
        };
        if has_image {
            self.agents
                .serialize_image_admission(&agent.id(), admit)
                .await
        } else {
            admit().await
        }
    }

    /// Read one durable image using the supplied reference without consulting Session history.
    pub async fn attachment(
        &self,
        request: SessionAttachmentRequest,
    ) -> RemoteResult<SessionAttachmentValue> {
        match self.attachments.read_image(request.attachment).await {
            Ok(stored) => Ok(SessionAttachmentValue {
                attachment: stored.reference,
                data: base64_encode(&stored.bytes),
            }),
            Err(error) if !error.code.is_empty() => Err(RemoteError::new(
                "session/attachment-invalid",
                error.message,
                json!({ "reason": error.code }),
            )),
            Err(_) => Err(RemoteError::internal("Unable to read image attachment.")),
        }
    }

    /// Mutate one pending Inbox occurrence, restoring an ordinary cold Agent when needed.
    pub async fn update_queue(
        &self,
        request: SessionUpdateQueueRequest,
    ) -> RemoteResult<SessionUpdateQueueValue> {
        if let QueueAction::Edit { content } = &request.action {
            if content
                .iter()
                .any(|part| !matches!(part, PromptContentPart::Text { .. }))
            {
                return Err(RemoteError::new(
                    "session/attachment-invalid",
                    "queue edits accept text content only",
                    json!({ "reason": "QUEUE_EDIT_NON_TEXT" }),
                ));
            }
            if !has_prompt_content(content) {
                return Err(RemoteError::bad_request(
                    "queue edit content must include non-whitespace text",
                ));
            }
        }
        let agent = match self.resolver.live_agent(&request.session_id) {
            Some(agent) => agent,
            None => match self.resolver.resolve_agent(&request.session_id).await {
                Ok(agent) => agent,
                Err(error) if error.code == "session/not-found" => {
                    return Err(RemoteError::new(
                        "session/queue-item-not-found",
                        "queued item is no longer pending",
                        json!({ "itemId": request.item_id }),
                    ));
                }
                Err(error) => return Err(error),
            },
        };
        if has_api_session_subagent_owner(&agent.header()) {
            let identity = self.projections.projection_value(&agent.id(), "subagent");
            let continuable = identity
                .as_ref()
                .and_then(|value| value.get("mode"))
                .and_then(Value::as_str)
                == Some("continuable");
            let seq = identity
                .as_ref()
                .and_then(|value| value.get("seq"))
                .and_then(Value::as_i64)
                .unwrap_or(-1);
            if !continuable || seq < agent.inherited_event_count() as i64 {
                return Err(api_session_subagent_ownership_error(&request.session_id));
            }
        }
        let inbox = agent.inbox_snapshot();
        let next_turn = inbox
            .next_turn
            .iter()
            .find(|message| message.id == request.item_id);
        let next_step = inbox
            .next_step
            .iter()
            .find(|message| message.id == request.item_id);
        let (target, message) = match (next_turn, next_step) {
            (Some(message), _) => ("next-turn", message),
            (None, Some(message)) => ("next-step", message),
            (None, None) => {
                return Err(RemoteError::new(
                    "session/queue-item-not-found",
                    "queued item is no longer pending",
                    json!({ "itemId": request.item_id }),
                ));
            }
        };
        if matches!(request.action, QueueAction::Steer)
            && (target != "next-turn" || agent.status() != "running")
        {
            return Err(RemoteError::new(
                "session/steer-unavailable",
                "current turn no longer accepts steering",
                json!({ "itemId": request.item_id }),
            ));
        }
        match request.action {
            QueueAction::Edit { content } => {
                let content = content
                    .iter()
                    .map(dsh_prelude::serde_json::to_value)
                    .collect::<Result<Vec<_>, _>>()
                    .map_err(|error| {
                        RemoteError::internal(format!(
                            "queue edit content was not JSON serializable: {error}"
                        ))
                    })?;
                agent
                    .replace_inbox(&request.item_id, content)
                    .map_err(|reason| {
                        RemoteError::new(
                            "session/agent-busy",
                            "prompt rejected",
                            json!({ "reason": reason }),
                        )
                    })?;
            }
            QueueAction::Remove => {
                agent.remove_inbox(&request.item_id).map_err(|reason| {
                    RemoteError::new(
                        "session/agent-busy",
                        "prompt rejected",
                        json!({ "reason": reason }),
                    )
                })?;
                if message_source_kind(&message.raw) == Some("user") {
                    if let Some(request_id) = message_rpc_id(&message.raw) {
                        self.file_uploads.retire_prompt(&agent.id(), &request_id);
                    }
                }
            }
            QueueAction::Steer => {
                agent.remove_inbox(&request.item_id).map_err(|reason| {
                    RemoteError::new(
                        "session/agent-busy",
                        "prompt rejected",
                        json!({ "reason": reason }),
                    )
                })?;
                agent.steer(message.raw.clone()).map_err(|reason| {
                    RemoteError::new(
                        "session/agent-busy",
                        "prompt rejected",
                        json!({ "reason": reason }),
                    )
                })?;
            }
        }
        Ok(SessionUpdateQueueValue { accepted: true })
    }

    /// Cancel one live ordinary Agent while retaining pending inbox work.
    pub fn cancel(&self, request: SessionCancelRequest) -> RemoteResult<SessionCancelValue> {
        let Some(agent) = self.resolver.live_agent(&request.session_id) else {
            return Err(RemoteError::new(
                "session/not-found",
                format!(
                    "session \"{}\" not found (not attached)",
                    request.session_id
                ),
                json!({ "sessionId": request.session_id }),
            ));
        };
        if has_api_session_subagent_owner(&agent.header()) {
            return Err(api_session_subagent_ownership_error(&request.session_id));
        }
        agent.cancel_user_keep_inbox().map_err(|reason| {
            RemoteError::new(
                "session/agent-busy",
                "prompt rejected",
                json!({ "reason": reason }),
            )
        })?;
        Ok(SessionCancelValue { accepted: true })
    }

    async fn resolve_agent(&self, session_id: &str) -> RemoteResult<Arc<dyn CommandAgentFacade>> {
        self.resolver.resolve_agent(session_id).await
    }

    /// Recover first input acceptance, including claimed or removed messages,
    /// from unseen durable log entries.
    fn has_prompt_request(&self, agent: &dyn CommandAgentFacade, request_id: &str) -> bool {
        let events = agent.session_events();
        let cursor = events.len();
        let mut receipts = self
            .prompt_receipts
            .lock()
            .expect("prompt receipt cache poisoned");
        let entry = receipts
            .entry(agent.id())
            .or_insert_with(|| (0, HashSet::new(), HashSet::new()));
        if entry.0 != cursor {
            let start = entry.0.min(events.len());
            for event in &events[start..] {
                scan_event_request(
                    event,
                    agent.inherited_event_count(),
                    &mut entry.1,
                    &mut entry.2,
                );
            }
            entry.0 = cursor;
        }
        entry.2.contains(request_id)
    }

    async fn fork_workspace(
        &self,
        source: &SessionWireHeader,
    ) -> Result<Option<Arc<dyn WorkspaceFacade>>, String> {
        let workspaces = self.workspaces.list();
        if let Some(direct) = workspaces
            .iter()
            .find(|workspace| workspace.session_ids().iter().any(|id| id == &source.id))
        {
            return Ok(Some(direct.clone()));
        }
        if source.origin != Some(crate::units::u002::wire::SessionOrigin::Subagent) {
            return Ok(None);
        }
        for ancestor in self.fork_query.trace_ancestors(&source.id).await? {
            if let Some(workspace) = workspaces
                .iter()
                .find(|workspace| workspace.session_ids().iter().any(|id| id == &ancestor.id))
            {
                return Ok(Some(workspace.clone()));
            }
        }
        Ok(None)
    }
}

/// Resolved prompt content and unique receipt identities in first-use order.
pub struct PromptReceiptAdmission {
    pub content: Vec<Value>,
    pub receipt_ids: Vec<String>,
}

/// Replace each file part with the file or image its staged receipt names.
pub fn resolve_prompt_file_receipts(
    content: &[PromptContentPart],
    staged: impl Fn(&str) -> Option<Value>,
) -> RemoteResult<PromptReceiptAdmission> {
    let mut seen = HashSet::new();
    let mut receipt_ids = Vec::new();
    let mut resolved = Vec::with_capacity(content.len());
    for part in content {
        match part {
            PromptContentPart::File { receipt_id } => {
                let Some(attachment) = staged(receipt_id) else {
                    return Err(RemoteError::new(
                        "session/attachment-invalid",
                        "File was not uploaded for this session.",
                        json!({ "reason": "FILE_NOT_STAGED" }),
                    ));
                };
                if seen.insert(receipt_id.clone()) {
                    receipt_ids.push(receipt_id.clone());
                }
                resolved.push(attachment);
            }
            other => resolved.push(dsh_prelude::serde_json::to_value(other).map_err(|error| {
                RemoteError::internal(format!("prompt content was not JSON serializable: {error}"))
            })?),
        }
    }
    Ok(PromptReceiptAdmission {
        content: resolved,
        receipt_ids,
    })
}

fn create_user_message(content: Vec<Value>, source: Value) -> Value {
    json!({
        "id": Uuid::new_v4().to_string(),
        "role": "user",
        "content": content,
        "source": source,
    })
}

fn message_source_kind(message: &Value) -> Option<&str> {
    message
        .get("source")
        .and_then(|source| source.get("kind"))
        .and_then(Value::as_str)
}

fn message_rpc_id(message: &Value) -> Option<String> {
    message
        .get("source")
        .and_then(|source| source.get("rpcId"))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

fn scan_message_request(
    message: &Value,
    inherited: bool,
    messages: &mut HashSet<String>,
    requests: &mut HashSet<String>,
) {
    let Some(id) = message.get("id").and_then(Value::as_str) else {
        return;
    };
    if !messages.insert(id.to_owned()) || inherited {
        return;
    }
    let kind = message_source_kind(message);
    if matches!(kind, Some("user" | "retry")) {
        if let Some(request_id) = message_rpc_id(message) {
            requests.insert(request_id);
        }
    }
}

fn scan_event_request(
    event: &SessionWireEvent,
    inherited_event_count: usize,
    messages: &mut HashSet<String>,
    requests: &mut HashSet<String>,
) {
    let inherited = event.seq < inherited_event_count as i64;
    match event.event_type.as_str() {
        "user/message" => scan_message_request(&event.data, inherited, messages, requests),
        "agent/inbox/spliced" => {
            if let Some(inserted) = event.data.get("inserted").and_then(Value::as_array) {
                for message in inserted {
                    scan_message_request(message, inherited, messages, requests);
                }
            }
        }
        _ => {}
    }
}

fn base64_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let value = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[(value >> 18) as usize & 63] as char);
        out.push(ALPHABET[(value >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(value >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[value as usize & 63] as char
        } else {
            '='
        });
    }
    out
}
