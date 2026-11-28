//! Mirror of the forge provider-neutral vocabulary the review page reads,
//! transcribed from `packages/experimental/forge/src/types.ts` as the review
//! page's oracle files import it. These types belong to the forge crate in
//! the integrated product; they are mirrored locally because the workspace
//! lockfile fixes this crate's dependency edges during the migration. Serde
//! representations match the oracle wire format exactly.

use serde::{Deserialize, Serialize};

/// Canonical identity of a change request — a string opaque to readers.
pub type ChangeRequestKey = String;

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

/// One change request (pull request or merge request) in a repository.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChangeRequestRef {
    pub repository: ForgeRepository,
    pub number: u64,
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
/// Old or new side of a diff; serializes uppercase as the wire format spells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum DiffSide {
    #[serde(rename = "L")]
    L,
    #[serde(rename = "R")]
    R,
}

impl DiffSide {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::L => "L",
            Self::R => "R",
        }
    }
}
string_enum!(ForgeReviewEvent { Comment => "comment", Approve => "approve", RequestChanges => "request-changes" });

/// One check of the head commit.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeRequestCheck {
    pub name: String,
    pub state: CheckState,
    pub url: Option<String>,
    pub workflow: Option<String>,
    #[serde(rename = "startedAt")]
    pub started_at: Option<String>,
    #[serde(rename = "completedAt")]
    pub completed_at: Option<String>,
    pub rerun: Option<String>,
}

/// One reviewer or requested reviewer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangeRequestReviewer {
    pub kind: ReviewerKind,
    pub login: String,
    #[serde(rename = "avatarUrl")]
    pub avatar_url: Option<String>,
    pub requested: bool,
    #[serde(rename = "codeOwner")]
    pub code_owner: bool,
    pub verdict: Option<ReviewVerdict>,
    #[serde(rename = "reviewedSha")]
    pub reviewed_sha: Option<String>,
}

/// Why a read failed, as the provider vocabulary classifies it.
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

/// A classified read failure with its message.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeFailure {
    pub code: ForgeFailureCode,
    pub message: String,
}

/// The latest polling snapshot of one change request.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ChangeRequestSnapshot {
    #[serde(rename = "ref")]
    pub reference: ChangeRequestRef,
    pub url: String,
    pub title: String,
    pub state: ChangeRequestState,
    pub draft: bool,
    pub author: Option<String>,
    #[serde(rename = "headBranch")]
    pub head_branch: String,
    #[serde(rename = "headSha")]
    pub head_sha: String,
    #[serde(rename = "baseBranch")]
    pub base_branch: String,
    #[serde(rename = "baseSha")]
    pub base_sha: Option<String>,
    pub additions: u64,
    pub deletions: u64,
    pub mergeability: Mergeability,
    #[serde(rename = "mergeReady")]
    pub merge_ready: bool,
    #[serde(rename = "mergeMethods")]
    pub merge_methods: Vec<MergeMethod>,
    #[serde(rename = "branchUpdates")]
    pub branch_updates: Vec<BranchUpdateMethod>,
    #[serde(rename = "reviewDecision")]
    pub review_decision: ReviewDecision,
    pub reviewers: Vec<ChangeRequestReviewer>,
    #[serde(rename = "reviewersTruncated")]
    pub reviewers_truncated: bool,
    #[serde(rename = "canRequestReviews")]
    pub can_request_reviews: bool,
    pub checks: Vec<ChangeRequestCheck>,
    #[serde(rename = "checksRollup")]
    pub checks_rollup: ChecksRollup,
    #[serde(rename = "checksTruncated")]
    pub checks_truncated: bool,
    #[serde(rename = "canRerunChecks")]
    pub can_rerun_checks: bool,
    #[serde(rename = "unresolvedThreads")]
    pub unresolved_threads: u64,
    #[serde(rename = "threadsTruncated")]
    pub threads_truncated: bool,
    #[serde(rename = "closingIssuesTruncated")]
    pub closing_issues_truncated: bool,
    #[serde(rename = "updatedAt")]
    pub updated_at: String,
    #[serde(rename = "closedAt")]
    pub closed_at: Option<String>,
}

/// One line comment of a review write.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeLineComment {
    pub path: String,
    pub side: DiffSide,
    #[serde(rename = "startLine")]
    pub start_line: u64,
    #[serde(rename = "endLine")]
    pub end_line: u64,
    pub body: String,
}

/// The write whose outcome still needs confirmation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ForgeReviewRequest {
    Comment {
        #[serde(rename = "headSha")]
        head_sha: String,
        comment: ForgeLineComment,
    },
    Review {
        #[serde(rename = "headSha")]
        head_sha: String,
        event: ForgeReviewEvent,
        body: String,
        comments: Vec<ForgeLineComment>,
    },
}
