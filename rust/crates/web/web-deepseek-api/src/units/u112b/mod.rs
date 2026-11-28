mod deepseek_search;
mod description;
mod fetch;
mod index;
mod search;
mod transport;

pub use deepseek_search::{
    DEEPSEEK_DEFAULT_COUNT, DEEPSEEK_SEARCH_API_PROVIDER_ID, DEEPSEEK_SEARCH_REQUESTS_PER_SECOND,
    DEEPSEEK_WEB_API_BASE_URL, DeepSeekSearchApiOptions, DeepSeekSearchApiProvider,
    ORIGINAL_QUESTION_MAX_CHARS, OriginalQuestion, bounded_question, is_positive_integer,
};
pub use description::{FETCH_API_DESCRIPTION, LocalizedDescription, SEARCH_API_DESCRIPTION};
pub use fetch::{
    DEEPSEEK_FETCH_API_PROVIDER_ID, DeepSeekFetchApiOptions, DeepSeekFetchApiProvider,
};
pub use index::{
    AuthCandidateResolution, AuthCandidatesRequest, AuthConnection, AuthDestination,
    AuthUnresolved, Billing, Capability, CapabilityTarget, CredentialRefError, DEEPSEEK_API_KEY,
    DEEPSEEK_BASE_URL_ENV, DeepSeekAuthService, DerivedMessageView, OwnCapabilitySettings,
    PLUGIN_NAME, Rule, TOOLS_PATH, UnresolvedWhat, latest_user_question, misconfigured,
    misconfigured_deployment, missing_message, non_empty, resolve_target, unresolved_source,
};
pub use search::{
    Authorization, CredentialSource, SearchApiOptions, SearchApiProvider, WebTransport,
    map_search_response,
};
pub use transport::{
    ABORTED, DeepSeekAuthKind, DeepSeekWebAuth, DeepSeekWebAuthSource, DeepSeekWebAuthorization,
    DeepSeekWebCredentialCandidate, DeepSeekWebGuidance, DeepSeekWebRequest, DeepSeekWebSubject,
    PROVIDER_ERROR, USER_AGENT, account_rejected_error, credential_withdrawn_error,
    dispatch_deepseek_web, has_deepseek_web_credential, invalid_response,
    is_deepseek_web_auth_ready, search_aborted, search_endpoint_error,
};
