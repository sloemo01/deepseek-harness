//! Provider event, branded-identifier, credential, and Session-request vocabulary.
//!
//! `WebhookSourceId`, `WebhookDeliveryId`, `WebhookRuleId`, `WebhookModelSelection`, and
//! `WebhookSessionRequest` are narrow local equivalents of contracts owned by the webhook-runtime
//! migration unit (`dsh-experimental-webhook`, unit `u070a`). They exist only until that cross-lane
//! unit lands; their field names and semantics mirror the TypeScript oracle exactly.

use std::fmt;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Signed GitHub JSON object. Event-specific field validation belongs to each rule.
pub type GitHubJsonObject = Map<String, Value>;

macro_rules! branded_string {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            /// Brand a string without changing it, mirroring `brandString` in the TypeScript oracle.
            pub fn brand(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            /// The wrapped value.
            pub fn as_str(&self) -> &str {
                &self.0
            }

            /// Consume the brand and return the wrapped value.
            pub fn into_string(self) -> String {
                self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&self.0)
            }
        }

        impl PartialEq<str> for $name {
            fn eq(&self, other: &str) -> bool {
                self.0 == other
            }
        }
    };
}

branded_string!(
    WebhookSourceId,
    "Configured adapter instance identifier carried to webhook rules."
);
branded_string!(
    WebhookDeliveryId,
    "Provider delivery identifier exposed in message sources."
);
branded_string!(
    WebhookRuleId,
    "Globally unique diagnostic identity of one webhook rule."
);

/// Provider event supplied to a GitHub webhook rule.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GitHubWebhookEvent {
    /// Raw `X-GitHub-Event` name such as `pull_request`.
    pub name: String,
    /// Signed JSON object exactly as parsed from the request body.
    pub payload: GitHubJsonObject,
}

/// One authenticated and parsed GitHub provider delivery.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VerifiedGitHubWebhookDelivery {
    /// Provider family such as `github`.
    pub kind: String,
    /// Configured adapter instance such as `primary-github`.
    pub source: WebhookSourceId,
    /// Provider delivery identifier exposed in message sources.
    pub delivery_id: WebhookDeliveryId,
    /// Provider-normalized lossless JSON.
    pub event: GitHubWebhookEvent,
    /// Host receipt time in Unix epoch milliseconds.
    pub received_at: u64,
}

impl VerifiedGitHubWebhookDelivery {
    /// Provider family carried by every delivery built by this adapter.
    pub const KIND: &'static str = "github";

    /// Construct one delivery with the adapter's fixed provider tag.
    pub fn new(
        source: WebhookSourceId,
        delivery_id: WebhookDeliveryId,
        event: GitHubWebhookEvent,
        received_at: u64,
    ) -> Self {
        Self {
            kind: Self::KIND.to_owned(),
            source,
            delivery_id,
            event,
            received_at,
        }
    }

    /// Provider family tag carried in the delivery object visible to rules.
    pub fn kind(&self) -> &str {
        &self.kind
    }
}

/// One resolved credential value and the source layer that supplied it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedCredential {
    /// The non-empty secret value.
    pub value: String,
    /// Provider-defined source layer id.
    pub source: String,
}

/// Optional explicit model route and output cap for a webhook-created Agent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookModelSelection {
    /// Registered provider route.
    pub provider: String,
    /// Provider-owned model id.
    pub model: String,
    /// Optional positive output-token cap.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u64>,
}

/// The sole webhook runtime action: create and prompt one root Session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookSessionRequest {
    /// Existing local directory to resolve or create as a Web Workspace.
    pub workspace_path: String,
    /// Explicit Session title.
    pub title: String,
    /// Non-empty initial text prompt.
    pub prompt: String,
    /// Agent composition mounted before publication.
    pub agent_preset: String,
    /// Sandbox and approval preset applied before prompt admission.
    pub permission_preset: String,
    /// Optional explicit route; omission uses the complete current default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<WebhookModelSelection>,
}

/// Handler values validated once at plugin load.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GitHubWebhookHandlerConfig {
    /// Adapter instance name carried to rules.
    pub source: String,
    /// Credential reference containing the shared webhook secret.
    pub secret_env: crate::units::u069c::facades::CredentialRef,
    /// Positive raw body ceiling in bytes.
    pub max_body_bytes: u64,
}
