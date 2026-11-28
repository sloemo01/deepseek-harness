//! Shared Host wiring for the DeepSeek protocol adapter.
//!
//! Rust migration of `packages/llm/llm-deepseek/src/host.ts`. The Cordis
//! loader's volatile-update event has no native plane yet, so retry-policy
//! replacement is exposed as [`DeepSeekProviderRegistration::volatile_update`]
//! for the integrating host to call from its settings-update listener, matching
//! the migration pattern other native plugins already use.

use std::sync::Arc;

use async_stream::stream;
use async_trait::async_trait;
use futures::StreamExt;
use tokio_util::sync::CancellationToken;

use dsh_llm_llm::units::u085a::LlmError;
use dsh_llm_llm::units::u085b::types as canonical_types;
use dsh_llm_llm::units::u085c as canonical_runtime;

use super::listed_catalog::{ListedCatalog, refuse_listed_model};
use super::listing::ModelListing;
use super::listing_cache::{ListingCacheDependencies, ModelListingCache};
use super::listing_config::ListingSettings;
use super::model_info::{catalog_model_info, model_info};
use super::types::{BoxFutureSend, DeepSeekConnectionOptions, DeepSeekRequestAuth, Headers};
use crate::units::u087a::DeepSeekAdapter;

/// Connection facts of one operation: protocol settings plus the catalog
/// resolved with them. This is the concrete form of the oracle's generic `C`:
/// both credential routes resolve their snapshots into exactly this shape
/// (`protocol.models` is the catalog's `resolution`).
#[derive(Clone, Debug)]
pub struct RouteConnection {
    pub protocol: DeepSeekConnectionOptions,
    pub catalog: ListedCatalog,
}

/// Provider-owned discovery, credential, and configuration callbacks, mirroring
/// `DeepSeekAdapterOptions` in the oracle's `host.ts`.
#[derive(Clone)]
pub struct DeepSeekProviderDependencies {
    /// Display name of the provider route.
    pub provider_name: String,
    /// This build's semantic version, reported in catalog refusals.
    pub client_version: String,
    /// The current configuration generation, without network I/O.
    pub options: Arc<dyn Fn() -> Result<RouteConnection, LlmError> + Send + Sync>,
    /// One operation's connection generation, loading the model listing when the route follows one.
    pub connect: Arc<
        dyn Fn(Option<CancellationToken>) -> BoxFutureSend<Result<RouteConnection, LlmError>>
            + Send
            + Sync,
    >,
    /// Release the request credential of one connection generation for one endpoint.
    pub resolve_auth: Arc<
        dyn Fn(
                DeepSeekConnectionOptions,
                String,
            ) -> BoxFutureSend<Result<Option<DeepSeekRequestAuth>, LlmError>>
            + Send
            + Sync,
    >,
    /// The diagnostic of a request no credential was released for.
    pub missing_credential: Arc<dyn Fn() -> LlmError + Send + Sync>,
    /// Endpoint interrogation for the settings namespace.
    pub discover_models: Arc<
        dyn Fn(String) -> BoxFutureSend<Result<Vec<canonical_types::LlmDiscoveredModel>, LlmError>>
            + Send
            + Sync,
    >,
}

fn canonical_error(error: &LlmError) -> canonical_runtime::LlmError {
    let failure = serde_json::to_value(&error.failure)
        .ok()
        .and_then(|value| serde_json::from_value::<canonical_types::LlmFailure>(value).ok());
    match failure {
        Some(failure) => {
            let mut converted = canonical_runtime::LlmError::with_failure(failure);
            converted.cause = error.cause.clone();
            converted
        }
        None => canonical_runtime::LlmError::new(
            error.failure.message.clone(),
            error.failure.code.clone(),
        ),
    }
}

fn canonical_model_info(
    model: dsh_llm_llm::units::u085a::LlmModelInfo,
) -> canonical_types::LlmModelInfo {
    serde_json::to_value(model)
        .ok()
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_else(|| canonical_types::LlmModelInfo {
            provider: String::new(),
            id: String::new(),
            name: String::new(),
            description: None,
            input_modalities: None,
            badge: None,
        })
}

fn canonical_resolved_info(
    model: dsh_llm_llm::units::u085a::LlmResolvedModelInfo,
) -> Result<canonical_types::LlmResolvedModelInfo, canonical_runtime::LlmError> {
    serde_json::to_value(model)
        .ok()
        .and_then(|value| serde_json::from_value(value).ok())
        .ok_or_else(|| {
            canonical_runtime::LlmError::new(
                "DeepSeek model metadata could not enter the canonical LLM plane",
                "INVALID_ADAPTER_STATE",
            )
        })
}

/// Provider-wire adapter bound to one route's live configuration, mirroring
/// the oracle adapter's connection-generation semantics: `resolveModel` and
/// `prepareCall` bind one `connect()` snapshot; `stream` connects per call.
pub struct DeepSeekRouteAdapter {
    provider: String,
    dependencies: Arc<DeepSeekProviderDependencies>,
    template: DeepSeekAdapter,
}

impl DeepSeekRouteAdapter {
    fn connection_stream(
        &self,
        connection: RouteConnection,
        options: canonical_types::GenerateOptions,
    ) -> canonical_runtime::LlmStream {
        let mut inner = self.template.clone();
        inner.provider = self.provider.clone();
        inner.base_url = connection.protocol.base_url.clone();
        let resolve_auth = self.dependencies.resolve_auth.clone();
        let protocol = connection.protocol.clone();
        inner.request_auth = Some(Arc::new(move |endpoint: String| {
            let protocol = protocol.clone();
            let resolve_auth = resolve_auth.clone();
            Box::pin(async move { (resolve_auth)(protocol, endpoint).await }) as _
        }));
        inner.missing_credential = Some(self.dependencies.missing_credential.clone());
        <DeepSeekAdapter as canonical_runtime::LlmAdapter>::stream(&inner, options)
    }
}

#[async_trait]
impl canonical_runtime::LlmAdapter for DeepSeekRouteAdapter {
    fn provider_info(&self, provider: &str) -> canonical_types::LlmProviderInfo {
        canonical_types::LlmProviderInfo {
            id: provider.into(),
            name: if provider == self.provider {
                self.dependencies.provider_name.clone()
            } else {
                provider.into()
            },
        }
    }

    fn provider_retry_policy(
        &self,
        _provider: &str,
    ) -> Option<dsh_llm_llm::units::u085b::retry_policy::ResolvedRetryPolicy> {
        let connection = (self.dependencies.options)().ok()?;
        serde_json::to_value(&connection.protocol.retry_policy)
            .ok()
            .and_then(|value| serde_json::from_value(value).ok())
    }

    async fn list_models(
        &self,
        provider: &str,
    ) -> Result<Vec<canonical_types::LlmModelInfo>, canonical_runtime::LlmError> {
        if provider != self.provider {
            return Err(canonical_runtime::LlmError::new(
                format!("DeepSeek adapter does not own provider \"{provider}\""),
                "NO_ADAPTER",
            ));
        }
        let connection = (self.dependencies.options)().map_err(|error| canonical_error(&error))?;
        Ok(connection
            .catalog
            .offered
            .iter()
            .map(|model| {
                catalog_model_info(
                    provider,
                    model,
                    connection.catalog.badges.get(&model.id).cloned(),
                )
            })
            .map(canonical_model_info)
            .collect())
    }

    async fn resolve_model(
        &self,
        provider: &str,
        model: &str,
        signal: Option<CancellationToken>,
    ) -> Result<canonical_types::LlmResolvedModelInfo, canonical_runtime::LlmError> {
        if provider != self.provider {
            return Err(canonical_runtime::LlmError::new(
                format!("DeepSeek adapter does not own provider \"{provider}\""),
                "NO_ADAPTER",
            ));
        }
        let connection = (self.dependencies.connect)(signal)
            .await
            .map_err(|error| canonical_error(&error))?;
        refuse_listed_model(
            model,
            connection.catalog.refusals.get(model),
            &self.dependencies.client_version,
        )
        .map_err(|error| canonical_error(&error))?;
        canonical_resolved_info(model_info(&connection.protocol, provider, model))
    }

    fn stream(&self, options: canonical_types::GenerateOptions) -> canonical_runtime::LlmStream {
        let this_provider = self.provider.clone();
        let dependencies = self.dependencies.clone();
        let template = self.template.clone();
        Box::pin(stream! {
            let signal = options.signal.clone();
            let connection = match (dependencies.connect)(signal).await {
                Ok(connection) => connection,
                Err(error) => {
                    yield Err(canonical_error(&error));
                    return;
                }
            };
            if let Err(error) = refuse_listed_model(
                &options.model,
                connection.catalog.refusals.get(&options.model),
                &dependencies.client_version,
            ) {
                yield Err(canonical_error(&error));
                return;
            }
            let adapter = DeepSeekRouteAdapter {
                provider: this_provider,
                dependencies,
                template,
            };
            let mut inner = adapter.connection_stream(connection, options);
            while let Some(item) = inner.next().await {
                yield item;
            }
        })
    }

    fn prepare_call(
        self: Arc<Self>,
        provider: String,
        model: String,
        signal: Option<CancellationToken>,
    ) -> canonical_runtime::BoxFutureSend<
        Result<canonical_runtime::PreparedAdapterCall, canonical_runtime::LlmError>,
    > {
        Box::pin(async move {
            if provider != self.provider {
                return Err(canonical_runtime::LlmError::new(
                    format!("DeepSeek adapter does not own provider \"{provider}\""),
                    "NO_ADAPTER",
                ));
            }
            // One connection generation binds resolution and dispatch exactly as
            // the oracle's `prepareCall` does.
            let connection = (self.dependencies.connect)(signal)
                .await
                .map_err(|error| canonical_error(&error))?;
            refuse_listed_model(
                &model,
                connection.catalog.refusals.get(&model),
                &self.dependencies.client_version,
            )
            .map_err(|error| canonical_error(&error))?;
            let resolved =
                canonical_resolved_info(model_info(&connection.protocol, &provider, &model))?;
            let this = self.clone();
            Ok(canonical_runtime::PreparedAdapterCall {
                model: resolved,
                dispatch: Arc::new(move |options| {
                    this.connection_stream(connection.clone(), options)
                }),
            })
        })
    }
}

/// Handles of one mounted route, disposed with the plugin activation. The
/// integrating host calls [`Self::volatile_update`] from its settings-update
/// listener, mirroring the oracle's `loader/volatile-update` subscription.
pub struct DeepSeekProviderRegistration {
    adapter: canonical_runtime::AdapterRegistrationHandle,
    discovery: Option<canonical_runtime::DiscoveryRegistrationHandle>,
    provider: String,
    dependencies: Arc<DeepSeekProviderDependencies>,
    registered_policy: std::sync::Mutex<Option<dsh_llm_llm::units::u085a::ResolvedRetryPolicy>>,
}

impl DeepSeekProviderRegistration {
    /// Re-read the live retry policy and re-register the route when it changed,
    /// exactly as the oracle's volatile-update listener does. Returns `Ok(false)`
    /// when the policy did not change.
    pub fn volatile_update(&self) -> Result<bool, canonical_runtime::LlmError> {
        let policy = ((self.dependencies.options)().map_err(|error| canonical_error(&error))?)
            .protocol
            .retry_policy;
        let mut registered = self
            .registered_policy
            .lock()
            .expect("deepseek provider policy poisoned");
        if registered.as_ref() == Some(&policy) {
            return Ok(false);
        }
        self.adapter.replace(&[self.provider.clone()])?;
        *registered = Some(policy);
        Ok(true)
    }

    /// Detach the adapter and discovery registrations.
    pub fn dispose(self) {
        if let Some(discovery) = self.discovery {
            discovery.dispose();
        }
        self.adapter.dispose();
    }
}

/// Register one provider with request-local transport services and live retry policy.
///
/// * `runtime` — the canonical LLM runtime service.
/// * `provider` — exact route owned by this plugin.
/// * `settings_ns` — settings namespace discovery is registered under.
/// * `dependencies` — provider-owned discovery, credential, and configuration callbacks.
pub fn register_deepseek_provider(
    runtime: &canonical_runtime::LlmRuntime,
    provider: &str,
    settings_ns: &str,
    dependencies: DeepSeekProviderDependencies,
) -> Result<DeepSeekProviderRegistration, canonical_runtime::LlmError> {
    let dependencies = Arc::new(dependencies);
    let mut template = DeepSeekAdapter::new(Arc::new(|| None));
    template.provider = provider.into();
    template.display_name = dependencies.provider_name.clone();
    let adapter = Arc::new(DeepSeekRouteAdapter {
        provider: provider.into(),
        dependencies: dependencies.clone(),
        template,
    });
    let registration = runtime.register_adapter(&[provider.to_owned()], adapter)?;
    let discover = {
        let dependencies = dependencies.clone();
        let provider = provider.to_owned();
        Arc::new(
            move |_request: canonical_types::LlmModelDiscoveryRequest,
                  signal: Option<CancellationToken>| {
                let dependencies = dependencies.clone();
                let provider = provider.clone();
                Box::pin(async move {
                    if signal.as_ref().is_some_and(CancellationToken::is_cancelled) {
                        return Err(canonical_runtime::LlmError::new("aborted", "ABORTED"));
                    }
                    (dependencies.discover_models)(provider)
                        .await
                        .map_err(|error| canonical_error(&error))
                }) as canonical_runtime::ModelDiscoveryFuture
            },
        ) as canonical_runtime::ModelDiscoveryFn
    };
    let discovery = runtime.register_model_discovery(settings_ns, discover).ok();
    let policy = (dependencies.options)()
        .ok()
        .map(|c| c.protocol.retry_policy);
    Ok(DeepSeekProviderRegistration {
        adapter: registration,
        discovery,
        provider: provider.into(),
        dependencies,
        registered_policy: std::sync::Mutex::new(policy),
    })
}

struct HostListingDependencies {
    settings: Arc<dyn Fn() -> Option<ListingSettings> + Send + Sync>,
    credential: Arc<dyn Fn(String) -> BoxFutureSend<Result<Option<Headers>, String>> + Send + Sync>,
    tag: String,
    changed: Arc<dyn Fn() + Send + Sync>,
}

#[async_trait]
impl ListingCacheDependencies for HostListingDependencies {
    fn settings(&self) -> Option<ListingSettings> {
        (self.settings)()
    }

    async fn credential(&self, url: &str) -> Result<Option<Headers>, String> {
        (self.credential)(url.to_owned()).await
    }

    async fn load(
        &self,
        url: &str,
        headers: Headers,
        signal: CancellationToken,
    ) -> Result<ModelListing, LlmError> {
        super::listing::request_model_listing(url, &headers, Some(signal), None).await
    }

    fn now(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_millis() as u64)
            .unwrap_or(0)
    }

    fn info(&self, message: &str) {
        // ACP reserves stdout for protocol messages, including during successful catalog loads.
        eprintln!("{} {}", self.tag, message);
    }

    fn warn(&self, message: &str) {
        eprintln!("{} {}", self.tag, message);
    }

    fn changed(&self) {
        (self.changed)()
    }
}

/// Own a route's listing refreshes, stderr diagnostics, and catalog-change notifications.
///
/// * `ctx` — provider plugin lifetime; the cache is disposed with it after active work settles.
/// * `owner` — plugin name used in diagnostics.
/// * `changed` — catalog-change notification, mirroring the oracle's `llm/models-updated` emit.
pub fn create_model_listing_cache(
    ctx: &dsh_cordis::Context,
    owner: &str,
    settings: Arc<dyn Fn() -> Option<ListingSettings> + Send + Sync>,
    credential: Arc<dyn Fn(String) -> BoxFutureSend<Result<Option<Headers>, String>> + Send + Sync>,
    changed: Arc<dyn Fn() + Send + Sync>,
) -> Result<Arc<ModelListingCache>, dsh_cordis::ContextError> {
    let cache = ModelListingCache::new(Arc::new(HostListingDependencies {
        settings,
        credential,
        tag: format!("[{owner}]"),
        changed,
    }));
    let disposal = cache.clone();
    ctx.effect(move || async move {
        disposal.dispose().await;
    })?;
    Ok(cache)
}
