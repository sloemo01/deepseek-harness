//! DeepSeek `GET /models` listing: authenticated request and per-entry decoding.

use std::collections::{BTreeMap, HashSet};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio_util::sync::CancellationToken;
use unicode_segmentation::UnicodeSegmentation;

use dsh_llm_llm::units::u085a::{
    LlmError, LlmModelBadge, LlmModelBadgeTone, LocalizedText, ModelModality,
};

pub const MAX_BADGE_TEXT_LENGTH: usize = 12;
pub const LISTING_TIMEOUT: &str = "MODEL_LISTING_TIMEOUT";
pub const APP_PRODUCT: &str = "deepseek-harness";

fn deepseek_attribution_user_agent() -> String {
    // The TypeScript oracle reads the harness package version (0.2.3-alpha.2);
    // the migration crate's placeholder Rust version is not provider-facing identity.
    let base = "deepseek-harness/0.2.3-alpha.2 (+https://github.com/deepseek-ai/deepseek-harness)";
    match std::env::var("DSH_USER_AGENT_SUFFIX")
        .ok()
        .filter(|value| !value.is_empty())
    {
        Some(suffix) if dsh_llm_llm::units::u085a::valid_product_token(&suffix) => {
            format!("{base} {suffix}")
        }
        _ => base.into(),
    }
}

/// The listing endpoint of a Messages root: `/models` at its origin.
pub fn model_listing_url(base_url: &str) -> String {
    let mut origin = url::Url::parse(base_url).expect("validated DeepSeek baseURL must be a URL");
    // `new URL('/models', new URL(baseURL).origin)` strips userinfo, credentials,
    // query, fragment, and every path segment while retaining normalized host/port form.
    let _ = origin.set_username("");
    let _ = origin.set_password(None);
    origin.set_query(None);
    origin.set_fragment(None);
    origin.set_path("/models");
    origin.into()
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind")]
pub enum ClientRequirement {
    #[serde(rename = "none")]
    None,
    #[serde(rename = "min-version")]
    MinVersion { version: String },
    #[serde(rename = "invalid")]
    Invalid,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ListedFacts {
    #[serde(rename = "inputModalities")]
    pub input_modalities: Vec<ModelModality>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "contextWindow")]
    pub context_window: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "maxOutputTokens")]
    pub max_output_tokens: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "systemPromptUpdate")]
    pub system_prompt_update: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "toolUpdate")]
    pub tool_update: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum ListedBadge {
    Badge { kind: String, badge: LlmModelBadge },
    Invalid { kind: String, reason: String },
}

impl ListedBadge {
    pub fn badge(badge: LlmModelBadge) -> Self {
        Self::Badge {
            kind: "badge".into(),
            badge,
        }
    }
    pub fn invalid(reason: impl Into<String>) -> Self {
        Self::Invalid {
            kind: "invalid".into(),
            reason: reason.into(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(untagged)]
pub enum ListedCapabilities {
    Usable { usable: bool, facts: ListedFacts },
    Unusable { usable: bool, reason: String },
}

impl ListedCapabilities {
    pub fn usable(facts: ListedFacts) -> Self {
        Self::Usable {
            usable: true,
            facts,
        }
    }
    pub fn unusable(reason: impl Into<String>) -> Self {
        Self::Unusable {
            usable: false,
            reason: reason.into(),
        }
    }
    pub fn is_usable(&self) -> bool {
        matches!(self, Self::Usable { .. })
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ListingEntry {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    pub requirement: ClientRequirement,
    pub capabilities: ListedCapabilities,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub badge: Option<ListedBadge>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ModelListing {
    pub entries: Vec<ListingEntry>,
    pub skipped: usize,
}

fn fields_of(value: &Value) -> Option<&serde_json::Map<String, Value>> {
    value.as_object()
}

fn known_modalities(value: &Value) -> Option<Vec<ModelModality>> {
    let listed = value.as_array()?;
    let mut out = Vec::new();
    for modality in [ModelModality::Text, ModelModality::Image] {
        if listed
            .iter()
            .any(|candidate| candidate.as_str() == Some(modality.as_str()))
        {
            out.push(modality);
        }
    }
    out.sort_by_key(|modality| {
        listed
            .iter()
            .position(|candidate| candidate.as_str() == Some(modality.as_str()))
            .unwrap_or(usize::MAX)
    });
    Some(out)
}

/// A declared capacity: `None` absent, `Some(None)` invalid, `Some(Some(_))` valid.
fn capacity(value: Option<&Value>) -> Option<Option<u64>> {
    let value = value?;
    const MAX_SAFE: u64 = 9_007_199_254_740_991;
    let integer = value.as_u64().or_else(|| {
        value.as_f64().and_then(|number| {
            (number.is_finite()
                && number.fract() == 0.0
                && number >= 0.0
                && number <= MAX_SAFE as f64)
                .then_some(number as u64)
        })
    });
    Some(
        match integer.filter(|number| *number > 0 && *number <= MAX_SAFE) {
            Some(number) => Some(number),
            _ => None,
        },
    )
}

fn requirement_of(entry: &serde_json::Map<String, Value>) -> ClientRequirement {
    let Some(raw) = entry.get("client_requirements") else {
        return ClientRequirement::None;
    };
    let Some(requirements) = fields_of(raw) else {
        return ClientRequirement::Invalid;
    };
    let Some(declared) = requirements.get(APP_PRODUCT) else {
        return ClientRequirement::None;
    };
    let Some(own) = fields_of(declared) else {
        return ClientRequirement::Invalid;
    };
    let Some(min_version) = own.get("min_version") else {
        return ClientRequirement::None;
    };
    match min_version.as_str().filter(|version| !version.is_empty()) {
        Some(version) => ClientRequirement::MinVersion {
            version: version.into(),
        },
        None => ClientRequirement::Invalid,
    }
}

fn is_bidi_control(c: char) -> bool {
    matches!(
        c as u32,
        0x061C | 0x200E | 0x200F | 0x202A..=0x202E | 0x2066..=0x2069
    )
}

fn unreadable_badge_character(c: char) -> bool {
    c.is_control() || matches!(c as u32, 0x2028 | 0x2029) || is_bidi_control(c)
}

fn default_ignorable(c: char) -> bool {
    matches!(
        c as u32,
        0x00AD
            | 0x034F
            | 0x061C
            | 0x115F..=0x1160
            | 0x17B4..=0x17B5
            | 0x180B..=0x180F
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x206F
            | 0x3164
            | 0xFE00..=0xFE0F
            | 0xFEFF
            | 0xFFA0
            | 0xFFF0..=0xFFF8
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0000..=0xE0FFF
    )
}

fn visible_badge_character(text: &str) -> bool {
    text.chars()
        .any(|c| !c.is_whitespace() && !default_ignorable(c))
}

/// Trimmed one-line visible badge text of at most twelve user-perceived characters.
fn badge_text(value: &Value) -> Option<String> {
    let raw = value.as_str()?;
    if raw.chars().any(unreadable_badge_character) {
        return None;
    }
    let text = raw.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    if text.graphemes(true).count() <= MAX_BADGE_TEXT_LENGTH && visible_badge_character(text) {
        Some(text.into())
    } else {
        None
    }
}

fn valid_language_id(language: &str) -> bool {
    Regex::new(r"^[a-z]{2,8}(?:-[a-z0-9]{1,8})*$")
        .expect("static language regex")
        .is_match(language)
}

/// A literal badge text, or translations keyed by lowercase language id including English.
fn localized_badge_text(value: &Value) -> Option<LocalizedText> {
    if value.is_string() {
        return badge_text(value).map(LocalizedText::Literal);
    }
    let variants = fields_of(value)?;
    let mut texts = BTreeMap::new();
    for (language, variant) in variants {
        let text = badge_text(variant)?;
        if !valid_language_id(language) {
            return None;
        }
        texts.insert(language.clone(), text);
    }
    if !texts.contains_key("en") {
        return None;
    }
    Some(LocalizedText::Map(texts))
}

/// Optional object field: `None` absent/null, `Some(None)` malformed, `Some(Some(_))` object.
fn optional_fields<'a>(
    value: Option<&'a Value>,
) -> Option<Option<&'a serde_json::Map<String, Value>>> {
    match value {
        None | Some(Value::Null) => None,
        Some(value) => Some(value.as_object()),
    }
}

fn own_metadata() -> String {
    format!("client_metadata[\"{APP_PRODUCT}\"]")
}

fn badge_of(entry: &serde_json::Map<String, Value>) -> Option<ListedBadge> {
    let metadata = optional_fields(entry.get("client_metadata"));
    if matches!(metadata, Some(None)) {
        return Some(ListedBadge::invalid("client_metadata is not an object"));
    }
    let metadata = metadata.flatten();
    let own = optional_fields(metadata.and_then(|fields| fields.get(APP_PRODUCT)));
    if matches!(own, Some(None)) {
        return Some(ListedBadge::invalid(format!(
            "{} is not an object",
            own_metadata()
        )));
    }
    let own = own.flatten();
    let declared = optional_fields(own.and_then(|fields| fields.get("badge")));
    if matches!(declared, Some(None)) {
        return Some(ListedBadge::invalid(format!(
            "{}.badge is not an object",
            own_metadata()
        )));
    }
    let declared = declared.flatten()?;
    let text = localized_badge_text(declared.get("text").unwrap_or(&Value::Null));
    let Some(text) = text else {
        return Some(ListedBadge::invalid(format!(
            "{}.badge.text is not a string or an object of lowercase language ids including \"en\", each text 1 to {MAX_BADGE_TEXT_LENGTH} characters on one line",
            own_metadata()
        )));
    };
    let tone = match declared.get("tone").and_then(Value::as_str) {
        Some("info") => LlmModelBadgeTone::Info,
        Some("success") => LlmModelBadgeTone::Success,
        Some("warning") => LlmModelBadgeTone::Warning,
        _ => LlmModelBadgeTone::Neutral,
    };
    Some(ListedBadge::badge(LlmModelBadge { text, tone }))
}

fn capabilities_of(entry: &serde_json::Map<String, Value>) -> ListedCapabilities {
    let messages = entry
        .get("api_capabilities")
        .and_then(Value::as_object)
        .and_then(|capabilities| capabilities.get("anthropic_messages"))
        .and_then(Value::as_object);
    let Some(messages) = messages else {
        return ListedCapabilities::unusable("declares no api_capabilities.anthropic_messages");
    };
    let outputs = match entry.get("output_modalities") {
        None => Some(vec![ModelModality::Text]),
        Some(value) => known_modalities(value),
    };
    if !outputs.is_some_and(|outputs| outputs.contains(&ModelModality::Text)) {
        return ListedCapabilities::unusable("declares no text output");
    }
    let inputs = match entry.get("input_modalities") {
        None => Some(vec![ModelModality::Text]),
        Some(value) => known_modalities(value),
    };
    if inputs.as_ref().is_none_or(Vec::is_empty) {
        return ListedCapabilities::unusable(
            "declares no input modality DeepSeek Harness supports",
        );
    }
    let context_window = capacity(entry.get("context_window"));
    let max_output_tokens = capacity(entry.get("max_output_tokens"));
    if matches!(context_window, Some(None)) || matches!(max_output_tokens, Some(None)) {
        return ListedCapabilities::unusable(
            "declares an invalid context_window or max_output_tokens",
        );
    }
    let prompt_update = messages
        .get("system_prompt_update")
        .filter(|v| !v.is_null());
    let tool_update = messages.get("tool_update").filter(|v| !v.is_null());
    let mut facts = ListedFacts {
        input_modalities: inputs.expect("validated above"),
        ..ListedFacts::default()
    };
    if let Some(Some(value)) = context_window {
        facts.context_window = Some(value);
    }
    if let Some(Some(value)) = max_output_tokens {
        facts.max_output_tokens = Some(value);
    }
    if let Some(value) = prompt_update {
        facts.system_prompt_update = Some(
            if value.as_str() == Some("in-history") {
                "in-history"
            } else {
                "leading-only"
            }
            .into(),
        );
    }
    if let Some(value) = tool_update {
        facts.tool_update = Some(
            match value.as_str() {
                Some("in-history") => "in-history",
                Some("addition-only") => "addition-only",
                _ => "leading-only",
            }
            .into(),
        );
    }
    ListedCapabilities::usable(facts)
}

/// Decode one `/models` body entry by entry.
pub fn parse_model_listing(body: &Value) -> Result<ModelListing, LlmError> {
    let Some(data) = fields_of(body)
        .and_then(|fields| fields.get("data"))
        .and_then(Value::as_array)
    else {
        return Err(LlmError::new(
            "DeepSeek model listing has no \"data\" array",
            "INVALID_RESPONSE",
        ));
    };
    let mut entries = Vec::new();
    let mut seen = HashSet::new();
    for row in data {
        let Some(entry) = fields_of(row) else {
            continue;
        };
        let Some(id) = entry
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        if !seen.insert(id.to_owned()) {
            continue;
        }
        entries.push(ListingEntry {
            id: id.into(),
            name: entry
                .get("name")
                .and_then(Value::as_str)
                .filter(|name| !name.is_empty())
                .map(str::to_owned),
            requirement: requirement_of(entry),
            capabilities: capabilities_of(entry),
            badge: badge_of(entry),
        });
    }
    if entries.is_empty() {
        return Err(LlmError::new(
            "DeepSeek model listing contains no model entry",
            "INVALID_RESPONSE",
        ));
    }
    Ok(ModelListing {
        skipped: data.len() - entries.len(),
        entries,
    })
}

fn http_error(url: &str, status: reqwest::StatusCode) -> LlmError {
    LlmError::new(
        format!("{url} answered HTTP {status}"),
        format!("HTTP_{}", status.as_u16()),
    )
    .status(status.as_u16())
}

/// Request and decode one model listing. Redirects fail so credentials never leave
/// the requested origin. `timeout_ms` is the deadline represented by the TypeScript
/// timeout signal; `signal` is caller cancellation.
pub async fn request_model_listing(
    url: &str,
    headers: &BTreeMap<String, String>,
    signal: Option<CancellationToken>,
    timeout_ms: Option<u64>,
) -> Result<ModelListing, LlmError> {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|error| {
            LlmError::new(format!("could not reach {url}"), "TRANSPORT")
                .with_cause(error.to_string())
        })?;
    let mut request = client
        .get(url)
        .header(
            reqwest::header::USER_AGENT,
            deepseek_attribution_user_agent(),
        )
        .header(reqwest::header::ACCEPT, "application/json");
    for (name, value) in headers {
        let (Ok(name), Ok(value)) = (
            reqwest::header::HeaderName::try_from(name.as_str()),
            reqwest::header::HeaderValue::from_str(value),
        ) else {
            return Err(LlmError::new(format!("could not reach {url}"), "TRANSPORT")
                .with_cause("invalid credential header".into()));
        };
        request = request.header(name, value);
    }
    let exchange = async {
        let response = request.send().await?;
        let status = response.status();
        let text = response.text().await?;
        Ok::<(reqwest::StatusCode, String), reqwest::Error>((status, text))
    };
    let cancellable = async {
        if let Some(token) = signal.clone() {
            tokio::select! {
                _ = token.cancelled() => None,
                outcome = exchange => Some(outcome),
            }
        } else {
            Some(exchange.await)
        }
    };
    let outcome = if let Some(timeout_ms) = timeout_ms {
        match tokio::time::timeout(std::time::Duration::from_millis(timeout_ms), cancellable).await
        {
            Ok(outcome) => outcome,
            Err(_) => {
                return Err(LlmError::new(
                    format!(
                        "DeepSeek model listing request to {url} timed out after {timeout_ms} ms"
                    ),
                    "TIMEOUT",
                ));
            }
        }
    } else {
        cancellable.await
    };
    let Some(outcome) = outcome else {
        return Err(LlmError::new(
            format!("DeepSeek model listing request to {url} was aborted"),
            "ABORTED",
        ));
    };
    let (status, text) = match outcome {
        Ok((status, text)) => (status, text),
        Err(error) => {
            return Err(LlmError::new(format!("could not reach {url}"), "TRANSPORT")
                .with_cause(error.to_string()));
        }
    };
    if status.is_redirection() {
        return Err(LlmError::new(format!("could not reach {url}"), "TRANSPORT"));
    }
    if !status.is_success() {
        return Err(http_error(url, status));
    }
    let body: Value = serde_json::from_str(&text).map_err(|error| {
        LlmError::new(
            format!("{url} did not answer with JSON"),
            "INVALID_RESPONSE",
        )
        .with_cause(error.to_string())
    })?;
    parse_model_listing(&body)
}

/// Deadline-aware wrapper used by the cache: maps elapsed time to the exact
/// `TIMEOUT` failure while preserving transport/HTTP failures.
pub async fn request_model_listing_with_timeout(
    url: &str,
    headers: &BTreeMap<String, String>,
    signal: Option<CancellationToken>,
    timeout_ms: u64,
) -> Result<ModelListing, LlmError> {
    match tokio::time::timeout(
        std::time::Duration::from_millis(timeout_ms),
        request_model_listing(url, headers, signal, Some(timeout_ms)),
    )
    .await
    {
        Ok(result) => result,
        Err(_) => Err(LlmError::new(
            format!("DeepSeek model listing request to {url} timed out after {timeout_ms} ms"),
            "TIMEOUT",
        )),
    }
}

trait WithCause {
    fn with_cause(self, cause: String) -> Self;
}
impl WithCause for LlmError {
    fn with_cause(mut self, cause: String) -> Self {
        self.cause = Some(cause);
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn listing_url_uses_origin() {
        assert_eq!(
            model_listing_url("https://user@example.com:8443/deep/v1?x=1"),
            "https://example.com:8443/models"
        );
    }

    #[test]
    fn parses_service_listing_shape() {
        let body = json!({"data": [{
            "id":"deepseek-flash","name":"DeepSeek-V4.1-Flash",
            "context_window":1048576,"max_output_tokens":393216,
            "input_modalities":["text","image"],"output_modalities":["text"],
            "api_capabilities":{"anthropic_messages":{"system_prompt_update":"in-history","tool_update":"addition-only"}}
        }]});
        let listing = parse_model_listing(&body).unwrap();
        assert_eq!(listing.skipped, 0);
        let ListedCapabilities::Usable { facts, .. } = &listing.entries[0].capabilities else {
            panic!()
        };
        assert_eq!(
            facts.input_modalities,
            vec![ModelModality::Text, ModelModality::Image]
        );
        assert_eq!(facts.system_prompt_update.as_deref(), Some("in-history"));
        assert_eq!(facts.tool_update.as_deref(), Some("addition-only"));
    }

    #[test]
    fn skips_unusable_rows_and_rejects_empty_listing() {
        let body = json!({"data":[null,{"id":""},{"id":"a"},{"id":"a"}]});
        let listing = parse_model_listing(&body).unwrap();
        assert_eq!(listing.skipped, 3);
        assert!(parse_model_listing(&json!({"data":[]})).is_err());
    }
}
