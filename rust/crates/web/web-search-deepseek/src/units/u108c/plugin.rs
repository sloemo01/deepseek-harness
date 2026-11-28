//! Platform-neutral plugin composition logic from `index.ts`.
//!
//! The concrete Cordis web registry, agent-initiator scope, session append operation, and
//! DeepSeek auth service are integration seams outside this unit. This module keeps the
//! provider's configuration, route-selection, authorization-request, and readiness rules here so
//! those integrations do not duplicate business logic.

use async_trait::async_trait;
use dsh_web_web::units::u109b::{CancellationToken, WebError};
use std::{collections::BTreeMap, error::Error, fmt, sync::Arc};

use super::provider::{
    DEEPSEEK_DEFAULT_API_VERSION, DEEPSEEK_DEFAULT_BASE_URL, DEEPSEEK_DEFAULT_MAX_TOKENS,
    DEEPSEEK_DEFAULT_MAX_USES, DEEPSEEK_DEFAULT_MODEL, DeepSeekSearchProviderOptions,
    SearchAuthorization, SearchAuthorizeError, SearchAuthorizer, SearchCredentialKind,
    SearchRequestRecorder,
};
use super::types::DeepSeekSearchLlmRequest;

pub const NAME: &str = "web-search-deepseek";
pub const INJECT: [&str; 2] = ["web", "deepseekAuth"];
pub const DEFAULT_API_KEY_ENV: &str = "DEEPSEEK_API_KEY";
pub const SEARCH_BASE_URL_ENV: &str = "DEEPSEEK_SEARCH_BASE_URL";
pub const WEB_SEARCH_DEEPSEEK_SETTINGS_NAMESPACE: &str = "web-search-deepseek";

/// Plugin metadata localization shipped in the package locale files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PluginMetaLocalization {
    pub title: &'static str,
    pub description: Option<&'static str>,
}

/// Metadata by locale; English intentionally has no description in the oracle files.
pub const PLUGIN_META_EN: PluginMetaLocalization = PluginMetaLocalization {
    title: "web-search-deepseek",
    description: None,
};
pub const PLUGIN_META_ZH: PluginMetaLocalization = PluginMetaLocalization {
    title: "DeepSeek 网页搜索",
    description: Some("通过 DeepSeek 提供网页搜索结果。"),
};
pub const PLUGIN_META_JA: PluginMetaLocalization = PluginMetaLocalization {
    title: "DeepSeek Web 検索",
    description: Some("DeepSeek を通じて Web 検索結果を提供します。"),
};
pub const PLUGIN_META_ES: PluginMetaLocalization = PluginMetaLocalization {
    title: "DeepSeek búsqueda web",
    description: Some("Ofrecer resultados de búsqueda web a través de DeepSeek."),
};
pub const PLUGIN_META_FR: PluginMetaLocalization = PluginMetaLocalization {
    title: "DeepSeek recherche sur le Web",
    description: Some("Présentez les résultats de recherche sur le Web via DeepSeek."),
};
pub const PLUGIN_META_DE: PluginMetaLocalization = PluginMetaLocalization {
    title: "DeepSeek Websuche",
    description: Some("Stellen Sie Websuchergebnisse über DeepSeek bereit."),
};
pub const PLUGIN_META_RU: PluginMetaLocalization = PluginMetaLocalization {
    title: "DeepSeek веб-поиск",
    description: Some("Предоставляйте результаты веб-поиска через DeepSeek."),
};
pub const PLUGIN_META_PT: PluginMetaLocalization = PluginMetaLocalization {
    title: "DeepSeek pesquisa na web",
    description: Some("Veicule resultados de pesquisa na Web por meio de DeepSeek."),
};

/// Plugin config after schema defaults. Volatile in TypeScript means each operation rereads it;
/// Rust integrations therefore rebuild or reproject this value before constructing the operation
/// options thunk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WebSearchDeepseekConfig {
    /// Literal DeepSeek API key; prefer `api_key_env` so no secret enters configuration files.
    pub api_key: Option<String>,
    /// Credential reference resolved for each search; defaults to `DEEPSEEK_API_KEY`.
    pub api_key_env: String,
    /// Anthropic-compatible endpoint base; `/messages` is appended.
    pub base_url: Option<String>,
    /// Anthropic-format model name.
    pub model: String,
    /// `anthropic-version` header value.
    pub api_version: String,
    /// Upper bound on generated tokens for the Messages request.
    pub max_tokens: usize,
    /// Maximum `web_search` server-tool uses per request.
    pub max_uses: usize,
}

impl Default for WebSearchDeepseekConfig {
    fn default() -> Self {
        Self {
            api_key: None,
            api_key_env: DEFAULT_API_KEY_ENV.into(),
            base_url: None,
            model: DEEPSEEK_DEFAULT_MODEL.into(),
            api_version: DEEPSEEK_DEFAULT_API_VERSION.into(),
            max_tokens: DEEPSEEK_DEFAULT_MAX_TOKENS,
            max_uses: DEEPSEEK_DEFAULT_MAX_USES,
        }
    }
}

impl WebSearchDeepseekConfig {
    /// Validate the integer bounds the schemastery config schema enforces at plugin construction.
    pub fn validate(&self) -> Result<(), String> {
        if self.max_tokens < 1 {
            return Err("maxTokens expected number >= 1".into());
        }
        if self.max_uses < 1 {
            return Err("maxUses expected number >= 1".into());
        }
        credential_ref(&self.api_key_env).map_err(|error| error.to_string())?;
        Ok(())
    }
}

/// Whether a raw string could name a credential reference at all.
pub fn is_credential_ref_name(value: &str) -> bool {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|char| char.is_ascii_alphanumeric() || char == '_')
}

/// Branding failure for a reference outside the POSIX shell identifier grammar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CredentialRefError(String);

impl fmt::Display for CredentialRefError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "credential ref \"{}\" must match /^[A-Za-z_][A-Za-z0-9_]*$/",
            self.0
        )
    }
}

impl Error for CredentialRefError {}

/// Brand a raw string as a credential reference, mirroring `credentialRef` in the credentials package.
pub fn credential_ref(value: &str) -> Result<String, CredentialRefError> {
    if is_credential_ref_name(value) {
        Ok(value.to_owned())
    } else {
        Err(CredentialRefError(value.to_owned()))
    }
}

/// Which credential pays for an operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthBilling {
    Auto,
    ApiKey,
    Account,
}

/// Request header an API key is sent in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ApiKeyHeader {
    Authorization,
    XApiKey,
}

/// The deployment and reference of the provider-owned API-key connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuthConnection {
    pub base_url: String,
    pub reference: String,
}

/// One authorization request exactly as `index.ts` constructs it for this provider.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SearchAuthRequest {
    pub consumer: String,
    pub accepts: Vec<SearchCredentialKind>,
    pub billing: AuthBilling,
    pub route: Option<String>,
    pub destination_url: String,
    pub connections: BTreeMap<SearchCredentialKindKey, AuthConnection>,
    pub api_key_headers: Vec<ApiKeyHeader>,
}

/// BTreeMap key spelling of the credential kind; kept distinct because the provider-facing kind is
/// not ordered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SearchCredentialKindKey {
    ApiKey,
    Account,
}

impl From<SearchCredentialKind> for SearchCredentialKindKey {
    fn from(kind: SearchCredentialKind) -> Self {
        match kind {
            SearchCredentialKind::ApiKey => Self::ApiKey,
            SearchCredentialKind::Account => Self::Account,
        }
    }
}

/// Narrow facade of `ctx.deepseekAuth` used by this plugin.
#[async_trait]
pub trait DeepSeekAuthFacade: Send + Sync {
    fn route_kind(&self, route: Option<&str>) -> Option<SearchCredentialKind>;
    async fn authorize(
        &self,
        request: &SearchAuthRequest,
        signal: &CancellationToken,
    ) -> Result<Option<SearchAuthorization>, SearchAuthorizeError>;
    fn candidates(&self, request: &SearchAuthRequest) -> Vec<SearchAuthCandidateResolution>;
}

/// One readiness candidate or an unresolved route/connection.
pub enum SearchAuthCandidateResolution {
    Unresolved,
    Candidate(Box<dyn SearchCredentialCandidate>),
}

/// Presence check of one candidate without validating its value or contacting the destination.
#[async_trait]
pub trait SearchCredentialCandidate: Send + Sync {
    async fn configured(&self) -> Result<bool, SearchAuthorizeError>;
}

/// Host facts `index.ts` reads from the launch environment, current initiator, and session log.
pub trait WebSearchDeepseekHost: Send + Sync {
    fn launch_environment_value(&self, name: &str) -> Option<String>;
    /// Provider route recorded by the latest model request of the initiating session.
    fn current_initiator_route(&self) -> Option<String>;
    /// Append `web/deepseek-search-llm-request` to the initiating session.
    fn record_llm_request(&self, request: &DeepSeekSearchLlmRequest) -> Result<(), WebError>;
}

/// The authorization request `index.ts` builds for one route and endpoint.
pub fn auth_request(
    auth: &dyn DeepSeekAuthFacade,
    route: Option<&str>,
    endpoint: &str,
    literal_api_key: Option<&str>,
    base_url: &str,
    reference: &str,
) -> Option<SearchAuthRequest> {
    // The account sign-in pays only for a conversation on the account route, and only through that route.
    let account_conversation = auth.route_kind(route) == Some(SearchCredentialKind::Account);
    if literal_api_key.is_some() && !account_conversation {
        return None;
    }
    let mut connections = BTreeMap::new();
    connections.insert(
        SearchCredentialKindKey::ApiKey,
        AuthConnection {
            base_url: base_url.to_owned(),
            reference: reference.to_owned(),
        },
    );
    Some(SearchAuthRequest {
        consumer: NAME.into(),
        accepts: if literal_api_key.is_none() {
            vec![SearchCredentialKind::Account, SearchCredentialKind::ApiKey]
        } else {
            vec![SearchCredentialKind::Account]
        },
        billing: if account_conversation {
            AuthBilling::Auto
        } else {
            AuthBilling::ApiKey
        },
        route: route.map(str::to_owned),
        destination_url: endpoint.to_owned(),
        connections,
        api_key_headers: vec![ApiKeyHeader::XApiKey, ApiKeyHeader::Authorization],
    })
}

/// Authorizer closure captured in the provider options. It rereads the initiating route on every
/// search, while the endpoint, key reference, and literal-key policy come from the same options snapshot.
pub struct PluginSearchAuthorizer {
    auth: Arc<dyn DeepSeekAuthFacade>,
    host: Arc<dyn WebSearchDeepseekHost>,
    literal_api_key: Option<String>,
    base_url: String,
    reference: String,
}

impl PluginSearchAuthorizer {
    pub fn new(
        auth: Arc<dyn DeepSeekAuthFacade>,
        host: Arc<dyn WebSearchDeepseekHost>,
        literal_api_key: Option<String>,
        base_url: String,
        reference: String,
    ) -> Self {
        Self {
            auth,
            host,
            literal_api_key,
            base_url,
            reference,
        }
    }
}

#[async_trait]
impl SearchAuthorizer for PluginSearchAuthorizer {
    async fn authorize(
        &self,
        endpoint: &str,
        signal: &CancellationToken,
    ) -> Result<Option<SearchAuthorization>, SearchAuthorizeError> {
        let route = self.host.current_initiator_route();
        let Some(request) = auth_request(
            self.auth.as_ref(),
            route.as_deref(),
            endpoint,
            self.literal_api_key.as_deref(),
            &self.base_url,
            &self.reference,
        ) else {
            return Ok(None);
        };
        self.auth.authorize(&request, signal).await
    }
}

struct HostRequestRecorder(Arc<dyn WebSearchDeepseekHost>);

impl SearchRequestRecorder for HostRequestRecorder {
    fn record(&self, request: &DeepSeekSearchLlmRequest) -> Result<(), WebError> {
        self.0.record_llm_request(request)
    }
}

/// Project one resolved section into the options the provider serves its next search with.
pub fn resolve_options(
    host: Arc<dyn WebSearchDeepseekHost>,
    auth: Arc<dyn DeepSeekAuthFacade>,
    config: &WebSearchDeepseekConfig,
) -> Result<DeepSeekSearchProviderOptions, CredentialRefError> {
    let reference = credential_ref(&config.api_key_env)?;
    let literal_api_key = config
        .api_key
        .as_ref()
        .filter(|key| !key.is_empty())
        .cloned();
    let base_url = config
        .base_url
        .clone()
        .or_else(|| host.launch_environment_value(SEARCH_BASE_URL_ENV))
        .unwrap_or_else(|| DEEPSEEK_DEFAULT_BASE_URL.into());
    let authorizer = PluginSearchAuthorizer::new(
        auth,
        host.clone(),
        literal_api_key.clone(),
        base_url.clone(),
        reference.clone(),
    );
    Ok(DeepSeekSearchProviderOptions {
        authorize: Some(Arc::new(authorizer)),
        api_key: literal_api_key,
        api_key_env: Some(reference),
        base_url,
        model: config.model.clone(),
        api_version: config.api_version.clone(),
        max_tokens: config.max_tokens,
        max_uses: config.max_uses,
        record_request: Some(Arc::new(HostRequestRecorder(host))),
    })
}

/// Inputs `searchConfigured` reads from one options snapshot.
pub struct SearchConfiguredInput<'a> {
    pub literal_api_key: Option<&'a str>,
    pub base_url: &'a str,
    pub reference: &'a str,
}

/// Whether the search a model request on `route` would make has a credential, checked in the order
/// the search resolves them. An unresolved route or failed read answers false immediately.
pub async fn search_configured(
    auth: &dyn DeepSeekAuthFacade,
    input: SearchConfiguredInput<'_>,
    route: Option<&str>,
) -> bool {
    let endpoint = format!("{}/messages", input.base_url);
    let request = auth_request(
        auth,
        route,
        &endpoint,
        input.literal_api_key,
        input.base_url,
        input.reference,
    );
    if let Some(request) = request {
        for candidate in auth.candidates(&request) {
            match candidate {
                SearchAuthCandidateResolution::Unresolved => return false,
                SearchAuthCandidateResolution::Candidate(candidate) => {
                    match candidate.configured().await {
                        Ok(true) => return true,
                        Ok(false) => {}
                        Err(_) => return false,
                    }
                }
            }
        }
    }
    input.literal_api_key.is_some()
}

/// Failure to construct the plugin provider.
#[derive(Debug)]
pub enum CreateProviderError {
    /// `apiKeyEnv` is outside the credential-reference grammar.
    CredentialRef(CredentialRefError),
    /// The native HTTP client could not be created.
    HttpClient(String),
}

impl fmt::Display for CreateProviderError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CredentialRef(error) => fmt::Display::fmt(error, formatter),
            Self::HttpClient(message) => formatter.write_str(message),
        }
    }
}

impl Error for CreateProviderError {}

/// Construct the provider `apply` registers. The configuration thunk is evaluated once at each
/// operation's entry, preserving volatile-settings semantics and the one-search/one-section snapshot.
pub fn create_provider(
    host: Arc<dyn WebSearchDeepseekHost>,
    auth: Arc<dyn DeepSeekAuthFacade>,
    config: impl Fn() -> WebSearchDeepseekConfig + Send + Sync + 'static,
) -> Result<super::provider::DeepSeekSearchProvider, CreateProviderError> {
    // Validate the current section at construction. Schemastery owns integer validation; the
    // credential-reference brand is the one resolution failure this function can type usefully.
    credential_ref(&config().api_key_env).map_err(CreateProviderError::CredentialRef)?;
    super::provider::DeepSeekSearchProvider::new(move || {
        let section = config();
        resolve_options(host.clone(), auth.clone(), &section)
            .expect("web-search-deepseek apiKeyEnv was validated as a credential reference")
    })
    .map_err(|error| CreateProviderError::HttpClient(error.message))
}

/// The `ready` operation supplied to the web seam. It resolves the volatile section for this
/// readiness check and then applies the ordered candidate/presence semantics of `searchConfigured`.
pub async fn search_ready(
    host: Arc<dyn WebSearchDeepseekHost>,
    auth: Arc<dyn DeepSeekAuthFacade>,
    config: &WebSearchDeepseekConfig,
    route: Option<&str>,
) -> Result<bool, CredentialRefError> {
    let options = resolve_options(host, auth.clone(), config)?;
    Ok(search_configured(
        auth.as_ref(),
        SearchConfiguredInput {
            literal_api_key: options.api_key.as_deref(),
            base_url: &options.base_url,
            reference: options
                .api_key_env
                .as_deref()
                .unwrap_or(DEFAULT_API_KEY_ENV),
        },
        route,
    )
    .await)
}

/// Registration handed to the web seam by `apply`. The provider itself implements
/// `dsh_web_web::units::u109b::SearchProvider`; `ready` is separate because it needs the plugin's
/// volatile configuration and DeepSeek-auth candidate semantics.
pub struct SearchProviderRegistration {
    pub id: &'static str,
    pub description: super::provider::DeepSeekSearchProviderDescription,
    pub provider: Arc<super::provider::DeepSeekSearchProvider>,
    pub ready: Arc<
        dyn Fn(
                Option<String>,
            ) -> std::pin::Pin<
                Box<dyn std::future::Future<Output = Result<bool, CredentialRefError>> + Send>,
            > + Send
            + Sync,
    >,
}

/// Minimal registry half of the web search-provider seam. The returned disposer removes the
/// registration, matching Cordis effect disposal.
pub trait WebSearchProviderRegistry: Send + Sync {
    fn register_search_provider(
        &self,
        registration: SearchProviderRegistration,
    ) -> Result<Box<dyn FnOnce() + Send>, WebError>;
}

/// Failure of plugin application.
#[derive(Debug)]
pub enum ApplyError {
    CreateProvider(CreateProviderError),
    Register(WebError),
}

impl fmt::Display for ApplyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CreateProvider(error) => fmt::Display::fmt(error, formatter),
            Self::Register(error) => fmt::Display::fmt(error, formatter),
        }
    }
}

impl Error for ApplyError {}

/// Register the DeepSeek search provider with the web seam. Its readiness answers whether a search
/// for a model request on the given route would have a credential to send.
pub fn apply(
    registry: &dyn WebSearchProviderRegistry,
    host: Arc<dyn WebSearchDeepseekHost>,
    auth: Arc<dyn DeepSeekAuthFacade>,
    config: impl Fn() -> WebSearchDeepseekConfig + Send + Sync + 'static,
) -> Result<Box<dyn FnOnce() + Send>, ApplyError> {
    let config = Arc::new(config);
    let provider_config = config.clone();
    let provider_host = host.clone();
    let provider_auth = auth.clone();
    let provider = Arc::new(
        create_provider(provider_host, provider_auth, move || provider_config())
            .map_err(ApplyError::CreateProvider)?,
    );
    let ready = {
        let host = host.clone();
        let auth = auth.clone();
        let config = config.clone();
        Arc::new(move |route: Option<String>| {
            let host = host.clone();
            let auth = auth.clone();
            let config = config.clone();
            Box::pin(async move { search_ready(host, auth, &config(), route.as_deref()).await })
                as std::pin::Pin<
                    Box<dyn std::future::Future<Output = Result<bool, CredentialRefError>> + Send>,
                >
        })
    };
    registry
        .register_search_provider(SearchProviderRegistration {
            id: super::provider::DEEPSEEK_PROVIDER_ID,
            description: super::provider::DEEPSEEK_SEARCH_PROVIDER_DESCRIPTION,
            provider,
            ready,
        })
        .map_err(ApplyError::Register)
}
