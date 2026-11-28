//! Composition metadata for sidebar-chat resources, tabs, slots, and drop overlay.

use super::wire::{
    PaneId, SUBAGENT_CHAT_ADDRESS, SUBAGENT_CHAT_ID, SessionId, SessionTarget,
    parse_subagent_chat_address, session_chat_address,
};

/// Glob registered with the right-Sidebar tab registry.
pub const SUBAGENT_CHAT_PATTERN: &str = "dsh-resource://subagentchat/session/**";
/// Built-in priority literal in the oracle registry contract.
pub const BUILTIN_PRIORITY: &str = "builtin";
/// Right-sidebar tab slot.
pub const SIDEBAR_RIGHT_PANE_TAB_SLOT: &str = "sidebar.right.pane.tab";
/// Shell overlay slot receiving the Session drop zone.
pub const SHELL_OVERLAY_SLOT: &str = "shell.overlay";
/// Stable overlay registration id.
pub const SESSION_DROP_OVERLAY_ID: &str = "subagent.session-drop";

/// Static facts of the right-Sidebar tab type registration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SidebarChatTabRegistration {
    pub id: &'static str,
    pub kind: &'static str,
    pub pattern: &'static str,
    pub priority: &'static str,
}

pub const SIDEBAR_CHAT_TAB_REGISTRATION: SidebarChatTabRegistration = SidebarChatTabRegistration {
    id: SUBAGENT_CHAT_ID,
    kind: "subagentchat",
    pattern: SUBAGENT_CHAT_PATTERN,
    priority: BUILTIN_PRIORITY,
};

/// `canOpen` predicate of the tab registration.
pub fn can_open_sidebar_chat(address: &str) -> bool {
    parse_subagent_chat_address(address).is_some()
}

/// Narrow Session-summary title facts consulted by the tab title callback.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SidebarTitleFacts {
    pub subagent_label: Option<String>,
    pub display_title: Option<String>,
}

/// Resolve the right-Sidebar tab title exactly: malformed addresses use the
/// localized fallback supplied by the caller; otherwise projection label,
/// display title, then the encoded Session id.
pub fn sidebar_chat_title(
    address: &str,
    facts: impl Fn(&str) -> Option<SidebarTitleFacts>,
    fallback_title: &str,
) -> String {
    let Some(target) = parse_subagent_chat_address(address) else {
        return fallback_title.to_owned();
    };
    let id = match &target {
        SessionTarget::Session(id) => id,
        SessionTarget::Subagent(address) => &address.child_session_id,
    };
    facts(id)
        .and_then(|facts| facts.subagent_label.or(facts.display_title))
        .unwrap_or_else(|| id.clone())
}

/// Destination of an open-resource request after a Session drop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SidebarOpenDestination {
    /// `{ kind: 'subagentchat', destination: 'sidebar' }`.
    Sidebar,
    /// `{ kind: 'subagentchat', paneId }`.
    Pane(PaneId),
}

/// Build the resource open request used by `openAside`.
pub fn sidebar_chat_open_request(
    session_id: &SessionId,
    pane_id: Option<PaneId>,
) -> (String, SidebarOpenDestination) {
    (
        session_chat_address(session_id),
        match pane_id {
            Some(pane) => SidebarOpenDestination::Pane(pane),
            None => SidebarOpenDestination::Sidebar,
        },
    )
}

/// Whether `openAside` proceeds: the on-screen Session can leave between
/// dragstart and drop, so a missing mounted Session suppresses the open.
pub fn should_open_aside(mounted_session: Option<&SessionId>) -> bool {
    mounted_session.is_some()
}

/// The oracle registers `SUBAGENT_CHAT_ADDRESS + '**'`. This constant is
/// compile-time adjacent so drift is visible in tests.
const _: () = {
    assert!(SUBAGENT_CHAT_PATTERN.len() == SUBAGENT_CHAT_ADDRESS.len() + 2);
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u156b::wire::{SubagentChatAddress, SubagentChatMode, subagent_chat_address};

    #[test]
    fn registration_facts_are_exact() {
        assert_eq!(
            SIDEBAR_CHAT_TAB_REGISTRATION,
            SidebarChatTabRegistration {
                id: "@deepseek-ai/dsh-client-ui-subagent",
                kind: "subagentchat",
                pattern: "dsh-resource://subagentchat/session/**",
                priority: "builtin",
            }
        );
    }

    #[test]
    fn title_prefers_projection_label_then_display_then_id() {
        let address = subagent_chat_address(&SubagentChatAddress {
            parent_session_id: "p".into(),
            child_session_id: "child".into(),
            mode: SubagentChatMode::OneShot,
        });
        let facts = |_: &str| {
            Some(SidebarTitleFacts {
                subagent_label: Some("Agent".into()),
                display_title: Some("Display".into()),
            })
        };
        assert_eq!(sidebar_chat_title(&address, facts, "Chat"), "Agent");
        let facts = |_: &str| {
            Some(SidebarTitleFacts {
                subagent_label: None,
                display_title: Some("Display".into()),
            })
        };
        assert_eq!(sidebar_chat_title(&address, facts, "Chat"), "Display");
        let none = |_: &str| None;
        assert_eq!(sidebar_chat_title(&address, none, "Chat"), "child");
        assert_eq!(sidebar_chat_title("bad", none, "Chat"), "Chat");
    }

    #[test]
    fn open_request_matches_destination_shapes() {
        assert_eq!(
            sidebar_chat_open_request(&"s".into(), None),
            (
                "dsh-resource://subagentchat/session/s".into(),
                SidebarOpenDestination::Sidebar
            )
        );
        assert_eq!(
            sidebar_chat_open_request(&"s".into(), Some("pane".into())),
            (
                "dsh-resource://subagentchat/session/s".into(),
                SidebarOpenDestination::Pane("pane".into())
            )
        );
    }
}
