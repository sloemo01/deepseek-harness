//! Structured Session context-menu actions of
//! `session-actions/context-menus.tsx`.
//!
//! The TypeScript registration resolves menu contributions against the
//! workspace owner's live state. The native rewrite keeps the resolution
//! pure: the integration layer snapshots access, membership, and reading
//! state into [`SessionMenuContext`] and these functions produce the exact
//! item lists — ids, orders, labels, icon keys, separators, and shortcut
//! command ids — the TypeScript `resolve` callbacks return.

use crate::units::u163a::locales::WorkspaceCopy;
use crate::units::u163a::model::SessionId;

/// Snapshot of everything the Session menu resolvers read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SessionMenuContext {
    /// `ctx.workspaces.list` pinned membership.
    pub pinned: bool,
    /// `ctx.workspaces.list` archived membership.
    pub archived: bool,
    /// Access snapshot per endpoint (`workspace/pinSession`, `session/fork`,
    /// `sessionStatus/mark`, …), keyed by the remote endpoint string.
    pub access: fn_access::Access,
    /// `completionUnread` of the Session's status entry.
    pub unread: bool,
    /// `sessionStatus.readingReady` snapshot.
    pub reading_ready: bool,
}

pub mod fn_access {
    /// Access resolution mirror: the integration layer supplies lookup over
    /// the captured Session's remote-access sources.
    pub type Access = std::collections::HashMap<String, bool>;
}

impl SessionMenuContext {
    pub fn allowed(&self, endpoint: &str) -> bool {
        self.access.get(endpoint).copied().unwrap_or(false)
    }
}

/// One resolved context-menu contribution.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionMenuItem {
    /// Item-local id (`pin`, `rename`, `mark`, `fork`, `copy`, `archive`).
    pub id: &'static str,
    /// Registration order in the menu.
    pub order: u32,
    pub label: String,
    /// `icon.key` of the TypeScript contribution.
    pub icon_key: &'static str,
    /// Shortcut command id where the contribution carries one.
    pub command_id: Option<&'static str>,
    /// `separatorBefore` rendering hint.
    pub separator_before: bool,
    /// `afterContent` (archive contributes after external entries).
    pub after_content: bool,
    /// Disabled items render but do not run.
    pub disabled: bool,
    /// The business action the item runs.
    pub action: SessionMenuAction,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SessionMenuAction {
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

fn item(
    id: &'static str,
    order: u32,
    label: String,
    icon_key: &'static str,
    action: SessionMenuAction,
) -> SessionMenuItem {
    SessionMenuItem {
        id,
        order,
        label,
        icon_key,
        command_id: None,
        separator_before: false,
        after_content: false,
        disabled: false,
        action,
    }
}

/// `session.pin` at order 100. Absent on archived rows and refused access.
pub fn pin_entry(context: &SessionMenuContext, copy: WorkspaceCopy) -> Option<SessionMenuItem> {
    if context.archived {
        return None;
    }
    let endpoint = if context.pinned {
        "workspace/unpinSession"
    } else {
        "workspace/pinSession"
    };
    if !context.allowed(endpoint) {
        return None;
    }
    let mut entry = if context.pinned {
        item(
            "pin",
            100,
            copy.t("menu.unpinSession").to_string(),
            "workspace.unpin",
            SessionMenuAction::Unpin,
        )
    } else {
        item(
            "pin",
            100,
            copy.t("menu.pinSession").to_string(),
            "workspace.pin",
            SessionMenuAction::Pin,
        )
    };
    entry.command_id = None;
    Some(entry)
}

/// `session.rename` at order 200.
pub fn rename_entry(context: &SessionMenuContext, copy: WorkspaceCopy) -> Option<SessionMenuItem> {
    if !context.allowed("session/rename") {
        return None;
    }
    let mut entry = item(
        "rename",
        200,
        copy.t("rename").to_string(),
        "workspace.rename",
        SessionMenuAction::Rename,
    );
    entry.command_id = Some("session.rename");
    Some(entry)
}

/// `session.read-state` at order 250. Archived rows hide reminders and read
/// as read, so they offer no reading mark.
pub fn read_state_entry(
    context: &SessionMenuContext,
    copy: WorkspaceCopy,
) -> Option<SessionMenuItem> {
    if context.archived || !context.allowed("sessionStatus/mark") {
        return None;
    }
    let mut entry = if context.unread {
        item(
            "mark",
            250,
            copy.t("menu.markRead").to_string(),
            "workspace.markRead",
            SessionMenuAction::MarkRead,
        )
    } else {
        item(
            "mark",
            250,
            copy.t("menu.markUnread").to_string(),
            "workspace.markUnread",
            SessionMenuAction::MarkUnread,
        )
    };
    entry.command_id = Some("session.toggleRead");
    entry.disabled = !context.reading_ready;
    Some(entry)
}

/// `session.fork` at order 300.
pub fn fork_entry(context: &SessionMenuContext, copy: WorkspaceCopy) -> Option<SessionMenuItem> {
    if !context.allowed("session/fork") {
        return None;
    }
    let mut entry = item(
        "fork",
        300,
        copy.t("menu.fork").to_string(),
        "workspace.fork",
        SessionMenuAction::Fork,
    );
    entry.command_id = Some("session.fork");
    Some(entry)
}

/// `session.id` at order 450. Always present: copying does not open the
/// Session and carries no access gate.
pub fn copy_id_entry(copy: WorkspaceCopy) -> SessionMenuItem {
    let mut entry = item(
        "copy",
        450,
        copy.t("menu.sessionId").to_string(),
        "workspace.copy",
        SessionMenuAction::CopySessionId,
    );
    entry.separator_before = true;
    entry
}

/// `session.archive` at order 600.
pub fn archive_entry(context: &SessionMenuContext, copy: WorkspaceCopy) -> Option<SessionMenuItem> {
    let endpoint = if context.archived {
        "workspace/unarchiveSession"
    } else {
        "workspace/archiveSession"
    };
    if !context.allowed(endpoint) {
        return None;
    }
    let mut entry = if context.archived {
        item(
            "archive",
            600,
            copy.t("menu.unarchiveSession").to_string(),
            "workspace.unarchive",
            SessionMenuAction::Unarchive,
        )
    } else {
        item(
            "archive",
            600,
            copy.t("menu.archiveSession").to_string(),
            "workspace.archive",
            SessionMenuAction::Archive,
        )
    };
    entry.separator_before = true;
    entry.after_content = true;
    if !context.archived {
        entry.command_id = Some("session.archive");
    }
    Some(entry)
}

/// The complete built-in resolution for one Session target, in order. The
/// legacy slot entries render together before Archive — modeled by the
/// archive item's `after_content` flag.
pub fn resolve_session_menu(
    context: &SessionMenuContext,
    copy: WorkspaceCopy,
) -> Vec<SessionMenuItem> {
    let mut items = Vec::new();
    if let Some(entry) = pin_entry(context, copy) {
        items.push(entry);
    }
    if let Some(entry) = rename_entry(context, copy) {
        items.push(entry);
    }
    if let Some(entry) = read_state_entry(context, copy) {
        items.push(entry);
    }
    if let Some(entry) = fork_entry(context, copy) {
        items.push(entry);
    }
    items.push(copy_id_entry(copy));
    if let Some(entry) = archive_entry(context, copy) {
        items.push(entry);
    }
    items
}

/// Execution routing: which injected callback each action drives. Documented
/// here so integration wires the exact TypeScript behavior: pin/unpin go
/// through the owner callbacks that front the Session in its saved orders;
/// copy reports acceptance or failure through the global toast; mark calls
/// `markSession(sessionId, !unread)`.
#[derive(Clone, Debug, PartialEq)]
pub struct SessionMenuInvocation {
    pub session_id: SessionId,
    pub action: SessionMenuAction,
    /// For rename: the row's current display title seeding the dialog.
    pub display_title: String,
    /// For read-state: the unread flag the mark writes (`!unread` at the
    /// time of resolution).
    pub mark_unread: bool,
}

#[cfg(test)]
mod tests {
    use dsh_ui_prelude::Locale;

    use super::*;
    use crate::units::u163a::locales::workspace_copy;

    fn full_access() -> std::collections::HashMap<String, bool> {
        [
            "workspace/pinSession",
            "workspace/unpinSession",
            "workspace/archiveSession",
            "workspace/unarchiveSession",
            "session/rename",
            "session/fork",
            "sessionStatus/mark",
        ]
        .iter()
        .map(|endpoint| ((*endpoint).to_string(), true))
        .collect()
    }

    fn context() -> SessionMenuContext {
        SessionMenuContext {
            pinned: false,
            archived: false,
            access: full_access(),
            unread: false,
            reading_ready: true,
        }
    }

    #[test]
    fn full_menu_order_and_flags() {
        let copy = workspace_copy(Locale::En);
        let items = resolve_session_menu(&context(), copy);
        let ids: Vec<&str> = items.iter().map(|item| item.id).collect();
        assert_eq!(ids, ["pin", "rename", "mark", "fork", "copy", "archive"]);
        let orders: Vec<u32> = items.iter().map(|item| item.order).collect();
        assert_eq!(orders, [100, 200, 250, 300, 450, 600]);
        let copy_item = items.iter().find(|item| item.id == "copy").unwrap();
        assert!(copy_item.separator_before);
        assert_eq!(copy_item.command_id, None);
        let archive = items.iter().find(|item| item.id == "archive").unwrap();
        assert!(archive.separator_before);
        assert!(archive.after_content);
        assert_eq!(archive.command_id, Some("session.archive"));
        assert_eq!(archive.action, SessionMenuAction::Archive);
    }

    #[test]
    fn pinned_state_flips_pin_entry() {
        let copy = workspace_copy(Locale::En);
        let mut ctx = context();
        ctx.pinned = true;
        let entry = pin_entry(&ctx, copy).unwrap();
        assert_eq!(entry.action, SessionMenuAction::Unpin);
        assert_eq!(entry.icon_key, "workspace.unpin");
        assert_eq!(entry.label, "Unpin session");
    }

    #[test]
    fn archived_rows_offer_no_pin_or_read_mark() {
        let copy = workspace_copy(Locale::En);
        let mut ctx = context();
        ctx.archived = true;
        assert!(pin_entry(&ctx, copy).is_none());
        assert!(read_state_entry(&ctx, copy).is_none());
        // Archive entry becomes restore, without the archive command id.
        let archive = archive_entry(&ctx, copy).unwrap();
        assert_eq!(archive.action, SessionMenuAction::Unarchive);
        assert_eq!(archive.command_id, None);
        assert_eq!(archive.label, "Unarchive session");
    }

    #[test]
    fn access_refusals_remove_entries() {
        let copy = workspace_copy(Locale::En);
        let mut ctx = context();
        ctx.access.insert("session/fork".to_string(), false);
        assert!(fork_entry(&ctx, copy).is_none());
        ctx.access.insert("session/rename".to_string(), false);
        assert!(rename_entry(&ctx, copy).is_none());
    }

    #[test]
    fn mark_entry_reflects_read_state_and_readiness() {
        let copy = workspace_copy(Locale::En);
        let mut ctx = context();
        ctx.unread = true;
        let entry = read_state_entry(&ctx, copy).unwrap();
        assert_eq!(entry.action, SessionMenuAction::MarkRead);
        assert_eq!(entry.label, "Mark as read");
        assert!(!entry.disabled);
        ctx.reading_ready = false;
        let entry = read_state_entry(&ctx, copy).unwrap();
        assert!(entry.disabled);
        ctx.unread = false;
        let entry = read_state_entry(&ctx, copy).unwrap();
        assert_eq!(entry.action, SessionMenuAction::MarkUnread);
        assert_eq!(entry.command_id, Some("session.toggleRead"));
    }

    #[test]
    fn copy_entry_always_present() {
        let copy = workspace_copy(Locale::En);
        let ctx = SessionMenuContext::default();
        let items = resolve_session_menu(&ctx, copy);
        assert!(items.iter().any(|item| item.id == "copy"));
    }
}
