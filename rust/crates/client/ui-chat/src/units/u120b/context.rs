//! Platform-neutral expansion models for durable context rows.
//!
//! This is the exact body-selection and malformed-source fallback logic of
//! `ContextBody.tsx`. Render trees are semantic values rather than GPUI objects so the
//! parsing, ordering, bounding, and fallback behavior can be tested without a window and
//! reused by a future browser adapter.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::Value;
use dsh_ui_prelude::Locale;

use crate::units::u115a::locale::{t, t_with};
use crate::units::u115a::model::ContentBlock;

/// Model-facing text stays bounded at the disclosure, not at the producer.
pub const MAX_CHARS: usize = 20_000;
/// Rows a list body materializes before summarizing the remainder.
pub const MAX_ENTRIES: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum KnownContextForm {
    Instructions,
    Catalog,
    Snapshot,
    Notice,
    Relay,
    Recall,
}

impl KnownContextForm {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Instructions => "instructions",
            Self::Catalog => "catalog",
            Self::Snapshot => "snapshot",
            Self::Notice => "notice",
            Self::Relay => "relay",
            Self::Recall => "recall",
        }
    }

    pub fn parse(form: &str) -> Option<Self> {
        match form {
            "instructions" => Some(Self::Instructions),
            "catalog" => Some(Self::Catalog),
            "snapshot" => Some(Self::Snapshot),
            "notice" => Some(Self::Notice),
            "relay" => Some(Self::Relay),
            "recall" => Some(Self::Recall),
            _ => None,
        }
    }
}

/// One run of model-facing content: adjacent text, or one non-text block.
#[derive(Clone, Debug, PartialEq)]
pub enum ContentRun {
    Text(String),
    Block(Value),
}

fn block_value(block: &ContentBlock) -> Value {
    dsh_prelude::serde_json::to_value(block).unwrap_or(Value::Null)
}

/// Content blocks as runs in the order the model received them. Adjacent text joins
/// without a separator, matching provider flattening exactly.
pub fn content_runs(content: &[ContentBlock]) -> Vec<ContentRun> {
    let mut runs: Vec<ContentRun> = Vec::new();
    for block in content {
        match block {
            ContentBlock::Text { text } => {
                if let Some(ContentRun::Text(last)) = runs.last_mut() {
                    last.push_str(text);
                } else {
                    runs.push(ContentRun::Text(text.clone()));
                }
            }
            other => runs.push(ContentRun::Block(block_value(other))),
        }
    }
    runs
}

/// Only the blocks this UI version does not know, for bodies that replace the text.
pub fn unknown_blocks(content: &[ContentBlock]) -> Vec<Value> {
    content_runs(content)
        .into_iter()
        .filter_map(|run| match run {
            ContentRun::Block(block) => Some(block),
            ContentRun::Text(_) => None,
        })
        .collect()
}

pub fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Prefix bounded by UTF-16 code units. Rust strings cannot contain a lone trailing
/// surrogate, so a cut through one scalar keeps the complete scalar; this is the closest
/// lossless native representation of the browser display and never emits malformed UTF-8.
pub fn utf16_prefix(text: &str, units: usize) -> String {
    let mut used = 0usize;
    let mut out = String::new();
    for ch in text.chars() {
        if used >= units {
            break;
        }
        used += ch.len_utf16();
        out.push(ch);
    }
    out
}

/// Model-facing text truncated to the display bound.
pub fn bounded_text(text: &str, locale: Locale) -> String {
    let total = utf16_len(text);
    if total <= MAX_CHARS {
        return text.to_owned();
    }
    format!(
        "{}\n{}",
        utf16_prefix(text, MAX_CHARS),
        t_with(locale, "json.truncated", &[("total", total.to_string())])
    )
}

fn json_compact(value: &Value) -> String {
    dsh_prelude::serde_json::to_string(value).unwrap_or_else(|_| String::new())
}

/// One source field rendered as a value row; nested shapes stay compact JSON.
pub fn field_value(value: &Value, locale: Locale) -> String {
    let text = match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(boolean) => boolean.to_string(),
        other => json_compact(other),
    };
    bounded_text(&text, locale)
}

/// One row in the source key/value list.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceFieldRow {
    pub key: String,
    pub value: String,
}

fn js_array_index_key(key: &str) -> Option<u32> {
    if key.len() > 1 && key.starts_with('0') {
        return None;
    }
    let value = key.parse::<u32>().ok()?;
    (value != u32::MAX && value.to_string() == key).then_some(value)
}

fn source_field_rows(source: &Value, form_rendered: bool, locale: Locale) -> Vec<SourceFieldRow> {
    let Some(record) = as_record(source) else {
        return Vec::new();
    };
    // JavaScript object enumeration puts canonical array-index keys first in numeric
    // order, then string keys in insertion order. `preserve_order` supplies the second
    // half; this stable sort supplies the first without reordering ordinary fields.
    let mut fields = record
        .iter()
        .enumerate()
        .filter(|(_, (key, _))| {
            key.as_str() != "kind" && (!form_rendered || key.as_str() != "form")
        })
        .map(|(insertion, (key, value))| {
            (
                js_array_index_key(key),
                insertion,
                SourceFieldRow {
                    key: key.clone(),
                    value: field_value(value, locale),
                },
            )
        })
        .collect::<Vec<_>>();
    fields.sort_by(
        |(left_index, left_insertion, _), (right_index, right_insertion, _)| match (
            left_index,
            right_index,
        ) {
            (Some(left), Some(right)) => left.cmp(right),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => left_insertion.cmp(right_insertion),
        },
    );
    fields.into_iter().map(|(_, _, row)| row).collect()
}

/// A semantic node in the expanded body, in exact visual order.
#[derive(Clone, Debug, PartialEq)]
pub enum ContextBodyNode {
    /// `<pre data-context-text>`: bounded text with real line breaks.
    ModelText(String),
    /// One generic collapsible JSON block for an unrecognized content block.
    UnknownBlock(Value),
    /// `<dl data-context-fields>`, omitting `kind` and sometimes `form`.
    SourceFields(Vec<SourceFieldRow>),
    /// `<ul data-context-files>` for a readable instruction reconciliation. The
    /// baseline flag controls the one-word state label exactly as the browser row does.
    InstructionFiles {
        changes: Vec<InstructionChange>,
        baseline: bool,
    },
    /// Replacement caption above a catalog.
    CatalogUpdateNotice,
    /// Materialized catalog rows (already capped at `MAX_ENTRIES`).
    CatalogEntries(Vec<CatalogEntry>),
    /// Caption reporting how many catalog rows were not materialized.
    CatalogEntriesTruncated { count: usize },
    /// Snapshot supersedence caption.
    SnapshotSupersedesNotice,
    /// `<dl data-context-sections>`, with each section text bounded.
    SnapshotSections(Vec<SnapshotSection>),
    /// `<p data-context-relay-sender>`.
    RelaySender { session: String, text: String },
    /// `<ul data-context-recalls>`.
    RecallSessions(Vec<RecalledSession>),
}

/// Body-selection result: the form actually rendered, collapsed-row summary, and tree.
#[derive(Clone, Debug, PartialEq)]
pub struct ContextBodyModel {
    pub rendered: Option<KnownContextForm>,
    pub summary: Option<String>,
    pub nodes: Vec<ContextBodyNode>,
}

fn model_facing_nodes(content: &[ContentBlock], locale: Locale) -> Vec<ContextBodyNode> {
    content_runs(content)
        .into_iter()
        .filter_map(|run| match run {
            ContentRun::Text(text) => (!text.is_empty())
                .then_some(ContextBodyNode::ModelText(bounded_text(&text, locale))),
            ContentRun::Block(block) => Some(ContextBodyNode::UnknownBlock(block)),
        })
        .collect()
}

fn opaque_nodes(content: &[ContentBlock], source: &Value, locale: Locale) -> Vec<ContextBodyNode> {
    let mut nodes = model_facing_nodes(content, locale);
    let fields = source_field_rows(source, false, locale);
    if !fields.is_empty() {
        nodes.push(ContextBodyNode::SourceFields(fields));
    }
    nodes
}

/// One reconciled instruction file, as the durable source records it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstructionChange {
    pub action: InstructionChangeAction,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum InstructionChangeAction {
    Set,
    Replace,
    Remove,
}

/// Durable source narrowed to the readable-record shape; null for anything else.
pub fn as_record(value: &Value) -> Option<&dsh_prelude::serde_json::Map<String, Value>> {
    value.as_object()
}

/// Instruction changes read off the source, or `None` when the record is not usable.
/// The read is all-or-nothing and deduplicates paths in first-seen order.
pub fn instruction_changes(source: &Value) -> Option<Vec<InstructionChange>> {
    let list = as_record(source)?.get("changes")?.as_array()?;
    let mut changes = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for entry in list {
        let change = as_record(entry)?;
        let path = change.get("path")?.as_str()?;
        if path.is_empty() {
            return None;
        }
        let action = match change.get("action")?.as_str()? {
            "set" => InstructionChangeAction::Set,
            "replace" => InstructionChangeAction::Replace,
            "remove" => InstructionChangeAction::Remove,
            _ => return None,
        };
        if !seen.insert(path.to_owned()) {
            continue;
        }
        let digest = change
            .get("digest")
            .and_then(Value::as_str)
            .map(str::to_owned);
        changes.push(InstructionChange {
            action,
            path: path.to_owned(),
            digest,
        });
    }
    (!changes.is_empty()).then_some(changes)
}

/// Locale key for one reconciled file.
pub fn instruction_action(action: InstructionChangeAction, baseline: bool) -> &'static str {
    if action == InstructionChangeAction::Remove {
        "message.context.instructions.removed"
    } else if baseline {
        "message.context.instructions.loaded"
    } else if action == InstructionChangeAction::Set {
        "message.context.instructions.added"
    } else {
        "message.context.instructions.updated"
    }
}

/// One catalog entry, as the durable source records it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogEntry {
    pub name: String,
    pub description: String,
}

/// Catalog entries read off the source, or `None` when the record is unusable. An empty
/// array is a real replacement catalog, not a malformed record.
pub fn catalog_entries(source: &Value) -> Option<Vec<CatalogEntry>> {
    let list = as_record(source)?.get("entries")?.as_array()?;
    let mut entries = Vec::new();
    for item in list {
        let entry = as_record(item)?;
        let name = entry.get("name").and_then(Value::as_str).unwrap_or("");
        let description = entry.get("description").and_then(Value::as_str);
        if name.is_empty() || description.is_none() {
            return None;
        }
        entries.push(CatalogEntry {
            name: name.to_owned(),
            description: description.unwrap_or_default().to_owned(),
        });
    }
    Some(entries)
}

/// One named contribution to a runtime snapshot.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotSection {
    pub name: String,
    pub text: String,
}

/// Snapshot sections read off the source, or `None` when the record is unusable.
pub fn snapshot_sections(source: &Value) -> Option<Vec<SnapshotSection>> {
    let list = as_record(source)?.get("sections")?.as_array()?;
    let mut sections = Vec::new();
    for item in list {
        let section = as_record(item)?;
        let name = section.get("name").and_then(Value::as_str).unwrap_or("");
        let text = section.get("text").and_then(Value::as_str);
        if name.is_empty() || text.is_none() {
            return None;
        }
        sections.push(SnapshotSection {
            name: name.to_owned(),
            text: text.unwrap_or_default().to_owned(),
        });
    }
    (!sections.is_empty()).then_some(sections)
}

/// The sending agent's session id, or `None` when the record does not name one.
pub fn relay_sender(source: &Value) -> Option<String> {
    as_record(source)?
        .get("senderSessionId")?
        .as_str()
        .filter(|sender| !sender.is_empty())
        .map(str::to_owned)
}

/// One recalled session, as the durable source records it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecalledSession {
    pub label: String,
    pub retained: f64,
    pub omitted: f64,
    pub truncated: bool,
}

/// Recalled sessions read off the source, or `None` when completeness is unknown.
pub fn recalled_sessions(source: &Value) -> Option<Vec<RecalledSession>> {
    let list = as_record(source)?.get("references")?.as_array()?;
    let mut sessions = Vec::new();
    for item in list {
        let reference = as_record(item)?;
        let label = reference.get("label").and_then(Value::as_str).unwrap_or("");
        let retained = reference.get("retainedMessages").and_then(Value::as_f64);
        let omitted = reference.get("omittedMessages").and_then(Value::as_f64);
        let truncated = reference.get("truncated").and_then(Value::as_bool);
        if label.is_empty() || retained.is_none() || omitted.is_none() || truncated.is_none() {
            return None;
        }
        sessions.push(RecalledSession {
            label: label.to_owned(),
            retained: retained.unwrap_or_default(),
            omitted: omitted.unwrap_or_default(),
            truncated: truncated.unwrap_or_default(),
        });
    }
    (!sessions.is_empty()).then_some(sessions)
}

/// The one-line account a `notice` puts on its collapsed row, when it records one.
pub fn notice_summary(source: &Value) -> Option<String> {
    as_record(source)?
        .get("summary")?
        .as_str()
        .filter(|summary| !summary.is_empty())
        .map(str::to_owned)
}

fn opaque_model(content: &[ContentBlock], source: &Value, locale: Locale) -> ContextBodyModel {
    ContextBodyModel {
        rendered: None,
        summary: None,
        nodes: opaque_nodes(content, source, locale),
    }
}

fn instructions_model(
    content: &[ContentBlock],
    source: &Value,
    locale: Locale,
) -> ContextBodyModel {
    let Some(changes) = instruction_changes(source) else {
        return opaque_model(content, source, locale);
    };
    let baseline = as_record(source)
        .and_then(|record| record.get("baseline"))
        .and_then(Value::as_bool)
        == Some(true);
    let mut nodes = Vec::new();
    nodes.push(ContextBodyNode::InstructionFiles { changes, baseline });
    nodes.extend(model_facing_nodes(content, locale));
    ContextBodyModel {
        rendered: Some(KnownContextForm::Instructions),
        summary: None,
        nodes,
    }
}

fn catalog_model(content: &[ContentBlock], source: &Value, locale: Locale) -> ContextBodyModel {
    let Some(entries) = catalog_entries(source) else {
        return opaque_model(content, source, locale);
    };
    let update = as_record(source)
        .and_then(|record| record.get("update"))
        .and_then(Value::as_bool)
        == Some(true);
    let shown = entries
        .iter()
        .take(MAX_ENTRIES)
        .cloned()
        .collect::<Vec<_>>();
    let mut nodes = Vec::new();
    if update {
        nodes.push(ContextBodyNode::CatalogUpdateNotice);
    }
    nodes.push(ContextBodyNode::CatalogEntries(shown.clone()));
    if shown.len() < entries.len() {
        nodes.push(ContextBodyNode::CatalogEntriesTruncated {
            count: entries.len() - shown.len(),
        });
    }
    nodes.extend(
        unknown_blocks(content)
            .into_iter()
            .map(ContextBodyNode::UnknownBlock),
    );
    ContextBodyModel {
        rendered: Some(KnownContextForm::Catalog),
        summary: None,
        nodes,
    }
}

fn snapshot_model(content: &[ContentBlock], source: &Value, locale: Locale) -> ContextBodyModel {
    let Some(sections) = snapshot_sections(source) else {
        return opaque_model(content, source, locale);
    };
    ContextBodyModel {
        rendered: Some(KnownContextForm::Snapshot),
        summary: None,
        nodes: vec![
            ContextBodyNode::SnapshotSupersedesNotice,
            ContextBodyNode::SnapshotSections(sections),
        ],
    }
}

fn notice_model(content: &[ContentBlock], source: &Value, locale: Locale) -> ContextBodyModel {
    let Some(summary) = notice_summary(source) else {
        return opaque_model(content, source, locale);
    };
    ContextBodyModel {
        rendered: Some(KnownContextForm::Notice),
        summary: Some(summary),
        nodes: model_facing_nodes(content, locale),
    }
}

fn relay_model(content: &[ContentBlock], source: &Value, locale: Locale) -> ContextBodyModel {
    let Some(sender) = relay_sender(source) else {
        return opaque_model(content, source, locale);
    };
    let mut nodes = vec![ContextBodyNode::RelaySender {
        text: t_with(
            locale,
            "message.context.relay.from",
            &[("session", sender.clone())],
        ),
        session: sender,
    }];
    nodes.extend(model_facing_nodes(content, locale));
    ContextBodyModel {
        rendered: Some(KnownContextForm::Relay),
        summary: None,
        nodes,
    }
}

fn recall_model(content: &[ContentBlock], source: &Value, locale: Locale) -> ContextBodyModel {
    let Some(sessions) = recalled_sessions(source) else {
        return opaque_model(content, source, locale);
    };
    let mut nodes = vec![ContextBodyNode::RecallSessions(sessions)];
    nodes.extend(model_facing_nodes(content, locale));
    ContextBodyModel {
        rendered: Some(KnownContextForm::Recall),
        summary: None,
        nodes,
    }
}

/// Choose the body for one context node. Unknown or malformed declared forms degrade to
/// the opaque body, while `rendered` reports what the reader is actually shown.
pub fn context_body(
    form: Option<&str>,
    content: &[ContentBlock],
    source: &Value,
    locale: Locale,
) -> ContextBodyModel {
    match form.and_then(KnownContextForm::parse) {
        Some(KnownContextForm::Instructions) => instructions_model(content, source, locale),
        Some(KnownContextForm::Catalog) => catalog_model(content, source, locale),
        Some(KnownContextForm::Snapshot) => snapshot_model(content, source, locale),
        Some(KnownContextForm::Notice) => notice_model(content, source, locale),
        Some(KnownContextForm::Relay) => relay_model(content, source, locale),
        Some(KnownContextForm::Recall) => recall_model(content, source, locale),
        None => opaque_model(content, source, locale),
    }
}

/// Localized label for one instruction row, separate so GPUI and tests share exact copy.
pub fn instruction_action_label(
    action: InstructionChangeAction,
    baseline: bool,
    locale: Locale,
) -> String {
    t(locale, instruction_action(action, baseline))
}

/// Localized recall completeness text.
pub fn recall_counts_text(session: &RecalledSession, locale: Locale) -> String {
    t_with(
        locale,
        "message.context.recall.counts",
        &[
            ("retained", session.retained.to_string()),
            ("omitted", session.omitted.to_string()),
        ],
    )
}

/// Localized truncation notice for catalog rows not materialized.
pub fn catalog_more_text(count: usize, locale: Locale) -> String {
    t_with(
        locale,
        "message.context.catalog.more",
        &[("count", count.to_string())],
    )
}

pub fn context_catalog_replaced_text(locale: Locale) -> String {
    t(locale, "message.context.catalog.replaced")
}

pub fn context_snapshot_supersedes_text(locale: Locale) -> String {
    t(locale, "message.context.snapshot.supersedes")
}

pub fn unknown_block_label(locale: Locale) -> String {
    t(locale, "message.unknownBlock")
}

pub fn truncated_label(total: usize, locale: Locale) -> String {
    t_with(locale, "json.truncated", &[("total", total.to_string())])
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsh_prelude::serde_json::json;

    fn text(text: &str) -> ContentBlock {
        ContentBlock::text(text)
    }

    #[test]
    fn adjacent_text_runs_join_without_a_separator_and_foreign_blocks_keep_order() {
        let content = vec![
            text("a"),
            text("b"),
            ContentBlock::Other(json!({"type":"future","x":1})),
            text("c"),
        ];
        assert_eq!(
            content_runs(&content),
            vec![
                ContentRun::Text("ab".into()),
                ContentRun::Block(json!({"type":"future","x":1})),
                ContentRun::Text("c".into()),
            ]
        );
    }

    #[test]
    fn bounded_text_uses_utf16_total_and_native_safe_prefix() {
        let long = "x".repeat(MAX_CHARS) + "😀tail";
        let bounded = bounded_text(&long, Locale::En);
        assert!(bounded.starts_with(&"x".repeat(MAX_CHARS)));
        assert!(bounded.contains("20006 characters total"));
    }

    #[test]
    fn opaque_source_fields_hide_kind_and_use_javascript_integer_key_order() {
        let source = json!({"z":1,"2":"two","kind":"x","10":"ten","form":"future","a":true});
        let model = context_body(Some("future"), &[], &source, Locale::En);
        let fields = model
            .nodes
            .iter()
            .find_map(|node| match node {
                ContextBodyNode::SourceFields(rows) => Some(rows),
                _ => None,
            })
            .unwrap();
        assert_eq!(
            fields
                .iter()
                .map(|row| row.key.as_str())
                .collect::<Vec<_>>(),
            vec!["2", "10", "z", "form", "a"]
        );
    }

    #[test]
    fn instruction_changes_are_all_or_nothing_and_deduplicate_first_seen_paths() {
        let source = json!({"changes":[
            {"action":"set","path":"a","digest":"1"},
            {"action":"replace","path":"a","digest":"2"},
            {"action":"remove","path":"b"}
        ]});
        assert_eq!(
            instruction_changes(&source).unwrap(),
            vec![
                InstructionChange {
                    action: InstructionChangeAction::Set,
                    path: "a".into(),
                    digest: Some("1".into())
                },
                InstructionChange {
                    action: InstructionChangeAction::Remove,
                    path: "b".into(),
                    digest: None
                },
            ]
        );
        assert!(
            instruction_changes(&json!({"changes":[{"action":"unknown","path":"a"}]})).is_none()
        );
    }

    #[test]
    fn empty_catalog_is_real_but_malformed_catalog_falls_back() {
        assert_eq!(
            catalog_entries(&json!({"entries":[]})).unwrap(),
            Vec::<CatalogEntry>::new()
        );
        assert!(catalog_entries(&json!({"entries":[{"name":"x"}]})).is_none());
    }

    #[test]
    fn context_body_reports_rendered_form_or_opaque_fallback() {
        let content = vec![text("model text")];
        let malformed = json!({"kind":"x","form":"catalog","entries":[{"name":"x"}],"extra":2});
        let model = context_body(Some("catalog"), &content, &malformed, Locale::En);
        assert_eq!(model.rendered, None);
        assert!(model.nodes.iter().any(|node| matches!(node, ContextBodyNode::SourceFields(rows) if rows.iter().any(|row| row.key == "form"))));

        let readable = json!({"kind":"x","form":"catalog","entries":[],"extra":2});
        let model = context_body(Some("catalog"), &content, &readable, Locale::En);
        assert_eq!(model.rendered, Some(KnownContextForm::Catalog));
        assert!(
            model.nodes.iter().any(
                |node| matches!(node, ContextBodyNode::CatalogEntries(rows) if rows.is_empty())
            )
        );
    }

    #[test]
    fn notice_summary_is_required_for_the_notice_form() {
        let content = vec![text("details")];
        assert_eq!(
            context_body(
                Some("notice"),
                &content,
                &json!({"summary":"done"}),
                Locale::En
            )
            .summary
            .as_deref(),
            Some("done")
        );
        assert_eq!(
            context_body(Some("notice"), &content, &json!({"summary":""}), Locale::En).rendered,
            None
        );
    }
}
