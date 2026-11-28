//! Browser-safe forge panel vocabulary and the provider-neutral change-request model.
//!
//! This is the Rust wire/persistence projection of `types.ts` together with the
//! narrow forge-provider vocabulary the panel consumes. Field names and tagged
//! union discriminants intentionally match the TypeScript JSON representation.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

pub type SessionId = String;
pub type ChangeRequestKey = String;
pub type ForgeCheckId = String;
pub type ForgeThreadId = String;
pub type ForgeCommentId = String;
pub type ForgeReviewId = String;
pub type ForgeLensId = String;

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeRepository {
    pub forge: String,
    pub host: String,
    pub owner: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRequestRef {
    pub repository: ForgeRepository,
    pub number: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChangeRequestState {
    Open,
    Closed,
    Merged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CheckState {
    Pending,
    Success,
    Failure,
    Neutral,
    Skipped,
    Cancelled,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRequestCheck {
    pub name: String,
    pub state: CheckState,
    pub url: Option<String>,
    pub workflow: Option<String>,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
    pub rerun: Option<ForgeCheckId>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChecksRollup {
    None,
    Pending,
    Success,
    Failure,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mergeability {
    Mergeable,
    Conflicting,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewDecision {
    Approved,
    ChangesRequested,
    ReviewRequired,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BranchUpdateMethod {
    Merge,
    Rebase,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewVerdict {
    Approved,
    ChangesRequested,
    Commented,
    Dismissed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewerKind {
    User,
    Bot,
    Team,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRequestReviewer {
    pub kind: ReviewerKind,
    pub login: String,
    pub avatar_url: Option<String>,
    pub requested: bool,
    pub code_owner: bool,
    pub verdict: Option<ReviewVerdict>,
    pub reviewed_sha: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRequestIssue {
    pub repository: ForgeRepository,
    pub number: u64,
    pub title: String,
    pub state: ChangeRequestIssueState,
    pub url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChangeRequestIssueState {
    Open,
    Closed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRequestSnapshot {
    pub r#ref: ChangeRequestRef,
    pub url: String,
    pub title: String,
    pub state: ChangeRequestState,
    pub draft: bool,
    pub author: Option<String>,
    pub head_branch: String,
    pub head_sha: String,
    pub base_branch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_sha: Option<String>,
    pub additions: u64,
    pub deletions: u64,
    pub mergeability: Mergeability,
    pub merge_ready: bool,
    pub merge_methods: Vec<MergeMethod>,
    pub branch_updates: Vec<BranchUpdateMethod>,
    pub review_decision: ReviewDecision,
    pub reviewers: Vec<ChangeRequestReviewer>,
    pub reviewers_truncated: bool,
    pub can_request_reviews: bool,
    pub checks: Vec<ChangeRequestCheck>,
    pub checks_rollup: ChecksRollup,
    pub checks_truncated: bool,
    pub can_rerun_checks: bool,
    pub unresolved_threads: u64,
    pub threads_truncated: bool,
    pub closing_issues: Vec<ChangeRequestIssue>,
    pub closing_issues_truncated: bool,
    pub updated_at: String,
    pub closed_at: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRequestBrief {
    pub r#ref: ChangeRequestRef,
    pub url: String,
    pub title: String,
    pub state: ChangeRequestState,
    pub draft: bool,
    pub mergeability: Mergeability,
    pub review_decision: ReviewDecision,
    pub checks_rollup: ChecksRollup,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ForgeFailureCode {
    NotFound,
    Unauthenticated,
    TooLarge,
    Stale,
    RateLimited,
    Unsupported,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeFailure {
    pub code: ForgeFailureCode,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRequestUpdate {
    pub key: ChangeRequestKey,
    pub fetched_at: u64,
    #[serde(flatten)]
    pub result: ChangeRequestResult,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ChangeRequestResult {
    Snapshot {
        snapshot: Box<ChangeRequestSnapshot>,
    },
    Failure {
        failure: ForgeFailure,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRequestBriefUpdate {
    pub key: ChangeRequestKey,
    pub fetched_at: u64,
    #[serde(flatten)]
    pub result: ChangeRequestBriefResult,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum ChangeRequestBriefResult {
    Brief { brief: Box<ChangeRequestBrief> },
    Failure { failure: ForgeFailure },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ForgeReviewEvent {
    Comment,
    Approve,
    RequestChanges,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeLineComment {
    pub path: String,
    pub side: DiffSide,
    pub start_line: u32,
    pub end_line: u32,
    pub body: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DiffSide {
    L,
    R,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ForgeReviewRequestKind {
    Comment {
        comment: ForgeLineComment,
    },
    Review {
        event: ForgeReviewEvent,
        body: String,
        comments: Vec<ForgeLineComment>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeReviewRequest {
    pub head_sha: String,
    #[serde(flatten)]
    pub kind: ForgeReviewRequestKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MergeRequest {
    pub method: MergeMethod,
    pub head_sha: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BranchUpdateRequest {
    pub method: BranchUpdateMethod,
    pub head_sha: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeRerunRequest {
    pub head_sha: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeReviewerRequester {
    pub kind: ReviewerKind,
    pub login: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeReviewersRequest {
    pub reviewers: Vec<ForgeReviewerRequester>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeReviewerCandidate {
    pub login: String,
    pub name: Option<String>,
    pub avatar_url: Option<String>,
    pub suggested: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeAnchor {
    pub commit: String,
    pub start_line: u32,
    pub end_line: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeCommentAuthor {
    pub login: String,
    pub avatar_url: Option<String>,
    pub bot: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeReviewComment {
    pub id: ForgeCommentId,
    pub author: Option<ForgeCommentAuthor>,
    pub body: String,
    pub created_at: String,
    pub pending: bool,
    pub url: Option<String>,
    pub viewer_can_edit: bool,
    pub viewer_can_delete: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewThreadSubject {
    Line,
    File,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeReviewThread {
    pub id: ForgeThreadId,
    pub path: String,
    pub side: DiffSide,
    pub subject: ReviewThreadSubject,
    pub current: Option<ForgeAnchor>,
    pub original: Option<ForgeAnchor>,
    pub diff_hunk: Option<String>,
    pub resolved: bool,
    pub viewer_can_reply: bool,
    pub viewer_can_resolve: bool,
    pub comments: Vec<ForgeReviewComment>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgePendingReview {
    pub id: ForgeReviewId,
    pub comments: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeReviewData {
    pub head_sha: String,
    pub viewer: Option<String>,
    pub threads: Vec<ForgeReviewThread>,
    pub truncated: bool,
    pub pending_review: Option<ForgePendingReview>,
    pub viewer_can_review: bool,
    pub review_events: Vec<ForgeReviewEvent>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ForgeReviewWriteKind {
    Reply {
        thread: ForgeThreadId,
        body: String,
        pending: bool,
    },
    Resolve {
        thread: ForgeThreadId,
        resolved: bool,
    },
    EditComment {
        comment: ForgeCommentId,
        body: String,
    },
    DeleteComment {
        comment: ForgeCommentId,
    },
    AddPending {
        comment: ForgeLineComment,
    },
    SubmitPending {
        review: ForgeReviewId,
        event: ForgeReviewEvent,
        body: String,
    },
    DiscardPending {
        review: ForgeReviewId,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeReviewWrite {
    pub head_sha: String,
    #[serde(flatten)]
    pub kind: ForgeReviewWriteKind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewWriteFailureCode {
    Unsupported,
    Stale,
    Failed,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForgeReviewWriteResult {
    Ok,
    Failure {
        code: ReviewWriteFailureCode,
        message: String,
    },
}

impl Serialize for ForgeReviewWriteResult {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Ok => serde_json::json!({ "ok": true }).serialize(serializer),
            Self::Failure { code, message } => {
                serde_json::json!({ "ok": false, "code": code, "message": message })
                    .serialize(serializer)
            }
        }
    }
}

impl<'de> Deserialize<'de> for ForgeReviewWriteResult {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        if value.get("ok").and_then(serde_json::Value::as_bool) == Some(true) {
            return Ok(Self::Ok);
        }
        let code = serde_json::from_value(
            value
                .get("code")
                .cloned()
                .unwrap_or(serde_json::Value::Null),
        )
        .map_err(serde::de::Error::custom)?;
        let message = value
            .get("message")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string();
        Ok(Self::Failure { code, message })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ForgeReviewChange {
    Write {
        write: String,
        head_sha: String,
    },
    Submit {
        head_sha: String,
    },
    Viewed {
        path: String,
        viewed: bool,
        head_sha: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ForgeReviewResult {
    Ok {
        url: String,
    },
    Failure {
        code: ReviewWriteFailureCode,
        message: String,
    },
}

impl Serialize for ForgeReviewResult {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Ok { url } => serde_json::json!({ "ok": true, "url": url }).serialize(serializer),
            Self::Failure { code, message } => {
                serde_json::json!({ "ok": false, "code": code, "message": message })
                    .serialize(serializer)
            }
        }
    }
}

impl<'de> Deserialize<'de> for ForgeReviewResult {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = serde_json::Value::deserialize(deserializer)?;
        if value.get("ok").and_then(serde_json::Value::as_bool) == Some(true) {
            return Ok(Self::Ok {
                url: value
                    .get("url")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            });
        }
        let code = serde_json::from_value(
            value
                .get("code")
                .cloned()
                .unwrap_or(serde_json::Value::Null),
        )
        .map_err(serde::de::Error::custom)?;
        let message = value
            .get("message")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string();
        Ok(Self::Failure { code, message })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ForgeActionFailureCode {
    Unauthenticated,
    Stale,
    Failed,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeActionFailure {
    pub code: ForgeActionFailureCode,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeCommit {
    pub sha: String,
    pub parent: Option<String>,
    pub title: String,
    pub author: Option<String>,
    pub authored_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeCommitList {
    pub head_sha: String,
    pub commits: Vec<ForgeCommit>,
    pub truncated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ForgeViewedState {
    Viewed,
    Unviewed,
    Dismissed,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeViewedFiles {
    pub head_sha: String,
    pub files: HashMap<String, ForgeViewedState>,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeViewedRequest {
    pub path: String,
    pub viewed: bool,
    pub head_sha: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, PartialOrd, Ord)]
#[serde(rename_all = "kebab-case")]
pub enum ForgeViewerFilter {
    ReviewRequested,
    Authored,
    Involved,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForgeViewerCapability {
    pub hosts: Vec<String>,
    pub filters: HashSet<ForgeViewerFilter>,
    pub max_items: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForgeViewerSource {
    pub forge: String,
    pub hosts: Vec<String>,
    pub filters: HashSet<ForgeViewerFilter>,
    pub max_items: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeViewerQuery {
    pub host: String,
    pub filter: ForgeViewerFilter,
    pub repository: Option<ViewerRepository>,
    pub limit: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerRepository {
    pub owner: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRequestViewerReview {
    pub verdict: ReviewVerdict,
    pub reviewed_sha: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewerRequest {
    pub team: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRequestSummary {
    pub r#ref: ChangeRequestRef,
    pub url: String,
    pub title: String,
    pub draft: bool,
    pub author: Option<ForgeCommentAuthor>,
    pub head_sha: String,
    pub checks_rollup: ChecksRollup,
    pub review_decision: ReviewDecision,
    pub viewer_review: Option<ChangeRequestViewerReview>,
    pub viewer_request: Option<ViewerRequest>,
    pub closing_issues: Vec<ChangeRequestIssue>,
    pub closing_issues_truncated: bool,
    pub updated_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeViewerList {
    pub viewer: String,
    pub items: Vec<ChangeRequestSummary>,
    pub total: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRequestDescription {
    pub body: String,
    pub labels: Vec<ChangeRequestLabel>,
    pub labels_truncated: bool,
    pub images: HashMap<String, String>,
    pub images_expire_at: Option<String>,
    pub created_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangeRequestLabel {
    pub name: String,
    pub color: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ForgeReadinessState {
    Ready,
    Unauthenticated,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeReadiness {
    pub state: ForgeReadinessState,
    pub message: Option<String>,
    pub sign_in: Option<ForgeSignIn>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeSignIn {
    pub command: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ChangeRequestNoun {
    PullRequest,
    MergeRequest,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeDescription {
    pub forge: String,
    pub label: String,
    pub change_request_noun: ChangeRequestNoun,
}

// ---- client-ui-forge state and diff vocabulary ----

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeCheckout {
    pub root: String,
    pub branch: Option<String>,
    pub linked: bool,
    pub commit: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "kebab-case")]
pub enum ForgeCheckoutState {
    Pending,
    None,
    Failed { message: String },
    Ready { checkout: ForgeCheckout },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeSessionWorktree {
    pub path: String,
    pub branch: String,
    pub from: Option<String>,
    pub base_commit: String,
    pub repository_root: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "kebab-case")]
pub enum WorktreeRecord {
    Request {
        from: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        name: Option<String>,
    },
    Cancel,
    Created {
        worktree: ForgeSessionWorktree,
    },
    Restoring,
    Restored,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeWorktreeRequest {
    pub from: Option<String>,
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeWorktreeState {
    pub request: Option<ForgeWorktreeRequest>,
    pub created: Option<ForgeSessionWorktree>,
    pub locked: bool,
    pub stepped: bool,
    pub cwd: Option<String>,
    pub restoring: bool,
}

impl ForgeWorktreeState {
    pub fn initial(cwd: Option<String>) -> Self {
        Self {
            request: None,
            created: None,
            locked: false,
            stepped: false,
            cwd,
            restoring: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ForgeWorktreeBlocker {
    NotGit,
    OutsideWritableRoot,
    ReadOnly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorktreeCreationPhase {
    Fetch,
    Prepare,
    Checkout,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeWorktreeCreation {
    pub phase: WorktreeCreationPhase,
    pub branch: String,
    pub from: Option<String>,
    pub fetch: bool,
    pub held: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorktreeRestorationPhase {
    Prepare,
    Checkout,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeWorktreeRestoration {
    pub phase: WorktreeRestorationPhase,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeWorktreeFailure {
    pub branch: Option<String>,
    pub from: Option<String>,
    pub fetch: bool,
    pub phase: WorktreeCreationPhase,
    pub message: String,
    pub exists: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ForgeWorktreeWaiting {
    Creation,
    Restoration,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeMissingWorktree {
    pub branch_exists: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgePanelWorktree {
    pub editable: bool,
    pub blocker: Option<ForgeWorktreeBlocker>,
    pub name_prefix: String,
    pub request: Option<ForgeWorktreeRequest>,
    pub created: Option<ForgeSessionWorktree>,
    pub creation: Option<ForgeWorktreeCreation>,
    pub failure: Option<ForgeWorktreeFailure>,
    pub missing: Option<ForgeMissingWorktree>,
    pub restoration: Option<ForgeWorktreeRestoration>,
    pub waiting: Option<ForgeWorktreeWaiting>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum BindingOrigin {
    Created,
    Referenced,
    Discovered,
    Tracked,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionChangeRequest {
    pub url: String,
    pub origin: BindingOrigin,
    pub r#ref: Option<ChangeRequestRef>,
    pub update: Option<ChangeRequestUpdate>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeChangeRequestListState {
    pub url: String,
    pub title: String,
    pub state: ChangeRequestState,
    pub draft: bool,
    pub checks_rollup: ChecksRollup,
    pub review_decision: ReviewDecision,
    pub mergeability: Mergeability,
    pub number: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum ForgeChangeRequestStatesFrame {
    Baseline {
        states: Vec<ForgeChangeRequestListState>,
    },
    Changed {
        states: Vec<ForgeChangeRequestListState>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeReviewList {
    pub items: Option<Vec<ChangeRequestSummary>>,
    pub total: u64,
    pub fetched_at: Option<u64>,
    pub failure: Option<ForgeFailure>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeReviewHost {
    pub forge: String,
    pub host: String,
    pub viewer: Option<String>,
    pub lists: HashMap<ForgeViewerFilter, ForgeReviewList>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeReviewFrame {
    pub hosts: Vec<ForgeReviewHost>,
    pub reading: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeReviewCountFrame {
    pub review_requested: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeReviewChangeRequest {
    pub url: String,
    pub r#ref: ChangeRequestRef,
    pub forge: Option<ForgeDescription>,
    pub update: Option<ChangeRequestUpdate>,
    pub snapshot: Option<ChangeRequestSnapshot>,
    pub review_revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgePanelChangeRequest {
    pub url: String,
    pub origin: BindingOrigin,
    pub r#ref: Option<ChangeRequestRef>,
    pub update: Option<ChangeRequestUpdate>,
    pub forge: Option<ForgeDescription>,
    pub snapshot: Option<ChangeRequestSnapshot>,
    pub review_revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgePanelState {
    pub directory: String,
    pub checkout: ForgeCheckoutState,
    pub repository: Option<ForgeRepository>,
    pub readiness: Option<ForgeReadiness>,
    pub change_requests: Vec<ForgePanelChangeRequest>,
    pub worktree: ForgePanelWorktree,
    pub local: Option<ForgeLocalChanges>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeWorktreeBases {
    pub current: Option<ForgeBaseBranch>,
    pub defaults: Vec<ForgeRemoteDefault>,
    pub local: Vec<ForgeBaseBranch>,
    pub remotes: Vec<ForgeRemoteBranches>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeRemoteDefault {
    pub r#ref: String,
    pub name: String,
    pub remote: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeRemoteBranches {
    pub name: String,
    pub repository: Option<String>,
    pub branches: Vec<ForgeBaseBranch>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeBaseBranch {
    pub r#ref: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeAutomaticBase {
    pub name: String,
    pub worktree: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeBaseBranches {
    pub automatic: Option<ForgeAutomaticBase>,
    pub remote: Vec<ForgeBaseBranch>,
    pub local: Vec<ForgeBaseBranch>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeCommitRange {
    pub from: String,
    pub to: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ForgeLocalScope {
    Branch {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        base: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        commits: Option<ForgeCommitRange>,
    },
    Uncommitted,
    Unstaged,
    Staged,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeDiffHunk {
    pub old_start: u32,
    pub old_lines: u32,
    pub new_start: u32,
    pub new_lines: u32,
    pub lines: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ForgeDiffStatus {
    Added,
    Deleted,
    Modified,
    Renamed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ForgeFileLayer {
    Interface,
    Implementation,
    Test,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeDiffFile {
    pub path: String,
    pub previous_path: Option<String>,
    pub status: ForgeDiffStatus,
    pub binary: bool,
    pub oversized: bool,
    pub untracked: bool,
    pub additions: u64,
    pub deletions: u64,
    pub hunks: Vec<ForgeDiffHunk>,
    pub layer: ForgeFileLayer,
    pub digest: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeLocalDiff {
    pub base: Option<String>,
    pub files: Vec<ForgeDiffFile>,
    pub omitted: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeChangeRequestDiff {
    pub head_sha: String,
    pub files: Vec<ForgeDiffFile>,
    pub local_ahead: Option<u64>,
    pub file_urls: HashMap<String, String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeLensFile {
    pub path: String,
    pub previous_path: Option<String>,
    pub status: ForgeDiffStatus,
    pub binary: bool,
    pub layer: ForgeFileLayer,
    pub hunks: Vec<ForgeDiffHunk>,
    pub digest: String,
}

impl From<&ForgeDiffFile> for ForgeLensFile {
    fn from(file: &ForgeDiffFile) -> Self {
        Self {
            path: file.path.clone(),
            previous_path: file.previous_path.clone(),
            status: file.status,
            binary: file.binary,
            layer: file.layer,
            hunks: file.hunks.clone(),
            digest: file.digest.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeLineRange {
    pub start: u32,
    pub end: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeLensKeep {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ranges: Option<ForgeLensRanges>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeLensRanges {
    pub old: Vec<ForgeLineRange>,
    pub new: Vec<ForgeLineRange>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeLensResult {
    pub files: HashMap<String, ForgeLensKeep>,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ForgeLensSource {
    Local {
        scope: ForgeLocalScope,
    },
    Change {
        r#ref: ChangeRequestRef,
        head_sha: String,
        commits: Option<ForgeCommitRange>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeLensRequest {
    pub source: ForgeLensRequestSource,
    pub version: String,
    pub lens: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ForgeLensRequestSource {
    Local {
        scope: ForgeLocalScope,
    },
    Change {
        url: String,
        commits: Option<ForgeCommitRange>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ForgeLensFrame {
    Progress {
        done: u64,
        total: u64,
    },
    Result {
        files: HashMap<String, ForgeLensKeep>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeRegisteredLens {
    pub id: String,
    pub version: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeExtensionState {
    pub lenses: Vec<ForgeRegisteredLens>,
    pub max_annotations_per_file: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeLocalCommits {
    pub head_sha: String,
    pub commits: Vec<ForgeCommit>,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeChangedFile {
    pub path: String,
    pub additions: u64,
    pub deletions: u64,
    pub binary: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgeLocalChanges {
    pub base: String,
    pub files: Vec<ForgeChangedFile>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default = "default_git_command")]
    pub git_command: String,
    #[serde(default = "default_git_timeout_ms")]
    pub git_timeout_ms: u64,
    #[serde(default = "default_grace_ms")]
    pub grace_ms: u64,
    #[serde(default = "default_max_output_bytes")]
    pub max_output_bytes: usize,
    #[serde(default = "default_readiness_timeout_ms")]
    pub readiness_timeout_ms: u64,
    #[serde(default = "default_max_branches")]
    pub max_branches: usize,
    #[serde(default = "default_worktree_prefix")]
    pub worktree_prefix: String,
    #[serde(default = "default_max_diff_bytes")]
    pub max_diff_bytes: usize,
    #[serde(default = "default_max_untracked_files")]
    pub max_untracked_files: usize,
    #[serde(default = "default_max_cached_diff_bytes")]
    pub max_cached_diff_bytes: usize,
    #[serde(default = "default_max_commits")]
    pub max_commits: usize,
    #[serde(default)]
    pub test_paths: Vec<String>,
    #[serde(default)]
    pub interface_paths: Vec<String>,
    #[serde(default = "default_max_cached_review_bytes")]
    pub max_cached_review_bytes: usize,
    #[serde(default = "default_review_refresh_ms")]
    pub review_refresh_ms: u64,
    #[serde(default = "default_status_max_age_ms")]
    pub status_max_age_ms: u64,
    #[serde(default = "default_lens_timeout_ms")]
    pub lens_timeout_ms: u64,
    #[serde(default = "default_max_lens_read_bytes")]
    pub max_lens_read_bytes: usize,
    #[serde(default = "default_max_cached_lens_bytes")]
    pub max_cached_lens_bytes: usize,
    #[serde(default = "default_max_annotations_per_file")]
    pub max_annotations_per_file: u32,
    #[serde(default = "default_review_list_interval_ms")]
    pub review_list_interval_ms: u64,
    #[serde(default = "default_review_count_interval_ms")]
    pub review_count_interval_ms: u64,
    #[serde(default = "default_review_max_backoff_ms")]
    pub review_max_backoff_ms: u64,
    #[serde(default = "default_review_page_size")]
    pub review_page_size: u32,
}

impl Default for Config {
    fn default() -> Self {
        serde_json::from_value(serde_json::json!({})).expect("default Config is valid")
    }
}

const fn default_git_timeout_ms() -> u64 {
    10_000
}
const fn default_grace_ms() -> u64 {
    1_000
}
const fn default_max_output_bytes() -> usize {
    1_048_576
}
const fn default_readiness_timeout_ms() -> u64 {
    15_000
}
const fn default_max_branches() -> usize {
    50
}
const fn default_max_diff_bytes() -> usize {
    8_388_608
}
const fn default_max_untracked_files() -> usize {
    100
}
const fn default_max_cached_diff_bytes() -> usize {
    16_777_216
}
const fn default_max_commits() -> usize {
    250
}
const fn default_max_cached_review_bytes() -> usize {
    4_194_304
}
const fn default_review_refresh_ms() -> u64 {
    30_000
}
const fn default_status_max_age_ms() -> u64 {
    10_000
}
const fn default_lens_timeout_ms() -> u64 {
    60_000
}
const fn default_max_lens_read_bytes() -> usize {
    2_097_152
}
const fn default_max_cached_lens_bytes() -> usize {
    4_194_304
}
const fn default_max_annotations_per_file() -> u32 {
    100
}
const fn default_review_list_interval_ms() -> u64 {
    30_000
}
const fn default_review_count_interval_ms() -> u64 {
    60_000
}
const fn default_review_max_backoff_ms() -> u64 {
    300_000
}
const fn default_review_page_size() -> u32 {
    50
}
fn default_git_command() -> String {
    "git".into()
}
fn default_worktree_prefix() -> String {
    "dsh-".into()
}

/// Canonical change-request identity used by provider polling (`changeRequestKey`).
pub fn change_request_key(r#ref: &ChangeRequestRef) -> ChangeRequestKey {
    format!(
        "{}\u{0}{}\u{0}{}\u{0}{}\u{0}{}",
        r#ref.repository.forge,
        r#ref.repository.host,
        r#ref.repository.owner,
        r#ref.repository.name,
        r#ref.number
    )
}
