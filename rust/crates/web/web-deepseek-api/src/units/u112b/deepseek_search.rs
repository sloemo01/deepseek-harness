//! DeepSeek Search API provider: one direct request per search, without an
//! auxiliary model request.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use dsh_web_web::units::u109b::{
    CancellationToken, SearchProvider, SearchRequest, SearchResult, WebError,
};
use reqwest::Client;
use serde_json::json;
use tokio::time::Instant;

use super::description::{LocalizedDescription, SEARCH_API_DESCRIPTION};
use super::search::map_search_response;
use super::transport::{
    DeepSeekWebAuth, DeepSeekWebGuidance, DeepSeekWebRequest, deepseek_web_client,
    dispatch_deepseek_web, has_deepseek_web_credential, search_aborted,
};

/// Stable id the Search API provider registers under in the search registry.
pub const DEEPSEEK_SEARCH_API_PROVIDER_ID: &str = "deepseek-search-api";
/// Default Search and Fetch API base, including its `/v1/tools` prefix.
pub const DEEPSEEK_WEB_API_BASE_URL: &str = "https://api.deepseek.com/v1/tools";
/// Default Search API result count, the service's own default.
pub const DEEPSEEK_DEFAULT_COUNT: f64 = 10.0;
/// Default Search requests started per second, the service's account-wide 5 QPS limit.
pub const DEEPSEEK_SEARCH_REQUESTS_PER_SECOND: f64 = 5.0;
/// Longest `ori_question` the Search API accepts, in Unicode scalar values.
pub const ORIGINAL_QUESTION_MAX_CHARS: usize = 128;

/// Read the user question that triggered the search; `None` or blank sends none.
pub type OriginalQuestion = Arc<dyn Fn() -> Option<String> + Send + Sync>;

/// Authentication, endpoint, and result settings snapshotted for one search.
pub struct DeepSeekSearchApiOptions {
    /// Ordered authentication sources of the search, each bound to the Search endpoint its credential is sent to.
    pub auth: DeepSeekWebAuth,
    /// Settings that endpoint failures of the search name.
    pub guidance: DeepSeekWebGuidance,
    /// Results requested per search, from 1 through 50; a smaller request bound wins.
    pub count: f64,
    /// Most Search requests this provider starts in any one-second window.
    pub requests_per_second: f64,
    /// Read the user question that triggered the search.
    pub original_question: Option<OriginalQuestion>,
}

/// Search through the DeepSeek Search API. HTTP redirects fail as
/// `WEB_PROVIDER_ERROR`; failures after dispatch name the endpoint and tell the
/// model how the user can configure it.
pub struct DeepSeekSearchApiProvider {
    resolve_options: Box<dyn Fn() -> DeepSeekSearchApiOptions + Send + Sync>,
    client: Client,
    /// Monotonic start times of requests inside the current window, oldest first.
    starts: Mutex<VecDeque<Instant>>,
}

impl DeepSeekSearchApiProvider {
    /// The localized picker description, verbatim from the TypeScript provider.
    pub const DESCRIPTION: LocalizedDescription = SEARCH_API_DESCRIPTION;

    /// Create a provider whose closure supplies the options for the NEXT
    /// search, read once at each search's entry so one search never mixes two
    /// settings sections.
    pub fn new(
        resolve_options: impl Fn() -> DeepSeekSearchApiOptions + Send + Sync + 'static,
    ) -> Result<Self, WebError> {
        Ok(Self {
            resolve_options: Box::new(resolve_options),
            client: deepseek_web_client()?,
            starts: Mutex::new(VecDeque::new()),
        })
    }

    /// Stable provider id.
    pub fn provider_id(&self) -> &'static str {
        DEEPSEEK_SEARCH_API_PROVIDER_ID
    }

    /// Localized picker description.
    pub fn description(&self) -> LocalizedDescription {
        Self::DESCRIPTION
    }

    /// Whether the next options snapshot has any source to try and positive
    /// integral numeric limits. Credential presence itself is the registry's
    /// asynchronous readiness check.
    pub fn available(&self) -> bool {
        let options = (self.resolve_options)();
        has_deepseek_web_credential(&options.auth)
            && is_positive_integer(options.count)
            && is_positive_integer(options.requests_per_second)
    }

    /// Search through the DeepSeek Search API.
    pub async fn search_api(
        &self,
        query: &str,
        max_results: Option<usize>,
        token: &CancellationToken,
    ) -> Result<SearchResult, WebError> {
        let options = (self.resolve_options)();
        let question = bounded_question(
            options
                .original_question
                .as_ref()
                .and_then(|question| question()),
        );
        let mut body = json!({
            "query": query,
            "count": js_json_number(
                options
                    .count
                    .min(max_results.map(|count| count as f64).unwrap_or(options.count)),
            ),
            "need_content": false,
        });
        if let Some(question) = question {
            body["ori_question"] = json!(question);
        }
        let mut request = DeepSeekWebRequest::new(body, options.guidance, map_search_response);
        request.wait_to_send = Some(Box::pin(
            self.wait_for_request_slot(options.requests_per_second, token),
        ));
        dispatch_deepseek_web(&self.client, &options.auth, request, token).await
    }

    /// Wait until fewer than `limit` requests started within the last second,
    /// inclusive of its first millisecond, then record this start.
    async fn wait_for_request_slot(
        &self,
        limit: f64,
        token: &CancellationToken,
    ) -> Result<(), WebError> {
        loop {
            if token.is_cancelled() {
                return Err(search_aborted());
            }
            let deadline = {
                let now = Instant::now();
                let mut starts = self.starts.lock().expect("DeepSeek search rate limit");
                while starts
                    .front()
                    .is_some_and(|oldest| now.duration_since(*oldest) > Duration::from_secs(1))
                {
                    starts.pop_front();
                }
                if starts.is_empty() || (starts.len() as f64) < limit {
                    starts.push_back(now);
                    return Ok(());
                }
                starts[0] + Duration::from_millis(1001)
            };
            tokio::select! {
                biased;
                () = token.cancelled() => return Err(search_aborted()),
                () = tokio::time::sleep_until(deadline) => {},
            }
        }
    }
}

#[async_trait]
impl SearchProvider for DeepSeekSearchApiProvider {
    fn id(&self) -> &str {
        DEEPSEEK_SEARCH_API_PROVIDER_ID
    }

    async fn search(
        &self,
        request: SearchRequest<'_>,
        cancellation: &CancellationToken,
    ) -> Result<SearchResult, WebError> {
        self.search_api(request.query, request.max_results, cancellation)
            .await
    }
}

/// Serialize a JavaScript number as `JSON.stringify` would for the numeric
/// values this API can send: finite integral values have no `.0`, while NaN and
/// infinities become null.
fn js_json_number(value: f64) -> serde_json::Value {
    if !value.is_finite() {
        return serde_json::Value::Null;
    }
    if value.fract() == 0.0 && value.abs() <= 9_007_199_254_740_992.0 {
        return json!(value as i64);
    }
    serde_json::Number::from_f64(value)
        .map(serde_json::Value::Number)
        .unwrap_or(serde_json::Value::Null)
}

/// Bound the triggering question to what `ori_question` accepts: whitespace
/// collapses to single spaces and the first 128 characters remain.
pub fn bounded_question(question: Option<String>) -> Option<String> {
    let question = question?;
    let mut collapsed = String::new();
    let mut saw_text = false;
    let mut pending_space = false;
    for char in question.chars() {
        if is_js_regex_whitespace(char) {
            if saw_text {
                pending_space = true;
            }
        } else {
            if pending_space {
                collapsed.push(' ');
            }
            collapsed.push(char);
            saw_text = true;
            pending_space = false;
        }
    }
    if collapsed.is_empty() {
        return None;
    }
    Some(
        collapsed
            .chars()
            .take(ORIGINAL_QUESTION_MAX_CHARS)
            .collect(),
    )
}

/// The ECMAScript `\s` set. It includes U+FEFF and, unlike Rust's Unicode
/// `White_Space`, excludes U+0085 NEXT LINE.
fn is_js_regex_whitespace(char: char) -> bool {
    matches!(
        char,
        '\u{0009}'..='\u{000d}'
            | '\u{0020}'
            | '\u{00a0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}'
            | '\u{feff}'
    )
}

/// True for positive integral request limits, matching `Number.isInteger(value) && value > 0`.
pub fn is_positive_integer(value: f64) -> bool {
    value.is_finite() && value.fract() == 0.0 && value > 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_original_question_by_unicode_scalar_values() {
        assert_eq!(
            bounded_question(Some("  How do\n\tI  install it?  ".into())).as_deref(),
            Some("How do I install it?")
        );
        assert_eq!(
            bounded_question(Some(format!("{}😀😀", "a".repeat(127)))),
            Some(format!("{}😀", "a".repeat(127)))
        );
        assert_eq!(bounded_question(Some(" \n ".into())), None);
        assert_eq!(
            bounded_question(Some("\u{feff}alpha\u{feff}\u{feff}beta\u{feff}".into())),
            Some("alpha beta".into())
        );
        assert_eq!(
            bounded_question(Some("alpha\u{0085}beta".into())),
            Some("alpha\u{0085}beta".into())
        );
    }

    #[test]
    fn js_numbers_serialize_like_json_stringify_for_api_limits() {
        assert_eq!(js_json_number(10.0).to_string(), "10");
        assert_eq!(js_json_number(1.5).to_string(), "1.5");
        assert_eq!(js_json_number(f64::NAN).to_string(), "null");
        assert_eq!(js_json_number(f64::INFINITY).to_string(), "null");
    }

    #[test]
    fn positive_integer_matches_number_semantics() {
        assert!(is_positive_integer(1.0));
        assert!(is_positive_integer(50.0));
        assert!(!is_positive_integer(0.0));
        assert!(!is_positive_integer(-1.0));
        assert!(!is_positive_integer(1.5));
        assert!(!is_positive_integer(f64::NAN));
        assert!(!is_positive_integer(f64::INFINITY));
    }
}
