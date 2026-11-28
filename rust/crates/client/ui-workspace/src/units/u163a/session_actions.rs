//! Session row actions, structured menu entries, dialogs, and keyed notices.

use dsh_ui_prelude::gpui::SharedString;

use crate::units::u163a::locales::{WorkspaceCopy, interpolate};
use crate::units::u163a::model::SessionId;

#[derive(Clone, Debug, PartialEq)]
pub struct SessionActivityItem {
    pub id: String,
    pub label: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionActivityFamily {
    pub kind: String,
    pub items: Vec<SessionActivityItem>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionArchiveConfirmRequest {
    pub session_id: SessionId,
    pub display_title: String,
    pub activity: Vec<SessionActivityFamily>,
}

/// One family's stop-and-archive line, including the generic merged-provider fallback.
pub fn activity_line(copy: WorkspaceCopy, entry: &SessionActivityFamily) -> String {
    let n = entry.items.len();
    let names = entry
        .items
        .iter()
        .map(|item| item.label.clone().unwrap_or_else(|| item.id.clone()))
        .collect::<Vec<_>>()
        .join(&copy.t("archive.confirm.listSeparator"));
    let plural = if n == 1 { "one" } else { "other" };
    let n_text = n.to_string();
    let params: Vec<(&str, &str)> = vec![
        ("n", n_text.as_str()),
        ("names", names.as_str()),
        ("kind", entry.kind.as_str()),
    ];
    let key = match entry.kind.as_str() {
        "turn" => return copy.t("archive.confirm.turn").to_string(),
        "subagent" => format!("archive.confirm.subagents.{plural}"),
        "job" => format!("archive.confirm.jobs.{plural}"),
        "schedule" => format!("archive.confirm.schedules.{plural}"),
        _ => format!("archive.confirm.other.{plural}"),
    };
    interpolate(copy.template(&key).unwrap_or(&key), &params)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ArchiveButton {
    Archive,
    Unarchive,
    Hidden,
}

pub fn archive_button(
    archived: bool,
    archive_allowed: bool,
    unarchive_allowed: bool,
) -> ArchiveButton {
    if archived {
        if unarchive_allowed {
            ArchiveButton::Unarchive
        } else {
            ArchiveButton::Hidden
        }
    } else if archive_allowed {
        ArchiveButton::Archive
    } else {
        ArchiveButton::Hidden
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PinButton {
    Pin,
    Unpin,
    Hidden,
}

/// Archived rows never show pin actions; a pinned row keeps its unpin affordance
/// visible even when the pointer is not hovering the row.
pub fn pin_button(
    pinned: bool,
    archived: bool,
    pin_allowed: bool,
    unpin_allowed: bool,
) -> PinButton {
    if archived {
        return PinButton::Hidden;
    }
    if pinned {
        if unpin_allowed {
            PinButton::Unpin
        } else {
            PinButton::Hidden
        }
    } else if pin_allowed {
        PinButton::Pin
    } else {
        PinButton::Hidden
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum SessionMenuEntryId {
    Pin,
    Unpin,
    Rename,
    MarkRead,
    MarkUnread,
    Fork,
    CopySessionId,
    Archive,
    Unarchive,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SessionMenuEntry {
    pub id: SessionMenuEntryId,
    pub order: u16,
    pub label_key: &'static str,
    pub icon_key: &'static str,
    pub command_id: Option<&'static str>,
    pub separator_before: bool,
    pub after_content: bool,
    pub disabled: bool,
}

/// Inputs observed by structured Session context-menu entries.
#[derive(Clone, Copy, Debug, Default)]
pub struct SessionMenuFacts {
    pub pinned: bool,
    pub archived: bool,
    pub unread: bool,
    pub reading_ready: bool,
    pub may_pin: bool,
    pub may_unpin: bool,
    pub may_rename: bool,
    pub may_mark_reading: bool,
    pub may_fork: bool,
    pub may_archive: bool,
    pub may_unarchive: bool,
}

/// Built-in entries in exact order: pin 100, rename 200, read-state 250,
/// fork 300, copy id 450, archive 600. External legacy slot entries render
/// before Archive independently of this list.
pub fn session_menu_entries(facts: SessionMenuFacts) -> Vec<SessionMenuEntry> {
    let mut entries = Vec::new();
    let pin_allowed = if facts.pinned {
        facts.may_unpin
    } else {
        facts.may_pin
    };
    if !facts.archived && pin_allowed {
        entries.push(SessionMenuEntry {
            id: if facts.pinned {
                SessionMenuEntryId::Unpin
            } else {
                SessionMenuEntryId::Pin
            },
            order: 100,
            label_key: if facts.pinned {
                "menu.unpinSession"
            } else {
                "menu.pinSession"
            },
            icon_key: if facts.pinned {
                "workspace.unpin"
            } else {
                "workspace.pin"
            },
            command_id: None,
            separator_before: false,
            after_content: false,
            disabled: false,
        });
    }
    if facts.may_rename {
        entries.push(SessionMenuEntry {
            id: SessionMenuEntryId::Rename,
            order: 200,
            label_key: "rename",
            icon_key: "workspace.rename",
            command_id: Some("session.rename"),
            separator_before: false,
            after_content: false,
            disabled: false,
        });
    }
    if !facts.archived && facts.may_mark_reading {
        entries.push(SessionMenuEntry {
            id: if facts.unread {
                SessionMenuEntryId::MarkRead
            } else {
                SessionMenuEntryId::MarkUnread
            },
            order: 250,
            label_key: if facts.unread {
                "menu.markRead"
            } else {
                "menu.markUnread"
            },
            icon_key: if facts.unread {
                "workspace.markRead"
            } else {
                "workspace.markUnread"
            },
            command_id: Some("session.toggleRead"),
            separator_before: false,
            after_content: false,
            disabled: !facts.reading_ready,
        });
    }
    if facts.may_fork {
        entries.push(SessionMenuEntry {
            id: SessionMenuEntryId::Fork,
            order: 300,
            label_key: "menu.fork",
            icon_key: "workspace.fork",
            command_id: Some("session.fork"),
            separator_before: false,
            after_content: false,
            disabled: false,
        });
    }
    entries.push(SessionMenuEntry {
        id: SessionMenuEntryId::CopySessionId,
        order: 450,
        label_key: "menu.sessionId",
        icon_key: "workspace.copy",
        command_id: None,
        separator_before: true,
        after_content: false,
        disabled: false,
    });
    let archive_allowed = if facts.archived {
        facts.may_unarchive
    } else {
        facts.may_archive
    };
    if archive_allowed {
        entries.push(SessionMenuEntry {
            id: if facts.archived {
                SessionMenuEntryId::Unarchive
            } else {
                SessionMenuEntryId::Archive
            },
            order: 600,
            label_key: if facts.archived {
                "menu.unarchiveSession"
            } else {
                "menu.archiveSession"
            },
            icon_key: if facts.archived {
                "workspace.unarchive"
            } else {
                "workspace.archive"
            },
            command_id: if facts.archived {
                None
            } else {
                Some("session.archive")
            },
            separator_before: true,
            after_content: true,
            disabled: false,
        });
    }
    entries
}

/// Session rename dialog state. Unlike Workspace rename, an unchanged non-empty
/// title is not blocked; only blank trimmed names and in-flight writes block.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionRenameForm {
    pub session_id: SessionId,
    pub draft: String,
    pub renaming: bool,
    pub error: Option<String>,
}

impl SessionRenameForm {
    pub fn new(session_id: SessionId, current_title: impl Into<String>) -> Self {
        Self {
            session_id,
            draft: current_title.into(),
            renaming: false,
            error: None,
        }
    }
    pub fn trimmed(&self) -> &str {
        self.draft.trim()
    }
    pub fn blocked(&self) -> bool {
        self.renaming || self.trimmed().is_empty()
    }
    pub fn edit(&mut self, draft: impl Into<String>) {
        self.draft = draft.into();
        self.error = None;
    }
    pub fn begin(&mut self) -> bool {
        if self.blocked() {
            return false;
        }
        self.renaming = true;
        self.error = None;
        true
    }
    pub fn fail(&mut self, error: impl Into<String>) {
        self.renaming = false;
        self.error = Some(error.into());
    }
}

/// Workspace rename validation: self is excluded by identity, blank/unchanged
/// drafts are blocked, and exact displayed titles conflict case-sensitively.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceRenameValidation {
    pub trimmed: String,
    pub duplicate: bool,
    pub blocked: bool,
}

pub fn validate_workspace_rename(
    draft: &str,
    stored_title: &str,
    self_id: &str,
    workspaces: &[(String, String)],
    renaming: bool,
) -> WorkspaceRenameValidation {
    let trimmed = draft.trim().to_owned();
    let duplicate = !trimmed.is_empty()
        && workspaces
            .iter()
            .any(|(id, title)| id != self_id && title == &trimmed);
    WorkspaceRenameValidation {
        blocked: renaming || trimmed.is_empty() || trimmed == stored_title || duplicate,
        trimmed,
        duplicate,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum RowToastState {
    DefaultWorkspaceFailed,
    CreateFailed { message: String },
    PinFailed,
    UnpinFailed,
    Archived { session_id: SessionId },
    StoppedAndArchived { session_id: SessionId },
    ForkRequiresOpen { session_id: SessionId },
    SessionIdCopied,
    SessionIdCopyFailed,
    ReadingFailed,
    ArchivedNotOpenable,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToastActionDisplay {
    pub label: SharedString,
    pub prefix: Option<SharedString>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToastDisplay {
    pub text: SharedString,
    pub tone: ToastTone,
    pub hold_ms: Option<u64>,
    pub actions: Vec<ToastActionDisplay>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ToastTone {
    Plain,
    Warning,
    Success,
}

/// Pure keyed notice display mapping used by `workspace.toast` registrations.
pub fn toast_display(copy: WorkspaceCopy, notice: &RowToastState) -> ToastDisplay {
    match notice {
        RowToastState::DefaultWorkspaceFailed => ToastDisplay {
            text: copy.t("defaultWorkspace.failed"),
            tone: ToastTone::Warning,
            hold_ms: None,
            actions: vec![],
        },
        RowToastState::CreateFailed { message } => ToastDisplay {
            text: copy.t_with("toast.createFailed", &[("message", message)]),
            tone: ToastTone::Warning,
            hold_ms: None,
            actions: vec![],
        },
        RowToastState::PinFailed => ToastDisplay {
            text: copy.t("toast.pinFailed"),
            tone: ToastTone::Warning,
            hold_ms: None,
            actions: vec![],
        },
        RowToastState::UnpinFailed => ToastDisplay {
            text: copy.t("toast.unpinFailed"),
            tone: ToastTone::Warning,
            hold_ms: None,
            actions: vec![],
        },
        RowToastState::Archived { .. } => ToastDisplay {
            text: copy.t("toast.archived"),
            tone: ToastTone::Success,
            hold_ms: Some(8_000),
            actions: vec![
                ToastActionDisplay {
                    label: copy.t("toast.archivedUndo"),
                    prefix: None,
                },
                ToastActionDisplay {
                    label: copy.t("toast.archivedFilter"),
                    prefix: Some(copy.t("toast.archivedOr")),
                },
            ],
        },
        RowToastState::StoppedAndArchived { .. } => ToastDisplay {
            text: copy.t("toast.stoppedAndArchived"),
            tone: ToastTone::Success,
            hold_ms: Some(8_000),
            actions: vec![
                ToastActionDisplay {
                    label: copy.t("toast.archivedUndo"),
                    prefix: None,
                },
                ToastActionDisplay {
                    label: copy.t("toast.archivedFilter"),
                    prefix: Some(copy.t("toast.archivedOr")),
                },
            ],
        },
        RowToastState::ForkRequiresOpen { .. } => ToastDisplay {
            text: copy.t("toast.forkRequiresOpen"),
            tone: ToastTone::Warning,
            hold_ms: None,
            actions: vec![ToastActionDisplay {
                label: copy.t("toast.openForkSource"),
                prefix: None,
            }],
        },
        RowToastState::SessionIdCopied => ToastDisplay {
            text: copy.t("toast.sessionIdCopied"),
            tone: ToastTone::Success,
            hold_ms: Some(3_000),
            actions: vec![],
        },
        RowToastState::SessionIdCopyFailed => ToastDisplay {
            text: copy.t("toast.sessionIdCopyFailed"),
            tone: ToastTone::Warning,
            hold_ms: None,
            actions: vec![],
        },
        RowToastState::ReadingFailed => ToastDisplay {
            text: copy.t("toast.readingFailed"),
            tone: ToastTone::Warning,
            hold_ms: None,
            actions: vec![],
        },
        RowToastState::ArchivedNotOpenable => ToastDisplay {
            text: copy.t("toast.archivedNotOpenable"),
            tone: ToastTone::Plain,
            hold_ms: Some(4_000),
            actions: vec![],
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u163a::locales::workspace_copy;
    use dsh_ui_prelude::Locale;

    #[test]
    fn archive_activity_lines_pluralize_and_use_labels_or_ids() {
        let copy = workspace_copy(Locale::En);
        let line = activity_line(
            copy,
            &SessionActivityFamily {
                kind: "subagent".into(),
                items: vec![
                    SessionActivityItem {
                        id: "a".into(),
                        label: Some("Alpha".into()),
                    },
                    SessionActivityItem {
                        id: "b".into(),
                        label: None,
                    },
                ],
            },
        );
        assert_eq!(line, "2 running subagents: Alpha, b");
        assert_eq!(
            activity_line(
                copy,
                &SessionActivityFamily {
                    kind: "turn".into(),
                    items: vec![]
                }
            ),
            "The turn in progress"
        );
    }

    #[test]
    fn archive_menu_is_last_after_separator_and_copy_is_always_present() {
        let entries = session_menu_entries(SessionMenuFacts {
            may_archive: true,
            may_pin: true,
            ..Default::default()
        });
        assert_eq!(entries[0].id, SessionMenuEntryId::Pin);
        assert!(
            entries.iter().any(
                |entry| entry.id == SessionMenuEntryId::CopySessionId && entry.separator_before
            )
        );
        assert_eq!(entries.last().unwrap().id, SessionMenuEntryId::Archive);
        assert!(entries.last().unwrap().after_content);
    }

    #[test]
    fn session_rename_blocks_only_blank_or_in_flight() {
        let mut form = SessionRenameForm::new("s".into(), "same");
        assert!(!form.blocked());
        form.edit("   ");
        assert!(form.blocked());
        form.edit("new");
        assert!(form.begin());
        assert!(form.blocked());
    }
}
