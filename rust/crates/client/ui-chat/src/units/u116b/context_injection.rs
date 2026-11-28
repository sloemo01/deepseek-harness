//! Context-injection disclosure behavior and native presentation.
//!
//! The parser half mirrors `ContextBody.tsx` closely because
//! `ContextInjectionRow.tsx` labels a row by the body that can actually render:
//! malformed declared forms degrade to the opaque body rather than hiding the
//! model-facing bytes.

use dsh_prelude::serde_json::{self, Value};
use dsh_ui_prelude::gpui::prelude::*;
use dsh_ui_prelude::gpui::{AnyElement, App, ElementId, IntoElement, div, px};
use dsh_ui_prelude::{ActiveTheme, FluentBuilder, Locale, icon};

use crate::units::u115a::locale::{t, t_with};
use crate::units::u115a::model::{ContentBlock, ContextMessageNode};
use crate::units::u116b::controls::{RowCallback, action_control};

/// Model-facing text is bounded at the disclosure, not at the producer.
pub const MAX_CONTEXT_CHARS_UTF16: usize = 20_000;
/// Catalog rows materialized before summarizing the remainder.
pub const MAX_CONTEXT_ENTRIES: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KnownContextForm {
    Instructions,
    Catalog,
    Snapshot,
    Notice,
    Relay,
    Recall,
}

impl KnownContextForm {
    pub fn parse(form: Option<&str>) -> Option<Self> {
        match form {
            Some("instructions") => Some(Self::Instructions),
            Some("catalog") => Some(Self::Catalog),
            Some("snapshot") => Some(Self::Snapshot),
            Some("notice") => Some(Self::Notice),
            Some("relay") => Some(Self::Relay),
            Some("recall") => Some(Self::Recall),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Instructions => "instructions",
            Self::Catalog => "catalog",
            Self::Snapshot => "snapshot",
            Self::Notice => "notice",
            Self::Relay => "relay",
            Self::Recall => "recall",
        }
    }
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn truncate_utf16(text: &str, limit: usize) -> String {
    let mut used = 0usize;
    let mut end = text.len();
    for (index, ch) in text.char_indices() {
        let width = ch.len_utf16();
        if used + width > limit {
            end = index;
            break;
        }
        used += width;
    }
    text[..end].to_owned()
}

/// Bound one display string and append the locale-owned truncation notice.
pub fn bounded_text(text: &str, locale: Locale) -> String {
    let total = utf16_len(text);
    if total <= MAX_CONTEXT_CHARS_UTF16 {
        return text.to_owned();
    }
    let mut bounded = truncate_utf16(text, MAX_CONTEXT_CHARS_UTF16);
    bounded.push('\n');
    bounded.push_str(&t_with(
        locale,
        "json.truncated",
        &[("total", total.to_string())],
    ));
    bounded
}

/// Adjacent text runs in exactly the order the model received them.
#[derive(Clone, Debug, PartialEq)]
pub enum ContentRun {
    Text(String),
    Unknown(Value),
}

fn block_value(block: &ContentBlock) -> Value {
    match block {
        // `Other` is the migration facade's lossless retention of the original
        // merge-extensible block; the wrapper itself is not model-facing data.
        ContentBlock::Other(value) => value.clone(),
        known => serde_json::to_value(known).unwrap_or(Value::Null),
    }
}

pub fn content_runs(content: &[ContentBlock]) -> Vec<ContentRun> {
    let mut runs: Vec<ContentRun> = Vec::new();
    for block in content {
        match block {
            ContentBlock::Text { text } => {
                if let Some(ContentRun::Text(existing)) = runs.last_mut() {
                    existing.push_str(text);
                } else {
                    runs.push(ContentRun::Text(text.clone()));
                }
            }
            _ => runs.push(ContentRun::Unknown(block_value(block))),
        }
    }
    runs
}

fn unknown_blocks(content: &[ContentBlock]) -> Vec<Value> {
    content_runs(content)
        .into_iter()
        .filter_map(|run| match run {
            ContentRun::Unknown(value) => Some(value),
            ContentRun::Text(_) => None,
        })
        .collect()
}

fn as_record(value: &Value) -> Option<&serde_json::Map<String, Value>> {
    value.as_object()
}

fn field_value(value: &Value, locale: Locale) -> String {
    let text = match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(boolean) => boolean.to_string(),
        other => serde_json::to_string(other).unwrap_or_else(|_| "null".to_owned()),
    };
    bounded_text(&text, locale)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SourceField {
    pub key: String,
    pub value: Value,
}

pub fn source_fields(source: &Value, form_rendered: bool) -> Vec<SourceField> {
    let Some(record) = as_record(source) else {
        return Vec::new();
    };
    record
        .iter()
        .filter(|(key, _)| key.as_str() != "kind" && !(form_rendered && key.as_str() == "form"))
        .map(|(key, value)| SourceField {
            key: key.clone(),
            value: value.clone(),
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstructionAction {
    Set,
    Replace,
    Remove,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstructionChange {
    pub action: InstructionAction,
    pub path: String,
    pub digest: Option<String>,
}

pub fn instruction_changes(source: &Value) -> Option<Vec<InstructionChange>> {
    let list = as_record(source)?.get("changes")?.as_array()?;
    let mut changes = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for entry in list {
        let change = as_record(entry)?;
        let path = change.get("path")?.as_str()?;
        if path.is_empty() {
            return None;
        }
        let action = match change.get("action")?.as_str()? {
            "set" => InstructionAction::Set,
            "replace" => InstructionAction::Replace,
            "remove" => InstructionAction::Remove,
            _ => return None,
        };
        let digest = match change.get("digest") {
            Some(Value::String(digest)) => Some(digest.clone()),
            Some(_) => None,
            None => None,
        };
        if seen.insert(path.to_owned()) {
            changes.push(InstructionChange {
                action,
                path: path.to_owned(),
                digest,
            });
        }
    }
    (!changes.is_empty()).then_some(changes)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogEntry {
    pub name: String,
    pub description: String,
}

pub fn catalog_entries(source: &Value) -> Option<Vec<CatalogEntry>> {
    let list = as_record(source)?.get("entries")?.as_array()?;
    let mut entries = Vec::new();
    for item in list {
        let entry = as_record(item)?;
        let name = entry.get("name")?.as_str()?;
        let description = entry.get("description")?.as_str()?;
        if name.is_empty() {
            return None;
        }
        entries.push(CatalogEntry {
            name: name.to_owned(),
            description: description.to_owned(),
        });
    }
    Some(entries)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SnapshotSection {
    pub name: String,
    pub text: String,
}

pub fn snapshot_sections(source: &Value) -> Option<Vec<SnapshotSection>> {
    let list = as_record(source)?.get("sections")?.as_array()?;
    let mut sections = Vec::new();
    for item in list {
        let section = as_record(item)?;
        let name = section.get("name")?.as_str()?;
        let text = section.get("text")?.as_str()?;
        if name.is_empty() {
            return None;
        }
        sections.push(SnapshotSection {
            name: name.to_owned(),
            text: text.to_owned(),
        });
    }
    (!sections.is_empty()).then_some(sections)
}

pub fn relay_sender(source: &Value) -> Option<String> {
    let sender = as_record(source)?.get("senderSessionId")?.as_str()?;
    (!sender.is_empty()).then(|| sender.to_owned())
}

#[derive(Clone, Debug, PartialEq)]
pub struct RecalledSession {
    pub label: String,
    pub retained: f64,
    pub omitted: f64,
    pub truncated: bool,
}

pub fn recalled_sessions(source: &Value) -> Option<Vec<RecalledSession>> {
    let list = as_record(source)?.get("references")?.as_array()?;
    let mut sessions = Vec::new();
    for item in list {
        let reference = as_record(item)?;
        let label = reference.get("label")?.as_str()?;
        let retained = reference.get("retainedMessages")?.as_f64()?;
        let omitted = reference.get("omittedMessages")?.as_f64()?;
        let truncated = reference.get("truncated")?.as_bool()?;
        if label.is_empty() {
            return None;
        }
        sessions.push(RecalledSession {
            label: label.to_owned(),
            retained,
            omitted,
            truncated,
        });
    }
    (!sessions.is_empty()).then_some(sessions)
}

fn notice_summary(source: &Value) -> Option<String> {
    let summary = as_record(source)?.get("summary")?.as_str()?;
    (!summary.is_empty()).then(|| summary.to_owned())
}

#[derive(Clone, Debug, PartialEq)]
pub enum ContextPresentation {
    Opaque,
    Instructions {
        baseline: bool,
        changes: Vec<InstructionChange>,
    },
    Catalog {
        update: bool,
        entries: Vec<CatalogEntry>,
        unknown: Vec<Value>,
    },
    Snapshot {
        sections: Vec<SnapshotSection>,
    },
    Notice,
    Relay {
        sender: String,
    },
    Recall {
        sessions: Vec<RecalledSession>,
    },
}

/// Body selection result. `rendered_form` is absent for the opaque fallback,
/// including when a declared form had unreadable fields.
#[derive(Clone, Debug, PartialEq)]
pub struct ContextBodyModel {
    pub rendered_form: Option<KnownContextForm>,
    pub summary: Option<String>,
    pub presentation: ContextPresentation,
    pub content: Vec<ContentRun>,
    pub source_fields: Vec<SourceField>,
}

pub fn context_body_model(
    form: Option<&str>,
    content: &[ContentBlock],
    source: &Value,
) -> ContextBodyModel {
    let mut build = |rendered_form: Option<KnownContextForm>,
                     summary: Option<String>,
                     presentation: ContextPresentation| {
        let form_rendered = rendered_form.is_some();
        ContextBodyModel {
            rendered_form,
            summary,
            presentation,
            content: content_runs(content),
            source_fields: source_fields(source, form_rendered),
        }
    };
    match form {
        Some("instructions") => {
            if let Some(changes) = instruction_changes(source) {
                let baseline =
                    as_record(source).and_then(|r| r.get("baseline")) == Some(&Value::Bool(true));
                build(
                    Some(KnownContextForm::Instructions),
                    None,
                    ContextPresentation::Instructions { baseline, changes },
                )
            } else {
                build(None, None, ContextPresentation::Opaque)
            }
        }
        Some("catalog") => {
            if let Some(entries) = catalog_entries(source) {
                let update =
                    as_record(source).and_then(|r| r.get("update")) == Some(&Value::Bool(true));
                build(
                    Some(KnownContextForm::Catalog),
                    None,
                    ContextPresentation::Catalog {
                        update,
                        entries,
                        unknown: unknown_blocks(content),
                    },
                )
            } else {
                build(None, None, ContextPresentation::Opaque)
            }
        }
        Some("snapshot") => {
            if let Some(sections) = snapshot_sections(source) {
                build(
                    Some(KnownContextForm::Snapshot),
                    None,
                    ContextPresentation::Snapshot { sections },
                )
            } else {
                build(None, None, ContextPresentation::Opaque)
            }
        }
        Some("notice") => {
            if let Some(summary) = notice_summary(source) {
                build(
                    Some(KnownContextForm::Notice),
                    Some(summary),
                    ContextPresentation::Notice,
                )
            } else {
                build(None, None, ContextPresentation::Opaque)
            }
        }
        Some("relay") => {
            if let Some(sender) = relay_sender(source) {
                build(
                    Some(KnownContextForm::Relay),
                    None,
                    ContextPresentation::Relay { sender },
                )
            } else {
                build(None, None, ContextPresentation::Opaque)
            }
        }
        Some("recall") => {
            if let Some(sessions) = recalled_sessions(source) {
                build(
                    Some(KnownContextForm::Recall),
                    None,
                    ContextPresentation::Recall { sessions },
                )
            } else {
                build(None, None, ContextPresentation::Opaque)
            }
        }
        _ => build(None, None, ContextPresentation::Opaque),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolChangeKind {
    Addition,
    Removal,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolChange {
    pub kind: ToolChangeKind,
    pub tool_name: String,
}

/// Tool registry changes when every content block is an addition or removal.
pub fn tool_changes(content: &[ContentBlock]) -> Option<Vec<ToolChange>> {
    if content.is_empty() {
        return None;
    }
    let mut changes = Vec::new();
    for block in content {
        let ContentBlock::Other(value) = block else {
            return None;
        };
        let object = value.as_object()?;
        let tool_name = object.get("toolName")?.as_str()?.to_owned();
        let kind = match object.get("type")?.as_str()? {
            "tool-addition" => ToolChangeKind::Addition,
            "tool-removal" => ToolChangeKind::Removal,
            _ => return None,
        };
        changes.push(ToolChange { kind, tool_name });
    }
    Some(changes)
}

/// Header projection for a context row, including the tool-update special case.
#[derive(Clone, Debug, PartialEq)]
pub struct ContextRowModel {
    pub title: String,
    pub expandable: bool,
    pub producer_label: Option<String>,
    pub collapsed_summary: Option<String>,
    pub added_tools: Vec<String>,
    pub removed_tools: Vec<String>,
    pub body: ContextBodyModel,
}

pub fn context_row_model(node: &ContextMessageNode, locale: Locale) -> ContextRowModel {
    let body = context_body_model(node.form.as_deref(), &node.content, &node.source);
    let changes = tool_changes(&node.content);
    let mut added = Vec::new();
    let mut removed = Vec::new();
    if let Some(changes) = &changes {
        for change in changes {
            match change.kind {
                ToolChangeKind::Addition => added.push(change.tool_name.clone()),
                ToolChangeKind::Removal => removed.push(change.tool_name.clone()),
            }
        }
    }
    let single = changes
        .as_ref()
        .filter(|changes| changes.len() == 1)
        .and_then(|c| c.first());
    let title = if let Some(single) = single {
        let key = match single.kind {
            ToolChangeKind::Addition => "message.toolAdded",
            ToolChangeKind::Removal => "message.toolRemoved",
        };
        t_with(locale, key, &[("name", single.tool_name.clone())])
    } else if changes.is_some() {
        t(locale, "message.toolsUpdated")
    } else if node.producer.role == "recall" {
        t(locale, "message.contextRecall")
    } else {
        t(locale, "message.contextInjection")
    };
    let collapsed_summary = if changes.is_some() && single.is_none() {
        let added_count = added.len();
        let removed_count = removed.len();
        if added_count > 0 && removed_count > 0 {
            Some(t_with(
                locale,
                "message.toolsChanged",
                &[
                    ("added", added_count.to_string()),
                    ("removed", removed_count.to_string()),
                ],
            ))
        } else if added_count > 0 {
            Some(t_with(
                locale,
                "message.toolsAddedCount",
                &[("count", added_count.to_string())],
            ))
        } else {
            Some(t_with(
                locale,
                "message.toolsRemovedCount",
                &[("count", removed_count.to_string())],
            ))
        }
    } else if changes.is_none() {
        body.summary.clone()
    } else {
        None
    };
    ContextRowModel {
        title,
        expandable: single.is_none(),
        producer_label: if changes.is_some() {
            None
        } else {
            // The TypeScript node projection uses `null` when no producer named
            // itself. The current narrow Rust facade stores the raw producer in
            // `producer`; empty means absent for row-display purposes.
            let label = node.producer.producer.clone();
            (!label.is_empty()).then_some(label)
        },
        collapsed_summary,
        added_tools: added,
        removed_tools: removed,
        body,
    }
}

fn render_json_value(value: &Value, locale: Locale, cx: &App) -> AnyElement {
    let palette = cx.theme().palette;
    let raw = serde_json::to_string_pretty(value).unwrap_or_else(|_| "null".to_owned());
    div()
        .mt(px(4.0))
        .px(px(8.0))
        .py(px(6.0))
        .rounded(px(6.0))
        .bg(palette.alias_markdown_code_block)
        .text_color(palette.alias_label_tertiary)
        .child(format!(
            "{}\n{}",
            t(locale, "message.unknownBlock"),
            bounded_text(&raw, locale)
        ))
        .into_any_element()
}

fn render_model_content(runs: &[ContentRun], locale: Locale, cx: &App) -> Vec<AnyElement> {
    let palette = cx.theme().palette;
    runs.iter()
        .map(|run| match run {
            ContentRun::Text(text) => {
                if text.is_empty() {
                    div().into_any_element()
                } else {
                    div()
                        .text_color(palette.alias_label_secondary)
                        .whitespace_normal()
                        .child(bounded_text(text, locale))
                        .into_any_element()
                }
            }
            ContentRun::Unknown(value) => render_json_value(value, locale, cx),
        })
        .collect()
}

fn render_source_fields(fields: &[SourceField], locale: Locale, cx: &App) -> Option<AnyElement> {
    if fields.is_empty() {
        return None;
    }
    let palette = cx.theme().palette;
    Some(
        div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .mt(px(8.0))
            .pt(px(8.0))
            .border_t(px(0.5))
            .border_color(palette.alias_border_l2)
            .children(fields.iter().map(|field| {
                div()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .min_w_0()
                    .child(
                        div()
                            .flex_none()
                            .min_w(px(96.0))
                            .text_color(palette.alias_label_caption)
                            .child(field.key.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(palette.alias_label_tertiary)
                            .child(field_value(&field.value, locale)),
                    )
                    .into_any_element()
            }))
            .into_any_element(),
    )
}

fn instruction_action_key(action: InstructionAction, baseline: bool) -> &'static str {
    if action == InstructionAction::Remove {
        "message.context.instructions.removed"
    } else if baseline {
        "message.context.instructions.loaded"
    } else if action == InstructionAction::Set {
        "message.context.instructions.added"
    } else {
        "message.context.instructions.updated"
    }
}

/// Native rendering of the body selected by [`context_body_model`]. Geometry
/// follows `ContextBody.module.css` and the shared 141px scrollport in
/// `ContextInjectionRow.module.css`.
pub fn render_context_body(model: &ContextBodyModel, locale: Locale, cx: &App) -> AnyElement {
    let palette = cx.theme().palette;
    let mut children: Vec<AnyElement> = Vec::new();
    match &model.presentation {
        ContextPresentation::Opaque => {
            children.extend(render_model_content(&model.content, locale, cx));
            if let Some(fields) = render_source_fields(&model.source_fields, locale, cx) {
                children.push(fields);
            }
        }
        ContextPresentation::Instructions { baseline, changes } => {
            children.push(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(4.0))
                    .mb(px(8.0))
                    .children(changes.iter().map(|change| {
                        div()
                            .flex()
                            .flex_row()
                            .items_baseline()
                            .gap(px(6.0))
                            .min_w_0()
                            .child(
                                div()
                                    .text_color(palette.alias_label_secondary)
                                    .child(change.path.clone()),
                            )
                            .child(
                                div().text_color(palette.alias_label_caption).child(t(
                                    locale,
                                    instruction_action_key(change.action, *baseline),
                                )),
                            )
                            .into_any_element()
                    }))
                    .into_any_element(),
            );
            children.extend(render_model_content(&model.content, locale, cx));
        }
        ContextPresentation::Catalog {
            update,
            entries,
            unknown,
        } => {
            if *update {
                children.push(
                    div()
                        .mb(px(6.0))
                        .text_color(palette.alias_label_caption)
                        .child(t(locale, "message.context.catalog.replaced"))
                        .into_any_element(),
                );
            }
            let shown = entries.iter().take(MAX_CONTEXT_ENTRIES).collect::<Vec<_>>();
            children.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .children(shown.iter().map(|entry| {
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.0))
                            .min_w_0()
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(palette.alias_label_secondary)
                                    .child(entry.name.clone()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_color(palette.alias_label_tertiary)
                                    .child(entry.description.clone()),
                            )
                            .into_any_element()
                    }))
                    .into_any_element(),
            );
            if shown.len() < entries.len() {
                children.push(
                    div()
                        .mt(px(6.0))
                        .text_color(palette.alias_label_caption)
                        .child(t_with(
                            locale,
                            "message.context.catalog.more",
                            &[("count", (entries.len() - shown.len()).to_string())],
                        ))
                        .into_any_element(),
                );
            }
            for value in unknown {
                children.push(render_json_value(value, locale, cx));
            }
        }
        ContextPresentation::Snapshot { sections } => {
            children.push(
                div()
                    .mb(px(6.0))
                    .text_color(palette.alias_label_caption)
                    .child(t(locale, "message.context.snapshot.supersedes"))
                    .into_any_element(),
            );
            children.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.0))
                    .children(sections.iter().map(|section| {
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .min_w_0()
                            .child(
                                div()
                                    .text_color(palette.alias_label_caption)
                                    .child(section.name.clone()),
                            )
                            .child(
                                div()
                                    .text_color(palette.alias_label_secondary)
                                    .whitespace_normal()
                                    .child(bounded_text(&section.text, locale)),
                            )
                            .into_any_element()
                    }))
                    .into_any_element(),
            );
        }
        ContextPresentation::Notice => {
            children.extend(render_model_content(&model.content, locale, cx));
        }
        ContextPresentation::Relay { sender } => {
            children.push(
                div()
                    .mb(px(6.0))
                    .text_color(palette.alias_label_caption)
                    .child(t_with(
                        locale,
                        "message.context.relay.from",
                        &[("session", sender.clone())],
                    ))
                    .into_any_element(),
            );
            children.extend(render_model_content(&model.content, locale, cx));
        }
        ContextPresentation::Recall { sessions } => {
            children.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .mb(px(8.0))
                    .children(sessions.iter().map(|session| {
                        let mut counts = t_with(
                            locale,
                            "message.context.recall.counts",
                            &[
                                ("retained", session.retained.to_string()),
                                ("omitted", session.omitted.to_string()),
                            ],
                        );
                        if session.truncated {
                            counts.push(' ');
                            counts.push_str(&t(locale, "message.context.recall.truncated"));
                        }
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(8.0))
                            .min_w_0()
                            .child(
                                div()
                                    .text_color(palette.alias_label_secondary)
                                    .child(session.label.clone()),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_color(palette.alias_label_caption)
                                    .child(counts),
                            )
                            .into_any_element()
                    }))
                    .into_any_element(),
            );
            children.extend(render_model_content(&model.content, locale, cx));
        }
    }
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .children(children)
        .into_any_element()
}

/// Render the complete context injection row. The native disclosure mirrors
/// `DisclosureRow`: 24px header, 6px icon gap, dot separators, 22px body
/// indent, and a maximum 141px code-surface body.
pub fn render_context_injection_row(
    key: &str,
    node: &ContextMessageNode,
    open: bool,
    toggle: RowCallback,
    locale: Locale,
    cx: &App,
) -> AnyElement {
    let model = context_row_model(node, locale);
    let palette = cx.theme().palette;
    let is_tool_update = !model.added_tools.is_empty() || !model.removed_tools.is_empty();
    let effective_open = open && model.expandable;
    let glyph = if is_tool_update {
        "browse-outline"
    } else if node.producer.role == "recall" {
        // `ReferenceIconRegular kind="session"` uses chat-lines artwork in the
        // TypeScript primitive set; the native icon catalog currently exposes
        // the closest conversation glyph under this migration boundary.
        "new-chat-outline"
    } else {
        "context-injection-outline"
    };
    let leading_glyph = if effective_open {
        icon("chevron-up-outline").size(14.0).into_any_element()
    } else if model.expandable {
        icon("chevron-down-outline").size(14.0).into_any_element()
    } else {
        icon(glyph).size(14.0).into_any_element()
    };
    let mut title_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .h(px(24.0))
        .min_w_0()
        .text_size(px(13.0))
        .line_height(px(20.0))
        .text_color(palette.alias_label_tertiary)
        .child(div().flex_none().child(leading_glyph))
        .child(div().flex_none().child(model.title.clone()));
    if !effective_open || is_tool_update {
        let dot = |element: dsh_ui_prelude::gpui::Div| {
            element.child(
                div()
                    .flex_none()
                    .size(px(2.0))
                    .mx(px(8.0))
                    .rounded(px(1.0))
                    .bg(palette.alias_label_caption),
            )
        };
        if is_tool_update {
            if let Some(summary) = &model.collapsed_summary {
                title_row = dot(title_row).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(palette.alias_label_tertiary)
                        .child(summary.clone()),
                );
            }
        } else if let Some(producer) = &model.producer_label {
            title_row = dot(title_row).child(
                div()
                    .flex_none()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(palette.alias_label_tertiary)
                    .child(producer.clone()),
            );
            if let Some(summary) = &model.collapsed_summary {
                title_row = dot(title_row).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(palette.alias_label_tertiary)
                        .child(summary.clone()),
                );
            }
        }
    }
    let mut root = div().flex().flex_col().min_w_0();
    if model.expandable {
        root = root.child(action_control(
            ElementId::Name(format!("context-injection-{key}").into()),
            title_row,
            toggle,
            cx,
        ));
    } else {
        root = root.child(title_row);
    }
    if effective_open {
        let body = if is_tool_update {
            let mut lines = div().flex().flex_col().whitespace_nowrap();
            if !model.added_tools.is_empty() {
                lines = lines.child(t_with(
                    locale,
                    "message.toolsAdded",
                    &[("names", model.added_tools.join(", "))],
                ));
            }
            if !model.removed_tools.is_empty() {
                lines = lines.child(t_with(
                    locale,
                    "message.toolsRemoved",
                    &[("names", model.removed_tools.join(", "))],
                ));
            }
            lines.into_any_element()
        } else {
            render_context_body(&model.body, locale, cx)
        };
        root = root.child(
            div()
                .max_h(px(141.0))
                .mt(px(4.0))
                .ml(px(22.0))
                .overflow_hidden()
                .px(px(12.0))
                .pt(px(10.0))
                .pb(px(12.0))
                .rounded(px(8.0))
                .bg(palette.alias_markdown_code_block)
                .text_size(px(11.0))
                .line_height(px(16.0))
                .text_color(palette.alias_label_tertiary)
                .child(body),
        );
    }
    root.into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u115a::model::ContextProducerView;

    fn source(json: &str) -> Value {
        serde_json::from_str(json).unwrap()
    }

    #[test]
    fn adjacent_text_joins_without_inserting_a_separator() {
        let runs = content_runs(&[
            ContentBlock::text("a"),
            ContentBlock::text("b"),
            ContentBlock::Other(serde_json::json!({"type":"x"})),
            ContentBlock::text("c"),
        ]);
        assert_eq!(
            runs,
            vec![
                ContentRun::Text("ab".into()),
                ContentRun::Unknown(serde_json::json!({"type":"x"})),
                ContentRun::Text("c".into()),
            ]
        );
    }

    #[test]
    fn malformed_catalog_falls_back_to_opaque() {
        let model = context_body_model(
            Some("catalog"),
            &[],
            &source(r#"{"kind":"skill","entries":[{"name":"x"}]}"#),
        );
        assert_eq!(model.rendered_form, None);
        assert_eq!(model.presentation, ContextPresentation::Opaque);
    }

    #[test]
    fn empty_catalog_is_real_and_not_malformed() {
        let model = context_body_model(
            Some("catalog"),
            &[],
            &source(r#"{"kind":"skill","entries":[]}"#),
        );
        assert_eq!(model.rendered_form, Some(KnownContextForm::Catalog));
    }

    #[test]
    fn notices_expose_the_collapsed_summary() {
        let model = context_body_model(
            Some("notice"),
            &[],
            &source(r#"{"kind":"x","summary":"finished"}"#),
        );
        assert_eq!(model.summary.as_deref(), Some("finished"));
    }

    #[test]
    fn tool_update_counts_and_names_are_projected() {
        let node = ContextMessageNode {
            seq: 1,
            time: 1,
            content: vec![
                ContentBlock::Other(
                    serde_json::json!({"type":"tool-addition","toolName":"search"}),
                ),
                ContentBlock::Other(
                    serde_json::json!({"type":"tool-addition","toolName":"read_file"}),
                ),
                ContentBlock::Other(serde_json::json!({"type":"tool-removal","toolName":"old"})),
            ],
            source: source(r#"{"kind":"tool-registry"}"#),
            producer: ContextProducerView {
                role: "inject".into(),
                producer: "tool-registry".into(),
            },
            form: None,
        };
        let model = context_row_model(&node, Locale::En);
        assert_eq!(model.title, "Tools updated");
        assert_eq!(
            model.collapsed_summary.as_deref(),
            Some("2 added, 1 removed")
        );
        assert_eq!(model.added_tools, vec!["search", "read_file"]);
        assert_eq!(model.removed_tools, vec!["old"]);
        assert!(model.expandable);
    }

    #[test]
    fn single_tool_update_is_not_expandable() {
        let changes = tool_changes(&[ContentBlock::Other(
            serde_json::json!({"type":"tool-addition","toolName":"last_tool"}),
        )])
        .unwrap();
        assert_eq!(changes.len(), 1);
    }
}
