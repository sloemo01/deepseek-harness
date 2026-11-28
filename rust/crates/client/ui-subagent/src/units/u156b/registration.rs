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

/// Narrow right-Sidebar service face consumed by the drop overlay injection.
pub trait SidebarRightOpener {
    fn mounted_session(&self) -> Option<SessionId>;
    fn open_resource(&self, address: String, destination: SidebarOpenDestination);
}

/// Whether `openAside` proceeds: the on-screen Session can leave between
/// dragstart and drop, so a missing mounted Session suppresses the open.
pub fn should_open_aside(mounted_session: Option<&SessionId>) -> bool {
    mounted_session.is_some()
}

/// Complete `openAside` operation from the oracle registration. Returns false
/// when the on-screen Session disappeared before the drop and no open occurred.
pub fn open_aside<S>(sidebar: &S, session_id: &SessionId, pane_id: Option<PaneId>) -> bool
where
    S: SidebarRightOpener + ?Sized,
{
    if !should_open_aside(sidebar.mounted_session().as_ref()) {
        return false;
    }
    let (address, destination) = sidebar_chat_open_request(session_id, pane_id);
    sidebar.open_resource(address, destination);
    true
}

/// The oracle registers `SUBAGENT_CHAT_ADDRESS + '**'`. This constant is
/// compile-time adjacent so drift is visible in tests.
const _: () = {
    assert!(SUBAGENT_CHAT_PATTERN.len() == SUBAGENT_CHAT_ADDRESS.len() + 2);
};

/// One effect performed by `registerSidebarChat`, in oracle execution order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SidebarChatRegistrationEffect {
    RegisterResourceProvider,
    RegisterSidebarTabType,
    RegisterSidebarTabBody,
    RegisterSidebarConversation,
    RegisterSessionDropTarget,
}

/// Static registration step metadata. The effect labels are the exact Cordis
/// effect labels from the TypeScript oracle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SidebarChatRegistrationStep {
    pub effect: SidebarChatRegistrationEffect,
    pub label: &'static str,
    pub slot: Option<&'static str>,
}

pub const RESOURCE_REGISTRATION_STEP: SidebarChatRegistrationStep = SidebarChatRegistrationStep {
    effect: SidebarChatRegistrationEffect::RegisterResourceProvider,
    label: "ui-subagent: Sidebar chat resources",
    slot: None,
};
pub const TAB_TYPE_REGISTRATION_STEP: SidebarChatRegistrationStep = SidebarChatRegistrationStep {
    effect: SidebarChatRegistrationEffect::RegisterSidebarTabType,
    label: "ui-subagent: Sidebar chat type",
    slot: None,
};
pub const TAB_BODY_REGISTRATION_STEP: SidebarChatRegistrationStep = SidebarChatRegistrationStep {
    effect: SidebarChatRegistrationEffect::RegisterSidebarTabBody,
    label: "ui-subagent: Sidebar chat body",
    slot: Some(SIDEBAR_RIGHT_PANE_TAB_SLOT),
};
pub const CONVERSATION_REGISTRATION_STEP: SidebarChatRegistrationStep =
    SidebarChatRegistrationStep {
        effect: SidebarChatRegistrationEffect::RegisterSidebarConversation,
        label: "ui-subagent: Sidebar Conversation",
        slot: Some("sidebar.chat.conversation"),
    };
pub const DROP_TARGET_REGISTRATION_STEP: SidebarChatRegistrationStep =
    SidebarChatRegistrationStep {
        effect: SidebarChatRegistrationEffect::RegisterSessionDropTarget,
        label: "ui-subagent: Session drop target",
        slot: Some(SHELL_OVERLAY_SLOT),
    };

/// Registration effects in execution order. Headless profiles instantiate the
/// client registrations without a document/native window and omit only the
/// document-backed Session drop target effect.
pub fn sidebar_chat_registration_steps(windowed: bool) -> Vec<SidebarChatRegistrationStep> {
    let mut steps = vec![
        RESOURCE_REGISTRATION_STEP,
        TAB_TYPE_REGISTRATION_STEP,
        TAB_BODY_REGISTRATION_STEP,
        CONVERSATION_REGISTRATION_STEP,
    ];
    if windowed {
        steps.push(DROP_TARGET_REGISTRATION_STEP);
    }
    steps
}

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

    struct Opener {
        mounted: Option<SessionId>,
        opened: std::cell::RefCell<Vec<(String, SidebarOpenDestination)>>,
    }

    impl SidebarRightOpener for Opener {
        fn mounted_session(&self) -> Option<SessionId> {
            self.mounted.clone()
        }

        fn open_resource(&self, address: String, destination: SidebarOpenDestination) {
            self.opened.borrow_mut().push((address, destination));
        }
    }

    #[test]
    fn open_aside_checks_mounted_session_and_uses_exact_destination() {
        let mut opener = Opener {
            mounted: Some("screen".into()),
            opened: std::cell::RefCell::new(vec![]),
        };
        assert!(open_aside(&opener, &"child".into(), Some("pane-2".into())));
        assert_eq!(
            opener.opened.borrow().as_slice(),
            [(
                "dsh-resource://subagentchat/session/child".to_owned(),
                SidebarOpenDestination::Pane("pane-2".into())
            )]
        );
        opener.mounted = None;
        assert!(!open_aside(&opener, &"child".into(), None));
        assert_eq!(opener.opened.borrow().len(), 1);
    }

    #[test]
    fn registration_steps_follow_oracle_order_and_headless_exception() {
        let windowed = sidebar_chat_registration_steps(true);
        assert_eq!(
            windowed.iter().map(|step| step.label).collect::<Vec<_>>(),
            [
                "ui-subagent: Sidebar chat resources",
                "ui-subagent: Sidebar chat type",
                "ui-subagent: Sidebar chat body",
                "ui-subagent: Sidebar Conversation",
                "ui-subagent: Session drop target",
            ]
        );
        assert_eq!(
            windowed
                .iter()
                .filter_map(|step| step.slot)
                .collect::<Vec<_>>(),
            [
                "sidebar.right.pane.tab",
                "sidebar.chat.conversation",
                "shell.overlay",
            ]
        );
        assert_eq!(sidebar_chat_registration_steps(false).len(), 4);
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
