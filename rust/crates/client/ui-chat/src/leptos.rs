//! Browser transcript render components.
//!
//! The Rust port cannot add the upstream Leptos crate without changing the
//! shared dependency graph, so the browser lane owns a small typed view tree
//! with the same component boundaries and SSR output contract. The WASM host
//! adapter lowers these nodes into Leptos views; row structure, keys, ARIA
//! attributes, metadata exposure, and recursive tool/attachment composition are
//! fixed here rather than in each host.

use std::collections::BTreeMap;

use serde_json::Value;

use dsh_client_ui_core::chat::format::format_run_duration;
use dsh_client_ui_core::chat::locale::{t, t_with};
use dsh_client_ui_core::locale::Locale;

use crate::browser::{
    AttachmentRow, BrowserAssistantBlock, BrowserAssistantRow, BrowserSurfaceRow, BrowserToolCall,
    BrowserToolRow, BrowserTranscriptRow, BrowserTranscriptSnapshot, BrowserTurnRow,
};

/// Renderer-independent browser view node lowered by the WASM host.
#[derive(Clone, Debug, PartialEq)]
pub enum BrowserViewNode {
    Element {
        tag: &'static str,
        key: Option<String>,
        attrs: BTreeMap<String, String>,
        children: Vec<BrowserViewNode>,
    },
    Text(String),
    Empty,
}

impl BrowserViewNode {
    pub fn element(tag: &'static str) -> Self {
        Self::Element {
            tag,
            key: None,
            attrs: BTreeMap::new(),
            children: Vec::new(),
        }
    }

    pub fn key(mut self, key_value: impl Into<String>) -> Self {
        if let Self::Element { key, .. } = &mut self {
            *key = Some(key_value.into());
        }
        self
    }

    pub fn attr(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        if let Self::Element { attrs, .. } = &mut self {
            attrs.insert(name.into(), value.into());
        }
        self
    }

    pub fn child(mut self, child: BrowserViewNode) -> Self {
        if let Self::Element { children, .. } = &mut self {
            children.push(child);
        }
        self
    }

    pub fn children(mut self, additions: impl IntoIterator<Item = BrowserViewNode>) -> Self {
        if let Self::Element { children, .. } = &mut self {
            children.extend(additions);
        }
        self
    }

    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(text.into())
    }

    /// Serialize as standards-compliant HTML. Text and attribute values are
    /// escaped; rendering a view tree never treats transcript text as markup.
    pub fn to_html(&self) -> String {
        match self {
            Self::Empty => String::new(),
            Self::Text(text) => escape_html(text),
            Self::Element {
                tag,
                key,
                attrs,
                children,
            } => {
                let mut html = String::new();
                html.push('<');
                html.push_str(tag);
                if let Some(key) = key {
                    html.push_str(" data-key=\"");
                    html.push_str(&escape_attr(key));
                    html.push('"');
                }
                for (name, value) in attrs {
                    html.push(' ');
                    html.push_str(name);
                    html.push_str("=\"");
                    html.push_str(&escape_attr(value));
                    html.push('"');
                }
                html.push('>');
                for child in children {
                    html.push_str(&child.to_html());
                }
                html.push_str("</");
                html.push_str(tag);
                html.push('>');
                html
            }
        }
    }
}

fn escape_html(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn escape_attr(text: &str) -> String {
    escape_html(text)
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn json_text(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| "<invalid json>".into())
}

fn text_blocks(blocks: &[BrowserAssistantBlock], kind: &'static str) -> Vec<BrowserViewNode> {
    blocks
        .iter()
        .filter_map(|block| {
            let (class, text) = match block {
                BrowserAssistantBlock::Text { text } => ("text", text.clone()),
                BrowserAssistantBlock::Reasoning { text } => ("reasoning", text.clone()),
                BrowserAssistantBlock::Image { .. } | BrowserAssistantBlock::ToolCall { .. } => {
                    return None;
                }
                BrowserAssistantBlock::Other { block } => ("other", json_text(block)),
            };
            Some(
                BrowserViewNode::element("div")
                    .attr("class", format!("dsh-chat-{kind}-{class}"))
                    .child(BrowserViewNode::text(text)),
            )
        })
        .collect()
}

fn content_text(content: &[Value]) -> Vec<BrowserViewNode> {
    content
        .iter()
        .map(|block| {
            let kind = block
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("unknown");
            let text = block
                .get("text")
                .and_then(Value::as_str)
                .map(str::to_owned)
                .unwrap_or_else(|| json_text(block));
            BrowserViewNode::element("div")
                .attr("class", format!("dsh-chat-content-{kind}"))
                .child(BrowserViewNode::text(text))
        })
        .collect()
}

/// Render one attachment row before any advanced resource preview card exists.
pub fn attachment_component(attachment: &AttachmentRow) -> BrowserViewNode {
    let label = attachment
        .name
        .clone()
        .or_else(|| attachment.path.clone())
        .or_else(|| attachment.url.clone())
        .unwrap_or_else(|| attachment.kind.clone());
    let mut details = Vec::new();
    if let Some(mime) = &attachment.mime_type {
        details.push(mime.clone());
    }
    if let Some(size) = attachment.size {
        details.push(format!("{size} bytes"));
    }
    if !details.is_empty() {
        details.insert(0, String::new());
    }
    BrowserViewNode::element("div")
        .attr(
            "class",
            format!(
                "dsh-chat-attachment dsh-chat-attachment-{}",
                attachment.kind
            ),
        )
        .attr("data-attachment-kind", attachment.kind.clone())
        .child(
            BrowserViewNode::element("span")
                .attr("class", "dsh-chat-attachment-label")
                .child(BrowserViewNode::text(label)),
        )
        .child(
            BrowserViewNode::element("span")
                .attr("class", "dsh-chat-attachment-meta")
                .child(BrowserViewNode::text(
                    details.join(" · ").trim_start_matches(" · ").to_owned(),
                )),
        )
        .child(
            BrowserViewNode::element("details")
                .attr("class", "dsh-chat-attachment-raw")
                .child(
                    BrowserViewNode::element("summary")
                        .child(BrowserViewNode::text("Attachment data")),
                )
                .child(
                    BrowserViewNode::element("pre")
                        .child(BrowserViewNode::text(json_text(&attachment.raw))),
                ),
        )
}

fn attachment_list(attachments: &[AttachmentRow]) -> BrowserViewNode {
    if attachments.is_empty() {
        return BrowserViewNode::Empty;
    }
    BrowserViewNode::element("div")
        .attr("class", "dsh-chat-attachments")
        .children(attachments.iter().map(attachment_component))
}

/// Render the full assistant row, including reasoning, usage, provider/request
/// metadata, timing, interruption state, and raw provider extensions.
pub fn assistant_component(row: &BrowserAssistantRow) -> BrowserViewNode {
    let mut body = Vec::new();
    body.push(
        BrowserViewNode::element("div")
            .attr("class", "dsh-chat-assistant-blocks")
            .children(text_blocks(&row.blocks, "assistant")),
    );
    let tool_refs: Vec<_> = row
        .blocks
        .iter()
        .filter_map(|block| match block {
            BrowserAssistantBlock::ToolCall {
                call_id,
                name,
                args_raw,
            } => Some((call_id, name, args_raw)),
            _ => None,
        })
        .collect();
    if !tool_refs.is_empty() {
        body.push(
            BrowserViewNode::element("div")
                .attr("class", "dsh-chat-assistant-tool-references")
                .children(tool_refs.into_iter().map(|(call_id, name, args_raw)| {
                    BrowserViewNode::element("div")
                        .attr("class", "dsh-chat-tool-reference")
                        .attr("data-call-id", call_id.clone())
                        .child(BrowserViewNode::text(format!("{name}: {args_raw}")))
                })),
        );
    }
    body.push(attachment_list(&crate::browser::attachment_rows(
        &row.blocks
            .iter()
            .filter_map(|block| match block {
                BrowserAssistantBlock::Image { attachment } => Some(serde_json::json!({
                    "type": "image",
                    "attachment": attachment,
                })),
                _ => None,
            })
            .collect::<Vec<_>>(),
    )));
    let mut metadata = serde_json::Map::new();
    metadata.insert("status".into(), Value::String(row.status.clone()));
    metadata.insert("turn".into(), row.turn.into());
    metadata.insert("step".into(), row.step.into());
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
    metadata.insert("interrupted".into(), row.interrupted.into());
    body.push(
        BrowserViewNode::element("details")
            .attr("class", "dsh-chat-assistant-metadata")
            .child(
                BrowserViewNode::element("summary")
                    .child(BrowserViewNode::text("Assistant metadata")),
            )
            .child(
                BrowserViewNode::element("pre")
                    .child(BrowserViewNode::text(json_text(&Value::Object(metadata)))),
            ),
    );
    BrowserViewNode::element("article")
        .key(row.key.clone())
        .attr(
            "class",
            format!(
                "dsh-chat-row dsh-chat-assistant dsh-chat-status-{}",
                row.status
            ),
        )
        .attr("data-turn", row.turn.to_string())
        .attr("data-step", row.step.to_string())
        .attr("data-status", row.status.clone())
        .attr(
            "aria-label",
            format!("Assistant turn {} step {}", row.turn, row.step),
        )
        .children(body)
}

fn phase_label(call: &BrowserToolCall) -> &'static str {
    match call.phase.as_str() {
        "preparing" => "Preparing",
        "start" => "Running",
        "result" if call.is_error => "Failed",
        "result" => "Completed",
        _ => "Tool",
    }
}

/// Render one recursive tool call. PTC child dispatches use the same component,
/// preserving the oracle tree rather than flattening process state.
pub fn tool_call_component(call: &BrowserToolCall) -> BrowserViewNode {
    let mut children = vec![
        BrowserViewNode::element("summary")
            .attr("class", "dsh-chat-tool-summary")
            .child(BrowserViewNode::text(format!(
                "{} · {}",
                phase_label(call),
                call.name
            ))),
        BrowserViewNode::element("div")
            .attr("class", "dsh-chat-tool-arguments")
            .child(
                BrowserViewNode::element("pre").child(BrowserViewNode::text(call.args_raw.clone())),
            ),
    ];
    if !call.result_content.is_empty() {
        children.push(
            BrowserViewNode::element("div")
                .attr("class", "dsh-chat-tool-result")
                .children(call.result_content.iter().map(|part| {
                    BrowserViewNode::element("div")
                        .attr(
                            "class",
                            format!(
                                "dsh-chat-tool-result-part-{}",
                                part.get("type")
                                    .and_then(Value::as_str)
                                    .unwrap_or("unknown")
                            ),
                        )
                        .child(BrowserViewNode::text(
                            part.get("text")
                                .and_then(Value::as_str)
                                .map(str::to_owned)
                                .unwrap_or_else(|| json_text(part)),
                        ))
                })),
        );
    }
    if let Some(error) = &call.error {
        children.push(
            BrowserViewNode::element("div")
                .attr("class", "dsh-chat-tool-error")
                .attr("role", "alert")
                .child(BrowserViewNode::text(format!(
                    "{}{}",
                    error.code,
                    error
                        .reason
                        .as_ref()
                        .map(|reason| format!(": {reason}"))
                        .unwrap_or_default()
                ))),
        );
    }
    if let Some(meta) = &call.meta {
        children.push(
            BrowserViewNode::element("details")
                .attr("class", "dsh-chat-tool-metadata")
                .child(
                    BrowserViewNode::element("summary")
                        .child(BrowserViewNode::text("Tool metadata")),
                )
                .child(
                    BrowserViewNode::element("pre").child(BrowserViewNode::text(json_text(meta))),
                ),
        );
    }
    if !call.sub_calls.is_empty() {
        children.push(
            BrowserViewNode::element("div")
                .attr("class", "dsh-chat-tool-subcalls")
                .children(call.sub_calls.iter().map(tool_call_component)),
        );
    }
    BrowserViewNode::element("details")
        .key(format!("tool-call:{}", call.call_id))
        .attr(
            "class",
            format!("dsh-chat-tool-call dsh-chat-tool-phase-{}", call.phase),
        )
        .attr("data-call-id", call.call_id.clone())
        .attr(
            "data-parent-call-id",
            call.parent_call_id.clone().unwrap_or_default(),
        )
        .children(children)
}

/// Render a tool row before advanced tool cards. Advanced cards can replace the
/// nested `tool_call_component` output through [`TranscriptRenderSlots`], never
/// the row identity or recursive fallback.
pub fn tool_component(row: &BrowserToolRow) -> BrowserViewNode {
    BrowserViewNode::element("article")
        .key(row.key.clone())
        .attr("class", "dsh-chat-row dsh-chat-tool")
        .attr("data-call-id", row.call.call_id.clone())
        .attr("aria-label", format!("Tool call {}", row.call.name))
        .child(tool_call_component(&row.call))
}

fn turn_end_reason_kind(row: &BrowserTurnRow) -> Option<&str> {
    row.end_reason
        .as_ref()
        .and_then(|reason| reason.get("kind"))
        .and_then(Value::as_str)
}

fn turn_duration_parts(
    row: &BrowserTurnRow,
    locale: Locale,
) -> Option<Vec<dsh_client_ui_core::chat::format::RunDurationPart>> {
    if row.status != "closed" {
        return None;
    }
    let reason = turn_end_reason_kind(row);
    if matches!(reason, Some("aborted" | "interrupted" | "error")) {
        return None;
    }
    let (Some(start), Some(end)) = (row.start_time, row.end_time) else {
        return None;
    };
    let elapsed = (end - start) as i64;
    Some(format_run_duration(elapsed.max(1000), locale))
}

fn turn_announcement(row: &BrowserTurnRow, locale: Locale) -> String {
    match turn_end_reason_kind(row) {
        Some("aborted" | "interrupted") => t(locale, "message.stopped"),
        Some("error") => t(locale, "message.turnProcess.failed"),
        _ => t(locale, "message.turnProcess.worked"),
    }
}

fn turn_label(row: &BrowserTurnRow, locale: Locale) -> String {
    match turn_end_reason_kind(row) {
        Some("aborted" | "interrupted") => t(locale, "message.stopped"),
        Some("error") => t(locale, "message.turnProcess.failed"),
        _ if turn_duration_parts(row, locale).is_some() => t(locale, "message.turnProcess.took"),
        _ => t(locale, "message.turnProcess.worked"),
    }
}

/// Render the turn-scoped process disclosure with the oracle's completed-turn
/// elapsed-time contract. Numeric duration fragments carry the code/tabular
/// digit class and inline fallback style so SSR is correct before host CSS is
/// installed. Counts and sequence anchors remain available as data attributes
/// for navigation, fork, copy, and collapse adapters.
pub fn turn_component(row: &BrowserTurnRow) -> BrowserViewNode {
    turn_component_locale(row, Locale::En)
}

pub fn turn_component_locale(row: &BrowserTurnRow, locale: Locale) -> BrowserViewNode {
    if row.status != "closed" {
        return BrowserViewNode::Empty;
    }
    let mut metadata = serde_json::Map::new();
    metadata.insert("turn".into(), row.turn.into());
    metadata.insert("status".into(), Value::String(row.status.clone()));
    metadata.insert("controlAnchorSeq".into(), row.control_anchor_seq.into());
    metadata.insert("processStartSeq".into(), row.process_start_seq.into());
    metadata.insert(
        "answerAnchorSeq".into(),
        row.answer_anchor_seq.map_or(Value::Null, Into::into),
    );
    metadata.insert(
        "answerStep".into(),
        row.answer_step.map_or(Value::Null, Into::into),
    );
    metadata.insert("inlineReasoning".into(), row.inline_reasoning.into());
    metadata.insert("messageCount".into(), row.message_count.into());
    metadata.insert("toolCallCount".into(), row.tool_call_count.into());
    metadata.insert("subagentCount".into(), row.subagent_count.into());
    if let Some(reason) = &row.end_reason {
        metadata.insert("endReason".into(), reason.clone());
    }

    let has_process_content = row.message_count + row.tool_call_count + row.subagent_count > 0;
    let open = row.status != "closed";
    let label = turn_label(row, locale);
    let mut label_children = vec![BrowserViewNode::text(label)];
    if let Some(parts) = turn_duration_parts(row, locale) {
        label_children.extend(parts.into_iter().map(|part| {
            let span = BrowserViewNode::element("span").child(BrowserViewNode::text(part.text));
            if part.numeric {
                span.attr("class", "dsh-chat-duration-number")
                    .attr(
                        "style",
                        "font-family: var(--ds-font-family-code, monospace); font-variant-numeric: tabular-nums;",
                    )
            } else {
                span
            }
        }));
    }

    let mut button = BrowserViewNode::element("button")
        .attr("type", "button")
        .attr("class", "dsh-chat-turn-button")
        .attr("data-turn-process", row.turn.to_string())
        .attr("data-turn-process-messages", row.message_count.to_string())
        .attr(
            "data-turn-process-tool-calls",
            row.tool_call_count.to_string(),
        )
        .attr(
            "data-turn-process-subagents",
            row.subagent_count.to_string(),
        )
        .child(
            BrowserViewNode::element("span")
                .attr("class", "dsh-chat-turn-label")
                .children(label_children),
        );
    if open {
        button = button.attr("data-open", "");
    }
    if has_process_content {
        button = button.attr("aria-expanded", open.to_string());
    } else {
        button = button.attr("disabled", "disabled");
    }

    BrowserViewNode::element("article")
        .key(row.key.clone())
        .attr(
            "class",
            format!("dsh-chat-row dsh-chat-turn dsh-chat-turn-{}", row.status),
        )
        .attr("data-turn", row.turn.to_string())
        .attr("data-status", row.status.clone())
        .attr(
            "data-control-anchor-seq",
            row.control_anchor_seq.to_string(),
        )
        .attr("data-process-start-seq", row.process_start_seq.to_string())
        .attr(
            "data-answer-anchor-seq",
            row.answer_anchor_seq
                .map(|seq| seq.to_string())
                .unwrap_or_default(),
        )
        .attr("aria-label", format!("Turn {} process", row.turn))
        .child(
            BrowserViewNode::element("span")
                .attr("class", "dsh-visually-hidden")
                .attr("role", "status")
                .attr("aria-live", "polite")
                .attr("aria-atomic", "true")
                .child(BrowserViewNode::text(turn_announcement(row, locale))),
        )
        .child(button)
        .child(
            BrowserViewNode::element("details")
                .attr("class", "dsh-chat-turn-process-details")
                .child(
                    BrowserViewNode::element("summary")
                        .attr("class", "dsh-chat-turn-summary")
                        .child(BrowserViewNode::text("Process data")),
                )
                .child(
                    BrowserViewNode::element("pre")
                        .attr("class", "dsh-chat-turn-metadata")
                        .child(BrowserViewNode::text(json_text(&Value::Object(metadata)))),
                ),
        )
}

fn surface_title(row: &BrowserSurfaceRow) -> &'static str {
    match row.kind.as_str() {
        "user" => "User",
        "steering" => "Steering",
        "context" => "Context",
        "model-retry" => "Retry",
        "turn-error" => "Turn error",
        "turn-max-tokens" => "Maximum tokens",
        "command" => "Command",
        "compaction" => "Compaction",
        _ => "Conversation event",
    }
}

/// Render user/turn/context/command/compaction/retry/error/unknown rows.
pub fn surface_component(row: &BrowserSurfaceRow) -> BrowserViewNode {
    let mut children = vec![
        BrowserViewNode::element("header")
            .attr("class", "dsh-chat-surface-heading")
            .child(BrowserViewNode::text(surface_title(row))),
        BrowserViewNode::element("div")
            .attr("class", "dsh-chat-surface-content")
            .children(content_text(&row.content)),
        attachment_list(&row.attachments),
    ];
    if let Some(data) = &row.data {
        children.push(
            BrowserViewNode::element("details")
                .attr("class", "dsh-chat-surface-data")
                .child(
                    BrowserViewNode::element("summary").child(BrowserViewNode::text("Event data")),
                )
                .child(
                    BrowserViewNode::element("pre").child(BrowserViewNode::text(json_text(data))),
                ),
        );
    }
    BrowserViewNode::element("article")
        .key(row.key.clone())
        .attr(
            "class",
            format!(
                "dsh-chat-row dsh-chat-surface dsh-chat-surface-{}",
                row.kind
            ),
        )
        .attr("data-event-kind", row.kind.clone())
        .attr(
            "aria-label",
            format!("{} at sequence {}", surface_title(row), row.seq),
        )
        .children(children)
}

/// Optional advanced card contribution seam. A returned node replaces only the
/// inner advanced-card region; ordinary transcript rows remain available.
pub type BrowserCardRenderer<'a> = dyn Fn(&BrowserTranscriptRow) -> Option<BrowserViewNode> + 'a;

#[derive(Default)]
pub struct TranscriptRenderSlots<'a> {
    pub advanced_row_card: Option<&'a BrowserCardRenderer<'a>>,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn running_duration_label(start_time_ms: Option<i64>, now_ms: i64, locale: Locale) -> String {
    let Some(start) = start_time_ms else {
        return t(locale, "chat.deepDiving");
    };
    let duration = format_run_duration((now_ms - start).max(1000), locale)
        .into_iter()
        .map(|part| part.text)
        .collect::<String>();
    t_with(locale, "chat.deepDivingFor", &[("duration", duration)])
}

/// Render the running/holding tail slot. While holding, the element preserves
/// layout but hides and silences its contents; when the closing Turn projection
/// arrives in the same snapshot, `holding` becomes false and this slot is no
/// longer emitted, so the action/process row replaces it without a gap.
pub fn running_status_component(
    start_time_ms: Option<i64>,
    holding: bool,
    locale: Locale,
    now_ms: i64,
) -> BrowserViewNode {
    let label = running_duration_label(start_time_ms, now_ms, locale);
    let mut node = BrowserViewNode::element("div")
        .attr("class", "dsh-chat-running")
        .attr("data-chat-running", "")
        .attr(
            "data-start-time-ms",
            start_time_ms
                .map(|time| time.to_string())
                .unwrap_or_default(),
        );
    if holding {
        node = node.attr("data-holding", "").attr("aria-hidden", "true");
        return node;
    }
    node.child(
        BrowserViewNode::element("span")
            .attr("class", "dsh-visually-hidden")
            .attr("role", "status")
            .attr("aria-live", "polite")
            .attr("aria-atomic", "true")
            .child(BrowserViewNode::text(t(locale, "chat.deepDiving"))),
    )
    .child(
        BrowserViewNode::element("span")
            .attr("class", "dsh-chat-running-divider")
            .attr("aria-hidden", "true"),
    )
    .child(
        BrowserViewNode::element("span")
            .attr("class", "dsh-chat-running-content")
            .child(
                BrowserViewNode::element("img")
                    .attr("class", "dsh-chat-running-whale")
                    .attr("src", "assets/ui-chat/running-whale@2x.png")
                    .attr("alt", "")
                    .attr("aria-hidden", "true"),
            )
            .child(
                BrowserViewNode::element("span")
                    .attr("class", "dsh-chat-running-text")
                    .child(BrowserViewNode::text(label)),
            ),
    )
}

/// Render every transcript row in stable sequence order, then the running tail
/// slot while it is still owned by the Session runtime.
pub fn transcript_component(
    snapshot: &BrowserTranscriptSnapshot,
    slots: &TranscriptRenderSlots<'_>,
) -> BrowserViewNode {
    transcript_component_locale_at(snapshot, slots, Locale::En, now_ms())
}

pub fn transcript_component_locale(
    snapshot: &BrowserTranscriptSnapshot,
    slots: &TranscriptRenderSlots<'_>,
    locale: Locale,
) -> BrowserViewNode {
    transcript_component_locale_at(snapshot, slots, locale, now_ms())
}

pub fn transcript_component_locale_at(
    snapshot: &BrowserTranscriptSnapshot,
    slots: &TranscriptRenderSlots<'_>,
    locale: Locale,
    clock_ms: i64,
) -> BrowserViewNode {
    let mut children: Vec<BrowserViewNode> = snapshot
        .rows
        .iter()
        .map(|row| {
            if let Some(renderer) = slots.advanced_row_card
                && let Some(card) = renderer(row)
            {
                return card;
            }
            match row {
                BrowserTranscriptRow::Assistant(row) => assistant_component(row),
                BrowserTranscriptRow::Tool(row) => tool_component(row),
                BrowserTranscriptRow::Turn(row) => turn_component_locale(row, locale),
                BrowserTranscriptRow::Surface(row) => surface_component(row),
            }
        })
        .collect();
    let latest_open_turn = snapshot
        .rows
        .iter()
        .filter_map(|row| match row {
            BrowserTranscriptRow::Turn(row) if row.status == "open" => Some(row),
            _ => None,
        })
        .max_by_key(|row| row.turn);
    let holding = !snapshot.running && latest_open_turn.is_some();
    if snapshot.running || holding {
        children.push(running_status_component(
            latest_open_turn.and_then(|row| row.start_time.map(|time| time as i64)),
            holding,
            locale,
            clock_ms,
        ));
    }
    BrowserViewNode::element("section")
        .attr("class", "dsh-chat-transcript")
        .attr("data-running", snapshot.running.to_string())
        .attr("data-revision", snapshot.revision.to_string())
        .attr("role", "log")
        .attr("aria-live", if snapshot.running { "polite" } else { "off" })
        .children(children)
}

/// Render SSR/static HTML for smoke tests and non-hydrated browser loading.
pub fn transcript_html(snapshot: &BrowserTranscriptSnapshot) -> String {
    transcript_component(snapshot, &TranscriptRenderSlots::default()).to_html()
}

pub fn transcript_html_locale(snapshot: &BrowserTranscriptSnapshot, locale: Locale) -> String {
    transcript_component_locale(snapshot, &TranscriptRenderSlots::default(), locale).to_html()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::browser::{BrowserEvent, BrowserTranscriptAssembler};
    use serde_json::json;

    #[test]
    fn transcript_html_escapes_content_and_exposes_rows() {
        let mut assembler = BrowserTranscriptAssembler::new();
        let mut user = BrowserEvent::durable(
            "user/message",
            1.0,
            10.0,
            json!({"id":"u","content":[{"type":"text","text":"<script>"}],"source":{}}),
        );
        user.surface_op = Some(Value::String("append".into()));
        assembler.apply(user);
        let html = transcript_html(&assembler.snapshot());
        assert!(html.contains("&lt;script&gt;"));
        assert!(html.contains("role=\"log\""));
        assert!(html.contains("dsh-chat-surface-user"));
    }

    fn completed_turn_row(elapsed_ms: i64, reason_kind: &str) -> crate::browser::BrowserTurnRow {
        crate::browser::BrowserTurnRow {
            key: "turn-process:1".into(),
            anchor_seq: 0.9,
            turn: 1,
            status: "closed".into(),
            start_seq: Some(1.0),
            start_time: Some(1_000.0),
            end_seq: Some(2.0),
            end_time: Some(1_000.0 + elapsed_ms as f64),
            end_reason: Some(json!({"kind": reason_kind})),
            control_anchor_seq: 1.0,
            process_start_seq: 1.0,
            answer_anchor_seq: Some(2.0),
            answer_step: Some(1),
            inline_reasoning: false,
            message_count: 0,
            tool_call_count: 1,
            subagent_count: 0,
        }
    }

    #[test]
    fn completed_turn_uses_whole_second_tabular_duration_without_leading_zeroes() {
        let html = turn_component(&completed_turn_row(48_999, "completed")).to_html();
        assert!(html.contains("Completed in "));
        assert!(html.contains(">48</span><span>s</span>"));
        assert!(html.contains("font-variant-numeric: tabular-nums"));
        assert!(!html.contains(">04</span>"));

        let html = turn_component(&completed_turn_row(65_000, "completed")).to_html();
        assert!(html.contains(">1</span><span>m </span>"));
        assert!(html.contains(">5</span><span>s</span>"));
        assert!(!html.contains(">05</span>"));
    }

    #[test]
    fn stopped_failed_and_startless_turns_use_oracle_status_variants() {
        assert!(
            turn_component(&completed_turn_row(48_000, "aborted"))
                .to_html()
                .contains("Stopped")
        );
        assert!(
            turn_component(&completed_turn_row(48_000, "interrupted"))
                .to_html()
                .contains("Stopped")
        );
        assert!(
            turn_component(&completed_turn_row(48_000, "error"))
                .to_html()
                .contains("Failed")
        );
        let mut startless = completed_turn_row(48_000, "completed");
        startless.start_time = None;
        let html = turn_component(&startless).to_html();
        assert!(html.contains("Completed"));
        assert!(!html.contains("Completed in "));
    }

    #[test]
    fn running_slot_holds_open_turn_then_disappears_when_closed_row_arrives() {
        let mut open = completed_turn_row(48_000, "completed");
        open.status = "open".into();
        open.end_seq = None;
        open.end_time = None;
        open.end_reason = None;
        let snapshot = crate::browser::BrowserTranscriptSnapshot {
            rows: vec![BrowserTranscriptRow::Turn(open.clone())],
            running: false,
            revision: 1,
            diagnostics: Vec::new(),
        };
        let html = transcript_component_locale_at(
            &snapshot,
            &TranscriptRenderSlots::default(),
            Locale::En,
            49_000,
        )
        .to_html();
        assert!(html.contains("data-chat-running"));
        assert!(html.contains("data-holding"));
        assert!(!html.contains("Deep diving for"));

        let mut closed = open;
        closed.status = "closed".into();
        closed.end_seq = Some(2.0);
        closed.end_time = Some(49_000.0);
        closed.end_reason = Some(json!({"kind":"completed"}));
        let snapshot = crate::browser::BrowserTranscriptSnapshot {
            rows: vec![BrowserTranscriptRow::Turn(closed)],
            running: false,
            revision: 2,
            diagnostics: Vec::new(),
        };
        let html = transcript_component_locale_at(
            &snapshot,
            &TranscriptRenderSlots::default(),
            Locale::En,
            50_000,
        )
        .to_html();
        assert!(!html.contains("data-chat-running"));
        assert!(html.contains("Completed in "));
    }

    #[test]
    fn advanced_slot_replaces_row_body_but_keeps_extension_output() {
        let mut assembler = BrowserTranscriptAssembler::new();
        let mut user = BrowserEvent::durable(
            "user/message",
            1.0,
            10.0,
            json!({"id":"u","content":[{"type":"text","text":"hello"}],"source":{}}),
        );
        user.surface_op = Some(Value::String("append".into()));
        assembler.apply(user);
        let custom = |_row: &BrowserTranscriptRow| {
            Some(BrowserViewNode::element("article").child(BrowserViewNode::text("advanced")))
        };
        let slots = TranscriptRenderSlots {
            advanced_row_card: Some(&custom),
        };
        let html = transcript_component(&assembler.snapshot(), &slots).to_html();
        assert!(html.contains("advanced"));
        assert!(!html.contains("dsh-chat-surface-user"));
    }
}
