//! Editor-facing ranges, reference projections, and composer keyboard vocabulary.
//!
//! This is the native Rust form of `contract/draft-editor.ts`. Coordinates are
//! UTF-16 code units, matching the browser editor and the persisted draft
//! format; helpers in [`crate::units::u117a::draft`] convert them safely for
//! Rust strings.

use dsh_prelude::serde::{Deserialize, Serialize};

/// Pick-time draft span guarded by the input revision.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenSpan {
    pub start: usize,
    pub end: usize,
    pub draft_rev: u64,
}

/// Visual domain glyph chosen by the owner of a structured reference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReferenceAppearance {
    Session,
    File,
    Folder,
}

/// Structured reference inserted by an input-trigger source.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReferenceInsert {
    pub source: String,
    #[serde(rename = "ref")]
    pub ref_id: String,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<ReferenceAppearance>,
    pub clipboard_text: String,
}

/// One atomic quote in clipboard-text coordinates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuoteSummary {
    pub label: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    pub body: String,
}

/// Persisted reference data without editor-runtime occurrence identity.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftReference {
    pub source: String,
    #[serde(rename = "ref")]
    pub ref_id: String,
    pub offset: usize,
    pub length: usize,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<ReferenceAppearance>,
    pub clipboard_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invalid: Option<bool>,
}

/// One atomic quote in clipboard-text coordinates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftQuote {
    pub offset: usize,
    pub length: usize,
    /// Selected text before Markdown quote prefixes are added.
    pub text: String,
    /// Readable display supplied by the inserting owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<QuoteSummary>,
}

/// Persisted command chip opening a draft.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftCommand {
    /// Claim token with its argument separator, for example `/goal `.
    pub token: String,
}

/// Editor-independent semantic draft content.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DraftSnapshot {
    pub text: String,
    pub references: Vec<DraftReference>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<DraftCommand>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quotes: Option<Vec<DraftQuote>>,
}

/// Plain initial text or an existing document with explicit references.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DraftInput {
    Text(String),
    Snapshot(DraftSnapshot),
}

/// Keyboard keys intercepted by an open trigger menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ArbitrateKey {
    Up,
    Down,
    Enter,
    Escape,
    Tab,
    TabBack,
}

/// Trigger-menu keyboard routing result.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ArbitrateOutcome {
    Consumed,
    PickHighlighted,
    Pass,
}

/// Half-open `[start, end)` selection in detect-projection coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EditSelection {
    pub start: usize,
    pub end: usize,
}

/// One reference occurrence in clipboard-text coordinates.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Occurrence {
    /// Shell-assigned stable identity, monotonic per shell.
    pub occurrence_id: u64,
    /// Owning source name (serializer routing key).
    pub source: String,
    /// Owner-scoped reference id.
    #[serde(rename = "ref")]
    pub ref_id: String,
    /// UTF-16 offset in the clipboard-text projection.
    pub offset: usize,
    /// UTF-16 length in the clipboard-text projection.
    pub length: usize,
    /// Inline display label cached when inserted.
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub appearance: Option<ReferenceAppearance>,
    /// Clipboard/persistence projection, never the model form.
    pub clipboard_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invalid: Option<bool>,
}

impl Occurrence {
    /// Remove the editor-local occurrence identity for persistence or submission.
    pub fn draft_reference(&self) -> DraftReference {
        DraftReference {
            source: self.source.clone(),
            ref_id: self.ref_id.clone(),
            offset: self.offset,
            length: self.length,
            label: self.label.clone(),
            appearance: self.appearance,
            clipboard_text: self.clipboard_text.clone(),
            invalid: self.invalid,
        }
    }
}
