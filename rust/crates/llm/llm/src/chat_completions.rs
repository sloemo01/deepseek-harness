//! Pull-based streaming for providers implementing OpenAI Chat Completions.
//!
//! Configure DeepSeek with the API base URL and `DEEPSEEK_API_KEY`. For later
//! NVIDIA NIM validation, set `base_url` to `https://integrate.api.nvidia.com/v1`
//! (or a self-hosted NIM's OpenAI-compatible base), `model` to the deployed
//! model ID, and `api_key_env` to `NVIDIA_NIM_API_KEY`. The client appends
//! `chat/completions`. This is a configuration seam, not a verified NIM route.

mod error;
mod stream;

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use futures::{Stream, StreamExt};
use reqwest::header::{ACCEPT, AUTHORIZATION, HeaderValue};
use reqwest::{Client, Response, Url};
use serde_json::{Map, Value};

pub use error::{ProviderError, ProviderErrorKind};
pub use stream::{ChatEvent, FinishReason, ToolCall, Usage};
pub use tokio_util::sync::CancellationToken;

/// The base URL includes any version prefix, but not the operation path.
#[derive(Debug, Clone)]
pub struct ChatConfig {
    pub base_url: String,
    pub model: String,
    pub api_key_env: String,
    pub retry: RetryPolicy,
    pub read_timeout: Duration,
}

/// Retry transient errors before the first published event only.
#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    pub max_retries: u32,
    pub initial_delay: Duration,
    pub max_delay: Duration,
    pub jitter_ratio: f64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 5,
            initial_delay: Duration::from_millis(500),
            max_delay: Duration::from_secs(10),
            jitter_ratio: 0.1,
        }
    }
}

impl RetryPolicy {
    fn delay(self, retry: u32, error: &ProviderError) -> Option<Duration> {
        if let Some(delay) = error.retry_after {
            return (delay <= self.max_delay).then_some(delay);
        }
        let cap = self.max_delay.as_secs_f64();
        let base = (self.initial_delay.as_secs_f64() * 2.0_f64.powf(f64::from(retry))).min(cap);
        let ratio = 1.0 + self.jitter_ratio * (2.0 * rand::random::<f64>() - 1.0);
        Some(Duration::try_from_secs_f64((base * ratio).min(cap)).unwrap_or(self.max_delay))
    }
}

pub struct ChatCompletions {
    client: Client,
    endpoint: Url,
    model: String,
    api_key_env: String,
    retry: RetryPolicy,
}

impl ChatCompletions {
    pub fn new(config: ChatConfig) -> Result<Self, ProviderError> {
        let invalid = || ProviderError::new(ProviderErrorKind::Configuration);
        let mut endpoint = Url::parse(&config.base_url).map_err(|_| invalid())?;
        if !matches!(endpoint.scheme(), "http" | "https")
            || !endpoint.username().is_empty()
            || endpoint.password().is_some()
            || endpoint.query().is_some()
            || endpoint.fragment().is_some()
            || config.model.trim().is_empty()
            || config.api_key_env.is_empty()
            || config.api_key_env.contains(['=', '\0'])
            || config.read_timeout.is_zero()
            || config.retry.initial_delay.is_zero()
            || config.retry.initial_delay > config.retry.max_delay
            || !(0.0..=1.0).contains(&config.retry.jitter_ratio)
        {
            return Err(invalid());
        }
        endpoint
            .path_segments_mut()
            .map_err(|_| invalid())?
            .pop_if_empty()
            .extend(["chat", "completions"]);
        let client = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .connect_timeout(config.read_timeout)
            .read_timeout(config.read_timeout)
            .build()
            .map_err(|_| invalid())?;
        Ok(Self {
            client,
            endpoint,
            model: config.model,
            api_key_env: config.api_key_env,
            retry: config.retry,
        })
    }

    /// Stream a single choice. The provider configuration owns `model`; the
    /// transport owns `stream` and `n`. Pass messages, tools, and other
    /// provider parameters in `body`, including any opt-in usage options.
    /// Dropping the stream releases the request without a background task.
    pub fn stream(
        &self,
        mut body: Map<String, Value>,
        cancel: CancellationToken,
    ) -> impl Stream<Item = Result<ChatEvent, ProviderError>> + '_ {
        body.insert("model".into(), self.model.clone().into());
        body.insert("stream".into(), true.into());
        body.insert("n".into(), 1.into());
        let body = Arc::new(body);
        with_retry(self.retry, cancel, move || {
            let body = Arc::clone(&body);
            async move {
                let response = self.open(&body).await?;
                Ok(stream::decode(response.bytes_stream()))
            }
        })
    }

    async fn open(&self, body: &Map<String, Value>) -> Result<Response, ProviderError> {
        let auth = std::env::var(&self.api_key_env)
            .ok()
            .filter(|key| !key.trim().is_empty())
            .and_then(|key| HeaderValue::from_str(&format!("Bearer {key}")).ok())
            .ok_or_else(|| ProviderError::new(ProviderErrorKind::Auth))?;
        let mut auth = auth;
        auth.set_sensitive(true);
        let response = self
            .client
            .post(self.endpoint.clone())
            .header(AUTHORIZATION, auth)
            .header(ACCEPT, "text/event-stream")
            .json(body)
            .send()
            .await
            .map_err(ProviderError::transport)?;
        if response.status().is_success() {
            Ok(response)
        } else {
            Err(ProviderError::http(response).await)
        }
    }
}

fn with_retry<S, F, Fut>(
    policy: RetryPolicy,
    cancel: CancellationToken,
    mut open: F,
) -> impl Stream<Item = Result<ChatEvent, ProviderError>>
where
    S: Stream<Item = Result<ChatEvent, ProviderError>>,
    F: FnMut() -> Fut,
    Fut: Future<Output = Result<S, ProviderError>>,
{
    async_stream::try_stream! {
        let mut retries = 0;
        loop {
            let mut published = false;
            let failure = match tokio::select! {
                biased;
                _ = cancel.cancelled() => Err(ProviderError::new(ProviderErrorKind::Cancelled)),
                opened = async { open().await } => opened,
            } {
                Err(error) => error,
                Ok(events) => {
                    let mut events = std::pin::pin!(events);
                    loop {
                        let next = tokio::select! {
                            biased;
                            _ = cancel.cancelled() => Some(Err(ProviderError::new(ProviderErrorKind::Cancelled))),
                            next = events.next() => next,
                        };
                        match next {
                            Some(Ok(event)) => {
                                published = true;
                                yield event;
                            }
                            Some(Err(error)) => break error,
                            None => return,
                        }
                    }
                }
            };
            let delay = (!published && retries < policy.max_retries && failure.is_retryable())
                .then(|| policy.delay(retries, &failure))
                .flatten();
            let Some(delay) = delay else {
                Err(failure)?;
                return;
            };
            let waited = tokio::select! {
                biased;
                _ = cancel.cancelled() => Err(ProviderError::new(ProviderErrorKind::Cancelled)),
                _ = tokio::time::sleep(delay) => Ok(()),
            };
            waited?;
            retries += 1;
        }
    }
}

#[cfg(test)]
mod tests;
