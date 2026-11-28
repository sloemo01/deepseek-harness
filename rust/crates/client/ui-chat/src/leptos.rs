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

use crate::browser::{
    AttachmentRow, BrowserAssistantBlock, BrowserAssistantRow, BrowserRunningStatusRow,
    BrowserSurfaceRow, BrowserToolCall, BrowserToolRow, BrowserTranscriptRow,
    BrowserTranscriptSnapshot, BrowserTurnProcessRow, browser_running_status_label,
    browser_turn_process_text,
};
use crate::units::u115a::locale::t;
use dsh_ui_prelude::Locale;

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

/// Closed-Turn process control. Interactive collapse is owned by the live host;
/// static browser output keeps the exact status/duration row and count metadata.
pub fn turn_process_component(row: &BrowserTurnProcessRow, locale: Locale) -> BrowserViewNode {
    let Some(status) = browser_turn_process_text(row, locale) else {
        return BrowserViewNode::Empty;
    };
    let mut label = BrowserViewNode::element("span")
        .attr("class", "dsh-chat-turn-process-label")
        .child(BrowserViewNode::text(status.prefix));
    label = label.children(status.duration_parts.iter().map(|part| {
        let node = BrowserViewNode::element("span").child(BrowserViewNode::text(part.text.clone()));
        if part.numeric {
            node.attr("class", "dsh-chat-turn-process-duration-number")
        } else {
            node
        }
    }));
    BrowserViewNode::element("article")
        .key(row.key.clone())
        .attr("class", "dsh-chat-row dsh-chat-turn-process")
        .child(
            BrowserViewNode::element("span")
                .attr("class", "dsh-visually-hidden")
                .attr("role", "status")
                .attr("aria-live", "polite")
                .attr("aria-atomic", "true")
                .child(BrowserViewNode::text(if status.duration_parts.is_empty() {
                    status.text.clone()
                } else {
                    t(locale, "message.turnProcess.worked")
                })),
        )
        .child(
            BrowserViewNode::element("button")
                .attr("type", "button")
                .attr("disabled", "true")
                .attr("class", "dsh-chat-turn-process-button")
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
                .child(label),
        )
}

/// Running clock slot. `now_ms` is supplied by the host so a disconnected host
/// can freeze the value without hiding the row's reserved position.
pub fn running_status_component(
    row: &BrowserRunningStatusRow,
    now_ms: i64,
    locale: Locale,
) -> BrowserViewNode {
    let mut outer = BrowserViewNode::element("div")
        .key(row.key.clone())
        .attr("class", "dsh-chat-running")
        .attr("data-chat-running", "");
    if row.holding {
        outer = outer.attr("data-holding", "").attr("aria-hidden", "true");
        return outer;
    }
    let label = browser_running_status_label(row, now_ms, locale);
    outer
        .child(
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

/// Optional advanced card contribution seam. A returned node replaces only the
/// inner advanced-card region; ordinary transcript rows remain available.
pub type BrowserCardRenderer<'a> = dyn Fn(&BrowserTranscriptRow) -> Option<BrowserViewNode> + 'a;

#[derive(Default)]
pub struct TranscriptRenderSlots<'a> {
    pub advanced_row_card: Option<&'a BrowserCardRenderer<'a>>,
}

/// Render every transcript row in stable sequence order at a host-owned clock instant.
pub fn transcript_component_at(
    snapshot: &BrowserTranscriptSnapshot,
    slots: &TranscriptRenderSlots<'_>,
    now_ms: i64,
    locale: Locale,
) -> BrowserViewNode {
    BrowserViewNode::element("section")
        .attr("class", "dsh-chat-transcript")
        .attr("data-running", snapshot.running.to_string())
        .attr("data-revision", snapshot.revision.to_string())
        .attr("role", "log")
        .attr("aria-live", if snapshot.running { "polite" } else { "off" })
        .children(snapshot.rows.iter().map(|row| {
            if let Some(renderer) = slots.advanced_row_card
                && let Some(card) = renderer(row)
            {
                return card;
            }
            match row {
                BrowserTranscriptRow::Assistant(row) => assistant_component(row),
                BrowserTranscriptRow::Tool(row) => tool_component(row),
                BrowserTranscriptRow::Surface(row) => surface_component(row),
                BrowserTranscriptRow::TurnProcess(row) => turn_process_component(row, locale),
                BrowserTranscriptRow::RunningStatus(row) => {
                    running_status_component(row, now_ms, locale)
                }
            }
        }))
}

/// Render every transcript row in stable sequence order.
pub fn transcript_component(
    snapshot: &BrowserTranscriptSnapshot,
    slots: &TranscriptRenderSlots<'_>,
) -> BrowserViewNode {
    transcript_component_at(
        snapshot,
        slots,
        dsh_prelude::chrono::Utc::now().timestamp_millis(),
        Locale::detect(),
    )
}

/// Render SSR/static HTML for smoke tests and non-hydrated browser loading.
pub fn transcript_html(snapshot: &BrowserTranscriptSnapshot) -> String {
    transcript_component(snapshot, &TranscriptRenderSlots::default()).to_html()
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

    #[test]
    fn transcript_renders_completed_duration_and_frozen_running_clock() {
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
        user.surface_op = Some(Value::String("append".into()));
        assembler.apply(user);
        let running_html = transcript_component_at(
            &assembler.snapshot_with_running(true),
            &TranscriptRenderSlots::default(),
            3_000,
            Locale::En,
        )
        .to_html();
        assert!(running_html.contains("Deep diving for 2s ···"));
        assert!(running_html.contains("data-chat-running"));

        assembler.apply(BrowserEvent::durable(
            "turn/end",
            3.0,
            49_000.0,
            json!({"turn":1,"reason":{"kind":"completed"}}),
        ));
        let closed_html = transcript_component_at(
            &assembler.snapshot(),
            &TranscriptRenderSlots::default(),
            50_000,
            Locale::En,
        )
        .to_html();
        assert!(closed_html.contains("Completed in "));
        assert!(closed_html.contains("dsh-chat-turn-process-duration-number\">48</span>"));
        assert!(closed_html.contains("dsh-chat-turn-process"));
        assert!(!closed_html.contains("data-chat-running"));
    }
}
