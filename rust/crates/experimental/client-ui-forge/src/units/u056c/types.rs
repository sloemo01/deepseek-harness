//! Mirror types of the review page's client contract, transcribed from
//! `packages/experimental/client-ui-forge/src/client/review.ts` and the parts
//! of `packages/experimental/client-ui-forge/src/types.ts` the review page
//! streams read. These types conceptually belong to shared units of this
//! crate; they are defined locally so this unit is self-contained until the
//! owning units land, and they are serde-compatible with the oracle wire and
//! storage formats.

use serde::{Deserialize, Serialize};

use crate::units::u056c::forge::{ChangeRequestRef, ChangeRequestSnapshot, ForgeFailure};
use crate::units::u067a::commit_range::ForgeCommitRange;

/// A comment on consecutive lines of one side of one displayed hunk.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewComment {
    /// Repository-relative destination path, including for renamed files.
    pub path: String,
    /// Old or new side of the displayed diff.
    pub side: DiffSideLetter,
    /// First selected line, inclusive.
    #[serde(rename = "startLine")]
    pub start_line: u64,
    /// Last selected line, inclusive.
    #[serde(rename = "endLine")]
    pub end_line: u64,
    /// Complete displayed hunk captured before subsequent file changes.
    #[serde(default)]
    pub hunk: String,
    /// User's plain-text comment.
    pub body: String,
}

/// Old or new side of the displayed diff, as the persisted drafts spell it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum DiffSideLetter {
    L,
    R,
}

impl DiffSideLetter {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::L => "L",
            Self::R => "R",
        }
    }
}

/// A comment write without the captured hunk, as a review submission sends it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewLine {
    pub path: String,
    pub side: DiffSideLetter,
    #[serde(rename = "startLine")]
    pub start_line: u64,
    #[serde(rename = "endLine")]
    pub end_line: u64,
    pub body: String,
}

/// The immutable source from which a comment was selected. `commits` names
/// the consecutive commits shown instead of the whole change request or
/// `branch` scope, or is null for all of them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum ReviewSource {
    /// Local changes in a scope. `base` names what the `branch` scope
    /// compared with for the reader, and is null for other scopes; `baseRef`
    /// identifies the comparison.
    #[serde(rename = "local")]
    Local {
        scope: String,
        #[serde(default)]
        base: Option<String>,
        #[serde(rename = "baseRef", default)]
        base_ref: Option<String>,
        #[serde(default)]
        commits: Option<ForgeCommitRangeSerde>,
    },
    /// A change request; `headSha` is the commit the shown changes end at:
    /// the head, or the last chosen commit.
    #[serde(rename = "change")]
    Change {
        url: String,
        #[serde(rename = "headSha")]
        head_sha: String,
        #[serde(default)]
        commits: Option<ForgeCommitRangeSerde>,
    },
}

/// Serde shape of a commit range, camelCase-free as the oracle persists it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeCommitRangeSerde {
    pub from: String,
    pub to: String,
}

impl From<&ForgeCommitRange> for ForgeCommitRangeSerde {
    fn from(range: &ForgeCommitRange) -> Self {
        Self {
            from: range.from.clone(),
            to: range.to.clone(),
        }
    }
}

impl From<&ForgeCommitRangeSerde> for ForgeCommitRange {
    fn from(range: &ForgeCommitRangeSerde) -> Self {
        Self {
            from: range.from.clone(),
            to: range.to.clone(),
        }
    }
}

/// One selected range and the source the user saw.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewSelection {
    pub source: ReviewSource,
    pub comment: ReviewComment,
}

/// One frame of `forgePanel.changeRequestStates`: the known state of every
/// change request the reader may see first, then the states that changed or
/// became visible since the previous frame.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ForgeChangeRequestStatesFrame {
    #[serde(rename = "baseline")]
    Baseline {
        states: Vec<ForgeChangeRequestListState>,
    },
    #[serde(rename = "changed")]
    Changed {
        states: Vec<ForgeChangeRequestListState>,
    },
}

impl ForgeChangeRequestStatesFrame {
    pub fn states(&self) -> &[ForgeChangeRequestListState] {
        match self {
            Self::Baseline { states } | Self::Changed { states } => states,
        }
    }
}

/// The last polled state of one change request that a listed Session binds,
/// as the Session list shows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ForgeChangeRequestListState {
    pub url: String,
    pub title: String,
    pub state: String,
    pub draft: bool,
    #[serde(rename = "checksRollup")]
    pub checks_rollup: String,
    #[serde(rename = "reviewDecision")]
    pub review_decision: String,
    pub mergeability: String,
    /// Change request number on its code host.
    pub number: u64,
}

/// The number the review page's navigation entry shows.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeReviewCountFrame {
    /// Open change requests that ask the signed-in user for a review, summed
    /// over the hosts read, or null before any count.
    #[serde(rename = "reviewRequested")]
    pub review_requested: Option<u64>,
}

/// One change request the review page shows in full, with its latest polling
/// result.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ForgeReviewChangeRequest {
    /// Web URL the page asked for.
    pub url: String,
    /// Parsed reference.
    pub reference: ChangeRequestRef,
    /// Latest snapshot a poll returned, kept while later polls fail, or null
    /// before the first successful poll.
    pub snapshot: Option<ChangeRequestSnapshot>,
    /// Latest polling failure, when the update carries one.
    pub failure: Option<ForgeFailure>,
    /// Number of review changes announced for the change request since the
    /// panel host started.
    pub review_revision: u64,
}

/// Extension state frame marker: the review page binds no extension stream
/// and reads a fixed empty snapshot, so only the type shape matters here.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForgeExtensionState {
    pub entries: Vec<serde_json::Value>,
}
