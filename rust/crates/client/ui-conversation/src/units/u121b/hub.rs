//! Session-bound input registry and default-send routing (`input/hub.ts`).
//!
//! The concrete editor shell belongs to its own migration unit. This module
//! owns every hub-level behavior exactly: retained-session resolution, scoped
//! event routing seams, draft attachment holds, unload-loss markers, empty
//! retry guards, file-pick queries, default-send routing, and FIFO queue
//! steering convergence.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use dsh_prelude::async_trait;
use dsh_ui_prelude::serde_json::Value;

use crate::units::u117a::input_machine::InputSubmitMode;
use crate::units::u121a::contract_input::{
    DraftAttachmentId, DraftAttachmentSerializationResult, DraftInitializationOptions,
    DraftInitializationResult, InputPhase, InputState, NoticeLevel, SubmissionClickSource,
    SubmitOutcome,
};

/// Whether a draft must keep its Session: it holds browser-owned attachments
/// that nothing can restore after the session object is dropped.
pub fn draft_needs_hold(input: &InputState, session_removed: bool) -> bool {
    !input.attachment_ids.is_empty() && !session_removed
}

pub const UNLOAD_MARK_PREFIX: &str = "dsh.composer-draft-attachments-unloaded";

/// Persistence seam for page/session unload markers. Browser localStorage is
/// replaced by the host shell's durable key-value store in the native product.
pub trait UnloadMarkStore: Send + Sync {
    fn set(&self, key: &str, value: &str) -> Result<(), String>;
    fn get(&self, key: &str) -> Result<Option<String>, String>;
    fn remove(&self, key: &str) -> Result<(), String>;
}

/// In-memory unload store used by tests and nonpersistent embeddings.
#[derive(Default)]
pub struct MemoryUnloadMarkStore {
    values: Mutex<HashMap<String, String>>,
}

impl UnloadMarkStore for MemoryUnloadMarkStore {
    fn set(&self, key: &str, value: &str) -> Result<(), String> {
        self.values
            .lock()
            .expect("unload mark store poisoned")
            .insert(key.to_string(), value.to_string());
        Ok(())
    }

    fn get(&self, key: &str) -> Result<Option<String>, String> {
        Ok(self
            .values
            .lock()
            .expect("unload mark store poisoned")
            .get(key)
            .cloned())
    }

    fn remove(&self, key: &str) -> Result<(), String> {
        self.values
            .lock()
            .expect("unload mark store poisoned")
            .remove(key);
        Ok(())
    }
}

fn unload_key(session_id: &str) -> String {
    format!("{UNLOAD_MARK_PREFIX}.{session_id}")
}

/// Record that an unloading shell held draft attachments for these sessions.
pub fn write_unload_marks(store: &dyn UnloadMarkStore, session_ids: &[String]) {
    for session_id in session_ids {
        if let Err(error) = store.set(&unload_key(session_id), "1") {
            tracing::error!(
                "conversation draft attachment unload marks could not be saved; a reload cannot report the loss: {}",
                error
            );
        }
    }
}

/// Remove one session's unload marker. Returns whether it was present.
pub fn take_unload_mark(store: &dyn UnloadMarkStore, session_id: &str) -> bool {
    let key = unload_key(session_id);
    match store.get(&key) {
        Ok(marked) => {
            if let Err(error) = store.remove(&key) {
                tracing::error!(
                    "conversation draft attachment unload mark could not be removed: {}",
                    error
                );
            }
            marked.is_some()
        }
        Err(error) => {
            tracing::error!(
                "conversation draft attachment unload mark could not be read: {}",
                error
            );
            false
        }
    }
}

/// Session facts consumed by hub admission decisions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HubSessionSnapshot {
    pub session_id: String,
    pub blank: bool,
    pub running: bool,
    pub removed: bool,
    /// Serialized `openState`; native owners use `open`, `closed`, and the
    /// same externally visible vocabulary as the session controller.
    pub open_state: String,
    /// Present for a subagent session.
    pub subagent: Option<Value>,
    pub pending_submissions: Vec<Value>,
}

impl HubSessionSnapshot {
    pub fn is_open_ordinary(&self) -> bool {
        !self.running
            && !self.removed
            && self.open_state == "open"
            && self.subagent.is_none()
            && self.pending_submissions.is_empty()
    }
}

/// Inbox facts consumed by retry and queue steering.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HubInboxSnapshot {
    pub next_turn: Vec<HubQueuedMessage>,
    pub next_step: Vec<HubQueuedMessage>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct HubQueuedMessage {
    pub id: String,
    pub source: Value,
}

impl HubQueuedMessage {
    pub fn is_user_source(&self) -> bool {
        self.source.get("kind").and_then(Value::as_str) == Some("user")
    }
}

/// RAII session retention handle.
pub trait SessionRetainHandle: Send {
    fn release(self: Box<Self>);
}

/// Binding facts/projections the hub is allowed to read. This is a narrow
/// seam, not a re-export of the whole session object layer.
pub trait HubSessionBinding: Send + Sync {
    fn session_id(&self) -> &str;
    fn is_current(&self) -> bool;
    fn snapshot(&self) -> HubSessionSnapshot;
    fn inbox(&self) -> Option<HubInboxSnapshot>;
    fn conversation_continuation(&self) -> Option<u64>;
    fn subagent_address(&self) -> Option<String>;
    fn retain_draft(&self, target: &str) -> Box<dyn SessionRetainHandle>;
    fn retained_by_draft(&self) -> usize;
}

/// Session directory seam corresponding to the portions of `ISessions` the hub uses.
pub trait HubSessionDirectory: Send + Sync {
    fn binding(&self, session_id: &str) -> Option<Arc<dyn HubSessionBinding>>;
    fn retained_session_ids(&self) -> Vec<String>;
    fn retained_by_draft(&self, session_id: &str) -> usize;
}

/// The input shell seam owned by the neighboring facade/editor unit.
pub trait InputShellFace: Send {
    fn input_state(&self) -> InputState;
    fn request_draft_initialization(
        &mut self,
        options: DraftInitializationOptions,
    ) -> DraftInitializationResult;
    fn submit(&mut self, mode: InputSubmitMode, source: SubmissionClickSource, allow_empty: bool);
    fn notify(&mut self, level: NoticeLevel, text: &str);
    fn can_pick_files(&self) -> bool;
    fn pick_files(&mut self);
    fn set_draft(&mut self, text: &str);
    fn dispose_attachments(&mut self) -> Vec<DraftAttachmentId>;
}

/// Factory creating one resident shell for one retained binding.
pub trait InputShellFactory: Send + Sync {
    fn create(&self, binding: Arc<dyn HubSessionBinding>) -> Arc<Mutex<dyn InputShellFace>>;
}

/// Queue/update face for the host session.
#[async_trait]
pub trait QueueSessionFace: Send + Sync {
    async fn update_queue(
        &self,
        item_id: &str,
        action: QueueAction,
    ) -> Result<(), QueueUpdateError>;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QueueAction {
    Steer,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueueUpdateError {
    pub code: String,
    pub message: String,
}

/// Attachment-send face resolved lazily to keep hub/service construction acyclic.
#[async_trait]
pub trait ConversationAttachmentFace: Send + Sync {
    async fn send_session(
        &self,
        session_id: &str,
        text: &str,
        attachment_ids: &[DraftAttachmentId],
        mode: InputSubmitMode,
    ) -> SubmitOutcome;
    async fn serialize_draft_attachments(
        &self,
        attachment_ids: &[DraftAttachmentId],
    ) -> DraftAttachmentSerializationResult;
    fn release_draft_attachment(&self, id: &DraftAttachmentId);
    fn composer_block_present(&self, session_id: &str) -> bool;
}

/// Prompt-only face used when an empty submission takes the ordinary host path.
#[async_trait]
pub trait PromptSessionFace: Send + Sync {
    async fn prompt_empty(&self, mode: InputSubmitMode) -> bool;
}

/// Session-addressed input facade registry.
pub struct InputHub {
    sessions: Arc<dyn HubSessionDirectory>,
    shell_factory: Arc<dyn InputShellFactory>,
    unload_marks: Arc<dyn UnloadMarkStore>,
    shells: Mutex<HashMap<String, Arc<Mutex<dyn InputShellFace>>>>,
    /// Exact retained-target holds keyed by owning session id.
    draft_holds: Mutex<HashMap<String, Box<dyn SessionRetainHandle>>>,
}

impl InputHub {
    pub fn new(
        sessions: Arc<dyn HubSessionDirectory>,
        shell_factory: Arc<dyn InputShellFactory>,
        unload_marks: Arc<dyn UnloadMarkStore>,
    ) -> Self {
        Self {
            sessions,
            shell_factory,
            unload_marks,
            shells: Mutex::new(HashMap::new()),
            draft_holds: Mutex::new(HashMap::new()),
        }
    }

    fn binding_or_error(&self, session_id: &str) -> Result<Arc<dyn HubSessionBinding>, String> {
        let binding = self.sessions.binding(session_id).ok_or_else(|| {
            format!("conversation.input: session \"{session_id}\" resolved no binding")
        })?;
        if !binding.is_current() {
            return Err("conversation.input.for requires a retained Session scope".into());
        }
        Ok(binding)
    }

    /// Resolve the resident shell for an already-retained addressable binding.
    /// Saved-draft import is the factory's synchronous construction contract.
    pub fn shell_for(&self, binding: Arc<dyn HubSessionBinding>) -> Arc<Mutex<dyn InputShellFace>> {
        let session_id = binding.session_id().to_string();
        if let Some(shell) = self
            .shells
            .lock()
            .expect("input hub shells poisoned")
            .get(&session_id)
        {
            return Arc::clone(shell);
        }
        let shell = self.shell_factory.create(binding);
        self.shells
            .lock()
            .expect("input hub shells poisoned")
            .insert(session_id, Arc::clone(&shell));
        shell
    }

    /// SessionInputResolver.for, addressed by native session id.
    pub fn for_session(&self, session_id: &str) -> Result<Arc<Mutex<dyn InputShellFace>>, String> {
        let binding = self.binding_or_error(session_id)?;
        Ok(self.shell_for(binding))
    }

    pub fn request_draft_initialization(
        &self,
        binding: Arc<dyn HubSessionBinding>,
        options: DraftInitializationOptions,
    ) -> Result<DraftInitializationResult, String> {
        if self.sessions.binding(binding.session_id()).is_none() || !binding.is_current() {
            return Err(
                "conversation.input.requestDraftInitialization requires a retained Session binding"
                    .into(),
            );
        }
        let shell = self.shell_for(binding);
        Ok(shell
            .lock()
            .expect("input shell poisoned")
            .request_draft_initialization(options))
    }

    /// Synchronize the draft retention hold for one shell. The target is the
    /// subagent address when one exists, and the hold has no event connection.
    pub fn sync_draft_hold(&self, binding: Arc<dyn HubSessionBinding>, shell_state: &InputState) {
        let needed = draft_needs_hold(shell_state, binding.snapshot().removed);
        let session_id = binding.session_id().to_string();
        let mut holds = self.draft_holds.lock().expect("input draft holds poisoned");
        let held = holds.contains_key(&session_id);
        if needed == held {
            return;
        }
        if !needed {
            if let Some(handle) = holds.remove(&session_id) {
                handle.release();
            }
            return;
        }
        let target = binding
            .subagent_address()
            .unwrap_or_else(|| session_id.clone());
        holds.insert(session_id, binding.retain_draft(&target));
    }

    /// Sessions a draft reference currently holds.
    pub fn draft_held_sessions(&self) -> Vec<String> {
        self.sessions
            .retained_session_ids()
            .into_iter()
            .filter(|id| self.sessions.retained_by_draft(id) > 0)
            .collect()
    }

    /// Write unload markers for the currently draft-held sessions.
    pub fn write_unload_marks_for_held_drafts(&self) {
        write_unload_marks(self.unload_marks.as_ref(), &self.draft_held_sessions());
    }

    /// A shell restore consumes stale reload-loss markers exactly once.
    pub fn take_unload_mark(&self, session_id: &str) -> bool {
        take_unload_mark(self.unload_marks.as_ref(), session_id)
    }

    /// Resident shell by session id, creating it through the retained binding.
    pub fn shell(&self, session_id: &str) -> Result<Arc<Mutex<dyn InputShellFace>>, String> {
        let binding = self.binding_or_error(session_id)?;
        Ok(self.shell_for(binding))
    }

    /// Submit empty input to retry a failed generation through the ordinary composer.
    pub fn retry(
        &self,
        session_id: &str,
        failure_seq: u64,
        conversation: &dyn ConversationAttachmentFace,
    ) -> Result<(), String> {
        let Some(binding) = self.sessions.binding(session_id) else {
            return Ok(());
        };
        if binding.conversation_continuation() != Some(failure_seq) {
            return Ok(());
        }
        let session = binding.snapshot();
        let shell = self.shell_for(binding);
        let input = shell.lock().expect("input shell poisoned").input_state();
        let inbox = self
            .sessions
            .binding(session_id)
            .and_then(|binding| binding.inbox())
            .unwrap_or_default();
        if !session.is_open_ordinary()
            || input.phase != InputPhase::Plain
            || !input.draft.trim().is_empty()
            || !input.attachment_ids.is_empty()
            || !inbox.next_turn.is_empty()
            || inbox.next_step.iter().any(HubQueuedMessage::is_user_source)
            || conversation.composer_block_present(session_id)
        {
            return Ok(());
        }
        shell.lock().expect("input shell poisoned").submit(
            InputSubmitMode::Queue,
            SubmissionClickSource::Click,
            true,
        );
        Ok(())
    }

    /// Query file intake without creating a session input.
    pub fn can_pick_files(&self, session_id: &str) -> bool {
        let Some(binding) = self.sessions.binding(session_id) else {
            return false;
        };
        self.shells
            .lock()
            .expect("input hub shells poisoned")
            .get(binding.session_id())
            .is_some_and(|shell| shell.lock().expect("input shell poisoned").can_pick_files())
    }

    /// Open the target composer's file dialog under its live intake policy.
    pub fn pick_files(&self, session_id: &str) {
        let Some(binding) = self.sessions.binding(session_id) else {
            return;
        };
        if let Some(shell) = self
            .shells
            .lock()
            .expect("input hub shells poisoned")
            .get(binding.session_id())
            .cloned()
        {
            shell.lock().expect("input shell poisoned").pick_files();
        }
    }

    /// Default sink: an empty composer uses the session's ordinary empty-prompt
    /// path; content/attachments use ConversationController.sendSession.
    pub async fn sink(
        &self,
        session_id: &str,
        text: &str,
        attachment_ids: &[DraftAttachmentId],
        mode: InputSubmitMode,
        session: &dyn PromptSessionFace,
        conversation: &dyn ConversationAttachmentFace,
    ) -> SubmitOutcome {
        if text.is_empty() && attachment_ids.is_empty() {
            return if session.prompt_empty(mode).await {
                SubmitOutcome::success()
            } else {
                SubmitOutcome {
                    kind: crate::units::u121a::contract_input::SubmitOutcomeKind::Error,
                    text: None,
                }
            };
        }
        conversation
            .send_session(session_id, text, attachment_ids, mode)
            .await
    }

    /// Submit every still-pending queued message through QueueDock Steer in
    /// FIFO request order. Agent convergence codes are silent no-ops; genuine
    /// failures surface as one composer notice.
    pub async fn steer_queue(
        &self,
        session: &dyn QueueSessionFace,
        inbox: Option<HubInboxSnapshot>,
        shell: Arc<Mutex<dyn InputShellFace>>,
        steer_failed_text: &str,
    ) {
        let queued = inbox.map(|inbox| inbox.next_turn).unwrap_or_default();
        if queued.is_empty() {
            return;
        }
        for item in queued {
            match session.update_queue(&item.id, QueueAction::Steer).await {
                Ok(()) => continue,
                Err(error)
                    if error.code == "session/steer-unavailable"
                        || error.code == "session/queue-item-not-found" =>
                {
                    return;
                }
                Err(_) => {
                    shell
                        .lock()
                        .expect("input shell poisoned")
                        .notify(NoticeLevel::Error, steer_failed_text);
                    return;
                }
            }
        }
    }

    /// Dispose one shell and release every browser-owned draft attachment it
    /// still holds. Scope teardown calls this exactly once.
    pub fn dispose_shell(&self, session_id: &str, conversation: &dyn ConversationAttachmentFace) {
        let shell = self
            .shells
            .lock()
            .expect("input hub shells poisoned")
            .remove(session_id);
        if let Some(handle) = self
            .draft_holds
            .lock()
            .expect("input draft holds poisoned")
            .remove(session_id)
        {
            handle.release();
        }
        if let Some(shell) = shell {
            let drafts = shell
                .lock()
                .expect("input shell poisoned")
                .dispose_attachments();
            for id in drafts {
                conversation.release_draft_attachment(&id);
            }
        }
    }
}

/// Exact scoped-event names routed by the hub. Native Cordis adapters use
/// these stable strings for their bail listeners.
pub const EVENT_INPUT_BEGIN_COMMAND: &str = "slash/input-begin-command";
pub const EVENT_INPUT_INSERT_REFERENCE: &str = "slash/input-insert-reference";
pub const EVENT_INPUT_CONSUME_TOKEN: &str = "slash/input-consume-token";
pub const EVENT_INPUT_INSERT_TEXT: &str = "slash/input-insert-text";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn draft_hold_requires_attachments_and_unremoved_session() {
        let mut input = InputState::default();
        assert!(!draft_needs_hold(&input, false));
        input.attachment_ids.push(DraftAttachmentId("a".into()));
        assert!(draft_needs_hold(&input, false));
        assert!(!draft_needs_hold(&input, true));
    }

    #[test]
    fn unload_marks_roundtrip_once() {
        let store = MemoryUnloadMarkStore::default();
        write_unload_marks(&store, &["s1".into()]);
        assert!(take_unload_mark(&store, "s1"));
        assert!(!take_unload_mark(&store, "s1"));
    }
}
