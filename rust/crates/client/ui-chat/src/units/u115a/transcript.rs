//! Transcript projection and GPUI rendering for the chat body.
//!
//! Conversation nodes become display rows: user bubbles, assistant
//! markdown, step-process groups (consecutive tool/context work between
//! assistant prose), retry/max-token notices, and turn errors.

use std::collections::VecDeque;

use dsh_client_ui_conversation::units::u117a::assembler::ConversationSnapshot;

use crate::browser::{
    BrowserAssistantBlock, BrowserSurfaceRow, BrowserToolCall, BrowserTranscriptRow,
    BrowserTranscriptSnapshot, browser_running_status_label, browser_turn_process_text,
};
use dsh_client_ui_conversation::units::u117a::records::{
    AssistantBlock, ConversationNode, ToolCallBlock, content_text,
};
use std::rc::Rc;

use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{App, Window};
use dsh_ui_prelude::{ActiveTheme, Locale, div, gpui, px};

use super::format::format_tokens;
use super::l10n::t;
use super::model::{
    AssistantBlock as ChatAssistantBlock, AssistantChatData, AssistantMessageNode, TurnTailChatData,
};
use super::process::{process_title, running_title, summarize};
use crate::units::u116b::turn_tail::{TurnTailViewModel, render_turn_tail_node};

/// Shell-owned interaction state for one rendered turn-tail footer row. The
/// pure renderer stays platform-neutral while the shell supplies clipboard,
/// fork, usage disclosure, locale, and clock facts as plain values/callbacks.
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
        data: Box<TurnTailChatData>,
        has_later_chat_node: bool,
    },
    /// Closed-Turn process control row with exact elapsed/stopped/failed status.
    TurnProcess {
        seq: u64,
        label: String,
        prefix: String,
        duration_parts: Vec<crate::units::u115a::format::RunDurationPart>,
    },
    /// Session-level running clock slot projected at a host-owned instant.
    RunningStatus {
        seq: u64,
        start_time_ms: Option<i64>,
        now_ms: i64,
        holding: bool,
        locale: Locale,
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
            | Self::TurnTail { seq, .. }
            | Self::TurnProcess { seq, .. }
            | Self::RunningStatus { seq, .. } => *seq,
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

/// Merge completed-turn footer rows into transcript rows in durable order. At
/// an equal `turn/end` seq the footer follows the final content row, matching
/// the finalized-followup ordering of the oracle conversation-node pipeline.
pub fn merge_turn_tail_rows(rows: Vec<Row>, tails: Vec<Row>) -> Vec<Row> {
    let mut merged = Vec::with_capacity(rows.len() + tails.len());
    let mut tails = tails.into_iter().peekable();
    for row in rows {
        while tails.peek().is_some_and(|tail| tail.seq() < row.seq()) {
            merged.push(tails.next().expect("peeked tail"));
        }
        let mut same_seq = Vec::new();
        while tails.peek().is_some_and(|tail| tail.seq() == row.seq()) {
            same_seq.push(tails.next().expect("peeked tail"));
        }
        merged.push(row);
        merged.extend(same_seq);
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

fn push_browser_tool(rows: &mut impl FnMut(Row), call: &BrowserToolCall, depth: usize) {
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
    rows(Row::Tool {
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
fn push_browser_row(
    out: &mut impl FnMut(Row),
    row: &BrowserTranscriptRow,
    lang: &str,
    now_ms: i64,
) {
    let locale = Locale::from_tag(lang).unwrap_or(Locale::En);
    match row {
        BrowserTranscriptRow::Assistant(row) => {
            let metadata = assistant_metadata(row);
            let mut visible_text = false;
            for block in &row.blocks {
                match block {
                    BrowserAssistantBlock::Text { text } if !text.trim().is_empty() => {
                        visible_text = true;
                        out(Row::Assistant {
                            seq: browser_seq(row.anchor_seq),
                            text: text.clone(),
                            streaming: row.status == "running",
                            metadata: metadata.clone(),
                        });
                    }
                    BrowserAssistantBlock::Reasoning { text } if !text.trim().is_empty() => {
                        out(Row::Reasoning {
                            seq: browser_seq(row.anchor_seq),
                            text: text.clone(),
                        });
                    }
                    _ => {}
                }
            }
            if !visible_text && metadata.is_some() {
                out(Row::Assistant {
                    seq: browser_seq(row.anchor_seq),
                    text: String::new(),
                    streaming: row.status == "running",
                    metadata,
                });
            }
        }
        BrowserTranscriptRow::Tool(row) => push_browser_tool(out, &row.call, 0),
        BrowserTranscriptRow::TurnProcess(row) => {
            if let Some(status) = browser_turn_process_text(row, locale) {
                out(Row::TurnProcess {
                    seq: browser_seq(row.anchor_seq),
                    label: status.text,
                    prefix: status.prefix,
                    duration_parts: status.duration_parts,
                });
            }
        }
        BrowserTranscriptRow::RunningStatus(row) => {
            // Compute the label at row projection time so locale behavior is covered
            // here; the renderer uses the same instants for layout and ticking.
            let _ = browser_running_status_label(row, now_ms, locale);
            out(Row::RunningStatus {
                seq: browser_seq(row.anchor_seq),
                start_time_ms: row.start_time.map(|time| time.round() as i64),
                now_ms,
                holding: row.holding,
                locale,
            });
        }
        BrowserTranscriptRow::Surface(row) => {
            let seq = browser_seq(row.seq);
            match row.kind.as_str() {
                "user" | "steering" => out(Row::User {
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
                "turn-error" => out(Row::Error {
                    seq,
                    text: surface_display_text(row),
                }),
                "turn-max-tokens" => out(Row::Notice {
                    seq,
                    text: t(lang, "message.maxTokens", &[]),
                }),
                "model-retry" => out(Row::Notice {
                    seq,
                    text: t(lang, "message.retry.started", &[]),
                }),
                "compaction" => {
                    let counts = row.data.as_ref().and_then(|data| {
                        let items = data.get("shadowedItemCount")?.as_u64()?;
                        let tokens = data.get("shadowedTokenCount")?.as_u64()?;
                        Some((items, tokens))
                    });
                    let text = counts.map_or_else(
                        || t(lang, "message.compaction.landed", &[]),
                        |(items, tokens)| {
                            let items_text = items.to_string();
                            let tokens_text =
                                format_tokens(tokens, Locale::from_tag(lang).unwrap_or_default());
                            t(
                                lang,
                                "message.compaction.completed",
                                &[("items", &items_text), ("tokens", &tokens_text)],
                            )
                        },
                    );
                    out(Row::Notice { seq, text });
                }
                _ => out(Row::Notice {
                    seq,
                    text: surface_display_text(row),
                }),
            }
        }
    }
}

fn browser_rows_uncapped(
    snapshot: &BrowserTranscriptSnapshot,
    lang: &str,
    now_ms: i64,
) -> Vec<Row> {
    let mut out = Vec::new();
    for row in &snapshot.rows {
        push_browser_row(&mut |row| out.push(row), row, lang, now_ms);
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

fn clip_turn_tail_blocks(blocks: &mut Vec<ChatAssistantBlock>, max_bytes: usize) {
    let mut remaining = max_bytes;
    let mut kept = Vec::new();
    for block in std::mem::take(blocks) {
        let ChatAssistantBlock::Text { mut text } = block else {
            continue;
        };
        clip_budget(&mut text, remaining);
        remaining = remaining.saturating_sub(text.len());
        if !text.is_empty() {
            kept.push(ChatAssistantBlock::Text { text });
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
        Row::TurnProcess { label, .. } => clip_budget(label, field_budget),
        Row::TurnTail { data, .. } => {
            let data = data.as_mut();
            if let Some(closing) = data.closing.as_mut() {
                closing.usage = None;
                clip_turn_tail_blocks(&mut closing.blocks, field_budget);
                if let Some(final_node) = closing.final_node.as_mut() {
                    final_node.usage = None;
                    final_node.blocks.clear();
                }
            }
        }
        Row::Process { .. } | Row::RunningStatus { .. } => {}
    }
}

fn json_resident_bytes(value: &serde_json::Value) -> usize {
    std::mem::size_of::<serde_json::Value>()
        + match value {
            serde_json::Value::String(text) => text.len(),
            serde_json::Value::Array(items) => items.iter().map(json_resident_bytes).sum(),
            serde_json::Value::Object(entries) => entries
                .iter()
                .map(|(key, value)| key.len() + json_resident_bytes(value))
                .sum(),
            _ => 0,
        }
}

fn chat_assistant_block_resident_bytes(block: &ChatAssistantBlock) -> usize {
    std::mem::size_of::<ChatAssistantBlock>()
        + match block {
            ChatAssistantBlock::Text { text } | ChatAssistantBlock::Reasoning { text } => {
                text.len()
            }
            ChatAssistantBlock::Image { attachment } => json_resident_bytes(attachment),
            ChatAssistantBlock::ToolCall {
                call_id,
                name,
                args_raw,
            } => call_id.len() + name.len() + args_raw.len(),
            ChatAssistantBlock::Other { block } => json_resident_bytes(block),
        }
}

fn assistant_message_resident_bytes(message: &AssistantMessageNode) -> usize {
    std::mem::size_of::<AssistantMessageNode>()
        + message.message_id.as_ref().map_or(0, String::len)
        + message
            .blocks
            .iter()
            .map(chat_assistant_block_resident_bytes)
            .sum::<usize>()
        + message.usage.as_ref().map_or(0, json_resident_bytes)
        + message
            .provider_metadata
            .as_ref()
            .map_or(0, |provider| provider.provider.len() + provider.model.len())
        + message.request_config.as_ref().map_or(0, |config| {
            config.provider.len()
                + config.model.len()
                + config.purpose.as_ref().map_or(0, String::len)
                + config.thinking.as_ref().map_or(0, String::len)
                + config.reasoning_effort.as_ref().map_or(0, String::len)
                + config.stop.iter().map(String::len).sum::<usize>()
        })
}

fn assistant_chat_resident_bytes(assistant: &AssistantChatData) -> usize {
    std::mem::size_of::<AssistantChatData>()
        + assistant
            .blocks
            .iter()
            .map(chat_assistant_block_resident_bytes)
            .sum::<usize>()
        + assistant.usage.as_ref().map_or(0, json_resident_bytes)
        + assistant
            .final_node
            .as_ref()
            .map_or(0, assistant_message_resident_bytes)
}

fn turn_tail_resident_bytes(data: &TurnTailChatData) -> usize {
    std::mem::size_of::<TurnTailChatData>()
        + data
            .closing
            .as_ref()
            .map_or(0, assistant_chat_resident_bytes)
        + data.token_usage.as_ref().map_or(0, |usage| {
            usage.routes.as_ref().map_or(0, |routes| {
                routes
                    .iter()
                    .map(|route| route.provider.len() + route.model.len())
                    .sum()
            })
        })
}

/// Approximate resident cost of one projected row, including payload strings
/// retained by the row but excluding renderer-owned element state.
pub fn row_resident_bytes(row: &Row) -> usize {
    let text_bytes = match row {
        Row::User {
            text, attachments, ..
        } => text.len() + attachments.iter().map(String::len).sum::<usize>(),
        Row::Assistant { text, metadata, .. } => {
            text.len() + metadata.as_ref().map_or(0, String::len)
        }
        Row::Reasoning { text, .. } | Row::Notice { text, .. } | Row::Error { text, .. } => {
            text.len()
        }
        Row::Process { title, running, .. } => {
            title.len() + running.as_ref().map_or(0, String::len)
        }
        Row::Tool {
            args_raw,
            result_text,
            metadata,
            ..
        } => args_raw.len() + result_text.len() + metadata.as_ref().map_or(0, String::len),
        Row::TurnTail { data, .. } => turn_tail_resident_bytes(data),
        Row::TurnProcess {
            label,
            prefix,
            duration_parts,
            ..
        } => {
            label.len()
                + prefix.len()
                + duration_parts
                    .iter()
                    .map(|part| part.text.len())
                    .sum::<usize>()
        }
        Row::RunningStatus { .. } => 0,
    };
    std::mem::size_of::<Row>() + text_bytes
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
    browser_rows_within_at(
        snapshot,
        lang,
        max_item_bytes,
        dsh_prelude::chrono::Utc::now().timestamp_millis(),
    )
}

/// Project rows at the host's clock instant. Hosts freeze `now_ms` while their
/// Session connection is unavailable and resume wall-clock time after recovery.
pub fn browser_rows_within_at(
    snapshot: &BrowserTranscriptSnapshot,
    lang: &str,
    max_item_bytes: usize,
    now_ms: i64,
) -> Vec<Row> {
    let mut rows = browser_rows_uncapped(snapshot, lang, now_ms);
    for row in &mut rows {
        enforce_row_budget(row, max_item_bytes);
    }
    rows
}

/// Project only the tail that fits the shell residency budget.
///
/// Rows are emitted through a bounded sink as the transcript is folded. Unlike
/// [`browser_rows_within`], this never materializes one display row for every
/// transcript row only to discard the older majority in the caller; peak row
/// projection memory is bounded by the budget plus the single row currently
/// being produced.
pub fn browser_rows_tail_within(
    snapshot: &BrowserTranscriptSnapshot,
    lang: &str,
    max_item_bytes: usize,
    max_items: usize,
    max_bytes: usize,
) -> Vec<Row> {
    browser_rows_tail_within_at(
        snapshot,
        lang,
        max_item_bytes,
        max_items,
        max_bytes,
        dsh_prelude::chrono::Utc::now().timestamp_millis(),
    )
}

/// Project the bounded tail at the host's clock instant so the running-clock
/// row freezes exactly while the Session connection is unavailable.
pub fn browser_rows_tail_within_at(
    snapshot: &BrowserTranscriptSnapshot,
    lang: &str,
    max_item_bytes: usize,
    max_items: usize,
    max_bytes: usize,
    now_ms: i64,
) -> Vec<Row> {
    if max_items == 0 || max_bytes <= std::mem::size_of::<Row>() {
        return Vec::new();
    }
    let mut out = VecDeque::new();
    let mut resident_bytes = 0usize;
    for transcript_row in &snapshot.rows {
        let mut emit = |mut row: Row| {
            enforce_row_budget(&mut row, max_item_bytes);
            let row_bytes = row_resident_bytes(&row);
            while !out.is_empty()
                && (out.len() >= max_items || resident_bytes + row_bytes > max_bytes)
            {
                if let Some(evicted) = out.pop_front() {
                    resident_bytes = resident_bytes.saturating_sub(row_resident_bytes(&evicted));
                }
            }
            if row_bytes <= max_bytes
                && out.len() < max_items
                && resident_bytes + row_bytes <= max_bytes
            {
                resident_bytes += row_bytes;
                out.push_back(row);
            }
        };
        push_browser_row(&mut emit, transcript_row, lang, now_ms);
    }
    out.into_iter().collect()
}

/// Retain only the newest rows fitting count and total-byte residency budgets.
/// Rows must already be in durable order. This is shared by merged transcripts
/// because turn-tail rows are added after the bounded browser projection.
pub fn retain_rows_tail_within(rows: &mut Vec<Row>, max_items: usize, max_bytes: usize) {
    let mut resident_bytes = rows.iter().map(row_resident_bytes).sum::<usize>();
    let mut evict_front = 0usize;
    while rows.len() - evict_front > max_items || resident_bytes > max_bytes {
        if evict_front == rows.len() {
            break;
        }
        resident_bytes = resident_bytes.saturating_sub(row_resident_bytes(&rows[evict_front]));
        evict_front += 1;
    }
    if evict_front > 0 {
        rows.drain(..evict_front);
    }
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
        Row::TurnProcess {
            prefix,
            duration_parts,
            ..
        } => div()
            .flex()
            .items_center()
            .h(px(33.))
            .pb(px(8.))
            .border_b(px(0.5))
            .border_color(c.alias_border_l2)
            .text_size(px(14.))
            .line_height(px(24.))
            .text_color(c.alias_label_tertiary)
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_w_0()
                    .child(prefix.clone())
                    .children(duration_parts.iter().map(|part| {
                        let node = div().child(part.text.clone());
                        if part.numeric {
                            node.font_family(cx.theme().typography.code_family.clone())
                        } else {
                            node
                        }
                    })),
            )
            .into_any_element(),
        Row::RunningStatus {
            start_time_ms,
            now_ms,
            holding,
            locale,
            ..
        } => crate::units::u126a::running::render_running_status(
            *start_time_ms,
            *now_ms,
            *holding,
            *locale,
            cx,
        ),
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
            surface_op: None,
        }
    }

    fn tail_row(seq: u64, turn: u32) -> Row {
        Row::TurnTail {
            seq,
            data: Box::new(TurnTailChatData {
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
        use crate::units::u115a::model::AssistantStatus;

        let long = "x".repeat(4096);
        let mut row = tail_row(9, 1);
        let Row::TurnTail { data, .. } = &mut row else {
            panic!("expected turn tail");
        };
        data.closing = Some(AssistantChatData {
            status: AssistantStatus::Settled,
            turn: 1,
            step: 1,
            blocks: vec![
                ChatAssistantBlock::Reasoning { text: long.clone() },
                ChatAssistantBlock::Text { text: long.clone() },
            ],
            time: 1,
            usage: Some(json!({"large": long.clone()})),
            final_node: Some(AssistantMessageNode {
                seq: 8,
                message_id: Some("m".into()),
                time: 1,
                turn: 1,
                step: 1,
                blocks: vec![ChatAssistantBlock::Text { text: long }],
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
        let ChatAssistantBlock::Text { text } = &closing.blocks[0] else {
            panic!("expected only copy text");
        };
        assert!(text.len() <= 256);
        let final_node = closing.final_node.as_ref().expect("final node");
        assert!(final_node.usage.is_none());
    }

    #[test]
    fn merged_tail_follows_same_position_rows_and_precedes_later_rows() {
        let tail = Row::TurnTail {
            seq: 91 * 1024,
            data: Box::new(TurnTailChatData {
                turn: 1,
                seq: 91,
                time: 91,
                closing: None,
                branch_unavailable: false,
                token_usage: None,
            }),
            has_later_chat_node: false,
        };
        let merged = merge_turn_tail_rows(
            vec![
                Row::Notice {
                    seq: 90 * 1024,
                    text: "before".into(),
                },
                Row::Notice {
                    seq: 91 * 1024,
                    text: "same".into(),
                },
                Row::Notice {
                    seq: 92 * 1024,
                    text: "after".into(),
                },
            ],
            vec![tail],
        );
        assert!(matches!(&merged[1], Row::Notice { text, .. } if text == "same"));
        assert!(matches!(&merged[2], Row::TurnTail { .. }));
        assert!(matches!(&merged[3], Row::Notice { text, .. } if text == "after"));
    }

    #[test]
    fn merged_tail_retention_respects_count_and_byte_budgets() {
        let tail = Row::TurnTail {
            seq: 92 * 1024,
            data: Box::new(TurnTailChatData {
                turn: 1,
                seq: 92,
                time: 92,
                closing: None,
                branch_unavailable: false,
                token_usage: None,
            }),
            has_later_chat_node: false,
        };
        assert!(row_resident_bytes(&tail) > std::mem::size_of::<Row>());
        let mut merged = merge_turn_tail_rows(
            vec![
                Row::Notice {
                    seq: 90 * 1024,
                    text: "before".into(),
                },
                Row::Notice {
                    seq: 91 * 1024,
                    text: "same".into(),
                },
            ],
            vec![tail],
        );
        retain_rows_tail_within(&mut merged, 2, usize::MAX);
        assert_eq!(merged.len(), 2);
        assert!(matches!(&merged[0], Row::Notice { text, .. } if text == "same"));
        assert!(matches!(&merged[1], Row::TurnTail { .. }));

        let tail_bytes = row_resident_bytes(&merged[1]);
        let mut only_tail = vec![merged[1].clone()];
        retain_rows_tail_within(&mut only_tail, 2, tail_bytes - 1);
        assert!(only_tail.is_empty());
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

    fn browser_user_row(seq: f64, text: &str) -> BrowserTranscriptRow {
        BrowserTranscriptRow::Surface(BrowserSurfaceRow {
            key: format!("user:{seq}"),
            kind: "user".into(),
            seq,
            time: seq,
            message_id: None,
            content: vec![json!({"type":"text","text":text})],
            attachments: Vec::new(),
            source: None,
            data: None,
        })
    }

    #[test]
    fn tail_projection_preserves_order_within_count_and_byte_budgets() {
        let snapshot = BrowserTranscriptSnapshot {
            rows: (1..=32)
                .map(|seq| browser_user_row(seq as f64, &format!("row-{seq}")))
                .collect(),
            running: false,
            revision: 32,
            diagnostics: Vec::new(),
        };
        let rows = browser_rows_tail_within(&snapshot, "en", 64 * 1024, 5, usize::MAX);
        let texts: Vec<&str> = rows
            .iter()
            .map(|row| match row {
                Row::User { text, .. } => text.as_str(),
                other => panic!("unexpected row: {other:?}"),
            })
            .collect();
        assert_eq!(texts, ["row-28", "row-29", "row-30", "row-31", "row-32"]);

        let uncounted = browser_rows_tail_within(&snapshot, "en", 64 * 1024, 32, usize::MAX);
        let tail_two_bytes = uncounted[30..]
            .iter()
            .map(row_resident_bytes)
            .sum::<usize>();
        let byte_bounded = browser_rows_tail_within(&snapshot, "en", 64 * 1024, 32, tail_two_bytes);
        let byte_texts: Vec<&str> = byte_bounded
            .iter()
            .map(|row| match row {
                Row::User { text, .. } => text.as_str(),
                other => panic!("unexpected row: {other:?}"),
            })
            .collect();
        assert_eq!(byte_texts, ["row-31", "row-32"]);
        assert!(byte_bounded.iter().map(row_resident_bytes).sum::<usize>() <= tail_two_bytes);
    }
    #[test]
    fn browser_projection_carries_process_labels_and_frozen_running_clock() {
        use crate::browser::{BrowserEvent, BrowserTranscriptAssembler};

        let mut assembler = BrowserTranscriptAssembler::new();
        assembler.apply(BrowserEvent::durable(
            "turn/start",
            1.0,
            1_000.0,
            json!({"turn":1}),
        ));
        let mut user = BrowserEvent::durable(
            "user/message",
            2.0,
            1_100.0,
            json!({"id":"u","turn":1,"content":[{"type":"text","text":"hi"}],"source":{"kind":"user"}}),
        );
        user.surface_op = Some(json!("append"));
        assembler.apply(user);

        let running = assembler.snapshot_with_running(true);
        let rows = browser_rows_within_at(&running, "en", 1024, 3_000);
        assert!(rows.iter().any(|row| matches!(
            row,
            Row::RunningStatus {
                start_time_ms: Some(1_000),
                now_ms: 3_000,
                holding: false,
                ..
            }
        )));

        assembler.apply(BrowserEvent::durable(
            "turn/end",
            3.0,
            49_000.0,
            json!({"turn":1,"reason":{"kind":"completed"}}),
        ));
        let closed = assembler.snapshot();
        let rows = browser_rows_within_at(&closed, "en", 1024, 50_000);
        assert!(rows.iter().any(|row| matches!(
            row,
            Row::TurnProcess { label, .. } if label == "Completed in 48s"
        )));
        assert!(
            !rows
                .iter()
                .any(|row| matches!(row, Row::RunningStatus { .. }))
        );
    }
}
