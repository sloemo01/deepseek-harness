//! Composition glue for the pi-ai adapter: conversion of resolved
//! configuration profiles into the adapter's immutable snapshot vocabulary,
//! and the canonical (`u085c`) runtime-plane implementation that lets one
//! `PiAiAdapter` register its routes on the unified LLM runtime.
//!
//! Contract decision: the legacy serializer vocabulary (`u085a`) remains the
//! adapter's internal wire plane exactly as in `llm-deepseek`; this module is
//! the single boundary that converts canonical generate options, model
//! metadata, retry policies, and stream chunks across it. Conversion failures
//! are `INVALID_ADAPTER_STATE` because both planes are harness-owned.

use std::sync::Arc;

use async_stream::stream;
use async_trait::async_trait;
use futures::StreamExt;
use indexmap::IndexMap;

use canonical_runtime::LlmAdapter as CanonicalAdapter;
use dsh_llm_llm::units::u085a::{GenerateOptions, LlmAdapter as LegacyAdapter};
use dsh_llm_llm::units::u085b::retry_policy::ResolvedRetryPolicy as CanonicalRetryPolicy;
use dsh_llm_llm::units::u085b::types as canonical_types;
use dsh_llm_llm::units::u085c as canonical_runtime;

use crate::units::u084b::config::ResolvedPiAiProviderProfile as ConfigProfile;
use crate::units::u084b::context::request_image_target;
use crate::units::u084b::image_policy::resolve_image_request_budget_parts;
use crate::units::u084c::pi::PiModel;

use super::adapter::{PiAiAdapter, ResolvedPiAiProviderProfile};
use super::model::PiAiModel;

/// Materialize one pi-ai catalog model into the adapter's model vocabulary.
/// Unknown upstream members are preserved verbatim through the flatten seam,
/// mirroring the oracle's spread-not-enumerate rule.
pub fn pi_model_to_adapter_model(model: &PiModel) -> Result<PiAiModel, String> {
    let value = serde_json::to_value(model)
        .map_err(|error| format!("pi-ai model \"{}\" is not serializable: {error}", model.id))?;
    serde_json::from_value(value).map_err(|error| {
        format!(
            "pi-ai model \"{}\" cannot enter the adapter plane: {error}",
            model.id
        )
    })
}

/// Convert one resolved configuration profile into the adapter's immutable
/// snapshot profile. Models come from the route's materialized pi provider;
/// a route whose provider construction failed carries no serviceable models,
/// exactly as the oracle's collection omits it.
pub fn adapter_profile_from_config(
    profile: &ConfigProfile,
) -> Result<ResolvedPiAiProviderProfile, String> {
    let models = match profile.pi_provider.as_ref() {
        Some(provider) => provider
            .models
            .iter()
            .map(pi_model_to_adapter_model)
            .collect::<Result<Vec<_>, _>>()?,
        None => Vec::new(),
    };
    Ok(ResolvedPiAiProviderProfile {
        provider: profile.provider.clone(),
        display_name: profile.display_name.clone(),
        models,
        configured_max_tokens: profile
            .configured_max_tokens
            .iter()
            .map(|(model, cap)| (model.clone(), *cap as f64))
            .collect(),
        model_errors: profile.model_errors.clone(),
        catalog_error: profile.catalog_error.clone(),
        has_pi_provider: profile.pi_provider.is_some(),
        reasoning: profile.reasoning.clone(),
        thinking_budgets: profile
            .thinking_budgets
            .as_ref()
            .and_then(|budgets| serde_json::to_value(budgets).ok()),
        cache_retention: profile.cache_retention.clone(),
        transport: profile.transport.clone(),
        timeout_ms: profile.timeout_ms,
        websocket_connect_timeout_ms: profile.websocket_connect_timeout_ms,
        stream_idle_timeout_ms: profile.stream_idle_timeout_ms,
        headers: profile
            .headers
            .as_ref()
            .map(|headers| {
                headers
                    .iter()
                    .map(|(name, value)| (name.clone(), value.clone()))
                    .collect()
            })
            .unwrap_or_default(),
        retry_policy: Some(profile.retry_policy.clone()),
        max_request_image_bytes: profile.max_request_image_bytes,
        max_request_images: profile.max_request_images,
        image_offload_count_quantum: profile.image_offload_count_quantum,
        request_image_budget_count: profile.request_image_budget_count,
        request_image_pixel_budget: profile.request_image_pixel_budget,
        request_image_max_dimension: profile.request_image_max_dimension,
        max_image_bytes: profile.max_image_bytes,
    })
}

/// Convert a whole resolved profile map, keyed identically. Failure of one
/// route's conversion rejects the snapshot because a partial snapshot would
/// silently drop serviceable models from an otherwise configured route.
pub fn adapter_profiles_from_config(
    profiles: &IndexMap<String, ConfigProfile>,
) -> Result<IndexMap<String, ResolvedPiAiProviderProfile>, String> {
    profiles
        .iter()
        .map(|(provider, profile)| {
            adapter_profile_from_config(profile).map(|converted| (provider.clone(), converted))
        })
        .collect()
}

fn canonical_conversion_error(message: impl Into<String>) -> canonical_runtime::LlmError {
    canonical_runtime::LlmError::new(message, "INVALID_ADAPTER_STATE")
}

fn canonical_error(error: dsh_llm_llm::units::u085a::LlmError) -> canonical_runtime::LlmError {
    let failure = serde_json::to_value(&error.failure)
        .ok()
        .and_then(|value| serde_json::from_value::<canonical_types::LlmFailure>(value).ok());
    match failure {
        Some(failure) => {
            let mut converted = canonical_runtime::LlmError::with_failure(failure);
            converted.cause = error.cause;
            converted
        }
        None => canonical_runtime::LlmError::new(error.failure.message, error.failure.code),
    }
}

fn legacy_generate_options(
    options: &canonical_types::GenerateOptions,
) -> Result<GenerateOptions, canonical_runtime::LlmError> {
    let max_tokens = match options.max_tokens {
        None => None,
        Some(value)
            if value.is_finite()
                && value.fract() == 0.0
                && value >= 0.0
                && value <= u64::MAX as f64 =>
        {
            Some(value as u64)
        }
        Some(_) => {
            return Err(canonical_runtime::LlmError::new(
                "maxTokens must be a nonnegative integer for pi-ai request serialization",
                "INVALID_REQUEST",
            ));
        }
    };
    let mut value = serde_json::to_value(options).map_err(|error| {
        canonical_conversion_error(format!(
            "canonical generate options are not serializable: {error}"
        ))
    })?;
    if let Some(object) = value.as_object_mut() {
        object.remove("maxTokens");
    }
    let mut legacy: GenerateOptions = serde_json::from_value(value).map_err(|error| {
        canonical_conversion_error(format!(
            "canonical generate options cannot enter pi-ai serialization: {error}"
        ))
    })?;
    legacy.max_tokens = max_tokens;
    legacy.signal = options.signal.clone();
    Ok(legacy)
}

fn canonical_chunk(
    chunk: dsh_llm_llm::units::u085a::StreamChunk,
) -> Result<canonical_types::StreamChunk, canonical_runtime::LlmError> {
    serde_json::to_value(chunk)
        .ok()
        .and_then(|value| serde_json::from_value(value).ok())
        .ok_or_else(|| {
            canonical_conversion_error(
                "pi-ai emitted a stream chunk outside the canonical LLM plane",
            )
        })
}

/// Canonical runtime-plane wrapper. `PiAiAdapter` is not `Clone`, so the
/// canonical stream contract (a `'static` stream) is implemented over a
/// shared handle rather than the adapter directly; registration passes
/// `Arc::new(CanonicalPiAiAdapter::new(adapter))`. Runtime consumers observe
/// one stream-error and stream-chunk ownership plane; retry policy, exact
/// image budgets, and model metadata all read the same immutable
/// per-operation snapshot the legacy implementation freezes.
pub struct CanonicalPiAiAdapter {
    adapter: Arc<PiAiAdapter>,
}

impl CanonicalPiAiAdapter {
    pub fn new(adapter: Arc<PiAiAdapter>) -> Self {
        Self { adapter }
    }

    pub fn adapter(&self) -> Arc<PiAiAdapter> {
        self.adapter.clone()
    }
}

#[async_trait]
impl CanonicalAdapter for CanonicalPiAiAdapter {
    fn provider_info(&self, provider: &str) -> canonical_types::LlmProviderInfo {
        let snapshot = self.adapter.capture();
        canonical_types::LlmProviderInfo {
            id: provider.into(),
            name: snapshot
                .get(provider)
                .map(|profile| profile.display_name.clone())
                .unwrap_or_else(|| provider.into()),
        }
    }

    fn provider_retry_policy(&self, provider: &str) -> Option<CanonicalRetryPolicy> {
        let snapshot = self.adapter.capture();
        let policy = snapshot.get(provider)?.retry_policy.as_ref()?;
        serde_json::to_value(policy)
            .ok()
            .and_then(|value| serde_json::from_value(value).ok())
    }

    fn image_request_target(
        &self,
        provider: &str,
        model: &str,
        image: &canonical_types::ImageAttachmentRef,
    ) -> canonical_types::ImageRequestTarget {
        let snapshot = self.adapter.capture();
        let fallback = canonical_types::ImageRequestTarget {
            width: image.width,
            height: image.height,
            max_image_bytes: image.bytes,
            image_target_bytes: image.bytes,
        };
        let (Ok(profile), Ok(selected)) = (
            self.adapter.profile_of(&snapshot, provider),
            self.adapter.model_of(&snapshot, provider, model),
        ) else {
            return fallback;
        };
        let input_limits = selected.extra.get("inputLimits");
        let budget = match resolve_image_request_budget_parts(
            input_limits,
            profile.max_request_image_bytes,
            profile.request_image_budget_count,
            profile.max_image_bytes,
            profile.request_image_max_dimension,
            profile.request_image_pixel_budget,
        ) {
            Ok(budget) => budget,
            Err(_) => return fallback,
        };
        let target = request_image_target(image, budget);
        canonical_types::ImageRequestTarget {
            width: target.width,
            height: target.height,
            max_image_bytes: target.max_image_bytes,
            image_target_bytes: target.image_target_bytes,
        }
    }

    async fn list_models(
        &self,
        provider: &str,
    ) -> Result<Vec<canonical_types::LlmModelInfo>, canonical_runtime::LlmError> {
        let models = self
            .adapter
            .list_models(provider)
            .await
            .map_err(canonical_error)?;
        models
            .into_iter()
            .map(|model| {
                serde_json::to_value(model)
                    .ok()
                    .and_then(|value| serde_json::from_value(value).ok())
                    .ok_or_else(|| {
                        canonical_conversion_error(
                            "pi-ai model metadata could not enter the canonical LLM plane",
                        )
                    })
            })
            .collect()
    }

    async fn resolve_model(
        &self,
        provider: &str,
        model: &str,
        _signal: Option<tokio_util::sync::CancellationToken>,
    ) -> Result<canonical_types::LlmResolvedModelInfo, canonical_runtime::LlmError> {
        let resolved =
            <PiAiAdapter as LegacyAdapter>::resolve_model_info(&self.adapter, provider, model)
                .await
                .map_err(canonical_error)?;
        serde_json::to_value(resolved)
            .ok()
            .and_then(|value| serde_json::from_value(value).ok())
            .ok_or_else(|| {
                canonical_conversion_error(
                    "pi-ai model metadata could not enter the canonical LLM plane",
                )
            })
    }

    fn stream(&self, options: canonical_types::GenerateOptions) -> canonical_runtime::LlmStream {
        let adapter = self.adapter.clone();
        Box::pin(stream! {
            let legacy = match legacy_generate_options(&options) {
                Ok(options) => options,
                Err(error) => {
                    yield Err(error);
                    return;
                }
            };
            let mut legacy_stream = match <PiAiAdapter as LegacyAdapter>::stream(&adapter, legacy).await {
                Ok(stream) => stream,
                Err(error) => {
                    yield Err(canonical_error(error));
                    return;
                }
            };
            while let Some(chunk) = legacy_stream.next().await {
                yield canonical_chunk(chunk);
            }
        })
    }
}

/// Shareable adapter handle for registration and lifecycle composition.
pub type SharedPiAiAdapter = Arc<PiAiAdapter>;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::u084b::config::resolve_retry_policy_exact;
    use crate::units::u084c::pi::PiCost;

    fn pi_model() -> PiModel {
        PiModel {
            id: "m".into(),
            name: "M".into(),
            api: "openai-completions".into(),
            provider: "p".into(),
            base_url: "https://example.test/v1".into(),
            input: vec!["text".into(), "image".into()],
            input_limits: None,
            cost: PiCost {
                input: 1.0,
                output: 2.0,
                cache_read: 0.0,
                cache_write: 0.0,
                total: None,
            },
            headers: None,
            model_type: None,
            reasoning: true,
            thinking_level_map: None,
            prompt_cache: None,
            context_window: 1000,
            max_tokens: 100,
            sampling_params: None,
            sampling_params_by_thinking_level: None,
            compat: None,
            extra: Default::default(),
        }
    }

    #[test]
    fn pi_model_conversion_preserves_modalities_and_cost() {
        let converted = pi_model_to_adapter_model(&pi_model()).unwrap();
        assert_eq!(converted.input.len(), 2);
        assert!(converted.reasoning);
        assert!(converted.cost().is_some());
        assert_eq!(converted.context_window, Some(1000.0));
    }

    #[test]
    fn adapter_profile_conversion_carries_image_budgets_and_models() {
        let mut config_profile = ConfigProfile {
            provider: "p".into(),
            display_name: "P".into(),
            api_key_env: None,
            api: None,
            base_url: None,
            compat: None,
            default_context_window: 1,
            default_max_tokens: 1,
            default_input: vec!["text".into()],
            headers: None,
            reasoning: None,
            thinking_budgets: None,
            cache_retention: None,
            transport: None,
            timeout_ms: None,
            websocket_connect_timeout_ms: None,
            stream_idle_timeout_ms: 1.0,
            max_request_image_bytes: 400,
            max_request_images: 10,
            image_offload_count_quantum: 1,
            request_image_budget_count: 10,
            request_image_pixel_budget: 1000,
            request_image_max_dimension: None,
            max_image_bytes: Some(30),
            retry_policy: resolve_retry_policy_exact(None, "retry").unwrap(),
            pi_provider: None,
            catalog_error: None,
            model_errors: IndexMap::new(),
            configured_max_tokens: IndexMap::new(),
        };
        config_profile.pi_provider = Some(crate::units::u084c::pi::PiProvider {
            id: "p".into(),
            name: "P".into(),
            base_url: None,
            auth: serde_json::json!({}),
            models: vec![pi_model()],
            implementation: None,
        });
        let converted = adapter_profile_from_config(&config_profile).unwrap();
        assert_eq!(converted.models.len(), 1);
        assert!(converted.has_pi_provider);
        assert_eq!(converted.max_image_bytes, Some(30));
        assert_eq!(converted.request_image_pixel_budget, 1000);
        assert!(converted.retry_policy.is_some());
    }

    #[test]
    fn absent_provider_yields_empty_models_without_catalog_error_loss() {
        let config_profile = ConfigProfile {
            provider: "p".into(),
            display_name: "P".into(),
            api_key_env: None,
            api: None,
            base_url: None,
            compat: None,
            default_context_window: 1,
            default_max_tokens: 1,
            default_input: vec!["text".into()],
            headers: None,
            reasoning: None,
            thinking_budgets: None,
            cache_retention: None,
            transport: None,
            timeout_ms: None,
            websocket_connect_timeout_ms: None,
            stream_idle_timeout_ms: 1.0,
            max_request_image_bytes: 400,
            max_request_images: 10,
            image_offload_count_quantum: 1,
            request_image_budget_count: 10,
            request_image_pixel_budget: 1000,
            request_image_max_dimension: None,
            max_image_bytes: None,
            retry_policy: resolve_retry_policy_exact(None, "retry").unwrap(),
            pi_provider: None,
            catalog_error: Some("broken".into()),
            model_errors: IndexMap::new(),
            configured_max_tokens: IndexMap::new(),
        };
        let converted = adapter_profile_from_config(&config_profile).unwrap();
        assert!(converted.models.is_empty());
        assert!(!converted.has_pi_provider);
        assert_eq!(converted.catalog_error.as_deref(), Some("broken"));
    }
}
