//! Migration unit `u069c` for `packages/experimental/webhook-github`.
//!
//! Implements the signed GitHub HTTP webhook adapter: bounded raw-body intake, exact JSON media-type
//! and header validation, per-request credential resolution, Octokit-compatible HMAC-SHA256
//! verification, JavaScript-number-aware payload parsing, fire-and-forget runtime dispatch, exact
//! response statuses/messages, plugin config validation/route construction, and the example
//! ready-for-review rule. Cross-lane seams are narrow facades documented in `README.md`.

pub mod body;
pub mod facades;
pub mod handler;
pub mod json;
pub mod plugin;
pub mod review_rule;
pub mod types;

pub use body::{
    BodyReadError, MAX_SAFE_INTEGER, MemoryBodyReader, WebhookBodyReader, WebhookHttpError,
    WebhookHttpStatus, read_bounded_utf8_body,
};
pub use facades::{
    BoxedResultFuture, CredentialRef, CredentialRefError, GitHubCredentialResolver,
    GitHubWebhookDispatcher, TracingWebhookLogger, WebhookWarnLogger, is_credential_ref_name,
    tracing_logger,
};
pub use handler::{
    GitHubHttpRequest, GitHubHttpResponse, GitHubWebhookHandler, create_github_webhook_handler,
    verify_github_signature,
};
pub use json::{
    JsonParseFailure, js_number_to_string, js_to_string, js_to_string_optional,
    parse_github_json_object, stringify_json_value, stringify_object_entries,
};
pub use plugin::{
    ApplyError, Config, GitHubWebhookRoute, INJECT, NAME, RouteDisposer, WebAuthPolicy,
    WebRouteKind, WebRouteRegistrar, apply, create_github_webhook_route,
};
pub use review_rule::{
    GitHubAbortSignal, GitHubReadyReviewRule, GitHubReadyReviewRuleConfig, READY_REVIEW_RULE_ID,
    READY_REVIEW_RULE_INJECT, READY_REVIEW_RULE_KIND, READY_REVIEW_RULE_PLUGIN_NAME,
    ReadyReviewRuleError, WebhookRuleDisposer, WebhookRuleRegistrar,
    apply_github_ready_review_rule, github_ready_review_rule, run_github_ready_review_rule,
};
pub use types::{
    GitHubJsonObject, GitHubWebhookEvent, GitHubWebhookHandlerConfig, ResolvedCredential,
    VerifiedGitHubWebhookDelivery, WebhookDeliveryId, WebhookModelSelection, WebhookRuleId,
    WebhookSessionRequest, WebhookSourceId,
};
