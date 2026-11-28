//! Transcript projection and GPUI rendering for the chat body.
//!
//! Conversation nodes become display rows: user bubbles, assistant
//! markdown, step-process groups (consecutive tool/context work between
//! assistant prose), retry/max-token notices, and turn errors.

use dsh_client_ui_conversation::units::u117a::assembler::ConversationSnapshot;

use crate::browser::{
    BrowserAssistantBlock, BrowserSurfaceRow, BrowserToolCall, BrowserTranscriptRow,
    BrowserTranscriptSnapshot,
};
use dsh_client_ui_conversation::units::u117a::records::{
    AssistantBlock, ConversationNode, ToolCallBlock, content_text,
};
use std::rc::Rc;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{App, Window};
use dsh_ui_prelude::{ActiveTheme, Locale, div, gpui, px};

use super::l10n::t;
use super::model::TurnTailChatData;
use super::process::{process_title, running_title, summarize};
use crate::units::u116b::turn_tail::{TurnTailViewModel, render_turn_tail_node};

/// Shell-owned interaction state for one rendered turn-tail footer row. The
/// shell owns clipboard, fork dispatch, and open usage panels, so the pure row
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
        attachments: Vec<String>,
    },
    Assistant {
        seq: u64,
        text: String,
        streaming: bool,
        metadata: Option<String>,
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
    Tool {
        seq: u64,
        call_id: String,
        name: String,
        phase: String,
        depth: usize,
        args_raw: String,
        result_text: String,
        is_error: bool,
        metadata: Option<String>,
    },
    Notice {
        seq: u64,
        text: String,
    },
    Error {
        seq: u64,
        text: String,
    },
    /// Completed-turn footer projected by the turn-tail accounting bridge.
    TurnTail {
        seq: u64,
        data: Rc<TurnTailChatData>,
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
            | Self::Tool { seq, .. }
            | Self::Notice { seq, .. }
            | Self::Error { seq, .. }
            | Self::TurnTail { seq, .. } => *seq,
        }
    }
}

/// Turn-tail facts are derived in durable Session sequence coordinates, while
/// browser rows scale integer seqs to preserve fractional live positions.
/// Scale only the row ordering key; `data.seq` remains the exact fork boundary
/// sent back to the Session service.
pub fn scale_turn_tail_rows_for_browser(rows: Vec<Row>) -> Vec<Row> {
    rows.into_iter()
        .map(|row| match row {
            Row::TurnTail {
                seq,
                data,
                has_later_chat_node,
            } => Row::TurnTail {
                seq: seq.saturating_mul(crate::browser::SEQ_SCALE as u64),
                data,
                has_later_chat_node,
            },
            row => row,
        })
        .collect()
}

/// Merge sorted turn-tail rows into sorted transcript rows. At the same
/// durable boundary the content row publishes first and its footer follows.
pub fn merge_turn_tail_rows(rows: Vec<Row>, tails: Vec<Row>) -> Vec<Row> {
    let mut merged = Vec::with_capacity(rows.len() + tails.len());
    let mut tails = tails.into_iter().peekable();
    for row in rows {
        while tails.peek().is_some_and(|tail| tail.seq() < row.seq()) {
            if let Some(tail) = tails.next() {
                merged.push(tail);
            }
        }
        let mut same_seq_tails = Vec::new();
        while tails.peek().is_some_and(|tail| tail.seq() == row.seq()) {
            if let Some(tail) = tails.next() {
                same_seq_tails.push(tail);
            }
        }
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
                metadata: None,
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
                        attachments: Vec::new(),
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

fn browser_seq(seq: f64) -> u64 {
    (seq.max(0.0) * 1024.0).round() as u64
}

fn compact_json(value: &serde_json::Value) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "{}".into())
}

fn assistant_metadata(row: &crate::browser::BrowserAssistantRow) -> Option<String> {
    let mut metadata = serde_json::Map::new();
    metadata.insert("status".into(), row.status.clone().into());
    if let Some(usage) = &row.usage {
        metadata.insert("usage".into(), usage.clone());
    }
    if let Some(provider) = &row.provider_metadata {
        metadata.insert(
            "provider".into(),
            serde_json::json!({"provider": provider.provider, "model": provider.model}),
        );
    }
    if let Some(config) = &row.request_config {
        metadata.insert("requestConfig".into(), config.clone());
    }
    if let Some(timing) = &row.timing {
        metadata.insert(
            "timing".into(),
            serde_json::json!({
                "stepStartTime": timing.step_start_time,
                "firstTokenTime": timing.first_token_time,
                "completedTime": timing.completed_time,
            }),
        );
    }
    if row.interrupted {
        metadata.insert("interrupted".into(), true.into());
    }
    let value = serde_json::Value::Object(metadata);
    (value != serde_json::json!({"status": row.status})).then(|| compact_json(&value))
}

fn push_browser_tool(rows: &mut Vec<Row>, call: &BrowserToolCall, depth: usize) {
    let result_text = call
        .result_content
        .iter()
        .map(|part| {
            part.get("text")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| compact_json(part))
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut metadata = serde_json::Map::new();
    if let Some(seq) = call.result_seq {
        metadata.insert("resultSeq".into(), seq.into());
    }
    if let Some(time) = call.result_time {
        metadata.insert("resultTime".into(), time.into());
    }
    if let Some(error) = &call.error {
        metadata.insert(
            "error".into(),
            serde_json::json!({"name": error.name, "code": error.code, "reason": error.reason}),
        );
    }
    if let Some(meta) = &call.meta {
        metadata.insert("meta".into(), meta.clone());
    }
    let metadata = if metadata.is_empty() {
        None
    } else {
        Some(compact_json(&serde_json::Value::Object(metadata)))
    };
    rows.push(Row::Tool {
        seq: browser_seq(call.result_seq.unwrap_or(call.time)),
        call_id: call.call_id.clone(),
        name: call.name.clone(),
        phase: call.phase.clone(),
        depth,
        args_raw: call.args_raw.clone(),
        result_text,
        is_error: call.is_error,
        metadata,
    });
    for child in &call.sub_calls {
        push_browser_tool(rows, child, depth + 1);
    }
}

fn surface_display_text(row: &BrowserSurfaceRow) -> String {
    let content = row
        .content
        .iter()
        .filter_map(|part| part.get("text").and_then(serde_json::Value::as_str))
        .collect::<Vec<_>>()
        .join("\n");
    if !content.is_empty() {
        content
    } else if let Some(data) = &row.data {
        compact_json(data)
    } else {
        row.content
            .iter()
            .map(compact_json)
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// Project the lossless browser transcript into native display rows. Unlike
/// [`rows`], this path does not collapse tool calls into process summaries and
/// carries attachment/request/provider/tool metadata through to the renderer.
fn browser_rows_uncapped(snapshot: &BrowserTranscriptSnapshot, lang: &str) -> Vec<Row> {
    let mut out = Vec::new();
    for row in &snapshot.rows {
        match row {
            BrowserTranscriptRow::Assistant(row) => {
                let metadata = assistant_metadata(row);
                let mut visible_text = false;
                for block in &row.blocks {
                    match block {
                        BrowserAssistantBlock::Text { text } if !text.trim().is_empty() => {
                            visible_text = true;
                            out.push(Row::Assistant {
                                seq: browser_seq(row.anchor_seq),
                                text: text.clone(),
                                streaming: row.status == "running",
                                metadata: metadata.clone(),
                            });
                        }
                        BrowserAssistantBlock::Reasoning { text } if !text.trim().is_empty() => {
                            out.push(Row::Reasoning {
                                seq: browser_seq(row.anchor_seq),
                                text: text.clone(),
                            });
                        }
                        _ => {}
                    }
                }
                if !visible_text && metadata.is_some() {
                    out.push(Row::Assistant {
                        seq: browser_seq(row.anchor_seq),
                        text: String::new(),
                        streaming: row.status == "running",
                        metadata,
                    });
                }
            }
            BrowserTranscriptRow::Tool(row) => push_browser_tool(&mut out, &row.call, 0),
            BrowserTranscriptRow::Surface(row) => {
                let seq = browser_seq(row.seq);
                match row.kind.as_str() {
                    "user" | "steering" => out.push(Row::User {
                        seq,
                        text: surface_display_text(row),
                        attachments: row
                            .attachments
                            .iter()
                            .take(4)
                            .map(|attachment| {
                                let label = attachment
                                    .name
                                    .clone()
                                    .or_else(|| attachment.path.clone())
                                    .or_else(|| attachment.url.clone())
                                    .unwrap_or_else(|| attachment.kind.clone());
                                format!("{} {}", label, compact_json(&attachment.raw))
                            })
                            .collect(),
                    }),
                    "turn-error" => out.push(Row::Error {
                        seq,
                        text: surface_display_text(row),
                    }),
                    "turn-max-tokens" => out.push(Row::Notice {
                        seq,
                        text: t(lang, "message.maxTokens", &[]),
                    }),
                    "model-retry" => out.push(Row::Notice {
                        seq,
                        text: t(lang, "message.retry.started", &[]),
                    }),
                    _ => out.push(Row::Notice {
                        seq,
                        text: surface_display_text(row),
                    }),
                }
            }
        }
    }
    out
}

fn truncate_within_budget(text: &mut String, max_bytes: usize) {
    let mut end = max_bytes.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
}

fn clip_budget(text: &mut String, max_bytes: usize) {
    if text.len() <= max_bytes {
        return;
    }
    const ELLIPSIS_BYTES: usize = 3;
    if max_bytes <= ELLIPSIS_BYTES {
        truncate_within_budget(text, max_bytes);
        return;
    }
    truncate_within_budget(text, max_bytes - ELLIPSIS_BYTES);
    text.push('…');
}

fn clip_turn_tail_blocks(blocks: &mut Vec<super::model::AssistantBlock>, max_bytes: usize) {
    let mut remaining = max_bytes;
    let mut kept = Vec::new();
    for block in std::mem::take(blocks) {
        let super::model::AssistantBlock::Text { mut text } = block else {
            continue;
        };
        clip_budget(&mut text, remaining);
        remaining = remaining.saturating_sub(text.len());
        if !text.is_empty() {
            kept.push(super::model::AssistantBlock::Text { text });
        }
    }
    *blocks = kept;
}

/// Apply the display payload budget to one row. Turn-tail footers keep only
/// the text blocks their copy action consumes; durable non-text content stays
/// in the Session event window rather than being duplicated into the footer.
pub fn enforce_row_budget(row: &mut Row, max_item_bytes: usize) {
    let field_budget = (max_item_bytes / 8).max(256);
    match row {
        Row::User {
            text, attachments, ..
        } => {
            clip_budget(text, field_budget);
            for attachment in attachments {
                clip_budget(attachment, field_budget);
            }
        }
        Row::Assistant { text, metadata, .. } => {
            clip_budget(text, field_budget);
            if let Some(metadata) = metadata {
                clip_budget(metadata, field_budget);
            }
        }
        Row::Tool {
            args_raw,
            result_text,
            metadata,
            ..
        } => {
            clip_budget(args_raw, field_budget);
            clip_budget(result_text, field_budget);
            if let Some(metadata) = metadata {
                clip_budget(metadata, field_budget);
            }
        }
        Row::Reasoning { text, .. } | Row::Notice { text, .. } | Row::Error { text, .. } => {
            clip_budget(text, field_budget);
        }
        Row::TurnTail { data, .. } => {
            let data = Rc::make_mut(data);
            if let Some(closing) = data.closing.as_mut() {
                closing.usage = None;
                clip_turn_tail_blocks(&mut closing.blocks, field_budget);
                if let Some(final_node) = closing.final_node.as_mut() {
                    final_node.usage = None;
                    final_node.blocks.clear();
                }
            }
        }
        Row::Process { .. } => {}
    }
}

/// Project rows with a hard per-item byte ceiling. The shell combines this
/// with count and total-byte residency limits so transcript memory cannot grow
/// with unbounded result or metadata payloads.
pub fn browser_rows(snapshot: &BrowserTranscriptSnapshot, lang: &str) -> Vec<Row> {
    browser_rows_within(snapshot, lang, 64 * 1024)
}

pub fn browser_rows_within(
    snapshot: &BrowserTranscriptSnapshot,
    lang: &str,
    max_item_bytes: usize,
) -> Vec<Row> {
    let mut rows = browser_rows_uncapped(snapshot, lang);
    for row in &mut rows {
        enforce_row_budget(row, max_item_bytes);
    }
    rows
}

/// Render one row with the chat column geometry (16px gaps, 12px bubble padding).
/// Interactive turn tails require the shell-owned interaction state.
pub fn render_row(
    row: &Row,
    interaction: Option<&TurnTailInteraction>,
    cx: &App,
) -> gpui::AnyElement {
    let c = cx.theme().palette;
    match row {
        Row::User {
            text, attachments, ..
        } => div()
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
                    .child(text.clone())
                    .children(attachments.iter().map(|attachment| {
                        div()
                            .text_size(px(12.))
                            .text_color(c.alias_label_secondary)
                            .child(attachment.clone())
                    })),
            )
            .into_any_element(),
        Row::Assistant { text, metadata, .. } => div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .text_color(c.alias_label_primary)
            .child(text.clone())
            .children(metadata.iter().map(|metadata| {
                div()
                    .text_size(px(11.))
                    .text_color(c.alias_label_secondary)
                    .child(metadata.clone())
            }))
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
        Row::Tool {
            name,
            phase,
            depth,
            args_raw,
            result_text,
            is_error,
            metadata,
            ..
        } => {
            let mut lines = vec![format!("{} · {}", phase, name)];
            if !args_raw.is_empty() {
                lines.push(format!("args: {args_raw}"));
            }
            if !result_text.is_empty() {
                lines.push(result_text.clone());
            }
            if let Some(metadata) = metadata {
                lines.push(metadata.clone());
            }
            div()
                .pl(px((*depth as f32) * 16.))
                .text_size(px(13.))
                .text_color(if *is_error {
                    c.alias_state_warn_primary
                } else {
                    c.alias_label_secondary
                })
                .child(lines.join("\n"))
                .into_any_element()
        }
        Row::Notice { text, .. } => div()
            .text_size(px(13.))
            .text_color(c.alias_label_secondary)
            .child(text.clone())
            .into_any_element(),
        Row::TurnTail { data, .. } => {
            let interaction =
                interaction.expect("rendering a turn-tail row requires shell interaction state");
            render_turn_tail_node(
                &format!("shell-turn-tail-{}", data.turn),
                data,
                &interaction.view,
                None,
                Vec::new(),
                None,
                interaction.copy_action.clone(),
                interaction.branch_action.clone(),
                interaction.usage_toggle.clone(),
                interaction.locale,
                cx,
            )
        }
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

    fn tail_row(seq: u64, turn: u32) -> Row {
        Row::TurnTail {
            seq,
            data: Rc::new(TurnTailChatData {
                turn,
                seq,
                time: seq,
                closing: None,
                branch_unavailable: false,
                token_usage: None,
            }),
            has_later_chat_node: false,
        }
    }

    #[test]
    fn merge_orders_tail_rows_after_same_seq_content() {
        let rows = vec![
            Row::Notice {
                seq: 6,
                text: "content".into(),
            },
            Row::Notice {
                seq: 20,
                text: "later".into(),
            },
        ];
        let merged = merge_turn_tail_rows(rows, vec![tail_row(6, 1), tail_row(12, 2)]);
        assert!(matches!(merged[0], Row::Notice { seq: 6, .. }));
        assert!(matches!(merged[1], Row::TurnTail { seq: 6, .. }));
        assert!(matches!(merged[2], Row::TurnTail { seq: 12, .. }));
        assert!(matches!(merged[3], Row::Notice { seq: 20, .. }));
    }

    #[test]
    fn browser_scaling_changes_only_the_ordering_key() {
        let scaled = scale_turn_tail_rows_for_browser(vec![tail_row(7, 1)]);
        let Row::TurnTail { seq, data, .. } = &scaled[0] else {
            panic!("expected turn tail");
        };
        assert_eq!(*seq, 7 * 1024);
        assert_eq!(data.seq, 7);
    }

    #[test]
    fn turn_tail_budget_bounds_copy_text_and_drops_duplicate_usage() {
        use crate::units::u115a::model::{
            AssistantChatData, AssistantMessageNode, AssistantStatus,
        };

        let long = "x".repeat(4096);
        let mut row = tail_row(9, 1);
        let Row::TurnTail { data, .. } = &mut row else {
            panic!("expected turn tail");
        };
        let data = Rc::make_mut(data);
        data.closing = Some(AssistantChatData {
            status: AssistantStatus::Settled,
            turn: 1,
            step: 1,
            blocks: vec![
                super::super::model::AssistantBlock::Reasoning { text: long.clone() },
                super::super::model::AssistantBlock::Text { text: long.clone() },
            ],
            time: 1,
            usage: Some(json!({"large": long.clone()})),
            final_node: Some(AssistantMessageNode {
                seq: 8,
                message_id: Some("m".into()),
                time: 1,
                turn: 1,
                step: 1,
                blocks: vec![super::super::model::AssistantBlock::Text { text: long }],
                usage: Some(json!({"large": "usage"})),
                provider_metadata: None,
                request_config: None,
                timing: None,
                interrupted: false,
            }),
        });
        enforce_row_budget(&mut row, 1024);
        let Row::TurnTail { data, .. } = &row else {
            panic!("expected turn tail");
        };
        let closing = data.closing.as_ref().expect("closing");
        assert!(closing.usage.is_none());
        assert_eq!(closing.blocks.len(), 1);
        let super::super::model::AssistantBlock::Text { text } = &closing.blocks[0] else {
            panic!("expected only copy text");
        };
        assert!(text.len() <= 256);
        let final_node = closing.final_node.as_ref().expect("final node");
        assert!(final_node.usage.is_none());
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
