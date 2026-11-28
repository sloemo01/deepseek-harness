//! `ctx.deepseekAuth`: the two DeepSeek credential kinds behind one request-authorization operation.
//!
//! Rust migration of `packages/account/deepseek-auth/src/index.ts`. DeepSeek APIs accept two kinds of credential,
//! the API key and the account sign-in, and each API accepts one or both. A consumer names the kinds its API
//! accepts and the billing its settings choose; this service orders the kinds, binds each to the deployment its
//! credential belongs to, and releases the request headers of the first kind that has a credential.

use std::fmt;
use std::sync::{Arc, Mutex, Weak};

use dsh_prelude::anyhow;
use tokio_util::sync::CancellationToken;

use super::api_key::{ApiKeyCheck, ApiKeyRejection, normalize_api_key};
use super::facades::{AccountCredentialProvider, CredentialRefResolver, LaunchEnvironment};
use super::types::{
    CredentialRef, DeepSeekApiKeyHeader, DeepSeekAuthBilling, DeepSeekAuthConnection,
    DeepSeekAuthDestination, DeepSeekAuthKind, DeepSeekAuthRequest, DeepSeekAuthorization,
};

/// Base URL of the official DeepSeek API, where `DEEPSEEK_API_KEY` is sent without a connected API-key route.
pub const OFFICIAL_BASE_URL: &str = "https://api.deepseek.com";

/// Launch-environment variable naming the DeepSeek deployment the model routes default to. Without a connected
/// account route, its origin receives the account sign-in.
pub const DEEPSEEK_BASE_URL_ENV: &str = "DEEPSEEK_BASE_URL";

/// Credential reference of the official DeepSeek API key.
pub fn deepseek_api_key_ref() -> CredentialRef {
    // Infallible: the literal satisfies the reference grammar.
    CredentialRef::new("DEEPSEEK_API_KEY")
        .expect("DEEPSEEK_API_KEY matches the credential reference grammar")
}

/// Failure codes of [`DeepSeekAuthError`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeepSeekAuthErrorCode {
    /// A second connection of one kind; one model route plugin owns each kind's deployment.
    DuplicateConnection,
    /// The configured API key is blank or cannot travel in an HTTP header.
    InvalidCredential,
    /// The connection of the kind an operation reached does not resolve.
    UnresolvedConnection,
}

impl DeepSeekAuthErrorCode {
    /// The `SCREAMING_SNAKE` code spelling of the TypeScript oracle.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::DuplicateConnection => "DUPLICATE_CONNECTION",
            Self::InvalidCredential => "INVALID_CREDENTIAL",
            Self::UnresolvedConnection => "UNRESOLVED_CONNECTION",
        }
    }
}

/// A DeepSeek authentication failure; the message never contains a credential.
///
/// Mirrors `DeepSeekAuthError extends HarnessError`, whose consumers quote the stable error name in their own
/// diagnostics.
#[derive(Debug)]
pub struct DeepSeekAuthError {
    message: String,
    code: DeepSeekAuthErrorCode,
    source: Option<anyhow::Error>,
}

impl DeepSeekAuthError {
    /// Build one failure.
    ///
    /// * `message` — what failed and what to change.
    /// * `code` — the failure class.
    pub fn new(message: impl Into<String>, code: DeepSeekAuthErrorCode) -> Self {
        Self {
            message: message.into(),
            code,
            source: None,
        }
    }

    /// Build one failure carrying the underlying failure, matching the `{ cause }` ErrorOptions of the oracle.
    pub fn with_cause(
        message: impl Into<String>,
        code: DeepSeekAuthErrorCode,
        cause: anyhow::Error,
    ) -> Self {
        Self {
            message: message.into(),
            code,
            source: Some(cause),
        }
    }

    /// The failure class.
    pub fn code(&self) -> DeepSeekAuthErrorCode {
        self.code
    }

    /// The stable error name of the oracle: `DeepSeekAuthError`. Consumers quote this name in their own
    /// diagnostics, so it does not follow a bundler's class renaming.
    pub fn error_name(&self) -> &'static str {
        "DeepSeekAuthError"
    }
}

impl fmt::Display for DeepSeekAuthError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for DeepSeekAuthError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        self.source
            .as_ref()
            .map(|cause| cause.as_ref() as &(dyn std::error::Error + 'static))
    }
}

/// One rejection of an authorization operation. The oracle rejects the promise with the original failure, so the
/// Rust translation keeps the failure kinds distinct: authentication failures are typed, credential-store failures
/// propagate as they occurred, and cancellation mirrors the `AbortError` a signal raises.
#[derive(Debug)]
pub enum AuthorizeFailure {
    /// A typed DeepSeek authentication failure.
    Auth(DeepSeekAuthError),
    /// A credential-store failure, propagated unchanged.
    Store(anyhow::Error),
    /// The operation's cancellation signal aborted during a lookup.
    Aborted,
}

impl fmt::Display for AuthorizeFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auth(error) => fmt::Display::fmt(error, f),
            Self::Store(error) => fmt::Display::fmt(error, f),
            Self::Aborted => f.write_str("the operation was aborted"),
        }
    }
}

impl std::error::Error for AuthorizeFailure {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Auth(error) => Some(error),
            Self::Store(error) => Some(error.as_ref()),
            Self::Aborted => None,
        }
    }
}

impl From<DeepSeekAuthError> for AuthorizeFailure {
    fn from(error: DeepSeekAuthError) -> Self {
        Self::Auth(error)
    }
}

/// The diagnostic for a configured API key that cannot be sent. The key never enters the text: `reference` names
/// where to fix it. The Models page is named as the writer it usually is, not as the only one, because the same
/// value can arrive from a hand-edited `.env` or a shell export in a composition that mounts no credentials
/// service.
fn unusable_key(reason: ApiKeyRejection, owner: &str, reference: &str) -> String {
    let defect = match reason {
        ApiKeyRejection::Empty => format!(
            "is blank; set {reference} to the raw key (the web Models page writes it) or export it in the \
             launching environment"
        ),
        ApiKeyRejection::IllegalCharacters => format!(
            "contains characters no HTTP header can carry; set {reference} to the raw key alone (the web Models \
             page writes it)"
        ),
    };
    format!("{owner}: the API key resolved from {reference} {defect}")
}

/// What did not resolve for a kind the billing chose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum UnresolvedWhat {
    /// The `connection` a model route plugin connected or the caller supplied.
    Connection,
    /// The `deployment` the launch environment names for the account sign-in without a connected account route.
    Deployment,
}

impl UnresolvedWhat {
    /// The lowercase spelling inside diagnostics.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Connection => "connection",
            Self::Deployment => "deployment",
        }
    }
}

/// A kind the billing chose whose connection does not resolve; an operation that reaches it stops there.
#[derive(Debug)]
pub struct DeepSeekAuthUnresolved {
    /// Kind of the credential.
    pub kind: DeepSeekAuthKind,
    /// What did not resolve.
    pub unresolved: UnresolvedWhat,
    /// The failure. For a deployment failure this is the cause of the internal deployment wrapper, matching the
    /// oracle's `error instanceof DeploymentError ? error.cause : error`.
    pub error: anyhow::Error,
}

/// The connection reader a model route plugin connects: reads the plugin's current settings; an `Err` marks the
/// kind unresolved for that operation.
pub type ConnectionFactory =
    Arc<dyn Fn() -> Result<DeepSeekAuthConnection, anyhow::Error> + Send + Sync + 'static>;

struct ConnectedKind {
    route: String,
    connection: ConnectionFactory,
}

/// One kind a request can authenticate with, in the order the billing chose. Nothing is read until asked.
pub struct DeepSeekAuthCandidate {
    kind: DeepSeekAuthKind,
    endpoint: String,
    reference: Option<CredentialRef>,
    inner: CandidateInner,
}

enum CandidateInner {
    ApiKey {
        owner: String,
        api_key_headers: Vec<DeepSeekApiKeyHeader>,
        credentials: Arc<dyn CredentialRefResolver>,
        reference: CredentialRef,
    },
    Account {
        account: Option<Arc<dyn AccountCredentialProvider>>,
    },
}

impl fmt::Debug for DeepSeekAuthCandidate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeepSeekAuthCandidate")
            .field("kind", &self.kind)
            .field("endpoint", &self.endpoint)
            .field("reference", &self.reference)
            .finish()
    }
}

impl DeepSeekAuthCandidate {
    /// Kind of the credential.
    pub fn kind(&self) -> DeepSeekAuthKind {
        self.kind
    }

    /// Absolute URL a request authenticated with this kind is sent to.
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// API key only: the reference the key is read under.
    pub fn reference(&self) -> Option<&CredentialRef> {
        self.reference.as_ref()
    }

    /// Whether [`resolve`](Self::resolve) would release a credential, checked without validating it or contacting
    /// the destination. Store failures reject.
    pub async fn configured(&self) -> Result<bool, AuthorizeFailure> {
        match &self.inner {
            CandidateInner::ApiKey {
                credentials,
                reference,
                ..
            } => credentials
                .configured(reference)
                .await
                .map_err(AuthorizeFailure::Store),
            CandidateInner::Account { account } => match account {
                None => Ok(false),
                Some(account) => Ok(account
                    .resolve_request_credential(&self.endpoint)
                    .await
                    .map_err(AuthorizeFailure::Store)?
                    .is_some()),
            },
        }
    }

    /// Release the credential, or `None` when none is configured. Store failures and an unusable key reject.
    ///
    /// * `signal` — cancellation for the lookup; an aborted signal rejects with [`AuthorizeFailure::Aborted`],
    ///   mirroring the `AbortError` of the oracle's `signal.throwIfAborted()`.
    pub async fn resolve(
        &self,
        signal: Option<&CancellationToken>,
    ) -> Result<Option<DeepSeekAuthorization>, AuthorizeFailure> {
        if signal.is_some_and(CancellationToken::is_cancelled) {
            return Err(AuthorizeFailure::Aborted);
        }
        match &self.inner {
            CandidateInner::ApiKey {
                owner,
                api_key_headers,
                credentials,
                reference,
            } => {
                let raw = credentials
                    .resolve(reference)
                    .await
                    .map_err(AuthorizeFailure::Store)?;
                let Some(raw) = raw else { return Ok(None) };
                let checked = normalize_api_key(&raw);
                let ApiKeyCheck::Ok(value) = checked else {
                    let ApiKeyCheck::Rejected(reason) = checked else {
                        unreachable!()
                    };
                    return Err(DeepSeekAuthError::new(
                        unusable_key(reason, owner, reference.as_str()),
                        DeepSeekAuthErrorCode::InvalidCredential,
                    )
                    .into());
                };
                let mut headers = Vec::new();
                for header in api_key_headers {
                    let value = match header {
                        DeepSeekApiKeyHeader::Authorization => format!("Bearer {value}"),
                        DeepSeekApiKeyHeader::XApiKey => value.clone(),
                    };
                    headers.push((header.header_name().to_owned(), value));
                }
                Ok(Some(DeepSeekAuthorization {
                    kind: DeepSeekAuthKind::ApiKey,
                    endpoint: self.endpoint.clone(),
                    reference: Some(reference.clone()),
                    headers,
                    reject: None,
                    revoked: None,
                }))
            }
            CandidateInner::Account { account } => {
                let Some(account) = account else {
                    return Ok(None);
                };
                let Some(credential) = account
                    .resolve_request_credential(&self.endpoint)
                    .await
                    .map_err(AuthorizeFailure::Store)?
                else {
                    return Ok(None);
                };
                Ok(Some(DeepSeekAuthorization {
                    kind: DeepSeekAuthKind::Account,
                    endpoint: self.endpoint.clone(),
                    reference: None,
                    headers: credential.headers,
                    revoked: Some(credential.revoked),
                    reject: Some(credential.reject),
                }))
            }
        }
    }
}

/// One entry of [`DeepSeekAuth::candidates`]: a kind ready to be asked, or a kind whose connection does not
/// resolve.
#[derive(Debug)]
pub enum DeepSeekAuthCandidateResolution {
    /// A kind a request can authenticate with.
    Candidate(DeepSeekAuthCandidate),
    /// A kind whose connection does not resolve.
    Unresolved(DeepSeekAuthUnresolved),
}

/// The disposer removing one connection, returned by [`DeepSeekAuth::connect`]. Mirrors the oracle's disposer
/// closure; dropping the guard removes the connection, and [`dispose`](Self::dispose) does so explicitly.
pub struct ConnectionGuard {
    kind: DeepSeekAuthKind,
    connections: Weak<Mutex<Vec<(DeepSeekAuthKind, ConnectedKind)>>>,
}

impl ConnectionGuard {
    /// Remove the connection now. Equivalent to dropping the guard.
    pub fn dispose(self) {
        // Drop performs the removal.
    }
}

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        if let Some(connections) = self.connections.upgrade()
            && let Ok(mut connections) = connections.lock()
        {
            connections.retain(|(kind, _)| *kind != self.kind);
        }
    }
}

impl fmt::Debug for ConnectionGuard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectionGuard")
            .field("kind", &self.kind)
            .finish()
    }
}

/// `ctx.deepseekAuth`: the two DeepSeek credential kinds behind one request-authorization operation.
pub struct DeepSeekAuth {
    /// Insertion-ordered connections, mirroring the oracle's `Map` iteration order in `routeKind`.
    connections: Arc<Mutex<Vec<(DeepSeekAuthKind, ConnectedKind)>>>,
    credentials: Arc<dyn CredentialRefResolver>,
    launch_environment: Arc<dyn LaunchEnvironment>,
    account: Option<Arc<dyn AccountCredentialProvider>>,
}

impl fmt::Debug for DeepSeekAuth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeepSeekAuth").finish_non_exhaustive()
    }
}

impl DeepSeekAuth {
    /// Mount the service over its facades.
    ///
    /// * `credentials` — reference resolution, mirroring `resolveCredentialRef`/`credentialRefConfigured`.
    /// * `launch_environment` — the frozen launch snapshot; only `DEEPSEEK_BASE_URL` is read.
    /// * `account` — the account service when mounted; the oracle reads it optionally per operation
    ///   (`ctx.get('deepseekAccount')`), so integration may rebuild or use [`Self::set_account`] when the account
    ///   service is mounted or unmounted.
    pub fn new(
        credentials: Arc<dyn CredentialRefResolver>,
        launch_environment: Arc<dyn LaunchEnvironment>,
        account: Option<Arc<dyn AccountCredentialProvider>>,
    ) -> Self {
        Self {
            connections: Arc::new(Mutex::new(Vec::new())),
            credentials,
            launch_environment,
            account,
        }
    }

    /// Replace the account-service facade, for integration layers that mount the account service after this one.
    pub fn set_account(&mut self, account: Option<Arc<dyn AccountCredentialProvider>>) {
        self.account = account;
    }

    /// Connect the deployment a model route plugin's settings name for one kind.
    ///
    /// * `kind` — the kind the plugin's route bills.
    /// * `route` — provider route the plugin registers; [`route_kind`](Self::route_kind) answers `kind` for it
    ///   while connected.
    /// * `connection` — reads the plugin's current settings; an `Err` marks the kind unresolved for that
    ///   operation.
    ///
    /// # Errors
    /// [`DeepSeekAuthError`] code `DUPLICATE_CONNECTION` when the kind is already connected.
    pub fn connect(
        &self,
        kind: DeepSeekAuthKind,
        route: impl Into<String>,
        connection: ConnectionFactory,
    ) -> Result<ConnectionGuard, DeepSeekAuthError> {
        let mut connections = self
            .connections
            .lock()
            .expect("deepseek-auth connections mutex poisoned");
        if connections.iter().any(|(connected, _)| *connected == kind) {
            return Err(DeepSeekAuthError::new(
                format!("deepseek-auth: the {kind} deployment is already connected"),
                DeepSeekAuthErrorCode::DuplicateConnection,
            ));
        }
        connections.push((
            kind,
            ConnectedKind {
                route: route.into(),
                connection,
            },
        ));
        drop(connections);
        Ok(ConnectionGuard {
            kind,
            connections: Arc::downgrade(&self.connections),
        })
    }

    /// The kind that bills a conversation on one model route.
    ///
    /// * `route` — provider route of a model request; `None` names none.
    ///
    /// Returns the kind connected under that route, or `None` for a route no plugin connected.
    pub fn route_kind(&self, route: Option<&str>) -> Option<DeepSeekAuthKind> {
        let connections = self
            .connections
            .lock()
            .expect("deepseek-auth connections mutex poisoned");
        connections
            .iter()
            .find(|(_, connected)| Some(connected.route.as_str()) == route)
            .map(|(kind, _)| *kind)
    }

    /// The kinds one request can authenticate with, in the order its billing tries them, each bound to its
    /// destination. Nothing is read from a credential store.
    ///
    /// Returns candidates and unresolved kinds, first preferred; empty when the destination accepts no kind the
    /// billing allows or no allowed kind serves an absolute destination.
    pub fn candidates(
        &self,
        request: &DeepSeekAuthRequest,
    ) -> Vec<DeepSeekAuthCandidateResolution> {
        self.order(request)
            .into_iter()
            .filter(|kind| request.accepts.contains(kind))
            .flat_map(|kind| self.candidate(kind, request))
            .collect()
    }

    /// Release the credential of the first candidate that has one. A later candidate is not read once an earlier
    /// one has a credential, fails to read, or does not resolve.
    ///
    /// * `signal` — cancellation for the lookups.
    ///
    /// # Errors
    /// [`DeepSeekAuthError`] code `UNRESOLVED_CONNECTION` at an unresolved kind, `INVALID_CREDENTIAL` for an
    /// unusable API key; store failures propagate as [`AuthorizeFailure::Store`].
    pub async fn authorize(
        &self,
        request: &DeepSeekAuthRequest,
        signal: Option<&CancellationToken>,
    ) -> Result<Option<DeepSeekAuthorization>, AuthorizeFailure> {
        for candidate in self.candidates(request) {
            match candidate {
                DeepSeekAuthCandidateResolution::Unresolved(unresolved) => {
                    return Err(DeepSeekAuthError::with_cause(
                        format!(
                            "deepseek-auth: the {} {} does not resolve: {}",
                            unresolved.kind,
                            unresolved.unresolved.as_str(),
                            unresolved.error,
                        ),
                        DeepSeekAuthErrorCode::UnresolvedConnection,
                        unresolved.error,
                    )
                    .into());
                }
                DeepSeekAuthCandidateResolution::Candidate(candidate) => {
                    if let Some(authorization) = candidate.resolve(signal).await? {
                        return Ok(Some(authorization));
                    }
                }
            }
        }
        Ok(None)
    }

    /// The kinds the billing tries, in order, before the destination's accepted kinds narrow them.
    fn order(&self, request: &DeepSeekAuthRequest) -> Vec<DeepSeekAuthKind> {
        let billing = DeepSeekAuthBilling::auto_or(request.billing);
        if billing != DeepSeekAuthBilling::Auto {
            return vec![match billing {
                DeepSeekAuthBilling::ApiKey => DeepSeekAuthKind::ApiKey,
                DeepSeekAuthBilling::Account => DeepSeekAuthKind::Account,
                DeepSeekAuthBilling::Auto => unreachable!(),
            }];
        }
        match self.route_kind(request.route.as_deref()) {
            // A conversation on the account route falls back to the API key.
            Some(DeepSeekAuthKind::Account) => {
                vec![DeepSeekAuthKind::Account, DeepSeekAuthKind::ApiKey]
            }
            Some(DeepSeekAuthKind::ApiKey) => vec![DeepSeekAuthKind::ApiKey],
            // Every route no plugin connected, whatever its id, and an operation outside a conversation.
            None => vec![DeepSeekAuthKind::ApiKey, DeepSeekAuthKind::Account],
        }
    }

    /// Bind one kind to the request's destination; empty when the kind does not serve an absolute destination.
    fn candidate(
        &self,
        kind: DeepSeekAuthKind,
        request: &DeepSeekAuthRequest,
    ) -> Vec<DeepSeekAuthCandidateResolution> {
        let connection: DeepSeekAuthConnection = match self.connection_of(kind, request) {
            Ok(connection) => connection,
            Err((unresolved, error)) => {
                return vec![DeepSeekAuthCandidateResolution::Unresolved(
                    DeepSeekAuthUnresolved {
                        kind,
                        unresolved,
                        error,
                    },
                )];
            }
        };
        let endpoint: String = match bind_endpoint(&connection, request) {
            EndpointBinding::Bound(endpoint) => endpoint,
            EndpointBinding::Unserved => return vec![],
            EndpointBinding::Invalid(error) => {
                return vec![DeepSeekAuthCandidateResolution::Unresolved(
                    DeepSeekAuthUnresolved {
                        kind,
                        unresolved: UnresolvedWhat::Connection,
                        error,
                    },
                )];
            }
        };
        let candidate = match kind {
            DeepSeekAuthKind::ApiKey => {
                let reference = connection
                    .reference
                    .clone()
                    .unwrap_or_else(deepseek_api_key_ref);
                let owner = connection
                    .owner
                    .clone()
                    .unwrap_or_else(|| request.consumer.clone());
                DeepSeekAuthCandidate {
                    kind,
                    endpoint,
                    reference: Some(reference.clone()),
                    inner: CandidateInner::ApiKey {
                        owner,
                        api_key_headers: request
                            .api_key_headers
                            .clone()
                            .unwrap_or_else(|| vec![DeepSeekApiKeyHeader::Authorization]),
                        credentials: Arc::clone(&self.credentials),
                        reference,
                    },
                }
            }
            DeepSeekAuthKind::Account => DeepSeekAuthCandidate {
                kind,
                endpoint,
                reference: None,
                inner: CandidateInner::Account {
                    account: self.account.clone(),
                },
            },
        };
        vec![DeepSeekAuthCandidateResolution::Candidate(candidate)]
    }

    /// The connection of one kind for one request: the caller's own, then the connected plugin's, then the
    /// unconnected default. Mirrors the oracle's `??` chain and its `DeploymentError` distinction.
    fn connection_of(
        &self,
        kind: DeepSeekAuthKind,
        request: &DeepSeekAuthRequest,
    ) -> Result<DeepSeekAuthConnection, (UnresolvedWhat, anyhow::Error)> {
        if let Some(connection) = request.connections.get(&kind) {
            return Ok(connection.clone());
        }
        let factory = {
            let connections = self
                .connections
                .lock()
                .expect("deepseek-auth connections mutex poisoned");
            connections
                .iter()
                .find(|(connected, _)| *connected == kind)
                .map(|(_, c)| Arc::clone(&c.connection))
        };
        if let Some(factory) = factory {
            return factory().map_err(|error| (UnresolvedWhat::Connection, error));
        }
        self.unconnected(kind)
    }

    /// The connection of a kind no model route plugin connected.
    fn unconnected(
        &self,
        kind: DeepSeekAuthKind,
    ) -> Result<DeepSeekAuthConnection, (UnresolvedWhat, anyhow::Error)> {
        if kind == DeepSeekAuthKind::ApiKey {
            return Ok(DeepSeekAuthConnection {
                base_url: OFFICIAL_BASE_URL.to_owned(),
                reference: None,
                owner: None,
            });
        }
        let configured = self.launch_environment.get(DEEPSEEK_BASE_URL_ENV);
        let Some(configured) = configured.filter(|value| !value.is_empty()) else {
            return Ok(DeepSeekAuthConnection {
                base_url: OFFICIAL_BASE_URL.to_owned(),
                reference: None,
                owner: None,
            });
        };
        // Everything in this validation, parse failure included, is a failure of the launch-environment
        // deployment rather than of a connected route's settings — the oracle's `DeploymentError` marker.
        let validation = (|| -> Result<(), anyhow::Error> {
            let url = url::Url::parse(&configured).map_err(anyhow::Error::from)?;
            if !matches!(url.scheme(), "http" | "https")
                || !url.username().is_empty()
                || url.password().is_some()
            {
                return Err(anyhow::anyhow!(
                    "{DEEPSEEK_BASE_URL_ENV} must be an HTTP(S) URL without credentials"
                ));
            }
            Ok(())
        })();
        match validation {
            Ok(()) => Ok(DeepSeekAuthConnection {
                base_url: configured,
                reference: None,
                owner: None,
            }),
            Err(cause) => Err((UnresolvedWhat::Deployment, cause)),
        }
    }
}

enum EndpointBinding {
    Bound(String),
    /// The kind does not serve this absolute destination: wrong origin or embedded credentials.
    Unserved,
    Invalid(anyhow::Error),
}

/// Bind a connection to the request's destination, mirroring the oracle's single `try` over both URL parses.
fn bind_endpoint(
    connection: &DeepSeekAuthConnection,
    request: &DeepSeekAuthRequest,
) -> EndpointBinding {
    let parse = || -> Result<EndpointBinding, anyhow::Error> {
        let deployment = url::Url::parse(&connection.base_url).map_err(anyhow::Error::from)?;
        match &request.destination {
            DeepSeekAuthDestination::Path(path) => Ok(EndpointBinding::Bound(format!(
                "{}{path}",
                deployment.origin().ascii_serialization()
            ))),
            DeepSeekAuthDestination::Url(absolute) => {
                let destination = url::Url::parse(absolute).map_err(anyhow::Error::from)?;
                if destination.origin().ascii_serialization()
                    != deployment.origin().ascii_serialization()
                    || !destination.username().is_empty()
                    || destination.password().is_some()
                {
                    return Ok(EndpointBinding::Unserved);
                }
                Ok(EndpointBinding::Bound(absolute.clone()))
            }
        }
    };
    match parse() {
        Ok(binding) => binding,
        Err(error) => EndpointBinding::Invalid(error),
    }
}
