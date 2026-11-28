//! Provider-neutral forge vocabulary, canonical keys, polling cadence, and the
//! native asynchronous provider contract.
//!
//! This unit is the Rust counterpart of `packages/experimental/forge/src`.
//! It deliberately keeps the vocabulary free of GitHub/GitLab terminology so
//! every provider and client projects the same externally visible behavior.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::hash::Hash;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::{async_trait, serde_json, tokio};

macro_rules! branded {
    ($name:ident) => {
        #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(pub String);
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
        impl From<String> for $name {
            fn from(value: String) -> Self {
                Self(value)
            }
        }
        impl From<&str> for $name {
            fn from(value: &str) -> Self {
                Self(value.to_owned())
            }
        }
    };
}

branded!(ChangeRequestKey);
branded!(ForgeCheckId);
branded!(ForgeThreadId);
branded!(ForgeCommentId);
branded!(ForgeReviewId);

/// One repository on a code host, identified the way its provider addresses it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ForgeRepository {
    /// Provider family that serves the repository, such as `github`.
    pub forge: String,
    /// Lowercase host name, such as `github.com`.
    pub host: String,
    /// Owner or namespace path as the host spells it.
    pub owner: String,
    /// Repository name as the host spells it.
    pub name: String,
}

impl ForgeRepository {
    pub fn new(
        forge: impl Into<String>,
        host: impl Into<String>,
        owner: impl Into<String>,
        name: impl Into<String>,
    ) -> Self {
        Self {
            forge: forge.into(),
            host: host.into(),
            owner: owner.into(),
            name: name.into(),
        }
    }

    /// `owner/name` as provider APIs and URLs spell it. GitLab namespaces keep
    /// their slashes because `owner` is the complete namespace path.
    pub fn full_name(&self) -> String {
        format!("{}/{}", self.owner, self.name)
    }
}

/// One change request (pull request or merge request) in a repository.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChangeRequestRef {
    pub repository: ForgeRepository,
    pub number: u64,
}

impl ChangeRequestRef {
    pub fn key(&self) -> ChangeRequestKey {
        change_request_key(self)
    }
}

/// Build the canonical identity of a change request. Host, owner, and name
/// compare case-insensitively, as they do on the hosts this vocabulary serves.
pub fn change_request_key(reference: &ChangeRequestRef) -> ChangeRequestKey {
    let repository = &reference.repository;
    ChangeRequestKey(
        format!(
            "{}:{}/{}/{}#{}",
            repository.forge, repository.host, repository.owner, repository.name, reference.number
        )
        .to_lowercase(),
    )
}

macro_rules! string_enum {
    ($name:ident { $($variant:ident => $text:literal),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "kebab-case")]
        pub enum $name { $($variant),+ }
        impl $name {
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(self.as_str()) }
        }
    };
}

string_enum!(ChangeRequestState { Open => "open", Closed => "closed", Merged => "merged" });
string_enum!(CheckState { Pending => "pending", Success => "success", Failure => "failure", Neutral => "neutral", Skipped => "skipped", Cancelled => "cancelled" });
string_enum!(ChecksRollup { None => "none", Pending => "pending", Success => "success", Failure => "failure" });
string_enum!(Mergeability { Mergeable => "mergeable", Conflicting => "conflicting", Unknown => "unknown" });
string_enum!(ReviewDecision { Approved => "approved", ChangesRequested => "changes-requested", ReviewRequired => "review-required", None => "none" });
string_enum!(MergeMethod { Merge => "merge", Squash => "squash", Rebase => "rebase" });
string_enum!(BranchUpdateMethod { Merge => "merge", Rebase => "rebase" });
string_enum!(ReviewVerdict { Approved => "approved", ChangesRequested => "changes-requested", Commented => "commented", Dismissed => "dismissed" });
string_enum!(ReviewerKind { User => "user", Bot => "bot", Team => "team" });
string_enum!(IssueState { Open => "open", Closed => "closed" });
string_enum!(DiffSide { L => "L", R => "R" });
string_enum!(ThreadSubject { Line => "line", File => "file" });
string_enum!(ForgeReviewEvent { Comment => "comment", Approve => "approve", RequestChanges => "request-changes" });
string_enum!(ForgeViewedState { Viewed => "viewed", Unviewed => "unviewed", Dismissed => "dismissed" });
string_enum!(ForgeViewerFilter { ReviewRequested => "review-requested", Authored => "authored", Involved => "involved" });
string_enum!(ChangeRequestNoun { PullRequest => "pull-request", MergeRequest => "merge-request" });

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeRequestCheck {
    pub name: String,
    pub state: CheckState,
    pub url: Option<String>,
    pub workflow: Option<String>,
    pub started_at: Option<String>,
    pub completed_at: Option<String>,
    pub rerun: Option<ForgeCheckId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
pub struct ChangeRequestIssue {
    pub repository: ForgeRepository,
    pub number: u64,
    pub title: String,
    pub state: IssueState,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChangeRequestSnapshot {
    pub reference: ChangeRequestRef,
    pub url: String,
    pub title: String,
    pub state: ChangeRequestState,
    pub draft: bool,
    pub author: Option<String>,
    pub head_branch: String,
    pub head_sha: String,
    pub base_branch: String,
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

/// The fields of a snapshot that list views need. Rust has no structural pick
/// type, so the brief is a distinct value with a lossless conversion from a
/// snapshot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeRequestBrief {
    pub reference: ChangeRequestRef,
    pub url: String,
    pub title: String,
    pub state: ChangeRequestState,
    pub draft: bool,
    pub mergeability: Mergeability,
    pub review_decision: ReviewDecision,
    pub checks_rollup: ChecksRollup,
}

impl From<&ChangeRequestSnapshot> for ChangeRequestBrief {
    fn from(snapshot: &ChangeRequestSnapshot) -> Self {
        Self {
            reference: snapshot.reference.clone(),
            url: snapshot.url.clone(),
            title: snapshot.title.clone(),
            state: snapshot.state,
            draft: snapshot.draft,
            mergeability: snapshot.mergeability,
            review_decision: snapshot.review_decision,
            checks_rollup: snapshot.checks_rollup,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
pub struct ForgeFailure {
    pub code: ForgeFailureCode,
    pub message: String,
}

impl ForgeFailureCode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotFound => "not-found",
            Self::Unauthenticated => "unauthenticated",
            Self::TooLarge => "too-large",
            Self::Stale => "stale",
            Self::RateLimited => "rate-limited",
            Self::Unsupported => "unsupported",
            Self::Unavailable => "unavailable",
        }
    }
}

impl ForgeFailure {
    pub fn new(code: ForgeFailureCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
    pub fn unavailable(error: impl fmt::Display) -> Self {
        Self::new(ForgeFailureCode::Unavailable, error.to_string())
    }
    pub fn unsupported(message: impl Into<String>) -> Self {
        Self::new(ForgeFailureCode::Unsupported, message)
    }
    pub fn stale(message: impl Into<String>) -> Self {
        Self::new(ForgeFailureCode::Stale, message)
    }
}

impl fmt::Display for ForgeFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message)
    }
}
impl std::error::Error for ForgeFailure {}

pub type ForgeRead<T> = Result<T, ForgeFailure>;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ChangeRequestUpdate {
    Snapshot {
        key: ChangeRequestKey,
        fetched_at: u64,
        snapshot: Box<ChangeRequestSnapshot>,
    },
    Failure {
        key: ChangeRequestKey,
        fetched_at: u64,
        failure: ForgeFailure,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ChangeRequestBriefUpdate {
    Brief {
        key: ChangeRequestKey,
        fetched_at: u64,
        brief: Box<ChangeRequestBrief>,
    },
    Failure {
        key: ChangeRequestKey,
        fetched_at: u64,
        failure: ForgeFailure,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MergeRequest {
    pub method: MergeMethod,
    pub head_sha: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BranchUpdateRequest {
    pub method: BranchUpdateMethod,
    pub head_sha: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeRerunRequest {
    pub head_sha: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewerRequester {
    pub kind: ReviewerKind,
    pub login: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeReviewersRequest {
    pub reviewers: Vec<ReviewerRequester>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeReviewerCandidate {
    pub login: String,
    pub name: Option<String>,
    pub avatar_url: Option<String>,
    pub suggested: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeLineComment {
    pub path: String,
    pub side: DiffSide,
    pub start_line: u64,
    pub end_line: u64,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ForgeReviewRequest {
    Comment {
        head_sha: String,
        comment: ForgeLineComment,
    },
    Review {
        head_sha: String,
        event: ForgeReviewEvent,
        body: String,
        comments: Vec<ForgeLineComment>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeAnchor {
    pub commit: String,
    pub start_line: u64,
    pub end_line: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeCommentAuthor {
    pub login: String,
    pub avatar_url: Option<String>,
    pub bot: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeReviewComment {
    pub id: ForgeCommentId,
    pub author: Option<ForgeCommentAuthor>,
    /// Markdown source as written. Readers must not render embedded HTML as HTML.
    pub body: String,
    pub created_at: String,
    pub pending: bool,
    pub url: Option<String>,
    pub viewer_can_edit: bool,
    pub viewer_can_delete: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeReviewThread {
    pub id: ForgeThreadId,
    pub path: String,
    pub side: DiffSide,
    pub subject: ThreadSubject,
    pub current: Option<ForgeAnchor>,
    pub original: Option<ForgeAnchor>,
    pub diff_hunk: Option<String>,
    pub resolved: bool,
    pub viewer_can_reply: bool,
    pub viewer_can_resolve: bool,
    pub comments: Vec<ForgeReviewComment>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgePendingReview {
    pub id: ForgeReviewId,
    pub comments: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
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
pub enum ForgeReviewWrite {
    Reply {
        head_sha: String,
        thread: ForgeThreadId,
        body: String,
        pending: bool,
    },
    Resolve {
        head_sha: String,
        thread: ForgeThreadId,
        resolved: bool,
    },
    EditComment {
        head_sha: String,
        comment: ForgeCommentId,
        body: String,
    },
    DeleteComment {
        head_sha: String,
        comment: ForgeCommentId,
    },
    AddPending {
        head_sha: String,
        comment: ForgeLineComment,
    },
    SubmitPending {
        head_sha: String,
        review: ForgeReviewId,
        event: ForgeReviewEvent,
        body: String,
    },
    DiscardPending {
        head_sha: String,
        review: ForgeReviewId,
    },
}

impl ForgeReviewWrite {
    pub fn head_sha(&self) -> &str {
        match self {
            Self::Reply { head_sha, .. }
            | Self::Resolve { head_sha, .. }
            | Self::EditComment { head_sha, .. }
            | Self::DeleteComment { head_sha, .. }
            | Self::AddPending { head_sha, .. }
            | Self::SubmitPending { head_sha, .. }
            | Self::DiscardPending { head_sha, .. } => head_sha,
        }
    }

    pub fn write_kind(&self) -> &'static str {
        match self {
            Self::Reply { .. } => "reply",
            Self::Resolve { .. } => "resolve",
            Self::EditComment { .. } => "edit-comment",
            Self::DeleteComment { .. } => "delete-comment",
            Self::AddPending { .. } => "add-pending",
            Self::SubmitPending { .. } => "submit-pending",
            Self::DiscardPending { .. } => "discard-pending",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WriteFailureCode {
    Unsupported,
    Stale,
    Failed,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "ok", rename_all = "kebab-case")]
pub enum ForgeReviewWriteResult {
    #[serde(rename = "true")]
    Ok,
    #[serde(rename = "false")]
    Failed {
        code: WriteFailureCode,
        message: String,
    },
}

impl ForgeReviewWriteResult {
    pub fn failed(code: WriteFailureCode, message: impl Into<String>) -> Self {
        Self::Failed {
            code,
            message: message.into(),
        }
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "ok", rename_all = "kebab-case")]
pub enum ForgeReviewResult {
    #[serde(rename = "true")]
    Ok { url: String },
    #[serde(rename = "false")]
    Failed {
        code: WriteFailureCode,
        message: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ActionFailureCode {
    Unauthenticated,
    Stale,
    Failed,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeActionFailure {
    pub code: ActionFailureCode,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeCommit {
    pub sha: String,
    pub parent: Option<String>,
    pub title: String,
    pub author: Option<String>,
    pub authored_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeCommitList {
    pub head_sha: String,
    /// Commits oldest first, ending with the head unless truncated.
    pub commits: Vec<ForgeCommit>,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeViewedFiles {
    pub head_sha: String,
    pub files: BTreeMap<String, ForgeViewedState>,
    pub truncated: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeViewedRequest {
    pub path: String,
    pub viewed: bool,
    pub head_sha: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeViewerCapability {
    pub hosts: Vec<String>,
    pub filters: HashSet<ForgeViewerFilter>,
    pub max_items: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeViewerSource {
    pub forge: String,
    pub hosts: Vec<String>,
    pub filters: HashSet<ForgeViewerFilter>,
    pub max_items: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewerRepository {
    pub owner: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeViewerQuery {
    pub host: String,
    pub filter: ForgeViewerFilter,
    pub repository: Option<ViewerRepository>,
    pub limit: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeRequestViewerReview {
    pub verdict: ReviewVerdict,
    pub reviewed_sha: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewerRequest {
    pub team: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChangeRequestSummary {
    pub reference: ChangeRequestRef,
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

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ForgeViewerList {
    pub viewer: String,
    pub items: Vec<ChangeRequestSummary>,
    pub total: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeRequestLabel {
    pub name: String,
    /// Six-digit hexadecimal color without `#` when the host reports one.
    pub color: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeRequestDescription {
    /// Markdown source; may contain raw HTML that readers must not interpret.
    pub body: String,
    pub labels: Vec<ChangeRequestLabel>,
    pub labels_truncated: bool,
    pub images: BTreeMap<String, String>,
    pub images_expire_at: Option<String>,
    pub created_at: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignInCommand {
    pub command: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReadinessState {
    Ready,
    Unauthenticated,
    Unavailable,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeReadiness {
    pub state: ReadinessState,
    pub message: Option<String>,
    pub sign_in: Option<SignInCommand>,
}

/// Cooperative cancellation passed across provider boundaries.
#[derive(Clone, Debug, Default)]
pub struct Cancellation {
    cancelled: Arc<AtomicBool>,
}

impl Cancellation {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
    pub fn throw_if_cancelled(&self) -> Result<(), ForgeFailure> {
        if self.is_cancelled() {
            Err(ForgeFailure::new(
                ForgeFailureCode::Unavailable,
                "operation cancelled",
            ))
        } else {
            Ok(())
        }
    }
}

/// Host-specific access registered with the forge service.
///
/// Every method is object-safe through `async_trait`; optional TypeScript
/// methods are represented on [`ForgeProviderCapabilities`] so the registry can
/// enforce the exact same capability pairings (for example `commits` and
/// `compare` are implemented together or not at all).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ForgeProviderCapabilities {
    pub viewer: Option<ForgeViewerCapability>,
    pub descriptions: bool,
    pub submit_reviews: bool,
    pub review_threads: bool,
    pub briefs: bool,
    pub checks_on_demand: bool,
    pub commits_and_compare: bool,
    pub merge_base: bool,
    pub viewed_files: bool,
    pub rerun_checks: bool,
    pub reviewer_requests: bool,
    pub branch_updates: bool,
    pub snapshot_batch_size: Option<usize>,
    pub brief_batch_size: Option<usize>,
}

#[async_trait]
pub trait ForgeProvider: Send + Sync {
    fn forge(&self) -> &str;
    fn hosts(&self) -> &[String];
    fn label(&self) -> &str;
    fn change_request_noun(&self) -> ChangeRequestNoun;
    fn capabilities(&self) -> &ForgeProviderCapabilities;

    async fn list_for_viewer(
        &self,
        query: &ForgeViewerQuery,
        cancellation: Cancellation,
    ) -> ForgeRead<ForgeViewerList>;
    async fn count_for_viewer(
        &self,
        host: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<HashMap<ForgeViewerFilter, u64>>;
    async fn read_description(
        &self,
        reference: &ChangeRequestRef,
        cancellation: Cancellation,
    ) -> ForgeRead<ChangeRequestDescription>;
    async fn submit_review(
        &self,
        reference: &ChangeRequestRef,
        request: ForgeReviewRequest,
        cancellation: Cancellation,
    ) -> ForgeReviewResult;
    async fn read_review(
        &self,
        reference: &ChangeRequestRef,
        head_sha: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<ForgeReviewData>;
    async fn write_review(
        &self,
        reference: &ChangeRequestRef,
        write: ForgeReviewWrite,
        cancellation: Cancellation,
    ) -> ForgeReviewWriteResult;

    fn repository_from_remote(&self, url: &str) -> Option<ForgeRepository>;
    fn change_request_from_url(&self, url: &str) -> Option<ChangeRequestRef>;
    fn change_request_url(&self, reference: &ChangeRequestRef) -> String;

    async fn fetch(
        &self,
        references: &[ChangeRequestRef],
        cancellation: Cancellation,
    ) -> HashMap<ChangeRequestKey, ForgeRead<ChangeRequestSnapshot>>;
    async fn fetch_briefs(
        &self,
        references: &[ChangeRequestRef],
        cancellation: Cancellation,
    ) -> HashMap<ChangeRequestKey, ForgeRead<ChangeRequestBrief>> {
        let snapshots = self.fetch(references, cancellation).await;
        snapshots
            .into_iter()
            .map(|(key, read)| {
                (
                    key,
                    read.map(|snapshot| ChangeRequestBrief::from(&snapshot)),
                )
            })
            .collect()
    }
    async fn fetch_checks(
        &self,
        reference: &ChangeRequestRef,
        cancellation: Cancellation,
    ) -> ForgeRead<ChangeRequestSnapshot>;
    async fn find_by_head(
        &self,
        repository: &ForgeRepository,
        branch: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<Vec<ChangeRequestRef>>;
    async fn readiness(&self, host: &str, cancellation: Cancellation) -> ForgeReadiness;
    async fn mark_ready(
        &self,
        reference: &ChangeRequestRef,
        cancellation: Cancellation,
    ) -> Option<ForgeActionFailure>;
    async fn merge(
        &self,
        reference: &ChangeRequestRef,
        request: MergeRequest,
        cancellation: Cancellation,
    ) -> Option<ForgeActionFailure>;
    async fn diff(
        &self,
        reference: &ChangeRequestRef,
        head_sha: &str,
        cancellation: Cancellation,
        base: Option<&str>,
    ) -> ForgeRead<String>;
    async fn file_text(
        &self,
        reference: &ChangeRequestRef,
        commit: &str,
        path: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<String>;
    fn file_url(&self, reference: &ChangeRequestRef, commit: &str, path: &str) -> String;
    async fn commits(
        &self,
        reference: &ChangeRequestRef,
        cancellation: Cancellation,
    ) -> ForgeRead<ForgeCommitList>;
    async fn compare(
        &self,
        reference: &ChangeRequestRef,
        base: &str,
        head: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<String>;
    async fn merge_base(
        &self,
        reference: &ChangeRequestRef,
        base: &str,
        head: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<String>;
    async fn viewed_files(
        &self,
        reference: &ChangeRequestRef,
        head_sha: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<ForgeViewedFiles>;
    async fn set_viewed(
        &self,
        reference: &ChangeRequestRef,
        request: ForgeViewedRequest,
        cancellation: Cancellation,
    ) -> Option<ForgeActionFailure>;
    async fn rerun_checks(
        &self,
        reference: &ChangeRequestRef,
        request: ForgeRerunRequest,
        cancellation: Cancellation,
    ) -> Option<ForgeActionFailure>;
    async fn request_reviews(
        &self,
        reference: &ChangeRequestRef,
        request: ForgeReviewersRequest,
        cancellation: Cancellation,
    ) -> Option<ForgeActionFailure>;
    async fn reviewer_candidates(
        &self,
        reference: &ChangeRequestRef,
        query: &str,
        cancellation: Cancellation,
    ) -> ForgeRead<Vec<ForgeReviewerCandidate>>;
    async fn update_branch(
        &self,
        reference: &ChangeRequestRef,
        request: BranchUpdateRequest,
        cancellation: Cancellation,
    ) -> Option<ForgeActionFailure>;
}

/// Resolved intervals that pace polling.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PollIntervals {
    pub active_interval_ms: u64,
    pub idle_interval_ms: u64,
    pub max_backoff_ms: u64,
}

impl Default for PollIntervals {
    fn default() -> Self {
        Self {
            active_interval_ms: 15_000,
            idle_interval_ms: 60_000,
            max_backoff_ms: 15 * 60_000,
        }
    }
}

/// Poll cadence and fetch deadline for watched change requests.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub active_interval_ms: Option<u64>,
    pub idle_interval_ms: Option<u64>,
    pub max_backoff_ms: Option<u64>,
    pub fetch_timeout_ms: Option<u64>,
}

impl Config {
    pub fn intervals(self) -> PollIntervals {
        let defaults = PollIntervals::default();
        PollIntervals {
            active_interval_ms: self
                .active_interval_ms
                .unwrap_or(defaults.active_interval_ms),
            idle_interval_ms: self.idle_interval_ms.unwrap_or(defaults.idle_interval_ms),
            max_backoff_ms: self.max_backoff_ms.unwrap_or(defaults.max_backoff_ms),
        }
    }

    pub fn fetch_timeout(self) -> Duration {
        Duration::from_millis(self.fetch_timeout_ms.unwrap_or(30_000))
    }
}

/// A small state projection shared by the exact TypeScript cadence logic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PollState {
    pub state: ChangeRequestState,
    pub mergeability: Mergeability,
    pub checks_rollup: ChecksRollup,
}

impl From<&ChangeRequestBrief> for PollState {
    fn from(value: &ChangeRequestBrief) -> Self {
        Self {
            state: value.state,
            mergeability: value.mergeability,
            checks_rollup: value.checks_rollup,
        }
    }
}

impl From<&ChangeRequestSnapshot> for PollState {
    fn from(value: &ChangeRequestSnapshot) -> Self {
        Self {
            state: value.state,
            mergeability: value.mergeability,
            checks_rollup: value.checks_rollup,
        }
    }
}

/// Choose the delay before the poll after a status. Merged change requests stop
/// polling; closed ones continue idly to detect reopening. A first unknown
/// mergeability receives one active poll because hosts report it while they
/// compute merge state; repeated unknowns revert to idle.
pub fn next_poll_delay(
    status: PollState,
    intervals: PollIntervals,
    unknown_before: bool,
) -> Option<u64> {
    if status.state == ChangeRequestState::Merged {
        return None;
    }
    if status.state == ChangeRequestState::Closed {
        return Some(intervals.idle_interval_ms);
    }
    let computing = status.mergeability == Mergeability::Unknown && !unknown_before;
    if status.checks_rollup == ChecksRollup::Pending || computing {
        Some(intervals.active_interval_ms)
    } else {
        Some(intervals.idle_interval_ms)
    }
}

/// Exponential backoff after consecutive failed polls: active interval doubled
/// for each consecutive failure, capped at `max_backoff_ms`.
pub fn backoff_delay(failures: u32, intervals: PollIntervals) -> u64 {
    let shift = failures.min(31);
    intervals
        .active_interval_ms
        .saturating_mul(1_u64 << shift)
        .min(intervals.max_backoff_ms)
}

/// Compute when a settled watch is next due and when it may join another lane.
/// Terminal states produce neither timestamp.
pub fn wait_after_settled(settled_at_ms: u64, delay_ms: Option<u64>) -> (Option<u64>, Option<u64>) {
    delay_ms.map_or((None, None), |delay| {
        (
            Some(settled_at_ms.saturating_add(delay)),
            Some(settled_at_ms.saturating_add(delay / 2)),
        )
    })
}

/// Split a batch exactly as the TypeScript registry does. Without a provider
/// batch size all refs form one call; otherwise refs are grouped case-insensitively
/// by host, host order preserving first appearance, then cut into at most `size`.
pub fn batch_parts(
    references: &[ChangeRequestRef],
    size: Option<usize>,
) -> Vec<Vec<ChangeRequestRef>> {
    if references.is_empty() {
        return Vec::new();
    }
    let Some(size) = size.filter(|size| *size > 0) else {
        return vec![references.to_vec()];
    };
    let mut hosts: Vec<String> = Vec::new();
    let mut grouped: HashMap<String, Vec<ChangeRequestRef>> = HashMap::new();
    for reference in references {
        let host = reference.repository.host.to_lowercase();
        if !grouped.contains_key(&host) {
            hosts.push(host.clone());
        }
        grouped.entry(host).or_default().push(reference.clone());
    }
    let mut parts = Vec::new();
    for host in hosts {
        let group = grouped.remove(&host).unwrap_or_default();
        for chunk in group.chunks(size) {
            parts.push(chunk.to_vec());
        }
    }
    parts
}

/// Validate viewer access for one registered provider. The registry performs
/// this exact enforcement in TypeScript before invoking provider methods.
pub fn viewer_capability<'a>(
    capability: Option<&'a ForgeViewerCapability>,
    host: &str,
    filter: Option<ForgeViewerFilter>,
) -> Result<&'a ForgeViewerCapability, ForgeFailure> {
    let Some(capability) = capability else {
        return Err(ForgeFailure::unsupported(
            "This provider does not read viewer lists",
        ));
    };
    if !capability.hosts.iter().any(|candidate| candidate == host) {
        return Err(ForgeFailure::unsupported(format!(
            "This provider does not list change requests on {host}"
        )));
    }
    if let Some(filter) = filter {
        if !capability.filters.contains(&filter) {
            return Err(ForgeFailure::unsupported(format!(
                "This provider does not read the {filter} list"
            )));
        }
    }
    Ok(capability)
}

/// Normalize a viewer query at the capability boundary, enforcing positive
/// bounded limits before a provider is invoked.
pub fn normalize_viewer_query(
    mut query: ForgeViewerQuery,
    capability: &ForgeViewerCapability,
) -> ForgeViewerQuery {
    query.limit = query.limit.max(1).min(capability.max_items.max(1));
    query.host = query.host.to_lowercase();
    query
}

/// Serialize a provider failure as structured JSON in the exact vocabulary the
/// TypeScript events use. This helper is used by session projections and tests.
pub fn failure_json(failure: &ForgeFailure) -> serde_json::Value {
    serde_json::json!({
        "code": failure.code.as_str(),
        "message": failure.message,
    })
}

/// Run a future with a millisecond deadline and convert timeout or cancellation
/// into the provider-neutral `unavailable` read failure used by polling.
pub async fn with_fetch_deadline<T, F>(timeout: Duration, future: F) -> ForgeRead<T>
where
    F: std::future::Future<Output = ForgeRead<T>>,
{
    match tokio::time::timeout(timeout, future).await {
        Ok(result) => result,
        Err(_) => Err(ForgeFailure::new(
            ForgeFailureCode::Unavailable,
            "forge fetch timed out",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference() -> ChangeRequestRef {
        ChangeRequestRef {
            repository: ForgeRepository::new("github", "GitHub.COM", "DeepSeek-AI", "Harness"),
            number: 42,
        }
    }

    #[test]
    fn canonical_key_compares_host_path_case_insensitively() {
        assert_eq!(
            change_request_key(&reference()).0,
            "github:github.com/deepseek-ai/harness#42"
        );
    }

    #[test]
    fn merged_stops_polling_and_pending_uses_active_interval() {
        let intervals = PollIntervals {
            active_interval_ms: 10,
            idle_interval_ms: 100,
            max_backoff_ms: 1000,
        };
        assert_eq!(
            next_poll_delay(
                PollState {
                    state: ChangeRequestState::Merged,
                    mergeability: Mergeability::Mergeable,
                    checks_rollup: ChecksRollup::Pending
                },
                intervals,
                false
            ),
            None
        );
        assert_eq!(
            next_poll_delay(
                PollState {
                    state: ChangeRequestState::Open,
                    mergeability: Mergeability::Mergeable,
                    checks_rollup: ChecksRollup::Pending
                },
                intervals,
                false
            ),
            Some(10)
        );
        assert_eq!(
            next_poll_delay(
                PollState {
                    state: ChangeRequestState::Open,
                    mergeability: Mergeability::Unknown,
                    checks_rollup: ChecksRollup::Success
                },
                intervals,
                false
            ),
            Some(10)
        );
        assert_eq!(
            next_poll_delay(
                PollState {
                    state: ChangeRequestState::Open,
                    mergeability: Mergeability::Unknown,
                    checks_rollup: ChecksRollup::Success
                },
                intervals,
                true
            ),
            Some(100)
        );
    }

    #[test]
    fn backoff_doubles_and_caps() {
        let intervals = PollIntervals {
            active_interval_ms: 10,
            idle_interval_ms: 100,
            max_backoff_ms: 100,
        };
        assert_eq!(backoff_delay(1, intervals), 20);
        assert_eq!(backoff_delay(4, intervals), 100);
    }

    #[test]
    fn batching_groups_hosts_before_chunking() {
        let mut a = reference();
        let mut b = reference();
        b.repository.host = "example.com".into();
        let mut c = reference();
        c.number = 2;
        a.number = 1;
        let parts = batch_parts(&[a.clone(), b, c], Some(1));
        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0][0], a);
    }
}
