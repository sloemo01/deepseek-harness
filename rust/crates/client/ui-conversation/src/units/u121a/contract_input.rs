//! Input-machine contracts (`contract/input.ts`).
//!
//! The Rust port keeps asynchronous command submission as an explicit closure
//! on the claim while sharing the editor-coordinate and UTF-16 types with the
//! already migrated draft-editor contract.

use std::sync::Arc;

use dsh_prelude::async_trait;
use dsh_prelude::futures::future::BoxFuture;
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_ui_prelude::serde_json::Value;

use crate::units::u117a::draft_editor::{
    ArbitrateKey, ArbitrateOutcome, DraftQuote, Occurrence, ReferenceInsert, TokenSpan,
};
use crate::units::u117a::input_machine::{AbortSignal, InputSubmitMode, MessageSubmission};

pub use crate::units::u117a::input_machine::DraftAttachmentId;

/// Attachment payload passed to a claimed command submission.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SubmitAttachment {
    Image {
        #[serde(rename = "mediaType")]
        media_type: ImageMediaType,
        data: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    File {
        #[serde(rename = "receiptId")]
        receipt_id: String,
    },
}

/// Image media types accepted by the host message contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImageMediaType {
    #[serde(rename = "image/png")]
    Png,
    #[serde(rename = "image/jpeg")]
    Jpeg,
    #[serde(rename = "image/webp")]
    Webp,
    #[serde(rename = "image/gif")]
    Gif,
}

/// Command serialization result for one ordered attachment draft.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DraftAttachmentSerializationResult {
    pub attachments: Vec<SubmitAttachment>,
}

/// Settled result of a command or default composer submission.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubmitOutcome {
    pub kind: SubmitOutcomeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SubmitOutcomeKind {
    Success,
    Error,
}

impl SubmitOutcome {
    pub fn success() -> Self {
        Self {
            kind: SubmitOutcomeKind::Success,
            text: None,
        }
    }

    pub fn error(text: impl Into<String>) -> Self {
        Self {
            kind: SubmitOutcomeKind::Error,
            text: Some(text.into()),
        }
    }
}

/// Asynchronous command submission closure. The context is a cloneable native
/// Cordis handle; ownership and cancellation remain session-scoped.
pub type CommandSubmit = Arc<
    dyn Fn(String, dsh_cordis::Context, Vec<SubmitAttachment>) -> BoxFuture<'static, SubmitOutcome>
        + Send
        + Sync,
>;

/// Command-mode credential supplied by one input-trigger source.
#[derive(Clone)]
pub struct CommandClaim {
    /// Catalog command name without the leading slash.
    pub name: String,
    /// Command spelling followed by its argument separator.
    pub token: String,
    pub hint: Option<String>,
    pub attachments: Option<bool>,
    pub submit: CommandSubmit,
}

impl CommandClaim {
    pub fn new(name: impl Into<String>, token: impl Into<String>, submit: CommandSubmit) -> Self {
        Self {
            name: name.into(),
            token: token.into(),
            hint: None,
            attachments: None,
            submit,
        }
    }

    /// Data-only claim snapshot used by the pure submit machine.
    pub fn machine_claim(&self) -> crate::units::u117a::input_machine::CommandClaim {
        crate::units::u117a::input_machine::CommandClaim {
            name: self.name.clone(),
            token: self.token.clone(),
            hint: self.hint.clone(),
            attachments: self.attachments,
        }
    }
}

impl std::fmt::Debug for CommandClaim {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CommandClaim")
            .field("name", &self.name)
            .field("token", &self.token)
            .field("hint", &self.hint)
            .field("attachments", &self.attachments)
            .finish_non_exhaustive()
    }
}

impl PartialEq for CommandClaim {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
            && self.token == other.token
            && self.hint == other.hint
            && self.attachments == other.attachments
            && Arc::ptr_eq(&self.submit, &other.submit)
    }
}

/// Result of trigger-source adjudication.
#[derive(Clone, Debug, PartialEq)]
pub enum PickOutcome {
    Claim { claim: CommandClaim },
    Insert { insert: ReferenceInsert },
    Text { text: String, continue_: bool },
    Handled,
}

/// Scoped request to enter command mode.
#[derive(Clone, Debug, PartialEq)]
pub struct BeginCommandRequest {
    pub claim: CommandClaim,
    pub span: TokenSpan,
}

/// Scoped request to insert a structured reference.
#[derive(Clone, Debug, PartialEq)]
pub struct InsertReferenceRequest {
    pub reference: ReferenceInsert,
    pub span: TokenSpan,
}

/// Scoped request to consume a command token after business settlement.
#[derive(Clone, Debug, PartialEq)]
pub struct ConsumeTokenRequest {
    pub guard: ConsumeTokenGuard,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ConsumeTokenGuard {
    Span { span: TokenSpan },
    BareToken { token: String },
}

/// Scoped request to insert ordinary completion text.
#[derive(Clone, Debug, PartialEq)]
pub struct InsertTextRequest {
    pub text: String,
    pub span: TokenSpan,
    pub continue_: bool,
}

/// Trigger hit used to open one source programmatically.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum InputTriggerKind {
    #[serde(rename = "/")]
    Slash,
    #[serde(rename = "@")]
    At,
}

impl InputTriggerKind {
    pub fn as_char(self) -> char {
        match self {
            Self::Slash => '/',
            Self::At => '@',
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InputTriggerPosition {
    Leading,
    Inline,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InputTriggerHit {
    pub trigger: InputTriggerKind,
    pub query: String,
    pub quoted: bool,
    pub position: InputTriggerPosition,
    pub span: TokenSpan,
}

/// Structural per-session trigger provider consumed by the input shell.
#[async_trait]
pub trait InputTriggerController: Send + Sync {
    fn track(&self, draft: &str, caret: usize, guard: InputGuardTier, draft_rev: u64);
    fn arbitrate(&self, key: ArbitrateKey, composing: bool) -> ArbitrateOutcome;
    fn on_space(&self) -> bool;
    async fn serialize_reference(
        &self,
        source: &str,
        reference: &str,
        signal: AbortSignal,
    ) -> Result<String, String>;
    async fn adjudicate(
        &self,
        line: &str,
        signal: AbortSignal,
        attachments: usize,
    ) -> Result<Option<PickOutcome>, String>;
    async fn resolve_claim(
        &self,
        token: &str,
        signal: AbortSignal,
    ) -> Result<Option<CommandClaim>, String>;
    fn open_reference(&self, source: Option<&str>, reference: &ReferenceInsert) -> bool;
    fn toggle_source(&self, source: &str, hit: InputTriggerHit);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InputGuardTier {
    Plain,
    Claimed,
    Frozen,
}

/// Scoped event application verbs. The boolean answer is the bail value.
pub trait InputTarget: Send {
    fn begin_command(&mut self, claim: CommandClaim, span: TokenSpan) -> bool;
    fn insert_reference(&mut self, reference: ReferenceInsert, span: TokenSpan) -> bool;
}

/// Per-session input facade owned by the conversation wiring layer.
pub trait SessionInput: InputTarget {
    fn insert_quote(
        &mut self,
        text: &str,
        summary: Option<crate::units::u117a::draft_editor::QuoteSummary>,
    ) -> bool;
    fn set_draft(&mut self, text: &str);
    fn add_attachments(&mut self, ids: &[DraftAttachmentId]) -> bool;
    fn add_references(&mut self, references: &[ReferenceInsert]) -> bool;
    fn can_insert_references(&self) -> bool;
    fn remove_attachment(&mut self, id: &DraftAttachmentId) -> bool;
    fn prune_attachments(&mut self, ids: &[DraftAttachmentId]);
    fn submit(&mut self, mode: InputSubmitMode, source: Option<SubmissionClickSource>);
    fn notify(&mut self, level: NoticeLevel, text: &str);
    fn focus(&mut self);
    fn state(&self) -> InputState;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmissionClickSource {
    Click,
    Enter,
}

/// Initial text for a target session; attachments remain under their owner.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DraftInitializationOptions {
    pub prompt: Option<String>,
    pub clear_previous_draft: Option<bool>,
    pub when_draft_exists: Option<DraftExistsBehavior>,
}

impl DraftInitializationOptions {
    pub fn behavior(&self) -> DraftExistsBehavior {
        self.when_draft_exists
            .unwrap_or(if self.clear_previous_draft == Some(true) {
                DraftExistsBehavior::Replace
            } else {
                DraftExistsBehavior::Keep
            })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DraftExistsBehavior {
    Replace,
    Append,
    Keep,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DraftInitializationResult {
    Applied,
    Preserved,
    Blocked,
}

/// Stable public callback face provided to session-scope slot components.
pub trait InputActions: Send {
    fn insert_quote(
        &mut self,
        text: &str,
        summary: Option<crate::units::u117a::draft_editor::QuoteSummary>,
    ) -> bool;
    fn capture_insertion(&self) -> TokenSpan;
    fn insert_text(&mut self, text: &str, span: TokenSpan) -> bool;
    fn set_draft(&mut self, text: &str);
    fn persist_draft(&mut self);
    fn add_attachments(&mut self, ids: &[DraftAttachmentId]) -> bool;
    fn remove_attachment(&mut self, id: &DraftAttachmentId);
    fn prune_attachments(&mut self, ids: &[DraftAttachmentId]);
    fn submit(&mut self);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NoticeLevel {
    Info,
    Error,
}

/// One surfaced notice; `seq` keys re-rendering of repeats.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputNotice {
    pub level: NoticeLevel,
    pub text: String,
    pub seq: u64,
}

/// Published input state (the per-session currency).
#[derive(Clone, Debug, PartialEq)]
pub struct InputState {
    pub draft: String,
    pub attachment_ids: Vec<DraftAttachmentId>,
    pub draft_rev: u64,
    pub phase: InputPhase,
    pub claim: Option<InputClaimSnapshot>,
    pub occurrences: Vec<Occurrence>,
    /// Inbox `next-turn` rows. Their durable shape is owned by the agent inbox
    /// projection and remains JSON at this contract boundary.
    pub queue: Vec<Value>,
}

impl Default for InputState {
    fn default() -> Self {
        Self {
            draft: String::new(),
            attachment_ids: Vec::new(),
            draft_rev: 0,
            phase: InputPhase::Plain,
            claim: None,
            occurrences: Vec::new(),
            queue: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InputPhase {
    #[default]
    Plain,
    Adjudicating,
    Claimed,
    Submitting,
    Sending,
}

/// Claim data published while claimed/submitting. The submit closure is
/// intentionally withheld, mirroring the TypeScript state projection.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputClaimSnapshot {
    pub name: String,
    pub token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachments: Option<bool>,
}

impl From<&CommandClaim> for InputClaimSnapshot {
    fn from(claim: &CommandClaim) -> Self {
        Self {
            name: claim.name.clone(),
            token: claim.token.clone(),
            hint: claim.hint.clone(),
            attachments: claim.attachments,
        }
    }
}

/// One in-flight submission attempt. `seq` is the only identity concept.
#[derive(Clone, Debug, PartialEq)]
pub struct SubmitAttempt {
    pub seq: u64,
    pub signal: AbortSignal,
    pub draft_snapshot: String,
    pub occurrences: Vec<Occurrence>,
    pub quotes: Vec<DraftQuote>,
    pub attachment_ids: Vec<DraftAttachmentId>,
    pub mode: InputSubmitMode,
    pub submission: Option<MessageSubmission>,
}

/// Submit-machine input events (the machine's single write path).
#[derive(Clone, Debug, PartialEq)]
pub enum InputEvent {
    DraftChanged {
        command: Option<CommandClaim>,
    },
    Claim {
        claim: CommandClaim,
    },
    Enter {
        allow_empty: bool,
        mode: InputSubmitMode,
        draft: String,
        occurrences: Vec<Occurrence>,
        quotes: Vec<DraftQuote>,
        attachment_ids: Vec<DraftAttachmentId>,
        submission: Option<MessageSubmission>,
    },
    Adjudicated {
        attempt: SubmitAttempt,
        outcome: Option<PickOutcome>,
    },
    AdjudicationFailed {
        attempt: SubmitAttempt,
        message: String,
    },
    SubmitSettled {
        attempt: SubmitAttempt,
        ok: bool,
        command: Option<CommandClaim>,
        outcome: Option<SubmitOutcome>,
        message: Option<String>,
    },
    SinkSettled {
        attempt: SubmitAttempt,
        ok: bool,
        outcome: Option<SubmitOutcome>,
        message: Option<String>,
    },
    Release,
}

/// Submit-machine output effects executed by the session input shell.
#[derive(Clone, Debug, PartialEq)]
pub enum InputEffect {
    Adjudicate {
        attempt: SubmitAttempt,
        draft: String,
    },
    BeginSubmit {
        attempt: SubmitAttempt,
        claim: CommandClaim,
        args: String,
    },
    DefaultSink {
        attempt: SubmitAttempt,
        draft: String,
        mode: InputSubmitMode,
    },
    Notice {
        level: NoticeLevel,
        text: String,
    },
    CommitDraft {
        retain_suffix_of: Option<String>,
    },
}
