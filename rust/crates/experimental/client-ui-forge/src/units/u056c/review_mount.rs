//! Pure registrations support of the review page, transcribed from
//! `packages/experimental/client-ui-forge/src/client/review-page/review-mount.ts`:
//! the panel identity, the workspace resolution of the review conversation,
//! and the storage keying of the page's review queues.
//!
//! The oracle's `registerReviewPage` wires cordis slots, the forge panel
//! Remote, and workspace/session services — host-runtime seams the native
//! shell owns. The pure decisions that registration makes are implemented
//! here so the host integration is mechanical; the missing integration hook
//! is reported with this unit.

use serde::{Deserialize, Serialize};

use crate::units::u056c::review_queue::QueueStorage;
use crate::units::u056c::review_queue::ReviewQueue;

/// Main panel and navigation row id of the review page.
pub const REVIEW_PANEL: &str = "forge-review";

/// The sidebar navigation row order of the review page.
pub const REVIEW_PANEL_ORDER: u32 = 20;

/// The last segment of a directory path, lowercase.
pub fn folder_name(path: &str) -> String {
    let parts: Vec<&str> = path
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect();
    parts.last().copied().unwrap_or("").to_lowercase()
}

/// One workspace as the conversation's connect step reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorkspaceItem {
    pub workspace_id: String,
    pub path: String,
    /// RFC 3339 update time, as the workspace list carries it.
    pub updated_at: String,
}

/// Resolve the Workspace a new conversation about the change request starts
/// in: the workspaces most recently updated first, then the one whose folder
/// name is the repository's name, else the most recently updated one.
///
/// * `workspaces` — the workspace list, in any order.
/// * `repository_name` — the change request repository's name.
///
/// Returns the chosen workspace, or `None` without any Workspace.
pub fn choose_workspace<'a>(
    workspaces: &'a [WorkspaceItem],
    repository_name: &str,
) -> Option<&'a WorkspaceItem> {
    let mut sorted: Vec<&WorkspaceItem> = workspaces.iter().collect();
    // Date.parse ordering: invalid dates sort as NaN in JavaScript, where the
    // subtraction is NaN and the sort order is implementation-defined; valid
    // RFC 3339 timestamps compare exactly.
    sorted.sort_by(|left, right| right.updated_at.cmp(&left.updated_at));
    let name = repository_name.to_lowercase();
    sorted
        .iter()
        .find(|item| folder_name(&item.path) == name)
        .copied()
        .or_else(|| sorted.first().copied())
}

/// The browser storage key of one review tab's queue, as the oracle builds it:
/// `dsh.forge-review.page.v1.` followed by the JSON-quoted occurrence id.
pub fn review_queue_key(id: &str) -> String {
    format!(
        "dsh.forge-review.page.v1.{}",
        serde_json::to_string(id).unwrap_or_else(|_| "\"\"".to_owned())
    )
}

/// Registry of the review page's per-occurrence queues: one queue per
/// occurrence signal, closed when the occurrence ends, exactly as the
/// oracle's `WeakMap<AbortSignal, ReviewQueue>` keyed them.
pub struct ReviewQueues<'a> {
    storage: &'a dyn QueueStorage,
    queues: std::collections::HashMap<String, ReviewQueue<'a>>,
}

impl<'a> ReviewQueues<'a> {
    pub fn new(storage: &'a dyn QueueStorage) -> Self {
        Self {
            storage,
            queues: std::collections::HashMap::new(),
        }
    }

    /// The queue of one occurrence, created on first use: review comments not
    /// yet published stay persisted while the page shows their change
    /// request.
    pub fn queue(&mut self, occurrence: &str, id: &str) -> &mut ReviewQueue<'a> {
        self.queues
            .entry(occurrence.to_owned())
            .or_insert_with(|| ReviewQueue::new(review_queue_key(id), self.storage))
    }

    /// The occurrence ended: close its queue, clearing its storage. Returns
    /// false when the storage clear failed, which the oracle surfaces as the
    /// `review.saveFailed` notice.
    pub fn end_occurrence(&mut self, occurrence: &str) -> bool {
        match self.queues.remove(occurrence) {
            Some(mut queue) => queue.close(),
            None => true,
        }
    }
}

/// One queued write outcome the review page reconciles, mirroring the
/// action-wiring vocabulary the oracle passes to `settled`/`reportAction`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReviewActionKind {
    Poll,
    MarkReady,
    Merge,
    RerunChecks,
    RequestReviews,
    UpdateBranch,
    Refresh,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u056c::review_queue::MemoryStorage;

    #[test]
    fn folder_names() {
        assert_eq!(folder_name("/home/user/Project"), "project");
        assert_eq!(folder_name("C:\\\\Work\\\\Repo"), "repo");
        assert_eq!(folder_name("/trailing/"), "trailing");
        assert_eq!(folder_name(""), "");
        assert_eq!(folder_name("/"), "");
    }

    #[test]
    fn workspace_choice() {
        let workspaces = vec![
            WorkspaceItem {
                workspace_id: "w1".into(),
                path: "/home/user/other".into(),
                updated_at: "2024-01-02T00:00:00Z".into(),
            },
            WorkspaceItem {
                workspace_id: "w2".into(),
                path: "/home/user/Repo".into(),
                updated_at: "2024-01-01T00:00:00Z".into(),
            },
        ];
        // The repository-named workspace wins even when it is older.
        assert_eq!(
            choose_workspace(&workspaces, "repo").map(|w| w.workspace_id.as_str()),
            Some("w2")
        );
        // Without a name match, the most recently updated wins.
        assert_eq!(
            choose_workspace(&workspaces, "unrelated").map(|w| w.workspace_id.as_str()),
            Some("w1")
        );
        assert!(choose_workspace(&[], "repo").is_none());
    }

    #[test]
    fn queue_key_matches_oracle_shape() {
        assert_eq!(
            review_queue_key("tab-1"),
            "dsh.forge-review.page.v1.\"tab-1\""
        );
    }

    #[test]
    fn queues_lifecycle() {
        let storage = MemoryStorage::new();
        let mut queues = ReviewQueues::new(&storage);
        queues.queue("occ-1", "tab-1");
        assert!(queues.end_occurrence("occ-1"));
        // Ending an unknown occurrence is not a failure.
        assert!(queues.end_occurrence("occ-1"));
    }
}
