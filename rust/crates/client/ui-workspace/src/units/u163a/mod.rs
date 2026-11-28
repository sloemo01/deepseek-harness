//! Native GPUI Workspace Browser, Workspace Picker, Session Actions, and Dialogs (`workspace`).
//!
//! Mirrors `packages/client/ui-workspace/src/client`:
//! - `WorkspaceBrowser`: sidebar workspace/session tree with expand/collapse, pinned sessions,
//!   active/running/waiting/unread indicators, archive filter, and per-session quick actions.
//! - `WorkspacePicker`: hero/composer workspace selector with directory picker trigger.
//! - Session dialogs & toasts: `render_rename_dialog`, `render_archive_confirm_dialog`,
//!   `render_row_action_toast`.

pub mod locales;

use std::collections::BTreeSet;
use std::rc::Rc;

use dsh_ui_prelude::gpui::{
    App, Div, ElementId, FontWeight, MouseButton, ScrollHandle, SharedString, Stateful, Window,
    div, prelude::*, px,
};
use dsh_ui_prelude::{ActiveTheme, Locale, icon, metrics::radius};

pub const LOCALE_NAMESPACE: &str = "workspace";

pub fn t(locale: Locale, key: &str) -> &'static str {
    locales::lookup(locale, key)
        .or_else(|| locales::lookup(Locale::En, key))
        .unwrap_or("")
}

pub fn t_fmt(locale: Locale, key: &str, vars: &[(&str, &str)]) -> String {
    let mut s = t(locale, key).to_string();
    for (k, v) in vars {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionActivity {
    Idle,
    Running,
    WaitingInput,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRowRecord {
    pub id: String,
    pub workspace_id: String,
    pub title: String,
    pub pinned: bool,
    pub archived: bool,
    pub unread: bool,
    pub activity: SessionActivity,
    pub updated_at_ms: i64,
    pub relative_time: String,
    pub branch: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceRecord {
    pub id: String,
    pub name: String,
    pub path: String,
    pub remote_label: Option<String>,
    pub missing: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastTone {
    Success,
    Warning,
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowToastState {
    pub seq: u64,
    pub text: String,
    pub tone: ToastTone,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenameTarget {
    pub session_id: String,
    pub draft_title: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveConfirmTarget {
    pub session_id: String,
    pub title: String,
    pub running: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceViewState {
    pub collapsed_workspaces: BTreeSet<String>,
    pub show_archived: bool,
    pub active_session_id: Option<String>,
    pub active_workspace_id: Option<String>,
    pub picker_open: bool,
    pub rename_dialog: Option<RenameTarget>,
    pub archive_confirm: Option<ArchiveConfirmTarget>,
    pub toast: Option<RowToastState>,
    pub can_create_session: bool,
}

impl WorkspaceViewState {
    pub fn is_workspace_expanded(&self, workspace_id: &str) -> bool {
        !self.collapsed_workspaces.contains(workspace_id)
    }

    pub fn toggle_workspace(&mut self, workspace_id: &str) {
        if !self.collapsed_workspaces.remove(workspace_id) {
            self.collapsed_workspaces.insert(workspace_id.to_string());
        }
    }

    /// Sort sessions within a workspace: pinned first, then newest `updated_at_ms` first.
    pub fn visible_sessions_for<'a>(
        &self,
        workspace_id: &str,
        sessions: &'a [SessionRowRecord],
    ) -> Vec<&'a SessionRowRecord> {
        let mut rows: Vec<&SessionRowRecord> = sessions
            .iter()
            .filter(|s| s.workspace_id == workspace_id && (self.show_archived || !s.archived))
            .collect();
        rows.sort_by(|a, b| {
            b.pinned
                .cmp(&a.pinned)
                .then_with(|| b.updated_at_ms.cmp(&a.updated_at_ms))
        });
        rows
    }

    pub fn push_toast(&mut self, text: impl Into<String>, tone: ToastTone) {
        let next_seq = self.toast.as_ref().map(|t| t.seq + 1).unwrap_or(1);
        self.toast = Some(RowToastState {
            seq: next_seq,
            text: text.into(),
            tone,
        });
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkspaceAction {
    ToggleWorkspace(String),
    SelectWorkspace(String),
    StartSession(String),
    SelectSession(String),
    ToggleShowArchived,
    TogglePinSession {
        session_id: String,
        pinned: bool,
    },
    RequestRenameSession {
        session_id: String,
        current_title: String,
    },
    ConfirmRenameSession {
        session_id: String,
        new_title: String,
    },
    CancelRenameSession,
    RequestArchiveSession {
        session_id: String,
    },
    ConfirmArchiveSession {
        session_id: String,
    },
    CancelArchiveSession,
    UnarchiveSession {
        session_id: String,
    },
    ForkSession {
        session_id: String,
    },
    ToggleUnread {
        session_id: String,
        unread: bool,
    },
    TogglePicker,
    OpenDirectoryPicker,
    DismissToast,
}

pub type Dispatch = Rc<dyn Fn(WorkspaceAction, &mut Window, &mut App)>;

/// Render the sidebar workspace & session browser.
pub fn render_workspace_browser(
    state: &WorkspaceViewState,
    workspaces: &[WorkspaceRecord],
    sessions: &[SessionRowRecord],
    _scroll: &ScrollHandle,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;

    if workspaces.is_empty() {
        let d_pick = Rc::clone(dispatch);
        return div()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(8.0))
            .py(px(24.0))
            .px(px(12.0))
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(p.alias_label_tertiary)
                    .child(t(locale, "empty.title")),
            )
            .child(
                div()
                    .id("workspace-empty-add")
                    .px(px(12.0))
                    .py(px(6.0))
                    .rounded(px(radius::SM))
                    .border_1()
                    .border_color(p.alias_border_l2)
                    .text_size(px(12.0))
                    .text_color(p.alias_label_primary)
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                        d_pick(WorkspaceAction::OpenDirectoryPicker, w, cx);
                    })
                    .child(t(locale, "addWorkspace")),
            );
    }

    let mut list = div().flex().flex_col().gap(px(6.0)).w_full();

    // Section header with Add Workspace + Archived filter toggle
    let d_add = Rc::clone(dispatch);
    let d_arch = Rc::clone(dispatch);
    list = list.child(
        div()
            .flex()
            .items_center()
            .justify_between()
            .px(px(8.0))
            .h(px(26.0))
            .child(
                div()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(p.alias_label_tertiary)
                    .child(t(locale, "sectionTitle")),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.0))
                    .child(
                        div()
                            .id("workspace-toggle-archived")
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(22.0))
                            .h(px(22.0))
                            .rounded(px(radius::XS))
                            .when(state.show_archived, |s| s.bg(p.alias_interactive_bg_hover))
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                d_arch(WorkspaceAction::ToggleShowArchived, w, cx);
                            })
                            .child(icon("archive-check-outline").size(13.0).color(
                                if state.show_archived {
                                    p.alias_brand_primary
                                } else {
                                    p.alias_label_tertiary
                                },
                            )),
                    )
                    .child(
                        div()
                            .id("workspace-header-add")
                            .flex()
                            .items_center()
                            .justify_center()
                            .w(px(22.0))
                            .h(px(22.0))
                            .rounded(px(radius::XS))
                            .cursor_pointer()
                            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                d_add(WorkspaceAction::OpenDirectoryPicker, w, cx);
                            })
                            .child(
                                icon("plus-outline")
                                    .size(13.0)
                                    .color(p.alias_label_tertiary),
                            ),
                    ),
            ),
    );

    for ws in workspaces {
        let expanded = state.is_workspace_expanded(&ws.id);
        let rows = state.visible_sessions_for(&ws.id, sessions);
        let ws_id_toggle = ws.id.clone();
        let d_toggle = Rc::clone(dispatch);
        let ws_id_new = ws.id.clone();
        let d_new = Rc::clone(dispatch);

        let mut ws_header = div()
            .id(ElementId::Name(SharedString::from(format!(
                "workspace-row-{}",
                ws.id
            ))))
            .flex()
            .items_center()
            .justify_between()
            .h(px(30.0))
            .px(px(6.0))
            .rounded(px(radius::SM))
            .cursor_pointer()
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                d_toggle(
                    WorkspaceAction::ToggleWorkspace(ws_id_toggle.clone()),
                    w,
                    cx,
                );
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .min_w_0()
                    .child(
                        icon(if expanded {
                            "chevron-down-outline"
                        } else {
                            "chevron-right-outline"
                        })
                        .size(12.0)
                        .color(p.alias_label_tertiary),
                    )
                    .child(
                        icon(if expanded {
                            "folder-open"
                        } else {
                            "folder-close"
                        })
                        .size(14.0)
                        .color(if ws.missing {
                            p.alias_label_tertiary
                        } else {
                            p.alias_label_secondary
                        }),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if ws.missing {
                                p.alias_label_tertiary
                            } else {
                                p.alias_label_primary
                            })
                            .truncate()
                            .child(SharedString::from(ws.name.clone())),
                    ),
            );

        if state.can_create_session && !ws.missing {
            ws_header = ws_header.child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "workspace-new-session-{}",
                        ws.id
                    ))))
                    .flex()
                    .items_center()
                    .justify_center()
                    .w(px(22.0))
                    .h(px(22.0))
                    .rounded(px(radius::XS))
                    .hover(move |s| s.bg(p.alias_interactive_bg_active))
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                        cx.stop_propagation();
                        d_new(WorkspaceAction::StartSession(ws_id_new.clone()), w, cx);
                    })
                    .child(
                        icon("plus-outline")
                            .size(13.0)
                            .color(p.alias_label_secondary),
                    ),
            );
        }

        let mut ws_group = div().flex().flex_col().gap(px(2.0)).child(ws_header);

        if expanded {
            for row in rows {
                let active = state.active_session_id.as_deref() == Some(row.id.as_str());
                let sid_sel = row.id.clone();
                let d_sel = Rc::clone(dispatch);
                let sid_pin = row.id.clone();
                let is_pinned = row.pinned;
                let d_pin = Rc::clone(dispatch);

                let status_dot_color = match row.activity {
                    SessionActivity::Running => Some(p.alias_brand_primary),
                    SessionActivity::WaitingInput => Some(p.alias_label_primary),
                    SessionActivity::Error => Some(p.alias_interactive_bg_hover_danger),
                    SessionActivity::Idle => {
                        if row.unread {
                            Some(p.alias_brand_primary)
                        } else {
                            None
                        }
                    }
                };

                let mut leading = div().flex().items_center().gap(px(6.0)).min_w_0();
                if let Some(dot_color) = status_dot_color {
                    leading = leading.child(
                        div()
                            .w(px(6.0))
                            .h(px(6.0))
                            .rounded(px(radius::PILL))
                            .bg(dot_color),
                    );
                }
                leading = leading.child(
                    div()
                        .text_size(px(13.0))
                        .text_color(if active {
                            p.alias_label_primary
                        } else if row.archived {
                            p.alias_label_tertiary
                        } else {
                            p.alias_label_secondary
                        })
                        .truncate()
                        .child(SharedString::from(row.title.clone())),
                );

                let session_row = div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "session-row-{}",
                        row.id
                    ))))
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(32.0))
                    .pl(px(22.0))
                    .pr(px(6.0))
                    .rounded(px(radius::SM))
                    .when(active, |s| s.bg(p.alias_interactive_bg_hover))
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                        d_sel(WorkspaceAction::SelectSession(sid_sel.clone()), w, cx);
                    })
                    .child(leading)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.0))
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .text_color(p.alias_label_tertiary)
                                    .child(SharedString::from(row.relative_time.clone())),
                            )
                            .child(
                                div()
                                    .id(ElementId::Name(SharedString::from(format!(
                                        "session-pin-{}",
                                        row.id
                                    ))))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .w(px(18.0))
                                    .h(px(18.0))
                                    .rounded(px(radius::XS))
                                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                        cx.stop_propagation();
                                        d_pin(
                                            WorkspaceAction::TogglePinSession {
                                                session_id: sid_pin.clone(),
                                                pinned: !is_pinned,
                                            },
                                            w,
                                            cx,
                                        );
                                    })
                                    .child(
                                        icon(if is_pinned { "pin-fill" } else { "pin-outline" })
                                            .size(11.0)
                                            .color(if is_pinned {
                                                p.alias_brand_primary
                                            } else {
                                                p.alias_label_tertiary
                                            }),
                                    ),
                            ),
                    );
                ws_group = ws_group.child(session_row);
            }
        }
        list = list.child(ws_group);
    }

    list
}

/// Render the workspace picker control (used in the conversation hero and modals).
pub fn render_workspace_picker(
    state: &WorkspaceViewState,
    workspaces: &[WorkspaceRecord],
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Div {
    let p = cx.theme().palette;
    let active_ws = state
        .active_workspace_id
        .as_deref()
        .and_then(|id| workspaces.iter().find(|w| w.id == id))
        .or_else(|| workspaces.first());

    let d_toggle = Rc::clone(dispatch);
    let mut wrap = div().flex().flex_col().gap(px(4.0)).child(
        div()
            .id("workspace-picker-trigger")
            .flex()
            .items_center()
            .gap(px(6.0))
            .h(px(32.0))
            .px(px(10.0))
            .rounded(px(radius::SM))
            .border_1()
            .border_color(p.alias_border_l2)
            .bg(p.alias_bg_layer_1)
            .cursor_pointer()
            .hover(move |s| s.bg(p.alias_interactive_bg_hover))
            .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                d_toggle(WorkspaceAction::TogglePicker, w, cx);
            })
            .child(
                icon("folder-open-outline")
                    .size(14.0)
                    .color(p.alias_label_secondary),
            )
            .child(
                div()
                    .text_size(px(13.0))
                    .text_color(p.alias_label_primary)
                    .truncate()
                    .child(SharedString::from(
                        active_ws
                            .map(|w| w.name.clone())
                            .unwrap_or_else(|| t(locale, "picker.placeholder").to_string()),
                    )),
            )
            .child(
                icon("chevrons-up-down-outline")
                    .size(13.0)
                    .color(p.alias_label_tertiary),
            ),
    );

    if state.picker_open {
        let mut menu = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .p(px(4.0))
            .rounded(px(radius::MD))
            .border_1()
            .border_color(p.alias_border_l2)
            .bg(p.alias_bg_layer_2);

        for ws in workspaces {
            let selected = active_ws.map(|a| a.id.as_str()) == Some(ws.id.as_str());
            let id = ws.id.clone();
            let d = Rc::clone(dispatch);
            menu = menu.child(
                div()
                    .id(ElementId::Name(SharedString::from(format!(
                        "workspace-picker-item-{}",
                        ws.id
                    ))))
                    .flex()
                    .items_center()
                    .justify_between()
                    .h(px(30.0))
                    .px(px(8.0))
                    .rounded(px(radius::SM))
                    .when(selected, |s| s.bg(p.alias_interactive_bg_hover))
                    .cursor_pointer()
                    .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                    .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                        d(WorkspaceAction::SelectWorkspace(id.clone()), w, cx);
                    })
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(p.alias_label_primary)
                            .truncate()
                            .child(SharedString::from(ws.name.clone())),
                    )
                    .when(selected, |s| {
                        s.child(
                            icon("check-outline")
                                .size(13.0)
                                .color(p.alias_brand_primary),
                        )
                    }),
            );
        }

        let d_add = Rc::clone(dispatch);
        menu = menu.child(
            div()
                .id("workspace-picker-add")
                .flex()
                .items_center()
                .gap(px(6.0))
                .h(px(30.0))
                .px(px(8.0))
                .rounded(px(radius::SM))
                .border_t_1()
                .border_color(p.alias_border_l1)
                .cursor_pointer()
                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                    d_add(WorkspaceAction::OpenDirectoryPicker, w, cx);
                })
                .child(
                    icon("plus-outline")
                        .size(13.0)
                        .color(p.alias_label_secondary),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(p.alias_label_secondary)
                        .child(t(locale, "addWorkspace")),
                ),
        );
        wrap = wrap.child(menu);
    }

    wrap
}

/// Render the session archive confirmation dialog.
pub fn render_archive_confirm_dialog(
    target: &ArchiveConfirmTarget,
    locale: Locale,
    dispatch: &Dispatch,
    cx: &App,
) -> Stateful<Div> {
    let p = cx.theme().palette;
    let d_cancel = Rc::clone(dispatch);
    let d_confirm = Rc::clone(dispatch);
    let sid = target.session_id.clone();

    div()
        .id("workspace-archive-confirm-overlay")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(p.alias_bg_mask_1)
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(14.0))
                .w(px(380.0))
                .p(px(20.0))
                .rounded(px(radius::LG))
                .bg(p.alias_bg_layer_2)
                .border_1()
                .border_color(p.alias_border_l2)
                .child(
                    div()
                        .text_size(px(15.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(p.alias_label_primary)
                        .child(t(locale, "session.archiveConfirmTitle")),
                )
                .child(
                    div()
                        .text_size(px(13.0))
                        .text_color(p.alias_label_secondary)
                        .child(SharedString::from(target.title.clone())),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap(px(8.0))
                        .child(
                            div()
                                .id("workspace-archive-cancel")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(radius::SM))
                                .border_1()
                                .border_color(p.alias_border_l2)
                                .text_size(px(13.0))
                                .text_color(p.alias_label_primary)
                                .cursor_pointer()
                                .hover(move |s| s.bg(p.alias_interactive_bg_hover))
                                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                    d_cancel(WorkspaceAction::CancelArchiveSession, w, cx);
                                })
                                .child(t(locale, "cancel")),
                        )
                        .child(
                            div()
                                .id("workspace-archive-ok")
                                .px(px(12.0))
                                .py(px(6.0))
                                .rounded(px(radius::SM))
                                .bg(p.alias_brand_primary)
                                .text_size(px(13.0))
                                .text_color(p.alias_label_on_color)
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, move |_, w, cx| {
                                    d_confirm(
                                        WorkspaceAction::ConfirmArchiveSession {
                                            session_id: sid.clone(),
                                        },
                                        w,
                                        cx,
                                    );
                                })
                                .child(t(locale, "session.archive")),
                        ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_eight_locales_cover_all_keys() {
        let langs = [
            Locale::En,
            Locale::Zh,
            Locale::Ja,
            Locale::Es,
            Locale::Fr,
            Locale::De,
            Locale::Ru,
            Locale::Pt,
        ];
        for lang in langs {
            for key in locales::KEYS {
                assert!(
                    locales::lookup(lang, key).is_some(),
                    "missing {key} in {lang:?}"
                );
            }
        }
    }

    #[test]
    fn visible_sessions_sort_pinned_then_recent_and_filter_archived() {
        let mut state = WorkspaceViewState::default();
        let sessions = vec![
            SessionRowRecord {
                id: "s1".into(),
                workspace_id: "w1".into(),
                title: "Older".into(),
                pinned: false,
                archived: false,
                unread: false,
                activity: SessionActivity::Idle,
                updated_at_ms: 100,
                relative_time: "2m".into(),
                branch: None,
            },
            SessionRowRecord {
                id: "s2".into(),
                workspace_id: "w1".into(),
                title: "Pinned".into(),
                pinned: true,
                archived: false,
                unread: false,
                activity: SessionActivity::Idle,
                updated_at_ms: 50,
                relative_time: "5m".into(),
                branch: None,
            },
            SessionRowRecord {
                id: "s3".into(),
                workspace_id: "w1".into(),
                title: "Archived".into(),
                pinned: false,
                archived: true,
                unread: false,
                activity: SessionActivity::Idle,
                updated_at_ms: 200,
                relative_time: "1m".into(),
                branch: None,
            },
        ];
        let ids: Vec<&str> = state
            .visible_sessions_for("w1", &sessions)
            .into_iter()
            .map(|s| s.id.as_str())
            .collect();
        assert_eq!(ids, vec!["s2", "s1"]);

        state.show_archived = true;
        let ids_all: Vec<&str> = state
            .visible_sessions_for("w1", &sessions)
            .into_iter()
            .map(|s| s.id.as_str())
            .collect();
        assert_eq!(ids_all, vec!["s2", "s3", "s1"]);
    }
}
