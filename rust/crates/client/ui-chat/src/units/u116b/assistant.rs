//! Compatibility exports for assistant Markdown row behavior owned by `u115a`.

pub use crate::units::u115a::assistant::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u115a::assistant as canonical;
    use std::any::TypeId;

    #[test]
    fn compatibility_types_are_the_canonical_types() {
        assert_eq!(
            TypeId::of::<AssistantTurnProcessInput>(),
            TypeId::of::<canonical::AssistantTurnProcessInput>()
        );
        assert_eq!(
            TypeId::of::<AssistantMarkdownItem>(),
            TypeId::of::<canonical::AssistantMarkdownItem>()
        );
        assert_eq!(
            TypeId::of::<AssistantMarkdownFlags>(),
            TypeId::of::<canonical::AssistantMarkdownFlags>()
        );
        assert_eq!(
            TypeId::of::<FileTriggerTarget>(),
            TypeId::of::<canonical::FileTriggerTarget>()
        );
    }

    #[test]
    fn reasoning_hiding_matches_folded_reply_rules() {
        let data = AssistantChatData {
            status: AssistantStatus::Running,
            turn: 1,
            step: 2,
            blocks: vec![],
            time: 0,
            usage: None,
            final_node: None,
        };
        let location = ConversationLocation::Turn {
            turn: TurnContext {
                turn: 1,
                status: TurnStatus::Open,
                start_seq: None,
                end_reason: None,
            },
        };
        let process = AssistantTurnProcessInput {
            spec: TurnProcessChatData {
                turn: 1,
                control_anchor_seq: 0,
                process_start_seq: 0,
                answer_anchor_seq: None,
                answer_step: Some(2),
                inline_reasoning: true,
                message_count: 0,
                tool_call_count: 0,
                subagent_count: 0,
                turn_status: None,
                end_reason: None,
                start_time_ms: None,
                end_time_ms: None,
            },
            foldable: true,
            open: false,
        };
        let derived = derive_assistant_node(&data, &location, None, Some(&process), None, false);
        assert!(derived.reasoning_hidden);
        let derived = derive_assistant_node(
            &data,
            &location,
            None,
            Some(&process),
            Some("response"),
            true,
        );
        assert!(derived.reasoning_hidden);
        let derived = derive_assistant_node(
            &data,
            &location,
            None,
            Some(&process),
            Some("reasoning"),
            true,
    fn compatibility_media_resolution_is_the_canonical_behavior() {
        let base = "dsh-app://app/";
        let value = "/tmp/a%20b.png?x=1";
        assert_eq!(
            local_path_media_url(base, value),
            canonical::local_path_media_url(base, value)
        );
    }
}
