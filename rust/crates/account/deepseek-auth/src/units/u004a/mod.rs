//! Migration unit `u004a` for `packages/account/deepseek-auth`.
//!
//! Implements the DeepSeek request-authentication service (`ctx.deepseekAuth`): kind ordering by billing and
//! model route, deployment binding with origin and embedded-credential rules, API-key validation and header
//! release, and account sign-in passthrough, behind narrow facades for the credentials, launch-environment, and
//! account units. See `README.md` in this directory for the integration points.

pub mod api_key;
pub mod facades;
pub mod service;
pub mod types;

pub use api_key::{ApiKeyCheck, ApiKeyRejection, normalize_api_key};
pub use facades::{
    AccountCredentialProvider, AccountRequestCredential, CredentialRefResolver, LaunchEnvironment,
};
pub use service::{
    AuthorizeFailure, ConnectionFactory, ConnectionGuard, DEEPSEEK_BASE_URL_ENV, DeepSeekAuth,
    DeepSeekAuthCandidate, DeepSeekAuthCandidateResolution, DeepSeekAuthError,
    DeepSeekAuthErrorCode, DeepSeekAuthUnresolved, OFFICIAL_BASE_URL, UnresolvedWhat,
    deepseek_api_key_ref,
};
pub use types::{
    BoxedVoidFuture, CredentialRef, CredentialRefError, DeepSeekApiKeyHeader, DeepSeekAuthBilling,
    DeepSeekAuthConnection, DeepSeekAuthDestination, DeepSeekAuthKind, DeepSeekAuthRequest,
    DeepSeekAuthorization, RejectCallback, is_credential_ref_name,
};
