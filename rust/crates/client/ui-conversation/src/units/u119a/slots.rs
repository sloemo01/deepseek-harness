//! Target-neutral Conversation slot declarations and owner data contracts.
//!
//! The TypeScript file expresses these contracts through declaration merging
//! into the client slot framework.  Native GPUI does not use TypeScript type
//! augmentation, so this module exposes the same information as serializable
//! owner payloads plus a deterministic slot catalog.  Render adapters consume
//! the catalog to authorize child slots; business logic uses the payload types
//! without depending on GPUI.

use std::collections::BTreeMap;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;

pub type SessionId = String;
pub type SessionSeq = u64;
pub type WorkspaceId = String;
pub type DraftAttachmentId = String;
pub type FileUploadReceiptId = String;
pub type MessageId = String;

/// Native representation of the browser `File` values carried by draft
/// attachments.  Bytes are retained so inline-image submission never needs a
/// browser or object-url runtime.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftFile {
    pub name: String,
    #[serde(rename = "type", default)]
    pub media_type: String,
    #[serde(default)]
    pub bytes: Vec<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_modified: Option<i64>,
}

impl DraftFile {
    pub fn new(
        name: impl Into<String>,
        media_type: impl Into<String>,
        bytes: impl Into<Vec<u8>>,
    ) -> Self {
        Self {
            name: name.into(),
            media_type: media_type.into(),
            bytes: bytes.into(),
            last_modified: None,
        }
    }

    pub fn size(&self) -> usize {
        self.bytes.len()
    }
}

/// Browser-owned image draft descriptor.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComposerImageAttachment {
    pub id: DraftAttachmentId,
    pub file: DraftFile,
    #[serde(rename = "previewUrl")]
    pub preview_url: String,
    /// Intrinsic pixel width, filled asynchronously by the intake header probe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// Intrinsic pixel height, filled asynchronously by the intake header probe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

/// Browser-owned generic file whose bytes upload when picked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComposerFileAttachment {
    pub id: DraftAttachmentId,
    pub file: DraftFile,
}

/// Browser-owned draft attachment that has not crossed the durable Host boundary.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum ComposerAttachment {
    Image(ComposerImageAttachment),
    File(ComposerFileAttachment),
}

impl ComposerAttachment {
    pub fn id(&self) -> &str {
        match self {
            Self::Image(attachment) => &attachment.id,
            Self::File(attachment) => &attachment.id,
        }
    }

    pub fn file(&self) -> &DraftFile {
        match self {
            Self::Image(attachment) => &attachment.file,
            Self::File(attachment) => &attachment.file,
        }
    }

    pub fn is_image(&self) -> bool {
        matches!(self, Self::Image(_))
    }
}

/// Durable file reference returned by upload admission.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileAttachmentRef {
    #[serde(rename = "attachmentId")]
    pub attachment_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub bytes: u64,
}

/// Raster image media types accepted by the Host.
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

/// Durable image reference returned by upload admission.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageAttachmentRef {
    #[serde(rename = "attachmentId")]
    pub attachment_id: String,
    #[serde(rename = "mediaType")]
    pub media_type: ImageMediaType,
    pub bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

/// Upload lifecycle of one draft that uploads when it is added.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase")]
pub enum DraftFileUpload {
    Uploading {
        loaded: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        total: Option<u64>,
    },
    Ready {
        #[serde(rename = "receiptId")]
        receipt_id: FileUploadReceiptId,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        file: Option<FileAttachmentRef>,
    },
    Error {
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
}

impl DraftFileUpload {
    pub fn ready_receipt(&self) -> Option<&str> {
        match self {
            Self::Ready { receipt_id, .. } => Some(receipt_id),
            _ => None,
        }
    }
}

/// Per-draft upload states keyed by draft attachment id.
pub type DraftFileUploads = BTreeMap<DraftAttachmentId, DraftFileUpload>;

/// Display-ready attachment-drop limits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DropLimits {
    pub count: u32,
    pub size: String,
}

/// Input state handed to the optional attachment presentation plugin.
/// Callback behavior is injected by the native render adapter; this struct is
/// the JSON-compatible owner share exactly as the web contract defines it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComposerAttachmentsOwnerProps {
    pub attachments: Vec<ComposerAttachment>,
    #[serde(rename = "canAcceptDrop")]
    pub can_accept_drop: bool,
    pub uploads: DraftFileUploads,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drop_limits: Option<DropLimits>,
}

/// Durable admitted image plus a presentation-only label.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AttachmentMessageImage {
    pub attachment: ImageAttachmentRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

/// Browser-owned submission-echo image preview.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PreviewMessageImage {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

/// One image inside a message record.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MessageImageSource {
    Attachment(AttachmentMessageImage),
    Preview { preview: PreviewMessageImage },
}

/// Horizontal placement of a message image group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MessageImageAlign {
    Start,
    End,
}

/// Message image group handed to the optional attachment presentation plugin.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MessageImagesOwnerProps {
    pub images: Vec<MessageImageSource>,
    pub align: MessageImageAlign,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compact: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<bool>,
}

/// Lightbox labels forwarded to image preview chrome.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageLightboxLabels {
    pub close: String,
    pub download: String,
    pub zoom_in: String,
    pub zoom_out: String,
}

/// Message-image strings resolved from the owner locale namespace.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageImageLabels {
    pub image: String,
    pub open: String,
    /// Template used for the accessible named-image label; `{label}` is substituted.
    #[serde(rename = "openNamed")]
    pub open_named: String,
    pub loading: String,
    #[serde(rename = "loadFailed")]
    pub load_failed: String,
    pub lightbox: ImageLightboxLabels,
}

impl MessageImageLabels {
    pub fn open_named(&self, label: &str) -> String {
        self.open_named.replace("{label}", label)
    }
}

/// Root-scoped image gallery input with optional caller copy.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MessageImagesContentInput {
    #[serde(flatten)]
    pub owner: MessageImagesOwnerProps,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<MessageImageLabels>,
}

/// Transform inputs and independently controlled rendering behavior.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UserTextInput {
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interactive: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ellipsis: Option<bool>,
}

/// JSON-only owner data common to every business text node.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserTextNodeOwnerProps {
    pub raw: String,
    pub interactive: bool,
}

/// Owner share of the optional lineage renderer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationHeaderLineageOwnerProps {
    #[serde(rename = "lineageSessionId")]
    pub lineage_session_id: SessionId,
    #[serde(rename = "displayTitle")]
    pub display_title: String,
    /// Whether an ancestor-title navigation callback was supplied.
    #[serde(default)]
    pub can_open_title: bool,
}

/// Point-in-time owner values for composer extension entries.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InputZone {
    pub session: Value,
    pub input: Value,
}

/// Conversation View owner values.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConvViewOwnerProps {
    #[serde(default)]
    pub can_inspect_call: bool,
    #[serde(default)]
    pub view_request: Option<Value>,
}

/// One customizable View tab listed in the More menu.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationViewActionEntry {
    pub id: String,
    pub label: String,
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<bool>,
}

/// Owner share of the View tab row's More menu rows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationViewActionsOwnerProps {
    pub entries: Vec<ConversationViewActionEntry>,
}

/// Owner share of the resident composer bar.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComposerBarOwnerProps {
    pub variant: ComposerBarVariant,
    pub occurrence: ConversationOccurrence,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked: Option<ComposerBlockReason>,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub workspace_picker_open: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ComposerBarVariant {
    Hero,
    Composer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConversationOccurrence {
    Main,
    Embedded,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposerBlockReason {
    pub reason: String,
}

/// Owner share common to named plan, permission, and model controls.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputControlOwnerProps {
    pub locked: bool,
}

/// Owner share of toolbar activity entries.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputActivityOwnerProps {
    pub locked: bool,
}

/// Owner data for the built-in editor's placeholder selectors.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputPlaceholderOwnerProps {
    #[serde(rename = "sessionId")]
    pub session_id: SessionId,
}

/// Owner values used to elect a composer takeover.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ComposerChainProps {
    #[serde(rename = "sessionId")]
    pub session_id: Option<SessionId>,
    pub session: Option<Value>,
    #[serde(rename = "pendingInteraction")]
    pub pending_interaction: Option<Value>,
}

/// Conversation state exposed to scroll-body frame layers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeroFrameOwnerProps {
    pub hero: bool,
}

/// Brand-mark presentation selected by the blank home.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeroBrandMarkOwnerProps {
    pub size: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub class_name: Option<String>,
}

/// Inputs shared by main and embedded Conversation content occurrences.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ConversationContentInputProps {
    pub variant: ConversationOccurrence,
    pub phase: ConversationPhase,
    pub hero: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headline: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConversationPhase {
    Settling,
    Hero,
    Active,
}

/// Values passed from shared content to occurrence-selected width controls.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConversationWidthControlsInputProps {
    #[serde(default)]
    pub container_mounted: bool,
    pub phase: ConversationPhase,
}

/// Owner share common to blank-session Workspace pickers.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EmptyWorkspaceOwnerProps {
    pub open: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_id: Option<WorkspaceId>,
}

/// Slot kind values of the client slot framework.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SlotKind {
    Single,
    List,
    Chain,
    Keyed,
    Hoc,
}

/// Slot scope values of the client slot framework.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SlotScope {
    Root,
    Session,
    SessionMaybe,
}

/// Target-neutral declaration of one slot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SlotDeclaration {
    pub name: &'static str,
    pub kind: SlotKind,
    pub scope: SlotScope,
    #[serde(default)]
    pub inline: bool,
}

const fn slot(name: &'static str, kind: SlotKind, scope: SlotScope) -> SlotDeclaration {
    SlotDeclaration {
        name,
        kind,
        scope,
        inline: false,
    }
}

const fn inline_slot(name: &'static str, kind: SlotKind, scope: SlotScope) -> SlotDeclaration {
    SlotDeclaration {
        name,
        kind,
        scope,
        inline: true,
    }
}

/// Every `SlotMap` entry declared by the TypeScript contract, in source order.
pub const CONVERSATION_SLOT_DECLARATIONS: &[SlotDeclaration] = &[
    inline_slot(
        "conversation.user.text.node",
        SlotKind::Keyed,
        SlotScope::Session,
    ),
    slot(
        "main.conversation",
        SlotKind::Single,
        SlotScope::SessionMaybe,
    ),
    slot("conversation.session", SlotKind::Single, SlotScope::Session),
    slot(
        "conversation.header",
        SlotKind::Single,
        SlotScope::SessionMaybe,
    ),
    slot(
        "conversation.session.header",
        SlotKind::Single,
        SlotScope::Session,
    ),
    slot(
        "conversation.session.header.lineage",
        SlotKind::Single,
        SlotScope::Session,
    ),
    slot(
        "conversation.session.header.actions",
        SlotKind::List,
        SlotScope::Session,
    ),
    slot(
        "conversation.session.header.utilities",
        SlotKind::List,
        SlotScope::Session,
    ),
    slot(
        "conversation.header.leading",
        SlotKind::Single,
        SlotScope::Root,
    ),
    slot(
        "conversation.session.header.corner",
        SlotKind::Single,
        SlotScope::Session,
    ),
    slot(
        "conversation.session.header.views.actions",
        SlotKind::List,
        SlotScope::Root,
    ),
    slot("conversation.view", SlotKind::List, SlotScope::Session),
    slot("conversation.composer", SlotKind::Chain, SlotScope::Session),
    slot(
        "conversation.hero.workspace",
        SlotKind::Single,
        SlotScope::Root,
    ),
    slot("conversation.hero.frame", SlotKind::Hoc, SlotScope::Root),
    slot(
        "conversation.hero.brand.mark",
        SlotKind::Single,
        SlotScope::Root,
    ),
    slot(
        "conversation.hero.agentPreset",
        SlotKind::Single,
        SlotScope::SessionMaybe,
    ),
    slot(
        "conversation.hero.options",
        SlotKind::List,
        SlotScope::Session,
    ),
    slot(
        "conversation.input.dock",
        SlotKind::List,
        SlotScope::Session,
    ),
    slot(
        "conversation.input.overlay",
        SlotKind::List,
        SlotScope::Session,
    ),
    slot(
        "conversation.composer.dock",
        SlotKind::List,
        SlotScope::Session,
    ),
    slot(
        "conversation.input.left",
        SlotKind::List,
        SlotScope::Session,
    ),
    slot(
        "conversation.input.right",
        SlotKind::List,
        SlotScope::Session,
    ),
    slot(
        "conversation.input.activity",
        SlotKind::Single,
        SlotScope::Session,
    ),
    slot(
        "conversation.composer.bar",
        SlotKind::Single,
        SlotScope::SessionMaybe,
    ),
    inline_slot(
        "conversation.input.placeholder",
        SlotKind::Chain,
        SlotScope::Session,
    ),
    slot(
        "conversation.input.attachments",
        SlotKind::Single,
        SlotScope::SessionMaybe,
    ),
    slot(
        "conversation.input.plan",
        SlotKind::Single,
        SlotScope::Session,
    ),
    slot(
        "conversation.input.permission",
        SlotKind::Single,
        SlotScope::Session,
    ),
    slot(
        "conversation.input.model",
        SlotKind::Single,
        SlotScope::Session,
    ),
];

/// Child slots common to composer bars.  Key order is the source object order.
pub const BASE_COMPOSER_CHILDREN: &[SlotDeclaration] = &[
    slot(
        "conversation.input.attachments",
        SlotKind::Single,
        SlotScope::SessionMaybe,
    ),
    slot(
        "conversation.input.overlay",
        SlotKind::List,
        SlotScope::Session,
    ),
    slot(
        "conversation.input.permission",
        SlotKind::Single,
        SlotScope::Session,
    ),
    slot(
        "conversation.input.left",
        SlotKind::List,
        SlotScope::Session,
    ),
    slot(
        "conversation.input.plan",
        SlotKind::Single,
        SlotScope::Session,
    ),
    slot(
        "conversation.input.right",
        SlotKind::List,
        SlotScope::Session,
    ),
    slot(
        "conversation.input.model",
        SlotKind::Single,
        SlotScope::Session,
    ),
    slot(
        "conversation.input.activity",
        SlotKind::Single,
        SlotScope::Session,
    ),
    slot(
        "conversation.composer.dock",
        SlotKind::List,
        SlotScope::Session,
    ),
];

/// Child slots owned by the built-in input bar (`inputBarChildren`).
pub const INPUT_BAR_CHILDREN: &[SlotDeclaration] = &[
    slot(
        "conversation.input.attachments",
        SlotKind::Single,
        SlotScope::SessionMaybe,
    ),
    slot(
        "conversation.input.overlay",
        SlotKind::List,
        SlotScope::Session,
    ),
    slot(
        "conversation.input.permission",
        SlotKind::Single,
        SlotScope::Session,
    ),
    slot(
        "conversation.input.left",
        SlotKind::List,
        SlotScope::Session,
    ),
    slot(
        "conversation.input.plan",
        SlotKind::Single,
        SlotScope::Session,
    ),
    slot(
        "conversation.input.right",
        SlotKind::List,
        SlotScope::Session,
    ),
    slot(
        "conversation.input.model",
        SlotKind::Single,
        SlotScope::Session,
    ),
    slot(
        "conversation.input.activity",
        SlotKind::Single,
        SlotScope::Session,
    ),
    slot(
        "conversation.composer.dock",
        SlotKind::List,
        SlotScope::Session,
    ),
    inline_slot(
        "conversation.input.placeholder",
        SlotKind::Chain,
        SlotScope::Session,
    ),
];

/// Factory declaration for the reusable user-text parser/renderer.
pub const USER_TEXT_FACTORY_CHILDREN: &[SlotDeclaration] = &[inline_slot(
    "conversation.user.text.node",
    SlotKind::Keyed,
    SlotScope::Session,
)];

/// Factory declaration for reusable Conversation content.
pub const CONVERSATION_CONTENT_FACTORY_CHILDREN: &[SlotDeclaration] = &[
    slot("conversation.session", SlotKind::Single, SlotScope::Session),
    slot("conversation.composer", SlotKind::Chain, SlotScope::Session),
    slot(
        "conversation.composer.bar",
        SlotKind::Single,
        SlotScope::SessionMaybe,
    ),
    slot(
        "conversation.input.dock",
        SlotKind::List,
        SlotScope::Session,
    ),
    slot("conversation.hero.frame", SlotKind::Hoc, SlotScope::Root),
    slot(
        "conversation.hero.brand.mark",
        SlotKind::Single,
        SlotScope::Root,
    ),
    slot(
        "conversation.hero.workspace",
        SlotKind::Single,
        SlotScope::Root,
    ),
    slot(
        "conversation.hero.agentPreset",
        SlotKind::Single,
        SlotScope::SessionMaybe,
    ),
    slot(
        "conversation.hero.options",
        SlotKind::List,
        SlotScope::Session,
    ),
];

/* -------------------------------------------------------------------------
 * Framework-facing contract facades
 *
 * The members below are type-only in the TypeScript oracle.  They exist here
 * so native registrations can name the complete contract surface without a
 * React type system; callback seats are explicit closure traits and opaque
 * framework snapshots use `Value` at this package boundary.
 * ------------------------------------------------------------------------- */

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

/// Loader for a durable message image. `peek` is represented by
/// [`MessageImagePeek]`, keeping synchronous cache access separate from the
/// asynchronous authorized read.
pub type MessageImageLoader =
    Arc<dyn Fn(ImageAttachmentRef) -> Pin<Box<dyn Future<Output = String> + Send>> + Send + Sync>;
/// Optional synchronous cache read paired with a [`MessageImageLoader`].
pub type MessageImagePeek = Arc<dyn Fn(&ImageAttachmentRef) -> Option<String> + Send + Sync>;

/// Rule invalidation and document evaluation supplied by the data layer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UserTextInjected {
    /// Observable revision counter encoded as a JSON value at this boundary.
    #[serde(default)]
    pub user_text_revision: Value,
}

/// Complete props for the selected business text node.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct UserTextNodeProps {
    #[serde(flatten)]
    pub owner: UserTextNodeOwnerProps,
    #[serde(default)]
    pub node: Value,
}

/// Selector hook values are bind-time framework objects in native code.  The
/// type alias names the contract while keeping this crate presentation-neutral.
pub type UseConversation<T = Value> = Arc<dyn Fn() -> T + Send + Sync>;
/// Selector hook over the registered Conversation View roster.
pub type UseConversationViews<T = Vec<ViewTab>> = Arc<dyn Fn() -> T + Send + Sync>;

/// Registered View tab descriptor.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewTab {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub pinned: bool,
}

macro_rules! marker_owner_props {
    ($($name:ident),* $(,)?) => {
        $(
            #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
            pub struct $name;
        )*
    };
}

marker_owner_props!(
    HeroAgentPresetOwnerProps,
    ConversationHeaderActionOwnerProps,
    ConversationHeaderCornerOwnerProps,
    ConversationHeaderLeadingOwnerProps,
);

/// Base props of one target-owned Conversation View entry.
pub type ConvViewProps = ConvViewOwnerProps;

/// Moves the draft of the Session a Hero shows to the Session that replaces it.
pub type WorkspaceSessionAdopter = Arc<dyn Fn(SessionId) + Send + Sync>;
/// Handles a Workspace chosen by the Hero picker.
pub type WorkspaceSelectedHandler = Arc<
    dyn Fn(WorkspaceId, WorkspaceSessionAdopter) -> Pin<Box<dyn Future<Output = ()> + Send>>
        + Send
        + Sync,
>;

/// Business callbacks injected into the main Conversation shell.
pub struct ConversationShellInjected {
    pub open_workspace: WorkspaceSelectedHandler,
}

/// Business callbacks injected into the shared Conversation content.
pub struct ConversationInjected {
    pub move_draft: WorkspaceSessionAdopter,
    /// Framework-bound composer-block observable represented by the render adapter.
    pub composer_block: Value,
}

/// Business callbacks injected into the strict Session body.
pub struct ConversationSessionInjected {
    pub conversation_views: Value,
    pub inspect_call: Value,
    pub bind_draft_persistence:
        Arc<dyn Fn(Arc<dyn Fn(Value) + Send + Sync>) -> Box<dyn FnOnce() + Send> + Send + Sync>,
    pub open_view: Arc<dyn Fn(String, String) + Send + Sync>,
}

/// Business callbacks injected into the strict Session header.
pub struct ConversationSessionHeaderInjected {
    pub conversation_views: Value,
    pub entry_pins: Value,
    pub entry_actions: Value,
    pub set_pinned: Arc<dyn Fn(String, bool) + Send + Sync>,
    pub open: Arc<dyn Fn(SessionId) + Send + Sync>,
    pub select_view: Arc<dyn Fn(String) + Send + Sync>,
}

/// One composer's entry in the document-level paste route.  Native renderers
/// identify their card by an opaque framework id rather than `HTMLElement`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ComposerFileIntakeTarget {
    pub card_id: String,
    pub occurrence: ConversationOccurrence,
}

/// Disposer returned when a composer joins the document-level paste route.
pub type ComposerFileIntakeDisposer = Box<dyn FnOnce() + Send>;
/// Document paste routing registration callback.
pub type ComposerFileIntake =
    Arc<dyn Fn(ComposerFileIntakeTarget) -> ComposerFileIntakeDisposer + Send + Sync>;

/// Package-private operations injected into the resident composer bar.  The
/// fields are optional for the same reason as in TypeScript: several behaviors
/// are absent without a strict current Session.
pub struct ComposerBarInjected {
    pub register_file_intake: ComposerFileIntake,
    pub keyboard: Option<Value>,
    pub add_files: Option<Arc<dyn Fn(Vec<DraftFile>) -> Option<String> + Send + Sync>>,
    pub remove_attachment: Option<Arc<dyn Fn(DraftAttachmentId) + Send + Sync>>,
    pub resolve_draft_attachments:
        Option<Arc<dyn Fn(Vec<DraftAttachmentId>) -> Vec<ComposerAttachment> + Send + Sync>>,
    pub retry_file_upload: Option<Arc<dyn Fn(DraftAttachmentId) + Send + Sync>>,
    pub toggle_command_menu: Option<Arc<dyn Fn(Value) + Send + Sync>>,
    pub stop: Option<Arc<dyn Fn() + Send + Sync>>,
    pub retry: Option<Arc<dyn Fn(SessionSeq) + Send + Sync>>,
    pub stop_shortcut: Value,
    pub busy_enter: Value,
    pub file_uploads: Value,
    pub notices: Value,
    pub lexicon: Value,
    pub menu_launcher: Value,
}

/// Shared target-neutral Conversation store handle.  The concrete native store
/// is owned by the application shell; this marker keeps the slot-prop contract
/// name visible to registration code.
#[derive(Clone, Debug, Default)]
pub struct ConversationStore;

macro_rules! composed_props {
    ($($name:ident),* $(,)?) => {
        $(
            #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
            pub struct $name {
                #[serde(flatten)]
                pub owner: Value,
            }
        )*
    };
}

composed_props!(
    ComposerBarProps,
    ConversationSlotProps,
    ConversationContentProps,
    ConversationViewsProps,
    ConversationWidthControlsProps,
    ConversationSessionSlotProps,
    ConversationHeaderProps,
    ConversationSessionHeaderSlotProps,
    ComposerAttachmentsProps,
);

/// Resolve a slot declaration by exact name.
pub fn slot_declaration(name: &str) -> Option<&'static SlotDeclaration> {
    CONVERSATION_SLOT_DECLARATIONS
        .iter()
        .find(|slot| slot.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_bar_children_preserve_source_order() {
        let names: Vec<_> = INPUT_BAR_CHILDREN.iter().map(|slot| slot.name).collect();
        assert_eq!(names.first(), Some(&"conversation.input.attachments"));
        assert_eq!(names.last(), Some(&"conversation.input.placeholder"));
        assert_eq!(names.len(), BASE_COMPOSER_CHILDREN.len() + 1);
    }

    #[test]
    fn catalog_contains_header_and_composer_slots() {
        assert_eq!(
            slot_declaration("conversation.session.header").map(|slot| slot.kind),
            Some(SlotKind::Single)
        );
        assert_eq!(
            slot_declaration("conversation.input.placeholder").map(|slot| slot.inline),
            Some(true)
        );
    }
}
