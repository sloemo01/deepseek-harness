//! Plugin-owned endpoint, billing, credential-order, and original-question logic.
//!
//! The Rust workspace does not yet expose the Cordis `Context`, agents service,
//! or web provider registry in a form this unit may consume without crossing
//! ownership boundaries. This module therefore implements the complete
//! platform-neutral target resolution and prompt-projection behavior behind
//! narrow seams; the composition-root adapter is the missing integration hook.

use std::collections::BTreeMap;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use super::deepseek_search::{
    DEEPSEEK_DEFAULT_COUNT, DEEPSEEK_SEARCH_REQUESTS_PER_SECOND, DEEPSEEK_WEB_API_BASE_URL,
    DeepSeekSearchApiOptions, DeepSeekSearchApiProvider,
};
use super::description::LocalizedDescription;
use super::fetch::{DeepSeekFetchApiOptions, DeepSeekFetchApiProvider};
use super::transport::{
    DeepSeekAuthKind, DeepSeekWebAuth, DeepSeekWebAuthSource, DeepSeekWebCredentialCandidate,
    DeepSeekWebGuidance, DeepSeekWebSubject, is_deepseek_web_auth_ready,
};

/// A live settings value, matching schemastery's `Volatile<T>.get()` reads.
pub struct Volatile<T>(Arc<dyn Fn() -> T + Send + Sync>);

impl<T> Clone for Volatile<T> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<T> Volatile<T> {
    /// Build a live value from its getter.
    pub fn new(get: impl Fn() -> T + Send + Sync + 'static) -> Self {
        Self(Arc::new(get))
    }

    /// Read the current value.
    pub fn get(&self) -> T {
        (self.0)()
    }
}

impl<T: Clone + Send + Sync + 'static> From<T> for Volatile<T> {
    fn from(value: T) -> Self {
        Self::new(move || value.clone())
    }
}

/// Settings read by the next search or fetch without re-registering either provider.
#[derive(Clone)]
pub struct Config {
    /// Search API results per search, from 1 through 50; a smaller request bound wins.
    pub count: Volatile<f64>,
    /// Most Search requests this plugin instance sends in any one-second window.
    pub search_requests_per_second: Volatile<f64>,
    /// Send the triggering user question, bounded to 128 characters, as `ori_question`.
    pub send_original_question: Volatile<bool>,
    /// Credential Search sends without its own endpoint settings.
    pub search_billing: Volatile<Billing>,
    /// Credential Fetch sends without its own endpoint settings.
    pub fetch_billing: Volatile<Billing>,
    /// Own Search API base including its path prefix.
    pub search_base_url: Volatile<Option<String>>,
    /// Own Search API credential reference.
    pub search_api_key_env: Volatile<Option<String>>,
    /// Own Fetch API base including its path prefix.
    pub fetch_base_url: Volatile<Option<String>>,
    /// Own Fetch API credential reference.
    pub fetch_api_key_env: Volatile<Option<String>>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            count: Volatile::from(DEEPSEEK_DEFAULT_COUNT),
            search_requests_per_second: Volatile::from(DEEPSEEK_SEARCH_REQUESTS_PER_SECOND),
            send_original_question: Volatile::from(true),
            search_billing: Volatile::from(Billing::Auto),
            fetch_billing: Volatile::from(Billing::Auto),
            search_base_url: Volatile::from(None),
            search_api_key_env: Volatile::from(None),
            fetch_base_url: Volatile::from(None),
            fetch_api_key_env: Volatile::from(None),
        }
    }
}

/// A configuration value outside the oracle schema.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConfigError(pub String);

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ConfigError {}

impl Config {
    /// Validate the numeric limits the oracle's schema enforces. Billing is a
    /// closed Rust enum, so invalid billing strings are unrepresentable here.
    pub fn validate(&self) -> Result<(), ConfigError> {
        let count = self.count.get();
        if count.fract() != 0.0 || !(1.0..=50.0).contains(&count) {
            return Err(ConfigError(format!(
                "web-deepseek-api.count must be an integer from 1 through 50, got {count}"
            )));
        }
        let requests = self.search_requests_per_second.get();
        if requests.fract() != 0.0 || requests < 1.0 || !requests.is_finite() {
            return Err(ConfigError(format!(
                "web-deepseek-api.searchRequestsPerSecond must be a positive integer, got {requests}"
            )));
        }
        for (field, value) in [
            ("searchApiKeyEnv", self.search_api_key_env.get()),
            ("fetchApiKeyEnv", self.fetch_api_key_env.get()),
        ] {
            if let Some(value) = non_empty(value.as_deref())
                && credential_ref(value).is_err()
            {
                return Err(ConfigError(format!(
                    "web-deepseek-api.{field} must match ^[A-Za-z_][A-Za-z0-9_]*$"
                )));
            }
        }
        Ok(())
    }
}

/// The web seam both providers register into, and the DeepSeek authentication their operations ask for credentials.
pub const INJECT: [&str; 2] = ["web", "deepseekAuth"];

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

/// The initiating agent/session state this plugin reads, narrowed to the two
/// observations the oracle makes through `ctx.agents.currentInitiator()`.
pub trait CurrentInitiator: Send + Sync {
    /// Provider route of the latest model request in the current session, if any.
    fn current_model_provider(&self) -> Option<String>;
    /// Derived messages of the current session, projected for `latest_user_question`.
    fn current_messages(&self) -> Option<Vec<DerivedMessageView>>;
}

/// No initiating agent is active.
pub struct NoInitiator;

impl CurrentInitiator for NoInitiator {
    fn current_model_provider(&self) -> Option<String> {
        None
    }

    fn current_messages(&self) -> Option<Vec<DerivedMessageView>> {
        None
    }
}

/// Read one capability's own endpoint settings and billing from one settings snapshot.
pub fn own_capability_settings(config: &Config, capability: Capability) -> OwnCapabilitySettings {
    match capability {
        Capability::Search => OwnCapabilitySettings {
            base_url: config.search_base_url.get(),
            api_key_env: config.search_api_key_env.get(),
            billing: config.search_billing.get(),
        },
        Capability::Fetch => OwnCapabilitySettings {
            base_url: config.fetch_base_url.get(),
            api_key_env: config.fetch_api_key_env.get(),
            billing: config.fetch_billing.get(),
        },
    }
}

/// Asynchronous readiness callback shape used by the web registry.
pub type ReadyCallback =
    Arc<dyn Fn(Option<String>) -> Pin<Box<dyn Future<Output = bool> + Send>> + Send + Sync>;

/// Registration data of the Search API provider.
pub struct SearchProviderRegistration {
    /// Stable provider id.
    pub id: &'static str,
    /// Localized picker description.
    pub description: LocalizedDescription,
    /// Native provider implementation.
    pub provider: Arc<DeepSeekSearchApiProvider>,
    /// Whether the provider would find a credential for a model route.
    pub ready: ReadyCallback,
}

/// Registration data of the Fetch API provider.
pub struct FetchProviderRegistration {
    /// Stable provider id.
    pub id: &'static str,
    /// Localized picker description.
    pub description: LocalizedDescription,
    /// Native provider implementation.
    pub provider: Arc<DeepSeekFetchApiProvider>,
    /// Whether the provider would find a credential for a model route.
    pub ready: ReadyCallback,
}

/// The pair `apply` registers in `ctx.web`.
pub struct WebDeepSeekApiRegistrations {
    /// Search provider registration.
    pub search: SearchProviderRegistration,
    /// Fetch provider registration.
    pub fetch: FetchProviderRegistration,
}

/// The web provider registry this plugin registers into. Implementations are
/// owned by the web runtime and owe effect disposal when their composition is
/// torn down, exactly as Cordis effects do in the TypeScript host.
pub trait WebProviderRegistry: Send + Sync {
    /// Register the Search API provider.
    fn register_search_provider(&self, registration: SearchProviderRegistration);
    /// Register the Fetch API provider.
    fn register_fetch_provider(&self, registration: FetchProviderRegistration);
}

fn target_or_panic(
    service: &Arc<dyn DeepSeekAuthService>,
    capability: Capability,
    own: OwnCapabilitySettings,
    llm_provider: Option<&str>,
) -> CapabilityTarget {
    resolve_target(service.as_ref(), capability, &own, llm_provider).unwrap_or_else(|error| {
        panic!("web-deepseek-api credential reference cannot be represented: {error}")
    })
}

fn ready_callback(
    service: Arc<dyn DeepSeekAuthService>,
    config: Config,
    capability: Capability,
) -> ReadyCallback {
    Arc::new(move |llm_provider| {
        let service = Arc::clone(&service);
        let config = config.clone();
        Box::pin(async move {
            let target = target_or_panic(
                &service,
                capability,
                own_capability_settings(&config, capability),
                llm_provider.as_deref(),
            );
            is_deepseek_web_auth_ready(&target.auth).await
        })
    })
}

/// Build the exact provider pair and readiness callbacks the TypeScript `apply`
/// registers. Registration itself is owned by the web runtime outside this unit.
pub fn build_provider_registrations(
    config: Config,
    service: Arc<dyn DeepSeekAuthService>,
    initiator: Arc<dyn CurrentInitiator>,
) -> Result<WebDeepSeekApiRegistrations, ConfigError> {
    config.validate()?;

    let search_config = config.clone();
    let search_service = Arc::clone(&service);
    let search_initiator = Arc::clone(&initiator);
    let search = DeepSeekSearchApiProvider::new(move || {
        let target = target_or_panic(
            &search_service,
            Capability::Search,
            own_capability_settings(&search_config, Capability::Search),
            search_initiator.current_model_provider().as_deref(),
        );
        let original_question = search_config.send_original_question.get().then(|| {
            let initiator = Arc::clone(&search_initiator);
            Arc::new(move || {
                initiator
                    .current_messages()
                    .as_deref()
                    .and_then(latest_user_question)
            }) as super::deepseek_search::OriginalQuestion
        });
        DeepSeekSearchApiOptions {
            auth: target.auth,
            guidance: target.guidance,
            count: search_config.count.get(),
            requests_per_second: search_config.search_requests_per_second.get(),
            original_question,
        }
    })
    .map_err(|error| ConfigError(error.message))?;

    let fetch_config = config.clone();
    let fetch_service = Arc::clone(&service);
    let fetch_initiator = Arc::clone(&initiator);
    let fetch = DeepSeekFetchApiProvider::new(move || {
        let target = target_or_panic(
            &fetch_service,
            Capability::Fetch,
            own_capability_settings(&fetch_config, Capability::Fetch),
            fetch_initiator.current_model_provider().as_deref(),
        );
        DeepSeekFetchApiOptions {
            auth: target.auth,
            guidance: target.guidance,
        }
    })
    .map_err(|error| ConfigError(error.message))?;

    let search = Arc::new(search);
    let fetch = Arc::new(fetch);
    Ok(WebDeepSeekApiRegistrations {
        search: SearchProviderRegistration {
            id: super::deepseek_search::DEEPSEEK_SEARCH_API_PROVIDER_ID,
            description: search.description(),
            provider: Arc::clone(&search),
            ready: ready_callback(Arc::clone(&service), config.clone(), Capability::Search),
        },
        fetch: FetchProviderRegistration {
            id: super::fetch::DEEPSEEK_FETCH_API_PROVIDER_ID,
            description: fetch.description(),
            provider: Arc::clone(&fetch),
            ready: ready_callback(service, config, Capability::Fetch),
        },
    })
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

/// Register the Search API and Fetch API providers over one live settings
/// section. This is the native equivalent of the oracle's exported `apply`;
/// the registry implementation owns Cordis-style effect disposal.
pub fn apply(
    registry: &dyn WebProviderRegistry,
    config: Config,
    service: Arc<dyn DeepSeekAuthService>,
    initiator: Arc<dyn CurrentInitiator>,
) -> Result<(), ConfigError> {
    let registrations = build_provider_registrations(config, service, initiator)?;
    registry.register_search_provider(registrations.search);
    registry.register_fetch_provider(registrations.fetch);
    Ok(())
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
