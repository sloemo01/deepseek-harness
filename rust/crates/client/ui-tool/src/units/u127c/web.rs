//! Pure web-card derivation from raw web result metadata.

use serde_json::Value;
use url::Url;

use crate::units::u127a::{self, ToolCallBlock};

/// One web source reference in a search card.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WebSource {
    /// Source URL.
    pub url: String,
    /// Optional source title.
    pub title: Option<String>,
    /// Optional snippet.
    pub snippet: Option<String>,
    /// Optional publication time.
    pub published_at: Option<String>,
}

/// Web-card data owned by the presenter.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum WebCardModel {
    /// Search result card.
    Search {
        /// Optional synthesized answer.
        answer: Option<String>,
        /// Sources.
        sources: Vec<WebSource>,
        /// Truncation marker.
        truncated: bool,
    },
    /// Fetch result card.
    Fetch {
        /// Final fetched URL.
        url: String,
        /// HTTP status code.
        status_code: i64,
        /// Truncation marker.
        truncated: bool,
    },
}

fn valid_web_call(block: &ToolCallBlock) -> Option<&'static str> {
    let call = u127a::parsed_tool_call(block)?;
    if call.name == "web_search" {
        let queries = call.args.get("queries")?.as_array()?;
        if queries.is_empty() {
            return None;
        }
        return queries
            .iter()
            .all(|query| query.as_str().is_some_and(|query| !query.trim().is_empty()))
            .then_some("web_search");
    }
    if call.name == "web_fetch" {
        return call
            .args
            .get("url")
            .and_then(Value::as_str)
            .is_some_and(|url| !url.trim().is_empty())
            .then_some("web_fetch");
    }
    None
}

fn optional_string(object: &serde_json::Map<String, Value>, key: &str) -> Option<Option<String>> {
    match object.get(key) {
        None => Some(None),
        Some(Value::String(value)) => Some(Some(value.clone())),
        _ => None,
    }
}

fn web_sources(value: Option<&Value>) -> Option<Vec<WebSource>> {
    let values = value?.as_array()?;
    let mut sources = Vec::new();
    for value in values {
        let object = value.as_object()?;
        let url = object.get("url")?.as_str()?;
        sources.push(WebSource {
            url: url.to_string(),
            title: optional_string(object, "title")?,
            snippet: optional_string(object, "snippet")?,
            published_at: optional_string(object, "publishedAt")?,
        });
    }
    Some(sources)
}

/// Derive a settled root web-search or web-fetch card from persisted metadata.
pub fn web_card_model(block: &ToolCallBlock) -> Option<WebCardModel> {
    if block.parent_call_id().is_some() || !block.is_result() {
        return None;
    }
    let ToolCallBlock::Result(result) = block else {
        return None;
    };
    if result.is_error {
        return None;
    }
    let tool = valid_web_call(block)?;
    let meta = result.meta.as_ref()?.as_object()?;
    let truncated = meta.get("truncated")?.as_bool()?;
    if tool == "web_search" {
        let answer = match meta.get("answer") {
            None => None,
            Some(Value::String(answer)) => Some(answer.clone()),
            _ => return None,
        };
        return Some(WebCardModel::Search {
            answer,
            sources: web_sources(meta.get("sources"))?,
            truncated,
        });
    }
    let url = meta.get("url")?.as_str()?;
    let status_code = meta.get("statusCode")?.as_i64()?;
    Some(WebCardModel::Fetch {
        url: url.to_string(),
        status_code,
        truncated,
    })
}

/// Read the openable http(s) URL of a web_fetch call from its arguments.
pub fn web_fetch_href(block: &ToolCallBlock) -> Option<String> {
    let call = u127a::parsed_tool_call(block)?;
    if call.name != "web_fetch" {
        return None;
    }
    let url = call.args.get("url")?.as_str()?;
    let parsed = Url::parse(url).ok()?;
    matches!(parsed.scheme(), "http" | "https").then(|| url.to_string())
}

#[cfg(test)]
mod tests {
    use crate::units::u127a::{ContentBlock, ToolArgs, ToolCallHead, ToolResultNode};

    use super::*;

    fn web_result(name: &str, raw: &str, meta: Value) -> ToolCallBlock {
        ToolCallBlock::Result(ToolResultNode {
            seq: 1,
            time: 2,
            call_id: "c".into(),
            parent_call_id: None,
            name: name.into(),
            args: ToolArgs::from_text(raw),
            call: Some(ToolCallHead {
                name: name.into(),
                args_raw: raw.into(),
            }),
            call_time: None,
            content: vec![ContentBlock::Text { text: "ok".into() }],
            is_error: false,
            error: None,
            meta: Some(meta),
            sub_calls: Vec::new(),
        })
    }

    #[test]
    fn validates_search_metadata() {
        let block = web_result(
            "web_search",
            r#"{"queries":["rust"]}"#,
            serde_json::json!({
                "truncated": false,
                "answer": "answer",
                "sources": [{"url":"https://example.com","title":"Example"}]
            }),
        );
        let Some(WebCardModel::Search { sources, .. }) = web_card_model(&block) else {
            panic!("search card");
        };
        assert_eq!(sources[0].title.as_deref(), Some("Example"));
    }

    #[test]
    fn reads_only_http_fetch_hrefs() {
        let block = web_result(
            "web_fetch",
            r#"{"url":"https://example.com/a"}"#,
            serde_json::json!({"truncated":false,"url":"https://example.com/a","statusCode":200}),
        );
        assert_eq!(
            web_fetch_href(&block).as_deref(),
            Some("https://example.com/a")
        );
        let file = web_result(
            "web_fetch",
            r#"{"url":"file:///tmp/a"}"#,
            serde_json::json!({"truncated":false,"url":"file:///tmp/a","statusCode":200}),
        );
        assert_eq!(web_fetch_href(&file), None);
    }
}
