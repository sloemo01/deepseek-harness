//! Chat-owned native Slot contracts.
//!
//! The browser package expresses these contracts as TypeScript module augmentation.
//! Rust has no declaration merging, so this module exposes the same owner data,
//! injected capabilities, slot names, cardinality, and scope as typed values. Callback
//! objects are single-threaded (`Rc`) because GPUI embedders drive them on the UI
//! thread. Cross-lane object-layer types that do not exist yet are narrow documented
//! facades here; integration replaces the facades with the owning crates' types when
//! those lanes land, without changing Chat semantics.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use dsh_client_ui_conversation::units::u117a::{RenderEntry, UserTextFacts};
use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

use crate::units::u115a::model::{ChatNode, CommandNode, CompactionSummaryNode, TurnProcessSpec};
use crate::units::u115a::settings::{ChatPresentationPolicy, PerformanceUsageMode};
use crate::units::u120c::motion::FlowMotionRows;

pub type MessageId = String;
pub type SessionId = String;
pub type SessionSeq = u64;
pub type ToolCallId = String;
pub type AttachmentId = String;
pub type ImageVariantId = String;
pub type LocalBoxFuture<T> = Pin<Box<dyn Future<Output = T>>>;
pub type Action = Rc<dyn Fn()>;

/// Shared immutable source whose snapshot and subscriber identities are stable.
/// This is the native form of the browser object's bare observable-seat contract.
#[derive(Clone)]
pub struct ObservableSnapshot<T> {
    read: Rc<dyn Fn() -> T>,
    subscribe: Rc<dyn Fn(Rc<dyn Fn()>) -> Action>,
}

impl<T> ObservableSnapshot<T> {
    pub fn new(
        read: impl Fn() -> T + 'static,
        subscribe: impl Fn(Rc<dyn Fn()>) -> Action + 'static,
    ) -> Self {
        Self {
            read: Rc::new(read),
            subscribe: Rc::new(subscribe),
        }
    }

    pub fn read(&self) -> T {
        (self.read)()
    }

    /// Subscribe and receive the disposer exactly once per subscription.
    pub fn subscribe(&self, listener: Rc<dyn Fn()>) -> Action {
        (self.subscribe)(listener)
    }
}

impl<T: PartialEq> PartialEq for ObservableSnapshot<T> {
    fn eq(&self, _other: &Self) -> bool {
        // Source identity is intentionally opaque. Hosts must compare snapshots,
        // never derive equality from a fresh facade wrapper.
        false
    }
}

impl<T> std::fmt::Debug for ObservableSnapshot<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ObservableSnapshot(..)")
    }
}

/// Durable image reference mirrored from `dsh-attachment`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageAttachmentRef {
    pub attachment_id: AttachmentId,
    pub media_type: ImageMediaType,
    pub bytes: u64,
    pub width: u32,
    pub height: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_dimensions: Option<ImageDimensions>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageDimensions {
    pub width: u32,
    pub height: u32,
}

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

impl ImageMediaType {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Webp => "image/webp",
            Self::Gif => "image/gif",
        }
    }
}

/// Durable verbatim file reference mirrored from `dsh-attachment`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileAttachmentRef {
    pub attachment_id: AttachmentId,
    pub name: String,
    pub bytes: u64,
}

/// One durable image or caller-owned local preview, in source order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MessageImageSource {
    Attachment {
        attachment: ImageAttachmentRef,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        label: Option<String>,
    },
    Preview {
        preview: MessageImagePreview,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageImagePreview {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

/// Gateway-authorized durable-image loader with the optional synchronous cache read.
#[derive(Clone)]
pub struct MessageImageLoader {
    load: Rc<dyn Fn(ImageAttachmentRef) -> LocalBoxFuture<String>>,
    peek: Option<Rc<dyn Fn(&ImageAttachmentRef) -> Option<String>>>,
}

impl std::fmt::Debug for MessageImageLoader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("MessageImageLoader(..)")
    }
}

impl MessageImageLoader {
    pub fn new(
        load: impl Fn(ImageAttachmentRef) -> LocalBoxFuture<String> + 'static,
        peek: Option<impl Fn(&ImageAttachmentRef) -> Option<String> + 'static>,
    ) -> Self {
        Self {
            load: Rc::new(load),
            peek: peek
                .map(|peek| Rc::new(peek) as Rc<dyn Fn(&ImageAttachmentRef) -> Option<String>>),
        }
    }

    pub fn load(&self, attachment: ImageAttachmentRef) -> LocalBoxFuture<String> {
        (self.load)(attachment)
    }

    pub fn peek(&self, attachment: &ImageAttachmentRef) -> Option<String> {
        self.peek.as_ref().and_then(|peek| peek(attachment))
    }
}

/// Where in a file an open should land.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenFileOptions {
    /// 1-based line to reveal; absent = the file's beginning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
}

pub type OpenFile = Rc<dyn Fn(String, Option<OpenFileOptions>)>;
pub type OpenFileAsync = Rc<dyn Fn(String, Option<OpenFileOptions>) -> LocalBoxFuture<()>>;

/// Owner currency of the completed-Turn extension chain.
#[derive(Clone)]
pub struct TurnTailOwnerProps {
    pub turn: u32,
    pub seq: u64,
    pub open_file: Rc<dyn Fn(String)>,
}

/// Owner currency of finalized-assistant actions.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssistantActionOwnerProps {
    pub message_id: MessageId,
}

/// Stable quota failure codes retained in the Session log.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum QuotaNoticeCode {
    #[serde(rename = "QUOTA")]
    Quota,
    #[serde(rename = "ACCOUNT_QUOTA")]
    AccountQuota,
}

impl QuotaNoticeCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Quota => "QUOTA",
            Self::AccountQuota => "ACCOUNT_QUOTA",
        }
    }
}

/// The notice on display; `seq` keys remounts so a later notice restarts display.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotaNoticeState {
    pub code: QuotaNoticeCode,
    pub seq: u64,
}

/// Original and display-ready reasoning offered to the expanded body Slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReasoningBodyOwnerProps {
    pub raw_text: String,
    pub text: String,
    pub running: bool,
}

/// Localized Markdown controls; keys stay owned by the Markdown implementation lane.
pub type MarkdownLabels = BTreeMap<String, String>;

/// Session-independent original or derived display input to the content factory.
#[derive(Clone, Debug, PartialEq)]
pub struct ReasoningContentInput {
    pub text: String,
    pub running: bool,
    pub labels: Option<MarkdownLabels>,
}

/// Owner currency of one quota notice offered to the frame-wide chain.
#[derive(Clone)]
pub struct QuotaNoticeOwnerProps {
    pub code: QuotaNoticeCode,
    pub message: String,
    pub dismiss: Action,
    /// Acquire a hold. The returned release is idempotent and cannot clear another hold.
    pub keep_open: Rc<dyn Fn() -> Action>,
}

/// Quota notice host share: the notice on display and its dismissal.
#[derive(Clone)]
pub struct QuotaNoticeInjected {
    pub notice: ObservableSnapshot<Option<QuotaNoticeState>>,
    pub dismiss_notice: Action,
    pub keep_notice_open: Rc<dyn Fn() -> Action>,
}

/// Content source and optional host-verifiable identity for one dragged file.
/// Bytes stay outside this facade because native drag preparation belongs to the
/// file-drag lane; the enum preserves the exact source discrimination.
#[derive(Clone, Debug, PartialEq)]
pub enum FileDragSource {
    Blob {
        name: String,
        resource_address: Option<String>,
        bytes: Rc<[u8]>,
    },
    Url {
        name: String,
        resource_address: Option<String>,
        url: String,
    },
}

/// Prepared native/browser transfer operation.
pub trait PreparedFileDrag {
    /// Start the prepared transfer. `false` means native dragging has taken over.
    fn start(&mut self) -> bool;
    /// Release unused preparation resources.
    fn release(&mut self);
}

/// File preparation/failure callbacks owned by the file-drag plugin.
pub trait FileDragActions {
    fn prepare(&self, source: FileDragSource) -> LocalBoxFuture<Box<dyn PreparedFileDrag>>;
    fn report_failure(&self);
}

/// Browser gesture type mirrored for conversation text interactions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextInteractionTrigger {
    Selection,
    Contextmenu,
}

/// Synchronous text gesture. Reading text does not imply source-data offsets.
#[derive(Clone)]
pub struct TextInteractionGesture {
    pub trigger: TextInteractionTrigger,
    pub has_selection: bool,
    pub read_text: Rc<dyn Fn() -> Option<String>>,
    pub prevent_default: Action,
}

/// Area-local actions provided to the selected interaction plugin component.
#[derive(Clone)]
pub struct TextInteractionSurface {
    pub trigger: TextInteractionTrigger,
    pub dismiss: Action,
    pub read_text: Rc<dyn Fn() -> Option<String>>,
    pub clear_selection: Action,
}

/// One attachment in the original user-message display order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum UserContentAttachment {
    Image { image: MessageImageSource },
    File { file: FileAttachmentRef },
}

/// Prepared user contents without row identity, admission state, time, or actions.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct UserContentData {
    pub text: String,
    pub attachments: Vec<UserContentAttachment>,
    pub extra_blocks: Vec<Value>,
    pub reference_labels: Option<Vec<String>>,
}

/// Public content-rendering input; reference renderers own their injected actions.
#[derive(Clone)]
pub struct UserContentInput {
    pub content: UserContentData,
    pub load_image: MessageImageLoader,
    pub facts: UserTextFacts,
    pub interactive: bool,
    pub ellipsis: bool,
}

/// Shared presentation state for one Turn-process answer generation.
#[derive(Clone)]
pub struct TurnProcessOwnerProps {
    pub has_content: bool,
    pub spec: TurnProcessSpec,
    pub foldable: bool,
    pub open: bool,
    pub set_open: Rc<dyn Fn(bool)>,
}

/// Stable owner currency delivered to a keyed Chat renderer.
#[derive(Clone)]
pub struct ChatNodeOwnerProps {
    pub group_part: Option<String>,
    pub cwd: Option<String>,
    pub open_file: OpenFile,
    pub inspect_call: Option<Rc<dyn Fn(ToolCallId)>>,
    pub fork_at: Rc<dyn Fn(u64)>,
    pub load_image: MessageImageLoader,
    pub turn_process: Option<TurnProcessOwnerProps>,
}

/// Owner currency of the message-source decoration above one user bubble.
#[derive(Clone, Debug, PartialEq)]
pub struct UserBeforeOwnerProps {
    pub source: Value,
    pub kind: UserBeforeKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UserBeforeKind {
    User,
    Steering,
}

/// Full typed node owner payload used by native keyed renderers.
#[derive(Clone)]
pub struct ChatNodeViewProps {
    pub node: ChatNode,
    pub owner: ChatNodeOwnerProps,
}

/// Command-row owner share.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandRowOwnerProps {
    pub node: CommandNode,
    pub compaction: Option<CompactionSummaryNode>,
}

/// In-memory reader position resilient to transcript reflow.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatScrollPosition {
    pub anchor_key: String,
    pub anchor_top: f64,
    pub scroll_top: f64,
}

/// Pending echo image preview mirrored from the session controller contract.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingSubmissionImage {
    pub preview_url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum PendingSubmissionAttachment {
    Image { value: PendingSubmissionImage },
    File { value: FileAttachmentRef },
}

/// Client surface selected when a local submission begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PendingSubmissionPlacement {
    Transcript,
    Queued,
    Steering,
}

/// One local prompt-submission echo; memory-only, never durable session data.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingSubmission {
    pub request_id: String,
    pub placement: PendingSubmissionPlacement,
    pub time: u64,
    pub text: String,
    pub attachments: Vec<PendingSubmissionAttachment>,
}

/// One pending input beside a local echo. `Submission` is the client echo;
/// `InboxUserMessage` is the Host's durable next-step `UserMessage` in its JSON-safe
/// wire shape. The session-controller lane owns the full typed UserMessage projection.
#[derive(Clone, Debug, PartialEq)]
pub enum PendingInput {
    Submission(PendingSubmission),
    InboxUserMessage(Value),
}

/// Physical connection recovery state mirrored from `client/connection`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConnectionState {
    Connected,
    Disconnected,
    Connecting,
}

pub type ConnectionStateSource = ObservableSnapshot<Option<ConnectionState>>;

/// Turn-process facts surrounding one keyed node.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatTurnProcessPresentation {
    pub turn: u32,
    pub spec: TurnProcessSpec,
    pub turn_started: bool,
    pub turn_closed: bool,
    pub has_external_process: bool,
    pub has_non_reply_process: bool,
    pub has_interleaved_input: bool,
}

/// Stable observable for one Chat node key. The conversation projection lane can
/// replace `ChatNode` with its exact view-node subtype without changing the source identity contract.
pub type ChatNodeSource = ObservableSnapshot<Option<ChatNode>>;
pub type ChatNodeProcessSource = ObservableSnapshot<Option<ChatTurnProcessPresentation>>;

/// Keyed live readers resolved by the object layer and injected into the view.
#[derive(Clone)]
pub struct ChatViewKeyedHooks {
    pub chat_node: Rc<dyn Fn(String) -> ChatNodeSource>,
    pub chat_node_bottom: Rc<dyn Fn(String) -> ObservableSnapshot<bool>>,
    pub chat_node_process: Rc<dyn Fn(String) -> ChatNodeProcessSource>,
    /// Group snapshots are projection-owned. `Value` is the narrow migration facade for
    /// that lane's `GroupSnapshot<ConversationGroupData<'chat'>>` product.
    pub chat_group: Rc<dyn Fn(String) -> Option<ObservableSnapshot<Option<Value>>>>,
}

/// Shared presentation policy source for renderers that depend on work-details mode.
#[derive(Clone)]
pub struct PresentationInjected {
    pub presentation: ObservableSnapshot<ChatPresentationPolicy>,
}

/// Shared settings source for the performance row, composer, and turn tail.
#[derive(Clone)]
pub struct PerformanceUsageInjected {
    pub performance_usage: ObservableSnapshot<PerformanceUsageMode>,
}

/// Viewport capability supplied once for each rendered Chat flow.
pub struct ChatFlowHookContext {
    pub motion: Rc<dyn FlowMotionRows>,
}

/// Disclosure state/actions created for one keyed node instance.
pub struct Disclosure {
    pub expanded: bool,
    pub set_expanded: Rc<dyn Fn(bool)>,
    pub toggle: Action,
}

/// Ordered rows and reconciled local echoes rendered inside one Chat viewport.
#[derive(Clone)]
pub struct ChatFlowOwnerProps {
    pub entries: Vec<RenderEntry>,
    pub pending_inputs: Vec<PendingInput>,
    pub last_input_turn: Option<u32>,
    pub defer_collapse: bool,
    pub cwd: Option<String>,
    pub open_file: OpenFile,
    pub inspect_call: Option<Rc<dyn Fn(ToolCallId)>>,
    pub fork_at: Rc<dyn Fn(u64)>,
    pub load_image: MessageImageLoader,
}

/// Scroll persistence facade injected into the Chat view.
#[derive(Clone)]
pub struct ChatScrollStore {
    pub save: Rc<dyn Fn(Option<ChatScrollPosition>)>,
    pub read: Rc<dyn Fn() -> Option<ChatScrollPosition>>,
}

/// Business callbacks injected into the Chat view. Node source handles stay opaque
/// here because their owning snapshot lane is independently migrated.
#[derive(Clone)]
pub struct ChatViewInjected {
    pub file_drag: Rc<dyn FileDragActions>,
    pub resolve_file_path: Rc<dyn Fn(String) -> String>,
    pub dispatch_interaction: Rc<dyn Fn(TextInteractionGesture) -> Option<String>>,
    pub interaction_ids: ObservableSnapshot<Vec<String>>,
    pub presentation: ObservableSnapshot<ChatPresentationPolicy>,
    pub keyed_hooks: ChatViewKeyedHooks,
    pub open_external_link: Rc<dyn Fn(String)>,
    pub open_file: OpenFileAsync,
    pub load_older: Action,
    pub consume_older: Rc<dyn Fn() -> bool>,
    pub load_through: Rc<dyn Fn(SessionSeq) -> LocalBoxFuture<()>>,
    pub load_image: MessageImageLoader,
    pub chat_scroll: ChatScrollStore,
    pub fork_at: Rc<dyn Fn(u64)>,
}

/// Session-owned node sources shared with the flow, plus connection state. The running
/// clock pauses while the connection is not `connected`, matching the browser contract.
#[derive(Clone)]
pub struct ChatFlowDataInjected {
    pub keyed_hooks: ChatViewKeyedHooks,
    pub presentation: ObservableSnapshot<ChatPresentationPolicy>,
    pub connection_state: ConnectionStateSource,
}

/// Native slot cardinality mirroring the browser SlotMap declarations.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatSlotKind {
    Single,
    Keyed,
    Chain,
    List,
    Hoc,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatSlotScope {
    Root,
    Session,
}

/// Static declaration of one Chat-owned extension position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChatSlotDeclaration {
    pub name: &'static str,
    pub kind: ChatSlotKind,
    pub scope: ChatSlotScope,
}

pub const CONVERSATION_CHAT_TEXT_INTERACTION: ChatSlotDeclaration = ChatSlotDeclaration {
    name: "conversation.chat.text-interaction",
    kind: ChatSlotKind::Keyed,
    scope: ChatSlotScope::Session,
};
pub const CONVERSATION_CHAT_MARKDOWN_FENCE: ChatSlotDeclaration = ChatSlotDeclaration {
    name: "conversation.chat.markdown.fence",
    kind: ChatSlotKind::Hoc,
    scope: ChatSlotScope::Session,
};
pub const CONVERSATION_CHAT_ASIDE: ChatSlotDeclaration = ChatSlotDeclaration {
    name: "conversation.chat.aside",
    kind: ChatSlotKind::Single,
    scope: ChatSlotScope::Session,
};
pub const CONVERSATION_CHAT_FLOW: ChatSlotDeclaration = ChatSlotDeclaration {
    name: "conversation.chat.flow",
    kind: ChatSlotKind::Single,
    scope: ChatSlotScope::Session,
};
pub const CONVERSATION_CHAT_NODE: ChatSlotDeclaration = ChatSlotDeclaration {
    name: "conversation.chat.node",
    kind: ChatSlotKind::Keyed,
    scope: ChatSlotScope::Session,
};
pub const CONVERSATION_CHAT_USER_BEFORE: ChatSlotDeclaration = ChatSlotDeclaration {
    name: "conversation.chat.user.before",
    kind: ChatSlotKind::Chain,
    scope: ChatSlotScope::Session,
};
pub const CONVERSATION_CHAT_MESSAGE_IMAGES: ChatSlotDeclaration = ChatSlotDeclaration {
    name: "conversation.chat.message.images",
    kind: ChatSlotKind::Single,
    scope: ChatSlotScope::Session,
};
pub const CONVERSATION_CHAT_USER_IMAGES: ChatSlotDeclaration = ChatSlotDeclaration {
    name: "conversation.chat.user.images",
    kind: ChatSlotKind::Single,
    scope: ChatSlotScope::Session,
};
pub const CONVERSATION_CHAT_COMMANDVIEW: ChatSlotDeclaration = ChatSlotDeclaration {
    name: "conversation.chat.commandview",
    kind: ChatSlotKind::Keyed,
    scope: ChatSlotScope::Session,
};
pub const CONVERSATION_CHAT_REASONING_BODY: ChatSlotDeclaration = ChatSlotDeclaration {
    name: "conversation.chat.reasoning.body",
    kind: ChatSlotKind::Single,
    scope: ChatSlotScope::Session,
};
pub const CONVERSATION_CHAT_TURN_TAIL: ChatSlotDeclaration = ChatSlotDeclaration {
    name: "conversation.chat.turnTail",
    kind: ChatSlotKind::List,
    scope: ChatSlotScope::Session,
};
pub const CONVERSATION_CHAT_ASSISTANT_ACTIONS: ChatSlotDeclaration = ChatSlotDeclaration {
    name: "conversation.chat.assistant-actions",
    kind: ChatSlotKind::List,
    scope: ChatSlotScope::Session,
};
pub const SHELL_QUOTA_NOTICE: ChatSlotDeclaration = ChatSlotDeclaration {
    name: "shell.quota-notice",
    kind: ChatSlotKind::Chain,
    scope: ChatSlotScope::Root,
};

/// Reusable factory declarations (`SlotFactoryMap` in the browser contract).
pub const CONVERSATION_CHAT_USER_CONTENT: &str = "conversation.chat.user.content";
pub const CONVERSATION_CHAT_REASONING_CONTENT: &str = "conversation.chat.reasoning.content";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_declarations_keep_wire_names_scopes_and_cardinality() {
        assert_eq!(CONVERSATION_CHAT_FLOW.name, "conversation.chat.flow");
        assert_eq!(CONVERSATION_CHAT_FLOW.kind, ChatSlotKind::Single);
        assert_eq!(CONVERSATION_CHAT_NODE.kind, ChatSlotKind::Keyed);
        assert_eq!(CONVERSATION_CHAT_USER_BEFORE.kind, ChatSlotKind::Chain);
        assert_eq!(SHELL_QUOTA_NOTICE.scope, ChatSlotScope::Root);
        assert_eq!(
            CONVERSATION_CHAT_TURN_TAIL.name,
            "conversation.chat.turnTail"
        );
    }

    #[test]
    fn quota_notice_code_uses_stable_session_log_strings() {
        assert_eq!(QuotaNoticeCode::Quota.as_str(), "QUOTA");
        assert_eq!(QuotaNoticeCode::AccountQuota.as_str(), "ACCOUNT_QUOTA");
        assert_eq!(
            dsh_prelude::serde_json::to_string(&QuotaNoticeCode::AccountQuota).unwrap(),
            "\"ACCOUNT_QUOTA\""
        );
    }
}
