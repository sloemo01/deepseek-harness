mod policy;

use async_trait::async_trait;
use dsh_web_web::units::u109b::{CancellationToken, FetchProvider, FetchResult, WebBody, WebError};
use reqwest::{Client, header};
use std::error::Error;
use std::io;
use std::time::Duration;

pub const LOCAL_FETCH_PROVIDER_ID: &str = "http";
pub const DEFAULT_USER_AGENT: &str = "deepseek-harness/0.0.1 (+https://github.com/deepseek-ai)";
const ACCEPT: &str = "text/html,application/xhtml+xml,text/*;q=0.9,application/json;q=0.8";

#[derive(Clone, Debug)]
pub struct Limits {
    pub max_response_bytes: usize,
    pub max_body_chars: usize,
    pub timeout: Duration,
    pub max_redirects: usize,
    pub user_agent: String,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_response_bytes: 5_000_000,
            max_body_chars: 100_000,
            timeout: Duration::from_secs(30),
            max_redirects: 5,
            user_agent: DEFAULT_USER_AGENT.into(),
        }
    }
}

pub struct HttpFetch {
    client: Client,
    limits: Limits,
}

impl HttpFetch {
    pub fn new(limits: Limits) -> Result<Self, WebError> {
        Self::with_client_builder(limits, Client::builder())
    }

    fn with_client_builder(
        limits: Limits,
        builder: reqwest::ClientBuilder,
    ) -> Result<Self, WebError> {
        use reqwest::header::HeaderValue;
        if limits.max_response_bytes == 0
            || limits.max_body_chars == 0
            || limits.timeout.is_zero()
            || limits.timeout.as_millis() > i32::MAX as u128
        {
            return Err(WebError::new(
                "WEB_PROVIDER_ERROR",
                "web-fetch-http: invalid response or timeout limit",
            ));
        }
        let user_agent = HeaderValue::from_str(&limits.user_agent).map_err(|error| {
            WebError::new(
                "WEB_PROVIDER_ERROR",
                format!("web-fetch-http: invalid User-Agent: {error}"),
            )
        })?;
        let client = builder
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(user_agent)
            .build()
            .map_err(|error| WebError::new("WEB_PROVIDER_ERROR", error.to_string()))?;
        Ok(Self { client, limits })
    }

    async fn follow_and_read(&self, initial_url: &str) -> Result<FetchResult, WebError> {
        let mut url = policy::validate_url(initial_url)?;
        let mut redirects = 0;
        loop {
            let mut response = self
                .client
                .get(url.clone())
                .header(header::ACCEPT, ACCEPT)
                .send()
                .await
                .map_err(transport_failure)?;
            let status = response.status().as_u16();
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
                if redirects >= self.limits.max_redirects {
                    return Err(WebError::new(
                        "WEB_REDIRECT_BLOCKED",
                        format!(
                            "exceeded the maximum of {} redirects",
                            self.limits.max_redirects
                        ),
                    ));
                }
                let location = response
                    .headers()
                    .get(header::LOCATION)
                    .and_then(|value| value.to_str().ok())
                    .ok_or_else(|| {
                        WebError::new(
                            "WEB_PROVIDER_ERROR",
                            format!("redirect response (HTTP {status}) without a Location header"),
                        )
                    })?;
                let target = url.join(location).map_err(|_| {
                    WebError::new(
                        "WEB_PROVIDER_ERROR",
                        format!("invalid redirect Location \"{location}\""),
                    )
                })?;
                let target = policy::validate_url(target.as_str())?;
                if target.origin() != url.origin() {
                    return Err(WebError::new(
                        "WEB_REDIRECT_BLOCKED",
                        format!(
                            "cross-origin redirect to {} is not followed automatically; retry against that URL directly",
                            target.origin().ascii_serialization(),
                        ),
                    ));
                }
                url = target;
                redirects += 1;
                continue;
            }
            let (html, charset) = policy::content_type(
                response
                    .headers()
                    .get(header::CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok()),
            )?;
            if response
                .content_length()
                .is_some_and(|bytes| bytes > self.limits.max_response_bytes as u64)
            {
                return Err(WebError::new(
                    "WEB_FETCH_TOO_LARGE",
                    format!(
                        "response exceeds the maximum of {} bytes",
                        self.limits.max_response_bytes
                    ),
                ));
            }
            let mut bytes = Vec::new();
            let mut truncated = false;
            while let Some(chunk) = response.chunk().await.map_err(transport_failure)? {
                let remaining = self.limits.max_response_bytes - bytes.len();
                bytes.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
                if chunk.len() > remaining {
                    truncated = true;
                    break;
                }
            }
            let decoded = charset.decode(&bytes, truncated)?;
            let (content, chars_capped) = policy::truncate(&decoded, self.limits.max_body_chars);
            return Ok(FetchResult {
                url: url.into(),
                status_code: status,
                body: if html {
                    WebBody::Html { content }
                } else {
                    WebBody::Text { content }
                },
                truncated: truncated || chars_capped,
            });
        }
    }
}

fn transport_failure(error: reqwest::Error) -> WebError {
    let mut cause = error.source();
    let mut code = "WEB_FETCH_NETWORK_ERROR";
    let mut summary = "the network request failed";
    while let Some(error) = cause {
        if let Some(io) = error.downcast_ref::<io::Error>() {
            (code, summary) = match io.kind() {
                io::ErrorKind::ConnectionRefused => (
                    "WEB_FETCH_CONNECTION_REFUSED",
                    "the server refused the connection",
                ),
                io::ErrorKind::ConnectionReset
                | io::ErrorKind::ConnectionAborted
                | io::ErrorKind::BrokenPipe => (
                    "WEB_FETCH_CONNECTION_INTERRUPTED",
                    "the connection was interrupted",
                ),
                io::ErrorKind::NetworkUnreachable | io::ErrorKind::HostUnreachable => (
                    "WEB_FETCH_NETWORK_UNREACHABLE",
                    "the network or host is unreachable",
                ),
                io::ErrorKind::TimedOut => {
                    ("WEB_FETCH_CONNECTION_TIMEOUT", "the connection timed out")
                }
                _ => (code, summary),
            };
        }
        cause = error.source();
    }
    let detail = error
        .without_url()
        .to_string()
        .chars()
        .take(500)
        .collect::<String>();
    WebError::new(code, format!("web fetch failed: {summary}: {detail}"))
}

#[async_trait]
impl FetchProvider for HttpFetch {
    fn id(&self) -> &str {
        LOCAL_FETCH_PROVIDER_ID
    }

    async fn fetch(
        &self,
        url: &str,
        cancellation: &CancellationToken,
    ) -> Result<FetchResult, WebError> {
        tokio::select! {
            biased;
            () = cancellation.cancelled() => Err(WebError::new("WEB_ABORTED", "web fetch aborted")),
            result = tokio::time::timeout(self.limits.timeout, self.follow_and_read(url)) =>
                result.unwrap_or_else(|_| Err(WebError::new("WEB_FETCH_TIMEOUT", "web fetch timed out"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn fetch_response(wire: &[u8], cap: usize) -> Result<FetchResult, WebError> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = async {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(stream.read_u8().await.unwrap());
            }
            stream.write_all(wire).await.unwrap();
        };
        let client = HttpFetch::with_client_builder(
            Limits {
                max_response_bytes: cap,
                timeout: Duration::from_secs(5),
                ..Limits::default()
            },
            Client::builder().no_proxy(),
        )
        .unwrap();
        let url = format!("http://{addr}/");
        let cancellation = CancellationToken::new();
        let ((), result) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(server, client.fetch(&url, &cancellation))
        })
        .await
        .unwrap();
        result
    }

    #[tokio::test]
    async fn preserves_non_success_status_and_caps_only_when_bytes_are_dropped() {
        const CHUNKED: &[u8] = b"HTTP/1.1 404 Not Found\r\nContent-Type: text/plain\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n0\r\n\r\n";
        let exact = fetch_response(CHUNKED, 3).await.unwrap();
        assert_eq!(exact.status_code, 404);
        assert!(!exact.truncated);
        let capped = fetch_response(CHUNKED, 2).await.unwrap();
        assert_eq!(
            capped.body,
            WebBody::Text {
                content: "ab".into()
            }
        );
        assert!(capped.truncated);
        const EMPTY: &[u8] =
            b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 0\r\n\r\n";
        assert_eq!(
            fetch_response(EMPTY, 3).await.unwrap().body,
            WebBody::Text {
                content: String::new()
            }
        );
        const LARGE: &[u8] =
            b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 100\r\n\r\n";
        assert_eq!(
            fetch_response(LARGE, 1).await.unwrap_err().code,
            "WEB_FETCH_TOO_LARGE"
        );
    }

    #[tokio::test]
    async fn rejects_credentialed_urls_and_honors_pre_cancel() {
        let client = HttpFetch::new(Limits::default()).unwrap();
        let cancellation = CancellationToken::new();
        assert_eq!(
            client
                .fetch("http://user:pass@localhost/", &cancellation)
                .await
                .unwrap_err()
                .code,
            "WEB_BLOCKED_URL"
        );
        cancellation.cancel();
        assert_eq!(
            client
                .fetch("invalid", &cancellation)
                .await
                .unwrap_err()
                .code,
            "WEB_ABORTED"
        );
    }

    #[tokio::test]
    async fn blocks_cross_origin_redirect_before_contacting_the_target() {
        let target = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        target.set_nonblocking(true).unwrap();
        let redirect = format!(
            "HTTP/1.1 302 Found\r\nLocation: http://{}/\r\nContent-Length: 0\r\n\r\n",
            target.local_addr().unwrap()
        );
        assert_eq!(
            fetch_response(redirect.as_bytes(), 3)
                .await
                .unwrap_err()
                .code,
            "WEB_REDIRECT_BLOCKED"
        );
        assert!(matches!(target.accept(), Err(error) if error.kind() == io::ErrorKind::WouldBlock));
    }
}
