//! Migration unit `u090a`: API-key authentication, credential-gated discovery,
//! and the official model listing for the official DeepSeek route.
//!
//! Rust migration of `packages/llm/llm-deepseek-api-key/src/index.ts` and
//! `config.ts`. The plugin composes the unified LLM runtime (`llm` service),
//! the DeepSeek request-authentication service (`deepseekAuth`), and the
//! shared Host wiring of `dsh-llm-llm-deepseek`.

use std::sync::{Arc, RwLock};

use async_trait::async_trait;

use dsh_account_deepseek_auth::units::u004a::{
    CredentialRef, DeepSeekApiKeyHeader, DeepSeekAuth, DeepSeekAuthBilling, DeepSeekAuthConnection,
    DeepSeekAuthDestination, DeepSeekAuthErrorCode, DeepSeekAuthKind, DeepSeekAuthRequest,
};
use dsh_llm_llm::units::u085a::{INVALID_CREDENTIAL_CODE, LlmError};
use dsh_llm_llm::units::u085b::types as canonical_types;
use dsh_llm_llm::units::u085c as canonical_runtime;
use dsh_llm_llm_deepseek::units::u087b as deepseek;
use dsh_llm_llm_deepseek::units::u087b::host::{
    DeepSeekProviderDependencies, DeepSeekProviderRegistration, RouteConnection,
    create_model_listing_cache, register_deepseek_provider,
};
use dsh_llm_llm_deepseek::units::u087b::types::DeepSeekRequestAuth;
use dsh_util_launch_environment::LaunchEnvironmentSnapshot;

pub const PLUGIN_NAME: &str = "llm-deepseek-api-key";
pub const PROVIDER: &str = "deepseek-official";
pub const DISPLAY_NAME: &str = "DeepSeek API";
pub const DEFAULT_CREDENTIAL_REFERENCE: &str = "DEEPSEEK_API_KEY";
/// Service key of the DeepSeek request-authentication service, matching the
/// oracle's `ctx.deepseekAuth` injection.
pub const DEEPSEEK_AUTH_SERVICE_KEY: &str = "deepseekAuth";

/// Origin of the official API, the only endpoint whose `/models` listing this route follows.
pub const OFFICIAL_ORIGIN: &str = "https://api.deepseek.com";

/// API-key route configuration: Messages settings, the model-listing timing,
/// and the per-request credential reference. Field names are oracle-exact.
pub type Config = deepseek::config::DeepSeekOptions;

/// One validated configuration generation of the API-key route.
#[derive(Clone, Debug)]
pub struct ResolvedApiKeyOptions {
    /// Endpoint facts captured for this connection snapshot.
    pub protocol: deepseek::types::DeepSeekConnectionOptions,
    /// Credential reference used only for this connection snapshot.
    pub api_key_env: CredentialRef,
    /// The official `/models` listing this generation follows; absent when
    /// `models` differs from the built-in catalog or the endpoint is not the
    /// official API.
    pub listing: Option<deepseek::listing_config::ListingSettings>,
}

fn origin_of(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let port = parsed
        .port()
        .map(|port| format!(":{port}"))
        .unwrap_or_default();
    Some(format!(
        "{}://{}{}",
        parsed.scheme(),
        parsed.host_str()?,
        port
    ))
}

/// Resolve API-key, listing, and protocol settings together, mirroring the
/// oracle's `resolveAdapterOptions`. `api_key_env` must already satisfy the
/// credential-reference grammar; a violation fails loud here exactly as the
/// oracle's schema does.
pub fn resolve_api_key_options(
    options: &deepseek::config::DeepSeekOptions,
    api_key_env: Option<&str>,
    listing: &deepseek::listing_config::ModelListingOptions,
    environment: Option<&LaunchEnvironmentSnapshot>,
) -> Result<ResolvedApiKeyOptions, String> {
    let reference_text = api_key_env.unwrap_or(DEFAULT_CREDENTIAL_REFERENCE);
    let reference = CredentialRef::new(reference_text).map_err(|error| error.to_string())?;
    let timing = deepseek::listing_config::resolve_listing_timing(listing, PLUGIN_NAME)?;
    let environment_base_url = environment
        .and_then(|snapshot| snapshot.get(deepseek::config::BASE_URL_ENV))
        .map(|entry| entry.value);
    let protocol =
        deepseek::config::resolve_adapter_options(options, environment_base_url.as_deref())?;
    let listed = origin_of(&protocol.base_url).as_deref() == Some(OFFICIAL_ORIGIN)
        && deepseek::config::is_built_in_catalog(&protocol.models);
    Ok(ResolvedApiKeyOptions {
        listing: listed.then(|| {
            deepseek::listing_config::ListingSettings::new(
                timing.timeout_ms,
                timing.max_age_ms,
                deepseek::listing::model_listing_url(&protocol.base_url),
            )
        }),
        protocol,
        api_key_env: reference,
    })
}

/// Exact missing-credential diagnostic shape of the API-key route.
pub fn missing_api_key(api_key_env: &str) -> LlmError {
    LlmError::new(
        format!(
            "llm-deepseek: no API key for provider route \"{PROVIDER}\"; store {api_key_env} through the credentials service (the web Models page writes it), or export {api_key_env} in the launching environment"
        ),
        "MISSING_CREDENTIAL",
    )
}

/// API-key authentication, credential-gated discovery, and the official model
/// listing for the official DeepSeek route.
///
/// Construction takes the validated plain configuration; volatile updates
/// replace it through [`DeepSeekApiKeyPlugin::apply_volatile`], mirroring the
/// oracle's `loader/volatile-update` listener.
pub struct DeepSeekApiKeyPlugin {
    options: RwLock<deepseek::config::DeepSeekOptions>,
    listing_options: deepseek::listing_config::ModelListingOptions,
    api_key_env: RwLock<String>,
    environment: Option<LaunchEnvironmentSnapshot>,
    client_version: String,
}

impl DeepSeekApiKeyPlugin {
    /// Read one configuration generation. `config` is the plain plugin
    /// configuration (oracle field names); `api_key_env` defaults to
    /// `DEEPSEEK_API_KEY` when `None`.
    pub fn new(
        config: deepseek::config::DeepSeekOptions,
        models_timeout_ms: Option<f64>,
        models_max_age_ms: Option<f64>,
        api_key_env: Option<String>,
        environment: Option<LaunchEnvironmentSnapshot>,
    ) -> Result<Self, String> {
        let plugin = Self {
            options: RwLock::new(config),
            listing_options: deepseek::listing_config::ModelListingOptions {
                models_timeout_ms,
                models_max_age_ms,
            },
            api_key_env: RwLock::new(
                api_key_env.unwrap_or_else(|| DEFAULT_CREDENTIAL_REFERENCE.into()),
            ),
            environment,
            client_version: dsh_llm_llm::units::u085a::attribution::AttributionIdentity::default()
                .version,
        };
        // Fail loud at load, exactly as the oracle resolves one generation in `apply`.
        plugin.resolved()?;
        Ok(plugin)
    }

    fn resolved(&self) -> Result<ResolvedApiKeyOptions, String> {
        let options = self
            .options
            .read()
            .expect("api-key options poisoned")
            .clone();
        let reference = self
            .api_key_env
            .read()
            .expect("api-key reference poisoned")
            .clone();
        resolve_api_key_options(
            &options,
            Some(&reference),
            &self.listing_options,
            self.environment.as_ref(),
        )
    }

    /// Replace the volatile configuration generation. Returns whether the
    /// listing-follow state flipped, which is when the cache must be invalidated;
    /// the plugin's mounted handles are updated through [`PluginHandles`].
    pub fn reconfigure(
        &self,
        config: deepseek::config::DeepSeekOptions,
        api_key_env: Option<String>,
    ) -> Result<(), String> {
        if let Some(reference) = api_key_env {
            *self
                .api_key_env
                .write()
                .expect("api-key reference poisoned") = reference;
        }
        *self.options.write().expect("api-key options poisoned") = config;
        self.resolved().map(|_| ())
    }
}

/// Mounted handles of one activation, used by the integrating host to forward
/// volatile settings updates exactly as the oracle's `loader/volatile-update`
/// listener does.
pub struct PluginHandles {
    registration: DeepSeekProviderRegistration,
    listings: Arc<deepseek::listing_cache::ModelListingCache>,
    plugin: Arc<DeepSeekApiKeyPlugin>,
    following: std::sync::Mutex<bool>,
}

impl PluginHandles {
    /// Forward one volatile settings update: invalidate the listing when the
    /// follow state flipped and re-register the route when its retry policy changed.
    pub fn volatile_update(&self) -> Result<(), String> {
        // The transport's own listener reports a configuration the adapter rejects.
        let Ok(resolved) = self.plugin.resolved() else {
            return Ok(());
        };
        let next = resolved.listing.is_some();
        let mut following = self
            .following
            .lock()
            .expect("api-key follow state poisoned");
        if next != *following {
            self.listings.invalidate();
        }
        *following = next;
        drop(following);
        self.registration
            .volatile_update()
            .map_err(|error| error.failure.message)?;
        Ok(())
    }

    /// Detach every registration; the Cordis activation disposer calls this.
    pub fn dispose(self) {
        self.registration.dispose();
    }
}

fn authorization_to_request_auth(
    authorization: dsh_account_deepseek_auth::units::u004a::DeepSeekAuthorization,
) -> DeepSeekRequestAuth {
    DeepSeekRequestAuth {
        headers: authorization.headers.into_iter().collect(),
        revoked: authorization.revoked,
        on_request_error: None,
    }
}

fn authorize_error(error: dsh_account_deepseek_auth::units::u004a::AuthorizeFailure) -> LlmError {
    use dsh_account_deepseek_auth::units::u004a::AuthorizeFailure;
    match error {
        AuthorizeFailure::Auth(error) => {
            // An unusable key fails as this route's INVALID_CREDENTIAL; store failures propagate.
            let code = match error.code() {
                DeepSeekAuthErrorCode::InvalidCredential => INVALID_CREDENTIAL_CODE,
                other => other.as_str(),
            };
            LlmError::new(error.to_string(), code)
        }
        // The oracle propagates store failures unchanged; the native auth hook
        // carries an LlmError channel, so the store failure text is surfaced
        // under its own stable code.
        AuthorizeFailure::Store(error) => LlmError::new(error.to_string(), "CREDENTIAL_STORE"),
        AuthorizeFailure::Aborted => LlmError::new("aborted", "ABORTED"),
    }
}

impl DeepSeekApiKeyPlugin {
    /// Mount the route against the unified LLM runtime. Consumes the `llm`
    /// runtime service and the `deepseekAuth` authentication service, exactly
    /// the oracle's `inject` list.
    pub fn apply(self: Arc<Self>, ctx: &dsh_cordis::Context) -> anyhow::Result<PluginHandles> {
        let runtime = ctx
            .get::<canonical_runtime::LlmRuntime>(canonical_runtime::LLM_RUNTIME_SERVICE_KEY)
            .ok_or_else(|| {
                anyhow::anyhow!("llm-deepseek-api-key requires the canonical llm runtime service")
            })?;
        let auth = ctx
            .get::<DeepSeekAuth>(DEEPSEEK_AUTH_SERVICE_KEY)
            .ok_or_else(|| {
                anyhow::anyhow!("llm-deepseek-api-key requires the deepseekAuth service")
            })?;

        // Every other DeepSeek consumer billed by the API key sends this route's
        // key to this route's deployment.
        let deployment_plugin = self.clone();
        let guard = auth
            .connect(
                DeepSeekAuthKind::ApiKey,
                PROVIDER,
                Arc::new(move || {
                    let resolved = deployment_plugin
                        .resolved()
                        .map_err(|error| anyhow::anyhow!(error))?;
                    Ok(DeepSeekAuthConnection {
                        base_url: resolved.protocol.base_url.clone(),
                        reference: Some(resolved.api_key_env.clone()),
                        owner: Some(PLUGIN_NAME.into()),
                    })
                }),
            )
            .map_err(|error| anyhow::anyhow!(error.to_string()))?;

        let resolve_auth = {
            let auth = auth.clone();
            let plugin = self.clone();
            Arc::new(
                move |protocol: deepseek::types::DeepSeekConnectionOptions, endpoint: String| {
                    let auth = auth.clone();
                    let plugin = plugin.clone();
                    Box::pin(async move {
                        let resolved_ref = plugin
                            .resolved()
                            .map_err(|error| LlmError::new(error, "INVALID_CONFIG"))?;
                        let mut connections = std::collections::BTreeMap::new();
                        connections.insert(
                            DeepSeekAuthKind::ApiKey,
                            DeepSeekAuthConnection {
                                base_url: protocol.base_url.clone(),
                                reference: Some(resolved_ref.api_key_env.clone()),
                                owner: Some(PLUGIN_NAME.into()),
                            },
                        );
                        let request = DeepSeekAuthRequest {
                            consumer: PLUGIN_NAME.into(),
                            accepts: vec![DeepSeekAuthKind::ApiKey],
                            billing: Some(DeepSeekAuthBilling::ApiKey),
                            route: None,
                            destination: DeepSeekAuthDestination::Url(endpoint),
                            connections,
                            api_key_headers: Some(vec![DeepSeekApiKeyHeader::XApiKey]),
                        };
                        match auth.authorize(&request, None).await {
                            Ok(Some(authorization)) => {
                                Ok(Some(authorization_to_request_auth(authorization)))
                            }
                            Ok(None) => Ok(None),
                            Err(failure) => Err(authorize_error(failure)),
                        }
                    })
                        as deepseek::types::BoxFutureSend<
                            Result<Option<DeepSeekRequestAuth>, LlmError>,
                        >
                },
            )
                as Arc<
                    dyn Fn(
                            deepseek::types::DeepSeekConnectionOptions,
                            String,
                        ) -> deepseek::types::BoxFutureSend<
                            Result<Option<DeepSeekRequestAuth>, LlmError>,
                        > + Send
                        + Sync,
                >
        };

        // The listing credential callback releases headers only, through the same resolution.
        let credential = {
            let resolve_auth = resolve_auth.clone();
            let plugin = self.clone();
            Arc::new(move |url: String| {
                let resolve_auth = resolve_auth.clone();
                let plugin = plugin.clone();
                Box::pin(async move {
                    let resolved = plugin.resolved()?;
                    match (resolve_auth)(resolved.protocol.clone(), url).await {
                        Ok(Some(auth)) => Ok(Some(auth.headers)),
                        Ok(None) => Ok(None),
                        Err(error) => Err(error.failure.message),
                    }
                })
                    as deepseek::types::BoxFutureSend<
                        Result<Option<deepseek::types::Headers>, String>,
                    >
            })
                as Arc<
                    dyn Fn(
                            String,
                        ) -> deepseek::types::BoxFutureSend<
                            Result<Option<deepseek::types::Headers>, String>,
                        > + Send
                        + Sync,
                >
        };

        let listings = create_model_listing_cache(
            ctx,
            PLUGIN_NAME,
            Arc::new({
                let plugin = self.clone();
                move || plugin.resolved().ok().and_then(|resolved| resolved.listing)
            }),
            credential,
            Arc::new(|| {}),
        )
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;

        let reported_listing =
            std::sync::Mutex::new(Option::<deepseek::listing::ModelListing>::None);
        let connection_of = {
            let plugin = self.clone();
            let reported_listing = Arc::new(reported_listing);
            move |resolved: &ResolvedApiKeyOptions,
                  view: Option<&deepseek::listing_cache::ListingView>|
                  -> Result<RouteConnection, LlmError> {
                let client_version = plugin.client_version.clone();
                let base = match view {
                    None => {
                        let mut catalog = deepseek::listed_catalog::ListedCatalog::default();
                        catalog.resolution = resolved.protocol.models.clone();
                        catalog.offered = resolved.protocol.models.clone();
                        catalog
                    }
                    Some(view) => {
                        let input = deepseek::listed_catalog::ListedCatalogInput {
                            listing: view
                                .listing
                                .as_ref()
                                .map(|listing| listing.entries.as_slice()),
                            supported: &resolved.protocol.models,
                            overrides: &std::collections::HashMap::new(),
                            route_max_tokens: resolved.protocol.max_tokens,
                            client_version: &client_version,
                        };
                        let catalog = deepseek::listed_catalog::resolve_listed_catalog(&input)
                            .map_err(|error| LlmError::new(error, "INVALID_CONFIG"))?;
                        {
                            let mut reported =
                                reported_listing.lock().expect("reported listing poisoned");
                            if reported.as_ref() != view.listing.as_ref() {
                                *reported = view.listing.clone();
                                for problem in &catalog.problems {
                                    eprintln!("[{PLUGIN_NAME}] {problem}");
                                }
                            }
                        }
                        catalog
                    }
                };
                let mut protocol = resolved.protocol.clone();
                protocol.models = base.resolution.clone();
                Ok(RouteConnection {
                    protocol,
                    catalog: base,
                })
            }
        };

        let options = {
            let plugin = self.clone();
            let connection_of = connection_of.clone();
            let listings = listings.clone();
            move || {
                let resolved = plugin
                    .resolved()
                    .map_err(|error| LlmError::new(error, "INVALID_CONFIG"))?;
                let view = if resolved.listing.is_some() {
                    Some(listings.current())
                } else {
                    None
                };
                connection_of(&resolved, view.as_ref())
            }
        };
        let connect = {
            let plugin = self.clone();
            let connection_of = connection_of.clone();
            let listings = listings.clone();
            Arc::new(move |signal: Option<tokio_util::sync::CancellationToken>| {
                let plugin = plugin.clone();
                let connection_of = connection_of.clone();
                let listings = listings.clone();
                Box::pin(async move {
                    let resolved = plugin
                        .resolved()
                        .map_err(|error| LlmError::new(error, "INVALID_CONFIG"))?;
                    let Some(listing) = resolved.listing.clone() else {
                        return connection_of(&resolved, None);
                    };
                    match listings.view(listing, signal.clone()).await {
                        Ok(view) => connection_of(&resolved, Some(&view)),
                        Err(error) => {
                            if signal.as_ref().is_some_and(|signal| signal.is_cancelled()) {
                                return Err(LlmError::new(error, "ABORTED"));
                            }
                            // The cache keeps the previous credential's listing when this
                            // lookup fails, so gate nothing; `resolveAuth` reports the
                            // failure on the model request, after the turn records the prompt.
                            connection_of(&resolved, None)
                        }
                    }
                })
                    as deepseek::types::BoxFutureSend<Result<RouteConnection, LlmError>>
            })
                as Arc<
                    dyn Fn(
                            Option<tokio_util::sync::CancellationToken>,
                        )
                            -> deepseek::types::BoxFutureSend<Result<RouteConnection, LlmError>>
                        + Send
                        + Sync,
                >
        };

        let missing = {
            let plugin = self.clone();
            Arc::new(move || {
                let reference = plugin
                    .resolved()
                    .map(|resolved| resolved.api_key_env.as_str().to_owned())
                    .unwrap_or_else(|_| DEFAULT_CREDENTIAL_REFERENCE.into());
                missing_api_key(&reference)
            }) as Arc<dyn Fn() -> LlmError + Send + Sync>
        };

        let discover = {
            let plugin = self.clone();
            let listings = listings.clone();
            let resolve_auth = resolve_auth.clone();
            Arc::new(move |provider: String| {
                let plugin = plugin.clone();
                let listings = listings.clone();
                let resolve_auth = resolve_auth.clone();
                Box::pin(async move {
                    let resolved = plugin
                        .resolved()
                        .map_err(|error| LlmError::new(error, "INVALID_CONFIG"))?;
                    let discovered = if resolved.listing.is_none() {
                        if (resolve_auth)(
                            resolved.protocol.clone(),
                            resolved.protocol.base_url.clone(),
                        )
                        .await?
                        .is_none()
                        {
                            return Ok(Vec::new());
                        }
                        resolved
                            .protocol
                            .models
                            .iter()
                            .map(|model| {
                                deepseek::model_info::catalog_model_info(&provider, model, None)
                            })
                            .collect::<Vec<_>>()
                    } else {
                        let listing = resolved.listing.clone().expect("listing checked");
                        let view = listings
                            .view(listing, None)
                            .await
                            .map_err(|error| LlmError::new(error, "MODEL_LISTING"))?;
                        if !view.authenticated {
                            return Ok(Vec::new());
                        }
                        let input = deepseek::listed_catalog::ListedCatalogInput {
                            listing: view
                                .listing
                                .as_ref()
                                .map(|listing| listing.entries.as_slice()),
                            supported: &resolved.protocol.models,
                            overrides: &std::collections::HashMap::new(),
                            route_max_tokens: resolved.protocol.max_tokens,
                            client_version: &plugin.client_version,
                        };
                        let catalog = deepseek::listed_catalog::resolve_listed_catalog(&input)
                            .map_err(|error| LlmError::new(error, "INVALID_CONFIG"))?;
                        catalog
                            .offered
                            .iter()
                            .map(|model| {
                                deepseek::model_info::catalog_model_info(
                                    &provider,
                                    model,
                                    catalog.badges.get(&model.id).cloned(),
                                )
                            })
                            .collect::<Vec<_>>()
                    };
                    let mut out = Vec::with_capacity(discovered.len());
                    for info in discovered {
                        out.push(
                            serde_json::to_value(info)
                                .ok()
                                .and_then(|value| {
                                    serde_json::from_value::<canonical_types::LlmDiscoveredModel>(
                                        value,
                                    )
                                    .ok()
                                })
                                .ok_or_else(|| {
                                    LlmError::new(
                                        "DeepSeek discovery metadata is invalid",
                                        "INVALID_ADAPTER_STATE",
                                    )
                                })?,
                        );
                    }
                    Ok(out)
                })
                    as deepseek::types::BoxFutureSend<
                        Result<Vec<canonical_types::LlmDiscoveredModel>, LlmError>,
                    >
            })
                as Arc<
                    dyn Fn(
                            String,
                        ) -> deepseek::types::BoxFutureSend<
                            Result<Vec<canonical_types::LlmDiscoveredModel>, LlmError>,
                        > + Send
                        + Sync,
                >
        };

        let entry = canonical_types::LlmConfigurableProvider {
            provider: PROVIDER.into(),
            display_name: DISPLAY_NAME.into(),
            settings_ns: PLUGIN_NAME.into(),
            settings_path: vec![],
            declared: None,
            default_base_url: None,
            base_url_env: None,
            native_auth: None,
            error: None,
        };
        let directory = runtime
            .register_configurable_providers(&[entry])
            .map_err(|error| anyhow::anyhow!(error.failure.message))?;

        let registration = register_deepseek_provider(
            &runtime,
            PROVIDER,
            PLUGIN_NAME,
            DeepSeekProviderDependencies {
                provider_name: DISPLAY_NAME.into(),
                client_version: self.client_version.clone(),
                options: Arc::new(options),
                connect,
                resolve_auth,
                missing_credential: missing,
                discover_models: discover,
            },
        )
        .map_err(|error| anyhow::anyhow!(error.failure.message))?;

        let following = self
            .resolved()
            .map(|resolved| resolved.listing.is_some())
            .unwrap_or(false);
        let handles = PluginHandles {
            registration,
            listings,
            plugin: self.clone(),
            following: std::sync::Mutex::new(following),
        };
        let _ = &directory;
        // The directory and connection guard detach with the activation.
        ctx.effect(move || async move {
            drop(guard);
            directory.dispose();
        })
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
        Ok(handles)
    }
}

#[async_trait]
impl dsh_cordis::Plugin for DeepSeekApiKeyPlugin {
    fn name(&self) -> &'static str {
        PLUGIN_NAME
    }

    async fn apply(&self, ctx: &dsh_cordis::Context) -> anyhow::Result<()> {
        // The trait mount keeps no handles for the host; integration layers that
        // forward volatile updates use `DeepSeekApiKeyPlugin::apply` directly.
        let this = Arc::new(Self {
            options: RwLock::new(
                self.options
                    .read()
                    .expect("api-key options poisoned")
                    .clone(),
            ),
            listing_options: self.listing_options.clone(),
            api_key_env: RwLock::new(
                self.api_key_env
                    .read()
                    .expect("api-key reference poisoned")
                    .clone(),
            ),
            environment: self.environment.clone(),
            client_version: self.client_version.clone(),
        });
        let handles = this.apply(ctx)?;
        ctx.effect(move || async move {
            handles.dispose();
        })?;
        Ok(())
    }
}

// Re-export the oracle-owned config vocabulary for consumers of this route.
pub use deepseek::config::DeepSeekOptions as ApiKeyOptions;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_credential_payload_is_oracle_exact() {
        let error = missing_api_key("DEEPSEEK_API_KEY");
        assert_eq!(
            error.failure.message,
            "llm-deepseek: no API key for provider route \"deepseek-official\"; store DEEPSEEK_API_KEY through the credentials service (the web Models page writes it), or export DEEPSEEK_API_KEY in the launching environment"
        );
        assert_eq!(error.failure.code, "MISSING_CREDENTIAL");
    }

    #[test]
    fn listing_follows_only_official_origin_built_in_catalog() {
        let options = deepseek::config::DeepSeekOptions::default();
        let resolved = resolve_api_key_options(
            &options,
            None,
            &deepseek::listing_config::ModelListingOptions::default(),
            None,
        )
        .unwrap();
        assert_eq!(resolved.api_key_env.as_str(), "DEEPSEEK_API_KEY");
        let listing = resolved
            .listing
            .expect("official built-in catalog follows the listing");
        assert_eq!(listing.url, "https://api.deepseek.com/models");
        assert_eq!(listing.timing.timeout_ms, 5_000.0);
        assert_eq!(listing.timing.max_age_ms, 600_000);

        let mut custom = deepseek::config::DeepSeekOptions::default();
        custom.base_url = Some("https://proxy.example.com/anthropic".into());
        let resolved = resolve_api_key_options(
            &custom,
            None,
            &deepseek::listing_config::ModelListingOptions::default(),
            None,
        )
        .unwrap();
        assert!(resolved.listing.is_none());
    }
}
