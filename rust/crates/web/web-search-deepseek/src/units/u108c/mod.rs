//! Rust migration of `packages/web/web-search-deepseek`.

pub mod plugin;
pub mod provider;
pub mod types;

pub use plugin::{
    ApplyError, AuthBilling, AuthConnection, CreateProviderError, CredentialRefError,
    DeepSeekAuthFacade, INJECT as PLUGIN_INJECT, NAME as PLUGIN_NAME, PLUGIN_META_DE,
    PLUGIN_META_EN, PLUGIN_META_ES, PLUGIN_META_FR, PLUGIN_META_JA, PLUGIN_META_PT, PLUGIN_META_RU,
    PLUGIN_META_ZH, PluginMetaLocalization, PluginSearchAuthorizer, SEARCH_BASE_URL_ENV,
    SearchAuthCandidateResolution, SearchAuthRequest, SearchConfiguredInput,
    SearchCredentialCandidate, SearchProviderRegistration, WEB_SEARCH_DEEPSEEK_SETTINGS_NAMESPACE,
    WebSearchDeepseekConfig, WebSearchDeepseekHost, WebSearchProviderRegistry, apply, auth_request,
    create_provider, credential_ref, is_credential_ref_name, resolve_options, search_configured,
    search_ready,
};
pub use provider::{
    DEEPSEEK_DEFAULT_API_VERSION, DEEPSEEK_DEFAULT_BASE_URL, DEEPSEEK_DEFAULT_MAX_TOKENS,
    DEEPSEEK_DEFAULT_MAX_USES, DEEPSEEK_DEFAULT_MODEL, DEEPSEEK_PROVIDER_ID,
    DEEPSEEK_SEARCH_PROVIDER_DESCRIPTION, DeepSeekSearchProvider,
    DeepSeekSearchProviderDescription, DeepSeekSearchProviderOptions, SearchAuthorization,
    SearchAuthorizeError, SearchAuthorizer, SearchCredentialKind, SearchRequestRecorder,
    USER_AGENT, account_rejected_error, account_signed_out_error, citation_snippets, dispatchable,
    is_positive_integer, map_anthropic_response, map_anthropic_response_value,
    map_messages_response, request_body, search_aborted, search_endpoint_error,
    throw_if_search_aborted,
};
#[cfg(test)]
mod tests;

pub use types::{
    AnthropicError, AnthropicResponse, CitationLocation, ContentBlock, DeepSeekSearchLlmRequest,
    DeepSeekSearchMessage, DeepSeekSearchMessageRole, DeepSeekSearchMessageText,
    DeepSeekSearchMessageTextKind, DeepSeekSearchRequestBody, DeepSeekSearchThinking,
    DeepSeekSearchThinkingKind, DeepSeekSearchTool, DeepSeekSearchToolKind, DeepSeekSearchToolName,
    OtherContentBlock, TextBlock, TextKind, WebSearchResultItem, WebSearchToolResultBlock,
    WebSearchToolResultKind,
};
