//! Provider-side request-image pricing for DeepSeek routes.

use serde::{Deserialize, Serialize};

use dsh_llm_llm::units::u085a::{
    ContentBlock, LlmImageRequestPrice, ModelModality, offloaded_image_text,
    request_image_handle_text, text_only_image_text,
};

use super::image_tokens::{
    deep_seek_image_tokens, deep_seek_request_image_dimensions, long_edge_dimensions,
    request_image_dimensions,
};
use super::types::{
    DeepSeekCatalogModel, DeepSeekConnectionOptions, ImageAttachmentAccessResolver,
    ImagePixelBudget,
};

pub const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;
pub const DEFAULT_MAX_REQUEST_FILES_BYTES: u64 = 128 * 1024 * 1024;
pub const DEFAULT_MAX_IMAGES_PER_REQUEST: u64 = 600;
pub const DEFAULT_LOW_DETAIL_IMAGE_PIXEL_BUDGET: u64 = 512 * 512;
pub const DEFAULT_REQUEST_IMAGE_TARGET_BYTES: u64 = 2 * 1024 * 1024;
pub const REQUEST_IMAGE_MAX_DIMENSION: u64 = 4096;

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ImageRequestTarget {
    pub width: u64,
    pub height: u64,
    pub max_image_bytes: u64,
    pub image_target_bytes: u64,
}

/// Resolve the encoded-byte target one DeepSeek model route applies to every request image.
pub fn resolve_request_image_target_bytes(model: &DeepSeekCatalogModel) -> u64 {
    model
        .image_target_bytes
        .unwrap_or(DEFAULT_REQUEST_IMAGE_TARGET_BYTES)
}

/// Resolve maximum request dimensions from the token grid or pixel budget,
/// capped by the provider per-side limit. Small images are never enlarged.
pub fn resolve_request_image_target(
    model: &DeepSeekCatalogModel,
    source_width: u64,
    source_height: u64,
) -> ImageRequestTarget {
    let budget = match model.image_pixel_budget {
        Some(ImagePixelBudget::Low(_)) => Some(DEFAULT_LOW_DETAIL_IMAGE_PIXEL_BUDGET),
        Some(ImagePixelBudget::Pixels(pixels)) => Some(pixels),
        None => None,
    };
    let projected = match budget {
        None => deep_seek_request_image_dimensions(source_width, source_height),
        Some(budget) => request_image_dimensions(source_width, source_height, budget, None, None),
    };
    let capped = if projected.width.max(projected.height) > REQUEST_IMAGE_MAX_DIMENSION {
        long_edge_dimensions(source_width, source_height, REQUEST_IMAGE_MAX_DIMENSION)
    } else {
        projected
    };
    ImageRequestTarget {
        width: capped.width,
        height: capped.height,
        max_image_bytes: MAX_IMAGE_BYTES,
        image_target_bytes: resolve_request_image_target_bytes(model),
    }
}

fn text_only_price(
    attachment: &dsh_llm_llm::units::u085a::ImageAttachmentRef,
) -> LlmImageRequestPrice {
    LlmImageRequestPrice {
        visual_tokens: 0,
        text: text_only_image_text(attachment),
    }
}

/// Synchronous per-occurrence pricing for one route. In TypeScript this is the
/// `priceImages` method object; Rust exposes the same behavior as a method.
pub struct DeepSeekImageRequestPricing {
    catalog_model: DeepSeekCatalogModel,
    image_capable: bool,
    resolve_access: Option<ImageAttachmentAccessResolver>,
}

impl DeepSeekImageRequestPricing {
    pub fn price_images(&self, images: &[ContentBlock]) -> Vec<LlmImageRequestPrice> {
        images
            .iter()
            .filter_map(|block| match block {
                ContentBlock::Image {
                    attachment,
                    offloaded,
                } => {
                    let access = self
                        .resolve_access
                        .as_ref()
                        .and_then(|resolve| resolve(attachment));
                    if !self.image_capable {
                        return Some(text_only_price(attachment));
                    }
                    if *offloaded == Some(true) {
                        return Some(LlmImageRequestPrice {
                            visual_tokens: 0,
                            text: offloaded_image_text(
                                attachment,
                                access.as_ref().map(|a| a.readonly_path.as_str()),
                            ),
                        });
                    }
                    let target = resolve_request_image_target(
                        &self.catalog_model,
                        attachment.width as u64,
                        attachment.height as u64,
                    );
                    Some(LlmImageRequestPrice {
                        visual_tokens: deep_seek_image_tokens(target.width, target.height),
                        text: request_image_handle_text(
                            attachment,
                            target.width as u32,
                            target.height as u32,
                            access.as_ref().map(|a| a.readonly_path.as_str()),
                        ),
                    })
                }
                _ => None,
            })
            .collect()
    }
}

/// Build request-image pricing for one DeepSeek route from a validated connection snapshot.
pub fn deep_seek_image_request_pricing(
    connection: &DeepSeekConnectionOptions,
    model: &str,
    resolve_access: Option<ImageAttachmentAccessResolver>,
) -> DeepSeekImageRequestPricing {
    let catalog_model = connection
        .models
        .iter()
        .find(|entry| entry.id == model)
        .cloned()
        .unwrap_or(DeepSeekCatalogModel {
            id: model.into(),
            name: None,
            description: None,
            context_window: None,
            max_tokens: None,
            input_modalities: None,
            image_pixel_budget: None,
            image_target_bytes: None,
            system_prompt_update: None,
            tool_update: None,
        });
    let image_capable = catalog_model
        .input_modalities
        .as_ref()
        .is_some_and(|modalities| modalities.contains(&ModelModality::Image));
    DeepSeekImageRequestPricing {
        catalog_model,
        image_capable,
        resolve_access,
    }
}
