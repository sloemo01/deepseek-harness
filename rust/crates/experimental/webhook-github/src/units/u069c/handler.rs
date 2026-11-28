//! GitHub HTTP authentication, parsing, and fire-and-forget dispatch.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use hmac::{Hmac, Mac};
use sha2::Sha256;

use super::body::{WebhookBodyReader, WebhookHttpError, WebhookHttpStatus, read_bounded_utf8_body};
use super::facades::{GitHubCredentialResolver, GitHubWebhookDispatcher, WebhookWarnLogger};
use super::json::{JsonParseFailure, parse_github_json_object};
use super::types::{
    GitHubWebhookEvent, GitHubWebhookHandlerConfig, VerifiedGitHubWebhookDelivery,
    WebhookDeliveryId, WebhookSourceId,
};

type HmacSha256 = Hmac<Sha256>;

/// One transport-neutral incoming HTTP request. Header names may arrive in any case; duplicates are
/// preserved exactly as separate entries so the adapter can apply Node's `headersDistinct` rules.
pub struct GitHubHttpRequest {
    /// HTTP method token.
    pub method: String,
    /// Header name/value pairs in wire order.
    pub headers: Vec<(String, String)>,
    /// Raw body stream owned by the transport.
    pub body: Box<dyn WebhookBodyReader>,
}

/// One complete transport-neutral HTTP response.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitHubHttpResponse {
    /// Numeric wire status.
    pub status: u16,
    /// Header name/value pairs. Names are lowercase except where integration chooses otherwise.
    pub headers: Vec<(String, String)>,
    /// Exact response body bytes.
    pub body: Vec<u8>,
}

impl GitHubHttpResponse {
    /// Whether the response carries a header, case-insensitively.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

fn header_values<'a>(headers: &'a [(String, String)], name: &str) -> Vec<&'a str> {
    headers
        .iter()
        .filter(|(header, _)| header.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
        .collect()
}

/// Node's `request.headers` representation for an ordinary repeatable header: distinct values are
/// joined into one comma-separated value.
fn joined_header(headers: &[(String, String)], name: &str) -> Option<String> {
    let values = header_values(headers, name);
    if values.is_empty() {
        None
    } else {
        Some(values.join(", "))
    }
}

/// Require one unambiguous non-empty request header.
fn required_header(headers: &[(String, String)], name: &str) -> Result<String, WebhookHttpError> {
    let values = header_values(headers, name);
    if values.len() != 1 || values.first().is_none_or(|value| value.trim().is_empty()) {
        return Err(WebhookHttpError::new(
            WebhookHttpStatus::BadRequest,
            format!("missing {name} header"),
        ));
    }
    Ok(values[0].to_owned())
}

/// Whether Content-Type names JSON with at most one UTF-8 charset parameter.
fn is_json_content_type(value: Option<&str>) -> bool {
    let Some(value) = value else {
        return false;
    };
    let mut parts = value.split(';').map(str::trim);
    let Some(media_type) = parts.next() else {
        return false;
    };
    if !media_type.eq_ignore_ascii_case("application/json") {
        return false;
    }
    let Some(parameter) = parts.next() else {
        return true;
    };
    if parts.next().is_some() {
        return false;
    }
    let lowercase = parameter.to_ascii_lowercase();
    lowercase == "charset=utf-8" || lowercase == "charset=\"utf-8\""
}

/// Send one empty or plain-text response exactly once.
fn respond(status: u16, message: Option<&str>, allow_post: bool) -> GitHubHttpResponse {
    let mut headers = Vec::new();
    if allow_post {
        headers.push(("allow".to_owned(), "POST".to_owned()));
    }
    let body = if let Some(message) = message {
        headers.push((
            "content-type".to_owned(),
            "text/plain; charset=utf-8".to_owned(),
        ));
        message.as_bytes().to_vec()
    } else {
        Vec::new()
    };
    GitHubHttpResponse {
        status,
        headers,
        body,
    }
}

/// Verify the exact Octokit webhook signature contract: the supplied text must be the lowercase
/// `sha256=` hexadecimal HMAC of the exact UTF-8 body bytes. Lengths are compared before a
/// constant-time byte comparison, matching Node's `timingSafeEqual` behavior.
pub fn verify_github_signature(secret: &str, body: &str, signature: &str) -> bool {
    if secret.is_empty() || body.is_empty() || signature.is_empty() {
        return false;
    }
    let mut mac = <HmacSha256 as Mac>::new_from_slice(secret.as_bytes())
        .expect("HMAC-SHA256 accepts keys of any length");
    mac.update(body.as_bytes());
    let digest = mac.finalize().into_bytes();
    let mut expected = String::with_capacity(71);
    expected.push_str("sha256=");
    for byte in digest {
        use std::fmt::Write as _;
        write!(&mut expected, "{byte:02x}").expect("writing to String cannot fail");
    }

    let supplied = signature.as_bytes();
    let expected = expected.as_bytes();
    if supplied.len() != expected.len() {
        return false;
    }
    let mut difference = 0u8;
    for (left, right) in supplied.iter().zip(expected) {
        difference |= left ^ right;
    }
    difference == 0
}

enum HandleFailure {
    Http(WebhookHttpError),
    Infrastructure,
}

impl From<WebhookHttpError> for HandleFailure {
    fn from(value: WebhookHttpError) -> Self {
        Self::Http(value)
    }
}

/// HTTP handler closure equivalent created by the plugin. It owns no transport state and resolves
/// the credential once per request, preserving immediate secret rotation.
pub struct GitHubWebhookHandler {
    config: GitHubWebhookHandlerConfig,
    credentials: Arc<dyn GitHubCredentialResolver>,
    runtime: Arc<dyn GitHubWebhookDispatcher>,
    logger: Arc<dyn WebhookWarnLogger>,
}

/// Create one exact-route GitHub handler, mirroring the oracle's exported factory while taking the
/// injected services through this crate's narrow Rust facades.
pub fn create_github_webhook_handler(
    config: GitHubWebhookHandlerConfig,
    credentials: Arc<dyn GitHubCredentialResolver>,
    runtime: Arc<dyn GitHubWebhookDispatcher>,
    logger: Arc<dyn WebhookWarnLogger>,
) -> GitHubWebhookHandler {
    GitHubWebhookHandler::new(config, credentials, runtime, logger)
}

impl GitHubWebhookHandler {
    /// Create one exact-route GitHub handler.
    pub fn new(
        config: GitHubWebhookHandlerConfig,
        credentials: Arc<dyn GitHubCredentialResolver>,
        runtime: Arc<dyn GitHubWebhookDispatcher>,
        logger: Arc<dyn WebhookWarnLogger>,
    ) -> Self {
        Self {
            config,
            credentials,
            runtime,
            logger,
        }
    }

    /// Answer after in-memory dispatch, never after rule settlement.
    pub async fn handle(&self, mut request: GitHubHttpRequest) -> GitHubHttpResponse {
        let method_not_allowed = request.method != "POST";
        match self.handle_inner(&mut request).await {
            Ok(response) => response,
            Err(HandleFailure::Http(error)) => {
                respond(error.status(), Some(error.message()), method_not_allowed)
            }
            Err(HandleFailure::Infrastructure) => {
                self.logger.warn("webhook-github: request failed");
                respond(503, Some("webhook ingress is unavailable"), false)
            }
        }
    }

    async fn handle_inner(
        &self,
        request: &mut GitHubHttpRequest,
    ) -> Result<GitHubHttpResponse, HandleFailure> {
        if request.method != "POST" {
            return Err(WebhookHttpError::new(
                WebhookHttpStatus::MethodNotAllowed,
                "method not allowed",
            )
            .into());
        }
        if !is_json_content_type(joined_header(&request.headers, "content-type").as_deref()) {
            return Err(WebhookHttpError::new(
                WebhookHttpStatus::UnsupportedMediaType,
                "content type must be application/json",
            )
            .into());
        }

        let content_length = joined_header(&request.headers, "content-length");
        let body = read_bounded_utf8_body(
            request.body.as_mut(),
            content_length.as_deref(),
            self.config.max_body_bytes,
        )
        .await?;
        let signature = required_header(&request.headers, "x-hub-signature-256")?;
        let delivery_id = required_header(&request.headers, "x-github-delivery")?;
        let event_name = required_header(&request.headers, "x-github-event")?;

        let credential = self
            .credentials
            .resolve(&self.config.secret_env)
            .await
            .map_err(|_store_failure| HandleFailure::Infrastructure)?;
        if credential
            .as_ref()
            .is_none_or(|credential| credential.value.is_empty())
        {
            return Err(WebhookHttpError::new(
                WebhookHttpStatus::ServiceUnavailable,
                "GitHub webhook secret is unavailable",
            )
            .into());
        }
        let credential = credential.expect("checked above");

        if !verify_github_signature(&credential.value, &body, &signature) {
            return Err(WebhookHttpError::new(
                WebhookHttpStatus::Unauthorized,
                "invalid webhook signature",
            )
            .into());
        }

        let payload = parse_github_json_object(&body).map_err(|failure| match failure {
            JsonParseFailure::InvalidJson => WebhookHttpError::new(
                WebhookHttpStatus::BadRequest,
                "request body is not valid JSON",
            ),
            JsonParseFailure::NotObject => WebhookHttpError::new(
                WebhookHttpStatus::BadRequest,
                "GitHub webhook payload must be a JSON object",
            ),
            JsonParseFailure::NotLossless => WebhookHttpError::new(
                WebhookHttpStatus::BadRequest,
                "GitHub webhook payload is not lossless JSON",
            ),
        })?;

        let received_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let delivery = VerifiedGitHubWebhookDelivery::new(
            WebhookSourceId::brand(self.config.source.clone()),
            WebhookDeliveryId::brand(delivery_id),
            GitHubWebhookEvent {
                name: event_name,
                payload,
            },
            received_at,
        );
        if self.runtime.dispatch(delivery).is_err() {
            self.logger.warn("webhook-github: dispatch unavailable");
            return Err(WebhookHttpError::new(
                WebhookHttpStatus::ServiceUnavailable,
                "webhook runtime is unavailable",
            )
            .into());
        }
        Ok(respond(202, None, false))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::units::u069c::facades::{BoxedResultFuture, CredentialRef, TracingWebhookLogger};
    use crate::units::u069c::types::ResolvedCredential;

    struct Credentials {
        value: Mutex<Option<String>>,
        fail: Mutex<bool>,
    }

    impl GitHubCredentialResolver for Credentials {
        fn resolve(
            &self,
            _reference: &CredentialRef,
        ) -> BoxedResultFuture<Option<ResolvedCredential>> {
            let value = self.value.lock().unwrap().clone();
            let fail = *self.fail.lock().unwrap();
            Box::pin(async move {
                if fail {
                    return Err(dsh_prelude::anyhow::anyhow!("credential store unavailable"));
                }
                Ok(value.map(|value| ResolvedCredential {
                    value,
                    source: "environment".to_owned(),
                }))
            })
        }
    }

    struct Runtime {
        deliveries: Mutex<Vec<VerifiedGitHubWebhookDelivery>>,
        fail: Mutex<bool>,
    }

    impl GitHubWebhookDispatcher for Runtime {
        fn dispatch(
            &self,
            delivery: VerifiedGitHubWebhookDelivery,
        ) -> dsh_prelude::anyhow::Result<()> {
            if *self.fail.lock().unwrap() {
                Err(dsh_prelude::anyhow::anyhow!("closing"))
            } else {
                self.deliveries.lock().unwrap().push(delivery);
                Ok(())
            }
        }
    }

    fn signature(secret: &str, body: &str) -> String {
        let mut mac = <HmacSha256 as Mac>::new_from_slice(secret.as_bytes()).unwrap();
        mac.update(body.as_bytes());
        let digest = mac.finalize().into_bytes();
        format!(
            "sha256={}",
            digest
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>()
        )
    }

    fn harness(secret: Option<&str>) -> (GitHubWebhookHandler, Arc<Runtime>, Arc<Credentials>) {
        let credentials = Arc::new(Credentials {
            value: Mutex::new(secret.map(str::to_owned)),
            fail: Mutex::new(false),
        });
        let runtime = Arc::new(Runtime {
            deliveries: Mutex::new(Vec::new()),
            fail: Mutex::new(false),
        });
        let handler = GitHubWebhookHandler::new(
            GitHubWebhookHandlerConfig {
                source: "primary".to_owned(),
                secret_env: CredentialRef::new("DSH_GITHUB_WEBHOOK_SECRET").unwrap(),
                max_body_bytes: 1024,
            },
            credentials.clone(),
            runtime.clone(),
            Arc::new(TracingWebhookLogger),
        );
        (handler, runtime, credentials)
    }

    fn request(body: &str, headers: Vec<(String, String)>) -> GitHubHttpRequest {
        GitHubHttpRequest {
            method: "POST".to_owned(),
            headers,
            body: Box::new(crate::units::u069c::body::MemoryBodyReader::complete([
                dsh_prelude::bytes::Bytes::copy_from_slice(body.as_bytes()),
            ])),
        }
    }

    fn signed_headers_for(secret: &str, body: &str) -> Vec<(String, String)> {
        vec![
            (
                "content-type".to_owned(),
                "application/json; charset=utf-8".to_owned(),
            ),
            ("x-hub-signature-256".to_owned(), signature(secret, body)),
            ("x-github-event".to_owned(), "pull_request".to_owned()),
            ("x-github-delivery".to_owned(), "delivery-1".to_owned()),
        ]
    }

    fn signed_headers(body: &str) -> Vec<(String, String)> {
        signed_headers_for("fixture-secret", body)
    }

    #[tokio::test]
    async fn verifies_projects_dispatches_and_answers_202() {
        let (handler, runtime, _) = harness(Some("fixture-secret"));
        let body = r#"{"action":"ready_for_review","number":1}"#;
        let response = handler.handle(request(body, signed_headers(body))).await;
        assert_eq!(response.status, 202);
        assert!(response.body.is_empty());
        let deliveries = runtime.deliveries.lock().unwrap();
        assert_eq!(deliveries.len(), 1);
        let delivery = &deliveries[0];
        assert_eq!(delivery.kind(), "github");
        assert_eq!(delivery.source.as_str(), "primary");
        assert_eq!(delivery.delivery_id.as_str(), "delivery-1");
        assert_eq!(delivery.event.name, "pull_request");
        assert_eq!(delivery.event.payload["number"].as_i64(), Some(1));
    }

    #[tokio::test]
    async fn rejects_invalid_input_before_dispatch() {
        let (handler, runtime, _) = harness(Some("fixture-secret"));
        let mut headers = signed_headers("{}");
        headers[0].1 = "text/plain".to_owned();
        let response = handler.handle(request("{}", headers)).await;
        assert_eq!(response.status, 415);
        assert!(runtime.deliveries.lock().unwrap().is_empty());

        let mut headers = signed_headers("{}");
        headers[1].1 = "sha256=bad".to_owned();
        let response = handler.handle(request("{}", headers)).await;
        assert_eq!(response.status, 401);

        let body = r#"{"value":1e400}"#;
        let response = handler.handle(request(body, signed_headers(body))).await;
        assert_eq!(response.status, 400);
        assert_eq!(
            response.body,
            b"GitHub webhook payload is not lossless JSON"
        );
    }

    #[tokio::test]
    async fn answers_503_for_missing_secret_or_runtime() {
        let (handler, _, _) = harness(None);
        let response = handler.handle(request("{}", signed_headers("{}"))).await;
        assert_eq!(response.status, 503);
        assert_eq!(response.body, b"GitHub webhook secret is unavailable");

        let (handler, runtime, _) = harness(Some("fixture-secret"));
        *runtime.fail.lock().unwrap() = true;
        let response = handler.handle(request("{}", signed_headers("{}"))).await;
        assert_eq!(response.status, 503);
        assert_eq!(response.body, b"webhook runtime is unavailable");
    }

    #[tokio::test]
    async fn method_and_content_type_refusals_match_the_http_contract() {
        let (handler, runtime, _) = harness(Some("fixture-secret"));
        let mut get = request("{}", signed_headers("{}"));
        get.method = "GET".to_owned();
        let response = handler.handle(get).await;
        assert_eq!(response.status, 405);
        assert_eq!(response.header("allow"), Some("POST"));

        for content_type in [
            "application/json; boundary=x",
            "application/json; charset=utf-8; boundary=x",
            "application/json; charset =utf-8",
        ] {
            let mut headers = signed_headers("{}");
            headers[0].1 = content_type.to_owned();
            let response = handler.handle(request("{}", headers)).await;
            assert_eq!(response.status, 415, "{content_type}");
        }
        assert!(runtime.deliveries.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn rejects_duplicate_required_headers() {
        let (handler, runtime, _) = harness(Some("fixture-secret"));
        let mut headers = signed_headers("{}");
        headers.push(("X-GitHub-Event".to_owned(), "ping".to_owned()));
        let response = handler.handle(request("{}", headers)).await;
        assert_eq!(response.status, 400);
        assert_eq!(response.body, b"missing x-github-event header");
        assert!(runtime.deliveries.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn resolves_the_secret_for_each_request() {
        let (handler, runtime, credentials) = harness(Some("first"));
        let body = r#"{"ping":true}"#;
        let response = handler
            .handle(request(body, signed_headers_for("first", body)))
            .await;
        assert_eq!(response.status, 202);
        *credentials.value.lock().unwrap() = Some("second".to_owned());
        let response = handler
            .handle(request(body, signed_headers_for("first", body)))
            .await;
        assert_eq!(response.status, 401);
        let response = handler
            .handle(request(body, signed_headers_for("second", body)))
            .await;
        assert_eq!(response.status, 202);
        assert_eq!(runtime.deliveries.lock().unwrap().len(), 2);
    }

    #[tokio::test]
    async fn credential_store_failure_uses_the_generic_infrastructure_refusal() {
        let (handler, _, credentials) = harness(Some("fixture-secret"));
        *credentials.fail.lock().unwrap() = true;
        let response = handler.handle(request("{}", signed_headers("{}"))).await;
        assert_eq!(response.status, 503);
        assert_eq!(response.body, b"webhook ingress is unavailable");
    }
}
