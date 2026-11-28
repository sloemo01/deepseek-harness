//! Migration unit `u090a`: account-token authentication, the account model
//! listing, and version gating for the DeepSeek account route.
//!
//! Rust migration of `packages/llm/llm-deepseek-account/src/index.ts`,
//! `config.ts`, and `account-tasks.ts`. The plugin composes the unified LLM
//! runtime (`llm` service) and the DeepSeek request-authentication service
//! (`deepseekAuth`).

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, RwLock};

use async_trait::async_trait;

use dsh_account_deepseek_auth::units::u004a::{
    AuthorizeFailure, DeepSeekAuth, DeepSeekAuthBilling, DeepSeekAuthConnection,
    DeepSeekAuthDestination, DeepSeekAuthKind, DeepSeekAuthRequest,
};
use dsh_llm_llm::units::u085a::{ACCOUNT_QUOTA_EXCEEDED_CODE, LlmError, QUOTA_EXCEEDED_CODE};
use dsh_llm_llm::units::u085b::types as canonical_types;
use dsh_llm_llm::units::u085c as canonical_runtime;
use dsh_llm_llm_deepseek::units::u087b as deepseek;
use dsh_llm_llm_deepseek::units::u087b::host::{
    DeepSeekProviderDependencies, DeepSeekProviderRegistration, RouteConnection,
    create_model_listing_cache, register_deepseek_provider,
};
use dsh_llm_llm_deepseek::units::u087b::types::DeepSeekRequestAuth;
use dsh_util_launch_environment::LaunchEnvironmentSnapshot;

pub use deepseek::listed_catalog::ModelOverride;

pub const PLUGIN_NAME: &str = "llm-deepseek-account";
pub const PROVIDER: &str = "deepseek-account";
pub const DISPLAY_NAME: &str = "DeepSeek Account";
/// Service key of the DeepSeek request-authentication service, matching the
/// oracle's `ctx.deepseekAuth` injection.
pub const DEEPSEEK_AUTH_SERVICE_KEY: &str = "deepseekAuth";

pub const MODELS_CONFIG_REJECTION: &str = "llm-deepseek-account: models is no longer configurable; the account /models listing supplies the catalog. Remove models from this entry and adjust single models with modelOverrides.<model id>";

/// The failure of a request whose account signed out before it finished: the
/// code a request made after the sign-out fails with.
pub fn signed_out_mid_request(cause: LlmError) -> LlmError {
    let mut error = LlmError::new(
        "The DeepSeek account signed out before this request finished. Sign in to DeepSeek to use the account provider.",
        "ACCOUNT_SIGN_IN_REQUIRED",
    );
    error.cause = Some(cause.failure.message);
    error
}

/// Exact missing-credential diagnostic of the account route.
pub fn missing_account_credential() -> LlmError {
    LlmError::new(
        "Sign in to DeepSeek to use the account provider. The request destination must allow account authentication.",
        "ACCOUNT_SIGN_IN_REQUIRED",
    )
}

/// Account sign-out policy over running tasks. The oracle iterates the Agent
/// registry; the native seam is this narrow facade the integrating host
/// implements over its agent plane.
pub trait AccountTaskFacade: Send + Sync {
    /// End the running tasks whose latest request used the account route
    /// `provider`, keeping their inboxes.
    fn cancel_account_tasks(&self, provider: &str);
    /// Whether any running task's latest bound request used the account route.
    fn has_running_account_task(&self, provider: &str) -> bool;
}

/// One validated configuration generation of the account route.
#[derive(Clone, Debug)]
pub struct ResolvedAccountOptions {
    /// Messages settings; request resolution replaces `models` with the resolved account catalog.
    pub protocol: deepseek::types::DeepSeekConnectionOptions,
    /// Listing endpoint and cache timing.
    pub catalog: deepseek::listing_config::ListingSettings,
    /// Overrides by model id, holding only the fields each one declares.
    pub model_overrides: Arc<HashMap<String, ModelOverride>>,
}

/// Validate one override entry exactly as the oracle's `resolveOverride`:
/// declared fields merge over an image-capable stand-in and the merged entry
/// re-enters catalog validation.
pub fn resolve_override(id: &str, override_: &ModelOverride) -> Result<ModelOverride, String> {
    if id.is_empty() {
        return Err("llm-deepseek-account: modelOverrides keys must be non-empty model ids".into());
    }
    let input = deepseek::config::CatalogModelInput {
        id: id.into(),
        name: override_.name.clone(),
        description: override_.description.clone(),
        context_window: override_.context_window.map(|value| value as f64),
        max_tokens: override_.max_tokens.map(|value| value as f64),
        input_modalities: Some(
            override_
                .input_modalities
                .clone()
                .unwrap_or_else(|| {
                    vec![
                        dsh_llm_llm::units::u085a::ModelModality::Text,
                        dsh_llm_llm::units::u085a::ModelModality::Image,
                    ]
                })
                .iter()
                .map(|modality| match modality {
                    dsh_llm_llm::units::u085a::ModelModality::Image => "image".into(),
                    _ => "text".into(),
                })
                .collect(),
        ),
        image_pixel_budget: override_
            .image_pixel_budget
            .map(|budget| serde_json::to_value(budget).unwrap_or(serde_json::Value::Null)),
        image_target_bytes: override_.image_target_bytes.map(|value| value as f64),
        system_prompt_update: override_.system_prompt_update.clone(),
        tool_update: override_
            .tool_update
            .map(|update| update.as_str().to_owned()),
        extra: serde_json::Map::new(),
    };
    let mut options = deepseek::config::DeepSeekOptions::default();
    options.models = Some(vec![input]);
    deepseek::config::resolve_adapter_options(&options, None).map_err(|error| {
        format!("llm-deepseek-account: modelOverrides.{id} is invalid: {error}")
    })?;
    Ok(override_.clone())
}

/// The one explicit resolve step from raw account settings to validated facts.
pub fn resolve_account_options(
    options: &deepseek::config::DeepSeekOptions,
    overrides: &HashMap<String, ModelOverride>,
    listing: &deepseek::listing_config::ModelListingOptions,
    environment: Option<&LaunchEnvironmentSnapshot>,
) -> Result<ResolvedAccountOptions, String> {
    if options.models.is_some() {
        return Err(MODELS_CONFIG_REJECTION.into());
    }
    let timing = deepseek::listing_config::resolve_listing_timing(listing, PLUGIN_NAME)?;
    let environment_base_url = environment
        .and_then(|snapshot| snapshot.get(deepseek::config::BASE_URL_ENV))
        .map(|entry| entry.value);
    let protocol =
        deepseek::config::resolve_adapter_options(options, environment_base_url.as_deref())?;
    let mut validated = HashMap::new();
    for (id, override_) in overrides {
        validated.insert(id.clone(), resolve_override(id, override_)?);
    }
    Ok(ResolvedAccountOptions {
        catalog: deepseek::listing_config::ListingSettings::new(
            timing.timeout_ms,
            timing.max_age_ms,
            deepseek::listing::model_listing_url(&protocol.base_url),
        ),
        protocol,
        model_overrides: Arc::new(validated),
    })
}

/// Account-token authentication, the account model listing, and version gating
/// for the DeepSeek account route.
pub struct DeepSeekAccountPlugin {
    options: RwLock<deepseek::config::DeepSeekOptions>,
    overrides: RwLock<HashMap<String, ModelOverride>>,
    listing_options: deepseek::listing_config::ModelListingOptions,
    environment: Option<LaunchEnvironmentSnapshot>,
    client_version: String,
    tasks: Option<Arc<dyn AccountTaskFacade>>,
}

impl DeepSeekAccountPlugin {
    pub fn new(
        config: deepseek::config::DeepSeekOptions,
        overrides: HashMap<String, ModelOverride>,
        models_timeout_ms: Option<f64>,
        models_max_age_ms: Option<f64>,
        environment: Option<LaunchEnvironmentSnapshot>,
        tasks: Option<Arc<dyn AccountTaskFacade>>,
    ) -> Result<Self, String> {
        let plugin = Self {
            options: RwLock::new(config),
            overrides: RwLock::new(overrides),
            listing_options: deepseek::listing_config::ModelListingOptions {
                models_timeout_ms,
                models_max_age_ms,
            },
            environment,
            client_version: dsh_llm_llm::units::u085a::attribution::AttributionIdentity::default()
                .version,
            tasks,
        };
        // Fail loud at load, exactly as the oracle resolves one generation in `apply`.
        plugin.resolved()?;
        Ok(plugin)
    }

    fn resolved(&self) -> Result<ResolvedAccountOptions, String> {
        let options = self
            .options
            .read()
            .expect("account options poisoned")
            .clone();
        let overrides = self
            .overrides
            .read()
            .expect("account overrides poisoned")
            .clone();
        resolve_account_options(
            &options,
            &overrides,
            &self.listing_options,
            self.environment.as_ref(),
        )
    }

    /// End this route's running tasks after the account signs out, exactly as
    /// the oracle's `deepseek-account/signed-out` listener does. The
    /// integrating host calls this from its account-service sign-out event;
    /// requests that outlive the plugin end their tasks through the released
    /// credential's error mapping instead.
    pub fn notify_signed_out(&self) {
        if let Some(tasks) = &self.tasks {
            tasks.cancel_account_tasks(PROVIDER);
        }
    }

    /// Whether any running task bills the account route, backing the account
    /// service's sign-out confirmation exactly as the oracle's running task
    /// report does.
    pub fn has_running_account_task(&self) -> bool {
        self.tasks
            .as_ref()
            .is_some_and(|tasks| tasks.has_running_account_task(PROVIDER))
    }

    /// Replace the volatile configuration generation.
    pub fn reconfigure(
        &self,
        config: deepseek::config::DeepSeekOptions,
        overrides: HashMap<String, ModelOverride>,
    ) -> Result<(), String> {
        *self.overrides.write().expect("account overrides poisoned") = overrides;
        *self.options.write().expect("account options poisoned") = config;
        self.resolved().map(|_| ())
    }
}

/// Mounted handles of one activation, used by the integrating host to forward
/// volatile settings updates exactly as the oracle's `loader/volatile-update`
/// listener does.
pub struct AccountPluginHandles {
    registration: DeepSeekProviderRegistration,
}

impl AccountPluginHandles {
    /// Forward one volatile settings update; a rejected configuration is
    /// reported by the transport's own listener, so this ignores it exactly as
    /// the oracle does.
    pub fn volatile_update(&self) {
        let _ = self.registration.volatile_update();
    }

    /// Detach every registration; the Cordis activation disposer calls this.
    pub fn dispose(self) {
        self.registration.dispose();
    }
}

fn authorize_error(error: AuthorizeFailure) -> LlmError {
    match error {
        AuthorizeFailure::Auth(error) => LlmError::new(error.to_string(), error.code().as_str()),
        // The oracle propagates store failures unchanged; the native auth hook
        // carries an LlmError channel, so the store failure text is surfaced
        // under its own stable code.
        AuthorizeFailure::Store(error) => LlmError::new(error.to_string(), "CREDENTIAL_STORE"),
        AuthorizeFailure::Aborted => LlmError::new("aborted", "ABORTED"),
    }
}

impl DeepSeekAccountPlugin {
    /// Mount the route against the unified LLM runtime.
    pub fn apply(
        self: Arc<Self>,
        ctx: &dsh_cordis::Context,
    ) -> anyhow::Result<AccountPluginHandles> {
        let runtime = ctx
            .get::<canonical_runtime::LlmRuntime>(canonical_runtime::LLM_RUNTIME_SERVICE_KEY)
            .ok_or_else(|| {
                anyhow::anyhow!("llm-deepseek-account requires the canonical llm runtime service")
            })?;
        let auth = ctx
            .get::<DeepSeekAuth>(DEEPSEEK_AUTH_SERVICE_KEY)
            .ok_or_else(|| {
                anyhow::anyhow!("llm-deepseek-account requires the deepseekAuth service")
            })?;

        // Every other DeepSeek consumer billed by the account sends the sign-in
        // to this route's deployment.
        let deployment_plugin = self.clone();
        let guard = auth
            .connect(
                DeepSeekAuthKind::Account,
                PROVIDER,
                Arc::new(move || {
                    let resolved = deployment_plugin
                        .resolved()
                        .map_err(|error| anyhow::anyhow!(error))?;
                    Ok(DeepSeekAuthConnection {
                        base_url: resolved.protocol.base_url.clone(),
                        reference: None,
                        owner: None,
                    })
                }),
            )
            .map_err(|error| anyhow::anyhow!(error.to_string()))?;

        let request_credential = {
            let auth = auth.clone();
            move |base_url: String, endpoint: String| {
                let auth = auth.clone();
                async move {
                    let mut connections = BTreeMap::new();
                    connections.insert(
                        DeepSeekAuthKind::Account,
                        DeepSeekAuthConnection {
                            base_url,
                            reference: None,
                            owner: None,
                        },
                    );
                    let request = DeepSeekAuthRequest {
                        consumer: PLUGIN_NAME.into(),
                        accepts: vec![DeepSeekAuthKind::Account],
                        billing: Some(DeepSeekAuthBilling::Account),
                        route: None,
                        destination: DeepSeekAuthDestination::Url(endpoint),
                        connections,
                        api_key_headers: None,
                    };
                    auth.authorize(&request, None).await
                }
            }
        };

        let resolve_auth = {
            let request_credential = Arc::new(request_credential);
            let tasks = self.tasks.clone();
            Arc::new(
                move |_protocol: deepseek::types::DeepSeekConnectionOptions, endpoint: String| {
                    let request_credential = request_credential.clone();
                    let tasks = tasks.clone();
                    Box::pin(async move {
                        // The connection generation's base URL is the one the
                        // credential is requested for; the protocol snapshot
                        // carries it.
                        let base_url = _protocol.base_url.clone();
                        let credential = (request_credential)(base_url, endpoint)
                            .await
                            .map_err(authorize_error)?;
                        let Some(credential) = credential else {
                            return Ok(None);
                        };
                        let revoked = credential.revoked.clone();
                        let reject = credential.reject.clone();
                        let on_request_error = Arc::new(move |error: LlmError| {
                            let revoked = revoked.clone();
                            let reject = reject.clone();
                            let tasks = tasks.clone();
                            Box::pin(async move {
                                let revoked_now =
                                    revoked.as_ref().is_some_and(|token| token.is_cancelled());
                                let mapped = if revoked_now {
                                    signed_out_mid_request(error)
                                } else if error.failure.code == QUOTA_EXCEEDED_CODE {
                                    let mut quota = LlmError::new(
                                        error.failure.message.clone(),
                                        ACCOUNT_QUOTA_EXCEEDED_CODE,
                                    );
                                    quota.failure.status = error.failure.status;
                                    quota.cause = Some(error.failure.message);
                                    quota
                                } else if error.failure.status != Some(401) {
                                    error
                                } else {
                                    let mut rejected = LlmError::new(
                                        error.failure.message.clone(),
                                        "ACCOUNT_TOKEN_INVALID",
                                    );
                                    rejected.failure.status = error.failure.status;
                                    rejected.cause = Some(error.failure.message);
                                    if let Some(reject) = &reject {
                                        (reject)().await;
                                    }
                                    rejected
                                };
                                // A request can outlive this plugin and the sign-out listener
                                // it mounts. Once the credential it carried is signed out, by
                                // the user or by the rejection above, the request ends this
                                // route's tasks itself.
                                if revoked.as_ref().is_some_and(|token| token.is_cancelled())
                                    && let Some(tasks) = &tasks
                                {
                                    tasks.cancel_account_tasks(PROVIDER);
                                }
                                mapped
                            })
                                as deepseek::types::BoxFutureSend<LlmError>
                        })
                            as Arc<
                                dyn Fn(LlmError) -> deepseek::types::BoxFutureSend<LlmError>
                                    + Send
                                    + Sync,
                            >;
                        Ok(Some(DeepSeekRequestAuth {
                            headers: credential.headers.into_iter().collect(),
                            revoked: credential.revoked.clone(),
                            on_request_error: Some(on_request_error),
                        }))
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

        let catalog = create_model_listing_cache(
            ctx,
            PLUGIN_NAME,
            Arc::new({
                let plugin = self.clone();
                move || plugin.resolved().ok().map(|resolved| resolved.catalog)
            }),
            credential,
            Arc::new(|| {}),
        )
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;

        let supported = deepseek::config::resolve_adapter_options(
            &deepseek::config::DeepSeekOptions::default(),
            None,
        )
        .map_err(|error| anyhow::anyhow!(error))?
        .models;

        let logged_listing = Arc::new(std::sync::Mutex::new(
            Option::<deepseek::listing::ModelListing>::None,
        ));
        let connection_of = {
            let plugin = self.clone();
            let supported = supported.clone();
            let logged_listing = logged_listing.clone();
            move |view: &deepseek::listing_cache::ListingView| -> Result<RouteConnection, LlmError> {
                let resolved = plugin
                    .resolved()
                    .map_err(|error| LlmError::new(error, "INVALID_CONFIG"))?;
                let input = deepseek::listed_catalog::ListedCatalogInput {
                    listing: view
                        .listing
                        .as_ref()
                        .map(|listing| listing.entries.as_slice()),
                    supported: &supported,
                    overrides: &resolved.model_overrides,
                    route_max_tokens: resolved.protocol.max_tokens,
                    client_version: &plugin.client_version,
                };
                let result = deepseek::listed_catalog::resolve_listed_catalog(&input)
                    .map_err(|error| LlmError::new(error, "INVALID_CONFIG"))?;
                {
                    let mut logged = logged_listing.lock().expect("logged listing poisoned");
                    if logged.as_ref() != view.listing.as_ref() {
                        *logged = view.listing.clone();
                        for problem in &result.problems {
                            eprintln!("[{PLUGIN_NAME}] {problem}");
                        }
                    }
                }
                let mut protocol = resolved.protocol.clone();
                protocol.models = result.resolution.clone();
                Ok(RouteConnection {
                    protocol,
                    catalog: result,
                })
            }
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
        let directory = Arc::new(
            runtime
                .register_configurable_providers(&[entry.clone()])
                .map_err(|error| anyhow::anyhow!(error.failure.message))?,
        );

        let reported_error = Arc::new(std::sync::Mutex::new(Option::<Option<String>>::None));
        // Publish override diagnostics on the provider directory.
        let discovered = {
            let directory_entry = entry.clone();
            let reported_error = reported_error.clone();
            let directory = directory.clone();
            move |connection: &RouteConnection| {
                let error = if connection.catalog.override_errors.is_empty() {
                    None
                } else {
                    Some(connection.catalog.override_errors.join("; "))
                };
                let mut reported = reported_error.lock().expect("reported error poisoned");
                if reported.as_ref() != Some(&error) {
                    *reported = Some(error.clone());
                    let mut next = directory_entry.clone();
                    next.error = error;
                    let _ = directory.replace(&[next]);
                }
            }
        };

        let options = {
            let connection_of = connection_of.clone();
            let catalog = catalog.clone();
            move || connection_of(&catalog.current())
        };
        let connect = {
            let plugin = self.clone();
            let connection_of = connection_of.clone();
            let catalog = catalog.clone();
            Arc::new(move |signal: Option<tokio_util::sync::CancellationToken>| {
                let plugin = plugin.clone();
                let connection_of = connection_of.clone();
                let catalog = catalog.clone();
                Box::pin(async move {
                    let settings = plugin
                        .resolved()
                        .map_err(|error| LlmError::new(error, "INVALID_CONFIG"))?;
                    let view = catalog
                        .view(settings.catalog, signal)
                        .await
                        .map_err(|error| LlmError::new(error, "MODEL_LISTING"))?;
                    connection_of(&view)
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

        let missing =
            Arc::new(|| missing_account_credential()) as Arc<dyn Fn() -> LlmError + Send + Sync>;

        let discover = {
            let plugin = self.clone();
            let catalog = catalog.clone();
            let discovered = discovered.clone();
            Arc::new(move |provider: String| {
                let plugin = plugin.clone();
                let catalog = catalog.clone();
                let discovered = discovered.clone();
                Box::pin(async move {
                    let settings = plugin
                        .resolved()
                        .map_err(|error| LlmError::new(error, "INVALID_CONFIG"))?;
                    let view = catalog
                        .view(settings.catalog.clone(), None)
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
                        supported: &deepseek::config::resolve_adapter_options(
                            &deepseek::config::DeepSeekOptions::default(),
                            None,
                        )
                        .map_err(|error| LlmError::new(error, "INVALID_CONFIG"))?
                        .models,
                        overrides: &settings.model_overrides,
                        route_max_tokens: settings.protocol.max_tokens,
                        client_version: &plugin.client_version,
                    };
                    let result = deepseek::listed_catalog::resolve_listed_catalog(&input)
                        .map_err(|error| LlmError::new(error, "INVALID_CONFIG"))?;
                    let mut protocol = settings.protocol.clone();
                    protocol.models = result.resolution.clone();
                    let connection = RouteConnection {
                        protocol,
                        catalog: result,
                    };
                    discovered(&connection);
                    let mut out = Vec::with_capacity(connection.catalog.offered.len());
                    for model in &connection.catalog.offered {
                        let info = deepseek::model_info::catalog_model_info(
                            &provider,
                            model,
                            connection.catalog.badges.get(&model.id).cloned(),
                        );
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

        ctx.effect(move || async move {
            drop(guard);
            if let Ok(directory) = Arc::try_unwrap(directory) {
                directory.dispose();
            }
        })
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;

        Ok(AccountPluginHandles { registration })
    }
}

#[async_trait]
impl dsh_cordis::Plugin for DeepSeekAccountPlugin {
    fn name(&self) -> &'static str {
        PLUGIN_NAME
    }

    async fn apply(&self, ctx: &dsh_cordis::Context) -> anyhow::Result<()> {
        let this = Arc::new(Self {
            options: RwLock::new(
                self.options
                    .read()
                    .expect("account options poisoned")
                    .clone(),
            ),
            overrides: RwLock::new(
                self.overrides
                    .read()
                    .expect("account overrides poisoned")
                    .clone(),
            ),
            listing_options: self.listing_options.clone(),
            environment: self.environment.clone(),
            client_version: self.client_version.clone(),
            tasks: self.tasks.clone(),
        });
        let handles = this.apply(ctx)?;
        ctx.effect(move || async move {
            handles.dispose();
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oracle_exact_error_payloads() {
        let missing = missing_account_credential();
        assert_eq!(
            missing.failure.message,
            "Sign in to DeepSeek to use the account provider. The request destination must allow account authentication."
        );
        assert_eq!(missing.failure.code, "ACCOUNT_SIGN_IN_REQUIRED");
        let signed_out = signed_out_mid_request(LlmError::new("inner", "TRANSPORT"));
        assert_eq!(
            signed_out.failure.message,
            "The DeepSeek account signed out before this request finished. Sign in to DeepSeek to use the account provider."
        );
        assert_eq!(signed_out.failure.code, "ACCOUNT_SIGN_IN_REQUIRED");
    }

    #[test]
    fn models_key_is_rejected_with_oracle_message() {
        let mut options = deepseek::config::DeepSeekOptions::default();
        options.models = Some(vec![]);
        let error = resolve_account_options(
            &options,
            &HashMap::new(),
            &deepseek::listing_config::ModelListingOptions::default(),
            None,
        )
        .unwrap_err();
        assert_eq!(error, MODELS_CONFIG_REJECTION);
    }

    #[test]
    fn override_validation_messages_are_oracle_exact() {
        let override_ = ModelOverride {
            context_window: Some(0),
            ..ModelOverride::default()
        };
        let error = resolve_override("deepseek-flash", &override_).unwrap_err();
        assert!(
            error.starts_with("llm-deepseek-account: modelOverrides.deepseek-flash is invalid: llm-deepseek: catalog model \"deepseek-flash\" contextWindow must be a positive integer"),
            "unexpected: {error}"
        );
        assert_eq!(
            resolve_override("", &ModelOverride::default()).unwrap_err(),
            "llm-deepseek-account: modelOverrides keys must be non-empty model ids"
        );
    }

    #[test]
    fn valid_override_resolves() {
        let override_ = ModelOverride {
            context_window: Some(500_000),
            ..ModelOverride::default()
        };
        assert!(resolve_override("deepseek-flash", &override_).is_ok());
    }
}
