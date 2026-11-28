//! Native GPUI Agent Team Coordination UI (`agentTeam`).
//!
//! Mirrors `packages/client/ui-agent-team/src/client`:
//! - Team members with role, status (`Idle`, `Working`, `Waiting`, `Done`, `Failed`).
//! - Shared task board with status counts and assignment tracking.
//! - GPUI view: `render_agent_team_panel`.

pub mod locales;

use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    App, Div, ElementId, FontWeight, MouseButton, SharedString, Window, div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale, icon, metrics::radius};

pub const LOCALE_NAMESPACE: &str = "agentTeam";

pub fn t(locale: Locale, key: &str) -> &'static str {
    locales::lookup(locale, key)
        .or_else(|| locales::lookup(Locale::En, key))
        .unwrap_or("")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberStatus {
    Idle,
    Working,
    Waiting,
    Completed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamMemberRecord {
    pub id: String,
    pub name: String,
    pub role: String,
    pub status: MemberStatus,
    pub current_task: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TeamTaskStatus {
    Pending,
    InProgress,
    Completed,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TeamTaskRecord {
    pub id: String,
    pub title: String,
    pub assignee_id: Option<String>,
    pub status: TeamTaskStatus,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentTeamState {
    pub team_name: String,
    pub members: Vec<TeamMemberRecord>,
    pub tasks: Vec<TeamTaskRecord>,
    pub selected_member_id: Option<String>,
}

impl AgentTeamState {
    pub fn completed_task_count(&self) -> usize {
        self.tasks
            .iter()
            .filter(|t| t.status == TeamTaskStatus::Completed)
            .count()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AgentTeamAction {
    SelectMember(String),
    InspectTask(String),
    StopMember(String),
}

pub type Dispatch = Rc<dyn Fn(AgentTeamAction, &mut Window, &mut App)>;

pub fn render_agent_team_panel(
    state: &AgentTeamState,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let progress = format!("{}/{}", state.completed_task_count(), state.tasks.len());

    let mut root = div()
        .flex()
        .flex_col()
        .gap(px(12.0))
        .p(px(14.0))
        .w_full()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .text_size(px(14.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.alias_label_primary)
                        .child(SharedString::from(if state.team_name.is_empty() {
                            t(locale, "title").to_string()
                        } else {
                            state.team_name.clone()
                        })),
                )
                .child(
                    div()
                        .px(px(8.0))
                        .py(px(2.0))
                        .rounded(px(radius::PILL))
                        .bg(p.alias_bg_layer_1)
                        .text_size(px(11.0))
                        .text_color(p.alias_label_secondary)
                        .child(SharedString::from(progress)),
                ),
        );

    let mut members_box = div().flex().flex_col().gap(px(6.0));
    for m in &state.members {
        let id = m.id.clone();
        let d = Rc::clone(dispatch);
        let selected = state.selected_member_id.as_deref() == Some(m.id.as_str());
        let dot_color = match m.status {
            MemberStatus::Working => p.alias_brand_primary,
            MemberStatus::Completed => p.alias_label_secondary,
            MemberStatus::Failed => p.alias_interactive_bg_hover_danger,
            MemberStatus::Idle | MemberStatus::Waiting => p.alias_label_dimmed,
        };
        members_box = members_box.child(
            div()
                .id(ElementId::Name(SharedString::from(format!(
                    "team-member-{}",
                    m.id
                ))))
                .flex()
                .items_center()
                .justify_between()
                .px(px(10.0))
                .py(px(8.0))
                .rounded(px(radius::SM))
                .border_1()
                .border_color(if selected {
                    p.alias_border_selected
                } else {
                    p.alias_border_l1
                })
                .bg(p.alias_bg_layer_1)
                .cursor_pointer()
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    d(AgentTeamAction::SelectMember(id.clone()), w, cx);
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .min_w_0()
                        .child(
                            div()
                                .w(px(7.0))
                                .h(px(7.0))
                                .rounded(px(radius::PILL))
                                .bg(dot_color),
                        )
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(p.alias_label_primary)
                                .truncate()
                                .child(SharedString::from(m.name.clone())),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.0))
                        .text_color(p.alias_label_tertiary)
                        .child(SharedString::from(m.role.clone())),
                ),
        );
    }

    let mut tasks_box = div().flex().flex_col().gap(px(4.0));
    for task in &state.tasks {
        let tid = task.id.clone();
        let d = Rc::clone(dispatch);
        let glyph = match task.status {
            TeamTaskStatus::Completed => "check-circle-fill",
            TeamTaskStatus::InProgress => "clock-outline",
            TeamTaskStatus::Failed => "close-circle-fill",
            TeamTaskStatus::Pending => "checklist-outline",
        };
        tasks_box = tasks_box.child(
            div()
                .id(ElementId::Name(SharedString::from(format!(
                    "team-task-{}",
                    task.id
                ))))
                .flex()
                .items_center()
                .gap(px(8.0))
                .px(px(8.0))
                .py(px(6.0))
                .rounded(px(radius::SM))
                .cursor_pointer()
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    d(AgentTeamAction::InspectTask(tid.clone()), w, cx);
                })
                .child(icon(glyph).size(14.0).color(p.alias_label_secondary))
                .child(
                    div()
                        .text_size(px(12.0))
                        .text_color(p.alias_label_primary)
                        .truncate()
                        .child(SharedString::from(task.title.clone())),
                ),
        );
    }

    root = root.child(members_box).child(tasks_box);
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_eight_locales_cover_all_keys() {
        for lang in [
            Locale::En,
            Locale::Zh,
            Locale::Ja,
            Locale::Es,
            Locale::Fr,
            Locale::De,
            Locale::Ru,
            Locale::Pt,
        ] {
            for key in locales::KEYS {
                assert!(locales::lookup(lang, key).is_some(), "missing {key}");
            }
        }
    }

    #[test]
    fn counts_completed_team_tasks() {
        let state = AgentTeamState {
            team_name: "Core".into(),
            members: vec![],
            tasks: vec![
                TeamTaskRecord {
                    id: "1".into(),
                    title: "A".into(),
                    assignee_id: None,
                    status: TeamTaskStatus::Completed,
                },
                TeamTaskRecord {
                    id: "2".into(),
                    title: "B".into(),
                    assignee_id: None,
                    status: TeamTaskStatus::InProgress,
                },
            ],
            selected_member_id: None,
        };
        assert_eq!(state.completed_task_count(), 1);
    }
}
