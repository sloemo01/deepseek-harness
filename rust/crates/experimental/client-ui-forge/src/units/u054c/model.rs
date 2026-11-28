//! Platform-neutral behavior of `ChangesTab.tsx`.
//!
//! The GPUI adapter in `view.rs` consumes these state machines and pure
//! functions. Error codes, source identity strings, file filtering, initial
//! expansion, badges, and read fan-out intentionally mirror the TypeScript
//! oracle rather than approximating them.

use std::collections::{HashMap, HashSet};

use async_trait::async_trait;

use crate::units::u044::types::{
    ForgeBaseBranch, ForgeChangeRequestDiff, ForgeCommitRange, ForgeDiffFile, ForgeDiffStatus,
    ForgeFileLayer, ForgeLensKeep, ForgeLocalDiff, ForgeLocalScope, ForgeReviewWriteResult,
    ForgeViewedFiles, ReviewWriteFailureCode,
};
use crate::units::u048a::changes_address::ChangesSource;
use crate::units::u048a::changes_store::ChangesLens;
use crate::units::u048a::diff_rows::drawn_lines;
use crate::units::u048a::host_viewed::HostViewed;
use crate::units::u048a::review::ReviewSource;
use crate::units::u056a::Cancellation;

/// Files whose hunks draw more lines show the large-file notice until revealed.
pub const LARGE_FILE_LINES: usize = 1000;
/// Lines the files above may change before a file starts collapsed.
pub const OPEN_LINES: usize = 5000;

/// Locale translation callback used by the pure model.
pub type Translate<'a> = dyn Fn(&str, &[(&str, &str)]) -> String + 'a;

/// Which top-level binding the changes tab belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SourceKind {
    Local,
    Change,
}

/// Local comparison scope selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ScopeChoice {
    Uncommitted,
    Unstaged,
    Staged,
    Branch,
}

/// Review queue failure whose copy/action differs from an ordinary write failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReviewQueueError {
    Unsupported,
    Failed { message: String },
    Unknown { message: String },
}

/// A file the view scrolls to once, and the thread card it centers there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wanted {
    pub path: String,
    pub center: Option<ThreadCenter>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThreadCenter {
    pub id: String,
    pub focus: bool,
}

/// Remote failure in the exact `RemoteResult` shape the panel consumes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteFailure {
    pub code: String,
    pub message: String,
}

impl RemoteFailure {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

pub type RemoteResult<T> = Result<T, RemoteFailure>;

/// Changes of either source as the view draws them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChangesData {
    Local {
        files: Vec<ForgeDiffFile>,
        scope: ForgeLocalScope,
        base: Option<String>,
        omitted: u64,
    },
    Change {
        files: Vec<ForgeDiffFile>,
        url: String,
        head_sha: String,
        commits: Option<ForgeCommitRange>,
        local_ahead: Option<u64>,
        file_urls: HashMap<String, String>,
        viewed: Option<HostViewed>,
    },
}

impl ChangesData {
    pub fn files(&self) -> &[ForgeDiffFile] {
        match self {
            Self::Local { files, .. } | Self::Change { files, .. } => files,
        }
    }

    pub fn kind(&self) -> &'static str {
        match self {
            Self::Local { .. } => "local",
            Self::Change { .. } => "change",
        }
    }
}

/// Why the code host did not take a review write, and whether it may have applied it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WriteRefusal {
    pub message: String,
    pub unknown: bool,
}

/// Unchanged lines and expanded gaps belong to one comparison.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expansion {
    pub source: Option<String>,
    pub texts: HashMap<String, ExpansionText>,
    pub open: HashMap<String, HashMap<usize, crate::units::u048a::diff_rows::GapReveal>>,
}

impl Default for Expansion {
    fn default() -> Self {
        Self {
            source: None,
            texts: HashMap::new(),
            open: HashMap::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExpansionText {
    Loading,
    Lines(Vec<String>),
}

/// Narrow read seam injected by the host. The UI adapter supplies concrete
/// implementations; keeping it object-safe makes the read choreography testable
/// without a browser or GPUI runtime.
#[async_trait]
pub trait ChangesReads: Send + Sync {
    async fn local_diff(
        &self,
        scope: ForgeLocalScope,
        signal: Cancellation,
    ) -> RemoteResult<ForgeLocalDiff>;
    async fn change_request_diff(
        &self,
        url: &str,
        commits: Option<ForgeCommitRange>,
        signal: Cancellation,
    ) -> RemoteResult<ForgeChangeRequestDiff>;
    async fn change_request_viewed(
        &self,
        url: &str,
        head_sha: &str,
        fresh: bool,
        signal: Cancellation,
    ) -> RemoteResult<Option<ForgeViewedFiles>>;
}

/// Failures with their own message; any other failure offers a retry.
pub fn failure_key(code: &str) -> Option<&'static str> {
    match code {
        "forgePanel/not-a-checkout" => Some("checkout.none"),
        "forgePanel/no-fork-point" => Some("diff.noForkPoint"),
        "forgePanel/diff-too-large" => Some("diff.tooLarge"),
        "forgePanel/filter-config-failed" => Some("diff.filterConfigFailed"),
        "forgePanel/commits-missing" => Some("commits.missing"),
        "forgePanel/commits-not-linear" => Some("commits.notLinear"),
        _ => None,
    }
}

/// Explain a failure of the `branch` scope caused by its chosen base branch.
pub fn base_failure_of(
    failed: Option<&str>,
    base: Option<&ForgeBaseBranch>,
    t: &Translate<'_>,
) -> Option<String> {
    let key = match failed? {
        "forgePanel/base-missing" => "diff.baseMissing",
        "forgePanel/no-fork-point" => "diff.baseUnrelated",
        _ => return None,
    };
    base.map(|base| t(key, &[("base", &base.name)]))
}

/// Read the changes a view shows.
///
/// For a whole change request the host viewed-mark read runs concurrently with
/// the diff read. A stale-head viewed-mark failure refuses the whole read, as
/// in the TypeScript implementation.
pub async fn read_changes(
    source: &ChangesSource,
    scope: ForgeLocalScope,
    commits: Option<ForgeCommitRange>,
    head: Option<&str>,
    fresh: bool,
    reads: &dyn ChangesReads,
    signal: Cancellation,
) -> RemoteResult<ChangesData> {
    if matches!(source, ChangesSource::Local) {
        let result = reads.local_diff(scope.clone(), signal).await?;
        return Ok(ChangesData::Local {
            files: result.files,
            scope,
            base: result.base,
            omitted: result.omitted,
        });
    }
    let ChangesSource::Change { url } = source else {
        unreachable!("source kind was checked above")
    };
    let diff = reads.change_request_diff(url, commits.clone(), signal.clone());
    let marks = async {
        if commits.is_none() && head.is_some_and(|head| !head.is_empty()) {
            Some(
                reads
                    .change_request_viewed(url, head.unwrap_or(""), fresh, signal)
                    .await,
            )
        } else {
            None
        }
    };
    let (result, marks) = futures::join!(diff, marks);
    let result = result?;
    if let Some(Err(error)) = &marks {
        if error.code == "forgePanel/stale-head" {
            return Err(error.clone());
        }
    }
    let viewed = host_viewed_from_read(marks, &result.head_sha);
    Ok(ChangesData::Change {
        files: result.files,
        url: url.clone(),
        head_sha: result.head_sha,
        commits,
        local_ahead: result.local_ahead,
        file_urls: result.file_urls,
        viewed,
    })
}

/// Convert host viewed marks exactly as `hostViewedOf` does.
pub fn host_viewed_from_read(
    result: Option<RemoteResult<Option<ForgeViewedFiles>>>,
    head_sha: &str,
) -> Option<HostViewed> {
    match result? {
        Err(error) => Some(HostViewed::Failed {
            message: error.message,
        }),
        Ok(None) => None,
        Ok(Some(value)) if value.head_sha == head_sha => {
            Some(HostViewed::Read { files: value.files })
        }
        Ok(Some(value)) => Some(HostViewed::Failed {
            message: format!(
                "viewed marks were read at {}, the diff at {head_sha}",
                value.head_sha
            ),
        }),
    }
}

/// The ref identifying a branch comparison; null for automatic base and non-branch scopes.
pub fn base_ref_of(scope: &ForgeLocalScope) -> Option<String> {
    match scope {
        ForgeLocalScope::Branch { base, .. } => base.clone(),
        _ => None,
    }
}

/// Commits a local branch scope shows; null for all commits and other scopes.
pub fn commits_of(scope: &ForgeLocalScope) -> Option<ForgeCommitRange> {
    match scope {
        ForgeLocalScope::Branch { commits, .. } => commits.clone(),
        _ => None,
    }
}

/// The source review comments on loaded changes record.
pub fn review_source_of(data: &ChangesData) -> ReviewSource {
    match data {
        ChangesData::Local { scope, base, .. } => ReviewSource::Local {
            scope: scope_kind(scope).to_string(),
            base: base.clone(),
            base_ref: base_ref_of(scope),
            commits: commits_of(scope),
        },
        ChangesData::Change {
            url,
            head_sha,
            commits,
            ..
        } => ReviewSource::Change {
            url: url.clone(),
            head_sha: head_sha.clone(),
            commits: commits.clone(),
        },
    }
}

pub fn scope_kind(scope: &ForgeLocalScope) -> &'static str {
    match scope {
        ForgeLocalScope::Branch { .. } => "branch",
        ForgeLocalScope::Uncommitted => "uncommitted",
        ForgeLocalScope::Unstaged => "unstaged",
        ForgeLocalScope::Staged => "staged",
    }
}

/// Identity of a diff source for viewed marks.
pub fn viewed_source_of(source: &ReviewSource) -> String {
    match source {
        ReviewSource::Local {
            scope,
            base_ref,
            commits,
            ..
        } => serde_json::to_string(&serde_json::json!(["local", scope, base_ref, commits]))
            .unwrap_or_default(),
        ReviewSource::Change { url, commits, .. } => {
            serde_json::to_string(&serde_json::json!(["change", url, commits])).unwrap_or_default()
        }
    }
}

/// Viewed state of one file in the diff a reader sees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewedState {
    Viewed,
    Changed,
    Unviewed,
}

pub type ViewedMarks = HashMap<String, String>;

pub fn viewed_state_of(marks: &ViewedMarks, path: &str, digest: &str) -> ViewedState {
    match marks.get(path) {
        None => ViewedState::Unviewed,
        Some(marked) if marked == digest => ViewedState::Viewed,
        Some(_) => ViewedState::Changed,
    }
}

/// Files that start expanded: every unviewed file until files above change more than `OPEN_LINES`.
pub fn initially_open(files: &[ForgeDiffFile], marks: &ViewedMarks) -> HashSet<String> {
    let mut open = HashSet::new();
    let mut above = 0usize;
    for file in files {
        if above > OPEN_LINES {
            break;
        }
        if viewed_state_of(marks, &file.path, &file.digest) == ViewedState::Viewed {
            continue;
        }
        open.insert(file.path.clone());
        above += drawn_lines(file);
    }
    open
}

/// Whether a file shows under a layer/test filter and an optional Host lens result.
pub fn shown_by(
    file: &ForgeDiffFile,
    lens: &ChangesLens,
    hide_tests: bool,
    kept: Option<&HashMap<String, ForgeLensKeep>>,
) -> bool {
    if hide_tests && file.layer == ForgeFileLayer::Test {
        return false;
    }
    let layer_matches = match lens {
        ChangesLens::All => true,
        ChangesLens::Layer(layer) => file.layer == *layer,
    };
    layer_matches && kept.is_none_or(|kept| kept.contains_key(&file.path))
}

fn path_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// What a rename badge names: old file name, or old path when only the directory changed.
pub fn renamed_from(previous: &str, path: &str) -> String {
    let name = path_name(previous);
    if name == path_name(path) {
        previous.to_string()
    } else {
        name.to_string()
    }
}

/// Hover text of a file path: both paths of a rename, else the path.
pub fn path_tooltip_of(file: &ForgeDiffFile, t: &Translate<'_>) -> String {
    if file.status == ForgeDiffStatus::Renamed {
        if let Some(previous) = &file.previous_path {
            return t(
                "diff.renamedPath",
                &[("from", previous), ("path", &file.path)],
            );
        }
    }
    file.path.clone()
}

/// Badge after a path: how the file changed, plus untracked in a branch view.
pub fn badge_of(file: &ForgeDiffFile, data: &ChangesData, t: &Translate<'_>) -> String {
    let mut parts = Vec::new();
    match file.status {
        ForgeDiffStatus::Added => parts.push(t("diff.newFile", &[])),
        ForgeDiffStatus::Deleted => parts.push(t("diff.deletedFile", &[])),
        ForgeDiffStatus::Renamed => {
            if let Some(previous) = &file.previous_path {
                parts.push(t(
                    "diff.renamed",
                    &[("from", &renamed_from(previous, &file.path))],
                ));
            }
        }
        ForgeDiffStatus::Modified => {}
    }
    if file.untracked
        && matches!(
            data,
            ChangesData::Local {
                scope: ForgeLocalScope::Branch { .. },
                ..
            }
        )
    {
        parts.push(t("diff.badgeUncommitted", &[]));
    }
    parts.join(" · ")
}

/// Convert one review write outcome to the exact user-visible refusal classification.
pub fn write_refusal_of(
    response: RemoteResult<ForgeReviewWriteResult>,
    t: &Translate<'_>,
) -> Option<WriteRefusal> {
    match response {
        Err(error) if error.code == "forgePanel/not-bound" => Some(WriteRefusal {
            message: t("thread.writeFailed", &[("message", &error.message)]),
            unknown: false,
        }),
        Err(_) => Some(WriteRefusal {
            message: t("thread.writeUnknown", &[]),
            unknown: true,
        }),
        Ok(ForgeReviewWriteResult::Ok) => None,
        Ok(ForgeReviewWriteResult::Failure { code, message }) => match code {
            ReviewWriteFailureCode::Unsupported => Some(WriteRefusal {
                message: t("thread.writeUnsupported", &[]),
                unknown: false,
            }),
            ReviewWriteFailureCode::Failed => Some(WriteRefusal {
                message: t("thread.writeFailed", &[("message", &message)]),
                unknown: false,
            }),
            ReviewWriteFailureCode::Stale => Some(WriteRefusal {
                message: t("thread.writeStale", &[]),
                unknown: false,
            }),
            ReviewWriteFailureCode::Unknown => Some(WriteRefusal {
                message: t("thread.writeUnknown", &[]),
                unknown: true,
            }),
        },
    }
}

/// State of file expansion and one-time jump navigation in the view.
#[derive(Clone, Debug, Default)]
pub struct FileExpansionState {
    pub chosen: HashMap<String, bool>,
    pub revealed: HashSet<String>,
    pub wanted: Option<Wanted>,
    initial: Option<HashSet<String>>,
}

impl FileExpansionState {
    pub fn load(&mut self, files: &[ForgeDiffFile], marks: &ViewedMarks) {
        self.initial = Some(initially_open(files, marks));
        self.chosen
            .retain(|path, _| files.iter().any(|file| file.path == *path));
        self.revealed
            .retain(|path| files.iter().any(|file| file.path == *path));
    }

    pub fn expanded_by_default(&self, file: &ForgeDiffFile, marks: &ViewedMarks) -> bool {
        self.initial.as_ref().is_some_and(|initial| {
            initial.contains(&file.path)
                && viewed_state_of(marks, &file.path, &file.digest) != ViewedState::Viewed
        })
    }

    pub fn is_expanded(&self, file: &ForgeDiffFile, marks: &ViewedMarks) -> bool {
        self.chosen
            .get(&file.path)
            .copied()
            .unwrap_or_else(|| self.expanded_by_default(file, marks))
    }

    pub fn toggle(&mut self, file: &ForgeDiffFile, marks: &ViewedMarks) {
        let next = !self.is_expanded(file, marks);
        self.chosen.insert(file.path.clone(), next);
    }

    pub fn set_all(&mut self, files: &[ForgeDiffFile], expanded: bool) {
        self.chosen = files
            .iter()
            .map(|file| (file.path.clone(), expanded))
            .collect();
    }

    pub fn jump(&mut self, path: &str, center: Option<ThreadCenter>) {
        self.chosen.insert(path.to_string(), true);
        self.wanted = Some(Wanted {
            path: path.to_string(),
            center,
        });
    }

    /// Mark a file viewed/clear its mark locally in the exact collapse/expand choreography.
    pub fn marked(&mut self, path: &str, viewed: bool) {
        if viewed {
            self.chosen.remove(path);
        } else {
            self.chosen.insert(path.to_string(), true);
        }
    }
}

/// File actions of one section, in menu order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffFileAction {
    CopyPath { path: String },
    OpenFileInSidebar { path: String },
    OpenFileInBrowser { url: String },
}

pub fn file_actions(
    owner: &ChangesData,
    file: &ForgeDiffFile,
    checkout_root: Option<&str>,
    sidebar_available: bool,
) -> Vec<DiffFileAction> {
    let mut list = vec![DiffFileAction::CopyPath {
        path: file.path.clone(),
    }];
    if file.status == ForgeDiffStatus::Deleted {
        return list;
    }
    match owner {
        ChangesData::Local { .. } => {
            if let (Some(root), true) = (checkout_root, sidebar_available) {
                list.push(DiffFileAction::OpenFileInSidebar {
                    path: format!("{root}/{}", file.path),
                });
            }
        }
        ChangesData::Change { file_urls, .. } => {
            if let Some(url) = file_urls.get(&file.path) {
                list.push(DiffFileAction::OpenFileInBrowser { url: url.clone() });
            }
        }
    }
    list
}

/// File ordering helper used by thread navigation: first file containing `path`.
pub fn file_index(files: &[ForgeDiffFile], path: &str) -> Option<usize> {
    files.iter().position(|file| file.path == path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u044::types::{ForgeDiffHunk, ForgeDiffStatus, ForgeFileLayer};

    fn key(key: &str, params: &[(&str, &str)]) -> String {
        let mut text = key.to_string();
        for (name, value) in params {
            text.push_str(&format!("|{name}={value}"));
        }
        text
    }

    fn file(path: &str, layer: ForgeFileLayer, digest: &str, lines: usize) -> ForgeDiffFile {
        ForgeDiffFile {
            path: path.into(),
            previous_path: None,
            status: ForgeDiffStatus::Modified,
            binary: false,
            oversized: false,
            untracked: false,
            additions: lines as u64,
            deletions: 0,
            hunks: vec![ForgeDiffHunk {
                old_start: 1,
                old_lines: 0,
                new_start: 1,
                new_lines: lines as u32,
                lines: vec!["+x".repeat(lines)],
            }],
            layer,
            digest: digest.into(),
        }
    }

    #[test]
    fn rename_and_badges_match_oracle_rules() {
        assert_eq!(
            renamed_from("src/a/name.rs", "src/b/name.rs"),
            "src/a/name.rs"
        );
        assert_eq!(renamed_from("src/old.rs", "src/new.rs"), "old.rs");
        let data = ChangesData::Local {
            files: vec![],
            scope: ForgeLocalScope::Branch {
                base: None,
                commits: None,
            },
            base: None,
            omitted: 0,
        };
        let mut renamed = file("src/new.rs", ForgeFileLayer::Implementation, "d", 1);
        renamed.status = ForgeDiffStatus::Renamed;
        renamed.previous_path = Some("src/old.rs".into());
        renamed.untracked = true;
        assert_eq!(
            badge_of(&renamed, &data, &key),
            "diff.renamed|from=old.rs · diff.badgeUncommitted"
        );
    }

    #[test]
    fn filtering_and_viewed_state_match_oracle_rules() {
        let test = file("x.test.ts", ForgeFileLayer::Test, "d", 1);
        assert!(!shown_by(&test, &ChangesLens::All, true, None));
        assert!(shown_by(
            &test,
            &ChangesLens::Layer(ForgeFileLayer::Test),
            false,
            None
        ));
        assert!(!shown_by(
            &test,
            &ChangesLens::All,
            false,
            Some(&HashMap::new())
        ));
        let marks = HashMap::from([("x.test.ts".to_string(), "old".to_string())]);
        assert_eq!(
            viewed_state_of(&marks, "x.test.ts", "d"),
            ViewedState::Changed
        );
        assert_eq!(
            viewed_state_of(&marks, "x.test.ts", "old"),
            ViewedState::Viewed
        );
        assert_eq!(viewed_state_of(&marks, "other", "d"), ViewedState::Unviewed);
    }

    #[test]
    fn initial_open_stops_after_open_lines_above() {
        let mut first = file("a", ForgeFileLayer::Implementation, "a", 6000);
        first.hunks[0].lines = std::iter::repeat_n("+x".to_string(), 6000).collect();
        let second = file("b", ForgeFileLayer::Implementation, "b", 1);
        let open = initially_open(&[first, second], &HashMap::new());
        assert!(open.contains("a"));
        assert!(!open.contains("b"));
    }

    #[test]
    fn source_identities_use_json_tuple_shape() {
        let local = ReviewSource::Local {
            scope: "branch".into(),
            base: Some("main".into()),
            base_ref: Some("refs/heads/main".into()),
            commits: None,
        };
        assert_eq!(
            viewed_source_of(&local),
            "[\"local\",\"branch\",\"refs/heads/main\",null]"
        );
    }
}
