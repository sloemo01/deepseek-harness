//! Legacy Session menu adapter of `session-actions/SessionMenu.tsx`.
//!
//! The TypeScript component renders external contributions of the legacy
//! `sidebar.workspaces.session.menu.item` slot inside the structured context
//! menu. Every entry receives the row's captured identity plus a hook
//! context whose setter dismisses the menu the entry sits in — the same
//! state pair a native row menu would hold. The native rewrite models the
//! adapter as data so the integration menu host can wire the exact contract.

use crate::units::u163a::model::SessionId;

/// Owner share one legacy row-menu entry receives: the captured row.
#[derive(Clone, Debug, PartialEq)]
pub struct LegacyMenuRow {
    pub session_id: SessionId,
    pub display_title: String,
}

/// The row menu's open state as its owner holds it — the TypeScript
/// `useState` pair, here reduced to its behavior: entries only ever read
/// the setter, and only ever pass `false` (dismiss the menu they sit in).
/// The adapter memoizes `[true, setOpen]`: open is always true because rows
/// only render while the menu is open.
pub const MENU_OPEN_WHILE_RENDERED: bool = true;

/// Target kind gate of the adapter: entries render only for Session
/// targets. Context-menu targets of any other kind produce no contributions.
#[derive(Clone, Debug, PartialEq)]
pub enum SessionMenuTarget {
    Session(LegacyMenuRow),
    /// Any non-session target (`workspace`, project rows, …): the adapter
    /// renders nothing.
    Other,
}

impl SessionMenuTarget {
    /// The rows the legacy slot renders for this target.
    pub fn rows(&self) -> Option<&LegacyMenuRow> {
        match self {
            Self::Session(row) => Some(row),
            Self::Other => None,
        }
    }
}

/// The dismissal contract an entry's `setOpen(false)` drives: the structured
/// menu closes. Integration wires the returned closure-equivalent by
/// emitting this on the entry's behalf.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LegacyEntryEffect {
    /// `setOpen(false)` from inside a legacy entry.
    DismissMenu,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_session_targets_render() {
        let row = LegacyMenuRow {
            session_id: "s1".to_string(),
            display_title: "Alpha".to_string(),
        };
        assert!(SessionMenuTarget::Session(row.clone()).rows().is_some());
        assert!(SessionMenuTarget::Other.rows().is_none());
        assert!(MENU_OPEN_WHILE_RENDERED);
    }
}
