//! Turn-tail footer derivation and native composition.

use dsh_ui_prelude::gpui::prelude::*;
use std::collections::BTreeMap;

use dsh_ui_prelude::gpui::{AnyElement, App, IntoElement, div, px};
use dsh_ui_prelude::{ActiveTheme, Locale};

use crate::units::u115a::model::{
    AssistantBlock, AssistantChatData, ChatNode, ChatNodeData, TurnTailChatData,
    has_assistant_reply_content,
};
use crate::units::u116b::controls::RowCallback;
use crate::units::u116b::message_actions::{
    BranchAction, MessageClockSide, MessageIconActionsModel, render_message_icon_actions,
};
use crate::units::u116b::usage::render_turn_usage_panel;
use crate::units::u125d::feedback::{
    ChatFeedbackEntry, feedback_entry_available, render_chat_feedback_entry,
};

/// Collect visible prose from one Assistant lifecycle; blocks concatenate with
/// no inserted separator.
pub fn assistant_text(blocks: &[AssistantBlock]) -> String {
    blocks
        .iter()
        .filter_map(|block| match block {
            AssistantBlock::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

/// Minimal live snapshot surface needed by the Turn-tail algorithms: the keyed
/// node store, the ordered location index, and timeline turn order.
#[derive(Clone, Debug, Default)]
pub struct TurnTailSnapshot {
    pub nodes: BTreeMap<String, ChatNode>,
    pub turn_keys: BTreeMap<u32, Vec<String>>,
    pub turn_order: Vec<u32>,
}

/// Reverse-scan one Turn for its last content-bearing Chat node. The tail row,
/// process control, and optionally max-token warning are not content.
pub fn last_content<'n>(
    nodes: &'n BTreeMap<String, ChatNode>,
    keys: &[String],
    skip_warning: bool,
) -> Option<&'n ChatNode> {
    keys.iter().rev().find_map(|key| {
        let node = nodes.get(key)?;
        if matches!(
            &node.data,
            ChatNodeData::TurnTail(_) | ChatNodeData::TurnProcess(_)
        ) || (skip_warning && matches!(&node.data, ChatNodeData::TurnMaxTokens(_)))
        {
            return None;
        }
        Some(node)
    })
}

impl TurnTailSnapshot {
    pub fn last_content(&self, turn: u32, skip_warning: bool) -> Option<&ChatNode> {
        let keys = self.turn_keys.get(&turn)?;
        last_content(&self.nodes, keys, skip_warning)
    }

    /// Whether visible later content makes the closing final node non-tail.
    pub fn has_later_chat_node(&self, data: &TurnTailChatData) -> bool {
        let boundary = data
            .closing
            .as_ref()
            .and_then(|closing| closing.final_node.as_ref().map(|node| node.seq))
            .unwrap_or(data.seq);
        self.last_content(data.turn, true)
            .map(|node| node.anchor_seq > boundary)
            .unwrap_or(false)
    }

    /// Whether the latest loaded Turn ends with user-facing Assistant reply content.
    pub fn ends_with_response(&self, data: &TurnTailChatData) -> bool {
        if self.turn_order.last().copied() != Some(data.turn) {
            return false;
        }
        let Some(last) = self.last_content(data.turn, false) else {
            return false;
        };
        let ChatNodeData::AssistantStep(assistant) = &last.data else {
            return false;
        };
        let block = assistant.blocks.iter().rev().find(|candidate| {
            !matches!(candidate, AssistantBlock::Text { text } if text.trim().is_empty())
                && !matches!(candidate, AssistantBlock::Reasoning { text } if text.trim().is_empty())
        });
        block.is_some_and(|block| has_assistant_reply_content(std::slice::from_ref(block)))
    }
}

/// Platform-neutral facts the footer view needs after slot/session resolution.
#[derive(Clone, Debug, PartialEq)]
pub struct TurnTailViewModel {
    pub detailed_usage: bool,
    pub fork_allowed: bool,
    pub has_later_chat_node: bool,
    pub ends_with_response: bool,
    pub usage_open: bool,
    pub copied: bool,
    pub now_ms: i64,
}

impl Default for TurnTailViewModel {
    fn default() -> Self {
        Self {
            detailed_usage: false,
            fork_allowed: false,
            has_later_chat_node: false,
            ends_with_response: false,
            usage_open: false,
            copied: false,
            now_ms: 0,
        }
    }
}

fn closing_copy_text(closing: &AssistantChatData) -> String {
    assistant_text(&closing.blocks)
}

/// Compose the tail slot, finalized-assistant actions, optional plugin actions,
/// usage pill, and end clock in the source order. `tail` is the rendered
/// `conversation.chat.turnTail` chain and `extra_actions` the rendered
/// `conversation.chat.assistant-actions` chain; both are absent for
/// interruption-frozen partials without a durable message id.
pub fn render_turn_tail_node(
    key: &str,
    data: &TurnTailChatData,
    model: &TurnTailViewModel,
    tail: Option<AnyElement>,
    mut extra_actions: Vec<AnyElement>,
    feedback_entry: Option<&ChatFeedbackEntry>,
    copy_action: RowCallback,
    branch_action: RowCallback,
    usage_toggle: RowCallback,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let palette = cx.theme().palette;
    let mut root = div()
        .flex()
        .flex_col()
        .min_w_0()
        .min_h(px(28.0))
        .text_size(px(12.0))
        .line_height(px(18.0))
        .text_color(palette.alias_label_tertiary);
    if let Some(tail) = tail {
        root = root.child(tail);
    }
    let Some(closing) = &data.closing else {
        return root.into_any_element();
    };

    let usage_action = if model.detailed_usage {
        data.token_usage.as_ref().map(|usage| {
            render_turn_usage_panel(
                &format!("{key}-{}", data.turn),
                usage,
                model.usage_open,
                usage_toggle,
                locale,
                cx,
            )
        })
    } else {
        None
    };
    let mut actions = MessageIconActionsModel::new(
        closing_copy_text(closing),
        Some(closing.time as i64),
        model.now_ms,
        MessageClockSide::End,
    );
    actions.copied = model.copied;
    actions.branch = if model.fork_allowed {
        if data.branch_unavailable || model.has_later_chat_node {
            BranchAction::Unavailable
        } else {
            BranchAction::Available
        }
    } else {
        BranchAction::Hidden
    };
    if let Some(entry) = feedback_entry.filter(|_| feedback_entry_available(data)) {
        // Feedback is the feature-owned assistant-actions contribution at order 10.
        // Chat inserts it before any later chain content while preserving copy-first order.
        extra_actions.insert(0, render_chat_feedback_entry(entry, locale, cx));
    }
    root = root.child(div().mt(px(4.0)).child(render_message_icon_actions(
        key,
        &actions,
        copy_action,
        model.fork_allowed.then_some(branch_action),
        extra_actions,
        usage_action,
        locale,
        cx,
    )));
    root.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u115a::model::{
        AssistantChatData, AssistantMessageNode, AssistantStatus, ChatVisibility,
        ConversationLocation, TurnContext, TurnStatus,
    };

    fn assistant_node(key: &str, turn: u32, anchor: u64, text: &str) -> ChatNode {
        ChatNode {
            key: key.into(),
            anchor_seq: anchor,
            location: ConversationLocation::Turn {
                turn: TurnContext {
                    turn,
                    status: TurnStatus::Closed,
                    start_seq: None,
                    start_time_ms: None,
                    end_time_ms: None,
                    end_reason: None,
                },
            },
            visibility: ChatVisibility::Visible,
            group_tree: None,
            data: ChatNodeData::AssistantStep(AssistantChatData {
                status: AssistantStatus::Settled,
                turn,
                step: 0,
                blocks: vec![AssistantBlock::text(text)],
                time: 1,
                usage: None,
                final_node: Some(AssistantMessageNode {
                    seq: anchor,
                    message_id: Some("m".into()),
                    time: 1,
                    turn,
                    step: 0,
                    blocks: vec![AssistantBlock::text(text)],
                    usage: None,
                    provider_metadata: None,
                    request_config: None,
                    timing: None,
                    interrupted: false,
                }),
            }),
        }
    }

    #[test]
    fn assistant_text_concatenates_without_separator() {
        assert_eq!(
            assistant_text(&[
                AssistantBlock::text("a"),
                AssistantBlock::reasoning("hidden"),
                AssistantBlock::text("b"),
            ]),
            "ab"
        );
    }

    #[test]
    fn last_content_reverse_scans_and_skips_chrome() {
        let mut nodes = BTreeMap::new();
        nodes.insert("a".to_owned(), assistant_node("a", 1, 3, "answer"));
        let keys = vec!["a".to_owned()];
        assert_eq!(
            last_content(&nodes, &keys, false).map(|n| n.key.as_str()),
            Some("a")
        );
    }

    #[test]
    fn response_detection_requires_latest_turn_and_visible_reply() {
        let node = assistant_node("a", 1, 3, "answer");
        let mut snapshot = TurnTailSnapshot::default();
        snapshot.nodes.insert("a".into(), node);
        snapshot.turn_keys.insert(1, vec!["a".into()]);
        snapshot.turn_order.push(1);
        let data = TurnTailChatData {
            turn: 1,
            seq: 4,
            time: 1,
            closing: None,
            branch_unavailable: false,
            token_usage: None,
        };
        assert!(snapshot.ends_with_response(&data));
    }
}
