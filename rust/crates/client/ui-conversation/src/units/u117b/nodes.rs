//! Native composer document nodes and serialization forms.
//!
//! The TypeScript oracle implements these as Lexical decorator/text node
//! classes. The native rewrite has no Lexical runtime, so this module keeps
//! the externally visible node vocabulary and document invariants explicit:
//! inline atomic chips, whole-node clipboard projections, stable keys, JSON
//! forms, and the leading-seat command rule.

use std::collections::BTreeMap;

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Value, json};

use crate::units::u117a::draft_editor::{QuoteSummary, ReferenceAppearance, ReferenceInsert};
use crate::units::u117a::input_machine::CommandClaim;

/// Stable identity assigned by the owning composer document.
pub type NodeKey = u64;

/// Localized non-persisted labels applied by the owning input shell.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuoteNodeLabels {
    pub remove: String,
}

/// JSON form used by editor-state APIs, not browser persistence.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SerializedQuoteNode {
    pub r#type: String,
    pub version: u32,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<QuoteSummary>,
}

/// One selected transcript range represented as an atomic inline decorator.
#[derive(Clone, Debug, PartialEq)]
pub struct QuoteNode {
    text: String,
    summary: Option<QuoteSummary>,
    labels: QuoteNodeLabels,
}

impl QuoteNode {
    pub const TYPE: &'static str = "quote";

    pub fn new(
        text: impl Into<String>,
        labels: QuoteNodeLabels,
        summary: Option<QuoteSummary>,
    ) -> Self {
        Self {
            text: text.into(),
            summary,
            labels,
        }
    }

    pub fn import_json(json: &SerializedQuoteNode) -> Self {
        Self::new(
            json.text.clone(),
            QuoteNodeLabels::default(),
            json.summary.clone(),
        )
    }

    pub fn export_json(&self) -> SerializedQuoteNode {
        SerializedQuoteNode {
            r#type: Self::TYPE.into(),
            version: 1,
            text: self.text.clone(),
            summary: self.summary.clone(),
        }
    }

    /// Clipboard text is the exact model-visible Markdown blockquote.
    pub fn text_content(&self) -> String {
        crate::units::u117a::format_quote_text(&self.text)
    }

    pub fn quote_text(&self) -> &str {
        &self.text
    }

    pub fn quote_summary(&self) -> Option<&QuoteSummary> {
        self.summary.as_ref()
    }

    pub fn labels(&self) -> &QuoteNodeLabels {
        &self.labels
    }

    /// Update runtime-only localized labels without changing quote data.
    pub fn set_labels(&mut self, labels: QuoteNodeLabels) {
        if self.labels.remove != labels.remove {
            self.labels = labels;
        }
    }

    pub const fn is_inline(&self) -> bool {
        true
    }

    pub const fn is_keyboard_selectable(&self) -> bool {
        false
    }

    /// Host attributes preserved for e2e/accessibility adapters.
    pub fn host_attributes(&self) -> BTreeMap<String, String> {
        BTreeMap::from([
            ("data-composer-quote".into(), String::new()),
            ("contenteditable".into(), "false".into()),
        ])
    }
}

pub fn create_quote_node(
    text: impl Into<String>,
    labels: QuoteNodeLabels,
    summary: Option<QuoteSummary>,
) -> QuoteNode {
    QuoteNode::new(text, labels, summary)
}

/// JSON form of one reference chip.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SerializedReferenceChipNode {
    pub r#type: String,
    pub version: u32,
    pub source: String,
    #[serde(rename = "ref")]
    pub ref_id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<ReferenceAppearance>,
    pub clipboard_text: String,
    pub invalid: bool,
}

/// One inline reference occurrence as an atomic decorator node.
#[derive(Clone, Debug, PartialEq)]
pub struct ReferenceChipNode {
    source: String,
    ref_id: String,
    label: String,
    appearance: Option<ReferenceAppearance>,
    clipboard_text: String,
    invalid: bool,
}

impl ReferenceChipNode {
    pub const TYPE: &'static str = "reference-chip";

    pub fn new(insert: ReferenceInsert, invalid: bool) -> Self {
        Self {
            source: insert.source,
            ref_id: insert.ref_id,
            label: insert.label,
            appearance: insert.appearance,
            clipboard_text: insert.clipboard_text,
            invalid,
        }
    }

    pub fn import_json(json: &SerializedReferenceChipNode) -> Self {
        Self {
            source: json.source.clone(),
            ref_id: json.ref_id.clone(),
            label: json.label.clone(),
            appearance: json.appearance,
            clipboard_text: json.clipboard_text.clone(),
            invalid: json.invalid,
        }
    }

    pub fn export_json(&self) -> SerializedReferenceChipNode {
        SerializedReferenceChipNode {
            r#type: Self::TYPE.into(),
            version: 1,
            source: self.source.clone(),
            ref_id: self.ref_id.clone(),
            label: self.label.clone(),
            appearance: self.appearance,
            clipboard_text: self.clipboard_text.clone(),
            invalid: self.invalid,
        }
    }

    pub fn text_content(&self) -> &str {
        &self.clipboard_text
    }

    pub fn set_invalid(&mut self, invalid: bool) {
        self.invalid = invalid;
    }

    pub const fn is_invalid(&self) -> bool {
        self.invalid
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn reference(&self) -> &str {
        &self.ref_id
    }

    pub fn label(&self) -> &str {
        &self.label
    }

    pub const fn appearance(&self) -> Option<ReferenceAppearance> {
        self.appearance
    }

    pub const fn is_inline(&self) -> bool {
        true
    }

    pub const fn is_keyboard_selectable(&self) -> bool {
        false
    }

    /// Host attributes preserved for e2e/accessibility adapters.
    pub fn host_attributes(&self) -> BTreeMap<String, String> {
        BTreeMap::from([
            ("data-composer-chip".into(), self.source.clone()),
            ("contenteditable".into(), "false".into()),
        ])
    }
}

pub fn create_reference_chip_node(insert: ReferenceInsert) -> ReferenceChipNode {
    ReferenceChipNode::new(insert, false)
}

/// JSON form of one command chip. It contains token text only because the
/// claim's submit closure has no durable representation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SerializedCommandChipNode {
    pub r#type: String,
    pub version: u32,
    pub text: String,
}

/// The claimed slash command as an atomic decorator on the document's leading seat.
#[derive(Clone, Debug, PartialEq)]
pub struct CommandChipNode {
    claim: CommandClaim,
}

impl CommandChipNode {
    pub const TYPE: &'static str = "command-chip";

    pub fn new(claim: CommandClaim) -> Self {
        Self { claim }
    }

    /// JSON imports become plain text in Lexical. The caller performs that
    /// conversion; this helper is the literal text it must use.
    pub fn import_text(json: &SerializedCommandChipNode) -> String {
        json.text.clone()
    }

    pub fn export_json(&self) -> SerializedCommandChipNode {
        SerializedCommandChipNode {
            r#type: Self::TYPE.into(),
            version: 1,
            text: self.text_content(),
        }
    }

    pub fn text_content(&self) -> String {
        self.claim.token.trim_end().to_owned()
    }

    pub fn claim(&self) -> &CommandClaim {
        &self.claim
    }

    pub const fn is_inline(&self) -> bool {
        true
    }

    pub const fn is_keyboard_selectable(&self) -> bool {
        false
    }

    pub fn host_attributes(&self) -> BTreeMap<String, String> {
        BTreeMap::from([
            ("data-composer-command".into(), self.claim.name.clone()),
            ("contenteditable".into(), "false".into()),
        ])
    }
}

pub fn create_command_chip_node(claim: CommandClaim) -> CommandChipNode {
    CommandChipNode::new(claim)
}

/// JSON form of one editable text-reference node.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SerializedTextRefNode {
    pub r#type: String,
    pub version: u32,
    pub text: String,
    #[serde(default)]
    pub format: u32,
    #[serde(default)]
    pub detail: u32,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub style: String,
}

/// One matched plain-text reference as a styled, fully editable text node.
#[derive(Clone, Debug, PartialEq)]
pub struct TextRefNode {
    pub text: String,
    pub format: u32,
    pub detail: u32,
    pub mode: String,
    pub style: String,
}

impl TextRefNode {
    pub const TYPE: &'static str = "composer-text-ref";

    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            format: 0,
            detail: 0,
            mode: "normal".into(),
            style: String::new(),
        }
    }

    pub fn import_json(json: &SerializedTextRefNode) -> Self {
        Self {
            text: json.text.clone(),
            format: json.format,
            detail: json.detail,
            mode: json.mode.clone(),
            style: json.style.clone(),
        }
    }

    pub fn export_json(&self) -> SerializedTextRefNode {
        SerializedTextRefNode {
            r#type: Self::TYPE.into(),
            version: 1,
            text: self.text.clone(),
            format: self.format,
            detail: self.detail,
            mode: self.mode.clone(),
            style: self.style.clone(),
        }
    }

    pub const fn is_text_entity(&self) -> bool {
        true
    }

    pub const fn can_insert_text_before(&self) -> bool {
        true
    }

    pub fn openable(&self) -> bool {
        self.text.starts_with('/')
    }
}

/// Plain editable text.
#[derive(Clone, Debug, PartialEq)]
pub struct ComposerText {
    pub text: String,
    pub format: u32,
    pub detail: u32,
    pub mode: String,
    pub style: String,
}

impl ComposerText {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            format: 0,
            detail: 0,
            mode: "normal".into(),
            style: String::new(),
        }
    }
}

/// Composer leaf vocabulary in document order.
#[derive(Clone, Debug, PartialEq)]
pub enum ComposerNodeKind {
    Text(ComposerText),
    TextRef(TextRefNode),
    LineBreak,
    ReferenceChip(ReferenceChipNode),
    CommandChip(CommandChipNode),
    Quote(QuoteNode),
}

/// One keyed leaf node.
#[derive(Clone, Debug, PartialEq)]
pub struct ComposerNode {
    pub key: NodeKey,
    pub kind: ComposerNodeKind,
}

impl ComposerNode {
    pub fn text_content(&self) -> String {
        match &self.kind {
            ComposerNodeKind::Text(node) => node.text.clone(),
            ComposerNodeKind::TextRef(node) => node.text.clone(),
            ComposerNodeKind::LineBreak => "\n".into(),
            ComposerNodeKind::ReferenceChip(node) => node.text_content().to_owned(),
            ComposerNodeKind::CommandChip(node) => node.text_content(),
            ComposerNodeKind::Quote(node) => node.text_content(),
        }
    }

    pub const fn is_chip(&self) -> bool {
        matches!(
            &self.kind,
            ComposerNodeKind::ReferenceChip(_)
                | ComposerNodeKind::CommandChip(_)
                | ComposerNodeKind::Quote(_)
        )
    }

    pub const fn is_text_like(&self) -> bool {
        matches!(
            &self.kind,
            ComposerNodeKind::Text(_) | ComposerNodeKind::TextRef(_)
        )
    }

    pub fn export_json(&self) -> Value {
        match &self.kind {
            ComposerNodeKind::Text(node) => json!({
                "type": "text",
                "version": 1,
                "text": node.text.clone(),
                "format": node.format,
                "detail": node.detail,
                "mode": node.mode.clone(),
                "style": node.style.clone(),
            }),
            ComposerNodeKind::TextRef(node) => {
                dsh_prelude::serde_json::to_value(node.export_json()).unwrap_or_else(|_| json!({}))
            }
            ComposerNodeKind::LineBreak => json!({"type":"linebreak","version":1}),
            ComposerNodeKind::ReferenceChip(node) => {
                dsh_prelude::serde_json::to_value(node.export_json()).unwrap_or_else(|_| json!({}))
            }
            ComposerNodeKind::CommandChip(node) => {
                dsh_prelude::serde_json::to_value(node.export_json()).unwrap_or_else(|_| json!({}))
            }
            ComposerNodeKind::Quote(node) => {
                dsh_prelude::serde_json::to_value(node.export_json()).unwrap_or_else(|_| json!({}))
            }
        }
    }
}

pub fn is_reference_chip_node(node: Option<&ComposerNode>) -> bool {
    matches!(
        node.map(|n| &n.kind),
        Some(ComposerNodeKind::ReferenceChip(_))
    )
}

pub fn is_command_chip_node(node: Option<&ComposerNode>) -> bool {
    matches!(
        node.map(|n| &n.kind),
        Some(ComposerNodeKind::CommandChip(_))
    )
}

pub fn is_quote_node(node: Option<&ComposerNode>) -> bool {
    matches!(node.map(|n| &n.kind), Some(ComposerNodeKind::Quote(_)))
}

/// One block-level paragraph.
#[derive(Clone, Debug, PartialEq)]
pub struct ComposerBlock {
    pub key: NodeKey,
    pub children: Vec<ComposerNode>,
}

/// Platform-neutral composer document carrying the Lexical-facing invariants.
#[derive(Clone, Debug, PartialEq)]
pub struct ComposerDocument {
    pub root_key: NodeKey,
    pub blocks: Vec<ComposerBlock>,
    next_key: NodeKey,
}

impl Default for ComposerDocument {
    fn default() -> Self {
        let mut document = Self {
            root_key: 0,
            blocks: Vec::new(),
            next_key: 1,
        };
        document.ensure_block();
        document
    }
}

impl ComposerDocument {
    pub fn new() -> Self {
        Self::default()
    }

    pub(crate) fn allocate_key(&mut self) -> NodeKey {
        let key = self.next_key;
        self.next_key += 1;
        key
    }

    pub fn ensure_block(&mut self) {
        if self.blocks.is_empty() {
            let key = self.allocate_key();
            self.blocks.push(ComposerBlock {
                key,
                children: Vec::new(),
            });
        }
    }

    pub fn node_key(&mut self, kind: ComposerNodeKind) -> ComposerNode {
        ComposerNode {
            key: self.allocate_key(),
            kind,
        }
    }

    pub fn append_block(&mut self, children: Vec<ComposerNode>) -> NodeKey {
        let key = self.allocate_key();
        self.blocks.push(ComposerBlock { key, children });
        key
    }

    pub fn clear(&mut self) {
        self.blocks.clear();
        self.ensure_block();
    }

    pub fn find_node(&self, key: NodeKey) -> Option<&ComposerNode> {
        self.blocks
            .iter()
            .flat_map(|block| block.children.iter())
            .find(|node| node.key == key)
    }

    pub fn find_node_mut(&mut self, key: NodeKey) -> Option<&mut ComposerNode> {
        self.blocks
            .iter_mut()
            .flat_map(|block| block.children.iter_mut())
            .find(|node| node.key == key)
    }

    /// Keep command chips on the leading seat. A chip anywhere but the first
    /// child of the first block becomes its literal token, releasing its claim.
    pub fn normalize_command_chip_seat(&mut self) {
        let mut replacements = Vec::new();
        for (block_index, block) in self.blocks.iter().enumerate() {
            for (child_index, child) in block.children.iter().enumerate() {
                if let ComposerNodeKind::CommandChip(chip) = &child.kind
                    && (block_index != 0 || child_index != 0)
                {
                    replacements.push((block_index, child_index, chip.text_content()));
                }
            }
        }
        for (block_index, child_index, text) in replacements {
            let key = self.allocate_key();
            if let Some(block) = self.blocks.get_mut(block_index)
                && let Some(node) = block.children.get_mut(child_index)
            {
                *node = ComposerNode {
                    key,
                    kind: ComposerNodeKind::Text(ComposerText::new(text)),
                };
            }
        }
    }

    /// Import the Lexical-compatible editor-state JSON shape. Command chips
    /// deliberately import as plain token text because their submit closure
    /// has no durable representation, exactly as the oracle.
    pub fn import_json(value: &Value) -> Result<Self, dsh_prelude::serde_json::Error> {
        let mut document = Self::new();
        document.blocks.clear();
        let Some(blocks) = value
            .get("root")
            .and_then(|root| root.get("children"))
            .and_then(Value::as_array)
        else {
            document.ensure_block();
            return Ok(document);
        };
        for block in blocks {
            let mut children = Vec::new();
            if let Some(nodes) = block.get("children").and_then(Value::as_array) {
                for child in nodes {
                    let kind = match child.get("type").and_then(Value::as_str) {
                        Some("text") => {
                            let text = child.get("text").and_then(Value::as_str).unwrap_or("");
                            let mut node = ComposerText::new(text);
                            node.format =
                                child.get("format").and_then(Value::as_u64).unwrap_or(0) as u32;
                            node.detail =
                                child.get("detail").and_then(Value::as_u64).unwrap_or(0) as u32;
                            node.mode = child
                                .get("mode")
                                .and_then(Value::as_str)
                                .unwrap_or("normal")
                                .to_owned();
                            node.style = child
                                .get("style")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_owned();
                            Some(ComposerNodeKind::Text(node))
                        }
                        Some("composer-text-ref") => {
                            let serialized: SerializedTextRefNode =
                                dsh_prelude::serde_json::from_value(child.clone())?;
                            Some(ComposerNodeKind::TextRef(TextRefNode::import_json(
                                &serialized,
                            )))
                        }
                        Some("linebreak") => Some(ComposerNodeKind::LineBreak),
                        Some("reference-chip") => {
                            let serialized: SerializedReferenceChipNode =
                                dsh_prelude::serde_json::from_value(child.clone())?;
                            Some(ComposerNodeKind::ReferenceChip(
                                ReferenceChipNode::import_json(&serialized),
                            ))
                        }
                        Some("command-chip") => {
                            let serialized: SerializedCommandChipNode =
                                dsh_prelude::serde_json::from_value(child.clone())?;
                            Some(ComposerNodeKind::Text(ComposerText::new(
                                CommandChipNode::import_text(&serialized),
                            )))
                        }
                        Some("quote") => {
                            let serialized: SerializedQuoteNode =
                                dsh_prelude::serde_json::from_value(child.clone())?;
                            Some(ComposerNodeKind::Quote(QuoteNode::import_json(&serialized)))
                        }
                        _ => None,
                    };
                    if let Some(kind) = kind {
                        children.push(document.node_key(kind));
                    }
                }
            }
            document.append_block(children);
        }
        document.ensure_block();
        Ok(document)
    }

    /// Export the Lexical-compatible editor-state JSON shape.
    pub fn export_json(&self) -> Value {
        json!({
            "root": {
                "type": "root",
                "version": 1,
                "direction": null,
                "format": "",
                "indent": 0,
                "children": self.blocks.iter().map(|block| json!({
                    "type": "paragraph",
                    "version": 1,
                    "direction": null,
                    "format": "",
                    "indent": 0,
                    "children": block.children.iter().map(ComposerNode::export_json).collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
            }
        })
    }
}
