//! Transcript projection and GPUI rendering for the chat body.
//!
//! Conversation nodes become display rows: user bubbles, assistant
//! markdown, step-process groups (consecutive tool/context work between
//! assistant prose), retry/max-token notices, and turn errors.

use dsh_client_ui_conversation::units::u117a::assembler::ConversationSnapshot;
use dsh_client_ui_conversation::units::u117a::records::{
    AssistantBlock, ConversationNode, ToolCallBlock, content_text,
};
use dsh_ui_prelude::gpui::App;
use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::{ActiveTheme, div, gpui, px};

use std::rc::Rc;

use dsh_ui_prelude::Locale;
use dsh_ui_prelude::gpui::Window;

use super::l10n::t;
use super::model::TurnTailChatData;
use super::process::{process_title, running_title, summarize};
use crate::units::u116b::turn_tail::{TurnTailViewModel, render_turn_tail_node};

/// Shell-owned interaction state for one rendered turn-tail footer row: the
/// resolved view facts plus the copy/branch/usage-toggle gestures. The shell
/// owns clipboard, fork dispatch, and the open panel set, so the pure row
/// renderer receives them as plain callbacks.
pub struct TurnTailInteraction {
    pub view: TurnTailViewModel,
    pub copy_action: Rc<dyn Fn(&mut Window, &mut App)>,
    pub branch_action: Rc<dyn Fn(&mut Window, &mut App)>,
    pub usage_toggle: Rc<dyn Fn(&mut Window, &mut App)>,
    pub locale: Locale,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Row {
    User {
        seq: u64,
        text: String,
    },
    Assistant {
        seq: u64,
        text: String,
        streaming: bool,
    },
    Reasoning {
        seq: u64,
        text: String,
    },
    Process {
        seq: u64,
        title: String,
        running: Option<String>,
        calls: usize,
    },
    Notice {
        seq: u64,
        text: String,
    },
    Error {
        seq: u64,
        text: String,
    },
    /// Completed-turn footer: usage accounting, copy/branch actions, end clock.
    /// The shell renders it through the rich turn-tail pipeline rather than
    /// `render_row`, because its controls need shell-owned interaction state.
    TurnTail {
        seq: u64,
        data: Box<TurnTailChatData>,
        /// Whether visible later content makes the closing final node non-tail.
        has_later_chat_node: bool,
    },
}

impl Row {
    pub fn seq(&self) -> u64 {
        match self {
            Self::User { seq, .. }
            | Self::Assistant { seq, .. }
            | Self::Reasoning { seq, .. }
            | Self::Process { seq, .. }
            | Self::Notice { seq, .. }
            | Self::Error { seq, .. }
            | Self::TurnTail { seq, .. } => *seq,
        }
    }
}

/// Merge turn-tail footer rows into transcript rows in durable order. The tail
/// publishes at `turn/end` plus the positive finalized-followup synthetic
/// offset, so at equal seqs it sorts after every content row.
pub fn merge_turn_tail_rows(rows: Vec<Row>, tails: Vec<Row>) -> Vec<Row> {
    let mut merged = Vec::with_capacity(rows.len() + tails.len());
    let mut tails = tails.into_iter().peekable();
    for row in rows {
        while let Some(tail) = tails.peek() {
            if tail.seq() < row.seq() {
                merged.push(tails.next().expect("peeked tail"));
            } else {
                break;
            }
        }
        let same_seq_tails: Vec<Row> = {
            let mut collected = Vec::new();
            while let Some(tail) = tails.peek() {
                if tail.seq() == row.seq() {
                    collected.push(tails.next().expect("peeked tail"));
                } else {
                    break;
                }
            }
            collected
        };
        merged.push(row);
        merged.extend(same_seq_tails);
    }
    merged.extend(tails);
    merged
}

#[derive(Default)]
struct Group<'a> {
    seq: Option<u64>,
    calls: Vec<&'a ToolCallBlock>,
    contexts: usize,
}

impl<'a> Group<'a> {
    fn flush(&mut self, rows: &mut Vec<Row>, lang: &str) {
        let Some(seq) = self.seq.take() else { return };
        let summary = summarize(&self.calls, self.contexts);
        rows.push(Row::Process {
            seq,
            title: process_title(&summary, lang),
            running: running_title(&summary, lang),
            calls: self.calls.len(),
        });
        self.calls.clear();
        self.contexts = 0;
    }
}

fn push_blocks(rows: &mut Vec<Row>, seq: u64, blocks: &[AssistantBlock], streaming: bool) {
    for b in blocks {
        match b {
            AssistantBlock::Reasoning(r) if !r.trim().is_empty() => rows.push(Row::Reasoning {
                seq,
                text: r.clone(),
            }),
            AssistantBlock::Text(s) if !s.trim().is_empty() => rows.push(Row::Assistant {
                seq,
                text: s.clone(),
                streaming,
            }),
            _ => {}
        }
    }
}

/// Project a snapshot into display rows in durable event order.
pub fn rows(snapshot: &ConversationSnapshot, lang: &str) -> Vec<Row> {
    let mut out = Vec::new();
    let mut group = Group::default();
    for node in &snapshot.nodes {
        let seq = node.seq();
        match node {
            ConversationNode::Tool { block, .. } => {
                group.seq.get_or_insert(seq);
                group.calls.push(block);
            }
            ConversationNode::Context { .. } => {
                group.seq.get_or_insert(seq);
                group.contexts += 1;
            }
            ConversationNode::Assistant { blocks, .. } => {
                let has_prose = blocks
                    .iter()
                    .any(|b| matches!(b, AssistantBlock::Text(s) if !s.trim().is_empty()));
                if has_prose {
                    group.flush(&mut out, lang);
                }
                push_blocks(&mut out, seq, blocks, false);
            }
            other => {
                group.flush(&mut out, lang);
                match other {
                    ConversationNode::User { content, .. }
                    | ConversationNode::Steering { content, .. } => out.push(Row::User {
                        seq,
                        text: content_text(content),
                    }),
                    ConversationNode::TurnMaxTokens { .. } => out.push(Row::Notice {
                        seq,
                        text: t(lang, "message.maxTokens", &[]),
                    }),
                    ConversationNode::ModelRetry { .. } => out.push(Row::Notice {
                        seq,
                        text: t(lang, "message.retry.started", &[]),
                    }),
                    ConversationNode::TurnError { message, .. } => out.push(Row::Error {
                        seq,
                        text: message.clone(),
                    }),
                    _ => {}
                }
            }
        }
    }
    group.flush(&mut out, lang);
    if let Some(p) = &snapshot.streaming {
        push_blocks(&mut out, u64::MAX, &p.blocks, true);
    }
    out
}

/// Render one row with the chat column geometry (16px gaps, 12px bubble padding).
///
/// Turn-tail rows render through the rich footer pipeline and require the
/// shell's interaction state; callers pass `None` only for rows that carry no
/// interactive footer.
pub fn render_row(
    row: &Row,
    interaction: Option<&TurnTailInteraction>,
    cx: &App,
) -> gpui::AnyElement {
    let c = cx.theme().palette;
    match row {
        Row::TurnTail { data, .. } => {
            let interaction =
                interaction.expect("rendering a turn-tail row requires shell interaction state");
            render_turn_tail_node(
                &format!("shell-turn-tail-{}", data.turn),
                data,
                &interaction.view,
                None,
                Vec::new(),
                interaction.copy_action.clone(),
                interaction.branch_action.clone(),
                interaction.usage_toggle.clone(),
                interaction.locale,
                cx,
            )
        }
        Row::User { text, .. } => div()
            .flex()
            .justify_end()
            .child(
                div()
                    .max_w(px(560.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(dsh_ui_prelude::metrics::radius::XL))
                    .bg(c.alias_card_fill)
                    .text_color(c.alias_label_primary)
                    .child(text.clone()),
            )
            .into_any_element(),
        Row::Assistant { text, .. } => div()
            .text_color(c.alias_label_primary)
            .child(text.clone())
            .into_any_element(),
        Row::Reasoning { text, .. } => div()
            .text_size(px(13.))
            .text_color(c.alias_label_secondary)
            .child(text.clone())
            .into_any_element(),
        Row::Process { title, running, .. } => div()
            .text_size(px(13.))
            .text_color(c.alias_label_secondary)
            .child(running.clone().unwrap_or_else(|| title.clone()))
            .into_any_element(),
        Row::Notice { text, .. } => div()
            .text_size(px(13.))
            .text_color(c.alias_label_secondary)
            .child(text.clone())
            .into_any_element(),
        Row::Error { text, .. } => div()
            .text_size(px(13.))
            .text_color(c.alias_state_warn_primary)
            .child(text.clone())
            .into_any_element(),
    }
}

/// The transcript column: rows stacked with 16px spacing inside the chat width.
pub fn render_transcript(snapshot: &ConversationSnapshot, lang: &str, cx: &App) -> gpui::Div {
    div()
        .flex()
        .flex_col()
        .gap(px(16.))
        .w_full()
        .max_w(px(760.))
        .children(rows(snapshot, lang).iter().map(|r| render_row(r, None, cx)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_client_ui_conversation::units::u117a::assembler::{ConversationAssembler, Event};
    use dsh_ui_prelude::serde_json::json;

    fn ev(seq: u64, kind: &str, data: dsh_ui_prelude::serde_json::Value) -> Event {
        Event {
            kind: kind.into(),
            seq,
            time: seq as i64,
            data,
        }
    }

    #[test]
    fn merge_orders_tail_rows_after_same_seq_content() {
        let tails = vec![
            Row::TurnTail {
                seq: 6,
                data: Box::new(crate::units::u115a::model::TurnTailChatData {
                    turn: 1,
                    seq: 6,
                    time: 6,
                    closing: None,
                    branch_unavailable: true,
                    token_usage: None,
                }),
                has_later_chat_node: false,
            },
            Row::TurnTail {
                seq: 12,
                data: Box::new(crate::units::u115a::model::TurnTailChatData {
                    turn: 2,
                    seq: 12,
                    time: 12,
                    closing: None,
                    branch_unavailable: true,
                    token_usage: None,
                }),
                has_later_chat_node: false,
            },
        ];
        let base = vec![
            Row::User {
                seq: 2,
                text: "hi".into(),
            },
            Row::Assistant {
                seq: 5,
                text: "first".into(),
                streaming: false,
            },
            Row::User {
                seq: 8,
                text: "again".into(),
            },
        ];
        let merged = merge_turn_tail_rows(base, tails);
        let kinds: Vec<(u64, bool)> = merged
            .iter()
            .map(|row| (row.seq(), matches!(row, Row::TurnTail { .. })))
            .collect();
        assert_eq!(
            kinds,
            vec![(2, false), (5, false), (6, true), (8, false), (12, true)]
        );
    }

    #[test]
    fn groups_tools_between_prose() {
        let a = ConversationAssembler::load([
            ev(1, "turn/start", json!({"turn": 1})),
            ev(
                2,
                "user/message",
                json!({"id": "m1", "content": [{"type": "text", "text": "hi"}], "source": {"kind": "user"}}),
            ),
            ev(
                3,
                "tool/call",
                json!({"turn": 1, "step": 1, "callId": "c1", "name": "read", "arguments": "{\"path\":\"a\"}"}),
            ),
            ev(
                4,
                "tool/result",
                json!({"turn": 1, "step": 1, "message": {"source": {"callId": "c1"}, "content": [], "isError": false}}),
            ),
            ev(
                5,
                "assistant/message",
                json!({"turn": 1, "step": 2, "message": {"id": "a1", "content": [{"type": "text", "text": "done"}]}}),
            ),
            ev(6, "turn/end", json!({"turn": 1})),
        ]);
        let r = rows(&a.snapshot(), "en");
        assert!(matches!(&r[0], Row::User { text, .. } if text == "hi"));
        assert!(matches!(&r[1], Row::Process { calls: 1, .. }));
        assert!(matches!(&r[2], Row::Assistant { text, .. } if text == "done"));
    }
}
