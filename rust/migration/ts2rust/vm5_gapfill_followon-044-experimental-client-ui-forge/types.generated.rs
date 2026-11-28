// GENERATED MIGRATION SKELETON — complete exact behavior from IR.
#![allow(dead_code)]


// source: packages/experimental/client-ui-forge/src/branch-name.ts
pub type BranchNameProblem = EmptySpaceCharacterLeadingDashLeadingSlashTrailingSlashDoubleSlashDoubleDotTrailingDotAtAtBraceDotSegmentLockSegment;


// source: packages/experimental/client-ui-forge/src/client/review-page/ReviewChat.tsx
pub type Translate = PropsLocale;


// source: packages/experimental/client-ui-forge/src/client/review-page/ReviewChat.tsx
pub type ReviewDraft = ReadonlyKindReferenceReadonlyFrameForgeReviewChangeRequestReadonlyKindPromptReadonlyFrameForgeReviewChangeRequestReadonlyTextString;


// source: packages/experimental/client-ui-forge/src/client/review-page/ReviewChat.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ReviewChatFace {
    pub connect: FrameForgeReviewChangeRequestPromise,
    #[serde(rename = "connectWorkspace")]
    pub connect_workspace: WorkspaceIdParameters,
    #[serde(rename = "workspaceFailed")]
    pub workspace_failed: ErrorUnknownVoid,
    pub retain: SessionIdSessionIdSessionReference,
    pub stage: SessionIdSessionIdUrlStringNullVoid,
    pub fill: ReferenceSessionReferenceDraftReviewDraftPromise,
    #[serde(rename = "openInMain")]
    pub open_in_main: SessionIdSessionIdVoid,
    #[serde(rename = "requestWorktree")]
    pub request_worktree: SessionIdSessionIdVoid,
}


// source: packages/experimental/client-ui-forge/src/client/review-page/ReviewChat.tsx
pub type ReviewConversationProps = PropsRuntime;


// source: packages/experimental/client-ui-forge/src/client/review-page/ReviewChat.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ReviewConversation {
    pub failed: bool,
    pub reference: Option<SessionReference>,
    #[serde(rename = "moveTo")]
    pub move_to: SessionIdSessionIdAdoptWorkspaceSessionAdopterVoid,
    #[serde(rename = "markFilled")]
    pub mark_filled: SessionIdSessionIdVoid,
    pub start: Promise,
}


// source: packages/experimental/client-ui-forge/src/client/review-page/ReviewChat.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Held {
    #[serde(rename = "sessionId")]
    pub session_id: SessionId,
    pub reference: SessionReference,
}


// source: packages/experimental/client-ui-forge/src/client/review-page/ReviewChat.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ReviewChatProps {
    pub frame: ForgeReviewChangeRequest,
    #[serde(rename = "sessionId")]
    pub session_id: Option<SessionId>,
    pub conversation: ReviewConversation,
    #[serde(rename = "onConversation")]
    pub on_conversation: SessionIdSessionIdNullVoid,
    pub chat: ReviewChatFace,
    pub t: Translate,
}


// source: packages/experimental/client-ui-forge/src/client/review-page/ReviewDetail.tsx
pub type Translate = PropsLocale;


// source: packages/experimental/client-ui-forge/src/client/review-page/ReviewDetail.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ReviewDetailProps {
    pub url: String,
    pub read: StreamRead,
    pub tab: ReviewTab,
    #[serde(rename = "onTab")]
    pub on_tab: TabReviewTabVoid,
    #[serde(rename = "listHidden")]
    pub list_hidden: bool,
    #[serde(rename = "onToggleList")]
    pub on_toggle_list: Void,
    #[serde(rename = "onBack")]
    pub on_back: Void,
    pub now: f64,
    pub locale: String,
    pub actions: ChangeRequestActions,
    #[serde(rename = "readDescription")]
    pub read_description: UrlStringSignalAbortSignalPromise,
    #[serde(rename = "renderChanges")]
    pub render_changes: FrameForgeReviewChangeRequestReactNode,
    #[serde(rename = "renderChat")]
    pub render_chat: FrameForgeReviewChangeRequestReactNode,
    #[serde(rename = "unseenQuotes")]
    pub unseen_quotes: f64,
    pub t: Translate,
}


// source: packages/experimental/client-ui-forge/src/client/review-page/ReviewDetail.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct DescriptionRead {
    pub key: String,
    pub description: Option<ChangeRequestDescription>,
    pub failure: Option<String>,
}


// source: packages/experimental/client-ui-forge/src/client/review-page/ReviewPage.tsx
pub type ReviewChangesFace = Omit;


// source: packages/experimental/client-ui-forge/src/client/review-page/ReviewPage.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ReviewPageInjected {
    pub hooks: serde_json::Value,
    #[serde(rename = "openLists")]
    pub open_lists: ScopeStringSignalAbortSignalHostStream,
    #[serde(rename = "openChangeRequest")]
    pub open_change_request: UrlStringSignalAbortSignalHostStream,
    #[serde(rename = "subscribeReset")]
    pub subscribe_reset: ListenerVoidVoid,
    pub refresh: Promise,
    #[serde(rename = "readDescription")]
    pub read_description: UrlStringSignalAbortSignalPromise,
    #[serde(rename = "actionsFor")]
    pub actions_for: UrlStringShowChangesVoidChangeRequestActions,
    pub changes: ReviewChangesFace,
    #[serde(rename = "copyText")]
    pub copy_text: TextStringVoid,
    pub chat: ReviewChatFace,
    #[serde(rename = "quoteReview")]
    pub quote_review: SessionIdSessionIdSelectionReviewSelectionBoolean,
    #[serde(rename = "quoteThread")]
    pub quote_thread: SessionIdSessionIdThreadForgeReviewThreadUrlStringRangeStringNullBoolean,
}


// source: packages/experimental/client-ui-forge/src/client/review-page/ReviewPage.tsx
pub type ReviewPageProps = InjectFace;


// source: packages/experimental/client-ui-forge/src/client/review-page/ReviewPage.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct DetailPaneProps {
    pub url: String,
    pub read: StreamRead,
    pub tab: ReviewTab,
    #[serde(rename = "listHidden")]
    pub list_hidden: bool,
    pub now: f64,
    pub locale: String,
    #[serde(rename = "cardActions")]
    pub card_actions: ChangeRequestActions,
    #[serde(rename = "conversationId")]
    pub conversation_id: Option<SessionId>,
    #[serde(rename = "onConversation")]
    pub on_conversation: SessionIdSessionIdNullVoid,
    #[serde(rename = "unseenQuotes")]
    pub unseen_quotes: f64,
    pub page: ReviewPageProps,
}


// source: packages/experimental/client-ui-forge/src/client/review-page/ReviewStatus.tsx
pub type Translate = PropsLocale;


// source: packages/experimental/client-ui-forge/src/client/review-page/ReviewStatus.tsx
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct StatusProps {
    pub frame: ForgeReviewChangeRequest,
    pub snapshot: ChangeRequestSnapshot,
    pub actions: ChangeRequestActions,
    pub t: Translate,
}


// source: packages/experimental/client-ui-forge/src/client/review-page/review-mount.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ReviewPageDeps {
    pub notices: NoticeSource,
    pub settled: ResultRemoteResult,
    #[serde(rename = "nameOf")]
    pub name_of: EntryChangeRequestEntryString,
    #[serde(rename = "openLink")]
    pub open_link: UrlStringVoid,
    #[serde(rename = "copyText")]
    pub copy_text: TextStringVoid,
    #[serde(rename = "copyPath")]
    pub copy_path: PathStringVoid,
    #[serde(rename = "quoteReview")]
    pub quote_review: ReviewPageInjectedQuoteReview,
    #[serde(rename = "quoteThread")]
    pub quote_thread: ReviewPageInjectedQuoteThread,
    pub locale: HostObservable,
}


// source: packages/experimental/client-ui-forge/src/client/review-queue.ts
pub type ReviewRecord = ReadonlyKindAgentReadonlySelectionReviewSelectionReadonlyKindPublishedReadonlySelectionReviewSelectionReadonlyUrlString;


// source: packages/experimental/client-ui-forge/src/client/review-queue.ts
pub type ReviewThread = serde_json::Value;


// source: packages/experimental/client-ui-forge/src/client/review-queue.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct RemovedRecord {
    pub record: ReviewRecord,
    pub index: f64,
}


// source: packages/experimental/client-ui-forge/src/client/review-queue.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct FileReviewState {
    pub threads: Vec<ReviewThread>,
    pub locked: bool,
    pub error: ReviewQueueStateError,
}


// source: packages/experimental/client-ui-forge/src/client/review-queue.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ReviewQueueState {
    pub comments: Vec<ReviewSelection>,
    pub records: Vec<ReviewRecord>,
    pub body: String,
    pub event: String,
    pub uncertain: Option<ForgeReviewRequest>,
    pub error: Option<String>,
}


// source: packages/experimental/client-ui-forge/src/client/source.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct StreamSnapshot {
    pub state: S,
    pub disconnected: bool,
}


// source: packages/experimental/client-ui-forge/src/client/source.ts
pub type PanelSnapshot = StreamSnapshot;


// source: packages/experimental/client-ui-forge/src/client/source.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct HostStream {
    pub dispose: Void,
}


// source: packages/experimental/client-ui-forge/src/client/source.ts
pub type PanelStream = HostStream;


// source: packages/experimental/client-ui-forge/src/client/source.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct PageVisibility {
    pub hidden: Boolean,
    pub subscribe: ListenerVoidVoid,
}


// source: packages/experimental/client-ui-forge/src/client/source.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct StreamSourceDeps {
    pub open: SignalAbortSignalHostStream,
    #[serde(rename = "subscribeReset")]
    pub subscribe_reset: ListenerVoidVoid,
    pub visibility: Option<PageVisibility>,
}


// source: packages/experimental/client-ui-forge/src/client/source.ts
pub type PanelSourceDeps = StreamSourceDeps;


// source: packages/experimental/client-ui-forge/src/client/source.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct StreamSource {
    pub observable: HostObservable,
    pub reconnect: Void,
    pub close: Void,
}


// source: packages/experimental/client-ui-forge/src/client/source.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct PanelSource {
    pub hooks: serde_json::Value,
    pub reconnect: Void,
    pub close: Void,
}


// source: packages/experimental/client-ui-forge/src/client/source.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct ActionNotice {
    pub key: ForgePanelKey,
    pub params: Readonly,
    pub tone: String,
    pub undo: Option<Void>,
    pub seq: f64,
}


// source: packages/experimental/client-ui-forge/src/client/source.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct NoticeOptions {
    pub params: Option<Readonly>,
    pub tone: Option<ActionNoticeTone>,
    pub undo: Option<Void>,
}


// source: packages/experimental/client-ui-forge/src/client/source.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct NoticeSource {
    pub hooks: serde_json::Value,
    pub report: KeyForgePanelKeyOptionsNoticeOptionsVoid,
    pub dismiss: Void,
}


// source: packages/experimental/client-ui-forge/src/patch-cache.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct CachedPatch {
    pub patch: String,
    pub attributes: String,
}


// source: packages/experimental/client-ui-forge/src/patch-cache.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Entry {
    pub version: String,
    pub value: CachedPatch,
    pub bytes: f64,
}


// source: packages/experimental/client-ui-forge/src/review-cache.ts
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize)]
pub struct Entry {
    pub version: String,
    pub read: T,
    #[serde(rename = "readAt")]
    pub read_at: f64,
    pub bytes: f64,
}
