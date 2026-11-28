//! Transcript projection and GPUI rendering for the chat body.
//!
//! Conversation nodes become display rows: user bubbles, assistant
//! markdown, step-process groups (consecutive tool/context work between
//! assistant prose), retry/max-token notices, and turn errors.

use dsh_client_ui_conversation::units::u117a::assembler::ConversationSnapshot;
use dsh_client_ui_conversation::units::u117a::records::{
    AssistantBlock, ConversationNode, ToolCallBlock, content_text,
};
use std::rc::Rc;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{App, Window};
use dsh_ui_prelude::{ActiveTheme, div, gpui, px};

use super::compaction::{
    AutomaticCompactionProgress, CompactionEventInput, automatic_compaction_text,
    project_automatic_compactions,
};
use super::l10n::t;
use super::model::TurnTailChatData;
use super::process::{process_title, running_title, summarize};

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
    Compaction {
        key: String,
        seq: u64,
        text: String,
        summary_event_seq: Option<u64>,
        progress: Option<AutomaticCompactionProgress>,
        opening: bool,
        failure: Option<String>,
    },
    Error {
        seq: u64,
        text: String,
    },
    /// Completed-turn footer projected by the turn-tail accounting bridge.
    TurnTail {
        seq: u64,
        data: Box<TurnTailChatData>,
        has_later_chat_node: bool,
    },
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

pub fn row_seq(row: &Row) -> u64 {
    match row {
        Row::User { seq, .. }
        | Row::Assistant { seq, .. }
        | Row::Reasoning { seq, .. }
        | Row::Process { seq, .. }
        | Row::Notice { seq, .. }
        | Row::Compaction { seq, .. }
        | Row::Error { seq, .. }
        | Row::TurnTail { seq, .. } => *seq,
    }
}

fn compaction_checkpoint_source(source: &dsh_ui_prelude::serde_json::Value) -> bool {
    source
        .get("kind")
        .and_then(dsh_ui_prelude::serde_json::Value::as_str)
        == Some("compact-checkpoint")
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
                    ConversationNode::User {
                        content, source, ..
                    }
                    | ConversationNode::Steering {
                        content, source, ..
                    } => {
                        if !compaction_checkpoint_source(source) {
                            out.push(Row::User {
                                seq,
                                text: content_text(content),
                            })
                        }
                    }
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

/// Project display rows and merge checkpoint-correlated automatic compactions.
///
/// The legacy assembler predates the compaction business Definition and drops
/// lifecycle-only events, so Chat owns this narrow projection at its boundary.
/// Rows remain stable-sorted by durable sequence; streaming rows stay at the
/// tail through their `u64::MAX` sequence sentinel.
pub fn rows_with_compactions(
    snapshot: &ConversationSnapshot,
    events: &[CompactionEventInput],
    lang: &str,
) -> Vec<Row> {
    let mut out = rows(snapshot, lang);
    let locale = dsh_ui_prelude::Locale::detect();
    for compaction in project_automatic_compactions(events) {
        out.push(Row::Compaction {
            key: compaction.compaction_id.clone(),
            seq: compaction.seq,
            text: automatic_compaction_text(&compaction, locale),
            summary_event_seq: compaction.summary_event_seq,
            progress: compaction.progress,
            opening: false,
            failure: None,
        });
    }
    out.sort_by_key(row_seq);
    out
}

/// Open one landed compaction summary. Arguments are the visible checkpoint
/// row seq followed by its summary event seq.
pub type CompactionOpenAction = Rc<dyn Fn(String, u64, &mut Window, &mut App)>;

/// Render one row with the chat column geometry (16px gaps, 12px bubble padding).
pub fn render_row_with_action(
    row: &Row,
    open_compaction: Option<CompactionOpenAction>,
    cx: &App,
) -> gpui::AnyElement {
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
        Row::Compaction {
            key,
            seq: _,
            text,
            summary_event_seq,
            progress,
            opening,
            failure,
        } => {
            let failed = matches!(
                progress,
                Some(AutomaticCompactionProgress::Interrupted)
                    | Some(AutomaticCompactionProgress::Ended { error: Some(_) })
            );
            let lang = cx
                .try_global::<dsh_ui_prelude::locale::Catalog>()
                .map_or("en", |catalog| catalog.locale().code());
            let body = div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .h(px(24.0))
                .rounded(px(8.0))
                .text_size(px(13.))
                .line_height(px(20.0))
                .text_color(if failed {
                    c.alias_state_warn_primary
                } else {
                    c.alias_label_tertiary
                })
                .child(dsh_ui_prelude::icon("api-outline").size(14.0))
                .child(t(
                    lang,
                    if progress.is_some() {
                        "message.compaction.commandTitle"
                    } else {
                        "message.compaction"
                    },
                    &[],
                ))
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .child(text.clone()),
                );
            let control = if let (Some(open), Some(summary_seq)) =
                (open_compaction, *summary_event_seq)
                && !*opening
            {
                let row_key = key.clone();
                body.id(dsh_ui_prelude::gpui::ElementId::Name(
                    format!("transcript-compaction-{row_key}").into(),
                ))
                .cursor_pointer()
                .on_click(move |_, window, cx| open(row_key.clone(), summary_seq, window, cx))
                .into_any_element()
            } else {
                body.into_any_element()
            };
            if let Some(failure) = failure {
                div()
                    .flex()
                    .flex_col()
                    .child(control)
                    .child(
                        div()
                            .pt(px(4.0))
                            .text_size(px(12.0))
                            .line_height(px(18.0))
                            .text_color(c.alias_state_warn_primary)
                            .child(failure.clone()),
                    )
                    .into_any_element()
            } else {
                control
            }
        }
        Row::TurnTail { data, .. } => div()
            .text_size(px(13.))
            .text_color(c.alias_label_secondary)
            .child(format!("Turn {}", data.turn))
            .into_any_element(),
        Row::Error { text, .. } => div()
            .text_size(px(13.))
            .text_color(c.alias_state_warn_primary)
            .child(text.clone())
            .into_any_element(),
    }
}

/// Compatibility renderer for rows without compaction-open integration.
pub fn render_row(row: &Row, cx: &App) -> gpui::AnyElement {
    render_row_with_action(row, None, cx)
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
}
