//! Provider-neutral tool render-intent vocabulary.
//!
//! These types mirror `packages/core/tools/src/presentation.ts`. The wire shape
//! is flat TypeScript object literals (`card` plus variant fields), so the Rust
//! enums implement serialization manually while their payload structs remain
//! ordinary typed data.

use dsh_prelude::serde::{Deserialize, Serialize};
use dsh_prelude::serde_json::{Value, json};

/// Category of a tool call, used by a UI to pick an icon or treatment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "kebab-case")]
pub enum ToolCallKind {
    Read,
    Edit,
    Delete,
    Move,
    Search,
    Execute,
    Fetch,
    Other,
}

/// A file location a tool reads or modifies; `line` is 1-based.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct FileLocation {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u64>,
}

/// A single-file change a tool is about to make or has made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct FileDiff {
    pub path: String,
    pub old_text: Option<String>,
    pub new_text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct GenericCallView {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<ToolCallKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raw_input: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locations: Option<Vec<FileLocation>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct TerminalCallView {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct DiffCallView {
    pub title: String,
    pub diffs: Vec<FileDiff>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locations: Option<Vec<FileLocation>>,
}

/// Provider-neutral pending-call presentation.
#[derive(Debug, Clone, PartialEq)]
pub enum ToolCallView {
    Generic(GenericCallView),
    Terminal(TerminalCallView),
    Diff(DiffCallView),
}

impl ToolCallView {
    pub fn generic(title: impl Into<String>) -> Self {
        Self::Generic(GenericCallView {
            title: title.into(),
            ..GenericCallView::default()
        })
    }
}

fn with_card<T: Serialize>(card: &str, payload: &T) -> Value {
    let mut value = dsh_prelude::serde_json::to_value(payload).unwrap_or_else(|_| json!({}));
    if let Some(object) = value.as_object_mut() {
        object.insert("card".into(), json!(card));
    }
    value
}

fn parse_payload<T: for<'de> Deserialize<'de>>(value: Value) -> Result<T, String> {
    dsh_prelude::serde_json::from_value(value).map_err(|err| err.to_string())
}

impl Serialize for ToolCallView {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: dsh_prelude::serde::Serializer,
    {
        match self {
            Self::Generic(payload) => with_card("generic", payload),
            Self::Terminal(payload) => with_card("terminal", payload),
            Self::Diff(payload) => with_card("diff", payload),
        }
        .serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ToolCallView {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: dsh_prelude::serde::Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        let card = value
            .get("card")
            .and_then(Value::as_str)
            .unwrap_or("generic");
        match card {
            "generic" => parse_payload(value).map(Self::Generic),
            "terminal" => parse_payload(value).map(Self::Terminal),
            "diff" => parse_payload(value).map(Self::Diff),
            _ => Err(format!("unknown tool call card \"{card}\"")),
        }
        .map_err(dsh_prelude::serde::de::Error::custom)
    }
}

/// One numbered line of a file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ReadFileLine {
    pub number: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct GenericResultView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct TerminalResultView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct DiffResultView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub diffs: Vec<FileDiff>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SearchLineMatch {
    pub line_number: u64,
    pub line: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SearchFileMatches {
    pub path: String,
    pub matches: Vec<SearchLineMatch>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SearchMatchesResultView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub files: Vec<SearchFileMatches>,
    pub truncated: bool,
    pub total: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct SearchPathsResultView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub paths: Vec<String>,
    pub truncated: bool,
    pub total: u64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum SearchResultView {
    Matches(SearchMatchesResultView),
    Paths(SearchPathsResultView),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct ReadResultView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub path: String,
    pub offset: u64,
    pub lines: Vec<ReadFileLine>,
    pub total_lines: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WebSource {
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub published_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WebSearchResultView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub sources: Vec<WebSource>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<String>,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct WebFetchResultView {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub url: String,
    pub status_code: u16,
    pub truncated: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum WebResultView {
    Search(WebSearchResultView),
    Fetch(WebFetchResultView),
}

/// Completed-state tool presentation.
#[derive(Debug, Clone, PartialEq)]
pub enum ToolResultView {
    Generic(GenericResultView),
    Terminal(TerminalResultView),
    Diff(DiffResultView),
    Search(SearchResultView),
    Read(ReadResultView),
    Web(WebResultView),
}

fn serialize_result(value: &ToolResultView) -> Value {
    let mut out = match value {
        ToolResultView::Generic(payload) => with_card("generic", payload),
        ToolResultView::Terminal(payload) => with_card("terminal", payload),
        ToolResultView::Diff(payload) => with_card("diff", payload),
        ToolResultView::Read(payload) => with_card("read", payload),
        ToolResultView::Search(SearchResultView::Matches(payload)) => {
            let mut value = with_card("search", payload);
            value["shape"] = json!("matches");
            value
        }
        ToolResultView::Search(SearchResultView::Paths(payload)) => {
            let mut value = with_card("search", payload);
            value["shape"] = json!("paths");
            value
        }
        ToolResultView::Web(WebResultView::Search(payload)) => {
            let mut value = with_card("web", payload);
            value["kind"] = json!("search");
            value
        }
        ToolResultView::Web(WebResultView::Fetch(payload)) => {
            let mut value = with_card("web", payload);
            value["kind"] = json!("fetch");
            value
        }
    };
    if let Some(object) = out.as_object_mut() {
        // Put the discriminant first in the emitted object when the map preserves order.
        let card = object.remove("card");
        if let Some(card) = card {
            let mut replacement = dsh_prelude::serde_json::Map::new();
            replacement.insert("card".into(), card);
            for (key, value) in object.iter() {
                replacement.insert(key.clone(), value.clone());
            }
            *object = replacement;
        }
    }
    out
}

impl Serialize for ToolResultView {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: dsh_prelude::serde::Serializer,
    {
        serialize_result(self).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for ToolResultView {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: dsh_prelude::serde::Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        let card = value
            .get("card")
            .and_then(Value::as_str)
            .unwrap_or("generic");
        match card {
            "generic" => parse_payload(value).map(Self::Generic),
            "terminal" => parse_payload(value).map(Self::Terminal),
            "diff" => parse_payload(value).map(Self::Diff),
            "read" => parse_payload(value).map(Self::Read),
            "search" => match value.get("shape").and_then(Value::as_str) {
                Some("matches") => parse_payload(value)
                    .map(SearchResultView::Matches)
                    .map(Self::Search),
                Some("paths") => parse_payload(value)
                    .map(SearchResultView::Paths)
                    .map(Self::Search),
                other => Err(format!("unknown search result shape {other:?}")),
            },
            "web" => match value.get("kind").and_then(Value::as_str) {
                Some("search") => parse_payload(value)
                    .map(WebResultView::Search)
                    .map(Self::Web),
                Some("fetch") => parse_payload(value)
                    .map(WebResultView::Fetch)
                    .map(Self::Web),
                other => Err(format!("unknown web result kind {other:?}")),
            },
            _ => Err(format!("unknown tool result card \"{card}\"")),
        }
        .map_err(dsh_prelude::serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn result_views_round_trip_flat_tagged_wire_shapes() {
        let view = ToolResultView::Search(SearchResultView::Matches(SearchMatchesResultView {
            title: Some("Search".into()),
            files: vec![SearchFileMatches {
                path: "src/a.ts".into(),
                matches: vec![SearchLineMatch {
                    line_number: 4,
                    line: "hit".into(),
                }],
            }],
            truncated: true,
            total: 12,
        }));
        let wire = dsh_prelude::serde_json::to_value(&view).unwrap();
        assert_eq!(wire["card"], "search");
        assert_eq!(wire["shape"], "matches");
        assert_eq!(wire["files"][0]["matches"][0]["lineNumber"], 4);
        let back: ToolResultView = dsh_prelude::serde_json::from_value(wire).unwrap();
        assert_eq!(back, view);

        let call = ToolCallView::Terminal(TerminalCallView {
            title: "cargo test".into(),
            description: None,
            cwd: Some("crates/core".into()),
        });
        let wire = dsh_prelude::serde_json::to_value(&call).unwrap();
        assert_eq!(wire["card"], "terminal");
        let back: ToolCallView = dsh_prelude::serde_json::from_value(wire).unwrap();
        assert_eq!(back, call);
    }
}
