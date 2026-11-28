//! Resolve pi-ai image resize metadata and route-owned overrides.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use dsh_llm_llm::units::u085a::LlmError;

use super::config::{DEFAULT_REQUEST_IMAGE_MAX_BYTES, ResolvedPiAiProviderProfile};
use super::context::PiImageRequestBudget;
use crate::units::u084c::pi::PiModel;

fn positive_u64(value: Option<&Value>) -> Option<u64> {
    value.and_then(Value::as_u64)
}

/// Resolve one model's image dimensions and hard raw encoded-byte limit.
/// Four base64 characters carry at most three raw bytes, including padding;
/// each division floors before conversion exactly as the TypeScript arithmetic.
pub fn resolve_image_request_budget(
    model: &PiModel,
    profile: &ResolvedPiAiProviderProfile,
) -> Result<PiImageRequestBudget, LlmError> {
    resolve_image_request_budget_parts(
        model.input_limits.as_ref(),
        profile.max_request_image_bytes,
        profile.request_image_budget_count,
        profile.max_image_bytes,
        profile.request_image_max_dimension,
        profile.request_image_pixel_budget,
    )
}

/// The same budget arithmetic over detached parts, for consumers whose model
/// and profile vocabulary differs from the configuration unit's (the adapter
/// plane keeps `inputLimits` inside its verbatim upstream extension object).
pub fn resolve_image_request_budget_parts(
    input_limits: Option<&Value>,
    max_request_image_bytes: u64,
    request_image_budget_count: u64,
    profile_max_image_bytes: Option<u64>,
    request_image_max_dimension: Option<u64>,
    request_image_pixel_budget: u64,
) -> Result<PiImageRequestBudget, LlmError> {
    let resize = input_limits
        .and_then(|limits| limits.get("images"))
        .and_then(|images| images.get("resize"));
    let max_width = request_image_max_dimension.or_else(|| {
        resize.and_then(|resize| positive_u64(resize.get("maxWidth")).map(|v| v as u64))
    });
    let max_height = request_image_max_dimension.or_else(|| {
        resize.and_then(|resize| positive_u64(resize.get("maxHeight")).map(|v| v as u64))
    });
    let catalog_bytes = resize
        .and_then(|resize| positive_u64(resize.get("maxBytes")))
        .map(|bytes| bytes / 4 * 3);
    let allocated_bytes = max_request_image_bytes / request_image_budget_count / 4 * 3;
    let max_image_bytes = allocated_bytes.min(
        profile_max_image_bytes
            .or(catalog_bytes)
            .unwrap_or(DEFAULT_REQUEST_IMAGE_MAX_BYTES),
    );
    if max_image_bytes < 1 {
        return Err(LlmError::new(
            "pi-ai image byte budget cannot encode a nonempty base64 image; increase the image byte limits.",
            "INVALID_CONFIG",
        ));
    }
    Ok(PiImageRequestBudget {
        max_pixels: request_image_pixel_budget,
        max_width,
        max_height,
        max_image_bytes,
    })
}

/// Serializable input-limits subset for callers that construct model metadata
/// from discovery rather than a materialized catalog model.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PiImageResizeInput {
    #[serde(skip_serializing_if = "Option::is_none", rename = "maxWidth")]
    pub max_width: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "maxHeight")]
    pub max_height: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none", rename = "maxBytes")]
    pub max_bytes: Option<u64>,
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::units::u084b::config::resolve_retry_policy_exact;
    use indexmap::IndexMap;

    fn profile() -> ResolvedPiAiProviderProfile {
        ResolvedPiAiProviderProfile {
            provider: "p".into(),
            display_name: "p".into(),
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
            catalog_error: None,
            model_errors: IndexMap::new(),
            configured_max_tokens: IndexMap::new(),
        }
    }

    #[test]
    fn aggregate_share_and_catalog_cap_convert_with_floor() {
        let mut profile = profile();
        let model = PiModel {
            id: "m".into(),
            name: "m".into(),
            api: "openai-completions".into(),
            provider: "p".into(),
            base_url: "https://example.test".into(),
            input: vec!["text".into()],
            input_limits: Some(
                json!({"images":{"resize":{"maxWidth":100,"maxHeight":200,"maxBytes":61}}}),
            ),
            cost: PiModel::zero_cost(),
            headers: None,
            model_type: None,
            reasoning: false,
            thinking_level_map: None,
            prompt_cache: None,
            context_window: 1,
            max_tokens: 1,
            sampling_params: None,
            sampling_params_by_thinking_level: None,
            compat: None,
            extra: Default::default(),
        };
        let budget = resolve_image_request_budget(&model, &profile).unwrap();
        assert_eq!(budget.max_width, Some(100));
        assert_eq!(budget.max_height, Some(200));
        assert_eq!(budget.max_image_bytes, 30.min(45));
        profile.max_image_bytes = Some(20);
        assert_eq!(
            resolve_image_request_budget(&model, &profile)
                .unwrap()
                .max_image_bytes,
            20
        );
    }
}
