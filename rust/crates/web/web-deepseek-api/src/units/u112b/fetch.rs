//! DeepSeek Fetch API provider: page Markdown through one direct request,
//! without a model request.

use async_trait::async_trait;
use dsh_web_web::units::u109b::{CancellationToken, FetchProvider, FetchResult, WebBody, WebError};
use reqwest::Client;
use serde_json::json;

use super::description::{FETCH_API_DESCRIPTION, LocalizedDescription};
use super::transport::{
    DeepSeekWebAuth, DeepSeekWebRequest, deepseek_web_client, dispatch_deepseek_web,
    has_deepseek_web_credential, invalid_response, is_record,
};

/// Stable id the Fetch API provider registers under in the fetch registry.
pub const DEEPSEEK_FETCH_API_PROVIDER_ID: &str = "deepseek-fetch-api";

/// Authentication and endpoint settings snapshotted for one fetch.
pub struct DeepSeekFetchApiOptions {
    /// Ordered authentication sources of the fetch, each bound to the Fetch endpoint its credential is sent to.
    pub auth: DeepSeekWebAuth,
    /// Settings that endpoint failures of the fetch name.
    pub guidance: super::transport::DeepSeekWebGuidance,
}

/// Fetch page Markdown through the DeepSeek Fetch API. The API reports neither
/// the target's status nor a final URL, and it fails when the target yields no
/// usable content, so a success is the requested page retrieved with HTTP 200.
pub struct DeepSeekFetchApiProvider {
    resolve_options: Box<dyn Fn() -> DeepSeekFetchApiOptions + Send + Sync>,
    client: Client,
}

impl DeepSeekFetchApiProvider {
    /// The localized picker description, verbatim from the TypeScript provider.
    pub const DESCRIPTION: LocalizedDescription = FETCH_API_DESCRIPTION;

    /// Create a provider whose closure supplies the options for the NEXT fetch,
    /// read once at each fetch's entry.
    pub fn new(
        resolve_options: impl Fn() -> DeepSeekFetchApiOptions + Send + Sync + 'static,
    ) -> Result<Self, WebError> {
        Ok(Self {
            resolve_options: Box::new(resolve_options),
            client: deepseek_web_client()?,
        })
    }

    /// Stable provider id.
    pub fn provider_id(&self) -> &'static str {
        DEEPSEEK_FETCH_API_PROVIDER_ID
    }

    /// Localized picker description.
    pub fn description(&self) -> LocalizedDescription {
        Self::DESCRIPTION
    }

    /// Whether the next options snapshot has any source to try. Credential
    /// presence itself is the registry's asynchronous readiness check.
    pub fn available(&self) -> bool {
        has_deepseek_web_credential(&(self.resolve_options)().auth)
    }

    /// Fetch one URL through the DeepSeek Fetch API.
    pub async fn fetch_url(
        &self,
        url: &str,
        token: &CancellationToken,
    ) -> Result<FetchResult, WebError> {
        let options = (self.resolve_options)();
        let requested = url.to_owned();
        let decode_url = requested.clone();
        let request = DeepSeekWebRequest::new(
            json!({"url": requested}),
            options.guidance,
            move |payload| {
                let content = if is_record(&payload) {
                    payload.get("content").and_then(serde_json::Value::as_str)
                } else {
                    None
                };
                let Some(content) = content else {
                    return Err(invalid_response());
                };
                Ok(FetchResult {
                    url: decode_url,
                    status_code: 200,
                    body: WebBody::Text {
                        content: content.to_owned(),
                    },
                    truncated: false,
                })
            },
        );
        dispatch_deepseek_web(&self.client, &options.auth, request, token).await
    }
}

#[async_trait]
impl FetchProvider for DeepSeekFetchApiProvider {
    fn id(&self) -> &str {
        DEEPSEEK_FETCH_API_PROVIDER_ID
    }

    async fn fetch(
        &self,
        url: &str,
        cancellation: &CancellationToken,
    ) -> Result<FetchResult, WebError> {
        self.fetch_url(url, cancellation).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fetch_response_shape_is_fixed_to_http_200_text() {
        let payload = json!({"title":"ignored","content":"# Article\n\nBody"});
        let content = payload
            .get("content")
            .and_then(serde_json::Value::as_str)
            .unwrap();
        let result = FetchResult {
            url: "https://example.com/article".into(),
            status_code: 200,
            body: WebBody::Text {
                content: content.into(),
            },
            truncated: false,
        };
        assert_eq!(
            serde_json::to_value(result).unwrap(),
            json!({"url":"https://example.com/article","statusCode":200,"body":{"kind":"text","content":"# Article\n\nBody"},"truncated":false})
        );
    }
}
