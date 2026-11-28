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
    AssistantBlock, CompactionProgress, ConversationNode, ToolCallBlock, content_text,
};
use dsh_ui_prelude::gpui::App;
use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::locale::Catalog;
use dsh_ui_prelude::{ActiveTheme, Locale, div, gpui, px};

use super::compaction_preview::{CompactionInteractionState, render_compaction_item};
use super::format::RunDurationPart;
use super::l10n::t;
use super::locale::t as locale_t;
use super::model::TurnTailChatData;
use super::process::{process_title, running_title, summarize};
use crate::units::u115a::model::CompactionSummaryNode;
use crate::units::u116b::controls::RowCallback;
use crate::units::u126a::running::render_running_status;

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
    Compaction {
        seq: u64,
        summary_event_seq: Option<u64>,
        shadowed_item_count: Option<u64>,
        shadowed_token_count: Option<u64>,
        progress: Option<CompactionProgress>,
        manual: bool,
        fallback_summary: Option<String>,
    },
    Command {
        seq: u64,
        title: String,
        summary: String,
        state: String,
        body: Option<String>,
    },
    Notice {
        seq: u64,
        text: String,
    },
    Error {
        seq: u64,
        text: String,
    },
    /// Live or held running-turn tail indicator.
    RunningStatus {
        start_time_ms: Option<i64>,
        now_ms: i64,
        holding: bool,
    },
    /// Terminal fixed-duration/status control replacing the running Turn row.
    TurnStatus {
        seq: u64,
        label: String,
        duration: Vec<RunDurationPart>,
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
                    ConversationNode::Compaction {
                        summary_event_seq,
                        shadowed_item_count,
                        shadowed_token_count,
                        progress,
                        ..
                    } => out.push(Row::Compaction {
                        seq,
                        summary_event_seq: *summary_event_seq,
                        shadowed_item_count: *shadowed_item_count,
                        shadowed_token_count: *shadowed_token_count,
                        progress: progress.clone(),
                        manual: false,
                        fallback_summary: None,
                    }),
                    ConversationNode::Command {
                        command_id: _,
                        name,
                        outcome,
                        compaction,
                        ..
                    } => {
                        if let Some(compaction) = compaction {
                            out.push(Row::Compaction {
                                seq,
                                summary_event_seq: compaction.summary_event_seq,
                                shadowed_item_count: compaction.shadowed_item_count,
                                shadowed_token_count: compaction.shadowed_token_count,
                                progress: None,
                                manual: true,
                                fallback_summary: outcome
                                    .as_ref()
                                    .and_then(|outcome| outcome.text.clone()),
                            });
                        } else {
                            let running = name.as_deref() == Some("compact");
                            let summary = match outcome {
                                None => {
                                    if running {
                                        t(lang, "message.compaction.running", &[])
                                    } else {
                                        t(lang, "command.running", &[])
                                    }
                                }
                                Some(outcome) => outcome.text.clone().unwrap_or_else(|| {
                                    if outcome.success {
                                        t(lang, "command.done", &[])
                                    } else {
                                        t(lang, "command.failed", &[])
                                    }
                                }),
                            };
                            let body = outcome
                                .as_ref()
                                .and_then(|outcome| outcome.text.clone())
                                .filter(|text| text.contains('\n'));
                            out.push(Row::Command {
                                seq,
                                title: name
                                    .clone()
                                    .unwrap_or_else(|| t(lang, "command.title", &[])),
                                summary,
                                state: match outcome {
                                    None => "running".into(),
                                    Some(outcome) if outcome.success => "ok".into(),
                                    Some(_) => "error".into(),
                                },
                                body,
                            });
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

fn json_u64(value: Option<&serde_json::Value>) -> Option<u64> {
    value.and_then(serde_json::Value::as_u64)
}

fn compaction_progress(value: Option<&serde_json::Value>) -> Option<CompactionProgress> {
    match value?.get("status").and_then(serde_json::Value::as_str) {
        Some("running") => Some(CompactionProgress::Running),
        Some("interrupted") => Some(CompactionProgress::Interrupted),
        Some("ended") => Some(CompactionProgress::Ended {
            error: value?
                .get("error")
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned),
        }),
        _ => None,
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
            BrowserTranscriptRow::Turn(row) => out.push(Row::Notice {
                seq: browser_seq(row.anchor_seq),
                text: format!(
                    "Turn {} · {} · {} tools · {} messages",
                    row.turn, row.status, row.tool_call_count, row.message_count
                ),
            }),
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
                    "compaction" => out.push(Row::Compaction {
                        seq,
                        summary_event_seq: row
                            .data
                            .as_ref()
                            .and_then(|data| json_u64(data.get("summaryEventSeq"))),
                        shadowed_item_count: row
                            .data
                            .as_ref()
                            .and_then(|data| json_u64(data.get("shadowedItemCount"))),
                        shadowed_token_count: row
                            .data
                            .as_ref()
                            .and_then(|data| json_u64(data.get("shadowedTokenCount"))),
                        progress: compaction_progress(
                            row.data.as_ref().and_then(|data| data.get("progress")),
                        ),
                        manual: false,
                        fallback_summary: None,
                    }),
                    "manual-compaction" | "command" => {
                        let data = row.data.as_ref();
                        let compaction = data.and_then(|data| data.get("compaction"));
                        if row.kind == "manual-compaction"
                            && compaction.is_some_and(|value| !value.is_null())
                        {
                            let outcome_text = data
                                .and_then(|data| data.get("outcome"))
                                .and_then(|outcome| outcome.get("text"))
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_owned);
                            out.push(Row::Compaction {
                                seq,
                                summary_event_seq: compaction
                                    .and_then(|data| json_u64(data.get("summaryEventSeq"))),
                                shadowed_item_count: compaction
                                    .and_then(|data| json_u64(data.get("shadowedItemCount"))),
                                shadowed_token_count: compaction
                                    .and_then(|data| json_u64(data.get("shadowedTokenCount"))),
                                progress: None,
                                manual: true,
                                fallback_summary: outcome_text,
                            });
                        } else {
                            let name = data
                                .and_then(|data| data.get("name"))
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_owned);
                            let outcome = data.and_then(|data| data.get("outcome"));
                            let outcome_present = outcome.is_some_and(|value| !value.is_null());
                            let success = outcome
                                .and_then(|outcome| outcome.get("success"))
                                .and_then(serde_json::Value::as_bool)
                                .unwrap_or(false);
                            let text = outcome
                                .and_then(|outcome| outcome.get("text"))
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_owned);
                            let compact = name.as_deref() == Some("compact");
                            let summary = if !outcome_present {
                                if compact {
                                    t(lang, "message.compaction.running", &[])
                                } else {
                                    t(lang, "command.running", &[])
                                }
                            } else {
                                text.clone().unwrap_or_else(|| {
                                    if success {
                                        t(lang, "command.done", &[])
                                    } else {
                                        t(lang, "command.failed", &[])
                                    }
                                })
                            };
                            out.push(Row::Command {
                                seq,
                                title: name.unwrap_or_else(|| t(lang, "command.title", &[])),
                                summary,
                                state: if !outcome_present {
                                    "running".into()
                                } else if success {
                                    "ok".into()
                                } else {
                                    "error".into()
                                },
                                body: text.filter(|text| text.contains('\n')),
                            });
                        }
                    }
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

fn clip_budget(text: &mut String, max_bytes: usize) {
    if text.len() <= max_bytes {
        return;
    }
    let mut end = max_bytes.saturating_sub(1);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text.push('…');
}

fn enforce_row_budget(row: &mut Row, max_item_bytes: usize) {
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
        Row::Process { .. }
        | Row::RunningStatus { .. }
        | Row::TurnStatus { .. }
        | Row::TurnTail { .. } => {}
        Row::Command {
            title,
            summary,
            body,
            ..
        } => {
            clip_budget(title, field_budget);
            clip_budget(summary, field_budget);
            if let Some(body) = body {
                clip_budget(body, field_budget);
            }
        }
        Row::Compaction {
            progress,
            fallback_summary,
            ..
        } => {
            if let Some(CompactionProgress::Ended { error: Some(error) }) = progress {
                clip_budget(error, field_budget);
            }
            if let Some(fallback_summary) = fallback_summary {
                clip_budget(fallback_summary, field_budget);
            }
        }
        Row::Process { .. } | Row::TurnTail { .. } => {}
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

/// Shell-owned interaction binding for one compaction marker. The callback is
/// asynchronous in the shell; the row itself only starts the gesture and renders
/// the current epoch state.
#[derive(Clone)]
pub struct CompactionRowBinding {
    pub available: bool,
    pub interaction: CompactionInteractionState,
    pub open: RowCallback,
}

fn render_locale(cx: &App) -> Locale {
    cx.try_global::<Catalog>()
        .map_or_else(Locale::detect, |catalog| catalog.locale())
}

fn compaction_progress_copy(
    progress: Option<&CompactionProgress>,
    locale: Locale,
) -> (Option<String>, Option<String>) {
    match progress {
        None => (None, None),
        Some(CompactionProgress::Running) => (
            Some(locale_t(locale, "message.compaction.commandTitle")),
            Some(locale_t(locale, "message.compaction.running")),
        ),
        Some(CompactionProgress::Interrupted) => (
            Some(locale_t(locale, "message.compaction.commandTitle")),
            Some(locale_t(locale, "message.taskStopped")),
        ),
        Some(CompactionProgress::Ended { error }) => (
            Some(locale_t(locale, "message.compaction.commandTitle")),
            Some(
                error
                    .clone()
                    .unwrap_or_else(|| locale_t(locale, "command.done")),
            ),
        ),
    }
}

fn render_command_status_row(
    title: &str,
    summary: &str,
    state: &str,
    body: Option<&str>,
    cx: &App,
) -> gpui::AnyElement {
    let c = cx.theme().palette;
    let color = match state {
        "error" => c.alias_state_error_primary,
        "ok" => c.alias_state_success_primary,
        _ => c.alias_label_tertiary,
    };
    let mut card = div().flex().flex_col().py(px(2.0)).child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .h(px(24.0))
            .rounded(px(6.0))
            .text_size(px(13.0))
            .child(div().flex_none().child(title.to_owned()))
            .child(
                div()
                    .flex_none()
                    .size(px(2.0))
                    .mx(px(8.0))
                    .rounded(px(1.0))
                    .bg(c.alias_label_caption),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(color)
                    .child(summary.to_owned()),
            ),
    );
    if let Some(body) = body {
        card = card.child(
            div()
                .mt(px(4.0))
                .pl(px(24.0))
                .text_size(px(12.0))
                .text_color(c.alias_label_secondary)
                .child(body.to_owned()),
        );
    }
    card.into_any_element()
}

/// Render a projected automatic compaction row. Landed checkpoints are the only
/// rows that can open a summary; progress rows deliberately have no action.
pub fn render_compaction_row(
    row: &Row,
    binding: Option<&CompactionRowBinding>,
    cx: &App,
) -> gpui::AnyElement {
    let Row::Compaction {
        seq,
        summary_event_seq,
        shadowed_item_count,
        shadowed_token_count,
        progress,
        manual,
        fallback_summary,
    } = row
    else {
        unreachable!("render_compaction_row requires Row::Compaction")
    };
    let locale = render_locale(cx);
    let node = CompactionSummaryNode {
        seq: *seq,
        time: 0,
        summary_event_seq: *summary_event_seq,
        shadowed_item_count: *shadowed_item_count,
        shadowed_token_count: *shadowed_token_count,
    };
    if let Some(progress) = progress.as_ref() {
        let title = locale_t(locale, "message.compaction.commandTitle");
        let (summary, state, body) = match progress {
            CompactionProgress::Running => (
                locale_t(locale, "message.compaction.running"),
                "running",
                None,
            ),
            CompactionProgress::Interrupted => {
                (locale_t(locale, "message.taskStopped"), "error", None)
            }
            CompactionProgress::Ended { error } => {
                let summary = error
                    .clone()
                    .unwrap_or_else(|| locale_t(locale, "command.done"));
                let body = error.as_deref().filter(|error| error.contains('\n'));
                let state = if error.is_some() { "error" } else { "ok" };
                (summary, state, body)
            }
        };
        return render_command_status_row(&title, &summary, state, body, cx);
    }
    let (progress_title, progress_fallback) = compaction_progress_copy(progress.as_ref(), locale);
    let title = if *manual {
        Some(locale_t(locale, "message.compaction.commandTitle"))
    } else {
        progress_title
    };
    let fallback = progress_fallback.or_else(|| fallback_summary.clone());
    let identity = format!("{}:{:?}", node.seq, node.summary_event_seq);
    let default_interaction = CompactionInteractionState::new(identity);
    let interaction = binding.map_or(&default_interaction, |binding| &binding.interaction);
    let noop: RowCallback = std::rc::Rc::new(|_, _| {});
    let open = binding.map_or(&noop, |binding| &binding.open);
    render_compaction_item(
        &node,
        title.as_deref(),
        fallback.as_deref(),
        binding.is_some_and(|binding| binding.available),
        interaction,
        open.clone(),
        locale,
        cx,
    )
}

/// Render one row with an optional shell compaction opener. [`render_row`]
/// remains the static adapter for previewless surfaces.
pub fn render_row_with_compaction(
    row: &Row,
    binding: Option<&CompactionRowBinding>,
    cx: &App,
) -> gpui::AnyElement {
    if let Row::Compaction { .. } = row {
        return render_compaction_row(row, binding, cx);
    }
    render_row(row, cx)
}

/// Render one row with the chat column geometry (16px gaps, 12px bubble padding).
pub fn render_row(row: &Row, cx: &App) -> gpui::AnyElement {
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
        Row::Command {
            title,
            summary,
            state,
            body,
            ..
        } => render_command_status_row(title, summary, state, body.as_deref(), cx),
        Row::Compaction { .. } => render_compaction_row(row, None, cx),
        Row::Notice { text, .. } => div()
            .text_size(px(13.))
            .text_color(c.alias_label_secondary)
            .child(text.clone())
            .into_any_element(),
        Row::RunningStatus {
            start_time_ms,
            now_ms,
            holding,
        } => render_running_status(*start_time_ms, *now_ms, *holding, Locale::detect(), cx),
        Row::TurnStatus {
            label, duration, ..
        } => {
            let mut content = div()
                .flex()
                .flex_row()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(label.clone());
            for part in duration {
                let fragment = div().child(part.text.clone());
                content = content.child(if part.numeric {
                    fragment
                        .font_family("ui-monospace, SFMono-Regular, Menlo, Consolas, monospace")
                        .into_any_element()
                } else {
                    fragment.into_any_element()
                });
            }
            div()
                .h(px(33.))
                .pb(px(8.))
                .border_b(px(0.5))
                .border_color(c.alias_border_l2)
                .text_size(px(13.))
                .line_height(px(24.))
                .text_color(c.alias_label_tertiary)
                .child(content)
                .into_any_element()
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
            surface_op: None,
        }
    }

    #[test]
    fn automatic_compaction_projects_checkpoint_counts_and_progress() {
        let mut checkpoint = ev(
            4,
            "user/message",
            json!({"source":{"kind":"compact-checkpoint","compactionId":"c1"}}),
        );
        checkpoint.surface_op = Some(json!({"op":"replace","startSeq":1,"endSeq":2}));
        let assembled = ConversationAssembler::load([
            ev(1, "compaction/start", json!({"compactionId":"c1","turn":1})),
            ev(
                2,
                "compaction/summary",
                json!({"compactionId":"c1","shadowedSeqs":[1,2],"shadowedTokenCount":42}),
            ),
            checkpoint,
        ]);
        let projected = rows(&assembled.snapshot(), "en");
        assert!(matches!(
            projected.as_slice(),
            [Row::Compaction {
                seq: 4,
                summary_event_seq: Some(2),
                shadowed_item_count: Some(2),
                shadowed_token_count: Some(42),
                progress: None,
                manual: false,
                ..
            }]
        ));

        let running = ConversationAssembler::load([ev(
            1,
            "compaction/start",
            json!({"compactionId":"running","turn":1}),
        )]);
        assert!(matches!(
            rows(&running.snapshot(), "en").as_slice(),
            [Row::Compaction {
                progress: Some(CompactionProgress::Running),
                ..
            }]
        ));
    }

    #[test]
    fn manual_compaction_projects_command_then_checkpoint_marker() {
        let running = ConversationAssembler::load([ev(
            1,
            "command/run",
            json!({"commandId":"cmd","name":"compact"}),
        )]);
        assert!(matches!(
            rows(&running.snapshot(), "en").as_slice(),
            [Row::Command { state, .. }] if state.as_str() == "running"
        ));

        let mut checkpoint = ev(
            4,
            "user/message",
            json!({"source":{"kind":"compact-checkpoint","compactionId":"c1","sourceCommandId":"cmd"}}),
        );
        checkpoint.surface_op = Some(json!({"op":"replace","startSeq":1,"endSeq":2}));
        let landed = ConversationAssembler::load([
            ev(
                1,
                "command/run",
                json!({"commandId":"cmd","name":"compact"}),
            ),
            ev(
                2,
                "compaction/summary",
                json!({"sourceCommandId":"cmd","compactionId":"c1","shadowedSeqs":[1],"shadowedTokenCount":9}),
            ),
            checkpoint,
            ev(
                5,
                "command/done",
                json!({"commandId":"cmd","kind":"success","text":"compressed","sourceEventSeq":4}),
            ),
        ]);
        assert!(matches!(
            rows(&landed.snapshot(), "en").as_slice(),
            [Row::Compaction {
                seq: 4,
                summary_event_seq: Some(2),
                shadowed_item_count: Some(1),
                shadowed_token_count: Some(9),
                manual: true,
                fallback_summary: Some(fallback),
                ..
            }] if fallback.as_str() == "compressed"
        ));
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
