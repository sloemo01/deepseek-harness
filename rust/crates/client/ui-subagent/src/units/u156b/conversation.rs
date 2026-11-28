//! Platform-neutral Conversation-slot derivation for embedded sidebar chats.

/// Conversation open state values read by the slot derivation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionOpenState {
    Loading,
    Open,
    Closed,
}

/// Narrow live Session facts consumed by `ConversationSlotPanel`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SidebarSessionFacts {
    pub blank: bool,
    pub awaiting_first_turn: bool,
    pub running: bool,
    pub prompt_attempted: bool,
    pub open_state: Option<SessionOpenState>,
}

/// Input facts supplied to the embedded Conversation factory.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConversationSlotInput {
    pub session: SidebarSessionFacts,
    pub active_targets: usize,
    /// `useSessions(state => state.byId[sessionId]?.blank)`.
    pub summary_blank: Option<bool>,
}

/// Final visual phase passed as `phase` to `conversation.content`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmbeddedConversationPhase {
    Settling,
    Hero,
    Active,
}

/// Exact factory parameters selected by `ConversationSlotPanel`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConversationSlotPlan {
    pub phase: EmbeddedConversationPhase,
    pub hero: bool,
}

/// Derive the embedded Conversation phase.
///
/// Intermediate shell phases match the oracle names in comments and tests:
/// active → active, otherwise promptAttempted → engaging, otherwise blank;
/// only the blank shell phase can become settling or hero.
pub fn conversation_slot_plan(input: ConversationSlotInput) -> ConversationSlotPlan {
    let session = input.session;
    let active = input.active_targets > 0
        || (!session.blank && !session.awaiting_first_turn)
        || session.running;
    let shell_blank = !active && !session.prompt_attempted;
    let settling = shell_blank
        && session.open_state == Some(SessionOpenState::Loading)
        && input.summary_blank != Some(true);
    let hero = shell_blank
        && (session.open_state == Some(SessionOpenState::Open)
            || input.summary_blank == Some(true));
    ConversationSlotPlan {
        phase: if settling {
            EmbeddedConversationPhase::Settling
        } else if hero {
            EmbeddedConversationPhase::Hero
        } else {
            EmbeddedConversationPhase::Active
        },
        hero,
    }
}

/// Slot names and fixed variant used by registration integration.
pub const CONVERSATION_SESSION_SLOT: &str = "conversation.session";
pub const CONVERSATION_CONTENT_FACTORY: &str = "conversation.content";
pub const SIDEBAR_CHAT_CONVERSATION_SLOT: &str = "sidebar.chat.conversation";
pub const EMBEDDED_VARIANT: &str = "embedded";

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> SidebarSessionFacts {
        SidebarSessionFacts {
            blank: true,
            awaiting_first_turn: true,
            running: false,
            prompt_attempted: false,
            open_state: Some(SessionOpenState::Loading),
        }
    }

    #[test]
    fn active_conversation_stays_active() {
        let mut input = ConversationSlotInput {
            session: facts(),
            active_targets: 1,
            summary_blank: None,
        };
        assert_eq!(
            conversation_slot_plan(input).phase,
            EmbeddedConversationPhase::Active
        );
        input.active_targets = 0;
        input.session.blank = false;
        input.session.awaiting_first_turn = false;
        assert_eq!(
            conversation_slot_plan(input).phase,
            EmbeddedConversationPhase::Active
        );
        input.session.blank = true;
        input.session.awaiting_first_turn = true;
        input.session.running = true;
        assert_eq!(
            conversation_slot_plan(input).phase,
            EmbeddedConversationPhase::Active
        );
    }

    #[test]
    fn blank_loading_settles_until_summary_confirms_blank() {
        let input = ConversationSlotInput {
            session: facts(),
            active_targets: 0,
            summary_blank: None,
        };
        assert_eq!(
            conversation_slot_plan(input),
            ConversationSlotPlan {
                phase: EmbeddedConversationPhase::Settling,
                hero: false,
            }
        );
        let confirmed = ConversationSlotInput {
            summary_blank: Some(true),
            ..input
        };
        assert_eq!(
            conversation_slot_plan(confirmed),
            ConversationSlotPlan {
                phase: EmbeddedConversationPhase::Hero,
                hero: true,
            }
        );
    }

    #[test]
    fn blank_open_is_hero_and_engaging_prompt_is_active() {
        let mut input = ConversationSlotInput {
            session: facts(),
            active_targets: 0,
            summary_blank: Some(false),
        };
        input.session.open_state = Some(SessionOpenState::Open);
        assert_eq!(
            conversation_slot_plan(input).phase,
            EmbeddedConversationPhase::Hero
        );
        input.session.prompt_attempted = true;
        assert_eq!(
            conversation_slot_plan(input).phase,
            EmbeddedConversationPhase::Active
        );
    }
}
