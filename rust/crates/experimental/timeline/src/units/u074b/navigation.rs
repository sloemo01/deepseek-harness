//! Detail navigation identity shared by the task tree and timed-report tabs.

use serde::{Deserialize, Serialize};

use crate::units::u053b::{ReportId, TaskId, TreeId};

/// Details stay inside the selected Timeline tab and retain their original identity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind")]
pub enum DetailTarget {
    #[serde(rename = "task")]
    Task { tree: TreeId, task: TaskId },
    #[serde(rename = "report")]
    Report { report: ReportId },
}

impl DetailTarget {
    pub fn task(tree: impl Into<TreeId>, task: impl Into<TaskId>) -> Self {
        Self::Task {
            tree: tree.into(),
            task: task.into(),
        }
    }

    pub fn report(report: impl Into<ReportId>) -> Self {
        Self::Report {
            report: report.into(),
        }
    }

    /// Stable React `key` equivalent used by native view identity.
    pub fn stable_key(&self) -> String {
        match self {
            Self::Task { tree, task } => format!("{tree}:{task}"),
            Self::Report { report } => report.clone(),
        }
    }
}
