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
use dsh_ui_prelude::{ActiveTheme, Locale, div, gpui, px};

use super::l10n::t;
use super::process::{process_title, running_title, summarize};
use crate::units::u116b::controls::RowCallback;
use crate::units::u116b::message_actions::{
    BranchAction, MessageClockSide, MessageIconActionsModel, render_message_icon_actions,
};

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
    TurnTail(TurnTailRow),
}

/// Durable `turn/end` facts carried by the host journal outside the folded
/// nodes. The simple assembler consumes `turn/end` as stream state only, so
/// the integration layer re-reads these envelopes when projecting turn tails.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TurnEnd {
    pub turn: u64,
    pub seq: u64,
    pub time: i64,
}

/// Completed-turn footer projection mirroring `conversation-nodes/turn-tail.ts`:
/// the fork boundary is the `turn/end` seq, `closing_seq` the final
/// text-bearing assistant message, and `branch_unavailable` whether visible
/// transcript content (max-token warnings excluded) follows that closing
/// message inside the same turn.
#[derive(Clone, Debug, PartialEq)]
pub struct TurnTailRow {
    pub turn: u64,
    pub seq: u64,
    pub time: i64,
    pub text: String,
    pub closing_seq: u64,
    pub branch_unavailable: bool,
    pub ends_with_response: bool,
}

fn visible_text(blocks: &[AssistantBlock]) -> String {
    blocks
        .iter()
        .filter_map(|block| match block {
            AssistantBlock::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

impl Row {
    pub fn seq(&self) -> u64 {
        match self {
            Row::User { seq, .. }
            | Row::Assistant { seq, .. }
            | Row::Reasoning { seq, .. }
            | Row::Process { seq, .. }
            | Row::Notice { seq, .. }
            | Row::Error { seq, .. } => *seq,
            Row::TurnTail(tail) => tail.seq,
        }
    }
}

/// Derive one footer per completed turn whose closing assistant message bears
/// visible text. Turns without text-bearing replies render no actions in the
/// oracle (`closing === null`), so they contribute no row here either.
pub fn turn_tail_rows(snapshot: &ConversationSnapshot, turn_ends: &[TurnEnd]) -> Vec<TurnTailRow> {
    let mut ends: Vec<&TurnEnd> = turn_ends.iter().collect();
    ends.sort_by_key(|end| end.seq);
    let final_turn = ends.last().map(|end| end.turn);
    let mut tails = Vec::new();
    let mut span_open = 0u64;
    for end in ends {
        let span_close = end.seq;
        let closing = snapshot
            .nodes
            .iter()
            .filter_map(|node| match node {
                ConversationNode::Assistant {
                    seq, turn, blocks, ..
                } if *turn == end.turn => Some((*seq, blocks)),
                _ => None,
            })
            .filter(|(_, blocks)| {
                blocks.iter().any(
                    |block| matches!(block, AssistantBlock::Text(text) if !text.trim().is_empty()),
                )
            })
            .max_by_key(|(seq, _)| *seq);
        if let Some((closing_seq, closing_blocks)) = closing {
            let latest_content = snapshot
                .nodes
                .iter()
                .filter(|node| {
                    let seq = node.seq();
                    seq > span_open && seq <= span_close
                })
                .filter(|node| !matches!(node, ConversationNode::TurnMaxTokens { .. }))
                .map(|node| node.seq())
                .max()
                .unwrap_or(0);
            tails.push(TurnTailRow {
                turn: end.turn,
                seq: end.seq,
                time: end.time,
                text: visible_text(closing_blocks),
                closing_seq,
                branch_unavailable: latest_content > closing_seq,
                ends_with_response: final_turn == Some(end.turn),
            });
        }
        span_open = span_close;
    }
    tails
}

/// Project rows and interleave completed-turn footers in durable seq order.
pub fn rows_with_turn_tails(
    snapshot: &ConversationSnapshot,
    turn_ends: &[TurnEnd],
    lang: &str,
) -> Vec<Row> {
    let mut base = rows(snapshot, lang);
    for tail in turn_tail_rows(snapshot, turn_ends) {
        let position = base
            .iter()
            .position(|row| row.seq() > tail.seq)
            .unwrap_or(base.len());
        base.insert(position, Row::TurnTail(tail));
    }
    base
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
pub fn render_row(row: &Row, cx: &App) -> gpui::AnyElement {
    let c = cx.theme().palette;
    match row {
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
        // Static fallback for host surfaces without interaction plumbing: the
        // branch action stays hidden and copy/fork gestures are inert. The
        // GPUI transcript renders tails through `render_turn_tail_row` instead.
        Row::TurnTail(tail) => {
            let locale = cx
                .try_global::<dsh_ui_prelude::locale::Catalog>()
                .map_or(Locale::En, |catalog| catalog.locale());
            render_turn_tail_row(
                &format!("static-{}-{}", tail.turn, tail.seq),
                tail,
                false,
                std::rc::Rc::new(|_: &mut gpui::Window, _: &mut App| {}),
                std::rc::Rc::new(|_: &mut gpui::Window, _: &mut App| {}),
                locale,
                cx,
            )
        }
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
        .children(rows(snapshot, lang).iter().map(|r| render_row(r, cx)))
}

/// Render one completed-turn footer through the migrated `MessageIconActions`
/// chrome: copy, branch, then end clock, in the oracle's order. The branch
/// action is hidden without `session/fork` access, visible-but-disabled when
/// later turn content makes the closing message non-final, and live otherwise.
/// The web client's `turnTail`/`assistant-actions` slot chains and the
/// detailed usage pill have no native contributions yet, so they render empty.
pub fn render_turn_tail_row(
    key: &str,
    row: &TurnTailRow,
    fork_allowed: bool,
    copy_action: RowCallback,
    branch_action: RowCallback,
    locale: Locale,
    cx: &App,
) -> gpui::AnyElement {
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0);
    let mut actions = MessageIconActionsModel::new(
        row.text.clone(),
        Some(row.time),
        now_ms,
        MessageClockSide::End,
    );
    actions.branch = if !fork_allowed {
        BranchAction::Hidden
    } else if row.branch_unavailable {
        BranchAction::Unavailable
    } else {
        BranchAction::Available
    };
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .child(render_message_icon_actions(
            key,
            &actions,
            copy_action,
            fork_allowed.then_some(branch_action),
            Vec::new(),
            None,
            locale,
            cx,
        ))
        .into_any_element()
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

    fn tail_events() -> (ConversationAssembler, Vec<TurnEnd>) {
        let a = ConversationAssembler::load([
            ev(1, "turn/start", json!({"turn": 1})),
            ev(
                2,
                "user/message",
                json!({"id": "m1", "content": [{"type": "text", "text": "hi"}], "source": {"kind": "user"}}),
            ),
            ev(
                3,
                "assistant/message",
                json!({"turn": 1, "step": 1, "message": {"id": "a1", "content": [{"type": "text", "text": "done"}]}}),
            ),
            ev(4, "turn/end", json!({"turn": 1})),
        ]);
        (
            a,
            vec![TurnEnd {
                turn: 1,
                seq: 4,
                time: 4,
            }],
        )
    }

    #[test]
    fn completed_turn_projects_tail_after_content() {
        let (a, ends) = tail_events();
        let r = rows_with_turn_tails(&a.snapshot(), &ends, "en");
        let tail = r.iter().find_map(|row| match row {
            Row::TurnTail(tail) => Some(tail),
            _ => None,
        });
        assert!(r.len() == 3, "user + assistant + tail rows");
        let tail = tail.expect("completed text-bearing turn has a tail");
        assert_eq!(tail.seq, 4);
        assert_eq!(tail.closing_seq, 3);
        assert_eq!(tail.text, "done");
        assert!(!tail.branch_unavailable);
        assert!(tail.ends_with_response);
    }

    #[test]
    fn later_turn_content_makes_branch_unavailable() {
        let a = ConversationAssembler::load([
            ev(1, "turn/start", json!({"turn": 1})),
            ev(
                2,
                "assistant/message",
                json!({"turn": 1, "step": 1, "message": {"id": "a1", "content": [{"type": "text", "text": "done"}]}}),
            ),
            ev(
                3,
                "tool/call",
                json!({"turn": 1, "step": 1, "callId": "c1", "name": "read", "arguments": "{}"}),
            ),
            ev(4, "turn/end", json!({"turn": 1})),
        ]);
        let ends = [TurnEnd {
            turn: 1,
            seq: 4,
            time: 4,
        }];
        let tails = turn_tail_rows(&a.snapshot(), &ends);
        assert_eq!(tails.len(), 1);
        assert!(tails[0].branch_unavailable);
    }

    #[test]
    fn turns_without_text_replies_project_no_tail() {
        let a = ConversationAssembler::load([
            ev(1, "turn/start", json!({"turn": 1})),
            ev(
                2,
                "assistant/message",
                json!({"turn": 1, "step": 1, "message": {"id": "a1", "content": [{"type": "thinking", "thinking": "hidden"}]}}),
            ),
            ev(3, "turn/end", json!({"turn": 1})),
        ]);
        let ends = [TurnEnd {
            turn: 1,
            seq: 3,
            time: 3,
        }];
        assert!(turn_tail_rows(&a.snapshot(), &ends).is_empty());
    }
}
