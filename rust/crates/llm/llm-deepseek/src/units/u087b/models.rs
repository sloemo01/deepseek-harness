//! Default DeepSeek model catalog.

use dsh_llm_llm::units::u085a::{ModelModality, ToolUpdate};

use super::types::DeepSeekCatalogModel;

pub const OFFICIAL_CONTEXT_WINDOW: u64 = 1_048_576;

/// Advisory official model entries; deployments may replace the catalog.
pub fn default_models() -> Vec<DeepSeekCatalogModel> {
    vec![
        DeepSeekCatalogModel {
            id: "deepseek-flash".into(),
            name: Some("DeepSeek-V4.1-Flash".into()),
            description: None,
            context_window: Some(OFFICIAL_CONTEXT_WINDOW),
            max_tokens: None,
            input_modalities: Some(vec![ModelModality::Text, ModelModality::Image]),
            image_pixel_budget: None,
            image_target_bytes: None,
            system_prompt_update: Some("in-history".into()),
            tool_update: Some(ToolUpdate::AdditionOnly),
        },
        DeepSeekCatalogModel {
            id: "deepseek-v4-pro".into(),
            name: Some("DeepSeek-V4-Pro".into()),
            description: Some("Stronger agentic coding, knowledge, and difficult reasoning; suited to complex or quality-critical tasks at higher cost.".into()),
            context_window: Some(OFFICIAL_CONTEXT_WINDOW),
            max_tokens: None,
            input_modalities: None,
            image_pixel_budget: None,
            image_target_bytes: None,
            system_prompt_update: None,
            tool_update: None,
        },
    ]
}
