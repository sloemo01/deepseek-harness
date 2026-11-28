use async_trait::async_trait;
use dsh_web_web::units::u109b::{
    CancellationToken, SearchProvider, SearchRequest, SearchResult, SearchSource, WebError,
};
use reqwest::{
    Client, StatusCode, Url,
    header::{HeaderMap, HeaderValue},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::VecDeque,
    num::NonZeroUsize,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::time::Instant;

const ERROR: &str = "WEB_PROVIDER_ERROR";
const MAX_RESPONSE_BYTES: usize = 5_000_000;

pub struct Authorization {
    pub endpoint: Url,
    pub headers: HeaderMap,
    pub revoked: Option<CancellationToken>,
    pub account: bool,
}

#[async_trait]
pub trait CredentialSource: Send + Sync {
    async fn resolve(
        &self,
        cancellation: &CancellationToken,
    ) -> Result<Option<Authorization>, WebError>;
    async fn reject(&self) {}
}

pub struct SearchApiOptions {
    pub sources: Vec<Arc<dyn CredentialSource>>,
    pub count: NonZeroUsize,
    pub requests_per_second: NonZeroUsize,
    pub original_question: Option<Arc<dyn Fn() -> Option<String> + Send + Sync>>,
    pub missing_credential_message: Option<String>,
    pub custom_endpoint: bool,
}

pub struct SearchApiProvider {
    client: WebTransport,
    options: SearchApiOptions,
    starts: Mutex<VecDeque<Instant>>,
}

impl SearchApiProvider {
    pub const ID: &str = "deepseek-search-api";
    pub const BASE_URL: &str = "https://api.deepseek.com/v1/tools";
    pub const DEFAULT_COUNT: NonZeroUsize = NonZeroUsize::new(10).unwrap();
    pub const DEFAULT_REQUESTS_PER_SECOND: NonZeroUsize = NonZeroUsize::new(5).unwrap();

    pub fn new(options: SearchApiOptions) -> Result<Self, WebError> {
        if options.count.get() > 50 {
            return Err(WebError::new(
                "WEB_PROVIDER_MISCONFIGURED",
                "DeepSeek Search count must be between 1 and 50",
            ));
        }
        let client = WebTransport::new()?;
        Ok(Self {
            client,
            options,
            starts: Mutex::new(VecDeque::new()),
        })
    }

    pub fn available(&self) -> bool {
        !self.options.sources.is_empty()
    }

    async fn authorize(
        &self,
        token: &CancellationToken,
    ) -> Result<(&dyn CredentialSource, Authorization), WebError> {
        for source in &self.options.sources {
            let auth = tokio::select! {
                biased;
                () = token.cancelled() => return Err(aborted()),
                auth = source.resolve(token) => auth?,
            };
            if let Some(auth) = auth {
                return Ok((source.as_ref(), auth));
            }
        }
        if token.is_cancelled() {
            return Err(aborted());
        }
        Err(WebError::new(
            "WEB_PROVIDER_CREDENTIAL_MISSING",
            self.options
                .missing_credential_message
                .as_deref()
                .unwrap_or("DeepSeek web access has no credential to send"),
        ))
    }

    async fn slot(&self, token: &CancellationToken) -> Result<(), WebError> {
        loop {
            if token.is_cancelled() {
                return Err(aborted());
            }
            let deadline = {
                let now = Instant::now();
                let mut starts = self.starts.lock().expect("DeepSeek search rate limit");
                while starts
                    .front()
                    .is_some_and(|time| now.duration_since(*time) > Duration::from_secs(1))
                {
                    starts.pop_front();
                }
                if starts.len() < self.options.requests_per_second.get() {
                    starts.push_back(now);
                    return Ok(());
                }
                starts[0] + Duration::from_millis(1001)
            };
            tokio::select! {
                biased;
                () = token.cancelled() => return Err(aborted()),
                () = tokio::time::sleep_until(deadline) => {},
            }
        }
    }

    fn endpoint_error(&self, endpoint: &Url, message: &str) -> WebError {
        let base = "web-deepseek-api.searchBaseURL";
        let key = "web-deepseek-api.searchApiKeyEnv";
        let recovery = if self.options.custom_endpoint {
            format!(
                "Search sends the API key under {key} to {base}. If that endpoint is not intended, guide the user to correct {base} and {key}, or to remove both so Search uses the DeepSeek credential of the conversation."
            )
        } else {
            format!(
                "Search derives this endpoint from the base URL of the DeepSeek model provider whose credential it uses. If that endpoint is not intended, guide the user to check that provider's base URL on the Models page, or to set {base} to a trusted DeepSeek endpoint and {key} to the credential reference of its API key."
            )
        };
        let mut public_endpoint = endpoint.clone();
        let _ = public_endpoint.set_username("");
        let _ = public_endpoint.set_password(None);
        public_endpoint.set_query(None);
        public_endpoint.set_fragment(None);
        WebError::new(
            ERROR,
            format!(
                "{message}\n\nThe web request used endpoint {}. {recovery} Only the user should choose or change the endpoint.",
                json!(public_endpoint.as_str())
            ),
        )
    }
}

#[async_trait]
impl SearchProvider for SearchApiProvider {
    fn id(&self) -> &str {
        Self::ID
    }

    async fn search(
        &self,
        request: SearchRequest<'_>,
        token: &CancellationToken,
    ) -> Result<SearchResult, WebError> {
        let mut body = json!({"query":request.query,"count":request.max_results.unwrap_or(usize::MAX).min(self.options.count.get()),"need_content":false});
        if let Some(question) = self
            .options
            .original_question
            .as_ref()
            .and_then(|question| question())
        {
            let question: String = question
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .chars()
                .take(128)
                .collect();
            if !question.is_empty() {
                body["ori_question"] = json!(question);
            }
        }
        let (source, auth) = self.authorize(token).await?;
        self.slot(token).await?;
        let endpoint = auth.endpoint.clone();
        let endpoint_error = |message: &str| self.endpoint_error(&endpoint, message);
        let payload = self
            .client
            .post_json(source, auth, &body, token, &endpoint_error)
            .await?;
        map_search_response(payload).map_err(|error| endpoint_error(&error.message))
    }
}

pub struct WebTransport(Client);

impl WebTransport {
    pub fn new() -> Result<Self, WebError> {
        Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map(Self)
            .map_err(|_| WebError::new(ERROR, "DeepSeek web HTTP client could not be created"))
    }

    pub async fn post_json(
        &self,
        source: &dyn CredentialSource,
        auth: Authorization,
        body: &Value,
        token: &CancellationToken,
        endpoint_error: &(dyn Fn(&str) -> WebError + Sync),
    ) -> Result<Value, WebError> {
        let endpoint = &auth.endpoint;
        let revoked = async {
            if let Some(revoked) = &auth.revoked {
                revoked.cancelled().await;
            } else {
                std::future::pending::<()>().await;
            }
        };
        tokio::pin!(revoked);
        let withdrawn = || {
            WebError::new(
                ERROR,
                if auth.account {
                    "The DeepSeek account signed out before this web request finished. Guide the user to sign in to DeepSeek again; the endpoint does not need changing."
                } else {
                    "The credential this web request carried was withdrawn before the request finished. Guide the user to check that credential on the Models page."
                },
            )
        };
        let mut headers = auth.headers;
        headers.insert(
            reqwest::header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        headers.insert(
            reqwest::header::ACCEPT,
            HeaderValue::from_static("application/json"),
        );
        headers.insert(
            reqwest::header::USER_AGENT,
            HeaderValue::from_static("deepseek-harness/0.0.1"),
        );
        let mut response = tokio::select! {
            biased;
            () = token.cancelled() => return Err(aborted()),
            () = &mut revoked => return Err(withdrawn()),
            response = self.0.post(endpoint.clone()).headers(headers).json(body).send() =>
                response.map_err(|_| endpoint_error("DeepSeek web request failed"))?,
        };
        let status = response.status();
        if matches!(status.as_u16(), 301 | 302 | 303 | 307 | 308) {
            return Err(endpoint_error(
                "DeepSeek web request failed: redirect rejected",
            ));
        }
        let read =
            async {
                let mut bytes = Vec::new();
                while let Some(chunk) = response.chunk().await.map_err(|_| {
                    endpoint_error("DeepSeek returned an unprocessable response body")
                })? {
                    if bytes.len() + chunk.len() > MAX_RESPONSE_BYTES {
                        return Err(endpoint_error(
                            "DeepSeek response body exceeded the byte limit",
                        ));
                    }
                    bytes.extend_from_slice(&chunk);
                }
                Ok(bytes)
            };
        let result = tokio::select! {
            biased;
            () = token.cancelled() => Err(aborted()),
            () = &mut revoked => Err(withdrawn()),
            result = read => result,
        };
        if status == StatusCode::UNAUTHORIZED {
            source.reject().await;
        }
        if !status.is_success() {
            let bytes = match result {
                Ok(bytes) => bytes,
                Err(error)
                    if token.is_cancelled()
                        || auth
                            .revoked
                            .as_ref()
                            .is_some_and(CancellationToken::is_cancelled) =>
                {
                    return Err(error);
                }
                Err(_) => Vec::new(),
            };
            let mut message = format!("DeepSeek API error (HTTP {})", status.as_u16());
            if let Ok(body) = serde_json::from_slice::<Value>(&bytes) {
                let detail = match body.get("error") {
                    Some(Value::String(detail)) => Some(detail.as_str()),
                    Some(Value::Object(error)) => error.get("message").and_then(Value::as_str),
                    _ => body.get("message").and_then(Value::as_str),
                };
                if let Some(detail) = detail.filter(|detail| !detail.is_empty()) {
                    message.push_str(": ");
                    message.push_str(detail);
                }
            }
            if status == StatusCode::UNAUTHORIZED && auth.account {
                return Err(WebError::new(
                    ERROR,
                    format!(
                        "{message}\n\nDeepSeek rejected the account sign-in used for this web request. Guide the user to sign in to DeepSeek again; the endpoint does not need changing."
                    ),
                ));
            }
            return Err(endpoint_error(&message));
        }
        serde_json::from_slice(&result?)
            .map_err(|_| endpoint_error("DeepSeek returned an unprocessable response body"))
    }
}

#[derive(Deserialize)]
struct Results {
    results: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    url: String,
    title: String,
    snippet: String,
    #[serde(default, deserialize_with = "present_string")]
    summary: Option<String>,
    date: Value,
}

fn present_string<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<String>, D::Error> {
    String::deserialize(deserializer).map(Some)
}

pub fn map_search_response(payload: Value) -> Result<SearchResult, WebError> {
    let invalid = || WebError::new(ERROR, "DeepSeek returned an invalid response body");
    let response: Results = serde_json::from_value(payload).map_err(|_| invalid())?;
    let nonempty = |item: String| (!item.is_empty()).then_some(item);
    let mut sources = Vec::with_capacity(response.results.len());
    for item in response.results {
        if item.url.is_empty() {
            return Err(invalid());
        }
        let published_at = match item.date {
            Value::Null => None,
            Value::String(date) => nonempty(date),
            _ => return Err(invalid()),
        };
        sources.push(SearchSource {
            url: item.url,
            title: nonempty(item.title),
            snippet: nonempty(item.snippet),
            summary: item.summary.and_then(nonempty),
            published_at,
        });
    }
    Ok(SearchResult {
        content: None,
        sources,
        truncated: false,
    })
}

fn aborted() -> WebError {
    WebError::new("WEB_ABORTED", "DeepSeek web request aborted")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    struct Fixture(Url);
    #[async_trait]
    impl CredentialSource for Fixture {
        async fn resolve(&self, _: &CancellationToken) -> Result<Option<Authorization>, WebError> {
            let mut headers = HeaderMap::new();
            headers.insert(
                reqwest::header::AUTHORIZATION,
                HeaderValue::from_static("Bearer fixture"),
            );
            Ok(Some(Authorization {
                endpoint: self.0.clone(),
                headers,
                revoked: None,
                account: false,
            }))
        }
    }

    #[test]
    fn retains_search_source_fields_and_rejects_invalid_rows() {
        let result = map_search_response(json!({"results":[{"url":"https://a.example","title":"A","snippet":"","summary":"model summary","date":null}]})).unwrap();
        assert_eq!(
            serde_json::to_value(result).unwrap(),
            json!({"sources":[{"url":"https://a.example","title":"A","summary":"model summary"}],"truncated":false})
        );
        assert!(
            map_search_response(json!({"results":[]}))
                .unwrap()
                .sources
                .is_empty()
        );
        assert_eq!(map_search_response(json!({"results":[{"url":"https://a.example","title":"A","snippet":"","summary":null}]})).unwrap_err().code, ERROR);
    }

    #[tokio::test]
    async fn sends_exact_search_body_and_never_contacts_redirect_target() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let target = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let endpoint = Url::parse(&format!(
            "http://{}/v1/tools/search",
            listener.local_addr().unwrap()
        ))
        .unwrap();
        let location = format!("http://{}/redirect", target.local_addr().unwrap());
        let server = async {
            let (mut received, _) = listener.accept().await.unwrap();
            let mut headers = Vec::new();
            while !headers.ends_with(b"\r\n\r\n") {
                headers.push(received.read_u8().await.unwrap());
            }
            let headers = String::from_utf8(headers).unwrap().to_ascii_lowercase();
            assert!(headers.starts_with("post /v1/tools/search http/1.1"));
            assert!(headers.contains("authorization: bearer fixture"));
            let len = headers
                .lines()
                .find_map(|line| line.strip_prefix("content-length: "))
                .unwrap()
                .parse()
                .unwrap();
            let mut body = vec![0; len];
            received.read_exact(&mut body).await.unwrap();
            let body: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(
                body,
                json!({"query":"current results","count":2,"need_content":false,"ori_question":"original question"})
            );
            received.write_all(format!("HTTP/1.1 307 Temporary Redirect\r\nLocation: {location}\r\nContent-Length: 0\r\n\r\n").as_bytes()).await.unwrap();
        };
        let provider = SearchApiProvider::new(SearchApiOptions {
            sources: vec![Arc::new(Fixture(endpoint))],
            count: SearchApiProvider::DEFAULT_COUNT,
            requests_per_second: SearchApiProvider::DEFAULT_REQUESTS_PER_SECOND,
            original_question: Some(Arc::new(|| Some(" original  question ".into()))),
            missing_credential_message: None,
            custom_endpoint: true,
        })
        .unwrap();
        let token = CancellationToken::new();
        let request = || SearchRequest {
            query: "current results",
            max_results: Some(2),
        };
        let (_, response) = tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(server, provider.search(request(), &token))
        })
        .await
        .unwrap();
        let error = response.unwrap_err();
        assert_eq!(error.code, ERROR);
        assert!(error.message.contains("redirect rejected"));
        assert!(
            tokio::time::timeout(Duration::from_millis(50), target.accept())
                .await
                .is_err()
        );
        token.cancel();
        assert_eq!(
            provider.search(request(), &token).await.unwrap_err().code,
            "WEB_ABORTED"
        );
    }
}
