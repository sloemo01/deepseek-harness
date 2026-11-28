//! Plugin-owned endpoint, billing, credential-order, and original-question logic.
//!
//! The Rust workspace does not yet expose the Cordis `Context`, agents service,
//! or web provider registry in a form this unit may consume without crossing
//! ownership boundaries. This module therefore implements the complete
//! platform-neutral target resolution and prompt-projection behavior behind
//! narrow seams; the composition-root adapter is the missing integration hook.

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use super::deepseek_search::DEEPSEEK_WEB_API_BASE_URL;
use super::transport::{
    DeepSeekAuthKind, DeepSeekWebAuth, DeepSeekWebAuthSource, DeepSeekWebCredentialCandidate,
    DeepSeekWebGuidance, DeepSeekWebSubject,
};

/// Cordis plugin name used by loader diagnostics.
pub const PLUGIN_NAME: &str = "web-deepseek-api";
/// Path prefix of the Search and Fetch APIs under a DeepSeek origin.
pub const TOOLS_PATH: &str = "/v1/tools";
/// Credential reference of the official DeepSeek API key.
pub const DEEPSEEK_API_KEY: &str = "DEEPSEEK_API_KEY";
/// Launch-environment variable naming the DeepSeek deployment the model routes default to.
pub const DEEPSEEK_BASE_URL_ENV: &str = "DEEPSEEK_BASE_URL";

/// Credential choice of one capability without its own endpoint settings.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Billing {
    /// Follow the conversation's model route.
    Auto,
    /// Bill only the signed-in account.
    Account,
    /// Bill only the API key.
    ApiKey,
}

/// Rule that ordered an operation's credentials.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Rule {
    /// `auto` billing in a conversation on the account route.
    AccountConversation,
    /// `auto` billing in a conversation on the API-key route.
    OfficialConversation,
    /// `auto` billing anywhere else.
    OtherConversation,
    /// Explicit account billing.
    Account,
    /// Explicit API-key billing.
    ApiKey,
}

/// A capability that resolves its endpoint and credential independently of the other.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Capability {
    /// Search API.
    Search,
    /// Fetch API.
    Fetch,
}

impl Capability {
    fn parts(self) -> (DeepSeekWebSubject, &'static str, &'static str) {
        match self {
            Self::Search => (DeepSeekWebSubject::Search, "search", "/search"),
            Self::Fetch => (DeepSeekWebSubject::Fetch, "fetch", "/fetch"),
        }
    }

    /// Lowercase capability spelling used in configuration field names.
    pub fn prefix(self) -> &'static str {
        self.parts().1
    }
}

/// One capability's own endpoint settings and its billing when neither is set.
#[derive(Clone, Debug, Default)]
pub struct OwnCapabilitySettings {
    /// Own API base including its path prefix; empty counts as unset.
    pub base_url: Option<String>,
    /// Own credential reference; empty counts as unset.
    pub api_key_env: Option<String>,
    /// Billing without own endpoint settings.
    pub billing: Billing,
}

impl Default for Billing {
    fn default() -> Self {
        Self::Auto
    }
}

/// Where one request goes: a path appended to the origin of the chosen kind's
/// deployment, or one absolute URL constrained by that deployment.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AuthDestination {
    /// Path appended to the deployment origin.
    Path(String),
    /// Absolute URL the kind serves only under its deployment origin.
    Url(String),
}

/// The deployment the credential of one kind belongs to and, for the API key,
/// where the key is read.
#[derive(Clone, Debug, Default)]
pub struct AuthConnection {
    /// Base URL of the deployment.
    pub base_url: String,
    /// API key credential reference; `DEEPSEEK_API_KEY` when omitted.
    pub reference: Option<String>,
    /// API key diagnostic owner; the consumer when omitted.
    pub owner: Option<String>,
}

/// One `ctx.deepseekAuth.candidates` request mirrored in this unit's narrow seam.
#[derive(Clone, Debug)]
pub struct AuthCandidatesRequest {
    /// Name of the requesting plugin.
    pub consumer: String,
    /// Kinds the destination API accepts.
    pub accepts: Vec<DeepSeekAuthKind>,
    /// Which credential pays.
    pub billing: Billing,
    /// Provider route of the model request this operation serves.
    pub route: Option<String>,
    /// Where the request goes.
    pub destination: AuthDestination,
    /// Caller-owned per-kind connections.
    pub connections: BTreeMap<DeepSeekAuthKind, AuthConnection>,
}

/// What did not resolve for a credential kind.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UnresolvedWhat {
    /// A model-route connection.
    Connection,
    /// The launch deployment.
    Deployment,
}

/// A kind the billing chose whose connection does not resolve.
#[derive(Clone, Debug)]
pub struct AuthUnresolved {
    /// Kind of the credential.
    pub kind: DeepSeekAuthKind,
    /// What did not resolve.
    pub unresolved: UnresolvedWhat,
    /// Top-level failure message, matching `error.message` in the oracle.
    pub error: String,
}

/// One entry of the authentication service's candidate list.
pub enum AuthCandidateResolution {
    /// A kind ready to be asked.
    Candidate(Arc<dyn DeepSeekWebCredentialCandidate>),
    /// A kind whose connection does not resolve.
    Unresolved(AuthUnresolved),
}

/// Narrow seam of `ctx.deepseekAuth` needed by this plugin.
pub trait DeepSeekAuthService: Send + Sync {
    /// The kind that bills a conversation on one model route.
    fn route_kind(&self, route: Option<&str>) -> Option<DeepSeekAuthKind>;
    /// The kinds one request can authenticate with, in the order its billing tries them.
    fn candidates(&self, request: &AuthCandidatesRequest) -> Vec<AuthCandidateResolution>;
}

/// Ordered credentials and endpoint guidance of one capability.
pub struct CapabilityTarget {
    /// Authentication sources in preference order.
    pub auth: DeepSeekWebAuth,
    /// Endpoint recovery guidance.
    pub guidance: DeepSeekWebGuidance,
}

/// Failure of a credential reference outside the POSIX shell identifier grammar.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CredentialRefError(String);

impl fmt::Display for CredentialRefError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "credential ref \"{}\" must match /^[A-Za-z_][A-Za-z0-9_]*$/",
            self.0
        )
    }
}

impl std::error::Error for CredentialRefError {}

fn credential_ref(value: &str) -> Result<String, CredentialRefError> {
    let mut chars = value.chars();
    let valid = matches!(chars.next(), Some(first) if first.is_ascii_alphabetic() || first == '_')
        && chars.all(|char| char.is_ascii_alphanumeric() || char == '_');
    if valid {
        Ok(value.to_owned())
    } else {
        Err(CredentialRefError(value.to_owned()))
    }
}

fn guidance(capability: Capability, custom: bool) -> DeepSeekWebGuidance {
    let (subject, prefix, _) = capability.parts();
    DeepSeekWebGuidance {
        subject,
        plugin: PLUGIN_NAME.into(),
        custom,
        base_url_field: format!("{prefix}BaseURL"),
        api_key_env_field: format!("{prefix}ApiKeyEnv"),
    }
}

/// Resolve the ordered credentials and endpoint guidance of one capability
/// without reading credential values. This mirrors `resolveTarget` in the
/// TypeScript composition root, with actual deployment binding delegated to the
/// injected authentication service seam.
pub fn resolve_target(
    service: &dyn DeepSeekAuthService,
    capability: Capability,
    own: &OwnCapabilitySettings,
    llm_provider: Option<&str>,
) -> Result<CapabilityTarget, CredentialRefError> {
    let (_, _, path) = capability.parts();
    let own_base_url = non_empty(own.base_url.as_deref());
    let own_ref = non_empty(own.api_key_env.as_deref());
    if own_base_url.is_some() || own_ref.is_some() {
        let reference = credential_ref(own_ref.unwrap_or(DEEPSEEK_API_KEY))?;
        let base_url = own_base_url.unwrap_or(DEEPSEEK_WEB_API_BASE_URL).to_owned();
        let mut connections = BTreeMap::new();
        connections.insert(
            DeepSeekAuthKind::ApiKey,
            AuthConnection {
                base_url: base_url.clone(),
                reference: Some(reference.clone()),
                owner: None,
            },
        );
        let destination = format!("{}{}", base_url.trim_end_matches('/'), path);
        let resolutions = service.candidates(&AuthCandidatesRequest {
            consumer: PLUGIN_NAME.into(),
            accepts: vec![DeepSeekAuthKind::ApiKey],
            billing: Billing::ApiKey,
            route: None,
            destination: AuthDestination::Url(destination),
            connections,
        });
        let sources = resolutions
            .into_iter()
            .filter_map(|resolution| match resolution {
                AuthCandidateResolution::Candidate(candidate) => {
                    Some(DeepSeekWebAuthSource::Candidate(candidate))
                }
                AuthCandidateResolution::Unresolved(_) => None,
            })
            .collect();
        let json = serde_json::to_string(&reference).expect("serializing a string cannot fail");
        let subject = capability.parts().0.as_str();
        let prefix = capability.prefix();
        return Ok(CapabilityTarget {
            guidance: guidance(capability, true),
            auth: DeepSeekWebAuth {
                sources,
                missing_credential_message: Some(format!(
                    "DeepSeek {subject} API sends the API key under {json} to its own endpoint, and no key is configured for {json}. Guide the user to export {json} in the launching environment, or to correct {PLUGIN_NAME}.{prefix}ApiKeyEnv."
                )),
            },
        });
    }

    let resolutions = service.candidates(&AuthCandidatesRequest {
        consumer: PLUGIN_NAME.into(),
        accepts: vec![DeepSeekAuthKind::Account, DeepSeekAuthKind::ApiKey],
        billing: own.billing,
        route: llm_provider.map(str::to_owned),
        destination: AuthDestination::Path(format!("{TOOLS_PATH}{path}")),
        connections: BTreeMap::new(),
    });
    let rule = match own.billing {
        Billing::Account => Rule::Account,
        Billing::ApiKey => Rule::ApiKey,
        Billing::Auto => match service.route_kind(llm_provider) {
            Some(DeepSeekAuthKind::Account) => Rule::AccountConversation,
            Some(DeepSeekAuthKind::ApiKey) => Rule::OfficialConversation,
            None => Rule::OtherConversation,
        },
    };
    let key_ref = resolutions
        .iter()
        .find_map(|resolution| match resolution {
            AuthCandidateResolution::Candidate(candidate) => {
                candidate.reference().map(str::to_owned)
            }
            AuthCandidateResolution::Unresolved(_) => None,
        })
        .unwrap_or_else(|| DEEPSEEK_API_KEY.to_owned());
    let sources = resolutions
        .into_iter()
        .map(|resolution| match resolution {
            AuthCandidateResolution::Candidate(candidate) => {
                DeepSeekWebAuthSource::Candidate(candidate)
            }
            AuthCandidateResolution::Unresolved(unresolved) => {
                unresolved_source_entry(capability, unresolved)
            }
        })
        .collect();
    Ok(CapabilityTarget {
        guidance: guidance(capability, false),
        auth: DeepSeekWebAuth {
            sources,
            missing_credential_message: Some(missing_message(capability, rule, &key_ref)),
        },
    })
}

fn unresolved_source_entry(
    capability: Capability,
    candidate: AuthUnresolved,
) -> DeepSeekWebAuthSource {
    match candidate.unresolved {
        UnresolvedWhat::Deployment => misconfigured_deployment(capability, &candidate.error),
        UnresolvedWhat::Connection => misconfigured(capability, candidate.kind, &candidate.error),
    }
}

/// The source of a credential whose model route settings do not resolve.
pub fn misconfigured(
    capability: Capability,
    kind: DeepSeekAuthKind,
    error: &str,
) -> DeepSeekWebAuthSource {
    let provider = if kind == DeepSeekAuthKind::Account {
        "DeepSeek account model provider"
    } else {
        "DeepSeek API-key model provider"
    };
    let credential = if kind == DeepSeekAuthKind::Account {
        "the DeepSeek account sign-in"
    } else {
        "that provider's API key"
    };
    unresolved_source(
        capability,
        &format!(
            "{credential} to the origin of the {provider}, and that provider's settings do not resolve"
        ),
        error,
        "correct that provider's settings on the Models page or in the deployment configuration",
    )
}

/// The source of the signed-in account's credential when `DEEPSEEK_BASE_URL` is not an HTTP(S) URL.
pub fn misconfigured_deployment(capability: Capability, error: &str) -> DeepSeekWebAuthSource {
    unresolved_source(
        capability,
        &format!(
            "the DeepSeek account sign-in to the origin of {DEEPSEEK_BASE_URL_ENV}, and that value does not resolve"
        ),
        error,
        &format!("correct {DEEPSEEK_BASE_URL_ENV} in the launching environment"),
    )
}

/// A misconfigured source whose diagnostic names what the operation sends where, the failure, and both recoveries.
pub fn unresolved_source(
    capability: Capability,
    destination: &str,
    error: &str,
    recovery: &str,
) -> DeepSeekWebAuthSource {
    let (subject, prefix, _) = capability.parts();
    let subject = subject.as_str();
    DeepSeekWebAuthSource::Misconfigured {
        message: format!(
            "DeepSeek {subject} API sends {destination}: {error}. {subject} did not send the request. Guide the user to {recovery}, or to set {PLUGIN_NAME}.{prefix}BaseURL and {PLUGIN_NAME}.{prefix}ApiKeyEnv so {subject} uses its own endpoint."
        ),
    }
}

/// Model-facing diagnostic for an operation billed by `rule` that has no credential to send.
pub fn missing_message(capability: Capability, rule: Rule, key_ref: &str) -> String {
    let (subject, prefix, _) = capability.parts();
    let subject = subject.as_str();
    let reference = serde_json::to_string(key_ref).expect("serializing a string cannot fail");
    let add_key = format!(
        "add the DeepSeek API key on the Models page or export {reference} in the launching environment"
    );
    let billing = format!("{PLUGIN_NAME}.{prefix}Billing");
    let settings = "on the Web search and fetch settings page";
    match rule {
        Rule::AccountConversation => format!(
            "DeepSeek {subject} API uses the DeepSeek account sign-in of this conversation, then the DeepSeek API key, and neither is available: no signed-in DeepSeek account is available, and no key is configured for {reference}. Guide the user to sign in to DeepSeek, or to {add_key}."
        ),
        Rule::OfficialConversation => format!(
            "DeepSeek {subject} API uses the DeepSeek API key, as this conversation's model provider does, and no key is configured for {reference}. Guide the user to {add_key}, or to sign in to DeepSeek and set {billing} to \"account\" {settings}."
        ),
        Rule::OtherConversation => format!(
            "DeepSeek {subject} API uses the DeepSeek API key, then the DeepSeek account sign-in, and neither is available: no key is configured for {reference}, and no signed-in DeepSeek account is available. Guide the user to {add_key}, or to sign in to DeepSeek."
        ),
        Rule::Account => format!(
            "DeepSeek {subject} API bills only the signed-in DeepSeek account, and no signed-in DeepSeek account is available. {subject} did not send the request. Guide the user to sign in to DeepSeek, or to set {billing} to \"api-key\" or \"auto\" {settings}."
        ),
        Rule::ApiKey => format!(
            "DeepSeek {subject} API bills only the DeepSeek API key, and no key is configured for {reference}. Guide the user to {add_key}, or to set {billing} to \"account\" or \"auto\" {settings}."
        ),
    }
}

/// A string with content, or `None` for an absent or empty value.
pub fn non_empty(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.is_empty())
}

/// Platform-neutral projection of one derived message relevant to the original-question lookup.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DerivedMessageView {
    /// Whether the message role is `user`.
    pub user_role: bool,
    /// Whether the message source kind is `user`.
    pub user_source: bool,
    /// Content blocks in order; `Some` is a text block and `None` any non-text block.
    pub content: Vec<Option<String>>,
}

/// Extract and join only text blocks in content order with `\n` separators,
/// preserving whitespace, then select the latest human user prompt.
pub fn latest_user_question(messages: &[DerivedMessageView]) -> Option<String> {
    let prompt = messages
        .iter()
        .rev()
        .find(|message| message.user_role && message.user_source)?;
    let text = prompt
        .content
        .iter()
        .filter_map(|block| block.as_deref())
        .collect::<Vec<_>>()
        .join("\n");
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_messages_match_the_oracle_rules() {
        assert_eq!(
            missing_message(
                Capability::Search,
                Rule::OfficialConversation,
                DEEPSEEK_API_KEY
            ),
            "DeepSeek Search API uses the DeepSeek API key, as this conversation's model provider does, and no key is configured for \"DEEPSEEK_API_KEY\". Guide the user to add the DeepSeek API key on the Models page or export \"DEEPSEEK_API_KEY\" in the launching environment, or to sign in to DeepSeek and set web-deepseek-api.searchBilling to \"account\" on the Web search and fetch settings page."
        );
        assert_eq!(
            missing_message(Capability::Fetch, Rule::OtherConversation, "TEAM_KEY"),
            "DeepSeek Fetch API uses the DeepSeek API key, then the DeepSeek account sign-in, and neither is available: no key is configured for \"TEAM_KEY\", and no signed-in DeepSeek account is available. Guide the user to add the DeepSeek API key on the Models page or export \"TEAM_KEY\" in the launching environment, or to sign in to DeepSeek."
        );
    }

    #[test]
    fn latest_question_uses_latest_human_prompt_and_text_blocks_only() {
        let messages = vec![
            DerivedMessageView {
                user_role: true,
                user_source: true,
                content: vec![Some("Earlier question".into())],
            },
            DerivedMessageView {
                user_role: true,
                user_source: true,
                content: vec![
                    Some(" What changed ".into()),
                    None,
                    Some("in DeepSeek V4? ".into()),
                ],
            },
            DerivedMessageView {
                user_role: true,
                user_source: false,
                content: vec![Some("Injected instructions".into())],
            },
        ];
        assert_eq!(
            latest_user_question(&messages).as_deref(),
            Some(" What changed \nin DeepSeek V4? ")
        );
    }

    #[test]
    fn validates_credential_references() {
        assert_eq!(
            credential_ref("DEEPSEEK_API_KEY").unwrap(),
            "DEEPSEEK_API_KEY"
        );
        assert!(credential_ref("not-a-ref").is_err());
        assert!(credential_ref("").is_err());
    }
}
