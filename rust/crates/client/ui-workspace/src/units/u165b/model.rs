//! Platform-neutral row presentation logic from `client/rows/Rows.tsx`.
//!
//! The GPUI adapter in `view.rs` consumes these pure projections. Keeping the
//! status, title, time, path, and drag-half rules here makes them reusable by a
//! future browser-hosted Rust UI without duplicating product behavior.

use crate::units::u165a::locales::WorkspaceCopy;
use crate::units::u165a::tree::{SearchResultNode, SessionNode};

/// Drag data type carrying a dragged Session row's id.
pub const SESSION_DRAG_TYPE: &str = "application/x-dsh-session";

/// Sidebar-owned layout values needed by row copies mounted outside the sidebar.
pub const DRAG_PREVIEW_PROPERTIES: [&str; 3] = [
    "--dsh-sidebar-row-padding",
    "--dsh-sidebar-label-gap",
    "--dsh-sidebar-paint-inset",
];

/// Row display title: blank rows show the localized New Session label.
pub fn display_title(node: &SessionNode, copy: WorkspaceCopy) -> String {
    if node.blank {
        copy.t("session.new").to_string()
    } else if node.title.is_empty() {
        copy.t("session.untitled").to_string()
    } else {
        node.title.clone()
    }
}

/// Compact relative-time buckets shared with `ui-primitives/relative-time`.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RelativeTime {
    Now,
    Minutes(u64),
    Hours(u64),
    Days(u64),
    Months(u64),
    Years(u64),
}

pub fn relative_time(at_ms: u64, now_ms: u64) -> RelativeTime {
    const MINUTE: u64 = 60_000;
    const HOUR: u64 = 3_600_000;
    const DAY: u64 = 86_400_000;
    let diff = now_ms.saturating_sub(at_ms);
    if diff < MINUTE {
        RelativeTime::Now
    } else if diff < HOUR {
        RelativeTime::Minutes(diff / MINUTE)
    } else if diff < DAY {
        RelativeTime::Hours(diff / HOUR)
    } else if diff < 30 * DAY {
        RelativeTime::Days(diff / DAY)
    } else if diff < 365 * DAY {
        RelativeTime::Months(diff / (30 * DAY))
    } else {
        RelativeTime::Years(diff / (365 * DAY))
    }
}

fn localized_unit(unit: RelativeTime, copy: WorkspaceCopy) -> String {
    let (key, n) = match unit {
        RelativeTime::Now => return copy.t("time.now").to_string(),
        RelativeTime::Minutes(n) => ("time.minutes", n),
        RelativeTime::Hours(n) => ("time.hours", n),
        RelativeTime::Days(n) => ("time.days", n),
        RelativeTime::Months(n) => ("time.months", n),
        RelativeTime::Years(n) => ("time.years", n),
    };
    let n_text = n.to_string();
    copy.t_with(key, &[("n", n_text.as_str())]).to_string()
}

/// Localized compact relative time ("刚刚"/"5分钟" in zh, "now"/"5min" in en).
pub fn time_label(updated_at: u64, now: u64, copy: WorkspaceCopy) -> String {
    localized_unit(relative_time(updated_at, now), copy)
}

/// Hover-card variant: distances wrap in the ago template; the now bucket stays bare.
pub fn hover_time_label(updated_at: u64, now: u64, copy: WorkspaceCopy) -> String {
    let unit = relative_time(updated_at, now);
    if unit == RelativeTime::Now {
        copy.t("time.now").to_string()
    } else {
        let value = localized_unit(unit, copy);
        copy.t_with("time.ago", &[("t", value.as_str())])
            .to_string()
    }
}

/// Absolute creation time through the dictionary's date template, in the
/// runtime's local timezone as `new Date(createdAt)` is in the browser source.
pub fn created_label(created_at: i64, copy: WorkspaceCopy) -> String {
    use dsh_prelude::chrono::{Local, TimeZone};
    let date_time = Local
        .timestamp_millis_opt(created_at)
        .single()
        .unwrap_or_else(|| {
            Local
                .timestamp_millis_opt(0)
                .single()
                .expect("epoch is valid")
        });
    let y = date_time.format("%Y").to_string();
    let m = date_time.format("%-m").to_string();
    let d = date_time.format("%-d").to_string();
    let date = copy
        .t_with(
            "date.ymd",
            &[("y", y.as_str()), ("m", m.as_str()), ("d", d.as_str())],
        )
        .to_string();
    let time = format!("{date} {}", date_time.format("%H:%M"));
    copy.t_with("hover.created", &[("time", time.as_str())])
        .to_string()
}

/// Pointer-position half of a row (insert line above or below).
pub fn row_half(client_y: f32, row_top: f32, row_height: f32) -> DropHalf {
    if client_y < row_top + row_height / 2.0 {
        DropHalf::Before
    } else {
        DropHalf::After
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DropHalf {
    Before,
    After,
}

/// Visual states of the shared status dot.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum StateDotState {
    Ongoing,
    Warning,
    Error,
    Done,
    Idle,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SessionStatus {
    pub state: StateDotState,
    pub label: String,
    /// Compact text that replaces the Session row's update time.
    pub trailing_label: Option<String>,
}

/// Facts consumed by the row status precedence rule.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SessionStatusFacts {
    pub pending_interaction: Option<crate::units::u165a::model::SessionPendingInteractionStatus>,
    pub running: bool,
    pub running_subagent_count: usize,
    pub completed: bool,
    pub failed: bool,
}

impl From<&SessionNode> for SessionStatusFacts {
    fn from(node: &SessionNode) -> Self {
        Self {
            pending_interaction: node.pending_interaction,
            running: node.running,
            running_subagent_count: node.running_subagent_count,
            completed: node.completed,
            failed: node.failed,
        }
    }
}

impl From<&SearchResultNode> for SessionStatusFacts {
    fn from(node: &SearchResultNode) -> Self {
        Self {
            pending_interaction: node.pending_interaction,
            running: node.running,
            running_subagent_count: node.running_subagent_count,
            completed: node.completed,
            failed: node.failed,
        }
    }
}

/// Session status presentation; pending interaction is primary and live activity
/// outranks completion reminders.
pub fn session_statuses(facts: SessionStatusFacts, copy: WorkspaceCopy) -> Vec<SessionStatus> {
    use crate::units::u165a::model::SessionPendingInteractionStatus as Pending;
    let subagents = (facts.running_subagent_count > 0).then(|| {
        let key = if facts.running_subagent_count == 1 {
            "status.subagentsRunning.one"
        } else {
            "status.subagentsRunning.other"
        };
        let n = facts.running_subagent_count.to_string();
        SessionStatus {
            state: StateDotState::Ongoing,
            label: copy.t_with(key, &[("n", n.as_str())]).to_string(),
            trailing_label: None,
        }
    });
    let pending = facts.pending_interaction.map(|kind| {
        let (label_key, trailing_key) = match kind {
            Pending::Approval => ("status.waitingApproval", "status.compact.approval"),
            Pending::PlanReview => ("status.planReview", "status.compact.planReview"),
            Pending::Question => ("status.waitingAnswer", "status.compact.answer"),
        };
        SessionStatus {
            state: StateDotState::Warning,
            label: copy.t(label_key).to_string(),
            trailing_label: Some(copy.t(trailing_key).to_string()),
        }
    });
    let completion = if facts.failed {
        SessionStatus {
            state: StateDotState::Error,
            label: copy.t("status.failed").to_string(),
            trailing_label: None,
        }
    } else {
        SessionStatus {
            state: StateDotState::Done,
            label: copy.t("status.unread").to_string(),
            trailing_label: None,
        }
    };
    let unread = facts.completed.then_some(completion.clone());
    let mut out = Vec::new();
    if let Some(pending) = pending {
        out.push(pending);
        if let Some(subagents) = subagents {
            out.push(subagents);
        }
        if let Some(unread) = unread {
            out.push(unread);
        }
        return out;
    }
    if facts.running {
        out.push(SessionStatus {
            state: StateDotState::Ongoing,
            label: copy.t("status.running").to_string(),
            trailing_label: None,
        });
        if let Some(subagents) = subagents {
            out.push(subagents);
        }
        if let Some(unread) = unread {
            out.push(unread);
        }
        return out;
    }
    if let Some(subagents) = subagents {
        out.push(subagents);
        if let Some(unread) = unread {
            out.push(unread);
        }
        return out;
    }
    if facts.completed {
        return vec![completion];
    }
    vec![SessionStatus {
        state: StateDotState::Idle,
        label: copy.t("status.idle").to_string(),
        trailing_label: None,
    }]
}

/// Archived hover cards show live activity but suppress idle and unread reminders.
pub fn hover_card_statuses(node: &SessionNode, copy: WorkspaceCopy) -> Vec<SessionStatus> {
    let mut facts = SessionStatusFacts::from(node);
    if node.archived {
        facts.completed = false;
    }
    session_statuses(facts, copy)
        .into_iter()
        .filter(|status| !(node.archived && status.state == StateDotState::Idle))
        .collect()
}

/// Abbreviate a POSIX home directory for display, exactly as
/// `abbreviateHomePath` in `dsh-util-workspace-path`.
pub fn abbreviate_home_path(path: &str, home: Option<&str>) -> String {
    let Some(home) = home.filter(|home| !home.is_empty()) else {
        return path.to_owned();
    };
    if is_windows_style_path(path) || is_windows_style_path(home) {
        return path.to_owned();
    }
    let root = home.trim_end_matches('/');
    if root.is_empty() || root == "/" {
        return path.to_owned();
    }
    if path.trim_end_matches('/') == root {
        "~".to_owned()
    } else if let Some(rest) = path.strip_prefix(root) {
        if rest.starts_with('/') {
            format!("~{rest}")
        } else {
            path.to_owned()
        }
    } else {
        path.to_owned()
    }
}

fn is_windows_style_path(value: &str) -> bool {
    let bytes = value.as_bytes();
    (bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\'))
        || value.starts_with("\\\\")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u165a::locales::workspace_copy;
    use crate::units::u165a::model::SessionPendingInteractionStatus;
    use dsh_ui_prelude::Locale;

    #[test]
    fn status_precedence_matches_pending_running_subagent_completion() {
        let copy = workspace_copy(Locale::En);
        let statuses = session_statuses(
            SessionStatusFacts {
                pending_interaction: Some(SessionPendingInteractionStatus::Approval),
                running: true,
                running_subagent_count: 2,
                completed: true,
                failed: false,
            },
            copy,
        );
        assert_eq!(statuses[0].state, StateDotState::Warning);
        assert_eq!(statuses[0].trailing_label.as_deref(), Some("Approval"));
        assert_eq!(statuses[1].label, "2 subagents running");
        assert_eq!(statuses[2].label, "Unread");
    }

    #[test]
    fn time_buckets_and_home_abbreviation_are_exact() {
        let copy = workspace_copy(Locale::En);
        assert_eq!(time_label(0, 30_000, copy), "now");
        assert_eq!(time_label(0, 5 * 60_000, copy), "5min");
        assert_eq!(hover_time_label(0, 2 * 3_600_000, copy), "2h ago");
        assert_eq!(
            abbreviate_home_path("/home/u/repo", Some("/home/u")),
            "~/repo"
        );
        assert_eq!(abbreviate_home_path("/home/u", Some("/home/u/")), "~");
        assert_eq!(
            abbreviate_home_path("C:\\u\\repo", Some("C:\\u")),
            "C:\\u\\repo"
        );
    }

    #[test]
    fn row_half_uses_the_midpoint() {
        assert_eq!(row_half(9.0, 10.0, 20.0), DropHalf::Before);
        assert_eq!(row_half(20.0, 10.0, 20.0), DropHalf::After);
    }
}
