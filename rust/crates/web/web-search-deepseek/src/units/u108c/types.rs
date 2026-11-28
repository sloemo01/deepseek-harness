//! Provider-private wire types for DeepSeek's Anthropic-compatible Messages API.

use dsh_prelude::serde::{Deserialize, Serialize};

/// A `web_search_result` item inside a `web_search_tool_result` block.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WebSearchResultItem {
    #[serde(rename = "type")]
    pub kind: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Provider-supplied page age/recency string (mapped to `publishedAt`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_age: Option<String>,
    /// Excerpt of the page, when the endpoint returns one with the item.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub snippet: Option<String>,
}

/// A `web_search_tool_result` content block: the citeable result shape.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct WebSearchToolResultBlock {
    #[serde(rename = "type")]
    pub kind: WebSearchToolResultKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Vec<WebSearchResultItem>>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub enum WebSearchToolResultKind {
    #[serde(rename = "web_search_tool_result")]
    WebSearchToolResult,
}

/// One citation location inside a `text` block (the snippet source).
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct CitationLocation {
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cited_text: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub enum TextKind {
    #[serde(rename = "text")]
    Text,
}

/// A `text` content block: the model's prose plus per-URL citations.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct TextBlock {
    #[serde(rename = "type")]
    pub kind: TextKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub citations: Option<Vec<CitationLocation>>,
}

/// A content block this provider does not consume.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct OtherContentBlock {
    #[serde(rename = "type")]
    pub kind: String,
}

/// Any content block; only `web_search_tool_result` and `text` are consumed.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde", untagged)]
pub enum ContentBlock {
    WebSearchToolResult(WebSearchToolResultBlock),
    Text(TextBlock),
    Other(OtherContentBlock),
}

/// DeepSeek's Anthropic Messages response envelope.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct AnthropicResponse {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content: Option<Vec<ContentBlock>>,
}

/// DeepSeek's error response envelope (best-effort; fields vary).
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct AnthropicError {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DeepSeekSearchMessageText {
    #[serde(rename = "type")]
    pub kind: DeepSeekSearchMessageTextKind,
    pub text: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub enum DeepSeekSearchMessageTextKind {
    #[serde(rename = "text")]
    Text,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DeepSeekSearchMessage {
    pub role: DeepSeekSearchMessageRole,
    pub content: Vec<DeepSeekSearchMessageText>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub enum DeepSeekSearchMessageRole {
    #[serde(rename = "user")]
    User,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DeepSeekSearchTool {
    #[serde(rename = "type")]
    pub kind: DeepSeekSearchToolKind,
    pub name: DeepSeekSearchToolName,
    pub max_uses: usize,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub enum DeepSeekSearchToolKind {
    #[serde(rename = "web_search_20250305")]
    WebSearch20250305,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub enum DeepSeekSearchToolName {
    #[serde(rename = "web_search")]
    WebSearch,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DeepSeekSearchThinking {
    #[serde(rename = "type")]
    pub kind: DeepSeekSearchThinkingKind,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub enum DeepSeekSearchThinkingKind {
    #[serde(rename = "disabled")]
    Disabled,
}

/// Exact JSON body sent to the provider.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde")]
pub struct DeepSeekSearchRequestBody {
    pub model: String,
    pub max_tokens: usize,
    pub messages: Vec<DeepSeekSearchMessage>,
    pub tools: Vec<DeepSeekSearchTool>,
    /// Thinking mode for the auxiliary turn. The provider always sends `disabled`.
    pub thinking: DeepSeekSearchThinking,
}

/// Exact secret-free DeepSeek Messages request recorded immediately before one
/// auxiliary search dispatch.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(crate = "dsh_prelude::serde", rename_all = "camelCase")]
pub struct DeepSeekSearchLlmRequest {
    /// Fully resolved Messages endpoint.
    pub endpoint: String,
    /// `anthropic-version` header value.
    pub api_version: String,
    /// Exact JSON body sent to the provider.
    pub body: DeepSeekSearchRequestBody,
}

impl DeepSeekSearchMessageRole {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
        }
    }
}

impl DeepSeekSearchMessageTextKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
        }
    }
}

impl DeepSeekSearchToolKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WebSearch20250305 => "web_search_20250305",
        }
    }
}

impl DeepSeekSearchToolName {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::WebSearch => "web_search",
        }
    }
}

impl DeepSeekSearchThinkingKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
        }
    }
}

impl DeepSeekSearchRequestBody {
    /// Serialize to the exact JSON object shape sent on the wire.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("DeepSeek search request bodies contain only JSON values")
    }
}

impl DeepSeekSearchLlmRequest {
    /// Serialize to the exact secret-free session-event shape.
    pub fn to_json(&self) -> serde_json::Value {
        serde_json::to_value(self)
            .expect("DeepSeek search request records contain only JSON values")
    }
}
