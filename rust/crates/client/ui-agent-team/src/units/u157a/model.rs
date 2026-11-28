//! Pure presentation rules of the Agent teamwork surfaces.
//!
//! Every function in this module is a direct port of a branch in
//! `TeamBoard.tsx`, `TeamCommandRow.tsx`, `TeamModeToggle.tsx`, or
//! `TeamDisableConfirmation.tsx`; GPUI views share these decisions instead of
//! reimplementing them.

use super::copy::{TeamCopy, TeamKey};
use super::types::{
    CommandOutcome, ModelSelectionProjection, TeamCommandNode, TeamProjection, TeamTaskStatus,
    TeamTaskView,
};

/// Tasks the list shows before its fold control holds the rest back.
pub const FOLD_LIMIT: usize = 5;
/// The fold control itself occupies a row, so folding must hide at least two rows.
pub const FOLD_CONTROL_ROWS: usize = 1;
/// `ordered.length > FOLD_LIMIT + 1`.
pub const fn foldable_len(len: usize) -> bool {
    len > FOLD_LIMIT + FOLD_CONTROL_ROWS
}

/// Non-deleted tasks in source order (`visibleTasks`).
pub fn visible_tasks(team: &TeamProjection) -> Vec<&TeamTaskView> {
    team.tasks
        .iter()
        .filter(|task| task.status != TeamTaskStatus::Deleted)
        .collect()
}

/// Display order: in progress, then pending, then completed with the latest in
/// source order first. Source order stands in for completion time because the
/// task carries no completion timestamp.
pub fn list_order<'a>(tasks: &[&'a TeamTaskView]) -> Vec<&'a TeamTaskView> {
    tasks
        .iter()
        .copied()
        .filter(|task| task.status == TeamTaskStatus::InProgress)
        .chain(
            tasks
                .iter()
                .copied()
                .filter(|task| task.status == TeamTaskStatus::Pending),
        )
        .chain(
            tasks
                .iter()
                .copied()
                .filter(|task| task.status == TeamTaskStatus::Completed)
                .rev(),
        )
        .collect()
}

/// Counted progress phrase beside the section title, joined by U+2002·U+2002.
pub fn progress_label(tasks: &[&TeamTaskView], copy: TeamCopy) -> String {
    let completed = tasks
        .iter()
        .filter(|task| task.status == TeamTaskStatus::Completed)
        .count();
    let active = tasks
        .iter()
        .filter(|task| task.status == TeamTaskStatus::InProgress)
        .count();
    let pending = tasks.len() - completed - active;
    let mut parts = Vec::new();
    if completed > 0 {
        let count = completed.to_string();
        parts.push(
            copy.t_with(TeamKey::ProgressCompleted, &[("count", &count)])
                .to_string(),
        );
    }
    if active > 0 {
        let count = active.to_string();
        parts.push(
            copy.t_with(TeamKey::ProgressActive, &[("count", &count)])
                .to_string(),
        );
    }
    if pending > 0 {
        let count = pending.to_string();
        parts.push(
            copy.t_with(TeamKey::ProgressPending, &[("count", &count)])
                .to_string(),
        );
    }
    parts.join("\u{2002}·\u{2002}")
}

/// `task.ownerName ?? task.ownerId ?? t('unowned')`.
pub fn owner_label(task: &TeamTaskView, copy: TeamCopy) -> String {
    task.owner_name
        .clone()
        .or_else(|| task.owner_id.clone())
        .unwrap_or_else(|| copy.t(TeamKey::Unowned).to_string())
}

/// A pending task whose dependencies are not ready is presented as blocked.
pub fn task_blocked(task: &TeamTaskView) -> bool {
    task.status == TeamTaskStatus::Pending && !task.ready
}

/// Solid state dot semantic (`blocked ? warning : dotStates[status]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskDotState {
    Idle,
    Ongoing,
    Done,
    Warning,
    Error,
}

pub fn task_dot_state(task: &TeamTaskView) -> TaskDotState {
    if task_blocked(task) {
        TaskDotState::Warning
    } else {
        match task.status {
            TeamTaskStatus::Pending => TaskDotState::Idle,
            TeamTaskStatus::InProgress => TaskDotState::Ongoing,
            TeamTaskStatus::Completed => TaskDotState::Done,
            TeamTaskStatus::Deleted => TaskDotState::Idle,
        }
    }
}

/// Visible status copy (`blocked` overrides the lifecycle label).
pub fn task_status_label(task: &TeamTaskView, copy: TeamCopy) -> String {
    if task_blocked(task) {
        return copy.t(TeamKey::Blocked).to_string();
    }
    copy.t(match task.status {
        TeamTaskStatus::Pending => TeamKey::StatusPending,
        TeamTaskStatus::InProgress => TeamKey::StatusInProgress,
        TeamTaskStatus::Completed => TeamKey::StatusCompleted,
        TeamTaskStatus::Deleted => TeamKey::StatusPending,
    })
    .to_string()
}

/// Derived board list for one render.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BoardPlan {
    pub ordered: Vec<TeamTaskView>,
    pub shown: Vec<TeamTaskView>,
    pub foldable: bool,
    pub hidden_count: usize,
}

/// Apply enablement, ordering and the per-Session fold choice exactly as
/// `TeamBoard` does. `None` means the section body renders nothing.
pub fn board_plan(team: Option<&TeamProjection>, unfolded: bool) -> Option<BoardPlan> {
    let team = team.filter(|team| team.enabled)?;
    let ordered: Vec<TeamTaskView> = list_order(&visible_tasks(team))
        .into_iter()
        .cloned()
        .collect();
    if ordered.is_empty() && team.failure.is_none() {
        return None;
    }
    let foldable = foldable_len(ordered.len());
    let shown = if foldable && !unfolded {
        ordered[..FOLD_LIMIT].to_vec()
    } else {
        ordered.clone()
    };
    Some(BoardPlan {
        hidden_count: ordered.len().saturating_sub(FOLD_LIMIT),
        ordered,
        shown,
        foldable,
    })
}

/// Fold button label (`list.less` or `list.more` with the hidden row count).
pub fn fold_label(plan: &BoardPlan, unfolded: bool, copy: TeamCopy) -> String {
    if unfolded {
        copy.t(TeamKey::ListLess).to_string()
    } else {
        let count = plan.hidden_count.to_string();
        copy.t_with(TeamKey::ListMore, &[("count", &count)])
            .to_string()
    }
}

/// First line after JavaScript-like `/\r?\n/` splitting: CRLF is one line end,
/// LF is a line end, and a lone CR remains ordinary text.
pub fn first_crlf_line(text: &str) -> &str {
    match text.find('\n') {
        Some(index) => {
            let mut end = index;
            if end > 0 && text.as_bytes()[end - 1] == b'\r' {
                end -= 1;
            }
            &text[..end]
        }
        None => text,
    }
}

/// `commandSummary` from `TeamCommandRow.tsx`.
pub fn command_summary(node: &TeamCommandNode, copy: TeamCopy) -> String {
    let Some(outcome) = &node.outcome else {
        return copy.t(TeamKey::CommandRunning).to_string();
    };
    match outcome {
        CommandOutcome::Success { text, .. } => {
            match text.as_deref().filter(|text| !text.is_empty()) {
                Some(text) => text.to_owned(),
                None => copy.t(TeamKey::CommandDone).to_string(),
            }
        }
        CommandOutcome::Error { text, .. } => {
            let reason = text
                .as_deref()
                .map(str::trim)
                .filter(|text| !text.is_empty())
                .map(first_crlf_line)
                .filter(|line| !line.is_empty());
            match reason {
                Some(reason) => copy
                    .t_with(TeamKey::CommandFailedReason, &[("reason", reason)])
                    .to_string(),
                None => copy.t(TeamKey::CommandFailed).to_string(),
            }
        }
    }
}

/// Recorded failures and multiline output remain expandable.
pub fn command_expandable(node: &TeamCommandNode) -> bool {
    let Some(outcome) = &node.outcome else {
        return false;
    };
    let Some(body) = outcome.text() else {
        return false;
    };
    !body.is_empty() && (outcome.failed() || body.contains('\n'))
}

/// The mode summary/pane only exists for root Sessions; both child tests hide it.
pub fn root_surface_visible(addressed_child: bool, listed_child: bool) -> bool {
    !addressed_child && !listed_child
}

/// What a switch request does before any Host write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeSelection {
    /// Persist the requested value immediately.
    Write(bool),
    /// Dismiss the menu and open the Session-targeted confirmation.
    ConfirmDisable,
}

/// `select(enabled)`: disabling requires the separate confirmation whenever
/// `modelSelection` is present and has a last-used model.
pub fn mode_selection(
    enabled: bool,
    model_selection: Option<&ModelSelectionProjection>,
) -> ModeSelection {
    if !enabled && model_selection.is_some_and(|selection| selection.last_used.is_some()) {
        ModeSelection::ConfirmDisable
    } else {
        ModeSelection::Write(enabled)
    }
}

/// Switch enablement (`locked || pending || modelSelection === undefined`).
pub const fn mode_switch_disabled(
    locked: bool,
    pending: bool,
    model_selection_present: bool,
) -> bool {
    locked || pending || !model_selection_present
}

/// One confirmation form's submission state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum DisableFormState {
    #[default]
    Ready,
    Saving,
    Failed(String),
}

impl DisableFormState {
    /// Promise resolution: `null` closes the dialog, a string remains visible.
    pub fn settle(success_closed: bool, failure: Option<String>, session_matches: bool) -> Self {
        if success_closed && session_matches {
            // The owner clears the request, so the freshly reset state is never shown.
            Self::Ready
        } else {
            match failure {
                Some(message) => Self::Failed(message),
                None => Self::Ready,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_ui_prelude::locale::Locale;

    fn task(id: &str, status: TeamTaskStatus) -> TeamTaskView {
        TeamTaskView {
            id: id.into(),
            status,
            ready: true,
            ..Default::default()
        }
    }

    #[test]
    fn list_order_and_progress_match_the_oracle() {
        let tasks = vec![
            task("pending-a", TeamTaskStatus::Pending),
            task("done-old", TeamTaskStatus::Completed),
            task("active", TeamTaskStatus::InProgress),
            task("pending-b", TeamTaskStatus::Pending),
            task("done-new", TeamTaskStatus::Completed),
        ];
        let refs: Vec<&TeamTaskView> = tasks.iter().collect();
        let ordered: Vec<&str> = list_order(&refs)
            .into_iter()
            .map(|t| t.id.as_str())
            .collect();
        assert_eq!(
            ordered,
            ["active", "pending-a", "pending-b", "done-new", "done-old"]
        );
        assert_eq!(
            progress_label(&refs, TeamCopy::new(Locale::En)),
            "2 completed\u{2002}·\u{2002}1 in progress\u{2002}·\u{2002}2 pending"
        );
    }

    #[test]
    fn fold_hides_rows_only_when_two_or_more_are_held_back() {
        let mut team = TeamProjection {
            enabled: true,
            ..Default::default()
        };
        for index in 0..6 {
            team.tasks
                .push(task(&format!("task-{index}"), TeamTaskStatus::Pending));
        }
        let plan = board_plan(Some(&team), false).expect("board");
        assert_eq!(plan.shown.len(), 6);
        team.tasks.push(task("task-6", TeamTaskStatus::Pending));
        let plan = board_plan(Some(&team), false).expect("board");
        assert!(plan.foldable);
        assert_eq!(plan.shown.len(), FOLD_LIMIT);
        assert_eq!(plan.hidden_count, 2);
    }

    #[test]
    fn command_summary_and_expandability_match() {
        let copy = TeamCopy::new(Locale::En);
        let mut node = TeamCommandNode {
            seq: 1,
            time: 0,
            command_id: "c".into(),
            name: Some("team".into()),
            args: None,
            outcome: None,
        };
        assert_eq!(command_summary(&node, copy), "Running");
        node.outcome = Some(CommandOutcome::Error {
            text: Some("  first\r\nsecond  ".into()),
            source_event_seq: None,
        });
        assert_eq!(command_summary(&node, copy), "Failed: first");
        assert!(command_expandable(&node));
        node.outcome = Some(CommandOutcome::Success {
            text: Some("single".into()),
            source_event_seq: None,
        });
        assert_eq!(command_summary(&node, copy), "single");
        assert!(!command_expandable(&node));
    }

    #[test]
    fn disable_confirmation_gate_matches_model_selection() {
        assert_eq!(mode_selection(true, None), ModeSelection::Write(true));
        assert_eq!(
            mode_selection(false, Some(&ModelSelectionProjection { last_used: None })),
            ModeSelection::Write(false)
        );
        assert_eq!(
            mode_selection(
                false,
                Some(&ModelSelectionProjection {
                    last_used: Some("m".into())
                })
            ),
            ModeSelection::ConfirmDisable
        );
    }
}
